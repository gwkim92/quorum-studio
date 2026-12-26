// 화면 갱신: 어떤 내용이 화면을 바꾸고, 무엇이 바꾸지 않으며, 한 부분의 오류가 어디까지 번지는지 실제 함수를 떼어 확인한다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import * as diagnostics from '../public/diagnostics-ui.js';
import { installDom, node } from './fixtures/mini-dom.js';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const part = (from, to) => {
  const start = app.indexOf(from);
  const end = app.indexOf(to, start);
  assert.ok(start >= 0 && end > start, from);
  return app.slice(start, end);
};
const plain = value => JSON.parse(JSON.stringify(value));
const later = () => { let done; return { promise: new Promise(resolve => { done = resolve; }), done: value => done(value) }; };

function screen(source, extra = {}) {
  const context = { studioPage: false, room: { id: 'r', version: 1 }, stream: { readyState: 1 }, EventSource: { OPEN: 1 }, route: (id = context.room.id) => '/api/rooms/' + id, renders: 0, render() { context.renders++; }, ...extra };
  runInNewContext(source, context);
  return context;
}
const replies = () => part('const askedWith =', '// 답으로 받은 내용 끝');

// code-9: 답을 기다리는 동안 연결이 새 내용을 보냈는데, 늦게 온 답이 옛 내용으로 되돌렸습니다.
test('기다리는 동안 연결이 더 새 내용을 보냈으면 늦게 온 답은 화면을 되돌리지 않는다', async () => {
  const wait = later();
  const view = screen(replies() + part('async function saveRoomSettings(', '\n// ') + '\nObject.assign(globalThis, { saveRoomSettings });',
    { sendRequest: () => wait.promise, confirmNativeAccess: () => true, sending: false, composerError: '', renderComposer() {}, renderMembers() {} });
  const saving = view.saveRoomSettings({ name: '새 이름' });
  view.room = { id: 'r', version: 3 };
  wait.done({ id: 'r', version: 2 });
  assert.equal((await saving).ok, true);
  assert.equal(view.room.version, 3);
});

test('답은 연결이 끊겼거나 그사이 바뀐 것이 없을 때만 쓰고, 다른 세션으로 옮겼으면 버린다', async () => {
  const view = screen(replies() + '\nObject.assign(globalThis, { api, takeRoom });', { sendRequest: async (_path, body) => body });
  assert.equal(view.takeRoom(await view.api('/x', { id: 'r', version: 2 })), true);
  assert.equal(view.room.version, 2);
  const nested = await view.api('/x', { room: { id: 'r', version: 3 } });
  assert.equal(view.takeRoom(nested.room), true, '답 안에 담긴 세션도 같다');
  assert.equal(view.room.version, 3);

  const late = await view.api('/x', { id: 'r', version: 4 });
  view.room = { id: 'r', version: 5 };
  assert.equal(view.takeRoom(late), true, '낡았어도 요청은 성공한 것이다');
  assert.equal(view.room.version, 5);
  view.stream.readyState = 0;
  view.takeRoom(late);
  assert.equal(view.room.version, 4, '연결이 끊긴 동안에는 답이 가장 새 내용이다');

  view.stream = undefined;
  const other = await view.api('/x', { id: 'r', version: 9 });
  view.room = { id: 'other', version: 1 };
  assert.equal(view.takeRoom(other), false);
  assert.equal(view.takeRoom(undefined), false);
  assert.deepEqual(plain(view.room), { id: 'other', version: 1 });
});

