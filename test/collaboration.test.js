import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, rm } from 'node:fs/promises';
import { setTimeout as wait } from 'node:timers/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { openStore } from '../lib/store.js';
import { createCollaboration, extractStreamingPreview, parsePlan, recipients } from '../lib/collaboration.js';

async function until(check) {
  for (let i = 0; i < 150; i++) {
    if (check()) return;
    await wait(30);
  }
  assert.fail('Run did not settle in time');
}

async function sandbox(t) {
  const directory = await mkdtemp(join(tmpdir(), 'hablyu-test-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const store = openStore(directory);
  return { store, emptyWorkspace: directory };
}

function liveRoom(store, id, workspace = '/example') {
  const room = { id, name: id, workspace, demo: false, sessions: {}, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  return room;
}

test('mentions are deduplicated and plan output cannot assign an unselected agent', () => {
  assert.deepEqual(recipients('검토해줘 (@안티) @코덱스, @안티'), ['anti', 'codex']);
  assert.deepEqual(recipients('다 같이 검토해 줘.'), []);
  const plan = parsePlan('정리했습니다.\nHABLYU_TASKS [{"agent":"anti","title":"범위","instruction":"검토"},{"agent":"claude","title":"추가","instruction":"검토"},{"agent":"anti","title":"중복","instruction":"검토"}]', ['anti']);
  assert.deepEqual(plan, { visible: '정리했습니다.', tasks: [{ agent: 'anti', title: '범위', instruction: '검토' }], valid: true });
});

test('a stage plan accepts repeated agents but rejects missing, duplicate and cyclic step IDs', () => {
  const first = { stepId: 'first', agent: 'codex', title: '확인', instruction: '상태 확인' };
  const second = { stepId: 'second', agent: 'codex', title: '검증', instruction: '상태 검증', dependsOn: ['first'] };
  const read = tasks => parsePlan(JSON.stringify({ tasks }), ['codex']);
  assert.deepEqual(read([first, second]).tasks.map(task => task.stepId), ['first', 'second']);
  for (const invalid of [[second], [first, first], [{ ...first, dependsOn: ['second'] }, second]]) {
    const result = read(invalid);
    assert.equal(result.valid, false);
    assert.deepEqual(result.tasks, []);
  }
});

test('the coordinator uses only explicitly invited participants and closes their discussion with one conclusion', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'discussion', '');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push({ agent, ...options });
    options.onSession('provider-' + agent);
    return options.stage === 'consult' ? '실제 파일 검증' : '다음 단계는 실제 파일 검증입니다.';
  } });
  app.start(room, { text: '@코덱 @클로 의견을 나눠 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(calls.map(({ agent, stage }) => [agent, stage]), [['claude', 'consult'], ['codex', 'coordinate']]);
  assert.match(calls[1].prompt, /실제 파일 검증/);
  assert(calls.every(call => !call.writable));
  assert.deepEqual(room.sessions, { claude: 'provider-claude', codex: 'provider-codex' });
  assert.equal(room.messages.at(-1).coordinator, true);
  assert.equal(room.run.stage, '논의 정리 완료');
});

test('run progress acknowledges immediately and publishes safe live activity from hidden consultation', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'progress', '');
  const notifications = [];
  const app = createCollaboration({ ...args, publish(current) {
    notifications.push({ stage: current.run.stage, progress: structuredClone(current.run.progress), messages: structuredClone(current.messages) });
  }, async provider(agent, options) {
    if (options.stage === 'consult') {
      options.onActivity('thinking');
      options.onActivity('untrusted provider content');
      options.onActivity('reading');
      options.onText('private consultation text');
      return '검토 완료';
    }
    return '논의 결과입니다.';
  } });
  const runId = app.start(room, { text: '@코덱 @클로 작업 방향을 논의해 줘', mode: 'discuss' });
  assert.equal(room.run.id, runId);
  assert.equal(notifications[0].stage, '요청 접수');
  assert.deepEqual(Object.keys(notifications[0].progress).sort(), ['claude', 'codex']);
  assert.equal(notifications[0].progress.claude.kind, 'queued');
  await until(() => room.run.status === 'done');
  const live = notifications.filter(item => item.progress.claude?.phase === 'consult');
  assert.deepEqual([...new Set(live.map(item => item.progress.claude.kind))], ['connecting', 'thinking', 'reading', 'replying', 'done']);
  assert(live.every(item => Number.isFinite(Date.parse(item.progress.claude.updatedAt))));
  assert(!JSON.stringify(notifications).includes('private consultation text'));
  assert.equal(room.run.progress.codex.kind, 'done');
  assert.equal(room.run.progress.codex.phase, 'coordinate');
});

