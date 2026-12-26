// 검색 창(⌘K): 치고 Enter를 누르면 보이는 첫 줄이 열린다. 세션이 먼저이고, 같은 요청은 한 번만 보인다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { highlightParts } from '../public/markdown-text.js';
import { commandKeys, createSearchController, pressedCommand } from '../public/search-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');

const session = (id, name, day, more = {}) => ({ id, name, workspace: '/work/shop-web', updatedAt: `2026-12-${day}T01:00:00Z`, ...more });
const sessions = [
  session('old', '오래된 세션', '01'),
  session('now', '지금 보는 세션', '20'),
  session('pay', '결제 화면 점검', '19', { status: 'error' }),
  session('hook', '웹훅 재시도 설계', '18', { workspace: '/work/payment-api' }),
];

function palette(t, { rooms = sessions, current = 'now', answer = { runs: [], messages: [] }, actions, ...more } = {}) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const doc = fakeDocument();
  globalThis.document = doc;
  const add = (tag, id, parent = doc.body) => { const item = Object.assign(doc.createElement(tag), { id }); parent.append(item); return item; };
  const dialog = add('dialog', 'run-search-dialog');
  const query = add('input', 'run-search-query', dialog);
  const status = add('p', 'run-search-status', dialog);
  const results = add('div', 'run-search-results', dialog);
  const keys = add('span', 'run-search-keys', dialog);
  const openers = [add('button', 'open-run-search'), add('button', 'open-run-search-mobile')];
  const opened = [], ran = [], asked = [], sent = [];
  const controller = createSearchController({
    $: doc.getElementById, node: doc.node, button: doc.button, highlightParts, runDate: value => value,
    statusText: (item, text) => { item.textContent = text; },
    people: { user: { name: '나' }, codex: { name: '코덱' } }, modeNames: {}, runLabel: () => '완료',
    api: async path => { const { searchParams } = new URL(path, 'http://x'); asked.push(searchParams.get('q')); sent.push([...searchParams.keys()]); return typeof answer === 'function' ? answer() : answer; },
    selectRoom: async (id, target = {}) => { opened.push({ id, ...target }); return true; },
    getRooms: () => rooms, getRoom: () => rooms.find(item => item.id === current),
    getQuickActions: () => (typeof actions === 'function' ? actions() : actions) || [
      { label: '터미널 열기', keywords: 'terminal', keys: '⌘J', run: () => ran.push('terminal') },
      { label: '새 세션', run: () => ran.push('new') },
    ],
    ...more,
  });
  const settle = async () => { t.mock.timers.tick(250); for (let i = 0; i < 5; i++) await Promise.resolve(); };
  const options = () => results.querySelectorAll('[role="option"]');
  const chosen = () => options().filter(item => item.getAttribute('aria-selected') === 'true').map(item => item.textContent);
  const type = async (text, { composing = false, wait = true } = {}) => { query.value = text; query.dispatch('input', { isComposing: composing }); if (wait) await settle(); };
  const press = async (key, more = {}) => { const event = query.dispatch('keydown', { key, ...more }); await settle(); return event; };
  openers[0].focus();
  controller.showRunSearch();
  return { doc, dialog, query, status, results, keys, openers, opened, ran, asked, sent, controller, settle, options, chosen, type, press };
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
  const [file, talk] = options().map(item => item.querySelector('.palette-side'));
  assert.equal(file.textContent, 'shop-web · 결제 화면 점검 · 2026-12-10T00:00:00Z · 버튼 고쳐줘');
  assert.equal(talk.textContent, 'shop-web · 결제 화면 점검 · 코덱 · 2026-12-10T00:01:00Z');
  // 휴대폰에서는 요청의 글이 날짜까지 밀어내므로 뺍니다.
  assert.equal(file.querySelector('.palette-request').textContent, ' · 버튼 고쳐줘');
  assert.match(css, /\n@media \(max-width: 620px\) \{\n(?:  .*\n)*  \.palette-request \{ display: none; \}\n/);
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
  // 자주 쓰는 명령(frequentCommands)이 설정 항목보다 앞에 따로 놓였다.
  const block = app.slice(app.indexOf('const changesButton ='), app.indexOf('const soundUi = createSoundController();'));
  assert.doesNotMatch(block, /3-AI|3사|리모트|\(Doctor\)|텔레메트리|원장|워크스페이스|방 |SOUL|WAL/);
  for (const name of ['새 세션', '세션 설정', '예약 실행', '지침 · 기억 파일', '외부 CLI 세션 가져오기', '연결 점검', '프로젝트 현황', '세션 메시지', '결정 기록', '모델별 결과']) {
    assert.ok(block.includes(`label: '${name}'`), name);
    assert.ok(html.includes(`>${name}<`), name + ' 단추');
  }
  const at = block.indexOf('function switchCommands'), switches = block.slice(at, block.indexOf('\n}\n', at));
  assert.match(switches, /changes: true/);
  assert.doesNotMatch(block.replace(switches, ''), /soundUi\.toggle|chooseTheme|selectLocaleChoice/);
});

