// 한 손짓은 한 가지 일만 합니다.
// 누르고 있는 키, 잇따라 누른 Enter, 두 번 두드린 손가락은 한 손짓입니다. 첫 누름이 화면을 바꾸면 나머지 누름은
// 그 자리에 새로 온 버튼이나 초점이 옮겨 간 입력창에 닿아, 고르지 않은 일(실행 시작, 쓰던 글 보내기)을 합니다.
// 화면 전체에서 한 번 지켜보며 두 가지 누름을 버립니다.
//   1. 손짓이 시작될 때 그 자리에 없던 것을 누른 것
//   2. 화면이 방금 바꾸었거나 방금 초점을 옮겨 준 것을 누른 것

// 한 손짓으로 보는 누름 사이의 시간(ms)입니다. 버린 누름도 손짓을 이어 갑니다.
const seriesTime = 800;
// 바뀐 화면을 보고 누르기까지 걸리는 시간(ms)입니다. 이보다 이른 누름은 바뀌기 전의 화면을 보고 누른 것입니다.
const restTime = 500;
// 같은 자리로 보는 거리(px)입니다. 손가락은 마우스보다 넓게 흔들립니다.
const reachOf = type => (type === 'mouse' ? 12 : 32);

const controls = 'a, button, input, select, textarea, summary, label, [role="button"], [role="link"], [role="option"], [role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"], [role="tab"], [role="switch"], [role="checkbox"], [role="radio"]';
const plainInputs = new Set(['button', 'submit', 'reset', 'checkbox', 'radio', 'file', 'range', 'color', 'image']);
const pressKeys = new Set(['Enter', ' ']);
const heldKeys = new Set(['Enter', ' ', 'Escape']);
const quietKeys = new Set(['Shift', 'Control', 'Alt', 'Meta', 'CapsLock', 'Fn']);
const moveKeys = new Set(['Tab', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown']);

function controlOf(target) {
  for (let el = target; el?.matches; el = el.parentElement) {
    if (el.matches(controls)) return el.tagName === 'LABEL' && el.control ? el.control : el;
  }
  return null;
}
const isArea = el => el?.tagName === 'TEXTAREA' || Boolean(el?.isContentEditable);
const isField = el => isArea(el) || (el?.tagName === 'INPUT' && !plainInputs.has(el.type));

// 다시 그린 버튼은 다른 요소이지만 같은 버튼입니다. 같은 실행·세션·메시지에 붙은 같은 이름의 버튼이면 같은 것으로 봅니다.
const owners = ['data-run-id', 'data-room-id', 'data-id'];
function nameOf(el) {
  if (!el.matches(controls)) return '';
  const names = [el.tagName, el.id, el.getAttribute('data-action'), el.getAttribute('aria-label'), isField(el) ? '' : el.textContent];
  for (const owner of owners) {
    let holder = el;
    while (holder && !holder.hasAttribute(owner)) holder = holder.parentElement;
    names.push(holder?.getAttribute(owner));
  }
  return names.map(name => name || '').join('\n');
}
const record = el => el && { el, name: nameOf(el) };
const placed = el => ({ ...record(el), rect: el.getBoundingClientRect() });
const isSame = (known, el) => Boolean(known) && (known.el === el || Boolean(known.name) && !known.el.isConnected && known.name === nameOf(el));

const stayed = (known, el) => {
  if (!isSame(known, el)) return false;
  const rect = el.getBoundingClientRect();
  return Math.abs(rect.left - known.rect.left) < 3 && Math.abs(rect.top - known.rect.top) < 3;
};

const overlaps = (a, b) => a.left < b.left + b.width && b.left < a.left + a.width && a.top < b.top + b.height && b.top < a.top + a.height;

export function pressGuard({ now = () => performance.now(), hit = (x, y) => document.elementFromPoint(x, y) } = {}) {
  const marks = new WeakMap();
  let pageMovedAt = -Infinity;
  let typedAt = -Infinity;
  let focused = null;
  let focusedAt = -Infinity;
  let steering = false;
  let gesture = null;

  // 화면이 스스로 바뀌었다고 알립니다. place 안의 것만, 없으면 화면 전체를 잠깐 누르지 못하게 합니다.
  // keep은 바꾸기 바로 전에 부를 때만 씁니다. 바뀐 뒤에도 같은 자리에 있는 버튼은 막지 않습니다.
  // under는 그 위에 떠 있던 것이 사라질 때 그것의 자리입니다. 그 밑에 있던 버튼만 막습니다.
  function moved(place, { keep = false, under = null } = {}) {
    const at = now();
    if (!place) { pageMovedAt = at; return; }
    const kept = keep || under ? [...place.querySelectorAll(controls)].map(placed).filter(({ rect }) => !under || !overlaps(rect, under)) : [];
    // 잇따라 바뀌면 앞서 바뀐 것도 제 시간만큼 막습니다.
    marks.set(place, [...(marks.get(place) || []).filter(mark => at - mark.at < restTime), { at, kept }]);
  }

  function changedAt(el) {
    let last = pageMovedAt;
    for (let place = el; place; place = place.parentElement) {
      for (const { at, kept } of marks.get(place) || []) if (!kept.some(item => stayed(item, el))) last = Math.max(last, at);
    }
    return last;
  }

  // 손짓이 시작될 때 누른 자리 둘레에 있던 것들입니다. 옆 버튼을 빗맞힌 뒤 바로 고쳐 누르는 것은 막지 않습니다.
  function around(x, y, reach) {
    const list = new Map();
    for (let dx = -2; dx <= 2; dx += 1) {
      for (let dy = -2; dy <= 2; dy += 1) {
        const el = controlOf(hit(x + dx * reach / 2, y + dy * reach / 2));
        if (el && !list.has(el)) list.set(el, placed(el));
      }
    }
    return [...list.values()];
  }

  function press(event, time) {
    if (!event.isPrimary || event.button > 0) return;
    const reach = reachOf(event.pointerType);
    const { clientX: x, clientY: y } = event;
    if (!(gesture?.x !== undefined && time - gesture.at <= seriesTime && Math.hypot(x - gesture.x, y - gesture.y) <= reach)) {
      gesture = { x, y, startedAt: time, first: record(controlOf(event.target)), near: around(x, y, reach) };
    }
    gesture.at = time;
  }

  function ignoreClick(event, time) {
    // 키보드와 화면 읽기 프로그램이 만든 누름(detail 0)입니다. 키는 keydown에서 이미 보았습니다.
    if (!event.detail) return false;
    const el = controlOf(event.target);
    if (!el || isField(el) || gesture?.x === undefined) return false;
    const known = isSame(gesture.first, el) || gesture.near.some(item => stayed(item, el));
    if (gesture.spent || !known || time - changedAt(el) < restTime) {
      gesture.spent = true;
      return true;
    }
    return false;
  }

  function ignoreKey(event, time) {
    const { key, target } = event;
    if (quietKeys.has(key)) return false;
    if (event.isComposing || event.keyCode === 229 || !heldKeys.has(key)) {
      steering = moveKeys.has(key);
      typedAt = time;
      gesture = null;
      return false;
    }
    const el = controlOf(target) || target;
    const inSeries = gesture?.key === key && (event.repeat || time - gesture.at <= seriesTime);
    if (event.repeat) {
      if (inSeries) gesture.at = time;
      // 글을 적는 칸에서 시작해 그 칸에 남아 있는 키는 글입니다. 보내는 Enter가 되풀이되는지는 그 칸이 봅니다.
      const typing = inSeries && isSame(gesture.first, el) && (key === ' ' ? isField(el) : isArea(el));
      return !typing;
    }
    if (!inSeries) gesture = { key, startedAt: time, first: record(el) };
    gesture.at = time;
    if (!pressKeys.has(key)) return false;
    // 키는 초점이 있는 것을 누르므로, 둘레가 바뀐 것이 아니라 초점이 옮겨 갔는지와 그것을 직접 가리켰는지(moved)를 봅니다. 그 뒤에 글을 적었으면 이미 본 것입니다.
    const own = marks.get(el)?.at(-1).at ?? -Infinity;
    const fresh = Math.max(own, focused?.el === el ? focusedAt : -Infinity);
    if (gesture.spent || !isSame(gesture.first, el) || own >= gesture.startedAt || (fresh > typedAt && time - fresh < restTime)) {
      gesture.spent = true;
      return true;
    }
    return false;
  }

  // 받지 않을 누름이면 true입니다. 스크립트가 만든 누름은 막지 않습니다.
  function ignore(event) {
    if (!event.isTrusted) return false;
    const time = now();
    switch (event.type) {
      case 'pointerdown': steering = true; press(event, time); return false;
      case 'pointerup': if (gesture?.x !== undefined) gesture.at = time; steering = false; return false;
      // 굴리기 시작한 손가락은 누른 것이 아닙니다.
      case 'pointercancel': gesture = null; steering = false; return false;
      case 'mousedown': steering = true; return false;
      case 'mouseup': steering = false; return false;
      case 'click': return ignoreClick(event, time);
      case 'keydown': return ignoreKey(event, time);
      case 'keyup': if (gesture?.key === event.key) gesture.at = time; steering = false; return false;
      // 받아쓰기처럼 키 없이 들어온 글도 앞의 손짓을 끝냅니다. 누르고 있는 Enter와 띄어쓰기가 넣는 것은 글로 치지 않습니다.
      case 'input':
        typedAt = time;
        if (event.data?.trim()) gesture = null;
        return false;
      // Tab이나 누름으로 옮긴 초점은 사용자가 옮긴 것입니다. 창을 오가며, 또는 다시 그린 같은 버튼에 돌아온 초점은 옮긴 것이 아닙니다.
      case 'focusin': {
        const el = controlOf(event.target) || event.target;
        focusedAt = steering || isSame(focused, el) ? -Infinity : time;
        focused = record(el);
        return false;
      }
      default: return false;
    }
  }

  // 다른 처리보다 먼저 보도록 화면(window)에 겁니다.
  function watch(page = window) {
    for (const type of ['pointerdown', 'pointerup', 'pointercancel', 'mousedown', 'mouseup', 'click', 'keydown', 'keyup', 'input', 'focusin']) {
      page.addEventListener(type, event => {
        if (!ignore(event)) return;
        event.preventDefault();
        event.stopImmediatePropagation();
      }, true);
    }
  }

  return { moved, ignore, watch };
}
