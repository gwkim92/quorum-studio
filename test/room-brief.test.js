import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { setTimeout as wait } from 'node:timers/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { openStore } from '../lib/store.js';
import { createCollaboration, extractStreamingPreview } from '../lib/collaboration.js';
import {
  briefInstructions, briefSchema, goalMinLength, isFollowup, mergeBrief, normalizeBrief, pickGoal, roomAttention, settleBrief, storedBrief,
  takeBriefTag, withBrief,
} from '../lib/room-brief.js';

async function until(check) {
  for (let i = 0; i < 150; i++) {
    if (check()) return;
    await wait(30);
  }
  assert.fail('Run did not settle in time');
}

async function sandbox(t) {
  const directory = await mkdtemp(join(tmpdir(), 'quorum-brief-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  return { store: openStore(directory), emptyWorkspace: directory, directory };
}

function liveRoom(store, id, workspace = '/example') {
  const room = { id, name: id, workspace, demo: false, sessions: {}, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  return room;
}

test('brief schema stays strict for Codex: every property is required and extra keys are rejected', () => {
  assert.deepEqual(briefSchema.required, Object.keys(briefSchema.properties));
  assert.equal(briefSchema.additionalProperties, false);
  const schema = withBrief({ type: 'object', additionalProperties: false, required: ['message'], properties: { message: { type: 'string' } } });
  assert.deepEqual(schema.required, ['message', 'brief']);
  assert.deepEqual(Object.keys(schema.properties), ['message', 'brief']);
});

test('normalizeBrief trims text to 200 characters, lists to 5 items and ignores malformed values', () => {
  const long = '가'.repeat(260);
  const brief = normalizeBrief({ goal: '  로그인   화면 고치기 ', done: [long, '하나', '하나', 3, '', '둘', '셋', '넷', '다섯', '여섯'], next: [], blocked: 'not a list' });
  assert.equal(brief.goal, '로그인 화면 고치기');
  assert.equal(brief.done.length, 5);
  assert.equal(brief.done[0].length, 200);
  assert.ok(brief.done[0].endsWith('…'));
  assert.deepEqual(brief.done.slice(1), ['하나', '둘', '셋', '넷']);
  assert.deepEqual(brief.next, []);
  assert.equal(brief.blocked, undefined);
  for (const bad of [null, 'brief', [], 5, {}, { goal: 7, done: 'x' }]) assert.equal(normalizeBrief(bad), null);
});

test('short follow-ups never replace the goal while a new substantive request can', () => {
  for (const text of ['다시 해봐', '결론이 뭐야? 다됐단거야?', '그래 이제 뭐해야하냐', '내가 뭐시켰지?', '응', '']) assert.equal(isFollowup(text), true, text);
  for (const text of ['카드 이동 기능을 배포하기 전에 셋이 한 번 점검해 줘. 어디부터 볼까?', '로그인 화면 오류를 고쳐 줘', '상태 표시 문구를 바꿔 줘']) {
    assert.equal(isFollowup(text), false, text);
  }
  const previous = { goal: '로그인 오류 수정', done: ['원인 파악'], next: [], blocked: [], updatedAt: 'x', runId: 'a' };
  const kept = mergeBrief(previous, { goal: '다시 해봐', done: ['수정 완료'] }, { runId: 'b', now: 't', keepGoal: true });
  assert.deepEqual(kept, { goal: '로그인 오류 수정', done: ['수정 완료'], next: [], blocked: [], updatedAt: 't', runId: 'b' });
  assert.equal(mergeBrief(previous, { goal: '', next: ['확인'] }, { runId: 'c' }).goal, '로그인 오류 수정');
  assert.deepEqual(mergeBrief(previous, { next: ['확인'] }, { runId: 'c' }).done, ['원인 파악']);
  assert.equal(mergeBrief(previous, { goal: '결제 화면 추가' }, { runId: 'd' }).goal, '결제 화면 추가');
  assert.equal(pickGoal(['다시 해봐', undefined, '결론이 뭐야?', '결제 화면을 추가해 줘', '처음 요청']), '결제 화면을 추가해 줘');
});

test('settleBrief adds failure, waiting questions and finished tasks without a model call', () => {
  const failed = settleBrief(undefined, {
    runId: 'r1', now: 'n1', fallbackGoal: '배포 전 점검', status: 'error',
    failure: { agent: '코덱', reason: '실행 파일이 없습니다. 연결 설정에서 설치 방법을 확인하세요.\n자세한 로그' },
  });
  assert.deepEqual(failed, {
    goal: '배포 전 점검', goalAuto: true, done: [], next: [], updatedAt: 'n1', runId: 'r1',
    blocked: ['응답 실패 · 코덱: 실행 파일이 없습니다. 연결 설정에서 설치 방법을 확인하세요.'],
  });
  const waiting = settleBrief(failed, { runId: 'r2', now: 'n2', status: 'done', questions: ['어느 화면부터 볼까요?'] });
  assert.deepEqual(waiting.blocked, [], 'a later success clears the rule-made failure line');
  assert.deepEqual(waiting.next, ['어느 화면부터 볼까요?']);
  const answered = settleBrief(waiting, {
    runId: 'r3', now: 'n3', status: 'done', priorQuestions: ['어느 화면부터 볼까요?'], doneTasks: ['카드 이동 확인'],
  });
  assert.deepEqual(answered.next, []);
  assert.deepEqual(answered.done, ['카드 이동 확인']);
  const stopped = settleBrief({ ...answered, blocked: ['권한이 없어 배포 불가'] }, { runId: 'r4', status: 'stopped' });
  assert.deepEqual(stopped.blocked, ['중단됨 · 필요하면 같은 요청을 다시 보내세요.', '권한이 없어 배포 불가']);
  assert.equal(settleBrief(answered, { runId: 'r5', status: 'done' }), answered, 'unchanged boards keep their timestamp');
  assert.equal(settleBrief(undefined, { runId: 'r6', status: 'done' }), undefined, 'nothing to say keeps the room without a brief');
  assert.deepEqual(settleBrief(undefined, { status: 'partial', fallbackGoal: '목표' }).blocked, ['요청 실패 · 요청을 처리하지 못했습니다. 메시지를 다시 보내세요.']);
});

test('the HABLYU_BRIEF line is removed from plain answers and from streaming previews', () => {
  const tagged = takeBriefTag('작업을 마쳤습니다.\nHABLYU_BRIEF {"goal":"","done":["테스트 추가"],"next":[],"blocked":[]}\nHABLYU_RESULT done');
  assert.equal(tagged.text, '작업을 마쳤습니다.\nHABLYU_RESULT done');
  assert.deepEqual(tagged.brief.done, ['테스트 추가']);
  assert.deepEqual(takeBriefTag('본문\nHABLYU_BRIEF {깨진 JSON'), { text: '본문', brief: undefined });
  assert.equal(extractStreamingPreview('답변입니다.\nHABLYU_BRIEF {"goal":"'), '답변입니다.');
});

test('attention follows approval > reply > failed and scopes failures to the latest run', () => {
  const base = { tasks: [] };
  assert.equal(roomAttention({ ...base, run: { status: 'running', mcpPermissions: [{ id: '1' }], awaitingReply: true } }), 'approval');
  assert.equal(roomAttention({ tasks: [{ status: 'error' }], run: { status: 'running', mcpPermissions: [] } }), undefined);
  assert.equal(roomAttention({ tasks: [{ status: 'error' }], run: { status: 'partial', awaitingReply: true } }), 'reply');
  assert.equal(roomAttention({ ...base, run: { status: 'error' } }), 'failed');
  assert.equal(roomAttention({ ...base, run: { status: 'partial' } }), 'failed');
  // 예전 실패·중단 작업은 최근 실행이 done이면 사이드바 실패 배지를 남기지 않는다.
  assert.equal(roomAttention({
    tasks: [{ id: 'old1', status: 'error' }, { id: 'old2', status: 'stopped' }, { id: 'old3', status: 'blocked' }],
    run: { status: 'done', taskIds: [] },
  }), undefined);
  assert.equal(roomAttention({ tasks: [{ id: 't1', status: 'done' }, { id: 't2', status: 'error' }], run: { status: 'done', taskIds: ['t1', 't2'] } }), 'failed');
  for (const status of ['unverified', 'blocked']) {
    assert.equal(roomAttention({ tasks: [{ id: 't1', status: 'done' }, { id: 't2', status }], run: { status: 'done', taskIds: ['t1', 't2'] } }), 'review');
  }
  assert.equal(roomAttention({
    tasks: [{ id: 't1', status: 'done' }, { id: 't2', status: 'blocked' }],
    run: { status: 'partial', stage: '완료 · 일부 확인 필요', taskIds: ['t1', 't2'] },
  }), 'review');
  assert.equal(roomAttention({
    tasks: [{ id: 't1', status: 'done' }],
    run: { status: 'partial', stage: '일부 응답 실패', lastErrorClass: 'usage_limit', taskIds: ['t1'] },
  }), 'review');
  assert.equal(roomAttention({
    tasks: [{ id: 't1', status: 'done' }, { id: 't2', status: 'error' }],
    run: { status: 'partial', taskIds: ['t1', 't2'] },
  }), 'failed');
  assert.equal(roomAttention({ tasks: [{ id: 't1', status: 'stopped' }], run: { status: 'done', taskIds: ['t1'] } }), undefined);
  assert.equal(roomAttention({ tasks: [{ id: 't1', status: 'error' }], run: { status: 'stopped', taskIds: ['t1'] } }), undefined);
  // run 기록이 없는 구버전 방에서는 작업 상태 중 실제 실패(stopped 제외)만 확인한다.
  assert.equal(roomAttention({ tasks: [{ status: 'error' }], run: null }), 'failed');
  assert.equal(roomAttention({ tasks: [{ status: 'stopped' }], run: null }), undefined);
  assert.equal(roomAttention({ tasks: [{ status: 'done' }], run: null }), undefined);
  assert.equal(roomAttention({}), undefined);
});

test('a coordinator brief is stored, trimmed, and a short follow-up keeps the original goal', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'brief-flow', '');
  const calls = [];
  let reply = {
    message: '확인했습니다.', questions: [], consultations: [],
    brief: { goal: '로그인 오류 수정', done: ['원인 파악', 'x'.repeat(300)], next: ['수정안 검토'], blocked: [] },
  };
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push(options);
    return JSON.stringify(reply);
  } });
  app.start(room, { text: '로그인 오류의 원인을 찾아서 고칠 방법을 알려 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.ok(calls[0].outputSchema.required.includes('brief'));
  assert.deepEqual(calls[0].outputSchema.properties.brief, briefSchema);
  assert.match(calls[0].prompt, /HABLYU_BRIEF/);
  assert.equal(room.brief.goal, '로그인 오류 수정');
  assert.equal(room.brief.done[1].length, 200);
  assert.equal(room.brief.runId, room.run.id);
  assert.ok(Number.isFinite(Date.parse(room.brief.updatedAt)));
  assert.equal(room.messages.at(-1).text, '확인했습니다.');

  reply = { message: '다시 확인했습니다.', questions: [], consultations: [], brief: { goal: '다시 해봐', done: ['수정안 적용'], next: [], blocked: [] } };
  app.start(room, { text: '다시 해봐', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.match(calls[1].prompt, /로그인 오류 수정/, 'the current board is passed back to the coordinator');
  assert.equal(room.brief.goal, '로그인 오류 수정');
  assert.deepEqual(room.brief.done, ['수정안 적용']);

  reply = { message: '형식이 틀린 보드입니다.', questions: [], consultations: [], brief: 'all done' };
  const before = structuredClone(room.brief);
  app.start(room, { text: '현재 상태를 한 줄로 알려 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.equal(room.messages.at(-1).text, '형식이 틀린 보드입니다.');
  assert.deepEqual(room.brief, before, 'a malformed brief is ignored and the run still succeeds');
});

test('runs without structured output update the board by rule: goal, failure line, waiting question', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'brief-rules', '');
  let fail = true;
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    if (options.stage === 'direct' && fail) throw Error('실행 파일이 없습니다. 연결 설정에서 설치 방법을 확인하세요.');
    if (options.stage === 'direct') return '직접 답변입니다.';
    if (options.prompt.includes('직전 요청에서 사용자에게 물은 항목')) return '크롬으로 확인하겠습니다.';
    return '논의 정리입니다.\nHABLYU_QUESTIONS ["어느 브라우저에서 확인할까요?"]';
  } });
  app.start(room, { text: '@클로 결제 화면 오류 원인을 찾아 줘', mode: 'discuss' });
  assert.equal(room.brief.goal, '결제 화면 오류 원인을 찾아 줘', 'the board appears as soon as the run starts');
  await until(() => room.run.status === 'error');
  await until(() => room.brief.blocked.length);
  assert.deepEqual(room.brief.blocked, ['응답 실패 · 클로: 실행 파일이 없습니다. 연결 설정에서 설치 방법을 확인하세요.']);

  fail = false;
  app.start(room, { text: '@클로 다시 해봐', mode: 'discuss' });
  await until(() => room.run.status === 'done' && !room.brief.blocked.length);
  assert.equal(room.brief.goal, '결제 화면 오류 원인을 찾아 줘');

  app.start(room, { text: '정리해서 다음 단계를 알려 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done' && room.run.awaitingReply && room.brief.next.length);
  assert.deepEqual(room.brief.next, ['어느 브라우저에서 확인할까요?']);
  assert.equal(roomAttention(room), 'reply');

  app.start(room, { text: '크롬', mode: 'discuss' });
  await until(() => room.run.status === 'done' && !room.run.awaitingReply && !room.brief.next.length);
  assert.equal(room.brief.goal, '결제 화면 오류 원인을 찾아 줘', 'an answer to a question keeps the goal');
});

