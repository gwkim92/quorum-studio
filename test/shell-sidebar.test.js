// 사이드바 목록이 상태를 한 가지 낱말표로 보이고, 다시 그려져도 누르던 줄을 잃지 않는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createSidebarController } from '../public/sidebar-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
const rule = selector => css.match(new RegExp('(?:^|\\n)' + selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + ' \\{([^}]*)\\}'))?.[1] || '';
const sidebarHtml = html.slice(html.indexOf('<aside class="sidebar"'), html.indexOf('</aside>'));

function sidebar(rooms, { open = '', readOnly = [] } = {}) {
  const doc = fakeDocument();
  globalThis.document = doc;
  globalThis.CSS = { escape: value => value };
  for (const [tag, id] of [['nav', 'rooms'], ['button', 'needs-you-filter']]) doc.body.append(Object.assign(doc.createElement(tag), { id }));
  const state = { rooms, open, opened: [] };
  const collapsed = new Set();
  const controller = createSidebarController({
    $: doc.getElementById, node: doc.node, button: doc.button, openModal: dialog => dialog.showModal(), t: key => key,
    pathBase: path => path.split('/').at(-1), relativeAge: at => (at ? '3시간 전' : ''), agentIds: ['codex', 'claude', 'anti'],
    collapsedProjects: collapsed, saveCollapsedProjects() {}, projectKeyForRoom: room => room.workspace || '__general__',
    getRooms: () => state.rooms, getRoom: () => state.rooms.find(room => room.id === state.open), selectRoom: (...args) => state.opened.push(...args),
    isReadOnlyProject: workspace => readOnly.includes(workspace),
  });
  controller.renderRooms();
  const row = id => doc.querySelector('[data-room-id="' + id + '"]');
  const shown = () => doc.getElementById('rooms').querySelectorAll('.room-link').map(link => link.dataset.roomId);
  return { doc, state, controller, collapsed, row, shown, filter: doc.getElementById('needs-you-filter') };
}

const at = hour => `2026-12-20T${String(hour).padStart(2, '0')}:00:00Z`;
const room = (id, more = {}) => ({ id, name: '세션 ' + id, workspace: '/work/shop', updatedAt: at(1), ...more });

test('한 줄의 그림과 색은 실행 상태 낱말표를 따르고, 실패를 대기로 그리지 않는다', () => {
  const { row } = sidebar([
    room('failed', { status: 'error' }),
    room('running', { status: 'running' }),
    room('approval', { status: 'running', attention: 'approval' }),
    room('partial', { status: 'partial' }),
    room('done', { status: 'done' }),
  ]);
  const drawn = id => [row(id).querySelector('.us-status-icon').className.split('is-')[1], row(id).dataset.tone];
  assert.deepEqual(drawn('failed'), ['failed', 'danger']);
  assert.deepEqual(drawn('running'), ['running', 'live']);
  assert.deepEqual(drawn('approval'), ['approval', 'attention']);
  assert.deepEqual(drawn('partial'), ['review', 'attention']);
  assert.deepEqual(drawn('done'), ['done', 'good']);
  assert.match(row('failed').textContent, /실패/, '색을 못 보는 사람에게도 상태를 읽어 준다');
  assert.match(row('failed').title, /세션 failed.*실패/s);
});

