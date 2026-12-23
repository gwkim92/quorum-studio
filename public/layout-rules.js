// 화면 배치에서 쓰는 순수 규칙입니다. DOM 없이 쓰며 브라우저(app.js)와 테스트가 함께 씁니다.
import { blockedLabel, isBlockedFailure } from './ui-format.js';
import { runStageText, runStateKey, stageText, stateInfo } from './run-state.js';

// 입력란이 늘어날 수 있는 최대 줄 수입니다. 넘으면 입력란 안에서 스크롤합니다.
export const draftMaxRows = 8;

// CSS `field-sizing: content`를 지원하지 않는 브라우저에서 입력란의 rows 값을 정합니다.
// rows를 1로 둔 상태의 scrollHeight에서 위아래 여백을 빼고 줄 높이로 나눠 1~max 줄 사이로 맞춥니다.
// 인라인 style 대신 rows 속성만 바꾸므로 CSP(style-src 'self')에 걸리지 않습니다.
export function draftRows({ scrollHeight, lineHeight, padding = 0, max = draftMaxRows }) {
  if (!(lineHeight > 0) || !Number.isFinite(scrollHeight)) return 1;
  const lines = Math.round((scrollHeight - padding) / lineHeight);
  return Math.min(max, Math.max(1, lines));
}

// 입력란 자리 표시 문구입니다. 좁은 화면(620px 이하)에서는 한 줄에 들어가도록 키 안내를 뺍니다.
export function draftPlaceholder({ agentName = '', narrow = false } = {}) {
  if (agentName) return agentName + '에게 이어갈 내용을 입력하세요';
  return narrow ? '메시지를 입력하거나 @이름으로 부르세요' : '메시지를 입력하거나 @이름으로 부르세요 · Shift+Enter 줄바꿈';
}

// 상단 바의 폴더 표시(H1)입니다. 마지막 두 단계만 남기고, 줄였으면 앞에 '…/'를 붙입니다. 전체 경로는 title로 봅니다.
export function shortPath(path) {
  const value = String(path || '');
  const parts = value.split('/').filter(Boolean);
  return parts.length <= 2 ? value : '…/' + parts.slice(-2).join('/');
}

// 파일 경로를 폴더·이름·확장자로 나눕니다(D1). 화면에서는 이름과 확장자를 늘 보이고 폴더만 줄입니다.
// 점으로 시작하는 이름(.env 등)은 확장자 없이 이름 전체로 봅니다.
export function splitPath(path) {
  const value = String(path || '');
  const slash = value.lastIndexOf('/') + 1;
  const name = value.slice(slash);
  const dot = name.lastIndexOf('.');
  const ext = dot > 0 && dot < name.length - 1 ? name.slice(dot) : '';
  return { dir: value.slice(0, slash), stem: ext ? name.slice(0, dot) : name, ext };
}

// 입력 영역 아래 상태 줄에 보일 실행 단계입니다. 진행 중(busy)이면 비웁니다(입력창 위 표시줄이 말합니다).
// 실패·일부 실패·중단으로 끝난 실행은 대화에 그 실행의 실패 안내(실패한 응답·중단된 응답·오류 알림)가 이미 있으면
// 같은 내용을 다시 적지 않으려고 비웁니다. 대화에서 찾지 못하면 지금처럼 단계를 보입니다.
// 돌려주는 error는 상태 줄을 빨간색으로 보일지입니다.
const endedBadly = new Set(['partial', 'error', 'stopped']);
// 자동 방식으로 보낸 실행이 실제로 고른 방식입니다(상태 줄: '자동 · 협업 · 완료').
const autoModes = { discuss: '논의', consensus: '정족수 합의', plan: '계획', work: '작업', team: '협업' };

// 구현 단계를 끝낸 것만으로 검증 통과를 표시하지 않습니다. 이전 방식의 단순 검토는 판정 근거로 세지 않습니다.
function verificationPart(run, tasks) {
  const checks = tasks.filter(task => task?.phase === 'verify' && (run.workflowId || task.automaticCheck || task.commandGate));
  const receipts = [run.verification, run.quality].filter(Boolean);
  if (!checks.length && !receipts.length) return null;
  if (receipts.some(item => item.ok === false) || checks.some(task => task.status === 'error')) {
    return { text: '검증 실패', error: true };
  }
  if (run.status !== 'done' || tasks.some(task => task?.status !== 'done') || receipts.some(item => item.ok !== true)) {
    return { text: '검증 미완료' };
  }
  return { text: '검증 통과' };
}

