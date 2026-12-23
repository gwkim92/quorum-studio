// 질문에 답하기와 실행 중 추가 지시(app.js): 누르면 무엇을 보내는지, 지시가 어디까지 갔는지 실제 함수를 떼어 확인한다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { deliveryText, noteDelivery } from '../public/layout-rules.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const part = (from, to) => {
  const start = app.indexOf(from);
  const end = app.indexOf(to, start);
  assert.ok(start >= 0 && end > start, from);
  return app.slice(start, end);
};
const plain = value => JSON.parse(JSON.stringify(value));
const people = { codex: { name: '코덱' }, claude: { name: '클로' } };

function talk(t, room, { reply = async () => ({ runId: 'next' }), draft = '' } = {}) {
  installDom(t);
  const sent = [];
  const input = Object.assign(node('textarea'), { value: draft, setSelectionRange() {} });
  const context = {
    room, node, button, people, sending: false, acceptedRun: undefined, composerError: '', composerTaskId: '', drafts: [], document: globalThis.document,
    $: id => { assert.equal(id, 'draft'); return input; },
    running: () => ['running', 'stopping'].includes(context.room.run?.status), awaitingRun: () => Boolean(context.acceptedRun),
    route: (id = context.room.id) => '/api/rooms/' + id, svgIcon: kind => node('svg', kind),
    api: async (path, body) => { sent.push([path, plain(body)]); return reply(path, body); },
    noteDelivery, deliveryText, CSS: { escape: value => value },
    selectTarget() {}, keepDraft: (scope, text) => context.drafts.push(text), draftScope: id => id, fitDraft() {}, clearContinuation() {}, togglePanel() {}, render() {},
  };
  runInNewContext(part('// 실행을 받았지만 아직 화면에 오지 않은 동안', 'const byId =') + part('// 답변 대기 중인 가장 최근 질문 메시지에서만', '// 멈춘 답변부터 이어서 진행합니다'), context);
  return { context, sent, input };
}
const asking = questions => ({
  id: 'r', run: { id: 'a', status: 'done', awaitingReply: true }, tasks: [],
  messages: [{ id: 'q', author: 'claude', runId: 'a', text: '정해 주세요.', questions: questions.map(([text]) => text), questionOptions: questions.map(([, ...options]) => options) }],
});
const card = context => {
  const box = node('div', 'message-questions');
  context.renderQuestions(box, context.room.messages[0], context.activeQuestionId() === 'q');
  return box;
};

test('열린 질문이 하나면 답을 누르는 것으로 보내고, 쓰던 글은 그대로 둔다', async t => {
  const { context, sent, input } = talk(t, asking([['부분 환불을 허용할까요?', '전액만 허용', '부분 환불 허용']]), { draft: '쓰던 글' });
  const box = card(context);
  assert.deepEqual(box.querySelectorAll('.question-option').map(item => item.textContent), ['전액만 허용', '부분 환불 허용']);
  await box.querySelector('.question-option').click();
  assert.deepEqual(sent, [['/api/rooms/r/message', { text: '부분 환불을 허용할까요? → 전액만 허용', mode: 'auto', computerUse: false }]]);
  assert.equal(input.value, '쓰던 글');
  assert.equal(context.acceptedRun.id, 'next', '실행이 화면에 올 때까지 연결 중으로 보인다');
  assert.equal(context.sending, false);
  await box.querySelector('.question-option').click();
  assert.equal(sent.length, 1, '두 번 눌러도 한 번만 보낸다');
});

test('고쳐서 보내기는 입력창에 답을 채우고 보내지 않는다', async t => {
  const { context, sent, input } = talk(t, asking([['부분 환불을 허용할까요?', '전액만 허용', '부분 환불 허용']]));
  const edit = card(context).querySelectorAll('.question-edit');
  assert.deepEqual(edit.map(item => item.getAttribute('aria-label')), ['‘전액만 허용’ 고쳐서 보내기', '‘부분 환불 허용’ 고쳐서 보내기']);
  await edit[1].click();
  assert.equal(input.value, '부분 환불을 허용할까요? → 부분 환불 허용');
  assert.deepEqual(sent, []);
});

test('질문이 여럿이면 지금처럼 답을 입력창에 모은다', async t => {
  const { context, sent, input } = talk(t, asking([['부분 환불을 허용할까요?', '전액만', '부분도'], ['알림은 어디로 보낼까요?', '이메일', '문자']]));
  const box = card(context);
  assert.equal(box.querySelectorAll('.question-edit').length, 0);
  const picks = box.querySelectorAll('.question-option');
  await picks[1].click();
  await picks[2].click();
  assert.equal(input.value, '부분 환불을 허용할까요? → 부분도\n알림은 어디로 보낼까요? → 이메일');
  assert.deepEqual(sent, []);
});

test('보내지 못하면 까닭을 남기고 다시 누를 수 있다', async t => {
  const { context } = talk(t, asking([['지울까요?', '예', '아니요']]), { reply: async () => { throw Error('다른 작업이 진행 중입니다.'); } });
  await card(context).querySelector('.question-option').click();
  assert.equal(context.composerError, '다른 작업이 진행 중입니다.');
  assert.equal(context.sending, false);
  assert.equal(context.acceptedRun, undefined);
});