const commit = { roomId: 'old', runId: 'r7', sha: '58eb14a', subject: '쿠폰 할인을 상품 금액에만 적용', at: '2026-12-10T00:00:00Z' };

test('커밋은 파일 다음, 대화 앞에 보이고, 고르면 그 커밋을 만든 실행을 연다', async t => {
  const { type, press, opened, options, results, sent } = palette(t, { findsCommits: true, answer: {
    runs: [{ roomId: 'pay', roomName: '결제 화면 점검', runId: 'r1', request: '고쳐줘', startedAt: commit.at, matchedPaths: ['src/coupon.js'] }],
    messages: [{ roomId: 'pay', roomName: '결제 화면 점검', messageId: 'm1', author: 'codex', text: '쿠폰을 봤습니다', at: commit.at }], commits: [commit],
  } });
  await type('58eb');
  assert.deepEqual(results.querySelectorAll('.palette-group').map(item => item.getAttribute('aria-label')), ['변경한 파일', '커밋', '대화']);
  assert.match(options()[1].textContent, /58eb14a · 쿠폰 할인을 상품 금액에만 적용shop-web · 오래된 세션 · 2026-12-10/);
  assert.equal(options()[1].querySelector('mark').textContent, '58eb');
  assert.deepEqual(sent, [['q', 'commits']]);
  await press('ArrowDown');
  await press('Enter');
  assert.deepEqual([opened[0].id, opened[0].runId, opened[0].atRequest], ['old', 'r7', undefined]);
});

test('커밋을 보내지 않는 호스트와 짝지은 기기에서는 지금까지처럼 찾는다', async t => {
  const { type, results, sent } = palette(t, { answer: { runs: [], messages: [{ roomId: 'pay', roomName: '결제 화면 점검', messageId: 'm1', author: 'codex', text: '쿠폰을 봤습니다', at: commit.at }] } });
  await type('쿠폰');
  assert.deepEqual(sent, [['q']], '짝지은 기기에는 q만 허용된다');
  assert.deepEqual(results.querySelectorAll('.palette-group').map(item => item.getAttribute('aria-label')), ['대화']);
});

test('상태 말로 세션을 찾고, 그 줄은 왜 찾았는지 상태를 글로 보인다', async t => {
  const { type, options } = palette(t, { rooms: [
    session('fail', '영수증 저장', '10', { status: 'error' }), session('ask', '환불 화면', '09', { awaitingReply: true, status: 'done' }),
    session('allow', '배송 조회', '08', { status: 'running', attention: 'approval' }), session('fix', '결제창', '07', { status: 'done', state: 'needs_fix', attention: 'review' }),
    session('run', '초성 검색', '06', { status: 'running' }), session('limit', '정산 배치', '05', { status: 'error', limited: true }),
    session('done', '회원 정렬', '04', { status: 'done' }), session('left', '업로드', '03', { status: 'done', uncommitted: 2 }),
    session('calm', '포인트 적립', '02', { status: 'done', state: 'unverified', settled: true, quiet: true }), session('dropped', '적립 취소', '01', { status: 'done', state: 'unverified', settled: true }),
  ] });
  const found = async text => { await type(text); return options().map(item => item.dataset.key.replace('room:', '')); };
  assert.deepEqual(await found('실패'), ['fail'], '한도로 멈춘 세션은 실패가 아니다');
  assert.match(options()[0].textContent, /실패 · shop-web$/);
  assert.deepEqual(await found('답변 필요'), ['ask']);
  assert.deepEqual(await found('답변 대기'), ['ask'], '목록에 적힌 말로도 찾는다');
  assert.deepEqual(await found('허락 필요'), ['allow']);
  assert.deepEqual(await found('고칠 것 있음'), ['fix']);
  assert.deepEqual(await found('고칠것'), ['fix'], '붙여 써도, 앞부분만 써도 찾는다');
  assert.deepEqual(await found('실행 중'), ['run']);
  assert.deepEqual(await found('커밋 전'), ['left']);
  assert.match(options()[0].textContent, /커밋 전 · shop-web$/);
  assert.deepEqual(await found('검증 안 됨'), ['calm'], '볼 일이 아니어도 줄에 적힌 말로 찾고, 뺀 세션은 찾지 않는다');
  assert.match(options()[0].textContent, /검증 안 됨 · shop-web$/);
  assert.deepEqual(await found('커밋'), [], '커밋을 찾는 말에 커밋 전인 세션을 모두 늘어놓지 않는다');
  assert.deepEqual(await found('완료'), [], '끝난 세션은 거의 전부라 찾아도 가려내지 못한다');
  assert.deepEqual(await found('실'), [], '한 글자로는 상태를 찾지 않는다');
});

