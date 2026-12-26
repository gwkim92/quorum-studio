// 새 세션과 첫 화면: 폴더와 첫 요청만으로 시작하고, 세션이 하나도 없어도 쓴 글과 다음 할 일이 남는다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { addedNumber, createFolderField, createSidebarController, defaultSessionName, detectTestCommand, folderName, sessionName } from '../public/sidebar-ui.js';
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
  doc.body.append(...[['nav', 'rooms'], ['button', 'needs-you-filter'], ['h2', 'create-title'], ['div', 'create-project-picks'], ['p', 'create-folder-hint'], ['p', 'create-error'], ['section', 'create-tests'], ['details', 'create-options'], ['dialog', 'create-dialog']].map(entry => make(...entry)));
  const dialogForm = make('form', 'create-form');
  dialogForm.append(...['workspace', 'folder', 'request', 'coordinator', 'ghAccount'].map(name => doc.element('input', { name })), doc.element('button', { type: 'submit' }));
  dialogForm.elements.request.placeholder = repair;
  doc.body.append(dialogForm);
  const sidebar = createSidebarController({
    $: doc.getElementById, node: doc.node, button: doc.button, openModal: dialog => dialog.showModal(), t: key => key,
    pathBase: path => path.split('/').at(-1), relativeAge: () => '', agentIds: ['codex', 'claude', 'anti'], collapsedProjects: new Set(), saveCollapsedProjects() {},
    projectKeyForRoom: room => room.workspace, getRooms: () => [{ id: 'a', name: '세션', workspace: '/work/shop' }], getRoom: () => undefined, selectRoom() {},
    chooseProject: async () => ({}), newRequest: () => '쓰던 요청', ...options,
  });
  const chips = () => doc.querySelectorAll('.project-pick-chip');
  return {
    ...sidebar, dialogForm, doc,
    pressed: () => chips().filter(chip => chip.classList.contains('is-active')).map(chip => chip.textContent),
    pick: name => chips().find(chip => chip.textContent === name).click(),
    names: () => chips().map(chip => chip.textContent),
    hint: () => doc.getElementById('create-folder-hint').textContent,
  };
}

test('폴더를 고르기 전에는 아무 폴더도 고른 것으로 보이지 않고, 쓰던 첫 요청은 다시 열어도 남는다', () => {
  const { openCreateSession, dialogForm, doc, pressed, pick, hint } = createForm();
  openCreateSession();
  assert.deepEqual(pressed(), [], '폴더 없이 질문만도 폴더 선택…도 미리 고르지 않는다');
  assert.equal(dialogForm.elements.request.value, '쓰던 요청');
  assert.equal(doc.activeElement, dialogForm.elements.request, '바로 적을 수 있게 초점을 첫 요청에 둔다');
  openCreateSession({ workspace: '/work/shop' });
  assert.deepEqual(pressed(), ['shop']);
  assert.equal(hint(), '');
  pick('폴더 없이 질문만');
  assert.deepEqual(pressed(), ['폴더 없이 질문만']);
  assert.equal(dialogForm.elements.workspace.value, '');
  assert.match(hint(), /질문에 답하기만 하고 파일은 만들거나 고치지 않습니다/, '고르면 무엇을 할 수 없는지 말한다');
});

const settle = () => new Promise(resolve => setImmediate(resolve));
const repair = /id="create-request"[^>]*placeholder="([^"]+)"/.exec(form)[1];
// 앱이 만든 폴더 하나만 있는, 처음 설치한 상태의 목록입니다.
const onlyGeneral = () => [{ path: '/app/general', general: true, status: 'ready', rooms: 0 }];
const withPlan = (options = {}) => {
  const asked = [];
  return { asked, ...createForm({ planFolder: async name => { asked.push(name); return { name: name || '새 프로젝트' }; }, ...options }) };
};

test('새 폴더 이름은 첫 요청에서 따오고, 이름이 될 말이 없으면 호스트에 맡긴다', () => {
  assert.equal(folderName('', '가계부 앱을 만들어 줘\n표로 보여 줘'), '가계부 앱을 만들어 줘');
  assert.equal(folderName('  용돈 기록 ', '가계부 앱을 만들어 줘'), '용돈 기록', '적은 이름이 먼저다');
  assert.equal(folderName('', ''), '');
  assert.equal(folderName('', '/work'), '', '새 세션이라는 이름은 폴더에 쓰지 않는다');
  assert.doesNotMatch(folderName('', '할인 쿠폰을 쓰면 결제 금액이 달라지는 문제를 찾아서 고치고 비슷한 곳이 더 있는지도 확인해 주세요'), /…/);
  assert.equal(folderName('cafe\u0301', ''), 'caf\u00e9', '나눠 적힌 글자를 합쳐서 보낸다');
});

