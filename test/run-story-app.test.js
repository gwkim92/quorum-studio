// 실행 이야기 연결(app.js): 결과 카드에 무엇을 넘기고, 누른 동작을 어디로 보내는지 실제 함수를 떼어 확인한다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import * as cards from '../public/run-card.js';
import * as format from '../public/ui-format.js';
import * as icons from '../public/uistacks-ui.js';
import * as states from '../public/run-state.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const part = (from, to) => {
  const start = app.indexOf(from);
  const end = app.indexOf(to, start);
  assert.ok(start >= 0 && end > start, from);
  return app.slice(start, end);
};

function appWith(t, room, extra = {}) {
  installDom(t);
  const calls = [];
  const context = {
    ...cards, ...format, ...icons, ...states, node, button, room, window: { quorumNativeClassic: true }, calls,
    agentIds: ['codex', 'claude', 'anti'], sending: false, taskRetrying: false, acceptedRun: undefined, gitInfo: { hasChanges: true }, composerError: '',
    retryable: new Set(['error', 'blocked', 'unverified', 'stopped']),
    running: () => ['running', 'stopping'].includes(context.room.run?.status), awaitingRun: () => false,
    taskById: id => context.room.tasks?.find(task => task.id === id),
    preflight: { available: () => true, open: id => calls.push(['preflight', id]) },
    enabledAgentIds: () => ['codex', 'claude', 'anti'], isAgentUnavailable: () => false, isAgentQuotaLimited: () => false,
    route: (id = context.room.id) => '/api/rooms/' + id,
    api: async (path, body) => { calls.push(body === undefined ? [path] : [path, body]); return extra.reply?.(path, body) ?? { ok: true, runId: 'next' }; },
    saveRoomSettings: async patch => { calls.push(['settings', patch]); Object.assign(context.room, patch); return { ok: true }; },
    render() {}, renderComposer() {}, showAppToast: toast => calls.push(['toast', toast]),
    ...extra.context,
  };
  runInNewContext(part('const capabilityLabels =', '// 답변 대기 중인 가장 최근 질문 메시지에서만') + part('let entryRetrying', '// 사용자가 직접 펼치거나 접은 참여자 의견 묶음입니다')
    + '\nObject.assign(globalThis, { needsHost, runCards });', context);
  return { context, calls };
}

const ended = extra => ({ id: 'a', status: 'error', error: 'REVIEW_BLOCKED', reviewStop: 'invalid_report', taskIds: [], lineageId: 'a', ...extra });
const failure = { kind: 'review', retryable: true };
const roomOf = extra => ({
  id: 'r', workspace: '/tmp/shop', messages: [
    { id: 'u', author: 'user', runId: 'a', text: '고쳐줘' }, { id: 'c', author: 'codex', runId: 'a', text: '검토를 마치지 못했습니다. (REVIEW_BLOCKED)', error: true, failure },
  ], tasks: [], history: [], run: ended(), ...extra,
});
const ids = model => model.actions.map(action => action.id + (action.primary ? '*' : ''));

test('같은 요청을 이어서 한 실행은 마지막 카드만 남기고, 진행 중인 실행에는 카드를 두지 않는다', t => {
  const first = ended({ id: 'a' });
  const { context } = appWith(t, roomOf({ history: [first], run: ended({ id: 'b', lineageId: 'a' }) }));
  assert.deepEqual([...context.runCardModels().keys()], ['b']);
  context.room = roomOf({ history: [first], run: { id: 'c', lineageId: 'a', status: 'running' } });
  assert.deepEqual([...context.runCardModels().keys()], []);
  context.room = roomOf({ history: [first], run: { id: 'c', lineageId: 'c', status: 'running' } });
  assert.deepEqual([...context.runCardModels().keys()], ['a'], '새 요청을 하는 동안에도 지난 결과는 남는다');
});