test('실행 중인 세션은 목록의 줄에 적힌 말로도 찾는다', async t => {
  const running = (id, day, progress, more) => session(id, id, day, { status: 'running', state: 'running', progress, ...more });
  const { type, options } = palette(t, { rooms: [
    running('one', '10', { stage: 'work' }), running('many', '09', { stage: 'work', index: 1, count: 3 }), running('check', '08', { stage: 'review' }),
    running('quiet', '07', { stage: 'work', quietSince: '2026-12-07T00:00:00Z' }), running('crowd', '06', { stage: 'work', index: 3, count: 14 }),
    running('allow', '05', { stage: 'work' }, { attention: 'approval' }), session('done', '끝난 일', '04', { status: 'done' }),
  ] });
  const found = async text => { await type(text); return options().map(item => item.dataset.key.replace('room:', '')); };
  assert.deepEqual(await found('작업'), ['one', 'many', 'quiet', 'crowd']);
  assert.deepEqual(await found('작업 중'), ['one', 'many', 'quiet', 'crowd'], '차례를 적은 줄도 작업 중이다');
  assert.match(options()[1].textContent, /작업 1\/3 · shop-web$/, '찾은 줄은 목록과 같은 말을 적는다');
  assert.deepEqual(await found('검토 중'), ['check']);
  assert.deepEqual(await found('1/3'), ['many']);
  assert.deepEqual(await found('1/'), ['many']);
  assert.deepEqual(await found('작업 3/14'), ['crowd']);
  assert.deepEqual(await found('응답 없음'), ['quiet']);
  assert.deepEqual(await found('실행 중'), ['one', 'many', 'check', 'quiet', 'crowd'], '실행 중은 모두 찾고, 허락을 기다리는 세션은 허락 필요로 찾는다');
});

test('기다리는 세션은 최근 세션에서도 상태를 프로젝트보다 먼저, 목록과 같은 색으로 말한다', t => {
  const { options } = palette(t, { rooms: [
    session('fail', '영수증', '10', { status: 'error', state: 'failed', attention: 'failed', workspace: '/work/payment-api' }), session('ask', '환불', '09', { status: 'done', state: 'reply' }),
    session('quiet', '초성', '08', { status: 'running', progress: { stage: 'work', quietSince: '2026-12-08T00:00:00Z' } }), session('run', '정렬', '07', { status: 'running', progress: { stage: 'work' } }),
    session('done', '업로드', '06', { status: 'done', uncommitted: 2 }), session('dropped', '정산', '05', { status: 'error', state: 'failed', settled: true }),
  ], actions: [] });
  const side = item => item.querySelector('.palette-side'), icon = item => item.querySelector('.us-status-icon').className.split('is-')[1];
  assert.deepEqual(options().map(item => side(item).textContent), ['실패 · payment-api', '답변 대기 · shop-web', '응답 없음 · shop-web', 'shop-web', 'shop-web', 'shop-web']);
  assert.deepEqual(options().map(item => side(item).querySelector('.palette-state')?.dataset.tone), ['danger', 'attention', 'attention', undefined, undefined, undefined]);
  for (const tone of ['attention', 'danger']) assert.match(css, new RegExp(`:is\\(\\.room-link \\.session-time, \\.palette-state, \\.request-row-state\\)\\[data-tone="${tone}"\\] \\{ color: `));
  assert.deepEqual(options().map(icon), ['failed', 'reply', 'review', 'running', 'done', 'failed']);
  assert.deepEqual(options().map(item => item.classList.contains('is-quiet')), [false, false, false, false, true, true], '끝났거나 뺀 세션의 그림은 두 곳 모두 회색이다');
  assert.match(css, /\.palette-row\.is-quiet \.us-status-icon \{ color: var\(--muted\); \}/);
  assert.equal(options()[0].querySelector('.sr-only'), null, '보이는 상태를 한 번 더 읽지 않는다');
});

