// 실행·세션 상태의 공용 이름표입니다. DOM 없이 쓰며 화면과 테스트가 함께 읽습니다.
// 사이드바, 대화, 작업 패널, 기록, 알림, 탭 제목이 모두 이 파일의 결과만 씁니다.
// 서버가 보낸 단계 값(stage)과 오류 코드는 그대로 두고, 사람이 읽는 말은 여기서만 정합니다.

// tone: live(진행 중) · good(완료) · attention(사용자가 볼 것) · danger(실패) · quiet(그 밖). short는 자리가 좁은 목록의 말입니다.
export const RUN_STATES = {
  running: { word: '진행 중', tone: 'live', icon: 'running' },
  stopping: { word: '멈추는 중', tone: 'live', icon: 'running' },
  // 일하던 에이전트가 소식을 보내지 않는 실행입니다. 목록의 줄과 입력창 위 표시줄이 같은 말과 색을 씁니다.
  silent: { word: '응답 없음', tone: 'attention', icon: 'review' },
  queued: { word: '차례 대기', tone: 'quiet', icon: 'queued' },
  approval: { word: '승인 필요', tone: 'attention', icon: 'approval' },
  reply: { word: '답변 대기', tone: 'attention', icon: 'reply' },
  plan: { word: '계획 확인', tone: 'attention', icon: 'reply' },
  needs_fix: { word: '고칠 것 있음', tone: 'attention', icon: 'review' },
  merge_pending: { word: '반영 대기', tone: 'attention', icon: 'review' },
  blocked: { word: '보류', tone: 'attention', icon: 'blocked' },
  unverified: { word: '완료 · 검증 안 됨', short: '검증 안 됨', tone: 'attention', icon: 'unverified' },
  failed: { word: '실패', tone: 'danger', icon: 'failed' },
  // 사용 한도는 실패가 아닙니다. 서버는 한도로 멈춘 실행을 한도가 풀린 뒤에도 failed로 보내므로 pastStateKey와 openStateKey가 까닭과 때를 보고 나눕니다.
  limited: { word: '한도 도달', tone: 'attention', icon: 'blocked' },
  limit_over: { word: '이어서 가능', tone: 'attention', icon: 'blocked' },
  stopped: { word: '중단함', tone: 'quiet', icon: 'stopped' },
  interrupted: { word: '끊김', tone: 'attention', icon: 'stopped' },
  reverted: { word: '되돌림', tone: 'quiet', icon: 'stopped' },
  accepted: { word: '완료', tone: 'good', icon: 'done' },
  done: { word: '완료', tone: 'good', icon: 'done' },
  // 에이전트가 맡은 작업 하나가 끝난 것입니다. 요청의 결과가 아니므로 초록 '완료'와 다르게 보입니다.
  step_done: { word: '작업 끝남', tone: 'quiet', icon: 'done' },
  answered: { word: '답변함', tone: 'quiet', icon: 'answered' },
  idle: { word: '', tone: 'quiet', icon: 'idle' },
};

// 실행 단계(run.stage)입니다. 예전 호스트는 한국어 문장을 보내므로 그 문장은 두고, 작업을 부르던 옛말만 바꿉니다.
const STAGES = {
  preparing: '준비 중', connecting: '연결 중', queued: '차례 기다리는 중', decide: '할 일 정하는 중',
  steer: '추가 지시 확인 중', plan: '계획 세우는 중', work: '작업 중', write: '작업 중', discuss: '의견 나누는 중',
  opinion: '의견 나누는 중', consensus: '의견 모으는 중', summary: '정리하는 중', baseline: '작업 전 검사 중', verification: '검사 중',
  verify: '검사 중', review: '검토 중', mergeWait: '반영 차례 기다리는 중', merging: '변경 합치는 중',
  cleanup: '정리 중', done: '완료', stopped: '중단함',
};
export function stageText(stage, { ended = false } = {}) {
  const value = String(stage || '').trim();
  if (!value) return '';
  if (Object.hasOwn(STAGES, value)) return STAGES[value];
  if (/[가-힣]/u.test(value)) return value.replace(/하위 세션에서 /u, '').replace(/하위 (?:세션|작업)/u, '작업');
  return ended ? '' : '진행 중';
}
// 호스트가 프로젝트 검사를 돌리는 단계입니다. 그동안 일하는 에이전트는 없습니다. 목록, 표시줄, 탭이 모두 이 함수로 가립니다.
export const isCheck = stage => /^(작업 전 )?검사 중/u.test(stageText(stage));
// 진행 중인 실행이 지금 하는 일입니다. 서버는 논의와 계획도 작업 단계(work)로 보내므로 요청한 방식을 함께 봅니다.
const workStages = { plan: 'plan', discuss: 'discuss', consensus: 'consensus' };
export function runStageText(run) {
  const { command, minutes, limit } = run?.check || {};
  if (minutes && isCheck(run.stage)) return stageText(run.stage) + ' · ' + command + ' · ' + minutes + '분 경과 (최대 ' + limit + '분)';
  if (run?.stage !== 'work' || !Object.hasOwn(workStages, run.mode || '')) return stageText(run?.stage);
  const alone = run.mode === 'discuss' && Object.keys(run.progress || {}).length < 2;
  return alone ? '답변 준비 중' : stageText(workStages[run.mode]);
}

