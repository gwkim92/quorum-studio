// 결과 카드의 차례: 무엇이 나왔는지, 무엇을 확인했는지, 무엇이 남았는지, 다음에 누를 버튼 하나.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { RUN_CAUSES, RUN_STATES } from '../public/run-state.js';
import { checksText, commitsNext, createRunCards, openList, runCard } from '../public/run-card.js';
import { runStrip } from '../public/layout-rules.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const outcome = extra => ({
  version: 1, state: 'done', cause: null, code: null, detail: null, open: [], notes: [], checks: null, files: null, commits: [], resetAt: null, actions: [], ...extra,
});
const files = { count: 3, added: 12, removed: 0, hidden: 0, list: [{ path: 'src/cart.js', status: 'M', added: 12, removed: 0 }] };
const act = text => text.split(' ').map(id => ({ id: id.replace('*', ''), primary: id.endsWith('*') }));
const checks = extra => ({ command: 'npm test', passed: 3, failed: 0, skipped: 0, source: 'host', ...extra });
const run = (result, extra) => ({ id: 'run-1', status: 'done', agents: ['claude', 'codex'], outcome: outcome(result), ...extra });
const card = (result, options, extra) => runCard(run(result, extra), { current: true, agents: ['codex'], ...options });
const later = new Date(Date.now() + 3 * 3600_000).toISOString();
const before = new Date(Date.now() - 60_000).toISOString();

