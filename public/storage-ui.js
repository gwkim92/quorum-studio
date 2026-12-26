// 저장 상태 배너와 설정 창의 프로젝트·백업·실행 통계 묶음을 맡습니다.
import { authUrl } from './api-client.js';
import { renderDiagnosticsSummary } from './diagnostics-ui.js';
import { createRunMetricsController } from './metrics-ui.js';
import { placeChildren } from './sidebar-ui.js';

export function storageWarnings(state) {
  const warnings = [];
  if (state.saveError) warnings.push({ title: '저장 실패', detail: state.saveError, error: true });
  else if (state.health === 'error') warnings.push({ title: '저장 실패', detail: '현재 저장 상태를 확인하세요.', error: true });
  if (state.recoveredAt) warnings.push({
    title: '백업에서 복구됨',
    detail: state.recoveredBackupAt ? state.runDate(state.recoveredBackupAt) + '에 만든 백업을 복구했습니다.' : '정상 백업을 열었습니다.',
  });
  if (state.backupError) warnings.push({ title: '백업 생성 실패', detail: state.backupError, error: true });
  return warnings;
}

const joined = (...parts) => parts.filter(Boolean).join(' · ');
// 폴더 없이 만든 세션은 앱이 만든 general 폴더에 있습니다. 사용자가 고른 폴더가 아니므로 이름을 보이지 않습니다.
// 프로젝트 목록에 있는 폴더는 호스트가 알려 줍니다(general). 목록에 없는 폴더(뺀 프로젝트의 백업 등)만 경로로 짐작합니다.
const looksOwn = (path, rooms) => path.endsWith('/general') && !rooms.some(room => room.workspace === path);

