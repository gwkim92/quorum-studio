// Phase 4 3단계 "막힘 복구": 실패 원인 구분·다시 시도, 질문 빠른 답변, MCP 승인 기억, 재시작 중단의 보드 반영.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import test from 'node:test';
import { openStore } from '../lib/store.js';
import { createCollaboration, parsePlan, questionSet } from '../lib/collaboration.js';
import { failureKind, runProvider } from '../lib/providers.js';

async function until(check) {
  for (let i = 0; i < 150; i++) {
    if (check()) return;
    await wait(30);
  }
  assert.fail('Run did not settle in time');
}

async function sandbox(t) {
  const directory = await mkdtemp(join(tmpdir(), 'hablyu-recovery-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const store = openStore(directory);
  return { store, emptyWorkspace: directory, directory };
}

function liveRoom(store, id, workspace = '') {
  const room = { id, name: id, workspace, demo: false, sessions: {}, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  return room;
}

const kindError = (kind, text = '실패') => Object.assign(Error(text), { kind });

// ── A. 실패 원인 구분 ─────────────────────────────────────────────

test('failureKind는 공급자 오류를 연결·세션·빈 응답·승인·기타로 나누고 문구는 바꾸지 않는다', () => {
  assert.equal(failureKind({ code: 'CUA_UNAVAILABLE' }), 'connection');
  assert.equal(failureKind(Error('No conversation found with session ID x')), 'session');
  assert.equal(failureKind(Error('thread not found')), 'session');
  assert.equal(failureKind({ code: 'AGY_EMPTY', message: '' }), 'empty');
  assert.equal(failureKind({ code: 'EMPTY_RESPONSE', message: '' }), 'empty');
  assert.equal(failureKind(Error('Not logged in')), 'connection');
  assert.equal(failureKind(Error('rate limit exceeded (429)')), 'connection');
  assert.equal(failureKind(Error('model gpt-x not found')), 'connection');
  assert.equal(failureKind(Error('permission denied')), 'approval');
  assert.equal(failureKind(Error('Codex exited')), 'unknown');
});

test('runProvider는 실행 파일 없음·제한 시간·빈 응답 오류에 kind를 붙이고 기존 문구를 유지한다', async t => {
  const cwd = await mkdtemp(join(tmpdir(), 'hablyu-kind-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  for (const key of ['CLAUDE_BIN', 'HABLYU_TURN_TIMEOUT']) {
    const previous = process.env[key];
    t.after(() => {
      if (previous === undefined) delete process.env[key];
      else process.env[key] = previous;
    });
  }
  const base = { cwd, prompt: 'p', onModel() {}, onSession() {}, onContext() {}, onText() {}, onActivity() {} };

  process.env.CLAUDE_BIN = join(cwd, 'missing-claude');
  delete process.env.HABLYU_TURN_TIMEOUT;
  await assert.rejects(runProvider('claude', { ...base, signal: new AbortController().signal }),
    error => error.kind === 'connection' && /실행 파일이 없습니다/.test(error.message));

  const hang = join(cwd, 'hang-claude');
  await writeFile(hang, `#!/usr/bin/env node
    process.stdout.write(JSON.stringify({type: 'system', subtype: 'init', session_id: 's'}) + '\\n');
    setInterval(() => {}, 1000);
  `, { mode: 0o700 });
  process.env.CLAUDE_BIN = hang;
  process.env.HABLYU_TURN_TIMEOUT = '100';
  await assert.rejects(runProvider('claude', { ...base, signal: new AbortController().signal }),
    error => error.kind === 'timeout' && /제한 시간/.test(error.message));

  const empty = join(cwd, 'empty-claude');
  await writeFile(empty, `#!/usr/bin/env node
    process.stdout.write(JSON.stringify({type: 'result', result: '   '}) + '\\n');
  `, { mode: 0o700 });
  process.env.CLAUDE_BIN = empty;
  delete process.env.HABLYU_TURN_TIMEOUT;
  await assert.rejects(runProvider('claude', { ...base, signal: new AbortController().signal }),
    error => error.kind === 'empty' && /빈 응답/.test(error.message));
});

test('실패한 공용·하위 작업 메시지에 failure를 남기고 중단은 stopped로 기록한다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'failure-kinds', '/example');
  let mode = 'session';
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    if (mode === 'hang') {
      await new Promise((resolve, reject) => options.signal.addEventListener('abort', () => reject(options.signal.reason), { once: true }));
    }
    if (mode === 'plain') throw Error('알 수 없는 오류');
    throw kindError(mode, '세션 문구');
  } });

  app.start(room, { text: '@클로 상태 알려 줘', mode: 'discuss' });
  await until(() => room.run.status === 'error');
  const failed = room.messages.at(-1);
  assert.equal(failed.error, true);
  assert.equal(failed.text, '세션 문구');
  assert.deepEqual(failed.failure, { kind: 'session', retryable: true });
  assert.match(room.brief.blocked[0], /응답 실패 · 클로: 세션 문구/);

  mode = 'plain';
  app.start(room, { text: '@코덱 다시 알려 줘', mode: 'discuss' });
  await until(() => room.run.status === 'error');
  assert.deepEqual(room.messages.at(-1).failure, { kind: 'unknown', retryable: true });

  mode = 'hang';
  app.start(room, { text: '@안티 오래 걸리는 확인', mode: 'discuss' });
  await until(() => room.messages.at(-1).pending);
  app.stop(room);
  await until(() => room.run.status === 'stopped');
  assert.deepEqual(room.messages.at(-1).failure, { kind: 'stopped', retryable: true });
  assert.equal(room.messages.at(-1).interrupted, true);

  mode = 'timeout';
  app.start(room, { text: '@코덱 파일 고쳐 줘', mode: 'work' });
  await until(() => room.run.status === 'error');
  const [task] = room.tasks;
  assert.deepEqual(task.messages.at(-1).failure, { kind: 'timeout', retryable: true });
  const mirror = room.messages.findLast(item => item.taskId === task.id);
  assert.deepEqual(mirror.failure, { kind: 'timeout', retryable: true });
  assert.notEqual(mirror.failure, task.messages.at(-1).failure, '공용 사본과 작업 대화의 failure는 따로 바뀐다');

  mode = 'approval';
  app.retryTask(room, task.id);
  assert.equal(task.messages.at(-2).failure.retryable, false, '작업 다시 실행을 시작하면 이전 실패는 다시 시도 대상이 아니다');
  assert.equal(mirror.failure.retryable, false);
  await until(() => room.run.status === 'error');
  assert.deepEqual(task.messages.at(-1).failure, { kind: 'approval', retryable: true });
});

