// 합의 결과와 기록이 판단에 필요한 말만 먼저 보이는지, 적던 이유를 잃지 않는지, 실패를 숨기지 않는지 확인한다.
import assert from 'node:assert/strict';
import test from 'node:test';
import { createQuorumController, verdictText } from '../public/quorum-ui.js';
import { fakeDocument } from './fixtures/dom.js';

const tick = () => new Promise(resolve => setImmediate(resolve));
// 펼치지 않아도 보이는 글입니다.
const shown = element => [...element.childNodes].map(child => (typeof child === 'string' ? child
  : child.hidden ? '' : child.tagName === 'DETAILS' ? shown(child.children.find(item => item.tagName === 'SUMMARY')) : shown(child))).join(' ');

const verdict = {
  preset: 'general', status: 'conditional', statusLabel: '조건부 합의 · 보완 필요', seq: 4, contentHash: 'e12416648c4154d0', gitHead: '25cec1d9a0b', diffHash: 'aa',
  counts: { approve: 1, concern: 1, block: 0, total: 2 }, weights: { totalWeight: 2, approvePercent: 50 },
  votes: [{ agent: 'claude', vote: 'concern', confidence: 'medium', summary: '받은 날부터 세야 합니다.', modelId: 'claude-opus-5-6', weight: 1 },
    { agent: 'codex', vote: 'approve', confidence: 'high', summary: '7일이 맞습니다.', modelId: 'gpt-5.6-codex', weight: 1.25, isSkeptic: true }],
  conditions: ['배송 완료일부터 셉니다.'], openConflicts: ['배송 완료일부터 셉니다.'], actionItems: ['환불 기한을 바꿉니다.'],
  requestText: '환불 기한을 정해 줘', conclusion: '환불 기한은 7일입니다.',
};
const room = { id: 'r1', workspace: '/work/shop' };

function records(t, { data = {}, answer, onRerunConsensus = () => {} } = {}) {
  const doc = fakeDocument(), calls = [], copied = [];
  globalThis.document = doc;
  globalThis.window = { confirm: () => true };
  t.after(() => { delete globalThis.document; delete globalThis.window; });
  for (const [tag, ids] of [['dialog', ['decisions-dialog', 'reputation-dialog']], ['p', ['decisions-chain-status', 'reputation-status', 'reputation-telemetry']],
    ['ul', ['decisions-list', 'reputation-list']], ['button', ['decisions-copy-all', 'reputation-reset-all']]]) {
    doc.body.append(...ids.map(id => doc.element(tag, { id })));
  }
  const problems = [];
  const ui = createQuorumController({
    $: doc.getElementById, node: doc.node, button: doc.button, route: id => '/api/rooms/' + id,
    statusText: (item, text) => { item.textContent = text; }, copyText: async text => { copied.push(text); return true; },
    people: { anti: { name: '안티' }, claude: { name: '클로' }, codex: { name: '코덱' } }, getRoom: () => room, setRoom() {}, onRoomUpdated() {}, onPrefillWork() {}, onRerunConsensus,
    onComposerError: text => problems.push(text),
    async api(path, body) { calls.push([path, body]); if (answer) return answer(path, body); return data; },
  });
  const card = doc.element('section', { className: 'quorum-card' });
  doc.body.append(card);
  const draw = (quorum = verdict, more = {}) => { ui.renderVerdictCard(card, { id: 'm1', text: quorum.conclusion, quorum }, { room, gitInfo: null, isBusy: false, ...more }); return card; };
  const press = label => card.querySelectorAll('button').find(item => item.textContent === label).click();
  return { ui, doc, card, draw, press, calls, copied, problems, $: doc.getElementById };
}

test('판정은 투표 결과로 부르므로 예전 기록도 같은 말로 보인다', () => {
  const counts = (approve, concern, block) => ({ approve, concern, block, total: approve + concern + block });
  assert.equal(verdictText({ status: 'reached', counts: counts(3, 0, 0), statusLabel: '정족수 합의' }), '만장일치');
  assert.equal(verdictText({ status: 'reached', counts: counts(2, 1, 0) }), '합의함');
  assert.equal(verdictText({ status: 'conditional', counts: counts(1, 2, 0) }), '조건부 합의');
  assert.equal(verdictText({ status: 'conditional', counts: counts(2, 0, 1) }), '조건부 합의 · 반대 있음');
  assert.equal(verdictText({ status: 'deadlock' }), '합의 못 함');
});