test('an ordinary shared message gets one coordinator reply and an explicit mention bypasses routing', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'ordinary');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push([agent, options.stage]);
    return options.stage === 'coordinate' ? JSON.stringify({ message: '확인했습니다.', consultations: [] }) : '클로 응답';
  } });
  app.start(room, { text: '현재 상태 한 줄로 알려 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(calls, [['codex', 'coordinate']]);
  assert.deepEqual(room.messages.map(({ author, text }) => [author, text]), [['user', '현재 상태 한 줄로 알려 줘'], ['codex', '확인했습니다.']]);
  app.start(room, { text: '@클로 한 줄만 답해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(calls.at(-1), ['claude', 'direct']);
  assert.equal(calls.length, 2);
});

test('the coordinator asks a specific follow-up only when needed and reuses the expert session', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'adaptive');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push({ agent, ...options });
    options.onSession(options.session || 'provider-' + agent);
    if (options.stage === 'consult') return options.session ? '키보드 사례까지 확인했습니다.' : '키보드 사례는 미확인입니다.';
    if (options.stage === 'conclude') return '결론은 키보드 테스트 추가입니다.';
    const question = options.session ? '키보드 사례를 다시 확인해 주세요.' : '화면 흐름을 검토해 주세요.';
    return '화면 흐름을 확인하겠습니다.\nHABLYU_CONSULT ' + JSON.stringify([
      { agent: 'anti', question }, { agent: 'anti', question: '중복' }, { agent: 'codex', question: '자기 호출' },
    ]) + '\n';
  } });
  app.start(room, { text: '화면 흐름을 별도로 검토해서 결론을 알려 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(calls.map(({ agent, stage }) => [agent, stage]), [
    ['codex', 'coordinate'], ['anti', 'consult'], ['codex', 'coordinate'], ['anti', 'consult'], ['codex', 'conclude'],
  ]);
  assert.equal(calls[3].session, 'provider-anti');
  assert.equal(calls[4].session, 'provider-codex');
  assert.match(calls[3].prompt, /키보드 사례를 다시 확인/);
  assert.match(calls[4].prompt, /키보드 사례까지 확인/);
  assert(calls.every(call => !call.writable));
  // 4단계: 진행자에게 전달한 의견도 공용 채팅에 의견 메시지(opinion)로 남고, 화면이 결론 앞에 접는다.
  assert.deepEqual(room.messages.map(item => [item.author, Boolean(item.opinion)]),
    [['user', false], ['codex', false], ['anti', true], ['anti', true], ['codex', false]]);
  assert.equal(room.messages.at(-1).text, '결론은 키보드 테스트 추가입니다.');
  assert.equal(room.run.stage, '논의 정리 완료');
});

test('unaddressed plans let the coordinator assign work without starting every agent', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'automatic-plan');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push([agent, options.stage, options.writable]);
    return JSON.stringify({ message: '작업을 배정했습니다.', tasks: [{ agent: 'claude', title: '문서', instruction: '문서를 보완합니다.' }] });
  } });
  app.start(room, { text: '설치 문서만 보완할 계획을 세워 줘', mode: 'plan' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(calls, [['codex', 'assign', false]]);
  assert.equal(room.plan.tasks[0].agent, 'claude');
  assert.equal(room.tasks.length, 0);
});

test('the coordinator asks one consolidated set of questions and receives the follow-up in the same session', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'decision');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push({ agent, ...options });
    options.onSession(options.session || 'provider-' + agent);
    if (options.stage === 'consult') return '범위를 먼저 정해야 합니다.\nHABLYU_QUESTIONS ["대상은 운영인가요?"]';
    if (calls.length === 2) return JSON.stringify({ message: '선택한 환경에서 검증하겠습니다.', consultations: [], questions: ['대상은 운영인가요?', '대상은  운영인가요?'] });
    return JSON.stringify({ message: '스테이징으로 정했습니다.', consultations: [], questions: [] });
  } });
  app.start(room, { text: '@클로 @안티 배포 검증 범위를 논의해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.equal(room.run.stage, '사용자 답변 대기');
  assert.deepEqual(room.messages.map(item => [item.author, Boolean(item.opinion)]), [['user', false], ['anti', true], ['claude', false]]);
  assert.equal(room.messages[1].questions, undefined, '의견 메시지는 질문 카드를 만들지 않는다');
  assert.deepEqual(room.messages.at(-1).questions, ['대상은 운영인가요?']);
  assert.deepEqual(room.messages.at(-1).reviewedBy, ['anti']);
  assert.match(calls[1].prompt, /대상은 운영인가요\?/);
  app.start(room, { text: '스테이징으로 해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.equal(calls.at(-1).agent, 'claude');
  assert.equal(calls.at(-1).session, 'provider-claude');
  assert.equal(calls.length, 3);
  assert.match(calls.at(-1).prompt, /대상은 운영인가요\?/);
  assert.equal(room.run.awaitingReply, undefined);
});

test('computer use is scoped to one Codex discussion turn and the identified app needs approval', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'computer');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push([agent, options.computerUse, options.writable]);
    if (!options.computerUse) return '이어서 답했습니다.';
    assert.match(options.prompt, /Mac의 브라우저 앱/);
    const decision = await options.onMcpPermission({ kind: 'computer', server: '컴퓨터 사용', tool: 'Calculator' }, options.signal);
    return decision ? '계산기 화면을 확인했습니다.' : '앱 사용을 거절했습니다.';
  } });
  assert.throws(() => app.start(room, { text: '앱 수정 계획', mode: 'plan', computerUse: true }), /컴퓨터 사용/);
  app.start(room, { text: '계산기 앱 화면을 확인해 줘', mode: 'discuss', computerUse: true });
  await until(() => room.run.mcpPermissions?.length === 1);
  const [approval] = room.run.mcpPermissions;
  assert.equal(approval.kind, 'computer');
  assert.equal(approval.tool, 'Calculator');
  app.decideMcpPermission(room, approval.id, true);
  await until(() => room.run.status === 'done');
  assert.equal(room.messages.at(-2).computerUse, true);
  assert.equal(room.messages.at(-1).text, '계산기 화면을 확인했습니다.');
  app.start(room, { text: '확인한 결과를 설명해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(calls, [['codex', true, false], ['codex', false, false]]);
});

