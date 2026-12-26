// 연결 확인이 늦어졌을 때 화면이 로그아웃처럼 보이지 않고, 조용히 다시 묻고, 그만둘 때를 아는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import * as account from '../public/account-ui.js';
import { t as say } from '../public/i18n.js';
import { createMcpController } from '../public/mcp-ui.js';
import { renderQuota } from '../public/quota-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

// 글은 이 Mac의 언어와 상관없이 한국어로 본다.
Object.defineProperty(globalThis, 'localStorage', { value: { getItem: () => 'ko' }, configurable: true });

const source = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');
const app = source('app.js');
const cut = (from, to) => { const at = app.indexOf(from); assert.notEqual(at, -1, from); return app.slice(at, app.indexOf(to, at)); };
const part = name => cut(`function ${name}(`, '\n}\n') + '\n}';
const constant = name => app.match(new RegExp(`\\nconst ${name} = (.*);\\n`, 'u'))[1];
const settle = () => new Promise(resolve => setImmediate(resolve));
const byId = (list, id) => list.find(item => item.id === id);

const profiles = (loggedIn, extra) => [{ id: 'default', name: '기본', default: true, active: true, loggedIn, loginCommand: 'claude auth login', ...extra }];
const good = () => ({ id: 'claude', installed: true, loggedIn: true, version: '2.1.327', account: { email: 'one@example.org', method: 'Claude 계정' }, quota: [{ period: '5시간', remaining: 60 }], profiles: profiles(true) });
const known = () => ({ ...good(), quota: undefined, late: true, profiles: profiles(true, { late: true }) });
const unknown = () => ({ id: 'claude', installed: true, loggedIn: null, version: '', late: true, profiles: profiles(null, { late: true }) });
const unclear = () => ({ ...unknown(), late: undefined, profiles: profiles(null) });
const signedOut = () => ({ ...unclear(), loggedIn: false, profiles: profiles(false) });
const lines = {
  known: '확인이 늦어지고 있습니다. 자동으로 다시 확인하는 동안 마지막으로 확인한 상태를 보여 줍니다.',
  unknown: '확인이 늦어지고 있습니다. 잠시 뒤 자동으로 다시 확인합니다.',
  stoppedKnown: '응답이 늦어 지금 상태를 확인하지 못했습니다. 마지막으로 확인한 상태를 보여 줍니다.',
  stopped: '응답이 늦어 상태를 확인하지 못했습니다.',
};

