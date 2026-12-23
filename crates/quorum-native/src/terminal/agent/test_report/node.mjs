// Installed only in the host's disposable command home. Keep the original
// Node reporter's exact bytes and ignore child stdout/diagnostics as events.
import { createHash } from 'node:crypto';
import { closeSync, openSync, writeFileSync } from 'node:fs';
import { isAbsolute, relative } from 'node:path';
import { tap } from 'node:test/reporters';

const sha = value => createHash('sha256').update(value).digest('hex');

// Only this runner takes the reporter of the host. A program that a test
// starts may name a reporter of its own.
delete process.env.NODE_OPTIONS;

export default async function* report(source) {
  let fd;
  try {
    fd = openSync(new URL('./node-events.json', import.meta.url), 'wx', 0o600);
  } catch (error) {
    // A script can start more than one runner. Only the first one owns this
    // invocation's evidence; never overwrite or follow a link.
    if (error.code !== 'EEXIST') throw error;
    yield* tap(source);
    return;
  }
  const hash = createHash('sha256');
  const stack = [];
  const files = new Set();
  // A prior loader failure can be repaired only by an observed passing
  // case in each requested file. Keep paths out of the result.
  const passedFiles = new Set();
  const entryIds = new Set();
  const cases = { passed: [], failed: [], skipped: [] };
  let valid = true;
  let total = 0;
  let hidden = 0;
  let bytes = 0;
  let counts;

  function observe({ type, data }) {
    if (type === 'test:summary' && data.file !== undefined) {
      // Separate entry points may import the very same test module.
      entryIds.clear();
      return;
    }
    if (type === 'test:summary' && data.file === undefined) {
      valid = !counts && !stack.length;
      counts = data.counts;
      return;
    }
    if (!['test:start', 'test:pass', 'test:fail'].includes(type)) return;
    const { nesting, name, file, line, column } = data;
    if (counts || !name || nesting > 16 || typeof file !== 'string' || !isAbsolute(file) ||
        !Number.isSafeInteger(line) || line < 1 || !Number.isSafeInteger(column) || column < 1) {
      valid = false;
      return;
    }
    const path = relative(root, file);
    if (!path || path.startsWith('..') || isAbsolute(path)) {
      valid = false;
      return;
    }
    const site = JSON.stringify([path, line, column, name]);
    if (type === 'test:start') {
      valid = nesting === stack.length;
      stack.push({ site, name });
      return;
    }
    const label = stack.map(item => item.name).join(' > ');
    const id = sha(JSON.stringify(stack.map(item => item.site)));
    // TAP escapes control characters, so the host reads another name.
    if (stack.pop()?.site !== site || nesting !== stack.length || /[\x00-\x1f\x7f]/.test(label)) {
      valid = false;
      return;
    }
    const left = data.skip !== undefined || data.todo !== undefined;
    if (data.details?.type === 'suite') {
      if (!left) return;
      // The tests of a skipped group stay unknown. It stands for them.
      hidden++;
    } else if (data.details?.type !== 'test' || ++total > 4096) {
      valid = false;
      return;
    }
    const status = left ? 'skipped' : type === 'test:fail' ? 'failed' : 'passed';
    // Re-imports of the same source point retain the same ID and multiplicity.
    // Never use the runner's ordinal, which changes when selecting a subset.
    // Same site and hierarchy repeated within one entry cannot be
    // distinguished reliably across selective reruns.
    if (entryIds.has(id)) {
      valid = false;
      return;
    }
    entryIds.add(id);
    cases[status].push([id, sha(label), path]);
    if (status === 'passed' && passedFiles.size < 64) passedFiles.add(sha(path));
    if (status === 'skipped' && files.size < 32) {
      if (path.length <= 256) files.add(path);
    }
  }

  async function* observed() {
    for await (const event of source) {
      if (valid) observe(event);
      yield event;
    }
  }
  try {
    for await (const chunk of tap(observed())) {
      hash.update(chunk);
      bytes += Buffer.byteLength(chunk);
      yield chunk;
    }
    if (valid && counts?.tests === total && total > 0 && counts.passed === cases.passed.length &&
        counts.failed + counts.cancelled === cases.failed.length &&
        counts.skipped + counts.todo === cases.skipped.length - hidden) {
      writeFileSync(fd, JSON.stringify({ digest: hash.digest('hex'), bytes, ...cases, files: [...files], passed_files: [...passedFiles] }));
    }
  } finally {
    closeSync(fd);
  }
}
