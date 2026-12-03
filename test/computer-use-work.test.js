import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, rm } from 'node:fs/promises';
import { setTimeout as wait } from 'node:timers/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { openStore } from '../lib/store.js';
import { checkDecision, cleanTasks, computerOffNotes, createCollaboration, decisionInstructions, parsePlan } from '../lib/collaboration.js';

const blank = { tasks: [], consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false };
const decision = extra => JSON.stringify({ ...blank, message: '', ...extra });
const ready = { ok: true };
const ctxBase = { coordinator: 'codex', enabled: ['anti', 'claude', 'codex'], mentioned: [], hasWorkspace: true, workspace: '/w', plan: null, tasks: [] };

async function until(check, label = 'Run did not settle in time') {
  for (let i = 0; i < 300; i++) {
    if (check()) return;
    await wait(10);
  }
  assert.fail(label);
}

async function sandbox(t) {
  const directory = await mkdtemp(join(tmpdir(), 'quorum-computer-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  return { store: openStore(directory), emptyWorkspace: directory };
}

function makeRoom(store, id, extra = {}) {
  const room = { id, name: id, workspace: '/example/' + id, demo: false, sessions: {}, tasks: [], messages: [], run: null, coordinator: 'codex', ...extra };
  store.data.rooms.push(room);
  return room;
}

// stages: 단계별 응답(문자열 또는 함수). 없는 단계는 짧은 정상 응답입니다. computerReady는 코덱 연결 정보의 computerUse 자리입니다.
function fake(args, stages = {}, { computerReady = async () => true } = {}) {
  const calls = [];
  const app = createCollaboration({
    ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), computerReady,
    async provider(agent, options) {
      calls.push({ agent, ...options });
      const answer = stages[options.stage];
      if (answer !== undefined) return typeof answer === 'function' ? answer(agent, options) : answer;
      if (options.stage === 'summary') return JSON.stringify({ message: '모았습니다.' });
      return options.writable ? '완료했습니다.\nHABLYU_RESULT done' : '답했습니다.';
    },
  });
  return { app, calls };
}

const settled = room => () => room.run && !['running', 'stopping'].includes(room.run.status);

test('스키마: 과제와 판단 결정의 computerUse는 required이고 추가 속성은 막는다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'schema');
  const tasks = [{ agent: 'claude', title: '문구', instruction: '홈 문구', computerUse: false }];
  const { app, calls } = fake(args, {
    decide: decision({ action: 'work', message: '맡깁니다.', tasks }),
  });
  app.start(room, { text: '홈 문구 고쳐 줘', mode: 'auto', requestedMode: 'auto' });
  await until(settled(room));
  const schema = calls.find(call => call.stage === 'decide').outputSchema;
  assert.equal(schema.additionalProperties, false);
  assert(schema.required.includes('computerUse'));
  assert.equal(schema.properties.computerUse.type, 'boolean');
  const item = schema.properties.tasks.items;
  assert.equal(item.additionalProperties, false);
  assert.deepEqual(item.required, ['agent', 'title', 'instruction', 'computerUse']);
  // 모든 속성이 required에 있어야 코덱 strict 스키마가 받아들입니다.
  assert.deepEqual([...schema.required].sort(), Object.keys(schema.properties).sort());

  const second = makeRoom(args.store, 'schema-assign');
  const assign = fake(args, { assign: '나눴습니다.\nHABLYU_TASKS ' + JSON.stringify(tasks) });
  assign.app.start(second, { text: '홈 문구 고쳐 줘', mode: 'work' });
  await until(settled(second));
  const assignSchema = assign.calls.find(call => call.stage === 'assign').outputSchema;
  assert.deepEqual(assignSchema.properties.tasks.items.required, ['agent', 'title', 'instruction', 'computerUse']);
  assert.match(assign.calls.find(call => call.stage === 'assign').prompt, /"computerUse":false/);
});

