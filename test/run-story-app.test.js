// 실행 이야기 연결(app.js): 결과 카드에 무엇을 넘기고, 누른 동작을 어디로 보내는지 실제 함수를 떼어 확인한다.
import { readGitInfo } from '../public/git-quickbar-ui.js';
import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { runInContext, runInNewContext } from 'node:vm';
import * as cards from '../public/run-card.js';
import * as changesView from '../public/changes-ui.js';
import * as choices from '../public/diff-review-ui.js';
import * as diff from '../public/diff.js';
import * as format from '../public/ui-format.js';
import * as icons from '../public/uistacks-ui.js';
import * as rules from '../public/layout-rules.js';
import * as states from '../public/run-state.js';
import * as attention from '../public/page-title.js';
import { pressGuard, startedTime } from '../public/press-guard.js';
import { inlinePlanSelection } from '../public/composer-extras.js';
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
    ...cards, ...changesView, ...choices, ...format, ...icons, ...states, node, button, room, URLSearchParams, window: { quorumNativeClassic: true }, guard: pressGuard(), calls, studioPage: false, document: globalThis.document,
    agentIds: ['codex', 'claude', 'anti'], sending: false, switched: 0, studioTab: 'team', taskRetrying: false, acceptedRun: undefined, readingChanges: '', commandKey: '⌘', touchScreen: { matches: false }, gitInfo: { isGit: true, changedCount: 1, files: [{ path: 'src/cart.js' }] }, composerError: '',
    retryable: new Set(['error', 'blocked', 'unverified', 'stopped']),
    inlinePlanSelection, inlinePlanId: '', inlinePlanDrafts: new Map(), $: () => null,
    running: () => ['running', 'stopping'].includes(context.room.run?.status), awaitingRun: () => false,
    taskById: id => context.room.tasks?.find(task => task.id === id),
    enabledAgentIds: () => ['codex', 'claude', 'anti'], isAgentUnavailable: () => false, isAgentQuotaLimited: () => false,
    route: (id = context.room.id) => '/api/rooms/' + id,
    sendRequest: async (path, body) => { calls.push(body === undefined ? [path] : [path, body]); return extra.reply?.(path, body) ?? { ok: true, runId: 'next' }; }, stream: undefined,
    saveRoomSettings: async patch => { calls.push(['settings', patch]); Object.assign(context.room, patch); return { ok: true }; },
    openModal: dialog => { dialog.open = true; }, fetchGitInfo: async id => calls.push(['git', id]),
    render() {}, restChat: () => { context.rested = (context.rested || 0) + 1; }, renderComposer() {}, showAppToast: toast => calls.push(['toast', toast]), hideAppToast: () => calls.push(['toast', null]),
    draw(part, paint) { try { paint(); } catch { calls.push(['fault', part]); } },
    ...extra.context,
  };
  runInNewContext(part('const askedWith =', '// 답으로 받은 내용 끝') + part('// 실행을 받았지만 아직 화면에 오지 않은 동안', 'const byId =') + part('const capabilitySettings =', '// 답변 대기 중인 가장 최근 질문 메시지에서만') + part('let entryRetrying', '// 사용자가 직접 펼치거나 접은 참여자 의견 묶음입니다')
    + '\nObject.assign(globalThis, { runCards, canEnableRetry });', context);
  return { context, calls };
}

// 변경 보기가 무엇을 보이고 무엇을 할 수 있는지 정하는 부분입니다. 그리는 일은 test/changes-view.test.js가 확인합니다.
function withChanges(context) {
  let on;
  Object.assign(context, {
    ...changesView, ...rules, $: () => node('div'), svgIcon: () => node('svg'), selectedRunId: 'a', uncommittedShown: false, byId: (list, id) => list.find(item => item.id === id),
    queueMicrotask, diffReviewUi: { getComments: () => [] }, renderHistory() {}, openInCode() {}, drawnModel: null,
    createChangesView: options => { on = options.on; return { keepFocus() { context.kept = (context.kept || 0) + 1; }, hasFiles: () => true, collapse() {}, paths: () => context.onScreen || [], say() {}, go(path) { context.went = path; }, focusTitle() {} }; },
  });
  runInNewContext(part('// 이 실행이 바꾸기 전 내용이 남아 있지 않으면', '// 스크롤 영역 아래에 내용이 더 있으면') + part('// 실행이 바꾼 파일이 목록에 없을 때', '// 병합해도 되는지 묻고') + part('async function actOnSavedCopy(', 'function syncRequestToggle('), context);
  return on;
}
const labels = model => Array.from(model.actions, ({ label, primary }) => label + (primary ? '*' : ''));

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

