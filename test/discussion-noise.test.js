// Phase 4 4단계 "논의 소음 줄이기": 메시지의 실행 id(runId), 참여자 의견 메시지(opinion), 프로젝트 폴더 나중에 붙이기.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import test from 'node:test';
import { openStore } from '../lib/store.js';
import { canAttachWorkspace, createCollaboration } from '../lib/collaboration.js';
import { opinionGroups } from '../public/feed-groups.js';

async function until(check) {
  for (let i = 0; i < 150; i++) {
    if (check()) return;
    await wait(30);
  }
  assert.fail('Run did not settle in time');
}

async function sandbox(t) {
  const directory = await mkdtemp(join(tmpdir(), 'hablyu-noise-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  return { store: openStore(directory), emptyWorkspace: directory, directory };
}

function liveRoom(store, id, workspace = '/example') {
  const room = { id, name: id, workspace, demo: false, sessions: {}, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  return room;
}

const kindError = (kind, text = '실패') => Object.assign(Error(text), { kind });

// ── A. runId ─────────────────────────────────────────────────────

test('실행에서 만든 사용자·진행자·의견·시스템 메시지에 그 실행의 runId가 붙는다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'run-ids');
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    if (options.stage === 'consult') {
      if (agent === 'anti') throw kindError('connection', '로그인이 필요합니다.');
      return '클로 의견입니다.';
    }
    if (options.stage === 'coordinate' && !options.prompt.includes('받은 의견')) {
      return JSON.stringify({ message: '두 사람에게 확인하겠습니다.', questions: [], questionOptions: [],
        consultations: [{ agent: 'anti', question: '화면' }, { agent: 'claude', question: '테스트' }] });
    }
    throw kindError('empty', '빈 응답');
  } });
  const runId = app.start(room, { text: '배포 전에 셋이서 검토해 줘', mode: 'discuss' });
  await until(() => room.run.status !== 'running');
  assert(room.messages.every(item => item.runId === runId));
  assert.deepEqual(room.messages.map(item => item.author), ['user', 'codex', ...room.messages.slice(2, 4).map(item => item.author), 'codex', 'system']);
  assert.deepEqual(room.messages.slice(2, 4).map(item => item.author).sort(), ['anti', 'claude'], '의견은 끝난 순서대로 남는다');
  const failedOpinion = room.messages.find(item => item.author === 'anti');
  const okOpinion = room.messages.find(item => item.author === 'claude');
  const failedLead = room.messages.at(-2);
  assert.equal(okOpinion.opinion, true);
  assert.equal(okOpinion.text, '클로 의견입니다.');
  assert.equal(failedOpinion.opinion, true);
  assert.equal(failedOpinion.error, true);
  assert.deepEqual(failedOpinion.failure, { kind: 'connection', retryable: false }, '의견 하나만 다시 돌리는 경로는 없다');
  assert.equal(failedLead.opinion, undefined);
  assert.equal(failedLead.failure.retryable, true, '진행자 결론 실패는 3단계처럼 다시 시도할 수 있다');
  assert.equal(room.messages[1].opinion, undefined, '진행자 중간 메시지는 의견이 아니다');
});

test('작업 실행의 하위 작업 대화와 공용 채팅에 복사한 결과, 계획 선택 시스템 메시지에도 runId가 붙는다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'task-run-ids');
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    if (options.stage === 'assign') {
      return JSON.stringify({ message: '나눴습니다.', tasks: [{ agent: 'claude', title: '문서', instruction: '문서 보완' }] });
    }
    return '완료했습니다.\nHABLYU_RESULT done';
  } });
  const planRun = app.start(room, { text: '문서를 보완할 계획을 세워 줘', mode: 'plan' });
  await until(() => room.run.status === 'done');
  assert(room.messages.every(item => item.runId === planRun));
  const workRun = app.approvePlan(room, { planId: room.plan.id, tasks: [{ id: room.plan.tasks[0].id, instruction: '문서 보완' }] });
  await until(() => room.run.id === workRun && room.run.status === 'done');
  const fromWork = room.messages.filter(item => item.runId === workRun);
  assert.deepEqual(fromWork.map(item => [item.author, Boolean(item.taskId)]), [['system', false], ['claude', true]]);
  const [task] = room.tasks;
  assert(task.messages.length > 0);
  assert(task.messages.every(item => item.runId === workRun), '하위 작업 대화의 메시지에도 남는다');

  const followRun = app.start(room, { text: '표도 정리해 줘', mode: 'work', taskId: task.id });
  await until(() => room.run.id === followRun && room.run.status === 'done');
  assert.deepEqual(task.messages.slice(-2).map(item => [item.author, item.runId === followRun]), [['user', true], ['claude', true]]);
  assert.equal(room.messages.at(-1).runId, followRun, '공용 채팅에 복사한 하위 작업 결과');
  assert.equal(room.messages.at(-1).taskId, task.id);
});