const failure = [
  { id: 'finding1', kind: 'defect', label: 'src/cart.js:1 배송비를 더하지 않고 뺍니다.', evidence: 'src/cart.js:1 배송비를 더하지 않고 뺍니다. 합계가 6,000원 적습니다.', command: '' },
  { id: 'R1', kind: 'requirement', label: '쿠폰 금액만큼 할인된다', evidence: '새로 실패한 테스트가 있습니다: npm test', command: 'npm test' },
  { id: 'R2', kind: 'requirement', label: '5만 원이 넘으면 배송비를 받지 않는다', evidence: '새로 실패한 테스트가 있습니다: npm test', command: 'npm test' },
  { id: 'a', kind: 'check', label: '쿠폰 할인 추가', evidence: '새로 실패한 테스트: 합계에 배송비를 더한다 · 새로 실패한 테스트가 있습니다: npm test', command: 'npm test' },
];
const old = '작업 전부터 실패한 테스트가 있어 이 항목을 확인하지 못했습니다: 쿠폰은 한 번만 쓴다 (test/cart.test.js)';
const changed = '이번 작업에서 검사에 쓰이는 파일이 바뀌었습니다: package.json';
// 화면에서 볼 수 있는 결과를 하나씩 둡니다.
const examples = {
  done: () => card({ files, checks: checks(), actions: act('view_changes commit undo') }, { uncommitted: true }),
  needs_fix: () => card({ state: 'needs_fix', cause: 'defect', files, checks: checks({ passed: 2, failed: 1 }), open: failure, actions: act('fix_findings* retry_review accept view_changes undo') }),
  unverified: () => card({ state: 'unverified', cause: 'report_incomplete', files, checks: checks(), open: [{ id: 'R1', kind: 'requirement', label: '적립금이 원 단위로 보인다', evidence: '화면에서 확인한 결과가 보고에 없습니다.', command: '' }], actions: act('retry_review* commit accept view_changes undo') }),
  'quiet, not allowed': () => card({ state: 'unverified', cause: 'permission_tests', quiet: true, files, detail: '프로젝트 테스트(npm test) 결과를 확인하지 못했습니다. 테스트·빌드 실행을 허용하면 확인할 수 있습니다.', open: [{ id: 'project', kind: 'check', label: '프로젝트 검사', evidence: '', command: 'npm test' }], actions: act('allow_tests_retry* commit accept view_changes undo') }, { uncommitted: true, dropped: true }),
  'quiet, changed check': () => card({ state: 'unverified', cause: 'check_changed', quiet: true, files, checks: checks({ passed: 2 }), detail: changed, open: [{ id: 'project', kind: 'check', label: '프로젝트 검사', evidence: changed, command: 'npm test' }], notes: ['작업 전보다 실행된 테스트가 1개 줄었습니다'], actions: act('view_changes* commit accept retry_review undo') }, { uncommitted: true, dropped: true }),
  'quiet, old failure': () => card({ state: 'unverified', cause: 'check_failed', quiet: true, files, checks: checks({ failed: 1, failedBefore: 1 }), notes: ['작업 전부터 실패한 테스트: 쿠폰은 한 번만 쓴다 (test/cart.test.js)'], open: ['환불 금액에서 쿠폰 할인을 뺀다', '배송비는 환불하지 않는다', '부분 환불은 원 단위로 올린다'].map((label, i) => ({ id: 'R' + i, kind: 'requirement', label, evidence: old, command: 'npm test' })), actions: act('view_changes* commit accept retry_review undo') }, { uncommitted: true, dropped: true }),
  stopped: () => card({ state: 'stopped', cause: 'stopped_user', files, actions: act('resume view_changes undo') }, {}, { status: 'stopped' }),
  failed: () => card({ state: 'failed', cause: 'unknown', detail: '응답이 비어 있습니다', files, actions: act('resume* switch_agent view_changes undo') }, { canSettle: true }, { status: 'error' }),
  'limit before': () => card({ state: 'failed', cause: 'quota', resetAt: later, detail: "You've hit your session limit", files, actions: act('switch_agent* resume view_changes undo') }, { limited: 'claude', canSettle: true }, { status: 'error' }),
  'limit after': () => card({ state: 'failed', cause: 'quota', resetAt: before, detail: "You've hit your session limit", files, actions: act('switch_agent* resume view_changes undo') }, { limited: 'claude', canSettle: true }, { status: 'error' }),
  merge_pending: () => card({ state: 'merge_pending', cause: 'merge_conflict', files, checks: checks(), actions: act('merge_retry* view_changes keep_copy discard_copy') }, {}, { status: 'blocked', worktree: '/data/a' }),
};
const draw = model => {
  const cards = createRunCards({ node, button, act: async () => {} });
  document.body.append(cards.render(model));
  return { cards, card: document.body.querySelector('.run-card'), redraw: next => (cards.render(next), document.body.querySelector('.run-card')) };
};
const labels = (element, selector) => element.querySelectorAll(selector).map(item => item.textContent);
const times = (text, part) => text.split(part).length - 1;

test('1. 바뀐 파일이 있는 결과는 상태가 무엇이든 같은 틀에 담고, 파일도 남은 일도 없으면 한 줄로 적는다', t => {
  for (const [name, make] of Object.entries(examples)) assert.equal(make().boxed, true, name);
  assert.equal(runCard(run({ files })).boxed, true, '지난 실행');
  assert.equal(card({ checks: checks() }).boxed, false);
  assert.equal(card({}), null, '답변만 한 실행에는 카드가 없다');
  assert.equal(card({ state: 'failed', cause: 'timeout' }).boxed, true, '파일이 없어도 할 일이 남았다');
  installDom(t);
  const line = draw(card({ checks: checks() })).card;
  assert.equal(line.children[0].textContent, '완료npm test · 테스트 3개 통과', '상태와 확인한 것이 한 줄에 있다');
  // 메시지 사이의 틈(--turn-gap)에 나머지를 더해 넓은 화면에서도 좁은 화면에서도 32px입니다.
  assert.match(css, /\.messages > \.run-card\.is-boxed \{ margin-top: calc\(32px - var\(--turn-gap\)\); \}/);
  assert.match(css, /^\.messages \{[^}]*gap: var\(--turn-gap\);/mu);
});

