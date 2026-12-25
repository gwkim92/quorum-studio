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

function sidebar(rooms, { open = '', readOnly = [], projects = [], ...more } = {}) {
  const doc = fakeDocument();
  globalThis.document = doc;
  globalThis.CSS = { escape: value => value };
  globalThis.requestAnimationFrame = run => run();
  for (const [tag, id] of [['nav', 'rooms'], ['button', 'needs-you-filter']]) doc.body.append(Object.assign(doc.createElement(tag), { id }));
  const state = { rooms, open, opened: [], projects, waiting: null };
  const collapsed = new Set();
  const controller = createSidebarController({
    $: doc.getElementById, node: doc.node, button: doc.button, openModal: dialog => dialog.showModal(), t: key => key,
    pathBase: path => path.split('/').at(-1), relativeAge: at => (at ? '3시간 전' : ''), agentIds: ['codex', 'claude', 'anti'],
    collapsedProjects: collapsed, saveCollapsedProjects() {}, projectKeyForRoom: room => room.workspace || '__general__',
    getRooms: () => state.rooms, getRoom: () => state.rooms.find(room => room.id === state.open), selectRoom: (...args) => state.opened.push(...args),
    isReadOnlyProject: workspace => readOnly.includes(workspace), getProjects: () => state.projects, onWaiting: told => { state.waiting = told; }, ...more,
  });
  controller.renderRooms();
  const row = id => doc.querySelector('[data-room-id="' + id + '"]');
  const shown = () => doc.getElementById('rooms').querySelectorAll('.room-link').map(link => link.dataset.roomId);
  const heads = () => doc.querySelectorAll('.project-name').map(name => name.textContent);
  return { doc, state, controller, collapsed, row, shown, heads, list: doc.getElementById('rooms'), filter: doc.getElementById('needs-you-filter') };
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
  const { row: line } = sidebar([room('unsure', { status: 'done', state: 'unverified', attention: 'verify' })]);
  assert.equal(line('unsure').textContent, '세션 unsure검증 안 됨', '짧은 말을 보이면 긴 말을 한 번 더 읽지 않는다');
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
  // 실행 중인 세션을 위로 모으던 규칙은 뺐습니다. 실행이 끝날 때마다 줄이 내려가 누르려던 줄이 달아났습니다.
  const order = shown();
  assert.deepEqual(order, ['d', 'c', 'b', 'a'], '요청한 때를 모르면 처음 본 때의 최근 것부터');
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
  // 거르지 않아도 까닭을 적습니다. 예전에는 시각만 보여 무엇이 기다리는지 줄마다 열어 봐야 했습니다. 시각은 도움말로 갔습니다.
  assert.match(row('fail').textContent, /실패/);
  assert.match(row('fail').title, /3시간 전/);
  assert.match(row('ok').textContent, /3시간 전/);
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

test("열어 본 결과도 정리할 때까지 '확인 필요'에 남고, 새로 볼 것이 없으면 단추만 조용해진다", () => {
  const results = [
    room('fail', { status: 'error', attention: 'failed' }), room('held', { status: 'blocked', attention: 'blocked' }),
    room('ask', { status: 'done', attention: 'reply' }), room('plan', { status: 'done', pendingPlan: true }),
  ];
  const { doc, row, filter, collapsed, controller, state } = sidebar(results);
  assert.equal(filter.textContent, '확인 필요 4');
  assert.equal(filter.classList.contains('is-new'), true);
  assert.equal(filter.title, '새로 확인할 세션 4개');
  assert.deepEqual(state.waiting, { count: 4, fresh: 4 }, '메뉴 단추도 같은 수를 받는다');
  const mark = () => doc.querySelector('.project-toggle').querySelector('.us-status-icon');
  state.rooms = results.map(item => ({ ...item, seen: true }));
  controller.renderRooms();
  // 예전에는 여는 순간 수와 목록에서 빠져, 실패한 세션이 완료한 세션 사이에 묻혔습니다.
  assert.equal(filter.textContent, '확인 필요 4');
  assert.equal(filter.title, '새로 확인할 세션 2개, 남은 세션 2개', '답변과 계획은 답할 때까지 새로 볼 것이다');
  assert.equal(row('fail').dataset.tone, 'danger');
  assert.match(row('fail').textContent, /실패/);
  state.rooms = results.slice(0, 2).map(item => ({ ...item, seen: true }));
  controller.renderRooms();
  assert.equal(filter.textContent, '확인 필요 2');
  assert.equal(filter.classList.contains('is-new'), false);
  assert.equal(filter.title, '확인을 마치지 않은 세션 2개');
  state.rooms = [{ ...results[0], seen: true }, { ...results[1], seen: true, settled: true, attention: null }];
  controller.renderRooms();
  assert.equal(filter.textContent, '확인 필요 1', '정리한 세션만 빠진다');
  assert.equal(row('held').classList.contains('is-open'), false);
  assert.doesNotMatch(row('held').querySelector('.session-time').textContent, /보류/);
  // 정리한 결과는 접은 프로젝트에도 남기지 않습니다. 해결할 일이 있다는 표시이기 때문입니다.
  state.rooms = [{ ...results[0], seen: true, settled: true, attention: null }, room('ok', { status: 'done' })];
  collapsed.add('/work/shop');
  controller.renderRooms();
  assert.equal(filter.hidden, true);
  assert.equal(mark(), null);
  state.rooms = [{ ...results[0], seen: true }, room('ok', { status: 'done' })];
  controller.renderRooms();
  assert.match(mark().className, /is-failed/, '열어 보기만 한 실패는 접은 프로젝트에도 남는다');
});

test('목록이 닫혀 있으면 여는 단추가 해결하지 않은 세션의 수를 말한다', () => {
  const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8'), start = app.indexOf('function renderMenuCount(');
  const doc = fakeDocument();
  const badge = Object.assign(doc.createElement('span'), { id: 'toggle-rooms-count', hidden: true }), menu = Object.assign(doc.createElement('button'), { id: 'toggle-rooms' });
  menu.append(badge);
  doc.body.append(menu);
  const show = runPart(app.slice(start, app.indexOf('\n}\n', start) + 2), { $: doc.getElementById });
  show({ count: 4, fresh: 1 });
  assert.deepEqual([badge.hidden, badge.textContent, badge.classList.contains('is-new'), menu.getAttribute('aria-label')], [false, '4', true, '사이드바 열기, 확인 필요 4개']);
  show({ count: 3, fresh: 0 });
  assert.deepEqual([badge.textContent, badge.classList.contains('is-new')], ['3', false], '열어 보기만 한 세션은 수에 남고 색만 조용해진다');
  show({ count: 0, fresh: 0 });
  assert.deepEqual([badge.hidden, menu.getAttribute('aria-label')], [true, '사이드바 열기']);
  assert.match(html, /<button[^>]*id="toggle-rooms"[^>]*>[\s\S]*?<span id="toggle-rooms-count" class="menu-count" aria-hidden="true" hidden><\/span><\/button>/, '수는 단추의 이름에 있으므로 두 번 읽지 않는다');
  assert.match(rule('.menu-count'), /position: absolute;/, '수가 나타나도 옆의 것을 밀지 않는다');
  assert.match(rule('.menu-count'), /\n  right: [^;]+;/, '두 자리는 옆의 세션 이름이 아니라 왼쪽으로 늘어난다');
  assert.doesNotMatch(rule('.menu-count'), /\n  left:/);
  assert.match(rule('.menu-count'), /min-width: 18px;[\s\S]*font-size: var\(--font-xs\);[\s\S]*line-height: 18px;/, '18px 안의 12px 숫자');
  const warning = /background: var\(--amber\); color: var\(--paper\);/;
  assert.match(rule('.menu-count.is-new'), warning);
  assert.match(rule('.filter-chip.is-new'), warning, '같은 수는 같은 색이다');
});

// 확인 필요에서 뺀 세션의 그림이 주황색이나 빨간색으로 남아, 목록에서 볼 것이 단추의 수보다 많아 보였습니다.
test('주의색과 빨간색 그림은 확인 필요의 수만큼만 있고, 뺀 세션의 그림은 조용하다', () => {
  const rows = [
    room('failed', { status: 'error', state: 'failed', attention: 'failed', seen: true }), room('dropped', { status: 'error', state: 'failed', settled: true, seen: true }),
    room('unsure', { status: 'done', state: 'unverified', settled: true, seen: false, updatedAt: at(9) }), room('limited', { status: 'error', state: 'failed', attention: 'failed', limited: true, seen: true }),
    room('busy', { status: 'running' }), room('done', { status: 'done', seen: false, updatedAt: at(9) }),
  ];
  const { row, filter } = sidebar(rows, { unreadSince: at(5) });
  const loud = rows.filter(({ id }) => ['attention', 'danger'].includes(row(id).dataset.tone) && !row(id).classList.contains('is-quiet')).map(({ id }) => id);
  assert.deepEqual(loud, ['failed', 'limited']);
  assert.match(filter.textContent, new RegExp(String(loud.length)));
  assert.match(row('limited').textContent, /한도 도달/);
  assert.equal(row('busy').classList.contains('is-quiet'), false);
  assert.match(rule('.room-link.is-quiet .us-status-icon'), /color: var\(--sidebar-muted\)/);
  assert.ok(css.indexOf('.room-link.is-quiet .us-status-icon') > css.indexOf('.room-link[data-tone="attention"] .us-status-icon'), '뒤에 와야 이긴다');
});

test('끝난 뒤 열어 보지 않은 세션은 점으로만 알리고, 점의 뜻을 글로도 읽어 준다', () => {
  const since = at(5);
  const { row, controller, state } = sidebar([
    room('fresh', { status: 'done', seen: false, updatedAt: at(9) }), room('read', { status: 'done', seen: true, updatedAt: at(9) }),
    room('old', { status: 'done', seen: false, updatedAt: at(1) }), room('busy', { status: 'running', seen: false, updatedAt: at(9) }), room('node', { status: 'done', updatedAt: at(9) }),
  ], { unreadSince: since });
  const marked = () => state.rooms.map(item => item.id).filter(id => row(id).classList.contains('is-unread'));
  assert.deepEqual(marked(), ['fresh'], '표시를 시작하기 전에 끝난 것, 실행 중인 것, 본 것을 적지 않는 호스트의 것은 새것이 아니다');
  assert.ok(row('fresh').querySelector('.unread-dot'));
  assert.match(row('fresh').querySelector('.sr-only').textContent, /새 결과/);
  assert.deepEqual(['read', 'fresh', 'busy'].map(id => row(id).classList.contains('is-quiet')), [true, true, false], '끝난 세션의 그림은 읽기 전에도 검색 창과 같은 회색이다');
  // 다 굵으면 할 일이 있는 줄을 가려낼 수 없습니다. 굵은 이름은 '확인 필요'에 있는 줄뿐입니다.
  assert.match(rule('.room-link.is-open .room-name'), /font-weight: 600;/);
  assert.doesNotMatch(css, /is-unread[^{]*\{[^}]*font-weight/);
  // 까닭의 길이가 달라도 점은 한 세로줄에 서고, 까닭보다 조용합니다.
  assert.match(rule('.unread-dot'), /position: absolute;[^}]*left: 1px;[^}]*background: var\(--sidebar-muted\);/);
  controller.updateRoomSummary({ ...state.rooms.find(item => item.id === 'fresh'), seen: true });
  assert.deepEqual(marked(), []);
  assert.equal(row('fresh').querySelector('.unread-dot'), null);
});

test('세션의 자리는 사용자의 요청만 바꾸고, 실행이 시작하거나 끝나거나 읽어도 그대로다', () => {
  const { shown, controller } = sidebar([
    room('a', { requestedAt: at(3), updatedAt: at(3) }), room('b', { requestedAt: at(2), updatedAt: at(8) }), room('c', { requestedAt: at(1), updatedAt: at(9) }),
  ]);
  assert.deepEqual(shown(), ['a', 'b', 'c']);
  for (const change of [{ status: 'running' }, { status: 'done', seen: false }, { status: 'done', seen: true }, { status: 'error', attention: 'failed', seen: false }]) {
    controller.updateRoomSummary(room('c', { requestedAt: at(1), updatedAt: at(20), ...change }));
    assert.deepEqual(shown(), ['a', 'b', 'c'], JSON.stringify(change));
  }
  controller.updateRoomSummary(room('c', { requestedAt: at(21), updatedAt: at(21), status: 'running' }));
  assert.deepEqual(shown(), ['c', 'a', 'b']);
});

test('요청한 때를 보내지 않는 호스트에서는 실행을 시작할 때만 줄이 올라간다', () => {
  const { shown, controller } = sidebar([room('a', { updatedAt: at(3) }), room('b', { updatedAt: at(2) })]);
  controller.updateRoomSummary(room('b', { updatedAt: at(9), status: 'running' }));
  assert.deepEqual(shown(), ['b', 'a']);
  controller.updateRoomSummary(room('a', { updatedAt: at(10), status: 'done' }));
  controller.updateRoomSummary(room('b', { updatedAt: at(11), status: 'done' }));
  assert.deepEqual(shown(), ['b', 'a']);
});

test('프로젝트는 등록한 순서대로 있고, 세션이 없는 프로젝트도 새 세션을 만들 자리로 남는다', () => {
  const saved = [];
  const projects = [{ path: '/work/admin', name: 'admin', status: 'ready' }, { path: '/work/tokens', name: '디자인 토큰', status: 'ready' }, { path: '/work/shop', name: 'shop', status: 'ready' }, { path: '/gone', name: 'gone', status: 'missing' }, { path: '/app/general', name: 'general', general: true }];
  const { doc, heads, controller, state } = sidebar([
    room('s', { updatedAt: at(9) }), room('x', { workspace: '/work/other', updatedAt: at(8) }), room('free', { workspace: '', updatedAt: at(10) }), room('m', { workspace: '/work/admin', updatedAt: at(1) }),
  ], { projects, saveProjectOrder: keys => saved.push(keys) });
  const order = ['admin', '디자인 토큰', 'shop', 'gone', 'other', 'sidebar.generalGroup'];
  assert.deepEqual(heads(), order);
  controller.updateRoomSummary(room('x', { workspace: '/work/other', updatedAt: at(22), requestedAt: at(22) }));
  assert.deepEqual(heads(), order, '새 소식이 온 프로젝트가 위로 올라가지 않는다');
  const empty = doc.querySelectorAll('.room-link').filter(link => link.classList.contains('is-empty'));
  assert.deepEqual(empty.map(link => [link.textContent, link.getAttribute('aria-label')]), [['새 세션', '새 세션 · 디자인 토큰']], '찾을 수 없는 폴더에는 만들 수 없다');
  assert.deepEqual(state.opened, []);
  // 다음에 화면을 열 때 등록한 목록이 늦게 와도 같은 차례로 그립니다.
  assert.deepEqual(sidebar(state.rooms, { projectOrder: saved.at(-1) }).heads(), ['admin', 'shop', 'other', 'sidebar.generalGroup']);
});

test('목록을 가리키거나 키보드로 다니는 동안에는 글만 바꾸고, 떠난 뒤 잠깐 있다가 자리를 바꾼다', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { doc, shown, row, list, controller, state, filter } = sidebar([room('a', { requestedAt: at(3) }), room('b', { requestedAt: at(2) }), room('c', { requestedAt: at(1) })]);
  list.dispatch('pointerenter');
  controller.updateRoomSummary(room('c', { requestedAt: at(9), status: 'error', attention: 'failed' }));
  assert.deepEqual(shown(), ['a', 'b', 'c']);
  assert.match(row('c').textContent, /실패/, '상태는 바로 바뀐다');
  list.dispatch('pointerleave');
  t.mock.timers.tick(299);
  assert.deepEqual(shown(), ['a', 'b', 'c']);
  t.mock.timers.tick(1);
  assert.deepEqual(shown(), ['c', 'a', 'b']);
  row('a').focus();
  controller.updateRoomSummary(room('b', { requestedAt: at(10) }));
  assert.deepEqual(shown(), ['c', 'a', 'b']);
  // 방금 만들어 연 세션은 기다리지 않고, 지운 세션은 바로 사라집니다.
  state.open = 'new';
  controller.updateRoomSummary(room('new', { requestedAt: at(11) }));
  assert.deepEqual(shown(), ['new', 'c', 'a', 'b']);
  state.rooms = state.rooms.filter(item => item.id !== 'c');
  controller.renderRooms();
  assert.deepEqual(shown(), ['new', 'a', 'b']);
  doc.activeElement = doc.body;
  list.dispatch('focusout');
  t.mock.timers.tick(300);
  assert.deepEqual(shown(), ['new', 'b', 'a']);
  // 거르는 동안 해결된 줄도 가리키는 동안은 남습니다. 거르기 단추를 누르면 기다리지 않습니다.
  state.open = '';
  controller.updateRoomSummary(room('a', { requestedAt: at(3), status: 'error', attention: 'failed' }));
  controller.updateRoomSummary(room('b', { requestedAt: at(10), status: 'error', attention: 'failed' }));
  list.dispatch('pointerenter');
  filter.click();
  assert.deepEqual(shown(), ['b', 'a']);
  controller.updateRoomSummary(room('b', { requestedAt: at(10), status: 'done' }));
  assert.deepEqual(shown(), ['b', 'a']);
});