test('team work carries computer observations into a three-agent discussion and starts assigned work without another approval', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'team-flow');
  const calls = [];
  const tasks = ['codex', 'claude', 'anti'].map(agent => ({ agent, title: '범위 ' + agent, instruction: '담당 업무 ' + agent }));
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    calls.push({ agent, ...options });
    options.onSession(options.session || (options.writable ? 'work-' : 'discussion-') + agent);
    if (options.stage === 'inspect') return '실화면의 실제 버튼은 로그인으로 연결됩니다.';
    if (options.stage === 'consult') return JSON.stringify({ message: '확인했습니다 ' + agent, questions: [] });
    if (options.stage === 'team-assign') return JSON.stringify({ message: '역할을 나눴습니다.', tasks, questions: [] });
    return options.writable ? '완료했습니다.\nHABLYU_RESULT done' : '결과를 모았습니다.';
  } });
  app.start(room, { text: '화면을 확인하고 팀으로 문구를 고쳐 줘', mode: 'team', computerUse: true });
  await until(() => room.run.status === 'done');
  assert.equal(room.run.stage, '협업 작업 완료');
  assert.deepEqual(calls.filter(call => call.computerUse).map(call => [call.stage, call.agent, call.writable]), [['inspect', 'codex', false]]);
  assert.deepEqual(calls.filter(call => call.stage === 'consult').map(call => call.agent), ['anti', 'claude']);
  assert(calls.filter(call => ['consult', 'team-assign', 'work'].includes(call.stage)).every(call => call.prompt.includes('실화면의 실제 버튼')));
  assert.deepEqual(calls.filter(call => call.writable).map(call => call.agent), ['codex', 'claude', 'anti']);
  assert.deepEqual(room.tasks.map(task => task.session), ['work-codex', 'work-claude', 'work-anti']);
  assert.equal(room.history.at(-1).mode, 'team');
  assert.equal(room.plan, undefined);
});

test('a team question prevents writes and a later answer restores the original scope and observations', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'team-answer');
  const existing = '브라우저로 실제 첫 결제 버튼을 확인했습니다.';
  const stamp = new Date().toISOString();
  room.run = { mode: 'discuss', status: 'done', computerUse: true, startedAt: stamp };
  room.messages.push({ author: 'codex', text: existing, at: stamp });
  const calls = [];
  const tasks = [{ agent: 'codex', title: '버튼 문구', instruction: '공개 포털 홈의 버튼을 다듬습니다.' }];
  const initial = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push({ agent, ...options });
    return options.stage === 'team-assign'
      ? JSON.stringify({ message: '범위가 정해지면 진행하겠습니다.', tasks, questions: ['영문 문구도 다룰까요?'] })
      : JSON.stringify({ message: '작업 의견', questions: ['영문 문구도 다룰까요?'] });
  } });
  initial.start(room, { text: '공개 포털 홈의 버튼 문구만 손봐 줘', mode: 'team' });
  await until(() => room.run.status === 'done');
  assert.equal(room.run.stage, '사용자 답변 대기');
  assert.equal(room.tasks.length, 0);
  assert.deepEqual(room.messages.at(-1).questions, ['영문 문구도 다룰까요?']);
  const restored = openStore(args.emptyWorkspace);
  const saved = restored.data.rooms.find(item => item.id === room.id);
  const resumed = createCollaboration({ ...args, store: restored, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    calls.push({ agent, ...options });
    if (options.stage === 'team-assign') return JSON.stringify({ message: '한국어 문구만 바꿉니다.', tasks, questions: [] });
    assert(options.writable);
    return '한국어 문구를 반영했습니다.\nHABLYU_RESULT done';
  } });
  resumed.start(saved, { text: '한국어만 해 줘', mode: 'team' });
  await until(() => saved.run.status === 'done');
  assert.deepEqual(calls.map(call => call.stage), ['consult', 'consult', 'team-assign', 'team-assign', 'work']);
  assert.match(calls.at(-1).prompt, /공개 포털 홈의 버튼 문구만/);
  assert.match(calls.at(-1).prompt, /한국어만/);
  assert(calls.at(-1).prompt.includes(existing));
  assert.equal(saved.tasks.length, 1);
  assert.equal(saved.tasks[0].request, '공개 포털 홈의 버튼 문구만 손봐 줘');
});

