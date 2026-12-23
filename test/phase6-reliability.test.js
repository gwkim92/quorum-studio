// Phase 6(docs/phase6-reliability.md) 규칙 1~4: 결과의 이유, failure.kind, 실행 중 권한 요청, 검증 취소 조건.
// 실제 CLI 대신 가짜 공급자로 돌립니다. 가짜 공급자는 턴마다 발급된 토큰으로 /api/protocol을 직접 부릅니다(Claude·agy MCP 경로와 같은 길).
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import {
  extractStreamingPreview, failureKindOf, normalizeReason, parseResult, resultReasons, resultSchema,
  sanitizeVisibleReply, stripInternalTags, stripResultLine,
} from '../lib/collab-protocol.js';
import { createCollaboration } from '../lib/collaboration.js';
import { snapshotProject } from '../lib/project-changes.js';
import { openStore } from '../lib/store.js';
import { createTurnProtocolService, permissionRequestLimit } from '../lib/turn-protocol-mcp.js';
import { resolveTurnPolicy } from '../lib/turn-policy.js';
import { passedVerification } from './fixtures/verification.js';

const execFileAsync = promisify(execFile);
const until = async (fn, ms = 8000) => {
  const start = Date.now();
  while (!fn()) {
    if (Date.now() - start > ms) throw new Error('Timed out waiting');
    await new Promise(r => setTimeout(r, 10));
  }
};

