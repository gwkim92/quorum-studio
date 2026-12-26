// 한 손짓이 한 가지 일만 하는지 봅니다. 첫 누름이 화면을 바꾼 뒤 이어진 누름이 그 자리에 새로 온 버튼이나 입력창에서 일을 하면 안 됩니다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { pressGuard, redrawn, startButtons } from '../public/press-guard.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const read = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');

// 브라우저가 보내는 순서대로 보내고, 요소까지 닿으면 그 요소를 돌려줍니다. 자리는 누르는 쪽이 정합니다(화면은 자리를 재지 않습니다).
function screen(t) {
  installDom(t);
  const { body } = globalThis.document;
  let time = 1000;
  const guard = pressGuard(() => time);
  const add = (tag, text, attributes = {}, into = body) => {
    const item = node(tag, '', text);
    for (const [name, value] of Object.entries(attributes)) item.setAttribute(name, value);
    into.append(item);
    return item;
  };
  // 버튼에서 누른 Enter가 화면을 바꾸고 초점을 그리로 옮깁니다.
  const given = target => { const opener = add('button', '이어서 진행'); send('keydown', opener, { key: 'Tab' }); focus(opener); send('keydown', opener, { key: 'Enter' }); focus(target); };
  const send = (type, target, extra) => !guard.ignore({ type, target, isTrusted: true, detail: 1, timeStamp: time, ...extra });
  const focus = target => { globalThis.document.activeElement = target; send('focusin', target); };
  const press = (target, [x, y] = [50, 50], by = 'touch') => {
    send('pointerdown', target);
    focus(target);
    return send('click', target, { clientX: x, clientY: y, pointerType: by }) ? target : null;
  };
  const key = (name = 'Enter', extra) => { const target = globalThis.document.activeElement; return send('keydown', target, { key: name, ...extra }) ? target : null; };
  return { body, guard, add, press, focus, given, key, send, wait: ms => { time += ms; }, blank: () => body.replaceChildren() };
}

// 목록에서 세션을 두 번 두드리면 닫힌 목록 아래에 있던 결과 카드의 버튼이 눌려 실행이 시작됐고,
// ‘확인 필요에서 빼기’를 다섯 번 두드리면 그 자리에 온 ‘이어서 진행’이 뺀 실행을 다시 시작했습니다.
test('누른 뒤 같은 자리를 잇따라 두드려도 그 자리에 온 다른 버튼은 눌리지 않는다', t => {
  for (const by of ['touch', 'mouse']) for (const gap of [80, 200, 300, 340]) {
    const s = screen(t);
    const settle = s.add('button', '확인 필요에서 빼기');
    assert.equal(s.press(settle, [50, 50], by), settle);
    s.blank();
    const resume = s.add('button', '이어서 진행');
    for (let i = 0; i < 4; i++) { s.wait(gap); assert.equal(s.press(resume, [52, 51], by), null, `${by} ${gap}ms, ${i + 2}번째`); }
    s.wait(501);
    assert.equal(s.press(resume, [52, 51], by), resume, '손짓이 끝난 뒤의 누름은 받는다');
  }
});

test('글자가 같아도 새로 그린 버튼이면 다른 버튼이고, 그대로 있는 버튼은 바로 다시 받는다', t => {
  const s = screen(t);
  const first = s.add('button', '이어서 진행');
  assert.equal(s.press(first), first);
  s.wait(150);
  assert.equal(s.press(first), first, '제 일이 끝났는지는 그 버튼이 안다');
  s.blank();
  const again = s.add('button', '이어서 진행');
  s.wait(150);
  assert.equal(s.press(again), null);
  // 글자를 누르든 그림을 누르든 그 버튼을 누른 것입니다.
  const icon = s.add('span', undefined, {}, first);
  s.body.append(first);
  s.wait(1000);
  s.press(first);
  s.wait(100);
  assert.equal(s.press(icon), icon);
});

test('막는 것은 누른 자리의 둘레뿐이고, 손가락은 마우스보다 넓게 본다', t => {
  for (const [by, inside, outside] of [['mouse', 24, 25], ['touch', 32, 33]]) {
    const s = screen(t);
    const [one, other] = [s.add('button', '하나'), s.add('button', '둘')];
    s.press(one, [100, 100], by);
    s.wait(100);
    assert.equal(s.press(other, [100 + inside, 100], by), null, by);
    assert.equal(s.press(other, [100 + outside, 100], by), other, by);
  }
});

