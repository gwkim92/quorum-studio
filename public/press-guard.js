// 한 손짓은 한 가지 일만 합니다.
// 두 번 두드리거나 키를 누르고 있으면, 첫 누름이 화면을 바꾼 뒤 나머지 누름이 그 자리에 새로 온 버튼이나 초점이 옮겨 간 입력창에 닿아
// 고르지 않은 일(실행 시작, 쓰던 글 보내기)을 합니다. 화면 전체에서 누름을 한 번 지켜보며 그런 누름을 버립니다.
// 자리를 재거나 버튼을 모으지 않으므로 대화가 길어도 하는 일이 늘지 않습니다. 버튼이나 그것을 담은 자리에 적는 표시는 셋입니다.
//   data-press="repeat"  잇따라 누르는 것(첨부 빼기, 이전·다음, 펼치기, 파일 목록)입니다. 다른 것을 누른 바로 뒤에도 받습니다.
//   data-press="rest"    화면이 초점을 옮겨 주는, 시작하거나 지우는 버튼입니다. 초점이 옮겨 온 직후의 Enter와 스페이스는 받지 않습니다. 메뉴 항목은 메뉴를 연 키를 이어 누르는 동안 계속 받지 않습니다.
//   data-press="leave"   창을 닫거나 그만두는 버튼입니다. 창과 자리가 쉬는 동안에도 받습니다(data-close도 같습니다).
// 커밋 창처럼 읽어 온 뒤에 늦게 열리는 자리는 연 누름과 시간이 떨어져 있어 따로 알 수 없습니다. 그런 자리는 연 쪽이 rest(자리)로, 마지막 버튼이 커밋하거나 되돌리는 창은 restWindow(창)로 알립니다. 누르면 제 줄을 옮기는 버튼은 restSpot(자리)으로 알립니다.

// 받은 누름 뒤 이만큼(ms)은 그 둘레의 다른 것을 누르지 못합니다. 창이 열리거나 초점이 옮겨 온 뒤 쉬는 시간이기도 합니다.
const restTime = 500;
// 쉬는 동안 gap보다 빨리 이어진 누름은 같은 손짓이라 그때부터 다시 restTime을 쉽니다. 처음부터 longest를 넘기지는 않습니다.
const usual = { time: restTime, gap: 350, longest: 1500 };
// 화면이 연 창과 초점을 준 버튼입니다. 거기서 Enter는 곧바로 고르려는 누름일 때가 많아 더 늘리지 않습니다.
const brief = { ...usual, gap: 0 };
// Enter나 스페이스를 누른 뒤 화면이 초점을 준 메시지 칸은, 이어 누른 Enter 하나로 쓰던 글을 보냅니다. 사용자가 그 칸을 누르거나 글을 적기 전에는 더 오래 쉽니다.
// 마우스로 고르거나 Escape로 닫은 뒤의 Enter는 이어 누른 것이 아니라 보내려는 것이므로 brief만큼만 쉽니다.
const givenField = { ...usual, time: 1000 };
// 다른 세션을 열었거나 답을 받아 카드의 버튼이 바뀐 대화입니다. 답이 늦으면 사람은 같은 자리를 더 천천히, 더 여러 번 누릅니다.
export const redrawn = { time: 700, gap: 500, longest: 2000 };
// 늦게 열린 창에서 창을 연 버튼의 자리는, 거기서 손을 이만큼(ms) 멈춰야 새로 누른 것으로 봅니다.
const sameSpot = 1300;
// 누른 뒤 이만큼(ms) 안에 창이 구른 것은 사용자가 굴린 것이 아니라 그 누름이 일으킨 것입니다.
const ownScroll = 400;
// 쉬기 시작한 시각(at), 쉬는 끝 시각(until), 그사이 마지막으로 누른 시각(seen)입니다.
const from = (at, pace = usual) => ({ at, until: at + pace.time, seen: at, pace });
function prolong(span, at) {
  if (at - span.seen < span.pace.gap) span.until = Math.max(span.until, Math.min(at + restTime, span.at + span.pace.longest));
  span.seen = at;
}
// 같은 자리로 보는 거리(px)입니다. 손가락은 마우스보다 넓게 흔들립니다.
const reachOf = type => (type === 'mouse' ? 24 : 32);