test('2. 머리는 결과의 내용을 말하고 상태를 되풀이하지 않는다', () => {
  assert.equal(examples.done().title, '파일 3개를 바꿨습니다 · 커밋 전');
  for (const uncommitted of [false, undefined]) assert.equal(card({ files }, { uncommitted }).title, '파일 3개를 바꿨습니다', '모르면 말하지 않는다');
  assert.equal(card({ state: 'accepted', files }).title, '파일 3개를 바꿨습니다');
  assert.equal(examples.stopped().title, '바꾼 파일 3개는 그대로 있습니다');
  assert.equal(examples.needs_fix().title, '검토에서 찾은 문제 1개');
  assert.deepEqual([examples.failed().title, examples.failed().detail], ['응답이 비어 있습니다', ''], '아는 까닭이 있으면 그것이 제목이다');
  assert.equal(card({ state: 'failed', cause: 'unknown' }).title, '까닭을 알 수 없습니다');
  const told = detail => { const model = card({ state: 'failed', cause: 'unknown', detail }); return [model.title, model.detail]; };
  assert.deepEqual(told('답을 읽지 못했습니다. 새 대화로 다시 시도하세요.'), ['답을 읽지 못했습니다', '새 대화로 다시 시도하세요.'], '첫 문장이 제목이다');
  const long = '에이전트가 보낸 답이 정해진 형식과 달라 '.repeat(4) + '읽지 못했습니다.';
  assert.deepEqual(told(long), ['', long], '긴 문장은 제목으로 삼지 않는다');
  const again = { done: /완료|마쳤/u, needs_fix: /고칠 것|고칠 점/u, stopped: /중단|멈췄/u, failed: /실패|마치지 못/u, limited: /도달/u };
  for (const [name, make] of Object.entries(examples)) {
    const model = make();
    if (again[model.state]) assert.doesNotMatch([model.title, model.next].join(' '), again[model.state], name);
    assert.ok(model.title && !model.title.includes(RUN_STATES[model.state].word), name);
  }
});

test('3. 무엇을 확인했는지는 머리 바로 아래 한 줄이고, 어느 상태에서나 같은 말이다', t => {
  assert.equal(checksText(checks({ failed: 1, failedBefore: 1 })), '테스트 3개 통과 · 작업 전부터 실패 1개');
  assert.equal(checksText(checks({ passed: 2, failed: 1 })), '테스트 2개 통과 · 1개 실패');
  assert.equal(checksText(checks({ passed: 0, failed: 2 })), '테스트 2개 실패');
  installDom(t);
  for (const [name, text] of [['done', 'npm test · 테스트 3개 통과'], ['needs_fix', 'npm test · 테스트 2개 통과 · 1개 실패'], ['quiet, changed check', 'npm test · 테스트 2개 통과'], ['quiet, not allowed', 'npm test · 결과 없음']]) {
    const [head, line] = draw(examples[name]()).card.children;
    assert.equal(head.className, 'run-card-head', name);
    assert.deepEqual([line.className, line.textContent], ['run-card-checks', text], name);
    document.body.replaceChildren();
  }
});

