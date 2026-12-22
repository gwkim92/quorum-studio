// Sidebar: projects and their sessions, the "needs you" filter, the new-session form helpers and the settings list (strict CSP safe).
import { collectNeedsYouItems } from './needs-you-ui.js';
import { sessionStateKey, stateInfo } from './run-state.js';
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
function placeChildren(parent, items) {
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
  selectRoom,
  renderCreateCoordinatorHealth,
  renderOtherProjects,
  chooseProject,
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
      link = button('room-link', undefined, () => selectRoom(id, { ackFailure: true }));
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
        state: collectNeedsYouItems(sessions)[0]?.kind || (hasRunning ? 'running' : ''),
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

  function renderCreateProjectPicks(selectedWorkspace) {
    const box = $('create-project-picks');
    if (!box) return;
    const projects = collectProjects().filter(g => g.workspace);
    if (!projects.length && !chooseProject) {
      box.hidden = true;
      box.replaceChildren();
      return;
    }
    box.hidden = false;
    const form = $('create-form');
    const setSelection = (workspace, projectName = '', coordinator = '', ghAccount = '') => {
      form.elements.workspace.value = workspace;
      if (coordinator) form.elements.coordinator.value = coordinator;
      renderCreateCoordinatorHealth?.();
      if (form.elements.ghAccount && ghAccount !== undefined) form.elements.ghAccount.value = ghAccount;
      $('create-title').textContent = projectName ? `새 세션 · ${projectName}` : '새 세션';
      for (const chip of box.querySelectorAll('.project-pick-chip')) {
        chip.classList.toggle('is-active', chip.dataset.workspace === workspace);
      }
    };
    const chips = projects.map(p => {
      const chip = button('project-pick-chip' + (selectedWorkspace === p.workspace ? ' is-active' : ''), p.name, () => {
        setSelection(p.workspace, p.name, p.coordinator, p.ghAccount);
      });
      chip.dataset.workspace = p.workspace;
      chip.title = p.workspace;
      return chip;
    });
    const noneChip = button('project-pick-chip' + (!selectedWorkspace ? ' is-active' : ''), '폴더 없음', () => {
      setSelection('', '', '', '');
    });
    noneChip.dataset.workspace = '';
    box.replaceChildren(...chips, noneChip);
    if (chooseProject) {
      const pick = button('project-pick-chip', '폴더 선택…', async () => {
        pick.disabled = true;
        $('create-error').textContent = '';
        try {
          const result = await chooseProject();
          if (result.workspace && pick.isConnected) setSelection(result.workspace, pathBase(result.workspace));
        } catch (error) {
          $('create-error').textContent = error.message;
        } finally {
          pick.disabled = false;
        }
      });
      box.append(pick);
    }
  }

  function openCreateSession({ workspace = '', coordinator = '', ghAccount = '', projectName = '' } = {}) {
    const form = $('create-form');
    form.reset();
    form.elements.workspace.value = workspace || '';
    if (coordinator && agentIds.includes(coordinator)) form.elements.coordinator.value = coordinator;
    if (form.elements.ghAccount) form.elements.ghAccount.value = ghAccount || '';
    const resolvedName = projectName || (workspace ? (collectProjects().find(p => p.workspace === workspace)?.name || pathBase(workspace)) : '');
    $('create-title').textContent = resolvedName ? `새 세션 · ${resolvedName}` : '새 세션';
    $('create-error').textContent = '';
    renderCreateProjectPicks(workspace || '');
    openModal($('create-dialog'));
    renderCreateCoordinatorHealth?.({ init: true });
    form.elements.name.focus();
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
    head.append(entry.toggle, actions);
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
      ...(state ? [createStatusIcon(state, 13)] : []),
    ]);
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
    renderOtherProjects?.();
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
    renderCreateProjectPicks,
    openCreateSession,
    renderRooms,
    updateRoomSummary,
  };
}