test('이름에 상태 말이 든 세션이 먼저이고, 그 줄에는 상태를 되풀이하지 않는다', async t => {
  const { type, options } = palette(t, { rooms: [session('state', '영수증 저장', '10', { status: 'error' }), session('name', '실패 알림 문구', '01', { status: 'done' })] });
  await type('실패');
  assert.deepEqual(options().map(item => item.dataset.key), ['room:name', 'room:state']);
  assert.match(options()[0].textContent, /shop-web$/);
  assert.doesNotMatch(options()[0].textContent, / · shop-web$/);
});

test('빈 창에는 자주 쓰는 명령만 보이고, 나머지는 치면 찾는다', async t => {
  const { options, type } = palette(t, { rooms: [], actions: [{ label: '설정', run() {} }, { label: '원격 접속', hint: '설정', typed: true, run() {} }] });
  assert.deepEqual(options().map(item => item.textContent), ['설정']);
  await type('원격');
  assert.deepEqual(options().map(item => item.textContent), ['원격 접속설정']);
});

test('빈 창의 명령 아래에는 더 찾는 법을 적고, 그 줄은 고를 수 없다', async t => {
  const { results, options, status, type } = palette(t);
  const note = () => results.querySelector('.palette-note');
  assert.equal(note().textContent, '이름을 입력하면 명령을 더 찾습니다.');
  assert.deepEqual([note().parentElement.getAttribute('aria-label'), note().parentElement.children.at(-1)], ['명령', note()]);
  assert.equal(note().getAttribute('role'), null);
  assert.ok(!options().includes(note()));
  assert.match(status.textContent, /이름을 입력하면 명령을 더 찾습니다\.$/, '화면 읽기 프로그램에도 알린다');
  await type('터미널');
  assert.equal(note(), null);
});

test('결과가 없으면 키 안내는 닫는 키만 말한다', async t => {
  const { keys, type } = palette(t), all = '↑↓ 이동 · Enter 열기 · Esc 닫기';
  assert.ok(html.includes(`id="run-search-keys">${all}<`));
  assert.equal(keys.textContent, all);
  await type('없는 말', { wait: false });
  assert.equal(keys.textContent, all, '찾는 동안에는 깜박이지 않는다');
  await type('없는 말');
  assert.equal(keys.textContent, 'Esc 닫기');
  await type('결제');
  assert.equal(keys.textContent, all);
});

test('명령이 할 일의 대상은 오른쪽에 적고, 그 이름으로는 명령을 찾지 않는다', async t => {
  const { options, type } = palette(t, { rooms: [], actions: [{ label: '실행 중단', target: '초성 검색', changes: true, run() {} }] });
  assert.equal(options()[0].querySelector('.palette-side').textContent, '초성 검색');
  await type('초성');
  assert.equal(options().length, 0);
});

test('검색을 닫으면 누른 단추를 화면의 초점 규칙에 넘긴다', async t => {
  const back = [];
  const { doc, press, openers, controller } = palette(t, { returnFocus: item => back.push(item) });
  await press('Escape');
  assert.deepEqual(back, [openers[0]], '키로 열었으면 초점이 있던 자리');
  // Safari는 누른 단추에 초점을 두지 않는다. 휴대폰의 ⋯ 안에서 연 검색도 그 단추를 알아야 ⋯로 돌아간다.
  doc.activeElement = doc.body;
  openers[1].click();
  await press('Escape');
  assert.equal(back[1], openers[1]);
  controller.showRunSearch();
  await press('ArrowDown');
  controller.closeIfOpen();
  assert.equal(back.length, 2, '고른 세션이나 명령이 초점을 가져간다');
});