test('연결한 프로젝트가 하나도 없을 때만 새 폴더를 고른 채로 연다', async () => {
  const none = withPlan({ getRooms: () => [], getProjects: onlyGeneral });
  none.openCreateSession();
  await settle();
  assert.deepEqual([none.names(), none.pressed()], [['새 폴더 만들기', '폴더 없이 질문만', '폴더 선택…'], ['새 폴더 만들기']]);
  assert.deepEqual([none.dialogForm.elements.workspace.hidden, none.dialogForm.elements.folder.hidden, none.dialogForm.elements.folder.disabled], [true, false, false]);
  assert.deepEqual([none.dialogForm.elements.folder.value, none.hint()], ['쓰던 요청', '~/Quorum/쓰던 요청 시작하면 이 폴더를 만듭니다.'], '언제 만드는지도 말한다');
  assert.equal(none.doc.activeElement, none.dialogForm.elements.request, '그대로 요청부터 적는다');

  const some = withPlan({ getProjects: () => [...onlyGeneral(), { path: '/work/shop', status: 'ready', rooms: 0 }] });
  some.openCreateSession();
  assert.deepEqual([some.names(), some.pressed(), some.asked], [['shop', '새 폴더 만들기', '폴더 없이 질문만', '폴더 선택…'], [], []], '프로젝트가 있으면 대신 고르지 않는다');
  const unread = withPlan({ getRooms: () => [], getProjects: () => [] });
  unread.openCreateSession();
  assert.deepEqual(unread.pressed(), [], '목록을 받기 전에는 프로젝트가 없다고 여기지 않는다');
  const folderless = withPlan({ getRooms: () => [], getProjects: onlyGeneral });
  folderless.openCreateSession({ workspace: '' });
  assert.deepEqual(folderless.pressed(), ['폴더 없이 질문만'], '폴더 없는 묶음에서 열면 그대로다');
});

test('첫 화면은 폴더를 만들 수 있으면 새로 시작하는 길을 먼저 보이고, 없으면 폴더 열기만 보인다', () => {
  const part = body(app, 'if (planFolder) {', '\n}\n') + '\n}\n' + body(app, "$('welcome-new').onclick = ", ';\n') + ';';
  for (const planFolder of [() => {}, null]) {
    const doc = fakeDocument(), opened = [];
    const put = (id, tag, props = {}) => doc.body.append(doc.element(tag, { id, ...props }));
    put('welcome-title', 'h2'); put('welcome-text', 'p'); put('welcome-new', 'button', { hidden: true, className: 'primary' }); put('welcome-open', 'button', { className: 'primary' });
    runPart('(() => {' + part + '})()', { $: doc.getElementById, planFolder, openCreateSession: options => opened.push(options) });
    const [title, text, start, open] = ['title', 'text', 'new', 'open'].map(id => doc.getElementById('welcome-' + id));
    assert.deepEqual([start.hidden, open.className], planFolder ? [false, 'secondary'] : [true, 'primary']);
    assert.deepEqual([/새로 시작.*폴더를 여세요/.test(title.textContent), /새 폴더.*이미 있는 프로젝트/.test(text.textContent)], [Boolean(planFolder), Boolean(planFolder)], '제목과 글이 두 길을 다 말한다');
    start.click();
    assert.deepEqual(opened, [{ making: true }]);
  }
  assert.match(html, /<button type="button" id="welcome-new" class="primary" hidden>새로 시작<\/button>\s*<button type="button" id="welcome-open" class="primary">폴더 열기</, '만들 수 없는 화면은 그대로다');
});

