import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { chmod, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { collectDiffRailEntries } from '../public/diff-rail-ui.js';
import { collectNeedsYouItems } from '../public/needs-you-ui.js';
import { encodeClaudeProjectDir, listExternalSessions, readExternalSessionTranscript } from '../lib/session-adoption.js';
import { loadProjectContext, readWorkspaceMarkdownDocs, writeWorkspaceMarkdownDoc } from '../lib/project-memory.js';
import { addRoomAutomation, computeScheduleSlot, createAutomationScheduler, parseAutomationSchedule, toggleRoomAutomation } from '../lib/automations.js';
import { runEnvironmentDoctor } from '../lib/env-doctor.js';
import { createHangWatchdog } from '../lib/hang-watchdog.js';
import { createProviderSessionPool } from '../lib/provider-session-pool.js';
import { claudeArgs, runProvider } from '../lib/providers.js';
import { createCollaboration } from '../lib/collaboration.js';
import { openStore } from '../lib/store.js';
import { gitProjectInfo } from '../lib/project-changes.js';
import { getGitWorkflowStatus } from '../lib/git-workflow.js';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);

test('screenshot-matched diff rail renders turns as dots and git-changed turns as pills + needs-you sorting', () => {
  const room = {
    demo: false,
    messages: [
      { id: 'm1', author: 'user', text: '그냥 질문', runId: 'r1', at: '2026-12-07T01:00:00Z' },
      { id: 'm2', author: 'user', text: '코드 고쳐줘', runId: 'r2', at: '2026-12-07T02:00:00Z' },
    ],
    history: [
      { id: 'r1', status: 'done', changes: { kind: 'git', files: [] } },
      { id: 'r2', status: 'done', changes: { kind: 'git', files: [{ path: 'src/app.js', after: ' M' }] } },
    ],
  };
  const rail = collectDiffRailEntries(room, { isGit: true, branch: 'main', changedCount: 1, files: ['src/app.js'] });
  assert.equal(rail.length, 3);
  assert.equal(rail[0].hasDiff, false);
  assert.equal(rail[1].hasDiff, true);
  assert.equal(rail[2].kind, 'working-tree');
  assert.equal(rail[2].hasDiff, true);

  const inbox = collectNeedsYouItems([
    { id: 'demo', name: 'Demo', demo: true, attention: 'approval' },
    { id: 'r-rev', name: '확인방', attention: 'review' },
    { id: 'r-fail', name: '실패방', attention: 'failed' },
    { id: 'r-plan', name: '계획방', pendingPlan: true },
    { id: 'r-reply', name: '질문방', attention: 'reply' },
    { id: 'r-appr', name: '승인방', attention: 'approval' },
  ]);
  assert.deepEqual(inbox.map(i => i.id), ['r-appr', 'r-reply', 'r-plan', 'r-fail', 'r-rev']);
});

