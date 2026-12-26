// 새 세션과 첫 화면: 폴더와 첫 요청만으로 시작하고, 세션이 하나도 없어도 쓴 글과 다음 할 일이 남는다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createSidebarController, defaultSessionName, detectTestCommand, sessionName } from '../public/sidebar-ui.js';
import { sendControls } from '../public/composer-extras.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const read = file => readFileSync(new URL('../public/' + file, import.meta.url), 'utf8');
const app = read('app.js');
const html = read('index.html');
const css = read('styles.css');
const body = (source, head, end = '\n}\n') => {
  const at = source.indexOf(head);
  assert.notEqual(at, -1, head + ' 가 있어야 한다');
  return source.slice(at, source.indexOf(end, at));
};
const form = html.slice(html.indexOf('<form id="create-form"'), html.indexOf('</form>', html.indexOf('<form id="create-form"')));

test('세션 이름은 첫 요청의 첫 줄에서 따오고 서버가 받는 길이를 넘지 않는다', () => {
  assert.equal(sessionName('결제 오류 원인을 찾아서 고쳐 주세요\n\n로그는 아래에 있습니다'), '결제 오류 원인을 찾아서 고쳐 주세요');
  assert.equal(sessionName('\n  /work   장바구니  합계를 고쳐줘 '), '장바구니 합계를 고쳐줘', '명령과 겹친 공백은 뺀다');
  assert.equal(sessionName(''), defaultSessionName);
  assert.equal(sessionName('/plan'), defaultSessionName, '명령만 있으면 이름이 될 말이 없다');
  const long = sessionName('할인 쿠폰을 쓰면 결제 금액이 달라지는 문제를 찾아서 고치고 비슷한 곳이 더 있는지도 확인해 주세요 부탁드립니다');
  assert.ok(long.length <= 48, long);
  assert.match(long, /^할인 쿠폰을 쓰면 .*…$/);
  assert.doesNotMatch(long, /\s…$/, '줄임표 앞에 빈칸을 남기지 않는다');
  const emoji = sessionName('🙂'.repeat(60));
  assert.ok(emoji.length <= 48 && emoji.isWellFormed(), '글자 하나를 반으로 자르지 않는다');
  assert.equal(sessionName('a\u0007b'), 'a b', '제어 문자는 서버가 거절하므로 뺀다');
});

const project = files => ({
  list: async () => Object.keys(files),
  read: async name => files[name],
});

test('테스트 명령은 프로젝트 파일에서 찾고, 없거나 자리만 잡아 둔 명령은 묻지 않는다', async () => {
  const scripts = test => JSON.stringify({ scripts: { test } });
  assert.equal(await detectTestCommand(project({ 'package.json': scripts('node --test') })), 'npm test');
  assert.equal(await detectTestCommand(project({ 'package.json': scripts('vitest'), 'pnpm-lock.yaml': '' })), 'pnpm test');
  assert.equal(await detectTestCommand(project({ 'package.json': scripts('jest'), 'yarn.lock': '' })), 'yarn test');
  assert.equal(await detectTestCommand(project({ 'package.json': scripts('jest'), 'bun.lock': '' })), 'bun run test', 'bun test는 스크립트가 아니라 bun의 테스트 도구를 부른다');
  assert.equal(await detectTestCommand(project({ 'package.json': scripts('echo "Error: no test specified" && exit 1') })), '');
  assert.equal(await detectTestCommand(project({ 'package.json': '{"name":"api"}' })), '');
  assert.equal(await detectTestCommand(project({ 'package.json': '{"scripts":', 'Cargo.toml': '' })), 'cargo test', '읽을 수 없는 파일은 건너뛴다');
  assert.equal(await detectTestCommand(project({ 'go.mod': '' })), 'go test ./...');
  assert.equal(await detectTestCommand(project({ 'Package.swift': '' })), 'swift test');
  assert.equal(await detectTestCommand(project({ 'pyproject.toml': '[tool.pytest.ini_options]' })), 'pytest');
  assert.equal(await detectTestCommand(project({ 'pyproject.toml': '[project]' })), '');
  assert.equal(await detectTestCommand(project({ 'pytest.ini': '' })), 'pytest');
  assert.equal(await detectTestCommand(project({ Makefile: 'build:\n\tcc a.c\ntest: build\n\t./a.out\n' })), 'make test');
  assert.equal(await detectTestCommand(project({ Makefile: 'build:\n\tcc a.c\n' })), '');
  assert.equal(await detectTestCommand(project({ 'README.md': '' })), '');
  assert.equal(await detectTestCommand({ list: async () => { throw Error('접근할 수 없음'); } }), '', '읽지 못해도 세션은 시작할 수 있다');
});