// 설정의 에이전트 목록과 그것을 읽어 오는 곳을 app.js의 실제 함수로 돌린다. 타이머는 테스트가 돌린다.
function screen(t, { links = [good()], checking = false } = {}) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const doc = fakeDocument();
  globalThis.document = doc;
  globalThis.CSS ??= { escape: value => value };
  t.after(() => { delete globalThis.document; });
  const dialog = doc.element('dialog', { id: 'connection-dialog' }), list = doc.element('ul', { id: 'connection-list' });
  dialog.append(list, doc.element('p', { id: 'connection-status' }), doc.element('button', { id: 'refresh-connections' }));
  dialog.open = true;
  doc.body.append(dialog);
  const ui = {}, asked = [], drawn = [], host = { away: false };
  const scope = {
    $: doc.getElementById, document: doc, node: doc.node, button: doc.button, byId, t: (key, vars) => say(key, vars, 'ko'),
    links, checking, connectionRequest: 0, agentIds: ['claude'], people: { claude: { name: '클로', product: 'Claude Code' } }, accountFocus: '',
    hostUnknown: () => host.away, remoteUi: { isRemoteClient: () => false }, accountState: id => (ui[id] ??= { mode: '', name: '', dir: '', rename: '', message: '', error: '' }),
    statusText: (element, text) => { if (element.textContent !== text) element.textContent = text; }, avatar: () => doc.node('span'), renderQuota, quantity: { format: String }, shortDate: { format: String },
    renderBillingBox: () => doc.node('div', 'billing-box'), roomModel: () => null, formatPlanLabel: plan => plan || '', formatCapabilitiesSummary: () => '', isRemote: false,
    loginLive: {}, setAccountFocus: next => { scope.accountFocus = next; }, isChecking: () => scope.checking, getLinks: () => scope.links, showAppToast() {},
    api: path => new Promise((done, fail) => { asked.push({ path, done, fail }); }),
    createLateCheck: account.createLateCheck, updateRows: account.updateRows,
    renderAgentStates: quiet => { drawn.push(Boolean(quiet)); scope.renderConnections(quiet); }, renderComposer() {}, renderTask() {}, renderEngineStrip() {},
  };
  for (const name of ['connectionLabel', 'loginHelp', 'providerLoginBox', 'renderAccount', 'lateNote', 'checkAgain', 'renderConnections']) scope[name] = runPart(part(name), scope);
  scope.loginPending = runPart(constant('loginPending'), scope);
  scope.refreshConnections = runPart('async ' + part('refreshConnections'), scope);
  Object.assign(scope, account.createAccountController({ ...scope, renderConnections: () => scope.renderConnections() }));
  scope.lateCheck = runPart(cut('createLateCheck({\n', ';\n\nlet connectionRequest'), scope);
  scope.renderConnections();
  const row = () => list.children[0];
  return {
    doc, scope, list, asked, drawn, host, ui, row,
    label: () => row().querySelector('.connection-state').textContent,
    colour: () => row().querySelector('.connection-state').className,
    note: () => row().querySelector('.connection-late'),
    again: () => row().querySelectorAll('button').find(item => item.getAttribute('aria-label') === '클로 연결 다시 확인'),
    front: () => row().children.some(item => item.className === 'account-login'),
    folded: () => row().children.find(item => item.dataset.agent === 'claude:reconnect'),
    // 시간을 보내고, 물었으면 이 답을 준다.
    async pass(ms, answer) {
      const before = asked.length;
      t.mock.timers.tick(ms);
      await settle();
      if (asked.length > before && answer !== undefined) await this.answer(answer);
      return asked.length - before;
    },
    async answer(rows) {
      const last = asked.at(-1);
      if (rows instanceof Error) last.fail(rows); else last.done(rows);
      await settle();
    },
    async read(rows, details = true) {
      scope.refreshConnections(true, details);
      await settle();
      await this.answer(rows);
    },
  };
}

test('늦은 줄은 마지막으로 안 상태를 그대로 두고 까닭만 조용히 적는다', async t => {
  const view = screen(t);
  await view.read([known()]);
  assert.deepEqual([view.label(), view.colour()], ['연결됨', 'member-state connection-state']);
  assert.deepEqual([view.note().textContent, view.note().className], [lines.known, 'field-hint connection-late']);
  assert.match(view.row().textContent, /one@example\.org/u);
  await view.read([unknown()]);
  assert.deepEqual([view.label(), view.colour()], ['확인 늦어짐', 'member-state connection-state']);
  assert.equal(view.note().textContent, lines.unknown);
  // 오류나 경고로 말하지 않는다.
  assert.equal(view.row().querySelector('[role="alert"].connection-late, .account-login-live, .inactive, .is-warn'), null);
  assert.doesNotMatch(view.row().textContent, /계정 정보를 확인하지 못했습니다|조회할 수 없음|로그인 필요|실패/u);
  assert.deepEqual(view.row().querySelectorAll('.quota-empty').map(item => item.textContent), ['확인 늦어짐', '확인 늦어짐']);
  // 처음 확인하던 Codex가 늦은 것도 실행 실패가 아니다.
  await view.read([{ ...known(), account: undefined, connectionIssue: 'codex-start' }]);
  assert.equal(view.label(), '연결됨');
  assert.equal(view.row().querySelector('.is-error, .connection-missing'), null);
  await view.read([good()]);
  assert.equal(view.note(), null);
  // late가 없는 호스트에서는 전과 같다.
  await view.read([unclear()]);
  assert.deepEqual([view.label(), view.colour(), view.note()], ['응답 확인 필요', 'member-state connection-state inactive', null]);
  assert.match(view.row().textContent, /조회할 수 없음/u);
  await view.read([{ ...good(), account: undefined }]);
  assert.match(view.row().textContent, /계정 정보를 확인하지 못했습니다/u);
});