test('Antigravity agy acp adapter reuses pooled process across consecutive turns', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-agy-pool-'));
  const ws = join(dir, 'ws');
  await mkdir(ws, { recursive: true });
  const fakeAgy = join(dir, 'fake-agy');
  const countFile = join(dir, 'starts.txt');
  await writeFile(countFile, '', 'utf8');
  const script = `#!/usr/bin/env node
const fs = require('node:fs');
const readline = require('node:readline');
fs.appendFileSync(${JSON.stringify(countFile)}, '1\\n');
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', line => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: 1, agentCapabilities: { loadSession: true } } }) + '\\n');
  } else if (msg.method === 'session/new' || msg.method === 'session/load') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { sessionId: 'sess-anti-1' } }) + '\\n');
  } else if (msg.method === 'session/prompt') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: { update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: '풀링 응답 완료' } } } }) + '\\n');
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { stopReason: 'end_turn' } }) + '\\n');
  }
});
`;
  await writeFile(fakeAgy, script, 'utf8');
  await chmod(fakeAgy, 0o755);

  const prevBin = process.env.AGY_BIN;
  process.env.AGY_BIN = fakeAgy;
  const sessionPool = createProviderSessionPool({ maxEntries: 2, idleMs: 30_000 });
  t.after(async () => {
    if (prevBin === undefined) delete process.env.AGY_BIN;
    else process.env.AGY_BIN = prevBin;
    sessionPool.closeAll();
    await rm(dir, { recursive: true, force: true });
  });

  const controller = new AbortController();
  const baseOpts = {
    cwd: ws,
    signal: controller.signal,
    writable: false,
    sessionPool,
    onSession() {},
    onModel() {},
    onContext() {},
    onText() {},
    onActivity() {},
    onTrace() {},
  };

  const out1 = await runProvider('anti', {
    ...baseOpts,
    prompt: '첫 턴',
    capture: { dir: join(dir, 'captures', 'turn1'), mcp: { command: process.execPath, args: ['mcp.js'], env: { TOKEN: 't1' } } },
    browser: { dir: join(dir, 'browser', 'turn1'), mcp: { command: process.execPath, args: ['mcp.js'], env: { TOKEN: 'b1' } } },
    protocol: { mcp: { command: process.execPath, args: ['mcp.js'], env: { TOKEN: 'p1' } }, tools: ['quorum_submit_decision'] },
  });
  const out2 = await runProvider('anti', {
    ...baseOpts,
    prompt: '둘째 턴 (다른 턴 MCP 토큰/폴더)',
    session: 'sess-anti-1',
    capture: { dir: join(dir, 'captures', 'turn2'), mcp: { command: process.execPath, args: ['mcp.js'], env: { TOKEN: 't2' } } },
    browser: { dir: join(dir, 'browser', 'turn2'), mcp: { command: process.execPath, args: ['mcp.js'], env: { TOKEN: 'b2' } } },
    protocol: { mcp: { command: process.execPath, args: ['mcp.js'], env: { TOKEN: 'p2' } }, tools: ['quorum_report_result'] },
  });
  assert.match(out1, /풀링 응답 완료/);
  assert.match(out2, /풀링 응답 완료/);
  const stats = sessionPool.stats();
  assert.equal(stats.misses, 1);
  assert.equal(stats.hits, 1);
  const starts = (await readFile(countFile, 'utf8')).trim().split('\n').filter(Boolean);
  assert.equal(starts.length, 1);
});

test('external CLI session adoption scans Claude/Codex JSONL, blocks path traversal, and editable SOUL/MEMORY.md', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-orca-data-'));
  const ws = join(dir, 'project');
  const claudeRoot = join(dir, 'claude-projects');
  const codexRoot = join(dir, 'codex-sessions');
  const outsideFile = join(dir, 'secret.jsonl');
  await mkdir(join(claudeRoot, encodeClaudeProjectDir(ws)), { recursive: true });
  await mkdir(join(codexRoot, '2026', '12', '07'), { recursive: true });
  await mkdir(ws, { recursive: true });
  await writeFile(outsideFile, '{"type":"user","message":{"role":"user","content":"secret"}}\n', 'utf8');

  const claudeFile = join(claudeRoot, encodeClaudeProjectDir(ws), '11111111-1111-1111-1111-111111111111.jsonl');
  await writeFile(claudeFile, [
    JSON.stringify({ type: 'user', sessionId: '11111111-1111-1111-1111-111111111111', cwd: ws, timestamp: '2026-12-07T05:00:00Z', message: { role: 'user', content: '결제 API 리팩토링해줘' } }),
    JSON.stringify({ type: 'assistant', sessionId: '11111111-1111-1111-1111-111111111111', timestamp: '2026-12-07T05:01:00Z', message: { role: 'assistant', content: [{ type: 'text', text: 'payment.js를 정리했습니다.' }] } }),
  ].join('\n') + '\n', 'utf8');

  const codexFile = join(codexRoot, '2026', '12', '07', 'rollout-22222222-2222-2222-2222-222222222222.jsonl');
  await writeFile(codexFile, [
    JSON.stringify({ type: 'session_meta', payload: { id: '22222222-2222-2222-2222-222222222222', cwd: '/tmp/other' } }),
    JSON.stringify({ type: 'message', role: 'user', content: [{ type: 'input_text', text: 'Codex 작업 요약' }] }),
  ].join('\n') + '\n', 'utf8');

  t.after(async () => rm(dir, { recursive: true, force: true }));

  const sessions = await listExternalSessions({ workspace: ws, claudeRoot, codexRoot });
  assert.equal(sessions.length, 2);
  assert.equal(sessions[0].provider, 'claude');
  assert.equal(sessions[0].matchesWorkspace, true);

  const transcript = await readExternalSessionTranscript({ provider: 'claude', filePath: claudeFile, claudeRoot, codexRoot });
  assert.equal(transcript.sessionId, '11111111-1111-1111-1111-111111111111');
  assert.equal(transcript.messages.length, 2);
  assert.match(transcript.summaryText, /결제 API 리팩토링/);

  await assert.rejects(
    () => readExternalSessionTranscript({ provider: 'claude', filePath: outsideFile, claudeRoot, codexRoot }),
    err => err.status === 403,
  );

  await writeWorkspaceMarkdownDoc(ws, 'soul', '# Soul\n항상 근거와 테스트 결과를 함께 답한다.');
  await writeWorkspaceMarkdownDoc(ws, 'memory', '# Memory\nPostgreSQL 마이그레이션 완료.');
  const docs = await readWorkspaceMarkdownDocs(ws);
  assert.match(docs.soul.content, /항상 근거/);
  assert.match(docs.memory.content, /PostgreSQL/);
  const ctx = await loadProjectContext(ws);
  assert.match(ctx.promptText, /\.quorum\/soul\.md/);
  await assert.rejects(
    () => writeWorkspaceMarkdownDoc(ws, 'soul', 'token = sk-secret1234567890abcdef'),
    err => err.status === 400,
  );
});