test('an isolated team worktree keeps root sessions and uses the assigned worktree for task follow-ups', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'team-checkout');
  room.sessions = { codex: 'root-codex' };
  const calls = [];
  const worktree = '/isolated';
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(id, options) {
    calls.push(options);
    options.onSession(options.session || options.stage + '-' + id);
    if (options.stage === 'team-assign') return JSON.stringify({ message: '선택한 사본에서 시작합니다.', tasks: [{ agent: 'codex', title: '문구', instruction: '문구를 고칩니다.' }], questions: [] });
    return options.writable ? '완료\nHABLYU_RESULT done' : '확인 완료';
  } });
  app.start(room, { text: '문구를 검토하고 고쳐줘', mode: 'team', worktree });
  await until(() => room.run.status === 'done');
  assert.equal(room.workspace, '/example');
  assert.deepEqual(room.sessions, { codex: 'root-codex' });
  assert.equal(room.tasks[0].worktree, worktree);
  assert.equal(room.history.at(-1).worktree, worktree);
  app.start(room, { text: '결과를 정리해 줘', mode: 'discuss', taskId: room.tasks[0].id });
  await until(() => room.run.status === 'done');
  assert(calls.every(call => call.cwd === worktree));
  assert.equal(calls.at(-1).session, 'work-codex');
});

test('work executes assigned child sessions serially and redirects follow-up to the same provider session', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'main');
  const other = liveRoom(args.store, 'other', '/example/sub');
  const calls = [];
  let writers = 0;
  let peak = 0;
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push({ agent, ...options });
    options.onSession(options.session || options.stage + '-' + agent);
    if (options.writable) {
      writers++;
      peak = Math.max(peak, writers);
      await wait(70);
      writers--;
    }
    if (options.stage === 'assign') {
      return '역할을 배정합니다.\nHABLYU_TASKS [{"agent":"claude","title":"스펙","instruction":"요구사항 작업"},{"agent":"codex","title":"구현","instruction":"코드 작업"}]';
    }
    return options.stage + '-' + agent + (options.writable ? '\nHABLYU_RESULT done' : '');
  } });
  app.start(room, { text: '@클로 @코덱 작업해 줘', mode: 'work' });
  assert.throws(() => app.start(other, { text: '@코덱 수정해 줘', mode: 'work' }), /진행 중/);
  await until(() => room.run.status === 'done');
  assert.equal(peak, 1);
  assert.deepEqual(room.tasks.map(task => [task.agent, task.session, task.status]), [
    ['claude', 'work-claude', 'done'], ['codex', 'work-codex', 'done'],
  ]);
  assert.match(calls.find(i => i.agent === 'codex' && i.stage === 'work').prompt, /work-claude/);
  assert.equal(room.messages.filter(message => message.taskId).length, 2);
  const restarted = openStore(args.emptyWorkspace);
  const persisted = restarted.data.rooms.find(item => item.id === room.id);
  const originalTask = persisted.tasks[0];
  const restored = createCollaboration({ ...args, store: restarted, publish() {}, async provider(agent, options) {
    assert.equal(agent, 'claude');
    assert.equal(options.session, originalTask.session);
    assert.equal(options.writable, false);
    return '이전 작업을 이어서 확인';
  } });
  restored.start(persisted, { text: '결과를 설명해 줘', mode: 'discuss', taskId: originalTask.id });
  await until(() => persisted.run.status === 'done');
  assert.equal(originalTask.messages.at(-1).text, '이전 작업을 이어서 확인');
});

