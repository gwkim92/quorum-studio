import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { setTimeout as wait } from 'node:timers/promises';
import { createCollaboration, hasDeployIntent } from '../lib/collaboration.js';
import { resolveContinuation } from '../lib/task-continuation.js';
import { resolveAutoMode, writeBlocked } from '../lib/auto-mode.js';
import { openStore, workflow } from '../scripts/workflow-test-env.mjs';
import { passedVerification } from './fixtures/verification.js';

const work = { action: 'work', message: '문구를 수정합니다.',
  tasks: [{ agent: 'codex', title: '문구', instruction: '인사말을 수정하세요.' }] };
const done = '인사말 저장\nHABLYU_RESULT done';
const pass = passedVerification('greeting', '인사말 파일을 다시 열어 새 문자열 확인');

async function session(t, respond, settings = {}, options = {}) {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-session-'));
  const store = openStore(dir);
  const room = { id: 'room', workspace: dir, name: '통합 입력', coordinator: 'codex', enabledAgents: ['codex'],
    sessions: {}, tasks: [], messages: [], autoSessionMemory: false, ...settings };
  store.data.rooms.push(room);
  const calls = [];
  const app = createCollaboration({
    store, workflow, emptyWorkspace: dir, publish() {}, snapshot: async () => ({ kind: 'not-git' }), ...options,
    async provider(agent, opts) {
      calls.push({ agent, ...opts });
      const response = await respond(opts, room, app, agent);
      return typeof response === 'string' ? response : JSON.stringify(response);
    },
  });
  t.after(async () => {
    await app.stopAll();
    await rm(dir, { recursive: true, force: true });
  });
  async function settle() {
    for (let i = 0; app.isActive(room.id) && i < 500; i++) await wait(15);
    assert.equal(app.isActive(room.id), false);
  }
  async function send(text) {
    app.start(room, { text, mode: 'auto' });
    await settle();
  }
  return { app, dir, room, calls, send, settle };
}

test('질문·수정 금지·계획만 요청한 경우 진행자가 잘못 내린 작업 결정도 차단한다', async t => {
  const { send, calls, room } = await session(t, opts => {
    if (opts.stage === 'decide') return work;
    if (opts.stage === 'assign') return { message: '계획만 준비했습니다.', tasks: work.tasks };
    return { message: '읽기 전용 설명', questions: [], consultations: [] };
  });
  for (const request of ['이 함수 뭐야?', '수정하지 마', '이 코드 설명해줘', '수정해도 될까?', '계획만 짜줘']) {
    await send(request);
    assert.equal(room.run.autoFallback, 'invalid', request);
    assert.equal(room.tasks.length, 0, request);
  }
  assert.equal(room.plan.status, 'pending');
  assert(!calls.some(call => call.writable));
  assert.equal(writeBlocked('API는 건드리지 말고 홈 화면만 고쳐줘'), '');
  assert.equal(writeBlocked('Could you fix the button?'), '');
  assert.equal(resolveAutoMode({}, 'Could you fix the button?', { taskId: 'task' }).mode, 'work');
  assert.equal(resolveAutoMode({}, '원인 분석해서 개발해', { taskId: 'task' }).mode, 'work');
  assert.equal(writeBlocked('아직 개발하지 마'), 'forbidden');
  assert.equal(resolveAutoMode({}, '계획 세워서 구현해 줘', { enabled: ['codex'] }).mode, 'work');
  assert.equal(resolveAutoMode({ run: { mode: 'team', awaitingReply: true } }, '이거 뭔데?').mode, 'discuss');
});

test('새 요청은 연결된 참여자만 배정하고 단일 작업의 근거 없는 통과를 보류한다', async t => {
  let clear = false;
  const { app, room, calls, send } = await session(t, (o, room) => {
    if (o.stage === 'decide') return clear ? { action: 'resume', taskId: room.tasks[0].id, write: true } : work;
    if (o.taskPhase === 'verify') return clear ? pass : '완료했습니다.\nHABLYU_RESULT done';
    return done;
  }, { coordinator: 'claude', enabledAgents: ['anti','claude','codex'] }, { routingLinks: () => [
    { id: 'anti', installed: false }, { id: 'claude', loggedIn: false }, { id: 'codex', loggedIn: true },
  ] });
  await send('문구를 수정해줘');
  assert.equal(room.coordinator, 'claude');
  assert.equal(room.run.status, 'partial');
  assert.deepEqual(room.tasks.map(t => t.status), ['done', 'unverified']);
  assert.throws(() => app.resolveTask(room, room.tasks[1].id), /검증 단계/u);
  clear = true;
  await send('아까 하던 거 계속해');
  assert.equal(room.run.status, 'done');
  assert.deepEqual(room.tasks.map(t => t.attempts), [1, 2]);
  assert(calls.every(call => call.agent === 'codex'));
  assert.deepEqual(resolveContinuation(room, '아까 하던 거 계속해').taskIds, [room.tasks[0].id]);
});

