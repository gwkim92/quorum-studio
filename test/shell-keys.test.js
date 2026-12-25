// 키보드만으로 세션을 고르고, 대화를 읽고, 이어 쓸 수 있는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { renderDiffRail, syncActiveDiffRailDot } from '../public/diff-rail-ui.js';
import { createMessageKeys, keepFocus } from '../public/sidebar-ui.js';
import { attachInlineTitleEdit } from '../public/uistacks-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const source = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');
const html = source('index.html'), app = source('app.js');
const css = source('styles.css').replace(/\/\*[\s\S]*?\*\//g, '');
const cut = (from, to) => app.slice(app.indexOf(from), app.indexOf(to, app.indexOf(from)));

// 화면을 바꾼 뒤 MutationObserver가 부르는 것과 같습니다.
function observed(t) {
  const watchers = new Set();
  const before = globalThis.MutationObserver;
  globalThis.MutationObserver = class {
    constructor(callback) { this.callback = callback; }
    observe() { watchers.add(this); }
    disconnect() { watchers.delete(this); }
  };
  t.after(() => { globalThis.MutationObserver = before; });
  return { changed: (...addedNodes) => { for (const watcher of [...watchers]) watcher.callback([{ addedNodes }], watcher); }, count: () => watchers.size };
}

function conversation(t, count = 3) {
  const doc = fakeDocument();
  globalThis.document = doc;
  const watch = observed(t);
  const add = (parent, tag, props = {}) => { const item = Object.assign(doc.createElement(tag), props); parent.append(item); return item; };
  const scroll = add(doc.body, 'div', { id: 'scroll', box: { top: 0, bottom: 600, height: 600 } });
  const list = add(scroll, 'div', { id: 'messages' });
  const message = (parent, id, { height = 100, top = 0 } = {}) => {
    const item = doc.createElement('article');
    Object.assign(item, { className: 'message', box: { top, bottom: top + height, height } });
    item.dataset.id = id;
    add(item, 'button', { id: 'copy-' + id });
    const link = add(item, 'a', { id: 'link-' + id });
    link.setAttribute('href', 'https://example.com');
    parent.append(item);
    return item;
  };
  add(list, 'div', { className: 'day-divider' });
  const messages = Array.from({ length: count }, (_, index) => message(list, 'm' + index, { top: index * 100 }));
  const draft = add(doc.body, 'textarea', { id: 'draft' });
  createMessageKeys({ list, scroll, leave: () => draft.focus() });
  const stops = () => list.querySelectorAll('[data-id], button, a, summary').filter(item => item.tabIndex >= 0 && item.checkVisibility()).map(item => item.id || item.dataset.id || item.tagName);
  const focus = item => { item.focus(); item.dispatch('focusin'); };
  const press = key => { const event = doc.activeElement.dispatch('keydown', { key }); if (list.contains(doc.activeElement)) doc.activeElement.dispatch('focusin'); return event; };
  return { doc, list, scroll, messages, message, draft, stops, focus, press, watch, add };
}

test('대화는 Tab 정거장 하나이고, 서 있는 메시지의 단추와 링크만 Tab으로 간다', t => {
  const { stops, focus, press, messages, doc, draft } = conversation(t, 100);
  assert.deepEqual(stops(), ['m99', 'copy-m99', 'link-m99'], '처음에는 가장 새 메시지에 선다');
  focus(messages[99]);
  press('ArrowUp');
  assert.equal(doc.activeElement, messages[98]);
  assert.deepEqual(stops(), ['m98', 'copy-m98', 'link-m98']);
  press('Home');
  assert.equal(doc.activeElement, messages[0]);
  press('End');
  assert.equal(doc.activeElement, messages[99]);
  press('Escape');
  assert.equal(doc.activeElement, draft, 'Esc는 입력칸으로 나간다');
});

test('새 메시지가 오면 다음 Tab은 그 메시지로 가고, 읽는 중이면 자리를 지킨다', t => {
  const { list, message, messages, focus, stops, watch, draft } = conversation(t);
  watch.changed(message(list, 'new'));
  assert.deepEqual(stops(), ['new', 'copy-new', 'link-new']);
  focus(messages[1]);
  watch.changed(message(list, 'newer'));
  assert.deepEqual(stops(), ['m1', 'copy-m1', 'link-m1'], '읽던 메시지에서 밀려나지 않는다');
  focus(draft);
  watch.changed(message(list, 'last'));
  assert.deepEqual(stops(), ['last', 'copy-last', 'link-last']);
});

test('그려진 뒤에 넘쳐서 초점을 받게 된 표도 서 있는 메시지의 것만 Tab으로 간다', t => {
  const { messages, focus, add } = conversation(t);
  const [old, now] = [messages[0], messages[2]].map(message => add(message, 'div', { className: 'markdown-table' }));
  for (const table of [old, now]) { table.setAttribute('tabindex', '0'); table.dispatch('reachchange'); }
  assert.deepEqual([old, now].map(table => table.getAttribute('tabindex')), ['-1', '0']);
  focus(messages[0]);
  assert.deepEqual([old, now].map(table => table.getAttribute('tabindex')), ['0', '-1']);
});

test('화면보다 긴 메시지는 끝까지 읽은 뒤에 다음으로 넘어간다', t => {
  const { messages, focus, press, doc } = conversation(t);
  messages[1].box = { top: 100, bottom: 2000, height: 1900 };
  focus(messages[1]);
  assert.equal(press('ArrowDown').defaultPrevented, false, '아래가 남아 있으면 브라우저가 화면을 굴린다');
  assert.equal(doc.activeElement, messages[1]);
  messages[1].box = { top: -1400, bottom: 500, height: 1900 };
  assert.equal(press('ArrowDown').defaultPrevented, true);
  assert.equal(doc.activeElement, messages[2]);
});

test('접은 의견 묶음은 한 줄로 서고, 펼치면 그 안의 메시지로도 간다', t => {
  const { doc, list, message, messages, focus, press, add, watch } = conversation(t, 1);
  const group = add(list, 'details');
  const summary = add(group, 'summary');
  message(add(group, 'div'), 'inner');
  watch.changed(group);
  focus(messages[0]);
  press('ArrowDown');
  assert.equal(doc.activeElement, summary, '묶음에서는 펼치는 줄이 초점을 받아 Enter로 바로 펼친다');
  press('ArrowDown');
  assert.equal(doc.activeElement, summary);
  group.open = true;
  press('ArrowDown');
  assert.equal(doc.activeElement.dataset.id, 'inner');
});

test('단추 안에서는 화살표가 메시지를 넘기지 않고, 원래 tabindex는 돌려놓는다', t => {
  const { doc, messages, focus, press, stops, watch, add } = conversation(t);
  const scrollable = add(messages[2], 'pre');
  scrollable.tabIndex = 0;
  watch.changed(scrollable);
  assert.deepEqual(stops(), ['m2', 'copy-m2', 'link-m2']);
  focus(doc.getElementById('copy-m2'));
  assert.equal(press('ArrowUp').defaultPrevented, false);
  focus(messages[1]);
  assert.equal(scrollable.getAttribute('tabindex'), '-1');
  focus(messages[2]);
  assert.equal(scrollable.getAttribute('tabindex'), '0');
  assert.equal(doc.getElementById('copy-m2').hasAttribute('tabindex'), false);
});

test('요청 위치를 알리는 점들도 Tab 정거장 하나이고, 누를 자리는 24px이다', () => {
  const doc = fakeDocument();
  globalThis.document = doc;
  const container = doc.createElement('nav');
  doc.body.append(container);
  const messages = Array.from({ length: 30 }, (_, index) => ({ id: 'u' + index, author: 'user', text: '요청 ' + index, at: '2026-01-01T00:00:00Z' }));
  renderDiffRail({ container, room: { id: 'r', messages, history: [] }, node: doc.node });
  const dots = container.querySelectorAll('.diff-rail-dot');
  assert.equal(dots.length, 30);
  assert.deepEqual(dots.map(dot => dot.tabIndex).filter(index => index === 0).length, 1);
  dots[29].focus();
  dots[29].dispatch('keydown', { key: 'ArrowUp' });
  assert.equal(doc.activeElement, dots[28]);
  const feed = doc.createElement('div');
  globalThis.CSS ??= { escape: value => value };
  syncActiveDiffRailDot(container, { scrollTop: 0, clientHeight: 100 }, feed);
  assert.equal(dots.filter(dot => dot.tabIndex === 0).length, 1);
  assert.match(css, /\.diff-rail-item \{[^}]*flex: 0 1 24px;/);
  assert.match(css, /\.diff-rail-dot \{[^}]*width: 24px;/);
});

test('요청 위치를 알리는 점은 요청이 다섯 개일 때부터 나오고, 커밋하지 않은 변경은 요청으로 세지 않는다', () => {
  const doc = fakeDocument();
  globalThis.document = doc;
  const container = doc.createElement('nav');
  const gitInfo = { isGit: true, branch: 'main', changedCount: 1, files: ['a.js'] };
  const dots = count => {
    const messages = Array.from({ length: count }, (_, index) => ({ id: 'u' + index, author: 'user', text: '요청 ' + index }));
    renderDiffRail({ container, room: { id: 'r', messages, history: [] }, gitInfo, node: doc.node });
    return container.hidden ? 0 : container.querySelectorAll('.diff-rail-dot').length;
  };
  assert.deepEqual([4, 5, 4].map(dots), [0, 6, 0]);
});

function page(t) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const doc = fakeDocument();
  globalThis.document = doc;
  const watch = observed(t);
  const add = (parent, tag, props = {}) => { const item = Object.assign(doc.createElement(tag), props); parent.append(item); return item; };
  const card = add(doc.body, 'div'), retry = add(card, 'button'), draft = add(doc.body, 'textarea');
  const asked = [];
  keepFocus(around => { asked.push(around); return draft; });
  // 브라우저는 초점이 있던 요소가 사라지면 focusout을 보낸 뒤 문서로 초점을 옮깁니다.
  const lose = item => { doc.activeElement = doc.body; for (const listener of doc.listeners.focusout) listener({ target: item, relatedTarget: null }); };
  return { doc, watch, card, retry, draft, asked, lose, wait: () => t.mock.timers.tick(1) };
}