test('4. 같은 명령이거나 같은 까닭인 것은 한 항목이다: 무엇이 잘못됐는지, 어디인지, 못 지킨 조건 차례로 적는다', t => {
  installDom(t);
  const model = examples.needs_fix();
  assert.deepEqual(model.open.map(({ label, evidence, command, unmet }) => [label, evidence, command, unmet]), [
    ['src/cart.js:1 배송비를 더하지 않고 뺍니다.', '합계가 6,000원 적습니다.', '', []],
    ['새로 실패한 테스트: 합계에 배송비를 더한다', '', '', ['쿠폰 금액만큼 할인된다', '5만 원이 넘으면 배송비를 받지 않는다']],
  ]);
  const text = draw(model).card.textContent;
  assert.equal(times(text, 'npm test'), 1, '명령은 한 번만 적는다');
  assert.equal(times(text, '새로 실패한'), 1);
  assert.match(text, /못 지킨 조건: 쿠폰 금액만큼 할인된다5만 원이 넘으면/u);
  // 확인만 못 한 결과에서는 지키지 못했다고 하지 않습니다.
  const [only] = examples['quiet, old failure']().open;
  assert.deepEqual([only.label, only.unmet.length, only.word, examples['quiet, old failure']().open.length], [old, 3, '확인 못 한 조건', 1]);
  assert.deepEqual(examples['quiet, old failure']().notes, [], '항목이 이미 부른 테스트를 다시 적지 않는다');
  assert.equal(examples.needs_fix().open[1].word, '못 지킨 조건');
  // 까닭 없이 이름만 온 항목은 그 이름을 적고, 다른 명령은 섞지 않습니다.
  const open = list => openList({ outcome: outcome({ state: 'needs_fix', open: list }) }).map(({ label, unmet, command }) => [label, unmet, command]);
  assert.deepEqual(open([{ kind: 'requirement', label: 'A', evidence: '', command: 'npm test' }, { kind: 'requirement', label: 'B', evidence: '', command: 'npm run lint' }]), [['', ['A'], 'npm test'], ['', ['B'], 'npm run lint']]);
  assert.deepEqual(open([{ kind: 'requirement', label: 'A', evidence: '', command: '' }, { kind: 'requirement', label: 'B', evidence: '', command: '' }]), [['', ['A'], ''], ['', ['B'], '']]);
});

test('4. 조용한 결과의 까닭이 항목이 아니라 결과에 적혀 와도 까닭 한 번과 조건들로 보인다', () => {
  const open = ['환불 금액에서 쿠폰 할인을 뺀다', '배송비는 환불하지 않는다'].map((label, i) => ({ id: 'R' + i, kind: 'requirement', label, evidence: '', command: '' }));
  const model = card({ state: 'unverified', cause: 'old_failures', quiet: true, files, detail: old, open, actions: act('view_changes* accept') });
  assert.deepEqual([model.detail, model.open.map(item => [item.label, item.unmet])], ['', [[old, open.map(({ label }) => label)]]]);
  assert.equal(card({ state: 'unverified', cause: 'old_failures', quiet: true, files, detail: old }).detail, old, '항목이 없으면 까닭만 적는다');
});

test('4. 결과에 적혀 온 까닭이 항목의 까닭을 품고 있으면 항목에만 적는다', () => {
  const model = card({ state: 'unverified', cause: 'check_changed', quiet: true, files, checks: checks({ passed: 2 }), detail: '테스트 2개가 통과했습니다. ' + changed, open: [{ id: 'p', kind: 'check', label: '프로젝트 검사', evidence: changed, command: 'npm test' }] });
  assert.deepEqual([model.detail, model.open.map(({ label }) => label)], ['', [changed]]);
});

test('4. 카드 하나에 같은 문장을 두 번 적지 않는다', t => {
  for (const [name, make] of Object.entries(examples)) {
    installDom(t);
    const said = [];
    const read = element => { if (element.children.length) element.children.forEach(read); else if (element.textContent.length > 3) said.push(element.textContent); };
    read(draw(make()).card);
    assert.deepEqual(said.filter((text, i) => said.indexOf(text) !== i), [], name);
  }
});