async function protocolServer(t) {
  let port = 0;
  const endpoint = () => `http://127.0.0.1:${port}/api/protocol`;
  const protocol = createTurnProtocolService({ endpoint });
  const srv = createServer((req, res) => protocol.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;
  t.after(() => srv.close());
  const post = (opts, tool, args) => fetch(endpoint(), {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${opts.protocol.mcp.env.QUORUM_PROTOCOL_TOKEN}` },
    body: JSON.stringify({ tool, args }),
  }).then(async res => ({ status: res.status, ...(await res.json()) }));
  return { protocol, post };
}

async function setup(t, { provider, room: roomExtra = {}, permissionWaitMs, snapshot, workspace } = {}) {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-p6-'));
  const work = workspace || await mkdtemp(join(tmpdir(), 'quorum-p6-work-'));
  t.after(async () => {
    await rm(dir, { recursive: true, force: true });
    if (!workspace) await rm(work, { recursive: true, force: true });
  });
  const { protocol, post } = await protocolServer(t);
  const store = openStore(dir);
  const collab = createCollaboration({
    store,
    emptyWorkspace: dir,
    publish() {},
    snapshot: snapshot || (async () => ({ kind: 'not-git' })),
    protocol,
    ...(permissionWaitMs && { permissionWaitMs }),
    provider: (id, opts) => provider(id, opts, post),
  });
  const room = {
    id: 'r-p6-' + Math.random().toString(36).slice(2, 8), name: 'p6', workspace: work, demo: false, coordinator: 'codex',
    enabledAgents: ['claude', 'codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
    ...roomExtra,
  };
  store.data.rooms.push(room);
  return { collab, room, store, work };
}

const finished = (collab, room) => until(() => !collab.isActive(room.id) && room.run && room.run.status !== 'running');
const pendingCard = room => room.run?.mcpPermissions?.find(item => item.kind === 'capability');

// ── 규칙 1: reason ─────────────────────────────────────────────

test('규칙 1: resultSchema는 reason을 required에 넣은 엄격 스키마다', () => {
  assert.equal(resultSchema.additionalProperties, false);
  assert.deepEqual(Object.keys(resultSchema.properties).sort(), [...resultSchema.required].sort());
  assert.deepEqual(resultSchema.properties.reason.enum, ['none', 'permission', 'external', 'tool', 'conflict', 'other']);
  assert.deepEqual(resultReasons, resultSchema.properties.reason.enum);
});

test('규칙 1: normalizeReason은 done이면 none, blocked의 빈 값·모르는 값은 other', () => {
  assert.equal(normalizeReason('done', 'permission'), 'none');
  assert.equal(normalizeReason('blocked', 'permission'), 'permission');
  assert.equal(normalizeReason('blocked', 'PERMISSION'), 'permission');
  assert.equal(normalizeReason('blocked', 'none'), 'other');
  assert.equal(normalizeReason('blocked', undefined), 'other');
  assert.equal(normalizeReason('blocked', 'nonsense'), 'other');
});

test('규칙 1: HABLYU_RESULT 줄의 reason을 읽고 화면에서는 줄을 지운다', () => {
  assert.deepEqual(parseResult('셸이 꺼져 있습니다.\nHABLYU_RESULT blocked permission'), { visible: '셸이 꺼져 있습니다.', status: 'blocked', reason: 'permission' });
  assert.deepEqual(parseResult('막혔습니다.\nHABLYU_RESULT blocked'), { visible: '막혔습니다.', status: 'blocked', reason: 'other' });
  assert.deepEqual(parseResult('막혔습니다.\nHABLYU_RESULT blocked weird'), { visible: '막혔습니다.', status: 'blocked', reason: 'other' });
  assert.deepEqual(parseResult('끝.\nHABLYU_RESULT done'), { visible: '끝.', status: 'done', reason: 'none' });
  assert.equal(parseResult('본문\nHABLYU_RESULT blocked tool\n추가').status, 'unverified');
  assert.equal(stripResultLine('확인했습니다.\nHABLYU_RESULT blocked external'), '확인했습니다.');
  assert.equal(stripInternalTags('확인했습니다.\n**HABLYU_RESULT blocked permission**'), '확인했습니다.');
  assert.equal(sanitizeVisibleReply('답\nHABLYU_RESULT blocked conflict'), '답');
  assert.equal(extractStreamingPreview('진행 중\nHABLYU_RESULT blocked perm'), '진행 중');
  assert.equal(sanitizeVisibleReply('{"message":"구조화","status":"blocked","reason":"tool"}'), '구조화');
});

test('규칙 1: 구조화 출력(Codex)의 reason과 reason 없는 옛 JSON을 읽는다', () => {
  const codex = parseResult(JSON.stringify({ message: '서버가 안 뜹니다', status: 'blocked', reason: 'tool', brief: { goal: '', done: [], next: [], blocked: [] } }));
  assert.equal(codex.status, 'blocked');
  assert.equal(codex.reason, 'tool');
  const legacy = parseResult(JSON.stringify({ message: '옛 형식', status: 'blocked' }));
  assert.equal(legacy.reason, 'other');
  assert.equal(parseResult(JSON.stringify({ message: '완료', status: 'done', reason: 'tool' })).status, 'unverified');
});

test('규칙 1: 세 공급자(코덱 구조화 출력·클로 MCP 보고·안티 결과 줄)의 blocked 이유를 작업·메시지·실행 기록에 남긴다', async t => {
  const { collab, room } = await setup(t, {
    room: { enabledAgents: ['anti', 'claude', 'codex'] },
    async provider(id, opts, post) {
      if (opts.stage === 'assign') {
        return JSON.stringify({ message: '나눕니다', tasks: [
          { agent: 'codex', title: '코덱 작업', instruction: 'a', computerUse: false, phase: 'implement', dependsOn: [] },
          { agent: 'claude', title: '클로 작업', instruction: 'b', computerUse: false, phase: 'implement', dependsOn: [] },
          { agent: 'anti', title: '안티 작업', instruction: 'c', computerUse: false, phase: 'implement', dependsOn: [] },
        ] });
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약', brief: { goal: '', done: [], next: [], blocked: [] } });
      if (opts.stage !== 'work') return JSON.stringify({ message: '의견', questions: [] });
      assert.match(opts.prompt, /reason은 done이면 none/u);
      if (id === 'codex') {
        assert.deepEqual(opts.outputSchema.required.includes('reason'), true);
        return JSON.stringify({ message: '데몬이 뜨지 않습니다.', status: 'blocked', reason: 'tool', brief: { goal: '', done: [], next: [], blocked: [] } });
      }
      if (id === 'claude') {
        const res = await post(opts, 'quorum_report_result', { status: 'blocked', reason: 'conflict', message: '다른 변경과 겹칩니다.' });
        assert.equal(res.status, 200);
        return '다른 변경과 겹칩니다.';
      }
      return '로그인이 필요합니다.\nHABLYU_RESULT blocked external';
    },
  });
  collab.start(room, { text: '@코덱 @클로 @안티 나눠서 해줘', mode: 'work' });
  await finished(collab, room);
  const byAgent = Object.fromEntries(room.tasks.map(task => [task.agent, task]));
  assert.equal(byAgent.codex.status, 'blocked');
  assert.equal(byAgent.codex.blockedReason, 'tool');
  assert.equal(byAgent.claude.blockedReason, 'conflict');
  assert.equal(byAgent.anti.blockedReason, 'external');
  for (const task of room.tasks) {
    const mirrored = room.messages.find(item => item.taskId === task.id && item.taskStatus === 'blocked');
    assert.equal(mirrored.blockedReason, task.blockedReason);
    assert.doesNotMatch(mirrored.text, /HABLYU_RESULT/u);
  }
  const run = room.history.at(-1);
  assert.deepEqual(Object.fromEntries(run.taskResults.map(item => [room.tasks.find(task => task.id === item.id).agent, item.reason])),
    { codex: 'tool', claude: 'conflict', anti: 'external' });
});

test('규칙 1: done이 되면 blockedReason을 지우고, 실행 기록의 done 항목에는 reason을 두지 않는다', async t => {
  let calls = 0;
  const { collab, room } = await setup(t, {
    async provider(id, opts) {
      calls += 1;
      return calls === 1 ? '권한이 없습니다.\nHABLYU_RESULT blocked permission' : '끝냈습니다.\nHABLYU_RESULT done';
    },
  });
  collab.start(room, { text: '@클로 고쳐줘', mode: 'work' });
  await finished(collab, room);
  const task = room.tasks[0];
  assert.equal(task.blockedReason, 'permission');
  collab.retryTask(room, task.id);
  await finished(collab, room);
  assert.equal(task.status, 'done');
  assert.equal(task.blockedReason, undefined);
  assert.deepEqual(room.history.at(-1).taskResults, [{ id: task.id, status: 'done' }]);
});

test('규칙 1: reason이 없는 옛 기록은 고쳐 쓰지 않고 그대로 읽는다', async t => {
  const { collab, room } = await setup(t, {
    async provider() { return '완료\nHABLYU_RESULT done'; },
    room: {
      tasks: [{ id: 'old-task', agent: 'claude', title: '옛 작업', instruction: 'x', status: 'blocked', messages: [], attempts: 1, createdAt: '2026-12-01T00:00:00.000Z' }],
      messages: [{ id: 'old-msg', author: 'claude', text: '막힘', taskId: 'old-task', taskStatus: 'blocked', error: true, at: '2026-12-01T00:00:00.000Z' }],
      history: [{ id: 'old-run', mode: 'work', status: 'partial', taskIds: ['old-task'], taskResults: [{ id: 'old-task', status: 'blocked' }], startedAt: '2026-12-01T00:00:00.000Z', endedAt: '2026-12-01T00:01:00.000Z' }],
    },
  });
  const oldHistory = structuredClone(room.history);
  collab.start(room, { text: '@클로 새 작업', mode: 'work' });
  await finished(collab, room);
  assert.deepEqual(room.history[0], oldHistory[0], '옛 실행 기록은 그대로');
  assert.equal(room.tasks[0].blockedReason, undefined);
  assert.equal(room.messages[0].blockedReason, undefined);
  // 옛 blocked 작업을 완료로 닫아도 오류 없이 처리됩니다.
  collab.resolveTask(room, 'old-task');
  assert.equal(room.tasks[0].status, 'done');
});

// ── 규칙 2: failure.kind ───────────────────────────────────────

test('규칙 2: failureKindOf는 한도·시간 초과·연결을 가리고 정말 모를 때만 unknown', () => {
  assert.equal(failureKindOf({ kind: 'connection', quotaLimited: true }), 'quota');
  assert.equal(failureKindOf(Error("You've hit your 5-hour limit")), 'quota');
  assert.equal(failureKindOf(Object.assign(Error('x'), { name: 'TimeoutError' })), 'timeout');
  assert.equal(failureKindOf(Error('request timed out')), 'timeout');
  assert.equal(failureKindOf(Object.assign(Error('read'), { code: 'ECONNRESET' })), 'connection');
  assert.equal(failureKindOf({ kind: 'session', message: '' }), 'session');
  assert.equal(failureKindOf(Error('무언가 이상함')), 'unknown');
});

test('규칙 2: 사용량 한도는 quota, 시간 초과는 timeout으로 남긴다', async t => {
  const { collab, room } = await setup(t, {
    room: { enabledAgents: ['claude'] },
    async provider(id, opts) {
      if (/한도/u.test(opts.request)) throw Object.assign(Error('계정 사용 한도에 도달했습니다.'), { kind: 'quota', quotaLimited: true });
      throw Object.assign(Error('응답이 늦습니다.'), { name: 'TimeoutError' });
    },
  });
  collab.start(room, { text: '@클로 한도 확인', mode: 'discuss' });
  await finished(collab, room);
  assert.equal(room.messages.findLast(item => item.author === 'claude').failure.kind, 'quota');
  collab.start(room, { text: '@클로 오래 걸리는 일', mode: 'discuss' });
  await finished(collab, room);
  assert.equal(room.messages.findLast(item => item.author === 'claude').failure.kind, 'timeout');
});

test('규칙 2: 오류로 끝난 메시지에는 항상 failure.kind가 있다(자동 검증 실패 안내 포함)', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-p6-verify-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = openStore(dir);
  const collab = createCollaboration({
    store, emptyWorkspace: dir, publish() {},
    snapshot: async () => ({ kind: 'not-git' }),
    verifyRunner: async () => ({ ok: false, exitCode: 1, output: 'fail', timedOut: false }),
    async provider() { return '고쳤습니다.\nHABLYU_RESULT done'; },
  });
  const work = await mkdtemp(join(tmpdir(), 'quorum-p6-verify-work-'));
  t.after(() => rm(work, { recursive: true, force: true }));
  const room = { id: 'r-p6-verify', name: 'v', workspace: work, demo: false, coordinator: 'codex', enabledAgents: ['claude', 'codex'], verifyCommand: 'npm test', autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [] };
  store.data.rooms.push(room);
  collab.start(room, { text: '@클로 고쳐줘', mode: 'work' });
  await finished(collab, room);
  const errors = [...room.messages, ...room.tasks.flatMap(task => task.messages)].filter(item => item.error && !item.taskStatus);
  assert.ok(errors.length >= 1);
  for (const item of errors) assert.ok(item.failure?.kind, `failure.kind 없음: ${item.text}`);
  assert.ok(room.messages.some(item => item.author === 'system' && /자동 검증 실패/u.test(item.text) && item.failure.kind === 'unknown'));
});

// ── 규칙 3: quorum_request_permission ──────────────────────────

function permissionProvider(capability, { after = 'blocked', onCall } = {}) {
  const calls = [];
  return {
    calls,
    async provider(id, opts, post) {
      calls.push({ id, opts });
      onCall?.(calls.length, opts);
      if (calls.length === 1) {
        const res = await post(opts, 'quorum_request_permission', { capability, why: '테스트를 돌리려면 셸이 필요합니다.' });
        calls[0].reply = res;
        if (capability === 'userAction' && res.decision === 'done') return '로그인 뒤 마쳤습니다.\nHABLYU_RESULT done';
        const report = await post(opts, 'quorum_report_result', { status: after, reason: after === 'done' ? 'none' : 'other', message: '권한이 없어 멈췄습니다.' });
        assert.equal(report.status, 200);
        return '권한이 없어 멈췄습니다.';
      }
      return '이어서 끝냈습니다.\nHABLYU_RESULT done';
    },
  };
}

test('규칙 3: 이번 실행만 허용하면 같은 세션을 새 정책으로 한 번 이어 실행해 끝낸다(방 설정은 그대로)', async t => {
  const fake = permissionProvider('testShell');
  const { collab, room } = await setup(t, { provider: fake.provider });
  collab.start(room, { text: '@클로 테스트 돌려줘', mode: 'work' });
  await until(() => pendingCard(room));
  const card = pendingCard(room);
  assert.equal(card.capability, 'testShell');
  assert.equal(card.why, '테스트를 돌리려면 셸이 필요합니다.');
  assert.equal(room.run.mcpPermissions[0].taskId, room.tasks[0].id);
  collab.decideMcpPermission(room, card.id, true, false);
  await finished(collab, room);
  assert.equal(fake.calls.length, 2);
  assert.equal(fake.calls[0].reply.decision, 'once');
  assert.equal(fake.calls[0].opts.allowTestShell, false);
  assert.equal(fake.calls[1].opts.allowTestShell, true, '이어 실행은 새 정책');
  assert.match(fake.calls[1].opts.prompt, /승인했습니다/u);
  assert.ok(fake.calls[1].opts.protocol.tools.includes('quorum_request_permission'));
  const task = room.tasks[0];
  assert.equal(task.status, 'done');
  assert.equal(task.blockedReason, undefined);
  assert.equal(task.attempts, 1, '사용자가 다시 지시하지 않은 같은 시도');
  assert.equal(room.allowTestShell, undefined, '이번 실행만 허용은 방 설정을 바꾸지 않는다');
  assert.equal(room.messages.filter(item => item.author === 'user').length, 1);
  assert.equal(room.run.status, 'done');
});

test('규칙 3: 이 방에서 계속 허용만 방 설정을 바꾼다(전체 권한)', async t => {
  const fake = permissionProvider('fullAccess');
  const { collab, room } = await setup(t, { provider: fake.provider });
  collab.start(room, { text: '@클로 작업 폴더 밖 파일 고쳐줘', mode: 'work' });
  await until(() => pendingCard(room));
  collab.decideMcpPermission(room, pendingCard(room).id, true, true);
  await finished(collab, room);
  assert.equal(fake.calls[0].reply.decision, 'room');
  assert.equal(fake.calls[1].opts.fullAccess, true);
  assert.equal(room.fullAccess, true);
  assert.equal(room.tasks[0].status, 'done');
});

test('규칙 3: 거절되면 blocked·permission으로 끝나고 다시 실행하지 않는다', async t => {
  const fake = permissionProvider('testShell');
  const { collab, room } = await setup(t, { provider: fake.provider });
  collab.start(room, { text: '@클로 테스트 돌려줘', mode: 'work' });
  await until(() => pendingCard(room));
  collab.decideMcpPermission(room, pendingCard(room).id, false, false);
  await finished(collab, room);
  assert.equal(fake.calls.length, 1);
  assert.equal(fake.calls[0].reply.decision, 'denied');
  const task = room.tasks[0];
  assert.equal(task.status, 'blocked');
  assert.equal(task.blockedReason, 'permission', '에이전트가 other로 보고해도 거절이면 permission');
  assert.equal(task.blockedNeed, 'testShell');
  assert.equal(room.allowTestShell, undefined);
  const blockedMessage = room.messages.find(item => item.taskStatus === 'blocked');
  assert.equal(blockedMessage.blockedReason, 'permission');
  assert.equal(blockedMessage.failure?.kind, 'approval', '오류 표시된 막힘 메시지에도 failure.kind가 있어야 한다');
  assert.equal(blockedMessage.blockedNeed, 'testShell', '메시지에도 필요한 권한을 남겨 다시 실행한 뒤에도 이유가 보이게 한다');
  assert.match(room.brief.blocked[0], /^보류 · 클로: 테스트 명령 실행 권한이 꺼져 있음$/u, '보류는 응답 실패로 적지 않는다');
  for (const item of room.messages.filter(entry => entry.error)) assert.ok(item.failure?.kind, `failure.kind 없음: ${item.text}`);
  assert.equal(room.history.at(-1).taskResults[0].reason, 'permission');
});

test('규칙 3: 답이 없으면 기다리던 카드를 거두고 blocked·permission으로 끝낸다', async t => {
  const fake = permissionProvider('computerUse');
  const { collab, room } = await setup(t, { provider: fake.provider, permissionWaitMs: 60 });
  collab.start(room, { text: '@클로 화면 확인해줘', mode: 'work' });
  await finished(collab, room);
  assert.equal(fake.calls[0].reply.decision, 'timeout');
  assert.equal(room.run.mcpPermissions.length, 0);
  assert.equal(room.tasks[0].blockedReason, 'permission');
  assert.equal(room.computerUse, undefined);
});

test('규칙 3: 사용자 확인(userAction)은 했어요면 같은 턴에서 이어가고, 건너뛰면 external로 남는다', async t => {
  const fake = permissionProvider('userAction');
  const { collab, room } = await setup(t, { provider: fake.provider });
  collab.start(room, { text: '@클로 로그인 필요한 화면 확인', mode: 'work' });
  await until(() => pendingCard(room));
  assert.throws(() => collab.decideMcpPermission(room, pendingCard(room).id, true, true), /계속 허용할 수 없습니다/u);
  collab.decideMcpPermission(room, pendingCard(room).id, true, false);
  await finished(collab, room);
  assert.equal(fake.calls.length, 1, '했어요는 이어 실행 없이 같은 턴에서 계속');
  assert.equal(fake.calls[0].reply.decision, 'done');
  assert.equal(room.tasks[0].status, 'done');

  const skip = permissionProvider('userAction');
  const second = await setup(t, { provider: skip.provider });
  second.collab.start(second.room, { text: '@클로 로그인 필요한 화면 확인', mode: 'work' });
  await until(() => pendingCard(second.room));
  second.collab.decideMcpPermission(second.room, pendingCard(second.room).id, false, false);
  await finished(second.collab, second.room);
  assert.equal(skip.calls[0].reply.decision, 'skipped');
  assert.equal(second.room.tasks[0].blockedReason, 'external');
});

test('규칙 3: 이미 켜진 권한은 카드 없이 알려 주고, 승인 결과는 사용자의 카드 선택으로만 정해진다', async t => {
  const fake = permissionProvider('testShell', { after: 'done' });
  const { collab, room } = await setup(t, { provider: fake.provider, room: { allowTestShell: true } });
  collab.start(room, { text: '@클로 테스트 돌려줘', mode: 'work' });
  await finished(collab, room);
  assert.equal(fake.calls[0].reply.decision, 'already');
  assert.equal(room.tasks[0].status, 'done');
  assert.throws(() => collab.decideMcpPermission(room, 'nope', true), /이미 처리됐습니다/u);
});

test('규칙 3: 데모 방·읽기 턴에서는 권한 요청 도구를 열지 않고, 잘못된 입력과 턴당 횟수를 막는다', async t => {
  const demo = resolveTurnPolicy({ agent: 'claude', room: { demo: true }, writable: true });
  assert.equal(demo.protocol.tools.includes('quorum_request_permission'), false);
  const readOnly = resolveTurnPolicy({ agent: 'claude', room: {}, writable: false });
  assert.equal(readOnly.protocol.tools.includes('quorum_request_permission'), false);
  const grantOnly = resolveTurnPolicy({ agent: 'claude', room: { demo: true }, writable: true, grants: { fullAccess: true, testShell: true } });
  assert.equal(grantOnly.fullAccess, false, '데모 방에서는 승인 기록이 있어도 권한이 켜지지 않는다');
  assert.equal(grantOnly.shell.enabled, false);

  const { protocol, post } = await protocolServer(t);
  const noCallback = protocol.open({ tools: ['quorum_report_result', 'quorum_request_permission'] });
  assert.deepEqual(noCallback.tools, ['quorum_report_result'], '승인 카드를 띄울 수 없는 턴에는 열지 않는다');
  let asked = 0;
  const session = protocol.open({ tools: ['quorum_request_permission'], onRequestPermission: async () => { asked += 1; return { decision: 'denied', text: '거절' }; } });
  const opts = { protocol: { mcp: session.mcp } };
  assert.equal((await post(opts, 'quorum_request_permission', { capability: 'root', why: '이유입니다' })).status, 400);
  assert.equal((await post(opts, 'quorum_request_permission', { capability: 'testShell', why: '' })).status, 400);
  for (let i = 0; i < permissionRequestLimit; i += 1) {
    assert.equal((await post(opts, 'quorum_request_permission', { capability: 'testShell', why: '테스트가 필요합니다' })).status, 200);
  }
  assert.equal((await post(opts, 'quorum_request_permission', { capability: 'testShell', why: '테스트가 필요합니다' })).status, 429);
  assert.equal(asked, permissionRequestLimit);
  assert.deepEqual(session.snapshot().permissions.map(item => item.decision), ['denied', 'denied', 'denied']);
});

test('규칙 3: 기다리는 중에 중단하면 카드를 거두고 이어 실행하지 않는다', async t => {
  const fake = permissionProvider('testShell');
  const { collab, room } = await setup(t, { provider: fake.provider });
  collab.start(room, { text: '@클로 테스트 돌려줘', mode: 'work' });
  await until(() => pendingCard(room));
  collab.stop(room);
  await until(() => !collab.isActive(room.id));
  assert.ok(fake.calls.length <= 1);
  assert.equal((room.run.mcpPermissions || []).length, 0);
  assert.notEqual(room.tasks[0].status, 'done');
});

// ── 규칙 4: 검증 취소 조건 ─────────────────────────────────────

async function gitRepo(t) {
  const repo = await mkdtemp(join(tmpdir(), 'quorum-p6-repo-'));
  t.after(() => rm(repo, { recursive: true, force: true }));
  const git = (...args) => execFileAsync('git', args, { cwd: repo });
  await git('init', '-b', 'main');
  await git('config', 'user.name', 'Test User');
  await git('config', 'user.email', 'test@example.com');
  await writeFile(join(repo, 'README.md'), 'init\n');
  await git('add', '.');
  await git('commit', '-m', 'initial');
  return repo;
}

function waveProvider({ implement }) {
  const calls = [];
  return {
    calls,
    async provider(id, opts) {
      calls.push({ id, stage: opts.stage, prompt: opts.prompt });
      if (opts.stage === 'assign') {
        return JSON.stringify({ message: '구현 후 검증', tasks: [
          { agent: 'claude', title: '구현', instruction: '구현', computerUse: false, phase: 'implement', dependsOn: [] },
          { agent: 'codex', title: '검증', instruction: '검증', computerUse: false, phase: 'verify', dependsOn: [] },
        ] });
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약', brief: { goal: '', done: [], next: [], blocked: [] } });
      if (opts.stage === 'work' && (id === 'claude' || /인계합니다/u.test(opts.prompt))) return implement(opts);
      if (opts.stage === 'work') return passedVerification('feature', 'feature.js에서 half = true 확인');
      return JSON.stringify({ message: '의견', questions: [] });
    },
  };
}

test('규칙 3: 이번 실행만 허용은 요청한 에이전트·작업에만 적용되고 같은 실행의 다른 작업으로 번지지 않는다', async t => {
  const calls = [];
  let asked = false;
  const provider = async (id, opts, post) => {
    calls.push({ id, stage: opts.stage, opts });
    if (opts.stage === 'assign') {
      return JSON.stringify({ message: '구현 후 검증', tasks: [
        { agent: 'claude', title: '구현', instruction: '구현', computerUse: false, phase: 'implement', dependsOn: [] },
        { agent: 'codex', title: '검증', instruction: '검증', computerUse: false, phase: 'verify', dependsOn: [] },
      ] });
    }
    if (opts.stage === 'summary') return JSON.stringify({ message: '요약', brief: { goal: '', done: [], next: [], blocked: [] } });
    if (opts.stage === 'work' && id === 'claude' && !asked) {
      asked = true;
      await post(opts, 'quorum_request_permission', { capability: 'testShell', why: '테스트를 돌리려면 셸이 필요합니다.' });
      await post(opts, 'quorum_report_result', { status: 'blocked', reason: 'permission', message: '권한이 없어 멈췄습니다.' });
      return '권한이 없어 멈췄습니다.';
    }
    if (opts.taskPhase === 'verify') return passedVerification('permission', '검증 담당자의 셸 권한이 비활성 상태임을 확인');
    if (opts.stage === 'work') return '마쳤습니다.\nHABLYU_RESULT done';
    return JSON.stringify({ message: '의견', questions: [] });
  };
  const { collab, room } = await setup(t, { provider });
  collab.start(room, { text: '@클로 구현하고 @코덱 검증해', mode: 'work' });
  await until(() => pendingCard(room));
  collab.decideMcpPermission(room, pendingCard(room).id, true, false);
  await finished(collab, room);
  const claudeWork = calls.filter(item => item.id === 'claude' && item.stage === 'work');
  const codexWork = calls.filter(item => item.id === 'codex' && item.stage === 'work');
  assert.equal(claudeWork.length, 2);
  assert.equal(claudeWork[1].opts.allowTestShell, true, '요청한 작업의 이어 실행에는 승인한 권한이 적용된다');
  assert.ok(codexWork.length >= 1, '검증 작업이 실행된다');
  for (const item of codexWork) assert.equal(item.opts.allowTestShell, false, '다른 에이전트의 작업에는 번지지 않는다');
  assert.equal(room.allowTestShell, undefined);
});

test('규칙 4: 구현이 blocked인데 파일을 바꿨으면 검증을 진행하고 일부만 끝난 이유를 알려 준다', async t => {
  const repo = await gitRepo(t);
  const fake = waveProvider({
    async implement(opts) {
      await writeFile(join(opts.cwd, 'feature.js'), 'export const half = true;\n');
      return '절반 구현했습니다. 실기기가 없어 나머지는 못 했습니다.\nHABLYU_RESULT blocked external';
    },
  });
  const { collab, room } = await setup(t, { provider: fake.provider, workspace: repo, snapshot: snapshotProject });
  collab.start(room, { text: '@클로 구현하고 @코덱 검증해', mode: 'work' });
  await finished(collab, room);
  const verify = fake.calls.find(item => item.id === 'codex' && item.stage === 'work');
  assert.ok(verify, '검증 작업이 실행된다');
  assert.match(verify.prompt, /구현 작업이 다음 이유로 일부만 끝남: 클로: 외부 조건 필요/u);
  assert.equal(room.tasks.find(task => task.phase === 'verify').status, 'done');
  assert.ok(room.messages.some(item => item.author === 'system' && /일부만 끝났지만 바뀐 파일이 있어 검증을 진행/u.test(item.text)));
});

test('규칙 4: 구현이 blocked인데 바뀐 파일이 없으면 이유와 함께 검증을 보류한다', async t => {
  const repo = await gitRepo(t);
  const fake = waveProvider({ async implement() { return '셸이 없어 못 했습니다.\nHABLYU_RESULT blocked permission'; } });
  const { collab, room } = await setup(t, { provider: fake.provider, workspace: repo, snapshot: snapshotProject });
  collab.start(room, { text: '@클로 구현하고 @코덱 검증해', mode: 'work' });
  await finished(collab, room);
  assert.equal(fake.calls.some(item => item.id === 'codex' && item.stage === 'work'), false);
  const hold = room.messages.find(item => item.author === 'system' && /검증·배포 단계를 보류/u.test(item.text));
  assert.match(hold.text, /클로: 권한 필요 · 바뀐 파일 없음/u);
  assert.equal(hold.failure.kind, 'approval');
  assert.equal(room.tasks.find(task => task.phase === 'verify').status, 'stopped');
});

test('규칙 4: 구현이 error면 파일을 바꿨어도 검증을 보류하고 실패 종류를 적는다', async t => {
  const repo = await gitRepo(t);
  const fake = waveProvider({
    async implement(opts) {
      await writeFile(join(opts.cwd, 'feature.js'), 'partial\n');
      throw Object.assign(Error('응답이 늦습니다.'), { name: 'TimeoutError' });
    },
  });
  const { collab, room } = await setup(t, { provider: fake.provider, workspace: repo, snapshot: snapshotProject, room: { enabledAgents: ['claude', 'codex'] } });
  collab.start(room, { text: '@클로 구현하고 @코덱 검증해', mode: 'work' });
  await finished(collab, room);
  const hold = room.messages.find(item => item.author === 'system' && /검증·배포 단계를 보류/u.test(item.text));
  assert.ok(hold, '검증 보류 안내');
  assert.equal(hold.failure.kind, 'timeout');
  assert.match(hold.text, /시간 초과/u);
  assert.equal(fake.calls.some(item => item.id === 'codex' && item.stage === 'work' && !/인계합니다/u.test(item.prompt)), false);
});

test('규칙 3: 세 공급자 설정에 권한 요청 도구가 붙고 MCP 다리가 사용자 답을 기다려 돌려준다', async t => {
  const { spawn } = await import('node:child_process');
  const { claudeArgs, codexConfigArgs, isCaptureCall, withCaptureServer } = await import('../lib/providers.js');
  const { captureScript } = await import('../lib/screen-capture.js');
  const { protocol } = await protocolServer(t);
  let release;
  const answered = new Promise(resolve => { release = resolve; });
  const session = protocol.open({
    tools: ['quorum_report_result', 'quorum_request_permission'],
    onRequestPermission: async ({ capability }) => { await answered; return { decision: 'once', text: `${capability} 허용` }; },
  });
  const proto = { mcp: session.mcp, tools: session.tools };
  // 클로: --allowedTools, 코덱: enabled_tools와 MCP 승인 통과, 안티: ACP mcpServers env에 도구 목록.
  const cArgs = claudeArgs({ writable: true, protocol: proto });
  assert.ok(cArgs[cArgs.indexOf('--allowedTools') + 1].includes('mcp__quorum__quorum_request_permission') || cArgs.includes('mcp__quorum__quorum_request_permission'));
  const xArgs = (await codexConfigArgs({ writable: true, protocol: proto })).join(' ');
  assert.match(xArgs, /enabled_tools=\[[^\]]*"quorum_request_permission"/u);
  assert.match(xArgs, /tool_timeout_sec=960/u, '코덱 MCP 도구 제한 시간이 권한 대기(10분)보다 길다');
  assert.equal(isCaptureCall({ threadId: 't', serverName: 'quorum', _meta: { codex_approval_kind: 'mcp_tool_call', tool_name: 'quorum_request_permission' } },
    't', undefined, undefined, undefined, undefined, proto), true);
  const servers = withCaptureServer([], undefined, undefined, undefined, undefined, undefined, proto);
  assert.match(JSON.stringify(servers), /quorum_request_permission/u);

  const child = spawn(process.execPath, [captureScript], { env: { ...process.env, ...session.mcp.env }, stdio: ['pipe', 'pipe', 'pipe'] });
  t.after(() => { child.kill('SIGKILL'); });
  const pending = new Map();
  let buf = '';
  child.stdout.on('data', chunk => {
    buf += chunk.toString();
    for (let nl = buf.indexOf('\n'); nl >= 0; nl = buf.indexOf('\n')) {
      const msg = JSON.parse(buf.slice(0, nl));
      buf = buf.slice(nl + 1);
      pending.get(msg.id)?.(msg);
    }
  });
  let seq = 1;
  const rpc = (method, params) => new Promise(resolve => {
    const id = seq++;
    pending.set(id, resolve);
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
  await rpc('initialize', { protocolVersion: '2025-06-18' });
  const list = await rpc('tools/list', {});
  const def = list.result.tools.find(item => item.name === 'quorum_request_permission');
  assert.deepEqual(def.inputSchema.required, ['capability', 'why']);
  assert.deepEqual(list.result.tools.find(item => item.name === 'quorum_report_result').inputSchema.required, ['status', 'reason']);
  const call = rpc('tools/call', { name: 'quorum_request_permission', arguments: { capability: 'testShell', why: '테스트를 돌려야 합니다.' } });
  await new Promise(r => setTimeout(r, 80));
  release();
  const res = await call;
  assert.equal(res.result.isError, undefined);
  assert.equal(res.result.content[0].text, 'testShell 허용');
});

test('화면 알림: 실행이 보류로 끝나면 완료가 아니라 보류와 필요한 권한을 알린다', async t => {
  // 화면 모듈은 데스크톱 알림 여부를 document.hidden으로 정하므로 보이는 창으로 흉내 냅니다.
  const hadDocument = 'document' in globalThis;
  if (!hadDocument) {
    globalThis.document = { hidden: false };
    t.after(() => { delete globalThis.document; });
  }
  const { maybeNotify } = await import('../public/quota-ui.js');
  const toasts = [];
  const tasks = [
    { id: 't1', status: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell' },
    { id: 't2', status: 'done' },
  ];
  const previous = { id: 'r1', name: '방', run: { id: 'run1', status: 'running' }, tasks };
  const next = { id: 'r1', name: '방', run: { id: 'run1', status: 'partial', stage: '완료 · 일부 확인 필요', taskIds: ['t1', 't2'] }, tasks };
  maybeNotify(previous, next, false, { onToast: toast => toasts.push(toast) });
  assert.equal(toasts.length, 1);
  assert.equal(toasts[0].body, '이번 실행: 작업 1개 보류 · 테스트 명령 실행 권한이 꺼져 있음');
  assert.equal(toasts[0].title, '방', '앱 안 알림 제목에는 앱 이름을 붙이지 않는다');
  assert.equal(toasts[0].held, 1);
  maybeNotify(previous, { ...next, run: { ...next.run, status: 'done', stage: '완료', taskIds: ['t2'] } }, false, { onToast: toast => toasts.push(toast) });
  assert.equal(toasts[1].body, '완료', '보류가 없으면 단계 문구 그대로');
});

test('화면 다듬기: 알림은 상태 줄과 대화 사이의 한 줄로 끼어들어 대화를 덮지 않고, 입력창의 공용 앵커 이름(--composer)을 덮어쓰지 않는다', async () => {
  const { readFile } = await import('node:fs/promises');
  const css = await readFile(new URL('../public/styles.css', import.meta.url), 'utf8');
  const html = await readFile(new URL('../public/index.html', import.meta.url), 'utf8');
  // 도구·권한·gh 메뉴가 anchor(--composer …)로 자리를 잡으므로 입력창에 다른 anchor-name을 주면 안 된다.
  assert.doesNotMatch(css, /#composer \{[^}]*anchor-name/);
  assert.match(css, /\.composer \{\s*anchor-name: --composer;/);
  // Phase 6 다듬기 3차: 고정 배치(대화 위에 겹침)를 버리고 흐름 안의 한 줄로 둔다.
  const toast = css.slice(css.indexOf('.app-toast {'), css.indexOf('}', css.indexOf('.app-toast {')));
  assert.match(toast, /position: relative;/);
  assert.doesNotMatch(toast, /position: fixed/);
  assert.ok(html.indexOf('id="room-brief"') < html.indexOf('id="app-toast"') && html.indexOf('id="app-toast"') < html.indexOf('class="conversation-stage"'), '상태 줄 아래, 대화 위');
  assert.match(html, /id="app-toast-view" class="quiet-button" hidden>보기</);
});

test('화면 다듬기: 보류가 여러 개면 채움 복구 버튼은 가장 최근 보류 하나에만, 작업 패널은 보류를 따로 센다', async () => {
  const { readFile } = await import('node:fs/promises');
  const app = await readFile(new URL('../public/app.js', import.meta.url), 'utf8');
  assert.match(app, /const latestHeldId = entries\.findLast\(/);
  assert.match(app, /feedTaskId, entry\.id === latestHeldId\);/);
  assert.match(app, /enableRetryButton\(task, 'task-enable-retry', task\.id === latestHeldTaskId\)/);
  assert.match(app, /const isHeldTask = task => plan \? steps\.get\(task\.id\)\?\.attention : task\.status === 'blocked';/);
  assert.match(app, /const isActiveTask = task => task\.status !== 'done' && !isHeldTask\(task\);/);
  assert.match(app, /if \(taskFilter === 'held'\) return isHeldTask\(task\);/);
});

test('사이드바: 확인 필요의 까닭이 보류 작업이면 보류 수를 요약에 싣는다', async () => {
  const { roomHeldCount } = await import('../lib/room-brief.js');
  const tasks = [{ id: 't1', status: 'done' }, { id: 't2', status: 'blocked' }];
  assert.equal(roomHeldCount({ tasks, run: { id: 'r', status: 'partial', stage: '완료 · 일부 확인 필요', taskIds: ['t1', 't2'] } }), 1);
  assert.equal(roomHeldCount({ tasks, run: { id: 'r', status: 'running', taskIds: ['t1', 't2'] } }), 0, '진행 중이면 세지 않는다');
  assert.equal(roomHeldCount({ tasks: [{ id: 't1', status: 'error' }], run: { id: 'r', status: 'partial', taskIds: ['t1'] } }), 0, '실패가 먼저');
  const { collectNeedsYouItems } = await import('../public/needs-you-ui.js');
  const kinds = rooms => collectNeedsYouItems(rooms).map(item => item.kind);
  assert.deepEqual(kinds([{ id: 'a', name: '방', attention: 'review', held: 1 }]), ['blocked'], '줄의 상태도 보류다');
  assert.equal(kinds([{ id: 'b', name: '방', attention: 'review' }]).length, 1);
});

test('화면 다듬기: 작업 목록은 모든 항목의 버튼을 본문 아래 줄에 둔다', async () => {
  const { readFile } = await import('node:fs/promises');
  const app = await readFile(new URL('../public/app.js', import.meta.url), 'utf8');
  const render = app.slice(app.indexOf('function renderTasks()'), app.indexOf('function approvalTraceHistory'));
  assert.match(render, /actions\.append\(followup\);\n    li\.append\(row, actions\);/);
  assert.doesNotMatch(render, /li\.append\(row, followup\)/);
});

test('화면 다듬기: 좁은 화면의 권한·gh 계정 메뉴 시트 규칙은 기본 규칙보다 뒤에 있어 화면 밖으로 나가지 않는다', async () => {
  const { readFile } = await import('node:fs/promises');
  const css = await readFile(new URL('../public/styles.css', import.meta.url), 'utf8');
  const base = css.indexOf('.gh-account-menu:popover-open {\n  position: fixed;');
  const sheet = css.indexOf('.permission-menu:popover-open,\n  .gh-account-menu:popover-open {\n    inset: auto 10px calc(10px + env(safe-area-inset-bottom, 0px));');
  assert.ok(base > 0 && sheet > base, '시트 규칙이 기본 규칙 뒤에 있어야 390px에서 덮어쓴다');
  assert.equal(css.indexOf(css.slice(sheet, sheet + 60)), sheet, '시트 규칙은 한 곳에만 둔다');
});

// 권한 승인 범위: '이번 실행만 허용'은 이어 실행 턴(과 이번 실행의 같은 에이전트·작업)에만 적용되고, 저장되는 작업 기록이나
// 다음 실행으로 남지 않는다. '이 방에서 계속 허용'은 방 설정으로만 이어진다.
function heldAgainProvider(capability, { continuation = 'blocked', throwOnContinue = false } = {}) {
  const calls = [];
  return {
    calls,
    async provider(id, opts, post) {
      calls.push({ id, opts });
      if (calls.length === 1) {
        calls[0].reply = await post(opts, 'quorum_request_permission', { capability, why: '확인하려면 이 권한이 필요합니다.' });
        await post(opts, 'quorum_report_result', { status: 'blocked', reason: 'permission', message: '권한이 없어 멈췄습니다.' });
        return '권한이 없어 멈췄습니다.';
      }
      if (calls.length === 2 && throwOnContinue) throw new Error('이어 실행 중 오류');
      if (calls.length === 2 && continuation === 'blocked') {
        await post(opts, 'quorum_report_result', { status: 'blocked', reason: 'external', message: '외부 서비스가 응답하지 않아 멈췄습니다.' });
        return '외부 서비스가 응답하지 않아 멈췄습니다.';
      }
      return '마쳤습니다.\nHABLYU_RESULT done';
    },
  };
}

test('권한 범위: 이번 실행만 허용한 컴퓨터 사용은 작업 기록에 남지 않아, 다시 실행할 때 승인 없이 켜지지 않는다', async t => {
  const fake = heldAgainProvider('computerUse');
  const { collab, room } = await setup(t, { provider: fake.provider });
  collab.start(room, { text: '@클로 화면 확인해줘', mode: 'work' });
  await until(() => pendingCard(room));
  collab.decideMcpPermission(room, pendingCard(room).id, true, false);
  await finished(collab, room);
  assert.equal(fake.calls[0].reply.decision, 'once');
  assert.equal(fake.calls[0].opts.computerUse, false);
  assert.equal(fake.calls[1].opts.computerUse, true, '이어 실행 턴에는 승인한 컴퓨터 사용이 적용된다');
  const task = room.tasks[0];
  assert.equal(task.status, 'blocked');
  assert.notEqual(task.computerUse, true, '이번 실행만 허용은 저장되는 작업 기록을 바꾸지 않는다');
  assert.equal(room.computerUse, undefined);
  collab.retryTask(room, task.id);
  await finished(collab, room);
  assert.equal(fake.calls.length, 3);
  assert.equal(fake.calls[2].opts.computerUse, false, '다시 실행하면 승인 없이 컴퓨터 사용이 켜지지 않는다');
  assert.notEqual(task.computerUse, true);
});

test('권한 범위: 이 방에서 계속 허용한 컴퓨터 사용은 방 설정으로 다음 실행에도 이어지고, 작업 기록은 바꾸지 않는다', async t => {
  const fake = heldAgainProvider('computerUse');
  const { collab, room } = await setup(t, { provider: fake.provider });
  collab.start(room, { text: '@클로 화면 확인해줘', mode: 'work' });
  await until(() => pendingCard(room));
  collab.decideMcpPermission(room, pendingCard(room).id, true, true);
  await finished(collab, room);
  assert.equal(fake.calls[0].reply.decision, 'room');
  assert.equal(fake.calls[1].opts.computerUse, true);
  assert.equal(room.computerUse, true, '방 설정이 켜진다');
  const task = room.tasks[0];
  assert.notEqual(task.computerUse, true, '방 설정만으로 충분하므로 작업 기록은 건드리지 않는다');
  collab.retryTask(room, task.id);
  await finished(collab, room);
  assert.equal(fake.calls[2].opts.computerUse, true, '방 설정이 켜져 있으면 다시 실행에도 그대로 켜진다');
});

test('권한 범위: 이번 실행만 허용한 테스트 명령·전체 권한은 실행이 끝나거나 오류로 끝나면 다음 실행에 남지 않는다', async t => {
  for (const [capability, option] of [['testShell', 'allowTestShell'], ['fullAccess', 'fullAccess']]) {
    for (const throwOnContinue of [false, true]) {
      const fake = heldAgainProvider(capability, { throwOnContinue });
      const { collab, room, store } = await setup(t, { provider: fake.provider });
      collab.start(room, { text: '@클로 테스트 돌려줘', mode: 'work' });
      await until(() => pendingCard(room));
      collab.decideMcpPermission(room, pendingCard(room).id, true, false);
      await finished(collab, room);
      assert.equal(fake.calls[0].opts[option], false, `${capability}: 첫 턴은 권한 없음`);
      assert.equal(fake.calls[1].opts[option], true, `${capability}: 이어 실행에만 적용`);
      assert.equal(room[option], undefined, `${capability}: 방 설정은 그대로`);
      // 서버를 다시 켜도 남을 곳이 없도록, 저장되는 방·작업 기록 어디에도 승인 상태를 적지 않는다.
      const saved = JSON.stringify(store.data.rooms.find(item => item.id === room.id));
      assert.doesNotMatch(saved, /"(allowTestShell|fullAccess|computerUse|grants)":true/u, `${capability}: 저장 기록에 승인이 남지 않는다`);
      const task = room.tasks[0];
      assert.ok(['blocked', 'error'].includes(task.status), `${capability}: 다시 실행할 수 있는 상태(${task.status})`);
      collab.retryTask(room, task.id);
      await finished(collab, room);
      assert.equal(fake.calls.at(-1).opts[option], false, `${capability}${throwOnContinue ? '(오류로 끝남)' : ''}: 다음 실행에는 승인 없이 켜지지 않는다`);
    }
  }
});
