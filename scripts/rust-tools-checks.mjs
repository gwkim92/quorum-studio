import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { executeTool, nativeTools, probeNativeMcp } from '../lib/tool-runtime.js';
import { runShellCommand } from '../lib/command-policy.js';
import { createCheckpoint, rollbackCheckpoint } from '../lib/git-checkpoints.js';

async function fixture(t, script) {
  assert.ok(nativeTools());
  const cwd = await mkdtemp(join(tmpdir(), 'quorum-tools-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  await writeFile(join(cwd, 'gh'), '#!/bin/sh\n' + script, { mode: 0o700 });
  return { cwd, env: { PATH: cwd, QUORUM_LOCAL_TOKEN: 'private', GH_TOKEN: 'mock' } };
}

test('native gh preserves literal arguments, binary stdout, separate stderr and exit status', async t => {
  const opts = await fixture(t, 'printf "%s\\000%s%s" "$1" "$GH_TOKEN" "$QUORUM_LOCAL_TOKEN"; echo diagnostic >&2; exit 7');
  const arg = '한 글 $(echo unsafe)';
  await assert.rejects(executeTool('gh', [arg], { ...opts, encoding: 'buffer' }), err => {
    assert.equal(err.code, 7);
    assert.deepEqual(err.stdout, Buffer.from(arg + '\0mock'));
    assert.equal(err.stderr.toString(), 'diagnostic\n');
    return true;
  });
});

test('native tool errors distinguish missing executables, oversized output and timeout', async t => {
  const opts = await fixture(t, 'if [ "$1" = wait ]; then exec /bin/sleep 10; fi; printf 12345');
  await assert.rejects(executeTool('gh', [], { ...opts, maxBuffer: 4 }), { code: 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER' });
  await assert.rejects(executeTool('gh', ['wait'], { ...opts, timeout: 150 }), { code: 'ETIMEDOUT', killed: true });
  await assert.rejects(executeTool('gh', [], { ...opts, env: { PATH: join(opts.cwd, 'absent') } }), { code: 'ENOENT' });
});

test('shell drains final output and supports cancellation', async t => {
  const { cwd } = await fixture(t, 'exit 1');
  const result = await runShellCommand('printf "완료"', { cwd });
  assert.equal(result.output, '완료');
  assert.ok(result.ok);
  const stopped = await runShellCommand('/bin/sleep 15', { cwd, signal: AbortSignal.timeout(200) });
  assert.ok(stopped.aborted && !stopped.ok && stopped.durationMs < 8000);
});

test('native Unity probe drains diagnostics and only exports aggregate tool data', async () => {
  const script = `
    process.stderr.write('private'.repeat(50000));
    require('node:readline').createInterface({input:process.stdin}).on('line', line => {
      const {id, method, params} = JSON.parse(line);
      if (!id) return;
      const result = method === 'initialize' ? {protocolVersion:'2025-11-25',serverInfo:{}}
        : params.cursor === 'next' ? {tools:[{name:'job_start'},{name:'private'}]}
        : {tools:[{name:'private'}],nextCursor:'next'};
      console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
    });`;
  const info = {};
  const code = await probeNativeMcp({ command: process.execPath, args: ['-e', script], name: 'unity' },
    { env: {}, timeout: 5000 }, info);
  assert.equal(code, 0);
  assert.deepEqual(info, { stage: 'tools', toolCount: 2, editorTools: true });
});

test('native Git rollback preserves preexisting edits and untracked files', async t => {
  const cwd = await mkdtemp(join(tmpdir(), 'quorum-checkpoint-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  const git = (...args) => executeTool('git', args, { cwd, env: { HOME: cwd, PATH: process.env.PATH, GIT_CONFIG_NOSYSTEM: '1' } });
  await git('init', '-q');
  await git('config', 'user.name', 'local test');
  await git('config', 'user.email', 'test@example.invalid');
  await git('config', 'core.hooksPath', '/dev/null');
  const file = join(cwd, '한 글.txt');
  await writeFile(file, 'base');
  await git('add', '.');
  await git('commit', '-qm', 'fixture');
  await writeFile(file, 'user edit');
  await writeFile(join(cwd, 'keep'), 'before');
  const checkpoint = await createCheckpoint(cwd);
  assert.ok(checkpoint.hadDirty);
  await writeFile(file, 'agent edit');
  await writeFile(join(cwd, 'new'), 'after');
  await rollbackCheckpoint(cwd, checkpoint);
  assert.equal(await readFile(file, 'utf8'), 'user edit');
  assert.equal(await readFile(join(cwd, 'keep'), 'utf8'), 'before');
  await assert.rejects(readFile(join(cwd, 'new')), { code: 'ENOENT' });
});