test('automations schedule parsing/dedup, env doctor, and hang watchdog behave deterministically', async () => {
  assert.equal(parseAutomationSchedule('weekdays:09:00').normalized, 'weekdays:09:00');
  assert.throws(() => parseAutomationSchedule('every-2-seconds'), err => err.status === 400);

  const monday9am = new Date(2026, 11, 7, 9, 0, 0).getTime(); // 2026-12-07 is Monday
  const sunday9am = new Date(2026, 11, 6, 9, 0, 0).getTime(); // Sunday
  assert.equal(computeScheduleSlot('weekdays:09:00', sunday9am), null);
  assert.equal(computeScheduleSlot('weekdays:09:00', monday9am), '2026-12-07');

  const store = {
    data: { rooms: [{ id: 'room1', demo: false, automations: [] }] },
    saveCalls: 0,
    save() { this.saveCalls += 1; },
  };
  addRoomAutomation(store.data.rooms[0], { name: '오전 점검', schedule: 'weekdays:09:00', prompt: '/review', mode: 'discuss' });
  let triggerCount = 0;
  const scheduler = createAutomationScheduler({
    store,
    isRoomBusy: () => false,
    onTrigger() { triggerCount += 1; },
    now: () => monday9am,
  });
  await scheduler.tick();
  await scheduler.tick();
  assert.equal(triggerCount, 1);

  const autoId = store.data.rooms[0].automations[0].id;
  toggleRoomAutomation(store.data.rooms[0], autoId, false);
  assert.equal(store.data.rooms[0].automations[0].enabled, false);
  assert.throws(
    () => addRoomAutomation({ id: 'nowork', demo: false, workspace: '' }, { name: '코드', schedule: 'hourly', mode: 'work', prompt: '고쳐' }),
    err => err.status === 400,
  );

  const doctor = await runEnvironmentDoctor({
    execCommand: async bin => ({ stdout: bin === 'git' ? 'git version 2.45.0\n' : 'Logged in to github.com account example-writer\n', stderr: '' }),
  });
  assert.equal(doctor.ok, true);
  assert.ok(doctor.checks.some(c => c.id === 'gh' && c.status === 'pass'));

  let curMs = 1000;
  const events = [];
  const watchdog = createHangWatchdog({
    warnAfterMs: 500,
    stallAfterMs: 1200,
    checkIntervalMs: 0,
    now: () => curMs,
    onWarn: inc => events.push(inc.level),
    onStall: inc => events.push(inc.level),
  });
  const handle = watchdog.track('turn-1', { roomId: 'r1', agent: 'claude' });
  curMs = 1600;
  watchdog.sweep();
  curMs = 2300;
  watchdog.sweep();
  handle.finish();
  assert.deepEqual(events, ['warn', 'stall']);
  assert.equal(watchdog.stats().warnings, 1);
  assert.equal(watchdog.stats().stalls, 1);
  watchdog.close();
});