test('고른 뒤에 이어 누른 Enter가 초점이 돌아간 단추를 누르지 않게 쉰다', async t => {
  const resting = [];
  const { doc, dialog, press, openers } = palette(t, { rooms: [], rest: item => resting.push(item), actions: [{ label: '변경 보기', run() {} }] });
  dialog.addEventListener('close', () => { doc.activeElement = openers[0]; });
  await press('Enter');
  assert.deepEqual(resting, [openers[0]]);
});

const keydown = (code, more = {}) => ({ code, key: '', altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, repeat: false, getModifierState: () => false, ...more });

test('단축키는 글쇠의 자리로 가리고, 브라우저가 이미 쓰는 키는 두지 않는다', () => {
  const mac = { altKey: true, metaKey: true }, other = { altKey: true, ctrlKey: true };
  assert.equal(pressedCommand(keydown('KeyG', { ...mac, key: 'ㅎ' }), true), 'changes', '한글 자판에서도 같은 자리');
  // Chrome은 Mac에서 ⌥⌘N을 분할 보기에, ⌥⌘↓를 창 안의 영역 옮기기에 쓴다.
  assert.deepEqual(Object.keys(commandKeys(true)), ['changes']);
  assert.deepEqual(['KeyN', 'ArrowDown'].map(code => pressedCommand(keydown(code, mac), true)), [undefined, undefined]);
  assert.deepEqual(['KeyN', 'ArrowDown', 'KeyG'].map(code => pressedCommand(keydown(code, other), false)), ['create', 'next', 'changes']);
  assert.deepEqual(Object.values(commandKeys(false)).map(({ label }) => label), ['Ctrl+Alt+N', 'Ctrl+Alt+↓', 'Ctrl+Alt+G']);
  for (const [name, more] of Object.entries({
    AltGr: { getModifierState: key => key === 'AltGraph' }, '누르고 있는 키': { repeat: true }, '한글 조합': { isComposing: true }, '조합을 끝내는 키': { keyCode: 229 }, Shift: { shiftKey: true }, '다른 컴퓨터의 키': { metaKey: true },
  })) assert.equal(pressedCommand(keydown('KeyG', { ...other, ...more }), false), undefined, name);
  assert.equal(pressedCommand(keydown('KeyG', other), true), undefined);
  assert.equal(pressedCommand(keydown('KeyG', { ctrlKey: true }), false), undefined);
});

// app.js의 문서 전체 키 처리를 그대로 돌립니다.
function pageKeys({ touch = false, drawer = '', opening = null, menu = null } = {}) {
  const doc = fakeDocument(), find = doc.querySelector;
  doc.querySelector = selector => (selector === ':popover-open' ? menu : find(selector));
  const add = (tag, id, parent = doc.body) => { const item = Object.assign(doc.createElement(tag), { id }); parent.append(item); return item; };
  const at = app.indexOf('function pageKey(event) {');
  const did = [], button = add('button', 'some-button');
  add('textarea', 'draft');
  add('input', 'terminal-input', add('section', 'terminal-drawer'));
  const run = runPart(app.slice(at, app.indexOf('\n}\n', at) + 2).replace(/^function pageKey/u, 'function'), {
    document: doc, $: doc.getElementById, apple: false, pressedCommand, opening, room: { id: 'r' },
    touchScreen: { matches: touch }, drawers: { current: () => drawer, close: () => did.push('drawer') },
    keyCommands: { create: () => did.push('create'), next: () => did.push('next'), changes: () => did.push('changes') },
    startWriting: () => { if (!touch) { did.push('draft'); doc.getElementById('draft').focus(); } },
    searchUi: { showRunSearch: () => did.push('search') }, terminalUi: { toggle: () => did.push('terminal') },
  });
  const press = (code, more) => { const event = { ...keydown(code, { key: code, ...more }), defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, ...(more?.defaultPrevented && { defaultPrevented: true }) }; run(event); return event; };
  button.focus();
  return { doc, did, press, button, add };
}

