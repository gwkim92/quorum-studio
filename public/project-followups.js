import { stateInfo } from './run-state.js';

const labels = {
  waiting: '예약 대기', held: '재승인 필요', cancelled: '예약 취소', started: '후속 작업 진행 중',
  done: '후속 작업 완료', stopped: '후속 작업 중단', reply: '답변 필요', error: '후속 작업 오류',
  partial: '일부 완료', blocked: '후속 작업 보류', unverified: '후속 작업 ' + stateInfo('unverified').word,
};

export function connectFollowups({ $, node, button, openModal, api, canOpen, refresh }) {
  const dialog = $('project-followup');
  const error = $('pf-error');
  const request = $('pf-text');
  const next = $('pf-next');
  const confirm = $('pf-confirm');
  let selected, epoch = 0, saving = false;

  function decorate(box, room, linked) {
    const job = room.followup;
    if (!linked && !job) return;
    const row = node('div', 'pb-tools pc-row');
    if (job) {
      const status = [labels[job.status] || job.status, job.reason].filter(Boolean).join(' · ');
      row.append(node('span', job.status === 'held' ? 'pb-alert' : 'field-hint', status));
    }
    if (linked && !['waiting', 'started'].includes(job?.status) && !['running','stopping'].includes(room.status)) {
      row.append(button('secondary', job?.status === 'held' ? '예약 다시 검토' : '후속 작업 예약', () => open(room)));
    }
    if (['waiting','held'].includes(job?.status)) {
      const cancel = button('secondary', '예약 취소', async () => {
        cancel.disabled = true;
        try {
          await api('/api/projects/followup-cancel', { roomId: room.id, id: job.id });
          await refresh();
        } catch (e) {
          cancel.disabled = false;
          $('pb-error').textContent = e.message;
        }
      });
      row.append(cancel);
    }
    if (row.childElementCount) box.append(row);
  }

  async function open(room) {
    if (!canOpen() || saving || dialog.open) return;
    const ticket = ++epoch;
    selected = null;
    error.textContent = '현재 조건을 확인하는 중…';
    confirm.disabled = true;
    $('pf-content').hidden = true;
    openModal(dialog);
    try {
      const view = await api('/api/projects/followup-preview', { roomId: room.id });
      if (ticket !== epoch || !dialog.open) return;
      selected = { roomId: room.id, key: view.key, approvePlan: Boolean(view.plan) };
      $('pf-name').textContent = view.name;
      $('pf-path').textContent = view.workspace;
      $('pf-sources').replaceChildren(...view.required.map(r =>
        node('p', r.reason ? 'pb-alert' : '', r.name + ' · ' + (r.reason || '완료 기록 확인'))));
      const access = [view.fullAccess && '전체 권한', view.computerUse && '컴퓨터 사용', view.testShell && '테스트·빌드 실행'].filter(Boolean);
      $('pf-access').textContent = [view.agents?.join(', '), access.join(', ') || '기본 권한',
        view.verifyCommand && '테스트 ' + view.verifyCommand].filter(Boolean).join(' · ');
      const plan = $('pf-plan');
      plan.replaceChildren();
      if (view.plan) {
        plan.append(node('h3', '', '승인할 계획 전체'), node('p', '', view.plan.request));
        view.plan.tasks.forEach((t, i) => plan.append(node('p', '', (i + 1) + '. ' + t.agent + ' · ' + t.instruction)));
      }
      $('pf-compose').hidden = Boolean(view.plan);
      request.value = view.plan ? '' : view.draft || '';
      next.checked = view.trigger === 'next';
      confirm.textContent = view.plan ? '계획 전체 승인 후 예약' : '한 번 실행 예약';
      request.oninput();
      $('pf-content').hidden = false;
      error.textContent = '';
    } catch (e) { if (ticket === epoch) error.textContent = e.message; }
  }

  request.oninput = () => { confirm.disabled = saving || (!selected?.approvePlan && !request.value.trim()); };
  confirm.onclick = async () => {
    if (!selected || confirm.disabled || saving) return;
    const input = { ...selected, trigger: next.checked ? 'next' : 'ready', text: request.value };
    saving = confirm.disabled = $('pf-close').disabled = next.disabled = request.disabled = true;
    try {
      await api('/api/projects/followup-schedule', input);
      dialog.close();
      await refresh();
    } catch (e) { error.textContent = e.message; }
    finally {
      saving = $('pf-close').disabled = next.disabled = request.disabled = false;
      request.oninput();
    }
  };
  dialog.addEventListener('cancel', e => { if (saving) e.preventDefault(); });
  dialog.addEventListener('close', () => { epoch++; selected = null; request.value = ''; });
  return { decorate };
}