test('5. 다음에 누를 것이 있으면 채운 버튼이 하나이고, 보이는 버튼은 셋까지다', t => {
  const strong = { done: '변경 보기', needs_fix: '고치고 다시 검토', unverified: '검토만 다시', 'quiet, not allowed': '변경 보기', 'quiet, changed check': '변경 보기', 'quiet, old failure': '변경 보기', stopped: '이어서 진행', failed: '이어서 진행', 'limit before': '코덱에게 넘겨 이어서', 'limit after': '이어서 진행', merge_pending: '지금 프로젝트에 다시 반영' };
  for (const [name, make] of Object.entries(examples)) {
    installDom(t);
    const element = draw(make()).card;
    assert.deepEqual(labels(element, '.primary'), [strong[name]], name);
    const row = element.querySelector('.run-card-actions');
    assert.ok(row.children.length <= 3, name);
    assert.equal(row.children[0].className, 'primary', name);
    const all = [...row.children, ...element.querySelectorAll('.run-card-menu button')].map(item => item.dataset.action);
    for (const { id } of make().actions) assert.ok(all.includes(id), name + ': ' + id);
  }
  installDom(t);
  assert.deepEqual(labels(draw(examples['quiet, not allowed']()).card, '.run-card-actions button'), ['변경 보기', '테스트를 허용하고 확인', '더 보기']);
  assert.equal(card({ files, commits: [{ sha: 'abcdef1', subject: '수정' }], actions: act('view_changes undo') }, { uncommitted: false }).actions.some(({ primary }) => primary), false, '커밋까지 끝났으면 재촉하지 않는다');
  assert.equal(card({ state: 'stopped', cause: 'stopped_user', actions: act('resume') }).actions[0].primary, true);
  assert.ok(examples.needs_fix().dropped === false && card({ state: 'needs_fix', cause: 'defect', files, actions: act('fix_findings* undo') }, { dropped: true }).actions.every(({ primary }) => !primary), '사용자가 뺀 결과에는 채운 버튼이 없다');
  assert.equal(commitsNext(run({ state: 'unverified', cause: 'permission_tests', quiet: true })), true, '변경을 펼치면 패널의 커밋이 다음 일이다');
});

test('5. 되돌리기와 버리기는 늘 끝에 바탕 없이 떨어져 있고, 더 보기 안에서도 그렇다', t => {
  installDom(t);
  const done = draw(examples.done()).card;
  assert.deepEqual(labels(done, '.run-card-actions button'), ['변경 보기', '커밋', '되돌리기']);
  assert.equal(done.querySelector('.run-card-menu'), null, '셋이 다 보이면 더 보기가 없다');
  assert.equal(done.querySelector('[data-action="undo"]').className, 'text-button');
  document.body.replaceChildren();
  const failed = draw(examples.failed()).card;
  assert.deepEqual(labels(failed, '.run-card-menu button'), ['코덱에게 넘겨 이어서', '확인 필요에서 빼기', '되돌리기']);
  assert.deepEqual(failed.querySelectorAll('.run-card-menu button').map(item => item.classList.contains('is-apart')), [false, false, true]);
  assert.match(css, /\.run-card-actions > \* \+ \.text-button \{ margin-inline-start: var\(--space-2\); \}/, '틈 8px에 8px을 더해 16px');
  assert.match(css, /\.action-menu:popover-open > \.msg-action-btn\.is-apart \{ margin-top: 12px; \}/);
});