test('하위 작업을 만든 실행의 공용 실패 메시지는 끝날 때 다시 시도 대상에서 빠진다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'failure-with-tasks', '/example');
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    if (options.stage === 'propose' && agent === 'anti') throw kindError('connection', '로그인이 필요합니다.');
    if (options.stage === 'propose') return '의견입니다.';
    if (options.stage === 'assign') return JSON.stringify({ message: '배정', tasks: [{ agent: 'claude', title: '문서', instruction: '문서 보완' }] });
    return '완료했습니다.\nHABLYU_RESULT done';
  } });
  app.start(room, { text: '@안티 @클로 문서 고쳐 줘', mode: 'work' });
  await until(() => !['running', 'stopping'].includes(room.run.status));
  const failed = room.messages.find(item => item.author === 'anti' && item.error);
  assert.deepEqual(failed.failure, { kind: 'connection', retryable: false });
  assert.throws(() => app.retryMessage(room, failed.id), error => error.status === 409);
});

// ── A. retry-message ─────────────────────────────────────────────

test('retry-message는 같은 요청·실행 방식·세션으로 다시 진행하고 사용자 메시지를 만들지 않는다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'retry-message');
  const calls = [];
  let fail = true;
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    calls.push({ agent, stage: options.stage, session: options.session, prompt: options.prompt });
    options.onSession(options.session || 'session-' + agent);
    if (options.stage === 'consult') return '클로 의견입니다.';
    if (fail) throw kindError('empty', '에이전트가 빈 응답을 반환했습니다. 다시 보내 주세요.');
    return JSON.stringify({ message: '결론입니다.', questions: [], questionOptions: [], consultations: [] });
  } });
  app.start(room, { text: '@코덱 @클로 배포 순서를 정리해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'partial');
  const failed = room.messages.findLast(item => item.author === 'codex');
  assert.equal(room.messages.at(-1).author, 'system', '참여자 의견은 받았다는 안내가 뒤에 붙어도 다시 시도할 수 있다');
  assert.deepEqual(failed.failure, { kind: 'empty', retryable: true });
  const users = room.messages.filter(item => item.author === 'user').length;
  const firstRun = room.run.id;

  fail = false;
  calls.length = 0;
  const runId = app.retryMessage(room, failed.id);
  assert.notEqual(runId, firstRun);
  assert.equal(failed.failure.retryable, false);
  assert.throws(() => app.retryMessage(room, failed.id), error => error.status === 409, '실행 중에는 거절');
  await until(() => room.run.status === 'done');
  assert.equal(room.run.mode, 'discuss');
  assert.equal(room.messages.filter(item => item.author === 'user').length, users, '사용자 메시지는 늘지 않는다');
  assert.equal(room.messages.at(-2).author, 'system');
  assert.equal(room.messages.at(-1).text, '결론입니다.');
  assert.deepEqual(calls.map(({ agent, stage }) => [agent, stage]), [['claude', 'consult'], ['codex', 'coordinate']]);
  assert.equal(calls[0].session, 'session-claude', '저장된 같은 세션을 쓴다');
  assert.equal(calls[1].session, 'session-codex');
  for (const call of calls) {
    assert.match(call.prompt, /앞선 실행에서 일부 응답이 실패해 같은 요청을 다시 진행합니다/);
    assert.match(call.prompt, /배포 순서를 정리해 줘/);
  }
  assert.throws(() => app.retryMessage(room, failed.id), error => error.status === 409, 'retryable이 아니면 거절');
});