test('답한 질문은 고를 것이 없는 글로 남고, 기다리는 질문만 상자로 보인다', t => {
  const { context } = talk(t, asking([['부분 환불을 허용할까요?', '전액만', '부분도']]));
  const box = card(context);
  assert.equal(box.classList.contains('is-open'), true);
  context.room.run = { id: 'b', status: 'running' };
  context.renderQuestions(box, context.room.messages[0], context.activeQuestionId() === 'q');
  assert.equal(box.classList.contains('is-open'), false);
  assert.equal(box.querySelectorAll('.question-option').length, 0);
  assert.match(box.textContent, /부분 환불을 허용할까요\?/);
});

test('추가 지시는 다음 단계에 전달 예정에서 전달됨으로 바뀐다', () => {
  const name = id => people[id]?.name;
  const say = (note, room) => deliveryText(noteDelivery(note, room), name);
  const note = { steering: true, runId: 'a', at: '2026-12-23T00:13:28.470739Z' };
  const room = { run: { id: 'a', status: 'running' }, tasks: [] };
  assert.equal(say({ ...note, steeringState: 'queued', steeredTo: [] }, room), '다음 단계에 전달 예정');
  assert.equal(say({ ...note, steeringState: 'delivered', steeredTo: ['claude'] }, room), '클로에게 전달됨');
  assert.equal(say({ ...note, steeringState: 'delivered', steeredTo: ['claude', 'codex'] }, room), '클로, 코덱에게 전달됨');
  assert.equal(say({ ...note, steeringState: 'missed', steeredTo: [] }, room), '전달하지 못함');
});

// 전달 상태를 보내지 않는 호스트는 다음에 시작하는 단계에 지시를 넘긴다. 지시보다 늦게 시작한 작업이 있으면 그 작업이 받았다.
test('전달 상태가 없는 호스트에서는 지시 뒤에 시작한 작업을 보고 말하고, 모르면 단정하지 않는다', () => {
  const say = room => deliveryText(noteDelivery({ steering: true, runId: 'a', at: '2026-12-23T00:13:28.470739Z' }, room), id => people[id]?.name);
  const before = { runId: 'a', agent: 'claude', startedAt: '2026-12-23T00:13:11.300Z' };
  const after = { runId: 'a', agent: 'codex', startedAt: '2026-12-23T00:14:02.100Z' };
  const live = { id: 'a', status: 'running' };
  assert.equal(say({ run: live, tasks: [before] }), '다음 단계에 전달 예정');
  assert.equal(say({ run: live, tasks: [before, { ...after, agent: 'claude', startedAt: '2026-12-23T00:20:00Z' }, after] }), '코덱에게 전달됨', '가장 먼저 시작한 작업');
  assert.equal(say({ run: live, tasks: [{ ...after, runId: 'other' }] }), '다음 단계에 전달 예정', '다른 실행의 작업은 세지 않는다');
  assert.equal(say({ run: { id: 'a', status: 'done' }, tasks: [before] }), '', '끝난 뒤에는 모른다');
  assert.equal(say({ run: { id: 'a', status: 'done' }, tasks: [after] }), '코덱에게 전달됨');
});

test('아무도 받지 못한 지시는 그 자리에서 새 요청으로 다시 보낼 수 있다', async t => {
  const note = { id: 'n', author: 'user', runId: 'a', steering: true, steeringState: 'missed', steeredTo: [], at: '2026-12-23T00:13:28Z', text: '배송비는 빼줘' };
  const { context, sent } = talk(t, { id: 'r', run: { id: 'a', status: 'done' }, tasks: [], messages: [note] });
  const item = node('article');
  const slot = node('span', 'message-delivery');
  item.append(slot);
  context.renderDelivery(item, note, context.deliveryOf(note));
  assert.match(slot.textContent, /^추가 지시 · 전달하지 못함/);
  await slot.querySelector('button').click();
  assert.deepEqual(sent, [['/api/rooms/r/message', { text: '배송비는 빼줘', mode: 'auto', computerUse: false }]]);
  context.acceptedRun = undefined;
  context.room.run = { id: 'b', status: 'done' };
  context.renderDelivery(item, note, context.deliveryOf(note));
  assert.equal(slot.querySelector('button'), null, '새 실행이 있으면 지난 지시에는 단추를 두지 않는다');
});

test('질문 상자는 초록이 아닌 중립 색이고, 추가 지시 표시는 배지가 아닌 글자다', () => {
  const story = css.slice(css.indexOf('/* === 실행 이야기(run story) === */'));
  for (const rule of story.match(/\.(?:message-questions|question-[\w-]+|message-delivery)[^{]*\{[^}]*\}/gu)) assert.doesNotMatch(rule, /--accent|--green/, rule);
  assert.match(story, /\.message-questions\.is-open \{/);
  assert.doesNotMatch(css, /\.steering-badge/);
});