test('runId가 없는 예전 메시지는 그대로 열리고, 다시 시도는 runId가 있으면 그것으로 실행을 찾는다', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'hablyu-noise-legacy-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const legacy = { id: 'legacy', name: '예전 방', workspace: '', sessions: { codex: 'old-session' }, tasks: [], messages: [
    { id: 'u', author: 'user', text: '예전 요청', at: '2026-11-01T00:00:00.000Z' },
    { id: 'a', author: 'anti', text: '예전 의견', at: '2026-11-01T00:00:01.000Z' },
  ], run: { id: 'run-old', mode: 'discuss', status: 'done', startedAt: '2026-11-01T00:00:00.000Z', endedAt: '2026-11-01T00:00:02.000Z', agents: {} } };
  const tagged = { id: 'tagged', name: '새 방', workspace: '', sessions: {}, tasks: [], messages: [
    { id: 'u2', author: 'user', text: '요청', at: '2026-11-02T00:00:00.000Z', runId: 'run-new' },
    // 시계가 어긋나 시간 범위 밖에 찍혀도 runId로 같은 실행을 찾는다.
    { id: 'f2', author: 'codex', text: '실패', error: true, failure: { kind: 'empty', retryable: true }, at: '2026-11-02T00:00:09.000Z', runId: 'run-new' },
  ], run: { id: 'run-new', mode: 'discuss', status: 'error', startedAt: '2026-11-02T00:00:00.000Z', endedAt: '2026-11-02T00:00:05.000Z', agents: {} } };
  const untagged = structuredClone(tagged);
  untagged.id = 'untagged';
  for (const item of untagged.messages) delete item.runId;
  writeFileSync(join(dir, 'rooms.json'), JSON.stringify({ rooms: [legacy, tagged, untagged] }));
  const store = openStore(dir);
  const reopened = store.data.rooms[0];
  assert.deepEqual(reopened.messages, legacy.messages, '저장 형식을 바꾸지 않는다');
  assert.deepEqual(reopened.sessions, { codex: 'old-session' });
  assert.equal(reopened.previousSessions, undefined);

  const app = createCollaboration({ store, emptyWorkspace: dir, publish() {}, async provider() { return '다시 답했습니다.'; } });
  assert.equal(app.retryTarget(store.data.rooms[1], 'f2').run.id, 'run-new');
  assert.throws(() => app.retryTarget(store.data.rooms[2], 'f2'), error => error.status === 409, 'runId가 없으면 지금처럼 시간 범위로 찾는다');
});

test('재시작으로 중단된 실행의 안내 메시지에도 runId가 붙는다', t => {
  const dir = mkdtempSync(join(tmpdir(), 'hablyu-noise-restart-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(join(dir, 'rooms.json'), JSON.stringify({ rooms: [{
    id: 'r', name: '방', workspace: '', sessions: {}, tasks: [],
    messages: [{ id: 'u', author: 'user', text: '요청', at: '2026-11-01T00:00:00.000Z', runId: 'run-x' }],
    run: { id: 'run-x', status: 'running', mode: 'discuss', stage: '답변 받는 중', agents: {}, startedAt: '2026-11-01T00:00:00.000Z' },
  }] }));
  const room = openStore(dir).data.rooms[0];
  assert.equal(room.messages.at(-1).author, 'system');
  assert.equal(room.messages.at(-1).runId, 'run-x');
});