test('새로 시작을 누르면 프로젝트가 있어도 새 폴더를 고른 채로 열고, 초점은 첫 요청에 있다', async () => {
  const { openCreateSession, dialogForm, doc, pressed, hint } = withPlan();
  openCreateSession({ making: true });
  await settle();
  assert.deepEqual([pressed(), dialogForm.elements.folder.value, dialogForm.elements.request.value, hint()], [['새 폴더 만들기'], '쓰던 요청', '쓰던 요청', '~/Quorum/쓰던 요청 시작하면 이 폴더를 만듭니다.'], '입력창에 먼저 적은 글도 따라온다');
  assert.equal(doc.activeElement, dialogForm.elements.request);
  openCreateSession();
  assert.deepEqual(pressed(), [], '그냥 연 창에서는 대신 고르지 않는다');
});

test('폴더를 만들 수 없는 화면에는 새 폴더 만들기가 없다', () => {
  const { openCreateSession, names, dialogForm } = createForm({ getRooms: () => [], getProjects: onlyGeneral, chooseProject: null });
  openCreateSession();
  assert.deepEqual(names(), ['폴더 없이 질문만']);
  assert.equal(dialogForm.elements.workspace.hidden, false);
  assert.match(form, /<input name="folder"[^>]*\shidden disabled>/, '고르기 전에는 보이지도 보내지도 않는다');
  assert.match(app, /const planFolder = canChooseFolder \? /);
  assert.match(app, /const canChooseFolder = Boolean\(window\.quorumNativeClassic && !studioPage && navigator\.platform\.startsWith\('Mac'\)\);/);
});

test('새 폴더 이름은 요청을 따라가다가 사용자가 고치면 멈추고, 생길 자리를 한 줄로 보인다', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const places = { '가계부': '가계부 2', '../x': 'x' };
  const { openCreateSession, dialogForm, asked, pick, pressed, hint, doc } = withPlan({ planFolder: async name => { asked.push(name); return { name: places[name] || name }; } });
  const { request, folder, workspace } = dialogForm.elements;
  const type = async (field, value) => { field.value = value; field.dispatch('input'); t.mock.timers.tick(1000); await settle(); };
  openCreateSession({ workspace: '/work/shop' });
  pick('새 폴더 만들기');
  await settle();
  assert.deepEqual([pressed(), workspace.value, folder.value], [['새 폴더 만들기'], '', '쓰던 요청']);
  assert.equal(doc.getElementById('create-title').textContent, '새 세션');
  await type(request, '가계부');
  assert.deepEqual([folder.value, hint()], ['가계부', '~/Quorum/가계부 2 시작하면 이 폴더를 만듭니다. 이름이 겹쳐 번호를 붙였습니다.'], '이미 있는 이름이면 번호가 붙은 자리와 까닭을 보인다');
  const [, name, number] = doc.querySelectorAll('.folder-path span');
  assert.deepEqual([name.className, name.textContent, number.textContent, number.className], ['folder-path-name', '가계부', ' 2', ''], '이름이 길어 줄여도 번호는 남는다');
  await type(folder, '../x');
  assert.equal(hint(), '~/Quorum/x 시작하면 이 폴더를 만듭니다.');
  await type(request, '가계부 앱');
  assert.equal(folder.value, '../x', '고친 이름은 그대로 둔다');
  await type(folder, '');
  await type(request, '가계부 앱을');
  assert.equal(folder.value, '가계부 앱을', '비우면 다시 요청을 따라간다');
  pick('shop');
  assert.deepEqual([workspace.value, workspace.hidden, folder.hidden, folder.disabled, hint()], ['/work/shop', false, true, true, '']);
});

test('호스트가 붙인 번호만 까닭을 말하고, 이름에 있던 숫자는 붙인 것으로 여기지 않는다', () => {
  for (const [wanted, place, number] of [
    ['가계부', '가계부', ''], ['가계부', '가계부 2', '2'], ['가계부', '가계부 137', '137'],
    ['버전 2', '버전 2', ''], ['버전 2', '버전 2 2', '2'], ['버전/2:', '버전 2', ''], ['v1.2', 'v1.2', ''],
    ['', '새 프로젝트', ''], ['', '새 프로젝트 3', '3'], ['../x', 'x', ''], ['2026', '2026', ''],
    ['가'.repeat(60), '가'.repeat(58) + ' 2', '2'],
  ]) assert.equal(addedNumber(wanted, place), number, `${wanted} → ${place}`);
});