// 앞선 규칙은 버린 누름마다 시간을 늘려, 잘못 누른 뒤 0.5~0.7초마다 다시 눌러도 끝까지 받지 않았습니다.
test('버린 누름은 0.35초 안에 이어졌을 때만 시간을 늘리고, 받은 누름부터 1.5초를 넘기지 않는다', t => {
  const s = screen(t);
  const [one, other] = [s.add('button', '하나'), s.add('button', '둘')];
  s.press(one);
  s.wait(400);
  assert.equal(s.press(other), null);
  s.wait(120);
  assert.equal(s.press(other), other, '0.4초를 쉰 누름은 새 손짓이라 시간을 늘리지 않는다');
  s.wait(2000);
  s.press(one);
  let taken = 0;
  for (; taken < 3000 && !s.press(other); taken += 100) s.wait(100);
  assert.equal(taken, 1500, '쉬지 않고 두드려도 1.5초면 받는다');
});

test('잇따라 누르라고 만든 버튼은 막지 않지만, 거기서 이어진 누름이 다른 버튼을 누르지는 못한다', t => {
  const s = screen(t);
  const remove = () => s.add('button', '첨부 제거', { 'data-press': 'repeat' });
  for (let i = 0; i < 3; i++) { s.blank(); const next = remove(); assert.equal(s.press(next), next, `${i + 1}번째 첨부`); s.wait(150); }
  const fold = s.add('summary', '자세히');
  assert.equal(s.press(fold), fold, '펼치는 줄은 표시가 없어도 같다');
  s.wait(150);
  const send = s.add('button', '보내기');
  assert.equal(s.press(send), null);
});

test('빈 곳을 잘못 누른 뒤에는 바로 고쳐 누를 수 있고, 키보드와 스크립트가 만든 누름은 막지 않는다', t => {
  const s = screen(t);
  const [text, item, other] = [s.add('p', '설명'), s.add('button', '보내기'), s.add('button', '취소')];
  s.press(text);
  s.wait(100);
  assert.equal(s.press(item), item);
  assert.ok(s.send('click', other, { detail: 0, clientX: 50, clientY: 50 }));
  assert.ok(s.send('click', other, { isTrusted: false, clientX: 50, clientY: 50 }));
  assert.equal(s.press(other), null);
});

// 이어서 진행을 누르면 카드가 사라지고 초점이 입력창으로 갑니다. 이어진 Enter가 쓰던 글을 보냈습니다.
test('누르고 있는 키는 버튼을 누르지 않고, 다른 곳에서 누르기 시작했으면 글도 적거나 보내지 않는다', t => {
  for (const name of ['Enter', ' ']) {
    const s = screen(t);
    const resume = s.add('button', '이어서 진행');
    const draft = s.add('textarea');
    s.key('Tab');
    s.focus(resume);
    assert.equal(s.key(name), resume);
    s.wait(400);
    assert.equal(s.key(name, { repeat: true }), null, '버튼은 한 번만');
    s.focus(draft);
    for (let i = 0; i < 40; i++) { s.wait(45); assert.equal(s.key(name, { repeat: true }), null, name); }
    assert.equal(s.key(name), draft, '새로 누른 키는 새 손짓이다');
    for (let i = 0; i < 3; i++) { s.wait(45); assert.equal(s.key(name, { repeat: true }), draft, '그 칸에서 누르고 있는 키는 글이다'); }
  }
  const s = screen(t);
  s.focus(s.add('button', '목록'));
  assert.ok(s.key('ArrowDown', { repeat: true }), '움직이는 키는 되풀이한다');
});

// 앞선 규칙은 Enter 뒤의 Enter를 모두 막아, 부를 사람을 고르고 보내거나 메뉴를 열고 고르는 두 번째 Enter가 듣지 않았습니다.
test('Enter로 고르고 Enter로 정하는 것은 쉬지 않고 받는다', t => {
  const s = screen(t);
  const draft = s.add('textarea');
  s.press(draft);
  for (let i = 0; i < 3; i++) { s.wait(60); assert.equal(s.key(), draft); }
  const open = s.add('button', '권한'), row = s.add('button', '읽기 전용', { role: 'menuitemradio' });
  s.key('Tab');
  s.focus(open);
  assert.equal(s.key(), open);
  s.focus(row);
  s.wait(60);
  assert.equal(s.key(), row, '메뉴의 줄');
});

test('화면이 초점을 옮긴 곳에서는 Enter와 스페이스를 입력창은 1초, 시작하는 버튼은 0.5초 동안 받지 않는다', t => {
  for (const [tag, attributes, time] of [['textarea', {}, 1000], ['button', { 'data-press': 'rest' }, 500]]) {
    const s = screen(t);
    const resume = s.add('button', '이어서 진행');
    const next = s.add(tag, '', attributes), beside = s.add('button', '변경 보기');
    s.key('Tab');
    s.focus(resume);
    s.key();
    s.focus(next);
    s.wait(time - 1);
    assert.equal(s.key(), null, tag);
    assert.equal(s.key('a'), next);
    if (tag === 'textarea') assert.equal(s.key(' '), next, '띄어쓰기는 글이다');
    else assert.equal(s.key(' '), null);
    s.wait(2);
    assert.equal(s.key(), next, '기다린 뒤');
    // 쉬는 것은 초점이 옮겨 온 그것뿐입니다.
    s.focus(beside);
    s.focus(next);
    s.key('Tab');
    s.focus(beside);
    assert.equal(s.key(), beside);
  }
});

