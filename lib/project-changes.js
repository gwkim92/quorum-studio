import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { constants } from 'node:fs';
import { lstat, open, readdir, readlink, realpath } from 'node:fs/promises';
import { isAbsolute, join, relative, sep } from 'node:path';
import { promisify } from 'node:util';

const execute = promisify(execFile);
const gitEnvironment = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')));
Object.assign(gitEnvironment, { GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0', GIT_LITERAL_PATHSPECS: '1', LC_ALL: 'C' });
const maxFiles = 160;
const readLimit = 1024 * 1024;

async function git(folder, ...args) {
  const { stdout } = await execute('git', [
    '--no-optional-locks', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', ...args,
  ], { cwd: folder, env: gitEnvironment, timeout: 4500, maxBuffer: 800_000 });
  return stdout;
}

export async function isRegisteredWorktree(project, checkout) {
  try {
    const resolved = await realpath(checkout).catch(() => checkout);
    const records = (await git(project, 'worktree', 'list', '--porcelain', '-z')).split('\0');
    return records.includes('worktree ' + checkout) || records.includes('worktree ' + resolved);
  } catch { return false; }
}

export async function workspaceFingerprint(workspace) {
  if (!workspace) return { isGit: false, head: '', diffHash: '' };
  try {
    const project = await realpath(workspace);
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    if (!inFolder(top, project)) return { isGit: false, head: '', diffHash: '' };
    const [headRaw, statusRaw, diffRaw] = await Promise.all([
      git(project, 'rev-parse', '--verify', 'HEAD').catch(() => ''),
      git(project, 'status', '--porcelain=v1', '-z', '--untracked-files=all', '--no-renames', '--ignore-submodules=all', '--', '.').catch(() => ''),
      git(project, 'diff', '--no-ext-diff', 'HEAD', '--', '.').catch(() => ''),
    ]);
    const head = headRaw.trim();
    const safeStatus = statusRaw.split('\0').filter(Boolean).filter(entry => {
      const base = entry.slice(3).replace(/\\/gu, '/').split('/').at(-1) || '';
      return !/^\.env(?:\.|$)/iu.test(base);
    }).join('\n');
    const diffHash = createHash('sha256')
      .update(safeStatus + '\n---\n' + diffRaw.slice(0, 120_000))
      .digest('hex')
      .slice(0, 16);
    return { isGit: true, head, diffHash };
  } catch {
    return { isGit: false, head: '', diffHash: '' };
  }
}

export async function workspaceGitSummary(workspace) {
  if (!workspace) return null;
  try {
    const project = await realpath(workspace);
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    if (!inFolder(top, project)) return null;
    const [branchRaw, headRaw, subjectRaw] = await Promise.all([
      git(project, 'rev-parse', '--abbrev-ref', 'HEAD').catch(() => ''),
      git(project, 'rev-parse', '--short', 'HEAD').catch(() => ''),
      git(project, 'log', '-1', '--format=%s').catch(() => ''),
    ]);
    const head = headRaw.trim();
    if (!head) return null;
    return {
      branch: branchRaw.trim() || 'HEAD',
      head,
      subject: subjectRaw.trim().replace(/\s+/gu, ' ').slice(0, 60),
    };
  } catch {
    return null;
  }
}

function stripEnvDiffHunks(rawDiff) {
  if (!rawDiff || typeof rawDiff !== 'string') return '';
  const chunks = rawDiff.split(/(?=^diff --git )/gmu);
  return chunks.filter(chunk => {
    const firstLine = chunk.split(/\r?\n/, 1)[0] || '';
    const match = /^diff --git a\/(.+?) b\/(.+)$/u.exec(firstLine);
    if (!match) return true;
    const targets = [match[1], match[2]];
    return targets.every(p => {
      const base = p.replace(/\\/gu, '/').split('/').at(-1) || '';
      return !/^\.env(?:\.|$)/iu.test(base);
    });
  }).join('');
}

export function extractReviewTarget(text = '') {
  if (typeof text !== 'string' || !text.trim()) return '';
  const pr = /(?:^|[\s(])(#\d{1,7})(?=$|[\s,.)!?:])/u.exec(text);
  if (pr) return pr[1];
  const range = /(?:^|[\s(])([a-zA-Z0-9._/~^-]+\.\.\.?[a-zA-Z0-9._/~^-]+)(?=$|[\s,.)!?:])/u.exec(text);
  if (range && !range[1].startsWith('-') && !range[1].includes('://')) return range[1];
  const commit = /(?:커밋|commit|rev|sha)\s*[:#]?\s*([0-9a-f]{7,40})(?=$|[\s,.)!?:])/iu.exec(text)
    || /(?:^|[\s(])((?=.*[a-f])(?=.*\d)[0-9a-f]{7,40})(?=$|[\s,.)!?:])/iu.exec(text);
  if (commit && !commit[1].startsWith('-')) return commit[1];
  return '';
}

export async function gitReviewDiff(workspace, target = '') {
  const token = typeof target === 'string' ? target.trim() : '';
  if (!workspace || !token || token.startsWith('-')) return null;
  try {
    const project = await realpath(workspace);
    const prMatch = /^#(\d{1,7})$/u.exec(token);
    if (prMatch) {
      const { stdout } = await execute('gh', ['pr', 'diff', prMatch[1]], {
        cwd: project,
        env: gitEnvironment,
        timeout: 10_000,
        maxBuffer: 512_000,
      });
      const safe = stripEnvDiffHunks(stdout).trim().slice(0, 9000);
      return safe ? { kind: 'pr', label: `PR #${prMatch[1]}`, content: safe } : null;
    }
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    if (!inFolder(top, project)) return null;
    if (/^[a-zA-Z0-9._/~^-]+\.\.\.?[a-zA-Z0-9._/~^-]*$/u.test(token)) {
      const out = await git(project, 'diff', '--no-ext-diff', token, '--', '.');
      const safe = stripEnvDiffHunks(out).trim().slice(0, 9000);
      return safe ? { kind: 'range', label: token, content: safe } : null;
    }
    if (/^[0-9a-f]{7,40}$/iu.test(token)) {
      const out = await git(project, 'show', '--no-ext-diff', '--format=medium', '--patch', token, '--', '.');
      const safe = stripEnvDiffHunks(out).trim().slice(0, 9000);
      return safe ? { kind: 'commit', label: token.slice(0, 12), content: safe } : null;
    }
  } catch {}
  return null;
}

function parsePorcelainSummary(rawStatus, project, top) {
  const files = [];
  let stagedCount = 0;
  let unstagedCount = 0;
  let untrackedCount = 0;
  for (const entry of String(rawStatus || '').split('\0').filter(Boolean)) {
    if (entry.length < 4) continue;
    const xy = entry.slice(0, 2);
    const topRel = entry.slice(3);
    const full = join(top, topRel);
    if (!inFolder(project, full)) continue;
    const base = topRel.replace(/\\/gu, '/').split('/').at(-1) || '';
    if (base !== '.env.example' && base !== '.env.sample' && /^\.env(?:\.|$)/iu.test(base)) continue;
    const untracked = xy === '??';
    const staged = !untracked && xy[0] !== ' ' && xy[0] !== '?';
    const unstaged = !untracked && xy[1] !== ' ' && xy[1] !== '?';
    if (untracked) untrackedCount += 1;
    if (staged) stagedCount += 1;
    if (unstaged) unstagedCount += 1;
    files.push({
      path: relative(project, full).replace(/\\/gu, '/'),
      status: xy.trim() || 'M',
      after: xy,
      before: '',
      staged,
      unstaged,
      untracked,
    });
  }
  return { files, stagedCount, unstagedCount, untrackedCount };
}

export async function gitProjectInfo(workspace) {
  const empty = { isGit: false, branch: '', worktrees: [], dirtyCount: 0, changedCount: 0, stagedCount: 0, unstagedCount: 0, untrackedCount: 0, files: [] };
  if (!workspace) return empty;
  try {
    const project = await realpath(workspace);
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    if (!inFolder(top, project)) return empty;
    const [branch, rawList, fp, rawStatus] = await Promise.all([
      git(project, 'rev-parse', '--abbrev-ref', 'HEAD').then(value => value.trim(), () => ''),
      git(project, 'worktree', 'list', '--porcelain', '-z').catch(() => ''),
      workspaceFingerprint(project),
      git(project, 'status', '--porcelain=v1', '-z', '--untracked-files=all', '--no-renames', '--', '.').catch(() => ''),
    ]);
    const stanzas = rawList ? rawList.split('\0\0').filter(Boolean) : [];
    const worktrees = [];
    for (let index = 0; index < stanzas.length; index++) {
      const entry = { path: '', branch: '', head: '', main: index === 0 };
      for (const line of stanzas[index].split('\0')) {
        if (line.startsWith('worktree ')) entry.path = line.slice(9);
        else if (line.startsWith('HEAD ')) entry.head = line.slice(5).slice(0, 12);
        else if (line.startsWith('branch ')) entry.branch = line.slice(7).replace(/^refs\/heads\//u, '');
        else if (line === 'detached') entry.branch = 'detached';
      }
      if (entry.path) worktrees.push(entry);
    }
    const { files, stagedCount, unstagedCount, untrackedCount } = parsePorcelainSummary(rawStatus, project, top);
    return {
      isGit: true,
      branch,
      worktrees,
      head: fp.head,
      diffHash: fp.diffHash,
      dirtyCount: files.length,
      changedCount: files.length,
      stagedCount,
      unstagedCount,
      untrackedCount,
      files: files.slice(0, 40),
    };
  } catch {
    return empty;
  }
}

export async function gitFileDiff(workspace, filePath, { baseRef } = {}) {
  if (!workspace || typeof filePath !== 'string' || !filePath || filePath.length > 500 || filePath.includes('\0') || isAbsolute(filePath)) {
    return { path: String(filePath || ''), kind: 'unavailable', content: '', truncated: false };
  }
  const normalized = filePath.replace(/\\/gu, '/');
  if (normalized === '..' || normalized.startsWith('../') || normalized.includes('/../')) {
    return { path: filePath, kind: 'unavailable', content: '', truncated: false };
  }
  const baseName = normalized.split('/').at(-1) || '';
  if (/^\.env(?:\.|$)/iu.test(baseName)) {
    return { path: filePath, kind: 'denied', content: '', truncated: false };
  }
  const ref = typeof baseRef === 'string' && /^[0-9a-f]{7,40}$/iu.test(baseRef) ? baseRef : 'HEAD';
  const maxDiff = 80_000;
  const clip = (kind, raw) => {
    const truncated = raw.length > maxDiff;
    return { path: filePath, kind, content: truncated ? raw.slice(0, maxDiff) : raw, truncated };
  };
  try {
    const project = await realpath(workspace);
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    const target = join(project, filePath);
    if (!inFolder(top, project) || !inFolder(project, target)) {
      return { path: filePath, kind: 'unavailable', content: '', truncated: false };
    }
    let diffText = '';
    try {
      diffText = await git(project, 'diff', '--no-ext-diff', ref, '--', filePath);
    } catch {
      diffText = await git(project, 'diff', '--no-ext-diff', '--cached', '--', filePath).catch(() => '');
      if (!diffText) diffText = await git(project, 'diff', '--no-ext-diff', '--', filePath).catch(() => '');
    }
    if (diffText.trim()) {
      if (/^Binary files .* differ$/mu.test(diffText)) return { path: filePath, kind: 'binary', content: '', truncated: false };
      return clip('diff', diffText);
    }
    const status = await git(project, 'status', '--porcelain=v1', '-z', '--', filePath).catch(() => '');
    if (status.startsWith('?? ')) {
      const metadata = await lstat(target, { bigint: true });
      if (!metadata.isFile() || !inFolder(project, await realpath(target))) {
        return { path: filePath, kind: 'unavailable', content: '', truncated: false };
      }
      const maxRead = 65536;
      const input = await open(target, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
      try {
        const buffer = Buffer.alloc(Math.min(Number(metadata.size), maxRead));
        const { bytesRead } = await input.read(buffer, 0, buffer.length, 0);
        const slice = buffer.subarray(0, bytesRead);
        if (slice.includes(0)) return { path: filePath, kind: 'binary', content: '', truncated: false };
        const text = slice.toString('utf8');
        const lines = text.split(/\r?\n/u);
        if (lines.length > 1 && lines.at(-1) === '') lines.pop();
        const unified = `--- /dev/null\n+++ b/${normalized}\n@@ -0,0 +1,${lines.length} @@\n` + lines.map(line => '+' + line).join('\n');
        const truncated = Number(metadata.size) > maxRead || unified.length > maxDiff;
        return { path: filePath, kind: 'new', content: unified.slice(0, maxDiff), truncated };
      } finally {
        await input.close();
      }
    }
    return { path: filePath, kind: 'empty', content: '', truncated: false };
  } catch {
    return { path: filePath, kind: 'unavailable', content: '', truncated: false };
  }
}

const ignoredScanDirs = new Set(['.git', 'node_modules', '.next', 'dist', 'build', '.cache']);

export async function listProjectFiles(workspace, query = '', { limit = 15 } = {}) {
  if (!workspace) return [];
  let project;
  try {
    project = await realpath(workspace);
  } catch {
    return [];
  }

  let files = [];
  try {
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    if (inFolder(top, project)) {
      const raw = await git(project, 'ls-files', '--cached', '--others', '--exclude-standard', '-z', '--', '.');
      files = raw.split('\0').filter(Boolean);
    }
  } catch {
    const found = [];
    async function walk(dir, depth) {
      if (depth > 5 || found.length >= 2000) return;
      const entries = await readdir(dir, { withFileTypes: true }).catch(() => []);
      for (const entry of entries) {
        if (found.length >= 2000) break;
        if (ignoredScanDirs.has(entry.name)) continue;
        const full = join(dir, entry.name);
        if (entry.isDirectory()) await walk(full, depth + 1);
        else if (entry.isFile()) found.push(relative(project, full).replace(/\\/gu, '/'));
      }
    }
    await walk(project, 0);
    files = found;
  }

  const safe = files.filter(path => {
    const base = path.split('/').at(-1) || '';
    return !/^\.env(?:\.|$)/iu.test(base);
  });

  const max = Math.max(1, Math.min(Number(limit) || 15, 2000));
  const q = String(query || '').normalize('NFC').trim().toLowerCase();
  if (!q) return safe.slice(0, max);
  const matched = [];
  for (const path of safe) {
    const norm = path.normalize('NFC').toLowerCase();
    if (!norm.includes(q)) continue;
    const base = norm.split('/').at(-1) || '';
    const score = base.startsWith(q) ? 0 : base.includes(q) ? 1 : 2;
    matched.push({ path, score });
  }
  matched.sort((a, b) => a.score - b.score || a.path.length - b.path.length || a.path.localeCompare(b.path));
  return matched.slice(0, max).map(item => item.path);
}

export async function gitRestoreFile(workspace, filePath) {
  if (!workspace || typeof filePath !== 'string' || !filePath || filePath.length > 500 || filePath.includes('\0') || isAbsolute(filePath)) {
    throw Object.assign(Error('되돌릴 파일 경로를 확인하세요.'), { status: 400 });
  }
  const normalized = filePath.replace(/\\/gu, '/');
  if (normalized === '..' || normalized.startsWith('../') || normalized.includes('/../')) {
    throw Object.assign(Error('되돌릴 파일 경로를 확인하세요.'), { status: 400 });
  }
  const baseName = normalized.split('/').at(-1) || '';
  if (/^\.env(?:\.|$)/iu.test(baseName)) {
    throw Object.assign(Error('보안 정책상 .env 파일은 되돌릴 수 없습니다.'), { status: 400 });
  }
  const project = await realpath(workspace);
  const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
  const target = join(project, filePath);
  if (!inFolder(top, project) || !inFolder(project, target)) {
    throw Object.assign(Error('프로젝트 폴더 밖의 파일입니다.'), { status: 400 });
  }
  try {
    await git(project, 'ls-files', '--error-unmatch', '--', filePath);
  } catch {
    throw Object.assign(Error('Git에 추적 중인 파일만 되돌릴 수 있습니다.'), { status: 400 });
  }
  await git(project, 'checkout', 'HEAD', '--', filePath);
  return { restored: true, path: filePath };
}

function inFolder(folder, file) {
  const path = relative(folder, file);
  return path !== '..' && !path.startsWith('..' + sep) && !isAbsolute(path);
}

async function signature(project, file, counters) {
  try {
    const metadata = await lstat(file, { bigint: true });
    if (!inFolder(project, await realpath(join(file, '..')))) return null;
    if (metadata.isSymbolicLink()) return 'link:' + await readlink(file);
    if (!metadata.isFile() || !inFolder(project, await realpath(file))) return null;
    if (metadata.size > readLimit || counters.bytes + Number(metadata.size) > 12 * readLimit || /^\.env(?:\.|$)/u.test(file.split(sep).at(-1))) {
      counters.metadataOnly++;
      return [metadata.mode, metadata.size, metadata.mtimeNs, metadata.ctimeNs].join(':');
    }
    const input = await open(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    try {
      const current = await input.stat({ bigint: true });
      if (!current.isFile() || current.ino !== metadata.ino || current.dev !== metadata.dev) return null;
      const buffer = Buffer.alloc(Math.min(Number(current.size) + 1, readLimit + 1));
      const { bytesRead } = await input.read(buffer, 0, buffer.length, 0);
      counters.bytes += bytesRead;
      if (bytesRead > readLimit) {
        counters.metadataOnly++;
        return [current.mode, current.size, current.mtimeNs, current.ctimeNs].join(':');
      }
      return current.mode + ':' + createHash('sha256').update(buffer.subarray(0, bytesRead)).digest('hex');
    } finally {
      await input.close();
    }
  } catch (error) {
    if (error.code !== 'ENOENT') counters.metadataOnly++;
    return null;
  }
}

export async function snapshotProject(workspace) {
  if (!workspace) return { kind: 'no-project' };
  let top;
  try {
    top = await realpath((await git(workspace, 'rev-parse', '--show-toplevel')).trim());
  } catch (error) {
    return { kind: /not a git repository/u.test(error.stderr || '') ? 'not-git' : 'unavailable' };
  }
  try {
    const project = await realpath(workspace);
    if (!inFolder(top, project)) return { kind: 'unavailable' };
    const status = await git(project, 'status', '--porcelain=v1', '-z', '--untracked-files=all', '--no-renames', '--ignore-submodules=all', '--', '.');
    const items = status.split('\0').filter(Boolean).map(item => [item.slice(3), item.slice(0, 2)]);
    let scoped = items.filter(([path]) => inFolder(project, join(top, path)));
    const head = await git(project, 'rev-parse', '--verify', 'HEAD').then(value => value.trim(), () => null);
    let untrackedOmitted = false;
    if (scoped.length > maxFiles) {
      const trackedOnly = scoped.filter(([, code]) => code !== '??');
      if (trackedOnly.length > maxFiles) return { kind: 'too-many', top, head };
      scoped = trackedOnly;
      untrackedOmitted = true;
    }
    const tracked = scoped.filter(([, code]) => code !== '??').map(([path]) => path);
    const index = new Map();
    if (tracked.length) {
      const entries = await git(top, 'ls-files', '--stage', '-z', '--', ...tracked);
      for (const item of entries.split('\0').filter(Boolean)) {
        const tab = item.indexOf('\t');
        const path = item.slice(tab + 1);
        index.set(path, (index.get(path) ?? '') + item.slice(0, tab));
      }
    }
    const counters = { bytes: 0, metadataOnly: 0 };
    const files = new Map();
    for (const [path, code] of scoped) {
      const name = relative(project, join(top, path));
      files.set(name, { code, index: index.get(path) ?? '', signature: await signature(project, join(top, path), counters) });
    }
    return { kind: 'git', top, head, files, metadataOnly: counters.metadataOnly, ...(untrackedOmitted && { untrackedOmitted: true }) };
  } catch {
    return { kind: 'unavailable' };
  }
}

export async function gitRangeChanges(workspace, baseHead) {
  if (!workspace || typeof baseHead !== 'string' || !/^[0-9a-f]{7,40}$/iu.test(baseHead)) {
    return { kind: 'head-changed' };
  }
  try {
    const project = await realpath(workspace);
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    if (!inFolder(top, project)) return { kind: 'head-changed' };
    const committedRaw = await git(project, 'diff', '--name-status', '--no-renames', '-z', `${baseHead}..HEAD`, '--', '.');
    const byPath = new Map();
    const tokens = committedRaw.split('\0').filter(Boolean);
    for (let i = 0; i + 1 < tokens.length; i += 2) {
      const status = tokens[i];
      const rawPath = tokens[i + 1];
      if (!inFolder(project, join(top, rawPath))) continue;
      const rel = relative(project, join(top, rawPath));
      byPath.set(rel, { path: rel, before: '', after: status });
    }
    const wtRaw = await git(project, 'status', '--porcelain=v1', '-z', '--untracked-files=all', '--no-renames', '--ignore-submodules=all', '--', '.').catch(() => '');
    const wtEntries = wtRaw.split('\0').filter(Boolean);
    const skipUntracked = wtEntries.length > maxFiles;
    for (const item of wtEntries) {
      const code = item.slice(0, 2);
      if (skipUntracked && code === '??') continue;
      const rawPath = item.slice(3);
      if (!inFolder(project, join(top, rawPath))) continue;
      const rel = relative(project, join(top, rawPath));
      byPath.set(rel, { path: rel, before: byPath.get(rel)?.after || '', after: code });
    }
    const files = [...byPath.values()].sort((a, b) => a.path.localeCompare(b.path));
    return { kind: 'git', files, preexisting: 0, metadataOnly: 0 };
  } catch {
    return { kind: 'head-changed' };
  }
}

export function compareSnapshots(before, after) {
  if (before?.top && after?.top && before.top === after.top && before.head && after.head && before.head !== after.head) {
    return { kind: 'head-changed' };
  }
  if (before.kind !== 'git' || after.kind !== 'git') {
    return { kind: before.kind !== 'git' ? before.kind : after.kind };
  }
  if (before.top !== after.top || before.head !== after.head) return { kind: 'head-changed' };
  const names = [...new Set([...before.files.keys(), ...after.files.keys()])].sort();
  const files = [];
  for (const path of names) {
    const old = before.files.get(path);
    const next = after.files.get(path);
    if (old && next && old.code === next.code && old.index === next.index && old.signature === next.signature) continue;
    files.push({ path, before: old?.code || '', after: next?.code || '' });
  }
  return { kind: 'git', files, preexisting: before.files.size, metadataOnly: Math.max(before.metadataOnly, after.metadataOnly) };
}