test('cleanTasks·parsePlan: 코덱 과제의 computerUse true만 남고 다른 참여자 과제의 값은 무시한다', () => {
  const list = [
    { agent: 'codex', title: '화면 확인', instruction: '눌러 보기', computerUse: true },
    { agent: 'claude', title: '검토', instruction: '코드 검토', computerUse: true },
    { agent: 'anti', title: '흐름', instruction: '흐름 확인', computerUse: 'true' },
  ];
  assert.deepEqual(cleanTasks(list, ['anti', 'claude', 'codex']), [
    { agent: 'codex', title: '화면 확인', instruction: '눌러 보기', computerUse: true },
    { agent: 'claude', title: '검토', instruction: '코드 검토' },
    { agent: 'anti', title: '흐름', instruction: '흐름 확인' },
  ]);
  assert.deepEqual(cleanTasks([{ agent: 'codex', title: 't', instruction: 'i', computerUse: 1 }], ['codex']), [{ agent: 'codex', title: 't', instruction: 'i' }]);
  const tagged = parsePlan('나눴습니다.\nHABLYU_TASKS ' + JSON.stringify(list), ['claude', 'codex']);
  assert.deepEqual(tagged.tasks.map(item => [item.agent, item.computerUse]), [['codex', true], ['claude', undefined]]);
  const team = parsePlan(JSON.stringify({ message: 'm', tasks: list, questions: [] }), ['anti', 'codex'], true);
  assert.deepEqual(team.tasks.map(item => [item.agent, item.computerUse]), [['codex', true], ['anti', undefined]]);
});

test('결정 검증: answer·work의 컴퓨터 사용은 쓸 수 있을 때만 켜고, 못 켜면 이유 코드를 남긴다', () => {
  const answer = { action: 'answer', message: '코덱이 화면을 보고 답합니다.', computerUse: true };
  assert.deepEqual(checkDecision(answer, { ...ctxBase, computer: ready }).decision,
    { action: 'answer', message: '코덱이 화면을 보고 답합니다.', computerUse: true });
  assert.deepEqual(checkDecision(answer, { ...ctxBase, computer: { ok: false, reason: 'unavailable' } }).decision,
    { action: 'answer', message: '코덱이 화면을 보고 답합니다.', computerOff: 'unavailable' });
  // 컴퓨터 사용 정보가 없으면(예전 호출) 쓸 수 없는 것으로 봅니다.
  assert.equal(checkDecision(answer, ctxBase).decision.computerOff, 'unavailable');
  // 메시지가 비어도 컴퓨터 사용으로 답하면 기본 문장을 씁니다. 켜지 못하면 빈 답이라 무효입니다.
  assert.equal(checkDecision({ action: 'answer', message: '', computerUse: true }, { ...ctxBase, computer: ready }).decision.message, '코덱이 화면을 직접 확인해 답합니다.');
  assert.equal(checkDecision({ action: 'answer', message: '', computerUse: true }, ctxBase).detail, 'message');
  // 사용자가 켜면 진행자가 false로 둬도 코덱이 컴퓨터 사용으로 답합니다.
  assert.equal(checkDecision({ action: 'answer', message: '확인합니다.', computerUse: false }, { ...ctxBase, computer: ready, userComputer: true }).decision.computerUse, true);

  const tasks = [
    { agent: 'codex', title: '화면', instruction: '눌러 보기', computerUse: true },
    { agent: 'claude', title: '검토', instruction: '검토', computerUse: true },
  ];
  const work = checkDecision({ action: 'work', message: '', tasks }, { ...ctxBase, computer: ready });
  assert.deepEqual(work.decision.tasks.map(item => [item.agent, item.computerUse]), [['codex', true], ['claude', undefined]]);
  assert.equal(work.decision.computerOff, undefined);
  const off = checkDecision({ action: 'work', message: '', tasks }, { ...ctxBase, computer: { ok: false, reason: 'unavailable' } });
  assert(off.decision.tasks.every(item => !item.computerUse));
  assert.equal(off.decision.computerOff, 'unavailable');
  const forced = checkDecision({ action: 'plan', message: '', tasks: [{ ...tasks[0], computerUse: false }] }, { ...ctxBase, computer: ready, userComputer: true });
  assert.equal(forced.decision.tasks[0].computerUse, true);
  const notCodex = checkDecision({ action: 'work', message: '', tasks: [tasks[1]] }, { ...ctxBase, computer: ready, userComputer: true });
  assert.equal(notCodex.decision.computerOff, 'not-codex');
  assert.equal(checkDecision({ action: 'consult', message: '', consultations: [{ agent: 'claude', question: 'q' }] }, { ...ctxBase, computer: ready, userComputer: true }).decision.computerOff, 'not-codex');
  assert.equal(checkDecision({ action: 'ask', message: '', questions: ['어느 화면인가요?'] }, { ...ctxBase, computer: ready, userComputer: true }).decision.computerOff, undefined);
  for (const reason of ['no-codex', 'unavailable', 'not-codex']) assert.match(computerOffNotes[reason], /컴퓨터 사용 없이 진행합니다\.$/u);
});