// 여러 까닭이 함께 쓰는 안내입니다. lookText는 바뀐 파일이 있을 때만 적습니다.
const resend = '요청을 다시 보내세요.';
export const lookText = '바뀐 내용을 직접 확인하세요.';
// 멈춘 까닭입니다. title은 카드 첫 줄, next는 기본 동작이 없을 때의 안내입니다.
// again은 이어갈 버튼이 없을 때 next 대신 적는 안내입니다. again이 없는 까닭의 next는 그 버튼이 없어도 할 수 있는 일입니다.
// always인 까닭의 안내는 버튼만으로는 알 수 없어 기본 동작이 있어도 적습니다.
export const RUN_CAUSES = {
  permission_tests: { title: '테스트 실행이 허용되지 않아 확인하지 못했습니다', next: '테스트 실행을 허용하면 검토만 이어서 합니다.', again: '테스트 실행을 허용한 뒤 요청을 다시 보내세요.' },
  permission_full: { title: '이 작업에 필요한 권한이 없습니다', next: '필요한 권한을 허용한 뒤 이어서 진행하세요.', again: '필요한 권한을 허용한 뒤 요청을 다시 보내세요.' },
  unanswered: { title: '확인 요청에 답이 없어 멈췄습니다', next: '이어서 진행하세요.', again: resend },
  tests_unavailable: { title: '테스트 결과를 확인하지 못했습니다', next: lookText },
  tests_unread: { title: '프로젝트의 테스트를 모두 확인하지 못했습니다', next: lookText },
  check_changed: { title: '바뀐 검사로 확인한 결과입니다', next: lookText },
  report_incomplete: { title: '검토 보고가 완전하지 않습니다', next: '검토만 다시 실행하세요.', again: resend },
  source_changed: { title: '검토하는 동안 파일이 바뀌었습니다', next: '지금 파일로 검사를 다시 실행하세요.', again: resend },
  defect: { title: '검토에서 고칠 점을 찾았습니다', next: '지적된 부분을 고친 뒤 다시 검토하세요.', again: '지적된 부분을 고쳐 달라고 요청하세요.' },
  check_failed: { title: '통과하지 못한 검사가 있습니다', next: '실패한 검사를 고친 뒤 다시 확인하세요.', again: '실패한 검사를 고쳐 달라고 요청하세요.' },
  browser_check: { title: '화면 확인을 마치지 못했습니다', next: '미리보기 주소를 정하거나 직접 확인하세요.' },
  quota: { title: '사용 한도에 도달했습니다', next: '한도가 풀리면 이어서 진행하세요.', again: '한도가 풀리면 요청을 다시 보내세요.' },
  login: { title: '로그인이 만료됐습니다', next: '다시 로그인한 뒤 이어서 진행하세요.', again: '다시 로그인한 뒤 요청을 다시 보내세요.' },
  overloaded: { title: '제공사 서버가 혼잡합니다', next: '잠시 뒤 이어서 진행하세요.', again: '잠시 뒤 요청을 다시 보내세요.' },
  offline: { title: '인터넷에 연결하지 못했습니다', next: '연결을 확인한 뒤 이어서 진행하세요.', again: '연결을 확인한 뒤 요청을 다시 보내세요.' },
  context_full: { title: '대화가 너무 길어 이어갈 수 없습니다', next: '새 대화로 이어서 진행하세요.', again: '새 세션에서 요청을 다시 보내세요.' },
  model_missing: { title: '선택한 모델을 쓸 수 없습니다', next: '다른 모델을 고르세요.' },
  claude_unasked: { title: 'Claude가 실행할 명령을 미리 확인할 수 없어 멈췄습니다', next: 'Claude Code를 업데이트하고 앱을 다시 시작한 뒤 이어서 진행하세요. 그래도 같으면 다른 에이전트로 바꾸세요.', again: 'Claude Code를 업데이트하고 앱을 다시 시작한 뒤 요청을 다시 보내세요.', always: true },
  codex_unasked: { title: 'Codex가 실행할 명령을 미리 확인할 수 없어 멈췄습니다', next: '이 컴퓨터의 Codex 설정이 확인을 막습니다. 전체 권한을 끄고 요청을 다시 보내거나 다른 에이전트로 바꾸세요.', always: true },
  cli: { title: '에이전트를 실행하지 못했습니다', next: '설치와 로그인 상태를 확인하세요.' },
  timeout: { title: '제한 시간을 넘겼습니다', next: '멈춘 작업부터 이어서 진행하세요.', again: resend },
  merge_conflict: { title: '다른 변경과 겹쳐 반영하지 못했습니다', next: '작업 결과는 따로 보관되어 있습니다.' },
  merge_changed: { title: '그사이 프로젝트가 바뀌어 반영하지 못했습니다', next: '작업 결과는 따로 보관되어 있습니다.' },
  user_action: { title: '답변이나 조치가 필요합니다', next: '답은 입력창에 적어 보내세요. 조치를 마쳤으면 이어서 진행하세요.', again: '답이나 조치한 내용을 입력창에 적어 보내세요.', always: true },
  external: { title: '외부 조건을 기다리고 있습니다', next: '조건이 갖춰지면 이어서 진행하세요.', again: '조건이 갖춰지면 요청을 다시 보내세요.' },
  project: { title: '프로젝트에 필요한 항목이 없습니다', next: '빠진 항목을 갖춘 뒤 이어서 진행하세요.', again: '빠진 항목을 갖춘 뒤 요청을 다시 보내세요.' },
  interrupted: { title: '앱이 다시 시작되면서 끊겼습니다', next: '멈춘 작업부터 이어서 진행하세요.', again: resend },
  stopped_user: { title: '요청을 중단했습니다', next: '' },
  unknown: { title: '작업을 마치지 못했습니다', next: '멈춘 작업부터 이어서 진행하세요.', again: resend },
};
// 서버가 보내지 않고 화면이 기록을 보고 정하는 까닭입니다. 위의 표에는 서버가 보내는 까닭만 둡니다.
export const PAGE_CAUSES = {
  // 서버는 permission_full로 보냅니다. 거절한 요청의 까닭을 보고 causeInfo가 나눕니다.
  request_closed: { title: '허용할 수 없는 요청이 있어 멈췄습니다', next: '설정을 바꿔도 허용되지 않습니다. 이어서 진행하면 이 요청은 빼고 남은 작업을 합니다.', again: '설정을 바꿔도 허용되지 않습니다. 이 요청 없이 진행해 달라고 보내세요.', always: true },
  // 이것도 서버는 permission_full로 보냅니다. 도구를 어디에서 연결하는지는 화면마다 달라 카드가 덧붙입니다.
  tool_missing: { title: '연결하지 않은 도구가 필요해 멈췄습니다', next: '이어서 진행하면 이 요청은 빼고 남은 작업을 합니다.', again: '이 요청 없이 진행해 달라고 보내세요.', always: true },
  // 서버는 한도가 풀린 뒤에도 quota로 보냅니다.
  limit_over: { title: '사용 한도가 풀렸습니다', next: '이어서 진행하세요.', again: resend },
  // 서버는 permission_tests로 보냅니다. 허용하는 버튼이 있으면 못 한 까닭보다 할 수 있는 일을 말합니다. 까닭은 그 말에 들어 있습니다.
  tests_off: { title: '테스트를 허용하면 확인할 수 있습니다', next: '' },
  // 보류된 실행의 마지막 답변에 질문이 남아 있을 때입니다.
  question: { title: '답변이 필요합니다', next: '답은 입력창에 적어 보내세요.', always: true },
  // 요청한 커밋만 남은 실행입니다. 서버는 답을 받아야 하는 실행과 같은 user_action으로 보내지만 실행은 완료(done)로 적습니다.
  // 커밋 버튼이 있으면 그것으로 충분합니다. next는 다른 곳에서 커밋해 그 버튼이 없을 때의 안내입니다.
  commit_left: { title: '직접 하실 일이 있습니다', next: '이미 커밋했으면 ‘이대로 완료’를 누르세요.' },
};