test('질문만 오간 뒤에도 끝나지 않은 실행(openRun)의 카드와 동작이 살아 있다', t => {
  const outcome = { version: 1, state: 'unverified', cause: 'permission_tests', open: [], notes: [], commits: [], actions: [{ id: 'allow_tests_retry', primary: true }, { id: 'accept' }] };
  const work = { id: 'a', lineageId: 'a', status: 'done', outcome };
  const answer = { id: 'b', lineageId: 'b', status: 'done', outcome: { ...outcome, state: 'answered', cause: null, actions: [] } };
  const { context } = appWith(t, roomOf({ history: [work], run: answer, openRun: { id: 'a', status: 'done', outcome } }));
  const models = context.runCardModels();
  assert.deepEqual([...models.keys()], ['a']);
  assert.equal(models.get('a').boxed, true);
  assert.deepEqual(ids(models.get('a')), ['allow_tests_retry*', 'accept']);
  context.room.openRun = null;
  assert.deepEqual(ids(context.runCardModels().get('a')), [], '끝난 일이 되면 이어가기 버튼을 거둔다');
});

// VIS-19: 권한이 없어 멈춘 작업에서 '다시 시도'는 늘 거절됐습니다.
test('권한이 없어 멈춘 실행은 그 권한을 허용하고 이어가며, 이미 켰는데도 막히면 직접 실행을 권한다', async t => {
  const task = { id: 't', status: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell', canRetryHost: true };
  const held = { id: 'c', author: 'claude', runId: 'a', taskId: 't', taskStatus: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell', text: '빌드를 실행해야 합니다.' };
  const { context, calls } = appWith(t, roomOf({ tasks: [task], messages: [held], run: { id: 'a', status: 'blocked', error: 'TASK_BLOCKED', blockedReason: 'permission', blockedNeed: 'testShell', taskIds: ['t'] } }));
  const model = context.runCardModels().get('a');
  assert.deepEqual(ids(model), ['allow_tests_retry*']);
  await context.runCardAct(model.actions[0], 'a', {});
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [['settings', { allowTestShell: true }], ['/api/rooms/r/retry-task', { taskId: 't' }]]);
  const again = context.runCardModels().get('a');
  assert.deepEqual(ids(again), ['host_retry*']);
  await context.runCardAct(again.actions[0], 'a', {});
  assert.deepEqual(calls.at(-1), ['preflight', 't']);
});

test('결과를 보내는 호스트에는 정해진 요청만 보내고, 실행이 바뀌었으면 다시 불러온다', async t => {
  const outcome = { version: 1, state: 'merge_pending', cause: 'merge_conflict', open: [], notes: [], commits: [], actions: [{ id: 'merge_retry', primary: true }, { id: 'discard_copy' }, { id: 'switch_agent' }] };
  const fresh = roomOf({ name: '다시 읽은 세션' });
  let stale = false;
  const { context, calls } = appWith(t, roomOf({ run: { id: 'a', status: 'error', outcome } }), { reply(path, body) {
    if (stale && body) throw Object.assign(Error('상태가 바뀌었습니다.'), { code: 'STALE_RUN' });
    if (path.endsWith('worktree-discard')) return { ok: true, patch: 'cart.patch' };
    return body ? undefined : fresh;
  } });
  await context.runCardAct({ id: 'merge_retry' }, 'a', {});
  await context.runCardAct({ id: 'discard_copy' }, 'a', {});
  await context.runCardAct({ id: 'switch_agent' }, 'a', { agent: 'claude' });
  assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(([path]) => path !== 'toast'))), [
    ['/api/rooms/r/worktree-remerge', { runId: 'a', confirmed: true }], ['/api/rooms/r/worktree-discard', { runId: 'a', confirmed: true }],
    ['/api/rooms/r/run-action', { runId: 'a', action: 'switch_agent', agent: 'claude' }],
  ]);
  assert.match(calls.find(([path]) => path === 'toast')[1].body, /cart\.patch/u, '버린 내용을 저장한 파일을 알린다');
  assert.equal(context.acceptedRun.id, 'next');
  stale = true;
  await assert.rejects(context.runCardAct({ id: 'accept' }, 'a', {}), /상태가 바뀌었습니다\. 지금 상태를 다시 불러왔습니다/u);
  assert.equal(context.room, fresh);
});

