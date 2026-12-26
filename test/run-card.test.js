// 실행 결과 카드: 상태 하나, 까닭 하나, 다음 행동 하나를 한자리에 모읍니다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { RUN_ACTIONS, RUN_CAUSES, RUN_STATES, runStateKey } from '../public/run-state.js';
import { checksText, commitsNext, createRunCards, goingOnLabel, legacyActions, legacyCause, openList, replyTrouble, resetText, runCard } from '../public/run-card.js';
import { withGa } from '../public/ui-format.js';
import { cardPlaces, retryGroups, withRetryGroups } from '../public/feed-groups.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const outcome = extra => ({
  version: 1, state: 'done', cause: null, code: null, detail: null, open: [], notes: [], checks: null, files: null, commits: [], resetAt: null, actions: [], ...extra,
});
const files = { count: 2, added: 6, removed: 1, hidden: 0, list: [{ path: 'src/cart.js', status: 'M', added: 5, removed: 1 }, { path: 'src/note.txt', status: 'A', added: 1, removed: 0 }] };
const unverified = outcome({
  state: 'unverified', cause: 'permission_tests', code: 'REVIEW_BLOCKED', detail: 'npm test 실행이 허용되지 않았습니다.', files,
  open: [{ id: 'R1', kind: 'requirement', label: '할인이 상품 금액에만 적용된다', evidence: 'npm test 실행이 허용되지 않아 확인하지 못했습니다.', command: 'npm test' }],
  notes: ['예전부터 실패하던 검사 2건'], checks: { command: 'npm test', passed: 12, failed: 0, skipped: 1, source: 'host' },
  actions: [{ id: 'allow_tests_retry', primary: true }, { id: 'commit' }, { id: 'accept' }, { id: 'view_changes' }],
});
const soon = new Date(Date.now() + 3 * 3600_000).toISOString();
const run = extra => ({ id: 'run-1', status: 'done', agents: ['claude', 'codex'], outcome: outcome(), ...extra });

const mount = (model, act = async () => {}) => {
  const cards = createRunCards({ node, button, act });
  const parent = node('div');
  document.body.append(parent);
  parent.append(cards.render(model));
  return { cards, parent, card: () => parent.querySelector('.run-card') };
};
const press = (card, id) => card.querySelector(`[data-action="${id}"]`).click();

test('확인하지 못한 완료: 상태와 까닭, 남은 항목과 근거, 파일, 검사, 다음 행동이 한 카드에 있다', t => {
  installDom(t);
  const { card } = mount(runCard(run({ outcome: unverified }), { current: true }));
  const text = card().textContent;
  for (const part of ['완료 · 검증 안 됨', '테스트를 허용하면 확인할 수 있습니다', '할인이 상품 금액에만 적용된다', 'npm test', '파일 2개', '+6', '−1', '12개 통과 · 1개 건너뜀', '예전부터 실패하던 검사 2건']) {
    assert.ok(text.includes(part), part);
  }
  assert.equal(card().querySelectorAll('.run-card-actions .primary').length, 1, '기본 버튼은 하나');
  // 일은 끝났고 확인만 남았습니다. 커밋은 확인하지 않은 채로도 바로 할 수 있습니다.
  assert.equal(card().querySelector('.primary').textContent, '테스트를 허용하고 확인');
  assert.deepEqual(card().querySelectorAll('.run-card-actions button').map(item => item.textContent), ['테스트를 허용하고 확인', '변경 보기', '더 보기']);
  assert.deepEqual(card().querySelectorAll('.run-card-menu button').map(item => item.textContent), ['커밋', '이대로 완료']);
  assert.ok(text.includes(RUN_ACTIONS.allow_tests_retry.effect), '눌러서 켠 권한은 계속 켜져 있다');
});

test('바뀐 파일을 모르는 완료도 검사 결과가 있으면 카드로 남긴다', () => {
  const checks = { command: 'npm test', passed: 2, failed: 0, skipped: 0, source: 'host' };
  assert.deepEqual(runCard(run({ outcome: outcome({ checks }) }), { current: true }).checks, { command: 'npm test', text: '테스트 2개 통과' });
  assert.equal(runCard(run({ outcome: outcome() }), { current: true }), null, '보일 것이 없으면 카드도 없다');
});

test('검사 결과에 적은 명령은 남은 항목에서 되풀이하지 않는다', () => {
  const said = open => { const model = runCard(run({ outcome: { ...unverified, open } }), { current: true }); return [model.checks, model.open.map(({ command }) => command)]; };
  const checks = { command: 'npm test', text: '테스트 12개 통과 · 1개 건너뜀' };
  assert.deepEqual(said(unverified.open), [checks, ['']]);
  assert.deepEqual(said([{ ...unverified.open[0], command: 'npm run lint' }]), [checks, ['npm run lint']]);
});

test('작업 전부터 실패한 테스트는 이번 실패와 다른 말로 적는다', () => {
  const checks = extra => checksText({ command: 'npm test', passed: 11, failed: 1, skipped: 0, source: 'host', ...extra });
  assert.equal(checks({ failedBefore: 1 }), '테스트 11개 통과 · 작업 전부터 실패 1개');
  assert.equal(checks({ failedBefore: 1, skipped: 2 }), '테스트 11개 통과 · 작업 전부터 실패 1개 · 2개 건너뜀');
  assert.equal(checks({ passed: 0, failedBefore: 1 }), '작업 전부터 실패 1개');
  // 작업 사본에서 실패한 테스트가 프로젝트에서도 실패하는지는 알 수 없습니다.
  assert.equal(checks({ failedBefore: 1, inCopy: true }), '테스트 11개 통과 · 작업 사본에서 작업 전부터 실패 1개');
  assert.equal(checks(), '테스트 11개 통과 · 1개 실패');
  assert.equal(checks({ passed: 0, failed: 0 }), '결과 없음');
});

test('작업이 멈춘 결과에서는 테스트를 허용하고 남은 작업을 이어간다', () => {
  const actions = [{ id: 'allow_tests_retry', primary: true }];
  const label = state => runCard(run({ outcome: outcome({ state, cause: 'permission_tests', actions }) }), { current: true }).actions[0].label;
  assert.equal(label('blocked'), '테스트를 허용하고 이어서');
  assert.equal(label('unverified'), '테스트를 허용하고 확인');
});

test('검증 안 됨 카드는 테스트를 하지 못했다는 말을 되풀이하지 않는다', () => {
  const card = (open, extra, options = { current: true }) => runCard(run({ outcome: { ...unverified, ...extra, open: open.map(item => ({ kind: 'requirement', command: '', ...item })) } }), options);
  // 요구사항은 '확인 못 한 조건'으로, 명령은 머리 아래의 검사 줄에 적습니다.
  const items = (open, extra) => card(open, extra).open.map(item => [item.label, item.evidence, item.unmet]);
  const label = '10MB보다 큰 이미지는 올릴 수 없다';
  for (const evidence of ['테스트를 실행하지 못했습니다.', '테스트 실행 권한이 없어 확인하지 못했습니다.', '`npm test` 실행이 허용되지 않아 확인하지 못했습니다.', '테스트·빌드 실행이 허용되지 않았습니다.']) {
    assert.deepEqual(items([{ label, evidence, command: 'npm test' }]), [['', '', [label]]], evidence);
  }
  const told = '테스트를 실행하지 못했고, 코드에서는 20MB로 계산합니다.';
  assert.deepEqual(items([{ label, evidence: told }]), [[told, '', [label]]], '다른 말이 있으면 그대로 둔다');
  assert.deepEqual(items([{ label: '빌드 확인', evidence: '' }]), [['', '', ['빌드 확인']]], '확인할 일의 이름은 빼지 않는다');
  const nameless = card([{ label: '요청한 작업', evidence: '테스트를 실행하지 못했습니다.', command: 'npm test' }]);
  assert.deepEqual([nameless.open, nameless.checks.command], [[], 'npm test'], '이름이 없으면 명령만 남긴다');
  assert.deepEqual(card([{ label, evidence: '', command: 'npm test' }], { checks: null }).checks, { command: 'npm test', text: '결과 없음' }, '하지 못한 검사도 같은 자리에 적는다');
  const bare = card([{ label: '요청한 작업', evidence: '테스트를 실행하지 못했습니다.' }]);
  assert.deepEqual([bare.open, bare.detail], [[], ''], '남은 말이 없으면 항목도 두지 않는다');
  assert.deepEqual(items([{ label, evidence: '테스트를 실행하지 못했습니다.' }], { cause: 'report_incomplete' }), [['테스트를 실행하지 못했습니다.', '', [label]]], '첫 줄이 말하지 않은 까닭은 남긴다');
  // 허용하는 버튼이 없으면 왜 확인하지 못했는지 말합니다.
  for (const none of [card([], { actions: [{ id: 'accept' }] }), card([], {}, {}), card([], {}, { current: true, remote: true })]) assert.equal(none.title, RUN_CAUSES.permission_tests.title);
});

// 호스트는 고칠 점의 첫 문장을 제목(label)으로, 전체를 근거(evidence)로 보냅니다.
test('고칠 점의 첫 문장을 근거에서 되풀이하지 않는다', () => {
  const open = (label, evidence) => runCard(run({ status: 'blocked', outcome: outcome({ state: 'needs_fix', cause: 'defect', open: [{ kind: 'defect', label, evidence, command: '' }] }) })).open
    .map(item => [item.label, item.evidence]);
  assert.deepEqual(open('배송비까지 할인됩니다.', '배송비까지 할인됩니다. 기대 18000, 실제 17100.'), [['배송비까지 할인됩니다.', '기대 18000, 실제 17100.']]);
  assert.deepEqual(open('배송비까지 할인됩니다.', '배송비까지 할인됩니다.'), [['배송비까지 할인됩니다.', '']]);
  assert.deepEqual(open('쿠폰이 두 개…', '쿠폰이 두 개일 때 마지막 할인만 적용됩니다.'), [['쿠폰이 두 개일 때 마지막 할인만 적용됩니다.', '']], '잘린 제목은 전체 문장으로 바꾼다');
  assert.deepEqual(open('할인이 상품 금액에만 적용된다', '테스트를 실행하지 못했습니다.'), [['할인이 상품 금액에만 적용된다', '테스트를 실행하지 못했습니다.']]);
  for (const none of [undefined, null, '']) assert.deepEqual(open('할인이 상품 금액에만 적용된다', none), [['할인이 상품 금액에만 적용된다', '']]);
  assert.deepEqual(open('할인', '할인이 두 번 적용됩니다.'), [['할인이 두 번 적용됩니다.', '']], '제목이 낱말 중간에서 끝나면 문장을 자르지 않는다');
  assert.deepEqual(open('할인이 두 번 적용된다', '할인이 두 번 적용된다. 기대 18000, 실제 17100.'), [['할인이 두 번 적용된다', '기대 18000, 실제 17100.']], '남은 문장부호로 시작하지 않는다');
});

// F9: 호스트의 까닭은 문장이라 마침표가 있고, 카드의 제목에는 없습니다.
test('제목과 같은 까닭은 마침표만 달라도 되풀이하지 않는다', () => {
  const said = (detail, cause = 'unknown') => { const model = runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause, detail }) }), { current: true }); return [model.title, model.detail]; };
  const { title } = RUN_CAUSES.timeout;
  for (const text of [title, title + '.']) assert.deepEqual(said(text, 'timeout'), [title, '']);
  // 까닭을 모르는 실패에서 '실패' 옆에 '작업을 마치지 못했습니다'라고 적으면 같은 말을 두 번 합니다.
  assert.deepEqual(said('작업을 마치지 못했습니다.'), ['까닭을 알 수 없습니다', '']);
  assert.deepEqual(said('작업 폴더를 찾지 못했습니다.'), ['작업 폴더를 찾지 못했습니다', '']);
  const long = '작업 폴더를 찾지 못했습니다. 폴더를 옮겼거나 이름을 바꿨으면 프로젝트 설정에서 새 폴더를 고른 뒤 요청을 다시 보내세요.';
  assert.deepEqual(said(long), ['작업 폴더를 찾지 못했습니다', long.slice(17)], '첫 문장만 제목이 된다');
  const one = long.replace('. ', ', ');
  assert.deepEqual(said(one), ['', one], '첫 문장이 길면 제목으로 삼지 않는다');
});