test('세션 내용을 바꾸는 곳은 답(takeRoom)과 연결, 세션 열기뿐이다', () => {
  const writes = [...app.matchAll(/(?<![.\w'])room = ([^=;]+);/gu)].map(match => match[1].trim());
  assert.deepEqual(writes.sort(), ['JSON.parse(event.data)', 'next', 'null', 'selected']);
});

// code-11: /memory가 실패하면 화면을 그릴 때마다 다시 물었습니다.
test('세션의 지침은 한 번만 읽고, 실패했으면 30초 뒤에 다시 읽는다', async () => {
  const asked = [];
  let now = 1_000_000;
  let answer = async () => { throw Error('503'); };
  const view = screen('let roomMemory = null; let memoryRoomId = "";' + part('const memoryRetryMs =', 'async function compactCurrentRoom()') + '\nObject.assign(globalThis, { ensureRoomMemory });',
    { Date: { now: () => now }, api: async path => { asked.push(path); return answer(); }, renderDirectWorkDraft() {}, renderMembers() {} });
  const settle = () => new Promise(resolve => setImmediate(resolve));
  const drawn = async times => { for (let i = 0; i < times; i++) { view.ensureRoomMemory(); await settle(); } return asked.length; };
  assert.equal(await drawn(10), 1);
  now += 29_000;
  assert.equal(await drawn(3), 1);
  now += 2_000;
  const slow = later();
  answer = () => slow.promise;
  assert.equal(await drawn(3), 2, '답을 기다리는 동안에는 다시 묻지 않는다');
  now += 60_000;
  assert.equal(await drawn(3), 2);
  slow.done({ files: [] });
  assert.equal(await drawn(3), 2, '읽었으면 끝');

  answer = async () => ({ files: [] });
  view.room = { id: 'other' };
  assert.equal(await drawn(2), 3, '다른 세션은 바로 읽는다');
  view.room = { id: 'r' };
  assert.equal(await drawn(2), 4, '돌아온 세션도 바로 읽는다');
});

// 원격 기기에서 읽으면 그때마다 Mac에 허용을 묻는 창이 뜹니다.
test('원격 기기에서는 아무도 누르지 않은 지침을 읽지 않는다', () => {
  const asked = [];
  const view = screen('let roomMemory = null; let memoryRoomId = "";' + part('const memoryRetryMs =', 'async function compactCurrentRoom()') + '\nObject.assign(globalThis, { ensureRoomMemory });',
    { studioPage: true, Date, api: async path => { asked.push(path); return { files: [] }; }, renderDirectWorkDraft() {}, renderMembers() {} });
  view.ensureRoomMemory();
  assert.deepEqual(asked, []);
});

// code-5, code-10: 기록 하나가 잘못되면 그 뒤의 화면이 모두 멈추고 아무 말도 없었습니다.
test('한 부분을 그리지 못해도 나머지는 그리고, 같은 오류는 한 번만 알린다', t => {
  installDom(t);
  const toasts = [];
  const view = screen(part('// 화면을 부분마다 따로 그립니다.', '// 화면 오류 끝') + '\nObject.assign(globalThis, { draw });',
    { ...diagnostics, console: { error() {} }, toastWaiting: '', showAppToast: toast => toasts.push(toast), window: { addEventListener() {} }, location: { reload() {} } });
  let composer = 0;
  const broken = () => { throw TypeError('Cannot read "비밀 내용"'); };
  for (let i = 0; i < 3; i++) { view.draw('실행 기록', broken); view.draw('입력창', () => composer++); }
  assert.equal(composer, 3, '중단 버튼이 있는 입력창은 그려진다');
  assert.equal(toasts.length, 1);
  assert.match(toasts[0].body, /실행 기록/u);
  assert.equal(toasts[0].action.label, '새로고침');
  view.draw('작업', broken);
  assert.equal(toasts.length, 2, '다른 부분의 오류는 새 소식이다');
  view.toastWaiting = 'other';
  view.draw('계획', broken);
  assert.equal(toasts.length, 2, '사용자를 기다리는 알림은 덮지 않는다');
  assert.doesNotMatch(JSON.stringify([toasts, diagnostics.formatFaultRows()]), /비밀 내용/u);
});

test('화면 그리기는 부분마다 따로 감싸고, 대화는 메시지마다 감싼다', () => {
  const render = part('function render(force = false)', '\n}\n');
  for (const call of ['renderMembers', 'renderTasks', 'renderHistory', 'requests.render', 'renderComposer', 'renderTask']) assert.match(render, new RegExp(`draw\\('[^']+', ${call}\\)`, 'u'), call);
  assert.doesNotMatch(render, /^ {2}render\w+\(/mu, '감싸지 않은 부분이 없다');
  assert.match(part('function renderFeed(', 'const dividerPool'), /draw\('대화', \(\) => fillMessage\(/u);
});

test('화면 오류 기록은 최근 20개만, 내용 없이 이름과 난 곳만 남긴다', () => {
  const at = Date.parse('2026-12-23T01:00:00Z');
  const error = (line, message = 'x') => Object.assign(TypeError(message), { stack: `TypeError: ${message}\n    at renderHistory (http://127.0.0.1:4387/classic/app.js?v=1:${line}:12)\n    at render (http://127.0.0.1:4387/classic/app.js?v=1:9:1)` });
  assert.equal(diagnostics.recordFault('실행 기록', error(4267, '고객 이름'), at), true);
  assert.equal(diagnostics.recordFault('실행 기록', error(4267, '다른 고객'), at + 1000), false, '같은 곳의 같은 오류');
  const [label, value] = diagnostics.formatFaultRows()[0];
  assert.match(label, /^화면 오류/u);
  assert.equal(value, '실행 기록 · TypeError · app.js:4267 · 2번');
  for (let line = 1; line <= 30; line++) diagnostics.recordFault('작업', error(line), at + line * 1000);
  assert.equal(diagnostics.formatFaultRows().length, 20);
  assert.match(diagnostics.formatFaultRows()[0][1], /app\.js:30/u, '새 것이 먼저');
  assert.equal(diagnostics.recordFault('요청', Object.assign(Error('본문'), { code: 'BUSY', status: 409 }), at), true);
  assert.match(diagnostics.formatFaultRows()[0][1], /요청 · BUSY/u);
});

test('진단 창은 서버 진단을 읽지 못해도 화면 오류를 보여 준다', t => {
  installDom(t);
  const container = node('dl');
  diagnostics.recordFault('팀', TypeError('x'), Date.now());
  diagnostics.renderDiagnosticsSummary({ container, badge: null, diag: null, node, statusText() {} });
  assert.match(container.textContent, /팀 · TypeError/u);
});
