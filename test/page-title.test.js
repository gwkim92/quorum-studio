// 화면을 보고 있지 않아도 알아야 할 것: 탭 제목, 기다리는 세션 수, 알림 문구, 답이 끝났다는 안내.
import assert from 'node:assert/strict';
import test from 'node:test';
import { collectNeedsYouItems } from '../public/needs-you-ui.js';
import { pageTitle, replyNews, sessionNotice, waitingCount } from '../public/page-title.js';

test('탭 제목은 언제나 지금 세션의 이름을 담는다', () => {
  // 예전에는 단계(undefined)가 같으면 제목을 고치지 않아 이전 세션 이름이 남았고, 진행 중에는 이름이 빠졌습니다.
  assert.equal(pageTitle({ name: '결제 화면 점검', state: 'idle' }), '결제 화면 점검 · Quorum');
  assert.equal(pageTitle({ name: '문서 정리', state: 'done' }), '문서 정리 · Quorum');
  assert.equal(pageTitle({ name: '문서 정리', state: 'running', stage: '검토 중' }), '검토 중 · 문서 정리 · Quorum');
  assert.equal(pageTitle({}), 'Quorum · Multi-Agent Studio');
});

test('탭 제목은 실행이 사용자를 기다리는 까닭과, 볼 일이 있는 세션의 수를 앞에 적는다', () => {
  assert.equal(pageTitle({ name: '문서 정리', state: 'approval', stage: '작업 중' }), '승인 필요 · 문서 정리 · Quorum');
  assert.equal(pageTitle({ name: '문서 정리', state: 'reply' }), '답변 대기 · 문서 정리 · Quorum');
  assert.equal(pageTitle({ name: '문서 정리', state: 'stopping', stage: '작업 중' }), '멈추는 중 · 문서 정리 · Quorum', '중단을 누른 뒤에는 하던 일을 적지 않는다');
  assert.equal(pageTitle({ name: '문서 정리', state: 'done', waiting: 2 }), '(2) 문서 정리 · Quorum');
  assert.equal(pageTitle({ waiting: 1 }), '(1) Quorum · Multi-Agent Studio');
});

test('볼 일이 있는 세션의 수는 본 결과와 정리한 결과를 빼고, 답을 기다리는 세션은 답할 때까지 센다', () => {
  // k, l: 호스트는 마지막 실행만 보고 attention을 정하므로, 뒤에 질문만 오간 세션의 남은 일과 끊긴 실행에는 표시가 없습니다.
  const openRun = { id: 'old', status: 'blocked', outcome: { state: 'needs_fix' } };
  const counted = [
    { id: 'a', status: 'running', attention: 'approval', seen: true }, { id: 'b', status: 'done', attention: 'reply', seen: true }, { id: 'c', status: 'done', pendingPlan: true, seen: true },
    { id: 'd', status: 'done', state: 'unverified', attention: 'review', seen: false }, { id: 'e', status: 'error', state: 'failed', attention: 'failed' },
    { id: 'k', status: 'done', state: 'needs_fix', attention: null, seen: false, openRun }, { id: 'l', status: 'stopped', state: 'interrupted', attention: null, seen: false },
  ];
  const quiet = [
    { id: 'f', status: 'done', state: 'unverified', attention: 'review', seen: true }, { id: 'g', status: 'error', state: 'failed', attention: null, seen: false },
    { id: 'h', status: 'done', state: 'done', seen: false }, { id: 'i', demo: true, attention: 'approval' }, { id: 'j', status: 'stopped', state: 'stopped', seen: false },
    { id: 'm', status: 'done', state: 'needs_fix', attention: null, seen: true, openRun }, { id: 'n', status: 'stopped', state: 'interrupted', attention: null, seen: true },
    { id: 'o', status: 'stopped', state: 'interrupted', attention: null },
  ];
  assert.equal(waitingCount([...counted, ...quiet]), 7);
  // 제목의 수는 새로 볼 것만 셉니다. 목록은 열어 보기만 한 일(f, m, n)을 해결할 때까지 붙잡아 둡니다. 예전에는 보는 순간 목록에서도 사라졌습니다.
  assert.deepEqual(collectNeedsYouItems([...counted, ...quiet]).map(item => item.id).sort(), ['a', 'b', 'c', 'd', 'e', 'f', 'k', 'l', 'm', 'n']);
  assert.deepEqual(collectNeedsYouItems(quiet.map(item => ({ ...item, settled: true }))), []);
  assert.equal(waitingCount(), 0);
});