// F8: '완료 · 검증 안 됨' 옆에 '작업을 마치지 못했습니다'라고 적으면 서로 다른 말이 됩니다.
test('일은 끝났고 확인만 남은 결과에는 마치지 못했다고 하지 않는다', () => {
  const card = extra => runCard(run(extra), { current: true });
  const host = card({ status: 'error', outcome: outcome({ state: 'unverified', cause: 'unknown', code: 'EMPTY_RESPONSE' }) });
  assert.equal(host.title, '결과를 확인하지 못했습니다');
  assert.doesNotMatch(host.next, /멈춘 작업/u);
  const changes = { kind: 'git', files: [{ path: 'src/cart.js', after: ' M' }] };
  assert.equal(card({ outcome: undefined, verification: { status: 'not_run' }, changes }).title, '결과를 확인하지 못했습니다', '예전 기록');
  assert.equal(card({ outcome: undefined, verification: { ok: false }, changes }).title, RUN_CAUSES.check_failed.title, '끝났지만 검사가 실패한 예전 기록');
  assert.equal(card({ status: 'error', outcome: outcome({ state: 'failed', cause: 'unknown' }) }).title, '까닭을 알 수 없습니다');
});

test('오류 코드는 자세히 안에서만 보인다', t => {
  installDom(t);
  const { card } = mount(runCard(run({ outcome: unverified }), { current: true }));
  const inside = card().querySelector('.run-card-more');
  assert.ok(inside.textContent.includes('REVIEW_BLOCKED'));
  assert.ok(inside.querySelector('[data-action="log"]') && inside.querySelector('[data-action="environment"]'));
  inside.remove();
  assert.doesNotMatch(card().textContent, /REVIEW_BLOCKED/u);
});

test('허용하지 않은 요청은 까닭과 함께 자세히 안에 남는다', t => {
  installDom(t);
  const refusedRequests = [
    { agent: 'codex', kind: 'shell', request: 'npm install lodash', reason: 'user', text: '사용자가 거절했습니다.' },
    { agent: 'codex', kind: 'shell', request: null, reason: 'network', text: '인터넷에 접속하는 요청은 허용하지 않습니다.' },
  ];
  const { card } = mount(runCard(run({ refusedRequests, outcome: outcome({ files }) }), { current: true }));
  const inside = card().querySelector('.run-card-more');
  for (const part of ['허용하지 않은 요청', 'npm install lodash', '사용자가 거절했습니다.', '인터넷에 접속하는 요청은 허용하지 않습니다.']) assert.ok(inside.textContent.includes(part), part);
  assert.equal(inside.querySelectorAll('.run-card-item code').length, 1, '적지 않은 명령은 빈 칸으로도 보이지 않는다');
  inside.remove();
  assert.doesNotMatch(card().textContent, /거절|lodash/u);
  assert.equal(mount(runCard(run({ outcome: outcome({ files }) }), { current: true })).card().querySelector('.run-card-more'), null, '덧붙일 것이 없으면 자세히도 없다');
});

test('카드의 상태 말과 색은 공용 이름표와 같다', t => {
  installDom(t);
  for (const state of ['unverified', 'accepted', 'needs_fix', 'blocked', 'failed', 'stopped', 'interrupted', 'reverted', 'merge_pending']) {
    const { card } = mount(runCard(run({ outcome: outcome({ state }) }), { current: true }));
    const mark = card().querySelector('.state-mark');
    assert.equal(mark.textContent, RUN_STATES[state].word, state);
    assert.equal(mark.dataset.tone, RUN_STATES[state].tone, state);
  }
});

test('카드가 필요 없는 실행: 진행 중, 질문, 답변만 한 실행, 바꾼 것이 없는 완료', () => {
  for (const value of [{ status: 'running' }, { status: 'done', awaitingReply: true }, { outcome: outcome({ state: 'answered' }) }, { outcome: outcome() }]) assert.equal(runCard(run(value)), null);
  assert.ok(runCard(run({ outcome: outcome({ files }) })), '파일을 바꾼 완료');
  assert.ok(runCard(run({ outcome: outcome({ commits: [{ sha: 'abcdef1234', subject: '할인 수정' }] }) })), '커밋한 완료');
});

// 이 버튼은 이번 실행만이 아니라 세션의 권한을 켭니다. 승인 요청 카드에서는 '이 세션에서 계속 허용'과 '이번 실행만 허용'이 나뉘어 있습니다.
test('테스트를 허용하는 버튼이 있으면 그 권한이 계속 켜져 있음을 카드에 적는다', () => {
  const lasting = '허용하면 이 세션에서 테스트·빌드 실행을 계속 켜 둡니다. 세션 설정에서 다시 끌 수 있습니다.';
  const next = (value, options) => runCard(run(value), { current: true, ...options }).next;
  assert.equal(next({ outcome: unverified }), lasting);
  assert.equal(next({ outcome: undefined, status: 'blocked', blockedNeed: 'testShell' }, { actions: legacyActions(run({ outcome: undefined, status: 'blocked' }), { enable: 'testShell' }) }), lasting, '결과를 보내지 않는 호스트');
  // 전체 권한은 누르면 세션에서 계속 허용할지 따로 묻습니다.
  for (const options of [{ enable: '전체 권한 허용하고 이어서' }, { actions: legacyActions(run({ outcome: undefined, status: 'blocked' }), { enable: 'fullAccess' }) }]) {
    assert.doesNotMatch(next({ status: 'blocked', blockedNeed: 'fullAccess', outcome: options.enable && outcome({ state: 'blocked', cause: 'permission_full', actions: [{ id: 'resume', primary: true }] }) }, options), /계속 켜/u);
  }
  assert.doesNotMatch(next({ outcome: unverified }, { remote: true }), /계속 켜/u, '원격 접속에는 이 버튼이 없다');
  assert.equal(runCard(run({ outcome: unverified })).next, '', '지난 실행에는 이 버튼이 없다');
});

// 전체 권한을 켠 세션에서 npm publish처럼 막아 둔 명령 때문에 멈춰도 '이 작업에 필요한 권한이 없습니다'라고 했습니다.
test('권한을 켜도 허용되지 않는 요청 때문에 멈췄으면 권한이 없다고 하지 않고, 이어가면 어떻게 되는지 알린다', t => {
  installDom(t);
  const forbidden = { kind: 'shell', request: 'npm publish', reason: 'forbidden', text: '보안을 위해 막아 둔 명령입니다.' };
  const network = { kind: 'permissions', request: null, reason: 'network', text: '인터넷에 접속하는 요청은 허용하지 않습니다.' };
  const stopped = (refusedRequests, actions = [{ id: 'resume', primary: true }], extra = {}) => runCard(run({ status: 'error', refusedRequests, outcome: outcome({ state: 'failed', cause: 'permission_full', actions }) }), { current: true, ...extra });
  const closed = stopped([forbidden, network]);
  assert.equal(closed.title, '허용할 수 없는 요청이 있어 멈췄습니다');
  assert.equal(closed.next, '설정을 바꿔도 허용되지 않습니다. 이어서 진행하면 이 요청은 빼고 남은 작업을 합니다.', '기본 버튼이 있어도 적는다');
  const { card } = mount(closed);
  const [first, second] = card().querySelectorAll('.run-card-item');
  assert.equal(first.textContent, '보안을 위해 막아 둔 명령입니다.npm publish');
  assert.equal(second.textContent, '인터넷에 접속하는 요청은 허용하지 않습니다.', '비밀이 들어 있어 남기지 않은 요청은 까닭만 적는다');
  assert.ok(!card().querySelector('.run-card-more').textContent.includes('npm publish'), '카드에 적은 요청을 자세히에서 되풀이하지 않는다');
  assert.equal(stopped([forbidden], []).next, '설정을 바꿔도 허용되지 않습니다. 이 요청 없이 진행해 달라고 보내세요.');

  // 하나라도 권한을 켜서 풀리면 권한이 없다는 말이 맞습니다.
  const outside = { kind: 'shell', request: 'cat ../a', reason: 'outside', text: '작업 폴더 밖에서 실행하는 명령입니다.' };
  for (const rows of [[], undefined, [outside], [forbidden, outside], [{ ...forbidden, reason: 'user' }], [{ ...forbidden, reason: '모르는 까닭' }]]) assert.equal(stopped(rows).title, RUN_CAUSES.permission_full.title);
  assert.equal(stopped([forbidden], undefined, { enable: '전체 권한 허용하고 이어서' }).title, RUN_CAUSES.permission_full.title, '꺼진 권한이 따로 있으면 그 권한을 먼저 말한다');
  assert.equal(runCard(run({ status: 'error', refusedRequests: [forbidden], outcome: outcome({ state: 'failed', cause: 'timeout' }) }), { current: true }).title, RUN_CAUSES.timeout.title, '다른 까닭으로 멈춘 실행');
});

// 전체 권한을 이미 켰는데도 작업 폴더 밖의 요청이 거절되면 '필요한 권한이 없습니다'라고 했고, 켤 권한은 남아 있지 않았습니다.
test('전체 권한으로도 풀리지 않는 요청 때문에 멈췄으면 권한이 없다고 하지 않는다', () => {
  const title = (rows, extra) => runCard(run({ status: 'error', refusedRequests: rows, outcome: outcome({ state: 'failed', cause: 'permission_full', actions: [{ id: 'resume', primary: true }] }), ...extra }), { current: true }).title;
  const closed = '허용할 수 없는 요청이 있어 멈췄습니다';
  const row = (agent, reason) => ({ agent, kind: 'shell', request: 'node build.mjs', reason, text: reason });
  for (const reason of ['outside', 'file_outside', 'linked', 'moved', 'extra_access', 'too_many']) {
    assert.equal(title([row('anti', reason)]), closed, '안티그래비티: ' + reason);
    assert.equal(title([row('codex', reason)]), RUN_CAUSES.permission_full.title, '프로젝트에서 직접 하는 다른 에이전트는 전체 권한을 켜면 할 수 있다: ' + reason);
    assert.equal(title([row('codex', reason)], { worktree: '/tmp/copy' }), closed, '따로 둔 작업 사본에는 전체 권한이 적용되지 않는다: ' + reason);
  }
  assert.equal(title([row('anti', 'forbidden'), row('anti', 'outside')]), closed);
  assert.equal(title([row('anti', 'outside'), row('anti', 'user')]), RUN_CAUSES.permission_full.title, '사용자가 거절한 요청은 다시 허용할 수 있다');
  assert.equal(title([row('anti', 'tests_off')]), RUN_CAUSES.permission_full.title);
});

// 연결하지 않은 MCP 도구는 설정에서 고르면 쓸 수 있는데 '설정을 바꿔도 허용되지 않습니다'라고 했습니다.
test('연결하지 않은 도구 때문에 멈췄으면 어디에서 연결하는지 알린다', t => {
  installDom(t);
  const figma = { agent: 'codex', kind: 'mcp', request: 'figma', reason: 'connector', text: '이번 실행에 연결하지 않은 도구입니다.' };
  const forbidden = { agent: 'codex', kind: 'shell', request: 'npm publish', reason: 'forbidden', text: '보안을 위해 막아 둔 명령입니다.' };
  const stopped = (refusedRequests, actions = [{ id: 'resume', primary: true }], extra = {}) => runCard(run({ status: 'error', refusedRequests, outcome: outcome({ state: 'failed', cause: 'permission_full', actions }) }), { current: true, ...extra });
  const connect = ' MCP 도구가 필요하면 설정의 연결(MCP)에서 고른 뒤 /work로 요청하세요.';
  const model = stopped([figma]);
  assert.equal(model.title, '연결하지 않은 도구가 필요해 멈췄습니다');
  assert.equal(model.next, '이어서 진행하면 이 요청은 빼고 남은 작업을 합니다.' + connect);
  const { card } = mount(model);
  assert.equal(card().querySelector('.run-card-item').textContent, '이번 실행에 연결하지 않은 도구입니다.figma');
  assert.ok(!card().querySelector('.run-card-more').textContent.includes('figma'), '카드에 적은 요청을 자세히에서 되풀이하지 않는다');
  assert.equal(stopped([figma], []).next, '이 요청 없이 진행해 달라고 보내세요.' + connect);
  assert.equal(stopped([figma], undefined, { remote: true }).next, '이어서 진행하면 이 요청은 빼고 남은 작업을 합니다. MCP 도구는 Quorum을 실행 중인 Mac에서 연결하세요.', '원격 접속에서는 설정을 열 수 없다');
  const both = stopped([forbidden, figma]);
  assert.deepEqual([both.title, both.next, both.open.length], [model.title, model.next, 2], '막아 둔 명령과 함께여도 설정이 소용없다고 하지 않는다');
  assert.equal(stopped([figma, { ...forbidden, reason: 'user' }]).title, RUN_CAUSES.permission_full.title);
  assert.equal(stopped([figma], undefined, { current: false }).next, '', '지난 실행에는 할 일을 적지 않는다');
});

