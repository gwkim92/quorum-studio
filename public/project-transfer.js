// This file chooser never runs an agent. Saving creates a pending local plan.
export function connectTransfer({ $, node, openModal, api, selectRoom, getRoom, getBoard, afterSave }) {
  const dialog = $('project-transfer');
  const file = $('pt-file');
  const source = $('pt-source');
  const target = $('pt-target');
  const save = $('pt-save');
  const refresh = $('pt-refresh');
  const status = $('pt-status');
  const error = $('pt-error');
  const view = $('pt-view');
  let epoch = 0, documentData, workspace, current, saving = false;
  const option = (value, label) => {
    const el = node('option', '', label);
    el.value = value;
    return el;
  };
  function reset() {
    current = null;
    view.hidden = save.disabled = true;
    error.textContent = status.textContent = '';
    save.textContent = '검토용 계획 저장';
    return ++epoch;
  }
  function display(preview) {
    const { source: record, current: local, comparison, tasks, team } = preview;
    status.textContent = record.project + ' · ' + record.room + ' · 기준 v' + record.revision + ' → 현재 기준 v' + local.revision;
    if (preview.localOptions.length) status.textContent += '\n대상 세션에서 적용할 설정 · ' + preview.localOptions.join(', ');
    const changes = [];
    const owners = [];
    const titles = { goal: '목표', decisions: '결정 사항', criteria: '완료 기준' };
    const fields = $('pt-fields');
    fields.replaceChildren();
    for (const [key, label] of Object.entries(titles)) {
      const from = record.brief[key];
      const to = local[key];
      const box = node('div', 'pb-card');
      if (!from || from === to) {
        box.append(node('strong', '', label), node('p', 'field-hint', from === to ? '현재 기준과 동일' : '가져올 내용 없음 · 현재 기준 유지'));
      } else {
        const check = node('input');
        check.type = 'checkbox';
        check.value = key;
        const pick = node('label');
        pick.append(check, label + ' 가져오기');
        box.append(pick, node('p', 'field-hint', '현재 · ' + (to || '미설정')), node('p', '', '가져올 내용 · ' + from));
        changes.push(check);
        check.onchange = () => {
          save.textContent = changes.some(c => c.checked) ? '선택한 기준과 계획 저장' : '검토용 계획 저장';
        };
      }
      fields.append(box);
    }
    const files = $('pt-files');
    files.replaceChildren();
    const warnings = [record.stale && '이전 기준 포함', record.isolated && '별도 사본에서 작업', record.historical && '이전 작업 기록 사용'];
    if (warnings.some(Boolean)) files.append(node('p', 'pb-alert', warnings.filter(Boolean).join(' · ')));
    const done = record.steps.filter(s => s.status === 'done').map(s => s.title);
    if (done.length) {
      const detail = node('details', 'pb-steps');
      detail.append(node('summary', '', '이전 완료 ' + done.length + '건 · 현재 프로젝트에서 재확인'), node('p', '', done.join(' · ')));
      files.append(detail);
    }
    if (!comparison.length) files.append(node('p', 'field-hint', '비교할 파일 기록이 없습니다.'));
    for (const result of comparison) {
      const message = { same: 'SHA-256 일치', changed: '내용 다름', unavailable: result.error, unchecked: '기존 해시 없음' }[result.status];
      files.append(node('p', result.status === 'same' ? '' : 'pb-alert', result.path + ' · ' + message));
    }
    const list = $('pt-tasks');
    list.replaceChildren();
    const numbers = new Map(tasks.map((task, i) => [task.stepId, i + 1]));
    for (const [i, task] of tasks.entries()) {
      const box = node('div', 'pb-card');
      const row = node('div', 'pb-tools');
      const select = node('select');
      select.setAttribute('aria-label', task.title + ' 맡을 에이전트');
      select.append(...team.map(a => option(a.id, [a.name, a.model].filter(Boolean).join(' · '))));
      select.value = task.agent;
      owners.push(select);
      row.append(node('strong', '', (i + 1) + '. ' + task.title), select);
      const depends = task.dependsOn.map(id => numbers.get(id));
      const hint = [task.phase === 'verify' ? '검토' : '작업', depends.length && '앞 작업 ' + depends.join(', ')].filter(Boolean);
      box.append(row, node('p', 'field-hint', hint.join(' · ')));
      list.append(box);
    }
    current = { key: preview.key, changes, owners };
    view.hidden = save.disabled = false;
  }
  function payload() {
    return { roomId: target.value, workspace, sourceIndex: Number(source.value), document: documentData };
  }
  async function compare() {
    const token = reset();
    if (!documentData || !target.value) return;
    refresh.disabled = true;
    status.textContent = '선택한 기록과 현재 폴더의 파일을 비교하는 중…';
    try {
      const preview = await api('/api/projects/transfer-preview', payload());
      if (epoch === token) display(preview);
    } catch (e) {
      if (epoch === token) { status.textContent = ''; error.textContent = e.message; }
    } finally {
      if (epoch === token) refresh.disabled = false;
    }
  }
  $('pb-import').onclick = () => {
    const board = getBoard();
    if (!board?.workspace || saving) return;
    reset();
    workspace = board.workspace;
    $('pt-folder').textContent = '대상 폴더 · ' + workspace;
    source.replaceChildren();
    source.disabled = refresh.disabled = true;
    file.value = '';
    documentData = null;
    target.replaceChildren(...board.rooms.map(r => option(r.id, r.name)));
    if (board.rooms.some(r => r.id === getRoom()?.id)) target.value = getRoom().id;
    status.textContent = 'JSON 파일을 선택하면 현재 폴더와 비교합니다. 파일 내용은 이 Mac에서만 처리됩니다.';
    openModal(dialog);
  };
  file.onchange = async () => {
    const token = reset();
    documentData = null;
    source.replaceChildren();
    source.disabled = refresh.disabled = true;
    const selected = file.files[0];
    if (!selected) return;
    if (selected.size > 1024 * 1024) { error.textContent = '1 MB 이하의 인수인계 파일을 선택하세요.'; return; }
    try {
      const doc = JSON.parse(await selected.text());
      if (epoch !== token) return;
      if (doc?.schemaVersion !== 1 || !Array.isArray(doc.rooms) || doc.rooms.length > 256) throw Error();
      const rooms = doc.rooms.length ? doc.rooms : [{ name: '공통 기준' }];
      source.replaceChildren(...rooms.map((r,i) => option(i, (i + 1) + '. ' + (typeof r?.name === 'string' ? r.name.slice(0, 160) : '제목 없음'))));
      source.disabled = rooms.length === 1;
      documentData = doc;
      await compare();
    } catch {
      if (epoch === token) error.textContent = '읽을 수 없는 파일입니다. 프로젝트 현황의 ‘인수인계 내보내기’로 저장한 JSON 파일을 선택하세요.';
    }
  };
  refresh.onclick = source.onchange = compare;
  target.onchange = () => { if (documentData) compare(); };
  dialog.addEventListener('cancel', event => { if (saving) event.preventDefault(); });
  dialog.addEventListener('close', () => {
    reset();
    documentData = null;
    file.value = '';
    for (const id of ['pt-fields','pt-files','pt-tasks','pt-source']) $(id).replaceChildren();
  });
  save.onclick = async () => {
    if (saving || !current) return;
    const input = { ...payload(), key: current.key, assignments: current.owners.map(s => s.value),
      fields: current.changes.filter(c => c.checked).map(c => c.value) };
    const controls = [...dialog.querySelectorAll('button, select, input')].filter(c => !c.disabled);
    saving = true;
    for (const c of controls) c.disabled = true;
    try {
      await api('/api/projects/transfer-plan', input);
      dialog.close();
      afterSave();
      await selectRoom(input.roomId);
    } catch (e) {
      error.textContent = e.message;
      current = null;
    } finally {
      saving = false;
      for (const c of controls) c.disabled = false;
      save.disabled = true;
    }
  };
}