const controls = 'a, button, input, select, textarea, summary, label, [role="button"], [role="link"], [role="option"], [role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"], [role="tab"], [role="switch"], [role="checkbox"], [role="radio"]';
const repeats = '[data-press="repeat"], summary';
const leaves = '[data-press="leave"], [data-close]';
// 글을 적지 않아도 커서를 옮겼으면 사용자가 그 칸에 있는 것입니다. 목록이 붙은 칸에서 고르는 화살표도 같습니다.
const steers = /^(?:Arrow|Home|End|Page|Backspace|Delete)/u;
// 메뉴와 목록에서 초점을 옮기는 키입니다.
const moves = /^(?:Arrow|Home$|End$)/u;
const plainInputs = new Set(['button', 'submit', 'reset', 'checkbox', 'radio', 'file', 'range', 'color', 'image']);

function controlOf(target) {
  const el = target.closest?.(controls);
  return el?.tagName === 'LABEL' && el.control ? el.control : el;
}
const isArea = el => el?.tagName === 'TEXTAREA' || Boolean(el?.isContentEditable);
const isField = el => isArea(el) || (el?.tagName === 'INPUT' && !plainInputs.has(el.type));

export function pressGuard(now = () => performance.now()) {
  // 마지막으로 받은 누름과, 그 둘레를 막는 시간입니다.
  let last = null;
  // 지금 누르고 있는 키와 그 키를 누르기 시작한 요소입니다.
  let down = null;
  let focused = null;
  let dialog = null;
  // 바로 앞의 손짓이 초점을 옮기는 것(Tab, 화살표, 누름)이면 그 초점은 사용자가 옮긴 것입니다.
  let steered = false;
  // 바로 앞의 손짓이 Enter나 스페이스, 또는 포인터 없이 온 click(화면 읽기 프로그램, 음성)이었는지입니다.
  let byEnter = false;
  // Enter나 스페이스를 누른 뒤 화면이 초점을 준 메시지 칸입니다. 사용자가 그 칸을 누르거나 글을 적거나 커서를 옮기면 비웁니다.
  let given = null;
  // 쉬는 자리(place)마다의 시간입니다. 키를 쉬고, all이면 누름도 쉽니다.
  let resting = [];
  // 늦게 열린 창(place)을 연 누름의 자리와, 거기서 이어진 누름으로 보는 끝 시각입니다. starts면 그 자리의 시작 버튼(rest)만 받지 않습니다.
  let over = null;
  const start = (place, at, options, pace) => {
    resting = [...resting.filter(span => at < span.until && span.place !== place), { place, ...options, ...from(at, pace) }];
  };
  const restingAt = (target, at) => resting.filter(span => at < span.until && span.place.contains(target));
  function rests(target, at, { el = controlOf(target), press = false } = {}) {
    if (el?.closest(leaves)) return false;
    const spans = restingAt(target, at).filter(span => span.all || !press);
    if (!el?.closest(repeats)) for (const span of spans) prolong(span, at);
    return spans.length > 0;
  }
  // 사용자가 누르거나 글을 적은 칸은 그때부터 쉬지 않습니다.
  function enter(target) {
    if (!isField(target)) return;
    resting = resting.filter(span => !span.place.contains(target));
    given = null;
  }

  // 창을 연 자리를 이어 누르는 동안에는 그 자리의 것을 받지 않습니다. 마지막 버튼은 커밋하거나 되돌리고, 파일 줄은 말없이 선택이 바뀌기 때문입니다.
  // 다른 곳을 누르면 창을 본 것이므로 바로 받습니다.
  function pressesOn({ target, clientX: x, clientY: y, timeStamp: at, pointerType }, el) {
    if (!over) return false;
    if (at >= over.until || !over.place.contains(target) || Math.hypot(x - over.x, y - over.y) > reachOf(pointerType)) {
      over = null;
      return false;
    }
    over.until = at + sameSpot;
    over.pressed = at;
    return over.starts ? Boolean(el?.closest('[data-press="rest"]')) : !el?.closest(leaves);
  }

  function ignoreClick(event) {
    // 키보드와 화면 읽기 프로그램이 만든 누름(detail 0)입니다. 키는 keydown에서 이미 보았습니다.
    if (!event.detail) return false;
    const { clientX: x, clientY: y, timeStamp: at } = event;
    const el = controlOf(event.target);
    const unread = pressesOn(event, el);
    const near = last && at < last.until && Math.hypot(x - last.x, y - last.y) <= reachOf(event.pointerType);
    const other = near && el !== last.el && !el?.closest(repeats);
    if (other) prolong(last, at);
    else enter(el);
    // 가까워서 버리는 누름도 쉬는 자리에서 이어진 손짓입니다.
    if (rests(event.target, at, { el, press: true }) || other || unread) return true;
    // 빈 곳을 누른 것은 아무 일도 하지 않으므로, 바로 고쳐 누를 수 있게 기억하지 않습니다.
    if (el) last = { el, x, y, ...from(at) };
    return false;
  }

  function ignoreKey({ key, target, repeat, shiftKey, isComposing, keyCode, timeStamp }) {
    if (steers.test(key)) enter(target);
    // 메뉴에서 화살표로 고르기 시작했으면 연 키를 이어 누르는 것이 아닙니다.
    if (moves.test(key)) resting = resting.filter(span => span.place !== target);
    if (!['Enter', ' '].includes(key) || isComposing || keyCode === 229) return false;
    if (!repeat) down = { key, target };
    // 글을 적는 칸에서 시작해 그 칸에 남아 있는 키는 글입니다. 보내는 Enter가 되풀이되는지는 그 칸이 봅니다.
    const typing = key === ' ' ? isField(target) : isArea(target);
    if (repeat) return !(typing && down?.key === key && down.target === target);
    // Shift+Enter는 보내지 않고 줄만 바꿉니다.
    return !(typing && (key === ' ' || shiftKey)) && rests(target, timeStamp);
  }

  // 화면이 창을 열거나, 글을 적는 칸(Enter로 보냅니다)이나 rest 버튼으로 초점을 옮기면 거기서 키를 잠깐 쉽니다.
  function follow({ target, timeStamp }) {
    const before = focused, box = target.closest('dialog');
    const opened = box && box !== dialog;
    const byUser = steered || target === before;
    focused = target;
    dialog = box;
    steered = false;
    given = null;
    if (byUser) return;
    // 쓰던 칸을 다시 그려 돌려준 초점은 옮긴 것이 아닙니다.
    const field = isField(target) && !(isField(before) && !before.isConnected);
    if (!opened && !field && !target.matches('[data-press="rest"]')) return;
    // 쉬는 창이 그 안에서 초점을 옮긴 것이면 창 전체가 계속 쉽니다.
    const inside = opened ? [] : restingAt(target, timeStamp);
    for (const span of inside) Object.assign(span, from(timeStamp, span.pace));
    if (opened) start(box, timeStamp, {}, brief);
    if (field && isArea(target)) {
      given = byEnter ? target : null;
      start(target, timeStamp, {}, byEnter ? givenField : brief);
    }
    // 메뉴를 연 키를 이어 누르면 첫 항목을 고르게 됩니다. 이어 누르는 동안은 계속 쉽니다.
    else if (!opened && !inside.length) start(target, timeStamp, {}, byEnter && target.matches('[role="menuitem"]') ? redrawn : brief);
  }

  // 막 열렸거나 막 바뀐 자리(창, 패널, 대화)는 어디를 눌러도 잠깐 받지 않습니다. 그것을 열거나 바꾼 손짓의 나머지가 새 버튼에 떨어지기 때문입니다.
  function rest(place, pace) {
    start(place, now(), { all: true }, pace);
  }

  // 파일을 읽은 뒤에 늦게 열리는 창(커밋, 되돌리기)입니다. 연 버튼의 자리를 기억해, 거기를 이어 누른 손이 읽지도 않은 창에서 커밋하거나 되돌리지 않게 합니다.
  // 창 안에서 누른 것이 거절당해 다시 부른 것이면 이미 본 창이라 rest만 합니다.
  function restWindow(place) {
    rest(place);
    over = last && !place.contains(last.el) ? { place, x: last.x, y: last.y, until: now() + sameSpot, pressed: -Infinity } : null;
  }

  // 누르면 옆 패널이 열려 제 줄이 옮겨 가는 버튼(변경 보기)입니다. 같은 자리를 이어 누르는 동안 그리로 온 시작 버튼(rest)만 쉽니다.
  // 그 버튼 자신과 다른 자리를 겨눈 누름은 바로 받습니다. 키로 눌렀으면 자리가 없으므로 아무것도 하지 않습니다.
  function restSpot(place) {
    if (last && now() < last.until) over = { place, x: last.x, y: last.y, until: now() + sameSpot, starts: true };
  }

  // 화면이 초점을 준 칸의 대화가 늦게 왔습니다. 그동안 사용자가 그 칸을 쓰지 않았으면 처음부터 다시 쉽니다.
  // 기다리다 한 번 더 누른 Enter가, 대화가 오자마자 전부터 있던 초안을 보내지 않게 합니다.
  function again(field) {
    if (given === field) start(field, now(), {}, givenField);
  }

  // 받지 않을 누름이면 true입니다. 스크립트가 만든 누름은 막지 않습니다.
  function ignore(event) {
    const { type, target, key, isTrusted } = event;
    if (!isTrusted) return false;
    // 창 안을 굴리거나, 파일을 고르거나, 글을 적은 사람은 창을 본 것입니다.
    if (over && !over.starts && over.place.contains(target) && (type === 'input' || type === 'scroll' && event.timeStamp - over.pressed > ownScroll)) over = null;
    if (type === 'focusin') follow(event);
    else if (type === 'input') {
      // 이어 누른 스페이스와 Enter가 넣은 빈칸과 줄은 글을 적은 것이 아닙니다.
      if (event.data !== ' ' && !/^insert(?:LineBreak|Paragraph)$/u.test(event.inputType)) enter(target);
    }
    else if (type === 'close') {
      // 닫은 창을 다시 여는 것도 창을 여는 것입니다.
      if (target === dialog) dialog = null;
    } else if (type !== 'scroll') {
      steered = type === 'pointerdown' || key === 'Tab' || moves.test(key);
      byEnter = type === 'click' ? byEnter || !event.detail : ['Enter', ' '].includes(key);
      return type === 'click' ? ignoreClick(event) : type === 'keydown' && ignoreKey(event);
    }
    return false;
  }

  // 다른 처리보다 먼저 보도록 화면(window)에 겁니다.
  function watch(page = window) {
    for (const type of ['pointerdown', 'click', 'keydown', 'input', 'focusin', 'close', 'scroll']) {
      page.addEventListener(type, event => {
        if (!ignore(event)) return;
        event.preventDefault();
        event.stopImmediatePropagation();
      }, true);
    }
  }

  return { ignore, watch, rest, restWindow, restSpot, again };
}

// 목록에서 실행을 시작하는 버튼을 만듭니다. 누른 때부터 답이 오고 2초가 지날 때까지 눌린 채로 둡니다.
// 그사이 줄을 다시 그려도 같은 key의 새 버튼이 눌린 채로 이어받으므로, 두 번 눌러도 한 번만 시작합니다.
export const startedTime = 2000;
export function startButtons(button) {
  const held = new Map();
  return (klass, text, key, start) => {
    const hold = () => { held.set(key, item); item.setAttribute('aria-disabled', 'true'); };
    const item = button(klass, text, async () => {
      if (held.has(key)) return;
      hold();
      try { await start(); } finally {
        setTimeout(() => {
          held.get(key).removeAttribute('aria-disabled');
          held.delete(key);
        }, startedTime);
      }
    });
    if (held.has(key)) hold();
    return item;
  };
}