test('누른 단추가 다시 그려지며 사라지면 초점을 이어서 쓸 자리로 옮긴다', t => {
  const { doc, card, retry, draft, asked, lose, wait } = page(t);
  retry.focus();
  lose(retry);
  card.replaceChildren();
  wait();
  assert.equal(doc.activeElement, draft);
  assert.equal(asked[0][1], card, '사라지기 전에 어디에 있었는지 알려 준다');
});

test('요청하는 동안 꺼진 단추는 기다렸다가, 다시 켜지면 그 단추로 돌아간다', t => {
  const { doc, watch, retry, draft, lose, wait } = page(t);
  retry.focus();
  retry.disabled = true;
  lose(retry);
  wait();
  assert.equal(doc.activeElement, doc.body);
  retry.disabled = false;
  watch.changed();
  assert.equal(doc.activeElement, retry);
  assert.equal(watch.count(), 0, '끝나면 지켜보기를 멈춘다');
  retry.disabled = true;
  lose(retry);
  wait();
  retry.remove();
  watch.changed();
  assert.equal(doc.activeElement, draft);
});

test('답이 바로 와서 단추가 꺼지자마자 다시 켜져도 그 단추로 돌아간다', t => {
  const { doc, watch, retry, lose, wait } = page(t);
  retry.focus();
  retry.disabled = true;
  lose(retry);
  retry.disabled = false;
  wait();
  assert.equal(doc.activeElement, retry);
  assert.equal(watch.count(), 0);
});