test('목록을 쓰는 동안 기다리기 시작한 세션도 나타나고, 가리키는 줄은 제자리에 있다', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const asks = (id, hour, more) => room(id, { requestedAt: at(hour), attention: 'reply', ...more });
  for (const filtered of [false, true]) {
    const { doc, shown, row, list, controller, filter } = sidebar([asks('a', 3), asks('b', 2), asks('p', 1, { workspace: '/work/pay' })]);
    if (filtered) filter.click();
    row('a').dispatch('pointermove');
    controller.updateRoomSummary(asks('new', 9));
    assert.deepEqual(shown(), ['a', 'b', 'new', 'p'], '가리키는 줄보다 아래, 그 프로젝트의 맨 끝');
    controller.updateRoomSummary(asks('other', 8, { workspace: '/work/other' }));
    assert.deepEqual(shown(), ['a', 'b', 'new', 'p', 'other'], '새 프로젝트는 목록의 맨 끝');
    // 가리키는 줄보다 위에 끼워 넣으면 누르려던 줄이 밀립니다. 손이 멎으면 넣습니다.
    row('p').dispatch('pointermove');
    controller.updateRoomSummary(asks('above', 10));
    assert.equal(row('above'), null);
    t.mock.timers.tick(2999);
    assert.equal(row('above'), null);
    t.mock.timers.tick(1);
    assert.deepEqual(shown(), ['above', 'new', 'a', 'b', 'p', 'other'], '멎은 포인터는 목록을 붙잡지 않는다');
    // 키보드로 다니는 동안에는 끝이 없으므로 바로 넣습니다. 초점은 줄을 따라갑니다.
    row('b').focus();
    controller.updateRoomSummary(asks('last', 11));
    assert.deepEqual(shown(), ['above', 'new', 'a', 'b', 'last', 'p', 'other']);
    assert.equal(doc.activeElement, row('b'));
    list.dispatch('pointerleave');
    t.mock.timers.tick(300);
  }
});