// ── B. 참여자 의견 메시지 ─────────────────────────────────────────

test('의견 메시지는 끝난 뒤에만 공용 채팅에 남고, 다음 턴의 직전 대화에는 넣지 않으며, 중단한 의견은 남기지 않는다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'opinions');
  const prompts = [];
  let hold;
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    prompts.push({ agent, stage: options.stage, prompt: options.prompt });
    if (options.stage === 'consult') {
      options.onText('작성 중인 비공개 의견');
      if (hold) await new Promise((resolve, reject) => options.signal.addEventListener('abort', () => reject(Error('stop')), { once: true }));
      return '클로가 확인한 의견';
    }
    return JSON.stringify({ message: '결론입니다.', questions: [], questionOptions: [], consultations: [] });
  } });
  app.start(room, { text: '@코덱 @클로 의견을 나눠 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  const opinion = room.messages.find(item => item.opinion);
  assert.equal(opinion.text, '클로가 확인한 의견');
  assert.equal(opinion.pending, false);
  assert.equal(opinion.relayed, true, '숨은 의견 턴에서 온 의견은 relayed로 구분한다');
  assert(!JSON.stringify(room.messages).includes('작성 중인 비공개 의견'));

  prompts.length = 0;
  app.start(room, { text: '@코덱 한 줄로 정리해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  const context = prompts[0].prompt.split('\n').find(line => line.startsWith('관련 직전 대화'));
  assert.match(context, /결론입니다/);
  assert.doesNotMatch(context, /클로가 확인한 의견/, '의견은 진행자에게 따로 전달하므로 직전 대화에서 뺀다');

  hold = true;
  const count = room.messages.length;
  app.start(room, { text: '@코덱 @클로 다시 의견을 나눠 줘', mode: 'discuss' });
  await until(() => room.run.progress?.claude?.kind === 'replying' || room.run.progress?.claude?.kind === 'connecting');
  await wait(50);
  app.stop(room);
  await until(() => room.run.status === 'stopped');
  assert.equal(room.messages.length, count + 1, '사용자 메시지만 남고 중단한 의견은 남기지 않는다');
});

test('협업 작업의 참여자 의견도 배정 결론 앞의 의견 메시지로 남는다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'team-opinions');
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    if (options.stage === 'consult') return JSON.stringify({ message: agent + ' 의견', questions: [] });
    return JSON.stringify({ message: '범위가 정해지면 진행합니다.', tasks: [], questions: ['영문도 바꿀까요?'], questionOptions: [] });
  } });
  const runId = app.start(room, { text: '버튼 문구를 고쳐 줘', mode: 'team' });
  await until(() => room.run.status === 'done');
  assert(room.messages.every(item => item.runId === runId));
  assert.deepEqual(room.messages.map(item => [item.author === 'user' ? 'user' : item.opinion ? 'opinion' : item.coordinator ? 'lead' : 'other']),
    [['user'], ['opinion'], ['opinion'], ['lead']]);
  assert.deepEqual(room.messages.filter(item => item.opinion).map(item => item.author).sort(), ['anti', 'claude']);
});

