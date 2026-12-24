// 한 손짓이 한 가지 일만 하는지 봅니다. 첫 누름이 화면을 바꾼 뒤 이어진 누름이 그 자리에 새로 온 버튼이나 입력창에서 일을 하면 안 됩니다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { pressGuard } from '../public/press-guard.js';
import { installDom, node } from './fixtures/mini-dom.js';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');

// 누름 하나를 브라우저가 보내는 순서대로 보내고, 버튼까지 닿으면 그 버튼을 돌려줍니다.
function screen(t) {
  const { body } = installDom(t) || globalThis.document;
  let time = 1000;
  const place = (item, [left, top, width = 100, height = 40]) => {
    item.getBoundingClientRect = () => ({ left, top, width, height });
    return item;
  };
  const add = (tag, text, at, { into = body, ...attributes } = {}) => {
    const item = place(node(tag, '', text), at);
    for (const [name, value] of Object.entries(attributes)) item.setAttribute(name, value);
    into.append(item);
    return item;
  };
  const hit = (x, y) => body.querySelectorAll('*').findLast(item => {
    const box = item.getBoundingClientRect?.();
    return box && x >= box.left && x < box.left + box.width && y >= box.top && y < box.top + box.height;
  }) || body;
  const guard = pressGuard({ now: () => time, hit });
  const send = (type, target, extra) => !guard.ignore({ type, target, isTrusted: true, isPrimary: true, button: 0, detail: 1, ...extra });
  const press = (x, y, { by = 'touch', ...extra } = {}) => {
    const at = { clientX: x, clientY: y, pointerType: by, ...extra };
    for (const type of ['pointerdown', 'pointerup']) send(type, hit(x, y), at);
    return send('click', hit(x, y), at) ? hit(x, y) : null;
  };
  const focus = target => { globalThis.document.activeElement = target; send('focusin', target); };
  const key = (name = 'Enter', extra) => { const target = globalThis.document.activeElement; return send('keydown', target, { key: name, ...extra }) ? target : null; };
  const up = (name = 'Enter') => send('keyup', globalThis.document.activeElement, { key: name });
  return { body, guard, add, place, press, focus, key, up, send, wait: ms => { time += ms; } };
}
const gaps = [80, 200, 300, 420, 550, 700];

// 목록에서 세션을 두 번 두드리면, 닫힌 목록 아래에 있던 결과 카드의 버튼이 눌려 실행이 시작됐습니다.
test('세션을 연 뒤 같은 자리를 잇따라 두드려도 그 아래에 있던 카드의 버튼은 눌리지 않는다', t => {
  for (const gap of gaps) {
    const s = screen(t);
    const row = s.add('button', '정산 배치', [0, 300], { 'data-room-id': 'r' });
    assert.equal(s.press(50, 320), row);
    row.remove();
    s.add('button', '이어서 진행', [10, 305], { 'data-action': 'resume' });
    for (let i = 0; i < 4; i++) { s.wait(gap); assert.equal(s.press(52, 322), null, `${gap}ms, ${i + 2}번째`); }
    s.wait(900);
    assert.equal(s.press(52, 322)?.textContent, '이어서 진행', '손짓이 끝난 뒤의 누름은 받는다');
  }
});

