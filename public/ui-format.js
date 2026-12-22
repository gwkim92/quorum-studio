// Pure formatting & sizing helpers extracted from app.js (strict CSP safe).
import { runStateKey, stateInfo } from './run-state.js';

// 작업 기록의 status를 화면 상태 이름으로 바꿉니다. 말은 run-state.js에서만 정합니다.
const taskStateKeys = { error: 'failed' };
export const taskStateKey = status => taskStateKeys[status] || status;
export const taskStates = Object.fromEntries(['queued', 'running', 'done', 'error', 'blocked', 'stopped', 'unverified']
  .map(status => [status, stateInfo(taskStateKey(status)).word]));

export const agentNames = { anti: '안티', claude: '클로', codex: '코덱' };
export const agentName = id => agentNames[id] || id || '';
export const permissionNames = { testShell: '테스트·빌드 실행', fullAccess: '전체 권한', computerUse: '컴퓨터 사용' };
export const permissionLabel = id => (permissionNames[id] ? permissionNames[id].replace(/ 권한$/u, '') + ' 권한' : '');

// 이름 뒤의 조사는 끝소리를 보고 고릅니다. 한글로 끝나지 않는 이름은 받침이 없는 것으로 봅니다.
function finalSound(name) {
  const code = (name.at(-1)?.codePointAt(0) ?? 0) - 0xac00;
  return code >= 0 && code <= 11171 ? code % 28 : 0;
}
const rieul = 8;
export const withGa = name => name + (finalSound(name) ? '이' : '가');
export const withRo = name => name + ([0, rieul].includes(finalSound(name)) ? '로' : '으로');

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