const run = (extra, room = {}) => ({ id: 'r', name: '결제 화면', messages: [], ...room, run: { id: 'a', status: 'running', ...extra } });
const listed = extra => ({ id: 'r', name: '결제 화면', status: 'running', ...extra });
const outcome = (state, extra) => ({ status: 'done', outcome: { version: 1, state, ...extra } });

test('질문이나 계획으로 끝난 실행은 완료가 아니라 답을 기다린다고 알린다', () => {
  // 호스트는 질문한 답도 done으로 끝내므로, 끝났는지보다 기다리는지를 먼저 봐야 합니다.
  const asked = sessionNotice(run(), run({ status: 'done', awaitingReply: true }));
  assert.equal(asked.key, 'reply');
  assert.equal(asked.title, '결제 화면');
  assert.match(asked.body, /답변을 기다리고 있습니다/u);
  assert.equal(sessionNotice(run(), run({ status: 'done' }, { plan: { status: 'pending' } })).key, 'plan');
  // 끝난 뒤에 따로 도착해도 한 번 알리고, 같은 상태는 다시 알리지 않습니다.
  const later = run({ status: 'done', awaitingReply: true });
  assert.equal(sessionNotice(run({ status: 'done' }), later).key, 'reply');
  assert.equal(sessionNotice(later, later), null);
});

test('열지 않은 세션도 목록의 상태만으로 같은 소식을 만든다', () => {
  for (const [after, key] of [
    [{ status: 'done', state: 'done' }, 'done'], [{ status: 'done', state: 'reply', attention: 'reply' }, 'reply'], [{ status: 'done', state: 'plan', pendingPlan: true }, 'plan'],
    [{ status: 'error', state: 'failed', attention: 'failed' }, 'failed'], [{ status: 'done', state: 'unverified', attention: 'review' }, 'unverified'],
    [{ status: 'running', attention: 'approval' }, 'approval'],
    // 상태를 보내지 않는 호스트
    [{ status: 'done', attention: null }, 'done'], [{ status: 'done', attention: 'reply' }, 'reply'], [{ status: 'done', pendingPlan: true }, 'plan'], [{ status: 'error', attention: 'failed' }, 'failed'],
  ]) {
    const notice = sessionNotice(listed(), listed(after));
    assert.equal(notice?.key, key, JSON.stringify(after));
    assert.equal(notice.id, 'r');
    assert.ok(notice.body.endsWith('.'), notice.body);
  }
  const waiting = listed({ attention: 'approval' });
  assert.equal(sessionNotice(waiting, waiting), null, '같은 요청은 한 번만 알린다');
  assert.equal(sessionNotice(undefined, listed({ status: 'done' })), null, '처음 보는 세션은 비교할 것이 없다');
  assert.equal(sessionNotice(listed({ demo: true }), listed({ demo: true, status: 'done' })), null);
});

test('검토는 통과했고 테스트 결과만 없는 실행은 문제가 아니라 끝난 일로 알린다', () => {
  const [calm, open] = [{ cause: 'tests_unavailable', quiet: true }, { cause: 'check_failed' }];
  assert.equal(sessionNotice(run(), run(outcome('unverified', calm))).body, '요청을 마쳤습니다.');
  assert.equal(sessionNotice(run(), run(outcome('unverified', calm))).key, 'done');
  assert.equal(sessionNotice(run(), run(outcome('unverified', open))).key, 'unverified');
  assert.equal(sessionNotice(listed(), listed({ status: 'done', state: 'unverified', quiet: true })).key, 'done');
});

test('직접 중단한 실행과 이미 끝난 실행의 변화는 알리지 않는다', () => {
  assert.equal(sessionNotice(run({ status: 'stopping' }), run({ status: 'stopped' })), null);
  assert.equal(sessionNotice(listed(), listed({ status: 'stopped', state: 'stopped' })), null);
  assert.equal(sessionNotice(run({ status: 'error' }), run({ status: 'stopped', error: 'RESTORED' })), null);
  assert.equal(sessionNotice(listed({ status: 'done', state: 'reverted' }), listed({ status: 'done', state: 'needs_fix' })), null, '되돌리기 취소');
  assert.equal(sessionNotice(run(), run()), null);
});

