import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import test from 'node:test';
import { passedReview } from './fixtures/verification.js';
import { createCollaboration } from '../lib/collaboration.js';
import { createComputerUseService } from '../lib/computer-use.js';
import { pickCrossReviewer, runVerifyLoop, validateVerifyCommand } from '../lib/verify-loop.js';

async function until(fn) {
  for (let i = 0; i < 120; i++) {
    if (fn()) return;
    await delay(25);
  }
  assert.fail('Run did not settle in time');
}

test('runVerifyLoop self-heals on failure and validateVerifyCommand rejects dangerous commands', async () => {
  assert.equal(validateVerifyCommand('npm test'), 'npm test');
  assert.equal(validateVerifyCommand('   '), '');
  assert.throws(() => validateVerifyCommand('rm -rf /'), /차단/);

  let calls = 0;
  let fixed = 0;
  const res = await runVerifyLoop({
    command: 'npm test',
    cwd: process.cwd(),
    maxFixAttempts: 2,
    runCommand: async () => {
      calls += 1;
      return calls === 1
        ? { ok: false, exitCode: 1, output: 'TypeError: boom', durationMs: 12 }
        : { ok: true, exitCode: 0, output: 'all ok', durationMs: 10 };
    },
    onFix: async ({ attempt, output }) => {
      fixed = attempt;
      assert.match(output, /TypeError: boom/);
    },
  });
  assert.equal(res.ok, true);
  assert.equal(res.attempts, 2);
  assert.equal(fixed, 1);

  assert.equal(pickCrossReviewer(['anti', 'claude', 'codex'], ['codex'], 'codex'), 'anti');
  assert.equal(pickCrossReviewer(['anti', 'claude', 'codex'], ['anti'], 'codex'), 'codex');
  assert.equal(pickCrossReviewer(['codex'], ['codex'], 'codex'), null);
});

test('createCollaboration runs auto verify + self-heal + cross-review and passes browser/shell MCPs', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-verify-collab-'));
  t.after(() => rm(work, { recursive: true, force: true }));

  const room = {
    id: 'r1',
    name: '검증방',
    workspace: work,
    notes: '',
    coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'],
    allowTestShell: true,
    verifyCommand: 'npm test',
    autoReview: true,
    sessions: {},
    messages: [],
    tasks: [],
  };
  const store = { data: { rooms: [room] }, save() {} };
  let verifyCount = 0;
  const providerCalls = [];
  let baselineCalls = 0;

  const collab = createCollaboration({
    store,
    emptyWorkspace: work,
    publish() {},
    snapshot: async () => {
      baselineCalls += 1;
      return baselineCalls === 1
        ? { kind: 'git', top: work, head: 'abc', files: new Map(), metadataOnly: 0 }
        : { kind: 'git', top: work, head: 'abc', files: new Map([['src/app.js', { code: ' M', index: '', signature: 'changed' }]]), metadataOnly: 0 };
    },
    verifyRunner: async () => {
      verifyCount += 1;
      return verifyCount === 1
        ? { ok: false, exitCode: 1, output: 'test failed: expected 2 got 1', durationMs: 8 }
        : { ok: true, exitCode: 0, output: 'ok', durationMs: 6 };
    },
    browser: { open: async () => ({ dir: work, mcp: { command: 'node', args: [], env: { QUORUM_BROWSER_URL: 'x' } }, async close() {} }) },
    shell: { open: async () => ({ mcp: { command: 'node', args: [], env: { QUORUM_SHELL_URL: 'y' } }, async close() {} }) },
    provider: async (agent, opts) => {
      providerCalls.push({ agent, stage: opts.stage, writable: opts.writable, hasBrowser: Boolean(opts.browser), hasShell: Boolean(opts.shell) });
      if (opts.stage === 'review') return passedReview('review', '검토 결과: 문제 없음');
      return '수정 완료\nHABLYU_RESULT done';
    },
  });

  collab.saveSettings(room, { name: '검증방', workspace: work, notes: '', verifyCommand: 'npm test', autoReview: true });
  collab.start(room, { text: '@코덱 src/app.js 고쳐줘', mode: 'work', requestedMode: 'work' });
  await until(() => room.run?.status === 'done');

  assert.equal(verifyCount, 2);
  // 1) Initial codex work turn, 2) codex self-heal fix turn, 3) anti read-only cross-review turn
  assert.equal(providerCalls.length, 3);
  assert.deepEqual(providerCalls[0], { agent: 'codex', stage: 'work', writable: true, hasBrowser: true, hasShell: true });
  assert.deepEqual(providerCalls[1], { agent: 'codex', stage: 'work', writable: true, hasBrowser: true, hasShell: true });
  assert.deepEqual(providerCalls[2], { agent: 'anti', stage: 'review', writable: false, hasBrowser: true, hasShell: false });
  assert.ok(room.messages.some(m => m.author === 'system' && m.text.includes('자동 검증 통과')));
  assert.ok(room.messages.some(m => m.author === 'anti' && m.text.includes('문제 없음')));
});

test('createComputerUseService never blocks read-only screen capture behind an unresolved approval card', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-cua-nonblock-'));
  let apiPort = 0;
  let settleApproval;
  const service = createComputerUseService({
    dataDir,
    endpoint: () => `http://127.0.0.1:${apiPort}/api/computer`,
    runner: {
      status: async () => ({
        ok: true, platform: 'darwin', accessibility: true, screenRecording: true,
        frontmostApp: 'Google Chrome', displays: [{ id: 1, main: true, x: 0, y: 0, width: 1440, height: 900 }],
      }),
      screen: async () => ({
        png: Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1]),
        width: 1440, height: 900,
      }),
      act: async () => ({ frontmostApp: 'Google Chrome' }),
    },
  });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  apiPort = srv.address().port;
  t.after(async () => {
    settleApproval?.(false);
    srv.close();
    await rm(dataDir, { recursive: true, force: true });
  });

  const session = await service.open({
    label: 'test',
    requestApproval: () => new Promise(resolve => { settleApproval = resolve; }),
  });

  // Start a mutating click that pauses on user approval
  const clickPromise = fetch(`http://127.0.0.1:${apiPort}/api/computer`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${session.token}` },
    body: JSON.stringify({ tool: 'quorum_computer_click', args: { x: 100, y: 100 } }),
  });
  await until(() => Boolean(settleApproval));

  // Read-only screen request must complete immediately without waiting for clickPromise!
  const screenRes = await fetch(`http://127.0.0.1:${apiPort}/api/computer`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${session.token}` },
    body: JSON.stringify({ tool: 'quorum_computer_screen', args: {} }),
  });
  assert.equal(screenRes.status, 200);

  settleApproval(false);
  const deniedClick = await clickPromise;
  assert.equal(deniedClick.status, 403);
  await session.close();
});
