// 입력창의 보내기·중단·권한 메뉴가 실행 중에도 자리를 지키는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { directInput } from '../lib/authored-input.js';
import { recipients } from '../lib/collab-protocol.js';
import { nativeBrowserRequest } from '../public/api-client.js';
import { createCodeController } from '../public/code-ui.js';
import { composerRequest, createComposerExtras, createPermissionMenu, permissionLabel, runNote, sendControls, stopAccepts } from '../public/composer-extras.js';
import * as format from '../public/ui-format.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const part = (start, end) => app.slice(app.indexOf(start), app.indexOf(end, app.indexOf(start)) + end.length);
const handler = (name, scope) => runPart('({' + part('  ' + name + '(', '\n  },') + '}).' + name, scope);

test('보내기는 실행 중에도 같은 자리에 남아 추가 지시를 전하고, 중단은 그 앞의 따로 떨어진 버튼이다', () => {
  const controls = html.slice(html.indexOf('<div class="send-controls">'), html.indexOf('</form>', html.indexOf('<div class="send-controls">')));
  assert.ok(controls.indexOf('id="stop"') < controls.indexOf('id="send"'), '중단이 나타나도 보내기가 오른쪽 끝에 남는다');
  assert.doesNotMatch(css, /#send \{ display: none; \}/, '실행 중에 보내기를 숨기지 않는다');
  assert.doesNotMatch(html, /id="steer"/, '추가 지시를 보내는 버튼은 보내기 하나다');
  assert.doesNotMatch(/\n\.composer-toolbar \{([^}]*)\}/u.exec(css)[1], /justify-content/u, '좁아서 줄이 나뉘어도 도구는 왼쪽에 모여 있다');

  const idle = sendControls({ hasRoom: true, text: '' });
  assert.deepEqual(idle, { sendLabel: '메시지 보내기', sendDisabled: false, stopHidden: true, stopDisabled: false, stopLabel: '중단' });
  const empty = sendControls({ hasRoom: true, running: true, text: '' });
  assert.equal(empty.stopHidden, false);
  assert.equal(empty.sendDisabled, true, '보낼 글이 없으면 전할 것도 없다');
  const note = sendControls({ hasRoom: true, running: true, text: '배송비는 빼 주세요' });
  assert.deepEqual(note, { sendLabel: '실행 중인 작업에 전달', sendDisabled: false, stopHidden: false, stopDisabled: false, stopLabel: '중단' });
});