test('단축키는 창이 열렸거나 터미널에 있을 때 아무 일도 하지 않는다', () => {
  const chord = { altKey: true, ctrlKey: true };
  const { doc, did, press, add, button } = pageKeys();
  assert.equal(press('KeyG', chord).defaultPrevented, true);
  press('KeyN', chord);
  press('ArrowDown', chord);
  assert.deepEqual(did, ['changes', 'create', 'next']);
  doc.getElementById('terminal-input').focus();
  assert.equal(press('KeyG', chord).defaultPrevented, false, '터미널에서는 그 프로그램의 키다');
  button.focus();
  const dialog = add('dialog', 'some-dialog');
  dialog.setAttribute('open', '');
  press('KeyN', chord);
  assert.equal(did.length, 3);
});

test('Esc는 한 번에 한 가지만 한다: 열린 서랍을 닫고, 열린 것이 없으면 메시지 입력칸으로 간다', () => {
  const escape = options => { const page = pageKeys(options); page.press('Escape'); return page.did; };
  assert.deepEqual(escape(), ['draft']);
  assert.deepEqual(escape({ drawer: 'rooms' }), ['drawer']);
  assert.deepEqual(escape({ menu: {} }), [], '열린 목록은 브라우저가 닫는다');
  assert.deepEqual(escape({ touch: true }), [], '손가락 화면에서는 자판이 대화를 가린다');
  const { doc, did, press, add } = pageKeys();
  press('Escape', { defaultPrevented: true });
  press('Escape', { isComposing: true });
  doc.getElementById('terminal-input').focus();
  press('Escape');
  const field = add('input', 'code-filter');
  field.value = 'price';
  field.focus();
  press('Escape');
  assert.deepEqual(did, [], '쓰던 글이 든 다른 칸, 조합, 다른 곳이 이미 쓴 Esc는 그대로 둔다');
  add('dialog', 'some-dialog').setAttribute('open', '');
  doc.activeElement = doc.body;
  press('Escape');
  assert.deepEqual(did, []);
});

// 검색 창의 명령을 app.js에서 꺼내 돌립니다.
function commandsOf({ buttons = '', stop = {}, open = [], order = ['a', 'b', 'c', 'd'], current = 'b', git, running = false, mac = false, expanded = false, touch = false, more = {} } = {}) {
  const doc = fakeDocument();
  const did = [];
  const add = (tag, props, parent = doc.body) => { const item = doc.element(tag, props); parent.append(item); return item; };
  const list = add('div', { id: 'rooms' }), feed = add('div', { id: 'messages' });
  for (const id of order) add('button', { className: 'room-link', dataset: { roomId: id } }, list);
  for (const id of ['open-create', 'open-app-settings', 'stop', 'toggle-terminal']) add('button', { id }).addEventListener('click', () => did.push(id));
  Object.assign(doc.getElementById('stop'), { hidden: true }, stop);
  add('div', { id: 'changes-actions' });
  for (const name of buttons.split(' ').filter(Boolean)) {
    const item = add('button', { dataset: { action: name } }, add('article', { className: 'run-card' }, feed));
    if (expanded && name === 'view_changes') item.setAttribute('aria-expanded', 'true');
    item.addEventListener('click', () => did.push('card ' + name));
  }
  const from = app.indexOf('const changesButton ='), to = app.indexOf('const settingCommands =');
  assert.ok(from > 0 && to > from);
  const rooms = order.map(id => ({ id, status: open.includes(id) ? 'error' : 'done', ...(open.includes(id) && { attention: 'failed' }) }));
  const labels = app.slice(app.indexOf('const keyLabels ='), app.indexOf("for (const item of document.querySelectorAll('kbd')"));
  const page = {
    document: doc, $: doc.getElementById, commandKeys, apple: mac, touchScreen: { matches: touch }, commandKey: mac ? '⌘' : 'Ctrl+', rooms, room: { id: current, name: '초성 검색', workspace: '/work/shop' }, opening: null,
    byId: (all, id) => all.find(item => item.id === id), isOpen: item => item.attention === 'failed', running: () => running, sending: false,
    gitInfo: git, changeTotal: info => info?.count || 0, commitAll: () => did.push('commit all'), selectRoom: id => did.push('room ' + id), terminalUi: { toggle: () => did.push('terminal') }, ...more,
  };
  const { commands, move } = runPart(`(() => { ${labels} ${app.slice(from, to)}; markChangesKey(); return { commands: frequentCommands(), move: (to, wait) => { room = to; opening = wait; } }; })()`, page);
  const run = label => commands.find(item => item.label === label).run();
  return { doc, commands, did, run, move, labels: commands.map(item => item.label), keys: Object.fromEntries(commands.map(item => [item.label, item.keys])) };
}

