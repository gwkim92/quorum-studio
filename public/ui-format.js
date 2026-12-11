// Pure formatting & sizing helpers extracted from app.js (strict CSP safe).

export const taskStates = {
  queued: '대기 중',
  running: '진행 중',
  done: '완료',
  error: '실패',
  blocked: '보류 · 확인 필요',
  stopped: '중단됨',
  unverified: '확인 필요',
};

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

export function sessionDotClass(value) {
  if (['running', 'stopping'].includes(value.status)) return 'is-running';
  if (value.attention === 'approval') return 'is-approval';
  if (value.attention === 'reply') return 'is-reply';
  if (value.attention === 'failed') return 'is-failed';
  if (value.attention === 'review') return 'is-review';
  if (value.pendingPlan) return 'is-plan';
  return 'is-idle';
}

export function elapsedLabel(milliseconds) {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  if (seconds < 60) return seconds + '초';
  if (seconds < 3600) return Math.floor(seconds / 60) + '분 ' + (seconds % 60) + '초';
  return Math.floor(seconds / 3600) + '시간 ' + Math.floor((seconds % 3600) / 60) + '분';
}

export function runLabel(run) {
  if (run.planId) return '계획 검토';
  if (run.awaitingReply) return '사용자 답변 대기';
  if (run.status === 'done') return '완료';
  if (run.status === 'stopped') return '중단됨';
  return '확인 필요';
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
