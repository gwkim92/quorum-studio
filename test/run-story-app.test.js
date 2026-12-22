// 실행 이야기 연결(app.js): 결과 카드에 무엇을 넘기고, 누른 동작을 어디로 보내는지 실제 함수를 떼어 확인한다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import * as cards from '../public/run-card.js';
import * as choices from '../public/diff-review-ui.js';
import * as diff from '../public/diff.js';
import * as format from '../public/ui-format.js';
import * as icons from '../public/uistacks-ui.js';
import * as rules from '../public/layout-rules.js';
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
    ...cards, ...choices, ...format, ...icons, ...states, node, button, room, URLSearchParams, window: { quorumNativeClassic: true }, calls,
    agentIds: ['codex', 'claude', 'anti'], sending: false, taskRetrying: false, acceptedRun: undefined, gitInfo: { isGit: true, changedCount: 1, files: [{ path: 'src/cart.js' }] }, composerError: '',
    retryable: new Set(['error', 'blocked', 'unverified', 'stopped']),
    running: () => ['running', 'stopping'].includes(context.room.run?.status), awaitingRun: () => false,
    taskById: id => context.room.tasks?.find(task => task.id === id),
    preflight: { available: () => true, open: id => calls.push(['preflight', id]) },
    enabledAgentIds: () => ['codex', 'claude', 'anti'], isAgentUnavailable: () => false, isAgentQuotaLimited: () => false,
    route: (id = context.room.id) => '/api/rooms/' + id,
    api: async (path, body) => { calls.push(body === undefined ? [path] : [path, body]); return extra.reply?.(path, body) ?? { ok: true, runId: 'next' }; },
    saveRoomSettings: async patch => { calls.push(['settings', patch]); Object.assign(context.room, patch); return { ok: true }; },
    openModal: dialog => { dialog.open = true; }, fetchGitInfo: async id => calls.push(['git', id]),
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

const plain = value => JSON.parse(JSON.stringify(value));
const changed = { kind: 'git', files: [{ path: 'src/cart.js', before: '', after: ' M' }], preexisting: 1 };
const record = { files: [
  { path: 'src/cart.js', kind: 'modify', undone: false, maybeMine: false, changedSince: false }, { path: 'docs/memo.md', kind: 'modify', undone: false, maybeMine: true, changedSince: false },
  { path: 'src/price.js', kind: 'modify', undone: true, maybeMine: false, changedSince: false }, { path: 'src/late.js', kind: 'modify', undone: true, maybeMine: false, changedSince: true },
], unrecorded: [], commits: [] };
const picker = () => document.querySelector('dialog');
const confirmPick = () => picker().querySelector('form').dispatch('submit');

// GAP-06, FLOW-03: 되돌리기는 고른 파일만 이름을 대고 보냅니다.
test('되돌리기는 파일을 고르게 한 뒤 고른 파일만 보내고, 취소하면 되돌렸던 파일만 다시 가져온다', async t => {
  const run = { id: 'a', status: 'done', changes: changed, undo: { files: 2, maybeMine: 1, undone: 2 }, checkpoint: { id: 'c' } };
  const { context, calls } = appWith(t, roomOf({ run }), { reply: (path, body) => (body ? {} : record) });
  await context.runCardAct({ id: 'undo' }, 'a', {});
  assert.deepEqual(calls, [['/api/rooms/r/rollback?runId=a']], '고르기 전에는 아무것도 바꾸지 않는다');
  await confirmPick();
  assert.deepEqual(plain(calls.slice(1)), [['/api/rooms/r/rollback', { runId: 'a', files: ['src/cart.js'] }], ['git', 'r']]);
  calls.length = 0;
  await context.runCardAct({ id: 'redo' }, 'a', {});
  assert.deepEqual(plain(calls), [['/api/rooms/r/rollback?runId=a'], ['/api/rooms/r/rollback', { runId: 'a', files: ['src/price.js'], redo: true }], ['git', 'r']]);
});

test('파일별 기록이 없는 호스트에서는 무엇이 사라지는지 보인 뒤 실행 전체를 되돌린다', async t => {
  const rolled = [];
  const { context } = appWith(t, roomOf({ run: { id: 'a', status: 'done', changes: changed, checkpoint: { id: 'c' } } }), { context: { rollbackRun: async run => { rolled.push(run.id); } } });
  await context.runCardAct({ id: 'undo' }, 'a', {});
  assert.deepEqual(rolled, []);
  assert.match(picker().textContent, /직접 고친 내용이 있으면 함께 사라지며/u);
  await confirmPick();
  assert.deepEqual(rolled, ['a']);
});

