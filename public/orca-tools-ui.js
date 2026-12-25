// 연결 점검(#connection-dialog), 외부 CLI 세션 가져오기(#adopt-session-dialog), 지침 · 기억 파일과 예약 실행(#workspace-hub-dialog)입니다.
import { startButtons } from './press-guard.js';
import { moveFocus } from './sidebar-ui.js';

const periods = { weekdays: '평일', daily: '매일', hourly: '매시간 정각', manual: '직접 실행할 때만' };

function clockText(clock) {
  const [hour, minute] = clock.split(':').map(Number);
  return (hour < 12 ? '오전 ' : '오후 ') + (hour % 12 || 12) + '시' + (minute ? ` ${minute}분` : '');
}
// 서버는 주기를 'weekdays:09:00', 'interval:30m'처럼 적습니다.
export function scheduleText(schedule) {
  const [, period, value] = /^([a-z]+)(?::(.+))?$/u.exec(schedule) || [];
  const minutes = period === 'interval' && Number.parseInt(value, 10);
  if (minutes) return minutes % 60 ? minutes + '분마다' : minutes / 60 + '시간마다';
  return periods[period] ? [periods[period], value && clockText(value)].filter(Boolean).join(' ') : schedule;
}

export function createOrcaToolsController({
  $,
  node,
  button,
  api,
  route,
  openModal,
  getRoom,
  onReloadRoom,
  showAppToast,
}) {
  const startButton = startButtons(button);
  const hubTabs = [...document.querySelectorAll('#workspace-hub-tabs .workspace-hub-tab')];
  let activeHubTab = 'memory';
  let activeDocKind = 'soul';
  let docsCache = { soul: { path: '.quorum/soul.md', content: '' }, memory: { path: '.quorum/memory.md', content: '' } };

  async function runDoctor() {
    const box = $('env-doctor-box');
    const btn = $('run-env-doctor');
    if (!box) return;
    if (btn) btn.disabled = true;
    box.replaceChildren(node('p', 'field-hint', 'Node, Git, gh와 에이전트 로그인을 점검하는 중입니다…'));
    try {
      const current = getRoom?.();
      const qs = current && !current.demo ? `?roomId=${encodeURIComponent(current.id)}` : '';
      const report = await api('/api/doctor' + qs);
      const summary = node(
        'p',
        'doctor-summary field-hint',
        `점검 완료: 통과 ${report.summary?.pass ?? 0} · 주의 ${report.summary?.warn ?? 0} · 실패 ${report.summary?.fail ?? 0}`,
      );
      const list = node('ul', 'doctor-list');
      for (const item of report.checks || []) {
        const li = node('li', 'doctor-row');
        const badgeText = item.status === 'pass' ? '정상' : item.status === 'warn' ? '주의' : '오류';
        const main = node('div', 'doctor-row-main');
        main.append(
          node('span', `doctor-badge is-${item.status}`, badgeText),
          node('strong', 'doctor-label', item.label),
          node('span', 'doctor-detail', item.detail || ''),
        );
        li.append(main);
        if (item.fixHint) {
          li.append(node('p', 'doctor-hint field-hint', item.fixHint));
        }
        list.append(li);
      }
      box.replaceChildren(summary, list);
    } catch (error) {
      box.replaceChildren(node('p', 'form-error', error.message || '점검하지 못했습니다. 다시 시도하세요.'));
    } finally {
      if (btn) btn.disabled = false;
    }
  }

  async function openAdoptSessionDialog() {
    const current = getRoom?.();
    const dlg = $('adopt-session-dialog');
    const list = $('adopt-session-list');
    const statusEl = $('adopt-session-status');
    if (!dlg || !list || !current || current.demo) return;
    list.replaceChildren();
    if (statusEl) statusEl.textContent = '이 Mac에서 Claude Code와 Codex 세션을 찾는 중입니다…';
    openModal(dlg);
    try {
      const data = await api(route(current.id) + '/external-sessions');
      const items = data.sessions || [];
      if (!items.length) {
        if (statusEl) statusEl.textContent = '가져올 CLI 세션을 찾지 못했습니다.';
        return;
      }
      if (statusEl) statusEl.textContent = `CLI 세션 ${items.length}개 · 이 프로젝트의 세션을 먼저 보여 줍니다.`;
      list.replaceChildren(...items.map(item => {
        const li = node('li', 'adopt-session-row');
        const info = node('div', 'adopt-session-info');
        const head = node('div', 'adopt-session-head');
        head.append(
          node('span', 'adopt-provider-tag', item.provider === 'claude' ? 'Claude' : 'Codex'),
          node('strong', 'adopt-session-title', item.title || item.sessionId),
        );
        if (item.matchesWorkspace) {
          head.append(node('span', 'adopt-match-badge', '이 프로젝트'));
        }
        const target = item.reconnect?.taskId ? current.tasks?.find(t => t.id === item.reconnect.taskId) : null;
        const destination = target?.title || (item.reconnect?.taskId ? '작업' : '이 세션');
        if (item.reconnect) head.append(node('span', 'adopt-match-badge', destination + ' · 읽기 전용'));
        const metaText = [item.cwd || '폴더 모름', item.sessionId.slice(0, 8), new Date(item.updatedAt).toLocaleString('ko-KR')].join(' · ');
        info.append(head, node('span', 'adopt-session-meta field-hint', metaText));
        const adoptBtn = button('secondary adopt-btn', item.reconnect ? '다시 연결' : '가져오기', async () => {
          adoptBtn.disabled = true;
          try {
            const res = await api(route(current.id) + '/adopt-session', {
              provider: item.provider,
              filePath: item.filePath,
              importMessages: !item.reconnect,
              ...(item.reconnect ? {reconnect: item.reconnect} : {}),
            });
            if (res.room) onReloadRoom?.(res.room);
            dlg.close();
            showAppToast?.({
              kind: 'done',
              title: 'CLI 세션을 연결했습니다',
              body: `${item.provider === 'claude' ? 'Claude Code' : 'Codex'} 세션 → ${destination}`,
            });
          } catch (error) {
            if (statusEl) statusEl.textContent = error.message || '세션을 가져오지 못했습니다.';
            adoptBtn.disabled = false;
          }
        });
        li.append(info, adoptBtn);
        return li;
      }));
    } catch (error) {
      if (statusEl) statusEl.textContent = error.message || '세션 목록을 불러오지 못했습니다.';
    }
  }

  function syncHubTabs() {
    for (const tab of hubTabs) {
      const active = tab.dataset.hubPane === activeHubTab;
      tab.setAttribute('aria-selected', String(active));
      tab.tabIndex = active ? 0 : -1;
      tab.classList.toggle('is-active', active);
      if (active) $('workspace-hub-title').textContent = tab.textContent;
    }
    const memPane = $('hub-pane-memory');
    const autoPane = $('hub-pane-automations');
    if (memPane) memPane.hidden = activeHubTab !== 'memory';
    if (autoPane) autoPane.hidden = activeHubTab !== 'automations';
  }

  function setDocEditorEnabled(enabled) {
    const editor = $('md-doc-editor');
    const saveBtn = $('md-doc-form')?.querySelector('[type="submit"]');
    if (editor) editor.disabled = !enabled;
    if (saveBtn) saveBtn.disabled = !enabled;
  }

  function renderDocEditor() {
    for (const btn of document.querySelectorAll('#md-doc-tabs .md-doc-tab')) {
      const active = btn.dataset.docKind === activeDocKind;
      btn.setAttribute('aria-pressed', String(active));
      btn.classList.toggle('is-active', active);
    }
    const editor = $('md-doc-editor');
    const hint = $('md-doc-path');
    const doc = docsCache[activeDocKind] || { path: `.quorum/${activeDocKind}.md`, content: '' };
    if (hint) hint.textContent = doc.path;
    if (editor) editor.value = doc.content || '';
  }

  async function loadMarkdownDocs() {
    const current = getRoom?.();
    const status = $('md-doc-status');
    if (!current || current.demo) {
      docsCache = { soul: { path: '.quorum/soul.md', content: '' }, memory: { path: '.quorum/memory.md', content: '' } };
      renderDocEditor();
      setDocEditorEnabled(false);
      if (status) status.textContent = '데모 세션에서는 파일을 고칠 수 없습니다.';
      return;
    }
    if (status) status.textContent = '파일을 불러오는 중입니다…';
    try {
      const data = await api(route(current.id) + '/markdown-memory');
      docsCache = {
        soul: data.soul || { path: '.quorum/soul.md', content: '' },
        memory: data.memory || { path: '.quorum/memory.md', content: '' },
      };
      const hasWorkspace = Boolean(current.workspace);
      setDocEditorEnabled(hasWorkspace);
      if (status) {
        status.textContent = hasWorkspace
          ? '저장한 내용은 안티·클로·코덱에게 보내는 모든 요청에 함께 전달합니다.'
          : '프로젝트 폴더가 없는 세션의 기억입니다. 에이전트가 읽고 씁니다. 직접 고치려면 프로젝트 폴더를 지정하세요.';
      }
      renderDocEditor();
    } catch (error) {
      setDocEditorEnabled(false);
      if (status) status.textContent = error.message || '파일을 불러오지 못했습니다.';
    }
  }

  const automationForm = $('automation-form');
  const scheduleError = text => { $('automation-error').textContent = text; };
  // 평일·매일은 시각을 함께 고르고, 나머지 주기는 목록의 값을 그대로 보냅니다.
  function syncClock() {
    const { schedule, time } = automationForm.elements;
    time.disabled = !['weekdays', 'daily'].includes(schedule.value);
    time.closest('label').hidden = time.disabled;
  }
  function chosenSchedule() {
    const { schedule, time } = automationForm.elements;
    return time.disabled ? schedule.value : schedule.value + ':' + time.value;
  }
  function chooseSchedule(value) {
    const { schedule, time } = automationForm.elements;
    const [, period, clock] = /^(weekdays|daily):(\d{2}:\d{2})$/u.exec(value) || [value, value];
    let added = null;
    if (![...schedule.options].some(option => option.value === period)) {
      added = node('option', '', scheduleText(value));
      added.value = period;
      schedule.append(added);
    }
    schedule.value = period;
    if (clock) time.value = clock;
    syncClock();
    return added;
  }
  // 목록의 버튼 하나(control)를 처리합니다. 실패하면 왜 바뀌지 않았는지 창 안에 남깁니다.
  async function changeSchedules(control, request, failed) {
    if (control) control.disabled = true;
    scheduleError('');
    try {
      const res = await request();
      if (res?.room) onReloadRoom?.(res.room);
      await loadAutomations();
    } catch (error) {
      scheduleError(error.message || failed);
    } finally {
      if (control) control.disabled = false;
    }
  }
  let review = null;
  let localScheduleRoom = '';
  // 읽기만 한다고 아는 방식을 적습니다. 모르는 방식은 파일을 고치는 것으로 보고 묻습니다.
  const editsFiles = mode => !['auto', 'discuss', 'consensus'].includes(mode);
  const modeNames = { auto: '자동', 'auto-edit': '자동 (파일 수정 허용)', discuss: '논의', consensus: '합의', work: '작업', team: '협업' };
  const skipped = {
    busy: '다른 작업 진행 중', held: '이전 작업 확인 필요', missed: '예약 시간 경과',
    remote: '공유 중', scope: '프로젝트 변경', invalid: '계정 또는 실행 설정 확인 필요',
  };
  function configureModes(data, id) {
    if (!automationForm || (!data.readOnly && !data.canReactivate)) return;
    localScheduleRoom = id;
    const { mode } = automationForm.elements;
    for (const option of [...mode.options]) {
      if ((data.readOnly && editsFiles(option.value)) || (!data.canAutoEdit && option.value === 'auto-edit')) option.remove();
      if (option.value === 'auto') option.textContent = '자동 (읽기 전용)';
    }
    const modes = data.readOnly ? ['consensus'] : ['work', 'team', 'consensus'];
    if (data.canAutoEdit && !data.readOnly) modes.push('auto-edit');
    for (const key of modes) {
      if ([...mode.options].some(o => o.value === key)) continue;
      const option = node('option', '', key === 'consensus' ? '합의 (코덱·클로)' : modeNames[key]);
      option.value = key;
      mode.append(option);
    }
  }
  function batchReview(current, items, data) {
    const prior = items.filter(item => item.imported && item.wasEnabled && !(data.readOnly && editsFiles(item.mode)));
    if (!data.canReactivate || !prior.length) return null;
    const row = node('li', 'automation-row');
    const label = node('label', 'checkbox-field');
    const checked = node('input');
    checked.type = 'checkbox';
    const write = prior.some(item => editsFiles(item.mode));
    label.append(checked, '이전에 켜 둔 예약의 내용과 주기, 실행 방식을 확인했습니다.' +
      (write ? ' 작업·협업 예약의 프로젝트 파일 수정을 허용합니다.' : ''));
    const activate = button('quiet-button', `이전 예약 ${prior.length}개 켜기`, async () => {
      if (!checked.checked || getRoom?.()?.id !== current.id) return;
      activate.disabled = true;
      try {
        const res = await api(route(current.id) + '/automations/reactivate', {
          ids: prior.map(item => item.id), confirmed: true, ...(write ? { writeConfirmed: true } : {}),
        });
        if (getRoom?.()?.id !== current.id) return;
        clearReview();
        if (res.room) onReloadRoom?.(res.room);
        await loadAutomations();
      } catch (error) {
        scheduleError(error.message || '이전 예약을 켜지 못했습니다. 목록을 다시 확인하세요.');
        checked.checked = false;
      }
    });
    activate.disabled = true;
    checked.addEventListener('change', () => { activate.disabled = !checked.checked; });
    row.append(label, activate);
    return row;
  }
  function clearReview() {
    if (!review) return;
    review.label.remove();
    review.option?.remove();
    review.submit.textContent = review.submitText;
    automationForm.reset();
    syncClock();
    review = null;
    scheduleError('');
  }
  $('workspace-hub-dialog')?.addEventListener('close', clearReview);
  automationForm?.addEventListener('input', event => {
    if (!review || event.target === review.check) return;
    review.check.checked = false;
    if (event.target === automationForm.elements.mode) scheduleError('');
  });
  automationForm?.addEventListener('change', syncClock);
  if (automationForm) syncClock();

  function reviewImport(roomId, item) {
    if (!automationForm || getRoom?.()?.id !== roomId) return;
    clearReview();
    const { name, mode, prompt } = automationForm.elements;
    const label = node('label', 'checkbox-field');
    const check = node('input');
    check.type = 'checkbox';
    check.required = true;
    label.append(check, '내용과 주기를 확인했습니다. 이전 예약을 새 예약으로 교체합니다.');
    const submit = automationForm.querySelector('[type="submit"]');
    review = { roomId, id: item.id, label, check, submit, submitText: submit.textContent, option: chooseSchedule(item.schedule) };
    name.value = item.name;
    prompt.value = item.prompt;
    mode.value = item.mode !== 'auto-edit' && [...mode.options].some(o => o.value === item.mode) ? item.mode : '';
    submit.textContent = '새 예약으로 교체';
    scheduleError(mode.value ? '' : '이전 예약은 파일을 수정할 수 있습니다. 읽기 전용 실행 방식을 선택하세요.');
    $('automation-error').before(label);
    (mode.value ? name : mode).focus();
  }

  async function loadAutomations() {
    const current = getRoom?.();
    const list = $('automation-list');
    const empty = $('automation-empty');
    if (!list || !current || current.demo) return;
    try {
      const data = await api(route(current.id) + '/automations');
      if (getRoom?.()?.id !== current.id) return;
      const items = data.automations || [];
      configureModes(data, current.id);
      if (empty) empty.hidden = items.length > 0;
      list.replaceChildren(...items.map(item => {
        const paused = item.enabled === false;
        const li = node('li', 'automation-row' + (paused ? ' is-paused' : ''));
        const info = node('div', 'automation-info');
        const title = node('div', 'automation-title');
        title.append(
          node('strong', '', item.name),
          node('span', '', scheduleText(item.schedule)),
        );
        if (paused) title.append(node('span', 'automation-paused-tag' + (item.imported ? ' needs-review' : ''), item.imported
          ? item.wasEnabled ? '이전 예약 켜짐 · 확인 필요' : '확인 필요' : '일시정지'));
        const modeLabel = item.mode === 'auto' && data.canReactivate
          ? (item.autoEdit ? modeNames['auto-edit'] : '자동 (읽기 전용)') : modeNames[item.mode];
        const metaParts = [modeLabel || item.mode, `실행 ${item.runCount || 0}회`].filter(Boolean);
        if (item.skipReason && skipped[item.skipReason]) metaParts.push('건너뜀 · ' + skipped[item.skipReason]);
        if (item.lastRunAt) {
          const ts = Date.parse(item.lastRunAt);
          if (Number.isFinite(ts)) metaParts.push('최근 ' + new Date(ts).toLocaleString('ko-KR'));
        }
        info.append(
          title,
          node('p', 'automation-prompt field-hint', item.prompt),
          node('p', 'automation-meta field-hint', metaParts.join(' · ')),
        );
        const actions = node('div', 'automation-actions');
        const base = route(current.id) + '/automations/';
        const toggleBtn = button('quiet-button', paused ? '재개' : '일시정지', () => changeSchedules(toggleBtn,
          () => api(base + 'toggle', { id: item.id, enabled: paused }), '예약을 바꾸지 못했습니다. 다시 시도하세요.'));
        const runBtn = startButton('quiet-button', '지금 실행', item.id, () => changeSchedules(null,
          () => api(base + encodeURIComponent(item.id) + '/trigger', {}), '예약을 실행하지 못했습니다. 다시 시도하세요.'));
        const delBtn = button('quiet-button stop', '삭제', () => {
          if (!window.confirm(`‘${item.name}’ 예약을 삭제할까요? 삭제하면 되돌릴 수 없습니다.`)) return;
          changeSchedules(delBtn, async () => {
            await api(base + 'delete', { id: item.id });
            if (review?.id === item.id) clearReview();
          }, '예약을 삭제하지 못했습니다. 다시 시도하세요.');
        });
        if (item.imported && item.requiresApproval !== false) {
          const edit = button('quiet-button', '새 예약으로 검토', () => reviewImport(current.id, item));
          actions.append(edit, delBtn);
        } else {
          actions.append(toggleBtn, runBtn, delBtn);
        }
        li.append(info, actions);
        return li;
      }));
      const batch = batchReview(current, items, data);
      if (batch) list.append(batch);
    } catch (error) {
      if (getRoom?.()?.id === current.id) scheduleError(error.message || '예약 목록을 불러오지 못했습니다.');
    }
  }

  async function openWorkspaceHub(tab = 'memory') {
    const current = getRoom?.();
    const dlg = $('workspace-hub-dialog');
    if (!dlg || !current || current.demo) return;
    if (review && review.roomId !== current.id) clearReview();
    localScheduleRoom = '';
    $('automation-list')?.replaceChildren();
    activeHubTab = tab === 'automations' ? 'automations' : 'memory';
    syncHubTabs();
    openModal(dlg);
    await Promise.all([loadMarkdownDocs(), loadAutomations()]);
  }

  $('run-env-doctor')?.addEventListener('click', runDoctor);

  for (const tab of hubTabs) {
    tab.addEventListener('click', () => {
      activeHubTab = tab.dataset.hubPane;
      syncHubTabs();
    });
    tab.addEventListener('keydown', event => moveFocus(event, hubTabs));
  }

  for (const btn of document.querySelectorAll('#md-doc-tabs .md-doc-tab')) {
    btn.addEventListener('click', () => {
      const editor = $('md-doc-editor');
      if (editor && docsCache[activeDocKind]) {
        docsCache[activeDocKind].content = editor.value;
      }
      activeDocKind = btn.dataset.docKind;
      renderDocEditor();
    });
  }

  $('md-doc-form')?.addEventListener('submit', async event => {
    event.preventDefault();
    const current = getRoom?.();
    const status = $('md-doc-status');
    const editor = $('md-doc-editor');
    if (!current || !editor) return;
    try {
      const res = await api(route(current.id) + '/markdown-memory', {
        kind: activeDocKind,
        content: editor.value,
      });
      docsCache[activeDocKind] = { path: res.path, content: editor.value };
      if (res.room) onReloadRoom?.(res.room);
      if (status) status.textContent = `저장했습니다: ${res.path}`;
      showAppToast?.({ kind: 'done', title: '파일을 저장했습니다', body: res.path });
    } catch (error) {
      if (status) status.textContent = error.message || '저장하지 못했습니다.';
    }
  });

  $('automation-form')?.addEventListener('submit', async event => {
    event.preventDefault();
    const current = getRoom?.();
    if (!current) return;
    scheduleError('');
    const form = event.currentTarget;
    if (review && (review.roomId !== current.id || !review.check.checked || !form.elements.mode.value)) {
      scheduleError('이 세션에서 예약 내용과 실행 방식을 확인하세요.');
      return;
    }
    const pending = review;
    const autoEdit = localScheduleRoom === current.id && form.elements.mode.value === 'auto-edit';
    const write = localScheduleRoom === current.id && editsFiles(form.elements.mode.value);
    if (write && !window.confirm(`‘${form.elements.name.value}’ 예약을 실행할 때 이 프로젝트의 파일 수정을 허용할까요? 공유 중에도 실행됩니다.`)) return;
    try {
      const res = await api(route(current.id) + '/automations', {
        name: form.elements.name.value,
        schedule: chosenSchedule(),
        mode: autoEdit ? 'auto' : form.elements.mode.value,
        ...(autoEdit ? { autoEdit: true } : {}),
        prompt: form.elements.prompt.value,
        ...(write ? { writeConfirmed: true } : {}),
        ...(pending ? { replaceImportedId: pending.id, confirmed: true } : {}),
      });
      if (pending && pending === review) clearReview();
      else if (!review) {
        form.reset();
        syncClock();
      }
      if (res.room) onReloadRoom?.(res.room);
      await loadAutomations();
    } catch (error) {
      scheduleError(error.message || '예약을 추가하지 못했습니다.');
    }
  });

  return {
    runDoctor,
    openAdoptSessionDialog,
    openWorkspaceHub,
  };
}