test('투표하지 못한 에이전트가 있으면 받은 표가 모두 찬성이어도 만장일치라고 하지 않고, 누구인지 적는다', async t => {
  const { card, draw, press, copied } = records(t);
  const partial = { ...verdict, status: 'reached', counts: { approve: 2, concern: 0, block: 0, total: 2 }, missing: ['anti'],
    votes: verdict.votes.map(vote => ({ ...vote, vote: 'approve' })) };
  assert.equal(verdictText(partial), '합의함');
  assert.equal(verdictText({ ...partial, missing: [] }), '만장일치');
  const text = shown(draw(partial));
  assert.match(text, /합의함.*찬성 2 · 조건부 0 · 반대 0 · 투표 못 함 1/u);
  assert.match(shown(card.querySelectorAll('.quorum-vote').at(-1)), /안티.*투표하지 못함/u);
  assert.deepEqual(card.querySelectorAll('.quorum-picks input').map(check => check.value), ['claude', 'codex'], '투표하지 않은 의견은 고를 수 없다');
  press('결정 복사');
  await tick();
  assert.match(copied[0], /\n- 안티: 투표하지 못함\n/u);
  assert.doesNotMatch(shown(draw(verdict)), /투표/u, '모두 투표했으면 적지 않는다');
});

test('합의 카드는 누가 무엇을 말했는지 먼저 보이고, 해시와 가중치는 자세히를 펼쳐야 나온다', t => {
  const { card, draw } = records(t);
  const text = shown(draw());
  for (const part of ['조건부 합의', '찬성 1 · 조건부 1 · 반대 0', '클로', '받은 날부터 세야 합니다.', '확신 높음 · 반론 담당', '배송 완료일부터 셉니다.', '환불 기한을 바꿉니다.']) assert.ok(text.includes(part), part);
  assert.doesNotMatch(text, /sha256|e1241664|25cec1d|×|가중|정족수|Skeptic|HEAD|opus/u);
  const more = card.querySelector('details');
  assert.match(more.textContent, /기록 4번 · 커밋 25cec1d/);
  assert.match(more.textContent, /코덱 gpt-5\.6-codex ×1\.25/);
  assert.match(more.textContent, /sha256:e1241664/);
  assert.equal(card.querySelectorAll('.quorum-list li').length, 2, '쟁점과 조건이 같은 말이면 한 번만 보인다');
});

test('실행이 시작되거나 끝나도 적던 이유와 고른 의견이 남고, 실행 중에는 결정할 수 없다', t => {
  const { card, draw } = records(t);
  draw();
  const note = card.querySelector('.quorum-note'), pick = card.querySelector('.quorum-picks input');
  note.value = '배송이 늦는 지역이 많아서';
  pick.checked = true;
  draw(verdict, { isBusy: true });
  assert.equal(card.querySelector('.quorum-note'), note);
  assert.equal(note.disabled, true);
  draw(verdict, { isBusy: false });
  assert.equal(note.disabled, false);
  assert.equal(note.value, '배송이 늦는 지역이 많아서');
  assert.deepEqual([card.querySelector('.quorum-picks input') === pick, pick.checked, pick.disabled], [true, true, false]);
});

test('내 결정은 이유와 함께 보내고, 실패하면 이유를 남긴 채 알린다', async t => {
  const { card, draw, press, calls, problems } = records(t, { answer: () => { throw Error('다른 실행이 진행 중입니다.'); } });
  draw();
  card.querySelector('.quorum-note').value = ' 비용 때문에 ';
  card.querySelectorAll('.quorum-picks input')[1].checked = true;
  press('기각');
  await tick();
  assert.deepEqual(calls, [['/api/rooms/r1/consensus-decide', { messageId: 'm1', decision: 'reject', favoredAgents: ['codex'], note: '비용 때문에' }]]);
  assert.deepEqual(problems, ['다른 실행이 진행 중입니다.']);
  assert.equal(card.querySelector('.quorum-note').value, ' 비용 때문에 ');
  assert.equal(card.querySelector('.quorum-note').disabled, false);
});

test('기억 파일에 저장하지 못하면 이유를 알리고 다시 누를 수 있다', async t => {
  const { card, draw, press, problems } = records(t, { answer: () => { throw Error('기억 파일이 가득 찼습니다.'); } });
  draw();
  press('기억 파일에 저장');
  await tick();
  assert.deepEqual(problems, ['기억 파일이 가득 찼습니다.']);
  assert.ok(card.querySelectorAll('button').every(item => !item.disabled));
});

// 합의 기록에는 요청의 앞 1,000자만 남는다.
const request = ('환불 기한을 정해 줘. ' + '배송 조건 '.repeat(300)).trim();
const stored = { ...verdict, runId: 'run', requestText: request.slice(0, 1000) };
const own = { author: 'user', runId: 'run', text: '/consensus ' + request };
const changed = { isGit: true, head: 'ffffff', diffHash: 'aa' };