// 카드 버튼입니다. 서버가 outcome.actions로 보낸 id만 그립니다. path가 없는 동작은 화면 안에서 처리합니다.
// effect는 누르면 달라지지만 버튼의 이름이 말하지 않는 것입니다. 카드에 함께 적습니다.
// unverified는 일은 끝났고 확인만 남은 결과에서 쓰는 이름입니다.
export const RUN_ACTIONS = {
  allow_tests_retry: { label: '테스트를 허용하고 이어서', unverified: '테스트를 허용하고 확인', path: 'run-action', effect: '허용하면 이 세션에서 테스트·빌드 실행을 계속 켜 둡니다. 세션 설정에서 다시 끌 수 있습니다.' },
  retry_review: { label: '검토만 다시', path: 'run-action' },
  fix_findings: { label: '고치고 다시 검토', path: 'run-action' },
  resume: { label: '이어서 진행', path: 'run-action' },
  switch_agent: { label: '다른 에이전트에게 넘겨 이어서', path: 'run-action' },
  accept: { label: '이대로 완료', path: 'run-action' },
  merge_retry: { label: '지금 프로젝트에 다시 반영', path: 'worktree-remerge' },
  keep_copy: { label: '따로 보관하고 새로 시작', path: 'worktree-keep' },
  restore_copy: { label: '작업 다시 불러오기', path: 'worktree-remerge' },
  discard_copy: { label: '작업 결과 버리기', path: 'worktree-discard', confirm: true },
  undo: { label: '되돌리기', path: '' },
  redo: { label: '되돌리기 취소', path: '' },
  view_changes: { label: '변경 보기', path: '' },
  commit: { label: '커밋', path: '' },
  login: { label: '다시 로그인', path: '' },
  environment: { label: '실행 환경 확인', path: '' },
};
export const discardWarning = '변경 내용을 파일로 저장한 뒤 작업 결과를 버립니다.';