// 카드의 ‘이어서 진행’이나 알림의 ‘닫기’를 0.2초마다 다섯 번 누르면, 초점을 받은 입력창이 0.5초만 쉬고 쓰던 글을 보냈습니다.
test('화면이 초점을 준 입력창은 Enter가 0.35초 안에 이어지는 동안 1.5초까지 더 쉰다', t => {
  for (const gap of [100, 200, 340]) {
    const s = screen(t);
    const draft = s.add('textarea');
    s.given(draft);
    let sent = 0;
    while (!s.key() && sent < 3000) { s.wait(gap); sent += gap; }
    assert.ok(sent >= 1500 && sent < 1500 + gap, `${gap}ms: ${sent}`);
  }
  // 한 번 멈춘 손은 1초만 기다립니다.
  const s = screen(t);
  const draft = s.add('textarea');
  s.given(draft);
  s.wait(600);
  assert.equal(s.key(), null);
  s.wait(400);
  assert.equal(s.key(), draft);
});

// 목록에서 Enter로 고른 세션이 늦게 오면, 기다리다 한 번 더 누른 Enter가 대화가 온 직후에 전부터 있던 초안을 보냈습니다.
test('대화가 늦게 오면 화면이 초점을 준 입력창은 온 때부터 다시 1초를 쉰다', t => {
  for (const load of [1000, 1500, 3000]) {
    const s = screen(t);
    const draft = s.add('textarea');
    s.given(draft);
    s.wait(load);
    s.guard.again(draft);
    s.wait(150);
    assert.equal(s.key(), null, `${load}ms`);
    s.wait(1001);
    assert.equal(s.key(), draft, '기다린 뒤');
  }
});

// 화면 읽기 프로그램이나 음성으로 고르면 키도 포인터도 없이 click(detail 0)만 옵니다.
test('키 없이 고른 세션도 대화가 늦게 오면 온 때부터 다시 1초를 쉰다', t => {
  for (const load of [1000, 2000]) for (const gap of [60, 300]) {
    const s = screen(t);
    const row = s.add('button', '배송비 계산'), draft = s.add('textarea');
    s.press(row, [50, 50], 'mouse');
    s.wait(2000);
    s.send('click', row, { detail: 0 });
    s.focus(draft);
    s.wait(load);
    s.guard.again(draft);
    s.wait(gap);
    assert.equal(s.key(), null, `${load}ms, ${gap}ms`);
    s.wait(1001);
    assert.equal(s.key(), draft, '기다린 뒤');
  }
});

test('그동안 글을 적었거나 누르거나 커서를 옮긴 입력창은 대화가 와도 다시 쉬지 않는다', t => {
  const uses = { 글: (s, draft) => s.send('input', draft, { data: '가', inputType: 'insertText' }), 방향키: s => s.key('ArrowLeft'), 누름: (s, draft) => s.press(draft), '다른 곳에 다녀옴': (s, draft) => { s.key('Tab'); s.focus(s.add('button', '보내기')); s.key('Tab'); s.focus(draft); } };
  for (const [name, use] of Object.entries(uses)) {
    const s = screen(t);
    const draft = s.add('textarea');
    s.given(draft);
    s.wait(500);
    use(s, draft);
    s.wait(1000);
    s.guard.again(draft);
    s.wait(250);
    assert.equal(s.key(), draft, name);
  }
  // 줄을 마우스로 골라 받은 초점에서는 Enter가 처음부터 사용자의 것입니다.
  const s = screen(t);
  const row = s.add('button', '배송비 계산'), draft = s.add('textarea');
  s.press(row, [50, 50], 'mouse');
  s.focus(draft);
  s.wait(1000);
  s.guard.again(draft);
  assert.equal(s.key(), draft);
});

// 세션을 열고 입력창을 누른 뒤 0.4초 만에 보낸 Enter를 버려, 한 번 더 눌러야 했습니다.
test('화면이 초점을 준 입력창에서도 Shift+Enter는 줄을 바꾸고, 이어진 Enter는 여전히 보내지 않는다', t => {
  const s = screen(t);
  const draft = s.add('textarea');
  s.given(draft);
  s.wait(700);
  assert.equal(s.key('Enter', { shiftKey: true }), draft);
  s.wait(100);
  assert.equal(s.key('Enter'), null);
  const start = s.add('button', '이어서 진행', { 'data-press': 'rest' });
  s.wait(2000);
  s.focus(start);
  s.wait(100);
  assert.equal(s.key('Enter', { shiftKey: true }), null, '버튼에서는 Shift를 누르고 있어도 누름이다');
});