test('판단 지시문: 쓸 수 있을 때만 컴퓨터 사용 기준을 주고, 아니면 모두 false로 두게 한다', () => {
  const on = decisionInstructions({ ...ctxBase, computer: ready });
  assert.match(on, /클릭·입력이 필요하거나, 로그인된 실제 브라우저나 웹이 아닌 앱/);
  assert.match(on, /화면 캡처 도구로 충분하니 쓰지 마세요/);
  assert.match(on, /"computerUse":false/);
  assert.doesNotMatch(on, /사용자가 이번 메시지에 컴퓨터 사용을 켰습니다/);
  assert.match(decisionInstructions({ ...ctxBase, computer: ready, userComputer: true }), /사용자가 이번 메시지에 컴퓨터 사용을 켰습니다/);
  const offText = decisionInstructions({ ...ctxBase, computer: { ok: false, reason: 'unavailable' } });
  assert.match(offText, /computerUse는 answer와 모든 과제에서 false로 두세요/);
  assert.doesNotMatch(offText, /코덱은 Mac 화면을/);
});

test('작업: 배정된 코덱 과제 턴에만 computerUse가 넘어가고, 앱 승인은 과제 카드에 연결되며 기억하지 않는다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'work');
  const tasks = [
    { agent: 'claude', title: '문구 수정', instruction: '버튼 문구를 고칩니다.', computerUse: true },
    { agent: 'codex', title: '화면 확인', instruction: '수정한 화면을 브라우저에서 눌러 봅니다.', computerUse: true },
  ];
  const permissions = [];
  const { app, calls } = fake(args, {
    assign: JSON.stringify({ message: '나눴습니다.', tasks }),
    async work(agent, options) {
      if (!options.computerUse) return '완료했습니다.\nHABLYU_RESULT done';
      for (let i = 0; i < 2; i++) permissions.push(await options.onMcpPermission({ kind: 'computer', server: '컴퓨터 사용', tool: 'Google Chrome' }, options.signal));
      return '화면에서 저장 버튼을 눌러 확인했습니다.\nHABLYU_RESULT done';
    },
  });
  app.start(room, { text: '버튼 문구를 고치고 화면에서 확인해 줘', mode: 'work' });
  await until(() => room.run.mcpPermissions?.length === 1, 'approval did not appear');
  const [request] = room.run.mcpPermissions;
  const codexTask = room.tasks.find(item => item.agent === 'codex');
  assert.equal(request.kind, 'computer');
  assert.equal(request.taskId, codexTask.id, '승인 요청은 그 과제에 연결된다');
  assert.equal(request.rememberable, undefined);
  assert.throws(() => app.decideMcpPermission(room, request.id, true, true), /이번만 허용/);
  app.decideMcpPermission(room, request.id, true);
  // 같은 턴에서 다시 요청해도 기억하지 않고 다시 묻는다.
  await until(() => room.run.mcpPermissions?.length === 1 && room.run.mcpPermissions[0].id !== request.id, 'second approval was not asked');
  app.decideMcpPermission(room, room.run.mcpPermissions[0].id, false);
  await until(settled(room));
  assert.deepEqual(permissions, [true, false]);
  assert.deepEqual(app.mcpAllowed(room.id), []);
  const work = calls.filter(call => call.stage === 'work');
  assert.deepEqual(work.map(call => [call.agent, call.computerUse, call.writable]), [['claude', false, true], ['codex', true, true]]);
  assert.match(work[1].prompt, /이 과제에 한해 Codex의 컴퓨터 사용 도구/);
  assert.match(work[1].prompt, /Mac의 브라우저 앱/);
  assert.match(work[1].prompt, /실제로 열어 본 화면, 누르거나 입력한 것/);
  assert.doesNotMatch(work[0].prompt, /컴퓨터 사용 도구/);
  assert.equal(calls.filter(call => call.computerUse).length, 1, '배정·정리 턴에는 넘어가지 않는다');
  assert.match(calls.find(call => call.stage === 'assign').prompt, /각 과제의 computerUse는 코덱 과제가 실제 화면을/);
  assert.deepEqual(room.tasks.map(item => [item.agent, item.computerUse]), [['claude', undefined], ['codex', true]]);
  const result = room.messages.find(item => item.taskId === codexTask.id && item.author === 'codex');
  assert.equal(result.computerUse, true, '결과 메시지에 컴퓨터 사용 표시');
  assert.equal(codexTask.messages.find(item => item.author === 'codex').computerUse, true);
  assert.equal(room.messages.find(item => item.taskId && item.author === 'claude').computerUse, undefined);
  assert.equal(room.run.computerOff, undefined);
});