// 원격 접속에서 뺀 동작을 Mac에서 할 수 있다고 알리는 문장입니다. 여럿이면 위에 적은 것 하나로 말합니다.
const macWork = [
  ['merge_retry', '반영하거나 버리는 일은'], ['restore_copy', '작업을 다시 불러오거나 버리는 일은'],
  ['keep_copy', '작업 결과를 따로 보관하거나 버리는 일은'], ['discard_copy', '작업 결과를 버리는 일은'],
  ['undo', '되돌리기는'],
];
export function macWorkText(ids) {
  const work = macWork.find(([id]) => ids.includes(id))?.[1];
  return work ? work + ' Mac에서 할 수 있습니다.' : '';
}

const outcomeOf = run => (run?.outcome && typeof run.outcome === 'object' ? run.outcome : null);

// outcome 없이 완료로 적힌 기록에서도, 스스로 돌린 검사가 통과하지 못했으면 완료로 읽히지 않게 합니다.
const doneState = ({ verification, quality }) => (verification?.status === 'not_run' ? 'unverified'
  : verification?.ok === false || quality?.ok === false ? 'needs_fix' : 'done');

// 한 실행의 상태입니다. 서버가 outcome을 보내면 그 값을 따르고, 예전 기록이면 status만으로 정합니다.
export function runStateKey(run, { approval = false, plan = false } = {}) {
  if (!run) return 'idle';
  const status = run.status;
  if (status === 'stopping') return 'stopping';
  if (status === 'running') return approval ? 'approval' : run.stage === 'queued' ? 'queued' : 'running';
  if (run.awaitingReply) return 'reply';
  if (plan) return 'plan';
  if (run.copy === 'discarded') return 'reverted';
  const outcome = outcomeOf(run);
  if (outcome && Object.hasOwn(RUN_STATES, outcome.state)) return outcome.state;
  if (status === 'done') return doneState(run);
  if (status === 'stopped') return { RESTORED: 'reverted', INTERRUPTED: 'interrupted' }[run.error] || 'stopped';
  if (status === 'blocked') return 'blocked';
  if (status === 'partial') return 'needs_fix';
  if (status === 'error' || status === 'failed') return 'failed';
  return 'idle';
}