test('명령은 지금 할 수 있는 것만 있고, 화면의 단추와 같은 일을 한다', () => {
  assert.deepEqual(commandsOf().labels, ['새 세션', '터미널', '설정']);
  const all = commandsOf({ buttons: 'view_changes commit', stop: { hidden: false }, open: ['a'] });
  assert.deepEqual(all.labels, ['새 세션', '다음 확인할 세션', '변경 보기', '커밋', '실행 중단', '터미널', '설정']);
  for (const label of all.labels) all.run(label);
  assert.deepEqual(all.did, ['open-create', 'room a', 'card view_changes', 'card commit', 'stop', 'terminal', 'open-app-settings']);
  assert.deepEqual(all.commands.filter(item => item.changes).map(item => item.label), ['실행 중단'], '묻지 않고 멈추므로 Enter 한 번으로 고르지 않는다');
  assert.deepEqual(all.commands.filter(item => item.target).map(item => [item.label, item.target]), [['실행 중단', '초성 검색']], '어느 세션을 멈추는지 말한다');
  assert.ok(!commandsOf({ stop: { hidden: false, disabled: true } }).labels.includes('실행 중단'), '이미 멈추는 중');
  assert.ok(!commandsOf({ buttons: 'view_changes', expanded: true }).labels.includes('변경 보기'), '이미 보고 있다');
  // 실행이 바꾸지 않은 변경은 상단 Git 메뉴의 커밋과 같은 창에서 고른다.
  const own = commandsOf({ git: { count: 2 } });
  own.run('커밋');
  assert.deepEqual(own.did, ['commit all']);
  assert.ok(!commandsOf({ git: { count: 2 }, running: true }).labels.includes('커밋'));
});

test('실행 중단은 이름을 적은 세션만 멈춘다', () => {
  const stop = { hidden: false };
  const other = commandsOf({ stop });
  other.move({ id: 'c', name: '다른 세션' }, null);
  other.run('실행 중단');
  assert.deepEqual(other.did, [], '창이 열린 사이 다른 세션으로 바뀌었다');
  const waiting = commandsOf({ stop });
  waiting.move({ id: 'b', name: '초성 검색' }, { id: 'c' });
  waiting.run('실행 중단');
  assert.deepEqual(waiting.did, [], '다른 세션을 여는 중이다');
  const same = commandsOf({ stop });
  same.move({ id: 'b', name: '초성 검색', updatedAt: '새 소식' }, null);
  same.run('실행 중단');
  assert.deepEqual(same.did, ['stop'], '같은 세션을 다시 읽어 온 것은 바뀐 것이 아니다');
  assert.ok(!commandsOf({ stop, more: { opening: { id: 'c' } } }).labels.includes('실행 중단'), '여는 중에는 어느 세션을 멈출지 정해지지 않았다');
});

test('창이 열린 사이 세션이 바뀌면 바로 바꾸는 명령은 새로 그리고 고른 것을 푼다', async t => {
  let name = '초성 검색';
  const stopped = [], rested = [];
  const { controller, press, options, chosen, dialog } = palette(t, {
    rooms: [], rest: item => rested.push(item),
    actions: () => [{ label: '실행 중단', target: name, changes: true, run: () => stopped.push(name) }, { label: '설정', run() {} }],
  });
  await press('ArrowUp');
  assert.match(chosen()[0], /실행 중단/);
  name = '다른 세션';
  controller.roomChanged();
  assert.equal(options()[0].querySelector('.palette-side').textContent, '다른 세션');
  assert.deepEqual(chosen(), [], '앞 세션을 보고 고른 것이다');
  assert.deepEqual(rested, [options()[0]], '같은 자리를 이어 눌러도 잠깐 받지 않는다');
  await press('Enter');
  assert.deepEqual(stopped, []);
  await press('ArrowDown');
  assert.match(chosen()[0], /실행 중단/, '화살표로 다시 고르면 된다');
  dialog.close();
  controller.roomChanged();
  assert.equal(rested.length, 1, '닫힌 창은 그대로 둔다');
});