export function createStorageController({
  $, node, button, openModal, togglePanel, statusText, api, runDate, quantity, pathBase, getRooms, openSession, onSessions,
  isOwn = path => looksOwn(path, getRooms()),
}) {
  let storageState;
  let storageBusy = false;
  // 작업 사본 목록을 함께 주는 호스트만 사본을 지우고 백업에서 세션 하나를 복원할 수 있습니다.
  let copies;
  const backupRows = new Map();
  const projectName = path => (isOwn(path) ? '' : pathBase(path));
  const runMetrics = createRunMetricsController({ container: $('run-metrics'), api, node });

  function storageSize(bytes) {
    if (bytes >= 1024 ** 3) return quantity.format(bytes / 1024 ** 3) + ' GiB';
    if (bytes >= 1024 * 1024) return quantity.format(bytes / (1024 * 1024)) + ' MiB';
    return quantity.format(bytes / 1024) + ' KiB';
  }

  function setStorageState(state) {
    storageState = state;
    const warnings = storageWarnings({ ...state, runDate });
    const warning = warnings[0];
    const banner = $('storage-banner');
    banner.hidden = !warning;
    banner.classList.toggle('is-error', Boolean(warning?.error));
    const badge = $('storage-sidebar-badge');
    badge.hidden = !warning;
    badge.classList.toggle('is-error', Boolean(warning?.error));
    badge.classList.toggle('is-recovered', Boolean(warning && !warning.error));
    statusText(badge, warning ? '확인 필요' : '');
    statusText($('storage-banner-title'), warning?.title || '');
    statusText($('storage-banner-detail'), warning?.detail || '');

    const alerts = $('storage-alerts');
    alerts.hidden = !warnings.length;
    alerts.replaceChildren(...warnings.map(item => {
      const alert = node('div', 'storage-alert' + (item.error ? ' is-error' : ''));
      alert.append(node('strong', '', item.title), node('p', '', item.detail));
      return alert;
    }));
    const health = $('storage-health');
    const labels = { ok: '정상', recovered: '복구됨', error: '저장 실패' };
    statusText(health, labels[state.health] || '확인 필요');
    health.className = 'tag storage-health is-' + (Object.hasOwn(labels, state.health) ? state.health : 'unknown');
    const backups = state.backups || [];
    $('storage-meta').replaceChildren(...[
      ['마지막 저장', runDate(state.lastSavedAt) || '기록 없음'],
      ['마지막 백업', runDate(backups[0]?.createdAt) || '기록 없음'],
    ].map(([label, value]) => {
      const field = node('div');
      field.append(node('dt', '', label), node('dd', '', value));
      return field;
    }));
    statusText($('storage-backup-count'), String(backups.length));
    $('storage-backups-empty').hidden = backups.length > 0;
    if (state.copies) {
      if (!copies) backupRows.clear();
      copies = state.copies;
      renderCopies();
    }
    placeChildren($('storage-backups'), backups.map(backup => {
      const row = backupRow(backup);
      row.link.href = authUrl('/api/storage/backups/' + encodeURIComponent(backup.name));
      return row.item;
    }));
    for (const [name, row] of backupRows) if (!row.item.isConnected) backupRows.delete(name);
  }

  // 저장 소식이 올 때마다 같은 줄을 다시 써서, 펼쳐 둔 세션 목록과 초점이 그대로 남습니다.
  function backupRow(backup) {
    if (backupRows.has(backup.name)) return backupRows.get(backup.name);
    const when = runDate(backup.createdAt);
    const item = node('li', 'storage-backup-item');
    const link = node('a', '', '내려받기');
    link.download = backup.name;
    link.setAttribute('aria-label', when + ' 백업 내려받기');
    item.append(node('strong', '', when), node('span', 'storage-backup-meta', storageSize(backup.bytes)));
    if (copies) {
      const { toggle, panel } = sessionPicker(backup, when);
      item.append(toggle, link, panel);
    } else item.append(link);
    backupRows.set(backup.name, { item, link });
    return backupRows.get(backup.name);
  }

  // 백업에 든 세션 중 지금과 다른 것만 보입니다. 호스트는 지금 세션을 덮어쓰지 않고, 권한과 예약을 끈 세션을 따로 추가합니다.
  function sessionPicker(backup, when) {
    const panel = node('div', 'storage-sessions'), list = node('ul', 'storage-backups');
    const note = node('p', 'field-hint'), problem = node('p', 'form-error');
    note.setAttribute('role', 'status');
    problem.setAttribute('role', 'alert');
    panel.append(note, problem, list);
    panel.hidden = true;
    const toggle = button('quiet-button', '세션 복원', () => {
      panel.hidden = !panel.hidden;
      toggle.setAttribute('aria-expanded', String(!panel.hidden));
      if (!panel.hidden) load();
    });
    toggle.setAttribute('aria-expanded', 'false');
    toggle.setAttribute('aria-label', when + ' 백업에서 세션 복원');

    async function load() {
      list.replaceChildren();
      statusText(problem, '');
      statusText(note, '세션을 불러오는 중입니다…');
      try {
        const { sessions } = await api('/api/storage/sessions?backup=' + encodeURIComponent(backup.name));
        const changed = sessions.filter(row => row.state !== 'same');
        const same = sessions.length - changed.length;
        list.replaceChildren(...changed.map(sessionRow));
        statusText(note, changed.length
          ? '지금 있는 세션은 바꾸지 않고 따로 추가합니다. 복원한 세션의 권한과 예약은 꺼져 있습니다.' + (same ? ` 지금과 같은 세션 ${same}개는 뺐습니다.` : '')
          : same ? '이 백업의 세션은 모두 지금과 같습니다.' : '이 백업에는 세션이 없습니다.');
      } catch (error) {
        statusText(note, '');
        statusText(problem, error.message || '백업을 읽지 못했습니다. 다른 백업을 골라 보세요.');
      }
    }

    function sessionRow(row) {
      const item = node('li', 'storage-backup-item');
      const state = node('p', 'field-hint storage-item-note', row.text);
      item.append(node('strong', '', row.name), node('span', 'storage-backup-meta', joined(projectName(row.project), `메시지 ${row.messages}개`, runDate(row.at))));
      if (row.actions.includes('restore')) {
        let restored = '';
        const action = button('quiet-button', '복원', async () => {
          if (restored) return openSession(restored);
          action.disabled = true;
          statusText(problem, '');
          try {
            const { room } = await api('/api/storage/sessions/restore', { backup: backup.name, id: row.id, confirmed: true });
            await onSessions();
            restored = room.id;
            action.textContent = '세션 열기';
            action.setAttribute('aria-label', room.name + ' 세션 열기');
            state.textContent = '복원했습니다.';
            statusText(note, `‘${room.name}’ 세션을 복원했습니다.`);
          } catch (error) {
            statusText(problem, error.message || '세션을 복원하지 못했습니다. 잠시 후 다시 시도하세요.');
          } finally {
            action.disabled = false;
          }
        });
        action.setAttribute('aria-label', row.name + ' 세션 복원');
        const actions = node('div', 'storage-item-actions');
        actions.append(action);
        item.append(actions);
      }
      item.append(state);
      return item;
    }
    return { toggle, panel };
  }

  function renderCopies() {
    const bytes = copies.reduce((sum, row) => sum + row.bytes, 0);
    // 마지막 사본을 지운 뒤에는 무엇을 어디에 보관했는지 읽을 때까지 자리를 남깁니다.
    $('storage-copies-section').hidden = !copies.length && !$('storage-copies-status').textContent;
    statusText($('storage-copies-size'), copies.length ? copies.length + '개 · ' + copySize(bytes, copies.some(row => row.partial)) : '');
    $('storage-copies').replaceChildren(...copies.map(copyRow));
  }

  // 큰 폴더는 다 재기 전에 답이 옵니다.
  const copySize = (bytes, partial) => storageSize(bytes) + (partial ? ' 이상' : '');

  function copyRow(row) {
    const item = node('li', 'storage-backup-item');
    const name = row.room || '세션 없음';
    item.append(node('strong', '', name), node('span', 'storage-backup-meta', joined(projectName(row.project), runDate(row.at), copySize(row.bytes, row.partial))));
    const actions = node('div', 'storage-item-actions');
    if (row.state === 'waiting' && getRooms().some(room => room.id === row.roomId)) {
      const open = button('quiet-button', '세션 열기', () => openSession(row.roomId));
      open.setAttribute('aria-label', name + ' 세션 열기');
      actions.append(open);
    }
    if (row.actions.includes('remove')) {
      const remove = button('quiet-button', '지우기', () => removeCopy(row, name, remove));
      remove.setAttribute('aria-label', name + ' 작업 사본 지우기');
      actions.append(remove);
    }
    if (actions.childNodes.length) item.append(actions);
    if (row.request) item.append(node('p', 'storage-item-request', row.request));
    item.append(node('p', 'field-hint storage-item-note', row.text));
    return item;
  }

  async function removeCopy(row, name, trigger) {
    const waiting = row.state === 'waiting' ? '아직 프로젝트에 반영하지 않은 결과입니다. ' : '';
    if (!window.confirm(`${waiting}‘${name}’의 작업 사본을 지울까요? 프로젝트에 없는 변경 내용은 복구용 파일로 보관합니다.`)) return;
    trigger.disabled = true;
    statusText($('storage-copies-error'), '');
    statusText($('storage-copies-status'), '작업 사본을 지우는 중입니다…');
    try {
      const state = await api('/api/storage/copies/remove', { id: row.id, confirmed: true });
      statusText($('storage-copies-status'), state.recoveryCopy
        ? `작업 사본을 지웠습니다. 변경 내용은 앱 데이터 폴더의 ${state.recoveryCopy}에 보관했습니다.`
        : '작업 사본을 지웠습니다. 프로젝트에 없는 변경 내용은 없었습니다.');
      setStorageState(state);
    } catch (error) {
      trigger.disabled = false;
      statusText($('storage-copies-status'), '');
      statusText($('storage-copies-error'), error.message || '작업 사본을 지우지 못했습니다. 잠시 후 다시 시도하세요.');
    }
  }

  async function refreshStorage(create = false) {
    if (storageBusy) return;
    storageBusy = true;
    $('refresh-storage').disabled = $('create-backup').disabled = true;
    statusText($('storage-status'), create ? '백업을 만드는 중입니다…' : '');
    statusText($('storage-error'), '');
    try {
      const previous = storageState?.backups?.[0]?.name;
      const diagContainer = $('runtime-diagnostics-meta');
      const diagBadge = $('runtime-diagnostics-status');
      const [state, diag] = await Promise.all([
        create ? api('/api/storage/backup', {}) : api('/api/storage'),
        diagContainer ? api('/api/diagnostics').catch(() => null) : Promise.resolve(null),
      ]);
      setStorageState(state);
      if (diagContainer) {
        renderDiagnosticsSummary({ container: diagContainer, badge: diagBadge, diag, node, statusText });
      }
      statusText($('storage-status'), create
        ? state.backups[0]?.name === previous ? '현재 저장본과 같은 백업이 있습니다.' : '백업을 만들었습니다.'
        : '');
    } catch (error) {
      statusText($('storage-status'), '');
      statusText($('storage-error'), error.message || '백업 상태를 불러오지 못했습니다.');
    } finally {
      storageBusy = false;
      $('refresh-storage').disabled = $('create-backup').disabled = false;
    }
  }

  function showStorage() {
    openModal($('storage-dialog'));
    togglePanel(null);
    for (const id of ['storage-copies-status', 'storage-copies-error']) statusText($(id), '');
    refreshStorage();
  }

  $('open-storage').onclick = showStorage;
  $('open-storage-banner').onclick = showStorage;
  $('refresh-storage').onclick = () => refreshStorage();
  $('create-backup').onclick = () => refreshStorage(true);
  $('open-run-metrics').onclick = () => {
    openModal($('run-metrics-view'));
    runMetrics.refresh();
  };

  return { setStorageState, refreshStorage, showStorage, canRestore: () => Boolean(copies) };
}