test('team work reports a brief from team-assign and the summary, and a failed task marks the room', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'brief-team');
  const schemas = {};
  const app = createCollaboration({ ...args, snapshot: async () => ({ kind: 'not-git' }), publish() {}, async provider(agent, options) {
    schemas[options.stage] = options.outputSchema;
    if (options.stage === 'consult') return '의견입니다.';
    if (options.stage === 'team-assign') {
      return JSON.stringify({
        message: '담당을 정했습니다.', questions: [],
        tasks: [{ agent: 'claude', title: '테스트 작성', instruction: '테스트' }, { agent: 'codex', title: '구현', instruction: '구현' }],
        brief: { goal: '결제 오류 수정', done: ['담당 결정'], next: [], blocked: [] },
      });
    }
    if (options.stage === 'work') {
      return agent === 'codex'
        ? JSON.stringify({ message: '권한이 없어 막혔습니다.', status: 'blocked', brief: { goal: '', done: ['테스트 작성'], next: [], blocked: ['쓰기 권한 없음'] } })
        : '테스트를 추가했습니다.\nHABLYU_BRIEF {"goal":"","done":["테스트 작성"],"next":["구현"],"blocked":[]}\nHABLYU_RESULT done';
    }
    if (options.stage === 'summary') {
      return JSON.stringify({ message: '정리했습니다.', brief: { goal: '결제 오류 수정', done: ['테스트 작성'], next: ['권한 확인'], blocked: ['코덱 작업이 권한 때문에 막힘'] } });
    }
    return '';
  } });
  app.start(room, { text: '결제 오류를 고쳐 줘', mode: 'team' });
  await until(() => !['running', 'stopping'].includes(room.run.status) && room.run.endedAt);
  for (const stage of ['team-assign', 'work', 'summary']) assert.ok(schemas[stage].required.includes('brief'), stage);
  assert.ok(!schemas.consult.properties.brief, 'participants do not write the board');
  assert.equal(room.run.status, 'partial');
  assert.equal(room.messages.find(item => item.text === '정리했습니다.')?.author, 'codex');
  assert.equal(room.brief.goal, '결제 오류 수정');
  assert.deepEqual(room.brief.next, ['권한 확인']);
  assert.deepEqual(room.brief.blocked, ['응답 실패 · 코덱: 작업이 막혔다고 보고했습니다. 작업 탭에서 결과를 확인하세요.', '코덱 작업이 권한 때문에 막힘']);
  assert.equal(roomAttention(room), 'review');
  assert.ok(!room.tasks.find(item => item.agent === 'claude').messages.at(-1).text.includes('HABLYU_BRIEF'));
  const blockedCodexTask = room.tasks.find(item => item.agent === 'codex' && item.status === 'blocked');
  assert.ok(blockedCodexTask);
  app.resolveTask(room, blockedCodexTask.id);
  assert.equal(room.run.status, 'done');
  assert.equal(roomAttention(room), undefined);
});

