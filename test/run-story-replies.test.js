// 질문에 답하기와 실행 중 추가 지시(app.js): 누르면 무엇을 보내는지, 지시가 어디까지 갔는지 실제 함수를 떼어 확인한다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { deliveryText, noteDelivery } from '../public/layout-rules.js';
import { draftAnswer, ownWords, quoteText } from '../public/ui-format.js';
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
  const input = Object.assign(node('textarea'), { value: draft, setSelectionRange() {}, dispatchEvent() {} });
  const context = {
    room, node, button, people, sending: false, acceptedRun: undefined, composerError: '', composerTaskId: '', drafts: [], document: globalThis.document,
    $: id => { assert.equal(id, 'draft'); return input; },
    running: () => ['running', 'stopping'].includes(context.room.run?.status), awaitingRun: () => Boolean(context.acceptedRun),
    route: (id = context.room.id) => '/api/rooms/' + id, svgIcon: kind => node('svg', kind),
    api: async (path, body) => { sent.push([path, plain(body)]); return reply(path, body); },
    noteDelivery, deliveryText, draftAnswer, CSS: { escape: value => value }, Event,
    selectTarget() {}, keepDraft: (scope, text) => context.drafts.push(text), draftScope: id => id, fitDraft() {}, clearContinuation() {}, togglePanel() {}, render() {},
  };
  runInNewContext(part('// 실행을 받았지만 아직 화면에 오지 않은 동안', 'const byId =') + part('// 요청을 입력창에 채워 두고', 'function openRunRecord(')
    + part('// 답변 대기 중인 가장 최근 질문 메시지에서만', '// 멈춘 답변부터 이어서 진행합니다'), context);
  return { context, sent, input };
}
// 결과(outcome)를 보내는 호스트는 답을 번호로 받습니다.
const asking = (questions, outcome = { state: 'answered' }) => ({
  id: 'r', run: { id: 'a', status: 'done', awaitingReply: true, outcome }, tasks: [],
  messages: [{ id: 'q', author: 'claude', runId: 'a', text: '정해 주세요.', questions: questions.map(([text]) => text), questionOptions: questions.map(([, ...options]) => options) }],
});
const card = context => {
  const box = node('div', 'message-questions');
  context.renderQuestions(box, context.room.messages[0], context.activeQuestionId() === 'q');
  return box;
};

test('열린 질문이 하나면 답을 누르는 것으로 보내고, 글이 아니라 번호만 보낸다', async t => {
  const { context, sent, input } = talk(t, asking([['부분 환불을 허용할까요?', '', '전액만 허용', '부분 환불 허용']]), { draft: '쓰던 글' });
  const box = card(context);
  assert.deepEqual(box.querySelectorAll('.question-option').map(item => item.textContent), ['전액만 허용', '부분 환불 허용']);
  await box.querySelector('.question-option').click();
  assert.deepEqual(sent, [['/api/rooms/r/message', { answer: { messageId: 'q', choices: [{ question: 0, option: 1 }] } }]], '빈 후보를 건너뛰어도 호스트가 가진 순서를 댄다');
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
  assert.equal(input.value, '> 부분 환불을 허용할까요?\n\n부분 환불 허용', '질문은 인용이고 고른 답만 내 말이다');
  assert.deepEqual(sent, []);
});

test('번호로 답을 받지 않는 호스트에는 바로 보내지 않고 입력창에 채운다', async t => {
  const old = talk(t, asking([['부분 환불을 허용할까요?', '전액만 허용', '부분 환불 허용']], null));
  const box = card(old.context);
  assert.equal(box.querySelectorAll('.question-edit').length, 0);
  assert.match(box.querySelector('.question-hint').textContent, /입력창에 답이 채워집니다/u);
  await box.querySelector('.question-option').click();
  assert.deepEqual([old.sent, old.input.value], [[], '> 부분 환불을 허용할까요?\n\n전액만 허용']);

  const refusing = talk(t, asking([['지울까요?', '예', '아니요']]), { reply: async () => { throw Object.assign(Error('입력 내용을 확인하세요.'), { status: 400 }); } });
  await card(refusing.context).querySelector('.question-option').click();
  assert.deepEqual([refusing.sent.length, refusing.input.value, refusing.context.composerError], [1, '> 지울까요?\n\n예', '']);
  const next = card(refusing.context);
  assert.match(next.querySelector('.question-hint').textContent, /입력창에 답이 채워집니다/u);
  await next.querySelectorAll('.question-option')[1].click();
  assert.deepEqual([refusing.sent.length, refusing.input.value], [1, '> 지울까요?\n\n아니요'], '한 번 거절하면 다시 보내 보지 않는다');
});

test('질문이 여럿이면 지금처럼 답을 입력창에 모은다', async t => {
  const { context, sent, input } = talk(t, asking([['부분 환불을 허용할까요?', '전액만', '부분도'], ['알림은 어디로 보낼까요?', '이메일', '문자']]));
  const box = card(context);
  assert.equal(box.querySelectorAll('.question-edit').length, 0);
  const picks = box.querySelectorAll('.question-option');
  await picks[1].click();
  await picks[2].click();
  assert.equal(input.value, '> 부분 환불을 허용할까요?\n\n부분도\n\n> 알림은 어디로 보낼까요?\n\n이메일');
  assert.deepEqual(sent, []);
});