// 설정 창의 프로젝트 묶음입니다. 폴더를 찾지 못한 프로젝트를 다시 잇고, 쓰지 않는 프로젝트를 목록에서 뺍니다.
// onProjects(목록)는 목록을 받을 때마다 부릅니다. 폴더가 없어지거나 돌아온 것을 호스트가 이때 알아냅니다.
export function createProjectListController({ $, node, button, openModal, togglePanel, statusText, api, pathBase, relativeAge, canChoose, getRooms, onProjects }) {
  const pane = $('projects-settings');
  let busy = false;
  // 새 폴더를 찾아 줄 프로젝트입니다. 목록을 다시 그리면 새로 모읍니다.
  let lost = [];
  let search = 0;
  // 목록에 있는 폴더의 경로와, 앱이 만든 폴더인지입니다.
  const known = new Map();
  const isOwn = path => known.get(path) ?? looksOwn(path, getRooms());

  function render(all) {
    known.clear();
    for (const { path, general } of all) known.set(path, general === true);
    const projects = all.filter(project => project.actions.length || !project.general);
    const missing = projects.some(project => project.status === 'missing');
    $('open-projects').hidden = false;
    $('projects-sidebar-badge').hidden = !missing;
    statusText($('projects-sidebar-badge'), missing ? '확인 필요' : '');
    $('projects-empty').hidden = projects.length > 0;
    lost = [];
    $('projects-list').replaceChildren(...projects.map(projectRow));
    return onProjects(all);
  }

  function projectRow(project) {
    const item = node('li', 'storage-backup-item');
    item.dataset.path = project.path;
    const name = project.name || pathBase(project.path);
    const act = (label, spoken, run) => {
      const action = button('quiet-button', label, run);
      action.setAttribute('aria-label', name + ' ' + spoken);
      return action;
    };
    item.append(node('strong', '', name), node('span', 'storage-backup-meta', joined(`세션 ${project.rooms}개`, project.edits ? '편집 허용' : '읽기 전용')));
    if (project.actions.includes('remove')) item.append(act('목록에서 빼기', '프로젝트를 목록에서 빼기', () => remove(project, name)));
    item.append(node('p', 'field-hint storage-item-note', project.path));
    if (project.status !== 'missing') return item;
    item.append(node('p', 'project-problem', project.text));
    const ways = node('div', 'project-ways');
    if (project.actions.includes('relocate')) {
      if (project.movedTo) {
        ways.append(node('p', 'field-hint storage-item-note', '옮긴 폴더를 찾았습니다. ' + project.movedTo),
          act('이 폴더로 연결', '프로젝트를 찾은 폴더로 연결', () => relocate(project, project.movedTo)));
      } else if (project.reason === 'moved') {
        const note = node('p', 'field-hint storage-item-note');
        note.setAttribute('role', 'status');
        ways.append(note);
        lost.push({ project, item, note, act });
      }
      if (canChoose) ways.append(act('다른 폴더 선택…', '프로젝트의 폴더 선택', () => relocate(project)));
    }
    if (project.actions.includes('reopen')) ways.append(act('다시 열기', '프로젝트 다시 열기', () => change(() => api('/api/projects/reopen', { id: project.id }), '프로젝트를 여는 중입니다…', '프로젝트를 다시 확인했습니다.')));
    if (ways.childNodes.length) item.append(ways);
    return item;
  }

  // 같은 프로젝트의 폴더가 다른 곳에 있으면 고르게 합니다. 폴더를 들여다보면 시스템이 권한을 물을 수 있어, 목록을 열어 둔 동안에만 찾습니다.
  async function findFolders(first) {
    const mine = ++search, going = () => mine === search && !busy && pane.open;
    if (!going()) return;
    for (const { note } of lost) statusText(note, '같은 프로젝트의 폴더를 찾는 중입니다…');
    lost.sort((a, b) => (b.item === first) - (a.item === first));
    while (lost.length && going()) {
      const { project, item, note, act } = lost[0];
      const { folders } = await api('/api/projects/offers', { id: project.id }).catch(() => ({ folders: [] }));
      if (!going()) return;
      lost.shift();
      // 같은 프로젝트인지는 폴더마다 다르므로 그 폴더의 줄에 적습니다.
      statusText(note, folders.length ? `연결할 수 있는 폴더 ${folders.length}개를 찾았습니다.` : '연결할 수 있는 같은 프로젝트의 폴더를 찾지 못했습니다.');
      note.after(...folders.map(folder => {
        const line = node('div', 'project-offer'), text = node('div');
        text.append(node('p', 'project-offer-path', folder.shown), node('p', 'field-hint', joined(
          folder.same ? '같은 프로젝트' : '이름만 같음 · 다른 프로젝트일 수 있음', folder.branch, folder.at && '마지막 커밋 ' + relativeAge(folder.at).replace(/(?:분|시간|일)$/u, '$& 전'))));
        line.append(text, act('이 폴더로 연결', `프로젝트를 ${folder.shown} 폴더로 연결`, () => relocate(project, folder.path)));
        return line;
      }));
      if (item === first && document.activeElement === item) enter(item);
    }
  }

  // 찾는 동안에는 줄에, 다 찾으면 첫 번째 방법에 초점을 둡니다. 누르려던 단추가 바뀌지 않게 단추끼리는 옮기지 않습니다.
  function enter(item) {
    const way = lost.some(one => one.item === item) ? null : item.querySelector('.project-ways button');
    if (!way) item.tabIndex = -1;
    (way || item).focus({ preventScroll: true });
    item.scrollIntoView({ block: 'nearest' });
  }

  // 폴더가 바뀌면 이름도 바뀔 수 있어 문장에는 이름을 적지 않습니다.
  function relocate(project, workspace) {
    return change(() => api('/api/projects/relocate', { id: project.id, ...(workspace ? { workspace } : {}) }),
      workspace ? '폴더를 연결하는 중입니다…' : 'Mac의 폴더 선택 창에서 폴더를 고르세요.', '프로젝트를 다시 연결했습니다.');
  }

  function remove(project, name) {
    const sessions = project.rooms ? ` 세션 ${project.rooms}개도 목록에서 사라집니다.` : '';
    if (!window.confirm(`‘${name}’ 프로젝트를 목록에서 뺄까요?${sessions} 폴더와 대화 기록은 지우지 않으며, 같은 폴더를 다시 추가하면 세션도 돌아옵니다.`)) return;
    return change(() => api('/api/projects/remove', { id: project.id, confirmed: true }), '목록에서 빼는 중입니다…', `‘${name}’ 프로젝트를 목록에서 뺐습니다.`);
  }

  // path를 대면 그 프로젝트의 줄로 갑니다. 그사이 사용자가 초점을 옮겼으면 그대로 둡니다.
  async function change(work, waiting, done, path) {
    if (busy) return;
    busy = true;
    const held = document.activeElement;
    const controls = [$('refresh-projects'), ...$('projects-list').querySelectorAll('button')];
    for (const control of controls) control.disabled = true;
    statusText($('projects-error'), '');
    statusText($('projects-status'), waiting);
    try {
      const answer = await work();
      // 폴더 선택 창을 닫으면 바뀐 것이 없습니다.
      if (answer.projects) await render(answer.projects);
      statusText($('projects-status'), answer.projects ? done : '');
    } catch (error) {
      statusText($('projects-status'), '');
      statusText($('projects-error'), error.message || '프로젝트 목록을 바꾸지 못했습니다. 잠시 후 다시 시도하세요.');
    } finally {
      busy = false;
      for (const control of controls) control.disabled = false;
      const item = path && [...$('projects-list').children].find(row => row.dataset.path === path);
      if (item && document.activeElement === held) enter(item);
      findFolders(item);
    }
  }

  const refresh = path => change(() => api('/api/projects/list'), '', '', path);

  // 폴더를 찾지 못한 프로젝트에서 열면 그 프로젝트로 바로 갑니다.
  function show(path) {
    openModal(pane);
    togglePanel(null);
    return refresh(path);
  }

  $('open-projects').onclick = () => show();
  $('refresh-projects').onclick = () => refresh();

  return {
    show, isOwn,
    // 이 목록을 주지 않는 호스트에서는 묶음을 숨긴 채로 둡니다.
    start: () => api('/api/projects/list').then(({ projects }) => render(projects)).catch(() => {}),
  };
}
