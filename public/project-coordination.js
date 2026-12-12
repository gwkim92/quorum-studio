export function connectCoordination({ $, node, button, openModal, api, getBoard, canOpen, refresh }) {
  const dialog = $('project-coordination');
  const protect = $('pc-protect');
  const save = $('pc-save');
  const check = $('pc-check');
  const result = $('pc-result');
  const peers = $('pc-peers');
  const condition = $('pc-condition');
  const stateOf = room => getBoard()?.coordination?.states.find(s => s.id === room.id);
  const busy = room => ['running','stopping'].includes(room.status);
  let selected, epoch = 0, saving = false;

  function overview() {
    const box = $('pc-overview');
    const states = getBoard().coordination.states;
    const conflicts = states.flatMap(s => s.conflicts.filter(other => other.id > s.id));
    const waiting = states.filter(s => s.blocked);
    const linked = states.filter(s => s.required.length);
    box.hidden = !conflicts.length && !linked.length;
    box.replaceChildren();
    if (box.hidden) return;
    box.append(node('strong', '', '선행 조건 설정 ' + linked.length + '개 · 시작 대기 ' + waiting.length + '개'));
    if (conflicts.length) box.append(node('p', 'pb-alert', '필수 결과물 경로가 겹치는 세션 ' + conflicts.length + '쌍 · 세션 연결에서 확인하세요.'));
  }

  function decorate(box, room) {
    const state = stateOf(room);
    if (!state || (getBoard().rooms.length < 2 && !state.required.length && !state.protectOutputs)) return;
    const row = node('div', 'pb-tools pc-row');
    const status = state.blocked ? '시작 대기 · ' + state.blocked
      : state.required.length ? '선행 세션 ' + state.required.length + '개 완료' + (state.files ? ' · 실행 전 파일 재확인' : '')
      : state.protectOutputs ? '동시 작업 차단 켜짐' : '선행 조건 없음';
    row.append(node('span', state.blocked ? 'pb-alert' : 'field-hint', status),
      button('secondary', '세션 연결', () => open(room.id)));
    box.append(row);
    if (state.conflicts.length) {
      const names = [...new Set(state.conflicts.flatMap(c => c.paths))];
      box.append(node('p', 'pb-alert', '겹치는 결과물 · ' + names.join(', ')));
    }
  }

  function setDirty() {
    if (!selected) return;
    epoch++;
    result.textContent = '저장 후 적용됩니다. 진행 중인 작업은 중단하지 않습니다.';
    condition.hidden = true;
    check.disabled = true;
    save.disabled = false;
  }

  function open(id) {
    if (!canOpen() || saving) return;
    const board = getBoard();
    const room = board.rooms.find(r => r.id === id);
    if (!room) return;
    const state = stateOf(room);
    epoch++;
    selected = { roomId: id, workspace: board.workspace, version: board.coordination.version };
    $('pc-name').textContent = room.name;
    $('pc-path').textContent = board.workspace;
    $('pc-output').textContent = room.declared.length ? room.declared.join(' · ') : '지정한 필수 결과물이 없습니다.';
    const locked = busy(room);
    protect.checked = state.protectOutputs;
    protect.disabled = locked;
    peers.replaceChildren();
    const current = new Map(state.required.map(r => [r.id, r]));
    const choices = board.rooms.filter(peer => peer.id !== id);
    for (const ref of state.required) if (!choices.some(p => p.id === ref.id)) choices.push(ref);
    for (const peer of choices) {
      const ref = current.get(peer.id);
      const input = node('input');
      input.type = 'checkbox';
      input.value = peer.id;
      input.checked = Boolean(ref);
      input.disabled = locked;
      const pick = node('label', 'pc-choice');
      const hint = ref ? ref.reason || '완료 기록 확인' : busy(peer) ? '진행 중' : '';
      pick.append(input, node('span', '', peer.name), node('span', ref?.reason ? 'pb-alert' : 'field-hint', hint));
      peers.append(pick);
    }
    const conflicts = $('pc-conflicts');
    conflicts.replaceChildren();
    for (const c of state.conflicts) {
      conflicts.append(node('p', 'pb-alert', [c.name, c.busy && '작업 중', c.paths.join(', '),
        c.protectedPair ? '동시 작업 차단 설정됨' : '경로 중복'].filter(Boolean).join(' · ')));
    }
    condition.hidden = false;
    condition.textContent = state.blocked ? '시작 대기 · ' + state.blocked : state.required.length
      ? '선행 세션 완료 · ' + (state.files ? '실행 전 결과물 ' + state.files + '개를 다시 검사합니다.' : '비교할 파일 기록이 없습니다.')
      : '선행 세션을 선택하지 않으면 기존 방식으로 진행합니다.';
    save.disabled = true;
    check.disabled = locked || !state.required.length;
    result.textContent = locked ? '작업이 끝나면 설정할 수 있습니다.' : '';
    openModal(dialog);
  }

  peers.onchange = protect.onchange = setDirty;
  check.onclick = async () => {
    const ticket = ++epoch;
    check.disabled = true;
    result.textContent = '선행 작업과 결과물을 확인하는 중…';
    try {
      const report = await api('/api/projects/readiness', selected);
      if (ticket !== epoch) return;
      condition.textContent = '선행 조건 충족 · ' + (report.count ? '파일 ' + report.count + '개 해시 일치' : '완료 상태 확인');
      result.textContent = new Date(report.at).toLocaleTimeString('ko-KR') + ' 확인';
    } catch (e) {
      if (ticket === epoch) { condition.textContent = '시작 대기'; result.textContent = e.message; }
    } finally { if (ticket === epoch) check.disabled = false; }
  };
  save.onclick = async () => {
    if (!selected || saving || save.disabled) return;
    const prerequisites = [...peers.querySelectorAll('input:checked')].map(el => el.value);
    const input = { ...selected, prerequisites, protectOutputs: protect.checked };
    const controls = [...dialog.querySelectorAll('input, button')].filter(c => !c.disabled);
    saving = true;
    for (const el of controls) el.disabled = true;
    try {
      await api('/api/projects/coordination', input);
      dialog.close();
      await refresh();
    } catch (e) { result.textContent = e.message; }
    finally {
      saving = false;
      for (const el of controls) el.disabled = false;
    }
  };
  dialog.addEventListener('cancel', event => { if (saving) event.preventDefault(); });
  dialog.addEventListener('close', () => { epoch++; selected = null; });
  return { overview, decorate, blocked: room => Boolean(stateOf(room)?.blocked) };
}
