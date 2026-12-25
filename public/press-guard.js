// 한 손짓은 한 가지 일만 합니다.
// 두 번 두드리거나 키를 누르고 있으면, 첫 누름이 화면을 바꾼 뒤 나머지 누름이 그 자리에 새로 온 버튼이나 초점이 옮겨 간 입력창에 닿아
// 고르지 않은 일(실행 시작, 쓰던 글 보내기)을 합니다. 화면 전체에서 누름을 한 번 지켜보며 그런 누름을 버립니다.
// 자리를 재거나 버튼을 모으지 않으므로 대화가 길어도 하는 일이 늘지 않습니다. 버튼이나 그것을 담은 자리에 적는 표시는 둘입니다.
//   data-press="repeat"  잇따라 누르는 것(첨부 빼기, 이전·다음, 펼치기, 파일 목록)입니다. 다른 것을 누른 바로 뒤에도 받습니다.
//   data-press="rest"    화면이 초점을 옮겨 주는, 시작하거나 지우는 버튼입니다. 초점이 옮겨 온 직후의 Enter와 스페이스는 받지 않습니다.
// 커밋 창처럼 읽어 온 뒤에 늦게 열리는 자리는 연 누름과 시간이 떨어져 있어 따로 알 수 없습니다. 그런 자리는 연 쪽이 rest(자리)로 알립니다.

// 받은 누름 뒤 이만큼(ms)은 그 둘레의 다른 것을 누르지 못합니다. 창이 열리거나 초점이 옮겨 온 뒤 쉬는 시간이기도 합니다.
const restTime = 500;
// 이보다 빨리 이어진 누름(ms)은 같은 손짓이라 시간을 늘립니다. 처음부터 longest를 넘기지는 않습니다.
const seriesGap = 350;
const longest = 1500;
// 쉬기 시작한 시각(at), 쉬는 끝 시각(until), 그사이 마지막으로 누른 시각(seen)입니다.
const from = at => ({ at, until: at + restTime, seen: at });
function prolong(span, at) {
  if (at - span.seen < seriesGap) span.until = Math.min(at + restTime, span.at + longest);
  span.seen = at;
}
// 같은 자리로 보는 거리(px)입니다. 손가락은 마우스보다 넓게 흔들립니다.
const reachOf = type => (type === 'mouse' ? 24 : 32);

const controls = 'a, button, input, select, textarea, summary, label, [role="button"], [role="link"], [role="option"], [role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"], [role="tab"], [role="switch"], [role="checkbox"], [role="radio"]';
const repeats = '[data-press="repeat"], summary';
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
  // 바로 앞의 손짓이 초점을 옮기는 것(Tab, 누름)이면 그 초점은 사용자가 옮긴 것입니다.
  let steered = false;
  // 쉬는 자리(place)와 그 시간입니다. 키를 쉬고, all이면 누름도 쉬며 쉬지 않고 이어 누르는 동안 더 쉽니다.
  let resting = null;
  function rests(target, at, el = controlOf(target)) {
    if (!resting || at >= resting.until || !resting.place.contains(target)) return false;
    if (resting.all && !el?.closest(repeats)) prolong(resting, at);
    return true;
  }

  function ignoreClick(event) {
    // 키보드와 화면 읽기 프로그램이 만든 누름(detail 0)입니다. 키는 keydown에서 이미 보았습니다.
    if (!event.detail) return false;
    const { clientX: x, clientY: y, timeStamp: at } = event;
    const el = controlOf(event.target);
    const near = last && at < last.until && Math.hypot(x - last.x, y - last.y) <= reachOf(event.pointerType);
    if (near && el !== last.el && !el?.closest(repeats)) {
      prolong(last, at);
      return true;
    }
    if (resting?.all && rests(event.target, at, el)) return true;
    // 빈 곳을 누른 것은 아무 일도 하지 않으므로, 바로 고쳐 누를 수 있게 기억하지 않습니다.
    if (el) last = { el, x, y, ...from(at) };
    return false;
  }

  function ignoreKey({ key, target, repeat, isComposing, keyCode, timeStamp }) {
    if (!['Enter', ' '].includes(key) || isComposing || keyCode === 229) return false;
    if (!repeat) down = { key, target };
    // 글을 적는 칸에서 시작해 그 칸에 남아 있는 키는 글입니다. 보내는 Enter가 되풀이되는지는 그 칸이 봅니다.
    const typing = key === ' ' ? isField(target) : isArea(target);
    if (repeat) return !(typing && down?.key === key && down.target === target);
    return !(typing && key === ' ') && rests(target, timeStamp);
  }

  // 화면이 창을 열거나, 글을 적는 칸(Enter로 보냅니다)이나 rest 버튼으로 초점을 옮기면 거기서 키를 잠깐 쉽니다.
  function follow({ target, timeStamp }) {
    const before = focused, box = target.closest('dialog');
    const opened = box && box !== dialog;
    const byUser = steered || target === before;
    focused = target;
    dialog = box;
    steered = false;
    if (byUser) return;
    // 쓰던 칸을 다시 그려 돌려준 초점은 옮긴 것이 아닙니다.
    const field = isField(target) && !(isField(before) && !before.isConnected);
    if (!opened && !field && !target.matches('[data-press="rest"]')) return;
    // 쉬는 창이 그 안에서 초점을 옮긴 것이면 창 전체가 계속 쉽니다.
    if (!opened && rests(target, timeStamp)) Object.assign(resting, from(timeStamp));
    else resting = { place: opened ? box : target, ...from(timeStamp) };
  }

  // 막 열렸거나 막 바뀐 자리(창, 패널)는 어디를 눌러도 잠깐 받지 않습니다. 그것을 열거나 바꾼 손짓의 나머지가 새 버튼에 떨어지기 때문입니다.
  function rest(place) {
    resting = { place, ...from(now()), all: true };
  }

  // 받지 않을 누름이면 true입니다. 스크립트가 만든 누름은 막지 않습니다.
  function ignore(event) {
    const { type, target, key, isTrusted } = event;
    if (!isTrusted) return false;
    if (type === 'focusin') follow(event);
    else if (type === 'close') {
      // 닫은 창을 다시 여는 것도 창을 여는 것입니다.
      if (target === dialog) dialog = null;
    } else {
      steered = type === 'pointerdown' || key === 'Tab';
      return type === 'click' ? ignoreClick(event) : type === 'keydown' && ignoreKey(event);
    }
    return false;
  }

  // 다른 처리보다 먼저 보도록 화면(window)에 겁니다.
  function watch(page = window) {
    for (const type of ['pointerdown', 'click', 'keydown', 'focusin', 'close']) {
      page.addEventListener(type, event => {
        if (!ignore(event)) return;
        event.preventDefault();
        event.stopImmediatePropagation();
      }, true);
    }
  }

  return { ignore, watch, rest };
}

// 목록에서 실행을 시작하는 버튼을 만듭니다. 누른 때부터 답이 오고 2초가 지날 때까지 눌린 채로 둡니다.
// 그사이 줄을 다시 그려도 같은 key의 새 버튼이 눌린 채로 이어받으므로, 두 번 눌러도 한 번만 시작합니다.
const startedTime = 2000;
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