test('작업: 사용자가 컴퓨터 사용을 켜고 보내면 배정이 false로 둔 코덱 과제도 켠다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'work-toggle');
  const tasks = [{ agent: 'codex', title: '확인', instruction: '화면을 눌러 봅니다.', computerUse: false }];
  const { app, calls } = fake(args, { assign: JSON.stringify({ message: '맡깁니다.', tasks }) });
  app.start(room, { text: '로그인 화면 고치고 눌러서 확인해 줘', mode: 'work', computerUse: true });
  await until(settled(room));
  assert.equal(room.run.status, 'done');
  assert.match(calls.find(call => call.stage === 'assign').prompt, /사용자가 이번 요청에 컴퓨터 사용을 켰습니다/);
  assert.deepEqual(calls.filter(call => call.computerUse).map(call => [call.agent, call.stage]), [['codex', 'work']]);
  assert.equal(room.tasks[0].computerUse, true);
  assert.equal(room.messages.find(item => item.author === 'user').computerUse, true);
});

test('자동: 진행자가 answer에 컴퓨터 사용을 고르면 코덱이 컴퓨터 사용으로 이어서 답한다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'auto-answer', { coordinator: 'claude' });
  const { app, calls } = fake(args, {
    decide: decision({ action: 'answer', message: '코덱이 브라우저에서 눌러 보고 답하겠습니다.', computerUse: true }),
    direct: (agent, options) => options.computerUse ? '로그인 버튼을 눌러 보니 오류 문구가 보입니다.' : '답했습니다.',
  });
  app.start(room, { text: '로그인 버튼 눌러 보고 어떻게 되는지 알려 줘', mode: 'auto', requestedMode: 'auto' });
  await until(settled(room));
  assert.equal(room.run.status, 'done');
  assert.equal(room.run.action, 'answer');
  assert.deepEqual(calls.map(call => [call.agent, call.stage, call.computerUse]), [['claude', 'decide', false], ['codex', 'direct', true]]);
  assert.match(calls[0].prompt, /코덱은 Mac 화면을 보고 눌러 보거나 입력할 수 있습니다/);
  assert.match(calls[1].prompt, /이번 요청에 한해 Codex의 컴퓨터 사용 도구/);
  const last = room.messages.at(-1);
  assert.equal(last.author, 'codex');
  assert.equal(last.computerUse, true);
  assert.equal(room.messages.at(-2).text, '코덱이 브라우저에서 눌러 보고 답하겠습니다.');
});

test('자동: work 결정의 코덱 과제에 컴퓨터 사용이 넘어가고, 사용자가 켠 자동 메시지도 진행자가 판단한다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'auto-work');
  const tasks = [
    { agent: 'codex', title: '화면 확인', instruction: '설정 화면을 눌러 봅니다.', computerUse: false },
    { agent: 'claude', title: '문서', instruction: '변경 기록', computerUse: false },
  ];
  const { app, calls } = fake(args, { decide: decision({ action: 'work', message: '맡깁니다.', tasks }) });
  app.start(room, { text: '설정 화면 고치고 눌러서 확인해 줘', mode: 'auto', requestedMode: 'auto', computerUse: true });
  await until(settled(room));
  assert.equal(room.run.status, 'done');
  assert.equal(room.run.mode, 'work');
  assert.match(calls[0].prompt, /사용자가 이번 메시지에 컴퓨터 사용을 켰습니다/);
  assert.deepEqual(calls.filter(call => call.stage === 'work').map(call => [call.agent, call.computerUse]), [['codex', true], ['claude', false]]);
  assert.deepEqual(room.tasks.map(item => item.computerUse), [true, undefined]);
});

test('코덱 연결에서 컴퓨터 사용을 쓸 수 없으면 켜지 않고 이유를 한 번 남긴다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'unavailable');
  const tasks = [{ agent: 'codex', title: '화면 확인', instruction: '눌러 봅니다.', computerUse: true }];
  const { app, calls } = fake(args, { decide: decision({ action: 'work', message: '맡깁니다.', tasks }) }, { computerReady: async () => false });
  app.start(room, { text: '화면 고치고 눌러서 확인해 줘', mode: 'auto', requestedMode: 'auto' });
  await until(settled(room));
  assert.equal(room.run.status, 'done');
  assert(calls.every(call => !call.computerUse));
  assert.match(calls[0].prompt, /지금은 컴퓨터 사용을 쓸 수 없습니다/);
  assert.equal(room.tasks[0].computerUse, undefined);
  assert.equal(room.run.computerOff, 'unavailable');
  assert.equal(room.messages.filter(item => item.text === computerOffNotes.unavailable).length, 1);

  // answer도 같습니다: 코덱 컴퓨터 사용 턴 없이 진행자의 답으로 끝납니다. 연결 확인이 실패해도 쓸 수 없는 것으로 봅니다.
  const second = makeRoom(args.store, 'unavailable-answer');
  const answer = fake(args, { decide: decision({ action: 'answer', message: '소스로 보면 오류 문구가 나옵니다.', computerUse: true }) },
    { computerReady: async () => { throw Error('connection check failed'); } });
  answer.app.start(second, { text: '로그인 눌러 보고 알려 줘', mode: 'auto', requestedMode: 'auto' });
  await until(settled(second));
  assert.deepEqual(answer.calls.map(call => call.stage), ['decide']);
  assert.equal(second.run.computerOff, 'unavailable');
  assert.equal(second.messages.at(-1).text, computerOffNotes.unavailable);
});

