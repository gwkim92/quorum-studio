// Pure formatting & sizing helpers extracted from app.js (strict CSP safe).
import { runStateKey, stateInfo } from './run-state.js';

// 작업 기록의 status를 화면 상태 이름으로 바꿉니다. 말은 run-state.js에서만 정합니다.
const taskStateKeys = { done: 'step_done', error: 'failed', waiting: 'queued', partial: 'needs_fix' };
export const taskStateKey = status => taskStateKeys[status] || status;
export const taskStates = Object.fromEntries(['queued', 'waiting', 'running', 'done', 'error', 'blocked', 'stopped', 'unverified']
  .map(status => [status, stateInfo(taskStateKey(status)).word]));
// '작업 3개 · 끝남 3'처럼 작업을 세는 줄에서는 '작업'을 되풀이하지 않습니다.
export const countedStates = Object.fromEntries(Object.entries(taskStates).map(([status, word]) => [status, word.replace(/^작업 /u, '')]));

export const agentNames = { anti: '안티', claude: '클로', codex: '코덱' };
export const agentName = id => agentNames[id] || id || '';
export const permissionNames = { testShell: '테스트·빌드 실행', fullAccess: '전체 권한', computerUse: '컴퓨터 사용' };
export const permissionLabel = id => (permissionNames[id] ? permissionNames[id].replace(/ 권한$/u, '') + ' 권한' : '');

// 이름 뒤의 조사는 끝소리를 보고 고릅니다. 한글로 끝나지 않는 이름은 받침이 없는 것으로 봅니다.
function finalSound(name) {
  const code = (name.at(-1)?.codePointAt(0) ?? 0) - 0xac00;
  return code >= 0 && code <= 11171 ? code % 28 : 0;
}
export const withGa = name => name + (finalSound(name) ? '이' : '가');

