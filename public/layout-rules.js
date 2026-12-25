// 화면 배치에서 쓰는 순수 규칙입니다. DOM 없이 쓰며 브라우저(app.js)와 테스트가 함께 씁니다.
import { isBlockedFailure } from './ui-format.js';
import { isCheck, runStageText, runStateKey, stateInfo } from './run-state.js';

// 입력란이 늘어날 수 있는 최대 줄 수입니다. 넘으면 입력란 안에서 스크롤합니다.
export const draftMaxRows = 8;

// 세션 목록은 포인터나 초점이 떠난 뒤 이만큼(ms) 지나서 줄의 자리를 바꿉니다. 누르려던 줄이 손끝에서 달아나지 않게 합니다.
export const reorderAfter = 300;
// 포인터가 목록 위에 그냥 놓여 있으면 이만큼(ms) 지나서 목록을 쓰지 않는 것으로 봅니다. 줄을 누른 손은 그 자리에 오래 남습니다.
export const pointerRest = 3000;

// 누른 세션의 대화가 이만큼(ms) 안에 오면 한 번에 바꿉니다. 더 걸리면 목록의 줄과 이름, 입력란이 먼저 따라갑니다.
export const followAfter = 60;
// 이만큼(ms) 지나도 오지 않으면 앞 대화를 가리고 불러오는 중이라고 알립니다. 그 전에는 앞 대화를 그대로 두어 빈 화면이 끼지 않습니다.
export const busyAfter = 300;
// 이만큼(ms) 지나도 불러오는 중이면 평소보다 오래 걸린다고 덧붙입니다.
export const slowAfter = 8000;
// 호스트에 이만큼(ms) 닿지 못하면 연결이 끊긴 것으로 봅니다. 느린 답은 더 기다립니다(api-client.js의 watchTimes).
export const offlineAfter = 3000;

// 작업 패널의 폭(px)입니다. 대화에는 늘 chatMin이 남고, 끌어서 정하는 폭과 변경 보기의 기본 폭은 panelMax까지입니다.
// 변경 보기의 칸이 filesBeside 이상이면 파일 목록을 왼쪽 열로 두고, 창이 changesNarrow 이하이면 목록을 한 줄로 접고 긴 줄을 바꿉니다.
// 칸이 shortBar보다 좁으면 머리 줄의 버튼을 휴대폰처럼 짧게 적습니다.
// styles.css에 같은 값이 있습니다(test/layout-rules.test.js가 맞춰 봅니다).
export const panelWidths = { chatMin: 560, panelMax: 860, filesBeside: 820, changesNarrow: 640, shortBar: 440 };
// 창의 높이가 이만큼(px) 이하이면 낮은 창입니다. 눕힌 휴대폰과 키보드가 올라온 창이고, 대화와 입력란만 남깁니다. styles.css에 같은 값이 있습니다.
export const lowHeight = 480;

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

// 끝낸 수입니다. 지금 하는 차례를 적는 '작업 2/3'(taskCount)과 헷갈리지 않게 말을 붙입니다.
export const doneText = (done, total) => '끝낸 작업 ' + done + '/' + total;

