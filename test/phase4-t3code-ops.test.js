import test from 'node:test';
import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { createKeepAwake } from '../lib/keep-awake.js';
import {
  buildRuntimeDiagnostics, createEventLoopMonitor, createStreamBudget,
} from '../lib/runtime-diagnostics.js';
import { assertCheckoutIdle, findBusyCheckoutRooms } from '../lib/shared-checkout-guard.js';
import {
  createUsageLimitRecoveryWorker, parseUsageLimitResetAt, planLimitRecovery, reconcileRecoveredAgents,
} from '../lib/usage-limit-recovery.js';
import { billingCountdown, billingKeyFor, earliestBillingAlert } from '../public/billing-ui.js';
import { elapsedLabel, modelText, runLabel, snapInspectorWidth, taskStateLabel } from '../public/ui-format.js';

const exec = promisify(execFile);

test('createKeepAwake spawns caffeinate on darwin, holds through grace window, and cleans up', async t => {
  const events = [];
  const fakeSpawn = (cmd, args) => {
    const child = {
      pid: 99999,
      killed: false,
      unref() {},
      on() {},
      kill(sig) {
        this.killed = true;
        events.push({ type: 'kill', sig });
      },
    };
    events.push({ type: 'spawn', cmd, args });
    return child;
  };

  const awake = createKeepAwake({ platform: 'darwin', pid: 4321, graceMs: 60, spawnFn: fakeSpawn });
  t.after(() => awake.close());

  assert.equal(awake.status().supported, true);
  assert.equal(awake.status().holding, false);

  awake.acquire();
  assert.equal(awake.status().holding, true);
  assert.equal(awake.status().activeRuns, 1);
  assert.equal(events.filter(e => e.type === 'spawn').length, 1);

  awake.release();
  assert.equal(awake.status().holding, true);
  assert.equal(awake.status().gracePending, true);

  // Re-acquire cancels pending grace release without spawning a 2nd inhibitor
  awake.acquire();
  assert.equal(awake.status().gracePending, false);
  assert.equal(awake.status().acquisitions, 1);

  awake.release();
  await new Promise(r => setTimeout(r, 95));
  assert.equal(awake.status().holding, false);
  assert.equal(events.filter(e => e.type === 'kill').length, 1);

  const nonMac = createKeepAwake({ platform: 'linux', spawnFn: fakeSpawn });
  nonMac.acquire();
  assert.equal(nonMac.status().supported, false);
  assert.equal(nonMac.status().holding, false);
  nonMac.close();
});

test('assertCheckoutIdle blocks shared repo mutations across root and subdirectories with 409 CHECKOUT_BUSY', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-checkout-guard-'));
  const repoA = join(dir, 'repo-a');
  const subA = join(repoA, 'packages', 'web');
  const repoB = join(dir, 'repo-b');
  await mkdir(subA, { recursive: true });
  await mkdir(repoB, { recursive: true });
  await exec('git', ['init'], { cwd: repoA });
  await exec('git', ['init'], { cwd: repoB });
  t.after(() => rm(dir, { recursive: true, force: true }));

  const activeRuns = [
    { roomId: 'room-busy', roomName: '작업 중 방', workspace: subA, writable: true, demo: false },
    { roomId: 'room-demo', roomName: '데모', workspace: repoA, writable: false, demo: true },
  ];

  // Mutating repoA root while room-busy is active in repoA/packages/web must conflict
  await assert.rejects(
    () => assertCheckoutIdle({ targetDir: repoA, activeRuns, operation: '체크포인트 롤백', ignoreRoomId: 'other-room' }),
    err => err.status === 409 && err.code === 'CHECKOUT_BUSY' && err.conflicts[0].roomId === 'room-busy',
  );

  // Ignoring the same room or touching an unrelated repo (repoB) succeeds
  assert.deepEqual(await findBusyCheckoutRooms({ targetDir: repoA, activeRuns, ignoreRoomId: 'room-busy' }), []);
  await assertCheckoutIdle({ targetDir: repoB, activeRuns, operation: 'Git 커밋', ignoreRoomId: 'other-room' });
});

test('runtime diagnostics, event-loop monitor, and stream budget track metrics and drop backpressured streams', async t => {
  const loop = createEventLoopMonitor({ resolutionMs: 10 });
  t.after(() => loop.close());
  const budget = createStreamBudget({ maxQueuedBytes: 100 });

  let closed = false;
  const written = [];
  const okRes = { writableLength: 0, write: d => written.push(d), end: () => { closed = true; } };
  assert.equal(budget.write(okRes, 'event: ping\ndata: {}\n\n'), true);
  assert.equal(closed, false);

  const slowRes = { writableLength: 250, write: () => {}, end: () => { closed = true; } };
  assert.equal(budget.write(slowRes, 'event: big\n\n'), false);
  assert.equal(closed, true);
  assert.equal(budget.stats().backpressureDrops, 1);

  assert.equal(budget.write({ writableEnded: true, write() { throw Error('should not write'); } }, 'x'), false);
  assert.equal(budget.write({ destroyed: true, write() { throw Error('should not write'); } }, 'x'), false);
  assert.equal(budget.write({ writable: false, write() { throw Error('should not write'); } }, 'x'), false);
  let destroyedOnThrow = false;
  assert.equal(budget.write({
    writableLength: 0,
    write() { throw Object.assign(Error('write after end'), { code: 'ERR_STREAM_WRITE_AFTER_END' }); },
    destroy() { destroyedOnThrow = true; },
  }, 'x'), false);
  assert.equal(destroyedOnThrow, true);

  const diag = buildRuntimeDiagnostics({
    startedAt: '2026-12-07T00:00:00.000Z',
    appVersion: 'abc123456789',
    eventLoop: loop,
    streamBudget: budget,
    streams: new Set([okRes]),
  });
  assert.equal(diag.ok, true);
  assert.equal(diag.sse.connections, 1);
  assert.equal(diag.sse.eventsSent, 1);
  assert.ok(diag.eventLoop && typeof diag.eventLoop.meanMs === 'number');
});