test('새 세션 창은 폴더와 첫 요청만 묻고 나머지는 설정 안에 접어 둔다', () => {
  const options = form.slice(form.indexOf('<details id="create-options"'), form.indexOf('</details>'));
  const asked = form.replace(options, '');
  assert.match(asked, /name="workspace"/);
  assert.match(asked, /<textarea[^>]*id="create-request"[^>]*autofocus/);
  for (const name of ['name="name"', 'name="coordinator"', 'name="ghAccount"', 'name="role_codex"']) {
    assert.ok(options.includes(name), name + ': 설정 안');
    assert.ok(!asked.includes(name), name + ': 먼저 묻지 않는다');
  }
  assert.doesNotMatch(form, /\srequired/, '이름은 첫 요청에서 따온다');
  assert.match(form, /type="submit" class="primary">시작</);
});

test('첫 요청을 묻지 않는 화면은 이름을 요청에서 따온다고 말하지 않는다', () => {
  // 실행 파일이 직접 여는 화면은 같은 창에서 이름과 진행자만 묻는다.
  const own = readFileSync(new URL('../crates/quorum-native/src/workspace.js', import.meta.url), 'utf8');
  assert.match(form, /name="name"[^>]*placeholder="비워 두면 첫 요청에서 따옵니다"/);
  assert.match(own, /for\(const id of \[[^\]]*'create-request-wrap'[^\]]*\]\)\$\(id\)\.hidden=true;/);
  assert.match(own, /if\(!name\)\{error\.textContent='세션 이름을 입력하세요\.';return;\}/);
  assert.match(own, /valueOf\(newForm,'name'\)\.placeholder='예: [^']+';/);
});

function createForm(options) {
  const doc = fakeDocument();
  globalThis.document = doc;
  const make = (tag, id) => Object.assign(doc.createElement(tag), { id });
  doc.body.append(...[['nav', 'rooms'], ['button', 'needs-you-filter'], ['h2', 'create-title'], ['div', 'create-project-picks'], ['p', 'create-error'], ['section', 'create-tests'], ['details', 'create-options'], ['dialog', 'create-dialog']].map(entry => make(...entry)));
  const dialogForm = make('form', 'create-form');
  dialogForm.append(...['workspace', 'request', 'coordinator', 'ghAccount'].map(name => doc.element('input', { name })), doc.element('button', { type: 'submit' }));
  doc.body.append(dialogForm);
  const { openCreateSession } = createSidebarController({
    $: doc.getElementById, node: doc.node, button: doc.button, openModal: dialog => dialog.showModal(), t: key => key,
    pathBase: path => path.split('/').at(-1), relativeAge: () => '', agentIds: ['codex', 'claude', 'anti'], collapsedProjects: new Set(), saveCollapsedProjects() {},
    projectKeyForRoom: room => room.workspace, getRooms: () => [{ id: 'a', name: '세션', workspace: '/work/shop' }], getRoom: () => undefined, selectRoom() {},
    chooseProject: async () => ({}), newRequest: () => '쓰던 요청', ...options,
  });
  return { openCreateSession, dialogForm, doc };
}