test('상단 바와 상태 줄은 목록과 같은 기준으로 상태를 정하고, 끝나지 않은 일은 뒤에 질문해도 남는다', t => {
  installDom(t);
  const context = { ...states, room: null, rooms: [], byId: (list, id) => list.find(item => item.id === id) };
  runInNewContext(part('function currentStateKey()', 'const awaitingRun ='), context);
  assert.equal(context.currentStateKey(), 'idle');
  // 결과를 보내지 않는 호스트: 답은 끝났지만 확인이 남은 세션을 목록과 똑같이 읽습니다.
  context.room = { id: 'r', run: { id: 'a', status: 'done' } };
  context.rooms = [{ id: 'r', status: 'done', attention: 'review' }];
  assert.equal(context.currentStateKey(), states.sessionStateKey(context.rooms[0]));
  context.room = { id: 'r', run: { id: 'b', status: 'done', outcome: { state: 'answered' } }, openRun: { id: 'a', status: 'blocked', outcome: { state: 'needs_fix' } } };
  assert.equal(context.currentStateKey(), 'needs_fix');
  context.room = { id: 'r', run: { id: 'c', status: 'running', mcpPermissions: [{}] } };
  assert.equal(context.currentStateKey(), 'approval');
});

test('작업 대화의 이어가기 버튼은 막은 권한을 허용하는 버튼이 된다', t => {
  installDom(t);
  const nodes = new Map();
  const $ = id => nodes.get(id) || nodes.set(id, node('button')).get(id);
  const task = { id: 't', status: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell' };
  const context = {
    $, ...cards, ...states, room: { workspace: '/tmp/shop' }, retryable: new Set(['blocked']), taskRetrying: false, sending: false, enablingTaskId: '',
    running: () => false, canEnableRetry: value => value.blockedNeed === 'testShell', enableLabel: () => cards.permissionAction('testShell'),
  };
  runInNewContext(part('function renderTaskRecovery(', 'function renderSplitTask('), context);
  context.renderTaskRecovery('split-', task);
  assert.equal($('split-task-recovery').hidden, false);
  assert.equal($('split-retry-task').textContent, '테스트 허용하고 이어서');
  context.renderTaskRecovery('', { ...task, blockedNeed: '', workflowId: 'w' });
  assert.equal($('retry-task').textContent, '남은 단계 이어서 실행');
});

test('서버가 코드만 보낸 오류도 사람이 읽을 문장으로 보인다', async t => {
  const client = await import('../public/api-client.js?error-test');
  const reply = { status: 400, body: { error: 'RETRY_GRANT', code: 'RETRY_GRANT' } };
  t.mock.method(globalThis, 'fetch', async url => url === '/api/local-auth/status'
    ? Response.json({ authenticated: true }) : Response.json(reply.body, { status: reply.status }));
  const error = await client.api('/api/rooms/r/retry-task', {}).catch(value => value);
  assert.match(error.message, /권한을 허용한 뒤/u);
  assert.equal(error.code, 'RETRY_GRANT');
  reply.body = { error: 'SOMETHING_NEW', code: 'SOMETHING_NEW' };
  assert.doesNotMatch((await client.api('/api/rooms/r/x', {}).catch(value => value)).message, /[A-Z_]{4,}/u);
  reply.body = { error: '입력 내용을 확인하세요.', code: 'INVALID_INPUT' };
  assert.equal((await client.api('/api/rooms/r/x', {}).catch(value => value)).message, '입력 내용을 확인하세요.');
});

test('답변 아래의 까닭은 카드가 말하지 않을 때만 한 줄로 남고, 남길 글이 없으면 자리를 비운다', t => {
  const { context } = appWith(t, roomOf());
  const item = node('article');
  const body = node('div', 'message-body');
  item.append(body);
  const entry = context.room.messages[1];
  const trouble = cards.replyTrouble(entry);
  const card = context.runCardModels().get('a');
  context.renderReplyNote(item, entry, { trouble, covered: context.coveredByCard(card, trouble, true) });
  assert.equal(item.querySelector('.reply-note'), null);
  assert.equal(item.hidden, true, '오류 문장뿐인 답변은 카드가 대신한다');
  context.renderReplyNote(item, entry, { trouble, covered: false, retryOpen: true });
  assert.equal(item.hidden, false);
  assert.equal(item.querySelectorAll('.reply-note').length, 1);
  assert.doesNotMatch(item.querySelector('.reply-note').textContent, /[A-Z]{4,}/u, '코드를 보이지 않는다');
  context.renderReplyNote(item, entry, { trouble, covered: false, retryOpen: false });
  assert.equal(item.querySelectorAll('.reply-note').length, 1);
  assert.equal(item.querySelector('.reply-note button'), null);
});