// 공유하는 동안 서버가 이어가는 버튼을 빼면 카드는 버튼을 되찾는 방법 옆에 '요청을 다시 보내세요'라고 적어 처음부터 다시 시키게 했습니다.
test('공유하는 동안 버튼이 빠진 카드는 원격 접속을 끄라는 안내와 다른 말을 하지 않는다', () => {
  const host = readFileSync(new URL('../crates/quorum-native/src/studio/classic/workflow/run_action.rs', import.meta.url), 'utf8');
  const note = /const WHILE_SHARED: &str = "([^"]+)"/u.exec(host)[1];
  const next = (cause, extra, options) => runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause, notes: [note], ...extra }) }), { current: true, ...options }).next;
  for (const cause of ['timeout', 'unknown', 'permission_full', 'interrupted', 'tests_unavailable']) assert.equal(next(cause), '', cause);
  assert.equal(next('timeout', { notes: [] }), RUN_CAUSES.timeout.again, '공유하지 않는 세션');
  assert.equal(next('timeout', { actions: [{ id: 'resume' }] }), RUN_CAUSES.timeout.next, '이어갈 수 있으면 그대로 권한다');
  assert.equal(next('user_action'), RUN_CAUSES.user_action.again, '답은 공유하는 동안에도 보낼 수 있다');
  assert.equal(next('permission_tests', { state: 'unverified', files }), '바뀐 내용을 직접 확인하세요.');
  assert.match(next('permission_full', undefined, { remote: true }), /Mac에서 허용/u);
});

// 바꿔 달라는 요청에 답변만 했거나, 커밋했다는데 커밋이 없는 것처럼 서버가 알리는 말은 카드가 없으면 어디에도 보이지 않습니다.
test('바꾼 파일이 없어도 서버가 남긴 안내가 있으면 카드를 두고, 지난 실행에서도 남긴다', t => {
  installDom(t);
  for (const [state, note] of [['answered', '진행 방법을 정하지 못해 파일을 바꾸지 않고 답변만 했습니다.'], ['done', '커밋했다는 보고가 있지만 새 커밋이 없습니다.'], ['done', '커밋할 변경이 없었습니다.']]) {
    for (const current of [true, false]) {
      const { card } = mount(runCard(run({ outcome: outcome({ state, notes: [note] }) }), { current }));
      assert.equal(card().textContent.trim(), RUN_STATES[state].word + note, note);
    }
  }
});

// .env처럼 앱이 내용을 저장하지 않는 파일만 바뀌면 목록은 비고 수(hidden)만 옵니다.
test('내용을 보이지 않는 파일만 바뀌어도 카드에 적고, 그 밖의 파일과 섞어 세지 않는다', t => {
  installDom(t);
  const shown = value => {
    const element = mount(runCard(run({ outcome: outcome({ files: value }) }), { current: true })).card();
    return [element.querySelector('.run-card-files-summary').textContent, ...element.querySelector('.run-card-file-list').querySelectorAll('.field-hint').map(item => item.textContent)];
  };
  assert.deepEqual(shown({ count: 0, added: null, removed: null, hidden: 1, list: [] }), ['파일 1개', '내용을 보이지 않는 파일 1개']);
  assert.deepEqual(shown({ ...files, hidden: 1 }), ['파일 3개: cart.js 외 2개+6−1', '내용을 보이지 않는 파일 1개']);
  assert.deepEqual(shown({ ...files, count: 52, hidden: 3 }), ['파일 55개: cart.js 외 54개+6−1', '그 밖의 파일 50개', '내용을 보이지 않는 파일 3개']);
  assert.equal(runCard(run({ outcome: outcome({ files: { count: 0, hidden: 0, list: [] } }) })), null);
});

test('되돌릴 수 없다는 말은 서버가 이미 했으면 되풀이하지 않는다', () => {
  const only = { count: 0, added: null, removed: null, hidden: 1, list: [] };
  const notes = given => runCard(run({ outcome: outcome({ files: only, notes: given }) }), { current: true }).notes;
  assert.deepEqual(notes([]), ['바꾸기 전 내용이 저장되지 않아 이 화면에서 되돌릴 수 없습니다.']);
  assert.deepEqual(notes(['.env는 앱에서 되돌릴 수 없습니다.']), ['.env는 앱에서 되돌릴 수 없습니다.']);
});

// 무엇을 확인하지 못했는지 말하지 않는 항목입니다. 검토 보고가 없으면 요청과 '요청한 작업'만 목록에 남았습니다.
test('내용이 없거나 요청을 그대로 되풀이하는 항목은 빼고, 까닭이 있으면 그 까닭을 적는다', () => {
  const request = '할인 계산을 고쳐 줘';
  const open = (items, asked = request) => runCard(run({ request: asked, outcome: outcome({ state: 'unverified', cause: 'report_incomplete', open: items }) }), { current: true }).open
    .map(({ label, evidence, command }) => [label, evidence, command].filter(Boolean).join(' | '));
  assert.deepEqual(open([{ label: '요청 내용: 할인 계산을 고쳐 줘', evidence: '', command: '' }, { label: '요청한 작업', evidence: '', command: '' }]), []);
  assert.deepEqual(open([{ label: '요청한 작업', evidence: '테스트를 실행하지 못했습니다.', command: 'npm test' }, { label: '요청 내용: 할인 계산을 고쳐 줘', evidence: '테스트를 실행하지 못했습니다.', command: 'npm test' }]), ['테스트를 실행하지 못했습니다. | npm test'], '같은 까닭은 한 번만');
  assert.deepEqual(open([{ label: '요청한 결과', evidence: '', command: 'npm test' }]), ['npm test']);
  // 요청의 일부만 확인하지 못했으면 어느 부분인지가 내용입니다.
  const both = '할인 계산을 고쳐 줘. 테스트도 돌려 줘.';
  assert.deepEqual(open([{ label: '요청 내용: 테스트도 돌려 줘.' }], both), ['요청 내용: 테스트도 돌려 줘.']);
  assert.deepEqual(open([{ label: '요청 내용: 할인 계산을 고쳐 줘.' }, { label: '요청 내용: 테스트도 돌려 줘.' }], both), []);
  const long = '할인 계산을 '.repeat(40) + '고쳐 줘';
  assert.deepEqual(open([{ label: '요청 내용: ' + long.slice(0, 190) + '…' }], long), [], '길어서 잘린 요청');
  assert.deepEqual(open([{ label: '할인이 상품 금액에만 적용된다' }, { label: '내용을 표시할 수 없는 항목' }]), ['할인이 상품 금액에만 적용된다', '내용을 표시할 수 없는 항목']);
});

// 물음을 작은 글로 적고 '이어서 진행'만 보이면, 답 없이 눌러 같은 자리에서 다시 멈춥니다.
test('답을 받아야 이어지는 실행은 제목이 답을 청하고, 물음을 본문 크기로 보이며, 어디에 답하는지 알린다', t => {
  installDom(t);
  const detail = '운영 서버 주소를 알려 주셔야 합니다.';
  const held = (extra, options) => runCard(run({ status: 'blocked', outcome: outcome({ state: 'blocked', cause: 'user_action', detail, actions: [{ id: 'resume', primary: true }], ...extra }) }), { current: true, ...options });
  const { card } = mount(held());
  assert.equal(card().querySelector('.run-card-title').textContent, '답변이나 조치가 필요합니다');
  assert.equal(card().querySelector('.run-card-question').textContent, detail);
  assert.equal(card().querySelector('.run-card-detail'), null, '같은 물음을 두 번 적지 않는다');
  assert.equal(card().querySelector('.run-card-next').textContent, '답은 입력창에 적어 보내세요. 조치를 마쳤으면 이어서 진행하세요.', '기본 버튼이 있어도 적는다');
  assert.doesNotMatch(held({ actions: [] }).next, /다시 보내세요|이어서 진행/u);
  assert.deepEqual(held({ open: [{ label: '남은 화면' }] }).ask, [detail], '남은 항목이 있어도 물음은 보인다');
  assert.deepEqual([held(undefined, { current: false }).ask, held(undefined, { current: false }).detail], [[], detail], '지난 실행의 물음은 기록으로만 남는다');

  // 질문을 따로 남긴 실행은 그 질문을 보인다. 결과를 보내지 않는 예전 기록도 같다.
  const asked = ['부분 환불을 허용할까요?', '언제부터 적용할까요?'];
  const old = runCard({ id: 'old', status: 'blocked' }, { current: true, actions: [], asked });
  assert.deepEqual([old.title, old.ask, old.next], ['답변이 필요합니다', asked, '답은 입력창에 적어 보내세요.']);
  assert.equal(mount(old).card().querySelectorAll('.run-card-question').length, 2);
  assert.deepEqual(runCard({ id: 'old', status: 'error' }, { current: true, actions: [], asked }).ask, [], '실패한 실행은 답을 기다리는 것이 아니다');
});

// 커밋까지 해 달라는 요청은 일을 마쳐도 커밋이 남습니다. 답할 것이 없는데 입력창에 적으라고 하면 커밋하는 대신 새 요청을 보내게 됩니다.
test('커밋만 남은 실행은 답을 청하지 않고 커밋 버튼만 권한다', t => {
  installDom(t);
  const detail = '요청한 커밋이 남았습니다. 파일과 메시지를 확인한 뒤 커밋하세요.';
  const left = (actions, options) => runCard(run({ status: 'done', outcome: outcome({ state: 'blocked', cause: 'user_action', detail, files, actions }) }), { current: true, ...options });
  const sent = [{ id: 'commit', primary: true }, { id: 'accept' }, { id: 'view_changes' }, { id: 'undo' }];
  const { card } = mount(left(sent));
  assert.equal(card().querySelector('.run-card-title').textContent, '직접 하실 일이 있습니다');
  assert.equal(card().querySelector('.run-card-question').textContent, detail);
  assert.equal(card().querySelector('.run-card-next'), null, '할 일은 물음과 버튼이 이미 말한다');
  assert.doesNotMatch(card().textContent, /입력창|답변|이어서/u);
  assert.equal(card().querySelector('.primary').textContent, '커밋');
  // 다른 곳에서 커밋했으면 커밋할 파일이 없어 버튼이 빠지고, 남은 버튼으로 끝낼 수 있습니다.
  assert.equal(left(sent, { committable: false }).next, '이미 커밋했으면 ‘이대로 완료’를 누르세요.');
  assert.equal(left([{ id: 'view_changes' }]).next, '', '없는 버튼을 누르라고 하지 않는다');
  assert.equal(left([], { current: false }).title, '직접 하실 일이 있습니다', '지난 실행');
  // 답을 받아야 이어지는 실행은 완료로 오지 않습니다.
  assert.equal(runCard(run({ status: 'blocked', outcome: outcome({ state: 'blocked', cause: 'user_action', detail: '주소를 알려 주세요.', actions: [{ id: 'resume', primary: true }] }) }), { current: true }).title, '답변이나 조치가 필요합니다');
});

test('작업을 어떻게 나눴는지는 자세히 안에 적고, 그것만으로는 카드를 두지 않는다', t => {
  installDom(t);
  const split = '작업을 나누지 못해 요청 전체를 한 번에 진행했습니다.';
  for (const value of [{ status: 'done', outcome: outcome({ files, notes: [split] }) }, { outcome: { ...unverified, notes: [split] } }]) {
    const { card } = mount(runCard(run(value), { current: true }));
    const inside = card().querySelector('.run-card-more');
    assert.ok(inside.textContent.includes(split));
    inside.remove();
    assert.ok(!card().textContent.includes(split));
  }
  assert.equal(runCard(run({ outcome: outcome({ notes: [split] }) })), null);
});