// 멈추게 한 사용 한도가 이미 풀렸는지입니다. 언제 풀리는지 모르면 풀리지 않은 것으로 봅니다.
export const limitIsOver = ({ cause, resetAt } = {}) => cause === 'quota' && Date.parse(resetAt) <= Date.now();
// 화면에 적는 실행의 상태입니다. 지난 기록에서는 한도가 풀렸는지가 뜻이 없으므로 한도로 멈췄다는 것까지만 말합니다.
export function pastStateKey(run, options) {
  const key = runStateKey(run, options);
  const cause = outcomeOf(run) ? run.outcome.cause : run?.error === 'QUOTA_LIMIT' && 'quota';
  return key === 'failed' && cause === 'quota' ? 'limited' : key;
}
// 지금 이어갈 수 있는 실행(마지막 실행이나 openRun)의 상태입니다. 한도가 풀렸으면 이어서 할 수 있는 일입니다.
export function openStateKey(run, options) {
  const key = pastStateKey(run, options);
  return key === 'limited' && limitIsOver(outcomeOf(run) || {}) ? 'limit_over' : key;
}

// 세션의 상태입니다. 목록의 한 줄과 방 전체를 모두 받습니다. 끝나지 않은 일(openRun)이 있으면 그 뒤에 질문만 주고받았어도 그 상태를 지킵니다.
export function sessionStateKey(room) {
  const key = storedStateKey(room);
  if (key !== 'failed') return key;
  // 목록의 한 줄에는 실행의 결과가 없어, 한도로 멈춘 세션이면 호스트가 그 표시(limited)와 아는 만큼의 풀리는 때(resetAt)를 함께 보냅니다. 보내지 않는 호스트의 줄은 실패로 남습니다.
  if (!room.run) return limitIsOver({ cause: 'quota', resetAt: room.resetAt }) ? 'limit_over' : room.limited || room.resetAt ? 'limited' : key;
  const open = [room.run, room.openRun].find(run => needsUser(runStateKey(run)));
  return open ? openStateKey(open) : key;
}
function storedStateKey(room) {
  if (!room) return 'idle';
  const run = room.run || room;
  if (['running', 'stopping'].includes(run.status)) return runStateKey(run, { approval: room.attention === 'approval' || Boolean(run.mcpPermissions?.length) });
  // 결과(outcome) 없이 저장된 예전 실행은 새 호스트도 '완료'로만 알려 줍니다. 실행이 함께 있으면 결과 카드와 같은 규칙으로 읽습니다.
  if (room.state === 'done' && room.run && !outcomeOf(room.run)) return runStateKey(room.run);
  if (Object.hasOwn(RUN_STATES, room.state)) return room.state;
  if (room.attention === 'reply' || run.awaitingReply) return 'reply';
  if (room.pendingPlan || room.plan?.status === 'pending') return 'plan';
  const own = runStateKey(run);
  if (run.outcome && needsUser(own)) return own;
  if (room.openRun) return runStateKey(room.openRun);
  if (['approval', 'failed', 'blocked'].includes(room.attention)) return room.attention;
  if (room.attention === 'review') return room.held ? 'blocked' : own === 'needs_fix' ? own : 'unverified';
  return own;
}

export const stateInfo = key => RUN_STATES[key] || RUN_STATES.idle;
// 사용자가 볼 일이 있는 상태를 급한 순서로 적습니다. 상태 그림, 결과 카드의 테두리, 알림이 같은 기준을 씁니다.
const attentionOrder = ['approval', 'reply', 'plan', 'failed', 'limit_over', 'needs_fix', 'merge_pending', 'blocked', 'interrupted', 'limited', 'unverified'];
export const attentionRank = key => attentionOrder.indexOf(key);
export const needsUser = key => attentionRank(key) >= 0;
export const mostUrgent = keys => attentionOrder.find(key => keys.includes(key)) || '';
// 답해야 이어지는 상태입니다. 끝난 실행의 결과와 달리 보는 것만으로는 해결되지 않습니다.
export const waitsForAnswer = key => ['approval', 'reply', 'plan'].includes(key);

