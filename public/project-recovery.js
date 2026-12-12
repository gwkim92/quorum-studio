export function connectRecovery({ $, node, openModal, api, selectRoom, afterSave, label, canOpen }) {
  const recovery = $('project-recovery');
  const resume = $('pr-resume');
  const set = (id, text) => { $(id).textContent = text; };
  let viewing, submitting = false, version = 0;
  const reasons = { dependency: '선행 단계 대기', external: '외부 조건 확인', conflict: '사본 충돌',
    tool: '도구 실행 실패', permission: '권한 필요', other: '확인 필요' };

  function showSteps(preview) {
    const info = $('pr-summary');
    const list = $('pr-steps');
    const permissions = [preview.fullAccess && '전체 접근', preview.allowTestShell && '테스트 셸', preview.computerUse && '컴퓨터 사용'].filter(Boolean);
    info.replaceChildren(node('strong', '', viewing.room.name + ' · ' + preview.goal),
      node('p', 'field-hint', preview.workspace + ' · 기준 v' + preview.revision),
      node('p', '', '완료한 단계는 유지합니다. 선행 단계가 끝나면 다음 단계가 실행됩니다. 담당자를 바꾸면 새 CLI 세션으로 시작합니다.'));
    if (permissions.length) info.append(node('p', 'pb-alert', '세션 권한 · ' + permissions.join(', ')));
    if (preview.verifyCommand) info.append(node('p', 'field-hint', '검증 명령 · ' + preview.verifyCommand));
    if (preview.outputs.length) info.append(node('p', 'field-hint', '필수 결과물 · ' + preview.outputs.join(', ')));
    if (preview.steps.some(s => s.stale)) info.append(node('p', 'pb-alert', '이전 기준으로 진행한 단계가 있습니다. 현재 기준에 맞는지 확인하세요.'));
    const team = preview.team.map(a => a.name + ' · ' + (a.reason || (a.connected ? '연결됨' : '연결 미확인')));
    info.append(node('p', 'field-hint', team.join(' / ')));
    const choices = [];
    const owners = new Map(preview.steps.map(step => [step.id, step.agent]));
    const checks = [];
    list.replaceChildren();
    for (const [i, step] of preview.steps.entries()) {
      const box = node('section', 'pb-card');
      const owner = preview.team.find(a => a.id === step.agent)?.name || step.agent;
      const role = step.gate ? '자동 검사' : step.phase === 'verify' ? '검증' : '작업';
      box.append(node('strong', '', (i + 1) + '. ' + step.title),
        node('p', 'field-hint', [role, label(step.status), !step.gate && owner, step.model, step.stale && '이전 기준 v' + step.revision].filter(Boolean).join(' · ')));
      if (step.waiting.length) box.append(node('p', 'field-hint', '선행 단계 대기 · ' + step.waiting.join(', ')));
      else if (step.reason) box.append(node('p', 'pb-alert', reasons[step.reason] || '확인 필요'));
      if (!step.fixed) {
        if (step.instruction && step.instruction !== step.title) {
          const details = node('details', 'pb-steps');
          details.append(node('summary', '', '원래 작업 지시 확인'), node('p', '', step.instruction));
          box.append(details);
        }
        const row = node('div', 'pb-tools');
        const select = node('select');
        select.setAttribute('aria-label', step.title + ' 담당자');
        for (const a of preview.team.filter(person => !person.reason)) {
          const option = node('option', '', [a.name, a.model, !a.connected && '연결 미확인'].filter(Boolean).join(' · '));
          option.value = a.id;
          option.selected = step.suggested === a.id;
          select.append(option);
        }
        const fresh = node('input');
        fresh.type = 'checkbox';
        const freshLabel = node('label');
        freshLabel.append(fresh, ' 새 세션');
        const hint = node('p', 'field-hint');
        if (step.phase === 'verify' && step.requires.length) {
          const warning = node('p', 'pb-alert');
          checks.push(() => {
            const same = step.requires.some(id => owners.get(id) === select.value);
            warning.textContent = same ? '선행 단계와 담당자가 같습니다. 독립 검증을 원하면 다른 담당자를 선택하세요.' : '';
          });
          box.append(warning);
        }
        select.onchange = () => {
          owners.set(step.id, select.value);
          for (const update of checks) update();
          const member = preview.team.find(a => a.id === select.value);
          const transfer = member?.id !== step.agent;
          const changed = Boolean(step.model && member?.model && step.model !== member.model);
          fresh.checked = transfer || changed;
          fresh.disabled = transfer;
          hint.textContent = [member?.id === step.suggested && step.basis !== '선행 작업과 분리 검증' && step.basis, changed && '모델 변경 감지'].filter(Boolean).join(' · ');
        };
        select.onchange();
        row.append(select, freshLabel);
        box.append(row, hint);
        choices.push(() => ({ id: step.id, agent: select.value, fresh: fresh.checked }));
      }
      list.append(box);
    }
    const unavailable = choices.some(read => !read().agent);
    set('pr-error', unavailable ? '배정할 수 있는 에이전트가 없습니다. 세션 참여 설정과 연결 상태를 확인하세요.' : '');
    resume.disabled = unavailable;
    viewing.submit = () => ({ key: preview.key, assignments: choices.map(read => read()) });
  }

  async function review(room, plan, refresh = false) {
    if (submitting || !canOpen()) return;
    const ticket = ++version;
    viewing = { room, plan };
    resume.disabled = true;
    set('pr-summary', '단계와 담당자를 확인하는 중…');
    set('pr-steps', '');
    set('pr-error', '');
    openModal(recovery);
    try {
      const preview = await api('/api/projects/recovery', { roomId: room.id, workflowId: plan.id, refresh });
      if (ticket === version && recovery.open) showSteps(preview);
    } catch (error) {
      if (ticket === version) { set('pr-summary', room.name + ' · ' + plan.title); set('pr-error', error.message); }
    }
  }
  $('pr-reload').onclick = () => review(viewing.room, viewing.plan, true);
  recovery.addEventListener('close', () => { version++; });
  resume.onclick = async () => {
    if (submitting || !viewing.submit) return;
    const { room, plan, submit } = viewing;
    const ticket = ++version;
    submitting = resume.disabled = $('pr-reload').disabled = true;
    try {
      await api('/api/projects/resume', { roomId: room.id, workflowId: plan.id, ...submit() });
      if (ticket !== version) return;
      recovery.close();
      afterSave();
      selectRoom(room.id);
    } catch (error) {
      if (ticket === version) set('pr-error', error.message + ' 다시 확인한 뒤 재개하세요.');
    } finally { submitting = $('pr-reload').disabled = false; }
  };
  return review;
}
