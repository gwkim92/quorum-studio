// 짝지은 기기(/studio)의 요청은 정해 둔 필드만 받습니다(web/remote_policy.rs). 그 밖의 필드가 하나라도 있으면 Mac에 묻지도 않고 거절되므로,
// 화면이 보내는 요청이 그 목록을 벗어나지 않는지 확인합니다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { composerRequest, inlinePlanSelection } from '../public/composer-extras.js';
import { RUN_ACTIONS } from '../public/run-state.js';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const policy = readFileSync(new URL('../crates/quorum-native/src/web/remote_policy.rs', import.meta.url), 'utf8').split('#[cfg(test)]')[0];
const part = (head, end) => {
  const from = app.indexOf(head);
  assert.notEqual(from, -1, head);
  return app.slice(from, app.indexOf(end, from) + end.length);
};
const plain = value => JSON.parse(JSON.stringify(value));
// 요청 하나에 받는 필드입니다. 동작의 이름과 설명 뒤에 필드 이름의 목록이 옵니다.
const accepted = action => /&\[([^\]]*)\]/u.exec(policy.slice(policy.lastIndexOf(`"${action}" => `)))[1].match(/\w+/gu);

// 고른 작업을 함께 보내지 않으면 호스트는 어느 작업을 시작해도 되는지 알 수 없습니다. Mac의 질문에도 여기서 보낸 작업이 적힙니다.
test('계획이 확인을 기다리면 짝지은 기기의 글도 화면에서 고른 작업만 알린다', async () => {
  const tasks = [{ id: 't1', instruction: '고치세요.' }, { id: 't2', instruction: '확인하세요.' }];
  const send = async (studioPage, plan, displayed = 'p1') => {
    const sent = [], fields = { draft: { value: '이 계획에서 무엇이 바뀌나요?' } };
    const scope = {
      room: { id: 'a', plan }, opening: null, studioPage, sending: false, savingComputerUse: false, composerTaskId: '', composerError: '', inlinePlanId: displayed,
      inlinePlanDrafts: new Map(tasks.map(task => [task.id, { checked: task.id === 't2', instruction: task.instruction }])), inlinePlanSelection, composerRequest, roomCommands: () => [],
      $: id => (fields[id] ??= { value: '', textContent: '', hidden: true }), folderProblem: () => '', running: () => false, awaitingRun: () => false, readOnlyTask: () => false,
      composerExtras: { isUploading: () => false, getOutgoingAttachments: () => [], hideMentionPopover() {}, clearAttachments() {} }, citationsUi: undefined, voiceUi: undefined,
      window: { quorumNativeClassic: true }, nativeBrowserRequest: () => false, clearContinuation() {}, nameFromRequest: async () => {}, route: id => '/api/rooms/' + id, draftScope: id => id, savedDraft: () => '', keepDraft() {},
      renderComposer() {}, renderTask() {}, render() {}, takeRoom() {}, api: async (path, body) => { if (body) sent.push(plain(body)); return { runId: 'r1' }; },
    };
    runInNewContext(part('async function sendMessage(', '\n}\n') + '\nglobalThis.send = sendMessage;', scope);
    await scope.send({ textarea: fields.draft });
    assert.equal(scope.composerError, '');
    return sent[0];
  };
  const waiting = { id: 'p1', status: 'pending', tasks };
  const fields = accepted('message" | "messages');
  for (const studioPage of [true, false]) {
    const body = await send(studioPage, waiting);
    assert.equal(body.text, '이 계획에서 무엇이 바뀌나요?');
    assert.deepEqual(body.planSelection, { planId: 'p1', taskIds: ['t2'] }, '고르지 않은 작업은 알리지 않는다');
    assert.deepEqual(Object.keys(body).filter(key => !fields.includes(key)), []);
    assert.deepEqual((await send(studioPage, waiting, 'p0')).planSelection.taskIds, [], '아직 보여 주지 않은 계획의 작업은 고른 것이 아니다');
    assert.equal('planSelection' in await send(studioPage, { ...waiting, status: 'approved' }), false);
  }
});

