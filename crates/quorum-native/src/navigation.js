// Each tab displays one project at a time. Project the visible room data into
// the same sidebar, inbox and command palette used by the regular client.
import { createSettingsHub, createSidebarController, projectIcons } from './sidebar-ui.js';
import { collectNeedsYouItems } from './needs-you-ui.js';
import { createSearchController } from './search-ui.js';
import { foldQuery, highlightParts, snippetAround } from './markdown-text.js';

const $ = id => document.getElementById(id);
const pathBase = path => path.split('/').filter(Boolean).at(-1) || path;
const mailKinds = {message:'메시지', request:'작업 요청', result:'결과 전달'};
const themes = ['system', 'light', 'dark'];
const date = new Intl.DateTimeFormat('ko-KR', {month:'numeric', day:'numeric', hour:'2-digit', minute:'2-digit'});
const runDate = value => Number.isFinite(Date.parse(value)) ? date.format(new Date(value)) : '';

function relativeAge(value) {
  const minutes = Math.floor((Date.now() - Date.parse(value)) / 60000);
  if (!Number.isFinite(minutes)) return '';
  if (minutes < 2) return '방금';
  if (minutes < 60) return Math.floor(minutes) + '분 전';
  if (minutes < 1440) return Math.floor(minutes / 60) + '시간 전';
  if (minutes < 2880) return '어제';
  if (minutes < 10080) return Math.floor(minutes / 1440) + '일 전';
  const day = new Date(value);
  return (day.getMonth() + 1) + '/' + day.getDate();
}

function summary(room, workspace, projectName, name = room.name) {
  const status = room.run?.status;
  const unread = room.messages.filter(m => m.mail?.unread && m.mail.to === room.id).length;
  const attention = status === 'failed' ? 'failed' : '';
  return {
    id:room.id, name, workspace, projectName, status, error:room.run?.error, attention, mail:{unread},
    updatedAt:room.messages.at(-1)?.at || room.updatedAt || room.createdAt,
  };
}

// The search controller expects the regular host's search response. Search
// only the already authenticated projection. A result points to its exact
// source row even when two rooms or messages have identical display text.
function searchVisible(state, rooms, path) {
  const needle = foldQuery(new URL(path, location.origin).searchParams.get('q'));
  const matches = text => foldQuery(text).includes(needle);
  const found = rooms.filter(r => matches(r.name) || matches(r.workspace) || matches(r.projectName));
  const messages = [];
  for (const room of state.rooms) {
    if (messages.length >= 50) break;
    for (let i = room.messages.length - 1; i >= 0 && messages.length < 50; --i) {
      const m = room.messages[i];
      const text = [m.text, ...(m.attachments || []).map(f => f.name)].filter(Boolean).join(' ');
      if (!matches(text)) continue;
      messages.push({
        roomId:room.id, roomName:room.name, messageId:i, author:m.author, at:m.at,
        text:snippetAround(text.normalize('NFC').replace(/\s+/gu, ' '), needle),
      });
    }
  }
  return {rooms:found, messages};
}

