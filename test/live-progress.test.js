// 진행 중 과제 표시: 서버가 활동 대상(detail)을 실시간 갱신에 싣고, 과제 순서·완료·실패·중단을 그대로 전하는지 확인한다.
import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, rm } from 'node:fs/promises';
import { setTimeout as wait } from 'node:timers/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { openStore } from '../lib/store.js';
import { createCollaboration } from '../lib/collaboration.js';

async function until(check) {
  for (let i = 0; i < 200; i++) {
    if (check()) return;
    await wait(20);
  }
  assert.fail('Run did not settle in time');
}

async function sandbox(t) {
  const directory = await mkdtemp(join(tmpdir(), 'quorum-live-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  return { store: openStore(directory), emptyWorkspace: directory, directory };
}

function liveRoom(store, id, workspace) {
  const room = { id, name: id, workspace, demo: false, sessions: {}, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  return room;
}

const plan = [
  { agent: 'claude', title: '화면 정리', instruction: '페이지를 정리하세요.' },
  { agent: 'codex', title: '테스트 보강', instruction: '테스트를 보강하세요.' },
  { agent: 'anti', title: '흐름 확인', instruction: '사용자 흐름을 확인하세요.' },
];

test('활동 대상이 진행 상태와 trace 갱신에 실리고, 과제 순서·완료·실패가 그대로 전달된다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'live-tasks', args.directory);
  const deltas = [];
  const seen = [];
  const app = createCollaboration({
    ...args,
    publish() {},
    publishDelta(_roomId, delta) { deltas.push(structuredClone(delta)); },
    snapshot: async () => ({ kind: 'not-git' }),
    async provider(agent, options) {
      if (options.stage !== 'work') return '정리했습니다.';
      // 이 과제가 도는 동안의 과제 상태 순서를 기록한다.
      seen.push({ agent, statuses: room.tasks.map(task => task.status) });
      options.onActivity('editing');
      options.onTrace({ kind: 'editing', label: '파일 수정', detail: '/repo/app/' + agent + '/page.tsx' });
      options.onActivity('waiting');
      const progress = structuredClone(room.run.progress[agent]);
      seen.at(-1).progress = progress;
      options.onText('{"message":"' + agent + ' 결과를 쓰는 중');
      if (agent === 'anti') return JSON.stringify({ message: '막혔습니다.', status: 'blocked' });
      return JSON.stringify({ message: agent + ' 완료', status: 'done' });
    },
  });
  app.start(room, { text: '세 과제를 진행해 주세요.', mode: 'work', selection: plan.map(item => ({ ...item })) });
  await until(() => !['running', 'stopping'].includes(room.run.status));

  // 과제는 계획 순서대로 하나씩 돈다.
  assert.deepEqual(seen.map(item => [item.agent, item.statuses]), [
    ['claude', ['running', 'queued', 'queued']],
    ['codex', ['done', 'running', 'queued']],
    ['anti', ['done', 'done', 'running']],
  ]);
  // 활동이 '모델 응답 대기'로 바뀌어도 같은 턴 안에서는 마지막 대상(파일 경로)을 이어서 둔다.
  const claudeTask = room.tasks.find(task => task.agent === 'claude');
  const during = seen.find(item => item.agent === 'claude').progress;
  assert.equal(during.kind, 'waiting');
  assert.equal(during.taskId, claudeTask.id);
  assert.equal(during.detail, '/repo/app/claude/page.tsx');
  assert.equal(during.detailKind, 'editing');
  assert.ok(Number.isFinite(Date.parse(during.detailAt)));

  // trace 갱신에 담당·진행 상태(대상 포함)가 함께 실린다.
  const traceDelta = deltas.find(delta => delta.type === 'trace' && delta.taskId === claudeTask.id);
  assert.equal(traceDelta.agent, 'claude');
  assert.equal(traceDelta.progress.detail, '/repo/app/claude/page.tsx');
  assert.equal(traceDelta.progress.taskId, claudeTask.id);
  assert.equal(traceDelta.trace.at(-1).detail, '/repo/app/claude/page.tsx');
  // 활동 갱신에도 대상이 남아 있다.
  assert(deltas.some(delta => delta.type === 'activity' && delta.agent === 'claude' && delta.progress.kind === 'waiting'
    && delta.progress.detail === '/repo/app/claude/page.tsx'));

  // 완료·보류가 과제 상태와 결과 메시지로 전달된다.
  assert.deepEqual(room.tasks.map(task => [task.agent, task.status]), [['claude', 'done'], ['codex', 'done'], ['anti', 'blocked']]);
  const results = room.messages.filter(item => item.taskId && item.runId === room.run.id);
  assert.deepEqual(results.map(item => [item.author, Boolean(item.error)]), [['claude', false], ['codex', false], ['anti', true]]);
  assert.equal(room.run.status, 'partial');
  assert.equal(room.run.progress.anti.kind, 'blocked');
  assert.equal(room.run.stage, '완료 · 일부 확인 필요');
});

test('다른 턴으로 넘어가면 대상을 지우고, 저장 형식은 그대로 다시 읽힌다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'live-store', args.directory);
  const app = createCollaboration({
    ...args,
    publish() {},
    publishDelta() {},
    snapshot: async () => ({ kind: 'not-git' }),
    async provider(agent, options) {
      if (options.stage === 'work') options.onTrace({ kind: 'executing', label: '명령 실행', detail: 'npm test' });
      return options.stage === 'summary' ? '정리했습니다.' : JSON.stringify({ message: '완료', status: 'done' });
    },
  });
  app.start(room, { text: '두 과제', mode: 'work', selection: plan.slice(0, 2).map(item => ({ ...item })) });
  await until(() => !['running', 'stopping'].includes(room.run.status));
  // 코덱은 과제를 마친 뒤 결과 정리(summary) 턴을 했으므로 과제 턴의 대상이 남지 않는다.
  assert.equal(room.run.progress.codex.phase, 'summary');
  assert.equal(room.run.progress.codex.detail, undefined);
  // 클로는 과제 턴에서 끝났으므로 마지막 대상을 갖고 있다.
  assert.equal(room.run.progress.claude.detail, 'npm test');

  const reopened = openStore(args.directory).data.rooms.find(item => item.id === room.id);
  // 저장된 과제와 메시지 모양은 그대로다(새 필드는 run.progress의 detail·detailKind·detailAt뿐).
  assert.deepEqual(Object.keys(reopened.tasks[0]).sort(), Object.keys(room.tasks[0]).sort());
  const trace = reopened.tasks[0].messages.find(item => item.trace)?.trace;
  assert.deepEqual(Object.keys(trace[0]).sort(), ['at', 'detail', 'kind', 'label']);
  assert.equal(reopened.run.progress.claude.detail, 'npm test');
  // 대상이 없는 예전 진행 상태도 그대로 읽힌다.
  delete reopened.run.progress.claude.detail;
  assert.equal(typeof reopened.run.progress.claude.kind, 'string');
});

test('중단하면 진행 중 과제는 중단, 시작 전 과제도 중단으로 남고 결과 메시지는 시작한 과제에만 있다', async t => {
  const args = await sandbox(t);
  const room = liveRoom(args.store, 'live-stop', args.directory);
  let app;
  app = createCollaboration({
    ...args,
    publish() {},
    publishDelta() {},
    snapshot: async () => ({ kind: 'not-git' }),
    async provider(agent, options) {
      if (agent === 'claude') return JSON.stringify({ message: '완료', status: 'done' });
      options.onTrace({ kind: 'reading', label: '파일 확인', detail: 'src/a.js' });
      setTimeout(() => app.stop(room), 10);
      await new Promise((resolve, reject) => options.signal.addEventListener('abort', () => reject(options.signal.reason), { once: true }));
    },
  });
  app.start(room, { text: '세 과제', mode: 'work', selection: plan.map(item => ({ ...item })) });
  await until(() => room.run.status === 'stopped' && room.run.endedAt);
  assert.deepEqual(room.tasks.map(task => [task.agent, task.status, task.attempts]), [
    ['claude', 'done', 1], ['codex', 'stopped', 1], ['anti', 'stopped', 0],
  ]);
  const results = room.messages.filter(item => item.taskId);
  assert.deepEqual(results.map(item => [item.author, item.failure?.kind || 'ok']), [['claude', 'ok'], ['codex', 'stopped']]);
  assert.equal(room.run.progress.codex.kind, 'stopped');
  assert.equal(room.run.progress.codex.detail, 'src/a.js');
});