test('사용자가 누르거나 글을 적은 칸은 그때부터 쉬지 않는다', t => {
  const enter = {
    press: (s, draft) => s.press(draft),
    type: (s, draft) => s.send('input', draft, { inputType: 'insertText', data: '네' }),
    paste: (s, draft) => s.send('input', draft, { inputType: 'insertFromPaste', data: null }),
    choose: s => s.key('ArrowDown'),
  };
  for (const [name, act] of Object.entries(enter)) {
    const s = screen(t);
    const draft = s.add('textarea');
    s.focus(draft);
    s.wait(200);
    act(s, draft);
    s.wait(60);
    assert.equal(s.key(), draft, name);
  }
  // 이어 누른 스페이스와 Enter가 칸에 넣은 것은 글이 아닙니다.
  for (const extra of [{ inputType: 'insertText', data: ' ' }, { inputType: 'insertLineBreak', data: null }]) {
    const s = screen(t);
    const draft = s.add('textarea');
    s.focus(draft);
    s.send('input', draft, extra);
    s.wait(200);
    assert.equal(s.key(), null, extra.inputType);
  }
  // 막 열린 창에서도 칸을 누른 사람은 창을 본 것입니다. 연 누름에서 이어진 누름은 가까운 자리라 버립니다.
  const s = screen(t);
  const opener = s.add('button', '커밋');
  const box = s.add('dialog'), message = s.add('textarea', '', {}, box), send = s.add('button', '커밋하기', {}, box);
  s.press(opener);
  s.guard.rest(box);
  s.wait(200);
  assert.equal(s.press(message), null);
  assert.equal(s.press(send, [400, 300]), null, '칸에 닿지 않은 누름은 쉬는 것을 끝내지 않는다');
  s.wait(100);
  assert.equal(s.press(message, [300, 200]), message);
  assert.equal(s.press(send, [400, 300]), send);
});

// 커밋 창과 되돌리기 창은 잘못 열어도 0.5초 동안 취소를 누를 수 없었습니다.
test('쉬는 창에서도 취소와 닫기는 받지만, 창을 연 누름에서 이어진 누름은 그 자리의 취소도 누르지 못한다', t => {
  const s = screen(t);
  const opener = s.add('button', '파일 3개 커밋');
  const box = s.add('dialog'), cancel = s.add('button', '취소', { 'data-press': 'leave' }, box), close = s.add('button', '닫기', { 'data-close': 'box' }, box), send = s.add('button', '파일 3개 커밋', {}, box);
  s.press(opener);
  s.guard.rest(box);
  s.wait(200);
  assert.equal(s.press(cancel), null, '같은 자리');
  assert.equal(s.press(send, [400, 300]), null);
  assert.equal(s.press(cancel, [300, 300]), cancel);
  assert.equal(s.press(close, [600, 300]), close);
  s.key('Tab');
  s.focus(cancel);
  assert.equal(s.key(), cancel);
});

// 390px에서 세션 줄을 0.55초 간격으로 두 번, 0.38초 간격으로 세 번 두드리면 마지막 누름이 막 열린 세션의 ‘이어서 진행’을 눌렀습니다.
test('새로 그린 대화는 0.7초를 쉬고, 0.5초 안에 이어 두드리면 2초까지 더 쉰다', t => {
  const open = () => {
    const s = screen(t);
    const row = s.add('button', '정산 배치'), chat = s.add('div'), resume = s.add('button', '이어서 진행', {}, chat), draft = s.add('textarea');
    assert.equal(s.press(row), row);
    s.guard.rest(chat, redrawn);
    return { ...s, resume, draft };
  };
  for (const gaps of [[550], [690], [380, 380], [380, 380, 380, 380], [450, 450, 450]]) {
    const s = open();
    for (const gap of gaps) { s.wait(gap); assert.equal(s.press(s.resume), null, gaps.join(' ')); }
    s.wait(700);
    assert.equal(s.press(s.resume), s.resume, '손을 멈춘 뒤');
  }
  // 화면이 입력창으로 초점을 옮겨도 대화는 그대로 쉽니다.
  const s = open();
  s.focus(s.draft);
  s.wait(550);
  assert.equal(s.press(s.resume), null);
  s.wait(200);
  assert.equal(s.press(s.draft, [50, 700]), s.draft, '입력창은 대화 밖이다');
});