test('retry-message는 대상 없음·잘못된 id·새 사용자 메시지 뒤·하위 작업 사본을 거절한다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'retry-reject');
  const app = createCollaboration({ ...args, publish() {}, async provider() {
    throw kindError('connection', '로그인이 필요합니다.');
  } });
  app.start(room, { text: '@코덱 첫 요청', mode: 'discuss' });
  await until(() => room.run.status === 'error');
  const old = room.messages.at(-1);
  app.start(room, { text: '@코덱 두 번째 요청', mode: 'discuss' });
  await until(() => room.run.status === 'error');
  const latest = room.messages.at(-1);

  assert.throws(() => app.retryMessage(room, undefined), error => error.status === 400);
  assert.throws(() => app.retryMessage(room, 'missing-id'), error => error.status === 404);
  assert.throws(() => app.retryMessage(room, old.id), error => error.status === 409 && /새 요청/.test(error.message));
  assert.throws(() => app.retryMessage(room, room.messages[0].id), error => error.status === 409, '사용자 메시지는 대상이 아니다');
  const mirror = { ...latest, id: 'mirror', taskId: 'task-1', failure: { kind: 'connection', retryable: true } };
  room.messages.push(mirror);
  assert.throws(() => app.retryMessage(room, 'mirror'), error => error.status === 409);
  room.messages.pop();
  const legacy = { ...latest, id: 'legacy' };
  delete legacy.failure;
  room.messages.push(legacy);
  assert.throws(() => app.retryMessage(room, 'legacy'), error => error.status === 409, 'failure가 없는 예전 메시지는 거절');
  room.messages.pop();
  app.retryMessage(room, latest.id);
  await until(() => room.run.status === 'error');
  assert.equal(latest.failure.retryable, false);
  assert.equal(room.messages.at(-1).failure.retryable, true, '다시 실패하면 새 실패 메시지에서 다시 시도할 수 있다');
});