// 예전 기록에는 질문을 남기고 보류된 실행이 있습니다. 카드는 '작업을 마치지 못했습니다'와 '요청을 다시 보내세요.'만 말했습니다.
test('질문을 남기고 보류된 실행의 카드는 그 질문을 보이고, 답한 뒤에는 묻지 않는다', t => {
  const questions = ['부분 환불을 허용할까요?'];
  const asking = { id: 'c', author: 'claude', runId: 'a', text: '정해 주셔야 합니다.', questions };
  const held = { id: 'a', status: 'blocked', blockedReason: 'needs_input', taskIds: [], lineageId: 'a' };
  const card = messages => {
    const { context } = appWith(t, roomOf({ run: undefined, history: [held], messages: [{ id: 'u', author: 'user', runId: 'a', text: '연결해줘' }, ...messages] }));
    return context.runCardModels().get('a');
  };
  assert.equal(card([asking]).title, '답변이 필요합니다');
  assert.equal(card([asking, { id: 's', author: 'system', text: '예약 실행을 켰습니다.' }]).ask, questions, '대화는 카드와 같은 질문인지를 이 값으로 알아보고 되풀이하지 않는다');
  assert.equal(card([asking, { id: 'u2', author: 'user', runId: 'a', text: '전액만요' }]).ask.length, 0);
  assert.equal(card([{ ...asking, questions: undefined }]).ask.length, 0);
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
test('권한이 없어 멈춘 실행은 그 권한을 허용하고 이어간다', async t => {
  const task = { id: 't', status: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell' };
  const held = { id: 'c', author: 'claude', runId: 'a', taskId: 't', taskStatus: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell', text: '빌드를 실행해야 합니다.' };
  const { context, calls } = appWith(t, roomOf({ tasks: [task], messages: [held], run: { id: 'a', status: 'blocked', error: 'TASK_BLOCKED', blockedReason: 'permission', blockedNeed: 'testShell', taskIds: ['t'] } }), { context: { window: {} } });
  const model = context.runCardModels().get('a');
  assert.deepEqual(ids(model), ['allow_tests_retry*']);
  await context.runCardAct(model.actions[0], 'a', {});
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [['settings', { allowTestShell: true }], ['/api/rooms/r/retry-task', { taskId: 't' }]]);
});

// Node 호스트에서 가져온 세션의 마지막 실행입니다. 앱의 호스트는 자기가 시작한 실행만 이어가므로, 눌러도 늘 거절되는 버튼만 있었습니다.
test('앱의 호스트에서는 결과가 없는 실행을 이어갈 수 없으므로, 이어가는 버튼 대신 요청을 다시 보내라고 안내한다', t => {
  const card = (room, native) => {
    const { context } = appWith(t, room, { context: { window: native ? { quorumNativeClassic: true } : {} } });
    const model = context.runCardModels().get('a');
    return [ids(model), model.next, room.messages.filter((entry, index) => context.canRetryEntry(entry, index, 0)).length];
  };
  const failed = roomOf({ run: ended({ checkpoint: { id: 'c' } }) });
  // 앱의 호스트에서는 열어 봐도 '확인 필요'에 남으므로, 이어가지 않을 결과를 빼는 버튼(settle)이 늘 함께 있습니다.
  assert.deepEqual(card(failed, true), [['settle', 'undo'], '요청을 다시 보내세요.', 0]);
  assert.deepEqual(card(failed, false), [['retry_review*', 'undo'], '', 1]);
  const task = { id: 't', status: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell' };
  const held = roomOf({ tasks: [task], run: { id: 'a', status: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell', taskIds: ['t'] } });
  assert.deepEqual(card(held, true), [['settle'], '테스트 실행을 허용한 뒤 요청을 다시 보내세요.', 0]);
  assert.deepEqual(card(held, false)[0], ['allow_tests_retry*']);
});

// 결과를 보내는 호스트는 이어가기만 알려 주는데, 전체 권한이 꺼져 있으면 이어가도 같은 자리에서 다시 멈춥니다.
const heldOutcome = extra => ({ version: 1, state: 'blocked', cause: 'permission_full', code: 'TASK_BLOCKED', open: [], notes: [], commits: [], actions: [{ id: 'resume', primary: true }], ...extra });
const heldTask = extra => ({ id: 't', status: 'blocked', blockedReason: 'permission', blockedNeed: 'fullAccess', ...extra });
const heldRoom = (task, extra) => roomOf({ tasks: [task], messages: [], run: { id: 'a', status: 'blocked', taskIds: ['t'], outcome: heldOutcome() }, ...extra });
test('전체 권한이 없어 멈춘 실행은 카드에서 그 권한을 허용하고 이어간다', async t => {
  const { context, calls } = appWith(t, heldRoom(heldTask()));
  const model = context.runCardModels().get('a');
  assert.deepEqual(model.actions.map(({ id, label, primary }) => [id, label, primary]), [['enable_retry', '전체 권한 허용하고 이어서', true], ['resume', '이어서 진행', false], ['settle', '확인 필요에서 빼기', false]]);
  document.body.append(context.runCards.render(model));
  const press = () => document.querySelector('[data-action="enable_retry"]').click();
  press();
  press();
  await new Promise(setImmediate);
  assert.deepEqual(plain(calls), [['settings', { fullAccess: true }], ['/api/rooms/r/retry-task', { taskId: 't' }]], '두 번 눌러도 한 번만 켜고 한 번만 이어간다');
  assert.deepEqual(ids(context.runCardModels().get('a')), ['resume*', 'settle'], '켠 뒤에는 이어가기가 기본이다');
});

test('켤 권한이 없거나 켤 수 없는 화면에서는 허용 버튼을 두지 않는다', t => {
  const { context } = appWith(t, heldRoom(heldTask({ blockedNeed: undefined })));
  const shown = room => { context.room = room; return ids(context.runCardModels().get('a')); };
  assert.deepEqual(shown(heldRoom(heldTask({ blockedNeed: undefined }))), ['resume*', 'settle'], '권한이 아닌 까닭으로 멈춘 작업');
  assert.deepEqual(shown(heldRoom(heldTask({ blockedNeed: 'computerUse' }))), ['resume*', 'settle'], '화면 제어는 여기서 켜지 않는다');
  const next = { id: 'b', lineageId: 'b', status: 'done', outcome: heldOutcome({ state: 'answered', cause: null, actions: [] }) };
  const past = heldRoom(heldTask());
  assert.deepEqual(shown({ ...past, run: next, history: [past.run] }), [], '지난 실행');
  // 원격 접속에서는 권한을 바꿀 수 없으므로 눌러도 거절될 버튼 대신 어디에서 허용하는지 알린다.
  context.studioPage = true;
  assert.deepEqual(shown(heldRoom(heldTask())), ['resume*']);
  assert.match(context.runCardModels().get('a').next, /Mac에서 허용/u);
  const tests = heldRoom(heldTask(), {});
  tests.run.outcome = heldOutcome({ state: 'unverified', cause: 'permission_tests', actions: [{ id: 'allow_tests_retry', primary: true }, { id: 'accept' }] });
  assert.deepEqual(shown(tests), ['accept']);
  assert.match(context.runCardModels().get('a').next, /Mac에서 허용/u);
});

// 원격 접속으로 공유하는 세션은 이 Mac에서도 권한을 켤 수 없습니다. 카드의 버튼을 눌러도 '권한을 변경하지 않았습니다'로 끝났습니다.
test('공유하는 세션에는 권한을 켜는 버튼을 두지 않고, 원격 접속을 끄라는 호스트의 안내만 남긴다', t => {
  const note = '이 세션을 다른 기기와 공유하는 동안에는 일부 버튼이 나타나지 않습니다. Mac에서 원격 접속을 끄면 다시 나타납니다.';
  const shared = heldRoom(heldTask(), { nativePreflightAvailable: false });
  shared.run.outcome = heldOutcome({ actions: [], notes: [note] });
  const { context } = appWith(t, shared);
  const model = context.runCardModels().get('a');
  assert.deepEqual([ids(model), model.next, model.notes], [['settle'], '', [note]], '목록에서 빼는 것은 공유 중에도 이 Mac에서 할 수 있다');
  assert.equal(context.canEnableRetry(shared.tasks[0]), false, '작업의 버튼도 같다');
  context.room = heldRoom(heldTask(), { nativePreflightAvailable: true });
  assert.deepEqual(ids(context.runCardModels().get('a')), ['enable_retry*', 'resume', 'settle']);
});

// 클로가 고치던 실행을 멈춘 뒤 검토를 맡은 코덱스를 세션에서 빼면, 호스트는 클로가 이어가게 해 주는데 카드에는 이어갈 버튼이 없었습니다.
test('멈춘 담당자만 세션에 남았으면 그 에이전트로 이어가고, 실패한 담당자는 후보에서 뺀다', t => {
  const agents = (state, enabled, status = 'stopped') => {
    const outcome = { version: 1, state, cause: 'stopped_user', open: [], notes: [], commits: [], actions: [{ id: 'switch_agent', primary: true }, { id: 'view_changes' }] };
    const messages = [{ id: 'u', author: 'user', runId: 'a', text: '고쳐줘' }, { id: 'c', author: 'claude', runId: 'a', text: '', failure: { kind: 'stopped' }, interrupted: true }];
    const { context } = appWith(t, roomOf({ messages, run: { id: 'a', lineageId: 'a', status, coordinator: 'claude', taskIds: [], outcome } }), { context: { enabledAgentIds: () => enabled } });
    const model = context.runCardModels().get('a');
    return [ids(model).includes('switch_agent*'), plain(model.agents.map(({ id }) => id))];
  };
  for (const state of ['stopped', 'interrupted', 'blocked']) assert.deepEqual(agents(state, ['claude']), [true, ['claude']], state);
  assert.deepEqual(agents('stopped', ['claude', 'anti']), [true, ['claude', 'anti']]);
  assert.deepEqual(agents('failed', ['claude'], 'error'), [false, []], '실패한 담당자에게 다시 맡기지 않는다');
  assert.deepEqual(agents('failed', ['claude', 'anti'], 'error'), [true, ['anti']]);
});

// F4: 실패한 답변은 카드가 대신하므로 그 까닭을 카드가 말하지 않으면 어디에도 남지 않습니다.
test('까닭을 알 수 없는 실패는 답변이 말한 까닭을 카드에 남기고, 지난 실행에서도 지우지 않는다', t => {
  const lost = { id: 'c', author: 'codex', runId: 'a', error: true, text: '대화를 이어갈 수 없습니다. 새 대화로 다시 시도하세요. (SESSION_LOST)', failure: { kind: 'provider', retryable: true } };
  const messages = [{ id: 'u', author: 'user', runId: 'a', text: '고쳐줘' }, lost];
  const { context } = appWith(t, roomOf({ messages, run: { id: 'a', status: 'error', error: 'SESSION_LOST' } }), { context: { window: {} } });
  const card = () => context.runCardModels().get('a');
  assert.deepEqual([card().title, card().detail, card().next], ['대화를 이어갈 수 없습니다', '새 대화로 다시 시도하세요.', '']);
  assert.deepEqual(ids(card()), ['resume*']);
  lost.failure.retryable = false;
  assert.equal(card().next, '요청을 다시 보내세요.', '이어갈 버튼이 없으면 이어서 진행하라고 하지 않는다');
  const past = { id: 'a', lineageId: 'a', status: 'error', error: 'SESSION_LOST' };
  context.room = roomOf({ messages, history: [past], run: { id: 'b', lineageId: 'b', status: 'done' } });
  assert.deepEqual([card().title, card().detail], ['대화를 이어갈 수 없습니다', '새 대화로 다시 시도하세요.'], '지난 실행');
  // 결과를 보내는 호스트가 까닭을 '작업을 마치지 못했습니다.'로만 보내도 답변의 까닭은 남는다.
  context.room = roomOf({ messages, run: { ...past, outcome: heldOutcome({ state: 'failed', cause: 'unknown', detail: '작업을 마치지 못했습니다.' }) } });
  assert.deepEqual([card().title, card().detail], ['대화를 이어갈 수 없습니다', '새 대화로 다시 시도하세요.']);
  // 아는 까닭은 카드 첫 줄이 이미 말한다.
  context.room = roomOf({ messages, run: { ...past, error: 'QUOTA_LIMIT' } });
  assert.doesNotMatch(card().detail, /대화를 이어갈/u);
});

test('한도 카드는 한도에 걸린 에이전트와 넘겨받을 에이전트의 이름을 말한다', t => {
  const outcome = resetAt => heldOutcome({ state: 'failed', cause: 'quota', code: 'QUOTA_LIMIT', resetAt, actions: [{ id: 'switch_agent', primary: true }, { id: 'resume' }] });
  const at = minutes => new Date(Date.now() + minutes * 60_000).toISOString();
  const messages = [
    { id: 'u', author: 'user', runId: 'a', text: '정산 배치를 빠르게 해 주세요' },
    { id: 'c', author: 'claude', runId: 'a', text: '사용 한도에 도달했습니다.', error: true, failure: { kind: 'quota' } },
    { id: 's', author: 'system', runId: 'a', text: '실행을 멈췄습니다.' },
  ];
  const { context } = appWith(t, roomOf({ messages, run: ended({ coordinator: 'codex', outcome: outcome(at(180)) }) }), { context: { enabledAgentIds: () => ['codex', 'claude'] } });
  const card = () => context.runCardModels().get('a');
  const label = model => cards.createRunCards({ node, button, act: async () => {} }).render(model).querySelector('.primary').textContent;
  assert.deepEqual([card().state, label(card())], ['limited', '코덱에게 넘겨 이어서']);
  assert.match(card().title, /^클로의 한도가 .*에 풀립니다$/u);
  context.room.run.outcome = outcome(at(-1));
  assert.deepEqual([card().state, card().title, label(card())], ['limit_over', '클로의 사용 한도가 풀렸습니다', '이어서 진행']);
});

test('한도가 풀리는 때가 지나면 열린 세션이든 목록의 세션이든 한 번 다시 그린다', () => {
  const context = { room: null, rooms: [], Date: { now: () => context.clock, parse: Date.parse }, clock: Date.parse('2026-01-01T09:00:00Z') };
  runInNewContext(part('let limitsSeenAt', 'setInterval(() => {\n  renderProgressTimes();'), context);
  const over = time => { context.clock = Date.parse(time); return context.limitJustOver(); };
  context.rooms = [{ id: 'r', resetAt: '2026-01-01T09:30:00Z' }, { id: 's' }];
  assert.deepEqual([over('2026-01-01T09:29:59Z'), over('2026-01-01T09:30:00Z'), over('2026-01-01T09:30:01Z')], [false, true, false]);
  context.room = { openRun: { outcome: { resetAt: '2026-01-01T10:00:00Z' } } };
  assert.deepEqual([over('2026-01-01T10:00:01Z'), over('2026-01-01T10:00:02Z')], [true, false]);
});

// 저장된 기록 하나가 깨졌을 때 카드를 만들다 난 오류로 대화 전체가 사라지면 안 됩니다.
test('기록 하나가 깨졌어도 다른 실행의 카드는 그대로 둔다', t => {
  const { context, calls } = appWith(t, roomOf({ history: [ended({ id: 'old', lineageId: 'old', changes: { kind: 'git', files: 7 } })], run: ended({ id: 'b', lineageId: 'b' }) }));
  assert.deepEqual([...context.runCardModels().keys()], ['b']);
  assert.deepEqual(calls, [['fault', '실행 결과']]);
});

test('결과를 보내는 호스트에는 정해진 요청만 보내고, 실행이 바뀌었으면 다시 불러온다', async t => {
  const outcome = { version: 1, state: 'merge_pending', cause: 'merge_conflict', open: [], notes: [], commits: [], actions: [{ id: 'merge_retry', primary: true }, { id: 'discard_copy' }, { id: 'switch_agent' }] };
  const fresh = roomOf({ name: '다시 읽은 세션' });
  let refusal;
  const { context, calls } = appWith(t, roomOf({ run: { id: 'a', status: 'error', outcome } }), { reply(path, body) {
    if (refusal && body) throw Object.assign(Error(refusal.text), { status: 409, code: refusal.code });
    if (path.endsWith('worktree-discard')) return { ok: true, recoveryCopy: 'cart' };
    return body ? undefined : fresh;
  } });
  await context.runCardAct({ id: 'merge_retry' }, 'a', {});
  await context.runCardAct({ id: 'discard_copy' }, 'a', {});
  await context.runCardAct({ id: 'switch_agent' }, 'a', { agent: 'claude' });
  assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(([path]) => path !== 'toast'))), [
    ['/api/rooms/r/worktree-remerge', { runId: 'a', confirmed: true }], ['/api/rooms/r/worktree-discard', { runId: 'a', confirmed: true }],
    ['/api/rooms/r/run-action', { runId: 'a', action: 'switch_agent', agent: 'claude' }],
  ]);
  assert.ok(!calls.some(([path]) => path === 'toast'), '버린 내용을 둔 곳은 서버가 대화에 적으므로 알림으로 되풀이하지 않는다');
  assert.equal(context.acceptedRun.id, 'next');
  refusal = { code: 'STALE_RUN', text: '상태가 바뀌었습니다.' };
  await assert.rejects(context.runCardAct({ id: 'accept' }, 'a', {}), /상태가 바뀌었습니다\. 지금 상태를 다시 불러왔습니다/u);
  assert.equal(context.room, fresh);
  // 검토한 뒤 파일이 바뀌었다는 거절처럼, 까닭이 있으면 그대로 알리고 카드는 새 결과로 바꿉니다.
  context.room = roomOf({ run: { id: 'a', status: 'done', outcome } });
  refusal = { code: 'WORKTREE_REVIEW_CHANGED', text: '검토한 뒤 작업 결과가 바뀌었습니다.' };
  await assert.rejects(context.runCardAct({ id: 'accept' }, 'a', {}), /^Error: 검토한 뒤 작업 결과가 바뀌었습니다\.$/u);
  assert.equal(context.room, fresh);
});

test('결과를 보내는 호스트의 실행에는 예전 기록으로 짐작한 동작과 까닭을 더하지 않는다', t => {
  const outcome = { version: 1, state: 'failed', cause: 'timeout', code: 'TASK_TIMEOUT', open: [], notes: [], commits: [], actions: [{ id: 'view_changes' }] };
  const run = ended({ changes: { kind: 'git', files: [{ path: 'src/cart.js', after: ' M' }] }, checkpoint: { id: 'c' } });
  const { context } = appWith(t, roomOf({ run }));
  assert.ok(ids(context.runCardModels().get('a')).length > 2, '결과가 없으면 화면이 가진 기록으로 정한다');
  context.room = roomOf({ run: { ...run, outcome } });
  const card = context.runCardModels().get('a');
  assert.deepEqual(ids(card), ['view_changes', 'settle']);
  assert.equal(card.detail, '', '답변의 문장을 까닭으로 덧붙이지 않는다');
});

test('따로 보관한 결과는 카드와 실행 기록에서 다시 부르거나 버린다', async t => {
  const outcome = { version: 1, state: 'stopped', cause: 'stopped_user', open: [], notes: [], commits: [], actions: [{ id: 'resume' }] };
  const kept = { id: 'a', lineageId: 'a', status: 'stopped', copy: 'kept', worktree: '/data/a', outcome };
  const savedTrees = [{ id: 'w', runId: 'a', why: 'requested', unfinished: true, actions: [{ id: 'resume', primary: true }, { id: 'discard_copy', primary: false }] }];
  const { context, calls } = appWith(t, roomOf({ run: null, history: [kept], savedTrees }));
  const model = context.runCardModels().get('a');
  assert.deepEqual(ids(model), ['restore_copy', 'discard_copy']);
  await context.runCardAct(model.actions[0], 'a', {});
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [['/api/rooms/r/worktree-remerge', { runId: 'a', confirmed: true }]]);
  // 대화가 길어 카드를 찾기 어려워도 실행 기록에서 같은 일을 합니다. 버릴 때는 한 번 더 묻습니다.
  const asked = [];
  context.window.confirm = text => asked.push(text) > 1;
  const on = withChanges(context);
  assert.deepEqual(labels(context.changesModel(kept)), ['작업 다시 불러오기', '작업 결과 버리기']);
  await on.act('discard_copy');
  assert.equal(calls.length, 1, '취소하면 보내지 않는다');
  await on.act('discard_copy');
  assert.deepEqual(JSON.parse(JSON.stringify(calls[1])), ['/api/rooms/r/worktree-discard', { runId: 'a', confirmed: true }]);
  assert.equal(asked[0], states.discardWarning);
});

// 짝지은 기기에서 늘 거절되는 요청입니다. 작업 패널의 변경 목록에도 같은 버튼이 있습니다.
test('원격 접속의 변경 보기에도 Mac에서만 되는 버튼을 두지 않고, 버튼이 없어도 안내는 보인다', t => {
  const { context } = appWith(t, roomOf({ run: null }), { context: { studioPage: true, gitInfo: { isGit: true, changedCount: 0, files: [] } } });
  withChanges(context);
  const asks = '파일 내용은 하나씩 열 수 있습니다. 열 때마다 Mac에서 허용해야 합니다.';
  const panel = (run, savedTrees = []) => {
    context.room = roomOf({ run: null, history: [run], savedTrees });
    const model = context.changesModel(run);
    if (context.studioPage) assert.ok(model.note.startsWith(asks), '무엇을 누르면 Mac이 묻는지 먼저 말한다');
    return [labels(model), model.note.replace(asks, '').trim()];
  };
  const run = { id: 'a', lineageId: 'a', status: 'done', mode: 'work', checkpoint: { id: 'c' }, changes: changed };
  assert.deepEqual(panel({ ...run, undo: { files: 1, undone: 0 } }), [['되돌리기'], '']);
  assert.deepEqual(panel({ ...run, undo: { files: 1, undone: 1 } }), [['되돌리기', '되돌리기 취소'], '되돌린 파일 1개는 목록에 없습니다.'], '기록을 읽으려면 Mac이 물어야 하므로 수만 말한다');
  assert.deepEqual(panel(run), [[], '되돌리기는 Mac에서 할 수 있습니다.'], '실행 전체를 되돌리는 호스트');
  const saved = [{ id: 'w', runId: 'a', actions: [{ id: 'merge_retry', primary: true }, { id: 'discard_copy' }] }];
  assert.deepEqual(panel({ id: 'a', status: 'error', copy: 'kept', worktree: '/data/a', changes: changed }, saved), [[], '작업 사본 · /data/a 반영하거나 버리는 일은 Mac에서 할 수 있습니다.']);
  assert.deepEqual(panel({ id: 'a', status: 'done', worktree: '/data/a', changes: changed }), [['작업 사본 병합'], '작업 사본 · /data/a'], '병합은 Mac의 확인을 받아 할 수 있다');
  assert.deepEqual(panel({ id: 'a', status: 'done', changes: changed }), [[], '']);
  context.studioPage = false;
  assert.deepEqual(panel(run), [['되돌리기'], ''], 'Mac에서는 그대로 둔다');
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

test('실행 기록은 확인을 기다리는 계획을 사이드바와 같은 말로 적고, 지난 실행은 더는 기다리지 않는다', t => {
  installDom(t);
  const nodes = new Map();
  const $ = id => nodes.get(id) || nodes.set(id, node('div')).get(id);
  const answered = { version: 1, state: 'answered' };
  const run = { id: 'b', status: 'done', mode: 'plan', request: '정산을 나눠줘', outcome: answered };
  const asked = { id: 'a', status: 'done', mode: 'discuss', request: '어디를 볼까', awaitingReply: true };
  const context = {
    $, ...format, ...icons, ...states, node, button, changeTotal: choices.changeTotal, room: { id: 'r', run, history: [asked, run], plan: { status: 'pending' } }, rooms: [], selectedRunId: '', gitInfo: null,
    byId: (list, id) => list.find(item => item.id === id), modeNames: {}, runModeName: () => '계획', elapsedLabel: () => '', renderStudioRunDetail() {}, openRunRecord() {}, showUncommitted() {},
  };
  runInNewContext(part('function currentStateKey()', 'const awaitingRun =') + part('// 실행 기록의 머리 줄입니다.', 'function showUncommitted(') + part('function renderHistory()', 'function roomFeedEntries()'), context);
  const words = () => $('history').querySelectorAll('.state-word').map(item => item.textContent);
  context.renderHistory();
  assert.deepEqual(words(), ['계획 확인', '완료']);
  assert.equal(states.stateInfo(context.currentStateKey()).word, '계획 확인');
  const meta = node('p');
  context.renderRunMeta(meta, run);
  assert.match(meta.textContent, /^계획 확인/u);
  context.room = { ...context.room, plan: { status: 'approved' } };
  context.renderHistory();
  assert.deepEqual(words(), ['답변함', '완료'], '계획을 정하면 다시 그린다');
});

test('작업 대화의 이어가기 버튼은 막은 권한을 허용하는 버튼이 된다', t => {
  installDom(t);
  const nodes = new Map();
  const $ = id => nodes.get(id) || nodes.set(id, node('button')).get(id);
  const task = { id: 't', status: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell' };
  const context = {
    $, ...cards, ...states, room: { workspace: '/tmp/shop' }, retryable: new Set(['blocked']), taskRetrying: false, startedTasks: new Set(), sending: false, enablingTaskId: '',
    running: () => false, canEnableRetry: value => value.blockedNeed === 'testShell', enableLabel: () => cards.permissionAction('testShell'),
  };
  runInNewContext(part('function renderTaskRecovery(', 'function renderSplitTask('), context);
  context.renderTaskRecovery('split-', task);
  assert.equal($('split-task-recovery').hidden, false);
  assert.equal($('split-retry-task').textContent, '테스트를 허용하고 이어서');
  context.renderTaskRecovery('', { ...task, blockedNeed: '', workflowId: 'w' });
  assert.equal($('retry-task').textContent, '남은 작업 이어서 진행');
});

test('계획 상자는 실행과 작업의 상태를 공용 이름으로 적는다', t => {
  installDom(t);
  const make = name => node('p', name);
  const context = {
    ...rules, ...format, ...states, retryable: new Set(['stopped', 'error', 'blocked']), taskRetrying: false, startedTasks: new Set(), sending: false, enablingTaskId: '', planScope: 'w',
    planDetail: make('detail'), planFocus: button('focus', ''), planNote: make('note'), planResume: button('resume', ''), planError: make('error'),
    statusText: (element, text) => { element.textContent = text; }, blockedReasonLine: () => '', running: () => false, awaitingRun: () => false,
    canEnableRetry: () => false, room: { workspace: '/tmp/shop', run: { id: 'r', workflowId: 'w', status: 'done', outcome: { state: 'needs_fix' } } },
  };
  runInNewContext(part('// 계획 상자의 상태입니다.', 'const handoffPanel ='), context);
  const planOf = statuses => rules.workflowProgress(statuses.map((status, index) => ({ id: 't' + index, stepId: 's' + index, workflowId: 'w', title: '순서 수정', status, dependsOn: index ? ['s' + (index - 1)] : [] })));
  const focus = (statuses, state) => {
    context.room.run.outcome = { state };
    context.renderPlanDetail(planOf(statuses));
    return [context.planFocus.textContent, context.planNote.textContent];
  };
  assert.deepEqual(focus(['done', 'stopped', 'queued'], 'stopped'), ['작업 2 · 순서 수정 ›', '앞 작업을 기다리는 작업 1개'], '바로 위에 적은 상태와 같으면 되풀이하지 않는다');
  assert.deepEqual(focus(['done', 'error', 'queued'], 'blocked'), ['실패 · 작업 2 · 순서 수정 ›', '앞 작업을 기다리는 작업 1개']);
  assert.deepEqual(focus(['done', 'done'], 'needs_fix'), ['실패 · 작업 2 · 순서 수정 ›', '앞 작업을 기다리는 작업 1개'], '볼 작업이 없으면 감추고 그대로 둔다');
  assert.equal(context.planStateKey(planOf(['done', 'done'])), 'needs_fix', '작업이 모두 끝나도 검토에서 멈춘 실행');
  assert.equal(context.planStateKey(null), 'needs_fix', '계획 없이 나눈 작업');
  context.planScope = 'older';
  assert.equal(context.planStateKey(planOf(['done', 'done'])), 'done');
  assert.equal(context.planStateKey(planOf(['done', 'blocked', 'error'])), 'failed');
  assert.equal(context.planStateKey(planOf(['done', 'stopped', 'queued'])), 'stopped');
  assert.equal(context.planStateKey(planOf(['done', 'queued'])), 'queued');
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

// 브라우저마다 'Failed to fetch', 'Load failed', 'NetworkError…'처럼 다른 영어 문장을 냅니다.
test('서버에 닿지 못한 요청은 영어 문장 대신 할 일을 알리고, 연결이 돌아오면 카드에서 지운다', async t => {
  const client = await import('../public/api-client.js?offline-test');
  t.mock.method(globalThis, 'fetch', async url => {
    if (url === '/api/local-auth/status') return Response.json({ authenticated: true });
    throw TypeError('Failed to fetch');
  });
  const error = await client.api('/api/rooms/r/run-action', {}).catch(value => value);
  assert.equal(error.message, '연결이 끊겨 요청을 마치지 못했습니다. 다시 시도하세요.');
  assert.deepEqual([error.code, error instanceof TypeError, error.status], ['OFFLINE', true, undefined]);
  installDom(t);
  let next = error;
  const shown = cards.createRunCards({ node, button, act: async () => { throw next; } });
  const outcome = { version: 1, state: 'failed', cause: 'timeout', open: [], notes: [], commits: [], actions: [{ id: 'resume', primary: true }] };
  document.body.append(shown.render(cards.runCard({ id: 'a', status: 'error', outcome }, { current: true })));
  const text = () => document.querySelector('.run-card-error').textContent;
  const press = async () => { document.querySelector('[data-action="resume"]').click(); await new Promise(setImmediate); };
  await press();
  assert.match(text(), /연결이 끊겨/u);
  shown.online();
  assert.equal(text(), '');
  next = Error('그사이 상태가 바뀌었습니다.');
  await press();
  shown.online();
  assert.equal(text(), '그사이 상태가 바뀌었습니다.', '서버가 거절한 까닭은 남긴다');
  // 실제 연결에서도 다시 열리는 순간에만 지웁니다.
  const cleared = [];
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')], context: { runCards: { online: () => cleared.push('online') } } });
  app.stream.send('room', openSession());
  assert.deepEqual(cleared, []);
  app.stream.onopen();
  assert.deepEqual(cleared, ['online']);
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
  withChanges(context);
  await context.runCardAct({ id: 'undo' }, 'a', {});
  assert.deepEqual([...new Set(calls.flat())], ['/api/rooms/r/rollback?runId=a'], '고르기 전에는 아무것도 바꾸지 않는다');
  calls.length = 1;
  await confirmPick();
  assert.deepEqual(plain(calls.slice(1)), [['/api/rooms/r/rollback', { runId: 'a', files: ['src/cart.js'] }], ['git', 'r']]);
  calls.length = 0;
  await context.runCardAct({ id: 'redo' }, 'a', {});
  assert.deepEqual(plain(calls), [['/api/rooms/r/rollback?runId=a'], ['/api/rooms/r/rollback', { runId: 'a', files: ['src/price.js'], redo: true }], ['git', 'r']]);
});

// 브라우저처럼 창을 열면 초점이 창으로 가고, 닫으면 창을 열 때의 요소로 돌아간다. 그 요소가 사라졌으면 초점은 문서에 남는다.
function browserModal(dialog) {
  const opener = document.activeElement;
  const close = dialog.close.bind(dialog);
  Object.assign(dialog, { open: true, close() { (document.body.contains(opener) ? opener : document.body).focus(); return close(); } });
  dialog.focus();
}
const settled = () => new Promise(setImmediate);

test('카드에서 연 되돌리기와 커밋 창을 닫으면 초점이 누른 버튼으로, 그 버튼이 사라졌으면 같은 카드로 돌아온다', async t => {
  const outcome = { version: 1, state: 'done', cause: null, open: [], notes: [], commits: [], files: { count: 1, list: [{ path: 'src/cart.js' }] }, actions: [{ id: 'commit' }, { id: 'view_changes' }, { id: 'undo' }] };
  const run = { id: 'a', status: 'done', changes: changed, undo: { files: 2, maybeMine: 0, undone: 0 }, outcome };
  const { context } = appWith(t, roomOf({ run }), {
    reply: (path, body) => (path.endsWith('/git-workflow') ? { branch: 'main', files: [{ path: 'src/cart.js', after: ' M' }] } : body ? {} : record), context: { openModal: browserModal },
  });
  withChanges(context);
  const draw = () => context.runCards.render(context.runCardModels().get('a'));
  Object.assign(context, { render: draw, fetchGitInfo: async () => draw() });
  document.body.append(draw());
  const at = () => document.activeElement.dataset?.action;
  const press = async id => { document.querySelector(`.run-card [data-action="${id}"]`).focus(); document.activeElement.click(); await settled(); };
  await press('undo');
  assert.equal(document.activeElement, picker());
  await picker().querySelector('.quiet-button').click();
  assert.equal(at(), 'undo', 'Esc나 취소로 닫으면 누른 버튼으로');
  await press('undo');
  outcome.actions = [{ id: 'view_changes' }, { id: 'redo' }];
  await confirmPick();
  assert.equal(document.activeElement, document.querySelector('.run-card'), '누른 버튼이 사라졌으면 새로 그린 카드로');
  outcome.actions = [{ id: 'commit' }, { id: 'view_changes' }];
  draw();
  await press('commit');
  outcome.actions = [{ id: 'view_changes' }];
  picker().querySelector('[name="message"]').value = '할인을 고침';
  await confirmPick();
  assert.equal(document.activeElement, document.querySelector('.run-card'));
});

// 변경 보기에서 연 창은 그 화면이 초점을 돌려받습니다. 대화의 카드가 가져가면 읽던 자리를 잃습니다.
test('변경 보기에서 연 되돌리기 창을 닫으면 카드가 아니라 변경 보기가 초점을 챙긴다', async t => {
  const run = { id: 'a', status: 'done', mode: 'work', changes: changed, undo: { files: 2, maybeMine: 0, undone: 0 }, checkpoint: { id: 'c' } };
  const { context } = appWith(t, roomOf({ run, history: [run] }), { reply: (path, body) => (body ? {} : record), context: { openModal: browserModal } });
  const on = withChanges(context);
  context.runCards.focus = () => assert.fail('카드로 가지 않는다');
  await on.act('undo', button('quiet-button', '되돌리기', () => {}));
  await picker().querySelector('.quiet-button').click();
  assert.equal(context.kept, 1);
});

test('파일별 기록이 없는 호스트에서는 무엇이 사라지는지 보인 뒤 실행 전체를 되돌린다', async t => {
  const rolled = [];
  const { context } = appWith(t, roomOf({ run: { id: 'a', status: 'done', changes: changed, checkpoint: { id: 'c' } } }), { context: { rollbackRun: async run => { rolled.push(run.id); } } });
  await context.runCardAct({ id: 'undo' }, 'a', {});
  assert.deepEqual(rolled, []);
  assert.match(picker().textContent, /끝난 뒤에 직접 고친 내용과 그동안의 커밋도 함께 사라집니다/u);
  await confirmPick();
  assert.deepEqual(rolled, ['a']);
});

// FLOW-13: 커밋 버튼이 영어 초안과 섞인 목록 대신 이 실행의 파일과 요청에서 만든 메시지로 시작합니다.
test('커밋은 이 실행이 바꾼 파일과 요청에서 만든 메시지로 시작하고, 직접 고쳤을 수 있는 파일은 빼 둔다', async t => {
  const found = { branch: 'main', files: [{ path: 'src/cart.js', after: ' M' }, { path: 'docs/memo.md', after: ' M' }, { path: 'other.js', after: ' M' }] };
  const run = { id: 'a', status: 'done', request: '할인을 고쳐줘', changes: { ...changed, files: [...changed.files, { path: 'docs/memo.md', after: ' M' }] }, undo: { files: 2, maybeMine: 1, undone: 0 } };
  const files = [{ path: 'src/cart.js', maybeMine: false }, { path: 'docs/memo.md', maybeMine: true }];
  const { context, calls } = appWith(t, roomOf({ run }), { reply: (path, body) => (body ? { committed: true } : path.endsWith('/git-workflow') ? found : { files }) });
  withChanges(context);
  await context.runCardAct({ id: 'commit' }, 'a', {});
  assert.equal(picker().querySelector('[name="message"]').value, '할인을 고쳐줘');
  await confirmPick();
  assert.deepEqual(plain(calls.slice(-2)), [['/api/rooms/r/git-commit', { message: '할인을 고쳐줘', files: ['src/cart.js'] }], ['git', 'r']]);
});

// 이 세션이 바꾸지 않은 파일은 어디에서 열어도 골라 두지 않습니다. 커밋만 요청한 답변도 그렇습니다.
test('커밋만 요청한 답변에서는 커밋하지 않은 변경을 모두 보이고, 고르는 것은 사용자에게 맡기며 메시지는 비워 둔다', async t => {
  const found = { branch: 'main', files: [{ path: 'src/cart.js', after: ' M' }, { path: 'docs/memo.md', after: ' M' }] };
  const outcome = { version: 1, state: 'answered', open: [], notes: [], commits: [], actions: [{ id: 'commit', primary: true }] };
  const run = { id: 'a', status: 'done', request: '커밋해줘', outcome };
  const { context, calls } = appWith(t, roomOf({ run, history: [run] }), { reply: (path, body) => (body ? { committed: true } : found) });
  withChanges(context);
  context.gitInfo = { isGit: true, changedCount: 2, files: found.files };
  assert.deepEqual(ids(context.runCardModels().get('a')), ['commit*']);
  await context.runCardAct({ id: 'commit' }, 'a', {});
  const message = picker().querySelector('[name="message"]');
  assert.equal(message.value, '');
  assert.deepEqual(picker().querySelectorAll('.pick-box').map(box => [box.value, box.checked]), [['docs/memo.md', false], ['src/cart.js', false]]);
  await picker().querySelectorAll('button').find(item => item.textContent === '모두 선택').click();
  message.value = '할인 계산 수정';
  await confirmPick();
  assert.deepEqual(plain(calls.slice(-2)), [['/api/rooms/r/git-commit', { message: '할인 계산 수정', files: ['docs/memo.md', 'src/cart.js'] }], ['git', 'r']]);
  context.gitInfo = { isGit: true, changedCount: 0, files: [] };
  assert.equal(context.runCardModels().get('a'), undefined, '커밋한 뒤에는 남은 일이 없다');
});

// 통과하지 못한 결과 옆에서 패널의 커밋이 유일하게 채운 버튼이었습니다.
test('통과하지 못한 결과를 보는 동안 패널의 커밋은 보통 버튼이고, 끝난 결과에서만 채운다', async t => {
  const files = [{ path: 'src/cart.js', before: '', after: ' M' }];
  for (const [state, shown] of [['needs_fix', '커밋할 파일 고르기'], ['unverified', '커밋할 파일 고르기'], ['done', '커밋할 파일 고르기*']]) {
    const run = work({ changes: { kind: 'git', files }, undo: { files: 1, maybeMine: 0, undone: 0 }, outcome: { state, cause: null, files: { count: 1, list: files } } });
    const { context, model } = changesApp(t, run, { reply: () => ({ files: files.map(({ path }) => ({ path })) }) });
    context.gitInfo = { isGit: true, changedCount: 1, files };
    model();
    await settled();
    assert.deepEqual(labels(model()), ['되돌리기', shown], state);
    // 커밋 안 한 파일을 모두 보는 화면에서도 마지막 실행의 결과가 먼저입니다.
    context.room.run = run;
    assert.deepEqual(labels(model(null)), [shown], state);
  }
});

// ‘남은 작업 이어서 진행’은 답을 받는 즉시 다시 켜져, 실행이 바로 실패하면 이어 누른 손이 같은 작업을 두 번 시작했습니다.
test('남은 작업을 이어서 진행한 버튼은 답이 온 뒤 2초 동안 꺼 두고, 다른 작업의 버튼은 그대로 둔다', async t => {
  installDom(t);
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const nodes = new Map();
  const $ = id => nodes.get(id) || nodes.set(id, node('button')).get(id);
  const task = { id: 't', status: 'error', workflowId: 'w' }, other = { id: 'u', status: 'error', workflowId: 'w' };
  const sent = [];
  const context = {
    $, ...cards, ...states, setTimeout, room: { id: 'r', workspace: '/tmp/shop' }, retryable: new Set(['error']), taskRetrying: false, startedTasks: new Set(), startedTime, sending: false, enablingTaskId: '',
    running: () => false, awaitingRun: () => false, canEnableRetry: () => false, taskById: () => task, route: () => '', planResume: node('button'), planError: node('p'), renderTasks() {},
    api: async (path, body) => { sent.push(body.taskId); if (sent.length === 1) throw Error('시작하지 못했습니다.'); },
  };
  context.renderTask = () => context.renderTaskRecovery('split-', task);
  runInNewContext(part('function renderTaskRecovery(', 'function renderSplitTask(') + part('async function retryActiveTask(', 'async function resolveActiveTask('), context);
  const error = node('p');
  const press = () => context.retryActiveTask('t', error);
  for (let i = 0; i < 5; i++) { await press(); t.mock.timers.tick(390); }
  assert.deepEqual(sent, ['t']);
  assert.equal($('split-retry-task').disabled, true);
  assert.equal(error.textContent, '시작하지 못했습니다.');
  context.renderTaskRecovery('', other);
  assert.equal($('retry-task').disabled, false, '다른 작업');
  t.mock.timers.tick(startedTime);
  assert.equal($('split-retry-task').disabled, false);
  await press();
  assert.deepEqual(sent, ['t', 't'], '기다렸다가 누르면 다시 시작한다');
});

// 커밋은 프로젝트 폴더의 파일을 기록합니다. 결과가 다른 폴더에 있으면 같은 이름의 다른 변경을 커밋하게 됩니다.
test('결과가 따로 둔 작업 사본에 있으면 커밋 버튼을 두지 않는다', t => {
  const changes = { kind: 'git', files: [{ path: 'src/cart.js', after: ' M' }] };
  const outcome = { state: 'done', cause: null, open: [], files: { count: 1, list: [{ path: 'src/cart.js' }] }, actions: [{ id: 'view_changes' }, { id: 'commit' }] };
  const { context } = appWith(t, roomOf());
  const offered = run => { context.room = roomOf({ run }); return ids(context.runCardModels().get('a')); };
  assert.ok(offered(ended({ changes })).includes('commit'), '프로젝트에서 바꾼 파일은 커밋할 수 있다');
  assert.ok(!offered(ended({ changes, worktree: '/tmp/data/worktrees/w' })).includes('commit'));
  assert.deepEqual(offered({ id: 'a', status: 'done', outcome, worktree: '/tmp/shop-other' }), ['view_changes*'], '동작을 알려 주는 호스트에서도 같다');
  assert.deepEqual(offered({ id: 'a', status: 'done', outcome, worktree: '/tmp/shop' }), ['view_changes*', 'commit'], '이 세션의 프로젝트 폴더에서 작업했으면 그대로 둔다');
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

const work = extra => ({ id: 'a', mode: 'work', status: 'done', changes: changed, ...extra });
function changesApp(t, run, options = {}) {
  const { context, calls } = appWith(t, roomOf({ run: null, history: [run], ...options.room }), options);
  return { context, calls, on: withChanges(context), model: shown => context.changesModel(shown === undefined ? run : shown) };
}

// FLOW-03: 되돌리기는 보이는 내용과 같은 기록이 있을 때만 파일의 메뉴에 있습니다.
test('실행의 변경 내용은 그 실행의 기록에서 읽고, 그 파일을 되돌리는 것도 창에서 묻는다', async t => {
  let undone = false;
  const { context, calls, on } = changesApp(t, work({ undo: { files: 1, maybeMine: 0, undone: 0 } }), { reply: (path, body) => (body ? {} : /\/rollback/u.test(path) ? record : { path: 'src/cart.js', kind: 'diff', content: '+1', runId: 'a', undone, changedSince: false }) });
  const file = { path: 'src/cart.js', paths: ['src/cart.js'], label: '' };
  const result = await on.load(file);
  assert.deepEqual(calls, [['/api/rooms/r/diff?path=src%2Fcart.js&runId=a']]);
  const names = answer => plain(on.fileActions(file, answer).map(({ label, apart = false }) => [label, apart]));
  assert.deepEqual(names(result), [['코드에서 열기', false], ['이 파일만 되돌리기…', true]], '되돌리기는 다른 항목과 띄운다');
  // 두 번 누르기의 둘째 누름이 이 항목에 떨어져, 묻지 않고 파일을 되돌렸습니다.
  await on.fileActions(file, result)[1].act(button('', '', () => {}));
  assert.equal(calls.filter(call => call[1]?.files).length, 0, '누르기만 해서는 바뀌지 않는다');
  assert.deepEqual(picker().querySelectorAll('.pick-box').map(box => [box.value, box.checked]), [['src/cart.js', true]], '그 파일만 묻는다');
  await confirmPick();
  undone = true;
  assert.deepEqual(names(await on.load(file)), [['코드에서 열기', false], ['이 파일 되돌리기 취소', true]]);
  await on.fileActions(file, await on.load(file))[1].act();
  assert.deepEqual(plain(calls.filter(call => call[1]?.files).map(call => call[1])), [{ runId: 'a', files: ['src/cart.js'] }, { runId: 'a', files: ['src/cart.js'], redo: true }]);
  context.room.run = { id: 'b', status: 'running' };
  assert.deepEqual(names(result), [['코드에서 열기', false]], '실행하는 동안에는 파일을 건드리지 않는다');
  assert.deepEqual(plain(on.fileActions({ path: 'gone.js', paths: ['gone.js'], label: '삭제' }, { kind: 'missing' })), [], '지운 파일은 열 것이 없다');
});

test('기록과 다른 내용을 보일 때는 되돌리기 없이 무엇과 비교했는지 적는다', async t => {
  let reply = { path: 'src/cart.js', kind: 'diff', content: '+1' };
  const { context, on } = changesApp(t, work(), { reply: () => { if (reply instanceof Error) throw reply; return reply; } });
  const undoable = result => on.fileActions({ path: 'src/cart.js', paths: ['src/cart.js'], label: '' }, result).some(({ label }) => /되돌리기/u.test(label));
  let result = await on.load({ path: 'src/cart.js' });
  assert.equal(undoable(result), false);
  assert.match(on.note(result), /마지막 커밋과 비교한 내용/u);
  context.uncommittedShown = true;
  assert.equal(undoable(result), false, '커밋 안 한 파일에는 되돌리기를 두지 않는다');
  assert.equal(on.note(result), '');
  context.uncommittedShown = false;
  reply = { path: 'src/cart.js', kind: 'diff', content: '+1', runId: 'a', undone: false, changedSince: true };
  result = await on.load({ path: 'src/cart.js' });
  assert.equal(undoable(result), false);
  assert.match(on.note(result), /다시 바뀐 파일/u);
  reply = Object.assign(Error('기록 없음'), { code: 'UNDO_NO_RECORD' });
  assert.equal((await on.load({ path: 'src/cart.js' })).kind, 'missing');
  assert.doesNotMatch(app, /restore-file/u, '사본 없이 마지막 커밋으로 덮어쓰는 요청은 쓰지 않는다');
});

// 커밋 창에서 무엇이 골라져 있는지 열기 전에는 알 수 없었습니다.
const line = model => (model.line?.parts ? `${model.line.total}개 중 ${model.line.parts.map(({ text }) => text).join(' · ')}` : model.line);
test('변경 보기는 창이 골라 둘 파일 수를 말하고, 커밋한 뒤에는 그 커밋을 적는다', async t => {
  const files = ['src/cart.js', 'src/price.js', 'docs/memo.md'].map(path => ({ path, before: '', after: ' M' }));
  const run = work({ changes: { kind: 'git', files }, undo: { files: 3, maybeMine: 1, undone: 0 } });
  const { context, model } = changesApp(t, run, { reply: () => ({ files: files.map(({ path }) => ({ path, maybeMine: path === 'docs/memo.md' })) }) });
  context.gitInfo = { isGit: true, changedCount: 4, skippedSensitive: 1, files: [...files, { path: 'other.js', after: ' M' }], leftOut: [{ path: '.env', after: ' M', hidden: true, reason: 'secret' }] };
  assert.deepEqual([labels(model()), line(model())], [['되돌리기'], '커밋할 파일을 확인하는 중입니다.'], '기록을 읽기 전에는 무엇을 담을지 모른다');
  await settled();
  assert.deepEqual([labels(model()), line(model())], [['되돌리기', '커밋할 파일 고르기*'], '3개 중 2개 커밋 가능 · 1개 확인 필요']);
  assert.deepEqual(plain(model().scopes), [{ id: 'run', label: '이 실행 3', pressed: true }, { id: 'all', label: '커밋 안 한 파일 5', pressed: false }]);
  context.uncommittedShown = true;
  assert.deepEqual([labels(model(null)), model(null).count, line(model(null))], [['커밋할 파일 고르기*'], '파일 5개', '5개 중 2개 커밋 가능 · 2개 확인 필요 · 1개 비밀 파일'], '다른 보기에서도 같은 파일을 확인하게 하고, 이 세션의 실행이 바꾸지 않은 파일도 그렇다');
  context.uncommittedShown = false;
  context.gitInfo = { isGit: true, changedCount: 0, files: [] };
  run.outcome = { state: 'done', commits: [{ sha: 'a1b2c3d4e5', subject: '할인 수정' }, { sha: '0000000', subject: '먼저 한 커밋' }], files: { count: 3, list: files } };
  model();
  await settled();
  assert.deepEqual([labels(model()), model().state, line(model()), model().scopes.length], [['파일 내용 되돌리기'], '커밋 2개', '', 0], '커밋은 남고 파일만 되돌아간다');
  assert.equal(model().done, true);
  assert.equal(model().actions[0].danger, true);
  context.gitInfo = { isGit: true, changedCount: 1, files: [files[1]] };
  model();
  await settled();
  assert.deepEqual([labels(model()), model().state, line(model())], [['파일 내용 되돌리기', '커밋할 파일 고르기*'], '', '3개 중 2개 커밋함 · 1개 커밋 가능'], '남은 것이 있으면 커밋했다고 하지 않고, 한 커밋은 되돌려도 남는다고 말한다');
  context.gitInfo = { isGit: true, changedCount: 60, files: [{ path: 'other.js', after: ' M' }] };
  model();
  await settled();
  assert.deepEqual([labels(model()), model().state, line(model())], [['파일 내용 되돌리기', '커밋할 파일 고르기*'], '', ''], '목록이 잘렸으면 세지 않고, 모두 커밋했다고도 하지 않는다');
  context.room.run = { id: 'b', status: 'running' };
  assert.deepEqual([labels(model()), model().state, line(model())], [[], '', '실행 중입니다. 끝나면 커밋할 수 있습니다.']);
});

// '파일 14개'가 제목이라, 어느 일의 변경을 읽고 있는지 화면에서 알 수 없었습니다.
test('변경 보기의 제목은 그 실행이 끝낸 일이고, 없으면 시킨 말의 첫 줄이다', t => {
  const run = work({ request: '@클로 쿠폰을 쓰면 금액이 달라.\n\n고쳐줘', taskIds: ['1', '2'], taskResults: [{ id: '1', status: 'done', title: '쿠폰 할인 계산' }, { id: '2', status: 'blocked', title: '정산' }] });
  const { context, model } = changesApp(t, run);
  assert.equal(model().title, '쿠폰 할인 계산');
  run.taskResults[1].status = 'done';
  assert.equal(model().title, '쿠폰 할인 계산 외 1개');
  run.taskResults = [];
  assert.equal(model().title, '쿠폰을 쓰면 금액이 달라.');
  run.request = '';
  assert.equal(model().title, '이 실행이 바꾼 파일');
  context.uncommittedShown = true;
  assert.equal(model(null).title, '커밋 안 한 파일');
});

test('커밋한 기록이 없는 호스트에서는 남은 변경이 없다고만 하고, 되돌리기의 자리는 그대로 둔다', t => {
  const files = [{ path: 'src/cart.js', before: '', after: ' M' }];
  const { context, model } = changesApp(t, work({ undo: undefined, checkpoint: { id: 'c' }, changes: { kind: 'git', files } }));
  context.gitInfo = { isGit: true, changedCount: 1, files: [{ path: 'other.md', after: '??' }] };
  assert.deepEqual([labels(model()), model().state, model().done, line(model())], [['되돌리기'], '커밋할 변경 없음', false, '']);
});

// 결과의 목록은 50개에서 끊깁니다. 52개를 바꾼 실행에서 50개만 커밋하고 '커밋함'이라고 했습니다.
test('파일이 50개를 넘어도 모두 보이고 모두 세며, 남은 것이 있으면 커밋했다고 하지 않는다', async t => {
  const files = Array.from({ length: 60 }, (_, at) => ({ path: `src/part-${String(at).padStart(2, '0')}.js`, before: '', after: ' M' }));
  const outcome = { state: 'done', commits: [], files: { count: 60, list: files.slice(0, 50) } };
  const run = work({ changes: { kind: 'git', files }, undo: { files: 60, maybeMine: 0, undone: 0 }, outcome });
  const { context, calls, model } = changesApp(t, run, { reply: path => (path.endsWith('/git-workflow') ? { files: context.gitInfo.files } : { files: files.map(({ path }) => ({ path })) }) });
  context.gitInfo = { isGit: true, changedCount: 60, files };
  model();
  await settled();
  assert.deepEqual([model().count, model().files.length, labels(model()).at(-1), line(model())], ['파일 60개', 60, '커밋할 파일 고르기*', '']);
  await context.openCommit(run);
  await confirmPick();
  assert.equal(calls.findLast(([path]) => path.endsWith('/git-commit'))[1].files.length, 60, '창도 모두 담는다');
  outcome.commits = [{ sha: 'a1b2c3d4e5' }];
  context.gitInfo = { isGit: true, changedCount: 10, files: files.slice(50) };
  model();
  await settled();
  assert.deepEqual([model().state, line(model()), labels(model()).at(-1)], ['', '60개 중 50개 커밋함 · 10개 커밋 가능', '커밋할 파일 고르기*']);
  context.gitInfo = { isGit: true, changedCount: 0, files: [] };
  model();
  await settled();
  assert.equal(model().state, '커밋함 a1b2c3d');
});

test('이름을 모르는 파일은 비밀 파일이라고 짐작하지 않는다', async t => {
  const files = Array.from({ length: 250 }, (_, at) => ({ path: `src/part-${at}.js`, before: '', after: ' M' }));
  const { model } = changesApp(t, work({ changes: { kind: 'git', files }, outcome: { state: 'done', files: { count: 262, list: files.slice(0, 50) } } }));
  assert.deepEqual([model().count, model().note], ['파일 262개', '그 밖의 파일 12개는 목록에 없습니다.']);
});

const later = { files: [{ path: 'src/cart.js', changedSince: true }, { path: 'src/price.js' }] };
// 지난 실행의 화면에는 그 실행이 바꾼 내용만 보입니다. 뒤에 같은 파일을 다른 실행이나 사용자가 고쳤으면 커밋은 보이지 않는 내용까지 담습니다.
test('실행이 끝난 뒤 다시 바뀐 파일이 있으면 그 화면에서는 커밋하지 않고 커밋 안 한 파일로 보낸다', async t => {
  const files = ['src/cart.js', 'src/price.js'].map(path => ({ path, before: '', after: ' M' }));
  const run = work({ changes: { kind: 'git', files }, undo: { files: 2, maybeMine: 0, undone: 0 } });
  const { context, on, model, calls } = changesApp(t, run, { reply: path => (path.endsWith('/git-workflow') ? { branch: 'main', files } : later) });
  context.gitInfo = { isGit: true, changedCount: 2, files };
  model();
  await settled();
  assert.deepEqual(labels(model()), ['되돌리기', '커밋 안 한 파일 보기*']);
  assert.match(line(model()), /파일 1개가 이 실행이 끝난 뒤 다시 바뀌었습니다/u);
  assert.deepEqual(plain(model().files.map(({ path, group }) => [path, group])), [['src/cart.js', 'check'], ['src/price.js', 'ready']]);
  assert.match(model().files[0].check, /끝난 뒤 다시 바뀌었습니다/u);
  await on.act('all');
  assert.equal(context.uncommittedShown, true);
  await context.openCommit(run);
  assert.deepEqual(picker().querySelectorAll('.pick-box').map(box => [box.value, box.checked]), [['src/cart.js', false], ['src/price.js', true]]);
  assert.match(picker().textContent, /끝난 뒤 다시 바뀌었습니다/u);
  await confirmPick();
  assert.deepEqual(plain(calls.findLast(([path]) => path.endsWith('/git-commit'))[1].files), ['src/price.js']);
});

test('기록이 없는 호스트에서는 뒤의 실행과 저장한 시각으로 다시 바뀐 파일을 가려낸다', t => {
  const at = '2026-01-02T03:04:05.000Z';
  const saved = Date.parse(at);
  const files = ['src/cart.js', 'src/price.js', 'src/same.js'].map((path, i) => ({ path, before: '', after: ' M', modified: saved + [0, 60_000, -10][i] }));
  const run = work({ endedAt: at, changes: { kind: 'git', files } });
  const next = { id: 'b', status: 'done', changes: { kind: 'git', files: [files[0]] } };
  const { context, model } = changesApp(t, run, { room: { history: [run, next] } });
  context.gitInfo = { isGit: true, changedCount: 3, files };
  assert.deepEqual(plain(model().files.map(({ path, group }) => [path, group])), [['src/cart.js', 'check'], ['src/price.js', 'check'], ['src/same.js', 'ready']]);
  assert.deepEqual(plain(context.changesModel(next).files.map(({ group }) => group)), ['ready'], '마지막 실행이 바꾼 내용은 지금 내용이다');
  context.room.history = [run, { ...next, worktree: '/data/copy' }];
  assert.equal(model().files[0].group, 'ready', '다른 폴더에서 한 실행은 이 파일을 바꾸지 않았다');
});

test('실행 전부터 바뀌어 있던 파일은 그 줄과 화면에서 말한다', async t => {
  const files = ['src/cart.js', 'src/price.js'].map(path => ({ path, before: '', after: ' M' }));
  const run = work({ changes: { kind: 'git', files, preexisting: 1, earlier: ['src/cart.js'] }, undo: { files: 2, maybeMine: 0, undone: 0 } });
  const { context, on, model } = changesApp(t, run, { reply: path => (path.endsWith('/git-workflow') ? { files } : { files: files.map(({ path: name }) => ({ path: name })) }) });
  context.gitInfo = { isGit: true, changedCount: 2, files };
  model();
  await settled();
  assert.deepEqual([plain(model().warning), model().note], [{ text: 'cart.js에 이 실행 전부터 있던 변경이 있습니다. 커밋하면 함께 들어갑니다.', label: '합친 내용 보기', path: 'src/cart.js' }, '']);
  run.changes.earlier.push('src/price.js');
  assert.match(model().warning.text, /^cart\.js 외 1개에 이 실행 전부터/u);
  run.changes.earlier.pop();
  const went = [];
  context.showUncommitted = (...to) => went.push(to);
  on.whole('src/cart.js');
  assert.deepEqual([went, model(null).warning], [[['src/cart.js', run]], null], '합친 내용을 보이는 화면의 그 파일로 가고, 거기서는 더 말하지 않는다');
  await context.openCommit(run);
  assert.deepEqual(picker().querySelectorAll('.pick-note').map(note => note.textContent), ['이 실행 전부터 있던 변경도 함께 커밋됩니다.']);
  assert.doesNotMatch(picker().textContent, /같은 파일에 있던 예전 변경/u, '어느 파일인지 알면 두 번 말하지 않는다');
});

// 창을 열어 둔 사이 에이전트나 편집기가 파일을 또 바꾸면, 고를 때와 다른 내용이 커밋됐습니다.
test('커밋은 창을 연 때의 파일 상태를 함께 보내고, 그사이 바뀌었으면 그 파일을 빼고 다시 고르게 한다', async t => {
  let stamp = '1-1-1';
  const found = () => ({ branch: 'main', stamped: true, files: [{ path: 'src/cart.js', after: ' M', stamp }, { path: 'src/old.js', after: ' D' }, { path: 'src/price.js', after: ' M', stamp: '2-2-2' }] });
  let refuse = true;
  const { context, calls } = appWith(t, roomOf({ run: null }), { reply: (path, body) => {
    if (!body) return found();
    if (refuse) throw Object.assign(Error('창을 연 뒤에 다시 바뀐 파일이 있어 커밋하지 않았습니다.'), { code: 'STALE_RUN' });
    return {};
  } });
  withChanges(context);
  await context.openCommit(null);
  picker().querySelector('[name="message"]').value = '할인을 고침';
  stamp = '1-9-9';
  await confirmPick();
  const sent = () => plain(calls.filter(([path]) => path.endsWith('/git-commit')).map(([, body]) => body)).at(-1);
  assert.deepEqual(sent(), { message: '할인을 고침', files: ['src/cart.js', 'src/old.js', 'src/price.js'], stamps: ['1-1-1', null, '2-2-2'] });
  assert.deepEqual(picker().querySelectorAll('.pick-box').map(box => [box.value, box.checked]), [['src/cart.js', false], ['src/old.js', true], ['src/price.js', true]]);
  refuse = false;
  picker().querySelectorAll('.pick-box')[0].checked = true;
  await confirmPick();
  assert.deepEqual(sent().stamps, ['1-9-9', null, '2-2-2'], '다시 고르면 새로 읽은 상태를 보낸다');
});

test('파일의 상태를 모르는 호스트에는 보내지 않는다', async t => {
  const { context, calls } = appWith(t, roomOf({ run: null }), { reply: (path, body) => (body ? {} : { files: [{ path: 'src/cart.js', after: ' M' }] }) });
  withChanges(context);
  await context.openCommit(null);
  picker().querySelector('[name="message"]').value = '할인을 고침';
  await confirmPick();
  assert.deepEqual(plain(calls.find(([path]) => path.endsWith('/git-commit'))[1]), { message: '할인을 고침', files: ['src/cart.js'] });
});

// 답이 늦는 사이 다른 세션을 열면, 그 세션 위에 앞 세션의 커밋 창이 떴습니다.
for (const [name, open] of [['커밋', (context, run) => context.openCommit(run)], ['되돌리기', (context, run) => context.openUndo(run)]]) {
  test(name + ' 창의 답이 늦게 와도 그사이 연 다른 세션 위에 창을 띄우지 않는다', async t => {
    const answers = [];
    const run = work({ undo: { files: 1, maybeMine: 0, undone: 0 } });
    const { context, calls } = appWith(t, roomOf({ run }), { reply: path => new Promise(resolve => { answers.push(() => resolve(path.endsWith('/git-workflow') ? { files: [{ path: 'src/cart.js', after: ' M' }] } : record)); }) });
    withChanges(context);
    const first = context.room;
    const opening = open(context, run);
    context.switched += 1;
    for (const answer of answers) answer();
    await opening;
    assert.equal(picker(), null, '누른 세션을 아직 읽는 중이어도 창을 띄우지 않는다');
    assert.ok(calls.every(([path]) => path.startsWith('/api/rooms/r/')), '묻는 것은 처음 세션의 일이다');
    assert.equal(context.room, first);
    answers.length = 0;
    const again = open(context, run);
    for (const answer of answers) answer();
    await again;
    assert.ok(picker(), '그 세션에 그대로 있으면 연다');
  });
}

test('커밋을 기다리는 사이 다른 세션으로 가면 결과는 처음 세션에 적고, 지금 화면은 건드리지 않는다', async t => {
  let done;
  const { context, calls } = appWith(t, roomOf({ run: null }), { reply: (path, body) => (body ? new Promise((resolve, reject) => { done = { resolve, reject }; }) : { files: [{ path: 'src/cart.js', after: ' M' }] }) });
  withChanges(context);
  await context.openCommit(null);
  picker().querySelector('[name="message"]').value = '할인을 고침';
  const sending = confirmPick();
  await settled();
  context.room = roomOf({ id: 'other', run: null });
  done.resolve({});
  await sending;
  assert.equal(calls.at(-1)[0], '/api/rooms/r/git-commit', '다른 세션의 Git 상태를 읽지 않는다');
  context.room = roomOf({ run: null });
  await context.openCommit(null);
  picker().querySelector('[name="message"]').value = '할인을 고침';
  const failing = confirmPick();
  await settled();
  await picker().close();
  done.reject(Error('커밋 훅이 거절했습니다.'));
  await failing;
  assert.deepEqual(plain(calls.at(-1)), ['toast', { kind: 'error', title: '커밋하지 못했습니다', body: '커밋 훅이 거절했습니다.' }]);
});

// 짝지은 기기에서는 내용이나 기록을 읽을 때마다 Mac에 확인 창이 뜹니다. 화면을 여는 것만으로 여러 번 물었습니다.
test('짝지은 기기는 누르기 전에는 Mac이 물어야 하는 것을 읽지 않는다', async t => {
  const files = ['src/cart.js', 'docs/memo.md'].map(path => ({ path, before: '', after: ' M' }));
  const run = work({ changes: { kind: 'git', files }, undo: { files: 2, maybeMine: 1, undone: 0 } });
  const { context, calls, on, model } = changesApp(t, run, { context: { studioPage: true }, reply: path => (path.endsWith('/git-workflow') ? { files } : { files: [{ path: 'src/cart.js' }, { path: 'docs/memo.md', maybeMine: true }] }) });
  context.gitInfo = { isGit: true, changedCount: 2, files };
  assert.equal(on.asks(), true);
  assert.deepEqual([labels(model()), line(model())], [['되돌리기', '커밋할 파일 고르기*'], '2개 중 1개 커밋 가능 · 1개 확인 필요'], '어느 파일인지는 몰라도 몇 개인지는 안다');
  await settled();
  assert.deepEqual(calls, []);
  await context.openCommit(run);
  assert.deepEqual(plain(calls.map(([path, body]) => (path === 'toast' ? body?.title ?? null : path))),
    ['/api/rooms/r/git-workflow', '/api/rooms/r/rollback?runId=a', 'Mac에서 허용을 기다리는 중입니다', null], '커밋을 눌러야 묻고, 기다리는 동안 무엇을 기다리는지 말한다');
  run.undo.maybeMine = 0;
  calls.length = 0;
  await context.openCommit(run);
  assert.deepEqual(plain(calls.map(([path]) => path)), ['/api/rooms/r/git-workflow'], '물을 까닭이 없으면 묻지 않는다');
});

// 새 이름만 되돌리면 새 파일은 지워지고 옛 파일은 돌아오지 않아, 프로젝트에서 내용이 사라졌습니다.
test('이름을 바꾼 파일은 파일의 메뉴에서도 두 이름을 함께 되돌린다', async t => {
  const files = [{ path: 'docs/old.md', kind: 'delete', renamedTo: 'docs/new.md' }, { path: 'docs/new.md', kind: 'add', renamedFrom: 'docs/old.md' }];
  const run = work({ changes: { kind: 'git', files: [] }, undo: { files: 2, maybeMine: 0, undone: 0 } });
  const { calls, on, model } = changesApp(t, run, { reply: (path, body) => (body ? {} : { files }) });
  model();
  await settled();
  const [file, ...rest] = model().files;
  assert.deepEqual([file.path, file.label, rest.length], ['docs/new.md', '이름 바꿈', 0]);
  const [, undo] = on.fileActions(file, { kind: 'diff', runId: 'a', undone: false });
  assert.equal(undo.label, '이름 바꾸기 되돌리기…');
  await undo.act(button('', '', () => {}));
  await confirmPick();
  assert.deepEqual(plain(calls.findLast(call => call[1]?.files)[1]), { runId: 'a', files: ['docs/new.md', 'docs/old.md'] });
  // 되돌리기를 취소할 때는 새 이름만 돌아와 파일이 둘이 됐습니다.
  for (const item of files) item.undone = true;
  run.undo = { files: 2, maybeMine: 0, undone: 2 };
  model();
  await settled();
  const [back] = model().files;
  assert.equal(back.label, '되돌림');
  const [, redo] = on.fileActions(back, { kind: 'diff', runId: 'a', undone: true });
  assert.equal(redo.label, '이름 바꾸기 되돌리기 취소');
  await redo.act();
  assert.deepEqual(plain(calls.findLast(call => call[1]?.files)[1]), { runId: 'a', files: ['docs/new.md', 'docs/old.md'], redo: true });
});

// 되돌리기 창에는 있는 파일인데 파일의 메뉴에는 '코드에서 열기'뿐이었습니다.
test('내용이 같은 이름 바꾸기는 기록이 없는 파일이어도 메뉴에서 되돌릴 수 있고, 그 뒤에 바뀌었으면 되돌릴 수 없다', async t => {
  const files = [{ path: 'src/same.js', kind: 'delete', renamedTo: 'src/core/same.js', maybeMine: true }, { path: 'src/core/same.js', kind: 'add', renamedFrom: 'src/same.js', same: true, maybeMine: true }];
  const run = work({ changes: { kind: 'git', files: [] }, undo: { files: 2, maybeMine: 2, undone: 0 } });
  const { context, on, model } = changesApp(t, run, { reply: (path, body) => (body ? {} : { files }) });
  const open = { isGit: true, changedCount: 2, files: [{ path: 'src/core/same.js', after: '??', renamedFrom: 'src/same.js', same: true }, { path: 'src/same.js', after: ' D', renamedTo: 'src/core/same.js' }] };
  context.gitInfo = open;
  model();
  await settled();
  const [file] = model().files;
  assert.deepEqual([file.path, file.same, Boolean(file.check)], ['src/core/same.js', true, true]);
  const labels = () => plain(on.fileActions(file, undefined).map(({ label }) => label));
  assert.deepEqual(labels(), ['코드에서 열기', '이름 바꾸기 되돌리기…']);
  files[1].changedSince = true;
  assert.deepEqual(labels(), ['코드에서 열기'], '되돌리기 창도 이 파일은 고르지 못한다');
});

test('이름을 바꾼 파일의 한쪽이 다시 바뀌었으면 되돌리기를 취소할 때 두 이름을 모두 그대로 둔다', async t => {
  const files = [{ path: 'old.md', kind: 'delete', renamedTo: 'new.md', undone: true, changedSince: true }, { path: 'new.md', kind: 'add', renamedFrom: 'old.md', undone: true }, { path: 'a.js', undone: true }];
  const { context, calls } = appWith(t, roomOf({ run: work({ undo: { files: 0, maybeMine: 0, undone: 3 } }) }), { reply: (path, body) => (body ? {} : { files }) });
  withChanges(context);
  await context.runCardAct({ id: 'redo' }, 'a', {});
  assert.deepEqual(plain(calls.find(call => call[1]?.files)[1].files), ['a.js']);
});

// 되돌린 파일은 바뀐 파일의 목록에서 곧바로 빠지고 기록을 읽어야 돌아옵니다. 그사이 파일이 사라졌다 나타나며 초점도 잃었습니다.
test('되돌린 직후 기록을 읽는 동안에는 보던 파일을 치우지 않는다', async t => {
  let answer;
  const run = work({ undo: { files: 1, maybeMine: 0, undone: 0 } });
  const { context } = changesApp(t, run, { reply: () => new Promise((resolve, reject) => { answer = { resolve, reject }; }) });
  const drawn = [];
  Object.assign(context, { statusText() {}, setRequestText() {}, renderRunMeta() {}, runChangesText() {}, renderReviewProgress() {}, renderRunTasks() {}, syncChangesPanel() {} });
  context.changesView = { render: model => drawn.push(model.files.map(file => file.path)), shows: () => drawn.length > 0 };
  runInNewContext(part('function renderStudioRunDetail()', 'function renderHistory()').replaceAll('changesUi', 'changesView'), context);
  context.renderHistory = context.renderStudioRunDetail;
  context.renderStudioRunDetail();
  Object.assign(run, { undo: { files: 1, maybeMine: 0, undone: 1 }, changes: { kind: 'git', files: [] } });
  context.renderStudioRunDetail();
  assert.equal(drawn.length, 1);
  answer.resolve({ files: [{ path: 'src/cart.js', undone: true }] });
  await settled();
  assert.deepEqual(plain(drawn.at(-1)), ['src/cart.js']);
  run.undo = { files: 1, maybeMine: 0, undone: 2 };
  context.renderStudioRunDetail();
  answer.reject(Error('끊김'));
  await settled();
  assert.equal(drawn.length, 3, '기록을 읽지 못해도 멈춰 있지 않는다');
});

test('비밀이 든 파일은 수에 넣고 목록에 없다고 말하며, 파일이 없으면 까닭을 말한다', t => {
  const { context, model } = changesApp(t, work({ outcome: { state: 'done', files: { count: 1, hidden: 2, list: [{ path: 'src/cart.js' }] } } }));
  assert.deepEqual([model().count, line(model()), model().note], ['파일 3개', '3개 중 1개 커밋 가능 · 2개 비밀 파일', ''], '제목 아래에서 말한 것을 되풀이하지 않는다');
  context.room.run = { id: 'b', status: 'running' };
  assert.equal(model().note, '비밀 정보가 들어 있을 수 있는 파일 2개는 목록에 없습니다.');
  context.room.run = null;
  assert.deepEqual([model(work({ changes: { kind: 'git', files: [] } })).count, model(work({ changes: { kind: 'git', files: [] } })).note], ['바뀐 파일 없음', '이 실행은 파일을 바꾸지 않았습니다.']);
  assert.match(model(work({ changes: undefined })).note, /기록이 없습니다/u);
  // 되돌린 파일은 호스트가 바뀐 파일의 목록에서 뺍니다. 바로 위에 '되돌리기 취소'가 있는데도 기록이 없다고 했습니다.
  for (const run of [work({ changes: undefined, outcome: { version: 1, state: 'reverted' } }), work({ changes: undefined, status: 'stopped', error: 'RESTORED' })]) assert.equal(model(run).note, '이 실행이 바꾼 파일을 되돌렸습니다.');
  assert.equal(model(work({ mode: 'discuss', changes: undefined })).note, '', '의견만 나눈 실행에는 적을 것이 없다');
  context.uncommittedShown = true;
  context.gitInfo = { isGit: true, changedCount: 0, files: [] };
  assert.deepEqual([model(null).count, model(null).note, labels(model(null))], ['변경 없음', '커밋하지 않은 변경이 없습니다.', []]);
  context.gitInfo = { isGit: true, changedCount: 90, files: [{ path: 'a.js', after: ' M' }] };
  assert.match(model(null).note, /그 밖의 파일 89개는 목록에 없습니다\./u);
});

// code-22: 한 번 읽지 못했다고 알던 브랜치와 변경 수를 지웠습니다.
test('Git 상태를 읽지 못하면 한 번 더 읽고, 그래도 안 되면 마지막 상태를 남긴다', async t => {
  let failures = 1;
  const known = { isGit: true, branch: 'main' };
  const context = { window: {}, room: { id: 'r', workspace: '/tmp/shop' }, gitInfo: known, gitRevision: 0, readGitInfo: (read, last) => readGitInfo(read, last, { pause: 1 }), projectMcpUi: { refresh() {} }, forgetDrawn() {}, render() {}, route: id => '/api/rooms/' + id,
    api: async () => { if (failures-- > 0) throw Error('일시 오류'); return { isGit: true, branch: 'next' }; } };
  const functions = part('const listsAll =', '// 이 실행이 바꾼 파일 가운데') + part('async function fetchGitInfo(', 'async function selectRoom(');
  runInNewContext(functions, context);
  await context.fetchGitInfo('r');
  assert.equal(context.gitInfo.branch, 'next');
  context.gitInfo = known;
  failures = 2;
  await context.fetchGitInfo('r');
  assert.deepEqual(context.gitInfo, { ...known, unread: true });
  // git-info의 목록은 40개에서 끊깁니다. 그대로 세면 남은 파일을 두고 모두 커밋했다고 하게 됩니다.
  const files = Array.from({ length: 60 }, (_, at) => ({ path: `f${at}.js`, after: ' M' }));
  const read = [];
  context.api = async path => { read.push(path); return path.endsWith('/git-info') ? { isGit: true, branch: 'main', changedCount: 60, files: files.slice(0, 40) } : { isGit: true, changedCount: 60, files }; };
  await context.fetchGitInfo('r');
  assert.deepEqual([read, context.gitInfo.files.length, context.gitInfo.branch], [['/api/rooms/r/git-info', '/api/rooms/r/git-workflow'], 60, 'main']);
  context.api = async path => { if (path.endsWith('/git-workflow')) throw Error('없는 주소'); return { isGit: true, changedCount: 60, files: files.slice(0, 40) }; };
  await context.fetchGitInfo('r');
  assert.equal(context.gitInfo.files.length, 40, '모두 읽지 못하면 끊긴 목록을 둔다');
});

// 터미널에서 커밋해도 카드는 새로 고칠 때까지 '커밋 전'이라고 했습니다.
test('화면으로 돌아오면 Git 상태만 5초에 한 번까지 다시 읽고, 그대로면 아무것도 다시 그리지 않는다', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let clock = 0, drawn = 0, answer = { isGit: true, branch: 'main', changedCount: 1, files: [{ path: 'a.js', after: ' M' }] };
  const reads = [], servers = [];
  const context = { window: { quorumNativeClassic: true }, document: { visibilityState: 'visible' }, performance: { now: () => clock }, setTimeout, room: { id: 'r', workspace: '/w' }, gitInfo: structuredClone(answer), gitRevision: 0,
    readGitInfo: (read, last) => readGitInfo(read, last, { pause: 0 }), projectMcpUi: { refresh: () => servers.push('mcp') }, projectCliUi: { refresh: () => servers.push('cli') }, forgetDrawn() {}, render() { drawn += 1; }, route: id => '/api/rooms/' + id,
    api: async path => { reads.push(path); if (!answer) throw Error('일시 오류'); return structuredClone(answer); } };
  runInNewContext(part('const listsAll =', '// 이 실행이 바꾼 파일 가운데') + part('async function fetchGitInfo(', '// 목록을 읽었지만 세션이'), context);
  const settle = async () => { for (let i = 0; i < 8; i++) await Promise.resolve(); };
  const pass = async ms => { clock += ms; t.mock.timers.tick(ms); await settle(); };
  clock = 60_000;
  context.rereadGit();
  context.rereadGit();
  await settle();
  assert.deepEqual([reads.length, drawn, servers], [1, 0, []], '보이는 것과 초점이 함께 와도 한 번이고, 그대로면 그리지 않는다');
  answer = { isGit: true, branch: 'main', changedCount: 0, files: [] };
  await pass(3000);
  context.rereadGit();
  await settle();
  assert.equal(reads.length, 1);
  await pass(2000);
  assert.deepEqual([reads.length, drawn, context.gitInfo.changedCount], [2, 1, 0], '5초 안에 돌아왔으면 5초가 될 때 읽는다');
  context.document.visibilityState = 'hidden';
  await pass(60_000);
  context.rereadGit();
  await settle();
  assert.equal(reads.length, 2, '보이지 않는 화면은 읽지 않는다');
  context.document.visibilityState = 'visible';
  context.room = { id: 'r', workspace: '/w', demo: true };
  context.rereadGit();
  await settle();
  assert.deepEqual([reads.length, drawn], [2, 1]);
  assert.match(app, /visibilityState !== 'visible'\) return;\s*redrawLimits\(\);\s*rereadGit\(\);/u);
  assert.match(app, /window\.addEventListener\('focus', rereadGit\);/u);
});

test('카드에 넘기는 커밋 전의 수는 이 실행이 바꾼 파일 가운데 남은 것이고, 다 알 수 없으면 비운다', t => {
  const list = [{ path: 'src/a.js', status: 'M' }, { path: 'src/new.js', status: 'R', renamedFrom: 'src/old.js' }, { path: 'src/c.js', status: 'M' }];
  const work = { id: 'a', lineageId: 'a', status: 'done', outcome: { version: 1, state: 'done', open: [], notes: [], commits: [{ sha: 'abcdef1' }], actions: [], files: { count: 3, hidden: 0, list } } };
  const { context } = appWith(t, roomOf({ run: work }));
  const dirty = (paths, extra) => { context.gitInfo = { isGit: true, changedCount: paths.length, files: paths.map(path => ({ path })), ...extra }; return [context.runCardOptions(work).uncommitted, context.runCardOptions(work).committable]; };
  assert.deepEqual(dirty(['src/a.js', 'src/new.js', 'src/old.js', 'src/c.js', 'other.js']), [3, true], '이름을 바꾼 파일은 하나다');
  assert.deepEqual(dirty(['src/c.js', 'other.js']), [1, true]);
  assert.deepEqual(dirty(['other.js']), [0, false]);
  assert.deepEqual(dirty(['src/c.js'], { changedCount: 60 }), [undefined, true], 'Git의 목록이 잘렸다');
  assert.deepEqual(dirty(['src/a.js', 'src/new.js', 'src/c.js'], { changedCount: 60 }), [3, true], '잘렸어도 모두 남은 것은 안다');
  work.outcome.files.count = 4;
  assert.deepEqual(dirty(['src/c.js']), [undefined, true], '이름을 모르는 파일이 있다');
  context.gitInfo = { isGit: false };
  assert.deepEqual([context.runCardOptions(work).uncommitted, context.runCardOptions(work).committable], [undefined, false]);
});

// 실제 저장소의 상태로 카드의 말을 봅니다. 호스트처럼 git status와 저장한 시각을 넘깁니다. 실행은 한 시간 전에 끝났습니다.
const endedAt = new Date(Date.now() - 3600_000).toISOString();
function shop(t) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'quorum-commit-words-')));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const env = { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_NOSYSTEM: '1' };
  const git = (...args) => execFileSync('git', ['-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', ...args], { cwd: root, encoding: 'utf8', env, stdio: ['ignore', 'pipe', 'ignore'] });
  let edits = 0;
  // 저장할 때마다 길이가 다릅니다. 길이와 시각이 같은 파일을 Git은 바뀌지 않은 것으로 볼 수 있습니다.
  const hand = path => writeFileSync(join(root, path), `// ${'.'.repeat(edits += 1)}\n`);
  const during = path => { hand(path); utimesSync(join(root, path), new Date(endedAt), new Date(Date.parse(endedAt) - 5000)); };
  git('init', '-q');
  for (const path of ['a.js', 'b.js', 'c.js', 'README.md']) hand(path);
  git('add', '-A');
  git('commit', '-qm', '첫 버전');
  const runs = [], calls = [];
  const { context } = appWith(t, roomOf({ run: null, history: runs, messages: [] }), { reply: path => { calls.push(path); return { files: [] }; } });
  withChanges(context);
  return {
    root, git, hand, runs, calls, context,
    // 실행 하나가 파일을 고치고 끝났습니다. 호스트가 아는 이 실행의 커밋(commits)과 커밋을 권하는지(offers)는 그 뒤에 바뀝니다.
    run(...paths) {
      paths.forEach(during);
      const id = 'run-' + (runs.length + 1), list = paths.map(path => ({ path, status: 'M' }));
      const run = { id, lineageId: id, status: 'done', endedAt, undo: { files: paths.length, undone: 0 }, changes: { kind: 'git', files: paths.map(path => ({ path, before: '', after: ' M' })) }, outcome: { version: 1, state: 'done', open: [], notes: [], files: { count: paths.length, hidden: 0, list } } };
      for (const past of runs) this.host(past, { offers: false });
      runs.push(run);
      return this.host(run, { commits: [], offers: true });
    },
    host(run, { commits = run.outcome.commits, offers }) {
      Object.assign(run.outcome, { commits, actions: ['view_changes', ...(offers ? ['commit'] : []), 'undo'].map(id => ({ id })) });
      return run;
    },
    // 앱에서 커밋했습니다. 호스트는 커밋을 마지막 실행에만 적고, 그 실행의 파일이 모두 들었으면 더 권하지 않습니다.
    commit(run, ...paths) {
      git('commit', '-qm', '정리', '--', ...paths);
      this.host(run, { commits: [{ sha: git('rev-parse', 'HEAD').trim(), subject: '정리' }], offers: paths.length < run.outcome.files.count });
    },
    say() {
      const files = git('status', '--porcelain', '-z', '-uall').split('\0').filter(Boolean).map(row => ({ path: row.slice(3), after: row.slice(0, 2) }))
        .map(file => ({ ...file, modified: statSync(join(root, file.path), { throwIfNoEntry: false })?.mtimeMs }));
      context.gitInfo = { isGit: true, changedCount: files.length, files };
      const models = context.runCardModels();
      return runs.map(({ id }) => models.get(id).title.replace(/^파일 \d+개를 바꿨습니다(?: · )?/u, ''));
    },
    strong: run => context.runCardModels().get(run.id).actions.filter(({ primary }) => primary).map(({ id }) => id),
  };
}

test('커밋을 터미널에서 되돌리면 커밋 전이고, 그 파일이 다시 바뀌면 커밋했다고도 안 했다고도 하지 않는다', t => {
  for (const [name, back] of [['--soft', []], ['--mixed', []], ['--mixed', ['stash', 'stash pop']]]) {
    const project = shop(t), run = project.run('a.js', 'b.js');
    assert.deepEqual(project.say(), ['커밋 전']);
    project.commit(run, 'a.js', 'b.js');
    assert.deepEqual([project.say(), project.strong(run)], [['커밋함'], []]);
    project.git('reset', '-q', name, 'HEAD~1');
    assert.deepEqual([project.say(), project.strong(run)], [['커밋 전'], ['view_changes']], name);
    for (const step of back) project.git(...step.split(' '), '-q');
    if (back.length) assert.deepEqual(project.say(), [''], '넣었다 꺼낸 파일은 저장한 시각이 새것이라 그대로인지 모른다');
    project.hand('a.js');
    assert.deepEqual([project.say(), project.strong(run)], [[''], ['view_changes']], [name, ...back].join(', '));
  }
});

test('커밋을 고쳐 쓴 뒤에도 커밋함이고, 커밋한 파일이 다시 바뀌면 말하지 않는다', t => {
  const project = shop(t), run = project.run('a.js');
  project.commit(run, 'a.js');
  project.git('commit', '-q', '--amend', '-m', '다른 말');
  assert.deepEqual(project.say(), ['커밋함']);
  project.hand('a.js');
  assert.deepEqual(project.say(), ['']);
  const line = project.context.runCardModels().get(run.id).commits;
  assert.deepEqual([line.length, line[0].subject], [1, '정리'], '카드의 커밋 줄은 그대로다');
});

test('일부만 커밋했으면 남은 수를, 다 커밋했으면 커밋함을 말한다', t => {
  const project = shop(t), run = project.run('a.js', 'b.js', 'c.js');
  project.commit(run, 'a.js', 'b.js');
  assert.deepEqual([project.say(), project.strong(run)], [['1개 커밋 전'], ['view_changes']]);
  project.hand('a.js');
  assert.deepEqual(project.say(), [''], '다시 바뀐 a.js를 커밋하지 않은 이 실행의 파일로 세지 않는다');
  project.git('checkout', '--', 'a.js');
  assert.deepEqual(project.say(), ['1개 커밋 전']);
  project.commit(run, 'c.js');
  project.host(run, { offers: false });
  assert.deepEqual([project.say(), project.strong(run)], [['커밋함'], []]);
  rmSync(join(project.root, 'b.js'));
  assert.deepEqual(project.say(), [''], '지운 파일에는 저장한 시각이 없어 상태로 안다');
});

test('다 커밋한 파일을 다른 실행이 다시 바꾸면 앞의 실행은 말하지 않고, 바꾼 실행만 커밋 전이다', t => {
  const project = shop(t), run = project.run('a.js');
  project.commit(run, 'a.js');
  project.run('README.md');
  assert.deepEqual(project.say(), ['커밋함', '커밋 전'], '다른 파일을 바꾼 실행은 상관이 없다');
  project.run('a.js');
  assert.deepEqual(project.say(), ['', '커밋 전', '커밋 전']);
});

test('두 실행의 변경을 한 번에 커밋한 뒤 세 번째 실행이 그 파일을 바꾸면 앞의 두 실행은 말하지 않는다', t => {
  const project = shop(t);
  project.run('a.js');
  const second = project.run('a.js');
  assert.deepEqual(project.say(), ['', '커밋 전']);
  project.commit(second, 'a.js');
  assert.deepEqual(project.say(), ['', '커밋함'], '앞의 실행에는 커밋이 적히지 않는다');
  project.run('a.js');
  assert.deepEqual(project.say(), ['', '', '커밋 전']);
});

test('뒤의 실행이 바꾼 파일을 커밋했으면, 앞의 실행에서 그대로 남은 파일의 수를 말한다', t => {
  const project = shop(t);
  project.run('a.js', 'b.js', 'c.js');
  const second = project.run('a.js');
  project.commit(second, 'a.js');
  assert.deepEqual(project.say(), ['2개 커밋 전', '커밋함']);
});

test('파일 하나를 실행 전으로 돌려놓아 남은 것이 없어도 호스트가 아직 커밋을 권하면 커밋함이라고 하지 않는다', t => {
  const project = shop(t), run = project.run('a.js', 'b.js', 'c.js');
  project.commit(run, 'a.js', 'b.js');
  project.git('checkout', '--', 'c.js');
  assert.deepEqual([project.say(), project.strong(run)], [[''], []]);
});

test('커밋이 없는 실행도 남은 파일을 사용자가 고쳤으면 말하지 않고, 커밋하는 버튼은 그대로 있다', t => {
  const project = shop(t), run = project.run('a.js', 'b.js');
  assert.deepEqual(project.say(), ['커밋 전']);
  project.hand('b.js');
  assert.deepEqual([project.say(), project.strong(run)], [[''], ['view_changes']]);
  assert.ok(ids(project.context.runCardModels().get(run.id)).includes('commit'));
  project.git('commit', '-qam', '터미널');
  assert.deepEqual(project.say(), [''], '터미널에서 한 커밋이 이 실행의 것인지는 모른다');
});

test('카드는 되돌리기 기록을 묻지 않고, 기록을 읽었어도 커밋의 말이 같다', t => {
  const project = shop(t), run = project.run('a.js', 'b.js');
  project.commit(run, 'a.js');
  const read = files => { project.context.found = { files }; runInContext('keepRecord(room.history[0], found)', project.context); };
  const row = (path, extra) => ({ path, kind: 'modify', commits: [], changedSince: false, ...extra });
  assert.deepEqual(project.say(), ['1개 커밋 전']);
  read([row('a.js', { commits: [run.outcome.commits[0].sha] }), row('b.js', { changedSince: true })]);
  assert.deepEqual(project.say(), ['1개 커밋 전']);
  project.hand('a.js');
  assert.deepEqual(project.say(), ['']);
  read([row('a.js'), row('b.js')]);
  assert.deepEqual(project.say(), ['']);
  assert.deepEqual(project.calls, []);
});

test('변경 보기를 누르면 줄이 옮겨 가도 그 자리의 시작 버튼이 쉬도록 알린다', () => {
  assert.match(app, /view_changes: \(run, \{ path \}\) => \{\s*guard\.restSpot\(\$\('messages'\)\);/u);
});

// 목록을 바로 갈아 끼우면 본 표시가 사라지고, 그사이 끝난 세션의 소식도 나오지 않습니다.
test('프로젝트를 옮기거나 세션을 복원한 뒤 다시 읽은 목록도 같은 규칙을 거친다', async () => {
  const next = [{ id: 'r', workspace: '/tmp/shop' }], calls = [];
  const context = { room: next[0], rooms: [], opening: null, api: async () => next, byId: (items, id) => items.find(item => item.id === id),
    replaceRooms(list) { context.rooms = list; calls.push('list'); }, renderRooms: () => calls.push('drawn past the rule'),
    renderComposer: () => calls.push('composer'), selectRoom: () => calls.push('select'), openNextRoom: () => calls.push('next') };
  runInNewContext(part('async function reloadSessions(', '// 열려 있던 세션이 없어지면'), context);
  await context.reloadSessions();
  assert.deepEqual(calls, ['list', 'composer']);
  Object.assign(context, { room: { id: 'gone' }, opening: { id: 'r' } });
  await context.reloadSessions();
  assert.deepEqual(calls.slice(2), ['list'], '다른 세션을 여는 중이면 그 세션을 바꾸지 않는다');
});

// 기록이 모두 닫혀 세션이 하나도 없던 화면에서 '다시 열기'를 누르면, 세션이 돌아왔는데도 새로고침할 때까지 사이드바가 비어 있었습니다.
test('첫 화면에서 프로젝트를 다시 열면 세션 목록을 다시 읽어 첫 세션을 연다', async () => {
  const shop = { path: '/tmp/shop', status: 'ready' }, session = { id: 'r', workspace: '/tmp/shop' };
  let next = [], welcome = true, calls = [];
  const context = { room: null, rooms: [], opening: null, studioPage: false, canChooseFolder: true, api: async path => { calls.push(path); return next; }, byId: (items, id) => items.find(item => item.id === id),
    document: { body: { classList: { contains: name => welcome && name === 'no-session' } } }, createProjectListController: options => options,
    $: null, node: null, button: null, openModal: null, togglePanel: null, statusText: null, pathBase: null, relativeAge: null, projects: [], roomsRead: false, renderRooms: () => calls.push('list'),
    replaceRooms(list) { context.rooms = list; }, renderComposer: () => calls.push('composer'), selectRoom: () => calls.push('select'), openNextRoom: () => calls.push('next') };
  runInNewContext(part('const onWelcome =', '// 열려 있던 세션이 없어지면') + part('const projectsUi = createProjectListController({', 'const remoteUi =') + '\nglobalThis.projectsUi = projectsUi;', context);
  const read = async projects => { calls = []; await context.projectsUi.onProjects(projects); return calls; };
  assert.deepEqual(await read([shop]), ['/api/rooms', 'composer'], '돌아온 세션이 없으면 첫 화면에 남는다');
  next = [session];
  assert.deepEqual(await read([shop]), ['/api/rooms', 'next']);
  context.room = session;
  welcome = false;
  assert.deepEqual(await read([shop]), [], '열어 둔 세션이 그대로면 다시 읽지 않는다');
  Object.assign(context, { room: null, rooms: [] });
  assert.deepEqual(await read([shop]), [], '처음 목록을 읽는 동안에는 그 일이 고른 세션을 바꾸지 않는다');
  // 사이드바는 세션이 없는 프로젝트도 보이므로, 세션을 읽은 뒤에는 목록이 바뀔 때마다 다시 그립니다.
  context.roomsRead = true;
  assert.deepEqual(await read([shop]), ['list']);
  assert.equal(context.projects[0], shop);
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

test('작업 대화 안에서는 그 대화를 여는 버튼과 작업 제목을 되풀이하지 않는다', t => {
  installDom(t);
  const context = {
    ...format, ...icons, node, button, messageActionSeq: 0, people: { codex: { name: '코덱', product: 'Codex' } }, agentIds: [], clock: { format: () => '11:57' },
    avatar: () => node('span'), svgIcon: () => node('i'), openTaskSplit() {}, selectTarget() {}, taskById: () => ({ id: 't1', title: '원인 조사' }),
  };
  runInNewContext(part('function messageNode(', 'function dayKey(') + "function dayKey() { return '2026-12-23'; }", context);
  const reply = { id: 'm', author: 'codex', taskId: 't1', pending: true, at: '2026-12-23T01:00:00Z' };
  const shared = context.messageNode(reply, true);
  assert.match(shared.textContent, /원인 조사/u, '공용 대화에서는 어느 작업의 답인지 보인다');
  // 답 아래에 버튼 둘이 늘 서 있으면 결과 카드의 다음 버튼과 다툽니다. 두 동작은 어느 폭에서나 ⋯ 하나 안의 맨 앞에 있습니다.
  assert.ok(shared.classList.contains('is-task'));
  assert.deepEqual(shared.querySelectorAll('.message-actions button').slice(0, 3).map(item => item.textContent), ['작업 대화 열기', '이어서 지시', '복사']);
  assert.equal(shared.querySelectorAll('.message-content > button').length, 0);
  assert.ok(!context.messageNode({ ...reply, taskId: undefined }, true).classList.contains('is-task'));
  for (const actions of [false, true]) assert.doesNotMatch(context.messageNode(reply, actions, 't1').textContent, /원인 조사|작업 대화 열기|이어서 지시/u);
});

// VIS-20: 끝난 작업마다 걸린 시간이 '0초'로 보였습니다.
test('작업에 걸린 시간은 작업의 시각으로 세고, 이 실행의 것이 아니거나 모르면 적지 않는다', t => {
  const room = liveRoom();
  Object.assign(room.tasks[0], { startedAt: '2026-12-23T01:00:00Z', endedAt: '2026-12-23T01:02:13Z' });
  const same = '2026-12-23T01:02:13Z';
  room.tasks[0].messages[0].at = same;
  const context = feedOf(t, room);
  const badge = extra => context.taskResultBadge({ id: 'x', author: 'codex', runId: 'a', taskId: 't1', at: same, ...extra });
  assert.deepEqual({ ...badge() }, { order: '작업 1/3', badge: '작업 끝남 · 2분 13초', state: 'step_done' });
  room.tasks[0].runId = 'later';
  assert.equal(badge().badge, '작업 끝남', '다시 실행한 작업의 시각을 지난 실행에 쓰지 않는다');
  // 작업 시각을 남기지 않는 호스트는 요청과 결과의 시각이 다르면 그 차이로 센다.
  Object.assign(room.tasks[0], { runId: 'a', startedAt: undefined, endedAt: undefined });
  assert.equal(badge({ at: '2026-12-23T01:02:28Z' }).badge, '작업 끝남 · 15초');
});

// 입력창 위 표시줄과, 에이전트가 지금 하는 일을 묻는 함수를 함께 실행합니다.
function stripOf(t, room) {
  installDom(t);
  const nodes = new Map();
  const $ = id => nodes.get(id) || nodes.set(id, node('div')).get(id);
  const opened = [];
  const context = {
    $, opened, ...rules, ...format, ...icons, ...states, ...cards, ...diff, node, button, people: { claude: { name: '클로' }, codex: { name: '코덱' } }, agentIds: ['anti', 'claude', 'codex'],
    room, sending: false, acceptedRun: null, awaitingRun: () => false, showRunTasks: () => opened.push('tasks'),
    taskById: id => context.room.tasks.find(task => task.id === id),
    running: () => ['running', 'stopping'].includes(context.room.run?.status), setInterval: () => {},
    document: { ...globalThis.document, querySelectorAll: () => [$('run-live-elapsed'), ...$('run-live-agents').querySelectorAll('[data-age]')] },
  };
  runInNewContext(part('function statusText(', 'function renderStatusParts(') + part('// 상태 그림과 말을 한자리에', 'const route =')
    + part('function activityFor(', 'function setActivityAge(') + part('function renderProgressTimes(', '// 이번 실행에서 작업을')
    + part('// 지금 실행이 하는 일을', '// 작업 대화 아래의 이어가기 줄입니다'), context);
  return context;
}

test('표시줄은 상태 그림, 차례, 하는 일, 만지는 파일과 단계 막대를 한 번만 그린다', t => {
  const context = stripOf(t, liveRoom());
  const { $, opened } = context;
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

// 응답이 없으면 멈추게 정해 둔 세션에서는 호스트가 언제 멈출지(endsAt) 알려 줍니다. 모르고 있으면 일하던 에이전트가 갑자기 멈춘 것처럼 보입니다.
test('응답이 없는 에이전트를 곧 멈출 세션에서는 그 시각을 미리 알린다', t => {
  const context = stripOf(t, liveRoom());
  const line = () => context.$('run-live-agents').children[0].textContent;
  const silent = extra => { Object.assign(context.room.run.progress.claude, { endsAt: undefined, ...extra }); context.renderRunStrip(); return line(); };
  assert.equal(silent({ health: 'delayed' }), '클로1분 5초째 응답이 없습니다.');
  assert.equal(silent({ health: 'stalled', endsAt: null }), '클로1분 5초째 응답이 없습니다. 중단해도 끝난 작업은 남습니다.');
  const endsAt = new Date(new Date().setHours(23, 45, 0, 0)).toISOString();
  assert.equal(silent({ health: 'delayed', endsAt }), '클로1분 5초째 응답이 없습니다. 23:45까지 없으면 이 작업을 멈춥니다.');
  assert.equal(silent({ health: 'stalled', endsAt }), '클로1분 5초째 응답이 없습니다. 23:45까지 없으면 이 작업을 멈춥니다.');
  const row = context.$('run-live-agents').children[0];
  silent({ health: 'stalled', endsAt: new Date(Date.parse(endsAt) + 400).toISOString() });
  assert.equal(context.$('run-live-agents').children[0], row, '알릴 때마다 조금씩 다른 시각에 줄을 새로 그리지 않는다');
  assert.equal(silent({ health: undefined, endsAt }), '클로파일 수정src/cart.js1분 5초 전', '다시 응답하면 사라진다');
});

test('답이 늘어나는 동안 표시줄은 답을 쓰는 중이라고 하고, 줄을 다시 만들지 않는다', t => {
  const context = stripOf(t, liveRoom());
  const { $ } = context;
  const reply = context.room.tasks[1].messages[0];
  const line = () => $('run-live-agents').children[0];
  context.renderRunStrip();
  reply.text += ' 순서를';
  context.renderRunStrip();
  assert.equal(line().textContent, '클로답을 쓰는 중', '방금 쓴 글에는 시각을 붙이지 않는다');
  const written = line();
  reply.text += ' 바꿨습니다.';
  context.renderRunStrip();
  assert.equal(line(), written, '글이 늘 때마다 새로 그리지 않는다');
  assert.equal(context.activityFor('claude', 't2').label, '답을 쓰는 중', '작업 대화와 에이전트 목록도 같은 말을 한다');
  // 글이 멈춘 뒤에는 언제 멈췄는지 보인다.
  written.querySelector('.run-doing-age').dataset.timestamp = new Date(Date.now() - 8000).toISOString();
  context.renderProgressTimes();
  assert.equal(line().textContent, '클로답을 쓰는 중8초 전');
  // 도구가 실패해도 에이전트는 줄에서 사라지지 않는다.
  const now = new Date(Date.now() - 20000).toISOString();
  reply.trace = [{ kind: 'executing', label: '명령 실행', at: now }, { kind: 'failed', label: '도구 실행 실패', at: now }];
  Object.assign(context.room.run.progress.claude, { kind: 'failed', label: '도구 실행 실패', detail: '', updatedAt: now });
  context.renderRunStrip();
  assert.equal(line().textContent, '클로명령 실행20초 전');
  assert.equal(context.activityFor('claude', 't2').label, '명령 실행');
});

// ── 알림 ──
// 실제 방 연결(connectRoom)에 가짜 스트림을 물려, 이벤트 하나가 화면 알림·소리·제목에 무엇을 남기는지 봅니다.
function attentionApp(t, { room, rooms = [], ...extra } = {}) {
  installDom(t);
  const nodes = new Map();
  const $ = id => nodes.get(id) || nodes.set(id, node('div')).get(id);
  $('app-toast').hidden = true;
  const box = (top, bottom) => ({ top, bottom, height: bottom - top });
  const place = { latest: box(500, 600) };
  $('scroll').getBoundingClientRect = () => box(0, 700);
  const result = node('section', 'run-card');
  result.getBoundingClientRect = () => place.latest;
  $('messages').append(result);
  const log = { sounds: [], notices: [], opened: [], calls: [], badges: [], link: [] };
  const streams = [];
  class Stream {
    constructor(url) { this.url = url; this.on = {}; this.readyState = 1; streams.push(this); }
    addEventListener(type, handler) { this.on[type] = handler; }
    close() { this.readyState = 2; }
    send(type, data) { this.on[type]({ data: JSON.stringify(data) }); }
  }
  Stream.OPEN = 1; Stream.CLOSED = 2;
  class Alert {
    constructor(title, options) { Object.assign(this, { title, ...options }); log.notices.push(this); }
    close() {}
  }
  Alert.permission = 'granted';
  const saved = new Map();
  const context = {
    $, ...rules, ...format, ...icons, ...states, ...attention, node, button, room, rooms, nodes, log, place, saved,
    document: { hidden: false, title: '', hasFocus: () => true, activeElement: null }, window: { quorumNativeClassic: true, addEventListener: (type, handler) => { context['on' + type] = handler; }, focus() {} },
    navigator: { setAppBadge: async n => { log.badges.push(n); }, clearAppBadge: async () => { log.badges.push(0); } },
    localStorage: { getItem: key => saved.get(key) ?? null, setItem: (key, value) => saved.set(key, value) },
    byId: (list, id) => list.find(item => item.id === id), route: (id = context.room.id) => '/api/rooms/' + id, authUrl: url => url,
    running: () => ['running', 'stopping'].includes(context.room?.run?.status), staticPreview: false, studioPage: false,
    api: async (path, body) => { log.calls.push(body === undefined ? [path] : [path, body]); return extra.reply?.(path) ?? {}; },
    EventSource: Stream, Notification: Alert, setTimeout: () => 0, clearTimeout() {}, setInterval: () => 1, clearInterval() {}, afterLiveRender: run => run(),
    statusText: (element, text) => { element.textContent = text; }, renderRooms() {}, scheduleLiveRender() {}, promptRoomRender: () => true,
    soundUi: { playAttention: () => log.sounds.push('attention'), playCompletion: () => log.sounds.push('completion') },
    sidebarUi: { updateRoomSummary(item) { context.rooms = context.rooms.map(old => (old.id === item.id ? item : old)); } },
    notifyEnabled: false, nativeNotificationsOn: false, composerError: '', stream: undefined, acceptedRun: undefined, lastStreamBeat: 0,
    opening: null, hostLink: { open() {}, beat: () => log.link.push('답'), lost: () => log.link.push('끊김') }, reopenLost() {},
    sessionMail: { sync() {} }, previewUi: null, codeUi: {}, storageUi: {}, fetchReputation() {}, fetchGitInfo() {}, handleServerVersion() {}, applyRoomDelta() {}, renderComposer() {},
    foundMessage: undefined, selectRoom: async (id, options) => { log.opened.push([id, options]); context.room = { id, messages: [] }; return true; }, runCards: { online() {} }, drawers: { current: () => '' },
    ...extra.context,
  };
  runInNewContext(part('function currentStateKey()', 'const awaitingRun =') + part('function updateRoomSummary(', '// 이름을 바꾼 프로젝트의 이름입니다')
    + part('// 연결이 끊긴 동안 바뀐 세션은', 'async function fetchReputation()') + '\nObject.assign(globalThis, { connectRoom, renderAttention, offerNotifications, replaceRooms });', context);
  context.connectRoom(room.id);
  const toast = () => ($('app-toast').hidden ? null : { title: $('app-toast-title').textContent, body: $('app-toast-text').textContent, action: $('app-toast-view').hidden ? '' : $('app-toast-view').textContent });
  return { context, log, place, saved, stream: streams[0], streams, toast, press: id => $(id).dispatch('click'), said: () => $('announcer').textContent };
}
const sessionRow = (id, extra) => ({ id, name: id === 'other' ? '환불 화면' : '결제 화면', status: 'running', ...extra });
const openSession = extra => ({ id: 'r', name: '결제 화면', messages: [], ...extra, run: { id: 'a', status: 'running', ...extra?.run } });

// code-20: 같은 프로젝트의 다른 세션이 일하면 열어 둔 세션이 초당 여러 번 다시 그려져, 펼친 diff와 메뉴의 초점이 사라졌습니다.
test('내용이 같은 갱신은 그리지 않고, 그사이 화면이 바뀌었으면 다시 맞춘다', t => {
  const room = openSession({ run: { status: 'done' } });
  const app = attentionApp(t, { room, rooms: [sessionRow('r', { status: 'done' })] });
  let drawn = 0;
  app.context.scheduleLiveRender = () => { drawn++; };
  for (let i = 0; i < 44; i++) app.stream.send('room', room);
  assert.equal(drawn, 1);
  const shown = app.context.room;
  app.stream.send('room', room);
  assert.equal(app.context.room, shown);
  app.context.room = { ...shown, name: '답으로 받은 이름' };
  app.stream.send('room', room);
  assert.deepEqual([drawn, app.context.room.name], [2, '결제 화면']);

  let composer = 0;
  app.context.renderComposer = () => { composer++; };
  app.stream.onerror();
  assert.deepEqual([app.log.link.at(-1), app.context.composerError, composer], ['끊김', '', 0], '끊긴 것은 입력창의 오류가 아니라 머리 줄 아래의 띠가 말한다');
  app.stream.send('room', room);
  assert.deepEqual([app.log.link.at(-1), composer, drawn], ['답', 0, 2]);
});

// 소식을 주는 연결이 오류로 답하면 쉬지 않고 다시 이어, 4.5초에 300번씩 물었습니다.
test('소식을 주는 연결이 오류로 답하면 1초, 2초, 4초, 8초를 쉬고 다시 잇고, 그동안 대화와 목록을 5초마다 읽는다', async t => {
  t.mock.timers.enable({ apis: ['setTimeout', 'setInterval'] });
  const reads = [];
  let allowed = async () => true, offline = false;
  const app = attentionApp(t, { room: openSession(), context: {
    setTimeout, clearTimeout, setInterval, clearInterval, refreshNativeSession: () => allowed(), recoverLiveConnection: options => reads.push(options.rejoin),
    hostLink: { open() {}, beat() {}, lost() {}, rest() {}, offline: () => offline },
  } });
  const { streams, context } = app;
  const fail = () => { streams.at(-1).readyState = 2; streams.at(-1).onerror(); };
  const wait = async ms => { t.mock.timers.tick(ms); for (let i = 0; i < 5; i++) await new Promise(setImmediate); };
  for (const pause of [1000, 2000, 4000, 8000, 8000]) {
    const count = streams.length;
    fail();
    await wait(pause - 1);
    assert.equal(streams.length, count, pause + 'ms');
    await wait(1);
    assert.equal(streams.length, count + 1, pause + 'ms');
  }
  assert.deepEqual(reads, Array(4).fill(false), '23초 동안 네 번');
  assert.equal(context.composerError, '');
  streams.at(-1).onopen();
  await wait(20_000);
  assert.equal(reads.length, 4, '이어지면 그만 읽는다');
  const count = streams.length;
  fail();
  await wait(1000);
  assert.equal(streams.length, count + 1, '이어진 뒤에는 1초부터 다시 센다');
  offline = true;
  await wait(10_000);
  assert.equal(reads.length, 4, '호스트에도 닿지 않으면 띠가 말하고 읽지 않는다');
  offline = false;
  allowed = async () => false;
  fail();
  await wait(2000);
  assert.deepEqual([streams.length, context.composerError], [count + 1, '브라우저 연결이 해제됐습니다. 새로고침한 뒤 다시 연결하세요.']);
  await wait(20_000);
  assert.equal(reads.length, 4);
});

test('다른 세션을 여는 동안 앞 세션이 지워져도 여는 세션을 바꾸지 않고, 여는 세션이 지워지면 그 세션을 그만둔다', t => {
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r'), sessionRow('other')] });
  const next = [];
  app.context.openNextRoom = () => next.push(app.context.rooms.map(row => row.id));
  app.context.openingGone = id => next.push('돌아감 ' + id);
  app.context.opening = { id: 'other' };
  app.stream.send('room-deleted', { id: 'r' });
  assert.deepEqual(next, []);
  app.stream.send('room-deleted', { id: 'other' });
  assert.deepEqual(next, ['돌아감 other']);
  assert.equal(app.context.document.title, 'Quorum · Multi-Agent Studio', '없는 이름을 두 번 적지 않는다');
  app.context.opening = null;
  app.stream.send('room-deleted', { id: 'r' });
  assert.deepEqual(next.slice(1), [[]], '보던 세션이 지워지면 다음 세션으로 간다');
});

// FLOW-10: 열지 않은 세션의 질문·실패·승인 요청은 사이드바를 볼 때까지 알 수 없었습니다.
test('열지 않은 세션도 끝나거나 사용자를 기다리면 이름과 함께 알리고, 열기를 누르면 그 세션을 연다', async t => {
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r'), sessionRow('other')] });
  app.stream.send('room-summary', sessionRow('other', { status: 'error', state: 'failed', attention: 'failed' }));
  assert.deepEqual(app.toast(), { title: '환불 화면', body: '요청을 마치지 못했습니다.', action: '열기' });
  assert.deepEqual(app.log.sounds, ['attention']);
  assert.match(app.context.document.title, /^\(1\) /u);
  assert.deepEqual(app.log.badges, [1]);
  app.stream.send('room-summary', sessionRow('other', { status: 'error', state: 'failed', attention: 'failed' }));
  assert.equal(app.log.sounds.length, 1, '같은 소식은 한 번만');
  await app.press('app-toast-view');
  assert.deepEqual(app.log.opened.map(([id]) => id), ['other']);
  assert.equal(app.toast(), null);
});

// 좁은 창에서 목록이나 작업 패널을 보는 동안 온 알림이, 보이지 않는 채로 시간이 다 되어 사라졌습니다.
test('짧은 알림은 7.5초 뒤에 닫히고, 목록이나 패널에 가려진 동안은 세지 않아 닫으면 보인다', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let open = '';
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r'), sessionRow('other')], context: { setTimeout, clearTimeout, drawers: { current: () => open } } });
  const finish = () => app.stream.send('room-summary', sessionRow('other', { status: 'done', state: 'done' }));
  const wait = ms => { for (; ms > 0; ms -= 500) t.mock.timers.tick(500); };
  finish();
  wait(7000);
  assert.ok(app.toast());
  wait(500);
  assert.equal(app.toast(), null);
  app.stream.send('room-summary', sessionRow('other'));
  finish();
  wait(3000);
  for (const name of ['inspector', 'rooms']) { open = name; wait(60_000); assert.ok(app.toast(), name); }
  open = '';
  wait(4000);
  assert.ok(app.toast(), '남은 시간만큼 보인다');
  wait(500);
  assert.equal(app.toast(), null);
});

// 끝났다는 알림을 보고 사이드바에서 그 세션을 열었는데도 7.5초 동안 '열기'가 남아 있었습니다.
test('끝난 세션의 알림은 그 세션을 열면 사라지고, 다른 세션을 열거나 그 세션의 소식이면 남는다', async t => {
  const rooms = [sessionRow('r'), sessionRow('other'), sessionRow('third')];
  const app = attentionApp(t, { room: openSession(), rooms });
  const open = id => { app.context.room = { id, name: id, messages: [], run: { id: id + '-run', status: 'done' } }; app.context.renderAttention(); };
  app.stream.send('room-summary', sessionRow('other', { status: 'done', state: 'done' }));
  assert.equal(app.toast().title, '환불 화면');
  open('third');
  assert.equal(app.toast()?.title, '환불 화면');
  open('other');
  assert.equal(app.toast(), null);
  // 지금 세션의 결과가 화면 밖에 있을 때의 알림은 열린 세션의 소식이므로 닫지 않는다.
  const away = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')] });
  away.place.latest = { top: 900, bottom: 1100, height: 200 };
  away.stream.send('room', openSession({ run: { status: 'done', outcome: { state: 'done' } } }));
  away.context.renderAttention();
  assert.equal(away.toast().action, '결과 보기');
  // 그사이 다른 세션으로 옮겼으면 '결과 보기'는 지금 세션이 아니라 알림을 낸 세션을 연다.
  away.context.room = { id: 'third', name: '다른 세션', messages: [] };
  await away.press('app-toast-view');
  assert.deepEqual(away.log.opened.map(([id]) => id), ['r']);
});

test('기다리는 세션의 알림은 덜 급한 소식에 덮이지 않고, 해결되면 스스로 사라진다', t => {
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r'), sessionRow('other'), sessionRow('third')] });
  app.stream.send('room-summary', sessionRow('other', { attention: 'approval' }));
  app.stream.send('room-summary', sessionRow('third', { status: 'done', state: 'done' }));
  assert.equal(app.toast().title, '환불 화면');
  assert.deepEqual(app.log.sounds, ['attention', 'completion']);
  app.stream.send('room-summary', sessionRow('other', { attention: null }));
  assert.equal(app.toast(), null, '승인했거나 다른 창에서 처리한 요청');
  assert.doesNotMatch(app.context.document.title, /\(/u);
  assert.deepEqual(app.log.badges, [1, 0]);
});

// code-14, code-19: 끝날 때 소리가 두 번 나거나, 실패는 아무 소리 없이 끝났습니다.
test('실행 하나가 끝나면 소리는 한 번이고, 실패와 질문은 완료와 다른 소리를 낸다', t => {
  for (const [ending, sounds] of [
    [{ status: 'done', outcome: { state: 'done' } }, ['completion']], [{ status: 'done', outcome: { state: 'unverified' } }, ['attention']], [{ status: 'error' }, ['attention']],
    [{ status: 'blocked' }, ['attention']], [{ status: 'done', awaitingReply: true }, ['attention']], [{ status: 'stopped' }, []],
  ]) {
    const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')] });
    app.context.notifyEnabled = true;
    app.stream.send('room', openSession({ run: ending }));
    assert.deepEqual(app.log.sounds, sounds, JSON.stringify(ending));
  }
  const native = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')] });
  native.context.nativeNotificationsOn = true;
  native.stream.send('room', openSession({ run: { status: 'error' } }));
  assert.deepEqual(native.log.sounds, [], 'Mac이 보내는 알림이 이미 소리를 낸다');
});

test('열린 세션은 결과가 보이면 읽어 주기만 하고, 위로 올려 읽는 중이면 결과로 가는 알림을 띄운다', async t => {
  const ended = openSession({ messages: [{ id: 'm', author: 'codex', text: '고쳤습니다.' }], run: { status: 'done', outcome: { state: 'unverified', cause: 'permission_tests' } } });
  const near = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')] });
  near.stream.send('room', ended);
  assert.equal(near.toast(), null);
  assert.equal(near.said(), '코덱이 답했습니다. 테스트 실행이 허용되지 않아 확인하지 못했습니다.');
  const away = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')] });
  away.place.latest = { top: 900, bottom: 1100, height: 200 };
  away.stream.send('room', ended);
  assert.deepEqual(away.toast(), { title: '결제 화면', body: '테스트 실행이 허용되지 않아 확인하지 못했습니다.', action: '결과 보기' });
  assert.equal(away.said(), '코덱이 답했습니다.', '화면 알림이 스스로 읽히는 말은 되풀이하지 않는다');
  await away.press('app-toast-view');
  assert.equal(document.activeElement, away.context.$('messages').lastElementChild, '초점이 결과로 간다');
});

test('가려진 창에는 소리 없는 데스크톱 알림을 세션마다 하나씩 보내고, 누르면 그 세션을 연다', t => {
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r'), sessionRow('other')] });
  Object.assign(app.context, { notifyEnabled: true });
  app.context.document.hidden = true;
  app.stream.send('room-summary', sessionRow('other', { status: 'done', state: 'reply', attention: 'reply' }));
  assert.equal(app.log.notices.length, 1);
  assert.deepEqual([app.log.notices[0].title, app.log.notices[0].silent, app.log.notices[0].tag], ['환불 화면', true, 'quorum-other']);
  app.log.notices[0].onclick();
  assert.equal(app.log.opened[0][0], 'other');
  app.context.nativeNotificationsOn = true;
  app.stream.send('room-summary', sessionRow('other', { status: 'running' }));
  app.stream.send('room-summary', sessionRow('other', { status: 'error', state: 'failed' }));
  assert.equal(app.log.notices.length, 1, 'Mac이 직접 보내면 겹쳐 보내지 않는다');
});

test('연결이 끊긴 동안 여러 세션이 끝났으면 가장 급한 것 하나만 알린다', t => {
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r'), sessionRow('other'), sessionRow('third')] });
  app.context.replaceRooms([sessionRow('r'), sessionRow('third', { status: 'done', state: 'done' }), sessionRow('other', { status: 'done', state: 'reply', attention: 'reply' })]);
  assert.equal(app.toast().title, '환불 화면');
  assert.deepEqual(app.log.sounds, ['attention']);
});

// 정리했다고(ack-failure) 알리면 미뤄 둔 예약 실행이 시작되고, 한도가 풀린 뒤 이어가기가 취소됩니다. 보는 것만으로 그렇게 되면 안 됩니다.
const failedRow = extra => sessionRow('r', { status: 'error', state: 'failed', attention: 'failed', updatedAt: '2026-12-23T01:00:00Z', ...extra });
test('보고 있는 세션의 결과는 본 것으로만 한 번 적고, 창을 보고 있지 않으면 적지 않는다', async t => {
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')] });
  app.context.document.hasFocus = () => false;
  app.stream.send('room', openSession({ run: { status: 'error' } }));
  app.stream.send('room-summary', failedRow({ seen: false }));
  assert.deepEqual(app.log.calls, []);
  assert.match(app.context.document.title, /^\(1\) /u);
  app.context.document.hasFocus = () => true;
  app.context.opening = { id: 'other' };
  app.context.onfocus();
  assert.deepEqual(app.log.calls, [], '다른 세션을 여는 동안에는 이 세션을 보고 있지 않다');
  app.context.opening = null;
  app.context.onfocus();
  assert.deepEqual(plain(app.log.calls), [['/api/rooms/r/seen', { runId: 'a' }]]);
  assert.doesNotMatch(app.context.document.title, /^\(/u, '수에서만 빠진다');
  assert.equal(app.context.rooms[0].state, 'failed', '상태는 그대로 남는다');
  await new Promise(setImmediate);
  app.stream.send('room-summary', failedRow({ seen: false }));
  app.context.onfocus();
  assert.equal(app.log.calls.length, 1, '호스트의 소식이 늦어도 되풀이하지 않는다');
  assert.doesNotMatch(app.context.document.title, /^\(/u);
});

test('앱을 켜며 저절로 열린 세션은 무엇이든 누른 뒤에 본 것으로 적는다', t => {
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')], context: { navigator: { userActivation: { hasBeenActive: false } } } });
  app.context.window.removeEventListener = () => {};
  app.stream.send('room', openSession({ run: { status: 'done' } }));
  app.stream.send('room-summary', sessionRow('r', { status: 'done', state: 'done', seen: false }));
  app.context.onfocus();
  app.context.onpointerdown();
  assert.deepEqual(app.log.calls, []);
  app.context.navigator.userActivation.hasBeenActive = true;
  app.context.onpointerup();
  assert.deepEqual(plain(app.log.calls), [['/api/rooms/r/seen', { runId: 'a' }]], '끝난 답도 읽었다고 적는다');
  assert.equal(app.context.rooms[0].seen, true);
});

test('본 결과를 적어 두지 않는 호스트에서는 이 화면에서만 빼고, 새로 끝난 실행은 다시 센다', t => {
  const app = attentionApp(t, { room: openSession(), rooms: [sessionRow('r')] });
  app.stream.send('room', openSession({ run: { status: 'error' } }));
  app.stream.send('room-summary', failedRow());
  app.stream.send('room-summary', failedRow());
  app.context.replaceRooms([failedRow(), sessionRow('other', { status: 'error', state: 'failed', attention: 'failed' })]);
  assert.match(app.context.document.title, /^\(1\) /u, '열지 않은 세션만 남는다');
  app.context.document.hasFocus = () => false;
  app.stream.send('room-summary', failedRow({ updatedAt: '2026-12-23T02:00:00Z' }));
  assert.match(app.context.document.title, /^\(2\) /u);
  assert.deepEqual(app.log.calls, [], '정리했다고 대신 알리지 않는다');
});

test('질문·계획·승인은 보는 것으로 끝나지 않고, 정리했다고 알리는 곳은 결과 카드의 버튼뿐이다', t => {
  for (const row of [{ status: 'done', state: 'reply', attention: 'reply' }, { status: 'done', state: 'plan', pendingPlan: true }]) {
    const app = attentionApp(t, { room: openSession({ run: { status: 'done' } }), rooms: [sessionRow('r')] });
    app.stream.send('room-summary', sessionRow('r', { ...row, seen: false }));
    assert.match(app.context.document.title, /^\(1\) /u, row.state);
    // 읽지 않았다는 표시만 사라지도록, 답을 기다리는 실행도 이제 본 것으로 적습니다. 수에는 답할 때까지 남습니다.
    assert.deepEqual(plain(app.log.calls), [['/api/rooms/r/seen', { runId: 'a' }]]);
  }
  assert.equal(app.match(/ack-failure/gu).length, 1);
  assert.match(part('async function acknowledgeRun(', '\n}'), /ack-failure/u);
  assert.equal(app.match(/acknowledgeRun\(/gu).length, 3, '빼는 것과 다시 넣는 것뿐이다');
});

// 끝나지 않은 실행이 있으면 호스트는 예약 실행을 미루고, 한도로 멈춘 실행은 한도가 풀리면 스스로 이어갑니다.
test('정리하면 달라지는 것을 버튼이 말하고, 정리한 뒤에는 버튼과 약속을 거둔다', async t => {
  const jobs = [{ id: 'j', name: '아침 점검', enabled: true }];
  const model = (context, id = 'a') => context.runCardModels().get(id);
  const settle = view => view.actions.filter(action => action.id === 'settle').map(action => [action.label, action.primary]);
  const held = roomOf({ automations: jobs, nativeResumeAvailable: true, autoResumeOnLimit: true });
  const { context, calls } = appWith(t, held, { reply: () => ({ room: { ...held, acknowledgedFailureRunId: 'a' } }) });
  context.updateRoomSummary = () => {};
  assert.deepEqual(settle(model(context)), [['예약 실행 계속하기', false]]);
  assert.ok(model(context).notes.some(text => /예약 실행을 미루고 있습니다/u.test(text)));
  await context.runCardAct({ id: 'settle' }, 'a', {});
  assert.deepEqual(plain(calls[0]), ['/api/rooms/r/ack-failure', { runId: 'a' }]);
  assert.match(calls.find(([path]) => path === 'toast')[1].title, /예약 실행/u);
  assert.deepEqual([settle(model(context)), model(context).notes.length], [[], 0]);

  const outcome = { version: 1, state: 'failed', cause: 'quota', code: 'QUOTA_LIMIT', resetAt: new Date(Date.now() + 3 * 3600_000).toISOString(), open: [], notes: [], commits: [], resumes: true, actions: [{ id: 'resume', primary: true }] };
  context.room = { ...held, automations: [], run: { id: 'a', status: 'error', outcome } };
  assert.deepEqual(settle(model(context)), [['자동으로 이어가지 않기', false]]);
  const promise = view => [/에 자동으로 이어집니다$/u.test(view.title), view.next];
  assert.deepEqual(promise(model(context)), [true, '']);
  context.room = { ...context.room, acknowledgedFailureRunId: 'a' };
  assert.deepEqual(settle(model(context)), []);
  assert.doesNotMatch(model(context).title + model(context).next, /자동으로/u, '취소한 이어가기를 약속하지 않는다');

  // 설정을 켜 두어도 호스트가 이어가지 않는 요청이 많습니다. 정말 이어갈 때만(resumes) 약속하고, 아니면 언제 풀리는지만 적습니다.
  for (const resumes of [undefined, false]) {
    context.room = { ...held, automations: [], run: { id: 'a', status: 'error', outcome: { ...outcome, resumes } } };
    assert.deepEqual(settle(model(context)), [['확인 필요에서 빼기', false]], String(resumes));
    assert.match(model(context).title, /한도가 .*에 풀립니다$/u);
    assert.doesNotMatch(model(context).next, /자동으로/u);
  }

  // 확인하지 못한 결과는 완료로 오지만, 오류 코드가 있으면 호스트는 끝나지 않은 실행으로 보고 예약 실행을 미룹니다.
  const unsure = { ...outcome, state: 'unverified', cause: 'permission_tests', code: 'REVIEW_BLOCKED', resetAt: null, resumes: undefined };
  context.room = { ...held, run: { id: 'a', status: 'done', outcome: unsure } };
  assert.deepEqual(settle(model(context)), [['예약 실행 계속하기', false]]);
  assert.ok(model(context).notes.some(text => /예약 실행을 미루고 있습니다/u.test(text)));
  // 검토가 사용 한도에 걸려도 결과는 완료로 옵니다.
  context.room = { ...held, automations: [], run: { id: 'a', status: 'done', outcome: { ...outcome, state: 'unverified' } } };
  assert.deepEqual(settle(model(context)), [['자동으로 이어가지 않기', false]]);
  assert.deepEqual(promise(model(context)), [true, '']);

  // 달라지는 예약이나 이어가기가 없어도, 끝내지 않을 결과는 '확인 필요'에서 뺄 수 있습니다. 예전에는 보기만 해도 빠져 버튼이 없었습니다.
  const drop = [['확인 필요에서 빼기', false]];
  const accept = [{ id: 'accept' }];
  for (const [why, shown, extra] of [
    ['끝난 실행', [], { run: { id: 'a', status: 'done', outcome: { ...unsure, state: 'accepted', code: null } } }],
    ['커밋했다는 보고만 확인하지 못한 실행은 ‘이대로 완료’로 끝낸다', [], { run: { id: 'a', status: 'done', outcome: { ...unsure, cause: 'unknown', code: null, actions: accept } } }],
    ['반영을 기다리는 실행은 반영하거나 버려야 끝난다', [], { automations: [], run: { id: 'a', status: 'blocked', outcome: { ...unsure, state: 'merge_pending', cause: 'merge_conflict' } } }],
    ['예약이 꺼져 있음', drop, { automations: [{ id: 'j', enabled: false }] }], ['예약이 없음', drop, { automations: [] }],
    ['따로 둔 작업 사본', drop, { run: ended({ worktree: { id: 'w' } }) }],
  ]) {
    context.room = { ...held, ...extra };
    assert.deepEqual(settle(model(context)), shown, why);
  }
  context.room = held;
  context.window = {};
  assert.deepEqual(settle(model(context)), [], '예약을 미루지 않는 호스트');
});

test('질문 뒤에 남은 실패도 그 카드에서 뺄 수 있고, 뺀 뒤에도 이어갈 수 있다', async t => {
  const outcome = { version: 1, state: 'failed', cause: 'timeout', open: [], notes: [], commits: [], actions: [{ id: 'resume', primary: true }] };
  const work = { id: 'a', lineageId: 'a', status: 'error', outcome };
  const answer = { id: 'b', lineageId: 'b', status: 'done', outcome: { ...outcome, state: 'answered', cause: null, actions: [] } };
  const open = roomOf({ history: [work], run: answer, openRun: work, automations: [{ id: 'j', enabled: true }] });
  let now = open;
  const { context, calls } = appWith(t, open, { reply: () => ({ room: { ...now, acknowledgedOpenRunId: 'a' } }) });
  context.updateRoomSummary = () => {};
  assert.deepEqual(ids(context.runCardModels().get('a')), ['resume*', 'settle']);
  await context.runCardAct({ id: 'settle' }, 'a', {});
  assert.equal(context.rested, 1, '버튼이 바뀐 자리를 이어 누른 손이 실행을 시작하지 않게 대화가 쉰다');
  assert.deepEqual(plain(calls[0]), ['/api/rooms/r/ack-failure', { runId: 'a' }]);
  assert.deepEqual(plain(calls[1]), ['toast', { title: '확인 필요에서 뺐습니다', body: '계속하려면 결과에서 ‘이어서 진행’ 버튼을 누르세요.', action: null }], '다시 넣지 못하는 호스트에는 버튼을 두지 않는다');
  assert.deepEqual(ids(context.runCardModels().get('a')), ['resume']);
  assert.deepEqual([context.runCardModels().get('a').boxed, context.runCardModels().get('a').dropped], [true, true]);
  // 이어갈 버튼이 없는 결과를 뺄 때는 없는 버튼을 누르라고 하지 않습니다.
  const plainWork = { ...work, outcome: { ...outcome, actions: [] } };
  context.room = now = { ...open, history: [plainWork], openRun: plainWork };
  calls.length = 0;
  await context.runCardAct({ id: 'settle' }, 'a', {});
  assert.equal(calls.find(([path]) => path === 'toast')[1].body, '계속하려면 요청을 다시 보내세요.');
});

// 잘못 눌러 빠진 세션을 다시 넣을 길이 없었습니다.
test('뺀 결과는 알림에서 바로 다시 넣고, 실패하면 까닭을 알린다', async t => {
  const outcome = { version: 1, state: 'failed', cause: 'timeout', open: [], notes: [], commits: [], actions: [{ id: 'resume', primary: true }] };
  const open = roomOf({ run: { id: 'a', status: 'error', outcome } });
  let refusal;
  const { context, calls } = appWith(t, open, { reply: (path, body) => {
    if (refusal) throw Error(refusal);
    return { room: { ...open, acknowledgedFailureRunId: body.undo ? undefined : 'a' }, canUndo: true };
  } });
  const toast = () => calls.filter(([path]) => path === 'toast').at(-1)[1];
  const dropped = () => context.runCardModels().get('a').dropped;
  await context.runCardAct({ id: 'settle' }, 'a', {});
  assert.deepEqual([toast().title, toast().body, toast().action.label, dropped()], ['확인 필요에서 뺐습니다', '', '다시 넣기', true]);
  await toast().action.run();
  assert.deepEqual(plain(calls.filter(([path]) => path.endsWith('/ack-failure'))), [['/api/rooms/r/ack-failure', { runId: 'a' }], ['/api/rooms/r/ack-failure', { runId: 'a', undo: true }]]);
  assert.equal(dropped(), false);
  const { run: again } = toast().action;
  refusal = '상태가 바뀌었습니다.';
  await again();
  assert.deepEqual([toast().kind, toast().body], ['error', '상태가 바뀌었습니다.']);
  // 자동으로 이어가기를 멈춘 것과 예약을 다시 시작한 것도 같은 자리에서 되돌립니다.
  refusal = '';
  context.room = { ...open, run: { id: 'a', status: 'error', outcome: { ...outcome, cause: 'quota', resumes: true } } };
  await context.runCardAct({ id: 'settle' }, 'a', {});
  assert.deepEqual([toast().title, toast().action.label], ['자동으로 이어가지 않습니다', '자동으로 이어가기']);
  context.room = { ...open, automations: [{ id: 'j', enabled: true }] };
  await context.runCardAct({ id: 'settle' }, 'a', {});
  assert.deepEqual([toast().title, toast().action.label], ['예약 실행을 계속합니다', '다시 미루기']);
});

// G05: 알림은 아무도 켜지 않으면 없는 것과 같습니다. 켜는 것은 늘 사용자의 누름이어야 합니다.
test('실행이 2분을 넘으면 데스크톱 알림을 한 번만 권하고, 켜는 일은 알림 스위치에 맡긴다', async t => {
  const started = ms => openSession({ run: { startedAt: new Date(Date.now() - ms).toISOString() } });
  const app = attentionApp(t, { room: started(60_000), rooms: [sessionRow('r')] });
  app.context.Notification.permission = 'default';
  let turned = 0;
  app.context.$('toggle-notify').onclick = async () => { turned += 1; app.context.notifyEnabled = true; };
  app.context.offerNotifications();
  assert.equal(app.toast(), null);
  app.context.room = started(121_000);
  app.context.offerNotifications();
  assert.equal(app.toast().action, '알림 켜기');
  assert.equal(turned, 0, '권하기만 한다');
  await app.press('app-toast-view');
  await new Promise(setImmediate);
  assert.equal(turned, 1);
  assert.match(app.toast().title, /알림을 켰습니다/u);
  await app.press('app-toast-close');
  app.context.notifyEnabled = false;
  app.context.offerNotifications();
  assert.equal(app.toast(), null, '한 번만 권한다');
  assert.equal(app.saved.get('quorum:notify-offered'), '1');
});

// 실행 중에 에이전트가 묻는 카드: 무엇을 허용하는지, 얼마나 오래 허용하는지가 분명해야 합니다.
function permissionCards(t) {
  installDom(t);
  const area = node('div');
  const calls = [];
  let time = 0;
  let timers = [];
  const wait = ms => {
    time += ms;
    const due = timers.filter(timer => timer.at <= time);
    timers = timers.filter(timer => timer.at > time);
    for (const timer of due) timer.run();
  };
  const context = {
    answerRest: () => rules.answerRest(() => time), setTimeout: (run, ms) => { timers.push({ at: time + ms, run }); },
    ...format, ...icons, ...states, node, button, $: () => area, people: { claude: { name: '클로' }, codex: { name: '코덱' } }, running: () => true, render() {},
    taskById: id => ({ t: { id: 't', title: '순서 수정', messages: [] } })[id], route: id => '/api/rooms/' + id, stream: { readyState: 1 }, EventSource: { OPEN: 1 },
    api: async (path, body) => { calls.push([path, body]); return {}; },
    room: { id: 'r', messages: [{ id: 'm', author: 'claude', runId: 'a', trace: [{ label: '파일 확인', detail: 'src/cart.js' }, { label: '파일 수정' }] }], run: { id: 'a', status: 'running', mcpPermissions: [] } },
  };
  runInNewContext(part('// 요청한 에이전트가 이번 실행에서', '// 계속 허용 목록의 표시 이름입니다'), context);
  const show = request => {
    context.room.run.mcpPermissions = [{ id: 'p-' + JSON.stringify(request).length, agent: 'claude', ...request }];
    context.renderMcpPermissions('room-mcp-permissions');
    wait(rules.answerRestTime);
    const card = area.querySelector('.mcp-permission');
    return { card, text: card.textContent, title: card.querySelector('strong').textContent, buttons: card.querySelectorAll('.mcp-permission-actions button') };
  };
  return { area, calls, context, show, wait };
}

// 답하면 곧바로 다음 명령이 같은 자리에 옵니다. 두 번 누른 손이 읽지도 않은 명령을 허용하면 안 됩니다.
test('승인 카드가 바뀌면 답하는 버튼이 잠깐 쉬어, 두 번 눌러도 다음 명령에는 답하지 않는다', async t => {
  const { area, calls, context, wait } = permissionCards(t);
  const ask = (...requests) => {
    context.room.run.mcpPermissions = requests;
    context.renderMcpPermissions('room-mcp-permissions');
  };
  const first = { id: '1', agent: 'codex', kind: 'shell', tool: 'npm install lodash' };
  const next = { id: '2', agent: 'codex', kind: 'shell', tool: 'rm -rf dist' };
  const press = index => area.children[0].querySelectorAll('.mcp-permission-actions button').at(index).click();
  const answers = () => plain(calls.map(([, body]) => [body.id, body.allow]));
  ask(first);
  wait(rules.answerRestTime);
  await press(-1);
  assert.deepEqual(answers(), [['1', true]]);
  ask(next);
  // 쉬는 버튼을 이어 누르는 동안에는 더 쉽니다. 0.39초마다 다섯 번 누르면 셋째 누름이 다음 명령을 허용했습니다.
  for (const pause of [390, 390, 390, 390]) {
    wait(pause);
    await press(-1);
    await press(0);
  }
  assert.deepEqual(answers(), [['1', true]], '허용도 거절도 보내지 않는다');
  assert.equal(area.querySelector('button').getAttribute('aria-disabled'), 'true', '쉬는 동안 버튼이 그렇게 보인다');
  ask({ ...next, checks: ['npm test'] });
  wait(rules.answerRestLimit - 4 * 390 - 1);
  assert.equal(area.querySelector('button').getAttribute('aria-disabled'), 'true', '마지막 누름부터 0.7초가 지나지 않았다');
  wait(1);
  assert.equal(area.querySelector('button').getAttribute('aria-disabled'), null, '바뀐 때부터 2초를 넘기지 않고, 같은 요청을 다시 그려도 처음부터 다시 쉬지 않는다');
  await press(-1);
  assert.deepEqual(answers(), [['1', true], ['2', true]]);
  // 같은 자리에서 이어진 누름은 press-guard.js가 버려 버튼까지 오지 않습니다. 누르기 시작한 것만으로도 다시 쉽니다.
  ask({ ...first, id: '2b' });
  wait(600);
  await area.querySelector('.mcp-permission-actions').dispatch('pointerdown');
  wait(200);
  await press(-1);
  assert.equal(answers().length, 2);
  wait(rules.answerRestTime);
  await press(-1);
  assert.deepEqual(answers().splice(2), [['2b', true]]);
  calls.pop();

  // 함께 보이던 카드도 앞의 카드가 사라지면 그 자리로 올라온다.
  ask({ ...first, id: '3' }, { ...next, id: '4' });
  wait(rules.answerRestTime);
  await press(-1);
  ask({ ...next, id: '4' });
  await press(-1);
  assert.deepEqual(answers().slice(2), [['3', true]]);
  wait(rules.answerRestTime);
  await press(0);
  assert.deepEqual(answers().slice(2), [['3', true], ['4', false]]);
});

test('승인 요청 카드는 누가 무엇을 요청했는지 말하고, 고른 범위만 허용한다', async t => {
  const { area, calls, context, show } = permissionCards(t);
  const labels = view => view.buttons.map(item => item.textContent);

  const tests = show({ kind: 'capability', capability: 'testShell', why: '테스트를 돌려야 합니다.', taskId: 't' });
  assert.equal(tests.title, '클로가 테스트·빌드 실행 권한을 요청했습니다');
  assert.deepEqual(labels(tests), ['거절', '이 세션에서 계속 허용', '이번 실행만 허용']);
  assert.match(tests.text, /직전에 한 일 2개/u, '무엇을 하다가 묻는지');
  assert.doesNotMatch(tests.text, /순서 수정/u, '어느 작업인지는 바로 아래 표시줄이 말한다');
  assert.equal(tests.card.querySelector('.mcp-badge'), null, '상태는 그림 하나로 알린다');
  await tests.buttons[2].click();
  await tests.buttons[1].click();
  const { id } = context.room.run.mcpPermissions[0];
  assert.deepEqual(plain(calls), [['/api/rooms/r/mcp-permission', { id, allow: true }]], '답한 뒤에는 다시 누를 수 없다');
  const again = show({ kind: 'capability', capability: 'testShell', why: '한 번 더 돌려야 합니다.' });
  await again.buttons[1].click();
  assert.deepEqual(plain(calls.at(-1)[1]), { id: context.room.run.mcpPermissions[0].id, allow: true, remember: true });

  // ‘이번 실행만 허용’이 허용하는 것: 검토는 카드에 적힌 검사만 실행한다. 적지 않으면 무엇을 허용했는지 알 수 없다.
  const checks = ['npm test', 'node --test test/' + 'cart-'.repeat(60) + '.test.js'];
  const scoped = show({ kind: 'capability', capability: 'testShell', why: '테스트를 돌려야 합니다.', checks });
  assert.match(scoped.text, /‘이번 실행만 허용’을 누르면 검토에서는 아래 검사 2개만 실행합니다\./u, '카드가 넘쳐 아래쪽이 가려져도 몇 개인지는 안다');
  assert.match(show({ kind: 'capability', capability: 'testShell', why: '', checks: ['npm test'] }).text, /검토에서는 아래 검사만 실행합니다\./u);
  assert.deepEqual(scoped.card.querySelectorAll('code').map(item => item.textContent), checks, '검사 명령은 하나도 빼거나 자르지 않는다');
  const none = show({ kind: 'capability', capability: 'fullAccess', why: '설정을 읽어야 합니다.', checks: [] });
  assert.match(none.text, /‘이번 실행만 허용’을 누르면 검토에서는 테스트를 실행하지 않습니다\./u);
  for (const quiet of [tests, show({ kind: 'capability', capability: 'computerUse', why: '화면을 봐야 합니다.' })]) assert.doesNotMatch(quiet.text, /검토에서는/u, '알려 주지 않는 호스트와 권한에는 적지 않는다');
  const { card: before } = scoped;
  context.room.run.mcpPermissions = [{ id: 'same', agent: 'claude', kind: 'capability', capability: 'testShell', why: '', checks: ['npm test'] }];
  context.renderMcpPermissions('room-mcp-permissions');
  context.room.run.mcpPermissions = [{ ...context.room.run.mcpPermissions[0], checks: ['npm run lint'] }];
  context.renderMcpPermissions('room-mcp-permissions');
  assert.deepEqual(area.querySelectorAll('code').map(item => item.textContent), ['npm run lint'], '같은 요청의 검사가 바뀌면 카드도 바뀐다');
  assert.notEqual(area.querySelector('.mcp-permission'), before);

  assert.equal(show({ kind: 'capability', capability: 'fullAccess', why: '' }).title, '클로가 전체 권한을 요청했습니다');
  const own = show({ kind: 'capability', capability: 'userAction', why: '기기에서 로그인하세요.' });
  assert.equal(own.title, '직접 하실 일이 있습니다');
  assert.deepEqual(labels(own), ['건너뛰기', '완료하고 계속']);

  const command = 'npm run build && ' + 'x'.repeat(300);
  const chained = show({ kind: 'shell', tool: command });
  assert.equal(chained.title, '클로가 명령 실행을 요청했습니다');
  assert.equal(chained.card.querySelector('code').textContent, command, '명령은 자르지 않는다');
  assert.deepEqual(labels(chained), ['거절', '이번만 허용'], '서버가 허락하지 않은 요청에는 계속 허용이 없다');
  assert.deepEqual(labels(show({ kind: 'shell', tool: 'npm test', rememberable: true })), ['거절', '이 세션에서 계속 허용', '이번만 허용']);
  assert.deepEqual(labels(show({ kind: 'computer', tool: 'Finder', rememberable: true })), ['거절', '이번만 허용']);
  for (const view of [tests, own, chained]) assert.doesNotMatch(view.text, /방|전체 권한 권한/u);

  const expiresAt = new Date(new Date().setHours(23, 45, 0, 0)).toISOString();
  const held = show({ kind: 'shell', tool: 'npm install lodash', expiresAt, again: true });
  assert.match(held.text, /답을 받지 못한 요청을 다시 묻습니다/u);
  assert.match(held.text, /23:45까지 답이 없으면 실행을 멈춥니다/u, '언제까지 답해야 하는지');
  assert.doesNotMatch(chained.text, /까지 답이 없으면|다시 묻습니다/u, '기한을 알려 주지 않는 호스트');

  // 보내지 못했으면 누른 버튼에 초점이 남아 바로 다시 누를 수 있어야 한다. 보내는 동안 꺼 버리면 초점이 사라진다.
  const { api } = context;
  let fail;
  context.api = () => new Promise((done, refuse) => { fail = refuse; });
  const kept = show({ kind: 'shell', tool: 'npm ci' });
  document.body.append(area);
  kept.buttons[1].focus();
  const pressed = kept.buttons[1].click();
  assert.deepEqual(kept.buttons.map(item => [item.getAttribute('aria-disabled'), Boolean(item.disabled)]), [['true', false], ['true', false]]);
  fail(Error('요청이 이미 끝났습니다.'));
  await pressed;
  assert.equal(document.activeElement, kept.buttons[1]);
  assert.equal(kept.buttons[1].getAttribute('aria-disabled'), null);
  assert.match(kept.card.querySelector('.form-error').textContent, /이미 끝났습니다/u);
  context.api = api;

  context.room.run.mcpPermissions = [{ id: 'x', agent: 'claude', kind: 'shell', tool: 'npm test', taskId: 't' }, { id: 'y', agent: 'codex', kind: 'shell', tool: 'npm run lint' }];
  context.renderMcpPermissions('room-mcp-permissions');
  assert.match(area.children[0].textContent, /작업: 순서 수정/u, '요청이 여럿이면 카드가 작업을 말한다');
  context.room.messages[0].trace[0].detail = '';
  assert.doesNotMatch(show({ kind: 'shell', tool: 'npm start' }).text, /직전에 한 일/u, '대화에 이미 보이는 단계 이름뿐이면 되풀이하지 않는다');
});

// 여는 접근을 명령과 한 글로 적었습니다. 그래서 에이전트가 명령에 같은 글을 적으면, 있지도 않은 제한이 카드에 적혔습니다.
test('명령에만 여는 접근은 서버가 따로 보낸 값으로 명령 밖에 적는다', t => {
  const { show } = permissionCards(t);
  const read = extra => {
    const { card } = show({ kind: 'shell', tool: '한 글로 적은 요청', command: 'npm run build', ...extra });
    for (const count of card.querySelectorAll('.mcp-access-count')) count.remove();
    const [box, code] = [card.querySelector('.mcp-access'), card.querySelector('.mcp-command')];
    const order = card.querySelector('.mcp-permission-info').children;
    if (box) assert.ok(order.indexOf(box) < order.indexOf(code), '명령보다 먼저, 명령 밖에 있다');
    return { command: code.textContent, box: box && box.children.map(item => [item.tagName, ...item.children.map(part => part.textContent)].concat(item.children.length ? [] : item.textContent)) };
  };
  const warning = '표시할 수 없는 접근이 있습니다. 확실하지 않으면 거절하세요.';
  const only = ['DT', '이 명령에만 허용'];

  assert.deepEqual(read({ access: [{ kind: 'write', text: '/tmp/shop/dist' }, { kind: 'read', text: '/etc/hosts' }, { kind: 'network', text: '' }] }),
    { command: 'npm run build', box: [only, ['DD', '쓰기', '/tmp/shop/dist'], ['DD', '읽기', '/etc/hosts'], ['DD', '네트워크 사용']] }, '서버가 보낸 차례대로');
  assert.deepEqual(read({ command: 'y[Enter]', access: [{ kind: 'input', text: 'npm init' }] }),
    { command: 'y[Enter]', box: [['DT', '입력을 받는 프로그램'], ['DD', 'npm init']] });
  const typed = { kind: 'shell', tool: '실행 중인 프로그램에 입력: npm init\ny[Enter]', command: 'y[Enter]', access: [{ kind: 'input', text: 'npm init' }] };
  assert.equal(show(typed).title, '클로가 실행 중인 프로그램에 입력하려고 합니다', '아래 상자의 글을 새로 실행하는 명령으로 읽지 않게');
  assert.equal(show({ ...typed, command: undefined }).title, '클로가 명령 실행을 요청했습니다', '한 글로 적은 요청은 그 글이 말한다');
  const once = request => /[^.]* 이번만 허용할 수 있습니다\./u.exec(show({ onceReason: 'local-command', ...request }).text)[0];
  assert.match(once(typed), /이 입력은 이번만/u, '입력을 명령이라고 부르지 않는다');
  assert.match(once({ kind: 'shell', tool: 'open -a Safari' }), /이 명령은 이번만/u);
  for (const [onceReason, why] of [['removal-unclear', /지우거나 옮기는 명령인데 대상 위치가 확실하지 않아/u], ['removal-outside', /프로젝트 밖의 파일을/u], ['removal-whole', /프로젝트 전체나 Git 기록을/u]]) {
    const { text, buttons } = show({ kind: 'shell', tool: 'rm -rf "$OUT"', onceReason, rememberable: false });
    assert.match(text, why, '전체 권한을 켰는데도 묻는 까닭을 말한다');
    assert.match(text, /전체 권한에서도 매번 묻습니다\./u);
    assert.doesNotMatch(text, /여러 명령을 이은|실행 폴더/u);
    assert.deepEqual(buttons.map(item => item.textContent), ['거절', '이번만 허용']);
    assert.match(show({ kind: 'shell', tool: 'rm -rf dist', onceReason, runDir: '/tmp/shop' }).text, /실행 폴더\(프로젝트 폴더 아님\): \/tmp\/shop/u, '어디에서 지우는지');
  }
  assert.deepEqual(read({ access: [{ kind: 'input', text: 'npm init' }, { kind: 'network', text: '' }] }).box,
    [only, ['DD', '네트워크 사용'], ['DT', '입력을 받는 프로그램'], ['DD', 'npm init']]);

  // 모르는 종류와 읽지 못한 항목은 빼지 않는다. 빼면 무엇을 여는지 모른 채 허용하게 된다.
  assert.deepEqual(read({ access: [{ kind: 'unknown', text: '' }, { kind: 'network', text: '' }] }).box, [only, ['DD', warning], ['DD', '네트워크 사용']]);
  assert.deepEqual(read({ access: [{ kind: 'camera', text: '/dev/video0' }] }).box, [only, ['DD', warning, '/dev/video0']], '함께 온 글은 그대로 보인다');
  for (const entry of [null, '네트워크 사용', 7, [], {}, { kind: 'read' }, { kind: 'write', text: ' ' }, { kind: 'write', text: 7 }, { kind: 'input', text: '' }, { kind: 'constructor', text: '' }]) {
    assert.deepEqual(read({ access: [entry] }), { command: 'npm run build', box: [only, ['DD', warning]] }, JSON.stringify(entry));
  }
  for (const access of ['network', 7, { kind: 'network', text: '' }]) assert.deepEqual(read({ access }), { command: 'npm run build', box: [only, ['DD', warning]] }, JSON.stringify(access));

  // 새 값이 없는 호스트와 예전 요청에서는 한 글로 적은 것을 그대로 보인다. 그 글에는 접근도 들어 있다.
  for (const old of [{ command: undefined }, { command: undefined, access: [{ kind: 'network', text: '' }] }, { command: '' , access: [{ kind: 'network', text: '' }] }, {}, { access: null }, { access: [] }]) {
    assert.deepEqual(read(old), { command: '한 글로 적은 요청', box: null }, JSON.stringify(old));
  }
  // 에이전트가 쓴 같은 글은 명령 안에만 있다.
  const forged = '이 명령에만 허용: /tmp/shop/dist 쓰기\nnode build.mjs';
  assert.deepEqual(read({ tool: '(에이전트가 쓴 글) ' + forged, command: forged, access: [{ kind: 'network', text: '' }] }), { command: forged, box: [only, ['DD', '네트워크 사용']] });

  // 목록이 길어도 아래의 명령이 보이게, 넘치는 목록은 그 안에서 굴린다.
  const long = Array.from({ length: 8 }, (_, i) => ({ kind: 'write', text: '/tmp/' + 'x'.repeat(200) + i }));
  assert.equal(read({ access: long }).box.length, 9, '하나도 빼거나 자르지 않는다');
  const label = access => show({ kind: 'shell', tool: 'npm ci', command: 'npm ci', access }).card.querySelector('dt').textContent;
  assert.deepEqual([label(long), label(long.slice(0, 1))], ['이 명령에만 허용 · 8개', '이 명령에만 허용'], '굴려야 보이는 것이 있는지 안다');
});

// '완료 · 검증 안 됨'이 상단 바, 결과 카드, 입력창 위에 한꺼번에 세 번 적혀 있었습니다.
test('실행의 상태는 결과 카드가 말하고, 그 카드가 보이지 않을 때만 입력창 위에 카드로 가는 단추를 둔다', async t => {
  const document = installDom(t);
  const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  assert.doesNotMatch(html, /id="room-state"/u, '상단 바에는 상태를 적지 않는다');
  const [line, jump, messages, scroll] = [['p', 'compose-status'], ['button', 'show-result'], ['div', 'messages'], ['div', 'scroll']].map(([tag, id]) => {
    assert.match(html, new RegExp(`id="${id}"`, 'u'));
    const element = Object.assign(node(tag), { id });
    document.body.append(element);
    return element;
  });
  const box = (top, bottom) => ({ top, bottom, height: bottom - top });
  let place = box(500, 600);
  const moves = [];
  const put = (element, extra) => { messages.append(Object.assign(element, { getBoundingClientRect: () => place, scrollIntoView: options => moves.push([element, options.block]) })); Object.assign(element.dataset, extra); return element; };
  scroll.getBoundingClientRect = () => box(0, 700);
  // 일을 남긴 채 질문만 오간 세션입니다. 단추의 그림과 말은 마지막 답변이 아니라 남은 일을 따릅니다.
  const work = { id: 'a', status: 'done', taskIds: ['1', '2', '3'], outcome: { version: 1, state: 'unverified' } };
  const context = {
    ...rules, ...icons, ...states, node, document, CSS: { escape: value => value }, $: id => document.getElementById(id), composerError: '', busy: false, glide: () => 'auto',
    byId: () => null, rooms: [], endedRun: id => (id === 'a' ? work : null), latestRunId: () => 'b', running: () => context.busy, sending: false, awaitingRun: () => false, composerExtras: { isUploading: () => false },
    room: { id: 'r', history: [work], run: { id: 'b', status: 'done', outcome: { version: 1, state: 'answered' } }, openRun: { id: 'a', status: 'done', outcome: work.outcome },
      tasks: ['1', '2', '3'].map((id, i) => ({ id, status: i ? 'done' : 'blocked' })) },
  };
  runInNewContext(part('function renderStatusParts(', '// 상태 그림과 말을 한자리에') + part('// 입력창 위 상태 줄입니다.', 'function syncPlanBanner(') + part('// 대화의 항목이 절반 이상', 'let badgeCount ='), context);
  const card = put(node('section', 'run-card'), { runId: 'a', state: 'unverified' });
  const draw = (options = {}) => { context.renderStatusLine({ busy: context.busy, uploading: false, ...options }); return jump.hidden ? '' : jump.textContent; };

  assert.equal(draw(), '', '카드가 보이면 되풀이하지 않는다');
  assert.equal(line.textContent, '');
  place = box(720, 820);
  assert.equal(draw(), '완료 · 검증 안 됨 · 끝낸 작업 2/3결과 보기');
  assert.equal(jump.querySelector('.us-status-icon').getAttribute('data-icon'), states.RUN_STATES.unverified.icon);
  await context.showStatePlace();
  assert.deepEqual([moves, document.activeElement], [[[card, 'center']], card], '누르면 카드로 가고 초점도 옮긴다');
  place = box(680, 1080);
  assert.equal(draw(), '완료 · 검증 안 됨 · 끝낸 작업 2/3결과 보기', '가장자리만 걸친 카드에서는 상태를 읽을 수 없다');
  place = box(620, 1020);
  assert.equal(draw(), '', '카드의 첫 줄이 보이면 상태도 보인다');
  place = box(680, 1080);
  context.busy = true;
  assert.equal(draw(), '', '진행 중에는 입력창 위 표시줄이 말한다');
  context.busy = false;
  context.composerError = '보내지 못했습니다.';
  assert.deepEqual([draw(), line.textContent, line.classList.contains('error')], ['', '보내지 못했습니다.', true], '오류를 먼저 적는다');
  context.composerError = '';
  assert.equal(draw({ uploading: true }), '');
  assert.equal(line.textContent, '파일 업로드 중…');

  // 답을 기다리는 세션에는 카드 대신 질문이 있습니다. 카드도 질문도 없으면 갈 곳이 없습니다.
  put(node('div', 'message-questions is-open'));
  assert.equal(draw(), '답변 대기질문 보기');
  messages.replaceChildren();
  assert.equal(draw(), '');
});

test('가져온 이름을 같은 파일에서 다시 선언하지 않는다(가려진 함수는 그 화면을 그릴 때에야 오류가 난다)', () => {
  const folder = new URL('../public/', import.meta.url);
  for (const file of readdirSync(folder).filter(name => name.endsWith('.js'))) {
    const code = readFileSync(new URL(file, folder), 'utf8').replace(/^\s*\/\/.*$/gmu, '');
    const names = [...code.matchAll(/^import\s*\{([^}]+)\}/gmu)].flatMap(([, list]) => list.split(',').map(part => part.trim().split(/\s+as\s+/u).at(-1)).filter(Boolean));
    for (const name of names) assert.doesNotMatch(code, new RegExp(`\\b(?:const|let|var|function)\\s+${name.replaceAll('$', '\\$')}(?![\\w$])`, 'u'), `${file}: ${name}`);
  }
});

// 커밋한 뒤 대화에 남는 글이 브랜치와 메시지까지 한 문장이라 길었습니다.
test('커밋 기록은 첫 줄만 보이고 나머지는 접어 두며, 예전 기록과 다른 안내는 그대로다', t => {
  installDom(t);
  const context = { node, glide: () => 'auto' };
  runInNewContext(part('// 커밋 기록은 첫 줄', '// shownTask는 이미 열려 있는'), context);
  const box = context.systemNode({ text: '커밋 a1b2c3d · 할인 계산 순서 수정\n할인 조합 테스트 추가\n브랜치 feature/coupon · 파일 3개\nsrc/price.js' });
  let shown = 0;
  box.scrollIntoView = () => { shown++; };
  for (const open of [true, false]) { box.open = open; for (const listener of box.listeners.toggle) listener(); }
  assert.equal(shown, 1, '펼칠 때만 끝까지 보이게 옮긴다');
  assert.equal(box.tagName, 'DETAILS');
  assert.equal(box.querySelector('summary').textContent, '커밋 a1b2c3d · 할인 계산 순서 수정');
  assert.equal(box.querySelector('p').textContent, '할인 조합 테스트 추가\n브랜치 feature/coupon · 파일 3개\nsrc/price.js');
  for (const text of ['Git 커밋 완료 (a1b2c3d · main) 할인 수정', '커밋 a1b2c3d · 할인 수정', '파일 3개를 이 실행 전 상태로 되돌렸습니다.\n자세한 말']) {
    const line = context.systemNode({ text });
    assert.deepEqual([line.tagName, line.textContent, line.className], ['P', text, 'system-message']);
  }
  assert.equal(context.systemNode({ text: '실패', error: true }).className, 'system-message error');
});