test('폴더를 고르기 전에는 아무 폴더도 고른 것으로 보이지 않고, 쓰던 첫 요청은 다시 열어도 남는다', () => {
  const { openCreateSession, dialogForm, doc } = createForm();
  const pressed = () => doc.querySelectorAll('.project-pick-chip').filter(chip => chip.classList.contains('is-active')).map(chip => chip.textContent);
  openCreateSession();
  assert.deepEqual(pressed(), [], '폴더 없음도 폴더 선택…도 미리 고르지 않는다');
  assert.equal(dialogForm.elements.request.value, '쓰던 요청');
  assert.equal(doc.activeElement, dialogForm.elements.request, '바로 적을 수 있게 초점을 첫 요청에 둔다');
  openCreateSession({ workspace: '/work/shop' });
  assert.deepEqual(pressed(), ['shop']);
  doc.querySelectorAll('.project-pick-chip').find(chip => chip.textContent === '폴더 없음').click();
  assert.deepEqual(pressed(), ['폴더 없음']);
  assert.equal(dialogForm.elements.workspace.value, '');
});

test('원격 기기에서는 요청을 쓰기 전에 새 세션을 만들 수 없다고 알린다', () => {
  for (const [remote, blocked] of [[true, true], [false, false]]) {
    const { openCreateSession, dialogForm, doc } = createForm({ remote });
    openCreateSession();
    assert.deepEqual([dialogForm.querySelector('[type=submit]').disabled, dialogForm.elements.request.disabled], [blocked, blocked]);
    assert.equal(/Mac에서만 만들 수 있습니다/.test(doc.getElementById('create-error').textContent), blocked);
  }
  assert.match(body(app, "$('create-form').onsubmit", '\n};'), /if \(submit\.disabled\) return;/, 'Enter로도 보내지 않는다');
});

test('첫 요청은 세션을 만든 뒤 입력창과 같은 길로 보내고, 실패해도 입력창에 남긴다', () => {
  assert.match(body(app, 'function newSessionPayload('), /payload\.name = payload\.name\.trim\(\) \|\| sessionName\(request\)/);
  const start = body(app, 'async function startSession(');
  const order = ['await selectRoom(', "$('draft').value = request", 'keepDraft(', "keepDraft('new', '')", 'sendMessage({ textarea'].map(part => start.indexOf(part));
  assert.ok(order.every((at, i) => at > (order[i - 1] ?? -1)), '입력창에 먼저 옮기고 나서 보낸다: ' + order);
});

test('이름 없이 만든 세션은 처음 보낸 요청에서 이름을 얻는다', () => {
  const send = body(app, 'async function sendMessage(');
  assert.match(send, /await nameFromRequest\(roomId, content\)/);
  assert.match(body(app, 'async function nameFromRequest('), /room\.name !== defaultSessionName \|\| room\.messages\.some\(entry => entry\.author === 'user'\)/, '사용자가 지은 이름은 바꾸지 않는다');
});