// ‘확인 필요에서 빼기’를 다섯 번 두드리면, 그 자리에 온 ‘이어서 진행’이 눌려 뺀 실행이 다시 시작됐습니다.
test('카드의 버튼이 다시 놓여도 다섯 번의 누름은 처음 누른 버튼에서만 일한다', t => {
  for (const by of ['touch', 'mouse']) for (const gap of gaps) {
    const s = screen(t);
    const chat = s.add('div', undefined, [0, 0, 400, 600]);
    const card = s.add('section', undefined, [0, 100, 400, 200], { into: chat, 'data-run-id': 'a' });
    s.add('button', '이어서 진행', [0, 200], { into: card, 'data-action': 'resume' });
    s.add('button', '확인 필요에서 빼기', [0, 250], { into: card, 'data-action': 'settle' });
    const taken = [s.press(50, 270, { by })?.dataset.action];
    s.guard.moved(chat, { keep: true });
    card.replaceChildren();
    s.add('button', '이어서 진행', [0, 250], { into: card, 'data-action': 'resume' });
    for (let i = 0; i < 4; i++) { s.wait(gap); taken.push(s.press(50, 270, { by })?.dataset.action); }
    assert.deepEqual(taken, ['settle', undefined, undefined, undefined, undefined], `${by} ${gap}ms`);
  }
});

// 이어서 진행을 누르면 카드가 사라지고 초점이 입력창으로 갑니다. 이어진 Enter가 쓰던 글을 보냈습니다.
test('초점이 입력창으로 옮겨 간 뒤 이어진 Enter는 쓰던 글을 보내지 않는다', t => {
  const open = () => {
    const s = screen(t);
    const resume = s.add('button', '이어서 진행', [0, 200], { 'data-action': 'resume' });
    const draft = s.add('textarea', undefined, [0, 500], { id: 'draft' });
    s.send('pointerdown', resume, { clientX: 1, clientY: 1 });
    s.focus(resume);
    s.send('pointerup', resume);
    s.wait(1000);
    assert.equal(s.key(), resume);
    resume.remove();
    s.wait(30);
    s.focus(draft);
    return { ...s, draft };
  };
  const held = open();
  for (let i = 0; i < 40; i++) { held.wait(45); assert.equal(held.key('Enter', { repeat: true }), null, '누르고 있는 Enter'); }
  held.up();
  for (const gap of gaps) {
    const s = open();
    s.up();
    for (let i = 0; i < 4; i++) { s.wait(gap); assert.equal(s.key(), null, `${gap}ms, ${i + 2}번째`); s.up(); }
    s.wait(900);
    assert.equal(s.key(), s.draft, '쉬었다가 누른 Enter는 보낸다');
  }
  // 마우스로 눌러 초점이 옮겨 간 직후의 Enter도 옮겨 간 줄 모르고 누른 것입니다.
  const clicked = open();
  clicked.up();
  clicked.wait(1000);
  clicked.focus(clicked.add('button', '취소', [0, 300]));
  clicked.wait(300);
  assert.equal(clicked.key(), null);
  // 글을 이어서 적었으면 바로 보내도 됩니다.
  const typed = open();
  typed.up();
  typed.wait(60);
  assert.equal(typed.key('a'), typed.draft);
  typed.wait(60);
  assert.equal(typed.key(), typed.draft);
});

test('입력창에서 적는 Enter와 띄어쓰기는 다른 곳이 바뀌어도 막지 않는다', t => {
  const s = screen(t);
  const chat = s.add('div', undefined, [0, 0, 400, 400]);
  const draft = s.add('textarea', undefined, [0, 500], { id: 'draft' });
  s.press(10, 510);
  s.focus(draft);
  s.key('a');
  s.guard.moved(chat);
  s.guard.moved();
  s.wait(20);
  assert.equal(s.key(' '), draft);
  assert.equal(s.key(' ', { repeat: true }), draft, '누르고 있는 띄어쓰기도 글이다');
  assert.equal(s.key(), draft);
  // 부를 사람을 Enter로 고르면 그 칸을 직접 가리킵니다. 같은 손짓의 Enter는 보내지 않고, 글을 적었으면 보냅니다.
  for (const gap of gaps) {
    s.wait(2000);
    assert.equal(s.key(), draft, '고른 Enter');
    s.guard.moved(draft);
    for (let i = 0; i < 3; i++) { s.up(); s.wait(gap); assert.equal(s.key(), null, `${gap}ms`); }
  }
  s.up();
  s.key('b');
  assert.equal(s.key(), draft);
  // 받아쓰기로 넣은 글에는 키가 없습니다. 누르고 있는 Enter가 넣은 줄바꿈은 글로 치지 않습니다.
  s.guard.moved(draft);
  s.up();
  s.wait(80);
  s.send('input', draft, { inputType: 'insertLineBreak', data: null });
  assert.equal(s.key(), null);
  s.up();
  s.send('input', draft, { inputType: 'insertText', data: '설명해줘' });
  assert.equal(s.key(), draft);
});