test('뒤에 질문만 한 실행이 끝나면 예전 실패를 다시 알리지 않는다', () => {
  const openRun = { id: 'old', status: 'blocked', outcome: { state: 'needs_fix', cause: 'defect' } };
  assert.equal(sessionNotice(run({}, { openRun }), run(outcome('answered'), { openRun })).key, 'answered');
  assert.equal(sessionNotice(listed({ openRun }), listed({ status: 'done', state: 'needs_fix', openRun })).key, 'answered');
  assert.equal(sessionNotice(listed({ openRun }), listed({ status: 'error', state: 'failed', openRun })).key, 'failed');
  assert.equal(sessionNotice(listed({ openRun }), listed({ status: 'done', state: 'reply', openRun })).key, 'reply');
});

test('알림 한 줄은 결과 카드와 같은 까닭을 말하고, 남은 항목이나 바뀐 파일의 수를 덧붙인다', () => {
  const body = extra => sessionNotice(run(), run(extra)).body;
  assert.equal(body(outcome('done', { files: { count: 2 } })), '요청을 마쳤습니다. 파일 2개를 바꿨습니다.');
  assert.equal(body(outcome('done', { files: { count: 0, hidden: 1 } })), '요청을 마쳤습니다. 파일 1개를 바꿨습니다.', '내용을 보이지 않는 파일도 센다');
  assert.equal(body(outcome('unverified', { cause: 'permission_tests', open: [{ label: '가' }, { label: '나' }] })), '테스트 실행이 허용되지 않아 확인하지 못했습니다. 확인할 항목이 2개 있습니다.');
  assert.equal(body(outcome('unverified', { cause: 'report_incomplete', open: [{ label: '요청한 작업' }] })), '검토 보고가 완전하지 않습니다.', '카드에 없는 항목은 세지 않는다');
  assert.match(body({ status: 'error', outcome: { state: 'failed', cause: 'quota', resetAt: new Date(Date.now() + 3 * 3600_000).toISOString() } }), /^사용 한도에 도달했습니다\. .+에 한도가 풀립니다\.$/u);
  const over = { status: 'error', outcome: { state: 'failed', cause: 'quota', resetAt: new Date(Date.now() - 1000).toISOString() } };
  assert.equal(sessionNotice(run(), run(over)).key, 'limit_over', '끝났을 때 한도가 이미 풀려 있어도 알린다');
  assert.equal(body({ status: 'error', error: 'LOGIN_REQUIRED' }), '로그인이 만료됐습니다.');
  assert.equal(body(outcome('blocked', { cause: 'user_action', detail: '요청한 커밋이 남았습니다.' })), '직접 하실 일이 있습니다.', '커밋만 남은 실행은 답을 청하지 않는다');
  assert.equal(body({ ...outcome('blocked', { cause: 'user_action' }), status: 'blocked' }), '답변이나 조치가 필요합니다.');
  assert.equal(body({ ...outcome('failed', { cause: 'permission_full' }), refusedRequests: [{ reason: 'forbidden' }] }), '허용할 수 없는 요청이 있어 멈췄습니다.');
  assert.equal(body({ ...outcome('failed', { cause: 'permission_full' }), refusedRequests: [{ agent: 'anti', reason: 'outside' }] }), '허용할 수 없는 요청이 있어 멈췄습니다.');
  assert.equal(body({ ...outcome('failed', { cause: 'permission_full' }), refusedRequests: [{ agent: 'codex', reason: 'connector' }] }), '연결하지 않은 도구가 필요해 멈췄습니다.');
  assert.doesNotMatch(body({ status: 'error', error: 'NEW_CODE' }), /[A-Z_]{4,}/u, '모르는 오류의 코드는 적지 않는다');
});