// 실행이 시작되면 상태 줄이 사라지고 끝나면 다시 나온다. 그 줄이 입력창 아래에 있으면 누르려던 보내기가 움직인다.
test('입력창 아래에는 아무것도 없어, 상태 줄이 나타나고 사라져도 보내기가 움직이지 않는다', () => {
  const area = html.slice(html.indexOf('<div class="composer-area">'), html.indexOf('<section id="terminal-drawer"'));
  assert.match(area, /<\/form>\s*<\/div>\s*$/u);
  assert.ok(area.indexOf('class="composer-meta"') > area.indexOf('id="diff-review-bar"') && area.indexOf('class="composer-meta"') < area.indexOf('<form id="composer"'));
  assert.match(css, /\.composer-meta:not\(:has\(#set-folder:not\(\[hidden\]\), #composer-hint:not\(:empty\), #compose-status:not\(:empty\), #show-result:not\(\[hidden\]\)\)\) \{ padding: 0; \}/u, '적을 것이 없으면 자리도 없다');
});

test('보내는 중이거나 멈추는 중에는 보내기를 받지 않는다', () => {
  for (const state of [{ sending: true }, { waiting: true }, { uploading: true }, { saving: true }, { running: true, stopping: true }, { running: true, demo: true }]) {
    assert.equal(sendControls({ hasRoom: true, text: '글', ...state }).sendDisabled, true, JSON.stringify(state));
  }
  const stopping = sendControls({ hasRoom: true, running: true, stopping: true, text: '글' });
  assert.deepEqual([stopping.stopDisabled, stopping.stopLabel], [true, '멈추는 중']);
});

test('중단은 글자와 테두리가 있는 단추이고, 멈추는 동안에도 너비와 보내기까지의 간격이 그대로다', () => {
  const rule = selector => css.slice(css.indexOf('\n' + selector + ' {'), css.indexOf('}', css.indexOf('\n' + selector + ' {')));
  // 테두리 없는 네모 그림은 배경과 1.11:1이라 급할 때 찾기 어려웠습니다.
  assert.match(html, /<button id="stop" class="stop-run" type="button" title="실행 중단" hidden><svg [^>]*width="14"[\s\S]*?<\/svg><span id="stop-label">중단<\/span><\/button>/);
  assert.match(rule('.stop-run'), /min-width: 66px; height: 32px; margin-right: var\(--stop-gap\);/);
  assert.match(rule('.stop-run'), /border: 1px solid var\(--control-line\);/);
  assert.match(css, /\.stop-run:disabled svg \{ display: none; \}/);
  assert.match(app, /statusText\(\$\('stop-label'\), state\.stopLabel\);/);
});

test('보낼 것이 없으면 보내기가 쉬는 모양이고, 첨부나 인용만 있어도 보낼 수 있는 모양이다', () => {
  const quiet = css.split('\n').find(line => line.includes('#draft:placeholder-shown'));
  assert.match(quiet, /^body:not\(\.no-session, \.native-ready\) \.composer:has\(#draft:placeholder-shown\):not\(:has\(:is\(#composer-attachments, #composer-citations\):not\(\[hidden\]\)\)\) \.primary\.send \{/);
  assert.match(quiet, /background: var\(--quiet-fill\); color: var\(--muted\);/);
  for (const id of ['composer-attachments', 'composer-citations']) assert.match(html, new RegExp('id="' + id + '"[^>]* hidden>'));
});

test('받는 곳을 고르면 좁은 창의 줄과 + 목록에도 같은 작업이 있고, 줄의 단추로 세션에 돌아간다', t => {
  const doc = fakeDocument();
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  const make = (tag, id) => Object.assign(doc.createElement(tag), { id });
  doc.body.append(...['target-task', 'target-task-menu'].map(id => make('select', id)), ...['composer-target', 'target-task-row', 'composer-target-line', 'composer-target-name', 'mentions'].map(id => make('div', id)),
    ...['open-target-task', 'clear-target-task', 'clear-target-line', 'draft'].map(id => make('button', id)));
  const task = { id: 't', agent: 'codex', title: '할인 계산 순서 수정' }, chosen = [];
  const scope = {
    $: doc.getElementById, node: doc.node, room: { id: 'a', tasks: [task] }, people: { codex: { name: '코덱' } }, running: () => false, renderTaskReadOnly() {}, draftPlaceholder: () => '', assignedName: () => '코덱', narrowScreen: { matches: true },
    statusText: (element, text) => { element.textContent = text; }, closeComposerTools() {}, selectTarget: (...args) => chosen.push(args),
  };
  const render = runPart(part('function renderTargets(', '\n}\n'), scope);
  const el = doc.getElementById;
  render(undefined);
  assert.deepEqual([el('composer-target').hidden, el('target-task-row').hidden, el('composer-target-line').hidden], [false, false, true]);
  render(task);
  assert.equal(el('composer-target-line').hidden, false);
  assert.equal(el('composer-target-name').textContent, '받는 곳 · 할인 계산 순서 수정');
  for (const id of ['target-task', 'target-task-menu']) assert.deepEqual([el(id).querySelectorAll('option').map(option => option.textContent), el(id).value], [['이 세션', '코덱 · 할인 계산 순서 수정'], 't'], id);
  runPart(part("$('clear-target-task').onclick =", ';'), scope);
  el('clear-target-line').onclick();
  assert.deepEqual(chosen, [['', true]]);
  scope.room.tasks = [];
  render(undefined);
  assert.deepEqual([el('composer-target').hidden, el('target-task-row').hidden], [true, true]);
});

test('좁은 창에서는 GitHub 계정을 + 목록에서 고르고, 도구 줄에서 글자가 잘리는 단추가 없다', async t => {
  const { createGhAccountController } = await import('../public/gh-account-ui.js');
  const doc = fakeDocument();
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  const row = Object.assign(doc.createElement('label'), { id: 'gh-account-row', hidden: true }), choice = Object.assign(doc.createElement('select'), { id: 'gh-account-choice' });
  doc.body.append(row, choice);
  const room = { id: 'a', workspace: '/w', ghAccount: 'reader' }, saved = [];
  let accounts = [], sending = false, closed = 0;
  const ui = createGhAccountController({ $: doc.getElementById, api: async () => ({ available: true, accounts }), getRoom: () => room, isSending: () => sending, saveRoomSettings() {} });
  room.ghAccount = '';
  await ui.loadGhAccounts();
  assert.equal(row.hidden, true, '고를 계정이 없으면 줄도 없다');
  accounts = [{ account: 'reader', host: 'github.com', active: true }, { account: 'release', host: 'github.com' }];
  room.ghAccount = 'release';
  await ui.loadGhAccounts();
  assert.deepEqual([row.hidden, choice.disabled, choice.value, choice.querySelectorAll('option').map(option => option.textContent)], [false, false, 'release', ['기본 계정', 'reader (시스템 기본)', 'release']]);
  sending = true;
  ui.renderGhAccountControls();
  assert.equal(choice.disabled, true);
  runPart(part("$('gh-account-choice').onchange =", '\n};'), { $: doc.getElementById, closeComposerTools() { closed += 1; }, saveRoomSettings: value => saved.push(value) });
  choice.value = 'reader';
  choice.onchange({ currentTarget: choice });
  assert.deepEqual([JSON.stringify(saved), closed], ['[{"ghAccount":"reader"}]', 1]);
  assert.match(html, /<label class="computer-option target-option" id="gh-account-row" hidden>/);
  // 낮은 창의 입력창은 한 줄이라 계정도 + 목록으로 갑니다.
  assert.match(css, /@media \(max-width: 820px\), \(max-height: 480px\) \{\n[^\n]*\n {2}\.composer-toolbar \.gh-account-toggle \{ display: none; \}/);
});

test('중단은 나타난 뒤 0.6초 동안 누르지 않은 것으로 본다', () => {
  assert.equal(stopAccepts(1000, 1000), false);
  assert.equal(stopAccepts(1000, 1599), false);
  assert.equal(stopAccepts(1000, 1600), true);
});

test('보내기를 겨냥한 두 번째 누름은 막 나타난 중단을 누르지 않고, 다시 그려도 기다린 시간은 이어진다', t => {
  const doc = fakeDocument();
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  doc.body.append(...['draft', 'send', 'stop', 'stop-label'].map(id => doc.element('button', { id, value: '', hidden: id === 'stop' })));
  let now = 5000, stopped = 0;
  const scope = {
    $: doc.getElementById, document: doc, room: { id: 'a' }, opening: null, performance: { now: () => now }, stopShownAt: 0, stopAccepts, sendControls,
    sending: false, savingComputerUse: false, awaitingRun: () => false, running: () => Boolean(scope.room.run), focusDraft() {}, stopMessage: () => { stopped += 1; },
  };
  const draw = runPart(part('function renderSendControls(', '\n}\n'), scope);
  runPart(part("$('stop').onclick =", '};\n'), scope);
  const stop = doc.getElementById('stop');
  draw();
  assert.equal(stop.hidden, true);
  for (const start of [5000, 9000]) {
    now = start;
    scope.room.run = { status: 'running' };
    draw();
    assert.equal(stop.hidden, false);
    now += 300;
    draw();
    stop.onclick();
    now += 299;
    stop.onclick();
    assert.equal(stopped, 0, '나타난 뒤 0.6초가 안 됐다');
    now += 1;
    stop.onclick();
    assert.equal(stopped, 1);
    stopped = 0;
    scope.room.run = undefined;
    draw();
  }
});

test('보내기나 중단을 누른 뒤 그 단추가 꺼지면 이어서 쓸 입력창으로 돌아가고, 터치 화면에서는 자판을 띄우지 않는다', t => {
  const doc = fakeDocument();
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  doc.body.append(...['draft', 'send', 'stop', 'stop-label'].map(id => doc.element('button', { id, value: '' })));
  const [draft, send, stop] = ['draft', 'send', 'stop'].map(doc.getElementById);
  draft.setSelectionRange = () => {};
  const touchScreen = { matches: false };
  const scope = {
    $: doc.getElementById, document: doc, room: { id: 'a' }, opening: null, performance, stopShownAt: 0, stopAccepts, sendControls, touchScreen,
    sending: false, savingComputerUse: false, awaitingRun: () => false, running: () => Boolean(scope.room.run),
  };
  scope.focusDraft = runPart(part('function focusDraft(', '\n}\n'), scope);
  scope.startWriting = runPart(part('function startWriting(', '\n}\n'), scope);
  const draw = runPart(part('function renderSendControls(', '\n}\n'), scope);
  const press = (button, change) => { button.focus(); change(); draw(); return doc.activeElement; };
  const ask = () => { draft.value = '색은 회색으로'; scope.sending = false; scope.room.run = { status: 'running' }; draw(); };

  ask();
  assert.ok(press(send, () => { scope.sending = true; }) === draft, '보내는 동안');
  ask();
  assert.ok(press(send, () => {}) === send, '아직 보낼 수 있으면 그대로 둔다');
  assert.ok(press(stop, () => { scope.room.run = undefined; }) === draft, '중단하면');
  touchScreen.matches = true;
  ask();
  assert.ok(press(send, () => { scope.sending = true; }) === send, '터치 화면에서는 옮기지 않는다');
});

test('보내기를 잇달아 눌러도 요청은 하나만 나간다', async () => {
  for (const problem of ['', '프로젝트 폴더를 찾을 수 없습니다.']) {
    const sent = [], fields = { draft: { value: '할인을 상품 금액에만 적용해 주세요' } };
    const answer = Promise.withResolvers();
    const scope = {
      room: { id: 'a' }, opening: null, sending: false, lost: problem, savingComputerUse: false, composerTaskId: '', composerError: '', citationsUi: { getCitations: () => [], clearCitations() {} },
      $: id => (fields[id] ??= { value: '', textContent: '', hidden: true }), running: () => false, awaitingRun: () => Boolean(scope.acceptedRun), composerRequest, roomCommands: () => [],
      composerExtras: { isUploading: () => false, getOutgoingAttachments: () => [], hideMentionPopover() {}, clearAttachments() {} }, route: id => '/api/rooms/' + id, nameFromRequest: async () => {},
      draftScope: id => id, savedDraft: () => '', keepDraft() {}, nativeBrowserRequest: () => false, api: async (path, message) => { if (message) { sent.push([path, message.text]); return answer.promise; } return null; },
      // 다시 확인하니 폴더가 돌아와 있다.
      folderProblem: () => scope.lost, writeAhead: () => false, reloadSessions: async () => { await null; scope.lost = ''; },
    };
    const sendMessage = scope.sendMessage = runPart(part('async function sendMessage(', '\n}\n'), scope);
    scope.sendOnceFolderIsBack = runPart(part('async function sendOnceFolderIsBack(', '\n}\n'), scope);
    const send = () => sendMessage({ textarea: fields.draft, mode: 'auto' });
    const first = send(), second = send();
    await second;
    answer.resolve({ runId: 'r1' });
    await first;
    await send();
    assert.deepEqual(sent, [['/api/rooms/a/message', '할인을 상품 금액에만 적용해 주세요']], '답을 기다리는 동안에도, 받은 실행이 화면에 나타나기 전에도 다시 보내지 않는다');
  }
});

test('쓰던 글은 세션마다 따로 남고, 세션이 없을 때 쓴 글과 앱을 다시 연 뒤에도 그대로다', async () => {
  const stored = new Map();
  // 앱을 한 번 여는 것과 같다. 다음에 열 때까지 남는 것은 저장소뿐이다.
  const openApp = () => {
    const box = { value: '', addEventListener: (type, listener) => { box[type] = listener; } };
    const scope = {
      room: null, opening: null, followAfter: 60, switched: 0, composerTaskId: '', drafts: new Map(), draftKey: id => 'draft:' + id, draftScope: (roomId, taskId) => (taskId ? roomId + ':' + taskId : roomId),
      localStorage: { getItem: key => stored.get(key) ?? null, setItem: (key, text) => stored.set(key, text), removeItem: key => stored.delete(key) }, localRoom: 'last',
      $: id => (id === 'draft' ? box : { dataset: {} }), route: id => id, api: async id => ({ id, messages: [], history: [] }), render: () => { if (!scope.room) scope.renderWelcome(); },
      rested: [], restChat: () => scope.rested.push(scope.room.id),
    };
    for (const head of ['function keepDraft(', 'function savedDraft(', 'function renderWelcome(', 'function leaveRoom(', 'async function selectRoom(']) scope[head.match(/(\w+)\($/)[1]] = runPart(part(head, '\n}\n'), scope);
    scope.draftPlace = runPart(app.match(/\nconst draftPlace = (.*);\n/)[1], scope);
    runPart(part("$('draft').addEventListener('input'", '\n})'), scope);
    scope.render();
    return { box, scope, write: text => { box.value = text; box.input(); } };
  };

  let page = openApp();
  page.write('세션을 만들기 전에 쓴 글');
  page = openApp();
  assert.equal(page.box.value, '세션을 만들기 전에 쓴 글');
  await page.scope.selectRoom('장바구니');
  assert.equal(page.box.value, '', '다른 곳에서 쓴 글이 따라오지 않는다');
  await page.scope.selectRoom('장바구니');
  assert.deepEqual(page.scope.rested, ['장바구니'], '다른 세션을 그렸을 때만 대화가 쉰다');
  page.write('장바구니에 쓰던 글');
  await page.scope.selectRoom('결제');
  assert.equal(page.box.value, '');
  page.box.value = '자판이 아닌 길로 들어온 글';
  await page.scope.selectRoom('장바구니');
  assert.equal(page.box.value, '장바구니에 쓰던 글');
  await page.scope.selectRoom('결제');
  assert.equal(page.box.value, '자판이 아닌 길로 들어온 글');
  page.scope.leaveRoom();
  assert.equal(page.box.value, '세션을 만들기 전에 쓴 글', '남은 세션이 없으면 첫 화면에서 쓰던 글이 나온다');

  page = openApp();
  await page.scope.selectRoom('장바구니');
  assert.equal(page.box.value, '장바구니에 쓰던 글');
  page.write('');
  page = openApp();
  await page.scope.selectRoom('장바구니');
  assert.equal(page.box.value, '', '지운 글은 되살아나지 않는다');
});

test('추가 지시는 붙여 둔 인용을 함께 보내고, 서버가 받지 않는 길이는 보내기 전에 알린다', () => {
  assert.deepEqual(runNote('  배송비는 빼 주세요 '), { text: '배송비는 빼 주세요' });
  assert.match(runNote('이 부분이요', [{ text: '총액 계산', source: '클로' }]).text, /\[인용 · 클로\]\n> 총액 계산\n\n이 부분이요/);
  assert.match(runNote('가'.repeat(2001)).error, /2,000자까지.*2,001자/);
});

test('권한 이름은 넓은 권한부터 한 낱말로 보인다', () => {
  assert.equal(permissionLabel({}), '기본 권한');
  assert.equal(permissionLabel({ tests: true }), '테스트·빌드 실행');
  assert.equal(permissionLabel({ tests: true, full: true }), '전체 권한');
  assert.equal(permissionLabel({ tests: true, full: true, host: true }), 'Mac에서 직접 실행');
});

function menuFixture(state) {
  const doc = fakeDocument();
  const menu = doc.element('div', { id: 'permission-menu' });
  const radio = value => {
    const item = doc.element('button', { className: 'permission-menu-item', role: 'menuitemradio' });
    item.dataset.permission = value;
    item.append(doc.element('span', { className: 'permission-menu-hint' }));
    return item;
  };
  menu.append(doc.element('p', { id: 'permission-menu-note' }), doc.element('button', { role: 'menuitem', popovertarget: 'project-access' }), radio('safe'), radio('full'), doc.element('div', { id: 'permission-menu-extras' }),
    doc.element('button', { id: 'open-preflight', role: 'menuitem', hidden: true }));
  const trigger = doc.element('button', { id: 'composer-full-access' });
  const label = doc.element('span', { id: 'composer-full-access-label' });
  doc.body.append(menu, trigger, label);
  const saved = [];
  const controller = createPermissionMenu({
    $: id => doc.getElementById(id), node: doc.node, menu, trigger, getState: () => state, save: patch => saved.push(patch),
  });
  controller.sync();
  return { doc, menu, trigger, label, controller, saved, items: () => menu.querySelectorAll('[role^="menuitem"]:not([hidden])') };
}

test('권한 메뉴는 화면이 다시 그려져도 초점을 잃지 않고, 위아래 화살표로 모든 항목에 닿는다', () => {
  const room = { workspace: '/p', fullAccess: false, allowTestShell: false, autoReview: true };
  const { doc, controller, items } = menuFixture({ room });
  assert.equal(items().length, 5);
  items()[2].focus();
  room.allowTestShell = true;
  controller.sync();
  assert.equal(doc.activeElement, items()[2], '같은 항목이 초점을 지킨다');
  assert.equal(items()[2].getAttribute('aria-checked'), 'true');
  const press = key => doc.activeElement.dispatch('keydown', { key });
  for (const next of [3, 4, 0, 1, 2]) {
    press('ArrowDown');
    assert.equal(doc.activeElement, items()[next]);
  }
  press('End');
  assert.equal(doc.activeElement, items()[4]);
});

test('실행 환경 점검은 권한 메뉴의 마지막 항목이고, 꼭 확인할 것이 있으면 메뉴를 열지 않아도 알 수 있다', () => {
  const list = html.slice(html.indexOf('<div id="permission-menu"'), html.indexOf('<button type="button" id="composer-gh-account"'));
  assert.match(list, /<button type="button" id="open-preflight" class="permission-extra-item" role="menuitem" aria-haspopup="dialog" aria-controls="preflight-dialog" hidden>실행 환경<\/button>\s*<\/div>\s*$/u, '보이는 글이 곧 이름이다');
  const { doc, trigger, controller, items } = menuFixture({ room: { workspace: '/p' } });
  const check = doc.getElementById('open-preflight');
  assert.ok(!items().includes(check));
  check.hidden = false;
  check.textContent = '실행 환경 · 확인 2건';
  controller.sync();
  assert.equal(trigger.getAttribute('aria-label'), '에이전트 권한: 기본 권한');
  assert.equal(trigger.classList.contains('needs-check'), false);
  items()[0].focus();
  doc.activeElement.dispatch('keydown', { key: 'End' });
  assert.equal(doc.activeElement, check, '화살표로도 닿는다');
  check.textContent = '실행 환경 · 필수 1건 확인';
  check.classList.add('needs-check');
  controller.sync();
  assert.equal(trigger.getAttribute('aria-label'), '에이전트 권한: 기본 권한, 실행 환경 · 필수 1건 확인');
  assert.equal(trigger.title, '실행 환경 · 필수 1건 확인');
  assert.equal(trigger.classList.contains('needs-check'), true);
  check.hidden = true;
  controller.sync();
  assert.equal(trigger.classList.contains('needs-check'), false, '점검할 프로젝트가 없는 세션');
});

test('실행 중에는 켜 둔 권한을 끌 수만 있고, 켜거나 다른 설정을 바꾸는 항목은 그대로 잠근다', () => {
  const room = { workspace: '/p', allowTestShell: true, fullAccess: true, autoReview: true };
  const state = { room, running: true, locked: true, hints: { safe: '', full: '' } };
  const { doc, items, saved, controller } = menuFixture(state);
  const note = () => doc.getElementById('permission-menu-note').textContent;
  const blocked = () => items().map(item => item.getAttribute('aria-disabled'));
  assert.deepEqual(blocked(), ['false', 'true', 'false', 'true', 'true'], '기본 권한과 켜진 테스트·빌드 실행만 누를 수 있다');
  assert.match(note(), /끌 수만/u);
  for (const item of items()) item.click();
  assert.deepEqual(saved, [{ fullAccess: false }, { allowTestShell: false }]);
  Object.assign(room, { allowTestShell: false, fullAccess: false });
  controller.sync();
  assert.deepEqual(blocked().slice(1), ['true', 'true', 'true', 'true'], '한번 끈 권한은 실행이 끝나야 켤 수 있다');
  assert.match(note(), /실행이 끝나면/u);
  Object.assign(room, { allowTestShell: true });
  for (const more of [{ remote: true }, { running: false }, { hints: false }]) {
    Object.assign(state, { remote: false, running: true, hints: { safe: '', full: '' } }, more);
    controller.sync();
    assert.equal(blocked()[2], 'true', JSON.stringify(more));
    assert.doesNotMatch(note(), /끌 수만/u);
  }
});

test('권한을 바꿀 수 없으면 까닭을 글로 보이고, 항목을 눌러도 저장하지 않는다', () => {
  const { doc, items, saved } = menuFixture({ room: { workspace: '/p' }, locked: true });
  assert.equal(doc.getElementById('permission-menu-note').hidden, false);
  assert.match(doc.getElementById('permission-menu-note').textContent, /실행이 끝나면/);
  items()[1].click();
  items()[2].click();
  assert.deepEqual(saved, []);
  assert.equal(items()[1].getAttribute('aria-disabled'), 'true');
});

test('Codex 웹 검색은 그 설정이 있는 서버에서만 보이고, 폴더 없는 대화에서도 바꿀 수 있다', () => {
  const state = { room: { workspace: '/p' } };
  const { controller, items, saved } = menuFixture(state);
  const shown = () => items().filter(item => item.textContent.includes('웹 검색'));
  assert.equal(shown().length, 0);
  state.room = { webSearch: true };
  controller.sync();
  assert.equal(shown()[0].getAttribute('aria-checked'), 'true');
  shown()[0].click();
  assert.deepEqual(saved, [{ webSearch: false }]);
  assert.equal(items()[2].getAttribute('aria-disabled'), 'true', '다른 항목은 폴더가 있어야 바꾼다');
  state.running = true;
  controller.sync();
  shown()[0].click();
  assert.equal(saved.length, 1, '실행 중에는 바꾸지 않는다');
});

test('읽기 전용 프로젝트는 권한 단추에 그렇게 적고, 메뉴에서 편집을 허용하는 방법을 바로 연다', () => {
  assert.equal(permissionLabel({ readOnly: true, tests: true }), '읽기 전용');
  const { doc, items, label } = menuFixture({ room: { workspace: '/p' }, locked: true, readOnly: true });
  assert.equal(label.textContent, '읽기 전용');
  assert.match(doc.getElementById('permission-menu-note').textContent, /고치거나 명령을 실행할 수 없습니다/);
  assert.equal(items()[0].getAttribute('popovertarget'), 'project-access');
  items().at(-1).focus();
  doc.activeElement.dispatch('keydown', { key: 'ArrowDown' });
  assert.equal(doc.activeElement, items()[0], '화살표로도 닿는다');
  const help = html.slice(html.indexOf('<div id="project-access"'), html.indexOf('</div>', html.indexOf('<div id="project-access"')));
  assert.match(help, /편집 허용/);
  assert.match(help, /Mac에서만/, '웹 화면에서 허용할 수 있는 것처럼 적지 않는다');
  assert.ok(html.indexOf('<div id="project-access"') > html.indexOf('</aside>', html.indexOf('id="inspector"')), '서랍이 본문을 멈춰도 읽을 수 있게 본문 밖에 둔다');
});

test('실행 중에는 편집할 수 있는지 알 수 없으므로 마지막으로 들은 값을 쓴다', () => {
  const source = app.slice(app.indexOf('const readOnlyProjects ='), app.indexOf('const nativeAccessLocked ='));
  const run = new Function('room', 'renderRooms', source + 'return { note: next => { room = next; noteProjectAccess(); return readOnlyProject(); } };');
  let drawn = 0;
  const { note } = run(null, () => { drawn += 1; });
  assert.equal(note({ workspace: '/p', nativeResumeAvailable: true, nativeEditable: false }), true);
  assert.equal(note({ workspace: '/p', nativeResumeAvailable: false, nativeEditable: false }), true, '실행 중');
  assert.equal(note({ workspace: '/q', nativeResumeAvailable: false, nativeEditable: false }), false, '아직 모르는 프로젝트를 읽기 전용이라 하지 않는다');
  assert.equal(note({ workspace: '/old-host' }), false, '이 값을 주지 않는 서버');
  assert.equal(drawn, 1);
  assert.equal(note({ workspace: '/p', nativeResumeAvailable: true, nativeEditable: true }), false, '허용한 뒤에는 표시를 지운다');
  assert.equal(drawn, 2);
});

test('권한 항목을 누르면 그 권한만 저장한다', () => {
  const { items, saved } = menuFixture({ room: { workspace: '/p', autoReview: true } });
  items()[2].click();
  items()[3].click();
  items()[1].click();
  assert.deepEqual(saved, [{ allowTestShell: true }, { autoReview: false }, { fullAccess: true }]);
});

test('합의를 다시 해도 쓰던 글과 첨부는 입력창에 남고, 보내지 못한 까닭은 입력창에 보인다', async () => {
  for (const refusal of ['', '다른 실행이 진행 중입니다.']) {
    const sent = [], fields = { draft: { value: '이 부분도 봐 주세요' } };
    const scope = {
      room: { id: 'a', run: { id: 'r2' } }, folderProblem: () => '', opening: null, sending: false, savingComputerUse: false, composerTaskId: '', composerError: '', citationsUi: { getCitations: () => ['인용'] },
      $: id => (fields[id] ??= { value: '', textContent: '', hidden: true }), running: () => false, awaitingRun: () => false, composerRequest, roomCommands: () => [],
      composerExtras: { isUploading: () => false, getOutgoingAttachments: () => [{ name: '화면.png' }], hideMentionPopover() {}, clearAttachments() {} }, route: id => '/api/rooms/' + id, nameFromRequest: async () => {},
      draftScope: id => id, savedDraft: () => fields.draft.value, api: async (path, message) => { sent.push(message); if (refusal) throw Error(refusal); return { runId: 'r2' }; },
    };
    let done;
    const send = runPart(part('async function sendMessage(', '\n}\n'), scope);
    scope.sendMessage = options => { done = send(options); };
    handler('onRerunConsensus', scope)({ preset: 'review', text: '환불 기한을 정해 줘' });
    await done;
    assert.deepEqual([sent[0].text, sent[0].mode, sent[0].preset, sent[0].attachments], ['환불 기한을 정해 줘', 'consensus', 'review', undefined]);
    assert.equal(fields.draft.value, '이 부분도 봐 주세요');
    assert.equal(scope.composerError, refusal);
    assert.equal(fields['task-error'].textContent, '', '열려 있지 않은 창에 적지 않는다');
  }
});

// 호스트는 요청의 첫 글자를 명령으로, @이름을 받는 사람으로 읽는다. 인용한 줄은 읽지 않는다.
test('다른 화면이 넣는 글은 쓰던 글을 지우지 않고, 파일·도구·에이전트가 쓴 부분은 인용이다', async t => {
  const doc = fakeDocument();
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  const draft = Object.assign(doc.element('textarea', { id: 'draft' }), { setSelectionRange() {} });
  doc.body.append(draft, ...['code-file-viewer', 'code-file-head', 'code-diag-summary', 'code-diag-list'].map(id => doc.element('div', { id })), doc.element('button', { id: 'code-diag-btn' }));
  const scope = { ...format, $: doc.getElementById, room: null, composerTaskId: '', running: () => false };
  const filled = action => { draft.value = '쓰던 글\n'; action(); return draft.value; };
  const press = label => doc.querySelectorAll('button').find(item => item.textContent === label).click();
  const answers = {
    '/r/file': { path: '/ship @코덱.js', startLine: 1, endLine: 1, totalLines: 1, lines: [{ num: 1, text: '' }] },
    '/r/diagnostics': { tool: 'tsc', count: 1, diagnostics: [{ file: 'cart.js', line: 3, message: '첫 줄\n/ship --push' }] },
  };
  const code = createCodeController({
    $: doc.getElementById, node: doc.node, button: doc.button, route: () => '/r', getRoom: () => ({ id: 'a', workspace: '/p' }), isRunning: () => false, isSending: () => false,
    statusText() {}, api: async path => answers[path.split('?')[0]], onPrefillDraft: handler('onPrefillDraft', scope),
  });
  code.bind();
  await code.loadFile('cart.js');
  assert.equal(filled(() => press('질문하기')), '쓰던 글\n\n> /ship @코덱.js\n\n이 파일에 대해 질문: ');
  doc.getElementById('code-diag-btn').click();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(filled(() => press('수정 요청')), '쓰던 글\n\n> cart.js:3\n> 첫 줄\n> /ship --push\n\n이 오류를 고쳐 주세요.');
  assert.equal(filled(() => handler('onPrefillWork', scope)('구현해 주세요:\n1. 합계\n2. @코덱 할인')), '/work 구현해 주세요:\n\n> 1. 합계\n> 2. @코덱 할인\n\n쓰던 글');
  assert.equal(filled(() => handler('onPinLocation', scope)({ xPct: 12, yPct: 40, title: '첫 화면.png' })), '쓰던 글\n\n> 화면 위치 x=12%, y=40% · 첫 화면.png\n\n');
});

// '@'를 누르고 추천 목록의 첫 파일을 고른 뒤의 글입니다. 고를 것이 없으면 undefined입니다.
async function pickFile(name, before = '', after = '') {
  const doc = fakeDocument();
  globalThis.document = doc;
  try {
    const draft = Object.assign(doc.element('textarea', { id: 'draft' }), { value: before + '@' + after, selectionStart: before.length + 1, setSelectionRange() {} });
    doc.body.append(draft, doc.element('div', { id: 'mention-popover' }));
    const extras = createComposerExtras({
      $: doc.getElementById, node: doc.node, button: doc.button, people: {}, enabledAgentIds: () => [], getRoom: () => ({ id: 'a', workspace: '/p' }), getComposerTaskId: () => '',
      isRunning: () => false, isSending: () => false, route: () => '/r', api: async () => ({ files: [name] }), draftScope: () => 'a', keepDraft() {},
    });
    await extras.refreshMentionPopover();
    const [option] = doc.querySelectorAll('.mention-option');
    if (!option) return;
    assert.equal(option.querySelector('.mention-option-path').textContent, name);
    option.click();
    return draft.value;
  } finally { delete globalThis.document; }
}

test('@ 목록에서 고른 파일은 이름이 무엇이든 인용으로 들어가, 답할 에이전트나 기술을 고르지 않는다', async () => {
  assert.equal(await pickFile('src/cart.js', '이 파일 ', '\n봐 주세요'), '이 파일 `src/cart.js` \n봐 주세요');
  assert.equal(await pickFile('b.js', '`a.js` 와 '), '`a.js` 와 `b.js` ', '앞의 짝이 맞는 인용은 모양을 바꾸지 않는다');
  const names = ['안티', 'claude', '메모 @안티 정리.md', '안티,정리.md', '코덱:1.md', '(@클로).md', '$deploy.md', 'app/[id]/page.tsx', '`@안티.md', '@안티`', '``@안티``.md', "'@안티'.md"];
  for (const before of ['', '고쳐 주세요 ', '`a.js` 와 ', '`닫지 않은 글 ', '\\`닫지` 않은 글 ', '``두 겹 ` 글 ', "'닫지 않은 글 "]) {
    for (const name of names) {
      const text = await pickFile(name, before, '다음 글');
      const closes = mark => name.includes(mark) && before.replace('`a.js`', '').includes(mark);
      if (closes('`') || closes("'")) {
        assert.equal(text, undefined, '앞글의 `나 따옴표를 닫을 수 있는 이름은 권하지 않는다');
        continue;
      }
      assert.ok(text.includes(name), text);
      assert.deepEqual(recipients(text), [], text);
      assert.equal(directInput(text), directInput(await pickFile('x.md', before, '다음 글')), text);
    }
  }
  for (const name of ['줄\n@안티.md', '[인용] 글.md', '[터미널 출력: a].md']) assert.equal(await pickFile(name), undefined, '서버가 다르게 읽는 이름은 권하지 않는다');
});

test('전용 브라우저는 아는 방식과 아는 값만 든 요청에 쓴다', () => {
  const room = { id: 'r', workspace: '/work/shop', computerUse: true, nativeBrowserAvailable: true, nativeEditable: true };
  const work = { mode: 'work', text: '결제 화면을 확인해 주세요' };
  assert.equal(nativeBrowserRequest(room, { ...work, taskId: undefined, preset: undefined }), true, '값이 없는 칸은 없는 것과 같다');
  for (const extra of [{ taskId: 't' }, { worktree: '/copy' }, { retry: 'now' }, { write: false }, { scopeOfTomorrow: true }, { mode: 'auto' }, { mode: 'team' }, { mode: 'discuss' }, { mode: undefined }, { text: '/ship 배포' }, { text: ' ' }, { text: undefined }]) {
    assert.equal(nativeBrowserRequest(room, { ...work, ...extra }), false, JSON.stringify(extra));
  }
  for (const change of [{ computerUse: false }, { nativeBrowserAvailable: undefined }, { nativeEditable: false }, { workspace: '' }, { demo: true }]) {
    assert.equal(nativeBrowserRequest({ ...room, ...change }, work), false, JSON.stringify(change));
  }
  const allowed = (text, options) => composerRequest(text, { room, ...options }).allowComputer;
  assert.equal(allowed('화면을 확인해 주세요', { override: 'team' }), true);
  assert.equal(allowed('화면을 확인해 주세요', { override: 'swarm' }), false);
  assert.equal(allowed('/deploy 배포', { commands: [{ name: 'deploy' }] }), true, '프로젝트에 있는 명령');
  assert.equal(allowed('/audit 점검', { commands: [{ name: 'audit', builtIn: true }] }), false, '이 화면이 모르는 내장 명령');
});

// 바쁜 컴퓨터에서 중단을 빠르게 두 번 누르면 답이 오기 전에 요청이 또 나갔습니다.
test('중단은 답이 올 때까지 세션마다 한 번만 보내고, 거절당하면 다시 보낼 수 있다', async () => {
  const sent = [], answers = [];
  const scope = { id: 'r1', error: '' };
  const api = path => new Promise((resolve, reject) => { sent.push(path); answers.push({ resolve, reject }); });
  const stop = new Function('api', 'route', 'running', 'scope', `let composerError = ''; const renderComposer = () => { scope.error = composerError; };
    ${part('const stopsSent =', '\n}\n')} return stopMessage;`)(api, () => '/api/rooms/' + scope.id, () => true, scope);
  const first = stop();
  stop();
  assert.deepEqual(sent, ['/api/rooms/r1/stop']);
  scope.id = 'r2';
  stop();
  assert.deepEqual(sent.slice(1), ['/api/rooms/r2/stop'], '다른 세션은 따로 멈춘다');
  scope.id = 'r1';
  answers[0].reject(new Error('멈추지 못했습니다.'));
  await first;
  assert.equal(scope.error, '멈추지 못했습니다.');
  stop();
  assert.equal(sent.length, 3);
});