test('완료한 실행도 변경 보기, 커밋, 되돌리기를 같은 카드에서 고른다', t => {
  installDom(t);
  const model = runCard(run({ outcome: outcome({ files, actions: [{ id: 'view_changes' }, { id: 'commit' }, { id: 'undo' }] }) }), { current: true });
  assert.equal(model.boxed, true, '파일을 바꾼 결과는 모두 같은 틀에 담는다');
  const { card } = mount(model);
  assert.deepEqual(card().querySelectorAll('.run-card-actions button').map(item => item.textContent), ['변경 보기', '커밋', '되돌리기']);
});

test('지난 실행의 카드에는 이어가기 버튼 없이 변경 보기만 남긴다', () => {
  // 호스트는 지난 실행의 커밋을 권하지 않습니다.
  const actions = unverified.actions.filter(({ id }) => id !== 'commit');
  const model = runCard(run({ outcome: { ...unverified, actions } }), { current: false });
  assert.equal(model.boxed, true, '다음 요청을 보냈다고 틀이 사라져 글이 옮겨지지 않는다');
  assert.deepEqual(model.actions.map(action => [action.id, action.primary]), [['view_changes', false]]);
});

const labels = model => model.actions.map(action => action.label);

// FLOW-12, FLOW-13: 되돌리기는 되돌릴 수 있어야 하고, 지난 실행에서도 남은 것만 권합니다.
test('되돌린 파일이 있으면 되돌리기 취소를 두고, 지난 실행에는 일을 다시 시작하는 버튼을 두지 않는다', () => {
  const done = outcome({ files, actions: [{ id: 'view_changes' }, { id: 'commit' }, { id: 'undo' }] });
  const partly = runCard(run({ outcome: done, undo: { files: 1, maybeMine: 0, undone: 1, partial: false } }), { current: true });
  assert.deepEqual(labels(partly), ['변경 보기', '커밋', '되돌리기', '되돌리기 취소']);
  assert.ok(partly.notes.includes('파일 1개를 되돌렸습니다.'));
  assert.deepEqual(labels(runCard(run({ outcome: done, undo: { files: 2, undone: 0 } }), { current: true, committable: false })), ['변경 보기', '되돌리기'], '이미 커밋했으면 커밋을 권하지 않는다');
  const past = outcome({ state: 'needs_fix', cause: 'defect', files, actions: [{ id: 'fix_findings', primary: true }, { id: 'view_changes' }, { id: 'undo' }] });
  assert.deepEqual(labels(runCard(run({ outcome: past }), { current: false })), ['변경 보기', '되돌리기']);
});

// 반영하지 못한 결과를 보관하거나 버린 뒤에는 그 실행의 카드가 남은 길을 보입니다. 보관한 결과의 동작은 방의 목록(savedTrees)이 정합니다.
test('따로 보관한 결과는 지난 실행의 카드에서 다시 반영하거나 버리고, 버린 결과는 대기 중이라고 하지 않는다', () => {
  const waiting = outcome({ state: 'merge_pending', cause: 'merge_conflict', files, actions: [{ id: 'merge_retry', primary: true }, { id: 'keep_copy' }, { id: 'view_changes' }] });
  const kept = run({ status: 'error', copy: 'kept', worktree: '/data/worktrees/a', outcome: waiting });
  const ready = { runId: 'run-1', actions: [{ id: 'merge_retry', primary: true }, { id: 'discard_copy', primary: false }] };
  const model = runCard(kept, { saved: ready });
  assert.deepEqual(labels(model), ['변경 보기', '지금 프로젝트에 다시 반영', '작업 결과 버리기']);
  assert.ok(model.actions.every(action => !action.primary), '이미 정한 일을 다시 재촉하지 않는다');
  const unfinished = { ...ready, actions: [{ id: 'resume', primary: true }, { id: 'discard_copy', primary: false }] };
  assert.deepEqual(labels(runCard(kept, { saved: unfinished })), ['변경 보기', '작업 다시 불러오기', '작업 결과 버리기'], '남은 작업이 있으면 다시 불러오고, 버리는 것은 끝에 둔다');
  assert.equal(RUN_ACTIONS.restore_copy.path, RUN_ACTIONS.merge_retry.path);
  assert.deepEqual(labels(runCard(kept, {})), ['변경 보기'], '목록에서 빠지면 동작도 거둔다');
  const discarded = run({ status: 'error', copy: 'discarded', outcome: waiting });
  assert.equal(runCard(discarded, {}), null, '버린 결과는 서버가 대화에 한 줄로 적는다');
  assert.equal(runStateKey(discarded), 'reverted', '실행 기록에도 반영 대기로 남지 않는다');
});

// 짝지은 기기의 요청 가운데 작업 사본을 정하는 것과 실행 전체를 되돌리는 것은 Mac에 묻지도 않고 거절됩니다. 눌러도 안 되는 버튼만 있고 어디서 하는지는 알 수 없었습니다.
test('원격 접속에서는 Mac에서만 되는 동작을 빼고, 무엇을 Mac에서 하는지 한 번만 적는다', () => {
  const says = (extra, options) => { const model = runCard(run(extra), { current: true, remote: true, ...options }); return [labels(model), model.next]; };
  const waiting = outcome({ state: 'merge_pending', cause: 'merge_conflict', files, actions: [{ id: 'merge_retry', primary: true }, { id: 'view_changes' }, { id: 'keep_copy' }, { id: 'discard_copy' }] });
  assert.deepEqual(says({ status: 'blocked', worktree: '/data/a', outcome: waiting }), [['변경 보기'], '작업 결과는 따로 보관되어 있습니다. 반영하거나 버리는 일은 Mac에서 할 수 있습니다.']);
  const unsure = outcome({ state: 'unverified', cause: 'report_incomplete', files, actions: [{ id: 'retry_review', primary: true }, { id: 'accept' }, { id: 'view_changes' }, { id: 'keep_copy' }, { id: 'discard_copy' }] });
  assert.deepEqual(says({ worktree: '/data/a', outcome: unsure }), [['검토만 다시', '변경 보기', '이대로 완료'], '작업 결과를 따로 보관하거나 버리는 일은 Mac에서 할 수 있습니다.'], '기본 동작이 있어도 빠진 것은 알린다');
  // 따로 보관한 결과는 지난 실행의 카드에 남는다.
  const kept = { status: 'error', copy: 'kept', worktree: '/data/a', outcome: waiting };
  const saved = ids => ({ runId: 'run-1', actions: ids.map(id => ({ id })) });
  assert.deepEqual(says(kept, { current: false, saved: saved(['merge_retry', 'discard_copy']) }), [['변경 보기'], '반영하거나 버리는 일은 Mac에서 할 수 있습니다.']);
  assert.deepEqual(says(kept, { current: false, saved: saved(['resume', 'discard_copy']) }), [['변경 보기'], '작업을 다시 불러오거나 버리는 일은 Mac에서 할 수 있습니다.']);
  assert.deepEqual(says(kept, { current: false }), [['변경 보기'], ''], '빠진 것이 없으면 말도 없다');
});

test('원격 접속에서도 커밋과 파일을 골라 되돌리기, 되돌리기 취소는 두고, 실행 전체 되돌리기는 Mac에서 하게 한다', () => {
  const done = outcome({ files, actions: [{ id: 'view_changes' }, { id: 'commit' }, { id: 'undo' }] });
  const says = extra => { const model = runCard(run({ outcome: done, ...extra }), { current: true, remote: true }); return [labels(model), model.next]; };
  assert.deepEqual(says({ undo: { files: 2, undone: 0 } }), [['변경 보기', '커밋', '되돌리기'], '']);
  assert.deepEqual(says({ undo: { files: 1, undone: 1 } }), [['변경 보기', '커밋', '되돌리기', '되돌리기 취소'], '']);
  assert.deepEqual(says({}), [['변경 보기', '커밋'], '되돌리기는 Mac에서 할 수 있습니다.'], '파일별 기록이 없으면 실행 전체를 되돌린다');
  const old = runCard({ id: 'old', status: 'done', checkpoint: { id: 'c' }, changes: { kind: 'git', files: [{ path: 'a.js', after: ' M' }] } }, { current: true, remote: true, actions: [{ id: 'view_changes' }, { id: 'undo' }] });
  assert.deepEqual([labels(old), old.next], [['변경 보기'], '되돌리기는 Mac에서 할 수 있습니다.'], '결과를 보내지 않는 호스트');
});

// 결과를 정리하는 요청(ack-failure)도 짝지은 기기에서는 늘 거절됩니다. 권한 안내와 겹치면 Mac 이야기는 한 번만 합니다.
test('원격 접속에는 정리 버튼을 두지 않고, 권한 안내가 있으면 Mac 안내를 되풀이하지 않는다', () => {
  const failed = runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause: 'timeout', actions: [{ id: 'resume', primary: true }] }) }), { current: true, remote: true, canSettle: true, heldJobs: true });
  assert.deepEqual(labels(failed), ['이어서 진행']);
  assert.ok(failed.notes.includes('끝나지 않은 결과가 있어 예약 실행을 미루고 있습니다.'));
  const locked = outcome({ state: 'unverified', cause: 'permission_tests', files, actions: [{ id: 'allow_tests_retry', primary: true }, { id: 'accept' }, { id: 'view_changes' }, { id: 'keep_copy' }, { id: 'discard_copy' }] });
  const model = runCard(run({ worktree: '/data/a', outcome: locked }), { current: true, remote: true });
  assert.deepEqual(labels(model), ['변경 보기', '이대로 완료']);
  assert.equal(model.next.match(/Mac/gu).length, 1, model.next);
});

test('모두 되돌린 실행은 되돌리기 취소만 권하고, 사라진 결과의 검사와 파일을 내세우지 않는다', () => {
  const reverted = outcome({ state: 'reverted', checks: unverified.checks, files: { ...files, count: 1 } });
  const model = runCard(run({ status: 'stopped', outcome: reverted, undo: { files: 1, maybeMine: 1, undone: 2 } }), { current: true });
  assert.deepEqual(labels(model), ['되돌리기 취소']);
  assert.equal(model.checks, null);
  assert.equal(model.files.title, '되돌리지 않은 파일 1개');
  assert.equal(runCard({ id: 'old', status: 'stopped', error: 'RESTORED', changes: { kind: 'git', files: [{ path: 'a.js', after: ' M' }] } }, { current: true }).files, null, '예전 호스트의 목록은 모두 되돌린 것이다');
});

test('바꾸기 전 내용이 저장되지 않았으면 되돌릴 수 없다고 카드에 적는다', () => {
  const made = outcome({ files, actions: [{ id: 'view_changes' }] });
  assert.ok(runCard(run({ outcome: made }), { current: true }).notes.some(text => /되돌릴 수 없습니다/u.test(text)));
  assert.deepEqual(runCard(run({ outcome: made, checkpoint: { id: 'c' } }), { current: true }).notes, []);
  assert.deepEqual(runCard(run({ outcome: outcome({ files, actions: [{ id: 'undo' }] }) }), { current: true }).notes, [], '되돌리기 버튼과 어긋나는 말을 하지 않는다');
  // 아직 반영하지 않은 작업 사본의 변경은 프로젝트를 바꾸지 않았으므로 되돌릴 것이 없습니다.
  const waiting = outcome({ state: 'merge_pending', cause: 'merge_conflict', files, actions: [{ id: 'merge_retry', primary: true }, { id: 'view_changes' }] });
  assert.deepEqual(runCard(run({ status: 'error', outcome: waiting }), { current: true }).notes, []);
});

test('답변만 한 실행도 커밋이 남았으면 커밋 버튼을 두고, 다음 요청 뒤에는 거둔다', () => {
  const asked = outcome({ state: 'answered', actions: [{ id: 'commit', primary: true }] });
  const model = runCard(run({ outcome: asked }), { current: true });
  assert.deepEqual(labels(model), ['커밋']);
  assert.equal(model.boxed, false);
  assert.equal(runCard(run({ outcome: asked }), { current: false }), null);
});