// FLOW-13: 커밋 버튼이 영어 초안과 섞인 목록 대신 이 실행의 파일과 요청에서 만든 메시지로 시작합니다.
test('커밋은 이 실행이 바꾼 파일과 요청에서 만든 메시지로 시작하고, 직접 고쳤을 수 있는 파일은 빼 둔다', async t => {
  const found = { branch: 'main', files: [{ path: 'src/cart.js', after: ' M' }, { path: 'docs/memo.md', after: ' M' }, { path: 'other.js', after: ' M' }] };
  const run = { id: 'a', status: 'done', request: '할인을 고쳐줘', changes: { ...changed, files: [...changed.files, { path: 'docs/memo.md', after: ' M' }] }, undo: { files: 2, maybeMine: 1, undone: 0 } };
  const { context, calls } = appWith(t, roomOf({ run }), { reply: (path, body) => (body ? { committed: true } : path.endsWith('/git-workflow') ? found : record) });
  await context.runCardAct({ id: 'commit' }, 'a', {});
  assert.equal(picker().querySelector('input[name="message"]').value, '할인을 고쳐줘');
  await confirmPick();
  assert.deepEqual(plain(calls.slice(-2)), [['/api/rooms/r/git-commit', { message: '할인을 고쳐줘', files: ['src/cart.js'] }], ['git', 'r']]);
});

test('바꾼 파일을 모두 커밋한 실행에는 커밋 버튼을 두지 않는다', t => {
  const run = { id: 'a', status: 'done', changes: changed, checkpoint: { id: 'c' } };
  const { context } = appWith(t, roomOf({ run }));
  assert.ok(ids(context.runCardModels().get('a')).includes('commit'));
  context.gitInfo = { isGit: true, changedCount: 1, files: [{ path: 'other.js' }] };
  assert.ok(!ids(context.runCardModels().get('a')).includes('commit'));
  context.gitInfo = { isGit: true, changedCount: 90, files: [{ path: 'other.js' }] };
  assert.ok(ids(context.runCardModels().get('a')).includes('commit'), '목록이 잘렸으면 남아 있을 수 있다');
});

// 변경 내용 칸: renderDiff는 받은 내용과 버튼 이름만 적는 대역을 씁니다.
function diffApp(t, room, reply) {
  installDom(t);
  const calls = [];
  const els = { changesSection: node('section'), detailEl: node('p'), listEl: node('ul'), viewerEl: node('div') };
  els.changesSection.append(els.detailEl, els.listEl, els.viewerEl);
  let drawn;
  const context = {
    ...choices, ...states, node, button, room, URLSearchParams, sending: false, diffReviewUi: undefined,
    statusText: (element, text) => { element.textContent = text; }, running: () => context.room.run?.status === 'running',
    route: () => '/api/rooms/r', api: async (path, body) => { calls.push(body === undefined ? path : [path, body]); return reply(path, body); },
    changeLabel: () => '변경', pathCode: path => node('code', 'path-code', path), revealDiff() {}, showRun() {}, openUndo() {}, redoRun() {}, mergeRunCopy() {},
    restoreRunFiles: async (run, files, options) => { calls.push(['restore', files, options.redo]); },
    renderDiff(viewer, result, options = {}) { drawn = { result, ...options }; viewer.replaceChildren(node('pre', '', result.content || result.kind)); },
  };
  runInNewContext(part('// 이 실행이 바꾸기 전 내용이 남아 있지 않으면', '// 파일을 고르면 Diff가 보이도록') + part('// 실행이 바꾼 파일 목록을 어떻게 얻었는지', 'function syncRequestToggle('), context);
  return { context, calls, els, drawn: () => drawn };
}
const work = extra => ({ id: 'a', mode: 'work', status: 'done', changes: changed, ...extra });

