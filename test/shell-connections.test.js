// 설정의 연결(MCP), 결제일, 원격 기기: 고칠 칸을 저장하기 전에 알리고, 모르는 것을 없다고 하지 않으며, 누르지 않은 것을 Mac에 묻지 않는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { renderBillingBox } from '../public/billing-ui.js';
import { t as text } from '../public/i18n.js';
import { createMcpController, serverProblem } from '../public/mcp-ui.js';
import { createRemoteController } from '../public/remote-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const tick = () => new Promise(resolve => setImmediate(resolve));
const server = { name: 'context7', transport: 'stdio', command: '/opt/homebrew/bin/npx', url: '' };
const problem = (change, native = true) => serverProblem({ ...server, ...change }, native);

test('이름, 실행 파일, 주소 가운데 고칠 칸 하나와 이유를 알려 준다', () => {
  assert.equal(problem({}), null);
  for (const name of ['', '깃허브', '7context', 'my server']) assert.equal(problem({ name })[0], 'mcp-name', name);
  for (const command of ['', 'npx', 'npx -y @upstash/context7-mcp', '~/bin/tool']) assert.equal(problem({ command })[0], 'mcp-command', command);
  assert.match(problem({ command: 'npx' })[1], /절대 경로.*which npx/u);
  assert.equal(problem({ transport: 'http', url: 'mcp.example.com/mcp' })[0], 'mcp-url');
  assert.equal(problem({ transport: 'http', command: '', url: 'https://mcp.example.com/mcp' }), null);
});

test('PATH에서 찾는 서버에서는 npx만 적어도 되고, 옵션까지 적으면 인자 칸을 알려 준다', () => {
  assert.equal(problem({ command: 'npx' }, false), null);
  assert.match(problem({ command: 'npx -y @upstash/context7-mcp' }, false)[1], /옵션은 인자 칸/u);
  assert.equal(problem({ command: '' }, false)[0], 'mcp-command');
});

test('명령이나 주소를 바꾸면 저장해 둔 비밀 값을 보내지 않고, 다시 입력할 이름을 알려 준다', () => {
  const hidden = '••••••••';
  const stored = { ...server, key: 'k1', args: ['-y', '@upstash/context7-mcp'], env: { TOKEN: hidden, REGION: 'kr' } };
  const edited = (change, native = true, before = stored) => serverProblem({ ...before, ...change }, native, before);
  assert.equal(edited({ env: { TOKEN: hidden, REGION: 'us' } }), null, '명령이 그대로면 저장해 둔 값을 계속 쓴다');
  for (const change of [{ args: ['-y', 'other'] }, { command: '/usr/local/bin/npx' }]) {
    assert.equal(edited(change)[0], 'mcp-env');
    assert.match(edited(change)[1], /TOKEN 값을 다시 입력하세요/u);
    assert.doesNotMatch(edited(change)[1], /REGION|•/u);
  }
  assert.equal(edited({ args: [], env: { TOKEN: 'new' } }), null, '다시 입력하면 저장한다');
  assert.equal(edited({}, true, { ...stored, changed: true })[0], 'mcp-env', '실행 파일이 바뀐 뒤에도 다시 입력해야 한다');
  const remote = { name: 'docs', key: 'k2', transport: 'http', url: 'https://a.example/mcp', headers: { Authorization: hidden } };
  assert.equal(edited({ url: 'https://b.example/mcp' }, true, remote)[0], 'mcp-headers');
  assert.equal(edited({}, true, remote), null);
  assert.equal(edited({ args: [] }, false), null, '저장해 둔 값을 새 명령에도 쓰는 서버에서는 막지 않는다');
});