// 결과 카드·사이드바와 같은 상태 말에, 작업이 둘 이상이면 끝낸 수를 붙입니다.
function stateStage(key, tasks) {
  const { word, tone } = stateInfo(key);
  const done = tasks.filter(task => task?.status === 'done').length;
  const parts = [{ text: word, error: tone === 'danger' }];
  if (tasks.length > 1) parts.push({ text: '작업 ' + done + '/' + tasks.length });
  return { text: parts.map(part => part.text).join(' · '), error: false, failed: tone === 'danger', held: tone === 'attention', parts };
}

// tasks: 이번 실행이 나눈 작업(runTasks). 있으면 끝난 뒤의 단계 대신 '작업 3개 완료'처럼 대상을 적습니다.
// 작업 요약은 parts(조각 목록, 실패 조각은 error)로도 돌려주어 화면이 실패 부분만 위험 색으로 칠합니다.
export function composeStage({ run, entries = [], busy = false, tasks = [], plan = false } = {}) {
  if (busy) return { text: '', error: false };
  const auto = run?.requestedMode === 'auto' ? autoModes[run.mode] : undefined;
  const key = runStateKey(run, { plan });
  if (run?.outcome || key === 'reply' || key === 'plan') return stateStage(key, tasks);
  if (run?.status === 'blocked' && !tasks.length) return { text: blockedLabel(run), error: false, held: true };
  if (!run?.stage && run?.status !== 'blocked') return { text: '', error: false };
  const verification = verificationPart(run, tasks);
  // 작업을 나눈 실행은 성공·실패·중단 모두 같은 자리에 요약을 남깁니다('작업 2개 완료 · 1개 실패', '작업 0개 완료 · 중단함').
  // 실패가 대화에 이미 보인다고 비우던 아래 규칙은 작업이 없는 실행에만 씁니다.
  if (tasks.length) {
    const count = status => tasks.filter(task => task?.status === status).length;
    const parts = [];
    if (auto && !verification) parts.push({ text: '자동 · ' + auto });
    if (run.workflowId) {
      const plan = workflowProgress(tasks);
      // 검토는 작업으로 세지 않습니다. 작업이 모두 끝났어도 실행이 실패했으면 실패를 먼저 적습니다.
      if (run.status === 'error') parts.push({ text: stateInfo('failed').word, error: true });
      parts.push({ text: (verification ? '' : '계획 ') + plan.done + '/' + plan.total + '단계 완료' });
      if (verification) parts.push(verification);
      if (run.status === 'blocked') parts.push({ text: blockedLabel(run) });
      else if (plan.issues.length) parts.push({ text: plan.issues.length + '개 확인 필요', error: count('error') > 0 });
      if (plan.waiting) parts.push({ text: plan.waiting + '개 선행 단계 대기' });
      if (run.status === 'stopped') parts.push({ text: '중단함' });
      return { text: parts.map(part => part.text).join(' · '), error: false, failed: parts.some(part => part.error), held: run.status === 'blocked' || plan.issues.length > 0, parts };
    }
    // 이 줄은 방 전체가 아니라 이번 실행이 나눈 작업만 셉니다. 작업 패널(방 전체)과 숫자가 다를 수 있어 범위를 글자로 밝힙니다.
    parts.push({ text: '이번 실행: 작업 ' + count('done') + '개 완료' });
    if (verification) parts.push(verification);
    if (count('error')) parts.push({ text: count('error') + '개 실패', error: true });
    if (run.status === 'blocked') parts.push({ text: blockedLabel(run) });
    else if (count('blocked')) parts.push({ text: count('blocked') + '개 보류' });
    if (count('unverified')) parts.push({ text: count('unverified') + '개 확인 필요' });
    if (run.status === 'stopped') parts.push({ text: '중단함' });
    return { text: parts.map(part => part.text).join(' · '), error: false, failed: parts.some(part => part.error), held: run.status === 'blocked' || count('blocked') > 0, parts };
  }
  if (verification) return { text: verification.text, error: Boolean(verification.error) };
  if (endedBadly.has(run.status) && run.id && entries.some(entry => entry?.runId === run.id
    && (entry.failure || entry.error === true || entry.interrupted === true))) {
    // 실패는 메시지 목록이 알립니다. 자동 실행이면 고른 방식만 남깁니다.
    return { text: auto ? '자동 · ' + auto : '', error: false };
  }
  const stage = stageText(run.stage, { ended: true });
  // 끝난 자동 실행은 단계 앞에 고른 방식을 붙입니다. 단계에 이미 방식 이름이 있으면('논의 정리 완료') 되풀이하지 않습니다.
  const text = !auto ? stage : stage.includes(auto) ? '자동 · ' + stage : '자동 · ' + auto + ' · ' + stage;
  return { text, error: run.status === 'partial' || run.status === 'error' };
}