test('6초, 15초, 40초 뒤에 늦은 줄만 다시 묻고 세 번째에도 늦으면 그만두며 그 줄에서 다시 확인하게 한다', async t => {
  const view = screen(t);
  await view.read([unknown()]);
  for (const ms of [6000, 15_000, 40_000]) {
    assert.equal(await view.pass(ms - 1), 0, ms / 1000 + '초 전에는 묻지 않는다');
    assert.deepEqual([view.note().textContent, view.label(), view.again()], [lines.unknown, '확인 늦어짐', undefined], '기다리는 동안에는 누를 것이 없다');
    assert.equal(await view.pass(1, [unknown()]), 1);
    assert.equal(view.asked.at(-1).path, '/api/connections?details=yes', '늦은 줄만 다시 확인하게 refresh를 보내지 않는다');
  }
  assert.deepEqual([view.note().textContent, view.label()], [lines.stopped, '확인하지 못함']);
  assert.equal(await view.pass(600_000), 0);
  // 그 줄에서 다시 확인하면 그 에이전트만 새로 묻고 처음부터 다시 센다. 두 번 누를 수 없다.
  const again = view.again();
  again.click();
  await settle();
  assert.equal(view.asked.at(-1).path, '/api/connections?refresh=yes&details=yes&agent=claude');
  assert.deepEqual([again.disabled, again.textContent], [true, '확인 중…']);
  await view.answer([unknown()]);
  assert.deepEqual([view.note().textContent, view.label(), view.again()], [lines.unknown, '확인 늦어짐', undefined]);
  // 새로고침을 누르면 처음부터 다시 센다.
  await view.read([known()]);
  assert.equal(view.note().textContent, lines.known);
  for (const ms of [6000, 15_000, 40_000]) assert.equal(await view.pass(ms, [known()]), 1);
  assert.deepEqual([view.note().textContent, view.label(), view.again().textContent], [lines.stoppedKnown, '연결됨', '다시 확인']);
  // 자세한 것을 묻지 않은 화면은 다시 물을 때도 묻지 않는다.
  await view.read([unknown()], false);
  await view.pass(6000, [good()]);
  assert.equal(view.asked.at(-1).path, '/api/connections');
  assert.equal(view.label(), '연결됨');
  assert.equal(await view.pass(600_000), 0, '제때 답한 뒤에는 묻지 않는다');
  // 다른 계정만 늦었어도 다시 묻는다.
  await view.read([{ ...good(), profiles: [...profiles(true), { id: 'work', name: '회사', loggedIn: null, late: true }] }]);
  assert.equal(await view.pass(6000, [good()]), 1);
  await view.read([unclear()]);
  assert.equal(await view.pass(600_000), 0, '늦지 않은 답은 다시 묻지 않는다');
});

test('묻는 동안 새로고침을 누르면 그 답만 쓰고, 다시 묻기는 하나만 남는다', async t => {
  const view = screen(t);
  await view.read([unknown()]);
  await view.pass(6000);
  const quiet = view.asked.at(-1);
  await view.read([known()]);
  quiet.done([signedOut()]);
  await settle();
  assert.equal(view.label(), '연결됨');
  assert.equal(await view.pass(6000, [known()]), 1);
  assert.equal(await view.pass(14_999), 0);
  // 누른 새로고침을 기다리는 동안에는 따로 묻지 않는다.
  view.scope.refreshConnections(true, true);
  await settle();
  assert.equal(await view.pass(600_000), 0);
  await view.answer([known()]);
  // 누른 새로고침이 실패해도 늦은 줄이 남아 있으면 다시 센다.
  await view.read(Error('끊김'));
  assert.equal(await view.pass(6000, [good()]), 1);
});