function form(t, answer = () => ({ servers: [] })) {
  const doc = fakeDocument(), asked = [], calls = [];
  globalThis.document = doc;
  globalThis.window = { quorumNativeClassic: true, confirm: text => { asked.push(text); return true; } };
  t.after(() => { delete globalThis.document; delete globalThis.window; });
  const dialog = doc.element('dialog'), pane = doc.element('section', { id: 'mcp-dialog' }), stdio = doc.element('div', { id: 'mcp-stdio-fields' });
  dialog.append(pane);
  const box = doc.element('form', { id: 'mcp-server-form' });
  const inputs = ids => ids.map(id => { const input = doc.element('input', { id, name: id }); return input; });
  stdio.append(...inputs(['mcp-command', 'mcp-args', 'mcp-env']), doc.element('p', { className: 'field-hint' }));
  box.append(...inputs(['mcp-name', 'mcp-transport', 'mcp-url', 'mcp-headers']), stdio);
  pane.append(doc.element('h3', { id: 'mcp-dialog-title' }), doc.element('p'), doc.element('span', { id: 'mcp-sidebar-badge' }), doc.element('p', { id: 'mcp-status' }), doc.element('p', { id: 'mcp-error' }),
    doc.element('section', { id: 'mcp-discover-section', hidden: true }), doc.element('button', { id: 'mcp-save-btn' }), box,
    doc.element('ul', { id: 'mcp-server-list' }), doc.element('p', { id: 'mcp-server-empty' }), doc.element('span', { id: 'mcp-server-count' }));
  doc.body.append(dialog);
  const mcp = createMcpController({
    $: doc.getElementById, node: doc.node, button: doc.button, openModal() {}, togglePanel() {}, getRoom: () => null,
    statusText: (item, text) => { item.textContent = text; },
    async api(path, body) { calls.push([path, body]); return answer(); },
  });
  const save = async values => {
    for (const [id, value] of Object.entries({ 'mcp-name': 'context7', 'mcp-transport': 'stdio', 'mcp-args': '', 'mcp-env': '', ...values })) doc.getElementById(id).value = value;
    box.dispatch('submit');
    await tick();
  };
  return { save, asked, calls, mcp, dialog: pane, $: doc.getElementById };
}

test('저장할 수 없는 값이면 확인 창을 띄우지 않고 그 칸에 이유를 붙이며, 고치면 이유가 사라진다', async t => {
  const page = form(t);
  await page.save({ 'mcp-command': 'npx' });
  const field = page.$('mcp-command');
  assert.match(field.validationMessage, /절대 경로/u);
  assert.deepEqual([page.asked, page.calls], [[], []]);
  field.dispatch('input');
  assert.equal(field.validationMessage, '');
  await page.save({ 'mcp-command': '/opt/homebrew/bin/npx' });
  assert.equal(page.asked.length, 1);
  assert.equal(page.calls[0][1].command, '/opt/homebrew/bin/npx');
});

test('저장하지 못한 수정은 앞에서 한 일의 결과를 지우고, 무엇을 다시 입력할지 그 칸에 적는다', async t => {
  const saved = { name: 'context7', key: 'k1', transport: 'stdio', command: '/opt/homebrew/bin/npx', args: ['-y', 'context7'], env: { TOKEN: '••••••••' }, enabled: true };
  const page = form(t, () => ({ servers: [saved] }));
  await page.mcp.refreshMcp();
  page.$('mcp-server-list').querySelectorAll('button').find(item => item.textContent === '수정').click();
  page.$('mcp-status').textContent = '‘docs’ MCP를 추가했습니다.';
  page.calls.length = 0;
  await page.save({ 'mcp-command': saved.command, 'mcp-args': '-y context7 --verbose', 'mcp-env': 'TOKEN=••••••••' });
  assert.match(page.$('mcp-env').validationMessage, /TOKEN 값을 다시 입력하세요/u);
  assert.equal(page.$('mcp-status').textContent, '');
  assert.deepEqual([page.asked, page.calls], [[], []]);
  await page.save({ 'mcp-command': saved.command, 'mcp-args': '-y context7 --verbose', 'mcp-env': 'TOKEN=새 값' });
  assert.deepEqual(page.calls[0][1].env, { TOKEN: '새 값' });
  assert.equal(page.calls[0][1].key, 'k1');
});

test('서버가 코드만 보내며 거절해도 무엇을 확인할지 말로 보인다', async t => {
  const page = form(t, () => { throw Object.assign(Error('CUSTOM_INPUT'), { code: 'CUSTOM_INPUT', status: 400 }); });
  await page.save({ 'mcp-command': '/bin/sh' });
  assert.match(page.$('mcp-error').textContent, /등록할 수 없습니다\..*셸/u);
  assert.doesNotMatch(page.$('mcp-error').textContent, /CUSTOM_/);
});

test('목록을 읽지 못했으면 등록한 MCP가 없다고 말하지 않는다', async t => {
  let answer = () => { throw Error('Mac과 연결이 끊겼습니다.'); };
  const page = form(t, () => answer());
  page.dialog.open = true;
  await page.mcp.refreshMcp();
  assert.equal(page.$('mcp-error').textContent, 'Mac과 연결이 끊겼습니다.');
  assert.equal(page.$('mcp-server-empty').hidden, true);
  assert.equal(page.$('mcp-server-count').hidden, true, '모르는 개수를 0으로 적지 않는다');
  answer = () => ({ servers: [] });
  await page.mcp.refreshMcp();
  assert.equal(page.$('mcp-server-empty').hidden, false);
  assert.equal(page.$('mcp-server-count').hidden, false);
});