test('5. 더 보기는 화살표로 고르는 목록이고, 카드가 새로 그려져도 닫히거나 초점을 잃지 않는다', async t => {
  installDom(t);
  const { card: element, redraw, cards } = draw(examples.failed());
  const trigger = element.querySelector('.run-card-actions').lastElementChild;
  const menu = element.querySelector('.run-card-menu');
  assert.deepEqual([trigger.textContent, trigger.getAttribute('popovertarget'), trigger.getAttribute('aria-haspopup'), menu.getAttribute('role')], ['더 보기', menu.id, 'menu', 'menu']);
  assert.ok(menu.querySelectorAll('button').every(item => item.getAttribute('role') === 'menuitem'));
  assert.deepEqual(menu.querySelectorAll('button').map(item => item.dataset.press), ['rest', undefined, undefined], '여는 Enter를 두 번 눌러도 첫 동작이 시작되지 않고, 화살표로 고른 것은 바로 눌린다');
  await menu.dispatch('toggle', { newState: 'open' });
  assert.equal(document.activeElement.dataset.action, 'switch_agent', '열면 첫 항목에 초점이 간다');
  await menu.dispatch('keydown', { key: 'ArrowDown' });
  assert.equal(document.activeElement.dataset.action, 'settle');
  await menu.dispatch('keydown', { key: 'End' });
  assert.equal(document.activeElement.dataset.action, 'undo');
  await menu.dispatch('keydown', { key: 'ArrowDown' });
  assert.equal(document.activeElement.dataset.action, 'switch_agent');
  await menu.dispatch('keydown', { key: 'ArrowUp' });
  let shown = 0;
  globalThis.document.createElement('div').constructor.prototype.showPopover = function showPopover() { shown += this.classList.contains('run-card-menu') ? 1 : 0; };
  const next = redraw({ ...examples.failed(), notes: ['새 소식'] });
  assert.deepEqual([shown, document.activeElement.dataset.action, next.contains(document.activeElement)], [1, 'undo', true], '열린 목록은 새 카드에서도 열려 있다');
  await next.querySelector('.run-card-menu').dispatch('toggle', { newState: 'closed' });
  assert.equal(document.activeElement.textContent, '더 보기', '닫으면 연 버튼으로 돌아간다');
  document.body.focus();
  cards.focus('run-1', 'undo');
  assert.equal(document.activeElement.textContent, '더 보기', '목록 안의 버튼으로 연 창을 닫으면 목록을 연 버튼으로 돌아간다');
});

test('6. 없는 쪽의 0은 적지 않는다', t => {
  installDom(t);
  const element = draw(examples.done()).card;
  assert.equal(element.querySelector('.run-card-files-summary').textContent, '파일 3개+12');
  assert.doesNotMatch(element.textContent, /[+−]0/u);
});

test('7. 한도 카드는 누구의 한도인지, 스스로 이어가는지, 아니면 눌러야 하는지 말한다', () => {
  const waiting = examples['limit before']();
  assert.match(waiting.title, /^클로의 한도가 .+에 풀립니다$/u);
  assert.equal(waiting.next, '한도가 풀린 뒤 ‘이어서 진행’을 눌러야 이어집니다.');
  assert.equal(waiting.provider, "You've hit your session limit");
  const limit = (extra, options) => card({ state: 'failed', cause: 'quota', files, actions: act('switch_agent* resume view_changes undo'), ...extra }, { limited: 'claude', ...options }, { status: 'error' });
  assert.equal(limit({ resetAt: later }, { autoResume: true }).next, '한도가 풀리면 자동으로 이어서 진행합니다.');
  const unknown = limit({ detail: 'Usage limit reached' });
  assert.deepEqual([unknown.title, unknown.detail, unknown.provider], ['클로의 한도가 언제 풀리는지 알 수 없습니다', '', 'Usage limit reached']);
  const over = examples['limit after']();
  assert.deepEqual([over.state, over.title, over.next], ['limit_over', '클로의 사용 한도가 풀렸습니다', '']);
  // 잠자던 컴퓨터가 깨어나거나 탭으로 돌아오면 다음 초를 기다리지 않고 봅니다.
  assert.match(app, /function redrawLimits\(\) \{\s*if \(!limitJustOver\(\)\) return;/u);
  assert.match(app, /visibilityState !== 'visible'\) return;\s*redrawLimits\(\);/u);
  assert.equal(app.match(/limitJustOver\(\)/gu).length, 2, '때를 보는 곳은 하나다');
});

test('8. 카드의 글은 14/21이고 까닭은 흐리지 않으며, 짧은 명령은 낱말 안에서 끊기지 않는다', () => {
  assert.match(css, /--font-card: 14px;/);
  assert.match(css, /^\.run-card \{[^}]*color: var\(--body\); font-size: var\(--font-card\); line-height: 21px;/mu);
  assert.match(css, /^\.run-card-title \{[^}]*font-size: 16px;[^}]*font-weight: 600;/mu);
  const muted = css.match(/^[^\n{]*\.run-card-evidence[^\n{]*\{[^}]*\}/mu)?.[0] || '';
  assert.doesNotMatch(muted, /--muted/);
  for (const name of ['-command', '-checks > code']) assert.match(css, new RegExp(`^\\.run-card${name} \\{ display: inline-block; max-width: 100%;[^}]*overflow-wrap: break-word;`, 'mu'), '긴 명령은 카드 밖으로 나가지 않고 띄어쓰기에서 꺾인다');
});