// 끝난 뒤 할 일이 남지 않은 상태입니다. 목록과 검색 창의 그림은 회색입니다.
export const isSettled = key => ['done', 'accepted', 'answered', 'stopped', 'reverted'].includes(key);

// 해결하지 않은 일이 있는 세션입니다. 열어 봐도 남고, 이어서 끝내거나 되돌리거나 정리해야(settled) 빠집니다.
// 정리한 결과에는 서버가 attention을 비워 보냅니다. attention은 마지막 실행만 말하므로, 질문 뒤에 남은 일(openRun)과
// 끊긴 실행은 본 것을 적어 두는(seen) 호스트에서만 따로 셉니다.
export function isOpen(room) {
  const key = sessionStateKey(room);
  if (room.demo || room.settled || !needsUser(key)) return false;
  const left = typeof room.seen === 'boolean' && (room.openRun || key === 'interrupted');
  return waitsForAnswer(key) || Boolean(room.attention || left);
}

// 그 가운데 새로 볼 것입니다(탭 제목, 앱 아이콘). 답할 것은 답할 때까지, 결과는 볼 때까지(seen) 셉니다.
export const needsLook = room => isOpen(room) && (waitsForAnswer(sessionStateKey(room)) || room.seen !== true);

// 끝난 뒤 아직 열어 보지 않은 세션입니다. since는 이 화면이 읽은 것을 표시하기 시작한 시각이고, 그전에 끝난 것은 새 소식으로 치지 않습니다.
// 본 것을 적어 두지 않는 호스트는 seen을 보내지 않으므로 늘 false입니다.
export const isUnread = (room, since) => room.seen === false && !room.demo
  && !['running', 'stopping'].includes((room.run || room).status) && Date.parse(room.updatedAt) > Date.parse(since);

// 실행 중인 줄에 적는 단계입니다. 입력창 위 표시줄의 말(STAGES)보다 짧고, 목록에는 이 일곱 가지만 씁니다. 여기에 없는 단계는 일하는 중입니다.
const listSteps = {
  preparing: '준비 중', connecting: '준비 중', queued: '대기 중', mergeWait: '대기 중', decide: '계획 중', steer: '계획 중', plan: '계획 중',
  review: '검토 중', summary: '정리 중', merging: '정리 중', cleanup: '정리 중',
};
const runningStep = ({ status, progress: { stage } }) => (status === 'stopping' ? '정리 중' : isCheck(stage) ? '검사 중' : listSteps[stage] || '작업 중');
// 차례에는 '작업'을 붙입니다. 수만 있으면 상단 바의 '팀 2/3'과 같은 뜻으로 읽힙니다. 작업이 열 이상이면 이름의 자리를 지키려고 수만 적습니다. 팀은 셋까지입니다.
const runningPlace = ({ index, count }) => (count > 1 ? index + '/' + count : '');
function runningSide(room, { person, elapsed }) {
  const { stage, count, title, agent, command, startedAt, quietSince } = room.progress;
  const step = runningStep(room), place = runningPlace(room.progress);
  const time = quietSince ? elapsed(quietSince) + '째 응답이 없습니다' : elapsed(startedAt);
  return {
    text: quietSince ? RUN_STATES.silent.word : place && !isCheck(stage) ? (count > 9 ? '' : '작업 ') + place : step,
    title: [room.name, place && '작업 ' + place, (!place || !title) && step, title, person(agent), command, time].filter(Boolean).join(' · '),
    tone: quietSince ? RUN_STATES.silent.tone : 'quiet',
  };
}

// 실행 중인 줄을 검색 창에서 찾는 말입니다. 줄에 적힌 것과 도움말에 있는 단계입니다.
export const runningWords = room => {
  const place = room.progress && runningPlace(room.progress);
  return room.progress ? [runningStep(room), place, place && '작업 ' + place].filter(Boolean) : [];
};

