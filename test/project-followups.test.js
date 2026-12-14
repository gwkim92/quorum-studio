import test from 'node:test';
import { workflow } from '../scripts/workflow-test-env.mjs';
import assert from 'node:assert/strict';
import { createFollowupQueue } from '../lib/project-followups.js';
import { writeConditions } from '../lib/project-coordination.js';

const done = id => ({ id, status: 'done', mode: 'work' });

function fixture(overrides = {}) {
  const room = id => ({ id, workspace: '/repo', name: id, messages: [], tasks: [] });
  const a = room('a'), b = room('b'), c = room('c');
  b.prerequisites = ['a'];
  c.prerequisites = ['b'];
  const calls = [];
  const store = { data: { rooms: [a,b,c] }, save() {} };
  const collaboration = {
    isActive: () => false, activeRuns: () => [], mcpAllowed: () => [],
    start(target, { followupId, text }) {
      assert.equal(target.followup.id, followupId);
      const inputRuns = writeConditions(store.data, target).state.required.map(({ id, runId }) => ({ id, runId }));
      target.run = { ...done(target.id + '-new'), inputRuns };
      target.followup = { id: followupId, status: 'done' };
      calls.push([target.id, text]);
    },
  };
  const options = { sessionPolicy: workflow?.session, store, collaboration, publish() {}, checkWorkspace: async () => {}, profiles: () => [], ...overrides };
  const q = createFollowupQueue(options);
  const book = (room, trigger = 'ready') => q.schedule(room, { key: q.preview(room).key, trigger, text: room.id });
  return { a, b, c, calls, store, collaboration, options, q, book };
}

test('예약은 선행 실패 때 대기하고 새 완료 기록을 받은 뒤 순서대로 한 번만 실행한다', async () => {
  const { a, b, c, calls, q, book } = fixture();
  a.run = { ...done('old'), status: 'error' };
  book(b);
  book(c);
  await q.tick();
  assert.match(b.followup.reason, /미완료/);
  assert.match(c.followup.reason, /예약 대기/);
  a.run = done('new');
  await Promise.all([q.tick(), q.tick()]);
  await q.tick();
  assert.deepEqual(calls, [['b','b'], ['c','c']]);
  assert.equal(c.run.inputRuns[0].runId, b.run.id);
});

test('새 결과 옵션은 이미 완료된 모든 입력의 갱신과 다른 쓰기 작업의 종료를 기다린다', async () => {
  const { a, b, c, q, calls, book, collaboration } = fixture();
  a.run = done('a0');
  b.run = done('b0');
  b.prerequisites = [];
  c.prerequisites = ['a','b'];
  book(c, 'next');
  a.run = done('a1');
  await q.tick();
  assert.match(c.followup.reason, /b · 다음/);
  b.run = done('b1');
  collaboration.activeRuns = () => [{ workspace: '/repo', writable: true }];
  await q.tick();
  assert.equal(calls.length, 0);
  collaboration.activeRuns = () => [];
  await q.tick();
  assert.equal(calls.length, 1);
});

test('설정, 계정, 프로젝트 기준, 계획과 연결 변경은 실행을 보류한다', async () => {
  for (const change of [
    f => { f.b.fullAccess = true; }, f => { f.b.preferredModels = { codex: 'changed' }; },
    f => { f.b.plan = { status: 'pending', id: 'p' }; }, f => { f.a.verifyCommand = 'changed'; },
    f => { f.store.data.projects = { '/repo': { brief: { revision: 2 } } }; },
    f => { f.b.prerequisites = []; }, f => { f.store.data.rooms.shift(); }, f => { f.account.push('new'); },
  ]) {
    const account = [];
    const f = fixture({ profiles: () => account });
    f.a.run = done('a1');
    f.book(f.b);
    change({ ...f, account });
    await f.q.tick();
    assert.equal(f.b.followup.status, 'held');
    assert.equal(f.calls.length, 0);
  }
});

test('예약 중단, 삭제, 종료 및 승인 변경이 비동기 검사보다 우선한다', async () => {
  for (const action of ['cancel', 'close', 'remove', 'edit']) {
    const gate = Promise.withResolvers();
    const { a, b, q, store, book, calls } = fixture({ checkWorkspace: () => gate.promise });
    a.run = done('a1');
    const job = book(b);
    const check = q.tick();
    if (action === 'cancel') q.cancel(b, job.id);
    if (action === 'close') q.close();
    if (action === 'remove') store.data.rooms.splice(1,1);
    if (action === 'edit') b.notes = '신규 지시';
    gate.resolve();
    await check;
    assert.equal(calls.length, 0);
  }
});

test('재시작이나 복원 후 자동 실행하지 않으며 이전 예약의 취소가 새 승인을 덮어쓰지 않는다', async () => {
  const { a, b, q, options, calls, book } = fixture();
  const first = book(b);
  q.close();
  a.run = done('a1');
  const restored = createFollowupQueue(options);
  await restored.tick();
  assert.equal(b.followup.status, 'held');
  assert.equal(calls.length, 0);
  const review = restored.preview(b);
  assert.equal(review.draft, 'b');
  restored.schedule(b, { key: review.key, text: 'rearmed', trigger: 'ready' });
  assert.throws(() => restored.cancel(b, first.id), { status: 409 });
  await restored.tick();
  assert.deepEqual(calls, [['b','rearmed']]);
});

test('가져온 계획, 승인 누락, 오래된 검토 화면과 저장 실패는 예약을 남기지 않는다', async () => {
  const { a, b, q, store, book } = fixture();
  b.plan = { id: 'p', workspace: b.workspace, status: 'pending', tasks: [], transfer: {} };
  assert.throws(() => q.preview(b), /직접/);
  delete b.plan.transfer;
  assert.throws(() => book(b), { status: 400 });
  const { key } = q.preview(b);
  a.run = done('new');
  assert.throws(() => q.schedule(b, { key, trigger: 'ready', approvePlan: true }), { status: 409 });
  delete b.plan;
  store.save = () => { throw Error('disk'); };
  assert.throws(() => book(b), /disk/);
  assert.equal(b.followup, undefined);
});

test('중간 예약을 취소해도 이전 결과로 다음 예약을 실행하지 않는다', async () => {
  const { a, b, c, q, book, calls } = fixture();
  a.run = done('a1');
  b.run = { ...done('b1'), inputRuns: [{ id: 'a', runId: 'a1' }] };
  const job = book(b, 'next');
  book(c);
  q.cancel(b, job.id);
  await q.tick();
  assert.match(c.followup.reason, /다음 완료/);
  assert.equal(calls.length, 0);
  b.run = { ...b.run, id: 'b2' };
  await q.tick();
  assert.equal(calls.length, 1);
});

test('보류된 예약의 검토 화면을 연 뒤 취소하면 이전 화면에서 재예약할 수 없다', async () => {
  const { b, q, book } = fixture();
  b.verifyCommand = 'token=private npm test';
  const job = book(b);
  b.fullAccess = true;
  await q.tick();
  const old = q.preview(b);
  assert.doesNotMatch(JSON.stringify(old), /token=private/);
  q.cancel(b, job.id);
  assert.throws(() => q.schedule(b, { key: old.key, trigger: 'ready', text: '작업' }), { status: 409 });
});