test('stopping propagates cancellation and prevents more agent turns', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'stoppable');
  const stages = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(id, options) {
    stages.push(options.stage);
    await wait(4000, undefined, { signal: options.signal });
    return id;
  } });
  app.start(room, { text: '검토해 줘', mode: 'discuss' });
  assert.equal(app.stop(room), true);
  await until(() => room.run.status === 'stopped');
  assert.deepEqual(stages, ['coordinate']);
  assert(!room.messages.some(i => i.pending));
});

test('MCP permission decisions are scoped to the pending request and stop cancels them', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'mcp-permissions');
  const decisions = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    decisions.push(await options.onMcpPermission({ server: 'fixture', tool: 'probe' }, options.signal));
    return '처리 완료';
  } });
  app.start(room, { text: '@안티 MCP 확인', mode: 'discuss' });
  await until(() => room.run.mcpPermissions?.length === 1);
  const [first] = room.run.mcpPermissions;
  assert.equal(first.agent, 'anti');
  app.decideMcpPermission(room, first.id, true);
  assert.throws(() => app.decideMcpPermission(room, first.id, true), /이미 처리/);
  await until(() => room.run.status === 'done');
  assert.deepEqual(decisions, [true]);

  app.start(room, { text: '@안티 MCP 다시 확인', mode: 'discuss' });
  await until(() => room.run.mcpPermissions?.length === 1);
  app.stop(room);
  await until(() => room.run.status === 'stopped');
  assert.deepEqual(decisions, [true, false]);
  assert.deepEqual(room.run.mcpPermissions, []);
});

test('new work has room context and a public follow-up reuses the chosen work session', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'continuation');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push({ agent, ...options });
    options.onSession(options.session || 'work-provider-session');
    return options.writable ? '반영 완료\nHABLYU_RESULT done' : '기존 결과를 확인했습니다.';
  } });
  room.messages.push({ author: 'user', text: '이 방에서 합의한 사항' });
  app.start(room, { text: '@코덱 새 작업 시작', mode: 'work' });
  await until(() => room.run.status === 'done');
  assert.match(calls[0].prompt, /이 방에서 합의한 사항/);
  const [task] = room.tasks;
  for (const [mode, text] of [['discuss', '결과 설명'], ['work', '같은 작업에서 수정']]) {
    app.start(room, { text, mode, taskId: task.id, fromRoom: true });
    await until(() => room.run.status === 'done');
    assert.equal(calls.at(-1).session, 'work-provider-session');
    assert.equal(calls.at(-1).writable, mode === 'work');
    assert.equal(room.tasks.length, 1);
    assert.equal(room.messages.at(-2).taskId, task.id);
    assert.equal(room.messages.at(-2).text, text);
    assert.equal(room.messages.at(-1).taskId, task.id);
    assert.equal(task.messages.at(-1).text, room.messages.at(-1).text);
  }
  assert.throws(() => app.start(room, { text: '다른 방 작업', mode: 'work', taskId: 'unknown', fromRoom: true }), /찾을 수 없습니다/);
});

test('a saved plan stays read-only until approving an edited subset and rejects stale approval', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'planned');
  room.notes = '기존 파일은 보존하고 테스트 결과를 남긴다.';
  const calls = [];
  const publish = () => {};
  const provider = async (agent, options) => {
    calls.push({ agent, ...options });
    options.onSession(options.session || options.stage + '-' + agent);
    if (options.stage === 'assign') {
      return JSON.stringify({ message: '하위 작업 두 개', tasks: [
        { agent: 'claude', title: '문서', instruction: '문서를 읽고 보완합니다.' },
        { agent: 'codex', title: '구현', instruction: '기능을 고칩니다.' },
      ] });
    }
    return options.writable ? '수행했습니다.\nHABLYU_RESULT done' : '의견을 정리했습니다.';
  };
  const snapshot = async () => ({ kind: 'git', top: '/example', head: 'base', files: new Map(), metadataOnly: 0 });
  const app = createCollaboration({ ...args, publish, provider, snapshot });
  app.start(room, { text: '@클로 @코덱 검토하고 진행해 줘', mode: 'plan' });
  await until(() => room.run.status === 'done');
  assert.equal(room.plan.status, 'pending');
  assert.equal(room.tasks.length, 0);
  assert(calls.every(call => !call.writable));
  assert(calls.every(call => call.prompt.includes(room.notes)));

  const reopened = openStore(args.emptyWorkspace);
  const restored = reopened.data.rooms.find(item => item.id === room.id);
  const engine = createCollaboration({ ...args, store: reopened, publish, provider, snapshot });
  const approval = { planId: restored.plan.id, tasks: [{ id: restored.plan.tasks[1].id, instruction: '테스트 파일만 고칩니다.' }] };
  assert.throws(() => engine.approvePlan(restored, { ...approval, tasks: [{ id: 'foreign-task', instruction: '외부 작업' }] }), /선택한 작업/);
  engine.approvePlan(restored, approval);
  assert.throws(() => engine.approvePlan(restored, approval), /계획이 바뀌었습니다/);
  await until(() => restored.run.status === 'done');
  const writes = calls.filter(item => item.writable);
  assert.deepEqual(writes.map(item => item.agent), ['codex']);
  assert.match(writes[0].prompt, /테스트 파일만 고칩니다/);
  assert.deepEqual(restored.history.map(item => item.mode), ['plan', 'work']);
  assert.equal(restored.history.at(-1).changes.kind, 'git');
  assert.equal(restored.history.at(-1).taskResults[0].status, 'done');
});