test('계획 모드에서 여러 명을 부르면 첫 의견(propose)은 처음부터 보이는 의견 메시지이고, 배정 메시지가 결론이 되며, 다음 턴 문맥에 남는다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'plan-opinions');
  const prompts = [];
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    prompts.push({ agent, stage: options.stage, prompt: options.prompt });
    if (options.stage === 'propose') {
      options.onText(agent + ' 작성 중');
      await gate;
      return agent + ' 첫 의견입니다.';
    }
    if (options.stage === 'assign') {
      return JSON.stringify({ message: '셋이 나눠 맡습니다.', tasks: [{ agent: 'claude', title: '문서', instruction: '문서 보완' }] });
    }
    return JSON.stringify({ message: '한 줄 정리입니다.', questions: [], questionOptions: [], consultations: [] });
  } });
  const runId = app.start(room, { text: '@안티 @클로 @코덱 문서 보완 계획을 세워 줘', mode: 'plan' });
  await until(() => room.messages.filter(item => item.opinion && item.pending).length === 3);
  const streaming = room.messages.filter(item => item.opinion);
  assert(streaming.every(item => item.runId === runId && item.relayed === undefined), '진행 중에도 공용 채팅에 보이는 의견 메시지다');
  assert.equal(opinionGroups(room.messages, { activeRunId: runId }).groups.get(runId).defaultOpen, true, '진행 중에는 펼친다');
  release();
  await until(() => room.run.status === 'done');

  assert(room.messages.every(item => item.runId === runId));
  assert.deepEqual(room.messages.map(item => [item.author === 'user' ? 'user' : item.opinion ? 'opinion' : item.coordinator ? 'lead' : 'other']),
    [['user'], ['opinion'], ['opinion'], ['opinion'], ['lead']]);
  assert.deepEqual(room.messages.filter(item => item.opinion).map(item => item.author).sort(), ['anti', 'claude', 'codex']);
  assert.equal(room.messages.at(-1).text, '셋이 나눠 맡습니다.');
  const layout = opinionGroups(room.messages);
  assert.deepEqual(layout.units.map(unit => unit.kind === 'group' ? 'group' : room.messages[unit.index].author),
    ['user', 'group', room.messages.at(-1).author], '첫 의견은 배정 메시지 바로 앞에 접힌다');
  assert.equal(layout.groups.get(runId).defaultOpen, false);

  prompts.length = 0;
  app.start(room, { text: '@코덱 한 줄로 정리해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  const context = prompts[0].prompt.split('\n').find(line => line.startsWith('관련 직전 대화'));
  assert.match(context, /"speaker":"안티","message":"anti 첫 의견입니다\."/,'처음부터 공개된 첫 의견은 지금처럼 다음 턴 문맥에 들어간다');
  assert.match(context, /셋이 나눠 맡습니다/);
});

test('작업 모드에서 배정이 끝나면 하위 작업이 진행 중이어도 첫 의견을 접고, 배정이 실패하면 묶지 않는다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'work-opinions');
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  let failAssign = false;
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    if (options.stage === 'propose') {
      if (failAssign && agent === 'anti') throw kindError('connection', '로그인이 필요합니다.');
      return agent + ' 첫 의견';
    }
    if (options.stage === 'assign') {
      if (failAssign) throw kindError('empty', '빈 응답');
      return JSON.stringify({ message: '클로가 맡습니다.', tasks: [{ agent: 'claude', title: '문서', instruction: '문서 보완' }] });
    }
    await gate;
    return '완료했습니다.\nHABLYU_RESULT done';
  } });
  const runId = app.start(room, { text: '@안티 @클로 @코덱 문서를 보완해 줘', mode: 'work' });
  await until(() => room.tasks[0]?.status === 'running');
  const lead = room.messages.find(item => item.coordinator);
  assert.equal(lead.pending, false);
  assert.equal(room.run.status, 'running');
  const midRun = opinionGroups(room.messages, { activeRunId: runId }).groups.get(runId);
  assert.equal(midRun.total, 3);
  assert.equal(midRun.defaultOpen, false, '배정이 나오면 실행이 이어져도 접는다');
  release();
  await until(() => room.run.status === 'done');
  assert.equal(opinionGroups(room.messages).groups.get(runId).defaultOpen, false);

  failAssign = true;
  const failedRun = app.start(room, { text: '@안티 @클로 @코덱 표도 고쳐 줘', mode: 'work' });
  await until(() => room.run.id === failedRun && room.run.status !== 'running');
  const fromFailed = room.messages.filter(item => item.runId === failedRun);
  const failedLead = fromFailed.find(item => item.coordinator);
  assert.equal(failedLead.error, true);
  assert.equal(fromFailed.filter(item => item.opinion).length, 3);
  assert.equal(opinionGroups(room.messages).groups.has(failedRun), false, '배정이 실패하면 첫 의견을 접지 않는다');
  const failedProposal = fromFailed.find(item => item.opinion && item.error);
  assert.equal(failedProposal.author, 'anti');
  assert.equal(failedProposal.failure.retryable, true, '하위 작업을 만들지 않은 실행의 첫 의견 실패는 3단계처럼 다시 시도할 수 있다');
});