test('기본 동작이 없으면 할 일을 문장으로 알리고, 있으면 되풀이하지 않는다', () => {
  const quota = actions => runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause: 'quota', resetAt: soon, actions }) }), { current: true, agents: ['codex'], autoResume: true });
  const waiting = actions => runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause: 'login', actions }) }), { current: true, agents: ['codex'] });
  assert.equal(waiting([{ id: 'resume' }]).next, RUN_CAUSES.login.next);
  assert.equal(waiting([{ id: 'switch_agent', primary: true }]).next, '');
  assert.match(quota([{ id: 'resume' }]).title, /에 자동으로 이어집니다$/u);
  assert.equal(quota([{ id: 'resume' }]).next, '', '스스로 이어가면 사용자가 할 일은 없다');
});

// 백업에서 되살린 세션의 결과에는 이어갈 버튼이 없습니다. 그래도 '검토만 다시 실행하세요.'라고 안내했습니다.
test('이어갈 버튼이 없으면 어떤 까닭에서도 없는 버튼을 누르라고 하지 않는다', () => {
  const advice = (cause, extra = {}, actions = [{ id: 'view_changes' }]) => runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause, files, actions, ...extra }) }), { current: true }).next;
  for (const cause of Object.keys(RUN_CAUSES)) {
    for (const state of ['failed', 'blocked', 'unverified', 'needs_fix']) assert.doesNotMatch(advice(cause, { state }), /이어서|다시 (?:검토|확인|실행)|검토만/u, cause + ' ' + state);
  }
  assert.equal(advice('interrupted'), '요청을 다시 보내세요.');
  assert.equal(advice('login'), '다시 로그인한 뒤 요청을 다시 보내세요.', '먼저 갖출 것은 남긴다');
  assert.equal(advice('report_incomplete', { state: 'unverified' }), '', '채운 변경 보기가 할 일을 말한다');
  assert.equal(advice('report_incomplete', { state: 'unverified' }, [{ id: 'accept' }]), '바뀐 내용을 직접 확인하세요.', '끝난 일을 처음부터 다시 시키지 않는다');
  assert.equal(advice('report_incomplete', { state: 'unverified', files: null }, []), '요청을 다시 보내세요.');
  assert.equal(advice('report_incomplete', { state: 'unverified' }, [{ id: 'retry_review' }]), RUN_CAUSES.report_incomplete.next, '버튼이 있으면 그 버튼을 가리킨다');
  assert.equal(advice('model_missing'), RUN_CAUSES.model_missing.next, '버튼 없이 할 수 있는 일은 그대로 적는다');
});

test('바뀐 파일이 없으면 바뀐 내용을 확인하라고 하지 않는다', () => {
  const advice = (cause, value, actions = [{ id: 'accept' }]) => runCard(run({ status: 'error', outcome: outcome({ state: 'unverified', cause, files: value, detail: '이 실행은 파일을 바꾸지 않았습니다.', actions }) }), { current: true }).next;
  for (const cause of ['unknown', 'tests_unavailable']) {
    assert.equal(advice(cause, files), '바뀐 내용을 직접 확인하세요.');
    assert.equal(advice(cause, { count: 0, hidden: 1, list: [] }), '바뀐 내용을 직접 확인하세요.', '내용을 보이지 않는 파일도 바뀐 파일이다');
    for (const none of [null, { count: 0, hidden: 0, list: [] }]) assert.equal(advice(cause, none), '요청을 다시 보내세요.');
    assert.equal(advice(cause, null, [{ id: 'retry_review' }]), '', '이어갈 버튼이 할 일을 말한다');
  }
});

test('한도가 이미 풀렸으면 풀릴 때까지 기다리라고 하지 않고, 맡길 에이전트가 없으면 바꾸라고 하지 않는다', () => {
  const advice = (resetAt, actions) => runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause: 'quota', resetAt, actions }) }), { current: true }).next;
  const past = new Date(Date.now() - 60_000).toISOString();
  assert.equal(advice(soon, [{ id: 'switch_agent', primary: true }, { id: 'resume' }]), '한도가 풀리면 여기에 ‘이어서 진행’ 버튼이 나옵니다.');
  assert.equal(advice(past, [{ id: 'resume' }]), '', '이어서 진행이 기본 버튼이 된다');
  assert.equal(advice(null, []), '한도가 풀리면 요청을 다시 보내세요.');
  assert.equal(advice(past, []), '요청을 다시 보내세요.');
});

test('한도가 풀린 카드는 첫 줄에서 풀렸다고 말하고, 하던 에이전트가 이어가는 버튼 하나만 앞세운다', async t => {
  installDom(t);
  const calls = [], past = new Date(Date.now() - 60_000).toISOString();
  const raw = "You've hit your session limit", actions = [{ id: 'switch_agent', primary: true }, { id: 'resume' }];
  const limited = (resetAt, extra = {}) => run({ status: 'error', outcome: outcome({ state: 'failed', cause: 'quota', code: 'QUOTA_LIMIT', resetAt, detail: raw, actions, ...extra }) });
  const options = { current: true, canSettle: true, agents: ['codex', 'anti'], limited: 'claude' };
  const { card } = mount(runCard(limited(past), options), async (action, id, { agent } = {}) => { calls.push([action.id, agent]); });
  const texts = selector => card().querySelectorAll(selector).map(item => item.textContent);
  assert.deepEqual(texts('.run-card-title'), ['클로의 사용 한도가 풀렸습니다']);
  assert.deepEqual([texts('.state-word'), card().querySelector('.state-mark').dataset.tone, card().dataset.state], [['이어서 가능'], 'attention', 'limit_over'], '이어갈 수 있는 일을 실패라고 하지 않는다');
  assert.deepEqual(texts('.run-card-actions button'), ['이어서 진행', '다른 에이전트에게 넘겨 이어서', '확인 필요에서 빼기']);
  assert.deepEqual(texts('.run-card-actions .primary'), ['이어서 진행']);
  assert.deepEqual(texts('.run-card-actions .quiet-button'), ['다른 에이전트에게 넘겨 이어서', '확인 필요에서 빼기'], '넘기거나 빼는 것도 버튼으로 보이지만 이어가는 버튼보다 조용하다');
  assert.equal(card().querySelector('.run-card-facts'), null, '풀렸다는 말을 되풀이하지 않는다');
  // 제공사의 글은 자세히에 있습니다.
  assert.deepEqual(texts('.run-card-detail'), ['클로가 요청을 처리하다 멈췄습니다.']);
  assert.match(card().querySelector('.run-card-meta').textContent, /^제공사 메시지You've hit your session limit/u);
  assert.equal(texts('.run-card-links button')[0], '실행 기록 보기', '동작은 버튼 줄에만 있다');
  await press(card(), 'switch_agent');
  assert.match(card().querySelector('.run-card-actions').textContent, /이어서 맡을 에이전트를 고르세요/u);
  card().querySelector('.run-card-actions').querySelector('button').click();
  await new Promise(setImmediate);
  assert.deepEqual(calls, [['switch_agent', 'codex']]);

  const before = runCard(limited(soon), options);
  assert.deepEqual([before.state, before.provider], ['limited', raw], '한도는 실패가 아니다');
  assert.match(before.title, /^클로의 한도가 .*에 풀립니다$/u);
  assert.match(runCard(limited(soon), { ...options, limited: undefined }).title, /^한도가/u, '누구의 한도인지 모르면 짐작하지 않는다');
  assert.deepEqual(before.actions.map(({ id, primary, early }) => [id, primary, early]), [['switch_agent', true, undefined], ['settle', false, undefined], ['resume', false, true]], '풀리기 전에 이어가면 다시 멈추므로 뒤에 둔다');
  const unknown = runCard(limited(null), options);
  assert.deepEqual([unknown.state, unknown.title, unknown.detail, unknown.provider], ['limited', '클로의 한도가 언제 풀리는지 알 수 없습니다', '', raw], '제공사의 영어 글은 늘 자세히에 있다');
  assert.deepEqual(unknown.actions.filter(({ early }) => early), [], '풀렸을 수도 있으므로 이어가는 버튼을 미루지 않는다');
  const alone = runCard(limited(past, { actions: [] }), options);
  assert.deepEqual([alone.title, alone.next], ['클로의 사용 한도가 풀렸습니다', '요청을 다시 보내세요.']);
  const old = runCard(limited(past), { limited: 'claude' });
  assert.deepEqual([old.state, old.title, old.halted], ['limited', '클로가 요청을 처리하다 멈췄습니다', ''], '지난 실행에서는 풀렸는지가 뜻이 없다');
  // 결과를 보내지 않는 호스트의 까닭은 카드의 첫 줄과 같은 말입니다.
  assert.equal(runCard({ id: 'old', status: 'error', error: 'QUOTA_LIMIT' }, { current: true, actions: [], reported: '사용 한도에 도달했습니다.', limited: 'claude' }).detail, '');
});

// 정산 배치의 카드에는 '실패'와 제공사의 글만 있어, 누가 무엇을 하다 멈췄는지는 대화를 거슬러 올라가야 알 수 있었습니다.
test('한도 카드는 누가 무엇을 하다 멈췄는지와 바뀐 파일이 없다는 것을 한 줄로 적는다', t => {
  installDom(t);
  const quota = extra => outcome({ state: 'failed', cause: 'quota', code: 'QUOTA_LIMIT', resetAt: soon, actions: [{ id: 'resume' }], ...extra });
  const taskResults = [{ agent: 'codex', status: 'done', title: '조회 확인' }, { agent: 'claude', status: 'error', title: '수수료 조회 묶기' }];
  const line = (extra, options) => runCard(run({ status: 'error', taskResults, outcome: quota(), ...extra }), { current: true, limited: 'claude', ...options }).halted;
  assert.equal(line(), '클로가 ‘수수료 조회 묶기’ 작업을 하다 멈췄습니다. 바뀐 파일은 없습니다.');
  assert.equal(line({ outcome: quota({ files }) }), '클로가 ‘수수료 조회 묶기’ 작업을 하다 멈췄습니다.', '바뀐 파일은 아래의 목록이 말한다');
  assert.equal(line({ taskResults: undefined }), '클로가 요청을 처리하다 멈췄습니다.');
  assert.equal(line(undefined, { limited: '' }), '', '누구인지 모르면 짐작하지 않는다');
  assert.equal(line({ outcome: quota({ cause: 'timeout' }) }), '');
  const { card } = mount(runCard(run({ status: 'error', taskResults, outcome: quota() }), { current: true, limited: 'claude' }));
  assert.equal(card().querySelector('.run-card-detail').textContent, line());
  // 검토하다 걸린 한도는 결과의 상태가 다른 말을 하므로 까닭과 풀리는 때를 따로 적습니다.
  const review = runCard(run({ outcome: quota({ state: 'unverified', files }) }), { current: true, limited: 'codex' });
  assert.deepEqual([review.state, review.title], ['unverified', '코덱의 ' + RUN_CAUSES.quota.title]);
  assert.match(review.next, /에 한도가 풀립니다\. 한도가 풀리면 여기에 ‘이어서 진행’ 버튼이 나옵니다\.$/u);
});

// 끝난 카드의 버튼 셋이 똑같아 무엇부터 볼지 알 수 없었고, 되돌리기가 커밋 바로 옆에 있었습니다.
test('끝난 결과는 변경 보기를 채우고 커밋은 보통 버튼으로, 되돌리기는 배경 없이 떼어 둔다', t => {
  installDom(t);
  const actions = [{ id: 'view_changes' }, { id: 'commit' }, { id: 'undo' }];
  const drawn = (state, sent = actions, options) => mount(runCard(run({ outcome: outcome({ state, files, actions: sent }) }), { current: true, ...options })).card().querySelectorAll('.run-card-actions button').map(item => [item.textContent, item.className]);
  const wanted = [['변경 보기', 'primary'], ['커밋', 'quiet-button'], ['되돌리기', 'text-button']];
  for (const state of ['done', 'accepted']) assert.deepEqual(drawn(state), wanted, state);
  assert.deepEqual(drawn('done', [{ id: 'commit', primary: true }, { id: 'view_changes' }, { id: 'undo' }]), wanted, '호스트가 커밋을 앞세워도 같다');
  assert.deepEqual(drawn('done', actions, { current: false }).map(([, look]) => look), ['quiet-button', 'quiet-button', 'text-button'], '지난 실행은 할 일을 권하지 않는다');
  const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
  assert.match(css, /\.run-card-actions \{[^}]*gap: var\(--space-2\);/u);
  assert.match(css, /\.run-card-actions > \* \+ \.text-button \{ margin-inline-start: var\(--space-2\); \}/u, '8px에 8px을 더해 16px 떨어진다');
  assert.match(css, /\.run-card > \.run-card-actions > \.primary \{ flex-basis: 100%; \}/u, '좁은 화면에서는 채운 버튼이 한 줄을 다 쓴다');
});

test('이어가는 동작이 하나뿐인 카드는 그 버튼을 채우고, 둘 이상이면 호스트가 고른 대로 둔다', () => {
  const strong = (actions, options) => runCard(run({ status: 'stopped', outcome: outcome({ state: 'stopped', cause: 'stopped_user', actions }) }), { current: true, ...options }).actions.filter(({ primary }) => primary).map(({ id }) => id);
  assert.deepEqual(strong([{ id: 'resume' }]), ['resume']);
  assert.deepEqual(strong([{ id: 'resume' }, { id: 'view_changes' }, { id: 'undo' }]), ['resume']);
  assert.deepEqual(strong([{ id: 'resume' }, { id: 'retry_review' }]), []);
  assert.deepEqual(strong([{ id: 'retry_review' }, { id: 'resume', primary: true }]), ['resume']);
  assert.deepEqual(strong([{ id: 'resume' }], { dropped: true }), [], '뺀 카드는 재촉하지 않는다');
});

// 통과하지 못한 결과 옆의 패널에서 채운 버튼이 '파일 1개 커밋' 하나뿐이라, 고칠 것이 있는 파일을 커밋하라는 말로 읽혔습니다.
test('통과하지 못한 결과는 패널을 열어도 카드의 버튼만 채우고, 커밋은 끝난 결과에서만 앞세운다', () => {
  const actions = [{ id: 'fix_findings', primary: true }, { id: 'retry_review' }, { id: 'accept' }, { id: 'view_changes' }, { id: 'commit' }, { id: 'undo' }];
  const model = reading => runCard(run({ status: 'blocked', outcome: outcome({ state: 'needs_fix', cause: 'defect', files, actions }) }), { current: true, reading });
  for (const reading of ['', 'this', 'other']) assert.deepEqual(model(reading).actions.filter(({ primary }) => primary).map(({ label }) => label), ['고치고 다시 검토'], reading);
  const next = (state, extra) => commitsNext(run({ outcome: outcome({ state }), ...extra }));
  for (const state of ['needs_fix', 'unverified', 'blocked', 'failed']) assert.equal(next(state, { status: 'blocked' }), false, state);
  for (const state of ['done', 'accepted', 'answered', 'stopped']) assert.equal(next(state), true, state);
  assert.equal(commitsNext(run({ status: 'done', outcome: outcome({ state: 'blocked', cause: 'user_action' }) })), true, '커밋만 남은 실행');
  assert.equal(next('unverified', { outcome: outcome({ state: 'unverified', quiet: true }) }), true, '테스트 결과만 없는 결과');
  assert.equal(commitsNext(null), true, '실행이 없는 세션');
});

// '고칠 것 있음' 아래에 '키보드만으로 결제창을 열고 닫을 수 있다'라고만 적혀, 된 것으로 읽혔습니다.
test('고칠 것이 있는 결과의 요구사항은 까닭을 먼저 적고 못 지킨 조건이라고 말하며, 확인만 못 한 요구사항은 그렇게 말하지 않는다', t => {
  installDom(t);
  const open = [{ id: 'finding1', kind: 'defect', label: 'Escape 키로 결제창을 닫을 수 없습니다.', evidence: '', command: '' }, { id: 'R1', kind: 'requirement', label: '키보드만으로 결제창을 열고 닫을 수 있다', evidence: 'src/pay.js에 Escape 처리가 없습니다.', command: '' }];
  const names = (state, cause) => mount(runCard(run({ status: 'blocked', outcome: outcome({ state, cause, open }) }), { current: true })).card().querySelectorAll('.run-card-item').map(item => item.textContent);
  assert.deepEqual(names('needs_fix', 'defect'), ['Escape 키로 결제창을 닫을 수 없습니다.', 'src/pay.js에 Escape 처리가 없습니다.못 지킨 조건: 키보드만으로 결제창을 열고 닫을 수 있다']);
  for (const args of [['unverified', 'report_incomplete'], ['accepted']]) assert.equal(names(...args).at(-1), 'src/pay.js에 Escape 처리가 없습니다.확인 못 한 조건: 키보드만으로 결제창을 열고 닫을 수 있다', '이대로 완료해도 된 것으로 읽히지 않는다');
});

test('지적과 같은 명령이나 같은 파일을 같은 낱말로 대는 요구사항은 그 지적에 붙이고, 뜻이 비슷한지는 짐작하지 않는다', () => {
  const defect = { id: 'finding1', kind: 'defect', label: '할인이 두 번 적용됩니다.', evidence: '할인이 두 번 적용됩니다. src/cart.js 12번째 줄에서 할인을 다시 뺍니다.', command: '' };
  const left = (requirement, found = {}) => openList({ outcome: { state: 'needs_fix', open: [{ ...defect, ...found }, { id: 'R1', kind: 'requirement', label: '할인은 한 번만 적용된다', evidence: '', command: '', ...requirement }] } }).length;
  assert.equal(left({ evidence: 'src/cart.js: 할인이 두 번 적용됩니다' }), 1, '같은 파일과 같은 낱말');
  assert.equal(left({ command: 'npm test' }, { command: 'npm test' }), 1, '같은 명령');
  assert.equal(left({ evidence: 'src/price.js: 할인이 두 번 적용됩니다' }), 2, '다른 파일');
  assert.equal(left({ evidence: 'src/cart.js에서 합계가 틀립니다' }), 2, '다른 말');
  assert.equal(left({ evidence: '할인이 두 번 적용됩니다' }), 2, '파일을 대지 않았다');
  assert.equal(left({}), 2);
  assert.equal(left({ command: 'npm test' }), 2);
  const [one, two] = ['할인은 한 번만 적용된다', '합계는 원 단위로 맞는다'].map((label, i) => ({ id: 'R' + i, kind: 'requirement', label, evidence: '', command: 'npm test' }));
  assert.deepEqual(openList({ outcome: { state: 'needs_fix', open: [{ ...defect, command: 'npm test' }, one, two] } }).map(({ unmet }) => unmet), [[one.label, two.label]], '같은 명령을 대는 요구사항이 둘이면 그 지적 아래에 둘 다 남긴다');
});

test('기본 버튼은 줄의 맨 앞에, 되돌리거나 버리는 버튼은 맨 끝에 둔다', () => {
  const order = actions => labels(runCard(run({ status: 'error', outcome: outcome({ state: 'needs_fix', cause: 'defect', files, actions }) }), { current: true, canSettle: true }));
  assert.deepEqual(order([{ id: 'undo' }, { id: 'view_changes' }, { id: 'fix_findings', primary: true }]), ['고치고 다시 검토', '변경 보기', '확인 필요에서 빼기', '되돌리기']);
});

test('확인 필요에서 뺀 결과는 틀을 지키고 색과 기본 버튼만 거두며, 이어갈 버튼은 남는다', t => {
  const failed = run({ status: 'error', outcome: outcome({ state: 'failed', cause: 'timeout', actions: [{ id: 'resume', primary: true }] }) });
  assert.equal(runCard(failed, { current: true }).boxed, true);
  const dropped = runCard(failed, { current: true, dropped: true });
  assert.deepEqual([dropped.boxed, goingOnLabel(dropped)], [true, '이어서 진행'], '틀이 사라지면 글이 옆으로 움직인다');
  installDom(t);
  const { card } = mount(dropped);
  assert.deepEqual(card().querySelectorAll('.run-card-actions button').map(item => [item.className, item.textContent]), [['quiet-button', '이어서 진행']]);
  assert.ok(card().classList.contains('is-dropped') && card().classList.contains('is-boxed'));
  assert.ok(!mount(runCard(failed, { current: true })).card().classList.contains('is-dropped'));
  const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
  assert.match(css, /\.run-card\.is-dropped \.state-mark, \.run-card\.is-dropped \.state-mark > \.us-status-icon \{ color: var\(--muted\); \}/u);
  assert.equal(goingOnLabel(runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause: 'timeout', files, actions: [{ id: 'view_changes' }] }) }), { current: true })), '');
  assert.equal(goingOnLabel(null), '');
});