// FLOW-03: 되돌리기 버튼은 보이는 내용과 같은 기록이 있을 때만, 무엇으로 돌아가는지 적어 둡니다.
test('실행의 변경 내용은 그 실행의 기록에서 읽고, 되돌리기 버튼에 무엇으로 돌아가는지 적는다', async t => {
  let undone = false;
  const { context, calls, els, drawn } = diffApp(t, roomOf({ run: work() }), path => ({ path: 'src/cart.js', kind: 'diff', content: '+1', runId: 'a', undone, changedSince: false }));
  await context.loadFileDiff(work(), 'src/cart.js', els.viewerEl, els.listEl);
  assert.deepEqual(calls, ['/api/rooms/r/diff?path=src%2Fcart.js&runId=a']);
  assert.equal(drawn().restore.label, '이 실행 전으로 되돌리기');
  undone = true;
  await drawn().onRestore('src/cart.js');
  assert.deepEqual(plain(calls[1]), ['restore', ['src/cart.js'], false]);
  assert.equal(drawn().restore.label, '되돌리기 취소', '되돌린 뒤에는 같은 자리에서 취소할 수 있다');
  context.room.run = { id: 'b', status: 'running' };
  await context.loadFileDiff(work(), 'src/cart.js', els.viewerEl, els.listEl);
  assert.equal(drawn().restore, undefined, '실행하는 동안에는 파일을 건드리지 않는다');
});

test('기록과 다른 내용을 보일 때는 되돌리기 버튼 없이 무엇과 비교했는지 적는다', async t => {
  let reply = { path: 'src/cart.js', kind: 'diff', content: '+1' };
  const { context, els, drawn } = diffApp(t, roomOf({ run: work() }), () => { if (reply instanceof Error) throw reply; return reply; });
  const open = run => context.loadFileDiff(run, 'src/cart.js', els.viewerEl, els.listEl);
  await open(work());
  assert.equal(drawn().restore, undefined);
  assert.match(drawn().note, /마지막 커밋과 비교한 내용/u);
  await open(null);
  assert.equal(drawn().restore, undefined, '커밋하지 않은 변경 보기에는 되돌리기를 두지 않는다');
  assert.equal(drawn().note, '');
  reply = { path: 'src/cart.js', kind: 'diff', content: '+1', runId: 'a', undone: false, changedSince: true };
  await open(work());
  assert.equal(drawn().restore, undefined);
  assert.match(drawn().note, /다시 바뀐 파일/u);
  reply = Object.assign(Error('기록 없음'), { code: 'UNDO_NO_RECORD' });
  await open(work());
  assert.equal(drawn().result.kind, 'missing');
  assert.doesNotMatch(app, /restore-file/u, '사본 없이 마지막 커밋으로 덮어쓰는 요청은 쓰지 않는다');
});

// code-3: 다른 창의 변화나 서버의 주기적 전송이 올 때마다 펼친 내용이 닫혔습니다.
test('펼쳐 둔 변경 내용은 상태가 다시 와도 그대로이고, 되돌린 뒤에만 새로 읽는다', async t => {
  let content = '+1';
  const { context, calls, els } = diffApp(t, roomOf({ run: work() }), () => ({ path: 'src/cart.js', kind: 'diff', content, runId: 'a', undone: content !== '+1', changedSince: false }));
  const draw = run => context.renderRunChanges(run, els);
  draw(work({ undo: { files: 1, undone: 0 } }));
  await els.listEl.querySelector('.change-file-btn').click();
  await new Promise(setImmediate);
  const shown = els.viewerEl.firstElementChild;
  const row = els.listEl.querySelector('.change-file-btn');
  assert.equal(shown.textContent, '+1');
  draw(work({ undo: { files: 1, undone: 0 } }));
  await new Promise(setImmediate);
  assert.equal(els.viewerEl.firstElementChild, shown);
  assert.equal(els.listEl.querySelector('.change-file-btn'), row, '목록의 초점도 남는다');
  assert.equal(calls.length, 1);
  content = '-1';
  draw(work({ undo: { files: 0, undone: 1 } }));
  await new Promise(setImmediate);
  assert.equal(els.viewerEl.textContent, '-1');
  assert.equal(els.viewerEl.hidden, false);
  draw({ ...work(), id: 'other' });
  assert.equal(els.viewerEl.hidden, true, '다른 실행을 고르면 닫는다');
});

// code-22: 한 번 읽지 못했다고 알던 브랜치와 변경 수를 지웠습니다.
test('Git 상태를 읽지 못하면 한 번 더 읽고, 그래도 안 되면 마지막 상태를 남긴다', async t => {
  let failures = 1;
  const known = { isGit: true, branch: 'main' };
  const context = { room: { id: 'r', workspace: '/tmp/shop' }, gitInfo: known, projectMcpUi: { refresh() {} }, render() {}, route: id => '/api/rooms/' + id,
    api: async () => { if (failures-- > 0) throw Error('일시 오류'); return { isGit: true, branch: 'next' }; } };
  runInNewContext(part('async function fetchGitInfo(', 'async function selectRoom('), context);
  await context.fetchGitInfo('r');
  assert.equal(context.gitInfo.branch, 'next');
  context.gitInfo = known;
  failures = 2;
  await context.fetchGitInfo('r');
  assert.equal(context.gitInfo, known);
});