// ── 실행 중 표시줄(입력창 위) ──
const restingKinds = new Set(['queued', 'done', 'failed', 'blocked', 'stopped']);
const fileKinds = new Set(['reading', 'editing']);
// 예전 호스트는 활동 대상을 이 길이에서 표시 없이 자릅니다.
const detailLimit = 80;

// 지금 다루는 파일입니다. 프로젝트 안이면 프로젝트 기준 경로로, 밖이면 이름만 돌려줍니다.
// 명령과 검색어에는 비밀 값이 섞일 수 있어 화면에 적지 않습니다.
export function activityFile({ kind, detail, detailKind = kind } = {}, workspace = '') {
  const path = String(detail || '').trim();
  if (!path || detailKind !== kind || !fileKinds.has(kind)) return '';
  const root = String(workspace || '').replace(/\/+$/u, '') + '/';
  const inside = root !== '/' && path.startsWith(root);
  if (!inside && /\s/u.test(path)) return '';
  const outside = /^(?:[\\/~]|[a-z]:)/iu.test(path);
  const shown = inside ? path.slice(root.length) : outside ? path.split(/[\\/]/u).filter(Boolean).at(-1) : path;
  return shown + (path.length === detailLimit ? '…' : '');
}

const silentTones = { delayed: 'attention', stalled: 'danger' };
// 에이전트 하나가 지금 하는 일입니다. 응답이 없으면 활동 대신 그 사실(tone)을 알리고, 얼마나 됐는지는 화면이 at으로 셉니다.
function agentDoing(agent, activity, { workspace, writing }) {
  const tone = silentTones[activity.health] || '';
  if (tone) return { agent, text: '', file: '', at: activity.updatedAt, tone };
  const started = activity.label && activity.label !== stateInfo('running').word;
  return {
    agent, text: writing ? '답을 쓰는 중' : started ? activity.label : '응답을 기다리는 중',
    file: writing ? '' : activityFile(activity, workspace), at: activity.updatedAt, tone,
  };
}

// 표시줄에 적을 내용입니다. count: 몇 번째 작업인지, title: 하는 일, note: 사용자가 할 일이나 곧 일어날 일, doings: 에이전트별 활동.
// agents는 보일 순서, writing(agent)은 답을 쓰고 있지만 아직 읽을 글이 없는지, accepted는 요청은 갔고 실행이 시작되기 전인지입니다.
export function runStrip({ run, tasks = [], agents = [], workspace = '', accepted = false, writing = () => false } = {}) {
  if (!run) return { state: 'running', count: '', title: accepted ? '실행을 시작하는 중' : '요청을 보내는 중', note: '', doings: [] };
  const requests = run.mcpPermissions || [];
  const state = runStateKey(run, { approval: requests.length > 0 });
  // 여럿이 함께 일하면 묻고 있는 작업을 먼저 말합니다.
  const task = tasks.find(item => item.id === requests[0]?.taskId) || tasks.find(item => item.status === 'running');
  const notes = {
    stopping: '하던 작업을 정리하고 있습니다.',
    approval: requests.every(item => item.capability === 'userAction') ? '위 요청을 마치면 이어서 진행합니다.' : '위 요청을 허용하거나 거절하면 이어서 진행합니다.',
  };
  const working = state === 'running' ? agents.filter(id => run.progress?.[id] && !restingKinds.has(run.progress[id].kind)) : [];
  return {
    state, count: taskCount(tasks, task), title: task?.title || runStageText(run), note: notes[state] || '',
    doings: working.map(id => agentDoing(id, run.progress[id], { workspace, writing: writing(id) })),
  };
}

// 이번 실행이 나눈 작업만 순서대로 고릅니다. 있던 작업에 이어서 지시한 실행은 빼고,
// 계획을 이어갈 때는 이전 실행에서 만든 같은 계획의 단계도 그대로 포함합니다.
export function runTasks(run, tasks = []) {
  if (!run?.taskIds?.length) return [];
  const byId = new Map(tasks.filter(Boolean).map(task => [task.id, task]));
  const selected = run.taskIds.map(id => byId.get(id));
  if (run.workflowId) return selected.filter(task => task?.workflowId === run.workflowId);
  const startedAt = run.startedAt || '';
  return selected
    .filter(task => task && (!startedAt || String(task.createdAt || '') >= startedAt));
}