test('Phase 7 Orca UI modules follow strict CSP and server endpoints respond properly', async t => {
  for (const file of ['diff-rail-ui.js', 'needs-you-ui.js', 'orca-tools-ui.js', 'gh-account-ui.js', 'sidebar-ui.js']) {
    const src = await readFile(new URL(`../public/${file}`, import.meta.url), 'utf8');
    assert.doesNotMatch(
      src,
      /innerHTML\s*=|\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]/u,
      `public/${file} violates strict CSP`,
    );
  }

  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-git-counts-'));
  t.after(async () => rm(repoDir, { recursive: true, force: true }));
  await execFileAsync('git', ['init'], { cwd: repoDir });
  await execFileAsync('git', ['config', 'user.email', 'test@example.com'], { cwd: repoDir });
  await execFileAsync('git', ['config', 'user.name', 'Test'], { cwd: repoDir });
  await writeFile(join(repoDir, 'tracked.txt'), 'v1\n', 'utf8');
  await execFileAsync('git', ['add', 'tracked.txt'], { cwd: repoDir });
  await execFileAsync('git', ['commit', '-m', 'init'], { cwd: repoDir });
  await writeFile(join(repoDir, 'tracked.txt'), 'v2\n', 'utf8');
  await writeFile(join(repoDir, 'staged.txt'), 'new\n', 'utf8');
  await execFileAsync('git', ['add', 'staged.txt'], { cwd: repoDir });
  await writeFile(join(repoDir, 'untracked.txt'), 'u\n', 'utf8');

  const gInfo = await gitProjectInfo(repoDir);
  assert.equal(gInfo.isGit, true);
  assert.equal(gInfo.dirtyCount, 3);
  assert.equal(gInfo.changedCount, 3);
  assert.equal(gInfo.stagedCount, 1);
  assert.equal(gInfo.unstagedCount, 1);
  assert.equal(gInfo.untrackedCount, 1);
  const gWf = await getGitWorkflowStatus(repoDir);
  assert.deepEqual(gWf.staged, ['staged.txt']);
  assert.deepEqual(gWf.unstaged, ['tracked.txt']);
  assert.deepEqual(gWf.untracked, ['untracked.txt']);

  const dir = await mkdtemp(join(tmpdir(), 'quorum-phase7-srv-'));
  const data = join(dir, 'data');
  const ws = join(dir, 'ws');
  await mkdir(data, { recursive: true });
  await mkdir(ws, { recursive: true });

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, QUORUM_NO_KEEP_AWAKE: '1', QUORUM_NO_AUTOMATIONS: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dir, { recursive: true, force: true });
  });

  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  for (const asset of ['/diff-rail-ui.js', '/needs-you-ui.js', '/orca-tools-ui.js', '/gh-account-ui.js', '/sidebar-ui.js']) {
    const res = await fetch(base + asset);
    assert.equal(res.status, 200);
    assert.match(res.headers.get('content-type'), /text\/javascript/);
  }

  const room = await fetch(base + '/api/rooms', {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: 'Orca 통합 테스트', workspace: ws }),
  }).then(r => r.json());

  const mdPut = await fetch(`${base}/api/rooms/${room.id}/markdown-memory`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ kind: 'soul', content: '# Soul\n엄격히 검증한다.' }),
  });
  assert.equal(mdPut.status, 200);

  const mdGet = await fetch(`${base}/api/rooms/${room.id}/markdown-memory`).then(r => r.json());
  assert.match(mdGet.soul.content, /엄격히 검증/);

  const autoAdd = await fetch(`${base}/api/rooms/${room.id}/automations`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: '야간 점검', schedule: 'daily:23:00', mode: 'discuss', prompt: '/review 확인' }),
  });
  assert.equal(autoAdd.status, 201);
  const autoBody = await autoAdd.json();
  const toggleAuto = await fetch(`${base}/api/rooms/${room.id}/automations/toggle`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ id: autoBody.automation.id, enabled: false }),
  });
  assert.equal(toggleAuto.status, 200);
  const toggleBody = await toggleAuto.json();
  assert.equal(toggleBody.automation.enabled, false);

  const delAuto = await fetch(`${base}/api/rooms/${room.id}/automations/delete`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ id: autoBody.automation.id }),
  });
  assert.equal(delAuto.status, 200);

  const docRes = await fetch(`${base}/api/doctor?roomId=${room.id}`).then(r => r.json());
  assert.ok(Array.isArray(docRes.checks) && docRes.checks.length >= 2);
});