test('다음 확인할 세션은 목록의 순서로 지금 세션 다음이고, 끝에서 처음으로 돌아간다', () => {
  const next = options => { const page = commandsOf(options); page.run('다음 확인할 세션'); return page.did[0]; };
  assert.match(app, /import \{[^}]*\bisOpen\b[^}]*\} from '\.\/run-state\.js';/, '목록의 확인 필요와 같은 기준');
  assert.equal(next({ open: ['a', 'c', 'd'], current: 'b' }), 'room c');
  assert.equal(next({ open: ['a', 'c'], current: 'c' }), 'room a');
  assert.equal(next({ open: ['a', 'c'], current: '' }), 'room a');
  assert.ok(!commandsOf({ open: ['b'], current: 'b' }).labels.includes('다음 확인할 세션'), '지금 보는 세션 하나뿐');
});

test('명령의 단축키는 그 컴퓨터에서 쓰는 것만 적는다', () => {
  const all = { buttons: 'view_changes', open: ['a'] };
  assert.deepEqual(commandsOf(all).keys, { '새 세션': 'Ctrl+Alt+N', '다음 확인할 세션': 'Ctrl+Alt+↓', '변경 보기': 'Ctrl+Alt+G', 터미널: 'Ctrl+J', 설정: undefined });
  assert.deepEqual(commandsOf({ ...all, mac: true }).keys, { '새 세션': undefined, '다음 확인할 세션': undefined, '변경 보기': '⌥⌘G', 터미널: '⌘J', 설정: undefined });
});

test('변경 보기의 단축키는 그 키가 누르는 마지막 결과의 버튼에만 적고, 손가락 화면에는 적지 않는다', () => {
  const titles = options => commandsOf({ buttons: 'view_changes view_changes', ...options }).doc.querySelectorAll('.run-card button').map(item => item.title);
  assert.deepEqual(titles({ mac: true }), ['', '변경 보기 (⌥⌘G)']);
  assert.deepEqual(titles(), ['', '변경 보기 (Ctrl+Alt+G)']);
  assert.deepEqual(titles({ touch: true }), ['', '']);
});

test('손가락 화면에는 어떤 단추에도 단축키를 적지 않는다', () => {
  const from = app.indexOf('const apple ='), to = app.indexOf('const fieldSizing =');
  const texts = (platform, touch) => {
    const doc = fakeDocument();
    for (const id of ['open-create', 'open-run-search']) doc.body.append(doc.element('button', { id, title: '검색 (⌘K)' }));
    const kbd = doc.element('kbd');
    kbd.textContent = '⌘J';
    doc.body.append(kbd);
    runPart(`(() => { ${app.slice(from, to)} })()`, { document: doc, $: doc.getElementById, navigator: { platform }, commandKeys, touchScreen: { matches: touch } });
    return [doc.getElementById('open-create').title, doc.getElementById('open-run-search').title, kbd.hidden ? '' : kbd.textContent];
  };
  assert.deepEqual(texts('MacIntel', false), ['', '검색 (⌘K)', '⌘J']);
  assert.deepEqual(texts('Win32', false), ['새 세션 (Ctrl+Alt+N)', '검색 (Ctrl+K)', 'Ctrl+J']);
  assert.deepEqual(texts('iPhone', true), ['', '', '']);
});

test('검색란의 안내는 찾을 수 있는 것을 말한다', () => {
  assert.match(html, /id="run-search-query"[^>]*placeholder="세션, 대화, 파일, 커밋, 명령 찾기"/);
  assert.match(app, /if \(!findsCommits\) \$\('run-search-query'\)\.placeholder = '세션, 대화, 파일, 명령 찾기';/);
  // 폭 320px에서는 16px로 한 줄에 들어가지 않습니다(글 205px, 칸 170px).
  assert.match(css, /@media \(max-width: 374px\) \{\n  \.palette-input-row ::placeholder \{ font-size: var\(--font-sm\); \}\n\}/);
});
