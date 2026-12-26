// 요청 막대, 요청 목록, 세션 요약과 세션을 여는 자리를 확인합니다. 실제 폭·높이·초점은 화면에서 따로 잽니다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { filesOnlyText } from '../public/composer-extras.js';
import { askedFor, askedLine, createRequests, summaryOf } from '../public/requests-ui.js';
import { isUnread, sessionSide } from '../public/run-state.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const read = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');
const app = read('app.js'), html = read('index.html'), css = read('styles.css').replace(/\/\*[\s\S]*?\*\//g, '');
const part = (from, to) => app.slice(app.indexOf(from), app.indexOf(to, app.indexOf(from)) + to.length);
const rule = selector => { const at = css.indexOf('\n' + selector + ' {'); assert.ok(at >= 0, selector); return css.slice(at, css.indexOf('}', at)); };

// 대화의 보이는 부분은 100px에서 시작하고 막대는 40px입니다. talk는 [말한 쪽, id, 글, 위, 아래]의 목록입니다.
function page(t, extra = {}) {
  const before = globalThis.document, doc = fakeDocument();
  globalThis.document = doc;
  const resized = [];
  globalThis.window = { addEventListener: (name, listener) => { if (name === 'resize') resized.push(listener); } };
  t.after(() => { globalThis.document = before; delete globalThis.window; });
  const ids = ['room-brief-toggle', 'room-brief-goal', 'request-place', 'request-count', 'scroll', 'messages', 'session-summary-time', 'session-summary-body'];
  const bar = doc.element('section', { id: 'room-brief' }), list = doc.element('div', { id: 'request-list' }), box = doc.element('ol', { id: 'request-rows' });
  list.append(doc.element('span', { id: 'request-list-count' }), box);
  bar.append(...ids.slice(0, 4).map(id => doc.element('button', { id })), list);
  doc.body.append(bar, doc.element('details', { id: 'session-summary' }), ...ids.slice(4).map(id => doc.element('div', { id })));
  const $ = doc.getElementById, gone = [];
  bar.offsetHeight = 40;
  $('scroll').box = { top: 100 };
  const view = { $, bar, list, box, gone, doc, resize: () => resized.forEach(listener => listener()), room: { id: 'r', messages: [], history: [], ...extra } };
  const requests = createRequests({ $, node: doc.node, getRoom: () => view.room, stateOf: run => run.key, isDropped: run => run.dropped === true, go: id => gone.push(id) });
  view.talk = lines => {
    view.room.messages = lines.map(([author, id, text, , , more]) => ({ id, author, text, at: '2026-01-02T03:04:00Z', ...more }));
    $('messages').replaceChildren(...lines.map(([author, id]) => doc.element('article', { className: 'message ' + author, dataset: { id } })));
    view.place(...lines.map(line => line.slice(3, 5)));
    requests.render();
  };
  view.place = (...boxes) => boxes.forEach(([top, bottom], index) => { $('messages').children[index].box = { top, bottom, height: bottom - top }; });
  view.scroll = (...boxes) => { view.place(...boxes); requests.sync(); };
  view.text = () => (bar.hidden ? null : $('room-brief-goal').textContent);
  view.rows = () => list.querySelectorAll('.request-row');
  view.render = requests.render;
  return view;
}
const three = [
  ['user', 'u1', '@클로 할인을 고쳐 주세요.', 110, 150], ['claude', 'a1', '답', 172, 600],
  ['user', 'u2', '배송비는 얼마인가요?', 622, 660], ['claude', 'a2', '답', 682, 900],
  ['user', 'u3', '표로 정리해 주세요.', 922, 960],
];
const moved = by => three.map(([, , , top, bottom]) => [top - by, bottom - by]);

test('막대는 그 아래에 처음 보이는 것이 속한 요청을 적는다', t => {
  const view = page(t);
  view.talk(three);
  assert.equal(view.text(), null, '첫 요청의 말풍선이 보이는 동안에는 말풍선이 말한다');
  view.scroll(...moved(40));
  assert.equal(view.text(), null, '아직 조금 보인다');
  view.scroll(...moved(50));
  assert.equal(view.text(), '할인을 고쳐 주세요.', '부른 이름은 뺀다');
  view.scroll(...moved(459));
  assert.equal(view.text(), '할인을 고쳐 주세요.', '첫 답이 막대 아래에 1px 남았다');
  view.scroll(...moved(460));
  assert.equal(view.text(), '배송비는 얼마인가요?', '둘째 말풍선이 맨 위에 보이는 것이 됐다');
  view.scroll(...moved(-10));
  assert.equal(view.text(), null, '맨 위로 돌아오면 비킨다');
});

test('누르면 그 요청으로 가고 펼치지 않으며, 실행 중에도 그대로 있다', t => {
  const view = page(t, { run: { id: 'r3', status: 'running', key: 'running' } });
  view.talk(three);
  view.scroll(...moved(500));
  assert.equal(view.text(), '배송비는 얼마인가요?');
  view.$('room-brief-toggle').click();
  assert.deepEqual([view.gone, view.list.matches(':popover-open')], [['u2'], false]);
  assert.doesNotMatch(html.match(/<button[^>]*id="room-brief-toggle"[^>]*>/)[0], /aria-expanded|aria-controls|popovertarget/);
  assert.doesNotMatch(read('requests-ui.js'), /running/, '실행 중인지 보지 않는다');
});

test('키보드로 쓰는 막대와 목록을 연 막대는 첫 요청이 보여도 치우지 않는다', t => {
  const view = page(t);
  view.talk(three);
  view.scroll(...moved(500));
  view.$('request-count').focus();
  view.scroll(...moved(0));
  assert.equal(view.text(), '할인을 고쳐 주세요.');
  view.doc.body.focus();
  view.scroll(...moved(0));
  assert.equal(view.text(), null);
});

test('요청이 둘이면 목록 버튼이 나오고, 목록은 모든 요청을 상태·첫 줄·시각과 함께 적는다', t => {
  const view = page(t, { history: [{ id: 'r1', key: 'done' }], run: { id: 'r3', key: 'failed' } });
  view.talk(three.slice(0, 2));
  assert.equal(view.$('request-count').hidden, true, '하나뿐이면 갈 곳도 하나다');
  view.talk(three.slice(0, 4));
  const count = () => [view.$('request-count').hidden, view.$('request-count').getAttribute('aria-label'), view.$('request-list-count').textContent];
  assert.deepEqual(count(), [false, '요청 목록, 2개', '요청 2개']);
  const withRuns = three.map((line, index) => (line[0] === 'user' ? [...line, { runId: ['r1', '', 'lost', '', 'r3'][index] || undefined }] : line));
  view.talk(withRuns);
  assert.deepEqual(count(), [false, '요청 목록, 3개', '요청 3개']);
  view.scroll(...moved(500));
  view.list.showPopover();
  assert.deepEqual(view.rows().map(row => row.querySelector('.request-row-text').textContent), ['할인을 고쳐 주세요.', '배송비는 얼마인가요?', '표로 정리해 주세요.']);
  assert.deepEqual(view.rows().map(row => row.querySelector('.us-status-icon')?.dataset.icon ?? null), ['done', null, 'failed'], '실행이 없으면 아이콘도 없다');
  assert.ok(view.rows().every(row => row.querySelector('.request-row-time').textContent));
  assert.deepEqual([...view.box.children].map(item => [item.tagName.toLowerCase(), item.children.length]), [['li', 1], ['li', 1], ['li', 1]], '목록에는 줄만 바로 놓입니다');
  assert.deepEqual(view.rows().map(row => [row.getAttribute('aria-current'), row.tabIndex]), [[null, -1], ['true', 0], [null, -1]]);
  assert.equal(view.doc.activeElement, view.rows()[1], '화면에 있는 요청의 줄에서 시작한다');
});

test('막대는 몇 번째 요청인지 적고, 자릿수가 달라져도 뒤의 글을 밀지 않는다', t => {
  const view = page(t), place = () => view.$('request-place').children.map(part => part.textContent);
  const talk = count => view.talk(Array.from({ length: count }, (_, index) => ['user', 'u' + index, '요청 ' + index, 0, 10]));
  talk(1);
  assert.deepEqual(place().join(''), '', '하나뿐이면 셀 것이 없다');
  talk(12);
  const at = index => { view.scroll(...Array.from({ length: 12 }, (_, item) => (item < index ? [0, 10] : [200, 210]))); return place(); };
  assert.deepEqual([at(8), at(9), at(12)], [[' 9/12', '0'], [' 10/12', ''], [' 12/12', '']]);
  at(9);
  view.talk(Array.from({ length: 13 }, (_, index) => ['user', 'u' + index, '요청 ' + index, ...(index < 9 ? [0, 10] : [200, 210])]));
  assert.deepEqual(place(), [' 10/13', ''], '보던 요청이 그대로여도 전체 수는 따라간다');
  assert.match(rule('.request-place-rest'), /visibility: hidden;/, '읽지도 않는다');
  assert.match(rule('.request-label'), /font-variant-numeric: tabular-nums;/);
});

test('사용자를 기다리는 실행의 줄만 세션 목록과 같은 말을 같은 색으로 적는다', t => {
  const keys = ['failed', 'needs_fix', 'unverified', 'done', 'running', 'failed'];
  const view = page(t, { history: keys.map((key, index) => ({ id: 'r' + index, key, dropped: index === 5 })) });
  view.talk(keys.map((key, index) => ['user', 'u' + index, key, 0, 10, { runId: 'r' + index }]));
  view.list.showPopover();
  const words = view.rows().map(row => row.querySelector('.request-row-state')).map(word => word && [word.textContent, word.dataset.tone]);
  assert.deepEqual(words, [['실패', 'danger'], ['고칠 것 있음', 'attention'], ['검증 안 됨', 'attention'], null, null, null], '확인할 일에서 뺀 실행은 그림만 남는다');
  const told = sessionSide({ status: 'done', state: 'unverified', attention: 'review' });
  assert.deepEqual(words[2], [told.text, told.tone]);
  assert.deepEqual(view.rows().map(row => row.textContent.match(/실패|완료/gu)?.length ?? 0), [1, 0, 0, 1, 0, 1], '같은 말을 두 번 읽지 않는다');
  for (const tone of ['attention', 'danger']) assert.match(css, new RegExp(`\\n:is\\([^)]*\\.session-time[^)]*\\.request-row-state\\)\\[data-tone="${tone}"\\]`));
});

test('창에 다 들어가지 않는 목록만 위아래 끝을 비우고, 창 크기가 달라지면 다시 잰다', t => {
  const view = page(t), long = () => view.list.classList.contains('is-long');
  view.talk(three);
  Object.assign(view.box, { clientHeight: 80, scrollHeight: 100, scrollTop: 0 });
  view.list.showPopover();
  assert.equal(long(), true);
  view.box.clientHeight = 100;
  view.resize();
  assert.equal(long(), false);
  Object.assign(view.box, { clientHeight: 80, scrollTop: 12 });
  view.resize();
  assert.deepEqual([long(), view.box.scrollTop], [true, 12]);
  view.box.clientHeight = 100;
  view.talk(three);
  assert.equal(long(), false, '연 채로 다시 그려도 잰다');
  view.list.hidePopover();
  view.box.clientHeight = 80;
  view.resize();
  assert.equal(long(), false, '닫힌 목록은 재지 않는다');
});

test('목록은 키보드로 움직이고, 고르면 닫고 가며, 다시 그려도 초점을 잃지 않는다', t => {
  const view = page(t);
  view.talk(three);
  view.scroll(...moved(500));
  view.$('request-count').focus();
  view.list.showPopover();
  const at = () => view.rows().indexOf(view.doc.activeElement), press = key => { view.doc.activeElement.dispatch('keydown', { key }); return at(); };
  assert.deepEqual([press('ArrowDown'), press('Home'), press('End'), press('ArrowUp')], [2, 0, 2, 1]);
  press('ArrowDown');
  view.room.messages[4].text = '표로 정리하고 확인해 주세요.';
  view.render();
  assert.deepEqual([at(), view.rows()[2].querySelector('.request-row-text').textContent], [2, '표로 정리하고 확인해 주세요.']);
  assert.equal(view.$('request-count').getAttribute('aria-expanded'), 'true');
  view.list.hidePopover();
  assert.equal(view.$('request-count').getAttribute('aria-expanded'), 'false');
  assert.equal(view.doc.activeElement, view.$('request-count'));
  assert.deepEqual(view.gone, []);
  view.list.showPopover();
  view.rows()[2].click();
  assert.deepEqual([view.gone, view.list.matches(':popover-open')], [['u3'], false]);
});

test('Tab으로 목록을 나가면 닫히고, 목록 안에서 옮기거나 목록 버튼을 누르는 동안에는 그대로 있다', t => {
  const view = page(t), open = () => view.list.matches(':popover-open'), close = view.doc.element('button', { id: 'request-list-close' });
  view.list.prepend(close);
  view.talk(three);
  view.scroll(...moved(500));
  const leave = (key, relatedTarget) => { if (key) view.rows()[1].dispatch('keydown', { key }); view.rows()[1].dispatch('focusout', { relatedTarget }); return open(); };
  view.list.showPopover();
  assert.equal(leave('Tab', close), true, '닫기 버튼도 목록 안이다');
  assert.equal(leave('', view.$('request-count')), true, '앞서 누른 Tab이 남지 않는다');
  assert.equal(leave('ArrowDown', view.$('messages')), true);
  assert.equal(leave('Tab', view.$('messages')), false);
  view.list.showPopover();
  assert.equal(leave('Tab', view.$('request-count')), false, 'Shift+Tab도 같다');
  view.list.showPopover();
  assert.equal(leave('Tab', null), false, '브라우저의 단추로 나가도 닫는다');
});

test('다른 세션을 열면 목록을 닫고 앞 세션의 요청을 적지 않는다', t => {
  const view = page(t);
  view.talk(three);
  view.scroll(...moved(500));
  view.list.showPopover();
  view.room = { id: 'other', history: [], messages: [] };
  view.talk([['user', 'x1', '다른 요청', 110, 150]]);
  assert.deepEqual([view.list.matches(':popover-open'), view.text(), view.$('request-count').hidden], [false, null, true]);
});

test('글 없는 요청도 목록에서 빠지지 않는다', () => {
  assert.equal(askedLine({ text: '@클로 @코덱스\n\n할인 순서를 확인해 주세요.\n둘째 줄' }), '할인 순서를 확인해 주세요.');
  assert.equal(askedLine({ text: '@클로' }), '@클로');
  assert.equal(askedLine({ text: '> 인용만 보냈습니다.' }), '인용만 보냈습니다.');
  assert.equal(askedLine({ text: '', attachments: [{ name: '화면.png' }, { name: '표.csv' }] }), '화면.png 외 1개');
  assert.equal(askedLine({ text: '' }), '첨부 파일');
});

test('파일만 보낸 요청은 입력창이 대신 적은 글이 아니라 파일 이름으로 나눈다', () => {
  for (const text of Object.values(filesOnlyText)) {
    assert.equal(askedLine({ text, attachments: [{ name: '요금표.csv' }] }), '요금표.csv');
    assert.equal(askedLine({ text, attachments: [{ name: '요금표.csv' }, { name: '화면.png' }] }), '요금표.csv 외 1개');
    assert.equal(askedLine({ text }), text, '파일이 없으면 사용자가 적은 글이다');
    assert.equal(askedLine({ text: text + ' 둘째 열만요.', attachments: [{ name: '요금표.csv' }] }), text + ' 둘째 열만요.');
    const written = readdirSync(new URL('../public/', import.meta.url)).filter(name => name.endsWith('.js') && read(name).includes(text));
    assert.deepEqual(written, ['composer-extras.js'], '같은 글을 두 곳에 적지 않는다');
  }
  assert.match(app, /const outgoingText = request\.text \|\| filesOnlyText\[staged\.some\(isDocumentAttachment\) \? 'document' : 'image'\];/);
});

test('세션 요약은 작업 탭의 맨 위에 닫힌 채 있고, 다시 그려도 연 것을 닫지 않는다', t => {
  const pane = html.slice(html.indexOf('id="tasks-list-view"'));
  assert.ok(pane.indexOf('id="session-summary"') < pane.indexOf('id="task-filters"'));
  assert.doesNotMatch(html.match(/<details id="session-summary"[^>]*>/)[0], /\sopen/);
  const view = page(t, { brief: { goal: '모델이 고쳐 적은 일', next: ['문구 정리'], done: ['조사'], updatedAt: '2026-01-02T03:04:00Z' } });
  view.talk(three);
  const box = view.$('session-summary');
  assert.deepEqual([box.hidden, box.open, view.$('session-summary-body').textContent], [false, false, '다음 할 일문구 정리끝난 것조사']);
  assert.ok(view.$('session-summary-time').textContent);
  box.open = true;
  view.room.brief = { ...view.room.brief, done: ['조사', '검토'] };
  view.render();
  assert.deepEqual([box.open, view.$('session-summary-body').textContent], [true, '다음 할 일문구 정리끝난 것조사검토']);
  view.room = { id: 'other', history: [], messages: [], brief: { done: ['다른 일'] } };
  view.render();
  assert.deepEqual([box.open, view.$('session-summary-body').textContent], [false, '끝난 것다른 일']);
  view.room.brief = null;
  view.render();
  assert.equal(box.hidden, true, '적을 것이 없으면 자리도 없다');
});

test('요약은 지난 문제와 이미 물은 질문을 되풀이하지 않고, 요청이 없는 세션에서만 요청을 적는다', () => {
  const groups = room => summaryOf({ messages: [{ author: 'user' }], ...room })?.groups.map(([, name, items]) => [name, ...items]);
  const brief = { goal: '> 할인 고치기', blocked: ['요청 실패'], next: ['부분 환불을 허용할까요?', '문구 정리'], done: [] };
  assert.deepEqual(groups({ brief, run: { status: 'error' } }), [['남은 문제', '요청 실패'], ['다음 할 일', '부분 환불을 허용할까요?', '문구 정리']]);
  assert.deepEqual(groups({ brief, run: { status: 'done' }, messages: [{ author: 'user' }, { author: 'claude', questions: ['부분 환불을 허용할까요?'] }] }), [['다음 할 일', '문구 정리']]);
  assert.deepEqual(groups({ brief: { goal: '> 할인 고치기' }, messages: [] }), [['요청', '할인 고치기']], '다른 앱에서 가져온 세션');
  assert.equal(groups({ brief: { goal: '할인 고치기' } }), undefined);
});

test('요청이 없는 세션에는 막대가 없다', t => {
  const view = page(t, { brief: { goal: '할인 고치기', next: ['문구 정리'] } });
  view.talk([['claude', 'a1', '가져온 답', -900, 400]]);
  assert.deepEqual([view.text(), view.$('session-summary-body').textContent], [null, '요청할인 고치기다음 할 일문구 정리']);
});

test('마지막 결과의 요청은 그 실행을 시작한 말이고, 실행 중에 보탠 말이 아니다', () => {
  const messages = [{ id: 'u1', author: 'user', runId: 'r1' }, { id: 'u2', author: 'user', runId: 'r2' }, { id: 'u3', author: 'user', runId: 'r2', steering: true }, { id: 'a', author: 'claude', runId: 'r2' }];
  assert.equal(askedFor({ messages, run: { id: 'r2' } }).id, 'u2');
  assert.equal(askedFor({ messages, run: { id: 'followed' } }).id, 'u3', '스스로 이어서 한 실행');
  assert.equal(askedFor({ messages: [], run: { id: 'r2' } }), undefined);
});

// selectRoom은 그리다 난 오류를 삼키므로, 끝까지 갔는지는 connectRoom이 불렸는지로 봅니다.
function opener(t, row) {
  const before = globalThis.document, doc = fakeDocument(), log = [];
  globalThis.document = doc;
  t.after(() => { globalThis.document = before; });
  const messages = [{ id: 'u1', author: 'user', runId: 'old' }, { id: 'u2', author: 'user', runId: 'r' }];
  const room = { id: 'b', messages, history: [{ id: 'old' }], run: { id: 'r', status: 'done' } };
  const scope = {
    room: { id: 'a' }, rooms: [{ id: 'b', updatedAt: '2026-01-02T00:00:00Z', ...row }], opening: null, followAfter: 60, staticPreview: false, switched: 0, drafts: new Map(), unreadSince: '2026-01-01T00:00:00Z', foundMessage: undefined,
    isUnread, askedFor, api: async () => room, byId: (list, id) => list.find(item => item.id === id), render: () => log.push('그림'), markSeen: () => log.push('읽음'), connectRoom: () => log.push('연결'),
    holdMessage: (id, unread = false) => { log.push([id, unread]); scope.foundMessage = { unread, item: { focus: () => log.push('요청에 초점') } }; }, showLatest: () => log.push('끝'),
  };
  scope.selectRoom = runPart(part('async function selectRoom(', '\n}\n'), scope);
  scope.openNotice = runPart(part('async function openNotice(', '\n}\n'), scope);
  return { log, scope };
}

test('읽지 않은 결과는 그 요청부터 열고, 읽었거나 실행 중이거나 찾아간 자리가 있으면 그대로 둔다', async t => {
  const open = async (row, target) => { const { log, scope } = opener(t, row); await scope.selectRoom('b', target); return log; };
  assert.deepEqual(await open({ seen: false }), ['그림', ['u2', true], '읽음', '연결'], '그린 뒤, 읽음으로 바꾸기 전에 옮긴다');
  assert.deepEqual(await open({ seen: true }), ['그림', '읽음', '연결']);
  assert.deepEqual(await open({ seen: false, status: 'running' }), ['그림', '읽음', '연결']);
  assert.deepEqual(await open({ seen: false }, { messageId: 'u1' }), ['그림', '읽음', '연결', ['u1', false]], '메시지로 가는 링크');
});

// 자리는 [위, 높이]이고, 보이는 부분은 0에서 600px까지입니다.
function holder({ answer, end, divider = false }) {
  const scroll = { scrollTop: 0, scrollHeight: end, clientHeight: 600 }, went = [], asked = [];
  const part = name => ({ name, matches: selector => selector === '.day-divider' && name === '날짜', scrollIntoView({ block }) { went.push([name, block]); scroll.scrollTop = Math.min(answer[0], end - 600); } });
  const items = ['요청', ...(divider ? ['날짜'] : []), ...(answer ? ['답'] : [])].map(part);
  items.forEach((item, index) => { item.nextElementSibling = items[index + 1] || null; });
  const context = {
    $: () => scroll, document: { activeElement: null }, revealMessage: () => { scroll.scrollTop = 0; return items[0]; },
    onScreen: (item, least) => { asked.push([item.name, least]); return Math.min(600, answer[0] + answer[1]) - answer[0] >= Math.min(least, answer[1] / 2); },
  };
  runInNewContext(app.slice(app.indexOf('let foundMessage;'), app.indexOf('function patchLiveFeed(')) + '\nglobalThis.found = () => foundMessage;', context);
  return { ...context, found: context.found, scroll, went, asked, items };
}

test('요청이 화면보다 길어 답이 한 줄도 보이지 않으면 답부터 보인다', () => {
  const tall = holder({ answer: [1000, 2000], end: 3000 });
  tall.holdMessage('u', true);
  assert.deepEqual([tall.went, tall.asked, tall.found().item.name, tall.items[1].tabIndex], [[['답', 'start']], [['답', 48]], '답', -1]);
  assert.equal(tall.followsEnd(tall.scroll), false, '옮긴 자리를 지킨다');
  const plain = holder({ answer: [80, 2000], end: 3000 });
  plain.holdMessage('u', true);
  assert.deepEqual([plain.went, plain.found().item.name], [[], '요청']);
  const night = holder({ answer: [1000, 2000], end: 3000, divider: true });
  night.holdMessage('u', true);
  assert.deepEqual(night.went, [['답', 'start']], '날짜는 답이 아니다');
  const link = holder({ answer: [1000, 2000], end: 3000 });
  link.holdMessage('u');
  assert.deepEqual([link.went, link.found().item.name], [[], '요청'], '찾아간 메시지는 그 메시지를 보인다');
  const alone = holder({ end: 3000 });
  alone.holdMessage('u', true);
  assert.equal(alone.found().item.name, '요청');
});

test('읽지 않은 결과가 끝까지 보이면 그 자리를 지키지 않고 이어서 온 글을 따라간다', () => {
  const at = (end, unread) => { const view = holder({ answer: [80, 100], end }); view.holdMessage('u', unread); return view.followsEnd(view.scroll); };
  assert.deepEqual([at(600, true), at(679, true), at(680, true)], [true, true, false]);
  assert.equal(at(1400, true), false, '긴 답은 읽던 자리를 지킨다');
  const link = holder({ answer: [80, 100], end: 600 });
  link.document.activeElement = link.items[0];
  link.holdMessage('u');
  assert.equal(link.followsEnd(link.scroll), false, '찾아간 메시지는 끝이 가까워도 지킨다');
});

test('알림에서 연 다른 세션은 요청에서 시작하고, 보던 세션과 읽은 세션은 끝을 보인다', async t => {
  const unread = opener(t, { seen: false });
  await unread.scope.openNotice('b');
  assert.deepEqual(unread.log.slice(-2), ['연결', '요청에 초점']);
  const seen = opener(t, { seen: true });
  await seen.scope.openNotice('b');
  assert.equal(seen.log.at(-1), '끝');
  unread.log.length = 0;
  await unread.scope.openNotice('b');
  assert.deepEqual(unread.log, ['끝']);
});

test('막대는 대화를 밀지 않고, 간 자리와 막대 사이는 16px이다', () => {
  const bar = html.indexOf('<section id="room-brief"');
  assert.ok(bar > 0 && bar < html.indexOf('id="scroll"'), '대화 스크롤 밖에 있다');
  assert.match(rule('body:not(.native-ready) .request-bar'), /margin-bottom: calc\(-1 \* var\(--brief-h\)\);/);
  assert.match(rule('.request-bar-line'), / height: var\(--brief-h\);/, '겹치는 만큼이 곧 높이다');
  assert.match(rule('.request-bar'), /box-shadow: 0 1px 0 var\(--line\), 0 1px 0 var\(--paper\);/, '선이 비쳐 그 밑의 글자가 보이지 않는다');
  assert.doesNotMatch(rule('.request-bar'), /border/, '선이 높이를 늘리지 않는다');
  assert.match(rule('.conversation-stage > .conversation-scroll'), /scroll-padding-top: calc\(var\(--brief-h\) \+ 16px\);/);
  // 대화 안의 .sr-only가 문서를 늘리면, 메시지로 갈 때 화면 전체가 위로 밀렸습니다.
  assert.match(rule('.conversation-scroll'), /position: relative;/);
});

test('목록 버튼은 다른 메뉴처럼 보이고, 휴대폰의 목록에는 굴러가지 않는 제목과 닫기 버튼이 있다', () => {
  const [, toggle, label] = html.match(/(<button[^>]*id="request-count"[^>]*>)([\s\S]*?)<\/button>/);
  assert.match(toggle, /popovertarget="request-list" aria-haspopup="dialog" aria-expanded="false"/);
  assert.match(label, /^\s*목록\s*<svg /);
  assert.match(rule('.request-count'), / color: var\(--ink\);/);
  assert.match(rule('.request-count:is(:hover, [aria-expanded="true"])'), /background: var\(--surface-hover\);/);
  const list = html.slice(html.indexOf('<div id="request-list"'), html.indexOf('<div class="conversation-stage">'));
  assert.match(list, /^<div id="request-list" class="request-list anchored" popover role="dialog" aria-label="요청 목록">/);
  assert.match(list, /id="request-list-close" data-press="leave" popovertarget="request-list" popovertargetaction="hide" aria-label="닫기">/);
  assert.ok(list.indexOf('id="request-list-close"') < list.indexOf('<ol id="request-rows"'), '제목은 굴러가는 줄의 밖에 있다');
  assert.match(rule('.request-list-head'), /display: none;/);
  assert.match(css, /\n {2}\.request-list-head \{ display: flex;[^}]* height: var\(--touch-h\);/);
  assert.match(css, /\n {2}\.request-list-head > \.icon-button \{ width: var\(--touch-h\); height: var\(--touch-h\); \}/);
});

test('목록은 창에 들어가는 만큼 열두 줄까지 보이고, 높이는 줄의 배수라 더 있으면 끝의 줄이 반만 보인다', () => {
  assert.match(rule('.request-list'), /width: 320px;/);
  assert.match(css, /\n@media \(min-width: 1180px\) \{ \.request-list \{ width: 420px; \} \}/);
  assert.match(rule('.request-list.anchored:popover-open'), /max-height: calc\(min\(12 \* var\(--row-h\), round\(down, var\(--room\) - var\(--around\), var\(--row-h\)\)\) \+ var\(--around\)\);/);
  assert.match(rule('.request-list.is-long'), /--end: calc\(var\(--row-h\) \/ 2\);/);
  assert.match(rule('.request-rows'), /position: relative;.* padding: var\(--end\) 4px;.* scroll-padding-block: var\(--end\);.* transition: none;/, '여는 때 잰 값이 그 프레임에 쓰인다');
  assert.match(rule('.request-row'), / height: var\(--row-h\);/);
});

test('화면은 요청을 요청이라고만 부르고, 요청의 자리를 알리던 점은 남지 않았다', () => {
  for (const name of [...readdirSync(new URL('../public/', import.meta.url)).filter(file => file.endsWith('.js')), 'index.html', 'styles.css']) assert.doesNotMatch(read(name), /시킨 일|diff-rail/u, name);
});