test('3-provider session hygiene reuses non-worktree task sessions, separates Claude system prompts, and auto-archives Codex threads', async t => {
  const newClaude = claudeArgs({ writable: true, systemPrompt: '규칙 프롬프트', sessionName: '[Quorum] 테스트' });
  assert.ok(newClaude.includes('--append-system-prompt'));
  assert.ok(newClaude.includes('--name'));
  const resumedClaude = claudeArgs({ writable: true, session: 's-1', systemPrompt: '규칙 프롬프트', sessionName: '[Quorum] 테스트' });
  assert.ok(resumedClaude.includes('--append-system-prompt'));
  assert.equal(resumedClaude.includes('--name'), false);

  const dir = await mkdtemp(join(tmpdir(), 'quorum-hygiene-'));
  const data = join(dir, 'data');
  const ws = join(dir, 'ws');
  await mkdir(data, { recursive: true });
  await mkdir(ws, { recursive: true });
  t.after(async () => rm(dir, { recursive: true, force: true }));

  const store = openStore(data);
  const room = {
    id: 'hygiene-room',
    name: '테스트 방',
    workspace: ws,
    coordinator: 'codex',
    sessions: {},
    tasks: [],
    messages: [],
    history: [],
  };
  store.data.rooms.push(room);
  store.save();

  const seenWorkSessions = [];
  let issued = 0;
  const collab = createCollaboration({
    store,
    emptyWorkspace: ws,
    publish() {},
    snapshot: async () => ({ kind: 'not-git' }),
    async provider(agent, opts) {
      if (opts.stage === 'assign') {
        return '배정합니다.\nHABLYU_TASKS [{"agent":"codex","title":"작업","instruction":"수정"}]';
      }
      if (opts.writable) seenWorkSessions.push(opts.session || null);
      opts.onSession(opts.session || `sess-${++issued}`);
      return '완료했습니다.\nHABLYU_RESULT done';
    },
  });

  collab.start(room, { text: '@코덱 첫 번째 작업', mode: 'work' });
  while (room.run?.status === 'running' || collab.isActive(room.id)) await new Promise(r => setTimeout(r, 15));
  collab.start(room, { text: '@코덱 두 번째 작업', mode: 'work' });
  while (room.run?.status === 'running' || collab.isActive(room.id)) await new Promise(r => setTimeout(r, 15));

  assert.equal(seenWorkSessions.length, 2);
  assert.equal(seenWorkSessions[0], null);
  assert.equal(seenWorkSessions[1], seenWorkSessions[1] && room.tasks[0].session);
  assert.equal(room.tasks[1].session, room.tasks[0].session);

  const fakeCodex = join(dir, 'fake-codex-archive');
  const rpcLog = join(dir, 'rpc.log');
  await writeFile(fakeCodex, `#!/usr/bin/env node
import { appendFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
const rl = createInterface({ input: process.stdin });
let archived = true;
rl.on('line', line => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  appendFileSync(${JSON.stringify(rpcLog)}, JSON.stringify({ method: msg.method, params: msg.params }) + '\\n');
  if (msg.method === 'initialize') return process.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\\n');
  if (msg.method === 'thread/start') return process.stdout.write(JSON.stringify({ id: msg.id, result: { thread: { id: 'real-t1', createdAt: 1700000000 }, model: 'gpt-5' } }) + '\\n');
  if (msg.method === 'thread/resume') {
    if (archived) return process.stdout.write(JSON.stringify({ id: msg.id, error: { code: -32600, message: 'session real-t1 is archived' } }) + '\\n');
    return process.stdout.write(JSON.stringify({ id: msg.id, result: { thread: { id: 'real-t1', createdAt: 1700000000 }, model: 'gpt-5' } }) + '\\n');
  }
  if (msg.method === 'thread/unarchive') { archived = false; return process.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\\n'); }
  if (msg.method === 'thread/name/set' || msg.method === 'thread/archive') return process.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\\n');
  if (msg.method === 'turn/start') {
    process.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\\n');
    process.stdout.write(JSON.stringify({ method: 'item/completed', params: { threadId: 'real-t1', item: { type: 'agentMessage', text: '정상 응답' } } }) + '\\n');
    process.stdout.write(JSON.stringify({ method: 'turn/completed', params: { threadId: 'real-t1', turn: { status: 'completed' } } }) + '\\n');
  }
});
`, { mode: 0o755 });
  const prevCodex = process.env.CODEX_BIN;
  process.env.CODEX_BIN = fakeCodex;
  t.after(() => {
    if (prevCodex === undefined) delete process.env.CODEX_BIN;
    else process.env.CODEX_BIN = prevCodex;
  });

  const out1 = await runProvider('codex', {
    cwd: ws,
    signal: new AbortController().signal,
    writable: false,
    prompt: '질문 1',
    systemPrompt: '역할 지침',
    sessionName: '[Quorum] 테스트 방',
    onSession() {},
    onActivity() {},
    onText() {},
  });
  const out2 = await runProvider('codex', {
    cwd: ws,
    signal: new AbortController().signal,
    writable: false,
    prompt: '질문 2',
    session: 'real-t1',
    systemPrompt: '역할 지침',
    sessionName: '[Quorum] 테스트 방',
    onSession() {},
    onActivity() {},
    onText() {},
  });
  assert.equal(out1, '정상 응답');
  assert.equal(out2, '정상 응답');

  const logEntries = (await readFile(rpcLog, 'utf8')).trim().split('\n').map(l => JSON.parse(l));
  assert.ok(logEntries.some(e => e.method === 'thread/start' && e.params?.developerInstructions === '역할 지침'));
  assert.ok(logEntries.some(e => e.method === 'thread/name/set' && e.params?.name === '[Quorum] 테스트 방'));
  assert.ok(logEntries.some(e => e.method === 'thread/unarchive' && e.params?.threadId === 'real-t1'));
  assert.ok(logEntries.filter(e => e.method === 'thread/archive').length >= 2);
});

