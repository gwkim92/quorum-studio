// 검색 창(⌘K): 치고 Enter를 누르면 보이는 첫 줄이 열린다. 세션이 먼저이고, 같은 요청은 한 번만 보인다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { highlightParts } from '../public/markdown-text.js';
import { createSearchController } from '../public/search-ui.js';
import { fakeDocument } from './fixtures/dom.js';

const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');

const session = (id, name, day, more = {}) => ({ id, name, workspace: '/work/shop-web', updatedAt: `2026-12-${day}T01:00:00Z`, ...more });
const sessions = [
  session('old', '오래된 세션', '01'),
  session('now', '지금 보는 세션', '20'),
  session('pay', '결제 화면 점검', '19', { status: 'error' }),
  session('hook', '웹훅 재시도 설계', '18', { workspace: '/work/payment-api' }),
];

function palette(t, { rooms = sessions, current = 'now', answer = { runs: [], messages: [] }, actions } = {}) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const doc = fakeDocument();
  globalThis.document = doc;
  const add = (tag, id, parent = doc.body) => { const item = Object.assign(doc.createElement(tag), { id }); parent.append(item); return item; };
  const dialog = add('dialog', 'run-search-dialog');
  const query = add('input', 'run-search-query', dialog);
  const status = add('p', 'run-search-status', dialog);
  const results = add('div', 'run-search-results', dialog);
  const openers = [add('button', 'open-run-search'), add('button', 'open-run-search-mobile')];
  const opened = [], ran = [], asked = [];
  const controller = createSearchController({
    $: doc.getElementById, node: doc.node, button: doc.button, highlightParts, runDate: value => value,
    statusText: (item, text) => { item.textContent = text; },
    people: { user: { name: '나' }, codex: { name: '코덱' } }, modeNames: {}, runLabel: () => '완료',
    api: async path => { asked.push(new URL(path, 'http://x').searchParams.get('q')); return typeof answer === 'function' ? answer() : answer; },
    selectRoom: async (id, target = {}) => { opened.push({ id, ...target }); return true; },
    getRooms: () => rooms, getRoom: () => rooms.find(item => item.id === current),
    getQuickActions: () => actions || [
      { label: '터미널 열기', keywords: 'terminal', keys: '⌘J', run: () => ran.push('terminal') },
      { label: '새 세션', run: () => ran.push('new') },
    ],
  });
  const settle = async () => { t.mock.timers.tick(250); for (let i = 0; i < 5; i++) await Promise.resolve(); };
  const options = () => results.querySelectorAll('[role="option"]');
  const chosen = () => options().filter(item => item.getAttribute('aria-selected') === 'true').map(item => item.textContent);
  const type = async (text, { composing = false, wait = true } = {}) => { query.value = text; query.dispatch('input', { isComposing: composing }); if (wait) await settle(); };
  const press = async (key, more = {}) => { const event = query.dispatch('keydown', { key, ...more }); await settle(); return event; };
  openers[0].focus();
  controller.showRunSearch();
  return { doc, dialog, query, status, results, openers, opened, ran, asked, controller, settle, options, chosen, type, press };
}

test('빈 검색 창은 지금 세션을 뺀 최근 세션을 먼저 보이고 첫 줄을 골라 둔다', async t => {
  const { options, chosen, press, opened, asked } = palette(t);
  assert.deepEqual(options().slice(0, 3).map(item => item.textContent.replace(/\s+/g, ' ').trim()), ['결제 화면 점검실패shop-web', '웹훅 재시도 설계payment-api', '오래된 세션shop-web'], '상태는 그림과 낱말로, 프로젝트는 이름으로');
  assert.ok(options().at(-1).textContent.includes('새 세션'), '명령은 세션 아래에 있다');
  assert.equal(chosen().length, 1);
  assert.match(chosen()[0], /결제 화면 점검/);
  await press('Enter');
  assert.deepEqual(opened.map(item => item.id), ['pay']);
  assert.deepEqual(asked, [], '빈 검색어로 호스트에 묻지 않는다');
});

test('세션 이름을 치고 바로 Enter를 누르면 그 세션이 열린다', async t => {
  const { type, press, opened, chosen } = palette(t);
  await type('결제 점검', { wait: false });
  assert.match(chosen()[0], /결제 화면 점검/, '떨어진 낱말로도 찾는다');
  await type('웹훅', { wait: false });
  assert.match(chosen()[0], /웹훅 재시도 설계/, '이미 아는 세션은 호스트의 답을 기다리지 않는다');
  await press('Enter');
  assert.deepEqual(opened.map(item => item.id), ['hook']);
});

test('결과가 오기 전에 누른 Enter는 첫 결과가 오면 연다', async t => {
  const { type, press, opened, query, controller } = palette(t, { answer: { runs: [], messages: [{ roomId: 'old', roomName: '오래된 세션', messageId: 'm1', author: 'codex', text: '배송비 계산을 고쳤습니다', at: '2026-12-01T00:00:00Z' }] } });
  await type('배송비', { wait: false });
  await press('Enter');
  assert.deepEqual(opened.map(({ id, messageId }) => [id, messageId]), [['old', 'm1']]);
  controller.showRunSearch();
  await type('배송', { wait: false });
  query.dispatch('keydown', { key: 'Enter' });
  await type('배송비 정책');
  assert.equal(opened.length, 1, '그 뒤에 검색어를 고치면 열지 않는다');
});