test('retry uses the failed task session and keeps previous completion records', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'retry');
  let calls = 0;
  const app = createCollaboration({ ...args, publish() {}, async provider(_agent, options) {
    calls++;
    if (calls === 1) {
      options.onSession('saved-task');
      return '파일 경로를 확인해야 합니다.\nHABLYU_RESULT blocked';
    }
    assert.equal(options.session, 'saved-task');
    assert.match(options.prompt, /파일 경로를 확인해야 합니다/);
    assert.match(options.prompt, /남은 일만 진행/);
    return '남은 작업을 마쳤습니다.\nHABLYU_RESULT done';
  } });
  app.start(room, { text: '@코덱 나머지 구현', mode: 'work' });
  await until(() => room.run.status === 'partial');
  const task = room.tasks[0];
  assert.equal(task.status, 'blocked');
  app.retryTask(room, task.id);
  await until(() => room.run.status === 'done');
  assert.equal(calls, 2);
  assert.equal(room.tasks.length, 1);
  assert.equal(task.attempts, 2);
  assert.equal(task.status, 'done');
  assert.deepEqual(room.history.map(item => item.taskResults[0].status), ['blocked', 'done']);
  assert.throws(() => app.retryTask(room, task.id), /실패했거나 중단된/);
});

test('provider model metadata stays attached to room replies and their separate work sessions', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'models');
  const inputs = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    inputs.push(options);
    options.onSession(options.writable ? 'work-session' : 'discussion-session');
    options.onModel({ id: options.writable ? 'work-model' : 'discussion-model', basis: 'selected' });
    options.onModel({ id: options.writable ? 'work-model' : 'discussion-model', basis: 'reported' });
    options.onContext({ limit: options.writable ? 200000 : 475000, used: 4000, scope: 'window' });
    options.onModel({ id: '<untrusted-text>', basis: 'reported' });
    return options.writable ? '완료\nHABLYU_RESULT done' : '논의';
  } });
  app.start(room, { text: '@코덱 의견 부탁해요.', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  app.start(room, { text: '@코덱 작업해 주세요.', mode: 'work' });
  await until(() => room.run.status === 'done');
  const reopened = openStore(args.emptyWorkspace).data.rooms.find(i => i.id === room.id);
  assert.deepEqual(reopened.models.codex, { id: 'discussion-model', basis: 'reported' });
  assert.deepEqual(reopened.tasks[0].model, { id: 'work-model', basis: 'reported' });
  assert.deepEqual(reopened.tasks[0].messages[0].model, reopened.tasks[0].model);
  assert.deepEqual(reopened.contexts.codex, { limit: 475000, used: 4000, scope: 'window' });
  assert.deepEqual(reopened.tasks[0].context, { limit: 200000, used: 4000, scope: 'window' });
  assert.deepEqual(reopened.history[0].models.codex, reopened.tasks[0].model);
  assert(inputs.every(options => !options.prompt.includes('discussion-model') && !options.prompt.includes('work-model')));
});

test('extractStreamingPreview decodes partial structured JSON and strips trailing protocol tags', () => {
  assert.equal(extractStreamingPreview('{"tasks":[{"agent":"codex"'), '');
  assert.equal(extractStreamingPreview('```json\n{"message":"첫 줄\\n\\"인용\\" \\uD55C\\'), '첫 줄\n"인용" 한');
  assert.equal(extractStreamingPreview('{"message":"진행 중\\u00'), '진행 중');
  assert.equal(extractStreamingPreview('작업을 마쳤습니다.\nHABLYU_RESULT done'), '작업을 마쳤습니다.');
  assert.equal(extractStreamingPreview('진행 중\nHABLYU_'), '진행 중');
});

test('structured turns stream decoded message previews while keeping raw partialText for recovery', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'stream-preview');
  const snapshots = [];
  const app = createCollaboration({ ...args, publish(current) {
    snapshots.push(structuredClone(current.messages));
  }, async provider(_agent, options) {
    options.onText('{"message":"첫 번째 ');
    await wait(220);
    options.onText('{"message":"첫 번째 문단\\n두 번째');
    await wait(220);
    return JSON.stringify({ message: '첫 번째 문단\n두 번째 문단', consultations: [], questions: [] });
  } });
  app.start(room, { text: '스트리밍 확인', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  const streamed = snapshots.flat().filter(item => item.pending && item.author === 'codex');
  assert(streamed.some(item => item.text === '첫 번째 문단\n두 번째' && item.partialText.includes('{"message":')));
  assert.equal(room.messages.at(-1).text, '첫 번째 문단\n두 번째 문단');
});