// 팀 탭의 카드를 그린다. room이 바뀌면 다시 그린다.
function teamTab(room) {
  const doc = fakeDocument();
  globalThis.document = doc;
  globalThis.CSS ??= { escape: value => value };
  const list = doc.element('ul', { id: 'members' });
  doc.body.append(list);
  const scope = {
    room, sending: false, links: [], agentIds: ['anti', 'claude', 'codex'], people: { anti: { name: '안티' }, claude: { name: '클로' }, codex: { name: '코덱' } },
    $: id => (id === 'members' ? list : null), document: doc, node: doc.node, button: doc.button, running: () => false, byId: () => undefined,
    enabledAgentIds: () => scope.room.enabledAgents, agentRoleOf: id => scope.room.agentRoles?.[id] || '', connectionLabel: () => scope.room.state || '연결됨',
    memberOpen: new Set(['anti']), memberModelCustom: new Set(), memberModelFeedback: {}, effortLabels: {}, ROLE_PRESETS: ['구현 · 백엔드', '리서치 · 분석'], quotaRejoined: new Map(),
    isAgentQuotaLimited: () => false, isAgentRejoined: () => false, roomModel: () => null, hasSharedSession: () => false, modelText: () => '모델', selectedEffort: () => '', contextSummary: () => null,
    agentModelOptions: () => [], agentEffortOptions: () => ['high'], effortModel: () => null, avatar: () => doc.node('span', 'avatar'), statusText: (element, text) => { element.textContent = text; },
    stateWords: { disabled: /const stateWords = \{[^}]*disabled: '([^']+)'/.exec(app)[1] },
  };
  const draw = runPart(cut('function renderMembers(', '\n}\n') + '\n}', scope);
  draw();
  const card = () => list.querySelector('.member-card[data-agent="anti"]');
  const nameOf = item => item.getAttribute('aria-label') || item.textContent;
  const find = name => { const all = card().querySelectorAll('button, input, select, summary'); return all.find(item => nameOf(item) === name) || all.find(item => nameOf(item).includes(name)); };
  return { doc, find, state: () => card().querySelector('.member-state'), redraw(next) { Object.assign(scope.room, next); draw(); } };
}