test('원격 상태를 읽지 못했으면 연결된 기기가 없다고 말하지 않는다', async t => {
  const doc = fakeDocument(), html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  globalThis.document = doc;
  globalThis.window = {};
  t.after(() => { delete globalThis.document; delete globalThis.window; });
  const dialog = doc.element('dialog', { id: 'remote' });
  doc.body.append(dialog);
  // 처음 상태는 index.html이 정합니다.
  const $ = id => {
    if (!doc.getElementById(id)) {
      const [tag = ''] = html.match(new RegExp('<\\w+ [^>]*id="' + id + '"[^>]*>')) || [];
      dialog.append(doc.element('div', { id, hidden: / hidden[ >]/.test(tag) }));
    }
    return doc.getElementById(id);
  };
  let answer = () => { throw Error('Mac과 연결이 끊겼습니다.'); };
  const { refreshRemote } = createRemoteController({
    $, node: doc.node, button: doc.button, openModal() {}, togglePanel() {}, runDate: String, copyText() {}, getRoom: () => null,
    statusText: (item, text) => { item.textContent = text; }, api: async () => answer(),
  });
  await refreshRemote();
  assert.equal($('remote-error').textContent, 'Mac과 연결이 끊겼습니다.');
  assert.deepEqual([$('remote-devices-empty').hidden, $('remote-device-count').hidden], [true, true]);
  assert.equal($('remote-status-badge').textContent, '확인하지 못함');
  answer = () => ({ enabled: false, devices: [] });
  await refreshRemote();
  assert.deepEqual([$('remote-devices-empty').hidden, $('remote-device-count').hidden], [false, false]);
  assert.equal($('remote-status-badge').textContent, '꺼짐');
});

test('결제일 양식의 칸은 저마다 이름이 있고, 날짜 칸의 이름은 고른 방식을 따른다', t => {
  const doc = fakeDocument();
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  const box = renderBillingBox({ id: 'claude', link: {}, billingState: {}, editing: true, t: (key, vars) => text(key, vars, 'ko'), node: doc.node, button: doc.button });
  const names = () => box.querySelectorAll('select, input').map(field => field.getAttribute('aria-label'));
  assert.deepEqual(names(), ['결제일 종류', '매월 결제일', '메모']);
  const kind = box.querySelector('select');
  kind.value = 'date';
  kind.dispatch('change');
  assert.deepEqual(names(), ['결제일 종류', '만료 날짜', '메모']);
  assert.equal(box.querySelector('.billing-pill').textContent, '구독 · 결제일: 설정 안 함');
});

// 원격 기기에서는 지침과 메모를 읽을 때마다 Mac에 허용을 묻는 창이 뜨고, 창이 떠 있는 동안 다른 요청은 거절된다.
test('원격 기기에서는 누르지 않은 지침 · 메모를 스스로 읽지 않는다', async () => {
  const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
  const start = app.indexOf('async function fetchRoomMemory(');
  const source = app.slice(start, app.indexOf('\n}\n', start) + 2);
  for (const [studioPage, asked] of [[true, []], [false, ['/api/rooms/r1/memory']]]) {
    const calls = [];
    const scope = { studioPage, room: { id: 'r1' }, route: id => '/api/rooms/' + id, api: async path => { calls.push(path); return {}; } };
    await runPart(source, scope)('r1');
    assert.deepEqual(calls, asked);
  }
});

test('MCP 승인 카드의 모양은 요청 카드 규칙이 뒤에 와도 바뀌지 않는다', () => {
  // 순서로만 이기는 규칙이면, 요청 카드의 줄바꿈이 서버 목록과 단추를 카드 밖으로 밀어 승인도 거절도 할 수 없게 됩니다.
  const own = selector => css.match(new RegExp('^' + selector.replaceAll('.', '\\.') + ' \\{([^}]*)\\}', 'mu'))?.[1] || '';
  assert.match(own('.mcp-permissions.project-mcp-approval'), /display: flex; flex-direction: column;.*overflow: hidden/);
  assert.match(own('.mcp-permission.project-mcp-card'), /flex-direction: column; flex-wrap: nowrap; align-items: stretch;.*min-height: 0; padding: 0;/);
});