test('다른 세션 때문에 목록을 다시 그려도 누르던 줄과 프로젝트 버튼은 같은 버튼이다', () => {
  const { doc, row, controller, state } = sidebar([room('a'), room('b', { status: 'running' })]);
  const before = { row: row('a'), toggle: doc.querySelector('.project-toggle'), add: doc.querySelectorAll('.project-action-btn').at(-1) };
  before.row.focus();
  controller.updateRoomSummary(room('b', { status: 'done', updatedAt: at(9) }));
  assert.equal(row('a'), before.row, '세션 줄');
  assert.equal(doc.querySelector('.project-toggle'), before.toggle, '프로젝트 접기');
  assert.equal(doc.querySelectorAll('.project-action-btn').at(-1), before.add, '새 세션 추가');
  assert.equal(doc.activeElement, before.row, '초점도 그대로');
  controller.updateRoomSummary(room('a', { name: '바뀐 이름' }));
  assert.equal(row('a'), before.row);
  assert.match(row('a').textContent, /바뀐 이름/);
  before.row.click();
  assert.deepEqual(state.opened, ['a']);
  assert.match(rule('.room-link > *, .project-toggle > *'), /pointer-events: none;/, '누른 자리가 바뀌는 글자가 아니라 버튼이다');
});

test('읽기 전용으로 연결한 프로젝트는 이름 옆에 표시하고, 누르면 편집을 허용하는 방법을 연다', () => {
  const { doc } = sidebar([room('a'), room('b', { workspace: '/work/api' })], { readOnly: ['/work/api'] });
  const marked = doc.querySelectorAll('.project-header').filter(head => !head.querySelector('.project-access-btn').hidden);
  assert.deepEqual(marked.map(head => head.querySelector('.project-name').textContent), ['api']);
  const mark = marked[0].querySelector('.project-access-btn');
  assert.match(mark.getAttribute('aria-label'), /읽기 전용.*편집 허용 방법/);
  assert.equal(mark.getAttribute('popovertarget'), 'project-access');
});

test('여러 세션이 함께 실행 중이면 소식이 올 때마다 줄이 자리를 바꾸지 않는다', () => {
  const { shown, controller } = sidebar([
    room('a', { status: 'running', updatedAt: at(2) }), room('b', { status: 'running', updatedAt: at(3) }), room('c', { updatedAt: at(8) }), room('d', { updatedAt: at(9) }),
  ]);
  const order = shown();
  assert.deepEqual(order.slice(2), ['d', 'c'], '쉬는 세션은 최근 것부터');
  controller.updateRoomSummary(room('a', { status: 'running', updatedAt: at(4) }));
  assert.deepEqual(shown(), order);
  controller.updateRoomSummary(room('b', { status: 'running', updatedAt: at(5) }));
  assert.deepEqual(shown(), order);
});

test("'확인 필요' 거르기는 목록을 그 자리에서 줄이고, 이유를 시각 대신 보인다", () => {
  const { doc, row, shown, filter, collapsed, state, controller } = sidebar([
    room('fail', { status: 'error', attention: 'failed' }), room('ok', { status: 'done' }), room('open', { status: 'done' }),
    room('ask', { workspace: '/work/pay', attention: 'reply' }),
  ], { open: 'open' });
  assert.equal(filter.hidden, false);
  assert.equal(filter.textContent, '확인 필요 2');
  assert.equal(filter.getAttribute('aria-pressed'), 'false');
  assert.match(row('fail').textContent, /3시간 전/);
  collapsed.add('/work/pay');
  controller.renderRooms();
  filter.click();
  assert.equal(filter.getAttribute('aria-pressed'), 'true');
  assert.deepEqual(shown().sort(), ['ask', 'fail', 'open'], '지금 보는 세션은 자리를 지킨다');
  assert.equal(row('ask').closest('.project-sessions').hidden, false, '접어 둔 프로젝트의 세션도 보인다');
  assert.doesNotMatch(row('fail').textContent, /3시간 전/);
  assert.match(row('ask').textContent, /답변 대기/);
  filter.click();
  assert.equal(shown().length, 3 + 1);
  assert.equal(row('ask').closest('.project-sessions').hidden, true, '접은 상태는 바꾸지 않는다');
  filter.click();
  state.rooms = state.rooms.map(item => ({ ...item, attention: '', status: 'done' }));
  controller.renderRooms();
  assert.equal(filter.hidden, true);
  assert.equal(doc.querySelectorAll('.room-link').length, 4, '볼 일이 없어지면 전체 목록으로 돌아온다');
});