test('separate git worktrees in the same room project can run writable tasks concurrently', async t => {
  const args = await sandbox(t);
  const roomA = liveRoom(args.store, 'wt-a', '/repo');
  const roomB = liveRoom(args.store, 'wt-b', '/repo');
  let release;
  const hold = new Promise(resolve => { release = resolve; });
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(_id, options) {
    if (options.stage === 'work') await hold;
    return options.stage === 'team-assign'
      ? JSON.stringify({ message: '배정', tasks: [{ agent: 'codex', title: '작업', instruction: '수정' }], questions: [] })
      : '완료\nHABLYU_RESULT done';
  } });
  app.start(roomA, { text: '작업 A', mode: 'team', worktree: '/repo-wt-1' });
  await until(() => roomA.run.stage === '하위 세션에서 작업 중');
  assert.throws(() => app.start(roomB, { text: '중복 작업', mode: 'team', worktree: '/repo-wt-1' }), /진행 중/);
  app.start(roomB, { text: '작업 B', mode: 'team', worktree: '/repo-wt-2' });
  await until(() => roomB.run.stage === '하위 세션에서 작업 중');
  release();
  await until(() => roomA.run.status === 'done' && roomB.run.status === 'done');
});

test('resetSession clears room or task CLI sessions and rejects while a run is active', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'reset-room');
  room.sessions = { codex: 's-codex', claude: 's-claude' };
  room.contexts = { codex: { limit: 100000, used: 2000, scope: 'last' }, claude: { limit: 200000, used: 5000, scope: 'input' } };
  room.tasks.push({ id: 't1', agent: 'codex', title: '작업', instruction: '확인', status: 'done', session: 't-codex', context: { limit: 100000, used: 1000, scope: 'last' }, messages: [] });

  appResetCheck: {
    const app = createCollaboration({ ...args, publish() {}, async provider() {
      await wait(120);
      return '응답';
    } });
    app.resetSession(room, { agent: 'codex' });
    assert.equal(room.sessions.codex, undefined);
    assert.equal(room.contexts.codex, undefined);
    assert.equal(room.sessions.claude, 's-claude');
    app.resetSession(room, { taskId: 't1' });
    assert.equal(room.tasks[0].session, null);
    assert.equal(room.tasks[0].context, undefined);
    app.resetSession(room, { agent: 'all' });
    assert.deepEqual(room.sessions, {});
    app.start(room, { text: '@클로 확인', mode: 'discuss' });
    assert.throws(() => app.resetSession(room, { agent: 'claude' }), /끝난 뒤/);
    await until(() => room.run.status === 'done');
    break appResetCheck;
  }
});

test('publishDelta emits lightweight stream, activity and context events without full-room publish', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'delta-room', '');
  const fullPublishes = [];
  const deltas = [];
  const app = createCollaboration({
    ...args,
    publish(current) { fullPublishes.push(current.run?.stage); },
    publishDelta(roomId, payload) { deltas.push({ roomId, ...payload }); },
    async provider(_agent, options) {
      options.onActivity('thinking');
      options.onContext({ limit: 120000, used: 3000, scope: 'last' });
      options.onText('첫 번째 델타');
      await wait(220);
      options.onText('첫 번째 델타 이어쓰기');
      return '최종 응답';
    },
  });
  app.start(room, { text: '@클로 델타 확인', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert(deltas.some(d => d.roomId === room.id && d.type === 'activity'));
  assert(deltas.some(d => d.roomId === room.id && d.type === 'context' && d.context.used === 3000));
  assert(deltas.some(d => d.roomId === room.id && d.type === 'stream' && d.text.includes('첫 번째 델타')));
  assert(!fullPublishes.includes(undefined));
});

