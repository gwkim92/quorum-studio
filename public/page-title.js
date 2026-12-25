// 화면을 보고 있지 않아도 알아야 할 것을 정합니다: 탭 제목, 볼 일이 있는 세션의 수, 알림 한 줄, 답이 끝났다는 안내.
// DOM 없이 쓰며 화면(app.js)과 테스트가 함께 씁니다. 상태 말과 까닭은 run-state.js에서 읽습니다.
import { RUN_CAUSES, causeInfo, needsLook, needsUser, sessionStateKey, stateInfo, waitsForAnswer } from './run-state.js';
import { changedCount, legacyCause, openList, resetText } from './run-card.js';
import { agentName, agentNames, permissionLabel, withGa } from './ui-format.js';

// 상태는 답해야 이어지는 것과 멈추는 중만 제목에 적습니다. 끝난 실행의 상태는 사이드바와 결과 카드가 말합니다.
// stage는 진행 중인 실행이 지금 하는 일이고, waiting은 waitingCount의 값입니다.
export function pageTitle({ name = '', state = 'idle', stage = '', waiting = 0 } = {}) {
  const parts = [waitsForAnswer(state) || state === 'stopping' ? stateInfo(state).word : stage, name].filter(Boolean);
  return (waiting ? `(${waiting}) ` : '') + (parts.length ? [...parts, 'Quorum'].join(' · ') : 'Quorum · Multi-Agent Studio');
}

export const waitingCount = (rooms = []) => rooms.filter(needsLook).length;

// ---------------------------------------------------------------------------------------------
// 세션 하나의 소식. before와 after는 같은 세션의 앞뒤 모습이고, 방 전체와 목록의 한 줄을 모두 받습니다.

const isLive = room => ['running', 'stopping'].includes((room.run || room).status);
// 목록의 한 줄은 승인 요청이 있다는 것만 알려 줍니다.
const requests = room => room.run?.mcpPermissions || (room.attention === 'approval' ? [{ id: '' }] : []);

// 방금 끝난 실행의 상태입니다. 그 전부터 남아 있던 일(openRun)은 새 소식이 아니므로, 뒤에 질문만 한 실행은 답한 것으로 봅니다.
// 검토는 통과했고 테스트 결과만 없는 실행(quiet)은 끝난 일로 알립니다.
function endingKey(room) {
  const key = sessionStateKey(room.run ? { ...room, openRun: null } : room);
  if (room.openRun && !room.run && room.status === 'done' && !waitsForAnswer(key)) return 'answered';
  return key === 'unverified' && (room.run ? room.run.outcome?.quiet : room.quiet) === true ? 'done' : key;
}

// 끝난 실행이 작업에만 까닭을 남겼으면 보류된 작업에서 읽습니다.
function endingCause({ run, tasks = [] }) {
  if (run.outcome) return causeInfo(run.outcome, run);
  const held = tasks.find(task => run.taskIds?.includes(task.id) && task.status === 'blocked' && task.blockedReason !== 'dependency');
  const cause = legacyCause({ ...run, blockedNeed: run.blockedNeed || held?.blockedNeed, blockedReason: run.blockedReason || held?.blockedReason });
  return cause === 'unknown' ? null : RUN_CAUSES[cause];
}

const endings = {
  reply: '답변을 기다리고 있습니다.', plan: '계획을 세웠습니다. 확인한 뒤 실행하세요.', answered: '답변이 도착했습니다.',
  done: '요청을 마쳤습니다.', accepted: '요청을 마쳤습니다.', failed: '요청을 마치지 못했습니다.', limited: '사용 한도에 도달해 멈췄습니다.', limit_over: '사용 한도가 풀려 이어서 진행할 수 있습니다.', interrupted: '앱이 다시 시작되면서 끊겼습니다.',
  needs_fix: '고칠 점이 남아 있습니다.', unverified: '작업은 마쳤지만 확인하지 못한 항목이 있습니다.',
  merge_pending: '작업 결과를 프로젝트에 반영하지 못했습니다.', blocked: '이어서 진행하려면 확인이 필요합니다.',
};
function endingText(room, key) {
  const outcome = room.run?.outcome;
  const cause = room.run && needsUser(key) && !waitsForAnswer(key) ? endingCause(room) : null;
  if (cause) {
    const left = openList(room.run).length;
    return [cause.title + '.', resetText(outcome?.resetAt) || (left ? `확인할 항목이 ${left}개 있습니다.` : '')].filter(Boolean).join(' ');
  }
  const changed = key === 'done' ? changedCount(outcome?.files) : 0;
  return endings[key] + (changed ? ` 파일 ${changed}개를 바꿨습니다.` : '');
}

// 명령이나 파일의 내용은 잠긴 화면에도 뜰 수 있으므로 적지 않습니다.
function requestText({ capability }) {
  if (capability === 'userAction') return '직접 하실 일이 있습니다.';
  return permissionLabel(capability) ? permissionLabel(capability) + '을 허용할지 정하세요.' : '이어서 진행하려면 승인이 필요합니다.';
}

// 알릴 일이 없으면 null입니다. 직접 중단한 실행은 이미 아는 일이므로 알리지 않습니다.
export function sessionNotice(before, after) {
  if (!before || before.id !== after.id || after.demo) return null;
  const notice = (key, body) => ({ id: after.id, key, title: after.name || '이름 없는 세션', body });
  if (isLive(after)) {
    const fresh = requests(after).find(({ id }) => !requests(before).some(old => old.id === id));
    return fresh ? notice('approval', requestText(fresh)) : null;
  }
  const key = endingKey(after);
  const news = isLive(before) ? Object.hasOwn(endings, key) : waitsForAnswer(key) && endingKey(before) !== key;
  return news ? notice(key, endingText(after, key)) : null;
}

// 화면 읽기 프로그램에 말할 소식입니다. 쓰는 중인 글은 계속 읽지 않게 하고, 답이 끝날 때마다 누가 답했는지만 한 번 말합니다.
// 실행이 끝났으면 답하지 못한 까닭은 결과가 말하고, 결과를 알리지 않는 '직접 중단'만 여기서 확인해 줍니다.
// 보관해 둔 작업을 불러오면 예전에 중단한 실행이 돌아오므로, 멈추는 중이었거나 그 때문에 끊긴 답이 새로 온 때만 중단으로 봅니다.
export function replyNews(before, after) {
  if (before?.id !== after?.id) return '';
  const known = new Set((before.messages || []).filter(entry => !entry.pending).map(entry => entry.id));
  const added = (after.messages || []).filter(entry => !entry.pending && !known.has(entry.id));
  const fresh = added.filter(entry => agentNames[entry.author]);
  const ended = isLive(before) && !isLive(after);
  const who = list => withGa([...new Set(list.map(entry => agentName(entry.author)))].join(', '));
  const answered = fresh.filter(entry => !entry.failure);
  const failed = ended ? [] : fresh.filter(entry => entry.failure);
  const stopped = ended && endingKey(after) === 'stopped' && (before.run?.status === 'stopping' || added.some(entry => entry.failure?.kind === 'stopped'));
  return [
    answered.length && who(answered) + ' 답했습니다.', failed.length && who(failed) + ' 답을 마치지 못했습니다.',
    stopped && '요청을 중단했습니다.',
  ].filter(Boolean).join(' ');
}
