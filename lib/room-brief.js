// 방 상태 보드(room.brief)와 사이드바 주의 표시(attention)를 만드는 순수 함수 모음입니다.
// 저장 형식: { goal, done[], next[], blocked[], updatedAt, runId } — 모두 선택 항목입니다.

export const briefTag = 'HABLYU_BRIEF';
const textLimit = 200;
const listLimit = 5;
// 서버가 추정하는 goal 후보의 최소 글자 수(멘션 제외). "너가 연결해" 같은 짧은 말이 시킨 일로 굳지 않게 합니다.
export const goalMinLength = 12;
const errorTaskStatuses = new Set(['error']);
const reviewTaskStatuses = new Set(['unverified', 'blocked']);
const autoBlocked = /^(?:응답 실패|요청 실패|중단됨|보류) · /u;
const isRecord = value => Boolean(value) && typeof value === 'object' && !Array.isArray(value);

// 세 공급자에 같은 모양으로 넘깁니다. 코덱의 엄격한 구조화 출력은 모든 속성이 required여야 하므로
// 네 항목을 모두 required로 두고, 비어 있으면 빈 문자열·빈 배열로 받습니다.
export const briefSchema = {
  type: 'object', additionalProperties: false, required: ['goal', 'done', 'next', 'blocked'],
  properties: {
    goal: { type: 'string' },
    done: { type: 'array', items: { type: 'string' } },
    next: { type: 'array', items: { type: 'string' } },
    blocked: { type: 'array', items: { type: 'string' } },
  },
};

export function withBrief(schema) {
  return {
    ...schema,
    required: [...schema.required, 'brief'],
    properties: { ...schema.properties, brief: briefSchema },
  };
}

export function briefLine(value) {
  if (typeof value !== 'string') return '';
  const text = value.replace(/\s+/gu, ' ').trim();
  return text.length > textLimit ? text.slice(0, textLimit - 1) + '…' : text;
}

function briefList(value) {
  if (!Array.isArray(value)) return undefined;
  return [...new Set(value.map(briefLine).filter(Boolean))].slice(0, listLimit);
}

// 모델이 낸 brief를 정리합니다. 객체가 아니거나 쓸 수 있는 항목이 하나도 없으면 null입니다.
// 형식이 틀린 항목은 undefined로 남겨, 합칠 때 기존 값을 지우지 않게 합니다.
export function normalizeBrief(value) {
  if (!isRecord(value)) return null;
  const goal = briefLine(value.goal);
  const brief = { goal, done: briefList(value.done), next: briefList(value.next), blocked: briefList(value.blocked) };
  if (!goal && !brief.done && !brief.next && !brief.blocked) return null;
  return brief;
}

// 저장된 brief를 읽습니다. 예전 방이나 손상된 값은 null입니다.
// goalAuto는 서버가 추정해 넣은 goal 표시입니다. 없는 예전 데이터는 false로 봅니다.
export function storedBrief(value) {
  if (!isRecord(value)) return null;
  const brief = {
    goal: briefLine(value.goal),
    done: briefList(value.done) || [],
    next: briefList(value.next) || [],
    blocked: briefList(value.blocked) || [],
  };
  if (!brief.goal && !brief.done.length && !brief.next.length && !brief.blocked.length) return null;
  if (brief.goal && value.goalAuto === true) brief.goalAuto = true;
  return brief;
}

// "다시 해봐", "결론이 뭐야?", "내가 뭐시켰지?" 같은 짧은 후속 지시·상태 확인입니다.
export function isFollowup(value) {
  const text = typeof value === 'string' ? value.replace(/\s+/gu, ' ').trim() : '';
  if (!text) return true;
  if (text.length > 40) return false;
  return /^(?:재시도|한 ?번 ?더|이어서|그래|응|네|예|ㅇㅇ|좋아|오케이|ok|okay|yes)(?:$|[\s,.!?~])/iu.test(text)
    || /(?:다시 ?해|다시 ?시도|계속 ?해|진행해|뭐 ?시켰|뭐였|뭐야|다 ?됐|됐어|됐냐|됐나|뭐 ?해야|어디까지)/u.test(text);
}

