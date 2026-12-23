// Orca-inspired quiet workspace tools controller:
// - Environment Doctor inside #connection-dialog
// - External CLI Session Adoption (#adopt-session-dialog)
// - Editable SOUL.md / MEMORY.md + Room Schedule Automations (#workspace-hub-dialog)
// Strict CSP safe: DOM helper APIs only.
import { moveFocus } from './sidebar-ui.js';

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
  const hubTabs = [...document.querySelectorAll('#workspace-hub-tabs .workspace-hub-tab')];
  let activeHubTab = 'memory';
  let activeDocKind = 'soul';
  let docsCache = { soul: { path: '.quorum/soul.md', content: '' }, memory: { path: '.quorum/memory.md', content: '' } };

  async function runDoctor() {
    const box = $('env-doctor-box');
    const btn = $('run-env-doctor');
    if (!box) return;
    if (btn) btn.disabled = true;
    box.replaceChildren(node('p', 'field-hint', '로컬 환경 및 CLI 인증을 점검하는 중…'));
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
      box.replaceChildren(node('p', 'form-error', error.message || '환경 진단에 실패했습니다.'));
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
    if (statusEl) statusEl.textContent = '로컬 Claude Code · Codex 세션을 찾는 중…';
    openModal(dlg);
    try {
      const data = await api(route(current.id) + '/external-sessions');
      const items = data.sessions || [];
      if (!items.length) {
        if (statusEl) statusEl.textContent = '가져올 수 있는 로컬 CLI 세션을 찾지 못했습니다.';
        return;
      }
      if (statusEl) statusEl.textContent = `감지된 세션 ${items.length}개 · 프로젝트 일치 항목을 먼저 표시합니다.`;
      list.replaceChildren(...items.map(item => {
        const li = node('li', 'adopt-session-row');
        const info = node('div', 'adopt-session-info');
        const head = node('div', 'adopt-session-head');
        head.append(
          node('span', 'adopt-provider-tag', item.provider === 'claude' ? 'Claude' : 'Codex'),
          node('strong', 'adopt-session-title', item.title || item.sessionId),
        );
        if (item.matchesWorkspace) {
          head.append(node('span', 'adopt-match-badge', '현재 폴더'));
        }
        const target = item.reconnect?.taskId ? current.tasks?.find(t => t.id === item.reconnect.taskId) : null;
        const destination = target?.title || (item.reconnect?.taskId ? '하위 작업' : '현재 채팅방');
        if (item.reconnect) head.append(node('span', 'adopt-match-badge', destination + ' · 읽기 전용'));
        const metaText = [item.cwd || '폴더 미상', item.sessionId.slice(0, 8), new Date(item.updatedAt).toLocaleString('ko-KR')].join(' · ');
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
              title: '외부 CLI 세션 연결 완료',
              body: `${item.provider === 'claude' ? 'Claude Code' : 'Codex'} 세션을 ${destination}에 연결했습니다.`,
            });
          } catch (error) {
            if (statusEl) statusEl.textContent = error.message || '세션 가져오기에 실패했습니다.';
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
      if (status) status.textContent = '데모 방에서는 마크다운 메모리를 편집할 수 없습니다.';
      return;
    }
    if (status) status.textContent = '문서를 불러오는 중…';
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
          ? '저장한 내용은 모든 에이전트(안티·클로·코덱) 지침에 자동 포함되며, 세션 자동 메모리와 함께 공유됩니다.'
          : '폴더 없는 방의 공용 세션 메모리입니다. 3사 에이전트가 자동으로 읽고 업데이트합니다(직접 편집은 프로젝트 폴더 지정 후 가능).';
      }
      renderDocEditor();
    } catch (error) {
      setDocEditorEnabled(false);
      if (status) status.textContent = error.message || '문서를 불러오지 못했습니다.';
    }
  }

  const automationForm = $('automation-form');
  let review = null;
  let localScheduleRoom = '';
  const editsFiles = mode => ['work', 'team', 'auto-edit'].includes(mode);
  const modeNames = { auto: '자동', 'auto-edit': '자동 (파일 수정 허용)', discuss: '논의', consensus: '합의', work: '작업', team: '팀 협업' };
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
    label.append(checked, '이전에 켜 둔 예약의 내용과 주기, 모드를 확인했습니다.' +
      (write ? ' 작업·팀 예약의 프로젝트 파일 수정을 허용합니다.' : ''));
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
        $('automation-error').textContent = error.message || '이전 예약을 켜지 못했습니다. 목록을 다시 확인하세요.';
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
    review = null;
    $('automation-error').textContent = '';
  }
  $('workspace-hub-dialog')?.addEventListener('close', clearReview);
  automationForm?.addEventListener('input', event => {
    if (!review || event.target === review.check) return;
    review.check.checked = false;
    if (event.target === automationForm.elements.mode) $('automation-error').textContent = '';
  });

  function reviewImport(roomId, item) {
    if (!automationForm || getRoom?.()?.id !== roomId) return;
    clearReview();
    const { name, schedule, mode, prompt } = automationForm.elements;
    const label = node('label', 'checkbox-field');
    const check = node('input');
    check.type = 'checkbox';
    check.required = true;
    label.append(check, '내용과 주기를 확인했습니다. 이전 예약을 새 예약으로 교체합니다.');
    const submit = automationForm.querySelector('[type="submit"]');
    review = { roomId, id: item.id, label, check, submit, submitText: submit.textContent };
    if (![...schedule.options].some(o => o.value === item.schedule)) {
      const option = node('option', '', item.schedule);
      option.value = item.schedule;
      schedule.append(option);
      review.option = option;
    }
    name.value = item.name;
    prompt.value = item.prompt;
    schedule.value = item.schedule;
    mode.value = item.mode !== 'auto-edit' && [...mode.options].some(o => o.value === item.mode) ? item.mode : '';
    submit.textContent = '새 예약으로 교체';
    const error = $('automation-error');
    error.textContent = mode.value ? '' : '이전 예약은 파일을 수정할 수 있습니다. 읽기 전용 모드를 선택하세요.';
    error.before(label);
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
          node('span', 'automation-schedule', item.schedule),
        );
        if (paused) title.append(node('span', 'automation-paused-tag', item.imported
          ? item.wasEnabled ? '이전 예약 켜짐 · 검토 필요' : '검토 필요' : '일시정지'));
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
        const toggleBtn = button('quiet-button', paused ? '재개' : '일시정지', async () => {
          toggleBtn.disabled = true;
          try {
            const res = await api(`${route(current.id)}/automations/toggle`, { id: item.id, enabled: paused });
            if (res.room) onReloadRoom?.(res.room);
            await loadAutomations();
          } finally {
            toggleBtn.disabled = false;
          }
        });
        const runBtn = button('quiet-button', '지금 실행', async () => {
          runBtn.disabled = true;
          try {
            const res = await api(`${route(current.id)}/automations/${encodeURIComponent(item.id)}/trigger`, {});
            if (res.room) onReloadRoom?.(res.room);
            await loadAutomations();
          } catch (error) {
            const errEl = $('automation-error');
            if (errEl) errEl.textContent = error.message || '실행 실패';
          } finally {
            runBtn.disabled = false;
          }
        });
        const delBtn = button('quiet-button stop', '삭제', async () => {
          await api(`${route(current.id)}/automations/delete`, { id: item.id });
          if (review?.id === item.id) clearReview();
          await loadAutomations();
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
      const errEl = $('automation-error');
      if (errEl && getRoom?.()?.id === current.id) errEl.textContent = error.message || '예약 목록을 불러오지 못했습니다.';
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
      if (status) status.textContent = `저장 완료: ${res.path}`;
      showAppToast?.({ kind: 'done', title: '지침 문서 저장됨', body: `${res.path} 업데이트 완료` });
    } catch (error) {
      if (status) status.textContent = error.message || '저장에 실패했습니다.';
    }
  });

  $('automation-form')?.addEventListener('submit', async event => {
    event.preventDefault();
    const current = getRoom?.();
    const errEl = $('automation-error');
    if (!current) return;
    if (errEl) errEl.textContent = '';
    const form = event.currentTarget;
    if (review && (review.roomId !== current.id || !review.check.checked || !form.elements.mode.value)) {
      errEl.textContent = '이 세션에서 예약 내용과 실행 모드를 확인하세요.';
      return;
    }
    const pending = review;
    const autoEdit = localScheduleRoom === current.id && form.elements.mode.value === 'auto-edit';
    const write = localScheduleRoom === current.id && editsFiles(form.elements.mode.value);
    if (write && !window.confirm(`‘${form.elements.name.value}’ 예약을 실행할 때 이 프로젝트의 파일 수정을 허용할까요? 공유 중에도 실행됩니다.`)) return;
    try {
      const res = await api(route(current.id) + '/automations', {
        name: form.elements.name.value,
        schedule: form.elements.schedule.value,
        mode: autoEdit ? 'auto' : form.elements.mode.value,
        ...(autoEdit ? { autoEdit: true } : {}),
        prompt: form.elements.prompt.value,
        ...(write ? { writeConfirmed: true } : {}),
        ...(pending ? { replaceImportedId: pending.id, confirmed: true } : {}),
      });
      if (pending && pending === review) clearReview();
      else if (!review) form.reset();
      if (res.room) onReloadRoom?.(res.room);
      await loadAutomations();
    } catch (error) {
      if (errEl) errEl.textContent = error.message || '자동화 등록 실패';
    }
  });

  return {
    runDoctor,
    openAdoptSessionDialog,
    openWorkspaceHub,
  };
}
