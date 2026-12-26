// 새 Claude Code가 나왔을 때 설정과 팀 탭이 무엇을 말하고, 업데이트를 누르면 무엇이 일어나는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createAccountController } from '../public/account-ui.js';
import { t as say } from '../public/i18n.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const source = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');
const app = source('app.js'), html = source('index.html');
const cut = (from, to) => app.slice(app.indexOf(from), app.indexOf(to, app.indexOf(from)));
const later = () => { let done, fail; const promise = new Promise((yes, no) => { done = yes; fail = no; }); return { promise, done, fail }; };
const settle = () => new Promise(resolve => setImmediate(resolve));
const byId = (list, id) => list.find(item => item.id === id);

const old = () => ({ id: 'claude', installed: true, loggedIn: true, version: '2.1.327', update: { version: '2.1.358' } });

// 설정의 에이전트 목록과 팀 탭의 카드를 app.js의 실제 함수로 그린다.
function screen(t, { link = old(), remote = false } = {}) {
  const doc = fakeDocument();
  globalThis.document = doc;
  globalThis.CSS ??= { escape: value => value };
  t.after(() => { delete globalThis.document; });
  const list = doc.element('ul', { id: 'connection-list' }), members = doc.element('ul', { id: 'members' });
  const draft = doc.element('textarea', { id: 'draft' });
  const settings = doc.element('dialog', { id: 'connection-dialog' });
  settings.append(list);
  doc.body.append(settings, members, draft);
  const ui = {}, sent = [], read = [];
  const scope = {
    $: doc.getElementById, document: doc, node: doc.node, button: doc.button, byId, t: (key, vars) => say(key, vars, 'ko'),
    links: [link], agentIds: ['claude'], people: { claude: { name: '클로', product: 'Claude Code' } }, checking: false, accountFocus: '',
    remoteUi: { isRemoteClient: () => remote }, accountState: id => (ui[id] ??= {}), connectionLabel: () => '연결됨',
    renderAccount: () => doc.node('div', 'account-box'), renderQuota: () => doc.node('div', 'quota'), renderBillingBox: () => doc.node('div'), providerLoginBox: () => doc.node('div'), avatar: () => doc.node('span'),
    room: {}, sending: false, running: () => false, enabledAgentIds: () => ['claude'], agentRoleOf: () => '', memberOpen: new Set(['claude']), memberModelCustom: new Set(), memberModelFeedback: {}, effortLabels: {}, ROLE_PRESETS: [],
    isAgentQuotaLimited: () => false, isAgentRejoined: () => false, roomModel: () => null, hasSharedSession: () => false, modelText: () => '모델', selectedEffort: () => '', contextSummary: () => null,
    agentModelOptions: () => [], agentEffortOptions: () => [], effortModel: () => null, stateWords: {}, statusText: (element, text) => { element.textContent = text; }, openModal() {},
    reply: later(), after: () => ({ ...old(), version: '2.1.358', update: undefined }),
  };
  scope.renderConnections = runPart(cut('function renderConnections(', '\n}\n') + '\n}', scope);
  Object.assign(scope, createAccountController({
    ...scope, getLinks: () => scope.links, loginLive: {}, isChecking: () => false, setAccountFocus: next => { scope.accountFocus = next; },
    api: (path, body) => { sent.push([path, body]); return scope.reply.promise; },
    refreshConnections: async (...how) => { read.push(how); scope.links = [scope.after()]; scope.renderConnections(); },
    renderConnections: () => scope.renderConnections(),
  }));
  scope.renderMembers = runPart(cut('function renderMembers(', '\n}\n') + '\n}', scope);
  scope.showUsage = runPart(cut('function showUsage(', '\n}\n') + '\n}', { ...scope, refreshConnections() {}, renderConnections: () => scope.renderConnections() });
  scope.renderConnections();
  scope.renderMembers();
  const press = () => list.querySelectorAll('button').find(item => item.textContent.startsWith('업데이트'));
  return { doc, scope, list, members, draft, sent, read, press, row: () => list.querySelector('.connection-row').textContent };
}

test('설정의 Claude 줄은 새 버전과 지금 버전, 터미널도 바뀐다는 것을 누르기 전에 말한다', t => {
  const view = screen(t);
  assert.match(view.row(), /Claude Code 새 버전\(2\.1\.358\)이 나왔습니다\. 지금 버전은 2\.1\.327입니다\. 업데이트하면 새 모델이 목록에 나타날 수 있습니다\./u);
  assert.match(view.row(), /터미널에서 쓰는 claude도 같은 버전으로 업데이트됩니다\./u);
  assert.equal(view.press().disabled, false);
  assert.equal(view.press().className, 'secondary');
  const none = screen(t, { link: { ...old(), update: undefined } });
  assert.doesNotMatch(none.row(), /새 버전|업데이트/u);
  assert.doesNotMatch(none.members.textContent, /새 버전|업데이트/u);
});