test('같은 요청은 한 줄만 보이고, 고르면 대화의 그 자리로 간다', async t => {
  const request = '할인 쿠폰을 쓰면 결제 금액이 달라져', at = '2026-12-10T00:00:00Z';
  const run = { roomId: 'old', roomName: '오래된 세션', runId: 'r1', request, startedAt: at, matchedPaths: [] };
  const { type, options, press, opened } = palette(t, { answer: {
    runs: [run, { ...run, runId: 'r0', request: '쿠폰 문구만 바꿔줘', startedAt: '2026-11-01T00:00:00Z' }, { ...run, runId: 'r2', request: '이름만 맞는 실행', startedAt: '2026-11-02T00:00:00Z' }],
    messages: [{ roomId: 'old', roomName: '오래된 세션', messageId: 'm1', author: 'user', text: request, at }],
  } });
  await type('쿠폰');
  assert.equal(options().filter(item => item.textContent.includes('할인 쿠폰')).length, 1);
  assert.equal(options().length, 2, '대화에서 못 찾은 요청은 남고, 검색어가 없는 실행은 빠진다');
  await press('Enter');
  assert.deepEqual([opened[0].id, opened[0].messageId], ['old', 'm1']);
  options()[1].click();
  await t.mock.timers.tick(0);
  assert.deepEqual([opened[1].runId, opened[1].atRequest], ['r0', true], '실행 기록 창이 아니라 요청한 자리로 간다');
});

test('변경한 파일은 대화보다 먼저 보이고, 고르면 그 실행의 변경 내용을 연다', async t => {
  const { type, press, opened, chosen, options } = palette(t, { answer: {
    runs: [{ roomId: 'pay', roomName: '결제 화면 점검', runId: 'r1', request: '버튼 고쳐줘', startedAt: '2026-12-10T00:00:00Z', matchedPaths: ['src/cart.js'] }],
    messages: [{ roomId: 'pay', roomName: '결제 화면 점검', messageId: 'm2', author: 'codex', at: '2026-12-10T00:01:00Z', text: '…니다.** ### 바뀐 파일 | 파일 | 내용 | | --- | --- | | `src/cart.js` | 순서 수정 | ```js return 1; ```' }],
  } });
  await type('cart.js');
  assert.match(chosen()[0], /src\/cart\.js/);
  assert.match(options()[1].textContent, /^…니다\. 바뀐 파일 · 파일 · 내용 · src\/cart\.js · 순서 수정 · return 1;/, '표와 코드의 기호는 글에서 뺀다');
  await press('Enter');
  assert.deepEqual([opened[0].runId, opened[0].atRequest], ['r1', undefined]);
});

test('한글을 조합하는 동안에는 결과만 보이고 골라 두지 않으며, 조합을 끝내면 첫 줄을 고른다', async t => {
  const { query, type, options, chosen, press, opened } = palette(t);
  query.dispatch('compositionstart');
  await type('웹훅', { composing: true });
  assert.equal(options().length, 1, '조합 중에도 결과가 보인다');
  assert.deepEqual(chosen(), []);
  await press('Enter', { isComposing: true, keyCode: 229 });
  assert.deepEqual(opened, [], '조합을 끝내는 Enter는 아무것도 열지 않는다');
  query.dispatch('compositionend');
  assert.equal(chosen().length, 1);
  await press('Enter');
  assert.deepEqual(opened.map(item => item.id), ['hook']);
});

test('결과가 오기 전에 한글 조합을 끝낸 Enter는 찾은 것을 열지 않고, 조합 없이 누른 Enter는 연다', async t => {
  const answer = { runs: [{ roomId: 'pay', roomName: '결제 화면 점검', runId: 'r1', request: '영수증 문구', startedAt: '2026-12-10T00:00:00Z', matchedPaths: ['src/receipt.js'] }], messages: [] };
  const { query, type, options, opened, settle } = palette(t, { answer });
  query.dispatch('compositionstart');
  await type('영수증', { composing: true, wait: false });
  assert.equal(options().length, 0);
  query.dispatch('keydown', { key: 'Enter', isComposing: true, keyCode: 229 });
  query.dispatch('compositionend');
  await settle();
  assert.deepEqual([options().length, opened], [1, []]);
  await type('영수증 문구', { wait: false });
  query.dispatch('keydown', { key: 'Enter' });
  await settle();
  assert.equal(opened.length, 1);
});

test('설정을 바꾸는 명령은 저절로 골라지지 않고, 화살표로 고른 뒤에만 실행된다', async t => {
  const ran = [];
  const { type, press, chosen } = palette(t, { actions: [{ label: '알림음 끄기', changes: true, run: () => ran.push('sound') }] });
  await type('알림음');
  assert.deepEqual(chosen(), []);
  await press('Enter');
  assert.deepEqual(ran, []);
  await press('ArrowDown');
  await press('Enter');
  assert.deepEqual(ran, ['sound']);
});