test('화면을 열 때 지금 세션의 줄은 나머지를 다 그린 뒤에 한 번 더 보이는 곳으로 온다', () => {
  let later = null, seen = 0;
  const { controller, state, row } = sidebar([room('a'), room('b')]);
  globalThis.requestAnimationFrame = run => { later = run; };
  row('b').scrollIntoView = () => { seen += 1; };
  state.open = 'b';
  controller.renderRooms();
  assert.equal(seen, 1);
  later();
  assert.equal(seen, 2);
  controller.renderRooms();
  assert.equal(seen, 2, '사용자가 굴린 목록을 되돌리지 않는다');
});

test('등록한 목록을 받지 못하는 기기는 프로젝트를 첫 세션을 만든 순서로 둔다', () => {
  const saved = [], rooms = [
    room('new', { workspace: '/work/new', createdAt: at(5), updatedAt: at(9) }), room('shop', { createdAt: at(4), updatedAt: at(8) }),
    room('old', { workspace: '/work/old', createdAt: at(2), updatedAt: at(7) }), room('first', { createdAt: at(1), updatedAt: at(1) }),
  ];
  assert.deepEqual(sidebar(rooms, { remote: true, saveProjectOrder: keys => saved.push(keys) }).heads(), ['shop', 'old', 'new']);
  assert.deepEqual(sidebar(rooms.slice(0, 3), { remote: true, projectOrder: saved.at(-1) }).heads(), ['shop', 'old', 'new'], '첫 세션을 지워도 그대로다');
  assert.deepEqual(sidebar(rooms.map(({ createdAt, ...item }) => item), { remote: true }).heads(), ['new', 'shop', 'old'], '만든 때를 보내지 않는 호스트에서는 받은 차례다');
});