test('배정 응답 형식을 읽지 못한 실행은 배정 메시지에 unparsed를 남기고 첫 의견을 접지 않는다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'unparsed-assign');
  let readable = false;
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    if (options.stage === 'propose') return agent + ' 첫 의견';
    if (options.stage === 'assign') {
      return readable ? JSON.stringify({ message: '클로가 맡습니다.', tasks: [{ agent: 'claude', title: '표', instruction: '표 보완' }] })
        : '배정은 이렇게 하면 좋겠습니다. 클로가 문서를 맡습니다.';
    }
    return JSON.stringify({ message: '정리', questions: [], questionOptions: [], consultations: [] });
  } });
  const runId = app.start(room, { text: '@안티 @클로 @코덱 문서 보완 계획을 세워 줘', mode: 'plan' });
  await until(() => room.run.status !== 'running');
  const fromRun = room.messages.filter(item => item.runId === runId);
  const lead = fromRun.find(item => item.coordinator);
  assert.equal(lead.unparsed, true, '형식을 읽지 못한 배정 메시지에 표시가 남는다');
  assert.equal(lead.error, undefined, '오류 메시지로 바꾸지는 않는다');
  assert.equal(fromRun.filter(item => item.opinion).length, 3);
  assert.equal(opinionGroups(room.messages).groups.has(runId), false, '결론으로 보지 않으므로 첫 의견이 펼쳐진 채 남는다');
  assert.match(fromRun.at(-1).text, /담당 배정을 읽지 못했습니다/);

  readable = true;
  const validRun = app.start(room, { text: '@안티 @클로 @코덱 표 보완 계획도 세워 줘', mode: 'plan' });
  await until(() => room.run.id === validRun && room.run.status !== 'running');
  assert.equal(room.messages.filter(item => item.runId === validRun).find(item => item.coordinator).unparsed, undefined,
    '읽을 수 있는 배정에는 표시를 남기지 않는다');
});

// ── C. 프로젝트 폴더 나중에 붙이기 ──────────────────────────────────

test('폴더 없이 대화한 방에 폴더를 붙이면 공용 세션을 previousSessions로 옮기고 메시지·brief는 그대로 둔다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'attach', '');
  room.sessions = { codex: 'codex-session-1', claude: 'claude-session-1' };
  room.contexts = { codex: { used: 10, limit: 100 } };
  room.messages.push({ id: 'u', author: 'user', text: '아이디어를 정리해 줘', at: '2026-11-01T00:00:00.000Z' });
  room.brief = { goal: '아이디어 정리', done: ['초안'], next: [], blocked: [], updatedAt: '2026-11-01T00:00:00.000Z', runId: 'r' };
  const messages = structuredClone(room.messages);
  const brief = structuredClone(room.brief);
  const published = [];
  const app = createCollaboration({ ...args, publish(current) { published.push(current.id); }, async provider() { return '답'; } });
  assert.equal(canAttachWorkspace(room), true);
  const settings = { name: room.name, workspace: '/projects/idea', notes: '' };
  assert.throws(() => app.saveSettings(room, settings), error => error.status === 409 && /새 세션/.test(error.message), '확인 값이 없으면 거절');
  assert.equal(room.workspace, '');
  assert.deepEqual(room.sessions, { codex: 'codex-session-1', claude: 'claude-session-1' });

  app.saveSettings(room, { ...settings, confirmNewSessions: true });
  assert.equal(room.workspace, '/projects/idea');
  assert.deepEqual(room.sessions, {});
  assert.deepEqual(room.contexts, {}, '이전 세션의 컨텍스트 사용량은 새 세션에 맞지 않아 비운다');
  assert.equal(room.previousSessions.length, 1);
  assert.deepEqual(room.previousSessions[0].sessions, { codex: 'codex-session-1', claude: 'claude-session-1' }, '세션 ID는 지우거나 바꾸지 않는다');
  assert.equal(room.previousSessions[0].workspace, '');
  assert(Number.isFinite(Date.parse(room.previousSessions[0].at)));
  assert.deepEqual(room.messages, messages);
  assert.deepEqual(room.brief, brief);
  assert.deepEqual(published, [room.id]);

  // 붙인 뒤에는 지금 규칙 그대로 바꿀 수 없다.
  assert.throws(() => app.saveSettings(room, { ...settings, workspace: '/projects/other', confirmNewSessions: true }), error => error.status === 409);
  // reset-session은 previousSessions를 건드리지 않는다.
  room.sessions = { codex: 'codex-session-2' };
  app.resetSession(room, { agent: 'all' });
  assert.deepEqual(room.previousSessions[0].sessions, { codex: 'codex-session-1', claude: 'claude-session-1' });

  // 저장 후 다시 열어도 남는다.
  const reopened = openStore(args.directory).data.rooms.find(item => item.id === room.id);
  assert.deepEqual(reopened.previousSessions, room.previousSessions);
  assert.equal(reopened.workspace, '/projects/idea');
});