test('parallelWorktrees가 켜진 방에서도 단일 작업(1명)은 기존 작업 세션을 재사용한다', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-wt-single-reuse-'));
  const data = join(dir, 'data');
  const ws = join(dir, 'ws');
  await mkdir(data, { recursive: true });
  await mkdir(ws, { recursive: true });
  t.after(async () => rm(dir, { recursive: true, force: true }));

  const store = openStore(data);
  const room = {
    id: 'wt-single-room',
    name: '병렬 방 단일작업',
    workspace: ws,
    coordinator: 'codex',
    parallelWorktrees: true,
    sessions: {},
    tasks: [],
    messages: [],
    history: [],
  };
  store.data.rooms.push(room);
  store.save();

  const seenWorkSessions = [];
  let issued = 0;
  const collab = createCollaboration({
    store,
    emptyWorkspace: ws,
    publish() {},
    snapshot: async () => ({ kind: 'not-git' }),
    async provider(agent, opts) {
      if (opts.writable) seenWorkSessions.push(opts.session || null);
      opts.onSession(opts.session || `wt-sess-${++issued}`);
      return '완료했습니다.\nHABLYU_RESULT done';
    },
  });

  collab.start(room, { text: '@코덱 첫 번째 단독 작업', mode: 'work' });
  while (room.run?.status === 'running' || collab.isActive(room.id)) await new Promise(r => setTimeout(r, 15));
  collab.start(room, { text: '@코덱 두 번째 단독 작업', mode: 'work' });
  while (room.run?.status === 'running' || collab.isActive(room.id)) await new Promise(r => setTimeout(r, 15));

  assert.deepEqual(seenWorkSessions, [null, 'wt-sess-1']);
  assert.equal(room.tasks.length, 2);
  assert.equal(room.tasks[1].session, 'wt-sess-1');
});

