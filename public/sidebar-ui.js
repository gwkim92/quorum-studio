// Sidebar: projects and their sessions, the "needs you" filter, the new-session form helpers and the settings list (strict CSP safe).
import { collectNeedsYouItems } from './needs-you-ui.js';
import { isOpen, isQuietRow, isUnread, mostUrgent, needsLook, rowIcon, sessionSide, sessionStateKey, stateInfo } from './run-state.js';
import { lowHeight, pointerRest, reorderAfter } from './layout-rules.js';
import { agentName, elapsedLabel } from './ui-format.js';
import { createStatusIcon } from './uistacks-ui.js';

function sidebarSvg(paths, className) {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('width', '14');
  svg.setAttribute('height', '14');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.5');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  if (className) svg.setAttribute('class', className);
  for (const d of paths) {
    const p = document.createElementNS(ns, 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

export function projectIcons(hasWorkspace) {
  const chevron = sidebarSvg(['M6 4.5 9.5 8 6 11.5'], 'project-chevron');
  const folderIcon = hasWorkspace
    ? sidebarSvg(['M2.25 4.25A1.25 1.25 0 0 1 3.5 3h2.6l1.3 1.5h5.1a1.25 1.25 0 0 1 1.25 1.25v6A1.25 1.25 0 0 1 12.5 13h-9a1.25 1.25 0 0 1-1.25-1.25z'], 'project-folder-icon')
    : sidebarSvg(['M3 4.25h10a1 1 0 0 1 1 1v5.5a1 1 0 0 1-1 1H6.5L3.5 13.75v-2H3a1 1 0 0 1-1-1v-5.5a1 1 0 0 1 1-1Z'], 'project-folder-icon');
  return [chevron, folderIcon];
}

// 목록은 다른 세션의 소식이 올 때마다 다시 그립니다. 누르는 사이에 버튼이 새것으로 바뀌면 클릭이 사라지므로,
// 버튼은 그대로 두고 달라진 내용만 바꾸며, 이미 제자리에 있는 줄은 뺐다가 다시 넣지 않습니다.
const drawn = new WeakMap();
function fill(element, key, make) {
  const signature = JSON.stringify(key);
  if (drawn.get(element) === signature) return;
  drawn.set(element, signature);
  element.replaceChildren(...make());
}
export function placeChildren(parent, items) {
  const wanted = new Set(items);
  for (const child of [...parent.children]) if (!wanted.has(child)) child.remove();
  items.forEach((item, index) => {
    if (parent.children[index] !== item) parent.insertBefore(item, parent.children[index] || null);
  });
}

// 방향키와 Home·End로 목록 안의 초점을 옮깁니다. 숨긴 항목은 건너뛰고 끝에서 처음으로 돕니다.
export function moveFocus(event, items) {
  const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
  if (!step && event.key !== 'Home' && event.key !== 'End') return;
  const list = items.filter(item => !item.hidden);
  const at = list.indexOf(document.activeElement);
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? list.length - 1 : (at + step + list.length) % list.length;
  event.preventDefault();
  list[next]?.focus();
}

// 누른 단추가 다시 그려지며 사라지면 초점이 문서로 떨어져, 다음 Tab은 맨 위에서 시작하고 친 글은 사라집니다.
// 사라졌으면 homeOf(그 단추와 그것을 감싸던 요소들, 가까운 것부터)가 고른 자리로 옮기고,
// 요청하는 동안 꺼졌을 뿐이면 다시 켜질 때 그 단추로 돌아갑니다.
export function keepFocus(homeOf) {
  const shown = item => item.isConnected && item.checkVisibility({ checkVisibilityCSS: true });
  const off = item => item.matches(':disabled');

  // 더 지켜볼 것이 없으면 true입니다.
  function settle(target, around) {
    if (document.activeElement !== document.body) return true;
    if (shown(target) && off(target)) return false;
    const next = shown(target) ? target : homeOf(around);
    if (next && next.tabIndex < 0) next.tabIndex = -1;
    next?.focus({ preventScroll: true });
    return true;
  }

  document.addEventListener('focusout', ({ target, relatedTarget }) => {
    if (relatedTarget) return;
    const around = [];
    for (let item = target; item; item = item.parentElement) around.push(item);
    // 답이 바로 오면 단추는 꺼지자마자 다시 켜집니다. 꺼져서 초점을 잃었는지는 지금만 알 수 있습니다.
    const turnedOff = off(target);
    setTimeout(() => {
      // 요소가 그대로 있으면 사용자가 빈 곳을 눌렀거나 다른 창으로 간 것입니다.
      if ((shown(target) && !off(target) && !turnedOff) || settle(target, around)) return;
      const watch = new MutationObserver(() => { if (settle(target, around)) watch.disconnect(); });
      watch.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['disabled', 'hidden'] });
    });
  });
}

// 사용자가 스스로 입력칸에 들어와 있는지 봅니다. 누르거나, Tab으로 들어오거나, 글을 쓰면 들어온 것입니다. 화면이 옮겨 준 초점은 세지 않습니다.
// line은 입력칸에 딸린 줄입니다. 그 줄의 단추로 옮기거나 창을 연 동안은 떠난 것이 아닙니다.
export function watchEntry(field, line, onChange) {
  let inside = false, cause = '';
  const enter = now => {
    if (inside === now) return;
    inside = now;
    onChange();
  };
  const own = item => item === field || line.contains(item);
  // 키와 누름은 그 자리에서 초점을 옮깁니다. 그보다 늦게 옮겨진 초점은 화면이 옮긴 것입니다.
  const because = why => { cause = why; setTimeout(() => { cause = ''; }); };
  document.addEventListener('keydown', ({ key }) => { if (key === 'Tab') because('tab'); }, true);
  document.addEventListener('mousedown', ({ target }) => { if (line.contains(target)) because('line'); }, true);
  for (const type of ['mousedown', 'input']) field.addEventListener(type, () => enter(true));
  document.addEventListener('focusin', ({ target }) => {
    if (target === field && cause === 'tab') enter(true);
    else if (!own(target) && !target.closest('dialog')) enter(false);
  });
  document.addEventListener('focusout', ({ target, relatedTarget }) => {
    // 다른 앱으로 가면 초점은 그 칸에 남습니다. 사파리는 누른 단추에 초점을 주지 않으므로, 줄을 누른 것이면 그대로 둡니다.
    if (own(target) && !relatedTarget && cause !== 'line' && document.activeElement === document.body) enter(false);
  });
  return { inside: () => inside, leave: () => enter(false) };
}

// 대화는 Tab 정거장 하나입니다. Tab으로 들어오면 가장 새 메시지에 서고, 위아래 화살표로 옮겨 다니며, Esc는 입력칸으로 나갑니다.
// Tab은 서 있는 메시지의 단추와 링크만 지납니다. 다른 메시지의 것은 tabindex만 끄므로 마우스와 화면 읽기 프로그램으로는 그대로 씁니다.
export function createMessageKeys({ list, scroll, leave }) {
  const controls = 'a[href], button, input, select, textarea, summary, video, [tabindex]';
  const before = new WeakMap();
  let current = null;

  const isItem = element => (element.parentElement === list ? !element.matches('.day-divider') : element.matches('[data-id]'));
  function itemOf(element) {
    while (element && element !== list && !isItem(element)) element = element.parentElement;
    return element === list ? null : element;
  }
  // 접는 묶음은 펼치는 줄이 초점을 받고, 펼친 동안에는 그 안의 메시지에도 섭니다.
  const stopOf = item => (item.matches('details') ? item.querySelector('summary') : item);
  const items = () => [...list.children].filter(isItem)
    .flatMap(item => [item, ...(item.matches('details') ? item.querySelectorAll('[data-id]') : [])]).filter(item => item.checkVisibility());
  const newest = () => [...list.children].findLast(item => isItem(item) && item.checkVisibility()) || null;

  function setReach(control, on) {
    if (on === !before.has(control)) return;
    const own = before.get(control);
    if (!on) before.set(control, control.getAttribute('tabindex'));
    else before.delete(control);
    if (on && own === null) control.removeAttribute('tabindex');
    else control.setAttribute('tabindex', on ? own : '-1');
  }
  function mark(root) {
    for (const element of [root, ...root.querySelectorAll(controls + ', [data-id]')]) {
      const on = itemOf(element) === current;
      if (isItem(element) && !element.matches('details')) element.setAttribute('tabindex', on ? '0' : '-1');
      else if (element.matches(controls)) setReach(element, on);
    }
  }
  function stand(item) {
    if (item === current) return;
    const left = current;
    current = item;
    for (const changed of [left, item]) if (changed) mark(changed);
  }
  function go(item, down) {
    stopOf(item).focus({ preventScroll: true });
    const tall = item.getBoundingClientRect().height > scroll.getBoundingClientRect().height;
    item.scrollIntoView({ block: tall ? (down ? 'start' : 'end') : 'nearest' });
  }

  list.setAttribute('aria-description', '위아래 화살표로 메시지를 옮겨 다니고, Esc로 입력칸에 갑니다.');
  list.addEventListener('focusin', event => {
    const item = itemOf(event.target);
    if (item) stand(item);
  });
  list.addEventListener('keydown', event => {
    if (event.defaultPrevented || event.isComposing || event.metaKey || event.ctrlKey || event.altKey) return;
    if (event.key === 'Escape') return leave();
    if (!current || event.target !== stopOf(current)) return;
    const all = items(), at = all.indexOf(current);
    const next = { ArrowUp: all[at - 1], ArrowDown: all[at + 1], Home: all[0], End: all.at(-1) }[event.key];
    const view = scroll.getBoundingClientRect(), box = current.getBoundingClientRect();
    // 화면보다 긴 메시지는 브라우저가 화면을 굴려 끝까지 보인 뒤에 넘어갑니다.
    const more = event.key === 'ArrowDown' ? box.bottom > view.bottom + 1 : event.key === 'ArrowUp' && box.top < view.top - 1;
    if (!next || more) return;
    event.preventDefault();
    go(next, event.key === 'ArrowDown');
  });
  // 그려진 뒤에 초점을 받게 된 것(넘치는 표)입니다.
  list.addEventListener('reachchange', event => mark(event.target));
  new MutationObserver(records => {
    for (const { addedNodes } of records) for (const added of addedNodes) if (added.querySelectorAll && list.contains(added)) mark(added);
    if (!current?.isConnected || !list.contains(document.activeElement)) stand(newest());
  }).observe(list, { childList: true, subtree: true });
  mark(list);
  stand(newest());
}

// 설정 창 하나에 왼쪽 목록(탭)과 오른쪽 묶음을 둡니다. 묶음은 예전에 따로 열던 창처럼 open과 close()를 갖고,
// 다른 항목으로 바꾸거나 창을 닫아 보이지 않게 될 때 close 이벤트를 보냅니다.
export function createSettingsHub(dialog, openModal) {
  const tabs = [...dialog.querySelectorAll('[role="tab"]')];
  const panes = tabs.map(tab => dialog.querySelector('#' + tab.getAttribute('aria-controls')));
  const current = () => panes.find(pane => !pane.hidden);
  const announceClose = pane => pane.dispatchEvent(new Event('close'));

  function show(pane = current()) {
    const before = current();
    panes.forEach((item, index) => {
      item.hidden = item !== pane;
      tabs[index].setAttribute('aria-selected', String(item === pane));
      tabs[index].tabIndex = item === pane ? 0 : -1;
    });
    const tab = tabs[panes.indexOf(pane)];
    if (dialog.open) {
      if (before !== pane) announceClose(before);
    } else {
      openModal(dialog);
      tab.focus();
    }
    // 좁은 화면의 목록은 옆으로 굴러가므로, 고른 항목을 가운데로 데려옵니다.
    tab.scrollIntoView({ block: 'nearest', inline: 'center' });
  }

  panes.forEach((pane, index) => {
    Object.defineProperty(pane, 'open', { get: () => dialog.open && !pane.hidden });
    pane.close = () => dialog.close();
    tabs[index].addEventListener('click', () => show(pane));
  });
  dialog.querySelector('[role="tablist"]').addEventListener('keydown', event => moveFocus(event, tabs));
  dialog.addEventListener('close', () => announceClose(current()));
  return { show };
}

// 대화를 560px 남기고 작업 패널이 쓸 수 있는 폭입니다. 숫자는 styles.css의 .layout과 같습니다.
export const panelRoom = (windowWidth, sidebarOpen) => windowWidth - (sidebarOpen ? 248 : 0) - 560;

// 세션 목록이 대화 위의 서랍이 되는 창입니다: 휴대폰, 그리고 1000px보다 좁은 낮은 창. styles.css의 서랍 규칙과 같은 조건입니다.
export const roomsDrawer = `(max-width: 999px) and (max-height: ${lowHeight}px), (max-width: 620px)`;

// 패널을 대화 옆에 놓을 자리(360px)가 없으면 body에 panel-over를 적습니다. 화면 규칙과 스크립트는 모두 이 클래스만 봅니다.
export function watchPanelPlace(onChange) {
  const { classList } = document.body, drawer = window.matchMedia(roomsDrawer);
  const place = () => {
    const over = panelRoom(window.innerWidth, !drawer.matches && !classList.contains('sidebar-collapsed')) < 360;
    if (over === classList.contains('panel-over')) return;
    classList.toggle('panel-over', over);
    onChange(over);
  };
  window.addEventListener('resize', place);
  new MutationObserver(place).observe(document.body, { attributes: true, attributeFilter: ['class'] });
  place();
}

// 화면 키보드가 대화를 덮었는지 봅니다. iOS는 창의 높이를 그대로 두고 보이는 높이만 줄입니다. 화면을 확대해 줄어든 높이는 키보드가 아닙니다.
export const keyboardCovers = (windowHeight, { height, scale = 1 }) => windowHeight - height * scale > 120;

// 덮인 동안 body에 keyboard-open을 적습니다. 자리를 계산해 옮기지 않고, 화면 규칙이 이 클래스로 입력창을 한 줄로 바꿉니다.
export function watchKeyboard(view = window.visualViewport) {
  if (!view) return;
  const look = () => document.body.classList.toggle('keyboard-open', keyboardCovers(document.documentElement.clientHeight, view));
  view.addEventListener('resize', look);
  look();
}

// 좁은 창에서 대화 위로 나오는 서랍(세션 목록, 작업 패널)입니다. 열려 있는 동안 나머지를 inert로 두어 Tab이 가려진 단추로 가지 않습니다.
// 가림막(#close-panels)은 누를 수 있어야 하므로 inert 밖에 있습니다. returnFocus(opener)는 닫은 뒤 초점을 돌려줍니다.
export function createDrawers({ $, returnFocus, onChange }) {
  const drawers = {
    rooms: { part: $('room-sidebar'), close: '세션 목록 닫기', start: () => $('rooms').querySelector('[aria-current="page"]') || $('open-create') },
    inspector: { part: $('inspector'), close: '작업 패널 닫기', start: () => $('inspector').querySelector('[role="tab"][aria-selected="true"]') },
  };
  const cover = $('close-panels');
  let current = '', opener = null;
  function show(name) {
    if (name === current) return;
    if (!current) opener = document.activeElement;
    current = name;
    for (const [key, { part }] of Object.entries(drawers)) {
      document.body.classList.toggle('show-' + key, key === name);
      part.inert = Boolean(name) && key !== name;
    }
    $('main').inert = Boolean(name);
    cover.hidden = !name;
    if (name) cover.setAttribute('aria-label', drawers[name].close);
    onChange();
    if (name) drawers[name].start()?.focus();
    else returnFocus(opener);
  }
  return { open: show, close: () => show(''), current: () => current };
}

export const defaultSessionName = '새 세션';

// 세션 이름은 첫 요청의 첫 줄에서 따옵니다. 서버는 48자(UTF-16)까지 받습니다.
const nameLimit = 48;
export function sessionName(request) {
  const name = request.split('\n')
    .map(line => line.replace(/\p{Cc}/gu, ' ').trim().replace(/^\/[\w-]+(?=\s|$)/u, '').replace(/\s+/gu, ' ').trim())
    .find(Boolean) || defaultSessionName;
  if (name.length <= nameLimit) return name;
  let short = '';
  for (const char of name) {
    if (short.length + char.length >= nameLimit) break;
    short += char;
  }
  const lastWord = short.lastIndexOf(' ');
  return (lastWord > nameLimit / 2 ? short.slice(0, lastWord) : short).trimEnd() + '…';
}

// 새 폴더의 이름도 첫 요청에서 따옵니다. 이름이 될 말이 없으면 비워 두고 호스트가 정하게 합니다.
export function folderName(typed, request) {
  const name = sessionName(request);
  return (typed.trim() || (name === defaultSessionName ? '' : name.replace(/…$/u, ''))).normalize('NFC');
}

// 이름이 이미 있으면 호스트가 뒤에 번호를 붙입니다. 붙은 번호만 돌려주고, 이름에 처음부터 있던 숫자는 세지 않습니다.
// 호스트는 이름에 쓸 수 없는 글자를 빼므로 글자와 숫자만 견줍니다.
export function addedNumber(wanted, place) {
  const plain = text => text.replace(/[^\p{L}\p{N}]/gu, '');
  const number = / ([2-9]|[1-9]\d{1,2})$/u.exec(place)?.[1] || '';
  return plain(wanted) === plain(place) ? '' : number;
}

const folderLookupMs = 150;

// 새 폴더의 이름 칸입니다. 고르면 경로 칸(path)의 자리에 나타납니다. 화면은 이름만 보내고, 생길 자리는 호스트에 물어 한 줄로 보입니다.
// request(): 이름을 따올 글, plan(이름): 호스트가 정한 이름, report(글): 물어보지 못한 까닭, when: 폴더를 만드는 때
export function createFolderField({ path, name, hint, node, request, plan, report, when }) {
  const box = input => input.closest('label') || input;
  let on = false, own = false, asked = 0, timer = 0;
  async function locate() {
    const turn = ++asked;
    try {
      const wanted = folderName(name.value, request()), { name: place } = await plan(wanted);
      if (turn !== asked) return;
      // 이름이 길면 가운데를 줄여, 어디에 생기는지와 붙은 번호는 늘 보입니다.
      const number = addedNumber(wanted, place), line = node('span', 'folder-path');
      line.title = '~/Quorum/' + place;
      line.append(node('span', '', '~/Quorum/'), node('span', 'folder-path-name', number ? place.slice(0, -number.length - 1) : place));
      if (number) line.append(node('span', '', ' ' + number));
      hint.replaceChildren(line, ` ${when} 이 폴더를 만듭니다.` + (number ? ' 이름이 겹쳐 번호를 붙였습니다.' : ''));
    } catch (error) {
      if (turn === asked) report(error.message);
    }
  }
  function later() {
    clearTimeout(timer);
    timer = setTimeout(locate, folderLookupMs);
  }
  name.setAttribute('aria-describedby', hint.id);
  name.addEventListener('input', () => {
    own = Boolean(name.value.trim());
    later();
  });
  return {
    on: () => on,
    set(next) {
      on = next;
      own = false;
      asked += 1;
      clearTimeout(timer);
      report('');
      hint.textContent = '';
      box(path).hidden = on;
      box(name).hidden = name.disabled = !on;
      if (!on) return;
      path.value = '';
      name.value = folderName('', request());
      locate();
    },
    // 요청을 적는 동안 이름이 따라갑니다. 사용자가 고친 이름은 그대로 둡니다.
    follow() {
      if (!on || own) return;
      name.value = folderName('', request());
      later();
    },
  };
}

const lockRunners = [['pnpm-lock.yaml', 'pnpm test'], ['yarn.lock', 'yarn test'], ['bun.lock', 'bun run test'], ['bun.lockb', 'bun run test']];

function hasTestScript(source) {
  try {
    const script = JSON.parse(source).scripts?.test;
    return Boolean(script) && !/no test specified/u.test(script);
  } catch { return false; }
}

// 프로젝트 맨 위 폴더의 파일에서 테스트 명령을 찾습니다. 찾지 못하면 빈 글자를 돌려주고 묻지 않습니다.
// list(): 파일 이름 목록, read(name): 파일 내용
export async function detectTestCommand({ list, read }) {
  const files = new Set(await list().catch(() => []));
  const text = async name => (files.has(name) ? read(name).catch(() => '') : '');
  if (hasTestScript(await text('package.json'))) return lockRunners.find(([lock]) => files.has(lock))?.[1] || 'npm test';
  if (files.has('Cargo.toml')) return 'cargo test';
  if (files.has('go.mod')) return 'go test ./...';
  if (files.has('Package.swift')) return 'swift test';
  if (files.has('pytest.ini') || files.has('conftest.py') || /pytest/u.test(await text('pyproject.toml'))) return 'pytest';
  return /^test\s*:(?!=)/mu.test(await text('Makefile')) ? 'make test' : '';
}

// '확인 필요'의 수를 말로 풉니다. fresh는 그 가운데 아직 열어 보지 않았거나 답을 기다리는 세션의 수입니다.
function waitingText(count, fresh) {
  if (!fresh) return `확인을 마치지 않은 세션 ${count}개`;
  return `새로 확인할 세션 ${fresh}개` + (count > fresh ? `, 남은 세션 ${count - fresh}개` : '');
}

export function createSidebarController({
  $,
  node,
  button,
  openModal,
  t,
  pathBase,
  relativeAge,
  agentIds,
  collapsedProjects,
  saveCollapsedProjects,
  projectKeyForRoom,
  getRooms,
  getRoom,
  remote,
  selectRoom,
  renderCreateCoordinatorHealth,
  renderOtherProjects,
  openProjects,
  onList,
  chooseProject,
  planFolder,
  newRequest,
  isReadOnlyProject = () => false,
  getProjects = () => [],
  projectOrder = [],
  saveProjectOrder = () => {},
  unreadSince = '',
  onWaiting,
}) {
  // 세션 줄과 프로젝트 묶음은 화면에 있는 동안 같은 요소를 씁니다.
  const sessionLinks = new Map(), projectSections = new Map();
  const filter = $('needs-you-filter');
  let onlyWaiting = false;

  filter.addEventListener('click', () => {
    onlyWaiting = !onlyWaiting;
    renderRooms({ moveNow: true });
  });

  // 목록 위에서 포인터를 움직이거나 키보드로 안을 다니는 동안과 그 뒤 잠깐은 그려 둔 차례(프로젝트 → 세션 id)를 지킵니다.
  // 줄을 누르면 초점이 그 줄에 남으므로, 마우스가 두고 간 초점까지 치면 새 세션이 다른 곳을 누를 때까지 나타나지 않습니다.
  const list = $('rooms');
  let drawnOrder = new Map(), pointed = false, pointedProject = '', held = 0, lastHere = '';
  const inUse = () => Boolean(held) || (list.contains(document.activeElement) && document.activeElement.matches(':focus-visible'));
  function hold(time) {
    clearTimeout(held);
    held = setTimeout(() => {
      held = 0;
      if (!inUse()) renderRooms();
    }, time);
  }
  for (const type of ['pointerenter', 'pointermove', 'wheel']) {
    list.addEventListener(type, ({ target }) => {
      pointed = true;
      pointedProject = target.closest('.project-group')?.dataset.projectKey;
      hold(pointerRest);
    }, { passive: true });
  }
  list.addEventListener('pointerleave', () => { pointed = false; hold(reorderAfter); });
  list.addEventListener('focusout', () => { if (!held) hold(reorderAfter); });

  // 한 줄의 글은 2초에 한 번까지만 바뀝니다. 더 일찍 온 소식은 그림까지 함께 기다렸다가 한 번에 보입니다.
  // byUser: 사용자가 단추를 눌러 다시 그리는 중이라 기다리지 않습니다.
  const textRest = 2000, shownRows = new WeakMap();
  let late = 0, byUser = false;
  const sideOf = value => sessionSide(value, {
    filtered: onlyWaiting, time: relativeAge(value.updatedAt), person: agentName, elapsed: at => (at ? elapsedLabel(Date.now() - Date.parse(at)) : ''),
  });
  function paced(link, value) {
    const last = shownRows.get(link), now = Date.now(), { text } = sideOf(value);
    const changes = Boolean(last) && text !== last.text && !byUser;
    const wait = changes ? last.at + textRest - now : 0;
    if (wait > 0) {
      late ||= setTimeout(() => { late = 0; renderRooms(); }, wait);
      return last.value;
    }
    shownRows.set(link, { value, text, at: changes ? now : last?.at ?? 0 });
    return value;
  }
  // 걸린 시간은 도움말에만 있으므로 가리킬 때 다시 셉니다.
  list.addEventListener('pointerover', ({ target }) => {
    const link = target.closest('.room-link'), row = shownRows.get(link);
    if (row) link.title = sideOf(row.value).title;
  });

  function sessionLink(id) {
    let link = sessionLinks.get(id);
    if (!link) {
      link = button('room-link', undefined, () => selectRoom(id));
      link.dataset.roomId = id;
      sessionLinks.set(id, link);
    }
    return link;
  }

  function renderSession(item) {
    const link = sessionLink(item.id), { name } = item, value = { ...paced(link, item), name };
    const key = sessionStateKey(value);
    const { word, short = word, tone } = stateInfo(key), icon = rowIcon(value);
    const mail = value.mail?.unread || 0;
    const unread = isUnread(value, unreadSince);
    const side = sideOf(value);
    // '작업 중' 같은 단계는 진행 중이라는 말을 품고 있습니다.
    const spoken = [unread && '새 결과', short !== side.text && !side.text.endsWith(' 중') && word].filter(Boolean).join(' · ');
    link.dataset.tone = tone;
    link.title = side.title;
    const open = isOpen(value);
    link.classList.toggle('is-open', open);
    link.classList.toggle('is-unread', unread);
    link.classList.toggle('is-quiet', isQuietRow(value));
    const time = node('span', 'session-time', side.text);
    time.dataset.tone = side.tone;
    fill(link, [name, icon, side.text, side.tone, mail, spoken, unread], () => [
      createStatusIcon(icon, 14),
      node('span', 'room-name', name),
      ...(mail ? [node('span', 'count-badge', '새 글 ' + mail)] : []),
      ...(unread ? [node('span', 'unread-dot')] : []),
      ...(spoken ? [node('span', 'sr-only', spoken)] : []),
      ...(side.text ? [time] : []),
    ]);
    if (getRoom?.()?.id === value.id) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
    return link;
  }

  // 세션의 자리는 사용자가 마지막으로 요청한 때(requestedAt)가 정합니다. 실행이 끝나거나 답이 와도 자리는 그대로입니다.
  // 그 때를 모르는 호스트에서는 처음 본 차례를 지키고, 실행을 시작할 때만 맨 위로 올립니다.
  const places = new Map();
  function placeOf(item) {
    const running = ['running', 'stopping'].includes(item.status);
    const known = places.get(item.id);
    let at = Date.parse(item.requestedAt);
    if (!Number.isFinite(at)) {
      at = !known ? Date.parse(item.updatedAt) || 0
        : running && !known.running ? Math.max(...[...places.values()].map(place => place.at)) + 1 : known.at;
    }
    const place = { at, running, first: known?.first ?? places.size };
    places.set(item.id, place);
    return place;
  }

  // 프로젝트의 자리는 등록한 순서입니다. 그다음에 목록에 없는 폴더를 첫 세션을 만든 순서로, 맨 끝에 폴더 없는 묶음을 둡니다.
  // 등록한 목록은 세션보다 늦게 오므로 지난번 순서를 적어 두었다가 먼저 씁니다. 원격 기기는 그 목록을 받지 못합니다.
  let keptOrder = [...projectOrder];
  function orderProjects(groups) {
    const listed = getProjects().map(project => projectKeyForRoom({ workspace: project.path }));
    const found = [...groups].sort((a, b) => a.born - b.born || 0);
    const next = [...new Set([...listed, ...keptOrder, ...found.map(group => group.key)])].slice(0, 200);
    if (next.join('\n') !== keptOrder.join('\n')) {
      keptOrder = next;
      saveProjectOrder(next);
    }
    const rank = group => (group.workspace ? next.indexOf(group.key) : next.length);
    return groups.sort((a, b) => rank(a) - rank(b));
  }

  function collectProjects() {
    const byKey = new Map();
    const groupOf = workspace => {
      const key = projectKeyForRoom({ workspace });
      if (!byKey.has(key)) byKey.set(key, { key, workspace, rawName: '', missing: false, sessions: [] });
      return byKey.get(key);
    };
    // 세션이 없는 프로젝트도 자리를 갖습니다. 앱이 만든 폴더(general)는 폴더 없는 묶음이 대신합니다.
    for (const project of getProjects()) {
      if (project.general || !project.path) continue;
      const group = groupOf(project.path);
      if (project.name && project.name !== pathBase(project.path)) group.rawName = project.name;
      group.missing = project.status === 'missing';
    }
    for (const item of getRooms?.() || []) {
      if (item.demo) continue;
      const group = groupOf(item.workspace || '');
      if (item.projectName) group.rawName = item.projectName;
      if (item.projectStatus === 'missing') group.missing = true;
      group.sessions.push({ item, place: placeOf(item) });
    }
    return orderProjects([...byKey.values()].map(group => {
      const sessions = group.sessions.sort((a, b) => b.place.at - a.place.at || a.place.first - b.place.first).map(entry => entry.item);
      const running = sessions.some(item => ['running', 'stopping'].includes(item.status));
      return {
        key: group.key,
        workspace: group.workspace,
        born: Math.min(...sessions.map(item => Date.parse(item.createdAt) || Infinity)),
        name: group.workspace ? (group.rawName || pathBase(group.workspace)) : t('sidebar.generalGroup'),
        hasCustomName: Boolean(group.rawName),
        missing: group.missing,
        empty: !sessions.length,
        sessions,
        // 접은 프로젝트의 한 줄 상태: 사용자를 기다리는 것이 도는 것보다 먼저입니다. 정리한 결과는 기다리지 않습니다.
        state: mostUrgent(sessions.filter(item => !item.settled).map(sessionStateKey)) || (running ? 'running' : ''),
        coordinator: sessions[0]?.coordinator || 'codex',
        ghAccount: sessions[0]?.ghAccount || '',
      };
    }));
  }

  function openProjectRename(group) {
    if (!group?.workspace) return;
    const form = $('project-rename-form');
    form.elements.workspace.value = group.workspace;
    form.elements.name.value = group.hasCustomName ? group.name : '';
    form.elements.name.placeholder = `기본값: ${pathBase(group.workspace)}`;
    $('project-rename-path').textContent = group.workspace;
    $('project-rename-error').textContent = '';
    openModal($('project-rename-dialog'));
    form.elements.name.focus();
  }

  // 원격 기기와 폴더 선택 창을 열 수 없는 곳에는 planFolder가 없고, 그때는 새 폴더를 고를 수 없습니다.
  const newFolder = planFolder && createFolderField({
    path: $('create-form').elements.workspace, name: $('create-form').elements.folder, hint: $('create-folder-hint'), node,
    request: () => $('create-form').elements.request.value,
    plan: planFolder,
    report: text => { $('create-error').textContent = text; },
    when: '시작하면',
  });
  if (newFolder) $('create-form').elements.request.addEventListener('input', newFolder.follow);
  // 빈 폴더에는 고칠 것이 없으므로 예시도 새로 만드는 일로 바꿉니다.
  const requestExample = newFolder && $('create-form').elements.request.placeholder;

  // selected: 고른 폴더 경로, ''는 폴더 없음, undefined는 아직 고르지 않음, making: 새 폴더를 고름
  function renderCreateProjectPicks(selected, making) {
    const box = $('create-project-picks');
    const form = $('create-form');
    const pick = (workspace, projectName = '', coordinator = '', ghAccount = '') => {
      newFolder?.set(workspace === undefined);
      form.elements.workspace.value = workspace || '';
      if (coordinator) form.elements.coordinator.value = coordinator;
      form.elements.ghAccount.value = ghAccount;
      $('create-title').textContent = projectName ? `새 세션 · ${projectName}` : '새 세션';
      markCreateProject(workspace);
      renderCreateCoordinatorHealth?.();
    };
    const chip = (workspace, name, action) => {
      const item = button('project-pick-chip', name, action);
      item.dataset.workspace = workspace;
      item.title = workspace;
      return item;
    };
    const make = button('project-pick-chip', '새 폴더 만들기', () => pick());
    make.dataset.newFolder = '';
    box.hidden = $('create-folder-hint').hidden = false;
    box.replaceChildren(
      ...collectProjects().filter(group => group.workspace && !(group.empty && group.missing)).map(p => chip(p.workspace, p.name, () => pick(p.workspace, p.name, p.coordinator, p.ghAccount))),
      ...(newFolder ? [make] : []),
      chip('', '폴더 없이 질문만', () => pick('')),
    );
    if (chooseProject) {
      const choose = button('project-pick-chip', '폴더 선택…', async () => {
        choose.disabled = true;
        $('create-error').textContent = '';
        try {
          const result = await chooseProject();
          if (result.workspace && choose.isConnected) pick(result.workspace, pathBase(result.workspace));
        } catch (error) {
          $('create-error').textContent = error.message;
        } finally {
          choose.disabled = false;
        }
      });
      box.append(choose);
    }
    // 연결한 프로젝트가 하나도 없으면 새 폴더를 고른 채로 엽니다.
    // 목록을 아직 받지 못했으면 프로젝트가 없는지 알 수 없습니다. 받은 목록에는 앱이 만든 폴더라도 하나는 있습니다.
    newFolder?.set(making || (selected === undefined && getProjects().length > 0 && !collectProjects().some(group => group.workspace)));
    markCreateProject(selected);
  }

  function markCreateProject(selected) {
    const making = Boolean(newFolder?.on());
    for (const chip of $('create-project-picks').querySelectorAll('[data-workspace], [data-new-folder]')) {
      const active = 'newFolder' in chip.dataset ? making : !making && chip.dataset.workspace === selected;
      chip.classList.toggle('is-active', active);
      chip.setAttribute('aria-pressed', String(active));
    }
    if (newFolder) $('create-form').elements.request.placeholder = making ? '예: 지출을 적고 월별 합계를 보는 가계부를 만들어 주세요' : requestExample;
    if (!making) $('create-folder-hint').textContent = selected === '' ? '질문에 답하기만 하고 파일은 만들거나 고치지 않습니다.' : '';
  }

  // 새 폴더를 만든 뒤에 세션을 만들지 못했으면 그 폴더를 고른 것으로 바꿉니다. 다시 시작해도 폴더를 또 만들지 않습니다.
  function useCreatedFolder(workspace) {
    const form = $('create-form');
    newFolder.set(false);
    // 이 폴더로 미리 고른 테스트 허용이 폴더가 바뀌었다고 지워지지 않게 합니다.
    form.dataset.workspace = form.elements.workspace.value = workspace;
    form.elements.workspace.dispatchEvent(new Event('input', { bubbles: true }));
  }

  function openCreateSession({ workspace, coordinator = '', ghAccount = '', projectName = '', making = false } = {}) {
    const form = $('create-form');
    form.reset();
    form.hidden = false;
    $('create-tests').hidden = true;
    $('create-options').open = false;
    form.elements.workspace.value = workspace || '';
    form.elements.request.value = newRequest?.() || '';
    if (coordinator && agentIds.includes(coordinator)) form.elements.coordinator.value = coordinator;
    form.elements.ghAccount.value = ghAccount || '';
    const resolvedName = projectName || (workspace ? (collectProjects().find(p => p.workspace === workspace)?.name || pathBase(workspace)) : '');
    $('create-title').textContent = resolvedName ? `새 세션 · ${resolvedName}` : '새 세션';
    // 원격 기기에서는 세션을 만들 수 없습니다. 요청을 다 쓴 뒤에 거절하지 않도록 먼저 알립니다.
    form.elements.request.disabled = form.querySelector('[type=submit]').disabled = Boolean(remote);
    $('create-error').textContent = remote ? '새 세션은 Quorum을 실행 중인 Mac에서만 만들 수 있습니다. 여기서는 이미 있는 세션에 요청을 보내세요.' : '';
    renderCreateProjectPicks(workspace, making);
    renderCreateCoordinatorHealth?.({ init: true });
    openModal($('create-dialog'));
    form.elements.request.focus();
  }

  function projectSection(key) {
    let entry = projectSections.get(key);
    if (entry) return entry;
    entry = { section: node('section', 'project-group'), sessions: node('div', 'project-sessions') };
    entry.section.dataset.projectKey = key;
    entry.toggle = button('project-toggle', undefined, () => {
      if (!collapsedProjects.delete(key)) collapsedProjects.add(key);
      saveCollapsedProjects();
      renderRooms();
    });
    entry.access = button('project-action-btn project-access-btn');
    entry.access.append(sidebarSvg(['M5.25 7.25V5a2.75 2.75 0 0 1 5.5 0v2.25', 'M3.75 7.25h8.5v5.5h-8.5z']));
    entry.access.setAttribute('popovertarget', 'project-access');
    entry.access.title = '읽기 전용 · 편집 허용 방법 보기';
    entry.access.setAttribute('aria-label', entry.access.title);
    entry.missing = button('project-action-btn project-missing-btn', undefined, () => openProjects(entry.group.workspace));
    entry.missing.append(createStatusIcon('approval', 14));
    entry.missing.title = '폴더를 찾을 수 없음 · 다시 연결';
    entry.missing.setAttribute('aria-label', entry.missing.title);
    entry.rename = button('project-action-btn', undefined, () => openProjectRename(entry.group));
    entry.rename.append(sidebarSvg(['M10.75 2.75 13.25 5.25 6 12.5H3.5V10z']));
    entry.rename.title = '프로젝트 이름 변경';
    const addSession = () => openCreateSession({
      workspace: entry.group.workspace,
      coordinator: entry.group.coordinator,
      ghAccount: entry.group.ghAccount,
      projectName: entry.group.workspace ? entry.group.name : '',
    });
    entry.add = button('project-action-btn', undefined, addSession);
    entry.add.append(sidebarSvg(['M8 3.25v9.5M3.25 8h9.5']));
    entry.add.title = '새 세션 추가';
    // 세션이 없는 프로젝트의 한 줄입니다.
    entry.empty = button('room-link is-empty', undefined, addSession);
    entry.empty.append(sidebarSvg(['M8 3.25v9.5M3.25 8h9.5']), node('span', 'room-name', '새 세션'));
    const head = node('div', 'project-header'), actions = node('div', 'project-actions');
    actions.append(entry.rename, entry.add);
    entry.toggle.dataset.press = 'repeat';
    head.append(entry.toggle, entry.missing, entry.access, actions);
    entry.section.append(head, entry.sessions);
    projectSections.set(key, entry);
    return entry;
  }

  function renderProject(group) {
    const entry = projectSection(group.key);
    entry.group = group;
    const collapsed = !onlyWaiting && collapsedProjects.has(group.key);
    entry.section.classList.toggle('is-collapsed', collapsed);
    // 거르는 동안에는 모든 프로젝트를 펼쳐 보이므로 접기 버튼을 쓰지 않습니다.
    entry.toggle.disabled = onlyWaiting;
    entry.toggle.setAttribute('aria-expanded', String(!collapsed));
    entry.toggle.title = group.workspace ? `${group.name} (${group.workspace})` : group.name;
    const state = collapsed ? group.state : '';
    fill(entry.toggle, [group.name, state], () => [
      projectIcons(group.workspace)[0],
      node('span', 'project-name', group.name),
      ...(state ? [createStatusIcon(stateInfo(state).icon, 13)] : []),
    ]);
    // 폴더가 없으면 편집 허용은 그다음 일입니다.
    const { missing } = group;
    entry.missing.hidden = !missing || !openProjects;
    entry.access.hidden = missing || !isReadOnlyProject(group.workspace);
    entry.rename.hidden = !group.workspace;
    entry.rename.setAttribute('aria-label', `${group.name} 프로젝트 이름 변경`);
    entry.add.setAttribute('aria-label', `${group.name}에 새 세션 추가`);
    entry.sessions.hidden = collapsed;
    entry.empty.setAttribute('aria-label', `새 세션 · ${group.name}`);
    placeChildren(entry.sessions, group.empty && !missing ? [entry.empty] : group.sessions.map(renderSession));
    return entry.section;
  }

  // 단추의 수는 해결하지 않은 세션 전부이고, 색은 그 가운데 새로 볼 것이 있는지를 말합니다.
  function renderFilter(count, fresh) {
    onlyWaiting = onlyWaiting && count > 0;
    filter.hidden = !count;
    filter.textContent = '확인 필요 ' + count;
    filter.classList.toggle('is-new', fresh > 0);
    filter.title = onlyWaiting ? '모든 세션 보기' : waitingText(count, fresh);
    filter.setAttribute('aria-pressed', String(onlyWaiting));
    onWaiting?.({ count, fresh });
  }

  // 쓰는 중인 목록에서는 줄을 옮기지 않고, 거르는 동안 해결된 줄도 바로 빼지 않습니다. 지운 세션은 사라집니다.
  // 새 줄은 그 프로젝트의 맨 아래에, 방금 연 세션만 맨 위에 넣습니다. 가리키는 줄이 밀리지 않도록 그 위의 프로젝트는 손이 멎을 때까지 기다립니다.
  function keepPlaces(wanted, all) {
    const here = getRoom?.()?.id;
    const groups = new Map(all.map(group => [group.key, group]));
    const drawn = new Set([...drawnOrder.values()].flat());
    const fresh = new Map(wanted.map(group => [group.key, group.sessions.filter(item => !drawn.has(item.id))]));
    const keys = [...drawnOrder.keys(), ...[...fresh.keys()].filter(key => !drawnOrder.has(key))];
    const first = held && pointed ? keys.indexOf(pointedProject) : 0;
    return keys.filter(key => groups.has(key)).map(key => {
      const group = groups.get(key);
      const byId = new Map(group.sessions.map(item => [item.id, item]));
      const kept = (drawnOrder.get(key) || []).filter(id => byId.has(id)).map(id => byId.get(id));
      const added = fresh.get(key) || [];
      return { ...group, sessions: [
        ...added.filter(item => item.id === here), ...kept,
        ...added.filter(item => item.id !== here && keys.indexOf(key) >= first),
      ] };
    });
  }

  // moveNow: 사용자가 목록을 바꾸는 단추를 직접 눌렀을 때입니다. 그때는 기다리지 않습니다.
  function renderRooms({ moveNow = false } = {}) {
    byUser = moveNow;
    owed = false;
    const rooms = getRooms?.() || [];
    const waiting = new Set(collectNeedsYouItems(rooms).map(item => item.id));
    renderFilter(waiting.size, rooms.filter(needsLook).length);
    const here = getRoom?.()?.id;
    // 거르는 중에도 지금 보는 세션은 남깁니다. 답을 보내자마자 줄이 사라지면 어디에 있는지 알 수 없습니다.
    const shown = item => !onlyWaiting || waiting.has(item.id) || item.id === here;
    const all = collectProjects();
    const wanted = all
      .map(group => ({ ...group, sessions: group.sessions.filter(shown) }))
      .filter(group => group.sessions.length || !onlyWaiting);
    const groups = inUse() && drawnOrder.size && !moveNow ? keepPlaces(wanted, all) : wanted;
    const isNew = ![...drawnOrder.values()].some(ids => ids.includes(here));
    drawnOrder = new Map(groups.map(group => [group.key, group.sessions.map(item => item.id)]));
    placeChildren(list, [...groups.map(renderProject), ...rooms.filter(item => item.demo && shown(item)).map(renderSession)]);
    for (const kept of [sessionLinks, projectSections]) {
      for (const [key, item] of kept) if (!(item.section || item).isConnected) kept.delete(key);
    }
    // 연 세션의 줄이 목록 밖에 있으면 보이는 곳까지만 굴립니다. 줄을 눌러 열었으면 이미 보입니다.
    // 화면을 여는 첫 그림에서는 이 뒤에 다른 부분이 나타나 목록이 짧아지므로, 다 그린 다음에 한 번 더 굴립니다.
    if (here !== lastHere && (isNew || !pointed)) {
      const show = () => sessionLinks.get(here)?.scrollIntoView({ block: 'nearest' });
      show();
      if (!lastHere) requestAnimationFrame(show);
    }
    lastHere = here;
    renderOtherProjects?.(); // 호스트가 직접 여는 화면이 다른 프로젝트를 이 목록 아래에 그립니다.
    onList?.();
    const wsList = $('recent-workspaces');
    if (wsList) {
      wsList.replaceChildren(...all.filter(group => group.workspace).map(group => {
        const opt = document.createElement('option');
        opt.value = group.workspace;
        return opt;
      }));
    }
  }

  // 소식은 바로 그립니다. 한꺼번에 오면 첫 소식만 바로 그리고 나머지는 다음 화면에 한 번에 그립니다. 가려진 창에는 다음 화면이 오지 않아 시계도 함께 봅니다.
  let drawn = 0, owed = false;
  function renderNews() {
    if (drawn) { owed = true; return; }
    renderRooms();
    const next = () => {
      if (!drawn) return;
      clearTimeout(drawn);
      drawn = 0;
      if (owed) renderNews();
    };
    drawn = setTimeout(next, 100);
    requestAnimationFrame(next);
  }

  function updateRoomSummary(summary) {
    const rooms = getRooms?.() || [];
    const index = rooms.findIndex(item => item.id === summary.id);
    if (index === -1) rooms.unshift(summary);
    else if (JSON.stringify(rooms[index]) === JSON.stringify(summary)) return;
    else rooms[index] = summary;
    renderNews();
  }

  return {
    collectProjects,
    openProjectRename,
    markCreateProject,
    openCreateSession,
    useCreatedFolder,
    renderRooms,
    updateRoomSummary,
  };
}
