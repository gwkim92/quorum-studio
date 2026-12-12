import assert from 'node:assert/strict';
import test from 'node:test';
import { recoveryPreview, applyRecovery, unfinishedPlans } from '../lib/project-recovery.js';

function roomFixture() {
  const task = (id, agent, status, dependsOn = []) => ({
    id, workflowId: 'plan', stepId: id, agent, title: id, instruction: id, status, dependsOn, messages: [],
  });
  return {
    id: 'room', workspace: '/project', tasks: [
      task('a', 'codex', 'done'), { ...task('b', 'codex', 'blocked', ['a']), phase: 'verify' },
      { ...task('c', 'claude', 'blocked', ['b']), blockedReason: 'dependency' },
      { ...task('gate', 'codex', 'blocked', ['a','b','c']), commandGate: true, requiresCommand: true },
    ], verifyCommand: 'npm test', enabledAgents: ['claude','codex','anti'],
  };
}
const preview = (room, links = []) => recoveryPreview(room, 'plan', { revision: 0, links });
const link = id => ({ id, loggedIn: true, installed: true });

test('재개 추천은 독립 검증, 한도, 로그인, 계정별 제한과 검증 명령을 고려한다', () => {
  const room = roomFixture();
  const links = [link('codex'), link('claude'), { ...link('anti'), loggedIn: false }];
  const plan = preview(room, links);
  assert.equal(plan.steps[1].suggested, 'claude');
  assert.equal(plan.steps[2].suggested, 'claude');
  assert.ok(plan.steps[3].fixed && plan.steps[3].gate);
  assert.equal(plan.team.find(a => a.id === 'anti').reason, '로그인 필요');
  assert.deepEqual(plan.steps[3].waiting, ['b','c']);
  links[1].quota = [{remaining: 0}];
  assert.equal(preview(room, links).steps[1].suggested, 'codex');
  room.limitedAgents = { codex: { profile:'default', at: new Date().toISOString() } };
  assert.equal(preview(room, links).steps[1].suggested, '');
  assert.equal(recoveryPreview(room, 'plan', { revision: 0, links, account: () => ({ profile:'alternate' }) }).steps[1].suggested, 'codex');
  delete room.verifyCommand;
  assert.throws(() => preview(room), /검증 명령/);
});

test('재개 전 변경된 권한과 담당자, 사본 혼합, 순환, 누락은 실행을 차단한다', () => {
  const room = roomFixture();
  const plan = preview(room);
  const input = {key: plan.key, assignments: [{id:'b',agent:'claude',fresh:false},{id:'c',agent:'codex',fresh:true}]};
  const attempt = () => applyRecovery(room, preview(room), input, () => assert.fail('started'));
  room.fullAccess = true;
  assert.throws(attempt, {status:409});
  delete room.fullAccess;
  room.tasks[1].agent = 'anti';
  assert.throws(attempt, {status:409});
  room.tasks[0].worktree = '/other';
  assert.throws(attempt, /폴더/);
  delete room.tasks[0].worktree;
  room.tasks[1].dependsOn = ['c'];
  assert.throws(attempt, /순환/);
  room.tasks[1].dependsOn = ['missing'];
  assert.throws(attempt, /누락/);
});

test('프로젝트의 여러 중단 계획을 최신순으로 표시하고 완료 계획과 실행 중 단계는 제외한다', () => {
  const room = roomFixture();
  room.tasks.push({...room.tasks[2], workflowId:'next'}, {...room.tasks[0], workflowId:'done'},
    {...room.tasks[1], workflowId:'active', status:'running'});
  assert.deepEqual(unfinishedPlans(room).map(p => p.id), ['next','plan']);
  room.tasks[1].instruction = 'token=private';
  room.verifyCommand = 'secret=abc npm test';
  assert.doesNotMatch(JSON.stringify(preview(room)), /private|secret=abc/);
});

test('재배정 검토 이후 간접 선행 세션의 검증 방식이 바뀌면 이전 승인을 거부한다', () => {
  const room = { ...roomFixture(), prerequisites: ['b'] };
  const source = { id: 'a', workspace: room.workspace };
  const middle = { id: 'b', workspace: room.workspace, prerequisites: ['a'] };
  const data = { rooms: [room, source, middle] };
  const review = () => recoveryPreview(room, 'plan', { revision: 0, links: [], data });
  const old = review();
  source.run = { id: 'new', mode: 'work', status: 'done' };
  assert.equal(review().key, old.key);
  source.outputFiles = ['proof.txt'];
  assert.throws(() => applyRecovery(room, review(), { key: old.key }, assert.fail), { status: 409 });
});