test('서랍에서 이미 보던 세션을 골라도 서랍이 닫힌다', () => {
  const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
  const start = app.indexOf('selectRoom(id) {', app.indexOf('sidebarUi = createSidebarController({')), calls = [];
  let drawer = 'rooms';
  const pick = runPart('function pick' + app.slice(start + 'selectRoom'.length, app.indexOf('\n  },', start) + 4), {
    room: { id: 'a' }, drawers: { current: () => drawer }, togglePanel: panel => calls.push(panel), restChat: () => calls.push('rest'), selectRoom: id => calls.push(id),
  });
  pick('b');
  assert.deepEqual(calls, ['b'], '다른 세션은 다 읽은 뒤에 닫는다');
  pick('a');
  assert.deepEqual(calls, ['b', null, 'rest', 'a'], '서랍이 닫힌 자리의 대화는 잠깐 쉰다');
  drawer = null;
  pick('a');
  assert.deepEqual(calls.slice(4), ['a'], '넓은 화면에서는 대화가 그대로다');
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
  // 옅은 바탕만으로는(1.09:1) 고른 줄을 찾기 어려워 왼쪽 막대를 되살렸습니다. 굵기는 '확인 필요'의 것입니다.
  assert.match(rule('.room-link[aria-current="page"]::before'), /width: 3px;[^}]*background: var\(--sidebar-ink\);/);
  assert.doesNotMatch(rule('.room-link[aria-current="page"]'), /font-weight/);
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

const step = (stage, more) => ({ status: 'running', state: 'running', progress: { stage, ...more } });
const sideOf = row => row.querySelector('.session-time')?.textContent;

test('두 세션이 함께 실행되면 누르지 않아도 각자의 단계가 보이고, 줄은 같은 단추로 제자리에 있다', () => {
  const { row, shown, controller, filter } = sidebar([
    room('a', step('work', { index: 1, count: 3, title: '초성 추출', agent: 'claude' })), room('b', step('review', { agent: 'codex' })), room('c', { status: 'done', state: 'done', uncommitted: 2 }),
  ]);
  assert.deepEqual(['a', 'b', 'c'].map(id => sideOf(row(id))), ['작업 1/3', '검토 중', '커밋 전']);
  assert.match(row('a').title, /작업 1\/3 · 초성 추출 · 클로/);
  assert.equal(row('a').textContent, '세션 a진행 중작업 1/3');
  assert.equal(row('b').textContent, '세션 b검토 중', '같은 뜻을 두 번 읽지 않는다');
  assert.equal(filter.hidden, true, '확인 필요의 수는 그대로다');
  const order = shown(), link = row('a');
  controller.updateRoomSummary(room('a', { ...step('work', { index: 2, count: 3 }), updatedAt: at(9) }));
  assert.deepEqual([shown(), row('a'), sideOf(row('a'))], [order, link, '작업 2/3']);
  for (let item = link; item; item = item.parentElement) assert.equal(item.getAttribute('aria-live'), null);
});

test('응답이 끊긴 세션은 돌아가는 그림 대신 주의 표시를 달고, 확인 필요에는 세지 않는다', () => {
  const { row, filter } = sidebar([room('a', step('work', { quietSince: at(1), agent: 'claude' })), room('b', step('work'))]);
  const icon = id => row(id).querySelector('.us-status-icon').className.split('is-')[1];
  assert.deepEqual([sideOf(row('a')), icon('a'), icon('b')], ['응답 없음', 'review', 'running']);
  assert.match(css, /\.us-status-icon:is\([^)]*\.is-review[^)]*\) \{ color: var\(--amber\); \}/);
  assert.deepEqual([row('a').classList.contains('is-open'), row('a').classList.contains('is-quiet'), filter.hidden], [false, false, true]);
});