test('작업에만 까닭이 남는 호스트에서는 보류된 작업의 까닭을 말한다', () => {
  const tasks = [{ id: 't1', status: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell' }, { id: 't2', status: 'done' }];
  const notice = sessionNotice(run({ taskIds: ['t1', 't2'] }, { tasks }), run({ status: 'partial', stage: '완료 · 일부 확인 필요', taskIds: ['t1', 't2'] }, { tasks }));
  assert.match(notice.body, /테스트 실행이 허용되지 않아/u);
});

test('승인 알림은 어떤 권한인지 말하고, 새 요청마다 한 번씩 알린다', () => {
  const request = (id, extra) => ({ id, kind: 'capability', ...extra });
  const first = [request('p1', { capability: 'testShell' })];
  assert.equal(sessionNotice(run(), run({ mcpPermissions: first })).body, '테스트·빌드 실행 권한을 허용할지 정하세요.');
  assert.equal(sessionNotice(run({ mcpPermissions: first }), run({ mcpPermissions: first })), null);
  assert.equal(sessionNotice(run(), run({ mcpPermissions: [request('p4', { capability: 'fullAccess' })] })).body, '전체 권한을 허용할지 정하세요.');
  assert.equal(sessionNotice(run({ mcpPermissions: first }), run({ mcpPermissions: [...first, request('p2', { capability: 'userAction' })] })).body, '직접 하실 일이 있습니다.');
  assert.doesNotMatch(sessionNotice(run(), run({ mcpPermissions: [{ id: 'p3', kind: 'command', tool: 'curl -H "Authorization: secret"' }] })).body, /curl|secret/u, '명령의 내용은 알림에 싣지 않는다');
});

test('다 쓴 답은 한 번만 알린다', () => {
  const room = messages => ({ id: 'r', messages });
  const user = { id: 'u', author: 'user', text: '고쳐줘' };
  const writing = room([user, { id: 'live', author: 'codex', text: '보고', pending: true }]);
  const done = room([user, { id: 'm1', author: 'codex', text: '고쳤습니다.' }]);
  assert.equal(replyNews(writing, done), '코덱이 답했습니다.');
  assert.equal(replyNews(done, done), '');
  assert.equal(replyNews(writing, writing), '');
  assert.equal(replyNews(room([user, { id: 'm1', author: 'claude', pending: true }]), room([user, { id: 'm1', author: 'claude', text: '끝' }])), '클로가 답했습니다.', '같은 id로 끝나는 호스트');
  assert.equal(replyNews(done, room([...done.messages, { id: 'm2', author: 'claude', text: '의견' }, { id: 'm3', author: 'codex', text: '', failure: { kind: 'quota' } }])), '클로가 답했습니다. 코덱이 답을 마치지 못했습니다.');
  assert.equal(replyNews({ id: 'other', messages: [] }, done), '', '세션을 여는 것은 새 답이 아니다');

  // 실행이 끝나면 답하지 못한 까닭은 결과가 말한다. 직접 중단한 실행은 알림이 없으므로 여기서 한 번 확인해 준다.
  const during = (messages, run) => ({ ...room(messages), run: { id: 'r', ...run } });
  const partial = { id: 'm4', author: 'codex', text: '보고 있습니다.', failure: { kind: 'stopped' } };
  assert.equal(replyNews(during([user], { status: 'running' }), during([user, { ...partial, failure: { kind: 'blocked' } }], { status: 'error' })), '');
  assert.equal(replyNews(during([user], { status: 'running' }), during([user, partial], { status: 'stopped' })), '요청을 중단했습니다.');
  assert.equal(replyNews(during([user], { status: 'stopping' }), during([user], { status: 'stopped' })), '요청을 중단했습니다.', '아무도 답하기 전에 중단한 실행');
  assert.equal(replyNews(during([user], { status: 'running' }), during([user, { id: 's', author: 'system', text: '중단됨', failure: { kind: 'stopped' } }], { status: 'stopped' })), '요청을 중단했습니다.', '누구의 답도 아닌 줄에 적는 호스트');
  // 보관해 둔 작업을 다시 불러오면 예전에 중단한 실행이 그대로 돌아옵니다. 지금 중단한 것이 아닙니다.
  assert.equal(replyNews(during([user, partial], { status: 'running' }), during([user, partial, { id: 's', author: 'system', text: '작업을 다시 불러왔습니다.' }], { status: 'stopped' })), '');
  assert.equal(replyNews(during([user], { status: 'running' }), during([user, { ...partial, failure: { kind: 'quota' } }], { status: 'running' })), '코덱이 답을 마치지 못했습니다.');
});