test('Antigravity read-only AGY_EMPTY recovers via follow-up prompt or fresh session retry', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-agy-empty-'));
  const ws = join(dir, 'ws');
  await mkdir(ws, { recursive: true });
  const fakeAgy = join(dir, 'fake-agy-empty');
  const logFile = join(dir, 'events.jsonl');
  const modeFile = join(dir, 'mode.txt');
  await writeFile(logFile, '', 'utf8');
  await writeFile(modeFile, 'followup', 'utf8');
  const script = `#!/usr/bin/env node
const fs = require('node:fs');
const readline = require('node:readline');
const mode = fs.readFileSync(${JSON.stringify(modeFile)}, 'utf8').trim();
let promptCount = 0;
let activeSession = '';
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', line => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: 1, agentCapabilities: { loadSession: true } } }) + '\\n');
  } else if (msg.method === 'session/new' || msg.method === 'session/load') {
    activeSession = msg.params.sessionId || 'fresh-sess-' + (fs.existsSync(${JSON.stringify(logFile)}) ? fs.readFileSync(${JSON.stringify(logFile)}, 'utf8').split('\\n').filter(Boolean).length + 1 : 1);
    fs.appendFileSync(${JSON.stringify(logFile)}, JSON.stringify({ method: msg.method, session: msg.params.sessionId || null, assigned: activeSession }) + '\\n');
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { sessionId: activeSession } }) + '\\n');
  } else if (msg.method === 'session/prompt') {
    promptCount += 1;
    fs.appendFileSync(${JSON.stringify(logFile)}, JSON.stringify({ method: 'prompt', session: activeSession, count: promptCount }) + '\\n');
    if (mode === 'followup' && promptCount === 2) {
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: { update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: '도구 없이 요약한 결론입니다.' } } } }) + '\\n');
    } else if (mode === 'fresh-retry' && activeSession !== 'stale-sess') {
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: { update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: '새 세션에서 정상 응답했습니다.' } } } }) + '\\n');
    }
    process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { stopReason: 'end_turn' } }) + '\\n');
  }
});
`;
  await writeFile(fakeAgy, script, 'utf8');
  await chmod(fakeAgy, 0o755);

  const prevBin = process.env.AGY_BIN;
  process.env.AGY_BIN = fakeAgy;
  t.after(async () => {
    if (prevBin === undefined) delete process.env.AGY_BIN;
    else process.env.AGY_BIN = prevBin;
    await rm(dir, { recursive: true, force: true });
  });

  // Case 1: Read-only in-session follow-up prompt recovers text without throwing AGY_EMPTY
  await writeFile(modeFile, 'followup', 'utf8');
  const outFollow = await runProvider('anti', {
    cwd: ws,
    signal: new AbortController().signal,
    writable: false,
    prompt: '이력서 검토해줘',
    onSession() {},
    onModel() {},
    onContext() {},
    onText() {},
    onActivity() {},
    onTrace() {},
  });
  assert.match(outFollow, /도구 없이 요약한 결론입니다/);

  // Case 2: If both initial & follow-up are empty on stale session, runProvider resets session and retries fresh
  await writeFile(logFile, '', 'utf8');
  await writeFile(modeFile, 'fresh-retry', 'utf8');
  let resetCalled = 0;
  let retryingSeen = false;
  const sessions = [];
  const outRetry = await runProvider('anti', {
    cwd: ws,
    signal: new AbortController().signal,
    writable: false,
    session: 'stale-sess',
    prompt: '이력서 다시 검토',
    onSession(s) { sessions.push(s); },
    onSessionReset() { resetCalled += 1; },
    onModel() {},
    onContext() {},
    onText() {},
    onActivity(a) { if (a === 'retrying') retryingSeen = true; },
    onTrace() {},
  });
  assert.equal(retryingSeen, true);
  assert.equal(resetCalled, 1);
  assert.match(outRetry, /새 세션에서 정상 응답했습니다/);
  const events = (await readFile(logFile, 'utf8')).trim().split('\n').map(l => JSON.parse(l));
  assert.equal(events.some(e => e.method === 'session/new' && e.session === null), true);
  assert.equal(sessions.at(-1) !== 'stale-sess', true);
});