test('협업 작업 다시 시도는 원래 요청과 답변을 이어 쓰고 받은 의견을 재사용한다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'retry-team', '/example');
  const calls = [];
  let fail = true;
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    calls.push([agent, options.stage]);
    if (options.stage === 'consult') return JSON.stringify({ message: agent + ' 의견', questions: [] });
    if (fail) throw kindError('timeout', '제한 시간 1초에 도달해 중단했습니다.');
    return JSON.stringify({ message: '질문이 있습니다.', tasks: [], questions: ['어느 화면부터 볼까요?'], questionOptions: [['데스크톱', '모바일']] });
  } });
  app.start(room, { text: '카드 이동 기능을 함께 점검해 줘', mode: 'team' });
  await until(() => room.run.status === 'error' || room.run.status === 'partial');
  const failed = room.messages.at(-1);
  assert.equal(failed.failure.kind, 'timeout');
  fail = false;
  calls.length = 0;
  app.retryMessage(room, failed.id);
  await until(() => room.run.status === 'done');
  assert.equal(room.run.mode, 'team');
  assert.equal(room.run.team.request, '카드 이동 기능을 함께 점검해 줘');
  assert.deepEqual(room.run.team.answers, []);
  assert.deepEqual(calls, [['codex', 'team-assign']], '모두 받은 참여자 의견은 다시 묻지 않는다');
  assert.equal(room.run.awaitingReply, true);
  assert.deepEqual(room.messages.at(-1).questionOptions, [['데스크톱', '모바일']]);
});

// ── B. 질문 빠른 답변 ─────────────────────────────────────────────

test('questionSet은 질문당 후보 3개·40자로 자르고 개수가 맞지 않으면 후보를 버린다', () => {
  const long = '가'.repeat(60);
  const result = questionSet(['A?', 'B?'], [['하나', ' 둘 ', '셋', '넷'], [long, 3, '', long]]);
  assert.deepEqual(result.questions, ['A?', 'B?']);
  assert.deepEqual(result.questionOptions[0], ['하나', '둘', '셋']);
  assert.equal(result.questionOptions[1].length, 1);
  assert.equal(result.questionOptions[1][0].length, 40);
  assert.ok(result.questionOptions[1][0].endsWith('…'));

  assert.deepEqual(questionSet(['A?', 'B?'], [['하나']]), { questions: ['A?', 'B?'], questionOptions: undefined });
  assert.deepEqual(questionSet(['A?'], 'nope'), { questions: ['A?'], questionOptions: undefined });
  assert.deepEqual(questionSet(['A?', 'B?'], [[], []]), { questions: ['A?', 'B?'], questionOptions: undefined });
  assert.deepEqual(questionSet(['A?', 'A?', 'B?'], [['x'], ['y'], ['z']]).questionOptions, [['x'], ['z']], '중복 질문을 합쳐도 순서가 맞는다');
  assert.deepEqual(questionSet(['Q1', 'Q2', 'Q3', 'Q4'], [[], [], [], ['d']]).questionOptions, undefined, '네 번째 질문은 잘린다');
  assert.deepEqual(questionSet(['Q?']).questionOptions, undefined, '예전 형식(후보 없음)');
  assert.deepEqual(questionSet([{ question: '태그 질문?', options: ['예', '아니요'] }, '문자열 질문?']),
    { questions: ['태그 질문?', '문자열 질문?'], questionOptions: [['예', '아니요'], []] });

  const team = parsePlan(JSON.stringify({ message: 'm', tasks: [], questions: ['Q?'], questionOptions: [['a', 'b']] }), ['codex'], true);
  assert.deepEqual(team.questionOptions, [['a', 'b']]);
  assert.equal(team.valid, true);
});