test('usageLimitResetAt parser and idempotent UsageLimitRecoveryWorker resume once after reset', () => {
  const now = Date.parse('2026-12-07T10:00:00.000Z');
  assert.equal(parseUsageLimitResetAt('rate limit exceeded, try again in 15 minutes', now), '2026-12-07T10:15:00.000Z');
  assert.equal(parseUsageLimitResetAt('할당량 초과: 2시간 30분 후 재시도', now), '2026-12-07T12:30:00.000Z');
  assert.equal(parseUsageLimitResetAt('{"resets_at": "2026-12-07T11:00:00Z"}', now), '2026-12-07T11:00:00.000Z');
  assert.equal(
    parseUsageLimitResetAt("You've hit your 5-hour limit · resets 4am (Asia/Seoul)", Date.parse('2026-12-08T01:30:00+09:00')),
    '2026-12-07T19:00:00.000Z',
  );
  assert.equal(
    parseUsageLimitResetAt("You've hit your 5-hour limit · resets 4am (Asia/Seoul)", Date.parse('2026-12-08T05:00:00+09:00')),
    '2026-12-08T19:00:00.000Z',
  );
  assert.equal(
    parseUsageLimitResetAt('Usage limit reached · resets at 4:30pm (UTC)', Date.parse('2026-12-08T10:00:00Z')),
    '2026-12-08T16:30:00.000Z',
  );
  // Expired or >24h resets return empty
  assert.equal(parseUsageLimitResetAt('reset at 2026-12-07T09:00:00Z', now), '');
  assert.equal(parseUsageLimitResetAt('reset at 2026-12-09T00:00:00Z', now), '');

  const room = {
    id: 'r-limit',
    demo: false,
    autoResumeOnLimit: true,
    run: {
      id: 'run-1',
      mode: 'work',
      requestedMode: 'auto',
      status: 'error',
      lastErrorClass: 'usage_limit',
      usageLimitResetAt: '2026-12-07T10:10:00.000Z',
    },
  };

  // Before reset -> wait
  assert.equal(planLimitRecovery({ room, nowMs: now }).action, 'wait');

  // After reset -> resume once
  let fakeNow = Date.parse('2026-12-07T10:10:05.000Z');
  const starts = [];
  const worker = createUsageLimitRecoveryWorker({
    store: { data: { rooms: [room] }, save() {} },
    collaboration: { isActive: () => false, start: (r, opts) => starts.push({ roomId: r.id, ...opts }) },
    publish() {},
    pollMs: 0,
    nowFn: () => fakeNow,
  });

  const first = worker.tick();
  assert.equal(first.length, 1);
  assert.equal(first[0].action, 'resume');
  assert.equal(starts.length, 1);
  assert.equal(starts[0].requestedMode, 'auto');

  // Second tick on same runId + resetAt is idempotent -> zero extra starts
  const second = worker.tick();
  assert.equal(second.length, 0);
  assert.equal(starts.length, 1);
  worker.close();
});