test('합의한 뒤 코드가 바뀌면 알리고, 다시 합의할 때는 내가 보낸 요청을 끝까지 보낸다', t => {
  const asked = [];
  const { draw, press } = records(t, { onRerunConsensus: value => asked.push(value) });
  const here = messages => ({ room: { ...room, messages } });
  assert.doesNotMatch(shown(draw(stored, { ...here([own]), gitInfo: { ...changed, head: verdict.gitHead } })), /코드가 바뀌었습니다/);
  assert.match(shown(draw(stored, { ...here([own]), gitInfo: changed })), /합의한 뒤 코드가 바뀌었습니다.*지금 코드로 다시 합의/u);
  press('지금 코드로 다시 합의');
  draw({ ...stored, runId: 'again' }, { ...here([own, { author: 'system', runId: 'again', retryOf: 'run', text: '다시 시작합니다.' }]), gitInfo: changed });
  press('지금 코드로 다시 합의');
  assert.deepEqual(asked.map(({ preset, text }) => [preset, text === request]), [['general', true], ['general', true]], '다시 시도한 합의도 처음 요청을 찾는다');
});

test('다른 세션이나 에이전트가 전한 글로 시작한 합의는 내 요청으로 다시 보내지 않는다', t => {
  const { draw } = records(t);
  for (const messages of [[{ ...own, relayed: true }], [{ ...own, author: 'codex' }], [{ ...own, runId: 'other' }], undefined]) {
    const text = shown(draw({ ...stored, seq: Math.random() }, { room: { ...room, messages }, gitInfo: changed }));
    assert.match(text, /합의한 뒤 코드가 바뀌었습니다/);
    assert.doesNotMatch(text, /다시 합의/);
  }
});

test('결정 기록은 최근 것부터 말로 보이고, 저장한 뒤 바뀐 기록은 오류로 알린다', async t => {
  const list = [{ ...verdict, seq: 1, createdAt: '2026-12-20T01:00:00Z' },
    { type: 'human-decision', preset: 'general', seq: 2, createdAt: '2026-12-20T02:00:00Z', humanDecision: { decision: 'adopt', favoredAgents: ['codex'], note: '이대로' } }];
  const page = records(t, { data: { records: list, verification: { valid: false, length: 2, brokenAt: 1 }, currentFingerprint: null } });
  await page.ui.openDecisionLedger(room);
  const rows = page.$('decisions-list').children;
  assert.match(shown(rows[0]), /내 결정: 채택/);
  assert.match(shown(rows[1]), /조건부 합의/);
  assert.doesNotMatch(shown(page.$('decisions-list')), /sha256|25cec1d/);
  assert.equal(page.$('decisions-chain-status').textContent, '2번 기록부터 저장할 때와 내용이 다릅니다.');
  assert.equal(page.$('decisions-chain-status').className, 'form-error');
  assert.equal(page.$('decisions-copy-all').hidden, false);
});

test('기록이 없으면 언제 생기는지 알려 주고, 불러오지 못하면 그 이유를 보인다', async t => {
  const empty = records(t, { data: { records: [], verification: { valid: true, length: 0 } } });
  await empty.ui.openDecisionLedger(room);
  assert.match(empty.$('decisions-chain-status').textContent, /아직 결정 기록이 없습니다\. 합의를 요청하면/);
  assert.equal(empty.$('decisions-copy-all').hidden, true);
  const broken = records(t, { answer: () => { throw Error('서버에 연결할 수 없습니다.'); } });
  await broken.ui.openDecisionLedger(room);
  assert.equal(broken.$('decisions-chain-status').textContent, '서버에 연결할 수 없습니다.');
});

test('모델별 결과는 0인 항목을 빼고 말로 보인다', async t => {
  const page = records(t, { data: { models: [{ modelId: 'gpt-5.6-codex', weight: 1.1, score: 3, events: { verifyPass: 4, verifyFail: 0, rollback: 1 }, domains: { work: 2, architecture: 1 } }],
    telemetry: { totalDecisions: 5, reachedCount: 4, deadlockCount: 1, fastPathCount: 0, humanOverrides: 0 } } });
  await page.ui.openReputationDialog();
  assert.equal(page.$('reputation-telemetry').textContent, '합의 5번 · 합의함 4 · 합의 못 함 1');
  const row = page.$('reputation-list').textContent;
  assert.match(row, /테스트 통과 4 · 되돌림 1 · 분야별 점수: 작업 2, 설계 검토 1/);
  assert.doesNotMatch(row, /테스트 실패|Fast|domain/iu);
});

test('모든 모델의 점수는 물은 뒤에만 처음 값으로 되돌린다', async t => {
  const page = records(t, { data: { models: [{ modelId: 'gpt-5.6-codex', weight: 1.1, score: 3 }] } }), asked = [];
  await page.ui.openReputationDialog();
  page.calls.length = 0;
  window.confirm = text => { asked.push(text); return asked.length > 1; };
  page.$('reputation-reset-all').click();
  assert.deepEqual(page.calls, [], '취소하면 보내지 않는다');
  page.$('reputation-reset-all').click();
  assert.deepEqual(page.calls, [['/api/reputation/reset', {}]]);
  assert.match(asked[0], /모든 모델의 점수를/u);
});