test('테스트 실행은 찾은 명령을 보여 주고 프로젝트마다 한 번 묻는다', () => {
  const panel = html.slice(html.indexOf('id="create-tests"'), html.indexOf('</section>', html.indexOf('id="create-tests"')));
  assert.match(panel, /<code id="create-test-command">/);
  assert.match(panel, /id="create-tests-allow"[^>]*>허용하고 시작</);
  assert.match(panel, /id="create-tests-skip"[^>]*>허용하지 않고 시작</);
  assert.match(panel, /프로젝트에 있는 코드가 실행됩니다/, '무엇을 허용하는지 말한다');
  assert.match(panel, /이 프로젝트의 새 세션에도/, '답이 미치는 범위를 말한다');
  const ask = body(app, 'async function askTests(');
  assert.match(ask, /testAnswers\.get\(created\.workspace\)/, '답한 프로젝트는 다시 묻지 않는다');
  assert.match(ask, /nativeEditable === false/, '읽기 전용 프로젝트에는 묻지 않는다');
  assert.match(ask, /\$\('create-tests'\)\.focus\(/, 'Enter를 두 번 눌러도 허용되지 않도록 초점은 단추가 아니라 질문에 둔다');
  assert.match(body(app, 'async function allowTests('), /allowTestShell: true, nativeConfirmAccess: created\.id, workspace: created\.workspace/);
});

// 새 세션 창을 열어 폴더를 적고 시작한 뒤, 그 프로젝트에 남은 답과 새 세션에 허용한 것을 돌려준다.
async function startWith({ stored = {}, typed, saved = typed, choose, folderError }) {
  const doc = fakeDocument();
  globalThis.document = doc;
  const formBox = doc.element('form', { id: 'create-form' });
  formBox.append(...['workspace', 'request', 'allowTests'].map(name => doc.element('input', { name })), doc.element('select', { name: 'coordinator' }), doc.element('button', { type: 'submit' }));
  doc.body.append(formBox, ...['create-tests', 'create-test-command', 'create-tests-allow', 'create-tests-skip', 'create-error', 'create-connection-action', 'create-connection-status', 'create-options-summary']
    .map(id => doc.element('button', { id })), Object.assign(doc.element('dialog', { id: 'create-dialog' }), { scrollTop: 386 }));
  const scope = {
    $: doc.getElementById, document: doc, testAnswers: new Map(Object.entries(stored)), testsChosen: false, agentIds: [], links: [], byId: () => undefined, people: { '': { name: '클로' } }, studioPage: false,
    statusText: (element, text) => { element.textContent = text; }, newSessionPayload: () => ({ workspace: typed }), resolveSessionFolder: async () => { if (folderError) throw Error(folderError); }, listNewSession() {},
    api: async () => ({ id: 'n', workspace: saved, nativeEditable: true }), findTestCommand: async () => 'npm test', allowed: [], allowTests: async created => { scope.allowed.push(created.workspace); }, startSession: async () => {},
  };
  scope.saveTestAnswer = runPart(body(app, 'function saveTestAnswer(') + '\n}', { ...scope, localStorage: { setItem() {} } });
  scope.renderCreateCoordinatorHealth = runPart(body(app, 'function renderCreateCoordinatorHealth(') + '\n}', scope);
  scope.askTests = runPart(body(app, 'async function askTests(') + '\n}', scope);
  const fields = formBox.elements;
  runPart(body(app, "$('create-form').elements.allowTests.addEventListener('change'", '\n});') + '\n})', scope);
  fields.workspace.value = typed;
  scope.renderCreateCoordinatorHealth();
  if (choose !== undefined) { fields.allowTests.checked = choose; fields.allowTests.dispatch('change'); }
  const submit = runPart(body(app, "$('create-form').onsubmit = ", '\n};').replace("$('create-form').onsubmit = ", '(') + '\n})', scope);
  const done = submit({ preventDefault() {}, currentTarget: formBox });
  await new Promise(resolve => setImmediate(resolve));
  const asked = doc.getElementById('create-tests').hidden === false && Boolean(doc.getElementById('create-tests-allow').onclick);
  if (asked) assert.equal(doc.getElementById('create-dialog').scrollTop, 0, '함께 구르는 낮은 창에서도 단추가 아니라 질문부터 보인다');
  return { scope, doc, done, asked, answers: Object.fromEntries(scope.testAnswers) };
}

test('테스트 허용은 사용자가 답을 바꿀 때만 바뀐다: 폴더를 다르게 적어도 이미 받은 답이 남는다', async t => {
  t.after(() => { delete globalThis.document; });
  const other = await startWith({ stored: { '/private/work/shop': true }, typed: '/work/shop', saved: '/private/work/shop' });
  await other.done;
  assert.deepEqual([other.asked, other.answers, other.scope.allowed], [false, { '/private/work/shop': true }, ['/private/work/shop']]);
  const off = await startWith({ stored: { '/work/shop': true }, typed: '/work/shop', choose: false });
  await off.done;
  assert.deepEqual([off.asked, off.answers, off.scope.allowed], [false, { '/work/shop': false }, []], '창에서 끄면 그 답이 남는다');
  const on = await startWith({ stored: { '/private/work/shop': false }, typed: '/work/shop', saved: '/private/work/shop', choose: true });
  await on.done;
  assert.deepEqual([on.asked, on.answers, on.scope.allowed], [false, { '/private/work/shop': true }, ['/private/work/shop']]);
});

test('적은 폴더를 쓸 수 없으면 까닭을 말하고 폴더 칸으로 간다', async t => {
  t.after(() => { delete globalThis.document; });
  const { doc, done, scope } = await startWith({ typed: '/work/none', folderError: '프로젝트 폴더를 찾을 수 없습니다. 경로를 확인하세요.' });
  await done;
  assert.equal(doc.getElementById('create-error').textContent, '프로젝트 폴더를 찾을 수 없습니다. 경로를 확인하세요.');
  assert.equal(doc.activeElement, doc.getElementById('create-form').elements.workspace);
  assert.deepEqual([[...scope.testAnswers], scope.allowed], [[], []]);
});

test('테스트를 허용할지 묻는 창을 닫으면 아무것도 허용하지 않고 답으로도 남기지 않는다', async t => {
  t.after(() => { delete globalThis.document; });
  for (const [act, answers, allowed] of [['close', {}, []], ['create-tests-skip', { '/work/shop': false }, []], ['create-tests-allow', { '/work/shop': true }, ['/work/shop']]]) {
    const { scope, doc, done, asked } = await startWith({ typed: '/work/shop' });
    assert.equal(asked, true, act);
    if (act === 'close') doc.getElementById('create-dialog').dispatch('close');
    else doc.getElementById(act).onclick();
    await done;
    assert.deepEqual([Object.fromEntries(scope.testAnswers), scope.allowed], [answers, allowed], act);
  }
});

test('세션이 하나도 없으면 첫 화면에 폴더 열기와 에이전트 상태를 보이고 입력창이 동작한다', () => {
  assert.match(html, /id="welcome"[\s\S]*?id="welcome-open"[^>]*class="primary"|id="welcome"[\s\S]*?class="primary"[^>]*id="welcome-open"/);
  const render = body(app, 'function render(force = false)');
  assert.match(render, /if \(!room\) return renderWelcome\(\);/);
  assert.match(render, /classList\.remove\('no-session'\)/);
  assert.match(body(app, 'function renderWelcome('), /classList\.add\('no-session'\)/);
  assert.match(css, /\n\.no-session :is\(#messages, [^{}]*#inspector, [^{}]*\) \{ display: none; \}/, '지운 세션의 대화와 패널이 남지 않는다');
  assert.match(css, /\n\.no-session :is\([^{}]*#room-mcp-permissions, #room-project-mcp, #room-project-cli, /, '허용할지 묻는 카드도 남지 않는다');
  assert.doesNotMatch(html, /불러오는 중입니다/);
  assert.equal(sendControls({ hasRoom: false, text: '' }).sendDisabled, false);
  assert.equal(sendControls({ hasRoom: false, text: '' }).sendLabel, '새 세션 시작');
  assert.match(body(app, "$('composer').onsubmit", '\n};'), /if \(!room\) \{\s*openCreateSession\(\);/);
  assert.match(app, /const draftPlace = \(\) => draftScope\(opening\?\.id \|\| room\?\.id \|\| 'new', composerTaskId\);/, '세션이 없을 때 쓴 글도 저장한다');
});

test('마지막 세션을 지우면 연결을 닫고 첫 화면으로 돌아간다', () => {
  const steps = [];
  const scope = { switched: 0, room: { id: 'a' }, rooms: [], stream: { close: () => steps.push('연결을 닫음') }, render: () => steps.push(scope.room ? '세션' : '첫 화면'), selectRoom: id => steps.push(id) };
  scope.leaveRoom = runPart(body(app, 'function leaveRoom(', '\n}\n') + '\n}', scope);
  const openNext = runPart(body(app, 'function openNextRoom(', '\n}\n') + '\n}', scope);
  scope.rooms = [{ id: 'b' }, { id: 'c' }];
  openNext();
  assert.deepEqual(steps.splice(0), ['b'], '남은 세션이 있으면 그 세션을 연다');
  scope.rooms = [];
  openNext();
  assert.deepEqual(steps, ['연결을 닫음', '첫 화면']);
  assert.match(body(app, "$('delete-room').onclick", '\n};'), /openNextRoom\(\)/);
  assert.match(body(app, "connection.addEventListener('room-deleted'", '\n  });'), /openNextRoom\(\)/);
});

test('요청을 보내는 사이에 마지막 세션이 지워져도 보내기가 끝나고 새 글을 쓸 수 있다', async () => {
  for (const [name, answer] of [['받은 뒤', () => ({ runId: 'r1' })], ['거절된 뒤', () => { throw Error('세션이 없습니다.'); }]]) {
    const draft = { value: '고쳐 주세요' };
    const scope = {
      room: { id: 'a', name: '결제', messages: [] }, opening: null, sending: false, savingComputerUse: false, composerTaskId: '', composerError: '',
      folderProblem: () => '', running: () => false, awaitingRun: () => false, $: id => (id === 'draft' ? draft : { hidden: true }), composerRequest: text => ({ mode: 'auto', text }),
      composerExtras: { isUploading: () => false, getOutgoingAttachments: () => [], hideMentionPopover() {} }, citationsUi: undefined, savedDraft: () => '',
      route: id => '/api/rooms/' + id, nameFromRequest: async () => {}, api: async () => { scope.room = null; return answer(); },
    };
    await runPart(body(app, 'async function sendMessage(') + '\n}', scope)({ textarea: draft });
    assert.equal(scope.sending, false, name);
    assert.equal(scope.composerError, '', name);
  }
});

// 서버는 연결한 뒤에 바뀐 세션만 알려 준다. 새 세션은 열자마자 첫 요청을 보내므로 그 실행은 연결보다 먼저 시작할 수 있다.
test('연결하는 사이에 시작한 첫 실행도 목록의 줄에 나타나고, 더 새 소식은 되돌리지 않는다', async () => {
  const listeners = {}, at = second => `2026-01-01T00:00:0${second}.000Z`;
  let drawn = 0, answer;
  const scope = {
    room: { id: 'new' }, rooms: [{ id: 'new', updatedAt: at(1) }, { id: 'other', status: 'running', updatedAt: at(1) }],
    EventSource: class { addEventListener(name, handler) { listeners[name] = handler; } }, route: id => '/api/rooms/' + id, authUrl: path => path,
    byId: (list, id) => list.find(item => item.id === id), replaceRooms(next) { scope.rooms = next; drawn += 1; },
    updateRoomSummary(row) { scope.rooms = scope.rooms.map(item => (item.id === row.id ? row : item)); },
    api: path => (path === '/api/rooms' ? new Promise(resolve => { answer = resolve; }) : Promise.resolve({})),
  };
  scope.readRooms = runPart(body(app, 'async function readRooms(') + '\n}', scope);
  runPart(body(app, 'function connectRoom(') + '\n}', scope)('new');
  listeners['server-info']({ data: '{}' });
  listeners['room-summary']({ data: JSON.stringify({ id: 'other', status: 'done', updatedAt: at(5) }) });
  answer([{ id: 'new', status: 'running', updatedAt: at(3) }, { id: 'other', status: 'running', updatedAt: at(2) }]);
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(scope.rooms.map(row => row.status), ['running', 'done']);
  assert.ok(drawn > 0, '목록을 다시 그린다');
});