test('빈 이름 칸은 무엇을 적는 칸이고 비우면 어떻게 되는지 말하고, 새 폴더를 고르면 요청의 예시도 새로 만드는 일이다', () => {
  assert.match(form, /<input name="folder"[^>]*placeholder="새 폴더 이름 · 비우면 첫 요청에서 따옵니다"/);
  const { openCreateSession, dialogForm, pick } = withPlan(), { request } = dialogForm.elements;
  openCreateSession({ workspace: '/work/shop' });
  assert.equal(request.placeholder, repair, '있는 폴더에는 처음 예시 그대로다');
  pick('새 폴더 만들기');
  assert.match(request.placeholder, /^예: .*만들어 주세요$/);
  for (const other of ['shop', '폴더 없이 질문만']) {
    pick('새 폴더 만들기');
    pick(other);
    assert.equal(request.placeholder, repair, other);
  }
});

test('늦게 온 답은 지금 이름의 자리를 덮지 않고, 물어보지 못하면 까닭을 말한다', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const doc = fakeDocument();
  const answers = [], [path, name] = ['input', 'input'].map(tag => doc.createElement(tag)), hint = doc.createElement('p');
  let said = '';
  const field = createFolderField({ path, name, hint, node: doc.node, request: () => '첫째', plan: () => new Promise((resolve, reject) => answers.push({ resolve, reject })), report: text => { said = text; }, when: '저장하면' });
  field.set(true);
  name.value = '둘째';
  name.dispatch('input');
  t.mock.timers.tick(1000);
  answers[1].resolve({ name: '둘째' });
  await settle();
  answers[0].resolve({ name: '첫째' });
  await settle();
  assert.equal(hint.textContent, '~/Quorum/둘째 저장하면 이 폴더를 만듭니다.');
  field.set(true);
  answers[2].reject(Error('홈 폴더의 Quorum이라는 항목이 일반 폴더가 아닙니다.'));
  await settle();
  assert.equal(said, '홈 폴더의 Quorum이라는 항목이 일반 폴더가 아닙니다.');
  field.set(true);
  field.set(false);
  answers[3].resolve({ name: '첫째' });
  await settle();
  assert.deepEqual([hint.textContent, said], ['', ''], '다른 것을 고른 뒤에 온 답도 쓰지 않는다');
});

test('새 폴더는 시작을 누른 뒤에 한 번만 만든다: 세션을 만들지 못하면 만든 폴더로 다시 시작한다', async () => {
  const { openCreateSession, useCreatedFolder, markCreateProject, dialogForm, pick, pressed } = withPlan();
  openCreateSession();
  pick('새 폴더 만들기');
  dialogForm.elements.workspace.addEventListener('input', event => markCreateProject(event.target.value));
  useCreatedFolder('/home/Quorum/가계부');
  const { workspace, folder } = dialogForm.elements;
  assert.deepEqual([workspace.value, workspace.hidden, folder.hidden, folder.disabled, pressed()], ['/home/Quorum/가계부', false, true, true, []]);

  const resolve = scope => runPart(body(app, 'async function resolveSessionFolder(') + '\n}', { studioPage: false, window: { quorumNativeClassic: true }, navigator: { platform: 'MacIntel' }, rooms: [], ...scope });
  const calls = [];
  const payload = { name: '가계부', folder: '가계부' };
  const made = await resolve({ api: async (path, sent) => { calls.push([path, sent]); return { workspace: '/home/Quorum/가계부' }; } })(payload);
  assert.deepEqual(calls, [['/api/projects/choose', { action: 'create', name: '가계부' }]], '경로가 아니라 이름만 보낸다');
  assert.deepEqual([made, payload], ['/home/Quorum/가계부', { name: '가계부', workspace: '/home/Quorum/가계부' }]);
  const kept = { folder: '가계부' };
  await assert.rejects(resolve({ api: async () => ({ cancelled: true }) })(kept), /새 폴더를 만들지 않았습니다/);
  assert.deepEqual(kept, { folder: '가계부' }, '취소하면 이름이 남는다');
});

