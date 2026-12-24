// Sidebar: projects and their sessions, the "needs you" filter, the new-session form helpers and the settings list (strict CSP safe).
import { collectNeedsYouItems } from './needs-you-ui.js';
import { mostUrgent, sessionStateKey, stateInfo } from './run-state.js';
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

// 패널을 대화 옆에 놓을 자리(360px)가 없으면 body에 panel-over를 적습니다. 화면 규칙과 스크립트는 모두 이 클래스만 봅니다.
export function watchPanelPlace(onChange) {
  const { classList } = document.body;
  const place = () => {
    const over = panelRoom(window.innerWidth, !classList.contains('sidebar-collapsed')) < 360;
    if (over === classList.contains('panel-over')) return;
    classList.toggle('panel-over', over);
    onChange(over);
  };
  window.addEventListener('resize', place);
  new MutationObserver(place).observe(document.body, { attributes: true, attributeFilter: ['class'] });
  place();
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
  newRequest,
  isReadOnlyProject = () => false,
}) {
  // 세션 줄과 프로젝트 묶음은 화면에 있는 동안 같은 요소를 씁니다.
  const sessionLinks = new Map(), projectSections = new Map();
  const filter = $('needs-you-filter');
  let onlyWaiting = false;

  filter.addEventListener('click', () => {
    onlyWaiting = !onlyWaiting;
    renderRooms();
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

  function renderSession(value) {
    const link = sessionLink(value.id);
    const { word, tone, icon } = stateInfo(sessionStateKey(value));
    const unread = value.mail?.unread || 0;
    // 거른 목록에서는 언제인지보다 무엇을 기다리는지가 먼저입니다.
    const side = value.demo ? '데모' : onlyWaiting && word ? word : relativeAge(value.updatedAt);
    link.dataset.tone = tone;
    link.title = [value.name, word].filter(Boolean).join(' · ');
    fill(link, [value.name, icon, word, side, unread], () => [
      createStatusIcon(icon, 13),
      node('span', 'room-name', value.name),
      ...(unread ? [node('span', 'count-badge', '새 글 ' + unread)] : []),
      ...(word && word !== side ? [node('span', 'sr-only', word)] : []),
      ...(side ? [node('span', 'session-time', side)] : []),
    ]);
    if (getRoom?.()?.id === value.id) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
    return link;
  }

  function collectProjects() {
    const rooms = getRooms?.() || [];
    const byKey = new Map();
    for (let i = 0; i < rooms.length; i += 1) {
      const item = rooms[i];
      if (item.demo) continue;
      const key = projectKeyForRoom(item);
      let group = byKey.get(key);
      if (!group) {
        group = {
          key,
          workspace: item.workspace || '',
          rawName: '',
          sessions: [],
          order: i,
        };
        byKey.set(key, group);
      }
      if (item.projectName) group.rawName = item.projectName;
      group.sessions.push({ item, index: i });
    }
    const rankSession = entry => {
      const running = ['running', 'stopping'].includes(entry.item.status) ? 1 : 0;
      const ts = Date.parse(entry.item.updatedAt || '') || 0;
      return { running, ts };
    };
    // 실행 중인 줄끼리는 자리를 지킵니다. 최근 순서로 두면 소식이 올 때마다 서로 자리를 바꿉니다.
    const byActivity = (a, b, order) => b.running - a.running || (a.running ? 0 : b.ts - a.ts) || order;
    const groups = [...byKey.values()].map(group => {
      group.sessions.sort((a, b) => byActivity(rankSession(a), rankSession(b), a.index - b.index));
      const sessions = group.sessions.map(e => e.item);
      const latest = rankSession(group.sessions[0]);
      const name = group.workspace ? (group.rawName || pathBase(group.workspace)) : t('sidebar.generalGroup');
      const hasRunning = sessions.some(s => ['running', 'stopping'].includes(s.status));
      const sample = sessions[0];
      return {
        key: group.key,
        workspace: group.workspace,
        name,
        hasCustomName: Boolean(group.rawName),
        sessions,
        // 접은 프로젝트의 한 줄 상태: 사용자를 기다리는 것이 도는 것보다 먼저입니다.
        state: mostUrgent(sessions.map(sessionStateKey)) || (hasRunning ? 'running' : ''),
        coordinator: sample?.coordinator || 'codex',
        ghAccount: sample?.ghAccount || '',
        score: latest,
        order: group.order,
      };
    });
    groups.sort((a, b) => {
      const aGeneral = a.key === '__general__' ? 1 : 0;
      const bGeneral = b.key === '__general__' ? 1 : 0;
      return aGeneral - bGeneral || byActivity(a.score, b.score, a.order - b.order);
    });
    return groups;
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

  // selected: 고른 폴더 경로, ''는 폴더 없음, undefined는 아직 고르지 않음
  function renderCreateProjectPicks(selected) {
    const box = $('create-project-picks');
    const form = $('create-form');
    const pick = (workspace, projectName = '', coordinator = '', ghAccount = '') => {
      form.elements.workspace.value = workspace;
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
    box.hidden = false;
    box.replaceChildren(
      ...collectProjects().filter(group => group.workspace).map(p => chip(p.workspace, p.name, () => pick(p.workspace, p.name, p.coordinator, p.ghAccount))),
      chip('', '폴더 없음', () => pick('')),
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
    markCreateProject(selected);
  }

  function markCreateProject(selected) {
    for (const chip of $('create-project-picks').querySelectorAll('[data-workspace]')) {
      const active = chip.dataset.workspace === selected;
      chip.classList.toggle('is-active', active);
      chip.setAttribute('aria-pressed', String(active));
    }
  }

  function openCreateSession({ workspace, coordinator = '', ghAccount = '', projectName = '' } = {}) {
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
    renderCreateProjectPicks(workspace);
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
    entry.missing = button('project-action-btn project-missing-btn', undefined, () => openProjects());
    entry.missing.append(createStatusIcon('approval', 14));
    entry.missing.title = '폴더를 찾을 수 없음 · 다시 연결';
    entry.missing.setAttribute('aria-label', entry.missing.title);
    entry.rename = button('project-action-btn', undefined, () => openProjectRename(entry.group));
    entry.rename.append(sidebarSvg(['M10.75 2.75 13.25 5.25 6 12.5H3.5V10z']));
    entry.rename.title = '프로젝트 이름 변경';
    entry.add = button('project-action-btn', undefined, () => openCreateSession({
      workspace: entry.group.workspace,
      coordinator: entry.group.coordinator,
      ghAccount: entry.group.ghAccount,
      projectName: entry.group.workspace ? entry.group.name : '',
    }));
    entry.add.append(sidebarSvg(['M8 3.25v9.5M3.25 8h9.5']));
    entry.add.title = '새 세션 추가';
    const head = node('div', 'project-header'), actions = node('div', 'project-actions');
    actions.append(entry.rename, entry.add);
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
    const missing = group.sessions.some(item => item.projectStatus === 'missing');
    entry.missing.hidden = !missing || !openProjects;
    entry.access.hidden = missing || !isReadOnlyProject(group.workspace);
    entry.rename.hidden = !group.workspace;
    entry.rename.setAttribute('aria-label', `${group.name} 프로젝트 이름 변경`);
    entry.add.setAttribute('aria-label', `${group.name}에 새 세션 추가`);
    entry.sessions.hidden = collapsed;
    placeChildren(entry.sessions, group.sessions.map(renderSession));
    return entry.section;
  }

  function renderFilter(count) {
    onlyWaiting = onlyWaiting && count > 0;
    filter.hidden = !count;
    filter.textContent = '확인 필요 ' + count;
    filter.title = onlyWaiting ? '모든 세션 보기' : '확인할 일이 남은 세션만 보기';
    filter.setAttribute('aria-pressed', String(onlyWaiting));
  }

  function renderRooms() {
    const rooms = getRooms?.() || [];
    const waiting = new Set(collectNeedsYouItems(rooms).map(item => item.id));
    renderFilter(waiting.size);
    // 거르는 중에도 지금 보는 세션은 남깁니다. 답을 보내자마자 줄이 사라지면 어디에 있는지 알 수 없습니다.
    const shown = item => !onlyWaiting || waiting.has(item.id) || item.id === getRoom?.()?.id;
    const groups = collectProjects()
      .map(group => ({ ...group, sessions: group.sessions.filter(shown) }))
      .filter(group => group.sessions.length);
    placeChildren($('rooms'), [...groups.map(renderProject), ...rooms.filter(item => item.demo && shown(item)).map(renderSession)]);
    for (const kept of [sessionLinks, projectSections]) {
      for (const [key, item] of kept) if (!(item.section || item).isConnected) kept.delete(key);
    }
    renderOtherProjects?.(); // 호스트가 직접 여는 화면이 다른 프로젝트를 이 목록 아래에 그립니다.
    onList?.();
    const wsList = $('recent-workspaces');
    if (wsList) {
      const uniquePaths = [...new Set(rooms.filter(r => !r.demo && r.workspace).map(r => r.workspace))];
      wsList.replaceChildren(...uniquePaths.map(p => {
        const opt = document.createElement('option');
        opt.value = p;
        return opt;
      }));
    }
  }

  function updateRoomSummary(summary) {
    const rooms = getRooms?.() || [];
    const index = rooms.findIndex(item => item.id === summary.id);
    if (index === -1) rooms.unshift(summary);
    else if (JSON.stringify(rooms[index]) === JSON.stringify(summary)) return;
    else rooms[index] = summary;
    renderRooms();
  }

  return {
    collectProjects,
    openProjectRename,
    markCreateProject,
    openCreateSession,
    renderRooms,
    updateRoomSummary,
  };
}