test('다른 후보를 고르면 답만 바꾸고, 직접 고쳐 쓴 답과 쓰던 글은 지우지 않는다', () => {
  const options = ['전액만', '부분도'];
  const pick = (draft, answer) => draftAnswer(draft, '환불할까요?', answer, options);
  const first = pick('배송비는 빼 주세요.', '전액만');
  assert.equal(first.text, '배송비는 빼 주세요.\n\n> 환불할까요?\n\n전액만');
  assert.equal(first.end, first.text.length);
  const both = draftAnswer(first.text, '알림은?', '문자', ['문자']).text;
  const changed = pick(both, '부분도');
  assert.equal(changed.text, '배송비는 빼 주세요.\n\n> 환불할까요?\n\n부분도\n\n> 알림은?\n\n문자');
  assert.equal(changed.text.slice(0, changed.end).split('\n').at(-1), '부분도');
  assert.equal(pick('> 환불할까요?\n\n전액만, 7일 안에', '부분도').text, '> 환불할까요?\n\n전액만, 7일 안에\n부분도');
  assert.equal(pick('> 환불할까요?', '부분도').text, '> 환불할까요?\n\n부분도');
});

test('다른 사람이 쓴 글은 어떤 줄바꿈이 있어도 모든 줄이 인용이다', () => {
  // 입력창은 값을 넣을 때 \r을 줄바꿈으로 바꿉니다.
  const quote = quoteText(' 첫 줄\r둘째\r\n셋째\u2028넷째\u0085다섯째\v여섯째\n\n끝 ');
  assert.deepEqual(quote.split('\n'), ['> 첫 줄', '> 둘째', '> 셋째', '> 넷째', '> 다섯째', '> 여섯째', '>', '> 끝']);
  assert.equal(ownWords('[인용 · 코덱]\n> 한 줄\n\n[터미널 출력: `npm test` (exit 1)]\n```\n실패\n```\n\n고쳐줘\n둘째 줄'), '고쳐줘\n둘째 줄');
  assert.equal(draftAnswer('', '하나\r둘', '답\n두 줄').text, '> 하나\n> 둘\n\n답 두 줄');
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
  context.renderQuestions(box, context.room.messages[0], true, true);
  assert.equal(box.hidden, true, '결과 카드가 보이는 질문은 답변에서 되풀이하지 않는다');
  assert.equal(box.classList.contains('is-open'), false, '감춘 질문을 답할 자리로 보지 않는다');
  context.renderQuestions(box, context.room.messages[0], false);
  assert.equal(box.hidden, false, '카드가 사라지면 질문은 답변에 다시 남는다');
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

// 코드 화면, 합의 결과, 미리보기 사진에서 입력창으로 넘기는 글입니다.
test('다른 화면이 입력창에 넣는 글도 에이전트와 파일이 쓴 부분은 인용이고, 쓰던 글은 남는다', t => {
  installDom(t);
  const input = Object.assign(node('textarea'), { value: '쓰던 글', setSelectionRange() {} });
  const nothing = () => {};
  const context = {
    $: () => input, composerTaskId: '', room: null, window: { innerWidth: 1440 }, quoteText, running: () => false,
    selectTarget: nothing, fitDraft: nothing, showAppToast: nothing, renderComposer: nothing, statusText: nothing, togglePanel: nothing, drawers: { close: nothing },
  };
  const method = name => runInNewContext('({' + part('  ' + name + '(', '\n  },') + '\n  } })', context)[name];
  method('onPrefillWork')('다음 항목을 구현하세요:\n1. 합계\n2. 할인');
  assert.equal(input.value, '/work 다음 항목을 구현하세요:\n\n> 1. 합계\n> 2. 할인\n\n쓰던 글');
  input.value = '쓰던 글';
  method('onPinLocation')({ xPct: 12, yPct: 40, title: '첫 화면.png' });
  assert.equal(input.value, '쓰던 글\n\n> 화면 위치 x=12%, y=40% · 첫 화면.png\n\n');
  input.value = '쓰던 글';
  method('onPrefillDraft')('> src/cart.js\n\n이 파일에 대해 질문: ');
  assert.equal(input.value, '쓰던 글\n\n> src/cart.js\n\n이 파일에 대해 질문: ');
  const code = readFileSync(new URL('../public/code-ui.js', import.meta.url), 'utf8');
  assert.doesNotMatch(code, /onPrefillDraft\((?!quoteText\()/u, '파일 이름과 진단 문구');
  assert.match(app, /'인용', \(\) => \{[^}]*const prefix = quoteText\(/u, '메시지의 인용 버튼');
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
  assert.deepEqual(sent, [['/api/rooms/r/message', { resend: { messageId: 'n' } }]]);
  context.acceptedRun = undefined;
  context.room.run = { id: 'b', status: 'done' };
  context.renderDelivery(item, note, context.deliveryOf(note));
  assert.equal(slot.querySelector('button'), null, '새 실행이 있으면 지난 지시에는 단추를 두지 않는다');

  const old = talk(t, { id: 'r', run: { id: 'a', status: 'done' }, tasks: [], messages: [note] }, { draft: '쓰던 글', reply: async () => { throw Object.assign(Error('입력 내용을 확인하세요.'), { status: 400 }); } });
  old.context.renderDelivery(item, note, old.context.deliveryOf(note));
  await slot.querySelector('button').click();
  assert.deepEqual([old.input.value, old.context.composerError], ['쓰던 글\n배송비는 빼줘', ''], '번호를 모르는 호스트에서는 입력창에 되돌려 놓는다');
});

test('질문 상자는 초록이 아닌 중립 색이고, 추가 지시 표시는 배지가 아닌 글자다', () => {
  const story = css.slice(css.indexOf('/* === 실행 이야기(run story) === */'));
  for (const rule of story.match(/\.(?:message-questions|question-[\w-]+|message-delivery)[^{]*\{[^}]*\}/gu)) assert.doesNotMatch(rule, /--accent|--green/, rule);
  assert.match(story, /\.message-questions\.is-open \{/);
  assert.doesNotMatch(css, /\.steering-badge/);
});
