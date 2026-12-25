import { connectFollowups } from './project-followups.js';
import { connectCoordination } from './project-coordination.js';
import { connectTransfer } from './project-transfer.js';
import { connectRecovery } from './project-recovery.js';
import { doneText } from './layout-rules.js';
import { sessionStateKey, stageText, stateInfo } from './run-state.js';
import { agentName, taskStateKey, taskStates } from './ui-format.js';
import { createStateMark } from './uistacks-ui.js';

// 실행·작업 상태는 공용 이름표(run-state.js)를 쓰고, 에이전트가 지금 하는 일만 여기서 이름 붙입니다.
const activities = {
  idle: '시작 전', thinking: '생각 중', executing: '명령 실행 중', waiting: '응답 대기',
  replying: '답하는 중', tool: '도구 사용 중', preparing: '준비 중', permission: '권한 대기',
};
export const boardLabel = key => activities[key] || stateInfo(key).word || stateInfo(taskStateKey(key)).word || (key ? '알 수 없음' : '');
// 현황 자료에는 실행의 결과(outcome)가 없습니다. 사이드바와 같은 말이 되게 세션 목록의 같은 세션을 함께 봅니다.
export const boardState = (row, listed) => sessionStateKey({ ...row, ...listed.find(item => item.id === row.id) });
export const stepLabel = status => taskStates[status] || boardLabel(status);
const busy = r => r.status === 'running' || r.status === 'stopping';
const needsReview = r => r.unfinished.length || r.attention || r.stale || r.isolated || r.historicalOutput?.separateCopy || r.check === 'failed' || r.check === 'not_run' || r.outputs.some(o => o.error);

export function projectCheckLabel(status) {
  if (status === 'not_run') return '미완료';
  return status === 'passed' ? '통과' : '실패';
}

// Portable, explicitly downloaded project state. No absolute workspace path,
// provider session identifiers, raw chat or provider logs.
export function portableProject(board) {
  return {
    schemaVersion: board.schemaVersion, name: board.name, brief: board.brief,
    rooms: board.rooms.filter(r => r.sharing).map(r => ({
      name: r.name, status: r.status, revision: r.revision, stale: r.stale, separateCopy: r.isolated,
      agents: r.agents, steps: r.steps, history: r.history, historicalOutput: r.historicalOutput,
      verification: r.check, outputs: r.outputs, checkedAt: r.checkedAt,
    })),
  };
}