test('사용자가 Tab이나 누름으로 옮긴 초점, 창을 바꿨다 돌아온 초점, 다시 그린 입력창에서는 바로 받는다', t => {
  const s = screen(t);
  const start = s.add('button', '이어서 진행', { 'data-press': 'rest' });
  s.key('Tab');
  s.focus(start);
  assert.equal(s.key(), start);
  s.focus(start);
  assert.equal(s.key(), start, '돌아온 초점');
  const draft = s.add('textarea');
  s.press(draft);
  assert.equal(s.key(), draft);
  draft.remove();
  const again = s.add('textarea');
  s.focus(again);
  assert.equal(s.key(), again);
});

// 언급을 마우스로 고르거나 첨부를 빼고 0.6초 뒤에 누른 Enter가 아무 일도 하지 않았습니다.
test('마우스로 고르거나 Escape로 닫아 돌아온 입력창은 0.5초만 쉬고, 다시 누른 Enter가 더 기다리게 하지 않는다', t => {
  const ways = {
    마우스: (s, item) => s.press(item, [50, 50], 'mouse'),
    Escape: (s, item) => { s.key('Tab'); s.focus(item); s.key('k', { metaKey: true }); s.key('Escape'); },
  };
  for (const [name, leave] of Object.entries(ways)) {
    const s = screen(t);
    const draft = s.add('textarea'), item = s.add('button', '@클로드');
    s.press(draft, [400, 400]);
    leave(s, item);
    s.focus(draft);
    s.wait(300);
    assert.equal(s.key(), null, name);
    s.wait(201);
    assert.equal(s.key(), draft, name);
  }
});

test('창이 열리면 그 안의 모든 버튼이 0.5초를 쉬고, 열린 창 안에서 옮긴 초점은 쉬지 않는다', t => {
  const s = screen(t);
  const opener = s.add('button', '커밋');
  const box = s.add('dialog'), title = s.add('h2', '커밋', {}, box), commit = s.add('button', '커밋하기', {}, box), cancel = s.add('button', '취소', {}, box);
  const open = () => { s.key('Tab'); s.focus(opener); assert.equal(s.key(), opener); s.focus(title); };
  open();
  s.wait(300);
  s.key('Tab');
  s.focus(commit);
  assert.equal(s.key(), null);
  s.wait(201);
  assert.equal(s.key(), commit);
  s.focus(cancel);
  assert.equal(s.key(), cancel, '이미 열린 창');
  open();
  assert.equal(s.key(), null, '다시 연 창');
  // 연 버튼이 사라졌으면 닫을 때 초점이 갈 곳이 없습니다. 그래도 다시 열면 새로 연 창입니다.
  s.wait(1000);
  s.send('close', box);
  s.focus(commit);
  assert.equal(s.key(), null);
});

// 커밋 창은 Git을 읽은 뒤에 열립니다. 그사이 한 번 더 누른 것이 막 열린 창의 버튼을 눌렀습니다.
test('쉬라고 알린 자리는 어디를 눌러도 0.5초 동안 받지 않고, 그 밖과 화면 읽기 프로그램의 누름은 받는다', t => {
  const s = screen(t);
  const opener = s.add('button', '파일 3개 커밋');
  const box = s.add('dialog'), row = s.add('button', '모두 빼기', { 'data-press': 'repeat' }, box), send = s.add('button', '파일 3개 커밋', {}, box);
  assert.equal(s.press(opener), opener);
  s.wait(800);
  s.guard.rest(box);
  s.wait(499);
  assert.equal(s.press(send), null, '연 누름에서 0.5초가 지났어도');
  assert.equal(s.press(row, [400, 300]), null, '먼 자리도, 잇따라 누르는 버튼도');
  assert.ok(s.send('click', send, { detail: 0 }));
  assert.equal(s.press(opener, [700, 700]), opener);
  s.wait(1);
  assert.equal(s.press(send), send);
  // 거절을 알린 창입니다. 같은 버튼이어도 막 바뀐 창에서는 쉽니다.
  s.guard.rest(box);
  s.wait(200);
  assert.equal(s.press(send), null);
  s.wait(500);
  assert.equal(s.press(send), send);
});

// 커밋을 거절당한 창에서 Enter를 네 번 이어 누르면, 마지막 Enter가 아직 읽지 않은 새 브랜치에 커밋했습니다.
test('쉬라고 알린 자리에서 쉬지 않고 이어 누르면 1.5초까지 더 쉬고, 잇따라 누르는 것은 쉬는 시간을 늘리지 않는다', t => {
  for (const by of ['press', 'key']) for (const gap of [150, 250, 340]) {
    const s = screen(t);
    const box = s.add('dialog'), send = s.add('button', '파일 3개 커밋', {}, box), row = Object.assign(s.add('input', '', { 'data-press': 'repeat' }, box), { type: 'checkbox' });
    s.focus(send);
    s.wait(2000);
    s.guard.rest(box);
    let rested = 0;
    for (; rested < 3000; rested += gap) { s.wait(gap); if (by === 'press' ? s.press(send) : s.key()) break; }
    assert.ok(rested + gap >= 1500 && rested < 1500, `${by} ${gap}ms: ${rested + gap}`);
    s.wait(2000);
    s.guard.rest(box);
    s.wait(300);
    assert.equal(s.press(row, [400, 300]), null);
    s.wait(200);
    assert.equal(s.press(row, [400, 300]), row, '고르는 칸은 0.5초 뒤에 받는다');
  }
});