test('새 폴더를 만든 뒤에 세션이 실패하면 창에 그 폴더가 남고, 만들지 못하면 이름 칸으로 간다', async t => {
  t.after(() => { delete globalThis.document; });
  const failed = await startWith({ typed: '', folder: '가계부', made: '/home/Quorum/가계부', roomError: '세션을 만들지 못했습니다.' });
  await failed.done;
  assert.deepEqual([failed.scope.used, failed.doc.getElementById('create-error').textContent], [['/home/Quorum/가계부'], '세션을 만들지 못했습니다.']);
  const cancelled = await startWith({ typed: '', folder: '가계부', folderError: '새 폴더를 만들지 않았습니다.' });
  await cancelled.done;
  assert.deepEqual([cancelled.scope.used, cancelled.doc.activeElement], [[], cancelled.doc.getElementById('create-form').elements.folder]);
  const worked = await startWith({ typed: '', saved: '', folder: '가계부', made: '/home/Quorum/가계부' });
  await worked.done;
  assert.deepEqual(worked.scope.used, []);
});

// 세션 설정 창에서 새 폴더를 고르고 저장한다. answers는 주소마다 서버가 하는 답이다.
function settingsForm({ room, answers }) {
  const doc = fakeDocument();
  globalThis.document = doc;
  const make = (tag, id, ...inside) => { const item = doc.element(tag, { id }); item.append(...inside); return item; };
  const field = name => { const label = doc.createElement('label'); label.append(doc.element('input', { name })); return label; };
  const actions = doc.element('div', { className: 'settings-actions' });
  actions.append(doc.element('button', { type: 'submit' }));
  doc.body.append(make('dialog', 'settings-dialog', make('form', 'settings-form', field('workspace'), field('folder'), make('section', 'settings-attach-confirm', make('button', 'settings-attach-save'), make('button', 'settings-attach-back')), actions)),
    ...['settings-path-hint', 'settings-error'].map(id => make('p', id)), make('button', 'settings-new-folder'));
  const $ = doc.getElementById, formBox = $('settings-form'), { workspace, folder } = formBox.elements;
  Object.defineProperty(formBox, 'elements', { value: Object.assign(formBox.querySelectorAll('input, button'), { workspace, folder }) });
  const sent = [];
  const scope = {
    $, document: doc, room, rooms: [room], studioPage: false, window: { quorumNativeClassic: true }, navigator: { platform: 'MacIntel' }, folderName, settingsPathNote: '첫 안내', settingsPayload: undefined,
    api: async (path, body) => { sent.push([path, body]); const answer = answers[path]?.(body); if (answer instanceof Error) throw answer; return answer; },
    route: id => '/api/rooms/' + id, confirmNativeAccess: () => true, takeRoom: () => true,
    FormData: class { constructor() { this.rows = Object.entries({ workspace, folder }).filter(([, input]) => !input.disabled).map(([name, input]) => [name, input.value]); } [Symbol.iterator]() { return this.rows.values(); } },
  };
  Object.assign(scope, { createFolderField, node: doc.node, planFolder: async name => ({ name }) });
  scope.settingsFolder = runPart('(' + body(app, 'const settingsFolder = ', ';\n').replace('const settingsFolder = ', '') + ')', scope);
  for (const name of ['showAttachConfirm', 'setSettingsFolder', 'resolveSessionFolder', 'saveSettingsForm']) {
    const head = (app.includes('async function ' + name) ? 'async ' : '') + 'function ' + name + '(';
    scope[name] = runPart(body(app, head) + '\n}', scope);
  }
  scope.attachableRoom = runPart('(' + body(app, 'const attachableRoom = ', ';\n').replace('const attachableRoom = ', '') + ')', scope);
  scope.settingsPathField = runPart('(' + body(app, 'const settingsPathField = ', ';\n').replace('const settingsPathField = ', '') + ')', scope);
  const handler = head => runPart(body(app, head + ' = ', '\n};').replace(head + ' = ', '(') + '\n})', scope);
  const submit = handler("$('settings-form').onsubmit"), confirm = handler("$('settings-attach-save').onclick");
  return { $, scope, sent, workspace, folder, submit: () => submit({ preventDefault() {}, currentTarget: formBox }), confirm: () => confirm({ currentTarget: $('settings-attach-save') }) };
}