test('팀 탭은 다시 그려도 초점이 있던 단추와 쓰던 글이 그대로다', t => {
  t.after(() => { delete globalThis.document; });
  const tab = teamTab({ enabledAgents: ['anti', 'claude', 'codex'] });
  for (const [name, next] of [
    ['참여', { enabledAgents: ['claude', 'codex'] }], ['참여', { enabledAgents: ['anti', 'claude', 'codex'] }],
    ['멘션', { state: '로그인 필요' }], ['우선 모델', { agentRoles: { anti: '구현 · 백엔드' } }], ['리서치 · 분석', { agentRoles: { anti: '리서치 · 분석' } }], ['컨텍스트 보기', { state: '연결됨' }],
  ]) {
    const before = tab.find(name);
    before.focus();
    tab.redraw(next);
    assert.ok(tab.find(name) !== before, name + ': 다시 그렸다');
    assert.ok(tab.doc.activeElement === tab.find(name), name);
  }
  tab.find('세션 역할').focus();
  tab.find('세션 역할').value = '문서 정리';
  tab.redraw({ state: '확인 중' });
  assert.ok(tab.doc.activeElement === tab.find('세션 역할'));
  assert.equal(tab.find('세션 역할').value, '문서 정리');
});

test('꺼 둔 에이전트는 어디서나 제외라고 적고, 상태 점은 할 일이 있을 때만 주황, 일하는 동안만 초록이다', t => {
  t.after(() => { delete globalThis.document; });
  const tab = teamTab({ enabledAgents: ['claude', 'codex'], state: '로그인 필요' });
  assert.equal(tab.state().textContent, '제외', '꺼 둔 에이전트의 로그인은 할 일이 아니다');
  assert.equal(tab.state().className, 'member-state');
  tab.redraw({ enabledAgents: ['anti', 'claude', 'codex'] });
  assert.deepEqual([tab.state().textContent, tab.state().className], ['로그인 필요', 'member-state inactive']);
  tab.redraw({ state: '연결됨' });
  assert.deepEqual([tab.state().textContent, tab.state().className], ['연결됨', 'member-state']);
  assert.doesNotMatch(app, /'비활성'|'제외됨'/, '같은 상태의 이름은 하나다');
  assert.match(css, /\n\.state-dot \{[^}]*background: var\(--muted\); \}/);
  assert.match(css, /\n\.member-state\.active \.state-dot \{ background: var\(--accent\);/);
  assert.match(css, /\n\.member-state\.inactive \.state-dot \{ background: var\(--amber\); \}/);
});

test('팀 탭의 권한은 실행 중에 끌 수만 있고, 저장하지 못하면 체크 상자가 실제 권한으로 돌아온다', async t => {
  t.after(() => { delete globalThis.document; });
  const doc = fakeDocument(), sent = [];
  globalThis.document = doc;
  for (const id of ['members', 'team-shell-wrap', 'team-allow-shell', 'team-full-access-wrap', 'team-full-access']) doc.body.append(doc.element('div', { id }));
  const scope = {
    room: { id: 'r1', name: '결제', workspace: '/p', allowTestShell: true, fullAccess: false }, sending: false, studioPage: false, composerError: '',
    $: doc.getElementById, document: doc, window: { quorumNativeClassic: true }, enabledAgentIds: () => ['claude'], agentIds: [], memberModelCustom: new Set(), memberOpen: new Set(), running: () => true, nativeAccessHint: '작업이 끝난 뒤',
    confirmNativeAccess: () => true, route: id => '/api/rooms/' + id, api: async (path, body) => { sent.push(body); throw Error('실행이 끝난 뒤 다시 시도하세요.'); },
  };
  for (const name of ['nativeAccessLocked', 'canLowerAccess']) scope[name] = runPart(cut('const ' + name + ' = ', ';\n').replace('const ' + name + ' = ', ''), scope);
  scope.renderMembers = runPart(cut('function renderMembers(', '\n}\n') + '\n}', scope);
  const save = runPart(cut('async function saveRoomSettings(', '\n}\n') + '\n}', scope);
  scope.renderMembers();
  const tests = doc.getElementById('team-allow-shell'), full = doc.getElementById('team-full-access');
  assert.deepEqual([tests.checked, tests.disabled, tests.title], [true, false, '']);
  assert.deepEqual([full.checked, full.disabled, full.title], [false, true, '작업이 끝난 뒤'], '꺼 둔 권한은 실행이 끝나야 켤 수 있다');
  tests.checked = false;
  assert.equal((await save({ allowTestShell: false })).ok, false);
  assert.equal(sent[0].allowTestShell, false);
  assert.equal(tests.checked, true, '끄지 못한 권한을 꺼진 것처럼 보이지 않는다');
  assert.equal(scope.composerError, '실행이 끝난 뒤 다시 시도하세요.');
  scope.studioPage = true;
  scope.renderMembers();
  assert.equal(tests.disabled, true, '연결한 기기에서는 바꿀 수 없다');
});

