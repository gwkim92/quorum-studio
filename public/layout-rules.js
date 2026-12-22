// 화면 배치에서 쓰는 순수 규칙입니다. DOM 없이 쓰며 브라우저(app.js)와 테스트가 함께 씁니다.
import { blockedLabel, isBlockedFailure } from './ui-format.js';
import { runStateKey, stageText, stateInfo } from './run-state.js';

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

// 접힌 상태 보드에 시킨 일과 함께 보일 급한 항목입니다. 우선순위는 막힌 것 > 다음 할 일이고,
// 시킨 일이 없을 때만 마지막으로 끝난 것을 보입니다. 없으면 null입니다.
// 620px 이하에서는 급한 항목(kind가 is-blocked·is-next)이 있으면 그것만, 없으면 시킨 일만 한 줄 전체 폭으로 보입니다.
export function briefUrgent(brief) {
  if (!brief) return null;
  if (brief.blocked?.length) return { label: '막힌 것', text: brief.blocked[0], kind: 'is-blocked' };
  if (brief.next?.length) return { label: '다음 할 일', text: brief.next[0], kind: 'is-next' };
  if (!brief.goal && brief.done?.length) return { label: '끝난 것', text: brief.done.at(-1), kind: 'is-done' };
  return null;
}

// 접힌 보드의 '막힌 것' 문구(4차 B)입니다. 같은 화면의 메시지 실패 안내와 같은 문장이면 '코덱 응답 실패'처럼 짧은 요약만 남깁니다.
// failures: [{ name, notice }] — 실패 안내가 보이는 메시지의 참여자 이름과 안내 문장입니다.
// 서버가 남기는 '응답 실패 · 이름: 원인'·'요청 실패 · 원인'과 모델이 쓴 '이름: 원인'을 봅니다. 서버는 오류의 첫 줄만
// 빈칸을 줄여 200자까지 남기므로(lib/room-brief.js failureLine) 안내도 첫 줄을 같은 방식으로 견주고, 잘린 문장(…)은 앞부분으로 견줍니다.
// 돌려주는 short가 false면 text는 원문 그대로입니다. 펼친 보드에는 원문을 둡니다.
const squash = value => String(value || '').replace(/\s+/gu, ' ').trim();
export function briefBlockedText(line, failures = []) {
  const text = squash(line);
  const keep = { text, short: false };
  const rest = text.replace(/^(?:응답 실패|요청 실패) · /u, '');
  const match = rest.match(/^(?:([^\s:·][^:·]{0,19}): )?(.+)$/u);
  if (!match) return keep;
  const [, name = '', cause] = match;
  const same = (notice, value) => notice === value || Boolean(value.endsWith('…') && notice.startsWith(value.slice(0, -1).trimEnd()));
  let who = '';
  const failure = failures.find(item => {
    const notice = squash(String(item?.notice || '').split('\n').find(part => part.trim()) || '');
    if (!notice) return false;
    // 안내 문장 자체에 ':'가 있으면 '이름: 원인'으로 나누지 않은 전체와도 견줍니다.
    if (same(notice, rest)) return Boolean((who = item.name));
    return Boolean(name && item.name === name && same(notice, cause) && (who = name));
  });
  return failure && who ? { text: who + ' 응답 실패', short: true } : keep;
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

// 입력 영역 아래 상태 줄에 보일 실행 단계입니다. 진행 중이면 비웁니다(진행 상황은 다른 곳에서 보입니다).
// 실패·일부 실패·중단으로 끝난 실행은 대화에 그 실행의 실패 안내(실패한 응답·중단된 응답·오류 알림)가 이미 있으면
// 같은 내용을 다시 적지 않으려고 비웁니다. 대화에서 찾지 못하면 지금처럼 단계를 보입니다.
// 돌려주는 error는 상태 줄을 빨간색으로 보일지입니다.
const endedBadly = new Set(['partial', 'error', 'stopped']);
// 자동 방식으로 보낸 실행이 실제로 고른 방식입니다(상태 줄: '자동 · 협업으로 진행 중').
const autoModes = { discuss: ['논의', '논의로'], consensus: ['정족수 합의', '정족수 합의로'], plan: ['계획', '계획으로'], work: ['작업', '작업으로'], team: ['협업', '협업으로'] };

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

// tasks: 이번 실행이 나눈 과제(runTasks). 있으면 끝난 뒤의 단계 대신 '과제 3개 완료'처럼 대상을 적습니다.
// 과제 요약은 parts(조각 목록, 실패 조각은 error)로도 돌려주어 화면이 실패 부분만 위험 색으로 칠합니다.
export function composeStage({ run, entries = [], busy = false, tasks = [], plan = false } = {}) {
  const auto = run?.requestedMode === 'auto' ? autoModes[run.mode] : undefined;
  if (busy) {
    // 진행 중에는 단계 대신 자동이 고른 방식만 알립니다. 보내는 중(아직 새 실행이 오기 전)에는 이전 실행을 쓰지 않습니다.
    // 진행자가 아직 할 일을 정하는 중이면(mode 'auto') 판단 중임을 알립니다.
    const live = ['running', 'stopping'].includes(run?.status);
    if (run?.status === 'running' && tasks.some(task => task?.phase === 'verify' && task.status === 'running')) {
      return { text: '결과 검증 중', error: false };
    }
    if (live && run.requestedMode === 'auto' && run.mode === 'auto') return { text: '자동 · 진행자가 판단 중', error: false };
    return auto && live ? { text: '자동 · ' + auto[1] + ' 진행 중', error: false } : { text: '', error: false };
  }
  const key = runStateKey(run, { plan });
  if (run?.outcome || key === 'reply' || key === 'plan') return stateStage(key, tasks);
  if (run?.status === 'blocked' && !tasks.length) return { text: blockedLabel(run), error: false, held: true };
  if (!run?.stage && run?.status !== 'blocked') return { text: '', error: false };
  const verification = verificationPart(run, tasks);
  // 과제를 나눈 실행은 성공·실패·중단 모두 같은 자리에 요약을 남깁니다('과제 2개 완료 · 1개 실패', '과제 0개 완료 · 중단함').
  // 실패가 대화에 이미 보인다고 비우던 아래 규칙은 과제가 없는 실행에만 씁니다.
  if (tasks.length) {
    const count = status => tasks.filter(task => task?.status === status).length;
    const parts = [];
    if (auto && !verification) parts.push({ text: '자동 · ' + auto[0] });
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
    return { text: auto ? '자동 · ' + auto[0] : '', error: false };
  }
  const stage = stageText(run.stage, { ended: true });
  // 끝난 자동 실행은 단계 앞에 고른 방식을 붙입니다. 단계에 이미 방식 이름이 있으면('논의 정리 완료') 되풀이하지 않습니다.
  const text = !auto ? stage : stage.includes(auto[0]) ? '자동 · ' + stage : '자동 · ' + auto[0] + ' · ' + stage;
  return { text, error: run.status === 'partial' || run.status === 'error' };
}

// ── 진행 중 과제 표시(상태 상자의 줄과 대화의 과제 카드) ──
// 상태 상자 머리줄의 단계입니다. 서버 단계 글자의 '하위 세션'은 화면에 없는 말이라, 화면에 보이는 대상으로 바꿔 보입니다
// (서버 글자와 작업 탭 등 다른 화면은 그대로입니다).
const stageWords = {
  '하위 세션 준비 중': '작업 준비 중',
  '하위 세션에서 작업 중': '나눠서 작업 중',
  '하위 세션 응답 중': '작업 대화에서 답하는 중',
};
export function liveStageText(stage) {
  return stageWords[stage] || stageText(stage);
}

// 서버의 run.progress[agent]에는 마지막 도구 대상(detail, detailKind)이 실립니다. 아래 함수는 그 값을 화면 글자로 바꿉니다.
// 파일 경로·명령은 화면에서 textContent로만 넣습니다(HTML로 해석하지 않습니다).

// 끝난 활동입니다. 이 활동에는 대상을 붙이지 않습니다.
const endedKinds = new Set(['done', 'failed', 'blocked', 'stopped']);
// 대상이 파일 경로인 활동입니다. 화면에는 파일 이름만 보이고 전체 경로는 title로 봅니다.
const fileKinds = new Set(['reading', 'editing']);
// 지금 활동이 대상과 다른 활동으로 바뀌었을 때(예: 파일 수정 뒤 생각 중) 대상 뒤에 붙이는 말입니다.
const afterWords = {
  reading: '확인 후', editing: '수정 후', executing: '실행 후', searching: '검색 후',
  tool: '사용 후', computer: '사용 후', capture: '캡처 후', delegate: '맡긴 뒤',
};

// 서버는 활동 대상을 80자에서 표시 없이 자릅니다(lib/collaboration.js addTrace). 80자를 꽉 채운 값은 잘린 것으로 보고 끝에 '…'를 붙입니다.
const detailLimit = 80;

// 활동 대상(파일 경로·명령·검색어)을 화면용 짧은 글자와 전체 글자(title)로 나눕니다. 없으면 null입니다.
export function activityTarget(detail, kind) {
  const raw = String(detail || '');
  const cut = raw.length >= detailLimit;
  const full = raw.replace(/\s+/gu, ' ').trim() + (cut ? '…' : '');
  if (!full) return null;
  if (fileKinds.has(kind) && !full.includes(' ')) {
    const name = full.replace(/[\\/]+$/u, '').split(/[\\/]/u).pop();
    if (name) return { text: name, title: full };
  }
  return { text: full, title: full };
}

// 지금 하는 일: { label: '파일 수정 중', target: { text, title } | null, after: '' | '수정 후' }.
// 활동이 대상의 활동과 같으면 '파일 수정 중 page.tsx', 다르면 'page.tsx 수정 후 생각 중'으로 씁니다
// (좁은 화면에서 뒤쪽이 잘려도 대상이 먼저 보이게 대상을 앞에 둡니다).
export function activityParts(progress) {
  if (!progress?.label) return null;
  const parts = { label: progress.label, target: null, after: '' };
  if (endedKinds.has(progress.kind) || progress.kind === 'queued') return parts;
  const target = activityTarget(progress.detail, progress.detailKind);
  if (!target) return parts;
  parts.target = target;
  if (progress.detailKind !== progress.kind) parts.after = afterWords[progress.detailKind] || '사용 후';
  return parts;
}

// 화면 읽기 프로그램과 테스트에서 쓰는 한 줄 글자입니다.
export function activityText(parts) {
  if (!parts) return '';
  if (!parts.target) return parts.label;
  return parts.after ? parts.target.text + ' ' + parts.after + ' ' + parts.label : parts.label + ' ' + parts.target.text;
}

// 이번 실행이 나눈 과제만 순서대로 고릅니다. 하위 세션에 이어서 지시한 실행(이미 있던 과제)은 빼고,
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

// 과제의 화면 상태입니다. 실행이 끝났는데 시작하지 못한 과제(대기 중이거나 시도 없이 중단됨)는 'skipped'입니다.
export function taskState(task, live = true) {
  const status = task?.status;
  if (status === 'queued') return live ? 'queued' : 'skipped';
  if (status === 'stopped' && !task.attempts) return 'skipped';
  if (status === 'running') return live ? 'running' : 'stopped';
  if (status === 'error') return 'failed';
  return ['done', 'stopped', 'unverified', 'blocked'].includes(status) ? status : 'queued';
}

export const taskStateLabels = Object.freeze({
  queued: '대기', running: '진행 중', done: '완료', failed: '실패', blocked: '보류 · 확인 필요', unverified: '확인 필요', stopped: '중단됨', skipped: '시작 전 중단',
});

// 머리줄의 전체 진행입니다. 과제가 둘 이상일 때만 '과제 2/3'을 돌려줍니다.
// 도는 과제가 있으면 그 차례, 없으면 시작한 과제 수(처음에는 1)입니다.
export function taskCount(list = []) {
  if (list.length < 2) return '';
  const running = list.findIndex(task => task.status === 'running');
  const started = list.filter(task => task.status !== 'queued').length;
  const current = running >= 0 ? running + 1 : Math.min(list.length, Math.max(1, started));
  return '과제 ' + current + '/' + list.length;
}

// 대기 과제의 차례입니다. 바로 다음 과제는 '다음 차례', 그 뒤는 머리줄 '과제 3/3'과 같은 번호로 '3번째 차례'입니다.
export function taskTurnText(order, next = false) {
  return next ? '다음 차례' : order + '번째 차례';
}

// 끝난 과제의 상태와 걸린 시간입니다: '15초 만에 완료'. 시간을 모르면 상태만 씁니다.
const finishedWords = { done: '완료', failed: '실패', blocked: '보류 · 확인 필요', stopped: '중단', unverified: '끝남 · 확인 필요' };
export function finishedText(state, duration = '') {
  return duration && finishedWords[state] ? duration + ' 만에 ' + finishedWords[state] : taskStateLabels[state] || '';
}

// 상태 상자의 과제 한 줄입니다. 가운데 칸은 [제목] · [지금 하는 일 또는 상태(끝난 과제는 '15초 만에 완료')],
// 오른쪽 칸은 진행 중일 때의 마지막 활동 시각뿐입니다.
// order: 1부터 센 과제 차례, next: 대기 과제 중 맨 앞인지, progress: 그 담당자의 run.progress(이 과제의 것일 때만 씁니다),
// duration: 끝난 과제의 걸린 시간 글자.
export function taskRow({ task, order, next = false, progress, live = true, duration = '' }) {
  const state = taskState(task, live);
  const row = { title: String(task?.title || ''), state, status: taskStateLabels[state], activity: null, note: '', signal: false };
  if (state === 'running') {
    const own = progress && progress.taskId === task.id ? progress : null;
    row.activity = activityParts(own) || { label: taskStateLabels.running, target: null, after: '' };
    row.signal = Boolean(own);
  } else if (state === 'queued') row.status = taskTurnText(order, next);
  else if (state !== 'skipped') row.status = finishedText(state, duration);
  return row;
}

// 상태 상자에 보일 과제 줄입니다. max를 넘으면 끝난 과제부터(앞에서부터) 빼고, 그래도 넘으면 뒤쪽 대기 과제를 뺍니다.
// 돌려주는 hidden은 뺀 과제 수입니다.
export function visibleTaskRows(states = [], max = 4) {
  const keep = states.map((_, index) => index);
  const finished = new Set(['done', 'failed', 'blocked', 'unverified', 'stopped', 'skipped']);
  while (keep.length > max) {
    const at = keep.findIndex(index => finished.has(states[index]));
    keep.splice(at >= 0 ? at : keep.length - 1, 1);
  }
  return { indexes: keep, hidden: states.length - keep.length };
}

// 담당자가 쓰고 있는 글입니다. 빈칸을 한 칸으로 줄이고, 아주 길면 끝쪽 max자만(단어 경계에서) 남깁니다.
// 화면에서 몇 줄에 들어갈지는 폭을 재는 fitTail이 정합니다.
export function previewText(text, max = 600) {
  const flat = String(text || '').replace(/\s+/gu, ' ').trim();
  if (flat.length <= max) return flat;
  const tail = flat.slice(flat.length - max);
  const space = tail.indexOf(' ');
  return space > 0 && space < tail.length - 1 ? tail.slice(space + 1) : tail;
}

// 글의 끝부분 중 정해진 칸에 들어가는 가장 긴 부분입니다. fits(글자)가 칸에 들어가는지 알려 줍니다(화면은 폭을 잽니다).
// 다 들어가면 그대로, 넘치면 앞을 단어 경계에서 자르고 '…'를 붙입니다. 마지막 단어 하나도 안 들어가면 그 단어를 글자 단위로 자릅니다.
export function fitTail(text, fits) {
  const flat = String(text || '');
  if (!flat || fits(flat)) return flat;
  const words = flat.split(' ');
  // tailFrom(i): i번째 단어부터의 끝부분입니다. i가 클수록 짧습니다.
  const tailFrom = index => '…' + words.slice(index).join(' ');
  let low = 1;
  let high = words.length - 1;
  let best = -1;
  while (low <= high) {
    const middle = (low + high) >> 1;
    if (fits(tailFrom(middle))) {
      best = middle;
      high = middle - 1;
    } else low = middle + 1;
  }
  if (best >= 0) return tailFrom(best);
  const last = words.at(-1);
  let from = 1;
  let to = last.length - 1;
  let cut = last.length - 1;
  while (from <= to) {
    const middle = (from + to) >> 1;
    if (fits('…' + last.slice(middle))) {
      cut = middle;
      to = middle - 1;
    } else from = middle + 1;
  }
  return '…' + last.slice(cut);
}

// 진행 중인 과제의 결과 메시지 머리줄 표시입니다: { order: '과제 1/3' | '', badge: '완료 · 15초', state }.
// entry: 공용 대화의 결과 메시지, task: 그 과제(없을 수 있음), order·total: 그 실행에서의 과제 차례(모르면 0), duration: 걸린 시간 글자.
export function resultBadge({ entry, task, taskStatus, order = 0, total = 0, duration = '' }) {
  const effectiveStatus = isBlockedFailure(entry) ? 'blocked' : entry?.taskStatus || taskStatus || task?.status;
  const state = entry?.failure?.kind === 'stopped' || entry?.interrupted ? 'stopped'
    : entry?.error
      ? (effectiveStatus === 'unverified' ? 'unverified' : effectiveStatus === 'blocked' ? 'blocked' : 'failed')
      : effectiveStatus === 'unverified' ? 'unverified'
      : effectiveStatus === 'blocked' ? 'blocked' : 'done';
  const status = { stopped: '중단', unverified: '확인 필요', blocked: '보류 · 확인 필요', failed: '실패', done: '완료' }[state];
  // state는 배지 모양(완료 체크·실패 ×·중단 네모)을 고르는 데 씁니다.
  return { order: order && total > 1 ? '과제 ' + order + '/' + total : '', badge: duration ? status + ' · ' + duration : status, state };
}

// 대화의 진행 중 과제 카드입니다. 결과 메시지가 이미 올라왔으면 카드는 없고(null) 그 자리를 결과 메시지가 대신합니다.
// entry: 이 실행에서 그 과제의 담당 턴 메시지(진행 중이면 pending), resulted: 공용 대화에 결과 메시지가 있는지.
export function taskCard({ task, order, total, next = false, live = true, progress, entry, resulted = false, traceLines = 4 }) {
  if (!task || resulted) return null;
  const state = taskState(task, live);
  const card = {
    state, title: String(task.title || ''), order: total > 1 ? order + '/' + total : '',
    badge: taskStateLabels[state], trace: [], preview: '', active: state === 'running',
    // 시작하지 않은 과제의 하위 세션은 비어 있으므로 스플릿 보기를 두지 않습니다.
    openable: state !== 'queued' && state !== 'skipped',
  };
  if (state === 'queued') card.badge = '대기 · ' + taskTurnText(order, next);
  if (state === 'running') {
    const own = progress && progress.taskId === task.id ? progress : null;
    card.badge = own?.label && !endedKinds.has(own.kind) && own.kind !== 'queued' ? own.label : taskStateLabels.running;
  }
  const trace = Array.isArray(entry?.trace) ? entry.trace : [];
  // 지난 활동은 '파일 수정'처럼 '중' 없이 씁니다(provider마다 '파일 수정 중'·'파일 수정'으로 달라서 맞춥니다). 지금 하는 일은 배지 하나로만 보입니다.
  card.trace = trace.slice(-traceLines).map(item => ({
    label: String(item?.label || '').replace(/\s*중$/u, ''),
    target: activityTarget(item?.detail, item?.kind),
    at: String(item?.at || ''),
  })).filter(item => item.label);
  if (state === 'running' || state === 'stopped' || state === 'failed') card.preview = previewText(entry?.text);
  return card;
}

export function executionHealth(run) {
  if (!run || run.status !== 'running') return [];
  const permissions = run.mcpPermissions || [];
  const agents = new Set([...Object.keys(run.progress || {}), ...permissions.map(item => item.agent)]);
  const signals = [];
  for (const agent of agents) {
    const card = permissions.find(item => item.agent === agent);
    const activity = run.progress?.[agent];
    if (card) {
      signals.push({ agent, state: 'approval', at: card.requestedAt,
        label: card.capability === 'userAction' ? '사용자 확인 대기' : '권한 승인 대기', hint: '요청 카드를 확인하세요.' });
      continue;
    }
    if (!activity || ['done', 'blocked', 'failed', 'stopped', 'queued'].includes(activity.kind)) continue;
    const base = { agent, at: activity.updatedAt, hint: activity.label || '' };
    if (activity.health === 'stalled') {
      signals.push({ ...base, state: 'stalled', label: '장시간 무응답', hint: '마지막 작업을 확인하세요. 중단하면 완료한 단계는 유지됩니다.' });
    } else if (activity.health === 'delayed') {
      signals.push({ ...base, state: 'delayed', label: '응답 지연' });
    } else if (['connecting', 'preparing', 'waiting', 'retrying'].includes(activity.kind)) {
      signals.push({ ...base, state: 'waiting', label: activity.kind === 'retrying' ? '재연결 중' : '응답 대기' });
    } else {
      signals.push({ ...base, state: 'active', label: '작업 중' });
    }
  }
  return signals;
}
