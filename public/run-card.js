// 실행 결과 카드입니다. 실행 하나가 끝난 자리에 카드 하나만 두고 상태·까닭·남은 항목·바뀐 파일·다음 행동을 모읍니다.
// 상태 이름과 문구는 run-state.js에서만 읽습니다. 서버가 결과(run.outcome)를 보내지 않으면 남은 기록으로 같은 모양을 만듭니다.
import { PAGE_CAUSES, RUN_ACTIONS, RUN_CAUSES, causeInfo, discardWarning, limitIsOver, lookText, macWorkText, needsUser, openStateKey, pastStateKey, runStateKey, stateInfo } from './run-state.js';
import { agentName, dayTime, isBlockedFailure, permissionNames, withGa } from './ui-format.js';
import { splitFailureText } from './feed-groups.js';
import { changeLabel, countNodes, fileName, nameNode, pathNode } from './diff.js';
import { createStateMark, createTreeIcon } from './uistacks-ui.js';

// ---------------------------------------------------------------------------------------------
// 결과가 없는 기록(예전 호스트)을 같은 모양으로 읽습니다.

const reviewCauses = {
  stalled: 'defect', review_only: 'defect', plan_limit: 'defect', progress: 'defect', writer: 'defect',
  invalid_report: 'report_incomplete', evidence: 'report_incomplete', pending: 'report_incomplete',
  browser: 'browser_check', source_unreadable: 'source_changed', blocked: 'external',
};
const needCauses = { testShell: 'permission_tests', fullAccess: 'permission_full', computerUse: 'permission_full', userAction: 'user_action' };
const codeCauses = {
  STOPPED: 'stopped_user', INTERRUPTED: 'interrupted', RESTORED: 'stopped_user', TIMEOUT: 'timeout', QUOTA_LIMIT: 'quota',
  LOGIN_REQUIRED: 'login', OVERLOADED: 'overloaded', OFFLINE: 'offline', CONTEXT_FULL: 'context_full', MODEL_UNAVAILABLE: 'model_missing',
  CLAUDE_CANNOT_ASK: 'claude_unasked', CODEX_CANNOT_ASK: 'codex_unasked', CLI_MISSING: 'cli', CLI_START: 'cli', DISCONNECTED: 'cli', PERMISSION_REQUIRED: 'permission_full', PROJECT_ACCESS: 'permission_full',
  PROJECT_PREREQUISITES: 'project', VERIFY_FAILED: 'check_failed', VERIFY_INCOMPLETE: 'report_incomplete', TASK_UNVERIFIED: 'report_incomplete',
  WORKTREE_APPROVED_CHANGED: 'merge_changed',
};
const kindCauses = {
  timeout: 'timeout', quota: 'quota', connection: 'cli', permission: 'permission_full', external: 'external',
  project: 'project', conflict: 'merge_conflict', stopped: 'stopped_user',
};

export function legacyCause({ error, reviewStop, blockedNeed, blockedReason, failure } = {}) {
  return (error === 'REVIEW_BLOCKED' && reviewCauses[reviewStop])
    || needCauses[blockedNeed] || codeCauses[error] || codeCauses[failure?.code]
    || kindCauses[blockedReason] || kindCauses[failure?.kind] || 'unknown';
}

function legacyFiles(changes) {
  if (changes?.kind !== 'git' || !changes.files?.length) return null;
  return { count: changes.files.length, list: changes.files.map(file => ({ path: file.path, label: changeLabel(file) })) };
}

// 코드를 남기지 않은 실행의 까닭입니다. 중단은 사용자가 한 일이고, 끝났는데 고칠 것이 있으면 검사가 실패한 것입니다.
const stateCauses = { stopped: 'stopped_user', needs_fix: 'check_failed' };
// 아는 까닭이면 카드 첫 줄이 이미 말하므로 서버의 안내 문장은 모르는 까닭과 검토가 멈춘 까닭에만 덧붙입니다.
function legacyOutcome(run, reported) {
  const state = runStateKey(run);
  const known = legacyCause(run);
  const silent = known === 'unknown' && ['done', 'stopped'].includes(run.status);
  const cause = state === 'done' ? null : (silent && stateCauses[state]) || known;
  const hint = cause === 'unknown' || run.reviewStop ? run.failure?.hint : '';
  return { cause, code: run.error || null, detail: (state !== 'done' && reported) || hint || null, files: run.error === 'RESTORED' ? null : legacyFiles(run.changes) };
}