// 무엇을 할지 정하기 전에 멈춘 실행은 이어서 진행하면 기다리는 계획을 시작할 수 있습니다. 그 뒤에 선택을 해제한 작업까지 시작하지 않도록 지금 고른 작업을 함께 보냅니다.
test('멈춘 실행을 이어가거나 다시 시도할 때도 지금 고른 작업만 알린다', async () => {
  const tasks = [{ id: 't1', instruction: '고치세요.' }, { id: 't2', instruction: '확인하세요.' }];
  const press = async (call, plan) => {
    const sent = [];
    const scope = {
      room: { id: 'a', plan }, inlinePlanId: 'p1', inlinePlanSelection, RUN_ACTIONS,
      inlinePlanDrafts: new Map(tasks.map(task => [task.id, { checked: task.id === 't2', instruction: task.instruction }])),
      running: () => false, sending: false, awaitingRun: () => false, route: id => '/api/rooms/' + id, noteAccepted() {}, takeRoom() {}, render() {}, restChat() {},
      api: async (path, body) => { sent.push({ action: path.split('/').at(-1), body: plain(body) }); return { runId: 'r2' }; },
    };
    runInNewContext(part('function planTasksNow(', '\n}\n') + part('const restartActions =', '\n') + part('async function requestRunAction(', '\n}\n')
      + part('let entryRetrying =', '\n') + part('async function retryEntry(', '\n}\n') + '\nObject.assign(globalThis, { requestRunAction, retryEntry });', scope);
    await call(scope);
    return sent[0];
  };
  const waiting = { id: 'p1', status: 'pending', tasks };
  const action = (id, options) => scope => scope.requestRunAction({ id }, { id: 'r1' }, options);
  const choice = { planId: 'p1', taskIds: ['t2'] };
  for (const [call, name, body] of [
    [action('resume'), 'resume', { runId: 'r1', action: 'resume' }],
    [action('switch_agent', { agent: 'claude' }), 'switch_agent', { runId: 'r1', action: 'switch_agent', agent: 'claude' }],
    [scope => scope.retryEntry({ id: 'm1' }), 'retry-message', { messageId: 'm1' }],
  ]) {
    const { body: sent } = await press(call, waiting);
    assert.deepEqual(sent, { ...body, planSelection: choice }, name);
    assert.deepEqual(Object.keys(sent).filter(key => !accepted(name).includes(key)), [], name);
    for (const plan of [null, { ...waiting, status: 'approved' }]) assert.deepEqual((await press(call, plan)).body, body, name + ': 기다리는 계획이 없으면 전과 같다');
  }
  // 이미 정한 일을 끝내거나 다시 검토하는 요청은 계획을 시작하지 않습니다.
  for (const id of ['accept', 'retry_review', 'fix_findings']) assert.deepEqual((await press(action(id), waiting)).body, { runId: 'r1', action: id });
});

// 병합하면서 작업 사본까지 지우는 요청은 짝지은 기기에서 받지 않습니다. 병합만 하는 요청은 Mac에서 한 번 묻고 받습니다.
test('짝지은 기기에서는 작업 사본을 지우지 않고 병합만 한다', async () => {
  const merge = async studioPage => {
    const asked = [], sent = [];
    let click;
    runInNewContext(part('function agreeToMerge(', '\n}\n') + part("$('task-worktree-merge')?.addEventListener(", '\n});'), {
      studioPage, $: () => ({ addEventListener: (_, act) => { click = act; } }), window: { confirm: text => asked.push(text) },
      api: async (path, body) => { if (body) sent.push(plain(body)); return { canMerge: true, worktreeBranch: 'quorum/t1', aheadCount: 2, mainBranch: 'main' }; },
      room: { id: 'r1' }, sessionTaskId: 't1', taskById: () => ({ id: 't1', worktree: '/copies/t1' }), route: () => '/api/rooms/r1', running: () => false, sending: false,
      fetchGitInfo: async () => {}, render() {}, takeRoom() {}, statusText() {},
    });
    await click();
    return { asked: asked[0], sent };
  };
  const remote = await merge(true);
  assert.deepEqual(Object.keys(remote.sent[0]).filter(key => !accepted('worktree-merge').includes(key)), []);
  assert.doesNotMatch(remote.asked, /정리/u, '하지 않는 일을 묻지 않는다');
  assert.deepEqual((await merge(false)).sent, [{ worktree: '/copies/t1', cleanup: true }]);
  assert.match(part('function renderTask(', '\n}\n'), /\$\('task-worktree-remove'\)\.hidden = studioPage;/u);
});

// 화면이 스스로 보내는 요청입니다. 세션을 열 때마다 거절된 요청이 콘솔에 쌓였습니다.
test('Mac에서만 받는 요청은 짝지은 기기에서 보내지 않는다', async t => {
  const calls = [];
  const before = { location: globalThis.location, fetch: globalThis.fetch };
  t.after(() => Object.assign(globalThis, before));
  Object.assign(globalThis, { location: { pathname: '/studio', origin: 'https://mac.test' }, fetch: async path => { calls.push(path); return { ok: true, json: async () => ({}) }; } });
  const client = await import('../public/api-client.js?paired');
  client.startStudioSession('0'.repeat(32));
  for (const name of ['project-mcp', 'project-cli', 'daemons', 'seen', 'settings']) {
    assert.doesNotMatch(policy, new RegExp(`"${name}"`, 'u'), name + ': 이제 받는 요청이면 화면도 보내야 한다');
    await assert.rejects(client.api('/api/rooms/r1/' + name), { status: 403, message: /Mac에서 사용하세요/u });
  }
  assert.deepEqual(calls, []);
  await client.api('/api/rooms/r1/git-info');
  await client.api('/api/rooms/r1');
  assert.deepEqual(calls, ['/api/rooms/r1/git-info', '/api/rooms/r1']);
});