test('명령을 실행하면 초점을 되돌리지 않고, 그냥 닫으면 연 단추로 돌아간다', async t => {
  const { doc, type, press, openers, controller, query, dialog } = palette(t, { actions: [{ label: '터미널', run: () => doc.getElementById('terminal-input').focus() }] });
  doc.body.append(Object.assign(doc.createElement('input'), { id: 'terminal-input' }));
  await type('터미널');
  await press('Enter');
  assert.equal(doc.activeElement.id, 'terminal-input', '터미널 입력칸이 초점을 지킨다');
  openers[0].focus();
  controller.showRunSearch();
  assert.equal(query.value, '', '지난 검색어 뒤에 이어 쓰지 않는다');
  await press('Escape');
  assert.equal(dialog.open, false);
  assert.equal(doc.activeElement, openers[0]);
});

test('찾지 못한 검색은 이유를 보이고, 같은 말을 다시 치면 다시 찾는다', async t => {
  let broken = true;
  const { type, status, options, asked } = palette(t, { answer: () => {
    if (broken) throw new Error('offline');
    return { runs: [], messages: [{ roomId: 'old', roomName: '오래된 세션', messageId: 'm1', author: 'codex', text: '배송비 계산', at: '2026-12-01T00:00:00Z' }] };
  } });
  await type('배송비');
  assert.match(status.textContent, /찾지 못했습니다/);
  assert.ok(status.classList.contains('error'));
  broken = false;
  await type('배송비');
  assert.deepEqual(asked, ['배송비', '배송비']);
  assert.equal(options().length, 1);
  assert.ok(!status.classList.contains('error'));
});

test('이름이 같은 프로젝트가 둘일 때만 경로를 보인다', async t => {
  const { type, options } = palette(t, { rooms: [
    session('a', '메뉴 정리', '10', { workspace: '/work/alpha/web' }), session('b', '메뉴 추가', '11', { workspace: '/work/beta/web' }), session('c', '메뉴 삭제', '09', { workspace: '/work/shop' }),
  ], current: '' });
  await type('메뉴');
  const text = options().map(item => item.textContent);
  assert.match(text[0], /beta\/web/);
  assert.match(text[1], /alpha\/web/);
  assert.match(text[2], /shop$/);
  assert.doesNotMatch(text[2], /work\/shop/);
  // 경로가 길어도 세션 이름의 자리를 빼앗지 않는다. auto 열은 좁은 화면에서 이름을 0px까지 밀어낸다.
  const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
  for (const row of ['.palette-row {', '.palette-row.is-action, .palette-row.is-text {']) {
    const at = css.indexOf('\n' + row), rule = css.slice(at, css.indexOf('}', at));
    assert.match(rule, /grid-template-columns: (?:14px )?minmax\(0, 1fr\) fit-content\(40%\);/, row);
  }
});

test('검색 창은 입력칸에 초점을 둔 채 고른 줄을 읽어 주는 콤보 상자다', async t => {
  const input = html.match(/<input[^>]*id="run-search-query"[^>]*>/)[0];
  for (const part of ['role="combobox"', 'aria-controls="run-search-results"', 'aria-autocomplete="list"', 'aria-expanded=']) assert.ok(input.includes(part), part);
  assert.match(html, /id="run-search-results"[^>]*role="listbox"/);
  const { query, options, press } = palette(t);
  const active = () => options().find(item => item.id === query.getAttribute('aria-activedescendant'));
  assert.equal(active(), options()[0]);
  await press('ArrowDown');
  assert.equal(active(), options()[1]);
  await press('ArrowUp');
  await press('ArrowUp');
  assert.equal(active(), options().at(-1), '맨 위에서 위로 가면 맨 아래');
  assert.equal(options()[1].tabIndex, -1, 'Tab은 결과를 하나씩 지나지 않는다');
});

test('명령 이름은 화면의 단추 이름과 같고, 바로 바꾸는 명령은 따로 표시한다', () => {
  const block = app.slice(app.indexOf('const settingCommands ='), app.indexOf('const soundUi = createSoundController();'));
  assert.doesNotMatch(block, /3-AI|3사|리모트|\(Doctor\)|텔레메트리|원장|워크스페이스|방 |SOUL|WAL/);
  for (const name of ['새 세션', '세션 설정', '예약 실행', '지침 · 기억 파일', '외부 CLI 세션 가져오기', '연결 점검', '프로젝트 현황', '세션 메시지', '결정 기록', '모델별 결과']) {
    assert.ok(block.includes(`label: '${name}'`), name);
    assert.ok(html.includes(`>${name}<`), name + ' 단추');
  }
  const at = block.indexOf('function switchCommands'), switches = block.slice(at, block.indexOf('\n}\n', at));
  assert.match(switches, /changes: true/);
  assert.doesNotMatch(block.replace(switches, ''), /soundUi\.toggle|chooseTheme|selectLocaleChoice/);
});