test('⋯ 목록에서 편집 허용 방법을 열면 초점은 그 목록을 연 단추로 돌아간다', () => {
  const doc = fakeDocument(), steps = [];
  const add = id => { const item = doc.element('button', { id }); doc.body.append(item); return item; };
  const trigger = add('header-more-trigger'), list = add('header-more'), help = add('project-access'), item = add('open-project-access');
  // 브라우저는 목록이 닫히면 그 안에 있던 초점을 거둔다.
  list.hidePopover = () => { steps.push('목록을 닫음'); doc.activeElement = doc.body; };
  help.showPopover = ({ source }) => { if (steps.at(-1) !== '목록을 닫음') doc.activeElement = doc.body; steps.push(source.id); };
  runPart('(' + cut("$('open-project-access').onclick = ", '\n// ').trim().replace(/;$/, '') + ')', { $: doc.getElementById });
  item.focus();
  item.onclick();
  assert.equal(doc.activeElement, trigger);
  assert.equal(steps.at(-1), 'header-more-trigger', '설명은 ⋯ 단추에 붙여 연다');
});

test('사용자가 빈 곳을 누르거나 다른 곳으로 옮긴 초점은 되돌리지 않는다', t => {
  const { doc, retry, lose, wait, asked } = page(t);
  retry.focus();
  lose(retry);
  wait();
  assert.equal(doc.activeElement, doc.body);
  assert.deepEqual(asked, []);
});

test('제목은 h1로 남고 그 안의 단추로 이름을 바꾸며, 끝나면 초점이 그 단추로 돌아온다', async () => {
  assert.match(html, /<h1><button[^>]*id="room-title"[^>]*>/);
  const doc = fakeDocument();
  globalThis.document = doc;
  const heading = doc.createElement('h1'), title = Object.assign(doc.createElement('button'), { id: 'room-title' });
  title.textContent = '이전 이름';
  heading.append(title);
  doc.body.append(heading);
  const saved = [];
  let allowed = true;
  const edit = attachInlineTitleEdit({ titleEl: title, canEdit: () => allowed, getCurrentName: () => title.textContent, onSave: async name => { saved.push(name); } });
  title.click();
  const input = heading.querySelector('input');
  assert.equal(doc.activeElement, input);
  assert.equal(input.maxLength, 48, '서버가 받는 길이까지만 적는다');
  input.dispatch('keydown', { key: 'Enter', isComposing: true });
  assert.ok(heading.querySelector('input'), '한글 조합을 끝내는 Enter로 저장하지 않는다');
  input.dispatch('keydown', { key: 'Escape' });
  assert.equal(doc.activeElement, title);
  title.click();
  heading.querySelector('input').value = '새 이름';
  heading.querySelector('input').dispatch('keydown', { key: 'Enter' });
  assert.deepEqual(saved, ['새 이름']);
  assert.equal(doc.activeElement, title);
  allowed = false;
  edit.sync();
  assert.equal(title.disabled, true);
});

test('사용자가 고른 세션은 입력칸에서 시작하고, 처음 열 때와 터치 화면·열린 창에서는 두지 않는다', () => {
  const select = cut('async function selectRoom(', '\n}\n');
  assert.match(select, /const starting = !room;/);
  assert.match(select, /else if \(!starting && [^\n]*\) startWriting\(\);/);
  // 새로 만든 세션도 같은 길로 시작한다.
  const created = cut('async function startSession(', '\n}\n');
  assert.match(created, /\n  startWriting\(\);\s*$/);
  const writing = cut('function startWriting(', '\n}\n');
  assert.match(writing, /touchScreen\.matches/);
  assert.match(writing, /dialog\[open\]/);
});

