// 터미널이 실행 중임을 보이고, 멈출 수 있고, 적은 명령을 잃지 않는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { commandResult, createTerminalDrawerController, readableOutput } from '../public/terminal-drawer-ui.js';
import { fakeDocument } from './fixtures/dom.js';

const read = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');
const css = read('styles.css').replace(/\/\*[\s\S]*?\*\//g, '');
const rule = selector => css.match(new RegExp('(?:^|\\n)' + selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + ' \\{([^}]*)\\}'))?.[1] || '';
const tick = () => new Promise(resolve => setImmediate(resolve));

function memoryStorage(items = {}) {
  const store = new Map(Object.entries(items));
  return { getItem: key => store.get(key) ?? null, setItem: (key, value) => store.set(key, String(value)), store };
}

// answer(command)는 서버의 답입니다. 기본값은 시험이 finish()를 부를 때까지 끝나지 않는 명령입니다.
function terminal(t, { room = { id: 'r1', workspace: '/work/shop' }, answer, readOnly = false, testCommand = '', storage = memoryStorage() } = {}) {
  t.mock.timers.enable({ apis: ['setTimeout', 'setInterval', 'Date'] });
  const doc = fakeDocument();
  globalThis.document = doc;
  globalThis.sessionStorage = storage;
  t.after(() => { delete globalThis.sessionStorage; });
  const drawer = doc.element('section', { id: 'terminal-drawer', hidden: true });
  const presets = doc.element('div', { className: 'terminal-presets' });
  for (const [command, text] of [['git status -sb', 'git status'], ['git diff --stat', 'git diff --stat'], ['npm test', 'npm test']]) {
    const preset = doc.element('button', { className: 'terminal-preset-btn', dataset: { termCmd: command } });
    preset.textContent = text;
    presets.append(preset);
  }
  const form = doc.element('form', { id: 'terminal-form' });
  const input = doc.element('input', { id: 'terminal-input' });
  const submit = doc.element('button', { type: 'submit', className: 'terminal-run-btn' });
  form.append(input, submit);
  drawer.append(presets, doc.element('button', { id: 'terminal-clear' }), doc.element('button', { id: 'terminal-close' }), doc.element('div', { id: 'terminal-output' }), form);
  doc.body.append(drawer);
  const state = { room, readOnly, testCommand };
  const calls = [], attached = [], finished = [];
  let settle;
  const controller = createTerminalDrawerController({
    $: doc.getElementById, node: doc.node, button: doc.button,
    route: id => '/api/rooms/' + id,
    api: (path, body) => {
      calls.push([path, body]);
      if (!path.endsWith('/terminal')) return Promise.resolve({});
      if (answer) return Promise.resolve().then(() => answer(body.command));
      return new Promise((resolve, reject) => { settle = { resolve, reject }; });
    },
    getRoom: () => state.room,
    isReadOnly: () => state.readOnly,
    getTestCommand: async () => state.testCommand,
    canType: () => true,
    onAttachOutput: value => attached.push(value),
    onToggleState() {},
    onFinished: id => finished.push(id),
  });
  const output = doc.getElementById('terminal-output');
  const rows = () => output.querySelectorAll('.terminal-entry');
  return {
    doc, state, controller, input, output, calls, attached, finished, drawer, form, rows, storage,
    note: () => drawer.querySelector('.terminal-note'),
    status: () => drawer.querySelector('[role="status"]').textContent,
    type(text) { input.value = text; form.dispatch('submit'); },
    press: key => input.dispatch('keydown', { key }),
    preset: text => presets.children.find(item => item.textContent === text),
    // 확인 창에 답한 뒤의 첫 타이머입니다.
    begin() { t.mock.timers.tick(1); },
    wait(ms) { t.mock.timers.tick(ms); },
    async finish(result) { settle.resolve(result); await tick(); await tick(); },
    async refuse(error) { settle.reject(error); await tick(); await tick(); },
  };
}
const done = (command, more = {}) => ({ command, exitCode: 0, timedOut: false, durationMs: 1234, stdout: '', stderr: '', ...more });

test('명령이 도는 동안 상태·걸린 시간·지금까지의 출력을 보이고, 끝나면 같은 줄이 결과로 바뀐다', async t => {
  const view = terminal(t);
  view.controller.open();
  view.type('npm run build');
  view.begin();
  assert.equal(view.controller.isRunning(), true);
  assert.equal(view.input.value, '', '다음 명령을 바로 적을 수 있다');
  const [row] = view.rows();
  assert.match(row.textContent, /\$ npm run build.*진행 중/);
  view.wait(3000);
  assert.match(row.textContent, /진행 중 · 3초/);
  view.controller.applyJobs([{ id: 'job-1', command: 'npm run build', status: 'running', logsTail: ['vite v5', 'transforming (120)'] }]);
  assert.match(row.textContent, /vite v5\ntransforming \(120\)/);
  await view.finish(done('npm run build', { stdout: 'built in 1s\n' }));
  assert.equal(view.rows()[0], row, '읽던 줄이 사라지지 않는다');
  assert.match(row.textContent, /완료 · 1\.2초/);
  assert.match(row.textContent, /built in 1s/);
  assert.equal(view.controller.isRunning(), false);
  assert.match(view.status(), /npm run build.*완료/, '화면 읽기 프로그램에는 끝난 것을 한 번만 알린다');
  assert.deepEqual(view.finished, ['r1'], '끝나면 Git 숫자를 다시 읽는다');
});

test('서버가 실행 목록에 올린 명령은 멈출 수 있고, 두 번 누르지 못한다', async t => {
  const view = terminal(t);
  view.controller.open();
  view.type('sleep 20');
  view.begin();
  const stop = () => view.rows()[0].querySelector('.terminal-stop-btn');
  assert.equal(stop().hidden, true, '서버가 명령을 알려 주기 전에는 멈출 방법이 없다');
  view.controller.applyJobs([{ id: 'other', command: 'npm run dev', status: 'running', logsTail: [] }, { id: 'job-7', command: 'sleep 20', status: 'running', logsTail: [] }]);
  assert.equal(stop().hidden, false);
  stop().click();
  assert.deepEqual(view.calls.at(-1), ['/api/rooms/r1/daemons/stop', { id: 'job-7' }]);
  assert.equal(stop().disabled, true);
  assert.match(view.rows()[0].textContent, /멈추는 중/);
  await view.finish(done('sleep 20', { exitCode: 130, durationMs: 2800 }));
  assert.match(view.rows()[0].textContent, /중단함 · 2\.8초/);
  assert.equal(view.rows()[0].querySelector('.terminal-stop-btn'), null);
});

test('먼저 떠 있던 같은 이름의 서버를 터미널 명령으로 착각해 멈추지 않는다', t => {
  const view = terminal(t);
  view.controller.open();
  const server = { id: 'agent-server', command: 'npm run dev', status: 'running', logsTail: ['ready'] };
  view.controller.applyJobs([server]);
  view.type('npm run dev');
  view.begin();
  view.controller.applyJobs([server]);
  assert.equal(view.rows()[0].querySelector('.terminal-stop-btn').hidden, true);
});

test('결과는 세션 상태와 같은 낱말과 초로 적는다', () => {
  assert.deepEqual(commandResult(done('x')), { key: 'done', text: '완료 · 1.2초' });
  assert.deepEqual(commandResult(done('x', { durationMs: 9 })), { key: 'done', text: '완료' });
  assert.deepEqual(commandResult(done('x', { durationMs: 61000 })), { key: 'done', text: '완료 · 61초' });
  assert.deepEqual(commandResult(done('x', { exitCode: 2 })), { key: 'failed', text: '실패 · 종료 코드 2 · 1.2초' });
  assert.deepEqual(commandResult(done('x', { exitCode: 130 })), { key: 'stopped', text: '중단함 · 1.2초' });
  assert.deepEqual(commandResult(done('x', { exitCode: 124, timedOut: true, durationMs: 30012 })), { key: 'stopped', text: '중단함 · 제한 시간 30초를 넘김' });
});

test('서버가 받지 않은 명령은 실패한 명령으로 남기지 않고, 까닭을 보이며 적은 글을 되돌린다', async t => {
  const view = terminal(t);
  view.controller.open();
  view.type('npm test');
  view.begin();
  await view.refuse(Object.assign(Error('다른 작업이 진행 중입니다.'), { status: 409, code: 'BUSY' }));
  assert.equal(view.rows().length, 0);
  assert.equal(view.note().textContent, '다른 작업이 진행 중입니다.');
  assert.equal(view.input.value, 'npm test');
  view.type('git log');
  assert.equal(view.note().hidden, true, '다음 명령을 보내면 지난 까닭은 지운다');
});

test('확인 창에서 취소하면 아무 일도 없었던 것이다', async t => {
  const view = terminal(t, { answer: () => { throw Object.assign(Error('명령 실행을 취소했습니다.'), { code: 'CANCELLED' }); } });
  view.controller.open();
  view.type('rm -r build');
  await tick(); await tick();
  view.begin();
  assert.equal(view.rows().length, 0);
  assert.equal(view.note().hidden, true);
  assert.equal(view.input.value, 'rm -r build', '고쳐서 다시 보낼 수 있다');
  assert.deepEqual(view.finished, []);
  assert.match(read('api-client.js'), /Error\('명령 실행을 취소했습니다\.'\), \{ code: 'CANCELLED' \}/);
});

test('앞 명령이 도는 동안 보낸 명령은 지우지 않고 까닭을 알린다', t => {
  const view = terminal(t);
  view.controller.open();
  view.type('npm test');
  view.begin();
  view.type('git status');
  assert.equal(view.calls.length, 1);
  assert.equal(view.input.value, 'git status');
  assert.match(view.note().textContent, /끝난 뒤/);
});

test('답을 받기 전에 연결이 끊긴 명령은 실행됐을 수 있으므로 지우지 않는다', async t => {
  const view = terminal(t);
  view.controller.open();
  view.type('npm publish');
  view.begin();
  await view.refuse(TypeError('Failed to fetch'));
  assert.match(view.rows()[0].textContent, /끊김.*실행됐을 수 있습니다/);
  assert.equal(view.input.value, '');
  assert.equal(view.controller.isRunning(), false);
});

// 호스트는 명령이 띄운 프로그램이 모두 끝났는지 확인하지 못하면 결과 대신 CLEANUP으로 답한다.
for (const [stopped, word] of [[true, /중단함/], [false, /끊김/]]) {
  test((stopped ? '중단한' : '스스로 끝난') + ' 명령의 끝을 확인하지 못해도 거절된 것이 아니므로 줄과 출력을 남긴다', async t => {
    const view = terminal(t);
    view.controller.open();
    view.type('npm run dev');
    view.begin();
    view.controller.applyJobs([{ id: 'j1', command: 'npm run dev', status: 'running', logsTail: ['http://localhost:3000'] }]);
    if (stopped) view.rows()[0].querySelector('.terminal-stop-btn').dispatch('click');
    await view.refuse(Object.assign(Error('CLEANUP'), { status: 400, code: 'CLEANUP' }));
    const row = view.rows()[0];
    assert.ok(row, '실행한 명령의 줄이 남는다');
    assert.match(row.querySelector('.terminal-entry-state').textContent, word);
    assert.equal(row.querySelector('.terminal-entry-body').textContent, 'http://localhost:3000', '지금까지의 출력을 지우지 않는다');
    assert.match(row.querySelector('.terminal-entry-note').textContent, /확인하지 못했습니다/, '무엇을 모르는지 출력과 따로 말한다');
    assert.match(view.status(), /npm run dev .*확인하지 못했습니다/, '화면 읽기 프로그램에도 알린다');
    assert.doesNotMatch(view.drawer.textContent, /CLEANUP/);
    assert.equal(view.input.value, '', '다시 실행하라는 뜻으로 명령을 돌려놓지 않는다');
    assert.equal(row.querySelector('.terminal-stop-btn'), null);
    assert.deepEqual(view.finished, ['r1'], '파일이 바뀌었을 수 있으므로 Git 수를 다시 읽는다');
  });
}

test('cd만 적으면 실행하지 않고, 이어서 할 명령을 같은 줄에 적게 한다', t => {
  const view = terminal(t);
  view.controller.open();
  view.type('cd packages/web');
  assert.equal(view.calls.length, 0);
  assert.equal(view.input.value, 'cd packages/web && ');
  assert.match(view.note().textContent, /프로젝트 폴더에서 시작/);
  view.type('cd packages/web && npm test');
  assert.equal(view.calls.length, 1);
});

test('적은 명령은 새로고침한 뒤에도 위쪽 화살표로 불러오고, 적던 글은 아래쪽 화살표로 돌아온다', async t => {
  const storage = memoryStorage();
  const view = terminal(t, { storage, answer: command => done(command) });
  view.controller.open();
  for (const command of ['git log', 'npm test', 'npm test']) { view.type(command); view.begin(); await tick(); await tick(); }
  assert.deepEqual(JSON.parse(storage.getItem('quorum:terminal-history')), ['git log', 'npm test'], '같은 명령은 한 번만');
  t.mock.timers.reset();
  const again = terminal(t, { storage });
  again.controller.open();
  again.input.value = 'git comm';
  again.press('ArrowUp');
  assert.equal(again.input.value, 'npm test');
  again.press('ArrowUp');
  again.press('ArrowUp');
  assert.equal(again.input.value, 'git log');
  again.press('ArrowDown');
  again.press('ArrowDown');
  assert.equal(again.input.value, 'git comm');
});

test('적어 둔 명령 목록이 깨졌거나 저장할 수 없어도 터미널은 열린다', t => {
  assert.doesNotThrow(() => terminal(t, { storage: memoryStorage({ 'quorum:terminal-history': '{' }) }).controller.open());
  t.mock.timers.reset();
  const full = { getItem: () => null, setItem() { throw Error('quota'); } };
  const view = terminal(t, { storage: full });
  view.controller.open();
  assert.doesNotThrow(() => view.type('git log'));
});

test('실행 중인 명령은 세션마다 따로이고, 다른 세션에서 끝나도 돌아오면 결과가 있다', async t => {
  const view = terminal(t);
  view.controller.open();
  view.type('npm test');
  view.begin();
  view.state.room = { id: 'r2', workspace: '/work/api' };
  view.controller.sync();
  assert.equal(view.controller.isRunning(), false, '다른 세션의 점은 켜지 않는다');
  assert.equal(view.rows().length, 0);
  view.input.value = '이 세션에서 적던 글';
  await view.finish(done('npm test'));
  assert.equal(view.input.value, '이 세션에서 적던 글');
  view.state.room = { id: 'r1', workspace: '/work/shop' };
  view.controller.sync();
  assert.match(view.rows()[0].textContent, /완료/);
});

test('화면이 다시 그려져도 같은 줄을 써서 고른 글자와 스크롤을 지킨다', async t => {
  const view = terminal(t, { answer: command => done(command, { stdout: '한 줄' }) });
  view.controller.open();
  view.type('ls');
  view.begin(); await tick(); await tick();
  const before = view.rows()[0];
  let replaced = 0;
  const replace = view.output.replaceChildren.bind(view.output);
  view.output.replaceChildren = (...rows) => { replaced += 1; replace(...rows); };
  view.controller.sync();
  view.controller.sync();
  assert.equal(replaced, 0);
  assert.equal(view.rows()[0], before);
});

test('자주 쓰는 명령은 적던 글을 덮어쓰지 않고, 테스트 단추는 이 프로젝트의 명령을 실행한다', async t => {
  const view = terminal(t, { testCommand: 'cargo test', answer: command => done(command) });
  assert.equal(view.preset('npm test').hidden, true, '무엇을 실행할지 알기 전에는 보이지 않는다');
  view.controller.open();
  await tick();
  view.input.value = 'git comm';
  view.preset('cargo test').click();
  assert.equal(view.calls.at(-1)[1].command, 'cargo test');
  view.begin(); await tick(); await tick();
  assert.equal(view.input.value, 'git comm');
  view.state.room = { id: 'r2', workspace: '/work/docs' };
  view.state.testCommand = '';
  view.controller.sync();
  await tick();
  assert.equal(view.preset('cargo test').hidden, true, '테스트가 없는 프로젝트에는 두지 않는다');
});

test('첨부는 명령과 결과를 함께 넘기고, 지우기는 지울 것이 있을 때만 보인다', async t => {
  const view = terminal(t, { answer: command => done(command, { exitCode: 1, stdout: 'a\n', stderr: 'b\n' }) });
  view.controller.open();
  const clear = view.doc.getElementById('terminal-clear');
  assert.equal(clear.hidden, true);
  view.type('npm test');
  view.begin(); await tick(); await tick();
  assert.equal(clear.hidden, false);
  view.rows()[0].querySelector('.terminal-attach-btn').click();
  assert.deepEqual(view.attached, [{ command: 'npm test', exitCode: 1, output: 'a\nb' }]);
  clear.click();
  assert.equal(view.rows().length, 0);
  assert.equal(clear.hidden, true);
});

test('출력에서 색상 코드와 글자 방향을 바꾸는 문자를 지우고, 고쳐 쓴 줄은 마지막 것만 보인다', () => {
  assert.equal(readableOutput('\u001b[31m빨강\u001b[0m 끝'), '빨강 끝');
  assert.equal(readableOutput('10%\r50%\r100%\n완료\r\n'), '100%\n완료');
  assert.equal(readableOutput('a\u202eb\u0007'), 'ab');
  assert.equal(readableOutput('\n src/cart.js | 3 ++-\n'), ' src/cart.js | 3 ++-', '첫 줄의 들여쓰기는 남긴다');
  assert.equal(readableOutput('가'.repeat(9000)), '… 앞부분 생략\n' + '가'.repeat(8000), '자른 것을 숨기지 않는다');
});

test('읽기 전용 프로젝트에서는 입력칸 대신 까닭과 편집을 허용하는 방법을 보인다', t => {
  const view = terminal(t, { readOnly: true });
  view.controller.open();
  assert.equal(view.form.hidden, true);
  assert.equal(view.drawer.querySelector('.terminal-presets').hidden, true);
  assert.match(view.output.textContent, /읽기 전용/);
  assert.equal(view.output.querySelector('[popovertarget="project-access"]').textContent, '편집 허용 방법');
  view.controller.runCommand('ls');
  assert.equal(view.calls.length, 0);
  view.state.readOnly = false;
  view.controller.sync();
  assert.equal(view.form.hidden, false);
  assert.match(view.output.textContent, /shop 폴더/);
  assert.doesNotMatch(view.output.textContent, /\/work\/shop/, '긴 경로 대신 프로젝트 이름');
});

test('터미널 띠는 한 줄이고, 단추가 넘치면 단추만 옆으로 넘긴다', () => {
  assert.doesNotMatch(rule('.terminal-header'), /wrap/);
  assert.match(rule('.terminal-title'), /flex: none;[^}]*white-space: nowrap;/);
  assert.match(rule('.terminal-presets'), /flex: 1 1 auto;[^}]*min-width: 0;[^}]*overflow-x: auto;/);
  assert.match(rule('.terminal-drawer'), /height: clamp\(/, '출력이 늘어도 채팅이 밀리지 않는다');
  assert.doesNotMatch(rule('.terminal-entry'), /border|background/, '출력에는 상자를 두지 않는다');
});

test('앱은 실행 목록을 터미널에 넘기고, 실행 중이면 ⋯ 단추에 표시한다', () => {
  const app = read('app.js');
  assert.match(app, /addEventListener\('room-daemons'[\s\S]{0,320}terminalUi\.applyJobs\(daemons\)/);
  const sync = app.slice(app.indexOf('function syncTerminalToggle('), app.indexOf('\n}', app.indexOf('function syncTerminalToggle(')));
  assert.match(sync, /classList\.toggle\('is-running', busy\)/);
  assert.match(sync, /header-more-trigger/, '눈으로 보지 않아도 ⋯ 단추에서 알 수 있다');
});