// 후보 요청 가운데 처음으로 짧은 후속 지시가 아니고 goalMinLength 이상인 것을 goal로 씁니다.
// 멘션(@클로 등)은 받는 사람 표시라서 goal에서 빼고 글자 수를 셉니다.
export function pickGoal(candidates) {
  for (const value of candidates) {
    if (typeof value !== 'string') continue;
    const text = briefLine(value.replace(/(?:^|\s)@[\p{L}\p{N}]+(?=$|[\s,.!?;:)])/gu, ' '));
    if (text.length >= goalMinLength && !isFollowup(text)) return text;
  }
  return '';
}

// 줄을 비교할 때 쓰는 열쇠입니다. 공백·문장부호·기호와 대소문자 차이를 무시합니다(끝의 물음표 유무 포함).
// 남는 글자가 없으면 원래 줄을 그대로 씁니다.
function lineKey(value) {
  const text = briefLine(value);
  return text.toLowerCase().replace(/[\s\p{P}\p{S}]+/gu, '') || text;
}

// 질문을 앞에 두고 next를 잇습니다. 질문과 실질적으로 같은 줄, 서로 같은 줄은 처음 것 하나만 남깁니다.
function questionsFirst(questions, next) {
  const seen = new Set();
  const lines = [];
  for (const item of [...questions, ...next].map(briefLine)) {
    const key = lineKey(item);
    if (!item || seen.has(key)) continue;
    seen.add(key);
    lines.push(item);
  }
  return lines.slice(0, listLimit);
}

function sameBrief(a, b) {
  return a.goal === b.goal && Boolean(a.goalAuto) === Boolean(b.goalAuto)
    && ['done', 'next', 'blocked'].every(key => JSON.stringify(a[key]) === JSON.stringify(b[key]));
}

// 진행자·작업 결과의 brief를 합칩니다. 배열은 모델이 준 현재 상태로 바꾸고, 빠진 항목은 기존 값을 둡니다.
// keepGoal이면(짧은 후속 지시, 답변, 하위 작업, 재시도) goal을 바꾸지 않습니다.
// 다만 이전 goal이 서버 추정값(goalAuto)이면 모델이 낸 goal로 바꿉니다. 모델이 goal을 비우면 추정값을 둡니다.
export function mergeBrief(previous, incoming, { runId, now = new Date().toISOString(), keepGoal = false } = {}) {
  const prev = storedBrief(previous);
  const keep = prev?.goal && (!incoming.goal || (keepGoal && !prev.goalAuto));
  const goal = keep ? prev.goal : incoming.goal || prev?.goal || '';
  return {
    goal,
    ...(keep && prev.goalAuto && { goalAuto: true }),
    done: incoming.done ?? prev?.done ?? [],
    next: incoming.next ?? prev?.next ?? [],
    blocked: incoming.blocked ?? prev?.blocked ?? [],
    updatedAt: now,
    runId,
  };
}

// blocked: 응답은 왔지만 작업이 보류된 경우입니다. '응답 실패'는 실제 응답 오류에만 씁니다.
export function failureLine({ status, agent, reason, blocked = false } = {}) {
  if (status === 'stopped') return '중단됨 · 필요하면 같은 요청을 다시 보내세요.';
  if (!['error', 'partial'].includes(status)) return '';
  const cause = briefLine(String(reason || '').split('\n').find(line => line.trim()) || '');
  if (blocked && agent && cause) return briefLine(`보류 · ${agent}: ${cause}`);
  return briefLine(agent && cause ? `응답 실패 · ${agent}: ${cause}` : '요청 실패 · ' + (cause || '요청을 처리하지 못했습니다. 메시지를 다시 보내세요.'));
}