test('오늘 풀리는 한도는 시각만, 다른 날이면 날짜까지 적는다', () => {
  const now = new Date(2026, 11, 23, 9, 0);
  assert.equal(resetText(new Date(2026, 11, 23, 21, 5).toISOString(), now), '21:05에 한도가 풀립니다.');
  assert.match(resetText(new Date(2026, 11, 24, 1, 5).toISOString(), now), /24.*01:05에/u);
  assert.equal(resetText(null), '');
  assert.equal(resetText(new Date(2026, 11, 23, 8, 59).toISOString(), now), '한도가 풀렸습니다.', '지난 시각을 앞으로 풀린다고 하지 않는다');
});

test('사용자가 중단한 실행은 실패로 적지 않고 바꾼 파일이 남아 있음을 알린다', () => {
  const model = runCard(run({ status: 'stopped', error: 'STOPPED', outcome: undefined, changes: { kind: 'git', files: [{ path: 'src/half.txt', before: '', after: '??' }] } }), { current: true, actions: [] });
  assert.equal(model.state, 'stopped');
  assert.equal(model.title, '바꾼 파일 1개는 그대로 있습니다');
  assert.equal(model.next, '');
  assert.equal(runCard(run({ status: 'stopped', outcome: undefined }), { current: true, actions: [] }).title, '', '코드를 남기지 않는 호스트의 중단');
});

// F4: 결과를 보내지 않는 호스트의 실패는 까닭도, 할 일도 없이 '작업을 마치지 못했습니다'로만 남았습니다.
test('결과가 없는 실패는 답변에 적힌 까닭을 남기고, 이어갈 버튼이 없으면 이어서 진행하라고 하지 않는다', () => {
  const failed = extra => runCard({ id: 'old', status: 'error', ...extra }, { current: true, actions: [], reported: '사용 한도에 도달했습니다.' });
  assert.deepEqual([failed().title, failed().detail], ['사용 한도에 도달했습니다', '']);
  assert.equal(failed().next, '요청을 다시 보내세요.');
  assert.equal(runCard({ id: 'old', status: 'error' }, { current: true, actions: [{ id: 'resume' }] }).next, RUN_CAUSES.unknown.next, '버튼이 있으면 그 버튼을 가리킨다');
  assert.equal(runCard({ id: 'old', status: 'error' }, { reported: '사용 한도에 도달했습니다.' }).title, '사용 한도에 도달했습니다', '지난 실행에도 까닭은 남는다');
  const done = runCard({ id: 'old', status: 'done', changes: { kind: 'git', files: [{ path: 'a.js', after: ' M' }] } }, { current: true, reported: '사용 한도에 도달했습니다.' });
  assert.deepEqual([done.title, done.detail], ['파일 1개를 바꿨습니다', ''], '끝낸 실행에는 지나간 실패를 적지 않는다');
});

// F3: 결과를 보내는 호스트에는 권한을 켜는 동작이 없어, 권한 때문에 멈춘 카드에는 누를 것이 없었습니다.
test('권한이 꺼져 멈췄으면 그 권한을 허용하는 버튼이 기본이고, 지난 실행에는 두지 않는다', () => {
  const held = run({ status: 'blocked', outcome: outcome({ state: 'blocked', cause: 'permission_full', actions: [{ id: 'resume', primary: true }, { id: 'view_changes' }] }) });
  const model = runCard(held, { current: true, enable: '전체 권한 허용하고 이어서' });
  assert.deepEqual(model.actions.map(action => [action.id, action.label, action.primary]), [['enable_retry', '전체 권한 허용하고 이어서', true], ['view_changes', '변경 보기', false], ['resume', '이어서 진행', false]]);
  assert.equal(model.next, '', '버튼이 할 일을 말한다');
  assert.deepEqual(labels(runCard(held, { current: false, enable: '전체 권한 허용하고 이어서' })), ['변경 보기']);
});