test('폴더 붙이기는 실행 중·데모 방에서 거절하고, 대화 없는 방은 previousSessions 없이 지금처럼 바꾼다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'attach-running', '');
  let release;
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    await new Promise(resolve => { release = resolve; options.signal.addEventListener('abort', resolve, { once: true }); });
    return '답';
  } });
  app.start(room, { text: '@코덱 생각을 정리해 줘', mode: 'discuss' });
  await until(() => typeof release === 'function');
  assert.throws(() => app.saveSettings(room, { name: room.name, workspace: '/projects/x', notes: '', confirmNewSessions: true }), error => error.status === 409);
  release();
  await until(() => room.run.status === 'done');

  const demo = args.store.data.rooms.find(item => item.demo);
  assert.equal(canAttachWorkspace(demo), false);
  assert.throws(() => app.saveSettings(demo, { name: demo.name, workspace: '/projects/x', notes: '', confirmNewSessions: true }), error => error.status === 409);

  const fresh = liveRoom(args.store, 'fresh', '');
  fresh.sessions = { codex: 'unused' };
  app.saveSettings(fresh, { name: fresh.name, workspace: '/projects/fresh', notes: '' });
  assert.equal(fresh.workspace, '/projects/fresh');
  assert.equal(fresh.previousSessions, undefined, '대화가 없는 방은 기존 경로 그대로');
  assert.deepEqual(fresh.sessions, { codex: 'unused' });
});