test('숨긴 화면과 닿지 않는 호스트에는 묻지 않고, 다시 보이면 이어서 묻는다', async t => {
  const view = screen(t);
  await view.read([unknown()]);
  view.doc.hidden = true;
  assert.equal(await view.pass(600_000), 0);
  view.scope.lateCheck.wake();
  assert.equal(await view.pass(0), 0);
  view.doc.hidden = false;
  view.scope.lateCheck.wake();
  view.scope.lateCheck.wake();
  await settle();
  assert.equal(view.asked.length, 2, '돌아오면 한 번만 바로 묻는다');
  await view.answer([unknown()]);
  view.host.away = true;
  assert.equal(await view.pass(600_000), 0);
  view.host.away = false;
  // 묻다가 끊긴 것은 세지 않는다.
  view.scope.lateCheck.wake();
  await settle();
  view.host.away = true;
  await view.answer(Error('끊김'));
  view.host.away = false;
  const before = view.asked.length;
  view.scope.lateCheck.wake();
  await settle();
  assert.equal(view.asked.length, before + 1);
  await view.answer([unknown()]);
  assert.equal(view.note().textContent, lines.unknown);
  assert.equal(await view.pass(40_000, [unknown()]), 1);
  assert.equal(view.note().textContent, lines.stopped);
  const visible = app.slice(app.indexOf("document.addEventListener('visibilitychange', () => {"));
  assert.match(visible.slice(0, visible.indexOf('\n});')), /\n {2}lateCheck\.wake\(\);/u);
});

test('조용한 확인은 불러오는 중이라고 하지 않고, 실패하면 보이던 것을 그대로 둔다', async t => {
  const view = screen(t);
  await view.read([known()]);
  const [row, note] = [view.row(), view.note()];
  assert.equal(note.getAttribute('role'), 'status');
  view.drawn.length = 0;
  await view.pass(6000);
  assert.deepEqual([view.doc.getElementById('connection-status').textContent, view.doc.getElementById('refresh-connections').disabled, view.scope.checking, view.label()], ['', false, false, '연결됨']);
  await view.answer(Error('늦음'));
  await view.pass(15_000, [known()]);
  assert.deepEqual(view.drawn, [], '같은 답이면 다시 그리지 않는다');
  assert.ok(view.row() === row && view.note() === note);
  // 다른 일로 다시 그려도 같은 말을 또 읽어 주지 않는다.
  view.scope.renderConnections();
  assert.equal(view.note().getAttribute('role'), null);
  await view.pass(40_000, Error('늦음'));
  assert.equal(view.note().textContent, lines.stoppedKnown);
  assert.equal(view.note().getAttribute('role'), 'status');
});

test('조용히 바뀐 답은 달라진 조각만 바꾸어 초점, 펼친 곳, 쓰던 글을 지킨다', async t => {
  const view = screen(t);
  await view.read([unknown()]);
  const folded = view.folded();
  folded.open = true;
  folded.dispatch('toggle');
  const terminal = folded.querySelector('details');
  terminal.open = true;
  const button = folded.querySelector('button');
  button.focus();
  const row = view.row();
  await view.pass(6000, [good()]);
  assert.deepEqual(view.drawn.at(-1), true);
  assert.equal(view.label(), '연결됨');
  assert.equal(view.note(), null);
  assert.ok(view.row() === row && view.folded() === folded, '그대로인 조각은 새로 그리지 않는다');
  assert.ok(view.doc.activeElement === button);
  assert.deepEqual([folded.open, terminal.open], [true, true]);

  // 계정 이름을 쓰는 동안에는 그 양식을 새로 그리지 않는다.
  await view.read([unknown()]);
  view.ui.claude.mode = 'add';
  view.scope.renderConnections();
  const field = view.row().querySelector('input');
  field.focus();
  field.value = '회사';
  await view.pass(6000, [good()]);
  assert.equal(view.label(), '연결됨');
  assert.ok(view.doc.activeElement === field && view.row().querySelector('input') === field);
  // 새로 그린 조각에 있던 초점은 같은 단추로 간다.
  view.ui.claude.mode = '';
  await view.read([known()]);
  const add = view.row().querySelector('.account-add');
  view.row().querySelector('.account-manage').open = view.ui.claude.open = true;
  add.focus();
  await view.pass(6000, [{ ...good(), profiles: profiles(true, { plan: 'max' }) }]);
  const drawn = view.row().querySelector('.account-add');
  assert.ok(drawn !== add && view.doc.activeElement === drawn);
});

