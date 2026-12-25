// 작업 패널: 대화가 560px을 지킬 때만 옆에 놓이고, 아니면 대화 위로 나와 초점을 데려간다. 너비는 사용자마다 하나다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createDrawers, panelRoom, roomsDrawer, watchPanelPlace } from '../public/sidebar-ui.js';
import { snapInspectorWidth } from '../public/ui-format.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const read = file => readFileSync(new URL('../public/' + file, import.meta.url), 'utf8');
const html = read('index.html');
const css = read('styles.css').replace(/\/\*[\s\S]*?\*\//g, '');
const rule = selector => css.match(new RegExp('(?:^|\\n)' + selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + ' \\{([^}]*)\\}'))?.[1] || '';
const panel = html.slice(html.indexOf('<aside id="inspector"'), html.indexOf('</aside>', html.indexOf('<aside id="inspector"')));

test('패널은 대화에 560px이 남는 창에서만 옆에 놓이고, 화면 규칙과 스크립트가 같은 숫자를 쓴다', () => {
  assert.equal(panelRoom(1168, true), 360);
  assert.equal(panelRoom(920, false), 360);
  const layout = rule('.layout');
  assert.match(layout, /--sidebar-column: 248px;/);
  assert.match(layout, /--inspector-width: 400px;/, '처음 너비');
  assert.match(layout, /--panel-column: clamp\(360px, 100vw - var\(--sidebar-column\) - 560px, var\(--inspector-width\)\);/);
  assert.match(css, /\nbody\.sidebar-collapsed \.layout \{ --sidebar-column: 0px; \}/);
  assert.doesNotMatch(css, /@media \(max-width: (880|1180)px\) \{[^@]*--(inspector-width|panel-column|sidebar-column)/, '창 너비를 두 곳에서 정하지 않는다');
});

test('창이나 사이드바가 바뀌면 놓을 자리를 다시 정하고, 바뀐 때에만 알린다', () => {
  const doc = fakeDocument();
  globalThis.document = doc;
  const listeners = {};
  const drawer = { matches: false };
  globalThis.window = { innerWidth: 1440, matchMedia: query => (query === roomsDrawer ? drawer : null), addEventListener: (type, listener) => { listeners[type] = listener; } };
  let sidebarChanged;
  globalThis.MutationObserver = class { constructor(callback) { sidebarChanged = callback; } observe() {} };
  const seen = [];
  watchPanelPlace(over => seen.push(over));
  const over = () => doc.body.classList.contains('panel-over');
  assert.equal(over(), false);
  window.innerWidth = 1024;
  listeners.resize();
  assert.equal(over(), true, '1024px에서 사이드바가 열려 있으면 대화가 416px만 남는다');
  listeners.resize();
  doc.body.classList.add('sidebar-collapsed');
  sidebarChanged();
  assert.equal(over(), false, '사이드바를 접으면 다시 옆에 놓인다');
  // 목록이 서랍인 낮은 창에서는 목록이 자리를 차지하지 않습니다.
  doc.body.classList.remove('sidebar-collapsed');
  window.innerWidth = 930;
  drawer.matches = true;
  listeners.resize();
  assert.equal(over(), false);
  drawer.matches = false;
  listeners.resize();
  assert.equal(over(), true);
  assert.deepEqual(seen, [true, false, true]);
});

test('패널 너비는 사용자가 정한 하나이고, 창이 좁아져도 저장한 값을 바꾸지 않는다', () => {
  assert.doesNotMatch(css + read('app.js'), /inspector-preview-wide/, '탭에 따라 너비가 달라지지 않는다');
  assert.equal(snapInspectorWidth(752, panelRoom(1440, true)), 632, '1440px 창에서는 대화 560px을 남긴다');
  assert.equal(snapInspectorWidth(200, 900), 368);
  assert.equal(snapInspectorWidth(5000, 5000), 860);
  for (let px = 300; px < 900; px += 7) {
    const width = snapInspectorWidth(px, 860);
    assert.match(css, new RegExp(`body\\[data-inspector-w="${width}"\\] \\.layout \\{ --inspector-width: ${width}px; \\}`), px + 'px을 놓을 자리');
  }
});

test('너비 막대는 지금 보이는 너비와 이 창에서 정할 수 있는 범위를 말한다', () => {
  const app = read('app.js'), cut = from => app.slice(app.indexOf(from), app.indexOf('\n}\n', app.indexOf(from)) + 2);
  const values = ['aria-valuemin', 'aria-valuenow', 'aria-valuemax'];
  const told = (innerWidth, width, sidebar = true) => {
    const doc = fakeDocument();
    const resizer = doc.element('div', { id: 'inspector-resizer', 'aria-valuemin': '1', 'aria-valuenow': '2', 'aria-valuemax': '3' });
    doc.body.append(resizer, doc.element('aside', { id: 'inspector' }));
    doc.getElementById('inspector').box = { width };
    doc.body.classList.toggle('sidebar-collapsed', !sidebar);
    const scope = { $: doc.getElementById, document: doc, window: { innerWidth }, snapInspectorWidth, panelRoom };
    for (const name of ['panelSpace', 'dragWidth']) scope[name] = runPart(RegExp('\\nconst ' + name + ' = (.*);\\n').exec(app)[1], scope);
    runPart(cut('function tellInspectorWidth('), scope)();
    return values.map(name => Number(resizer.getAttribute(name)));
  };
  assert.deepEqual(told(1440, 400), [368, 400, 632]);
  assert.deepEqual(told(1440, 632), [368, 632, 632]);
  assert.deepEqual(told(1440, 400, false), [368, 400, 860], '사이드바를 접으면 더 넓힐 수 있다');
  assert.deepEqual(told(1200, 392), [368, 392, 392], '저장한 너비가 400px이어도 보이는 것은 392px이다');
  assert.deepEqual(told(1168, 360), [360, 360, 360]);
  assert.deepEqual(told(1440, 0), [1, 2, 3], '접어 둔 패널의 너비는 재지 않는다');
  assert.match(app, /const inspectorSizes = new ResizeObserver\(tellInspectorWidth\);\n\s*for \(const part of \[\$\('inspector'\), \$\('main'\)\]\) inspectorSizes\.observe\(part\);/, '패널이나 대화의 폭이 바뀔 때마다 다시 말한다');
});

function page() {
  const doc = fakeDocument();
  globalThis.document = doc;
  const add = (tag, id, parent = doc.body, props = {}) => { const item = Object.assign(doc.createElement(tag), { id }, props); parent.append(item); return item; };
  const main = add('main', 'main');
  const opener = add('button', 'header-more-trigger', main);
  const sidebar = add('aside', 'room-sidebar');
  add('button', 'open-create', sidebar);
  const rooms = add('nav', 'rooms', sidebar);
  const current = add('button', 'current-room', rooms);
  current.setAttribute('aria-current', 'page');
  const inspector = add('aside', 'inspector');
  const tab = add('button', 'tab', inspector);
  tab.setAttribute('role', 'tab');
  tab.setAttribute('aria-selected', 'true');
  const cover = add('button', 'close-panels', doc.body, { hidden: true });
  const returned = [];
  const drawers = createDrawers({ $: doc.getElementById, returnFocus: item => { returned.push(item); item.focus(); }, onChange() {} });
  return { doc, main, opener, sidebar, current, inspector, tab, cover, drawers, returned };
}

test('좁은 창의 서랍은 초점을 데려가고, 가려진 화면은 누를 수 없으며, 닫으면 연 단추로 돌아간다', () => {
  const { doc, main, opener, sidebar, current, inspector, tab, cover, drawers, returned } = page();
  opener.focus();
  drawers.open('inspector');
  assert.equal(doc.activeElement, tab, '고른 탭에서 시작한다');
  assert.deepEqual([main.inert, sidebar.inert, inspector.inert], [true, true, false]);
  assert.equal(cover.hidden, false);
  assert.equal(cover.getAttribute('aria-label'), '작업 패널 닫기');
  assert.equal(cover.closest('main'), null, '가림막은 inert 밖에 있다');
  drawers.close();
  assert.deepEqual([main.inert, sidebar.inert, inspector.inert], [false, false, false]);
  assert.equal(cover.hidden, true);
  assert.deepEqual(returned, [opener]);

  opener.focus();
  drawers.open('rooms');
  assert.equal(doc.activeElement, current, '지금 세션에서 시작한다');
  assert.equal(cover.getAttribute('aria-label'), '세션 목록 닫기');
  drawers.open('inspector');
  assert.equal(drawers.current(), 'inspector');
  drawers.close();
  assert.equal(returned.length, 2);
  assert.equal(returned[1], opener, '서랍을 바꿔 열어도 처음 연 단추를 기억한다');
  drawers.close();
  assert.equal(returned.length, 2, '열린 서랍이 없으면 초점을 건드리지 않는다');
});

// 창을 돌릴 때 듣는 세 곳(목록이 서랍인가, 패널을 옆에 놓을 수 있나, 620px 이하인가)만 app.js에서 가져와 돌립니다.
function turning() {
  const at = page(), app = read('app.js'), turned = {}, asked = [];
  const cut = (from, to) => app.slice(app.indexOf(from), app.indexOf(to, app.indexOf(from)));
  at.doc.body.append(...['toggle-rooms', 'toggle-inspector'].map(id => at.doc.element('button', { id })));
  const media = name => ({ matches: true, addEventListener: (type, listener) => { turned[name] = listener; } });
  const scope = {
    $: at.doc.getElementById, drawers: at.drawers, roomsDrawer, matchMedia: () => media('list'), narrowScreen: media('narrow'), renderComposer() {}, syncInspectorToggle() {},
    document: { querySelectorAll: () => [], get activeElement() { return at.doc.activeElement; } },
    watchPanelPlace: listener => { turned.place = listener; }, setInspectorOpen: open => asked.push(open),
  };
  for (const [from, to] of [['const listDrawer = ', '\nwatchKeyboard();'], ['watchPanelPlace(over => {', '\nsyncInspectorToggle();'], ["narrowScreen.addEventListener('change', ", '\n// 목록은 고르면']]) runPart('(() => {' + cut(from, to) + '\n})()', scope);
  return { ...at, turned, asked };
}

test('휴대폰을 돌려도 앞뒤가 모두 서랍이면 연 채로 두고 초점도 그대로다', t => {
  t.after(() => { delete globalThis.document; });
  const { doc, drawers, sidebar, tab, turned, asked, returned } = turning();
  const row = doc.element('button', { id: 'other-room' });
  sidebar.append(row);
  drawers.open('rooms');
  row.focus();
  // 390px에서 844px로, 다시 390px로. 932px인 휴대폰에서는 패널의 자리도 함께 바뀝니다.
  for (const turn of [() => turned.narrow(), () => turned.place(false), () => turned.place(true)]) {
    turn();
    assert.deepEqual([drawers.current(), doc.activeElement, returned.length], ['rooms', row, 0]);
  }
  turned.list();
  assert.equal(drawers.current(), '', '목록이 제자리로 돌아가면 서랍을 닫는다');

  drawers.open('inspector');
  for (const turn of [() => turned.narrow(), () => turned.list()]) {
    turn();
    assert.deepEqual([drawers.current(), doc.activeElement], ['inspector', tab], '변경 보기도 그대로다');
  }
  turned.place(false);
  assert.deepEqual([drawers.current(), asked], ['', [true]], '대화 옆에 놓이면 서랍이 아니라 옆의 패널로 열려 있다');
});

test('패널에는 닫기 단추가 있고, 탭과 내용이 이어져 있다', () => {
  assert.match(panel, /<button type="button" class="icon-button" id="close-inspector" data-press="leave" aria-label="작업 패널 닫기">/);
  assert.ok(panel.indexOf('id="close-inspector"') < panel.indexOf('class="studio-pane"'), '내용을 다 지나지 않아도 닫을 수 있다');
  const tabs = [...panel.matchAll(/<button[^>]*role="tab"[^>]*>/g)].map(([tag]) => tag);
  assert.equal(tabs.length, 5);
  for (const tag of tabs) {
    const id = tag.match(/ id="([^"]+)"/)[1], pane = tag.match(/ aria-controls="([^"]+)"/)[1];
    assert.match(panel, new RegExp(`id="${pane}" role="tabpanel" aria-labelledby="${id}"`), pane);
    assert.equal(/tabindex="-1"/.test(tag), !/aria-selected="true"/.test(tag), id + ': Tab으로는 고른 탭에만 들어간다');
  }
});

test('코드 탭의 파일과 검색 결과는 상자 없이 한 줄씩이고 패널보다 넓어지지 않는다', () => {
  assert.match(rule('.code-diag-list, .code-symbol-results, .code-tree-list, .code-daemons-list'), /grid-template-columns: minmax\(0, 1fr\);/);
  const entry = rule('.code-match-btn, .code-entry');
  assert.match(entry, /min-height: var\(--hit-h\);/);
  assert.match(entry, /border: 0;/);
});