test('rooms saved before the board open unchanged and keep loading without a brief', async t => {
  const directory = await mkdtemp(join(tmpdir(), 'quorum-brief-legacy-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const first = openStore(directory);
  first.data.rooms.push({
    id: 'legacy', name: '예전 방', workspace: '', demo: false, sessions: {}, tasks: [{ id: 't', status: 'stopped', messages: [] }],
    messages: [{ id: 'm', author: 'user', text: '예전 요청', at: '2026-01-01T00:00:00.000Z' }],
    run: { id: 'r', status: 'done', mode: 'discuss' },
  });
  first.save();
  const saved = await readFile(join(directory, 'rooms.json'), 'utf8');
  const second = openStore(directory);
  const legacy = second.data.rooms.find(item => item.id === 'legacy');
  assert.equal('brief' in legacy, false);
  assert.equal(storedBrief(legacy.brief), null);
  assert.equal(roomAttention(legacy), undefined);
  assert.equal(await readFile(join(directory, 'rooms.json'), 'utf8'), saved, 'opening does not rewrite old rooms');
});

test('a server-guessed goal (goalAuto) yields to the model goal even on a follow-up, other goals stay fixed', () => {
  const guessed = { goal: '카드 이동 기능 배포 전 점검', goalAuto: true, done: [], next: [], blocked: [], updatedAt: 'x', runId: 'a' };
  const replaced = mergeBrief(guessed, { goal: '카드 이동 기능을 배포 전에 셋이 점검', done: ['범위 정리'] }, { runId: 'b', now: 't', keepGoal: true });
  assert.equal(replaced.goal, '카드 이동 기능을 배포 전에 셋이 점검');
  assert.equal('goalAuto' in replaced, false);
  const blank = mergeBrief(guessed, { goal: '', next: ['확인'] }, { runId: 'c', keepGoal: true });
  assert.equal(blank.goal, '카드 이동 기능 배포 전 점검');
  assert.equal(blank.goalAuto, true);
  const confirmed = { ...guessed, goalAuto: undefined };
  assert.equal(mergeBrief(confirmed, { goal: '다른 일' }, { runId: 'd', keepGoal: true }).goal, '카드 이동 기능 배포 전 점검');
  assert.equal('goalAuto' in mergeBrief(confirmed, { goal: '' }, { runId: 'e', keepGoal: true }), false);
  assert.equal(storedBrief({ goal: '목표', goalAuto: 'yes' }).goalAuto, undefined, 'only a literal true counts');
  assert.equal(storedBrief({ goal: '목표' }).goalAuto, undefined, 'old data without the flag is a confirmed goal');
  const settled = settleBrief(undefined, { runId: 'f', fallbackGoal: '결제 화면 오류를 고쳐 주세요', status: 'done' });
  assert.equal(settled.goalAuto, true);
  assert.equal(settleBrief(replaced, { runId: 'g', fallbackGoal: '다른 추정값입니다만 길어요', status: 'error' }).goalAuto, undefined);
});

test('pickGoal skips candidates shorter than goalMinLength after removing mentions', () => {
  assert.equal(goalMinLength, 12);
  assert.equal(pickGoal(['너가 연결해', '@코덱 해봐', 'Chrome 연결 포트로 로그인 화면을 확인해 줘']), 'Chrome 연결 포트로 로그인 화면을 확인해 줘');
  assert.equal(pickGoal(['@클로 @코덱 짧은 요청', '너가 연결해']), '');
  assert.equal(pickGoal(['@코덱 결제 화면 오류를 고쳐 줘']), '결제 화면 오류를 고쳐 줘');
});

test('settleBrief keeps a waiting question once when the model repeats it in next', () => {
  const model = {
    goal: '결제 화면 오류 수정', done: [], blocked: [], updatedAt: 'x', runId: 'r1',
    next: ['어느 화면부터 볼까요', ' 어느 화면부터  볼까요? ', '“어느 화면부터 볼까요?”', '로그 확인', '로그 확인.'],
  };
  const settled = settleBrief(model, { runId: 'r1', now: 'n', status: 'done', questions: ['어느 화면부터 볼까요?'], structured: true });
  assert.deepEqual(settled.next, ['어느 화면부터 볼까요?', '로그 확인'], 'the app question stays first and near-identical lines collapse');

  const different = settleBrief({ ...model, next: ['결제 화면부터 볼까요?', '사용자 답을 기다립니다'] },
    { runId: 'r1', now: 'n', status: 'done', questions: ['어느 화면부터 볼까요?'], structured: true });
  assert.deepEqual(different.next, ['어느 화면부터 볼까요?', '결제 화면부터 볼까요?', '사용자 답을 기다립니다'],
    'lines that differ in words are kept; no keyword filtering');

  const answered = settleBrief({ ...model, next: ['어느 화면부터 볼까요', '로그 확인'] },
    { runId: 'r2', now: 'n', status: 'done', priorQuestions: ['어느 화면부터 볼까요?'] });
  assert.deepEqual(answered.next, ['로그 확인'], 'an answered question is removed even without the question mark');
});

test('briefInstructions tells the model not to repeat waiting questions in next', () => {
  assert.match(briefInstructions(undefined), /답을 기다리는 질문은 앱이 next 맨 앞에 넣으니 next에 다시 적지 마세요/);
});

test('briefInstructions asks to rewrite the goal only when it is a guessed value', () => {
  const note = /앱이 추정한 임시 값/;
  assert.match(briefInstructions({ goal: '추정한 목표입니다 길게', goalAuto: true, done: [], next: [], blocked: [] }), note);
  assert.doesNotMatch(briefInstructions({ goal: '확정된 목표입니다 길게', done: [], next: [], blocked: [] }), note);
  assert.doesNotMatch(briefInstructions(undefined), note);
});

test('a room without a brief answering a waiting question takes the coordinator goal instead of the guess', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'brief-auto', '');
  room.messages.push({ id: 'u1', author: 'user', text: '로그인 화면에서 Chrome 연결이 안 되는 원인을 찾아 줘', at: '2026-01-01T00:00:00.000Z' });
  room.messages.push({ id: 'c1', author: 'codex', text: '어느 포트를 쓰나요?', questions: ['어느 포트를 쓰나요?'], at: '2026-01-01T00:00:01.000Z' });
  room.run = { id: 'old', status: 'done', mode: 'discuss', coordinator: 'codex', awaitingReply: true, agents: {} };
  const prompts = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    prompts.push(options.prompt);
    return JSON.stringify({
      message: '연결했습니다.', questions: [], consultations: [],
      brief: { goal: 'Chrome 연결 포트로 로그인 화면 오류 원인 찾기', done: ['포트 확인'], next: [], blocked: [] },
    });
  } });
  app.start(room, { text: '너가 연결해', mode: 'discuss' });
  assert.equal(room.brief.goal, '로그인 화면에서 Chrome 연결이 안 되는 원인을 찾아 줘');
  assert.equal(room.brief.goalAuto, true);
  await until(() => room.run.status === 'done' && room.run.endedAt);
  assert.match(prompts[0], /앱이 추정한 임시 값/);
  assert.equal(room.brief.goal, 'Chrome 연결 포트로 로그인 화면 오류 원인 찾기');
  assert.equal('goalAuto' in room.brief, false);
});