test('누르면 버전을 보내지 않고, 하는 동안 단추가 꺼지며, 끝나면 연결을 다시 읽고 바뀐 버전을 말한다', async t => {
  const view = screen(t);
  view.press().focus();
  view.press().click();
  view.scope.updateCli('claude');
  assert.deepEqual(view.sent, [['/api/accounts/claude/update', {}]]);
  assert.deepEqual([view.press().textContent, view.press().disabled], ['업데이트 중…', true]);
  assert.equal(view.list.querySelector('[role="status"]').textContent, 'Claude Code 새 버전을 설치하고 있습니다. 최대 3분 걸릴 수 있습니다.');
  // 설치하는 동안 다시 읽은 연결에는 새 버전이 이미 있을 수 있다.
  view.scope.links = [view.scope.after()];
  view.scope.renderConnections();
  assert.equal(view.press().disabled, true, '끝나기 전에는 진행 안내가 남는다');
  view.doc.body.focus();
  // 꺼진 단추의 초점은 설정 화면이 받아 둔다.
  const pane = view.doc.element('div', { className: 'settings-pane' });
  view.doc.body.append(pane);
  pane.focus();
  view.scope.reply.done({ ok: true, agent: 'claude', version: '2.1.358' });
  await settle();
  assert.deepEqual(view.read, [[true, true, { agent: 'claude' }]]);
  const done = view.list.querySelector('[role="status"]');
  assert.equal(done.textContent, 'Claude Code를 2.1.358 버전으로 업데이트했습니다. 팀 탭의 모델 목록에서 새 모델을 확인하세요.');
  assert.equal(view.doc.activeElement, done);
  assert.equal(view.press(), undefined);
  view.scope.showUsage();
  assert.equal(view.list.querySelector('[role="status"]'), null, '설정을 다시 열면 지난 안내는 없다');
});

test('실패하면 설치 오류와 같은 모양으로 까닭을 말하고 다시 누를 수 있다', async t => {
  const view = screen(t);
  view.press().click();
  view.draft.focus();
  view.scope.reply.fail(Error('업데이트하지 못했습니다.'));
  await settle();
  const error = view.list.querySelector('[role="alert"]');
  assert.deepEqual([error.textContent, error.className], ['업데이트하지 못했습니다.', 'account-login-live is-error']);
  assert.deepEqual([view.press().textContent, view.press().disabled], ['업데이트', false]);
  assert.equal(view.doc.activeElement, view.draft, '다른 곳을 쓰고 있으면 초점을 빼앗지 않는다');
  assert.deepEqual(view.read, []);
  view.scope.reply = later();
  view.press().click();
  assert.equal(view.list.querySelector('[role="alert"]'), null);
});

test('연결한 기기에는 알림만 있고 단추가 없다', t => {
  const view = screen(t, { remote: true });
  assert.match(view.row(), /새 버전\(2\.1\.358\)이 나왔습니다/u);
  assert.match(view.row(), /업데이트는 Quorum이 실행 중인 Mac에서 할 수 있습니다\./u);
  assert.doesNotMatch(view.row(), /터미널/u);
  assert.equal(view.press(), undefined);
});

test('팀 탭의 카드는 모델을 고르는 자리 바로 아래에서 까닭을 말하고 설정의 그 줄로 데려간다', t => {
  const view = screen(t, { link: { ...old(), update: undefined } });
  const hint = () => view.members.querySelector('.member-model-update');
  assert.equal(hint(), null);
  view.scope.links = [old()];
  view.scope.renderConnections();
  view.scope.renderMembers();
  assert.match(hint().textContent, /^Claude Code가 이전 버전이라 이 목록에 새 모델이 없을 수 있습니다\./u);
  const parts = view.members.querySelector('.member-more-body').children.map(item => item.className);
  assert.deepEqual(parts.slice(parts.indexOf('member-model-row')), ['member-model-row', 'member-model-custom', 'member-role-note member-model-update', 'member-effort-row', 'member-role-row', 'role-presets member-role-presets', 'member-model-feedback']);
  hint().querySelector('button').click();
  assert.match(view.doc.activeElement.textContent, /지금 버전은 2\.1\.327입니다/u);
  assert.ok(view.list.contains(view.doc.activeElement));
  view.scope.links = [view.scope.after()];
  view.scope.renderMembers();
  assert.equal(hint(), null, '업데이트한 뒤에는 사라진다');
});

test('실제 목록이 없을 때 쓰는 목록도 Opus 5.6과 Sonnet 5.6으로 시작하고 5.5를 남긴다', () => {
  const catalog = runPart(cut('{\n  codex: [\n    { id: ', ';\n'), {});
  const first = ['claude-opus-5-6', 'claude-sonnet-5-6', 'claude-opus-5-5', 'claude-sonnet-5-5'];
  assert.deepEqual(catalog.claude.slice(0, 4).map(item => item.id), first);
  assert.deepEqual(catalog.claude.slice(0, 2).map(item => item.label), ['Opus 5.6', 'Sonnet 5.6']);
  const presets = /<datalist id="model-presets">([\s\S]*?)<\/datalist>/u.exec(html)[1];
  assert.deepEqual([...presets.matchAll(/value="(claude-[^"]+)"/gu)].map(item => item[1]), first);
});