test('코덱이 꺼진 방에서는 컴퓨터 사용을 켜지 않고 이유를 남긴다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'no-codex', { coordinator: 'claude', enabledAgents: ['anti', 'claude'] });
  let checked = false;
  const { app, calls } = fake(args, { decide: decision({ action: 'answer', message: '소스 기준으로 답합니다.', computerUse: true }) },
    { computerReady: async () => { checked = true; return true; } });
  app.start(room, { text: '화면 눌러 보고 알려 줘', mode: 'auto', requestedMode: 'auto' });
  await until(settled(room));
  assert.equal(checked, false, '코덱이 없으면 연결 확인도 하지 않는다');
  assert.deepEqual(calls.map(call => [call.agent, call.stage]), [['claude', 'decide']]);
  assert.equal(room.run.computerOff, 'no-codex');
  assert.equal(room.messages.at(-1).text, computerOffNotes['no-codex']);
  assert.throws(() => app.start(room, { text: '화면 확인', mode: 'auto', computerUse: true }), /코덱에게/);
});

test('예시 방은 컴퓨터 사용을 받지 않고 과제에도 붙이지 않는다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'demo', { demo: true, workspace: '' });
  let checked = false;
  const { app, calls } = fake(args, {}, { computerReady: async () => { checked = true; return true; } });
  for (const mode of ['work', 'auto', 'team', 'discuss']) {
    assert.throws(() => app.start(room, { text: '화면 고쳐 줘', mode, computerUse: true }), /코덱에게/, mode);
  }
  app.start(room, { text: '화면 고쳐 줘', mode: 'work' });
  await until(settled(room));
  assert.equal(calls.length, 0, '예시 방은 provider를 부르지 않는다');
  assert.equal(checked, false);
  assert(room.tasks.length > 0);
  assert(room.tasks.every(item => item.computerUse === undefined));
  assert.equal(room.run.computerOff, undefined);
});

test('컴퓨터 사용으로 하던 과제를 다시 실행하면 그 과제의 컴퓨터 사용을 이어 쓴다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'retry');
  const tasks = [{ agent: 'codex', title: '화면 확인', instruction: '눌러 봅니다.', computerUse: true }];
  let first = true;
  const { app, calls } = fake(args, {
    assign: JSON.stringify({ message: '맡깁니다.', tasks }),
    work: () => (first ? (first = false, '막혔습니다.\nHABLYU_RESULT blocked') : '완료했습니다.\nHABLYU_RESULT done'),
  });
  app.start(room, { text: '화면 고치고 확인해 줘', mode: 'work' });
  await until(settled(room));
  assert.equal(room.tasks[0].status, 'error');
  app.retryTask(room, room.tasks[0].id);
  await until(settled(room));
  const retried = calls.at(-1);
  assert.equal(retried.stage, 'direct');
  assert.equal(retried.computerUse, true);
  assert.equal(retried.writable, true);
});

test('협업: 진행자 배정 턴에 컴퓨터 사용 기준을 주고 코덱 과제에만 넘긴다', async t => {
  const args = await sandbox(t);
  const room = makeRoom(args.store, 'team');
  const tasks = [
    { agent: 'codex', title: '화면 확인', instruction: '눌러 봅니다.', computerUse: true },
    { agent: 'anti', title: '흐름', instruction: '흐름 점검', computerUse: true },
  ];
  const { app, calls } = fake(args, {
    consult: JSON.stringify({ message: '의견', questions: [] }),
    'team-assign': JSON.stringify({ message: '나눴습니다.', tasks, questions: [] }),
  });
  app.start(room, { text: '팀으로 설정 화면 고치고 확인해 줘', mode: 'team' });
  await until(settled(room));
  assert.equal(room.run.status, 'done');
  assert.match(calls.find(call => call.stage === 'team-assign').prompt, /각 과제의 computerUse는 코덱 과제가/);
  assert.deepEqual(calls.filter(call => call.stage === 'work').map(call => [call.agent, call.computerUse]), [['codex', true], ['anti', false]]);
});