test('바뀐 자리의 첫 누름은 쉬었다가 받고, 그대로 남은 버튼은 바로 받는다', t => {
  const s = screen(t);
  const chat = s.add('div', undefined, [0, 0, 400, 600]);
  const card = s.add('section', undefined, [0, 100, 400, 200], { into: chat, 'data-run-id': 'a' });
  const draw = (...rows) => { card.replaceChildren(); return rows.map(([text, top]) => s.add('button', text, [0, top], { into: card })); };
  const outside = s.add('button', '세션 설정', [300, 700]);
  draw(['이어서 진행', 200], ['변경 보기', 250]);
  s.guard.moved(chat, { keep: true });
  // 늦게 온 정보로 카드를 다시 그렸지만 버튼 하나는 그대로이고, 하나는 자리를 옮겼습니다.
  const [same, late] = draw(['이어서 진행', 200], ['변경 보기', 280]);
  s.wait(100);
  assert.equal(s.press(50, 220), same);
  assert.equal(s.press(50, 300, { by: 'mouse' }), null);
  assert.equal(s.press(350, 720), outside, '바뀐 곳 밖은 막지 않는다');
  s.wait(1000);
  assert.equal(s.press(50, 300), late);
});

test('떠 있던 알림이 사라지면 그 밑에 있던 버튼만 잠깐 막는다', t => {
  const s = screen(t);
  const chat = s.add('div', undefined, [0, 0, 400, 600]);
  const covered = s.add('button', '작업 대화 열기', [0, 40], { into: chat });
  const far = s.add('button', '확인 필요에서 빼기', [0, 400], { into: chat });
  s.guard.moved(chat, { under: { left: 0, top: 10, width: 400, height: 50 } });
  s.wait(60);
  assert.equal(s.press(50, 420), far, '알림과 떨어진 버튼은 바로 받는다');
  assert.equal(s.press(50, 60), null);
  s.wait(1000);
  assert.equal(s.press(50, 60), covered);
});

test('대화가 잇따라 바뀌어도 앞서 자리를 옮긴 버튼을 제 시간만큼 막는다', t => {
  const s = screen(t);
  const chat = s.add('div', undefined, [0, 0, 400, 600]);
  const settle = s.add('button', '확인 필요에서 빼기', [0, 200], { into: chat });
  s.guard.moved(chat, { keep: true });
  s.place(settle, [0, 300]);
  s.wait(100);
  s.guard.moved(chat, { keep: true });
  s.wait(100);
  assert.equal(s.press(50, 320), null);
  s.wait(1000);
  // 다른 곳이 계속 바뀌어도 그대로 있는 버튼은 처음 옮긴 때부터만 셉니다.
  s.place(settle, [0, 250]);
  assert.equal(s.press(50, 270), settle);
});

test('옆 버튼을 고쳐 누르거나 같은 버튼을 되풀이해 누르는 것은 막지 않는다', t => {
  const s = screen(t);
  const [minus, plus] = [s.add('button', '−', [0, 100, 20, 20]), s.add('button', '+', [22, 100, 20, 20])];
  assert.equal(s.press(18, 110, { by: 'mouse' }), minus);
  for (let i = 0; i < 4; i++) { s.wait(150); assert.equal(s.press(26, 110, { by: 'mouse' }), plus); }
  // 다시 그린 같은 버튼도 같은 버튼입니다.
  plus.remove();
  const again = s.add('button', '+', [22, 100, 20, 20]);
  s.wait(150);
  assert.equal(s.press(26, 110, { by: 'mouse' }), again);
  // 화면 읽기 프로그램과 스크립트가 만든 누름은 손짓이 아닙니다.
  s.guard.moved();
  assert.ok(s.send('click', minus, { detail: 0 }));
  assert.ok(s.send('click', minus, { isTrusted: false }));
});