export function connectProjectBoard({ $, node, button, openModal, api, selectRoom, getRooms, getRoom }) {
  const dialog = $('project-board');
  const pick = $('pb-select');
  const form = $('pb-form');
  let board, timer, serial = 0, editing = false, checking = false;
  const set = (id, text) => { $(id).textContent = text; };
  const shared = { $, node, openModal, api, selectRoom, afterSave: () => dialog.close() };
  connectTransfer({ ...shared, getRoom, getBoard: () => board });
  const connections = connectCoordination({ ...shared, button, getBoard: () => board, refresh,
    canOpen: () => {
      if (!editing && !checking) return true;
      set('pb-error', '기준 수정이나 파일 비교를 마친 뒤 세션을 연결하세요.');
      return false;
    } });
  const followups = connectFollowups({ ...shared, button, refresh, canOpen: () => {
    if (!editing && !checking) return true;
    set('pb-error', '기준 수정이나 파일 비교를 마친 뒤 예약하세요.');
    return false;
  } });
  const review = connectRecovery({ ...shared, label: stepLabel, canOpen: () => {
    if (!editing && !checking) return true;
    set('pb-error', '기준 수정이나 비교를 마친 뒤 다시 맡기세요.');
    return false;
  } });

  function card(r) {
    const box = node('article', 'pb-card');
    const line = node('div', 'pb-tools');
    const key = boardState(r, getRooms());
    const state = key === 'idle' ? node('span', 'field-hint', boardLabel(key)) : createStateMark(key);
    const go = button('quiet-button', '세션 열기 ↗', () => { dialog.close(); selectRoom(r.id); });
    line.append(node('strong', '', r.name), state, go);
    box.append(line);
    if (busy(r) && r.stage) box.append(node('p', 'pb-stage', stageText(r.stage)));
    connections.decorate(box, r);
    followups.decorate(box, r, board.coordination.states.find(s => s.id === r.id)?.required.length);
    if (r.steps.length) {
      const progress = node('progress', 'pb-progress');
      progress.max = r.steps.length;
      progress.value = r.done;
      progress.setAttribute('aria-label', '끝낸 작업');
      const detail = node('details', 'pb-steps');
      detail.dataset.key = r.id + '/steps';
      detail.append(node('summary', '', doneText(r.done, r.steps.length)));
      const list = node('ol');
      for (const step of r.steps) list.append(node('li', '', [step.title, agentName(step.agent), stepLabel(step.status), step.status === 'done' && 'v' + step.revision].filter(Boolean).join(' · ')));
      detail.append(list);
      box.append(progress, detail);
    }
    for (const a of r.agents) {
      const model = a.model ? (a.basis === 'reported' ? '보고 ' : '설정 ') + a.model
        : a.selected ? '배정 기준 ' + a.selected : '모델 미확인';
      const info = [agentName(a.id), model, boardLabel(a.state)];
      if (a.changed) info.push('모델 변경 ' + a.changed.from + ' → ' + a.changed.to);
      if (a.selected && a.model && a.selected !== a.model) info.push('배정 기준 ' + a.selected);
      box.append(node('p', 'field-hint', info.filter(Boolean).join(' · ')));
    }
    if (r.unfinished.length && !busy(r)) {
      const plans = node('div', 'pb-recoveries');
      for (const plan of r.unfinished) {
        const row = node('div', 'pb-tools');
        const when = plan.createdAt ? new Date(plan.createdAt).toLocaleDateString('ko-KR') + ' · ' : '';
        row.append(node('span', '', when + plan.title + ' · ' + plan.done + '/' + plan.total),
          button('secondary', '남은 작업 다시 맡기기', () => review(r, plan)));
        plans.append(row);
      }
      box.append(plans);
    }
    for (const step of r.steps.filter(s => s.transfers?.length)) {
      const change = step.transfers.at(-1);
      const who = change.from === change.to ? agentName(change.to) + ' 새 세션' : agentName(change.from) + ' → ' + agentName(change.to);
      box.append(node('p', 'field-hint', '인계 · ' + step.title + ' · ' + who));
    }
    if (r.isolated) box.append(node('p', 'pb-alert', '별도 사본에서 작업 · 원본 반영 확인 필요'));
    if (r.stale) box.append(node('p', 'pb-alert', '이전 기준으로 진행한 작업 포함 · 재검토 필요'));
    if (!r.sharing) box.append(node('p', 'field-hint', '자동 기억 꺼짐 · 인수인계 내보내기 제외'));
    if (r.check) box.append(node('p', r.check === 'passed' ? 'field-hint' : 'pb-alert', '테스트 ' + projectCheckLabel(r.check)));
    if (r.outputs.length || r.declared.length) {
      const files = node('details', 'pb-steps');
      files.dataset.key = r.id + '/files';
      const source = r.historicalOutput ? '이전 실행 v' + r.historicalOutput.revision + ' · ' : '';
      files.append(node('summary', '', source + '결과물 검사 기록 ' + r.outputs.length + '개'));
      if (r.checkedAt) files.append(node('p', 'field-hint', new Date(r.checkedAt).toLocaleString('ko-KR')));
      if (r.historicalOutput?.separateCopy) files.append(node('p', 'pb-alert', '이전 사본의 검사 기록 · 원본 반영 확인 필요'));
      const seen = new Set(r.outputs.map(o => o.path));
      for (const out of r.outputs) files.append(node('p', '', out.path + ' · ' + (out.error || 'SHA-256 ' + out.sha256?.slice(0, 12))));
      for (const path of r.declared) if (!seen.has(path)) files.append(node('p', '', path + ' · 미검사'));
      box.append(files);
    }
    if (r.history.length) {
      const detail = node('details', 'pb-steps');
      detail.dataset.key = r.id + '/history';
      detail.append(node('summary', '', '이전 작업 기록 ' + r.history.length + '개'));
      for (const h of r.history) {
        detail.append(node('p', '', [new Date(h.at).toLocaleString('ko-KR'), boardLabel(h.status), 'v' + h.revision,
          h.separateCopy && '별도 사본'].filter(Boolean).join(' · ')));
        for (const [key, list] of [['완료', h.completed], ['검토', h.verified], ['남은 일', h.remaining], ['이전 기준', h.priorCriteria]]) {
          if (list.length) detail.append(node('p', 'field-hint', key + ' · ' + list.join(', ')));
        }
      }
      box.append(detail);
    }
    return box;
  }

  function draw(next, initial) {
    const changed = initial || JSON.stringify(next.rooms) !== JSON.stringify(board?.rooms)
      || JSON.stringify(next.coordination) !== JSON.stringify(board?.coordination);
    const revised = initial || next.brief.revision !== board?.brief.revision;
    if (initial || next.comparisonKey !== board?.comparisonKey) $('pb-evidence').replaceChildren();
    board = next;
    const rooms = next.rooms;
    if (changed || revised) {
      connections.overview();
      const totals = [['세션', rooms.length], ['진행 중', rooms.filter(busy).length],
        ['확인 필요', rooms.filter(r => needsReview(r) || r.followup?.status === 'held' || connections.blocked(r)).length], ['끝낸 작업', rooms.reduce((n,r) => n + r.done, 0)]];
      $('pb-totals').replaceChildren(...totals.map(([name, count]) => {
        const cell = node('div');
        cell.append(node('span', '', name), node('strong', '', count));
        return cell;
      }));
      const expanded = new Set([...$('pb-rooms').querySelectorAll('details[open]')].map(d => d.dataset.key));
      $('pb-rooms').replaceChildren(...rooms.map(card));
      if (!initial) $('pb-rooms').querySelectorAll('details').forEach(d => { d.open = expanded.has(d.dataset.key); });
    }
    if (revised) {
      set('pb-summary', '프로젝트 기준 · v' + next.brief.revision + '　' + (next.brief.goal || '목표와 완료 기준 설정'));
      for (const k of ['goal', 'decisions', 'criteria']) form.elements[k].value = next.brief[k];
    }
    set('pb-path', next.workspace || '폴더 없는 세션 · 이 세션에만 적용');
    set('pb-explain', (next.workspace ? '같은 폴더의 모든 세션에 공유됩니다. ' : '') + '저장 후 새로 시작하는 실행부터 적용됩니다. 인증 정보는 입력하지 마세요.');
    $('pb-inspect').hidden = $('pb-import').hidden = !next.workspace;
    $('pb-body').hidden = false;
    $('pb-download').disabled = false;
  }

  async function refresh(initial = false) {
    const id = pick.value;
    if (!id || checking || editing || !dialog.open) return;
    const ticket = ++serial;
    if (initial) {
      $('pb-body').hidden = $('pb-import').hidden = true;
      $('pb-download').disabled = true;
      $('pb-editor').open = false;
      set('pb-status', '');
      board = null;
    }
    try {
      const next = await api('/api/projects/board?roomId=' + encodeURIComponent(id));
      if (serial !== ticket || editing || !dialog.open) return;
      draw(next, !board);
      set('pb-error', '');
    } catch (e) { if (ticket === serial) set('pb-error', e.message); }
  }

  function lock(next) {
    editing = next;
    $('pb-discard').hidden = !next;
    $('pb-download').disabled = next || checking || !board;
    pick.disabled = $('pb-refresh').disabled = next || checking;
    $('pb-import').disabled = $('pb-inspect').disabled = next || checking;
  }
  $('pb-discard').onclick = () => { lock(false); refresh(true); };
  form.oninput = () => { lock(true); set('pb-status', '저장 전'); };
  form.onsubmit = async event => {
    event.preventDefault();
    if (!board || checking || $('pb-save').disabled) return;
    const ticket = ++serial;
    const data = Object.fromEntries(new FormData(form));
    lock(true);
    $('pb-discard').disabled = $('pb-save').disabled = true;
    try {
      const saved = await api('/api/projects/brief', { ...data, roomId: pick.value, workspace: board.workspace, revision: board.brief.revision });
      if (ticket !== serial) return;
      const unchanged = Object.keys(data).every(k => form.elements[k].value === data[k]);
      if (!unchanged) { board.brief = saved; set('pb-status', '추가 변경사항 저장 전'); return; }
      lock(false);
      set('pb-status', '저장됨 · v' + saved.revision);
      await refresh();
    } catch (e) { if (ticket === serial) set('pb-error', e.message); }
    finally { $('pb-discard').disabled = $('pb-save').disabled = false; }
  };
  $('pb-inspect').onclick = async () => {
    if (!board || editing || checking) return;
    const ticket = ++serial;
    checking = true;
    lock(false);
    const output = $('pb-evidence');
    output.replaceChildren(node('p', 'field-hint', '원본 결과물과 작업 사본의 변경 경로를 비교하는 중…'));
    try {
      const result = await api('/api/projects/inspect', { roomId: pick.value, comparisonKey: board.comparisonKey });
      if (ticket !== serial) return;
      const lines = [node('strong', '', new Date(result.at).toLocaleTimeString('ko-KR') + ' · 별도 사본 ' + result.copies + '개')];
      if (result.incomplete) lines.push(node('p', 'field-hint', 'Git 변경 내역을 전부 읽을 수 없어 경로 비교가 제한됩니다.'));
      if (result.overlaps.length) lines.push(node('p', 'pb-alert', '여러 사본에서 변경한 경로 · ' + result.overlaps.join(', ')));
      else if (result.copies && !result.incomplete) lines.push(node('p', '', '겹치는 미커밋 변경 경로 없음'));
      if (!result.outputs.length) lines.push(node('p', 'field-hint', '비교할 결과물 검사 기록이 없습니다.'));
      for (const f of result.outputs) {
        const name = board.rooms.find(r => r.id === f.roomId)?.name || '';
        const text = { same: '검사한 뒤 바뀌지 않음', changed: '검사한 뒤 바뀜 · 다시 확인 필요', unavailable: f.error, unchecked: '비교할 기록 없음' }[f.status];
        lines.push(node('p', f.status === 'same' ? '' : 'pb-alert', [name, f.path, text].join(' · ')));
      }
      output.replaceChildren(...lines);
    } catch (e) { if (ticket === serial) output.replaceChildren(node('p', 'pb-alert', e.message)); }
    finally { if (ticket === serial) { checking = false; lock(editing); } }
  };
  $('pb-download').onclick = () => {
    if (!board) return;
    const link = node('a');
    link.href = URL.createObjectURL(new Blob([JSON.stringify(portableProject(board), null, 2)], { type: 'application/json' }));
    link.download = 'quorum-project-v' + board.brief.revision + '.json';
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  };
  function open() {
    const rooms = getRooms().filter(r => !r.demo);
    const seen = new Set();
    const options = [];
    for (const r of rooms) {
      if (r.workspace && seen.has(r.workspace)) continue;
      seen.add(r.workspace);
      const option = node('option', '', r.projectName || r.workspace?.split('/').pop() || r.name);
      option.value = r.id;
      option.selected = r.workspace ? getRoom()?.workspace === r.workspace : r.id === getRoom()?.id;
      options.push(option);
    }
    pick.replaceChildren(...options);
    set('pb-error', rooms.length ? '' : '먼저 프로젝트나 대화 세션을 만들어 주세요.');
    $('pb-body').hidden = $('pb-import').hidden = true;
    $('pb-download').disabled = true;
    openModal(dialog);
    refresh(true);
    clearInterval(timer);
    timer = setInterval(() => { if (!document.hidden) refresh(); }, 5000);
  }
  dialog.addEventListener('close', () => { clearInterval(timer); serial++; checking = false; lock(false); });
  pick.onchange = () => refresh(true);
  $('pb-refresh').onclick = () => refresh();
  $('open-project-board').onclick = open;
  return { open };
}