// F19: 더 새로운 호스트가 보낸 이름이나 동작을 화면의 버튼으로 믿지 않습니다.
test('모르는 동작은 호스트가 이름을 붙여 보내도 그리지 않고, 아는 동작의 이름은 화면이 정한다', () => {
  const model = runCard(run({ status: 'blocked', outcome: outcome({ state: 'blocked', actions: [
    { id: 'grant_everything', label: '모두 허용', primary: true }, { id: 'enable_retry', label: '전체 권한 허용' }, { id: 'settle', label: '정리' },
    { id: 'resume', label: '승인하고 푸시', primary: 'yes', confirm: true }, { id: 'view_changes' },
  ] }) }), { current: true });
  assert.deepEqual(model.actions, ['resume', 'view_changes'].map(id => ({ id, label: RUN_ACTIONS[id].label, primary: id === 'resume', confirm: false })), '이어가는 동작이 하나뿐이면 화면이 그것을 채운다');
});

test('결과를 보내지 않는 호스트의 실행도 같은 까닭과 동작으로 그린다', () => {
  assert.equal(legacyCause({ error: 'REVIEW_BLOCKED', reviewStop: 'stalled' }), 'defect');
  assert.equal(legacyCause({ error: 'REVIEW_BLOCKED', reviewStop: 'invalid_report' }), 'report_incomplete');
  assert.equal(legacyCause({ error: 'TASK_BLOCKED', blockedNeed: 'testShell', blockedReason: 'permission' }), 'permission_tests');
  assert.equal(legacyCause({ error: 'QUOTA_LIMIT' }), 'quota');
  assert.equal(legacyCause({ failure: { kind: 'timeout' } }), 'timeout');
  assert.equal(legacyCause({ error: 'SOMETHING_NEW' }), 'unknown');
  const ids = (value, can) => legacyActions(value, can).map(action => action.id + (action.primary ? '*' : ''));
  assert.deepEqual(ids({ status: 'error', error: 'REVIEW_BLOCKED', reviewStop: 'stalled' }, { retry: true }), ['fix_findings*', 'retry_review'], '결함이 있으면 다시 검토만 하는 버튼이 기본이 아니다');
  assert.deepEqual(ids({ status: 'error', error: 'REVIEW_BLOCKED', reviewStop: 'invalid_report' }, { retry: true }), ['retry_review*']);
  assert.deepEqual(ids({ status: 'stopped', error: 'STOPPED', changes: { files: [{}] } }, { retry: true, undo: true, commit: true }), ['resume', 'view_changes', 'commit', 'undo']);
  assert.deepEqual(ids({ status: 'error', error: 'QUOTA_LIMIT' }, { retry: true, commit: true }), ['resume*'], '바꾼 파일이 없는 실행에는 커밋을 두지 않는다');
  assert.deepEqual(ids({ status: 'stopped', error: 'RESTORED', changes: { files: [{}] } }, { undo: true, commit: true }), ['view_changes', 'undo'], '되돌린 실행에는 커밋할 결과가 없다');
  assert.deepEqual(legacyActions({ status: 'blocked' }, { enable: 'testShell', retry: true }).map(action => action.label), [RUN_ACTIONS.allow_tests_retry.label]);
  assert.equal(legacyActions({ status: 'blocked' }, { enable: 'fullAccess' })[0].label, '전체 권한 허용하고 이어서');
});

test('누른 동작은 한 번만 보내고, 실패하면 카드 안에 까닭을 적는다', async t => {
  installDom(t);
  const calls = [];
  let finish;
  const { card } = mount(runCard(run({ outcome: unverified }), { current: true }), (action, runId) => {
    calls.push([action.id, runId]);
    return new Promise((_, reject) => { finish = reject; });
  });
  // 누른 버튼을 잠그거나 새로 만들면 키보드 초점이 사라지고, 버튼이 연 창을 닫아도 돌아올 곳이 없습니다.
  const pressed = card().querySelector('[data-action="allow_tests_retry"]');
  pressed.focus();
  const first = press(card(), 'allow_tests_retry');
  await press(card(), 'accept');
  assert.deepEqual(calls, [['allow_tests_retry', 'run-1']]);
  assert.deepEqual([pressed.getAttribute('aria-disabled'), Boolean(pressed.disabled)], ['true', false]);
  finish(Error('그사이 상태가 바뀌었습니다.'));
  await first;
  assert.equal(card().querySelector('.run-card-error').textContent, '그사이 상태가 바뀌었습니다.');
  assert.equal(card().querySelector('.primary'), pressed, '누른 버튼이 그대로 남는다');
  assert.equal(pressed.getAttribute('aria-disabled'), null);
  assert.equal(document.activeElement, pressed);
});

test('카드 안에서 고르거나 그만두면 초점이 처음 누른 버튼으로 돌아온다', async t => {
  installDom(t);
  const value = run({ outcome: outcome({ state: 'merge_pending', cause: 'merge_conflict', actions: [{ id: 'merge_retry', primary: true }, { id: 'discard_copy' }, { id: 'switch_agent' }] }) });
  const { card } = mount(runCard(value, { current: true, agents: ['codex', 'anti'] }), async () => { throw Error('지금은 바꿀 수 없습니다.'); });
  const focused = () => document.activeElement.dataset.action;
  const inRow = label => card().querySelectorAll('.run-card-actions button').find(item => item.textContent === label);
  await press(card(), 'discard_copy');
  await inRow('취소').click();
  assert.equal(focused(), 'discard_copy');
  assert.ok(card().contains(document.activeElement), '보이는 버튼에 있다');
  await press(card(), 'switch_agent');
  await inRow('안티').click();
  assert.equal(card().querySelector('.run-card-ask'), null, '실패하면 처음 버튼들이 돌아온다');
  assert.equal(focused(), 'switch_agent');
});

test('초점이 있던 동작이 사라지면 다른 동작이 아니라 카드로 옮긴다', t => {
  installDom(t);
  const { cards, card } = mount(runCard(run({ outcome: unverified }), { current: true }));
  card().querySelector('[data-action="accept"]').focus();
  const accepted = outcome({ state: 'accepted', files, actions: [{ id: 'view_changes' }, { id: 'undo' }] });
  cards.render(runCard(run({ outcome: accepted }), { current: true }));
  assert.equal(document.activeElement, card(), '이어서 누른 Enter가 고르지 않은 일을 시작하지 않는다');
  cards.render(runCard(run({ outcome: outcome({ state: 'failed', cause: 'unknown' }) }), { current: true }));
  assert.equal(document.activeElement, card(), '카드에 있던 초점은 새 카드에 남는다');
  document.body.focus();
  cards.render(runCard(run({ outcome: accepted }), { current: true }));
  assert.equal(document.activeElement, document.body, '카드 밖의 초점은 건드리지 않는다');
});

// 되묻는 줄과 다시 그린 카드는 초점을 받습니다. 이어진 Enter가 실행을 시작하거나 버리지 않게 쉴 버튼에 적어 둡니다(press-guard.js).
test('시작하거나 버리는 버튼과 되묻는 답에는 쉰다고 적고, 보기만 하는 버튼과 취소에는 적지 않는다', async t => {
  installDom(t);
  const { card } = mount(runCard(run({ outcome: outcome({ state: 'failed', cause: 'timeout', files, actions: [{ id: 'resume', primary: true }, { id: 'view_changes' }, { id: 'discard_copy' }] }) }), { current: true }));
  const marked = () => card().querySelectorAll('.run-card-actions button').map(item => [item.textContent, item.dataset.press]);
  assert.deepEqual(marked(), [['이어서 진행', 'rest'], ['변경 보기', undefined], ['작업 결과 버리기', 'rest']]);
  await press(card(), 'discard_copy');
  assert.deepEqual(marked().map(([, mark]) => mark), ['rest', undefined]);
});

test('처리하는 동안에는 되묻는 줄도 열지 않는다', async t => {
  installDom(t);
  let finish;
  const { card } = mount(runCard(run({ outcome: outcome({ state: 'merge_pending', cause: 'merge_conflict', actions: [{ id: 'merge_retry', primary: true }, { id: 'discard_copy' }] }) }), { current: true }), () => new Promise(done => { finish = done; }));
  const sent = press(card(), 'merge_retry');
  await press(card(), 'discard_copy');
  assert.equal(card().querySelector('.run-card-ask'), null);
  finish();
  await sent;
});

test('초점을 지키려고 끄지 않은 버튼도 잠긴 것으로 보인다', () => {
  const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
  const locked = /:is\(([^)]*)\) button\[aria-disabled="true"\]:is\(\*, :hover\) \{([^}]*)\}/u.exec(css);
  // 프로젝트 MCP 카드의 버튼은 목록을 다 볼 때까지 잠겨 있고 제 모양(점선)이 따로 있어, 요청 카드의 버튼 줄만 고릅니다.
  assert.deepEqual(locked?.[1].split(', '), ['.run-card-actions', '.changes-actions', '.file-picker', '.automation-actions', '.mcp-permission > .mcp-permission-actions']);
  assert.match(locked[2], /background: var\(--quiet-fill\);.* color: var\(--muted\);/u, '끈 버튼과 같은 모양');
  assert.doesNotMatch(locked[2], /opacity: 0?\./u, '글자를 흐리지 않는다');
});

// 창 안에서 끝낸 일이 카드를 새로 그리면, 창이 닫힐 때 브라우저가 돌아갈 버튼은 이미 없습니다.
test('창을 닫은 뒤 초점이 사라졌으면 카드가 받고, 다른 곳에 있으면 그대로 둔다', t => {
  installDom(t);
  const { cards, card } = mount(runCard(run({ outcome: outcome({ files, actions: [{ id: 'commit' }, { id: 'view_changes' }] }) }), { current: true }));
  cards.focus('run-1', 'view_changes');
  assert.equal(document.activeElement, card().querySelector('[data-action="view_changes"]'));
  document.body.focus();
  cards.focus('run-1', 'undo');
  assert.equal(document.activeElement, card(), '없는 동작이면 카드');
  const elsewhere = node('input');
  document.body.append(elsewhere);
  elsewhere.focus();
  cards.focus('run-1', 'commit');
  assert.equal(document.activeElement, elsewhere);
  document.body.focus();
  cards.focus('없는 실행');
  assert.equal(document.activeElement, document.body);
});

test('이어받을 에이전트가 하나면 묻지 않고 그 이름으로 바로 보낸다', async t => {
  installDom(t);
  const calls = [];
  const { card } = mount(runCard(run({ status: 'error', outcome: outcome({ state: 'failed', cause: 'quota', actions: [{ id: 'switch_agent', primary: true }] }) }), { current: true, agents: ['anti'] }),
    async (action, runId, options) => { calls.push([action.id, options.agent]); });
  assert.equal(card().querySelector('[data-action="switch_agent"]').textContent, '안티에게 넘겨 이어서', '버튼은 무엇이 바뀌는지 말한다');
  await press(card(), 'switch_agent');
  assert.deepEqual(calls, [['switch_agent', 'anti']], '누가 이어받는지 호스트에도 알린다');
});

test('거절당하는 동안 카드가 새로 그려져도 까닭은 보이는 카드에 남는다', async t => {
  installDom(t);
  const view = mount(runCard(run({ outcome: unverified }), { current: true }), async () => {
    view.cards.render(runCard(run({ outcome: outcome({ state: 'unverified', cause: 'source_changed', actions: [{ id: 'retry_review', primary: true }] }) }), { current: true }));
    throw Error('검토한 뒤 작업 결과가 바뀌었습니다.');
  });
  await press(view.card(), 'accept');
  assert.match(view.card().textContent, /검토하는 동안 파일이 바뀌었습니다/u);
  assert.equal(view.card().querySelector('.run-card-error').textContent, '검토한 뒤 작업 결과가 바뀌었습니다.');
});

test('버리는 동작은 카드 안에서 한 번 더 묻고, 이어받을 에이전트는 이름으로 고른다', async t => {
  installDom(t);
  const calls = [];
  const act = async (action, runId, options) => { calls.push([action.id, options.agent]); };
  const { card } = mount(runCard(run({ outcome: outcome({ state: 'merge_pending', cause: 'merge_conflict', actions: [{ id: 'discard_copy' }, { id: 'switch_agent' }] }) }), { current: true, agents: ['codex', 'anti'] }), act);
  await press(card(), 'discard_copy');
  assert.equal(calls.length, 0);
  assert.match(card().querySelector('.run-card-ask').textContent, /파일로 저장한 뒤/u);
  // Enter를 길게 누르면 누름이 이어진다. 질문을 읽기 전에 버리지 않게 초점은 취소에 둔다.
  assert.equal(document.activeElement.textContent, '취소');
  await document.activeElement.click();
  assert.deepEqual([calls.length, card().querySelector('.run-card-ask')], [0, null]);
  await press(card(), 'discard_copy');
  await card().querySelector('.run-card-actions .danger').click();
  assert.deepEqual(calls, [['discard_copy', undefined]]);
  await press(card(), 'switch_agent');
  assert.equal(document.activeElement.textContent, '코덱', '고르기만 하는 질문은 첫 후보에서 시작한다');
  await card().querySelectorAll('.run-card-actions button').find(item => item.textContent === '안티').click();
  assert.deepEqual(calls.at(-1), ['switch_agent', 'anti']);
  assert.deepEqual([withGa('코덱'), withGa('클로'), withGa('Codex')], ['코덱이', '클로가', 'Codex가']);
});