// 다른 사람(에이전트, 파일, 도구)이 쓴 글을 요청에 넣을 때는 인용으로 넣습니다. 호스트는 인용한 줄을 사용자의 말로 읽지 않습니다.
// 입력창에 넣으면 줄바꿈이 되는 글자가 여럿이므로 모두 나눠 줄마다 표시합니다.
export const quoteText = text => String(text ?? '').trim().split(/\r\n|[\n\r\v\f\u0085\u2028\u2029]/u).map(line => ('> ' + line).trimEnd()).join('\n');
// 인용 표시만 지웁니다. 요청을 제목처럼 한 줄로 보일 때 씁니다.
export const unquoted = text => String(text ?? '').replace(/^ {0,3}> ?/gmu, '');
// 요청에서 인용한 글과 터미널 출력을 뺀, 사용자가 직접 쓴 말입니다.
export const ownWords = text => String(text ?? '').replace(/^(`{3,})[^\n]*\n[\s\S]*?^\1$/gmu, '').replace(/^\[(?:인용|터미널 출력)[^\n]*\]$/gmu, '').replace(/^\s*>.*$/gmu, '').trim();

const oneLine = text => String(text ?? '').replace(/[\s\u0085]+/gu, ' ').trim();
// 질문은 인용으로, 고른 답은 사용자의 말로 입력창의 글에 넣습니다. 같은 질문의 다른 후보를 고르면 답만 바꾸고, 직접 고쳐 쓴 답은 두고 아래에 더합니다.
// end는 넣은 답이 끝나는 자리입니다.
export function draftAnswer(draft, question, answer, options = []) {
  const quote = quoteText(question).split('\n');
  const lines = draft.trim() ? draft.trimEnd().split('\n') : [];
  let asked = lines.findIndex((_, index) => quote.every((line, offset) => lines[index + offset] === line));
  if (asked < 0) asked = lines.push(...(lines.length ? [''] : []), ...quote) - quote.length;
  const from = asked + quote.length + 1;
  if (lines[from - 1] !== '') lines.splice(from - 1, 0, '');
  let to = from;
  while (lines[to]?.trim() && !lines[to].startsWith('>')) to++;
  const written = oneLine(lines.slice(from, to).join(' '));
  const at = written && !options.some(option => oneLine(option) === written) ? to : from;
  lines.splice(at, to - at, oneLine(answer));
  return { text: lines.join('\n'), end: lines.slice(0, at + 1).join('\n').length };
}

export const shortDate = new Intl.DateTimeFormat('ko-KR', {
  month: 'numeric',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
});

export function relativeAge(iso, t, nowMs = Date.now()) {
  if (!iso) return '';
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return '';
  const mins = Math.floor(Math.max(0, nowMs - ts) / 60000);
  if (mins < 2) return t('time.justNow');
  if (mins < 60) return t('time.minsAgo', { n: mins });
  const hours = Math.floor(mins / 60);
  if (hours < 24) return t('time.hoursAgo', { n: hours });
  const days = Math.floor(hours / 24);
  if (days === 1) return t('time.yesterday');
  if (days < 7) return t('time.daysAgo', { n: days });
  const d = new Date(ts);
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

export function elapsedLabel(milliseconds) {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  if (seconds < 60) return seconds + '초';
  if (seconds < 3600) return Math.floor(seconds / 60) + '분 ' + (seconds % 60) + '초';
  return Math.floor(seconds / 3600) + '시간 ' + Math.floor((seconds % 3600) / 60) + '분';
}

// 실행 기록·검색 결과의 상태 말입니다. 결과가 없는 예전 기록은 보류·계획 오류의 까닭까지 적습니다.
export function runLabel(run) {
  if (!run.outcome) {
    if (run.status === 'blocked') return blockedLabel(run);
    if (run.failure?.kind === 'plan') return '계획 오류';
  }
  return stateInfo(runStateKey(run)).word;
}

function blockedLabel(item) {
  const reason = item?.blockedReason || item?.failure?.kind;
  if (reason === 'permission') return '보류 · 실행 권한 필요';
  if (reason === 'external') return '보류 · 외부 조건 확인';
  if (reason === 'project') return '보류 · 프로젝트 점검 필요';
  if (reason === 'dependency') return '앞 작업을 기다림';
  if (reason === 'conflict') return '보류 · 변경 충돌';
  if (reason === 'tool') return '보류 · 도구 오류';
  return '보류 · 확인 필요';
}

// Earlier releases stored plan/blocked errors as generic approvals. Decode only
// structured failure records, never a phrase in an ordinary conversation.
export function failureKind(entry) {
  const kind = entry?.failure?.kind;
  if (kind !== 'approval' || entry.error !== true || entry.author === 'user' || entry.author === 'system') return kind;
  const code = entry.failure.code || /\(([A-Z_]+)\)\s*$/u.exec(entry.text || '')?.[1];
  if (code === 'INVALID_PLAN') return 'plan';
  if (code === 'PROJECT_PREREQUISITES') return 'project';
  if (code === 'PROJECT_ACCESS' || code === 'PERMISSION_REQUIRED') return 'permission';
  if (code === 'TASK_BLOCKED' || entry.blockedReason) {
    if (entry.blockedReason === 'permission' || ['testShell', 'fullAccess', 'computerUse'].includes(entry.blockedNeed)) return 'permission';
    if (entry.blockedReason === 'conflict') return 'conflict';
    if (entry.blockedReason === 'project') return 'project';
    if (entry.blockedReason === 'external' || entry.blockedNeed === 'userAction') return 'external';
    return 'blocked';
  }
  return kind;
}

export function isBlockedFailure(entry) {
  return ['external', 'project', 'permission', 'blocked'].includes(failureKind(entry))
    || (entry?.blockedReason === 'conflict' && failureKind(entry) === 'conflict');
}

// 에이전트의 앞선 보고는 보여 줄 근거일 뿐입니다. 그 글로 권한, 다시 시도, 실행 상태, 자동 재개를 바꾸지 않습니다.
const checkCauses = {
  SOURCE_NOT_STABLE: '검사 전후에 같은 소스를 사용했는지 확인하지 못했습니다.',
  SKIPPED_TESTS: '건너뛴 테스트가 있습니다.',
  INCOMPLETE_REPORT: '검사 결과가 불완전합니다.',
  CHECK_FAILED: '통과하지 못한 검사가 있습니다.',
};

function blockerExcerpt(text) {
  // Quote a short, explicitly labelled blocker, never a full report or executable action.
  const match = text.match(/^[\t *#>-]*(?:남은\s*)?(?:차단 조건|차단 사유|보류 사유|실패 원인|막힌 이유|blockers?|blocked by|failure reason)\**(?:은|는|이|가|[:：])\s*([^\n]+)/imu);
  if (!match) return '';
  const line = match[1].replace(/[*`]/gu, '').replace(/\s+/gu, ' ').trim().split(/(?<=\.) /u)[0];
  if (!line || /QUORUM_MEDIA|:\/\/|[<>|;]|(?:password|token|secret|api[_-]?key|비밀번호)\s*[:=]|^[$#]|\b(?:bearer|sudo|curl)\s/iu.test(line)) return '';
  return line.length > 140 ? line.slice(0, 139) + '…' : line;
}

const reportedStops = ['source_unreadable', 'pending', 'evidence', 'blocked'];
function causeOf(code, report, run) {
  if (!['REVIEW_BLOCKED', 'TASK_BLOCKED', 'TASK_UNVERIFIED', 'VERIFY_FAILED', 'VERIFY_INCOMPLETE'].includes(code)) return '';
  // 호스트가 정한 까닭(예: 화면 확인 없음)이 검토 보고에 적힌 다른 문제보다 먼저입니다.
  if (code === 'REVIEW_BLOCKED' && run.reviewStop && !reportedStops.includes(run.reviewStop)) return '';
  const text = typeof report?.text === 'string' ? report.text.slice(0, 16000) : '';
  const excerpt = blockerExcerpt(text);
  if (code === 'TASK_BLOCKED' && excerpt) return excerpt;
  const readError = /resource deadlock avoided|mmap failed|unknown system error -11\b/iu.exec(text);
  if (run.reviewStop === 'source_unreadable' || readError) {
    const context = readError ? text.slice(Math.max(0, readError.index - 180), readError.index + 80) : '';
    const file = context.match(/`(?:[^\n`]*\/)?([\p{L}\d_.-]{1,85}\.[a-z\d]{1,10})`/iu)?.[1];
    return (file ? file + ' · ' : '') + (/\bdataless\b/iu.test(context) ? '이 기기에 파일 내용이 없어 읽지 못했습니다.' : '프로젝트 폴더의 파일을 읽지 못했습니다.');
  }
  const reason = run.verification?.reason || text.match(/\b(SOURCE_NOT_STABLE|SKIPPED_TESTS|INCOMPLETE_REPORT|CHECK_FAILED)\b/u)?.[1];
  return Object.hasOwn(checkCauses, reason) ? checkCauses[reason] : excerpt;
}

// 실패한 실행의 까닭으로, 같은 시도(에이전트·작업·단계)가 실패하기 바로 앞에 남긴 보고를 찾습니다. 보고 하나는 한 번만 씁니다.
export function reportedCause(entries, run) {
  if (!['error', 'failed', 'blocked', 'partial'].includes(run?.status)) return '';
  const reports = new Map();
  let cause = '';
  for (const entry of entries) {
    if (entry?.runId !== run.id || !entry.author || entry.author === 'system' || entry.author === 'user') continue;
    const key = JSON.stringify([entry.author, entry.taskId, entry.stepId]);
    const prior = reports.get(key);
    reports.delete(key);
    if (entry.interrupted || entry.pending) continue;
    if (!entry.error && !entry.failure) {
      const reported = ['blocked', 'unverified', 'error'].includes(entry.taskStatus) || entry.reviewPassed === false;
      if (reported && (entry.taskId || entry.stepId)) reports.set(key, entry);
      continue;
    }
    if (entry.error !== true || !entry.failure) continue;
    const code = entry.failure.code || /\(([A-Z_]+)\)\s*$/u.exec(entry.text || '')?.[1];
    if (code === run.error) cause = causeOf(code, prior, run);
  }
  return cause;
}

export function runDate(startedAt) {
  const time = Date.parse(startedAt);
  return Number.isFinite(time) ? shortDate.format(time) : '';
}

// 오늘 일은 시각만, 다른 날 일은 날짜까지 적습니다.
export function dayTime(at, now = new Date()) {
  const text = runDate(at);
  return text && new Date(at).toDateString() === now.toDateString() ? text.split(' ').at(-1) : text;
}

// 같은 분에 끝난 작업끼리 구분할 때 쓰는 초 단위 시각입니다(예: 12. 11. 17:40:12).
const secondsDate = new Intl.DateTimeFormat('ko-KR', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' });
export function runDateSeconds(at) {
  const time = Date.parse(at);
  return Number.isFinite(time) ? secondsDate.format(time) : '';
}

export function taskStateLabel(status, pastStatus) {
  const current = taskStates[status] || status;
  if (!pastStatus || pastStatus === status) return current;
  return '실행 당시 ' + (taskStates[pastStatus] || pastStatus) + ' · 현재 ' + current;
}

export function modelText(model, isDemo = false) {
  if (!model?.id) return isDemo ? '모델 호출 없음' : '';
  const source = {
    default: 'CLI 기본 모델',
    selected: '선택 모델',
    reported: '응답 기록',
    recorded: '세션 기록',
  }[model.basis];
  return source ? model.id + ' · ' + source : model.id;
}

// 끌어서 정한 패널 너비를 styles.css가 아는 값(368~860px, 12px 간격)으로 맞춥니다. room은 대화를 560px 남기고 패널이 쓸 수 있는 폭입니다.
export function snapInspectorWidth(px, room = 860) {
  const steps = Math.floor((Math.min(px, room) - 368 + 6) / 12);
  return 368 + 12 * Math.max(0, Math.min(41, steps));
}