// ── 실행 중 화면 ──
function liveRoom(extra = {}) {
  const at = new Date(Date.now() - 65000).toISOString();
  return {
    id: 'r', workspace: '/tmp/shop', history: [], messages: [{ id: 'u', author: 'user', runId: 'a', text: '고쳐줘' }],
    tasks: [
      { id: 't1', agent: 'codex', title: '원인 조사', status: 'done', runId: 'a', createdAt: at, messages: [{ id: 'm1', author: 'codex', runId: 'a', text: '찾았습니다.' }] },
      { id: 't2', agent: 'claude', title: '순서 수정', status: 'running', runId: 'a', createdAt: at, messages: [{ id: 'm2', author: 'claude', runId: 'a', pending: true, text: '고치는 중' }] },
      { id: 't3', agent: 'anti', title: '검수', status: 'queued', createdAt: at, messages: [] },
    ],
    run: {
      id: 'a', status: 'running', stage: 'work', mode: 'work', startedAt: at, taskIds: ['t1', 't2', 't3'],
      progress: { claude: { kind: 'editing', label: '파일 수정', detail: '/tmp/shop/src/cart.js', taskId: 't2', messageId: 'm2', updatedAt: at } },
    },
    ...extra,
  };
}

function feedOf(t, room) {
  installDom(t);
  const context = {
    ...rules, ...format, room, sessionMail: { feed: () => [] }, running: () => ['running', 'stopping'].includes(context.room.run?.status),
    taskById: id => context.room.tasks.find(task => task.id === id),
  };
  runInNewContext(part('// 이번 실행에서 작업을 맡은', '// 지금 실행이 하는 일을') + part('function roomFeedEntries(', 'function renderFullAccessToggle('), context);
  return { ...context, feed: () => [...context.roomFeedEntries()] };
}

// VIS-03: 같은 작업이 대화에 두 번 그려졌습니다.
test('진행 중인 작업의 답은 호스트가 어디에 보내든 대화에 하나만 보인다', t => {
  const context = feedOf(t, liveRoom());
  const replies = () => context.feed().filter(entry => entry.author === 'claude');
  assert.deepEqual(replies().map(entry => [entry.id, entry.taskId, entry.text]), [['m2', 't2', '고치는 중']], '작업 대화에만 쌓는 호스트');
  context.room.tasks[1].messages[0].text = '고치는 중입니다';
  assert.equal(replies()[0].text, '고치는 중입니다');
  context.room.messages.push({ id: 'm2', author: 'claude', runId: 'a', taskId: 't2', pending: true, text: '고치는 중' });
  assert.equal(replies().length, 1, '공용 대화에도 보내는 호스트');
  assert.deepEqual(context.feed().map(entry => entry.id), ['u', 'm2'], '시작하지 않은 작업과 끝난 작업은 만들지 않는다');
});

test('결과를 남기지 못하고 멈춘 작업의 글은 대화에 남고, 결과가 오면 그것만 보인다', t => {
  const room = liveRoom();
  room.run.status = 'stopped';
  Object.assign(room.tasks[1], { status: 'stopped' });
  Object.assign(room.tasks[1].messages[0], { pending: false, interrupted: true });
  const context = feedOf(t, room);
  assert.deepEqual(context.feed().map(entry => entry.id), ['u', 'm1', 'm2']);
  room.messages.push({ id: 'done1', author: 'codex', runId: 'a', taskId: 't1', text: '찾았습니다.' }, { id: 'done2', author: 'claude', runId: 'a', taskId: 't2', text: '중단했습니다.', interrupted: true });
  assert.deepEqual(context.feed().map(entry => entry.id), ['u', 'done1', 'done2']);
});