test('HTTP settings: 폴더 붙이기는 확인 값·경로·기존 폴더·데모를 검사하고 저장 후 다시 열어도 previousSessions가 남는다', async t => {
  const data = await mkdtemp(join(tmpdir(), 'hablyu-noise-http-'));
  const project = await mkdtemp(join(tmpdir(), 'hablyu-noise-project-'));
  const at = '2026-11-01T00:00:00.000Z';
  const base = { notes: '', tasks: [], run: null, history: [] };
  const rooms = [
    { ...base, id: 'idea', name: '아이디어', workspace: '', sessions: { codex: 's-codex', anti: 's-anti' },
      messages: [{ id: 'u', author: 'user', text: '아이디어', at }, { id: 'c', author: 'codex', text: '정리', at, coordinator: true }],
      brief: { goal: '아이디어 정리', done: [], next: [], blocked: [], updatedAt: at, runId: 'r' } },
    { ...base, id: 'fixed', name: '고정', workspace: project, sessions: {}, messages: [{ id: 'u', author: 'user', text: '요청', at }] },
    { ...base, id: 'demo', name: '협업 예시', workspace: '', demo: true, sessions: {}, messages: [{ id: 'u', author: 'user', text: '요청', at }] },
  ];
  await writeFile(join(data, 'rooms.json'), JSON.stringify({ rooms }));
  let child;
  let exit;
  async function startServer() {
    child = spawn(process.execPath, ['server.js'], { env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data } });
    exit = once(child, 'exit');
    const [output] = await once(child.stdout, 'data');
    return output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];
  }
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(data, { recursive: true, force: true });
    await rm(project, { recursive: true, force: true });
  });
  let origin = await startServer();
  const settings = (id, body) => fetch(origin + '/api/rooms/' + id + '/settings', {
    method: 'POST', headers: { origin, 'content-type': 'application/json' }, body: JSON.stringify({ name: '방', notes: '', ...body }),
  });
  const script = await fetch(origin + '/feed-groups.js');
  assert.equal(script.status, 200);
  assert.match(await script.text(), /export function opinionGroups/);

  const unconfirmed = await settings('idea', { workspace: project });
  assert.equal(unconfirmed.status, 409, '확인 값이 없으면 거절');
  assert.match((await unconfirmed.json()).error, /새 세션으로 시작/);
  assert.equal((await settings('idea', { workspace: project, confirmNewSessions: 'yes' })).status, 400);
  assert.equal((await settings('idea', { workspace: 'relative/path', confirmNewSessions: true })).status, 400, '잘못된 경로');
  assert.equal((await settings('idea', { workspace: join(project, 'missing'), confirmNewSessions: true })).status, 400);
  const fixed = await settings('fixed', { workspace: data, confirmNewSessions: true });
  assert.equal(fixed.status, 409, '이미 폴더가 있는 방은 지금처럼 바꿀 수 없다');
  assert.match((await fixed.json()).error, /새 채팅방에 다른 프로젝트 폴더/);
  assert.equal((await settings('demo', { workspace: project, confirmNewSessions: true })).status, 400, '데모 방');
  let room = await fetch(origin + '/api/rooms/idea').then(res => res.json());
  assert.equal(room.workspace, '');
  assert.deepEqual(room.sessions, { codex: 's-codex', anti: 's-anti' }, '거절하면 아무것도 바꾸지 않는다');

  const saved = await settings('idea', { workspace: project, confirmNewSessions: true });
  assert.equal(saved.status, 200);
  room = await saved.json();
  assert.ok(room.workspace);
  assert.deepEqual(room.sessions, {});
  assert.deepEqual(room.previousSessions.map(item => [item.workspace, item.sessions]), [['', { codex: 's-codex', anti: 's-anti' }]]);
  assert.equal(room.messages.length, 2);
  assert.equal(room.brief.goal, '아이디어 정리');

  child.kill('SIGTERM');
  await exit;
  origin = await startServer();
  room = await fetch(origin + '/api/rooms/idea').then(res => res.json());
  assert.deepEqual(room.previousSessions.map(item => item.sessions), [{ codex: 's-codex', anti: 's-anti' }]);
  assert.equal(room.workspace.length > 0, true);
});

test('좁은 화면(620px 이하)에서 폴더 붙이기 확인 단계를 포함한 설정 창 버튼은 44px 이상이고, 넓은 화면 규칙은 그대로다', () => {
  const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
  const start = css.indexOf('@media (max-width: 620px)');
  assert.notEqual(start, -1);
  const narrow = css.slice(start, css.indexOf('\n}\n', start));
  assert.match(narrow, /dialog \.primary, \.dialog-actions > button \{ min-height: var\(--touch-h\); \}/, '모든 창의 단추 줄이 같은 규칙을 쓴다');
  const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  assert.match(html, /<dialog id="settings-dialog"[\s\S]*id="settings-attach-confirm"[\s\S]*<div class="dialog-actions">[\s\S]*id="settings-attach-save"[\s\S]*<\/dialog>/,
    '확인 단계의 버튼은 설정 창의 dialog-actions 안에 있다');
  const wide = css.slice(0, css.indexOf('/* Responsive Breakpoints */'));
  assert.doesNotMatch(wide, /\.dialog-actions > button \{/, '넓은 화면에는 따로 키우지 않는다');
});