// 휴대폰에서 커밋을 누른 자리에 창의 마지막 버튼이 왔고, 거기를 0.7~0.9초마다 다시 누르면 고른 파일을 모두 커밋했습니다.
test('늦게 열린 창은 창을 연 자리를 1.2초마다 다섯 번 눌러도 아무 일도 하지 않고, 1.3초를 멈추면 받는다', t => {
  const open = () => {
    const s = screen(t);
    const opener = s.add('button', '커밋…');
    const box = s.add('dialog'), row = Object.assign(s.add('input', '', { 'data-press': 'repeat' }, box), { type: 'checkbox' }), last = Object.assign(s.add('button', '파일 14개 커밋', {}, box), { type: 'submit' });
    assert.equal(s.press(opener), opener);
    s.wait(300);
    s.guard.restWindow(box);
    return { ...s, box, row, last };
  };
  for (const gap of [80, 400, 650, 700, 900, 1200]) {
    const s = open();
    for (let i = 2; i <= 5; i++) { s.wait(gap); assert.equal(s.press(s.last, [60, 40]), null, `${gap}ms, ${i}번째`); }
    s.wait(1300);
    assert.equal(s.press(s.last), s.last, '손을 멈춘 뒤');
  }
  // 그 자리의 파일 줄이 눌리면 선택이 말없이 바뀌고, 그 누름이 창을 본 것으로 보여 다음 누름이 파일 13개를 되돌렸습니다.
  for (const gap of [600, 700, 1200]) {
    const s = open();
    s.wait(gap);
    assert.equal(s.press(s.row, [54, 46]), null, `${gap}ms, 파일 줄`);
    s.wait(120);
    s.send('scroll', s.box);
    s.wait(gap - 120);
    assert.equal(s.press(s.last, [52, 56]), null, `${gap}ms, 누름이 굴린 창`);
    const leave = s.add('button', '취소', { 'data-press': 'leave' }, s.box);
    s.wait(600);
    assert.equal(s.press(leave), leave, '취소는 언제나 받는다');
  }
  // 창을 본 사람은 기다리지 않습니다.
  const seen = {
    '다른 자리의 버튼': s => s.press(s.last, [300, 300]),
    '파일을 고르고 다시 그 자리': s => { s.press(s.row, [300, 300]); s.wait(300); return s.press(s.last); },
    '키로 파일을 고르고': s => { s.send('input', s.row); return s.press(s.last); },
    '목록을 굴리고': s => { s.send('scroll', s.box); return s.press(s.last); },
  };
  for (const [name, look] of Object.entries(seen)) { const s = open(); s.wait(600); assert.equal(look(s), s.last, name); }
  // 거절을 알린 창은 이미 본 창입니다. 0.5초만 쉽니다.
  const s = open();
  s.wait(1300);
  assert.equal(s.press(s.last), s.last);
  s.wait(200);
  s.guard.restWindow(s.box);
  s.wait(499);
  assert.equal(s.press(s.last), null);
  s.wait(501);
  assert.equal(s.press(s.last), s.last);
});