test('로그인은 풀린 것을 알 때만 앞에 나오고, 모르면 접힌 다시 로그인에 있다', async t => {
  const view = screen(t);
  for (const [link, front] of [[signedOut(), true], [unknown(), false], [unclear(), false], [known(), false], [good(), false]]) {
    await view.read([link]);
    assert.equal(view.front(), front);
    assert.equal(Boolean(view.folded()), !front);
    if (!front) assert.deepEqual([view.folded().open, view.folded().textContent], [false, '다시 로그인']);
  }
  // 하던 로그인은 접히지 않는다.
  view.scope.loginLive['claude:default'] = { status: 'pending', message: '진행 중' };
  await view.read([unclear()]);
  assert.match(view.folded().textContent, /진행 중/u);
  delete view.scope.loginLive['claude:default'];
  for (const failed of [{ ...unclear(), connectionIssue: 'cli-start' }, { ...signedOut(), installed: false }]) {
    await view.read([failed]);
    assert.deepEqual([view.front(), view.folded()], [false, undefined]);
  }

  // 쓰지 않는 계정도 같다.
  const work = (loggedIn, late) => ({ ...good(), profiles: [...profiles(true), { id: 'work', name: '회사', managed: true, dir: '/x', loggedIn, late, loginCommand: 'x' }] });
  const item = () => view.row().querySelectorAll('.account-item')[1];
  const status = () => item().querySelector('.account-status');
  for (const [link, text, tone, front, folded] of [
    [work(null, true), '확인 늦어짐', 'unknown', false, true],
    [work(null), '로그인 확인 못 함', 'unknown', false, true],
    [work(false), '로그인 필요', 'warn', true, false],
    [work(true, true), '로그인됨', 'ok', false, false],
  ]) {
    await view.read([link]);
    assert.deepEqual([status().textContent, status().className], [text, 'account-status is-' + tone]);
    assert.equal(item().children.some(child => child.className === 'account-login'), front);
    assert.equal(Boolean(item().querySelector('[data-agent="claude:work:reconnect"]')), folded);
  }
});