test('goalAuto survives saving and reopening the store', async t => {
  const directory = await mkdtemp(join(tmpdir(), 'quorum-brief-auto-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const first = openStore(directory);
  first.data.rooms.push({
    id: 'auto', name: '추정 방', workspace: '', demo: false, sessions: {}, tasks: [], messages: [], run: null,
    brief: { goal: '로그인 화면 오류 원인 찾기', goalAuto: true, done: [], next: [], blocked: [], updatedAt: '2026-01-01T00:00:00.000Z', runId: 'r' },
  });
  first.save();
  const reopened = openStore(directory).data.rooms.find(item => item.id === 'auto');
  assert.equal(reopened.brief.goalAuto, true);
  assert.equal(storedBrief(reopened.brief).goalAuto, true);
  assert.equal(settleBrief(reopened.brief, { runId: 's', status: 'error', failure: { agent: '코덱', reason: '시간 초과' } }).goalAuto, true);
});

test('acknowledgeFailure clears sidebar failed badge for that run without hiding approval/reply or future failures', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'ack-room', '');
  room.run = { id: 'run-fail-1', status: 'partial', mode: 'discuss', awaitingReply: false, taskIds: [], agents: {} };
  room.tasks.push({ id: 't1', status: 'error', messages: [] });
  assert.equal(roomAttention(room), 'failed');

  const app = createCollaboration({ ...args, publish() {}, async provider() { return 'ok'; } });
  assert.equal(app.acknowledgeFailure(room), true);
  assert.equal(room.acknowledgedFailureRunId, 'run-fail-1');
  assert.equal(roomAttention(room), undefined, '확인한 실패 실행은 사이드바 배지가 사라진다');
  assert.equal(app.acknowledgeFailure(room), false, '이미 확인한 실행은 중복 처리하지 않는다');

  // waiting for reply must still take precedence
  room.run.awaitingReply = true;
  assert.equal(roomAttention(room), 'reply');
  room.run.awaitingReply = false;

  // a subsequent failed run must show failed again
  room.run.id = 'run-fail-2';
  assert.equal(roomAttention(room), 'failed');

  // review-only runs also use acknowledgeFailure cleanly
  room.tasks = [{ id: 't2', status: 'blocked', messages: [] }];
  room.run = { id: 'run-review-1', status: 'partial', stage: '완료 · 일부 확인 필요', mode: 'work', awaitingReply: false, taskIds: ['t2'], agents: {} };
  assert.equal(roomAttention(room), 'review');
  assert.equal(app.acknowledgeFailure(room), true);
  assert.equal(roomAttention(room), undefined);
});