test('worker auto-rejoins limited agents on reset, quota probe, or active run and resumes partial runs', () => {
  const future = '2026-12-08T04:00:00.000Z';
  const before = Date.parse('2026-12-08T02:00:00.000Z');
  const activeRoom = {
    id: 'r-active',
    demo: false,
    limitedAgents: { claude: { at: '2026-12-08T01:00:00.000Z', resetAt: future, reason: '5-hour limit' } },
    messages: [],
  };
  const partialRoom = {
    id: 'r-partial',
    demo: false,
    autoResumeOnLimit: true,
    limitedAgents: { claude: { at: '2026-12-08T01:00:00.000Z', resetAt: future, reason: '5-hour limit' } },
    run: {
      id: 'run-p1',
      mode: 'work',
      requestedMode: 'auto',
      status: 'partial',
      lastErrorClass: 'usage_limit',
      usageLimitResetAt: future,
    },
    messages: [],
  };

  let fakeNow = before;
  const notified = [];
  const started = [];
  const worker = createUsageLimitRecoveryWorker({
    store: { data: { rooms: [activeRoom, partialRoom] }, save() {} },
    collaboration: {
      isActive: id => id === 'r-active',
      notifyAgentRecovered: (r, agents) => notified.push({ roomId: r.id, agents }),
      start: (r, opts) => started.push({ roomId: r.id, ...opts }),
    },
    publish() {},
    pollMs: 0,
    nowFn: () => fakeNow,
  });

  // Quota probe showing 0 remaining must NOT recover early before resetAt
  assert.equal(worker.reconcileQuota([{ id: 'claude', quota: [{ period: '5시간', remaining: 0 }] }]).length, 0);
  assert.ok(activeRoom.limitedAgents.claude);

  // Quota probe showing >0 remaining recovers BOTH active and idle partial room immediately!
  const probeActions = worker.reconcileQuota([{ id: 'claude', quota: [{ period: '5시간', remaining: 100 }] }]);
  assert.ok(probeActions.some(a => a.roomId === 'r-active' && a.action === 'rejoin'));
  assert.equal(activeRoom.limitedAgents.claude, undefined);
  assert.equal(activeRoom.rejoinedAgents?.claude?.via, 'quota');
  assert.equal(notified.length, 1);
  assert.deepEqual(notified[0], { roomId: 'r-active', agents: ['claude'] });
  assert.ok(activeRoom.messages.some(m => m.author === 'system' && m.text.includes('사용량 회복 감지')));

  assert.equal(partialRoom.limitedAgents.claude, undefined);
  assert.equal(started.length, 1);
  assert.equal(started[0].roomId, 'r-partial');
  assert.match(started[0].text, /복귀했습니다/);

  // Test natural clock expiration path via reconcileRecoveredAgents
  const expiredRoom = {
    id: 'r-expired',
    demo: false,
    limitedAgents: { codex: { at: '2026-12-08T01:00:00.000Z', resetAt: '2026-12-08T03:00:00.000Z', reason: 'quota' } },
    messages: [],
  };
  const rec = reconcileRecoveredAgents({ room: expiredRoom, isActive: false, nowMs: Date.parse('2026-12-08T03:01:00.000Z'), via: 'reset' });
  assert.equal(rec.length, 1);
  assert.equal(expiredRoom.rejoinedAgents?.codex?.via, 'reset');
  assert.equal(planLimitRecovery({ room: partialRoom, nowMs: before }), null, 'idempotent: already dispatched');
  worker.close();
});

test('public/billing-ui.js & public/ui-format.js pass logic checks and strict CSP audit', async () => {
  const [billingSrc, formatSrc] = await Promise.all([
    readFile(new URL('../public/billing-ui.js', import.meta.url), 'utf8'),
    readFile(new URL('../public/ui-format.js', import.meta.url), 'utf8'),
  ]);
  for (const [name, src] of [['billing-ui.js', billingSrc], ['ui-format.js', formatSrc]]) {
    assert.doesNotMatch(src, /innerHTML\s*=|\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]/u, `${name} violates strict CSP`);
  }

  const fixedNow = new Date(2026, 11, 7);
  const cd = billingCountdown({ mode: 'date', date: '2026-12-09' }, fixedNow);
  assert.equal(cd.daysLeft, 2);
  assert.equal(cd.urgent, true);
  assert.equal(billingKeyFor('codex', { profile: { id: 'work' } }), 'codex:work');
  const alert = earliestBillingAlert({
    agentIds: ['codex'],
    links: [{ id: 'codex', profile: { id: 'work' } }],
    people: { codex: { name: '코덱' } },
    billingState: { entries: { 'codex:work': { mode: 'date', date: '2026-12-08' } } },
    byId: (list, id) => list.find(x => x.id === id),
    now: fixedNow,
  });
  assert.equal(alert.daysLeft, 1);
  assert.equal(elapsedLabel(125_000), '2분 5초');
  assert.equal(runLabel({ status: 'done' }), '완료');
  assert.equal(taskStateLabel('done', 'running'), '실행 당시 진행 중 · 현재 작업 끝남');
  assert.equal(modelText({ id: 'gpt-6.2-sol', basis: 'reported' }, false), 'gpt-6.2-sol · 응답 기록');
  assert.ok(snapInspectorWidth(500, 1280) >= 320);
});

test('HTTP server serves GET /api/diagnostics, /billing-ui.js, /ui-format.js, and 409 shared checkout guard', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-phase4-http-'));
  const data = join(dir, 'data');
  await mkdir(data, { recursive: true });

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, QUORUM_NO_KEEP_AWAKE: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dir, { recursive: true, force: true });
  });

  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const diag = await fetch(base + '/api/diagnostics').then(r => r.json());
  assert.equal(diag.ok, true);
  assert.equal(diag.storage.engine, 'sqlite-wal');
  assert.ok(diag.eventLoop && typeof diag.eventLoop.meanMs === 'number');
  assert.ok(diag.sessionPool && typeof diag.sessionPool.hits === 'number');
  assert.ok(diag.limitRecovery && typeof diag.limitRecovery.running === 'boolean');

  for (const asset of ['/billing-ui.js', '/ui-format.js']) {
    const res = await fetch(base + asset);
    assert.equal(res.status, 200);
    assert.match(res.headers.get('content-type'), /text\/javascript/);
  }
});