export function blockedLabel(item) {
  const reason = item?.blockedReason || item?.failure?.kind;
  if (reason === 'permission') return '보류 · 실행 권한 필요';
  if (reason === 'external') return '보류 · 외부 조건 확인';
  if (reason === 'project') return '보류 · 프로젝트 점검 필요';
  if (reason === 'dependency') return '선행 단계 대기';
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

// A prior reply is display evidence only. Never change permissions, retry
// eligibility, execution status or auto-resume based on an agent's prose.
const verificationIssues = {
  SOURCE_NOT_STABLE: ['소스 상태 확인 실패', '검사 전후에 같은 소스를 사용했는지 확인하지 못했습니다.', '작업 폴더의 파일과 Git 상태가 안정된 뒤 검사를 다시 실행하세요.'],
  SKIPPED_TESTS: ['검사 누락', '건너뛴 테스트가 있습니다.', '실행 기록에서 제외된 항목과 실행 조건을 확인하세요.'],
  INCOMPLETE_REPORT: ['검사 결과 누락', '검사 결과가 불완전합니다.', '실행 기록에서 검사 종료 여부와 보고서 형식을 확인하세요.'],
  CHECK_FAILED: ['검사 실패', '통과하지 못한 검사가 있습니다.', '실행 기록에서 실패한 검사와 출력을 확인한 뒤 다시 검증하세요.'],
};

function blockerExcerpt(text) {
  // Quote a short, explicitly labelled blocker, never a full report or executable action.
  const match = text.match(/^[\t *#>-]*(?:남은\s*)?(?:차단 조건|차단 사유|보류 사유|실패 원인|막힌 이유|blockers?|blocked by|failure reason)\**(?:은|는|이|가|[:：])\s*([^\n]+)/imu);
  if (!match) return '';
  const line = match[1].replace(/[*`]/gu, '').replace(/\s+/gu, ' ').trim().split(/(?<=\.) /u)[0];
  if (!line || /QUORUM_MEDIA|:\/\/|[<>|;]|(?:password|token|secret|api[_-]?key|비밀번호)\s*[:=]|^[$#]|\b(?:bearer|sudo|curl)\s/iu.test(line)) return '';
  return line.length > 140 ? line.slice(0, 139) + '…' : line;
}

function failureGuide(code, report, run) {
  const review = code === 'REVIEW_BLOCKED';
  if (!review && !['TASK_BLOCKED', 'TASK_UNVERIFIED', 'VERIFY_FAILED', 'VERIFY_INCOMPLETE'].includes(code)) return;
  if (review && run?.reviewStop && !['source_unreadable', 'pending', 'evidence', 'blocked'].includes(run.reviewStop)) {
    // A specific host decision (for example a missing browser check) takes
    // precedence over an unrelated issue mentioned in the review report.
    return { label: '검토 미완료', action: '' };
  }
  const text = typeof report?.text === 'string' ? report.text.slice(0, 16000) : '';
  const excerpt = blockerExcerpt(text);
  if (code === 'TASK_BLOCKED' && excerpt) {
    return { label: '에이전트 보고', cause: excerpt, action: '보고된 조건을 해결한 뒤 보류된 단계부터 다시 실행하세요.' };
  }
  const reason = run?.verification?.reason || text.match(/\b(SOURCE_NOT_STABLE|SKIPPED_TESTS|INCOMPLETE_REPORT|CHECK_FAILED)\b/u)?.[1];
  const readError = /resource deadlock avoided|mmap failed|unknown system error -11\b/iu.exec(text);
  if (run?.reviewStop === 'source_unreadable' || readError) {
    const context = readError ? text.slice(Math.max(0, readError.index - 180), readError.index + 80) : '';
    const cloud = /\bdataless\b/iu.test(context);
    const file = context.match(/`(?:[^\n`]*\/)?([\p{L}\d_.-]{1,85}\.[a-z\d]{1,10})`/iu)?.[1];
    const detail = cloud ? '이 기기에 파일 내용이 없어 읽지 못했습니다.' : '작업 폴더의 파일을 읽지 못했습니다.';
    return {
      label: cloud ? '로컬 파일 필요' : '파일 읽기 실패',
      cause: (file ? file + ' · ' : '') + detail,
      action: cloud ? '프로젝트 파일을 로컬에 내려받고 Git 상태를 확인한 뒤 다시 검증하세요.'
        : '파일 접근 권한과 동기화 상태를 확인한 뒤 로컬에서 다시 검증하세요.',
    };
  }
  if (Object.hasOwn(verificationIssues, reason)) {
    const [label, cause, action] = verificationIssues[reason];
    return { label, cause, action };
  }
  if (excerpt) return { label: '에이전트 보고', cause: excerpt, action: '보고된 문제를 해결한 뒤 다시 검증하세요.' };
  if (review) return { label: '검토 미완료', action: run?.reviewStop ? '' : '실행 기록에서 통과하지 못한 검사와 누락된 근거를 확인하세요.' };
  if (code !== 'TASK_BLOCKED') return { label: code === 'VERIFY_FAILED' ? '검사 실패' : '검증 미완료', action: '' };
}

// Pair each failure with the last reply on its exact attempt, never with
// another task, agent, retry (same lineage), or an ordinary chat message.
export function failureGuides(entries, run) {
  const reports = new Map();
  const byEntry = new Map();
  let current;
  for (const entry of entries) {
    if (!entry?.runId || !entry.author || entry.author === 'system' || entry.author === 'user') continue;
    const report = !entry.error && !entry.failure && (['blocked', 'unverified', 'error'].includes(entry.taskStatus) || entry.reviewPassed === false);
    if (!report && !entry.failure && !reports.size) continue;
    const key = JSON.stringify([entry.runId, entry.author, entry.taskId, entry.stepId]);
    const prior = reports.get(key);
    reports.delete(key);
    if (entry.interrupted || entry.pending) continue;
    if (report && (entry.taskId || entry.stepId)) {
      reports.set(key, entry);
      continue;
    }
    if (entry.error !== true || !entry.failure) continue;
    const code = entry.failure.code || /\(([A-Z_]+)\)\s*$/u.exec(entry.text || '')?.[1];
    const active = run?.id === entry.runId && ['error', 'failed', 'blocked', 'partial'].includes(run.status) && run.error === code;
    const guide = failureGuide(code, prior, active ? run : undefined);
    if (guide) byEntry.set(entry, { ...guide, code });
    if (active) current = guide;
  }
  return { byEntry, current };
}

export function runDate(startedAt) {
  const time = Date.parse(startedAt);
  return Number.isFinite(time) ? shortDate.format(time) : '';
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

export function snapInspectorWidth(px, viewportWidth = 1200) {
  const maxAllowed = Math.max(320, Math.min(860, viewportWidth - 340));
  const clamped = Math.max(320, Math.min(maxAllowed, px));
  const step = 320 + Math.round((clamped - 320) / 12) * 12;
  return Math.max(320, Math.min(860, step));
}