export function mountNavigation({
  node, label, renderOtherProjects, getState, current, choose, create, rename, connect, inspect, sharing, backup, composeMail, savePreferences,
}) {
  // Shared controllers use (tag, className, text), native helpers use (tag, text, className).
  const element = (tag, cls, text) => node(tag, text, cls);
  function button(cls, text, click) {
    const el = node('button', text, cls);
    el.type = 'button';
    el.onclick = click;
    return el;
  }
  const narrow = matchMedia('(max-width:620px)');
  const classes = document.body.classList;
  const collapsedProjects = new Set();
  let rooms = [], signature, workspace, alias;

  function panel(open) {
    const overlay = open && narrow.matches;
    if (overlay) classes.remove('show-inspector');
    classes.toggle('show-rooms', overlay);
    $('toggle-rooms').setAttribute('aria-expanded', String(overlay));
    $('close-panels').hidden = !overlay && !classes.contains('show-inspector');
    $('room-sidebar').inert = narrow.matches ? !overlay : classes.contains('sidebar-collapsed');
  }

  function selectRoom(id, {messageId} = {}) {
    if (!getState().rooms.some(r => r.id === id)) return false;
    panel(false);
    if (collapsedProjects.delete(workspace)) saveCollapsedProjects();
    choose(id);
    if (Number.isInteger(messageId)) requestAnimationFrame(() => {
      if (current()?.id !== id) return;
      const item = $('messages').querySelector('[data-message-index="' + messageId + '"]');
      if (!item) return;
      item.scrollIntoView({block:'center'});
      item.tabIndex = -1;
      item.focus({preventScroll:true});
      item.classList.add('native-jump');
      setTimeout(() => item.classList.remove('native-jump'), 2000);
    });
    return true;
  }
  function openCreate() {
    panel(false);
    if (collapsedProjects.delete(workspace)) saveCollapsedProjects();
    create();
  }
  const sidebar = createSidebarController({
    $, node:element, button, renderOtherProjects, pathBase, relativeAge, collapsedProjects,
    projectKeyForRoom:r => r.workspace, saveCollapsedProjects,
    getRooms:() => rooms, getRoom:current, selectRoom,
    agentIds:['codex','claude','anti'], t:() => '일반',
    openModal(dialog) {
      if (dialog === $('create-dialog')) return openCreate();
      dialog.showModal();
    },
  });
  $('open-create').onclick = openCreate;
  $('sidebar-engines').onclick = connect;
  $('sidebar-engines').title = '에이전트 계정 연결';
  $('sidebar-engines').setAttribute('aria-label', '에이전트 계정 연결');
  // Accounts, tools, sharing and backups have their own dialogs in this client,
  // so those entries of the settings list hand over instead of changing the pane.
  const settings = $('app-settings');
  for (const [id, open] of [['settings-tab-connections', connect], ['open-mcp', inspect], ['open-remote', sharing], ['open-storage', backup]]) {
    $(id).addEventListener('click', event => {
      event.stopImmediatePropagation();
      settings.close();
      open();
    });
  }
  $('settings-tab-notify').hidden = $('open-run-metrics').hidden = true;
  $('locale-switcher').parentElement.hidden = true;
  const hub = createSettingsHub(settings, dialog => dialog.showModal());
  $('open-app-settings').onclick = () => hub.show($('display-settings'));

  function save(change) {
    savePreferences(change).catch(error => {
      applyPreferences(getState().preferences);
      signature = null;
      render();
      $('compose-status').textContent = error.message || '탐색 설정을 저장하지 못했습니다.';
    });
  }
  function applyPreferences(prefs = {}) {
    alias = prefs.projectName || '';
    classes.toggle('sidebar-collapsed', !!prefs.sidebarCollapsed);
    if (!!prefs.projectCollapsed !== collapsedProjects.has(workspace)) {
      if (prefs.projectCollapsed) collapsedProjects.add(workspace);
      else collapsedProjects.delete(workspace);
      signature = null;
    }
    panel(classes.contains('show-rooms'));
    applyTheme(prefs.theme);
  }
  function applyTheme(theme) {
    const choice = themes.includes(theme) ? theme : 'system';
    document.documentElement.dataset.theme = choice;
    for (const el of $('theme-switcher').children) {
      const active = el.dataset.themeChoice === choice;
      el.classList.toggle('is-active', active);
      el.setAttribute('aria-pressed', String(active));
    }
  }
  for (const el of $('theme-switcher').children) el.onclick = () => {
    applyTheme(el.dataset.themeChoice);
    save({theme:el.dataset.themeChoice});
  };
  function saveCollapsedProjects() {
    save({projectCollapsed:collapsedProjects.has(workspace)});
  }
  $('project-rename-form').onsubmit = event => {
    event.preventDefault();
    save({projectName:event.currentTarget.elements.name.value.trim()});
    $('project-rename-dialog').close();
  };
  $('collapse-sidebar').onclick = () => {
    if (!narrow.matches) {
      classes.add('sidebar-collapsed');
      save({sidebarCollapsed:true});
    }
    panel(false);
    $('toggle-rooms').focus();
  };
  $('skip-to-draft').onclick = () => { panel(false); $('draft').focus(); };
  $('toggle-rooms').onclick = () => {
    if (narrow.matches) {
      panel(!classes.contains('show-rooms'));
      if (classes.contains('show-rooms')) $('open-create').focus();
    } else {
      classes.remove('sidebar-collapsed');
      save({sidebarCollapsed:false});
      panel(false);
      $('collapse-sidebar').focus();
    }
  };
  $('close-panels').addEventListener('click', () => panel(false));
  narrow.addEventListener('change', () => panel(false));
  panel(false);

  // The command palette shares its keyboard, IME and focus logic with the regular app.
  const palette = createSearchController({
    $, node:element, button, selectRoom, runDate, highlightParts,
    statusText:(el, text) => { el.textContent = text; },
    getRooms:() => rooms, getRoom:current, api:path => searchVisible(getState(), rooms, path),
    people:{user:{name:'나'}, mail:{name:'세션 메시지'}, codex:{name:'Codex'}, claude:{name:'Claude'}, anti:{name:'Antigravity'}},
    getQuickActions:() => [
      {label:'새 세션', run:openCreate},
      ...(current() && current().run?.status !== 'running' ? [{label:'세션 이름 변경', run:rename}] : []),
      {label:'프로젝트 현황', run:openBoard},
      ...(rooms.length > 1 ? [{label:'세션 메시지', run:openMail}] : []),
      {label:'계정 연결', keywords:'Codex Claude Antigravity', run:connect},
      {label:'도구 · Git', keywords:'MCP Blender Unity', run:inspect},
      {label:'원격 접속', run:sharing},
      {label:'데이터 백업', run:backup},
    ],
  });
  $('run-search-query').placeholder = '세션, 프로젝트, 대화, 첨부 파일 이름 검색…';
  document.addEventListener('keydown', e => {
    if (e.defaultPrevented || e.isComposing || document.querySelector('dialog[open]')) return;
    if ((e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      palette.showRunSearch();
    } else if (e.key === 'Escape' && classes.contains('show-rooms')) {
      panel(false);
      $('toggle-rooms').focus();
    }
  });

  // Reuse the project overview without exposing unavailable evidence or goal APIs.
  const board = $('project-board');
  $('pb-body').replaceChildren($('pb-totals'), $('pb-rooms'));
  $('pb-body').hidden = false;
  $('pb-select').parentElement.replaceChildren(node('strong', '', 'native-project-name'),
    button('secondary','새 세션', () => { board.close(); openCreate(); }));
  function openBoard() {
    renderBoard();
    board.showModal();
  }
  function renderBoard() {
    const ordered = sidebar.collectProjects()[0]?.sessions || [];
    board.querySelector('.native-project-name').textContent = alias || pathBase(workspace);
    $('pb-path').textContent = workspace;
    const totals = [
      ['전체 세션', rooms.length], ['진행 중', rooms.filter(r => r.status === 'running').length],
      ['확인 필요', collectNeedsYouItems(rooms).length], ['읽지 않은 메시지', unread()],
    ];
    $('pb-totals').replaceChildren(...totals.map(([title, n]) => {
      const item = node('div', title);
      item.append(node('strong', String(n)));
      return item;
    }));
    const byId = new Map(getState().rooms.map(r => [r.id, r]));
    const expanded = new Set(Array.from($('pb-rooms').querySelectorAll('details[open]'), el => el.dataset.roomId));
    const cards = ordered.map(room => {
      const {run, tasks} = byId.get(room.id);
      const card = node('article', '', 'pb-card');
      const head = node('div', '', 'pb-tools');
      const badge = node('span', label(run?.status) || '대기', 'pb-badge');
      badge.dataset.tone = room.attention ? 'review' : room.status === 'running' ? 'live' : '';
      head.append(node('strong', room.name), badge,
        button('secondary', '열기', () => { board.close(); selectRoom(room.id); }));
      card.append(head);
      const steps = run?.steps || tasks || [];
      if (steps.length) {
        const done = steps.filter(s => s.status === 'done').length;
        const bar = node('progress', '', 'pb-progress');
        bar.max = steps.length;
        bar.value = done;
        bar.setAttribute('aria-label', room.name + ' 진행률');
        const summary = node('details', '', 'pb-steps');
        summary.dataset.roomId = room.id;
        summary.open = expanded.has(room.id);
        const list = node('ol');
        for (const step of steps) list.append(node('li', [step.title || label(step.role),
          label(step.agent), label(step.status)].filter(Boolean).join(' · ')));
        summary.append(node('summary', '작업 ' + done + '/' + steps.length), list);
        card.append(bar, summary);
      }
      if (run?.error) card.append(node('p', label(run.error), 'pb-alert'));
      return card;
    });
    $('pb-rooms').replaceChildren(...cards);
  }
  $('open-project-board').onclick = openBoard;

  // Message drafts, attachments and permission checks stay in the existing
  // composer. The inbox only switches context or prepares the destination.
  const mail = $('session-mail');
  const source = $('mail-room');
  const target = $('mail-to');
  const kind = $('mail-kind');
  const row = target.parentElement;
  $('mail-auto').remove();
  $('mail-compose').replaceChildren(row);
  $('mail-compose').onsubmit = event => {
    event.preventDefault();
    const to = target.value;
    if (to === source.value || !rooms.some(r => r.id === to)) return;
    mail.close();
    selectRoom(source.value);
    composeMail(to, kind.value);
  };
  for (const [id, name] of Object.entries(mailKinds)) kind.add(new Option(name, id));
  const start = node('button','입력창에서 작성','primary');
  start.type = 'submit';
  row.append(start);
  const unread = () => rooms.reduce((n, r) => n + r.mail.unread, 0);
  function updateMailRooms(id) {
    source.replaceChildren(...rooms.map(r => new Option(r.name + (r.mail.unread ? ' · 새 글 ' + r.mail.unread : ''), r.id)));
    source.value = id;
  }
  function openMail() {
    updateMailRooms(current()?.id || rooms[0].id);
    kind.value = 'message';
    renderMail();
    mail.showModal();
  }
  function renderMail(peer) {
    const room = getState().rooms.find(r => r.id === source.value);
    const sourceName = rooms.find(r => r.id === source.value)?.name;
    if (!room) return mail.close();
    const peers = new Map(rooms.filter(r => r.id !== room.id).map(r => [r.id, {room:r, posts:[], unread:0}]));
    room.messages.forEach((m, i) => {
      if (!m.mail) return;
      const incoming = m.mail.to === room.id;
      const thread = peers.get(incoming ? m.mail.from : m.mail.to);
      if (!thread) return;
      thread.posts.push({m, i, incoming});
      if (incoming && m.mail.unread) thread.unread++;
    });
    const threads = [...peers.values()].sort((a, b) =>
      Number(!!b.unread) - Number(!!a.unread) || (b.posts.at(-1)?.i ?? -1) - (a.posts.at(-1)?.i ?? -1));
    target.replaceChildren(...threads.map(t => new Option(t.room.name, t.room.id)));
    if (peers.has(peer)) target.value = peer;
    const selected = peers.get(target.value);
    start.disabled = !selected;
    $('mail-list').replaceChildren(...threads.map(t => {
      const btn = button('mail-thread', '', () => renderMail(t.room.id));
      btn.setAttribute('aria-pressed', String(t === selected));
      btn.append(node('strong', t.room.name),
        node('small', t.unread ? '새 글 ' + t.unread : t.posts.length + '건'),
        node('span', t.posts.at(-1)?.m.text?.slice(0, 90)));
      return btn;
    }));
    $('mail-head').replaceChildren(node('strong', sourceName + ' ↔ ' + (selected?.room.name || '')));
    const log = $('mail-log');
    const posts = selected?.posts || [];
    log.replaceChildren(...posts.map(({m, i, incoming}) => {
      const entry = node('article', '', incoming ? 'mail-post' : 'mail-post mine');
      const who = incoming ? selected.room.name : sourceName;
      const title = [who, mailKinds[m.mail.kind], runDate(m.at), incoming && m.mail.unread && '새 글'].filter(Boolean);
      entry.append(node('small', title.join(' · ')), node('p', m.text));
      if (m.attachments?.length) entry.append(node('small', '첨부 ' + m.attachments.length + '개'));
      entry.append(button('mail-file', '대화에서 열기', () => {
        mail.close();
        selectRoom(room.id, {messageId:i});
      }));
      return entry;
    }));
    if (!posts.length) log.append(node('p','이 세션과 주고받은 메시지가 없습니다.','mail-empty'));
    requestAnimationFrame(() => { log.scrollTop = log.scrollHeight; });
  }
  source.onchange = () => renderMail();
  target.onchange = () => renderMail(target.value);
  $('mail-new').onclick = () => {
    kind.value = 'message';
    target.focus();
    target.showPicker?.();
  };
  $('open-session-mail').onclick = openMail;

  function render() {
    const state = getState();
    if (!state.project) return;
    workspace = state.project;
    applyPreferences(state.preferences);
    // Names are editable and need not be unique. Keep identical titles
    // distinguishable in the inbox and destination menus.
    const counts = new Map();
    for (const room of state.rooms) counts.set(room.name, (counts.get(room.name) || 0) + 1);
    rooms = state.rooms.map(room => summary(room, workspace, alias,
      counts.get(room.name) > 1 ? room.name + ' · ' + room.id.slice(0, 6) : room.name));
    const next = JSON.stringify([workspace, alias, current()?.id, rooms, state.rooms.map(r => [
      r.messages.length, r.run?.stage, r.run?.error, r.run?.steps?.map(s => s.status),
    ])]);
    if (next === signature) return;
    signature = next;
    sidebar.renderRooms();
    if (!rooms.length) {
      const first = button('project-toggle', '', openCreate);
      first.append(projectIcons(true)[1], node('span', alias || pathBase(workspace), 'project-name'));
      first.title = workspace;
      first.append(node('span', '＋ 새 세션', 'session-time'));
      $('rooms').prepend(first);
    }
    $('open-session-mail').hidden = rooms.length < 2;
    $('mail-count').hidden = !unread();
    $('mail-count').textContent = String(unread());
    if (board.open) renderBoard();
    if (mail.open) {
      updateMailRooms(source.value);
      renderMail(target.value);
    }
  }
  return {render, search:palette.showRunSearch};
}