// 줄의 그림입니다. 응답이 끊긴 세션에는 일하는 중으로 보이는 돌아가는 그림을 쓰지 않습니다.
export const rowIcon = room => (room.progress?.quietSince && !isOpen(room) ? RUN_STATES.silent.icon : stateInfo(sessionStateKey(room)).icon);
// 볼 일이 없는 줄의 그림은 회색입니다. 주의색과 빨간색의 그림은 '확인 필요'의 수와 응답이 끊긴 세션만큼만 있습니다.
export const isQuietRow = room => (needsUser(sessionStateKey(room)) ? !isOpen(room) : isSettled(sessionStateKey(room)));

// 목록 한 줄의 오른쪽 글입니다. 기다리는 세션은 언제인지보다 까닭이 먼저이고, 그때 시각(time)은 도움말(title)로 갑니다.
// filtered면 확인할 세션만 보는 중이라 나머지 줄도 상태를 적습니다. person(id)는 에이전트의 이름, elapsed(at)은 그때부터 걸린 시간입니다.
// 검토는 통과했고 테스트 결과만 없는 세션(quiet)은 볼 일이 아니어도 그 말을 조용히 적습니다. 무엇이 그런지는 호스트가 정합니다.
export function sessionSide(room, { filtered = false, time = '', person = () => '', elapsed = () => '' } = {}) {
  const { word, short = word, tone } = stateInfo(sessionStateKey(room));
  const open = isOpen(room);
  if (room.progress && !open && !room.demo) return runningSide(room, { person, elapsed });
  const told = (open || filtered || room.quiet) && word;
  const left = room.uncommitted > 0 && !open && `커밋하지 않은 파일 ${room.uncommitted}개`;
  const text = room.demo ? '데모' : told ? short : left ? '커밋 전' : time;
  return { text, title: [room.name, word, left, (told || left) && time].filter(Boolean).join(' · '), tone: open ? tone : 'quiet' };
}

// '미확인'은 읽지 않았다는 말로도 읽혀 바꿨습니다. 호스트가 글로 적어 둔 예전 기록도 지금 말로 보입니다.
export const renamed = text => String(text ?? '').replace(/^(구현 완료 · )?미확인(?= · |$)/u, '$1' + RUN_STATES.unverified.short);

// 일은 끝났고 확인만 남은 결과입니다. 까닭을 몰라도 '마치지 못했다'고 하면 상태 말(완료 · 검증 안 됨)과 어긋납니다.
const unproven = { title: '결과를 확인하지 못했습니다', next: lookText };
// 세션의 권한을 모두 켜도 허용되지 않는 요청의 까닭입니다. 나머지(사용자의 거절, 꺼진 권한 등)는 권한을 켜면 달라집니다.
const closedReasons = new Set(['forbidden', 'hidden', 'network', 'too_long', 'invisible', 'unreadable', 'lookup', 'read_only', 'question']);
// 전체 권한을 켠 에이전트는 묻지 않고 하는 일입니다. 안티그래비티와 따로 둔 작업 사본(run.worktree)에는 그 권한이 적용되지 않아 켜도 같은 자리에서 거절됩니다.
const wideReasons = new Set(['outside', 'file_outside', 'linked', 'moved', 'extra_access', 'too_many']);
const isClosed = ({ agent, reason }, run) => closedReasons.has(reason) || wideReasons.has(reason) && Boolean(agent === 'anti' || run.worktree);
// run은 그 실행입니다. 허용하지 않은 요청(refusedRequests)에 권한을 켜서 풀리는 것이 하나도 없으면 권한이 없다는 말은 사실이 아닙니다.
export function causeInfo(outcome, run = {}) {
  if (outcome?.cause === 'user_action' && outcome.state === 'blocked' && run.status === 'done') return PAGE_CAUSES.commit_left;
  const refused = outcome?.cause === 'permission_full' && run.refusedRequests || [];
  const unconnected = refused.filter(({ reason }) => reason === 'connector');
  if (refused.length && refused.every(row => unconnected.includes(row) || isClosed(row, run))) return unconnected.length ? PAGE_CAUSES.tool_missing : PAGE_CAUSES.request_closed;
  const cause = RUN_CAUSES[outcome?.cause] || (outcome?.cause ? RUN_CAUSES.unknown : null);
  return cause === RUN_CAUSES.unknown && outcome.state === 'unverified' ? unproven : cause;
}