// 실패하거나 보류된 답변 하나의 상태와 까닭입니다. 본문(받은 내용)과 오류 문구도 나눠 돌려줍니다. 문제가 없으면 null입니다.
// run은 그 답변의 실행입니다. 다른 에이전트가 거절당한 요청은 이 답변의 까닭이 아닙니다.
export function replyTrouble(entry, run) {
  if (entry.pending || !(entry.failure || heldReply(entry))) return null;
  const { body, notice } = splitFailureText(entry);
  const code = entry.failure?.code || /\(([A-Z_]+)\)\s*$/u.exec(notice)?.[1];
  const cause = causeInfo(entry.failure, { ...run, refusedRequests: run?.refusedRequests?.filter(({ agent }) => agent === entry.author) }) || RUN_CAUSES[legacyCause({ ...entry, error: code })];
  const state = entry.interrupted && !entry.error ? 'stopped' : heldReply(entry) || isBlockedFailure(entry) ? 'blocked' : cause === RUN_CAUSES.quota ? 'limited' : 'failed';
  const text = notice.replace(/\s*\([A-Z_]+\)\s*$/u, '');
  return { state, body: isCutReport(body) ? '' : body, title: cause === RUN_CAUSES.unknown && text ? text : cause.title };
}
// 정해진 형식(JSON)으로 쓰다가 끊긴 답입니다. 읽을 수 있는 글이 아니므로 화면에 두지 않습니다.
function isCutReport(text) {
  if (!/^\s*\{\s*"[\w-]+"\s*:/u.test(text)) return false;
  try { JSON.parse(text); return false; } catch { return true; }
}
// 쓰는 중이지만 아직 읽을 수 있는 글이 아닌 답입니다. 정해진 형식으로 쓰는 답은 끝나야 글이 됩니다.
export const isUnreadableYet = entry => Boolean(entry?.pending) && (entry.text ? /^\s*\{/u.test(entry.text) : entry.composing === true);
// 답은 왔지만 맡은 작업이 보류된 메시지입니다.
export const heldReply = entry => Boolean(!entry.pending && !entry.failure && entry.taskStatus === 'blocked' && entry.blockedReason);

// 결과가 없는 실행에서 지금 누를 수 있는 동작입니다. 무엇이 가능한지는 화면(app.js)이 권한과 기록을 보고 알려 줍니다.
// enable은 켜야 할 권한의 이름이고, 나머지는 가능한지 여부입니다. 좁은 권한으로 이어갈 수 있으면 그쪽을 먼저 권합니다.
export function legacyActions(run, { enable = '', retry = false, undo = false, commit = false } = {}) {
  const list = [];
  const state = runStateKey(run);
  if (enable) list.push({ id: 'allow_tests_retry', label: permissionAction(enable), primary: true });
  else if (retry) {
    const defect = legacyCause(run) === 'defect';
    if (defect) list.push({ id: 'fix_findings', primary: true });
    list.push({ id: run.error === 'REVIEW_BLOCKED' ? 'retry_review' : 'resume', primary: !defect && needsUser(state) });
  }
  if (run.changes?.files?.length) list.push({ id: 'view_changes' }, ...(commit && state !== 'reverted' ? [{ id: 'commit' }] : []));
  if (undo) list.push({ id: 'undo' });
  return list;
}
export const permissionAction = name => (name === 'testShell' ? RUN_ACTIONS.allow_tests_retry.label
  : (permissionNames[name] || permissionNames.fullAccess) + ' 허용하고 이어서');

// 결과를 정리하면 달라지는 것이 있을 때만 두는 동작입니다. 정리하면 한도가 풀려도 스스로 이어가지 않고, 미뤄 둔 예약 실행이 다시 시작됩니다.
// 따로 둔 작업 사본이 있으면 그 사본을 반영하거나 버려야 예약 실행이 시작됩니다.
// 달라지는 것이 없어도, 이어가지 않기로 한 결과는 '확인 필요' 목록에서 뺄 수 있어야 합니다. '이대로 완료'가 있으면 그것으로 끝내고,
// 반영을 기다리는 결과는 반영하거나 버려야 끝납니다.
function settleActions(run, state, actions, { autoResume, heldJobs }) {
  if (autoResume) return [{ id: 'settle', label: '자동으로 이어가지 않기' }];
  if (heldJobs && !run.worktree) return [{ id: 'settle', label: '예약 실행 계속하기' }];
  const ends = state === 'merge_pending' || actions.some(({ id }) => id === 'accept');
  return needsUser(state) && !ends ? [{ id: 'settle', label: '확인 필요에서 빼기' }] : [];
}

// ---------------------------------------------------------------------------------------------
// 카드에 적을 내용

const fileLabels = { A: '새 파일', D: '삭제', R: '이름 바꿈', M: '변경' };
// 상태 말만으로 충분하거나 질문·계획·승인처럼 따로 그리는 상태입니다.
const cardless = new Set(['idle', 'running', 'stopping', 'queued', 'approval', 'reply', 'plan']);

// 서버는 내용을 보이지 않는 파일(.env 등)을 목록과 따로 세어(hidden) 보냅니다. 바뀐 파일의 수는 둘을 더한 것입니다.
export const changedCount = files => (files?.count || 0) + (files?.hidden || 0);

// 목록을 여는 줄은 첫 파일의 이름(name)을 부릅니다. 부를 이름이 없거나 되돌리지 못한 파일이면 title이 수만 말합니다.
function filesView(files, state) {
  const count = changedCount(files);
  if (!count) return null;
  const list = (files.list || []).map(file => ({ path: file.path, label: file.label || fileLabels[file.status] || fileLabels.M, added: file.added ?? null, removed: file.removed ?? null }));
  return {
    ...(state === 'reverted' ? { title: `되돌리지 않은 파일 ${count}개` } : { title: `파일 ${count}개`, name: list[0] ? fileName(list[0].path) : '' }), count, added: files.added ?? null, removed: files.removed ?? null, hidden: files.hidden || 0, list,
  };
}

// 무엇을 확인했는지는 어느 카드에서나 같은 말로 적습니다: '테스트 3개 통과 · 작업 전부터 실패 1개'
export function checksText(checks) {
  if (!checks) return '';
  // 작업 전에도 실패한 테스트는 이번 작업의 실패와 다른 말로 적습니다.
  const old = checks.failedBefore || 0;
  const [passed, ...others] = [[checks.passed, '통과'], [checks.failed - old, '실패'], [checks.skipped, '건너뜀']].map(([n, word]) => (n > 0 ? n + '개 ' + word : ''));
  // 작업 사본에는 Git이 무시하는 파일이 없을 수 있어, 거기서 실패한 테스트가 프로젝트에서도 실패한다고 말할 수 없습니다.
  const place = checks.inCopy ? '작업 사본에서 ' : '';
  const parts = [passed, old && `${place}작업 전부터 실패 ${old}개`, ...others].filter(Boolean);
  return ((/^\d/u.test(parts[0]) ? '테스트 ' : '') + parts.join(' · ') || '결과 없음') + (checks.source === 'agent' ? ' · 에이전트 보고' : '');
}

const resumeLater = '한도가 풀리면 여기에 ‘이어서 진행’ 버튼이 나옵니다.';
const resumeYourself = '한도가 풀린 뒤 ‘이어서 진행’을 눌러야 이어집니다.';
// 알림 한 줄에 적는 풀리는 때입니다. 모르면 빈 글자입니다.
export function resetText(resetAt, now = new Date()) {
  const at = dayTime(resetAt, now);
  if (!at) return '';
  return Date.parse(resetAt) <= now.getTime() ? '한도가 풀렸습니다.' : `${at}에 한도가 풀립니다.`;
}

// 일을 다시 시작하지 않는 동작입니다. 지난 실행의 카드에는 이것만 둡니다.
const settled = new Set(['view_changes', 'commit', 'undo', 'redo']);

// 따로 보관한 결과(room.savedTrees의 한 줄)에서 할 수 있는 동작입니다. 남은 작업이 있으면 먼저 불러온 뒤 이어서 진행합니다.
export const savedActions = saved => (saved?.actions || []).map(({ id }) => ({ id: id === 'resume' ? 'restore_copy' : id })).filter(({ id }) => RUN_ACTIONS[id]);

// 서버가 고른 동작에서는 무엇인지(id)와 기본인지(primary)만 받습니다. 버튼의 이름과 되묻기는 화면이 정합니다.
// enable은 이 실행이 멈춘 까닭인 권한을 켜고 이어가는 버튼의 이름입니다. 켜기 전에는 이어가도 다시 멈추므로 기본 동작이 됩니다.
function hostActions(outcome, enable) {
  const named = id => outcome.state === 'unverified' && RUN_ACTIONS[id].unverified;
  const sent = (outcome.actions || []).filter(({ id }) => Object.hasOwn(RUN_ACTIONS, id))
    .map(({ id, primary }) => ({ id, primary: primary === true && !enable, ...(named(id) && { label: named(id) }) }));
  return enable ? [{ id: 'enable_retry', label: enable, primary: true }, ...sent] : sent;
}

// 짝지은 기기의 요청으로는 할 수 없는 동작입니다. 눌러도 Mac에 묻지 않고 거절됩니다.
// 되돌리기는 파일별 기록(run.undo)이 없으면 실행 전체를 되돌리므로 그때만 뺍니다.
const macOnly = new Set(['allow_tests_retry', 'enable_retry', 'settle', 'merge_retry', 'restore_copy', 'keep_copy', 'discard_copy']);
// 원격 접속(remote)에서 누를 수 있는 동작(list)과, 뺀 일을 Mac에서 할 수 있다고 알리는 문장(macText)으로 나눕니다.
export function reachable(actions, run, remote) {
  const closed = ({ id }) => remote && (macOnly.has(id) || id === 'undo' && !run.undo);
  return { list: actions.filter(action => !closed(action)), macText: macWorkText(actions.filter(closed).map(({ id }) => id)) };
}

// 지금 할 수 있는 동작을 고릅니다. 되돌린 파일이 있으면 언제든 다시 가져올 수 있습니다.
function offered(run, { current, actions, committable, saved, enable }) {
  const given = run.outcome ? hostActions(run.outcome, enable) : actions || (run.changes?.files?.length ? [{ id: 'view_changes' }] : []);
  const list = [...savedActions(saved), ...given.filter(({ id }) => (current || settled.has(id)) && (id !== 'commit' || committable))];
  return run.undo?.undone && !list.some(({ id }) => id === 'redo') ? [...list, { id: 'redo' }] : list;
}

// 되돌리거나 버리는 동작입니다. 늘 줄이나 목록의 끝에 바탕 없이 떼어 둡니다(apart).
const lastActions = new Set(['undo', 'redo', 'discard_copy']);
// 모르는 동작(더 새로운 호스트)과 넘겨받을 에이전트가 없는 동작은 그리지 않습니다. 기본 동작 다음에는 바뀐 것을 보는 버튼이 옵니다.
// 한도가 풀렸으면(over) 하던 에이전트가 이어가는 것이 기본입니다. 풀리는 때를 알고 기다리는 중이면(waiting) 이어가도 다시 멈추므로 되돌리기 앞까지 미룹니다(early).
function actionList(actions, agents, { over, waiting }) {
  const resumes = over && actions.some(({ id }) => id === 'resume');
  return actions.map(action => ({ ...RUN_ACTIONS[action.id], ...action }))
    .filter(({ id, label }) => label && (id !== 'switch_agent' || agents.length))
    .map(({ id, label, primary = false, confirm = false }) => ({
      id, label, primary: resumes ? id === 'resume' : primary, confirm, ...(waiting && id === 'resume' && { early: true }), ...(lastActions.has(id) && { apart: true }),
    }));
}
const inOrder = list => {
  const rank = ({ id, primary, early, apart }) => (primary ? 0 : apart ? 4 : early ? 3 : id === 'view_changes' ? 1 : 2);
  return [...list].sort((a, b) => rank(a) - rank(b));
};

// 한도로 멈춘 실행에서 누가 무엇을 하다 멈췄는지입니다. 바뀐 파일이 있으면 카드의 파일 목록이 말합니다.
function haltedText(run, agent, files) {
  if (!agent) return '';
  const task = (run.taskResults || []).findLast(item => item.agent === agent && item.status !== 'done' && item.title);
  return `${withGa(agentName(agent))} ${task ? `‘${task.title}’ 작업을 ` : '요청을 처리'}하다 멈췄습니다.${task && !files ? ' 바뀐 파일은 없습니다.' : ''}`;
}

// 다음에 누를 버튼 하나를 채웁니다. 끝난 결과와 조용한 결과(quiet)에서는 바뀐 것을 보는 일이 먼저이고, 커밋까지 끝났으면(uncommitted: 0) 재촉하지 않습니다.
// 한도가 풀리면 스스로 이어가는 결과(goesOn)는 기다리면 되므로 채우지 않습니다.
// 호스트가 고르지 않았으면 이어가는 동작이 하나뿐일 때 그것을, 확인하지 못한 결과에서는 변경 보기를 채웁니다. 허용하고 확인하는 버튼은 조용한 결과에서 그 옆에 둡니다.
const finished = new Set(['done', 'accepted']);
function withStrong(list, state, { quiet, uncommitted, goesOn }) {
  const only = id => list.map(action => ({ ...action, primary: action.id === id }));
  if (goesOn) return only('');
  const views = list.some(({ id }) => id === 'view_changes');
  if ((finished.has(state) || quiet && uncommitted !== 0) && views) return only(uncommitted === 0 ? '' : 'view_changes');
  if (list.some(({ primary }) => primary)) return list;
  const going = list.filter(({ id, early }) => goingOn.has(id) && !early);
  return going.length === 1 ? only(going[0].id) : state === 'unverified' ? only('view_changes') : list;
}
// 커밋이 다음에 할 일인 결과입니다. 통과하지 못한 결과는 카드의 버튼(고치고 다시 검토 등)이 먼저이므로 변경 보기의 커밋을 채우지 않습니다.
export const commitsNext = run => run?.outcome?.quiet === true || !needsUser(runStateKey(run)) || causeInfo(run.outcome, run) === PAGE_CAUSES.commit_left;

// 작업 패널이 변경 보기를 보이는 동안에는 커밋과 되돌리기가 그 머리 줄에 있습니다. 같은 버튼을 두 곳에 두지 않습니다.
// 채운 버튼도 카드와 패널을 통틀어 하나입니다. 끝난 결과에서는 패널의 커밋이, 통과하지 못한 결과에서는 카드의 버튼이 그것입니다.
const inPanel = { this: new Set(['commit', 'undo', 'redo']), other: new Set(['commit']) };
const besidePanel = (list, reading) => (reading ? list.filter(({ id }) => !inPanel[reading].has(id))
  .map(action => (action.id === 'view_changes' ? { ...action, primary: false, ...(reading === 'this' && { expanded: true }) } : action)) : list);

// 결과가 아니라 진행 과정을 말하는 안내입니다. 카드에는 두지 않고 실행 정보 안에 적습니다.
const wayNotes = new Set(['작업을 나누지 못해 요청 전체를 한 번에 진행했습니다.']);

// 되돌리기와 관련해 버튼만으로 알 수 없는 것을 적습니다. 서버가 되돌릴 수 없다고 이미 알렸으면(told) 되풀이하지 않습니다.
function undoNotes(run, state, files, { current, list, told }) {
  if (state === 'reverted') return [];
  if (run.undo?.undone) return [`파일 ${run.undo.undone}개를 되돌렸습니다.`];
  // 따로 둔 작업 사본의 변경은 프로젝트를 아직 바꾸지 않았습니다.
  const untouched = run.worktree || state === 'merge_pending';
  const saved = run.undo || run.checkpoint || list.some(({ id }) => id === 'undo');
  const known = told.some(text => text.includes('되돌릴 수 없'));
  return current && run.outcome && files && !untouched && !saved && !known ? ['바꾸기 전 내용이 저장되지 않아 이 화면에서 되돌릴 수 없습니다.'] : [];
}

// 고칠 점은 첫 문장이 제목으로, 전체가 근거로 옵니다. 같은 말을 두 번 적지 않게 근거에는 나머지만 남기고, 잘렸거나 낱말 중간에서 끝난 제목은 전체 문장으로 바꿉니다.
function openText({ label, evidence, command }) {
  const text = evidence || '';
  const start = label.replace(/…$/u, '');
  if (!text.startsWith(start)) return { label, evidence: text, command };
  const rest = text.slice(start.length);
  const whole = start === label && (!rest || /[.!?]$/u.test(label) || /^[\s.,:;!?]/u.test(rest));
  return whole ? { label, evidence: rest.replace(/^[\s.,:;!?]+/u, '').trim(), command } : { label: text, evidence: '', command };
}

// 서버는 확인한 기준이 없으면 '요청한 작업'이나 요청의 문장을 항목의 이름으로 보냅니다. 요청을 통째로 되풀이하는 이름은 무엇을 확인하지 못했는지 말하지 않습니다.
// 요청의 일부만 남았으면 어느 부분인지가 내용이므로 그대로 둡니다.
const namelessItems = new Set(['요청한 작업', '요청한 결과']);
// 호스트가 스스로 적은 항목입니다. 이름은 종류일 뿐이고, 까닭은 여러 까닭을 이은 것이 아니라 한 덩어리의 글입니다.
const hostItems = new Set(['project-check', 'left-open']);
const askedLabel = '요청 내용: ';
const inOneLine = text => String(text || '').replace(/\s+/gu, ' ').trim();
function repeatsRequest(items, request) {
  let left = inOneLine(request);
  for (const { label } of items) {
    const part = inOneLine(label.slice(askedLabel.length));
    const start = part.replace(/…$/u, '');
    const at = start ? left.indexOf(start) : -1;
    if (at < 0) return false;
    const after = left.slice(at + start.length);
    // 잘린 이름은 그 문장의 끝까지 말한 것으로 봅니다.
    left = left.slice(0, at) + (start === part ? after : after.replace(/^[^.!?]*/u, ''));
  }
  return items.length > 0 && !/[\p{L}\p{N}]/u.test(left);
}

// 지적과 요구사항이 같은 까닭을 말하는지 봅니다. 같은 파일을 대며 같은 낱말로 적었을 때만 그렇게 봅니다. 뜻이 비슷한지는 짐작하지 않습니다.
const filePath = /[\w@.-]*[/.][\w@/.-]*\w/gu;
function saidOf(text) {
  const files = new Set(String(text || '').match(filePath) || []);
  return { files, words: new Set(String(text || '').replace(filePath, ' ').split(/[^\p{L}\p{N}]+/u).filter(Boolean)) };
}
const within = (some, all) => some.size > 0 && [...some].every(item => all.has(item));
function sameCause(evidence, said) {
  const [mine, other] = [saidOf(evidence), saidOf(said.join(' '))];
  return within(mine.files, other.files) && within(mine.words, other.words);
}

// 새로 실패한 테스트를 부르는 말입니다(호스트가 쓰는 말 그대로). 무엇이 잘못됐는지 가장 분명하므로 항목의 첫 줄이 됩니다.
const namesTest = /^(?:새로 실패한 테스트|작업 전 검사에 없던 실패|아직 실패하는 테스트): /u;
const once = list => [...new Set(list.filter(Boolean))];

// 남은 항목입니다. 지적과 요구사항, 실패한 검사는 명령과 까닭이 모두 맞을 때만 한 항목으로 모읍니다. 하나만 같으면 서로 다른 문제입니다.
// 한쪽이 비어 있으면 나머지 하나로 견주고, 그렇게 맞는 항목이 둘 이상이면 어느 것인지 모르므로 따로 둡니다.
// label은 무엇이 잘못됐는지, evidence는 어디이고 왜인지, unmet은 그 때문에 지키지 못한 조건입니다. 조건은 '키보드로 닫을 수 있다'처럼 바라던 모습이라 그대로 두면 된 것으로 읽힙니다.
// told는 항목마다 적지 않고 결과에 한 번 적어 온 까닭입니다. untested는 테스트를 하지 못했다고 카드가 이미 말하는지입니다.
export function openList({ outcome, request } = {}, { told = '', untested = false } = {}) {
  const items = (outcome?.open || []).filter(item => item.label);
  const asked = items.filter(({ label }) => label.startsWith(askedLabel));
  const nameless = new Set([...items.filter(({ id, label }) => hostItems.has(id) || namelessItems.has(label)), ...(repeatsRequest(asked, request) ? asked : [])]);
  const word = outcome?.state === 'needs_fix' ? '못 지킨 조건' : '확인 못 한 조건';
  const rows = items.map((item, at) => {
    const text = nameless.has(item) ? { label: '', evidence: item.evidence || '' } : openText(item);
    const [name, reason] = [text.label, text.evidence || told];
    const defect = item.kind === 'defect', requirement = item.kind === 'requirement';
    return { at, defect, command: item.command || '', said: once(defect ? [name, reason] : hostItems.has(item.id) ? [reason] : reason.split(' · ')), names: defect || requirement ? [] : [name], unmet: requirement ? [name] : [] };
  });
  // 까닭은 한쪽이 다른 쪽에 모두 들어 있으면 같습니다. 호스트는 실패한 테스트의 이름을 그 앞에 붙여 보냅니다.
  const agree = (a, b) => a.command === b.command || !a.command || !b.command;
  const inside = (a, b) => a.said.every(text => b.said.includes(text));
  const fits = (a, b) => agree(a, b) && (inside(a, b) || inside(b, a)) && Boolean(a.said.length && b.said.length || a.command && b.command);
  const exact = (a, b) => fits(a, b) && a.command === b.command && !a.said.length === !b.said.length;
  // 빈 것이 있는 항목은 나중에 봅니다. 그래야 보낸 차례와 상관없이 같은 항목끼리 모입니다.
  const stage = row => (row.defect ? 0 : row.command && row.said.length ? 1 : 2);
  const entries = [];
  for (const row of [...rows].sort((a, b) => stage(a) - stage(b))) {
    // 명령뿐인 항목은 그 명령을 부른 항목이 있으면 새로 말하는 것이 없습니다.
    if (!once([...row.said, ...row.names, ...row.unmet]).length && entries.some(({ command }) => command === row.command)) continue;
    const near = entries.filter(entry => fits(row, entry));
    const finding = entries.find(entry => entry.defect && agree(row, entry) && sameCause(row.said.join(' · '), entry.said));
    const entry = !row.defect && (finding || near.find(item => exact(row, item)) || near.length === 1 && near[0]);
    if (!entry) { entries.push(row); continue; }
    entry.command ||= row.command;
    for (const key of finding ? ['names', 'unmet'] : ['said', 'names', 'unmet']) entry[key].push(...row[key]);
  }
  const shown = entries.sort((a, b) => b.defect - a.defect || a.at - b.at).map(row => {
    const { defect, command } = row;
    // 명령만 부르는 까닭은 다른 말이 없을 때 명령을 빼고 남깁니다. 명령은 따로 적습니다.
    const bare = text => (command && text.endsWith(': ' + command) ? text.slice(0, -command.length - 2) : text);
    // 까닭은 온 그대로 견주고, 카드가 이미 말한 까닭(untested)은 그릴 때만 뺍니다.
    const [said, names, unmet] = [row.said, row.names, row.unmet].map(part => part.filter(text => !(untested && onlyUntested(text, command))));
    const own = once(said).filter(text => bare(text) === text);
    const lines = (own.length ? own : once(said.map(bare))).sort((a, b) => namesTest.test(b) - namesTest.test(a));
    const [label = '', ...rest] = lines.length && (defect || unmet.length) ? lines : [...lines, ...once(names)];
    return { label, rest, command, unmet: once(unmet), word };
  });
  // 다른 항목의 첫 줄이 이미 말한 것은 덧붙이는 줄에 다시 적지 않습니다.
  return shown.map(({ rest, ...entry }) => ({ ...entry, evidence: rest.filter(text => shown.every(({ label }) => label !== text)).join(' · ') })).filter(saysAny);
}
const saysAny = ({ label, command, unmet }) => label || command || unmet.length;

// 테스트를 하지 못했다는 말뿐인 문장입니다. 카드의 첫 줄이 이미 그 까닭을 말하므로 항목마다 되풀이하지 않습니다. 다른 말이 섞여 있으면 그대로 둡니다.
const notDone = /^(?:못|않|없)[가-힣]*$/u;
const testWord = /^(?:(?:프로젝트|테스트|빌드|검사|명령|실행|허용|권한|결과|확인|검증)(?:[이가은는을를의도]|하지|되지|하면|할)?|[이가은는을를]|수|있습니다)$/u;
function onlyUntested(text, command) {
  const words = (text || '').replace(command || '', ' ').split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  return words.some(word => notDone.test(word)) && words.every(word => notDone.test(word) || testWord.test(word));
}

// 이어갈 버튼이 없는데 이어서 진행하라고 하거나, 바뀐 파일이 없는데 바뀐 내용을 확인하라고 하면 할 수 없는 일을 시키게 됩니다.
const goingOn = new Set(['resume', 'retry_review', 'fix_findings', 'switch_agent', 'allow_tests_retry', 'enable_retry', 'merge_retry', 'restore_copy']);
const macPermission = '권한은 Quorum을 실행 중인 Mac에서 허용하세요.';
const macTools = 'MCP 도구는 Quorum을 실행 중인 Mac에서 연결하세요.';
// 이어서 진행하는 실행에는 새로 고른 도구가 연결되지 않습니다.
const toolsHelp = 'MCP 도구가 필요하면 설정의 연결(MCP)에서 고른 뒤 /work로 요청하세요.';
// 다른 기기와 공유하는 동안 호스트가 버튼을 빼면 outcome.notes에 이 말과 함께 원격 접속을 끄면 다시 나타난다고 적어 보냅니다.
const sharedNote = '다른 기기와 공유하는 동안';
function nextText(cause, state, list, files, { autoResume, goesOn, waiting, remote, shared }) {
  // 한도가 풀리면 스스로 이어간다는 말은 머리가 합니다. 눌러야 하면 버튼이 언제 어디에 있는지 적습니다.
  if (goesOn) return '';
  if (cause === RUN_CAUSES.quota && list.some(({ id }) => id === 'resume')) return waiting ? resumeLater : resumeYourself;
  if (!cause || !cause.always && list.some(({ primary }) => primary)) return '';
  if (remote && [RUN_CAUSES.permission_tests, RUN_CAUSES.permission_full].includes(cause)) return macPermission;
  if (cause === PAGE_CAUSES.commit_left) return !list.some(({ id }) => id === 'commit') && list.some(({ id }) => id === 'accept') ? cause.next : '';
  if (cause === PAGE_CAUSES.limit_over && autoResume) return '';
  const { next, again } = cause;
  const canGoOn = list.some(({ id }) => goingOn.has(id));
  if (next === lookText) return files ? lookText : canGoOn || shared ? '' : RUN_CAUSES.unknown.again;
  if (canGoOn || !again) return next;
  // 일은 끝났고 확인만 남았으면 처음부터 다시 시키지 않습니다.
  if (state === 'unverified' && files) return lookText;
  // 빠진 버튼을 되찾으면 이어갈 수 있습니다. 요청을 다시 보내면 처음부터 다시 합니다.
  return shared && !cause.always ? '' : again;
}
// 이어갈 수 있는 카드에서 누를 버튼의 이름입니다. 없으면 빈 글자입니다.
export function goingOnLabel(model) {
  const able = (model?.actions || []).filter(({ id, early }) => goingOn.has(id) && !early);
  const action = able.find(({ primary }) => primary) || able[0];
  return action ? actionLabel(action, model.agents) : '';
}
const actionLabel = ({ id, label }, agents) => (id === 'switch_agent' && agents.length === 1 ? agents[0].name + '에게 넘겨 이어서' : label);
const sameText = (a, b) => a.replace(/\.$/u, '') === b.replace(/\.$/u, '');

const asSentence = text => (/[.!?…]$/u.test(text) ? text : text + '.');
// 머리는 결과의 내용을 말합니다. 상태 말이 이미 한 말(실패했다, 중단했다, 고칠 것이 있다, 한도에 도달했다)은 되풀이하지 않습니다. 할 말이 없으면 빈 글자이고, 카드는 까닭을 적습니다.
// 커밋은 아는 만큼만 말합니다. 내용을 보이지 않는 파일(hidden)은 커밋했는지 알 수 없습니다. 남은 파일이 없는데 호스트가 아직 커밋을 권하면 커밋하지 않고 버린 파일이 있을 수 있습니다.
function headText(state, { current, outcome, uncommitted, stopped, limit, ended, left, none }) {
  const count = changedCount(outcome.files), hidden = outcome.files?.hidden || 0;
  if (state === 'reverted') return '바꾼 파일이 작업 전으로 돌아갔습니다';
  if (stopped && count && current) return `바꾼 파일 ${count}개는 그대로 있습니다`;
  const all = uncommitted === 0 && outcome.commits?.length && !hidden && !outcome.actions?.some(({ id }) => id === 'commit');
  const commit = !uncommitted ? (all ? ' · 커밋함' : '') : uncommitted >= count - hidden ? ' · 커밋 전' : ` · ${uncommitted}개 커밋 전`;
  if ((ended || stopped) && count) return `파일 ${count}개를 바꿨습니다` + commit;
  return none ? '바꾼 파일 없음' : limit || (left ? `${state === 'needs_fix' ? '검토에서 찾은 문제' : '확인하지 못한 항목'} ${left}개` : '');
}

// 남은 항목이나 검사 줄이 이미 말하는 까닭입니다. 머리가 다른 말을 할 때 다시 적지 않습니다.
const saidByItems = new Set([RUN_CAUSES.defect, RUN_CAUSES.check_failed, RUN_CAUSES.check_changed, RUN_CAUSES.unknown]);
// 검사 줄이 수로 말하는 것을 결과의 까닭이 글로 되풀이한 문장입니다.
const countsText = /^(?:작업 사본에서 )?(?:테스트 \d+개가 통과했(?:습니다\.|고, ))?(?:(?:작업 사본에서 )?작업 전부터 실패한 테스트 \d+개만 남았습니다\.)?/u;
const fewerTests = /^작업 전보다 (실행된 테스트가 \d+개 줄었습니다)\.?$/u;

// run: 끝난 실행, current: 지금 이어갈 수 있는 실행인지, actions: 결과가 없는 실행에 화면이 고른 동작, committable: 커밋하지 않은 파일이 남았는지,
// agents: 넘겨받을 수 있는 에이전트 id, reported: 결과가 없는 실행에서 담당자가 적은 까닭, autoResume: 한도가 풀리면 호스트가 스스로 이어가는지(outcome.resumes),
// asked: 답을 받지 못한 채 남은 질문, heldJobs: 이 결과 때문에 미뤄 둔 예약 실행이 있는지, canSettle: 결과를 정리했다고 적는 호스트인지, saved: 이 결과를 따로 보관한 기록,
// enable: 결과를 보내는 호스트의 실행에서 켜야 이어갈 수 있는 권한의 버튼 이름, limited: 사용 한도에 걸린 에이전트 id, remote: 원격 접속인지, dropped: 사용자가 '확인 필요'에서 뺐는지. 뺀 카드는 틀을 지키고 색과 기본 버튼만 거둡니다.
// uncommitted: 이 실행이 바꾼 파일 가운데 커밋하지 않은 것의 수. 모르면 비워 둡니다.
// reading: 작업 패널에서 이 실행('this')이나 다른 것('other')의 변경을 보고 있는지. 그릴 것이 없으면 null입니다.
export function runCard(run, { current = false, actions, committable = true, agents = [], busy = false, reported = '', asked = [], autoResume = false, heldJobs = false, canSettle = false, saved, enable = '', limited = '', remote = false, dropped = false, reading = '', uncommitted } = {}) {
  const state = runStateKey(run);
  // 버린 결과는 서버가 어디에 보관했는지와 함께 대화에 한 줄로 적습니다.
  if (cardless.has(state) || run.copy === 'discarded') return null;
  const outcome = run.outcome || legacyOutcome(run, reported);
  const files = filesView(outcome.files, state);
  const told = (outcome.notes || []).filter(text => !wayNotes.has(text));
  const facts = Boolean(files || outcome.commits?.length || run.undo?.undone || told.length || outcome.checks);
  const given = offered(run, { current, actions, committable, saved, enable });
  const settle = canSettle ? settleActions(run, state, given, { autoResume, heldJobs }) : [];
  const { list: allowed, macText } = reachable([...given, ...settle], run, remote);
  const over = current && limitIsOver(outcome);
  const shownState = current ? openStateKey(run) : pastStateKey(run);
  const limitEnds = current && !over && outcome.cause === 'quota' ? dayTime(outcome.resetAt) : '';
  const list = actionList(allowed, agents, { over, waiting: Boolean(limitEnds) });
  if (!facts && (state === 'done' || state === 'answered' && !(current && list.length))) return null;
  const refused = run.refusedRequests || [];
  // 전체 권한을 켜는 버튼은 이름이 다르고, 누르면 따로 묻습니다.
  const { label: testsLabel, unverified: checkLabel, effect } = RUN_ACTIONS.allow_tests_retry;
  const allows = list.some(({ label }) => [testsLabel, checkLabel].includes(label));
  // 켜야 할 권한(enable)이 따로 있으면 그 권한이 까닭입니다.
  const reason = outcome.cause === 'stopped_user' ? null : current && state === 'blocked' && asked.length ? PAGE_CAUSES.question : over ? PAGE_CAUSES.limit_over
    : causeInfo({ cause: outcome.cause, state }, enable ? { status: run.status } : run);
  const untested = state === 'unverified' && [RUN_CAUSES.permission_tests, RUN_CAUSES.tests_unavailable].includes(reason);
  const cause = untested && allows ? PAGE_CAUSES.tests_off : reason;
  // 답을 받거나 커밋해야 끝나는 실행의 안내입니다. 사용자가 할 일이므로 다른 안내보다 크게 보입니다.
  const waits = current && [RUN_CAUSES.user_action, PAGE_CAUSES.commit_left].includes(cause);
  const ask = cause === PAGE_CAUSES.question ? asked : waits && outcome.detail ? [outcome.detail] : [];
  const refusedItems = refused.map(({ request, text }) => ({ label: text, evidence: '', command: request })).filter(item => item.label);
  const stuck = [PAGE_CAUSES.request_closed, PAGE_CAUSES.tool_missing].includes(cause);
  // 까닭을 알 수 없는 실패에서는 답변이 말한 까닭이 유일한 단서입니다. 카드가 그 답변을 대신하므로 카드에 적습니다.
  // 한도에서는 카드가 다 말하므로 제공사의 글(영어)은 실행 정보로 갑니다.
  const provider = outcome.cause === 'quota' ? outcome.detail || '' : '';
  // 검토는 통과했고 테스트 결과만 없는 실행입니다. 까닭이 항목이 아니라 결과에 적혀 오면 항목들의 까닭입니다.
  const quiet = outcome.quiet === true;
  const listed = openList(run, { untested, told: quiet && !untested && outcome.detail || '' });
  // 확인한 명령은 머리 아래 한 줄이 말합니다. 결과가 없으면 확인하려던 명령을 적습니다. 두 명령이 남았으면 항목마다 제 명령을 적습니다.
  const command = outcome.checks ? outcome.checks.command || '' : untested && listed.find(item => item.command)?.command || '';
  const checks = state !== 'reverted' && (outcome.checks || command) ? { command, text: outcome.checks ? checksText(outcome.checks) : '결과 없음' } : null;
  const several = once(listed.map(item => item.command)).length > 1;
  // 조용한 결과에 까닭이 하나뿐이면 검사 줄 아래의 한 문장이 되고, 항목에는 조건과 명령만 남습니다.
  const reasons = quiet && !untested ? once(listed.map(({ label, evidence }) => [label, evidence].filter(Boolean).join(' · '))) : [];
  const single = reasons.length === 1 ? reasons[0] : '';
  const left = listed.map(item => ({ ...item, ...(single && { label: '', evidence: '' }), ...(checks && !several && item.command === command && { command: '' }) })).filter(saysAny);
  const open = [...(stuck ? refusedItems : []), ...left];
  const said = [single, ...open.flatMap(({ label, evidence }) => [label, evidence, ...evidence.split(' · ')])].filter(Boolean);
  const saidIn = text => said.some(part => part.includes(text.replace(/…$/u, '')));
  // 결과에 적혀 온 까닭은 보이는 항목과 검사 줄이 다 말했을 때만 뺍니다.
  const unsaid = text => !saidIn(text) && /[\p{L}\p{N}]/u.test(said.reduce((rest, part) => rest.replace(part, ''), checks ? text.replace(countsText, '') : text));
  const why = [provider || untested && onlyUntested(outcome.detail, command) ? '' : outcome.detail, outcome.cause === 'unknown' ? reported : '']
    .find(text => text && unsaid(text) && !sameText(text, cause?.title || '')) || '';
  // 누구의 한도인지 알아야 다른 에이전트에게 넘기는 버튼이 말이 됩니다.
  const byLimit = [RUN_CAUSES.quota, PAGE_CAUSES.limit_over].includes(cause);
  const whose = limited && byLimit ? agentName(limited) + '의 ' : '';
  const halted = byLimit ? haltedText(run, limited, files) : '';
  const goesOn = current && autoResume && byLimit && !over;
  // 머리가 세는 항목입니다. 검토 없이 프로젝트 검사만 실패했으면 검토에서 찾은 것이 아니므로 까닭이 머리입니다.
  const counted = !quiet && (state === 'unverified' || state === 'needs_fix' && outcome.open?.some(({ id }) => id !== 'project-check')) ? left.length : 0;
  // 까닭을 모르는 실패에서는 적혀 온 까닭의 첫 문장이 제목이고, 나머지는 그 아래에 둡니다. 첫 문장이 길면 나누지 않습니다.
  const unnamed = cause === RUN_CAUSES.unknown && !ask.length && !counted && !quiet;
  const [, lead = '', rest = why] = unnamed && /^(.{1,60}?)(?:\.(?=\s|$)|$)\s*(.*)$/su.exec(why) || [];
  const ended = finished.has(state) || quiet;
  const title = headText(state, {
    current, outcome, uncommitted, ended, stopped: state === 'stopped' && (outcome.cause === 'stopped_user' || !cause), left: counted,
    // 지난 실행에서는 한도가 언제 풀리는지가 뜻이 없으므로 누가 하다 멈췄는지가 머리입니다.
    limit: goesOn ? (limitEnds ? limitEnds + '에' : '한도가 풀리면') + ' 자동으로 이어집니다' : shownState === 'limited' && (!current ? halted.split(/\.(?: |$)/u)[0] : whose + (limitEnds ? `한도가 ${limitEnds}에 풀립니다` : '한도가 언제 풀리는지 알 수 없습니다')),
    none: ended && run.write === true && run.outcome && !files && !outcome.commits?.length && !run.undo?.undone && !told.some(text => text.includes('바꾼 파일을 확인하지 못했습니다')),
  }) || (unnamed && (why || state === 'failed') ? (why ? lead : '까닭을 알 수 없습니다') : cause?.title && !quiet && shownState !== 'limited' ? whose + cause.title : '');
  // 머리가 다른 말을 하면 왜 확인하지 못했는지는 검사 줄 아래에 문장으로 적습니다.
  const plain = (quiet || counted && state === 'unverified') && cause && !saidByItems.has(cause) ? whose + cause.title : '';
  const fewer = quiet && told.map(text => fewerTests.exec(text)?.[1]).find(Boolean);
  const detail = [single || rest || !untested && plain, untested && plain, fewer].filter(Boolean).map(asSentence).join(' ');
  const connect = current && cause === PAGE_CAUSES.tool_missing ? (remote ? macTools : toolsHelp) : '';
  const shared = told.some(text => text.includes(sharedNote));
  const strong = current && !(dropped && !quiet) ? withStrong(list, state, { quiet, uncommitted, goesOn }) : dropped ? list.map(action => ({ ...action, primary: false })) : list;
  const step = current ? nextText(cause, state, list, files, { autoResume, goesOn, waiting: Boolean(limitEnds), remote, shared }) : '';
  const advice = step === lookText && strong.some(({ id, primary }) => primary && id === 'view_changes') ? '' : step;
  return {
    runId: run.id, state: shownState, boxed: Boolean(files || current && needsUser(state)), dropped: current && dropped, busy, title, checks, details: current && needsUser(state),
    ask, halted: current ? halted : '', detail: ask.length ? '' : detail,
    next: [limitEnds && !goesOn && shownState !== 'limited' && resetText(outcome.resetAt), advice, connect, allows && effect, advice === macPermission ? '' : macText].filter(Boolean).join(' '),
    open, files,
    commits: (outcome.commits || []).map(({ sha, subject }) => ({ sha: String(sha || '').slice(0, 7), subject: subject || '' })),
    notes: [
      heldJobs && '끝나지 않은 결과가 있어 예약 실행을 미루고 있습니다.',
      // 항목이 이미 부른 테스트를 다시 적지 않습니다.
      ...told.filter(text => !(quiet && fewerTests.test(text)) && !(text.includes(': ') && saidIn(text.slice(text.indexOf(': ') + 2)))), ...undoNotes(run, state, files, { current, list, told }),
    ].filter(Boolean),
    // 뺀 카드는 급한 일이 아니므로 기본 버튼을 두지 않습니다. 말과 자리는 빼기 전과 같습니다.
    actions: inOrder(besidePanel(strong, reading)), agents: agents.map(id => ({ id, name: agentName(id) })),
    refused: stuck ? [] : refusedItems,
    provider, code: outcome.code || '', people: (Array.isArray(run.agents) ? run.agents : []).map(agentName).join(' · '), copy: Boolean(run.worktree),
    way: (outcome.notes || []).filter(text => wayNotes.has(text)).join(' '),
  };
}

// ---------------------------------------------------------------------------------------------
// 그리기. act(action, runId, { agent })는 동작을 처리하는 Promise를 돌려주고, 실패하면 사람이 읽을 문구를 던집니다.

const openLimit = 3;

export function createRunCards({ node, button, act }) {
  const opened = new Set();
  const cards = new Map();
  const offline = new Set();
  // 더 보기를 열어 둔 카드의 실행입니다.
  let openMenu = '';

  function disclosure(model, name, className, summary) {
    const id = model.runId + ':' + name;
    const details = node('details', className);
    details.open = opened.has(id);
    details.addEventListener('toggle', () => { if (details.open) opened.add(id); else opened.delete(id); });
    summary.dataset.action = name;
    details.append(summary);
    return details;
  }

  // 카드를 새로 그린 뒤 초점을 같은 자리(data-action)로 돌립니다. 그 자리가 사라졌으면 카드가 받습니다.
  // 다른 버튼에 두면 이어서 누른 Enter가 고르지 않은 일을 시작합니다.
  const partOf = (card, name) => [...card.querySelectorAll('[data-action]')].find(item => item.dataset.action === name);
  function focusPart(card, name) {
    const part = partOf(card, name);
    // 닫힌 목록 안의 동작은 초점을 받지 못하므로 목록을 연 버튼이 받습니다.
    const target = (part?.closest('.run-card-menu') && openMenu !== card.dataset.runId ? card.querySelector('.run-card-menu-open') : part) || card;
    if (target === card) card.tabIndex = -1;
    target.focus({ preventScroll: true });
  }

  function openItem({ label, evidence, command, unmet = [], word }) {
    const li = node('li', 'run-card-item');
    if (label) li.append(node('span', 'run-card-item-label', label));
    if (evidence) li.append(node('span', 'run-card-evidence', evidence));
    if (unmet.length) {
      const list = node('ul', 'run-card-unmet-list');
      list.append(...unmet.map(text => node('li', '', text)));
      const place = node('div', 'run-card-unmet');
      place.append(node('strong', '', word + ': '), list);
      li.append(place);
    }
    if (command) li.append(node('code', 'run-card-command', command));
    return li;
  }

  function itemList(items) {
    const list = node('ul', 'run-card-open');
    list.append(...items.map(openItem));
    return list;
  }

  function openItems(model) {
    const [first, rest] = [model.open.slice(0, openLimit), model.open.slice(openLimit)];
    const more = rest.length && disclosure(model, 'open', 'run-card-rest', node('summary', 'disclosure', `${rest.length}개 더 보기`));
    if (more) more.append(itemList(rest));
    return [first.length && itemList(first), more];
  }

  function fileList(model) {
    const { files } = model;
    if (!files) return null;
    const summary = node('summary', 'run-card-files-summary disclosure');
    summary.append(node('span', files.name ? 'sr-only' : '', files.title + (files.name ? ': ' : '')));
    if (files.name) summary.append(nameNode(files.name));
    if (files.name && files.count > 1) summary.append(node('span', '', ` 외 ${files.count - 1}개`));
    summary.append(...countNodes(files));
    const details = disclosure(model, 'files', 'run-card-files', summary);
    const list = node('ul', 'run-card-file-list');
    for (const file of files.list) {
      const row = button('run-card-file', undefined, () => press(model, { id: 'view_changes' }, { path: file.path }));
      row.dataset.action = 'file:' + file.path;
      row.append(pathNode(file.path), node('span', 'run-card-file-kind', file.label), ...countNodes(file));
      const li = node('li');
      li.append(row);
      list.append(li);
    }
    const rest = files.count - files.list.length - files.hidden;
    if (rest > 0) list.append(node('li', 'field-hint', `그 밖의 파일 ${rest}개`));
    if (files.hidden) list.append(node('li', 'field-hint', `내용을 보이지 않는 파일 ${files.hidden}개`));
    details.append(list);
    return details;
  }

  // 무엇을 확인했는지 말하는 한 줄입니다. 틀이 없는 카드에서는 머리와 같은 줄에 섭니다.
  function checksLine({ command, text }) {
    const line = node('p', 'run-card-checks');
    if (command) line.append(node('code', '', command), ' · ');
    line.append(text);
    return line;
  }

  function factList(model) {
    const list = node('ul', 'run-card-facts');
    for (const { sha, subject } of model.commits) {
      const row = node('li');
      row.append(node('span', '', '커밋'), node('code', 'run-card-command', sha), node('span', '', subject));
      list.append(row);
    }
    list.append(...model.notes.map(text => node('li', '', text)));
    return list.children.length ? list : null;
  }

  function more(model) {
    const details = disclosure(model, 'more', 'run-card-more', node('summary', 'disclosure', '실행 정보'));
    const list = node('dl', 'run-card-meta');
    for (const [name, value] of [['제공사 메시지', model.provider], ['코드', model.code], ['에이전트', model.people], ['작업 위치', model.copy ? '작업 사본' : '프로젝트 폴더'], ['진행 방식', model.way]]) if (value) list.append(node('dt', '', name), node('dd', '', value));
    details.append(list);
    if (model.refused.length) {
      details.append(node('p', 'run-card-refused', '허용하지 않은 요청'), itemList(model.refused));
    }
    const links = node('div', 'run-card-links');
    links.append(actionButton(model, { id: 'log', label: '실행 기록 보기' }));
    if (!model.actions.some(action => action.id === 'environment')) links.append(actionButton(model, { id: 'environment', label: RUN_ACTIONS.environment.label }));
    details.append(links);
    return details;
  }

  // 다음에 할 일을 고르는 줄(누가 이어받을지, 정말 버릴지)은 버튼 줄 자리에서 묻습니다. 창을 새로 띄우지 않습니다.
  function ask(model, action, text, choices) {
    const row = cards.get(model.runId)?.element.querySelector('.run-card-actions');
    if (!row) return;
    const cancel = button('quiet-button', '취소', () => closeAsk(model, action, row));
    // 묻는 동안 카드가 새로 그려지면 초점은 이 질문을 연 버튼으로 갑니다.
    for (const item of [...choices, cancel]) item.dataset.action = action.id;
    for (const item of choices) item.dataset.press = 'rest';
    row.replaceChildren(node('span', 'run-card-ask', text), ...choices, cancel);
    // 버릴지 물을 때는 취소에서 시작합니다. Enter를 길게 눌러도 질문을 읽기 전에 버리지 않습니다.
    (action.confirm ? cancel : choices[0]).focus();
  }

  function closeAsk(model, action, row) {
    const inside = row.contains(document.activeElement);
    row.replaceChildren(...rowButtons(model));
    if (inside) focusPart(row.closest('.run-card'), action.id);
  }

  const working = card => card.getAttribute('aria-busy') === 'true';

  function choose(model, action) {
    const card = cards.get(model.runId)?.element;
    if (!card || working(card)) return;
    if (action.id === 'switch_agent' && model.agents.length > 1) {
      ask(model, action, '이어서 맡을 에이전트를 고르세요.', model.agents.map(({ id, name }) => button('secondary', name, () => press(model, action, { agent: id }))));
    } else if (action.confirm) {
      ask(model, action, discardWarning, [button('secondary danger', action.label, () => press(model, action))]);
    } else press(model, action, action.id === 'switch_agent' ? { agent: model.agents[0].id } : {});
  }

  async function press(model, action, options = {}) {
    const card = cards.get(model.runId)?.element;
    if (!card || working(card)) return;
    const alert = card.querySelector('.run-card-error');
    const row = card.querySelector('.run-card-actions');
    alert.textContent = '';
    offline.delete(alert);
    card.setAttribute('aria-busy', 'true');
    // 버튼을 끄거나(disabled) 새로 만들면 키보드 초점이 사라지고, 버튼이 연 창을 닫아도 돌아올 곳이 없습니다. 잠갔다는 표시만 하고 두 번 누르는 것은 aria-busy로 막습니다.
    const held = [...row.querySelectorAll('button')].filter(item => !item.hasAttribute('aria-disabled'));
    for (const item of held) item.setAttribute('aria-disabled', 'true');
    try {
      await act(action, model.runId, options);
    } catch (error) {
      // 처리하는 동안 카드가 새로 그려졌으면 까닭도 새 카드에 적습니다.
      const place = cards.get(model.runId)?.element.querySelector('.run-card-error') || alert;
      place.textContent = error.message;
      if (error.code === 'OFFLINE') offline.add(place);
    } finally {
      card.removeAttribute('aria-busy');
      for (const item of held) item.removeAttribute('aria-disabled');
      if (row.querySelector('.run-card-ask')) closeAsk(model, action, row);
    }
  }

  // 화면 안에서 열기만 하는 동작은 다른 실행이 도는 동안에도 누를 수 있습니다.
  const viewOnly = new Set(['view_changes', 'environment', 'login', 'log']);
  function actionButton(model, action, className = action.primary ? 'primary' : action.apart ? 'text-button' : 'quiet-button') {
    const waiting = model.busy && !viewOnly.has(action.id);
    const item = button(className, actionLabel(action, model.agents), () => { if (!waiting) choose(model, action); });
    item.dataset.action = action.id;
    if (action.expanded) item.setAttribute('aria-expanded', 'true');
    if (!viewOnly.has(action.id)) item.dataset.press = 'rest';
    if (waiting) {
      item.setAttribute('aria-disabled', 'true');
      item.title = '지금 하는 실행이 끝나면 누를 수 있습니다.';
    }
    return item;
  }

  // 보이는 버튼은 셋까지이고, 넘치면 기본 버튼과 그다음 하나만 남기고 '더 보기' 목록에 둡니다. 되돌리기는 거기서도 끝에 떨어져 있습니다.
  const rowSize = 3;
  const inRow = ({ actions }) => (actions.length > rowSize ? actions.slice(0, rowSize - 1) : actions);
  const rowButtons = model => {
    const row = inRow(model).map(action => actionButton(model, action));
    if (row.length === model.actions.length) return row;
    const trigger = button('quiet-button run-card-menu-open', '더 보기', () => {});
    trigger.append(createTreeIcon('chevron', true));
    trigger.setAttribute('popovertarget', menuId(model));
    trigger.setAttribute('aria-haspopup', 'menu');
    return [...row, trigger];
  };
  const menuId = model => 'run-card-menu-' + model.runId;
  // 목록은 버튼 줄 밖에 두어, 줄에서 되묻는 동안에도 남습니다. 위에 겹쳐 열리므로 카드의 어떤 것도 움직이지 않습니다.
  function actionMenu(model) {
    const rest = model.actions.slice(inRow(model).length);
    if (!rest.length) return null;
    const menu = node('div', 'anchored action-menu run-card-menu');
    menu.id = menuId(model);
    menu.popover = 'auto';
    menu.setAttribute('role', 'menu');
    menu.setAttribute('aria-label', '더 보기');
    const items = rest.map(action => actionButton(model, action, 'msg-action-btn' + (action.apart ? ' is-apart' : '')));
    for (const item of items) item.setAttribute('role', 'menuitem');
    menu.append(...items);
    // 동작보다 먼저 닫아, 동작이 연 창을 닫으면 초점이 더 보기 버튼으로 돌아옵니다.
    menu.addEventListener('click', ({ target }) => { if (target.closest('button')) menu.hidePopover?.(); }, true);
    const holdsFocus = () => document.activeElement === document.body || menu.contains(document.activeElement);
    menu.addEventListener('toggle', ({ newState }) => {
      openMenu = newState === 'open' ? model.runId : openMenu === model.runId ? '' : openMenu;
      if (newState === 'open') { if (!menu.contains(document.activeElement)) items[0].focus(); } else if (menu.isConnected && holdsFocus()) focusPart(menu.closest('.run-card'), items[0].dataset.action);
    });
    menu.addEventListener('keydown', event => {
      const index = items.indexOf(document.activeElement);
      const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: items.length - 1 }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      items[(next + items.length) % items.length].focus();
    });
    return menu;
  }

  function build(model) {
    const card = node('section', 'run-card' + (model.boxed ? ' is-boxed' : '') + (model.dropped ? ' is-dropped' : ''));
    card.dataset.runId = model.runId;
    card.dataset.state = model.state;
    card.setAttribute('aria-label', '실행 결과 · ' + stateInfo(model.state).word);
    const head = node('p', 'run-card-head');
    head.append(createStateMark(model.state, { size: 16 }));
    if (model.title) head.append(node('strong', 'run-card-title', model.title));
    const actions = node('div', 'run-card-actions');
    actions.append(...rowButtons(model));
    const error = node('p', 'form-error run-card-error');
    error.setAttribute('role', 'alert');
    if (model.checks && !model.boxed) head.append(checksLine(model.checks));
    const parts = [head, model.checks && model.boxed && checksLine(model.checks), ...model.ask.map(text => node('p', 'run-card-question', text)), model.halted && node('p', 'run-card-detail', model.halted), model.detail && node('p', 'run-card-detail', model.detail), ...openItems(model), fileList(model), factList(model),
      model.next && node('p', 'run-card-next', model.next), actions, actionMenu(model), error, model.details || model.code || model.provider || model.way || model.refused.length ? more(model) : null];
    card.append(...parts.filter(Boolean));
    return card;
  }

  // 내용이 같으면 그대로 두어 펼침 상태·초점·선택한 글자를 지킵니다. 바뀌면 초점이 있던 동작으로 되돌립니다.
  function render(model) {
    const signature = JSON.stringify(model);
    const before = cards.get(model.runId);
    if (before?.signature === signature) return before.element;
    const focused = before?.element.contains(document.activeElement) ? document.activeElement : null;
    const element = build(model);
    cards.set(model.runId, { signature, element });
    if (before?.element.parentElement) before.element.replaceWith(element);
    // 목록을 열어 둔 채 카드가 바뀌면 새 카드의 목록을 엽니다. 고르던 동작이 사라졌으면 닫힌 채 카드가, 줄로 나왔으면 줄의 그 버튼이 초점을 받습니다.
    if (openMenu === model.runId) {
      const menu = element.querySelector('.run-card-menu');
      const chosen = focused?.closest('.run-card-menu') && partOf(element, focused.dataset.action);
      if (menu && element.isConnected && !chosen?.closest('.run-card-actions')) menu.showPopover?.(); else openMenu = '';
    }
    if (focused) focusPart(element, focused.dataset.action);
    return element;
  }

  // 카드의 버튼이 연 창을 닫은 뒤에 부릅니다. 돌아갈 버튼이 사라져 초점이 갈 곳을 잃었을 때만 카드가 받습니다.
  function focus(runId, name) {
    const card = cards.get(runId)?.element;
    if (card && (!document.activeElement || document.activeElement === document.body)) focusPart(card, name);
  }

  // 연결이 돌아오면 카드는 서버의 지금 상태로 그려지므로, 끊겼다는 안내만 지웁니다. 서버가 거절한 까닭은 남깁니다.
  function online() {
    for (const place of offline) place.textContent = '';
    offline.clear();
  }

  return { render, focus, online, clear: () => cards.clear() };
}