test('폴더 없이 나눈 대화에 새 폴더를 붙인다: 세션이 바뀐다고 확인받은 뒤에 만들고, 붙이지 못하면 만든 폴더가 남는다', async t => {
  t.after(() => { delete globalThis.document; });
  const room = { id: 'r', name: '가계부 이야기', workspace: '', messages: [{}], tasks: [] };
  const choose = '/api/projects/choose', settings = '/api/rooms/r/settings', made = '/home/Quorum/가계부 이야기';
  let refused = Error('세션을 옮기지 못했습니다.');
  const { $, scope, sent, workspace, folder, submit, confirm } = settingsForm({ room, answers: { [choose]: ({ action }) => ({ workspace: action === 'create' ? made : workspace.value }), [settings]: () => refused || room } });
  scope.setSettingsFolder(true);
  await settle();
  assert.deepEqual([folder.value, $('settings-path-hint').textContent, workspace.closest('label').hidden, folder.closest('label').hidden], ['가계부 이야기', '~/Quorum/가계부 이야기 저장하면 이 폴더를 만듭니다.', true, false]);
  assert.deepEqual([$('settings-new-folder').textContent, $('settings-new-folder').className], ['있는 폴더 연결', ''], '저장해야 만들므로 지금 만드는 단추로 보이지 않고, 돌아가는 길을 보인다');
  assert.equal(folder.getAttribute('aria-describedby'), 'settings-path-hint', '생길 자리는 이름 칸의 설명이다');
  submit();
  assert.deepEqual([sent, $('settings-attach-confirm').hidden], [[], false], '확인하기 전에는 아무것도 만들지 않는다');
  confirm();
  await settle();
  assert.deepEqual(sent.splice(0).map(([path, payload]) => [path, payload.action || payload.workspace, payload.name || payload.confirmNewSessions, 'folder' in payload]), [[choose, 'create', '가계부 이야기', false], [settings, made, true, false]]);
  assert.deepEqual([workspace.value, folder.disabled, $('settings-error').textContent, $('settings-attach-confirm').hidden], [made, true, '세션을 옮기지 못했습니다.', true]);
  assert.equal($('settings-new-folder').textContent, '새 폴더 만들기');
  refused = null;
  submit();
  confirm();
  await settle();
  assert.deepEqual(sent.map(([path, payload]) => [path, payload.action || payload.confirmNewSessions]), [[choose, 'register'], [settings, true]], '다시 저장하면 만들어 둔 폴더를 쓴다');

  const cancelled = settingsForm({ room, answers: { [choose]: () => ({ cancelled: true }) } });
  cancelled.scope.setSettingsFolder(true);
  cancelled.folder.value = '용돈';
  cancelled.submit();
  cancelled.confirm();
  await settle();
  assert.deepEqual([cancelled.sent.length, cancelled.folder.value, cancelled.$('settings-error').textContent], [1, '용돈', '새 폴더를 만들지 않았습니다.'], '취소하면 이름이 남는다');
  assert.equal(document.activeElement, cancelled.folder);
  assert.match(app, /\$\('settings-new-folder-row'\)\.hidden = !settingsFolder \|\| Boolean\(room\.workspace\) \|\| fields\.workspace\.disabled;/, '폴더가 있는 세션과 만들 수 없는 화면에는 단추가 없다');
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
async function startWith({ stored = {}, typed, saved = typed, choose, folder, made, folderError, roomError }) {
  const doc = fakeDocument();
  globalThis.document = doc;
  const formBox = doc.element('form', { id: 'create-form' });
  formBox.append(...['workspace', 'folder', 'request', 'allowTests'].map(name => doc.element('input', { name })), doc.element('select', { name: 'coordinator' }), doc.element('button', { type: 'submit' }));
  doc.body.append(formBox, ...['create-tests', 'create-test-command', 'create-tests-allow', 'create-tests-skip', 'create-error', 'create-connection-action', 'create-connection-status', 'create-options-summary']
    .map(id => doc.element('button', { id })), Object.assign(doc.element('dialog', { id: 'create-dialog' }), { scrollTop: 386 }));
  const scope = {
    $: doc.getElementById, document: doc, testAnswers: new Map(Object.entries(stored)), testsChosen: false, agentIds: [], links: [], byId: () => undefined, people: { '': { name: '클로' } }, studioPage: false,
    statusText: (element, text) => { element.textContent = text; }, newSessionPayload: () => ({ workspace: typed, folder }), resolveSessionFolder: async () => { if (folderError) throw Error(folderError); return made; }, listNewSession() {},
    used: [], sidebarUi: { useCreatedFolder: path => scope.used.push(path) },
    api: async () => { if (roomError) throw Error(roomError); return { id: 'n', workspace: saved, nativeEditable: true }; }, findTestCommand: async () => 'npm test', allowed: [], allowTests: async created => { scope.allowed.push(created.workspace); }, startSession: async () => {},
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