// 진행자 구조화 출력이 없거나 실행이 실패한 경우에도 모델 호출 없이 보드를 맞춥니다.
// - goal이 없으면 fallbackGoal
// - 이전에 묻던 질문은(구조화 출력이 없을 때) next에서 빼고, 지금 답을 기다리는 질문은 next 앞에 넣습니다.
//   모델이 next에 같은 질문을 다시 적었으면(공백·문장부호·끝의 물음표 차이만 있는 줄) 한 번만 남깁니다.
// - 이전 규칙이 넣은 실패 줄은 지우고, 이번 실행이 실패·일부 실패·중단이면 원인 한 줄을 blocked 앞에 넣습니다.
// - 구조화 출력이 없으면 이번에 끝난 하위 작업 제목을 done에 더합니다.
export function settleBrief(previous, {
  runId, now = new Date().toISOString(), fallbackGoal = '', status, failure,
  questions = [], priorQuestions = [], structured = false, doneTasks = [],
} = {}) {
  const prev = storedBrief(previous);
  const goal = prev?.goal || briefLine(fallbackGoal);
  const goalAuto = prev?.goal ? Boolean(prev.goalAuto) : Boolean(goal);
  let done = prev?.done ?? [];
  let next = prev?.next ?? [];
  let blocked = (prev?.blocked ?? []).filter(item => !autoBlocked.test(item));
  if (!structured) {
    const asked = new Set(priorQuestions.map(lineKey));
    next = next.filter(item => !asked.has(lineKey(item)));
    done = [...new Set([...done, ...doneTasks.map(briefLine).filter(Boolean)])].slice(-listLimit);
  }
  next = questionsFirst(questions, next);
  const line = failureLine({ status, ...failure });
  if (line) blocked = [line, ...blocked.filter(item => item !== line)].slice(0, listLimit);
  const settled = { goal, ...(goalAuto && { goalAuto: true }), done, next, blocked };
  if (!goal && !done.length && !next.length && !blocked.length) return previous;
  if (prev && sameBrief(prev, settled)) return previous;
  return { ...settled, updatedAt: now, runId };
}

// 응답 끝의 "HABLYU_BRIEF {...}" 줄을 떼어 냅니다. 구조화 출력이 없는 공급자(안티)용입니다.
export function takeBriefTag(text) {
  if (typeof text !== 'string') return { text: '', brief: undefined };
  const lines = text.split('\n');
  const index = lines.findLastIndex(line => line.trim().startsWith(briefTag + ' '));
  if (index === -1) return { text, brief: undefined };
  let brief;
  try { brief = JSON.parse(lines[index].trim().slice(briefTag.length)); } catch {}
  lines.splice(index, 1);
  return { text: lines.join('\n').trimEnd(), brief };
}

export function briefInstructions(current) {
  const board = storedBrief(current);
  return [
    '방 상태 보드: brief에 이 방의 현재 상태를 적으세요. 사용자가 채팅을 거슬러 읽지 않고 상황을 알 수 있게 항목마다 한 줄(200자 이하), 묶음마다 5개 이하로 씁니다.',
    '- goal: 사용자가 처음 맡긴 일입니다. "다시 해봐", "결론이 뭐야" 같은 짧은 후속 지시나 답변으로 바꾸지 말고 현재 보드의 goal을 유지하세요. 사용자가 새 일을 맡겼을 때만 바꿉니다.',
    board?.goalAuto ? '- 지금 보드의 goal은 앱이 추정한 임시 값입니다. 대화 기록에서 사용자가 실제로 시킨 일을 찾아 goal을 한 문장으로 다시 써 주세요.' : '',
    '- done: 이미 끝난 항목입니다. next나 blocked에 있던 항목이 끝났으면 done으로 옮기세요.',
    '- next: 사용자의 답이나 행동이 필요한 것과 바로 이어서 할 일입니다. 사용자에게 묻고 답을 기다리는 질문은 앱이 next 맨 앞에 넣으니 next에 다시 적지 마세요.',
    '- blocked: 환경·권한·오류로 막힌 것과 그 원인입니다. 해결됐으면 지우세요.',
    '현재 보드 (JSON 데이터): ' + JSON.stringify(board || { goal: '', done: [], next: [], blocked: [] }),
    `구조화된 출력이 없으면 본문 맨 아래 별도 줄에 ${briefTag} {"goal":"…","done":[],"next":[],"blocked":[]} 형식으로 적으세요.`,
  ].filter(Boolean).join('\n');
}