test('한꺼번에 온 소식은 첫 소식만 바로 그리고 나머지는 다음 화면에 한 번에 그린다', t => {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: Date.parse(at(9)) });
  let drawn = 0;
  const frames = [], ids = Array.from({ length: 40 }, (_, index) => 'r' + index);
  const { row, controller } = sidebar(ids.map(id => room(id)), { renderOtherProjects: () => { drawn += 1; } });
  globalThis.requestAnimationFrame = run => frames.push(run);
  const tell = (id, more) => controller.updateRoomSummary(room(id, more)), frame = () => frames.splice(0).forEach(run => run());
  drawn = 0;
  for (const id of ids) tell(id, { uncommitted: 2 });
  assert.deepEqual([drawn, sideOf(row('r0')), sideOf(row('r39'))], [1, '커밋 전', '3시간 전'], '하나뿐인 소식은 기다리지 않는다');
  frame();
  assert.deepEqual([drawn, ids.filter(id => sideOf(row(id)) !== '커밋 전')], [2, []]);
  frame();
  frame();
  tell('r0', { status: 'done', state: 'done', attention: null, uncommitted: 0, name: '새 이름' });
  assert.deepEqual([drawn, row('r0').querySelector('.room-name').textContent], [3, '새 이름'], '쉬었다가 온 소식은 다시 바로 그린다');
  // 가려진 창에는 다음 화면이 오지 않습니다.
  tell('r1', { name: '가려진 창의 소식' });
  t.mock.timers.tick(200);
  assert.deepEqual([drawn, row('r1').querySelector('.room-name').textContent], [4, '가려진 창의 소식']);
  // 다른 까닭으로 그렸으면 밀린 소식도 함께 보였으므로 또 그리지 않습니다.
  t.mock.timers.tick(200);
  tell('r2', { name: '하나' });
  tell('r3', { name: '둘' });
  controller.renderRooms();
  t.mock.timers.tick(200);
  assert.equal(drawn, 6);
});