// 같은 stepId를 다른 계획에서 재사용할 수 있습니다. 순서와 의존 관계는 계획 안에서만 계산합니다.
export function workflowProgress(tasks) {
  const byStep = new Map(tasks.map(task => [task.stepId, task]));
  const steps = tasks.map((task, index) => {
    const pending = (task.dependsOn || []).filter(id => byStep.get(id)?.status !== 'done');
    const waiting = pending.length > 0 && ['queued', 'stopped', 'blocked'].includes(task.status);
    const ready = task.blockedReason === 'dependency' && task.status === 'blocked' && !pending.length;
    const attention = !waiting && !ready && ['blocked', 'error', 'unverified', 'stopped'].includes(task.status);
    const state = waiting ? 'waiting' : ready ? 'ready' : task.status;
    return { task, number: index + 1, state, pending, attention };
  });
  const executing = steps.filter(step => step.state === 'running');
  const current = executing[0];
  const issues = steps.filter(step => step.attention);
  const waiting = steps.filter(step => step.state === 'waiting').length;
  const done = steps.filter(step => step.state === 'done').length;
  const focus = current || issues[0] || steps.find(step => step.state === 'ready' || step.state === 'queued');
  return { steps, executing, current, focus, issues, waiting, done, total: steps.length };
}

export function workflowGroups(tasks) {
  const groups = new Map();
  for (const task of tasks) {
    if (!task.workflowId) continue;
    if (!groups.has(task.workflowId)) groups.set(task.workflowId, []);
    groups.get(task.workflowId).push(task);
  }
  return groups;
}

export function isTaskRunning(run, task) {
  return ['running', 'stopping'].includes(run?.status) && Boolean(run.taskIds?.includes(task.id))
    && (!run.workflowId || (task.workflowId === run.workflowId && task.status === 'running'));
}

// 전체 진행입니다. 작업이 둘 이상일 때만 '작업 2/3'을 돌려줍니다.
// 가리키는 작업이 있으면 그 차례, 없으면 시작한 작업 수(처음에는 1)입니다.
export function taskCount(list = [], shown = list.find(task => task.status === 'running')) {
  if (list.length < 2) return '';
  const started = list.filter(task => task.status !== 'queued').length;
  const current = shown ? list.indexOf(shown) + 1 : Math.min(list.length, Math.max(1, started));
  return '작업 ' + current + '/' + list.length;
}

// 작업 결과 메시지의 머리줄 표시입니다: { order: '작업 1/3' | '', badge: '완료 · 15초', state }.
// entry: 공용 대화의 결과 메시지, task: 그 작업(없을 수 있음), order·total: 그 실행에서의 차례(모르면 0), duration: 걸린 시간 글자.
export function resultBadge({ entry, task, taskStatus, order = 0, total = 0, duration = '' }) {
  const effectiveStatus = isBlockedFailure(entry) ? 'blocked' : entry?.taskStatus || taskStatus || task?.status;
  const state = entry?.failure?.kind === 'stopped' || entry?.interrupted ? 'stopped'
    : entry?.error
      ? (effectiveStatus === 'unverified' ? 'unverified' : effectiveStatus === 'blocked' ? 'blocked' : 'failed')
      : effectiveStatus === 'unverified' ? 'unverified'
      : effectiveStatus === 'blocked' ? 'blocked' : 'done';
  const status = stateInfo(state).word;
  return { order: order && total > 1 ? '작업 ' + order + '/' + total : '', badge: duration ? status + ' · ' + duration : status, state };
}

// 실행 중에 보낸 추가 지시가 어디까지 갔는지 봅니다. 알려 주지 않는 호스트는 다음에 시작하는 작업에 지시를 넘기므로
// 지시보다 늦게 시작한 첫 작업이 받은 것으로 봅니다. 그런 작업 없이 실행이 끝났으면 단정하지 않습니다.
export function noteDelivery(note, room) {
  if (note.steeringState) return { state: note.steeringState, agents: note.steeredTo || [] };
  const started = task => Date.parse(task.startedAt);
  const [next] = (room.tasks || []).filter(task => task.runId === note.runId && started(task) >= Date.parse(note.at))
    .sort((a, b) => started(a) - started(b));
  if (next) return { state: 'delivered', agents: [next.agent] };
  const live = note.runId === room.run?.id && ['running', 'stopping'].includes(room.run.status);
  return { state: live ? 'queued' : '', agents: [] };
}

export function deliveryText({ state, agents }, nameOf) {
  const names = agents.map(nameOf).filter(Boolean);
  if (state === 'delivered') return names.length ? names.join(', ') + '에게 전달됨' : '전달됨';
  return { queued: '다음 단계에 전달 예정', missed: '전달하지 못함' }[state] || '';
}