test("본 결과는 '확인 필요' 수에서 빠지지만 상태는 남고, 답할 것은 본 뒤에도 센다", () => {
  const results = [
    room('fail', { status: 'error', attention: 'failed' }), room('held', { status: 'blocked', attention: 'blocked' }),
    room('ask', { status: 'done', attention: 'reply' }), room('plan', { status: 'done', pendingPlan: true }),
  ];
  const { doc, row, filter, collapsed, controller, state } = sidebar(results);
  assert.equal(filter.textContent, '확인 필요 4');
  const mark = () => doc.querySelector('.project-toggle').querySelector('.us-status-icon');
  state.rooms = results.map(item => ({ ...item, seen: true }));
  controller.renderRooms();
  assert.equal(filter.textContent, '확인 필요 2', '답변과 계획은 답할 때까지 남는다');
  assert.equal(row('fail').dataset.tone, 'danger');
  assert.match(row('fail').textContent, /실패/);
  state.rooms = [{ ...results[0], seen: true }, room('ok', { status: 'done' })];
  collapsed.add('/work/shop');
  controller.renderRooms();
  assert.equal(filter.hidden, true);
  assert.match(mark().className, /is-failed/, '접은 프로젝트에도 상태 그림은 남는다');
});

test('사이드바에는 같은 세션을 두 번 적는 상자가 없고, 메뉴는 같은 줄 모양이다', () => {
  assert.doesNotMatch(sidebarHtml, /needs-you-inbox/);
  assert.doesNotMatch(sidebarHtml, /↗/, '앱 안에서 열리는 것에 바깥 링크 표시를 쓰지 않는다');
  for (const id of ['open-session-mail', 'open-project-board']) {
    assert.match(sidebarHtml, new RegExp(`<button[^>]*id="${id}"[^>]*class="sidebar-row"[^>]*aria-haspopup="dialog"`), id);
  }
  assert.match(sidebarHtml.slice(sidebarHtml.indexOf('class="rooms-header"')), /^class="rooms-header">[\s\S]*?id="needs-you-filter"[^>]*aria-pressed="false"[^>]*hidden/);
  assert.match(rule('.sidebar-row, .room-link, .project-toggle'), /min-height: var\(--row-h\);/);
  assert.doesNotMatch(rule('.room-link[aria-current="page"]'), /accent/, '고른 줄은 초록이 아니라 무채색이다');
  assert.doesNotMatch(css, /\.room-link\[aria-current="page"\]::before/);
});

test('접은 사이드바와 패널은 Tab으로 들어갈 수 없다', () => {
  for (const [state, panel] of [['sidebar-collapsed', 'sidebar'], ['inspector-collapsed', 'inspector']]) {
    assert.match(rule(`body.${state} .${panel}`), /visibility: hidden;/, panel);
  }
});

// 정리했다고(ack-failure) 알리면 미뤄 둔 예약 실행이 시작되고, 한도가 풀린 뒤 이어가기가 취소된다.
test('세션을 여는 것만으로는 그 결과를 정리했다고 알리지 않는다', async () => {
  const { row, state } = sidebar([room('a', { status: 'error', attention: 'failed' })]);
  row('a').click();
  assert.deepEqual(state.opened, ['a']);
  const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
  const start = app.indexOf('async function selectRoom('), calls = [];
  const scope = {
    switched: 0, room: null, rooms: state.rooms, route: id => '/api/rooms/' + id, byId: (list, id) => list.find(item => item.id === id),
    api: async (...call) => { calls.push(call); return { id: 'a', messages: [], history: [], run: { id: 'r1', status: 'error' } }; },
  };
  const open = runPart(app.slice(start, app.indexOf('\n}\n', start) + 2), scope);
  await open(...state.opened, { ackFailure: true });
  assert.equal(scope.room.id, 'a');
  assert.deepEqual(calls, [['/api/rooms/a']]);
});