test('roomAttention does not show failed badge when failed task was recoveredByHandoff', () => {
  const recoveredRoom = {
    id: 'r-handoff',
    run: { id: 'run-ok', status: 'done', mode: 'team', taskIds: ['t-fail', 't-handoff'] },
    tasks: [
      { id: 't-fail', status: 'error', recoveredByHandoff: true },
      { id: 't-handoff', status: 'done', handoffFrom: 't-fail' },
    ],
  };
  assert.equal(roomAttention(recoveredRoom), undefined);

  const unrecoveredRoom = {
    ...recoveredRoom,
    tasks: [
      { id: 't-fail', status: 'error' },
      { id: 't-handoff', status: 'done', handoffFrom: 't-fail' },
    ],
  };
  assert.equal(roomAttention(unrecoveredRoom), 'failed');
});

test('roomAttention Option 2: partial discuss with usage_limit and completed coordinator conclusion shows review instead of failed', () => {
  const discussPartialQuotaRoom = {
    id: 'r-discuss-quota',
    run: { id: 'run-d-1', status: 'partial', stage: '일부 응답 실패', mode: 'discuss', lastErrorClass: 'usage_limit', taskIds: [] },
    tasks: [],
    messages: [
      { id: 'm1', runId: 'run-d-1', author: 'user', text: '분석해줘' },
      { id: 'm2', runId: 'run-d-1', author: 'claude', opinion: true, relayed: true, error: true, text: '한도 도달' },
      { id: 'm3', runId: 'run-d-1', author: 'codex', text: '최종 분석 결론입니다.' },
    ],
  };
  assert.equal(roomAttention(discussPartialQuotaRoom), 'review');

  // Non-quota partial discuss still shows failed
  const nonQuotaRoom = {
    ...discussPartialQuotaRoom,
    run: { ...discussPartialQuotaRoom.run, lastErrorClass: 'connection' },
  };
  assert.equal(roomAttention(nonQuotaRoom), 'failed');
});
