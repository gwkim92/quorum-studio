// Sidebar project groups, Needs-You inbox wiring, session list, and room creation helpers (strict CSP safe).
import { createStatusIcon } from './uistacks-ui.js';

function sidebarStatusKind(value) {
  if (!value) return 'queued';
  if (['running', 'stopping'].includes(value.status)) return 'running';
  if (value.attention === 'approval') return 'approval';
  if (value.attention === 'failed') return 'failed';
  if (value.attention === 'blocked' || value.status === 'blocked') return 'blocked';
  if (value.attention === 'reply' || value.attention === 'review' || value.pendingPlan) return 'review';
  if (value.status === 'done') return 'done';
  if (value.status === 'stopped') return 'stopped';
  if (value.status === 'partial') return 'review';
  return 'queued';
}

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
  attentionLabels,
  sessionDotClass,
  agentIds,
  collapsedProjects,
  saveCollapsedProjects,
  projectKeyForRoom,
  renderNeedsYouInbox,
  getRooms,
  getRoom,
  selectRoom,
  renderCreateCoordinatorHealth,
  renderOtherProjects,
  chooseProject,
}) {
  function renderSessionLink(value, isDemo = false) {
    const room = getRoom?.();
    const link = button('room-link', undefined, () => selectRoom(value.id, { ackFailure: true }));
    link.dataset.roomId = value.id;
    const statusIcon = createStatusIcon(sidebarStatusKind(value), 13);
    const title = node('span', 'room-name', value.name);
    link.append(statusIcon, title);
    if (value.mail?.unread) link.append(node('span', 'mail-dot', '새 글 ' + value.mail.unread));
    // 확인 필요(review)의 까닭이 보류 작업이면 작업 패널·대화와 같은 낱말 '보류'로 적습니다.
    const attention = value.attention === 'review' && value.held ? '보류' : attentionLabels[value.attention];
    if (['running', 'stopping'].includes(value.status)) {
      link.append(node('span', 'room-activity', '진행 중'));
      if (value.attention === 'approval') link.append(node('span', 'room-attention is-approval', attention));
    } else if (attention) {
      link.append(node('span', 'room-attention is-' + value.attention, attention));
    } else if (value.pendingPlan) {
      link.append(node('span', 'room-activity', '계획 대기'));
    } else if (isDemo) {
      link.append(node('span', 'room-demo', '데모'));
    } else {
      const age = relativeAge(value.updatedAt);
      if (age) link.append(node('span', 'session-time', age));
    }
    if (room?.id === value.id) link.setAttribute('aria-current', 'page');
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
    const groups = [...byKey.values()].map(group => {
      group.sessions.sort((a, b) => {
        const ra = rankSession(a);
        const rb = rankSession(b);
        if (ra.running !== rb.running) return rb.running - ra.running;
        if (ra.ts !== rb.ts) return rb.ts - ra.ts;
        return a.index - b.index;
      });
      const sessions = group.sessions.map(e => e.item);
      const latest = rankSession(group.sessions[0]);
      const name = group.workspace ? (group.rawName || pathBase(group.workspace)) : t('sidebar.generalGroup');
      const hasRunning = sessions.some(s => ['running', 'stopping'].includes(s.status));
      const urgent = sessions.find(s => s.attention === 'approval')?.attention
        || sessions.find(s => s.attention === 'reply')?.attention
        || sessions.find(s => s.attention === 'failed')?.attention
        || sessions.find(s => s.attention === 'blocked')?.attention
        || sessions.find(s => s.attention === 'review')?.attention
        || '';
      const sample = sessions[0];
      return {
        key: group.key,
        workspace: group.workspace,
        name,
        hasCustomName: Boolean(group.rawName),
        sessions,
        hasRunning,
        urgent,
        coordinator: sample?.coordinator || 'codex',
        ghAccount: sample?.ghAccount || '',
        score: latest,
        order: group.order,
      };
    });
    groups.sort((a, b) => {
      const aGeneral = a.key === '__general__' ? 1 : 0;
      const bGeneral = b.key === '__general__' ? 1 : 0;
      if (aGeneral !== bGeneral) return aGeneral - bGeneral;
      if (a.score.running !== b.score.running) return b.score.running - a.score.running;
      if (a.score.ts !== b.score.ts) return b.score.ts - a.score.ts;
      return a.order - b.order;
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

  function renderRooms() {
    const rooms = getRooms?.() || [];
    const room = getRoom?.();
    renderNeedsYouInbox({
      container: $('needs-you-inbox'),
      rooms,
      activeRoomId: room?.id || '',
      node,
      onSelectRoom: id => {
        if (id) selectRoom(id, { ackFailure: true });
      },
    });
    const list = $('rooms');
    const previousFocus = list.contains(document.activeElement) && document.activeElement.dataset.roomId;
    const groups = collectProjects();
    const demoRooms = rooms.filter(item => item.demo);
    const children = groups.map(group => {
      const collapsed = collapsedProjects.has(group.key);
      const hasActive = group.sessions.some(item => item.id === room?.id);
      const section = node('section', 'project-group' + (collapsed ? ' is-collapsed' : '') + (hasActive ? ' has-active' : ''));
      section.dataset.projectKey = group.key;

      const head = node('div', 'project-header');
      const toggle = button('project-toggle', undefined, () => {
        if (collapsedProjects.has(group.key)) collapsedProjects.delete(group.key);
        else collapsedProjects.add(group.key);
        saveCollapsedProjects();
        renderRooms();
      });
      toggle.setAttribute('aria-expanded', String(!collapsed));
      toggle.title = group.workspace ? `${group.name} (${group.workspace})` : group.name;
      const [chevron, folderIcon] = projectIcons(group.workspace);
      const label = node('span', 'project-name', group.name);
      toggle.append(chevron, folderIcon, label);
      if (collapsed && (group.hasRunning || group.urgent)) {
        toggle.append(createStatusIcon(group.hasRunning ? 'running' : group.urgent, 13));
      }

      const actions = node('div', 'project-actions');
      if (group.workspace) {
        const renameBtn = button('project-action-btn', undefined, () => openProjectRename(group));
        renameBtn.append(sidebarSvg(['M10.75 2.75 13.25 5.25 6 12.5H3.5V10z']));
        renameBtn.setAttribute('aria-label', `${group.name} 프로젝트 이름 변경`);
        renameBtn.title = '프로젝트 이름 변경';
        actions.append(renameBtn);
      }
      const addBtn = button('project-action-btn', undefined, () => openCreateSession({
        workspace: group.workspace,
        coordinator: group.coordinator,
        ghAccount: group.ghAccount,
        projectName: group.workspace ? group.name : '',
      }));
      addBtn.append(sidebarSvg(['M8 3.25v9.5M3.25 8h9.5']));
      addBtn.setAttribute('aria-label', `${group.name}에 새 세션 추가`);
      addBtn.title = '새 세션 추가';
      actions.append(addBtn);

      head.append(toggle, actions);
      section.append(head);

      const sessionsBox = node('div', 'project-sessions');
      sessionsBox.hidden = collapsed;
      sessionsBox.replaceChildren(...group.sessions.map(item => renderSessionLink(item, false)));
      section.append(sessionsBox);
      return section;
    });

    if (demoRooms.length) {
      const divider = node('div', 'rooms-divider');
      divider.setAttribute('role', 'separator');
      children.push(divider);
      for (const demoRoom of demoRooms) children.push(renderSessionLink(demoRoom, true));
    }

    list.replaceChildren(...children);
    renderOtherProjects?.();
    if (previousFocus) list.querySelector('[data-room-id="' + CSS.escape(previousFocus) + '"]')?.focus();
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
    renderSessionLink,
    openProjectRename,
    renderCreateProjectPicks,
    openCreateSession,
    renderRooms,
    updateRoomSummary,
  };
}