// 묶음 { a, b: 값, c(…) {…} }의 이름들. 안쪽 괄호와 문자열은 건너뜁니다.
function namesIn(text, start) {
  const names = [];
  let depth = 0, part = '';
  for (let i = text.indexOf('{', start); i < text.length; i += 1) {
    const char = text[i];
    if ("'`\"".includes(char)) { i = text.indexOf(char, i + 1); continue; }
    if ('{(['.includes(char)) depth += 1;
    else if ('})]'.includes(char)) depth -= 1;
    if (depth === 1 && char !== '{' && !'})]'.includes(char)) part += char;
    if (depth === 0 || (depth === 1 && char === ',')) {
      const [name] = part.replace(/\/\/[^\n]*/gu, '').match(/[$\w]+/u) || [];
      if (name) names.push(name);
      part = '';
    }
    if (depth === 0) return names;
  }
  return names;
}

test('호스트가 직접 여는 화면이 넘기는 것은 공용 모듈이 모두 받아 쓴다', () => {
  const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
  const folder = 'crates/quorum-native/src/';
  const uses = [
    ['navigation.js', 'createSidebarController', 'sidebar-ui.js'], ['navigation.js', 'createSearchController', 'search-ui.js'],
    ['workspace.js', 'attachInlineTitleEdit', 'uistacks-ui.js'],
  ];
  for (const [user, name, file] of uses) {
    const from = read(folder + user), given = namesIn(from, from.indexOf(name + '({'));
    const module = read('public/' + file), accepted = namesIn(module, module.indexOf('export function ' + name + '({'));
    assert.ok(given.length > 3 && accepted.length > 3, user + ' ' + name);
    assert.deepEqual(given.filter(item => !accepted.includes(item)), [], `${user} → ${name}`);
  }
  // 다른 프로젝트는 이 목록을 그릴 때마다 그 아래에 다시 그려집니다.
  const doc = fakeDocument();
  globalThis.document = doc;
  for (const [tag, id] of [['nav', 'rooms'], ['button', 'needs-you-filter']]) doc.body.append(Object.assign(doc.createElement(tag), { id }));
  let drawn = 0;
  const { renderRooms } = createSidebarController({
    $: doc.getElementById, node: doc.node, button: doc.button, t: key => key, pathBase: path => path, relativeAge: () => '', agentIds: [], collapsedProjects: new Set(),
    projectKeyForRoom: item => item.workspace, getRooms: () => [room('a')], getRoom: () => null, renderOtherProjects: () => { drawn += 1; },
  });
  renderRooms();
  renderRooms();
  assert.equal(drawn, 2);
});

test('app.js는 화면 모듈이 받는 것을 빠짐없이 건넨다', () => {
  // 빠뜨려도 오류가 나지 않습니다. 기본값으로 돌거나 아무 일도 하지 않아, 읽기 전용 표시 같은 것이 소리 없이 사라집니다.
  const onlyOnHostPage = ['renderOtherProjects'];
  const read = file => readFileSync(new URL('../public/' + file, import.meta.url), 'utf8'), app = read('app.js'), checked = [];
  for (const [, names, file] of app.matchAll(/^import \{([^}]*)\} from '\.\/([\w-]+\.js)';/gm)) {
    for (const name of names.match(/\b(?:create\w+Controller|connect\w+)\b/g) || []) {
      const module = read(file), accepts = module.indexOf(`export function ${name}({`), call = app.indexOf(name + '({');
      if (accepts < 0 || call < 0) continue;
      const given = [...namesIn(app, call), ...onlyOnHostPage];
      assert.deepEqual(namesIn(module, accepts).filter(item => !given.includes(item)), [], `${file} ${name}`);
      checked.push(name);
    }
  }
  assert.ok(checked.length > 15, checked.join(', '));
});
