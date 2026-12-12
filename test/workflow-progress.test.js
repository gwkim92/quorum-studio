import assert from 'node:assert/strict';
import test from 'node:test';
import { composeStage, isTaskRunning, runTasks, workflowGroups, workflowProgress } from '../public/layout-rules.js';

function steps(statuses, workflowId = 'plan') {
  return statuses.map((status, index) => ({
    id: workflowId + index, workflowId, stepId: 's' + index, title: '단계 ' + (index + 1), agent: 'codex',
    createdAt: '2026-01-01', status, dependsOn: index ? ['s' + (index - 1)] : [],
  }));
}

test('계획 재개 시 생성 시각에 관계없이 같은 계획만 원래 순서로 표시하고 완료 수를 유지한다', () => {
  const tasks = steps(['done', 'done', 'running', ...Array(8).fill('queued')]);
  const old = steps(['blocked'], 'old');
  const run = { startedAt: '2026-02-01', status: 'running', workflowId: 'plan', taskIds: [...tasks, ...old].map(t => t.id) };
  const data = [...tasks, ...old].reverse();
  const selected = runTasks(run, data);
  assert.deepEqual(selected, tasks);
  const plan = workflowProgress(selected);
  assert.equal(plan.current.number, 3);
  assert.equal(plan.focus.task.id, tasks[2].id);
  assert.equal(plan.done, 2);
  assert.equal(plan.waiting, 8);
  assert.equal(plan.total, 11);
  assert.deepEqual(tasks.filter(t => isTaskRunning(run, t)), [tasks[2]]);
  assert.equal(isTaskRunning({ ...run, status: 'stopped' }, tasks[2]), false);
  assert.equal(isTaskRunning({ status: 'running', taskIds: ['prior'] }, { id: 'prior' }), true);
});

test('같은 담당자와 단계 ID를 쓰는 다른 계획은 서로의 대기와 완료 수에 영향을 주지 않는다', () => {
  const old = steps(['blocked', 'blocked'], 'old');
  const current = steps(['done', 'running']);
  const groups = workflowGroups([...old, { id: 'legacy' }, ...current]);
  assert.equal(groups.size, 2);
  assert.deepEqual(workflowProgress(groups.get('old')).issues.map(s => s.number), [1]);
  assert.equal(workflowProgress(groups.get('plan')).waiting, 0);
  assert.equal(workflowProgress(groups.get('plan')).done, 1);
});

test('독립 단계가 실행 중이면 별도로 표시하고 대기하는 후속 단계는 중복해서 보류로 세지 않는다', () => {
  const tasks = steps(['done', 'error', 'blocked', 'running', 'queued']);
  tasks[3].dependsOn = [];
  tasks[4].dependsOn = ['s1', 's3'];
  const plan = workflowProgress(tasks);
  assert.deepEqual(plan.issues.map(s => s.number), [2]);
  assert.equal(plan.focus.number, 4);
  assert.equal(plan.waiting, 2);
  assert.deepEqual(plan.steps[4].pending, ['s1', 's3']);
  tasks[3].status = 'done';
  assert.equal(workflowProgress(tasks).focus.number, 2);
  const summary = composeStage({ run: { status: 'partial', stage: '확인 필요', workflowId: 'plan' }, tasks });
  assert.equal(summary.text, '계획 2/5단계 완료 · 1개 확인 필요 · 2개 선행 단계 대기');
  assert.equal(summary.failed, true);
});

test('선행 단계 수동 완료 후 종속 단계가 재개 가능해지고 누락된 선행 단계는 계속 대기한다', () => {
  const tasks = steps(['blocked', 'blocked', 'stopped']);
  tasks[1].blockedReason = 'dependency';
  assert.equal(workflowProgress(tasks).waiting, 2);
  tasks[0].status = 'done';
  const plan = workflowProgress(tasks);
  assert.equal(plan.focus.number, 2);
  assert.equal(plan.focus.state, 'ready');
  assert.equal(plan.issues.length, 0);
  tasks[1].dependsOn = ['missing'];
  assert.equal(workflowProgress(tasks).waiting, 2);
});

test('완료된 계획에는 재개할 단계가 없다', () => {
  const plan = workflowProgress(steps(['done', 'done']));
  assert.equal(plan.focus, undefined);
  assert.equal(plan.done, plan.total);
});

test('실행 상태는 권한 요청과 장시간 무응답, 모델 대기, 정상 작업을 구분한다', async () => {
  const { executionHealth } = await import('../public/layout-rules.js');
  const run = { status: 'running', progress: {
    codex: { kind: 'executing', health: 'stalled' }, claude: { kind: 'waiting' }, anti: { kind: 'editing' },
  } };
  assert.deepEqual(executionHealth(run).map(s => s.state), ['stalled', 'waiting', 'active']);
  run.mcpPermissions = [{agent:'codex'}];
  assert.equal(executionHealth(run)[0].state, 'approval');
  run.status = 'stopped';
  assert.deepEqual(executionHealth(run), []);
});