// 입력창 아래 상태 줄의 조각입니다. 상단 바·사이드바·결과 카드와 같은 말에, 작업이 둘 이상이면 끝낸 수를 붙입니다.
export function stateLine(key, tasks = []) {
  const { word, tone } = stateInfo(key);
  const parts = [{ text: word, error: tone === 'danger' }];
  if (tasks.length > 1) parts.push({ text: doneText(tasks.filter(task => task?.status === 'done').length, tasks.length) });
  return parts;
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

// 호스트가 무엇을 하는지는 알리지 않고 진행 중이라고만 한 활동입니다.
const saysNothing = ({ label }) => !label || label === stateInfo('running').word;

// 글이 호스트가 알린 활동보다 나중에 늘었는지 봅니다. 글에는 시각이 없어, 볼 때마다 지난번(last)과 견줍니다.
// at은 글이 마지막으로 바뀐 때이고, 그 뒤에 다른 일을 시작했으면 비어 있습니다.
// 처음 보는 답은 언제 늘었는지 모르므로 호스트가 아는 시각(updatedAt)을 씁니다.
export function followReply(last, entry, activity = {}, now = new Date()) {
  const text = entry.text || '';
  const host = JSON.stringify([activity.kind, activity.label, entry.trace?.length, entry.trace?.at(-1)?.at]);
  const same = host === last?.host;
  if (text !== (last?.text || '') && (same || saysNothing(activity))) return { host, text, at: (!last && activity.updatedAt) || now.toISOString() };
  return { host, text, at: same ? last.at : '' };
}

// 이런 소식은 지나간 일입니다. 도구 하나가 실패하거나 앞 작업이 보류돼도, 쓰고 있는 답이 있으면 에이전트는 이어서 일합니다.
const passingKinds = new Set(['failed', 'blocked', 'approval']);
// 에이전트가 지금 하는 일입니다. 호스트는 마지막 소식만 알리므로 쓰고 있는 답(reply: { trace, writing, at })을 함께 봅니다.
export function currentActivity(activity, reply) {
  if (!activity || !reply) return activity;
  if (reply.writing || activity.kind === 'replying') return { ...activity, kind: 'replying', label: '답을 쓰는 중', updatedAt: reply.at || activity.updatedAt };
  if (!passingKinds.has(activity.kind)) return activity;
  const { kind = 'working', label, detail } = reply.trace.findLast(step => !passingKinds.has(step.kind)) || {};
  return { ...activity, kind, label, detail, detailKind: kind };
}

// 표시줄에 적을 에이전트 한 줄입니다. 쉬고 있으면 null이고, 응답이 없으면(health) 활동 대신 그 사실을 목록과 같은 주의색(tone)으로 알립니다. 얼마나 됐는지는 화면이 at으로 셉니다.
// 계속 응답이 없을 때 호스트가 이 작업을 멈추기로 한 시각이 있으면 until입니다.
function agentDoing(agent, activity, workspace) {
  if (!activity || restingKinds.has(activity.kind)) return null;
  const { health } = activity;
  const tone = '';
  if (['delayed', 'stalled'].includes(health)) return { agent, text: '', file: '', at: activity.updatedAt, tone: stateInfo('silent').tone, health, until: activity.endsAt || '' };
  // 아직 아무것도 오지 않았으면 언제부터 기다렸는지 알 수 없습니다.
  if (saysNothing(activity)) return { agent, text: '응답을 기다리는 중', file: '', at: '', tone };
  return { agent, text: activity.label, file: activityFile(activity, workspace), at: activity.updatedAt, tone };
}

// 표시줄에 적을 내용입니다. count: 몇 번째 작업인지, title: 하는 일, note: 사용자가 할 일이나 곧 일어날 일, doings: 에이전트별 활동.
// agents는 보일 순서, reply(agent)는 지금 쓰고 있는 답, accepted는 요청은 갔고 실행이 시작되기 전인지입니다.
// 같은 폴더를 고치는 다른 세션(run.waitingFor)을 기다리는 동안 그 이름 뒤에 붙는 말입니다.
const afterWaiting = { queued: '작업이 끝나면 시작합니다.', mergeWait: '작업이 끝나면 변경을 합칩니다.' };

export function runStrip({ run, tasks = [], agents = [], workspace = '', accepted = false, reply = () => undefined } = {}) {
  if (!run) return { state: 'running', count: '', title: accepted ? '실행을 시작하는 중' : '요청을 보내는 중', note: '', doings: [] };
  const requests = run.mcpPermissions || [];
  const state = runStateKey(run, { approval: requests.length > 0 });
  // 여럿이 함께 일하면 묻고 있는 작업을 먼저 말합니다.
  const task = tasks.find(item => item.id === requests[0]?.taskId) || tasks.find(item => item.status === 'running');
  const notes = {
    stopping: '하던 작업을 정리하고 있습니다.',
    approval: requests.every(item => item.capability === 'userAction') ? '위 요청을 마치면 이어서 진행합니다.' : '위 요청을 허용하거나 거절하면 이어서 진행합니다.',
  };
  const waitsFor = !notes[state] && afterWaiting[run.stage] && run.waitingFor?.name || '';
  // 수정 전후에 프로젝트 검사를 돌리는 동안에는 다음 에이전트가 아직 시작하지 않았습니다.
  const measuring = state === 'running' && isCheck(run.stage);
  const doing = id => agentDoing(id, currentActivity(run.progress?.[id], reply(id)), workspace);
  const doings = state === 'running' && !waitsFor && !measuring ? agents.map(doing).filter(Boolean) : [];
  return {
    // 목록처럼 하나라도 응답이 끊겼으면 그것이 소식입니다.
    state: doings.some(({ health }) => health) ? 'silent' : state, count: taskCount(tasks, task), title: !measuring && task?.title || runStageText(run), waitsFor, note: waitsFor ? afterWaiting[run.stage] : notes[state] || '',
    doings,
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

// 아직 시작하지 않은 작업의 상태 말입니다.
export const stepWaits = { waiting: '앞 작업을 기다림', ready: '이어갈 수 있음' };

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

// 작업 결과 메시지의 머리줄 표시입니다: { order: '작업 1/3' | '', badge: '작업 끝남 · 15초', state }.
// entry: 공용 대화의 결과 메시지, task: 그 작업(없을 수 있음), order·total: 그 실행에서의 차례(모르면 0), duration: 걸린 시간 글자.
export function resultBadge({ entry, task, taskStatus, order = 0, total = 0, duration = '' }) {
  const effectiveStatus = isBlockedFailure(entry) ? 'blocked' : entry?.taskStatus || taskStatus || task?.status;
  const state = entry?.failure?.kind === 'stopped' || entry?.interrupted ? 'stopped'
    : entry?.error
      ? (effectiveStatus === 'unverified' ? 'unverified' : effectiveStatus === 'blocked' ? 'blocked' : 'failed')
      : effectiveStatus === 'unverified' ? 'unverified'
      : effectiveStatus === 'blocked' ? 'blocked' : 'step_done';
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

// 승인 카드가 바뀐 뒤 답하는 버튼이 쉬는 시간(ms)입니다. 두 번 누른 손이 그 자리에 새로 온 명령까지 답하지 않게 합니다.
// 쉬는 버튼을 누르면 이만큼 다시 쉽니다. 이어 누르던 손이 한 번은 멈춰야 다음 명령에 답할 수 있습니다. 카드가 바뀐 때부터 answerRestLimit을 넘기지는 않습니다.
export const answerRestTime = 700;
export const answerRestLimit = 2000;

// 자리(area)마다 지금 묻는 것을 기억해, 버튼이 앞으로 얼마나 더 쉬어야 하는지 알려 줍니다.
// 묻는 것이 그대로면 카드를 다시 그려도 처음부터 다시 쉬지 않습니다. again은 쉬는 버튼을 눌렀을 때 부릅니다.
export function answerRest(now = () => performance.now()) {
  const asked = new WeakMap();
  const left = area => Math.max(0, asked.get(area).until - now());
  function ask(area, requests) {
    const what = JSON.stringify(requests.map(request => [request.id, request.tool, request.command, request.access]));
    if (asked.get(area)?.what !== what) asked.set(area, { what, until: now() + answerRestTime, end: now() + answerRestLimit });
    return left(area);
  }
  function again(area) {
    const span = asked.get(area);
    if (left(area)) span.until = Math.max(span.until, Math.min(now() + answerRestTime, span.end));
  }
  return { ask, again, left };
}