// 사이드바 배지: approval > reply > failed > review. 진행 중에는 approval만 냅니다.
// 최근 실행이 정상 완료(done) 또는 사용자 중단(stopped)이면 예전 실패·중단 작업 때문에 배지가 영구 고착되지 않게 합니다.
// 사이드바·확인할 세션 목록이 'review'를 '보류'로 부를지 정하는 수입니다. 최근 실행(실행이 없으면 방 전체)의 보류 작업 중
// 다른 실행이 이어받지 않은 것을 셉니다. 주의 표시가 'review'가 아니면 0입니다(실패·승인·답변이 먼저입니다).
export function roomHeldCount(room) {
  if (roomAttention(room) !== 'review') return 0;
  const run = room?.run;
  const tasks = Array.isArray(room?.tasks) ? room.tasks : [];
  const scope = Array.isArray(run?.taskIds) ? tasks.filter(task => run.taskIds.includes(task?.id)) : (!run ? tasks : []);
  return scope.filter(task => task?.status === 'blocked' && !task?.recoveredByHandoff).length;
}

export function roomAttention(room) {
  const run = room?.run;
  const running = ['running', 'stopping'].includes(run?.status);
  if (running) return Array.isArray(run.mcpPermissions) && run.mcpPermissions.length ? 'approval' : undefined;
  if (run?.awaitingReply) return 'reply';
  if (run?.status === 'stopped') return undefined;
  const failureKey = run?.id || 'legacy';
  const failureAcked = Boolean(room?.acknowledgedFailureRunId && room.acknowledgedFailureRunId === failureKey);
  const scope = Array.isArray(room?.tasks)
    ? (Array.isArray(run?.taskIds)
      ? room.tasks.filter(task => run.taskIds.includes(task?.id))
      : (!run ? room.tasks : []))
    : [];
  const unresolvedScope = scope.filter(task => !task?.recoveredByHandoff);
  if (run?.status === 'error' || unresolvedScope.some(task => errorTaskStatuses.has(task?.status))) {
    return failureAcked ? undefined : 'failed';
  }
  if (run?.status === 'partial') {
    const onlyReviewTasks = unresolvedScope.length > 0
      && unresolvedScope.every(task => ['done', 'blocked', 'unverified'].includes(task?.status))
      && unresolvedScope.some(task => reviewTaskStatuses.has(task?.status));
    const quotaOnlyAfterDoneTasks = run?.lastErrorClass === 'usage_limit'
      && unresolvedScope.length > 0
      && unresolvedScope.every(task => task?.status === 'done');
    const quotaOnlyDiscussDone = run?.lastErrorClass === 'usage_limit'
      && run?.mode === 'discuss'
      && unresolvedScope.length === 0
      && Boolean(
        Array.isArray(room?.messages)
        && room.messages.some(m =>
          m && m.runId === run.id && !m.error && !m.opinion && !m.relayed
          && m.author !== 'user' && m.author !== 'system'
          && typeof m.text === 'string' && m.text.trim(),
        ),
      );
    if (onlyReviewTasks || run?.stage === '완료 · 일부 확인 필요' || quotaOnlyAfterDoneTasks || quotaOnlyDiscussDone) {
      return failureAcked ? undefined : 'review';
    }
    return failureAcked ? undefined : 'failed';
  }
  if (unresolvedScope.some(task => reviewTaskStatuses.has(task?.status))) {
    return failureAcked ? undefined : 'review';
  }
  return undefined;
}