test('한 단계 작업도 등록된 명령을 실행하고 실패 원인을 수정한 뒤 다시 검증한다', async t => {
  let writes = 0;
  const ctx = await session(t, async o => {
    if (o.stage === 'decide') return work;
    await writeFile(join(o.cwd, 'greeting.txt'), ++writes === 1 ? 'wrong' : 'hello');
    return done;
  }, { verifyCommand: 'grep -qx hello greeting.txt' });
  await ctx.send('인사말을 고쳐줘');
  assert.equal(ctx.room.run.status, 'done');
  assert.deepEqual(ctx.room.run.verification, { ok: true, status: 'passed', attempts: 2, exitCode: 0 });
  assert.deepEqual(ctx.room.tasks.map(t => t.commandGate || false), [false, true]);
  assert.equal(await readFile(join(ctx.dir, 'greeting.txt'), 'utf8'), 'hello');
  assert.equal(writes, 2);
});

test('구현이 막히면 명령을 시작하지 않고 재시도 전까지 검증을 대기시킨다', async t => {
  let commands = 0;
  const { room, send } = await session(t, o => o.stage === 'decide' ? work : '권한 필요\nHABLYU_RESULT blocked permission',
    { verifyCommand: 'npm test' }, { verifyRunner: async () => { commands++; return { ok: true, exitCode: 0 }; } });
  await send('문구 수정해줘');
  assert.equal(commands, 0);
  assert.notEqual(room.run.status, 'done');
  assert.deepEqual(room.tasks.map(t => t.blockedReason), ['permission', 'dependency']);
});

test('검증 도중 추가 수정 요청은 구현자가 처리하고 검증을 다시 받는다', async t => {
  let injected = false;
  const { room, calls, send } = await session(t, (o, room, app) => {
    if (o.stage === 'decide') return work;
    if (o.taskPhase !== 'verify') return done;
    if (!injected) {
      injected = true;
      app.steer(room, '제목도 고쳐줘');
    }
    return pass;
  }, { enabledAgents: ['codex', 'claude'] });
  await send('문구 고쳐줘');
  assert.equal(room.run.status, 'done');
  assert.deepEqual(calls.map(o => [o.agent, o.taskPhase || o.stage]), [
    ['codex','decide'], ['codex','implement'], ['claude','verify'], ['codex','steer-followup'], ['claude','verify'],
  ]);
  assert.match(calls.at(-1).prompt, /제목도 고쳐줘/u);
});

test('자동 작업 중 한도에 걸리면 같은 단계를 인계하고 별도 검증을 유지한다', async t => {
  const { send, room, calls } = await session(t, (o, room, app, agent) => {
    if (o.stage === 'decide') return work;
    if (agent === 'codex') throw Object.assign(Error('계정 사용 한도 도달'), { kind: 'quota', quotaLimited: true });
    return o.taskPhase === 'verify' ? pass : done;
  }, { enabledAgents: ['codex', 'claude', 'anti'] });
  await send('인사말을 수정해줘');
  assert.equal(room.run.status, 'done');
  assert.equal(room.tasks.length, 2);
  const [writer, check] = room.tasks;
  assert.notEqual(writer.agent, 'codex');
  assert.notEqual(writer.agent, check.agent);
  assert.deepEqual(check.dependsOn, [writer.stepId]);
  assert.deepEqual(calls.filter(c => c.taskPhase).map(c => c.agent), ['codex', writer.agent, check.agent]);
  assert.equal(writer.attempts, 2);
  assert.equal(room.run.lastErrorClass, undefined);
});

test('배포 제외 문구나 환경 이름을 배포 요청으로 확대하지 않는다', async t => {
  for (const text of ['배포하지 말고 개발만 진행해', 'release notes 작성해', 'staging 버튼 수정', 'do not deploy']) {
    assert.equal(hasDeployIntent(text), false, text);
  }
  let conflicted = true;
  const { send, calls, room } = await session(t, o => {
    if (o.stage !== 'decide') return o.taskPhase === 'verify' ? pass : done;
    return conflicted ? { ...work, tasks: [{ ...work.tasks[0], instruction: '문구 수정 후 배포해' }] } : work;
  });
  await send('배포하지 말고 문구만 수정해줘');
  assert.equal(room.run.status, 'error');
  assert(!calls.some(o => o.writable));
  conflicted = false;
  await send('배포하지 말고 문구만 수정해줘');
  assert.equal(room.run.status, 'done');
  assert(calls.filter(o => o.writable).every(o => !o.prompt.includes('[배포 직전 필수 절차]')));
});

test('할 일과 질문이 모두 비어 있는 협업 실행은 완료로 기록하지 않는다', async t => {
  const { send, room } = await session(t, o => o.stage === 'decide' ? { action: 'team' } : { message: '준비', questions: [], tasks: [] });
  await send('문구 고쳐줘');
  assert.equal(room.run.status, 'error');
  assert.equal(room.run.stage, '작업 범위 확인 필요');
  assert.equal(room.tasks.length, 0);
});