test('옆줄, 팀, 새 세션 창은 늦은 에이전트를 고장이나 로그아웃으로 보지 않는다', t => {
  const doc = fakeDocument();
  globalThis.window = {};
  t.after(() => { delete globalThis.window; });
  const pill = doc.element('span', { className: 'engine-pill' });
  pill.dataset.engine = 'claude';
  doc.body.append(doc.element('div', { id: 'engine-dots' }), doc.element('button', { id: 'create-connection-action' }), doc.element('span', { id: 'create-connection-status' }), doc.element('ul', { id: 'welcome-agents' }), doc.element('span', { id: 'sidebar-engines-text' }), doc.element('p', { id: 'mcp-agent-state' }));
  doc.getElementById('engine-dots').append(pill);
  const box = { checked: false }, state = doc.element('span');
  const form = { dataset: {}, elements: { workspace: { value: '' }, allowTests: {}, enabled_claude: box, enabled_codex: {}, coordinator: { value: 'claude', options: [] } }, querySelector: () => state };
  const seen = (link, stopped = false) => {
    const scope = {
      $: id => (id === 'create-form' ? form : doc.getElementById(id) || doc.element('span')), document: doc, node: doc.node, button: doc.button, byId, links: [link], checking: false, agentIds: ['claude'],
      people: { claude: { name: '클로', product: 'Claude Code' } }, t: (key, vars) => say(key, vars, 'ko'), hostUnknown: () => false, testAnswers: new Map(), earliestBillingAlert: () => null,
      statusText: (element, text) => { element.textContent = text; }, room: { id: 'a' }, lateCheck: { gaveUp: () => stopped },
    };
    for (const name of ['engineBroken', 'engineReady', 'lateUnknown']) scope[name] = runPart(constant(name), scope);
    for (const name of ['connectionLabel', 'engineNotice', 'isAgentUnavailable', 'renderWelcomeAgents']) scope[name] = runPart(part(name), scope);
    // 연결된 에이전트가 또 있어야 이 에이전트를 고르지 않은 채로 둔다. 진행자도 그쪽으로 옮겨 가므로 되돌린다.
    const health = part('renderCreateCoordinatorHealth');
    runPart(health, { ...scope, agentIds: ['claude', 'codex'], links: [link, { ...good(), id: 'codex' }], people: { claude: {}, codex: {} } })({ init: true });
    const joins = box.checked;
    form.elements.coordinator.value = 'claude';
    runPart(health, scope)({ init: true });
    runPart(part('renderEngineStrip'), { ...scope, renderCreateCoordinatorHealth() {} })();
    scope.renderWelcomeAgents();
    createMcpController({ ...scope, getRoom: () => null, openModal() {}, togglePanel() {}, api() {} }).renderAgentState();
    return {
      ok: pill.classList.contains('is-ok'), warn: pill.classList.contains('is-warn'), late: pill.classList.contains('is-late'), text: doc.getElementById('sidebar-engines-text').textContent, notice: scope.engineNotice(), unavailable: scope.isAgentUnavailable('claude'),
      joins, tag: state.textContent, setup: !doc.getElementById('create-connection-action').hidden, connect: Boolean(doc.getElementById('welcome-agents').querySelector('button')),
      tools: doc.getElementById('mcp-agent-state').querySelectorAll('.is-warn').some(item => item.textContent.startsWith('Claude ')),
    };
  };
  const calm = { ok: false, warn: false, late: false, text: '에이전트', notice: '', unavailable: false, joins: true, tag: '', setup: false, connect: false, tools: false };
  assert.deepEqual(seen(good()), { ...calm, ok: true });
  assert.deepEqual(seen(known()), { ...calm, ok: true });
  assert.deepEqual(seen({ ...known(), connectionIssue: 'codex-start' }), { ...calm, ok: true });
  // 모르는 동안에는 점만 남기지 않고 상태를 글로 적는다.
  const waiting = { ...calm, late: true, text: '확인 늦어짐' };
  assert.deepEqual(seen(unknown()), waiting);
  assert.deepEqual(seen(unknown(), true), { ...waiting, text: '확인하지 못함' });
  assert.deepEqual(seen({ ...unknown(), loggedIn: false }), waiting, '마지막에 로그아웃이었어도 지금 그렇다고 하지 않는다');
  // late가 없으면 전과 같다.
  assert.deepEqual(seen(signedOut()), { ...calm, warn: true, text: '클로 로그인 필요', notice: '클로 로그인 필요', unavailable: true, joins: false, tag: '로그인 필요', setup: true, connect: true, tools: true });
  assert.deepEqual(seen(unclear()), { ...calm, text: '에이전트 연결 필요', notice: '에이전트 연결 필요', setup: true, connect: true, tools: true });
});

test('늦은 확인의 글은 한국어와 영어에 모두 있다', () => {
  for (const key of ['late', 'lateKnown', 'lateUnknown', 'lateStoppedKnown', 'lateStopped', 'lateUnchecked', 'lateAgain']) {
    const [ko, en] = ['ko', 'en'].map(lang => say('account.' + key, {}, lang));
    assert.match(ko, /[가-힣]/u);
    assert.doesNotMatch(en, /[가-힣]|^account\./u);
  }
});