// 버튼이 사라졌다가 같은 자리에 돌아와도, 그사이 버린 누름이 있으면 그 손짓은 끝난 것입니다.
test('버린 누름 뒤에는 처음 누른 버튼이 돌아와도 같은 손짓으로 누를 수 없다', t => {
  const s = screen(t);
  const draw = text => { s.body.replaceChildren(); return s.add('button', text, [0, 100]); };
  const settle = draw('확인 필요에서 빼기');
  assert.equal(s.press(50, 120), settle);
  draw('이어서 진행');
  s.wait(300);
  assert.equal(s.press(50, 120), null);
  draw('확인 필요에서 빼기');
  s.wait(300);
  assert.equal(s.press(50, 120), null);
});

test('사용자가 Tab으로 옮긴 초점과 다시 그린 같은 버튼에 돌아온 초점에서는 Enter를 바로 받는다', t => {
  const s = screen(t);
  const first = s.add('button', '이어서 진행', [0, 100], { 'data-action': 'resume' });
  s.key('Tab');
  s.wait(2);
  s.focus(first);
  s.up('Tab');
  s.wait(60);
  assert.equal(s.key(), first);
  s.up();
  s.wait(1000);
  const next = s.add('button', '변경 보기', [0, 150], { 'data-action': 'view_changes' });
  s.key('Tab');
  s.wait(2);
  s.focus(next);
  s.up('Tab');
  s.wait(1000);
  next.remove();
  const again = s.add('button', '변경 보기', [0, 180], { 'data-action': 'view_changes' });
  s.focus(again);
  s.wait(60);
  assert.equal(s.key(), again);
});

test('버튼에서 누르고 있는 키는 한 번만 일한다', t => {
  for (const name of ['Enter', ' ', 'Escape']) {
    const s = screen(t);
    const item = s.add('button', '변경 보기', [0, 100]);
    s.send('pointerdown', item, { clientX: 1, clientY: 1 });
    s.focus(item);
    s.wait(1000);
    assert.equal(s.key(name), item);
    for (let i = 0; i < 5; i++) { s.wait(40); assert.equal(s.key(name, { repeat: true }), null, name); }
  }
  const s = screen(t);
  const item = s.add('button', '목록', [0, 100]);
  s.focus(item);
  assert.equal(s.key('ArrowDown', { repeat: true }), item, '움직이는 키는 되풀이한다');
});

test('화면은 다른 처리보다 먼저 한 번만 지켜보고, 글을 보내는 Enter는 되풀이하지 않는다', () => {
  assert.equal(app.match(/pressGuard\(\)/gu).length, 1);
  assert.ok(app.indexOf('guard.watch()') < app.indexOf('addEventListener('), '맨 먼저 걸어야 다른 처리보다 먼저 본다');
  assert.match(app, /if \(!event\.repeat\) \$\(formId\)\.requestSubmit\(\);/u);
  const seen = [];
  const page = { addEventListener: (type, handler, capture) => { seen.push([type, capture]); page[type] = handler; } };
  const guard = pressGuard({ now: () => 0, hit: () => null });
  guard.watch(page);
  assert.ok(seen.every(([, capture]) => capture === true));
  let stopped = 0;
  const event = { type: 'keydown', key: 'Enter', repeat: true, isTrusted: true, target: null, preventDefault: () => stopped++, stopImmediatePropagation: () => stopped++ };
  page.keydown(event);
  assert.equal(stopped, 2);
});