// 더 보기를 Enter로 열면 첫 항목에 초점이 갑니다. 이어 누른 셋째 Enter가 묻지도 않고 다른 에이전트에게 넘겼습니다.
test('더 보기를 연 Enter와 스페이스를 이어 누르는 동안에는 아무것도 고르지 않고, 화살표를 누르면 바로 받는다', t => {
  const open = (name, opener = '더 보기') => {
    const s = screen(t);
    const [trigger, ...items] = [s.add('button', opener), ...['코덱에게 넘겨 이어서', '이대로 완료'].map(text => s.add('button', text, { role: 'menuitem', 'data-press': 'rest' }))];
    s.send('keydown', trigger, { key: 'Tab' });
    s.focus(trigger);
    assert.equal(s.key(name), trigger);
    s.send('click', trigger, { detail: 0 });
    s.focus(items[0]);
    return { ...s, items };
  };
  for (const name of ['Enter', ' ']) for (const gap of [200, 300, 400]) for (const count of [3, 5]) {
    const s = open(name);
    for (let i = 2; i <= count; i++) { s.wait(gap); assert.equal(s.key(name), null, `${gap}ms, ${i}번째`); }
    s.wait(701);
    assert.equal(s.key(name), s.items[0], '손을 멈춘 뒤에는 첫 항목을 고른다');
  }
  const move = (s, key, to) => { s.send('keydown', document.activeElement, { key }); s.focus(s.items[to]); };
  const s = open('Enter');
  s.wait(120);
  move(s, 'ArrowDown', 1);
  assert.equal(s.key(), s.items[1], '화살표로 고른 것은 바로 받는다');
  const back = open('Enter');
  move(back, 'ArrowDown', 1);
  move(back, 'ArrowUp', 0);
  assert.equal(back.key(), back.items[0], '첫 항목으로 돌아와도 바로 받는다');
  // 마우스로 연 목록에서 누른 Enter는 고르려는 것입니다. 0.5초보다 더 늘리지 않습니다.
  const pointed = screen(t);
  const [trigger, first] = [pointed.add('button', '더 보기'), pointed.add('button', '이대로 완료', { role: 'menuitem', 'data-press': 'rest' })];
  pointed.press(trigger);
  pointed.focus(first);
  for (const [wait, taken] of [[400, null], [101, first]]) { pointed.wait(wait); assert.equal(pointed.key(), taken); }
});

// 1180px에서 ‘변경 보기’를 다섯 번 누르면 패널이 열리며 줄이 옮겨 가, 그 자리에 온 ‘이어서 진행’이 실행을 시작했습니다.
test('줄을 옮기는 버튼을 이어 누르는 동안 그 자리에 온 시작 버튼은 쉬고, 다른 자리와 멈춘 뒤의 누름은 받는다', t => {
  const open = () => {
    const s = screen(t);
    const chat = s.add('div'), view = s.add('button', '변경 보기', {}, chat);
    assert.equal(s.press(view), view);
    s.guard.restSpot(chat);
    return { ...s, chat, view, resume: s.add('button', '이어서 진행', { 'data-press': 'rest' }, chat) };
  };
  for (const gap of [400, 460, 520, 900]) for (const by of ['mouse', 'touch']) {
    const s = open();
    for (let i = 2; i <= 5; i++) {
      s.wait(gap - 60);
      s.send('scroll', s.chat);
      s.wait(60);
      assert.equal(s.press(s.resume, [58, 44], by), null, `${gap}ms, ${i}번째`);
    }
    s.wait(1300);
    assert.equal(s.press(s.resume, [58, 44], by), s.resume, '손을 멈춘 뒤');
  }
  const s = open();
  s.wait(550);
  assert.equal(s.press(s.view, [52, 50]), s.view, '변경 보기는 그 자리에서 다시 눌러 닫는다');
  s.guard.restSpot(s.chat);
  s.wait(550);
  assert.equal(s.press(s.resume, [200, 50]), s.resume, '다른 자리의 버튼을 겨눈 누름은 바로 받는다');
  const outside = open();
  const close = outside.add('button', '닫기', { 'data-press': 'rest' });
  outside.wait(550);
  assert.equal(outside.press(close), close, '패널에 온 버튼은 패널이 따로 쉰다');
  // 키로 눌렀으면 이어서 누르는 자리가 없습니다.
  const keyed = open();
  keyed.wait(3000);
  keyed.guard.restSpot(keyed.chat);
  assert.equal(keyed.press(keyed.resume), keyed.resume);
});

test('막 열린 창이 글 칸으로 초점을 옮겨도 창 전체가 쉰다', t => {
  for (const told of [true, false]) {
    const s = screen(t);
    const opener = s.add('button', '커밋');
    const box = s.add('dialog'), title = s.add('h2', '커밋', {}, box), draft = s.add('textarea', '', {}, box), send = s.add('button', '커밋하기', {}, box);
    s.key('Tab');
    s.focus(opener);
    s.focus(title);
    if (told) s.guard.rest(box);
    s.focus(draft);
    assert.equal(s.key(), null);
    s.wait(200);
    s.key('Tab');
    s.focus(send);
    assert.equal(s.key(), null, '창 안의 다른 버튼');
    assert.equal(s.press(send, [300, 300]), told ? null : send, '알리지 않은 창은 곧바로 고를 수 있다');
    s.wait(1000);
    assert.equal(s.key(), send);
    // 창이 읽어 온 뒤에 다시 초점을 옮기면 거기서부터 다시 쉽니다.
    if (told) s.guard.rest(box);
    else { s.send('close', box); s.focus(title); }
    s.wait(400);
    s.focus(draft);
    s.wait(200);
    assert.equal(s.key(), null);
    s.wait(1000);
    assert.equal(s.key(), draft);
  }
});