test('줄의 글은 2초에 한 번까지만 바뀌고, 늦게 온 소식은 그림과 함께 한 번에 보인다', t => {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: Date.parse(at(9)) });
  const { row, controller, state } = sidebar([room('a', step('preparing')), room('b')]);
  const tell = more => controller.updateRoomSummary(room('a', more));
  const seen = () => [sideOf(row('a')), row('a').querySelector('.us-status-icon').className.split('is-')[1]];
  tell(step('decide'));
  assert.deepEqual(seen(), ['계획 중', 'running'], '오래 있던 글은 바로 바뀐다');
  t.mock.timers.tick(500);
  tell(step('work'));
  tell({ ...step('work'), attention: 'approval', name: '새 이름' });
  assert.deepEqual(seen(), ['계획 중', 'running']);
  assert.match(row('a').textContent, /^새 이름/, '이름은 기다리지 않는다');
  t.mock.timers.tick(1499);
  assert.deepEqual(seen(), ['계획 중', 'running']);
  t.mock.timers.tick(1);
  assert.deepEqual(seen(), ['승인 필요', 'approval'], '지나간 글은 건너뛴다');
  // 사용자가 거르는 단추를 누르면 기다리지 않습니다.
  state.open = 'b';
  controller.updateRoomSummary(room('b', { status: 'done', state: 'done' }));
  t.mock.timers.tick(100);
  document.getElementById('needs-you-filter').click();
  assert.equal(sideOf(row('b')), '완료');
});

test('도움말의 걸린 시간은 줄을 가리킬 때 다시 세고, 단추 안은 다시 만들지 않는다', t => {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: Date.parse(at(1)) + 60_000 });
  const { row, list } = sidebar([room('a', step('work', { startedAt: at(1), agent: 'claude' }))]);
  const name = row('a').querySelector('.room-name');
  assert.match(row('a').title, /작업 중 · 클로 · 1분 0초/);
  t.mock.timers.tick(72_000);
  list.dispatch('pointerover', { target: name });
  assert.match(row('a').title, /2분 12초/);
  assert.equal(row('a').querySelector('.room-name'), name);
});