test('다른 실행이 도는 동안에는 보기만 하는 버튼을 남기고 나머지는 잠근다', async t => {
  installDom(t);
  const calls = [];
  const { cards, card } = mount(runCard(run({ outcome: unverified }), { current: true }), async action => { calls.push(action.id); });
  card().querySelector('[data-action="allow_tests_retry"]').focus();
  cards.render(runCard(run({ outcome: unverified }), { current: true, busy: true }));
  const locked = card().querySelector('[data-action="allow_tests_retry"]');
  assert.equal(locked.getAttribute('aria-disabled'), 'true');
  assert.match(locked.title, /지금 하는 실행이 끝나면/u);
  assert.equal(document.activeElement, locked, '잠긴 동안에도 초점을 잃지 않는다');
  assert.equal(card().querySelector('[data-action="view_changes"]').getAttribute('aria-disabled'), null);
  await locked.click();
  await press(card(), 'accept');
  assert.deepEqual(calls, []);
  await press(card(), 'view_changes');
  assert.deepEqual(calls, ['view_changes']);
});

test('같은 내용으로 다시 그리면 펼친 목록과 초점을 그대로 둔다', async t => {
  installDom(t);
  const value = run({ outcome: unverified });
  const { cards, card } = mount(runCard(value, { current: true }));
  const first = card();
  const list = first.querySelector('.run-card-files');
  list.open = true;
  await list.dispatch('toggle');
  first.querySelector('[data-action="view_changes"]').focus();
  assert.equal(cards.render(runCard(structuredClone(value), { current: true })), first);
  const changed = cards.render(runCard(value, { current: true, busy: true }));
  assert.notEqual(changed, first);
  assert.equal(changed.querySelector('.run-card-files').open, true);
  assert.equal(document.activeElement, changed.querySelector('[data-action="view_changes"]'));
});

test('검사 결과에는 센 주체를 밝히고, 카드 코드는 화면 규칙을 지킨다', () => {
  assert.equal(checksText({ passed: 3, failed: 1, skipped: 0, source: 'agent' }), '테스트 3개 통과 · 1개 실패 · 에이전트 보고');
  assert.equal(checksText({ passed: 0, failed: 0, skipped: 0, source: 'host' }), '결과 없음');
  const source = readFileSync(new URL('../public/run-card.js', import.meta.url), 'utf8');
  assert.doesNotMatch(source, /innerHTML|\.style\./u);
});

const units = entries => withRetryGroups(entries.map((_, index) => ({ kind: 'entry', index })), retryGroups(entries));
test('카드는 실행의 마지막 메시지 바로 뒤에 하나씩 놓인다', () => {
  const entries = [
    { id: 'u1', author: 'user', runId: 'a' }, { id: 'c1', author: 'claude', runId: 'a' }, { id: 'c2', author: 'codex', runId: 'a' },
    { id: 'u2', author: 'user', runId: 'b' }, { id: 'c3', author: 'claude', runId: 'b' },
  ];
  assert.deepEqual([...cardPlaces(entries, units(entries), ['a', 'b'])], [[2, ['a']], [4, ['b']]]);
  assert.deepEqual([...cardPlaces(entries, units(entries), ['b', 'c'])], [[4, ['b', 'c']]], '메시지를 남기지 못한 마지막 실행은 대화 끝에 둔다');
  assert.deepEqual([...cardPlaces(entries, units(entries), ['old', 'b'])], [[4, ['b']]], '대화에서 지워진 예전 실행은 자리가 없다');
  assert.deepEqual([...cardPlaces([], [], ['a'])], []);
});

test('이미 다시 시도한 실패 묶음 안에는 카드를 두지 않는다', () => {
  const entries = [
    { id: 'u1', author: 'user', runId: 'a' },
    { id: 'c1', author: 'codex', runId: 'a', error: true, failure: { kind: 'timeout' }, text: '제한 시간을 넘겼습니다.' },
    { id: 's1', author: 'system', retryOf: 'a', runId: 'b', text: '다시 시도합니다.' },
    { id: 'c2', author: 'codex', runId: 'b', text: '마쳤습니다.' },
  ];
  const drawn = units(entries);
  assert.ok(drawn.some(unit => unit.kind === 'retries'), '접힌 묶음이 있는 대화');
  assert.deepEqual([...cardPlaces(entries, drawn, ['a', 'b'])], [[drawn.length - 1, ['b']]]);
});

// '이대로 완료'나 '지금 프로젝트에 다시 반영'으로 시작한 실행은 안내 한 줄만 남기고, 그 안내는 앞선 실패와 함께 접힙니다. 카드까지 사라져 변경 보기와 되돌리기를 누를 곳이 없었습니다.
test('안내만 남긴 실행의 카드는 접힌 묶음에 가려지지 않고 그 안내가 있던 자리에 놓인다', () => {
  const failed = { id: 'c1', author: 'codex', runId: 'a', error: true, failure: { kind: 'review' }, text: '검토를 마치지 못했습니다.' };
  const note = { id: 's1', author: 'system', retryOf: 'a', runId: 'b', text: '이전 결과를 유지하고 남은 단계부터 다시 시작합니다.' };
  const accepted = [{ id: 'u1', author: 'user', runId: 'a' }, failed, note];
  const drawn = units(accepted);
  assert.deepEqual(drawn.map(unit => unit.kind), ['entry', 'retries']);
  assert.deepEqual([...cardPlaces(accepted, drawn, ['b'])], [[1, ['b']]]);
  // 실패한 답과 안내 사이에 다른 답이 있으면 그 뒤에, 다음 요청보다는 앞에 둔다.
  const longer = [...accepted.slice(0, 2), { id: 'c2', author: 'claude', runId: 'a', text: '여기까지 했습니다.' }, note, { id: 'u2', author: 'user', runId: 'c' }, { id: 'c3', author: 'codex', runId: 'c' }];
  assert.deepEqual([...cardPlaces(longer, units(longer), ['b', 'c'])], [[2, ['b']], [4, ['c']]]);
});

test('답변 하나의 문제는 받은 내용과 까닭으로 나누고, 코드는 떼어 낸다', () => {
  const failed = (text, failure, extra) => replyTrouble({ author: 'codex', text, error: true, failure, ...extra });
  assert.deepEqual(failed('여기까지 고쳤습니다.\n\n한도에 도달했습니다. (QUOTA_LIMIT)', { kind: 'quota' }), { state: 'limited', body: '여기까지 고쳤습니다.', title: RUN_CAUSES.quota.title });
  assert.equal(failed('', { kind: 'other', cause: 'login' }).title, RUN_CAUSES.login.title, '서버가 보낸 까닭이 먼저다');
  assert.equal(failed('새 오류가 났습니다. (NEW_CODE)', { kind: 'other' }).title, '새 오류가 났습니다.', '모르는 까닭은 서버 문장을 코드 없이 보인다');
  assert.equal(failed('요청을 중단했습니다.', { kind: 'stopped' }, { error: undefined, interrupted: true }).state, 'stopped');
  const held = replyTrouble({ author: 'claude', text: '빌드를 실행해야 합니다.', taskStatus: 'blocked', blockedReason: 'permission', blockedNeed: 'testShell' });
  assert.deepEqual(held, { state: 'blocked', body: '빌드를 실행해야 합니다.', title: RUN_CAUSES.permission_tests.title });
  assert.equal(replyTrouble({ author: 'claude', text: '마쳤습니다.' }), null);
  // 답변 아래 한 줄도 카드와 같은 까닭을 말합니다. 다른 에이전트의 요청은 이 답변의 까닭이 아닙니다.
  const refused = (agent, reason = 'forbidden', extra) => ({ status: 'error', refusedRequests: [{ agent, reason, text: '허용하지 않은 요청입니다.' }], ...extra });
  const entry = { author: 'codex', text: '', error: true, failure: { kind: 'permission', cause: 'permission_full' } };
  assert.equal(replyTrouble(entry, refused('codex')).title, '허용할 수 없는 요청이 있어 멈췄습니다');
  assert.equal(replyTrouble(entry, refused('claude')).title, RUN_CAUSES.permission_full.title);
  assert.equal(replyTrouble(entry, refused('codex', 'outside', { worktree: '/tmp/copy' })).title, '허용할 수 없는 요청이 있어 멈췄습니다');
  assert.equal(replyTrouble(entry, refused('codex', 'connector')).title, '연결하지 않은 도구가 필요해 멈췄습니다');
  assert.equal(replyTrouble(entry, undefined).title, RUN_CAUSES.permission_full.title);
  assert.equal(replyTrouble({ ...held, author: 'claude', text: '빌드를 실행해야 합니다.', failure: null, taskStatus: 'blocked', blockedReason: 'permission' }, null).title, RUN_CAUSES.permission_full.title, '기록이 없는 답변');
  // 형식대로 쓰다가 끊긴 답은 글로 보이지 않고, 끝까지 쓴 JSON 답은 그대로 둔다.
  const cut = text => replyTrouble({ author: 'codex', text: text + '\n\n요청을 중단했습니다.', interrupted: true, failure: { kind: 'stopped' } }).body;
  assert.equal(cut('{"status":"done","message":"고쳤'), '');
  assert.equal(cut('{"name":"할인"}'), '{"name":"할인"}');
  assert.equal(cut('고쳤'), '고쳤');
  assert.equal(replyTrouble({ author: 'claude', text: '', pending: true, failure: { kind: 'timeout' } }), null);
});

// 다시 누르기만 하면 같은 까닭으로 또 멈춥니다. 버튼이 있어도 먼저 할 일을 적습니다.
test('에이전트가 명령을 묻지 못해 멈추면 버튼이 있어도 먼저 할 일을 적는다', () => {
  for (const [code, cause, words] of [['CLAUDE_CANNOT_ASK', 'claude_unasked', /업데이트/u], ['CODEX_CANNOT_ASK', 'codex_unasked', /전체 권한을 끄고/u]]) {
    const actions = [{ id: 'resume', primary: true }, { id: 'switch_agent' }];
    const shown = runCard(run({ status: 'error', error: code, outcome: outcome({ state: 'failed', cause, code, actions }) }), { current: true });
    assert.equal(shown.title, RUN_CAUSES[cause].title);
    assert.equal(shown.next, RUN_CAUSES[cause].next);
    assert.match(shown.next, words);
    assert.equal(legacyCause({ error: code }), cause);
  }
});

// 커밋 버튼이 카드와 패널에 둘 있으면 어느 쪽이 무엇을 커밋하는지 알 수 없습니다.
test('패널이 변경 보기를 보이는 동안 카드는 커밋과 되돌리기를 내주고, 보던 버튼으로 패널을 닫는다', t => {
  installDom(t);
  const done = run({ outcome: outcome({ files, actions: [{ id: 'commit', primary: true }, { id: 'view_changes' }, { id: 'undo' }] }), undo: { files: 1, undone: 1 } });
  const names = reading => runCard(done, { current: true, reading }).actions.map(({ id, primary, expanded = false }) => [id, primary, expanded]);
  assert.deepEqual(names(''), [['view_changes', true, false], ['commit', false, false], ['undo', false, false], ['redo', false, false]]);
  assert.deepEqual(names('this'), [['view_changes', false, true]]);
  assert.deepEqual(names('other'), [['view_changes', false, false], ['undo', false, false], ['redo', false, false]], '다른 것을 보고 있으면 커밋만 뺀다');
  const { card } = mount(runCard(done, { current: true, reading: 'this' }));
  assert.equal(card().querySelector('[data-action="view_changes"]').getAttribute('aria-expanded'), 'true');
});