test('진행자 질문의 후보는 entry.questionOptions로, 예전 태그 형식은 후보 없이 저장된다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'question-options');
  const outputs = [
    JSON.stringify({ message: '하나만 알려 주세요.', questions: ['어느 화면부터?', '자유 의견?'], questionOptions: [['데스크톱', '모바일'], []], consultations: [] }),
    '확인할게요.\nHABLYU_QUESTIONS ["예전 형식 질문?"]',
    '확인할게요.\nHABLYU_QUESTIONS [{"question":"태그 질문?","options":["예","아니요"]}]',
  ];
  const prompts = [];
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    prompts.push(options);
    return outputs.shift();
  } });
  app.start(room, { text: '점검 순서를 정해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(room.messages.at(-1).questions, ['어느 화면부터?', '자유 의견?']);
  assert.deepEqual(room.messages.at(-1).questionOptions, [['데스크톱', '모바일'], []]);
  assert.match(prompts[0].prompt, /서로 다른 실제 선택지가 있을 때만/);
  assert.ok(prompts[0].outputSchema.required.includes('questionOptions'));
  assert.equal(prompts[0].outputSchema.additionalProperties, false);
  assert.equal(prompts[0].outputSchema.properties.questionOptions.items.items.type, 'string');

  app.start(room, { text: '이어서 정리해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(room.messages.at(-1).questions, ['예전 형식 질문?']);
  assert.equal(room.messages.at(-1).questionOptions, undefined);

  app.start(room, { text: '마지막으로 정리해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(room.messages.at(-1).questions, ['태그 질문?']);
  assert.deepEqual(room.messages.at(-1).questionOptions, [['예', '아니요']]);
});

test('협업 예시 데모의 첫 질문에 빠른 답변 후보가 있다', async t => {
  const args = await sandbox(t);
  const room = args.store.data.rooms.find(item => item.demo);
  const app = createCollaboration({ ...args, publish() {}, async provider() { throw Error('데모는 공급자를 부르지 않는다'); } });
  app.start(room, { text: '카드 이동 기능 점검을 시작해 줘', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  const asked = room.messages.at(-1);
  assert.deepEqual(asked.questions, ['데스크톱과 모바일 중 어느 화면부터 확인할까요?']);
  assert.equal(asked.questionOptions[0].length, 3);
  assert.equal(room.run.awaitingReply, true);
});

// ── C. MCP 승인 기억 ─────────────────────────────────────────────

test('계속 허용한 MCP 도구는 방·에이전트·서버·도구가 모두 같을 때만 자동 허용하고 진행 기록에 남긴다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'mcp-memory');
  const other = liveRoom(args.store, 'mcp-other');
  let request = { kind: 'mcp', server: 'figma', tool: 'get_file' };
  const decisions = [];
  const published = [];
  const app = createCollaboration({ ...args, publish(current) { published.push(current.id); }, async provider(agent, options) {
    decisions.push(await options.onMcpPermission(request, options.signal));
    return '확인했습니다.';
  } });

  app.start(room, { text: '@안티 피그마 확인', mode: 'discuss' });
  await until(() => room.run.mcpPermissions?.length === 1);
  assert.throws(() => app.decideMcpPermission(room, room.run.mcpPermissions[0].id, false, true), error => error.status === 400);
  app.decideMcpPermission(room, room.run.mcpPermissions[0].id, true, true);
  await until(() => room.run.status === 'done');
  assert.deepEqual(app.mcpAllowed(room.id), [{ agent: 'anti', server: 'figma', tool: 'get_file' }]);
  assert.equal(room.mcpAllowed, undefined, '방 데이터에는 넣지 않는다');

  app.start(room, { text: '@안티 다시 확인', mode: 'discuss' });
  await until(() => room.run.status === 'done');
  assert.deepEqual(decisions, [true, true]);
  assert.equal(room.run.mcpPermissions, undefined, '같은 키는 다시 묻지 않는다');
  const trace = room.messages.at(-1).trace;
  assert.equal(trace.at(-1).kind, 'approval');
  assert.equal(trace.at(-1).detail, 'figma / get_file');

  // 넷 중 하나라도 다르면 다시 묻는다.
  for (const [target, text, next] of [
    [room, '@클로 확인', { kind: 'mcp', server: 'figma', tool: 'get_file' }],
    [room, '@안티 확인', { kind: 'mcp', server: 'figma2', tool: 'get_file' }],
    [room, '@안티 확인', { kind: 'mcp', server: 'figma', tool: 'get_node' }],
    [other, '@안티 확인', { kind: 'mcp', server: 'figma', tool: 'get_file' }],
  ]) {
    request = next;
    app.start(target, { text, mode: 'discuss' });
    await until(() => target.run.mcpPermissions?.length === 1);
    app.decideMcpPermission(target, target.run.mcpPermissions[0].id, false);
    await until(() => target.run.status === 'done');
  }
  assert.deepEqual(decisions.slice(2), [false, false, false, false]);

  // rooms.json에 저장되지 않는다.
  args.store.save();
  const saved = await readFile(join(args.directory, 'rooms.json'), 'utf8');
  assert.doesNotMatch(saved, /mcpAllowed/);

  // 해제하면 다시 묻는다.
  assert.throws(() => app.forgetMcpAllowed(room, { agent: 'anti', server: 'figma', tool: 'nope' }), error => error.status === 404);
  published.length = 0;
  app.forgetMcpAllowed(room, { agent: 'anti', server: 'figma', tool: 'get_file' });
  assert.deepEqual(published, [room.id], '해제하면 화면에 알린다');
  assert.deepEqual(app.mcpAllowed(room.id), []);
  request = { kind: 'mcp', server: 'figma', tool: 'get_file' };
  app.start(room, { text: '@안티 해제 뒤 확인', mode: 'discuss' });
  await until(() => room.run.mcpPermissions?.length === 1);
  app.decideMcpPermission(room, room.run.mcpPermissions[0].id, true);
  await until(() => room.run.status === 'done');
  assert.deepEqual(app.mcpAllowed(room.id), [], '이번만 허용은 기억하지 않는다');
});

test('컴퓨터 사용 승인은 기억하지 않고 방을 지우면 그 방의 기억도 지운다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'mcp-computer');
  let request = { kind: 'computer', server: '컴퓨터 사용', tool: 'Calculator' };
  const app = createCollaboration({ ...args, publish() {}, async provider(agent, options) {
    await options.onMcpPermission(request, options.signal);
    return '확인했습니다.';
  } });
  app.start(room, { text: '@코덱 계산기 확인', mode: 'discuss' });
  await until(() => room.run.mcpPermissions?.length === 1);
  const [computer] = room.run.mcpPermissions;
  assert.throws(() => app.decideMcpPermission(room, computer.id, true, true), error => error.status === 400 && /이번만/.test(error.message));
  app.decideMcpPermission(room, computer.id, true);
  await until(() => room.run.status === 'done');
  assert.deepEqual(app.mcpAllowed(room.id), []);

  request = { kind: 'mcp', server: 'rea', tool: 'list' };
  app.start(room, { text: '@코덱 도구 확인', mode: 'discuss' });
  await until(() => room.run.mcpPermissions?.length === 1);
  app.decideMcpPermission(room, room.run.mcpPermissions[0].id, true, true);
  await until(() => room.run.status === 'done');
  assert.equal(app.mcpAllowed(room.id).length, 1);
  app.deleteRoom(room);
  assert.deepEqual(app.mcpAllowed(room.id), []);
});

// ── D. 재시작으로 끊긴 실행 ─────────────────────────────────────────

test('재시작으로 끊긴 실행은 방 상태 보드의 막힌 것에 중단 사실을 남긴다', t => {
  const dir = mkdtempSync(join(tmpdir(), 'hablyu-restart-brief-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const room = {
    id: 'restart', name: '재시작 방', workspace: '', sessions: {}, tasks: [],
    messages: [{ id: 'u', author: 'user', text: '배포 전 점검 목록을 만들어 줘', at: '2026-11-01T00:00:00.000Z' }],
    run: { id: 'run-restart', status: 'running', mode: 'discuss', stage: '답변 받는 중', agents: {}, startedAt: '2026-11-01T00:00:00.000Z' },
    brief: { goal: '배포 전 점검 목록 만들기', done: [], next: [], blocked: [], updatedAt: '2026-11-01T00:00:00.000Z', runId: 'old' },
  };
  writeFileSync(join(dir, 'rooms.json'), JSON.stringify({ rooms: [room] }));
  const reopened = openStore(dir).data.rooms[0];
  assert.equal(reopened.run.status, 'stopped');
  assert.equal(reopened.brief.goal, '배포 전 점검 목록 만들기');
  assert.match(reopened.brief.blocked[0], /^중단됨 · /);
  assert.equal(reopened.brief.runId, 'run-restart');
  const again = openStore(dir).data.rooms[0];
  assert.deepEqual(again.brief, reopened.brief, '두 번째 재시작에서는 바뀌지 않는다');
});

// ── HTTP ─────────────────────────────────────────────────────────

test('HTTP retry-message·mcp-allowed·mcp-permission은 입력을 검사하고 데모 방에서 다시 시도한다', async t => {
  const data = await mkdtemp(join(tmpdir(), 'hablyu-recovery-http-'));
  const at = (offset) => new Date(Date.parse('2026-11-01T00:00:00.000Z') + offset * 1000).toISOString();
  const demo = {
    id: 'demo', name: '협업 예시', workspace: '', demo: true, sessions: {}, tasks: [], history: [],
    messages: [
      { id: 'u1', author: 'user', text: '먼저 보낸 요청', at: at(0) },
      { id: 'f1', author: 'codex', text: '실패', error: true, failure: { kind: 'connection', retryable: true }, at: at(1) },
      { id: 'u2', author: 'user', text: '카드 이동 기능 점검을 다시 시작해 줘', at: at(2) },
      { id: 'f2', author: 'codex', text: '실패', error: true, failure: { kind: 'connection', retryable: true }, at: at(3) },
    ],
    run: { id: 'run-1', mode: 'discuss', status: 'error', stage: '응답 실패', startedAt: at(2), endedAt: at(4), agents: {} },
  };
  await writeFile(join(data, 'rooms.json'), JSON.stringify({ rooms: [demo] }));
  const child = spawn(process.execPath, ['server.js'], { env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data } });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(data, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];
  const post = (path, body) => fetch(base + '/api/rooms/demo/' + path, {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify(body),
  });

  assert.equal((await post('retry-message', {})).status, 400);
  assert.equal((await post('retry-message', { messageId: 'nope' })).status, 404);
  assert.equal((await post('retry-message', { messageId: 'f1' })).status, 409, '뒤에 새 사용자 메시지가 있으면 거절');
  assert.equal((await post('mcp-permission', { id: 'x', allow: true, remember: 'yes' })).status, 400);
  assert.equal((await post('mcp-permission', { id: 'x', allow: true, remember: true })).status, 409);
  assert.equal((await post('mcp-allowed', { agent: 'nobody', server: 's', tool: 't' })).status, 400);
  assert.equal((await post('mcp-allowed', { agent: 'anti', server: 's', tool: 't' })).status, 404);

  const accepted = await post('retry-message', { messageId: 'f2' });
  assert.equal(accepted.status, 202);
  const { runId } = await accepted.json();
  assert.equal((await post('retry-message', { messageId: 'f2' })).status, 409, '실행 중이거나 retryable이 아니면 거절');
  let room;
  for (let i = 0; i < 100; i++) {
    room = await fetch(base + '/api/rooms/demo').then(res => res.json());
    if (room.run.id === runId && room.run.status === 'done') break;
    await wait(50);
  }
  assert.equal(room.run.status, 'done');
  assert.equal(room.messages.find(item => item.id === 'f2').failure.retryable, false);
  assert.equal(room.messages.filter(item => item.author === 'user').length, 2, '사용자 메시지는 늘지 않는다');
  assert.equal(room.mcpAllowed, undefined);
  assert.equal((await post('retry-message', { messageId: 'f2' })).status, 409);
});