// 결과 카드가 많은 세션에서 카드마다 화면의 모든 버튼 자리를 재느라 2.6초 동안 화면이 멈췄습니다.
test('누름을 보는 코드는 자리를 재거나 버튼을 모으지 않는다', () => {
  assert.doesNotMatch(read('press-guard.js'), /getBoundingClientRect|elementFromPoint|querySelector|offset(?:Top|Left|Width|Height)|getComputedStyle|checkVisibility/u);
  for (const name of ['app.js', 'run-card.js']) assert.doesNotMatch(read(name), /guard\.moved|\bmoved\(/u, name);
});

test('화면은 다른 처리보다 먼저 한 번만 지켜보고, 글을 보내는 Enter는 되풀이하지 않는다', () => {
  const app = read('app.js');
  assert.equal(app.match(/pressGuard\(\)/gu).length, 1);
  const watched = app.indexOf('\nguard.watch();');
  assert.ok(watched > 0 && watched < app.indexOf('addEventListener('), '맨 먼저 걸어야 다른 처리보다 먼저 본다');
  assert.match(app, /if \(!event\.repeat\) \$\(formId\)\.requestSubmit\(\);/u);
  const seen = [];
  const page = { addEventListener: (type, handler, capture) => { seen.push([type, capture]); page[type] = handler; } };
  pressGuard().watch(page);
  assert.ok(seen.every(([, capture]) => capture === true));
  let stopped = 0;
  const event = { type: 'keydown', key: 'Enter', repeat: true, isTrusted: true, target: null, preventDefault: () => stopped++, stopImmediatePropagation: () => stopped++ };
  page.keydown(event);
  assert.equal(stopped, 2);
});

test('첨부 빼기, 쪽 넘기기, 펼치기는 잇따라 누를 수 있고, 화면이 초점을 주는 시작 버튼은 쉰다고 적혀 있다', () => {
  for (const [file, name] of [['composer-extras.js', 'removeBtn'], ['citations-ui.js', 'remove'], ['session-mail.js', 'clear'], ['sidebar-ui.js', 'entry.toggle'], ['diff-rail-ui.js', 'list'], ['code-ui.js', 'item'], ['diff-review-ui.js', 'element']]) {
    assert.ok(read(file).includes(`${name}.dataset.press = 'repeat';`), file);
  }
  for (const label of ['이전 200줄', '다음 200줄']) assert.ok(read('code-ui.js').includes(`pageButton('${label}'`), label);
  assert.ok(read('app.js').includes("release.dataset.press = 'rest';"), '계속 허용 해제');
  assert.ok(read('changes-ui.js').includes("item.dataset.press = 'rest';"), '변경 보기의 커밋과 되돌리기');
  // 설정의 탭은 390px에서 옆으로 밀려, 0.25초마다 고르면 누른 자리에 다른 탭이 와 있습니다.
  assert.match(read('index.html'), /class="settings-nav" data-press="repeat" role="tablist"/u);
  assert.match(read('index.html'), /id="close-inspector" data-press="leave"/u);
  for (const id of ['inline-approve-plan', 'settings-attach-save']) assert.match(read('index.html'), new RegExp(`id="${id}" data-press="rest"`), id);
});

// ‘지금 실행’을 두 번 누르면 답이 온 뒤 다시 그려진 줄의 새 버튼이 눌려 예약이 두 번 실행됐습니다.
test('목록에서 실행을 시작하는 버튼은 답이 오고 2초가 지날 때까지, 줄을 다시 그려도 눌린 채로 있다', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const calls = [];
  let answer;
  const make = startButtons(button);
  const draw = id => make('quiet-button', '지금 실행', id, () => new Promise((resolve, reject) => { calls.push(id); answer = { resolve, reject }; }));
  const held = item => item.getAttribute('aria-disabled');
  const first = draw('a');
  assert.equal(held(first), null);
  const pressed = first.click();
  first.click();
  assert.deepEqual([calls, held(first), first.disabled], [['a'], 'true', undefined], '끄지 않아 초점이 남는다');
  const again = draw('a'), other = draw('b');
  assert.deepEqual([held(again), held(other)], ['true', null], '다른 예약은 바로 누를 수 있다');
  answer.resolve();
  await pressed;
  again.click();
  t.mock.timers.tick(1999);
  again.click();
  assert.deepEqual([calls, held(again)], [['a'], 'true']);
  t.mock.timers.tick(1);
  assert.equal(held(again), null);
  const failed = again.click();
  assert.deepEqual(calls, ['a', 'a']);
  answer.reject(Error('다른 실행이 진행 중입니다.'));
  await assert.rejects(failed);
  t.mock.timers.tick(2000);
  assert.equal(held(again), null, '실패해도 풀린다');
});