test('room coordinator setting selects lead for discussions and team mode, and deleteRoom removes idle rooms', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'coord-room');
  room.coordinator = 'claude';
  const calls = [];
  const app = createCollaboration({
    ...args,
    publish() {},
    snapshot: async () => ({ kind: 'not-git' }),
    async provider(agent, options) {
      calls.push([agent, options.stage]);
      if (options.stage === 'team-assign') {
        return JSON.stringify({ message: '클로가 배정합니다.', tasks: [], questions: [] });
      }
      return JSON.stringify({ message: '클로 진행자 응답', consultations: [], questions: [] });
    },
  });
  app.start(room, { text: '진행자 확인', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(calls[0], ['claude', 'coordinate']);
  app.start(room, { text: '팀 확인', mode: 'team' });
  await until(() => room.run.status === 'done');
  const teamCalls = calls.slice(1);
  assert(teamCalls.some(([agent, stage]) => agent === 'anti' && stage === 'consult'));
  assert(teamCalls.some(([agent, stage]) => agent === 'codex' && stage === 'consult'));
  assert(teamCalls.some(([agent, stage]) => agent === 'claude' && stage === 'team-assign'));

  const deleted = app.deleteRoom(room);
  assert.deepEqual(deleted, { deleted: 'coord-room' });
  assert.equal(args.store.data.rooms.some(r => r.id === 'coord-room'), false);
});

test('Phase 3 settings filter active agents, forward model/shell options, record trace deltas, and persist attachments', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'phase3-room', args.emptyWorkspace);
  const calls = [];
  const deltas = [];
  const app = createCollaboration({
    ...args,
    publish() {},
    publishDelta(_roomId, delta) { deltas.push(delta); },
    async provider(agent, options) {
      calls.push({ agent, ...options });
      options.onTrace?.({ kind: 'reading', label: '파일 읽기', detail: 'src/app.js' });
      options.onTrace?.({ kind: 'executing', label: '명령 실행', detail: 'npm test' });
      return agent === 'claude' ? '클로 확인 완료' : '코덱 정리 완료';
    },
  });

  app.saveSettings(room, {
    name: 'phase3-room',
    workspace: args.emptyWorkspace,
    notes: 'Phase 3 rules',
    coordinator: 'codex',
    enabledAgents: ['codex', 'claude'],
    preferredModels: { codex: 'gpt-5.4', claude: 'claude-sonnet-4-6', anti: '' },
    allowTestShell: true,
  });

  assert.deepEqual(room.enabledAgents, ['claude', 'codex']);
  assert.deepEqual(room.preferredModels, { codex: 'gpt-5.4', claude: 'claude-sonnet-4-6' });
  assert.equal(room.allowTestShell, true);

  assert.throws(
    () => app.start(room, { text: '@안티 호출', mode: 'discuss' }),
    err => err.status === 400 && /비활성화된 참여자/.test(err.message),
  );

  app.start(room, {
    text: '@클로 @코덱 확인해 줘',
    mode: 'discuss',
    attachments: [{ file: 'shot.png', name: 'shot.png', mimeType: 'image/png', url: '/api/rooms/phase3-room/attachments/shot.png', path: '/tmp/secret/shot.png' }],
    attachmentDir: '/tmp/secret',
  });
  await until(() => room.run.status === 'done');

  // Disabled 'anti' must not be called
  assert.deepEqual(calls.map(c => c.agent), ['claude', 'codex']);
  assert.equal(calls[0].preferredModel, 'claude-sonnet-4-6');
  assert.equal(calls[0].allowTestShell, true);
  assert.equal(calls[1].preferredModel, 'gpt-5.4');
  assert.equal(calls[1].attachmentDir, '/tmp/secret');
  assert.equal(calls[1].attachments.length, 1);

  const userMsg = room.messages.find(m => m.author === 'user');
  assert.deepEqual(userMsg.attachments, [{ file: 'shot.png', name: 'shot.png', mimeType: 'image/png', url: '/api/rooms/phase3-room/attachments/shot.png' }]);

  const finalReply = room.messages.findLast(m => m.author === 'codex');
  assert.equal(finalReply.trace.length, 2);
  assert.equal(finalReply.trace[0].kind, 'reading');
  assert.equal(finalReply.trace[0].label, '파일 읽기');
  assert.equal(finalReply.trace[0].detail, 'src/app.js');
  assert.ok(Number.isFinite(Date.parse(finalReply.trace[0].at)));
  assert(deltas.some(d => d.type === 'trace' && Array.isArray(d.trace) && d.trace.some(ev => ev.detail === 'npm test')));
});

test('work turn completion prompt clarifies done vs blocked for external prerequisites', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'done-criteria-room', '/example');
  let capturedPrompt = '';
  const app = createCollaboration({
    ...args,
    publish() {},
    snapshot: async () => ({ kind: 'not-git' }),
    async provider(agent, options) {
      if (options.writable) capturedPrompt = options.prompt;
      return '로컬 검증 완료.\nHABLYU_RESULT done';
    },
  });
  app.start(room, { text: '@코덱 Unity 결제 연결 구현해 줘', mode: 'work' });
  await until(() => room.run.status === 'done');
  assert.match(capturedPrompt, /외부 조건/);
  assert.match(capturedPrompt, /status: "done"/);
  assert.match(capturedPrompt, /status: "blocked"/);
});