// VIS-20: 끝난 작업마다 '완료 · 0초'로 보였습니다.
test('작업에 걸린 시간은 작업의 시각으로 세고, 이 실행의 것이 아니거나 모르면 적지 않는다', t => {
  const room = liveRoom();
  Object.assign(room.tasks[0], { startedAt: '2026-12-23T01:00:00Z', endedAt: '2026-12-23T01:02:13Z' });
  const same = '2026-12-23T01:02:13Z';
  room.tasks[0].messages[0].at = same;
  const context = feedOf(t, room);
  const badge = extra => context.taskResultBadge({ id: 'x', author: 'codex', runId: 'a', taskId: 't1', at: same, ...extra });
  assert.deepEqual({ ...badge() }, { order: '작업 1/3', badge: '완료 · 2분 13초', state: 'done' });
  room.tasks[0].runId = 'later';
  assert.equal(badge().badge, '완료', '다시 실행한 작업의 시각을 지난 실행에 쓰지 않는다');
  // 작업 시각을 남기지 않는 호스트는 요청과 결과의 시각이 다르면 그 차이로 센다.
  Object.assign(room.tasks[0], { runId: 'a', startedAt: undefined, endedAt: undefined });
  assert.equal(badge({ at: '2026-12-23T01:02:28Z' }).badge, '완료 · 15초');
});

test('표시줄은 상태 그림, 차례, 하는 일, 만지는 파일과 단계 막대를 한 번만 그린다', t => {
  installDom(t);
  const nodes = new Map();
  const $ = id => nodes.get(id) || nodes.set(id, node('div')).get(id);
  const opened = [];
  const context = {
    $, ...rules, ...format, ...icons, ...states, ...cards, ...diff, node, button, people: { claude: { name: '클로' }, codex: { name: '코덱' } }, agentIds: ['anti', 'claude', 'codex'],
    room: liveRoom(), sending: false, acceptedRun: null, awaitingRun: () => false, showRunTasks: () => opened.push('tasks'),
    taskById: id => context.room.tasks.find(task => task.id === id),
    running: () => ['running', 'stopping'].includes(context.room.run?.status), setInterval: () => {},
    document: { ...globalThis.document, querySelectorAll: () => [$('run-live-elapsed'), ...$('run-live-agents').querySelectorAll('[data-age]')] },
  };
  runInNewContext(part('function statusText(', 'function renderStatusParts(') + part('// 상태 그림과 말을 한자리에', 'const route =')
    + part('function renderProgressTimes(', '// 이번 실행에서 작업을') + part('// 지금 실행이 하는 일을', '// 작업 대화 아래의 이어가기 줄입니다'), context);
  context.renderRunStrip();
  assert.equal($('room-progress').hidden, false);
  assert.equal($('run-live-state').querySelector('.state-word').textContent, '진행 중');
  assert.deepEqual([$('run-live-count').textContent, $('run-live-stage').textContent], ['작업 2/3', '순서 수정']);
  const doing = $('run-live-agents').children[0];
  assert.equal(doing.textContent, '클로파일 수정src/cart.js1분 5초 전');
  assert.equal($('run-live-elapsed').textContent, '전체 1분 5초');
  const rail = $('run-live-rail').querySelector('.workflow-rail');
  assert.equal(rail.querySelectorAll('.workflow-segment').length, 3);
  assert.equal(rail.getAttribute('aria-label'), '작업 3개 중 1개 완료 · 작업 보기');
  rail.click();
  assert.deepEqual(opened, ['tasks']);
  context.renderRunStrip();
  assert.equal($('run-live-agents').children[0], doing, '같은 내용이면 다시 그리지 않는다');
  // 여럿이 일할 때는 이름과 하는 일만 두고, 응답이 끊긴 에이전트는 얼마나 됐는지 알린다.
  Object.assign(context.room.run.progress, { codex: { ...context.room.run.progress.claude, kind: 'executing', label: '명령 실행', detail: 'npm test', health: 'delayed' } });
  context.renderRunStrip();
  assert.deepEqual($('run-live-agents').children.map(item => [item.dataset.tone, item.textContent]), [[undefined, '클로파일 수정src/cart.js'], ['attention', '코덱1분 5초째 응답이 없습니다.']]);
  context.room.run = { id: 'b', status: 'running', stage: 'decide', mode: 'auto', progress: {}, startedAt: context.room.run.startedAt };
  context.renderRunStrip();
  assert.equal($('run-live-elapsed').textContent, '1분 5초');
  assert.deepEqual([$('run-live-count').hidden, $('run-live-stage').textContent, $('run-live-rail').hidden], [true, '할 일 정하는 중', true]);
  context.room.run.status = 'done';
  context.renderRunStrip();
  assert.equal($('room-progress').hidden, true);
});