test('첫 Tab은 메시지 입력으로 바로 가는 링크다', () => {
  const body = html.slice(html.indexOf('<body'));
  assert.equal(body.match(/<(?:a|button)[^>]*>[^<]*/)[0].replace(/<[^>]*>/, ''), '메시지 입력으로 이동');
  assert.match(css, /\.skip-link:not\(:focus\)/);
});

// 초점 테두리는 요소 밖 4px까지 그려지므로, 넘치는 것을 자르는 상자 안에서는 그만큼 비우거나 안쪽에 그린다.
test('목록과 카드가 초점 테두리를 자르지 않고, 창 아래에 붙은 단추 줄이 초점을 가리지 않는다', () => {
  const rule = selector => css.match(new RegExp('(?:^|\\n)' + selector.replace(/[#.*+?^${}()|[\]\\]/g, '\\$&') + ' \\{([^}]*)\\}'))?.[1] || '';
  assert.match(rule('#rooms button:focus-visible'), /outline-offset: -2px;/, '세션 줄은 목록의 폭을 다 쓴다');
  assert.doesNotMatch(rule('.member-card'), /overflow/);
  assert.match(rule('.member-list, .task-list'), /grid-template-columns: minmax\(0, 1fr\);/, '카드는 패널보다 넓어지지 않는다');
  for (const scroller of ['.dialog-content', '.studio-pane', '.settings-pane']) assert.match(rule(scroller), /scroll-padding-block: 8px;/, scroller);
  assert.match(rule('.dialog-content:has(> .dialog-actions:last-child)'), /scroll-padding-bottom: 72px;/);
});

test('움직임 줄이기를 켜면 모든 움직임이 멈춘다', () => {
  assert.match(css, /@media \(prefers-reduced-motion: reduce\) \{\s*\*, \*::before, \*::after \{[^}]*animation-iteration-count: 1 !important;/);
  for (const name of ['app.js', 'composer-extras.js', 'sidebar-ui.js', 'terminal-drawer-ui.js', 'orca-tools-ui.js']) assert.doesNotMatch(source(name), /behavior: 'smooth'/, name);
});

test('화면을 확대해 창이 낮아져도 입력칸이 잘리지 않는다', () => {
  const layout = css.match(/(?:^|\n)\.layout \{([^}]*)\}/)[1];
  assert.match(layout, /height: 100dvh;/);
  assert.doesNotMatch(layout, /min-height/);
});

test('탭 목록은 역할·선택·묶음이 이어져 있고, 추천 목록은 열린 동안 콤보 상자다', () => {
  for (const [, list] of html.matchAll(/role="tablist"[^>]*>([\s\S]*?)<\/div>/g)) {
    for (const [tab] of list.matchAll(/<button[^>]*>/g)) {
      assert.match(tab, /role="tab"/);
      assert.match(tab, /aria-selected="(?:true|false)"/);
      const pane = tab.match(/aria-controls="([^"]+)"/)?.[1];
      assert.match(html, new RegExp(`id="${pane}"[^>]*role="tabpanel"|role="tabpanel"[^>]*id="${pane}"`), pane);
    }
  }
  const extras = source('composer-extras.js');
  const hide = extras.slice(extras.indexOf('function hideMentionPopover('), extras.indexOf('function applyMentionSelection('));
  assert.match(extras, /setAttribute\('role', 'combobox'\)/);
  assert.match(hide, /'role', 'aria-expanded', 'aria-activedescendant'/, '닫으면 다시 여러 줄 입력칸으로 읽힌다');
});

test('이름표 없는 입력칸이 없다', () => {
  const labelled = html.replace(/<label[^>]*>[\s\S]*?<\/label>/g, '');
  const fors = new Set([...html.matchAll(/<label[^>]*for="([^"]+)"/g)].map(match => match[1]));
  for (const [field] of labelled.matchAll(/<(?:input|textarea|select)\b[^>]*>/g)) {
    if (/type="(?:hidden|file)"/.test(field)) continue;
    const id = field.match(/\bid="([^"]+)"/)?.[1];
    assert.ok(/aria-label(?:ledby)?=|data-i18n-aria=/.test(field) || fors.has(id), field.slice(0, 120));
  }
});
