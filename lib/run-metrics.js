// 실행 기록(room.history)에서 완료율과 실패 원인을 세는 순수 함수입니다(docs/phase6-reliability.md 공용 규칙 5).
// 메시지 본문·요청문·방 이름은 결과에 넣지 않습니다. 데모 방은 세지 않습니다.

export const metricsDefaultDays = 14;
export const metricsMaxDays = 90;
export const runStatuses = ['done', 'partial', 'stopped', 'error'];
export const blockedReasons = ['permission', 'external', 'tool', 'conflict', 'other'];

const isRecord = value => Boolean(value) && typeof value === 'object' && !Array.isArray(value);
const timeOf = value => {
  const ms = typeof value === 'string' ? Date.parse(value) : NaN;
  return Number.isFinite(ms) ? ms : null;
};
const pad = number => String(number).padStart(2, '0');

// 서버 로컬 시간 기준 날짜 키(YYYY-MM-DD)입니다.
export function localDateKey(ms) {
  const date = new Date(ms);
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

export function clampDays(value) {
  const days = Number.parseInt(value, 10);
  if (!Number.isFinite(days) || days < 1) return metricsDefaultDays;
  return Math.min(days, metricsMaxDays);
}

function median(values) {
  if (!values.length) return null;
  const sorted = values.toSorted((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  const value = sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
  return Math.round(value * 10) / 10;
}

// 실행에 참여한 에이전트 id 목록입니다. 저장 형태는 { id: 상태 문구 } 객체지만 배열도 받습니다.
export function runAgents(run) {
  const value = run?.agents;
  if (Array.isArray(value)) return [...new Set(value.filter(id => typeof id === 'string' && id))];
  if (isRecord(value)) return Object.keys(value);
  return [];
}

export function runActionOf(run) {
  if (typeof run?.action === 'string' && run.action) return run.action;
  if (typeof run?.mode === 'string' && run.mode) return run.mode;
  return 'unknown';
}

function isResume(run, previous) {
  if (runActionOf(run) === 'resume') return true;
  // 진행자 판단 없이 같은 작업 대화에서 다시 실행한 경우도 같은 일을 다시 시킨 것으로 셉니다.
  if (run.action || !Array.isArray(run.taskIds) || !Array.isArray(previous.taskResults)) return false;
  const unfinished = new Set(previous.taskResults.filter(item => item?.status !== 'done').map(item => item?.id));
  return run.taskIds.some(id => unfinished.has(id));
}

// 실행 하나의 메시지 가운데 실패를 남긴 것의 failure.kind입니다. 오류인데 kind가 없으면 'unclassified', 실패 메시지가 없으면 'none'.
function failureKindOf(messages, runId) {
  if (!runId || !Array.isArray(messages)) return 'none';
  let found = 'none';
  for (const item of messages) {
    if (!isRecord(item) || item.runId !== runId) continue;
    const kind = isRecord(item.failure) && typeof item.failure.kind === 'string' && item.failure.kind ? item.failure.kind : '';
    if (kind) return kind;
    if (item.error) found = 'unclassified';
  }
  return found;
}

function reasonOf(result, task) {
  if (typeof result?.reason === 'string' && result.reason) return result.reason;
  // 실행 기록에 이유가 없을 때, 작업이 지금도 같은 막힘 상태이면 작업에 붙은 이유를 씁니다.
  if (result?.status === 'blocked' && task?.status === 'blocked' && typeof task.blockedReason === 'string' && task.blockedReason) {
    return task.blockedReason;
  }
  return 'unclassified';
}

export function computeRunMetrics(rooms, { days: rawDays, now = Date.now() } = {}) {
  const days = clampDays(rawDays ?? metricsDefaultDays);
  const nowMs = typeof now === 'number' ? now : timeOf(now instanceof Date ? now.toISOString() : now) ?? Date.now();
  const today = new Date(nowMs);
  const startMs = new Date(today.getFullYear(), today.getMonth(), today.getDate() - (days - 1)).getTime();
  const endMs = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1).getTime();

  const dayMap = new Map();
  for (let offset = 0; offset < days; offset += 1) {
    const key = localDateKey(new Date(today.getFullYear(), today.getMonth(), today.getDate() - (days - 1) + offset).getTime());
    dayMap.set(key, { date: key, runs: 0, done: 0, partial: 0, stopped: 0, error: 0 });
  }
  const causeMap = new Map();
  const actionMap = new Map();
  const agentMap = new Map();
  let retries = 0;

  const addCause = (reason, failureKind) => {
    const key = reason + '\u0000' + failureKind;
    const entry = causeMap.get(key) || { reason, failureKind, count: 0 };
    entry.count += 1;
    causeMap.set(key, entry);
  };

  for (const room of Array.isArray(rooms) ? rooms : []) {
    if (!isRecord(room) || room.demo) continue;
    const history = (Array.isArray(room.history) ? room.history : [])
      .filter(run => isRecord(run) && runStatuses.includes(run.status) && timeOf(run.startedAt || run.endedAt) !== null)
      .toSorted((a, b) => timeOf(a.startedAt || a.endedAt) - timeOf(b.startedAt || b.endedAt));
    const tasks = new Map((Array.isArray(room.tasks) ? room.tasks : []).filter(isRecord).map(task => [task.id, task]));
    const roomMessages = Array.isArray(room.messages) ? room.messages : [];

    history.forEach((run, index) => {
      const at = timeOf(run.startedAt || run.endedAt);
      if (at < startMs || at >= endMs) return;
      const day = dayMap.get(localDateKey(at));
      if (!day) return;
      day.runs += 1;
      day[run.status] += 1;

      const action = runActionOf(run);
      const actionEntry = actionMap.get(action) || { action, runs: 0, done: 0, minutes: [] };
      actionEntry.runs += 1;
      if (run.status === 'done') actionEntry.done += 1;
      const ended = timeOf(run.endedAt);
      const started = timeOf(run.startedAt);
      if (ended !== null && started !== null && ended >= started) actionEntry.minutes.push((ended - started) / 60000);
      actionMap.set(action, actionEntry);

      for (const agent of runAgents(run)) {
        const entry = agentMap.get(agent) || { agent, runs: 0, tasks: {} };
        entry.runs += 1;
        agentMap.set(agent, entry);
      }

      const results = (Array.isArray(run.taskResults) ? run.taskResults : []).filter(isRecord);
      for (const result of results) {
        const task = tasks.get(result.id);
        const status = typeof result.status === 'string' && result.status ? result.status : 'unknown';
        if (task && typeof task.agent === 'string' && task.agent) {
          const entry = agentMap.get(task.agent) || { agent: task.agent, runs: 0, tasks: {} };
          entry.tasks[status] = (entry.tasks[status] || 0) + 1;
          agentMap.set(task.agent, entry);
        }
        if (status === 'done') continue;
        const kind = failureKindOf(task?.messages, run.id);
        addCause(reasonOf(result, task), kind === 'none' ? failureKindOf(roomMessages, run.id) : kind);
      }
      // 작업을 만들지 않은 실행(공용 채팅 응답 등)이 끝나지 못하면 실행 하나를 한 건으로 셉니다.
      if (!results.length && run.status !== 'done') addCause('unclassified', failureKindOf(roomMessages, run.id));

      const previous = history[index - 1];
      if (previous && previous.status !== 'done' && isResume(run, previous)) retries += 1;
    });
  }

  const byDay = [...dayMap.values()];
  const totals = byDay.reduce((sum, day) => {
    for (const key of ['runs', ...runStatuses]) sum[key] += day[key];
    return sum;
  }, { runs: 0, done: 0, partial: 0, stopped: 0, error: 0 });
  totals.completionRate = totals.runs ? Math.round((totals.done / totals.runs) * 1000) / 1000 : null;

  return {
    days,
    from: localDateKey(startMs),
    to: localDateKey(nowMs),
    totals,
    byDay,
    causes: [...causeMap.values()].toSorted((a, b) => b.count - a.count || a.reason.localeCompare(b.reason) || a.failureKind.localeCompare(b.failureKind)),
    byAction: [...actionMap.values()]
      .map(({ minutes, ...entry }) => ({ ...entry, medianMinutes: median(minutes) }))
      .toSorted((a, b) => b.runs - a.runs || a.action.localeCompare(b.action)),
    byAgent: [...agentMap.values()].toSorted((a, b) => b.runs - a.runs || a.agent.localeCompare(b.agent)),
    retries,
  };
}