test('9. 작업의 답에는 ⋯ 하나가 늘 보이고, 제목과 글과 한 일은 4px과 12px 떨어진다', () => {
  assert.match(css, /^:where\(\.message\.is-task\) \.message-menu-trigger \{ display: inline-grid;[^}]*width: var\(--hit-h\); height: var\(--hit-h\);/mu, '넓은 화면은 28px, 손가락은 44px');
  assert.match(css, /^\.message\.is-task \.message-actions:not\(:popover-open\) \{ display: none; \}/mu, '마우스를 올려도 같은 버튼이 또 나오지 않는다');
  assert.match(css, /^\.message-task-label \{[^}]*margin: -2px 0 4px;/mu);
  assert.match(css, /^\.message-trace \{[^}]*margin: 12px 0 0;/mu);
  assert.doesNotMatch(app + css, /is-latest-task|task-pair/u, '버튼 둘을 늘 세우던 규칙은 없다');
});

test('12. 메뉴 단추의 수는 그림을 가리지 않는다', () => {
  // 손가락으로 누르는 단추(44px) 안에서 그림의 오른쪽 끝은 27.4px이고, 수의 왼쪽 끝은 두 자리(21px)여도 29px 이후입니다.
  assert.match(css, /^\.sidebar-open-btn:has\(> \.menu-count:not\(\[hidden\]\)\) > svg \{ transform: translateX\(calc\(4px - var\(--hit-h\) \/ 3\)\); \}/mu);
});

test('10. 검증 안 됨의 그림에는 확인 표시가 없다', async t => {
  installDom(t);
  const { createStatusIcon } = await import('../public/uistacks-ui.js');
  const lines = key => createStatusIcon(key).querySelectorAll('path').map(item => item.getAttribute('d'));
  assert.deepEqual(lines('unverified'), ['M5.5 8h5']);
  assert.ok(!lines('done').some(line => lines('unverified').includes(line)));
});

test('11. 응답이 끊긴 세션은 입력창 위 표시줄에서도 목록처럼 주의색이다', () => {
  const strip = health => runStrip({ run: { id: 'r', status: 'running', stage: 'work', progress: { claude: { kind: 'editing', label: '수정하는 중', health, updatedAt: before } } }, agents: ['claude'] });
  for (const health of ['delayed', 'stalled']) assert.deepEqual([strip(health).state, strip(health).doings[0].tone, strip(health).doings[0].health], ['silent', 'attention', health]);
  assert.equal(strip('').state, 'running');
  assert.deepEqual([RUN_STATES.silent.tone, RUN_STATES.silent.icon], ['attention', 'review']);
  const two = runStrip({ run: { id: 'r', status: 'running', stage: 'work', progress: { claude: { kind: 'editing', label: '수정하는 중', health: 'stalled', updatedAt: before }, codex: { kind: 'reading', label: '읽는 중', updatedAt: before } } }, agents: ['claude', 'codex'] });
  assert.equal(two.state, 'silent', '목록은 하나라도 끊기면 알린다');
  assert.doesNotMatch(css, /\.run-doing\[data-tone="danger"\]/);
});

test('알림과 탭 제목이 읽는 까닭의 말은 그대로다', () => {
  assert.equal(RUN_CAUSES.defect.title, '검토에서 고칠 점을 찾았습니다');
  assert.equal(RUN_CAUSES.unknown.title, '작업을 마치지 못했습니다');
});
