import test from 'node:test';
import assert from 'node:assert/strict';
import { completionPlan } from '../lib/completion-plan.js';
import { cleanTasks, orderPlanSteps } from '../lib/collab-protocol.js';

const task = (agent, title = '작업') => ({ agent, title, instruction: title + ' 수행' });
const step = (stepId, dependsOn = [], phase) => ({
  ...task('codex', stepId), stepId, dependsOn, ...(phase && { phase }),
});

test('한 명의 단일 작업도 검증을 거치며 명시한 검증자를 우선한다', () => {
  const original = Object.freeze({ ...task('codex'), computerUse: true, id: 'approved' });
  const [work, check] = completionPlan([original]);
  assert.deepEqual(work, { ...original, stepId: 'codex', dependsOn: [] });
  assert.notEqual(work, original);
  assert.equal(check.agent, 'codex');
  assert.equal(check.phase, 'verify');
  assert.equal(check.automaticCheck, true);
  assert.deepEqual(check.dependsOn, ['codex']);
  assert.equal(check.computerUse, undefined);
  assert.equal(completionPlan([original], { reviewer: 'claude' })[1].agent, 'claude');
  assert.deepEqual(completionPlan([work, check]), [work, check]);
});

test('기존 담당자 ID와 구현 뒤 검증 순서를 모두 보존한다', () => {
  const legacy = cleanTasks([
    { ...task('anti'), phase: 'verify', dependsOn: ['claude'] },
    { ...task('claude'), dependsOn: ['codex'] },
    task('codex'),
  ], ['anti', 'claude', 'codex']);
  const plan = completionPlan(legacy);
  assert.deepEqual(plan.map(item => item.dependsOn), [['claude', 'codex'], ['codex'], []]);
  assert.deepEqual(orderPlanSteps(plan).map(item => item.agent), ['codex', 'claude', 'anti']);
  assert.deepEqual(legacy[0].dependsOn, ['claude']);
  assert.equal(plan[0].automaticCheck, undefined);
});

test('부분 검증의 선행 범위만 보완하고 간접 의존과 입력 순서를 유지한다', () => {
  const original = [
    step('setup'), step('build', ['setup']),
    step('play', ['build'], 'verify'), step('docs'),
  ];
  Object.freeze(original[2].dependsOn);
  const plan = completionPlan(original);
  assert.deepEqual(plan.map(item => item.stepId), ['setup', 'build', 'play', 'docs']);
  assert.deepEqual(plan[2], { ...original[2], dependsOn: ['build', 'docs'] });
  assert.deepEqual(orderPlanSteps(plan).map(item => item.stepId), ['setup', 'build', 'docs', 'play']);
});

test('이미 모든 구현을 검증하면 별도 검증의 독립 범위를 넓히지 않는다', () => {
  const original = [step('a'), step('b'), step('both', ['a', 'b'], 'verify'), step('only-a', ['a'], 'verify')];
  assert.deepEqual(completionPlan(original), original);
});

test('중간 검증은 순환 없이 유지하고 자동 검증 ID의 충돌을 피한다', () => {
  const original = [
    step('auto-verify'), step('auto-verify-2', ['auto-verify'], 'verify'), step('package', ['auto-verify-2']),
  ];
  const plan = completionPlan(original);
  assert.deepEqual(plan.slice(0, 3), original);
  assert.equal(plan[3].automaticCheck, true);
  assert.deepEqual(plan[3].dependsOn, ['auto-verify', 'package']);
  assert.equal(orderPlanSteps(plan).length, 4);
});

test('지시 언어에 관계없이 phase를 명시한 검증 단계만 최종 검사로 재사용한다', () => {
  for (const [title, instruction] of [['테스트', '검증'], ['verify', 'run tests'], ['確認', '確認する']]) {
    const last = { ...step('check', ['build']), title, instruction };
    const plan = completionPlan([step('build'), last]);
    assert.equal(plan.length, 3);
    assert.equal(plan[1].phase, undefined);
    assert.deepEqual(plan[2].dependsOn, ['build', 'check']);
    const declared = completionPlan([step('build'), { ...last, phase: 'verify' }]);
    assert.equal(declared.length, 2);
    assert.equal(declared[1].instruction, instruction);
  }
});

test('이전 형식과 테스트 코드 변경 과제는 제목만 보고 검증으로 바꾸지 않는다', () => {
  const legacy = completionPlan([task('codex'), { ...task('claude', '테스트'), instruction: '검증' }]);
  assert.equal(legacy[1].phase, undefined);
  assert.deepEqual(legacy[2].dependsOn, ['codex', 'claude']);
  for (const instruction of ['테스트 갱신', '테스트 추가', '테스트 작성', '테스트 실행 후 수정']) {
    const plan = completionPlan([step('build'), { ...step('테스트', ['build']), instruction }]);
    assert.equal(plan[1].phase, undefined);
    assert.equal(plan[2].automaticCheck, true);
    assert.deepEqual(plan[2].dependsOn, ['build', '테스트']);
  }
});

test('검증 명령이 있거나 검증만 요청한 경우 자동 에이전트 단계를 추가하지 않는다', () => {
  const original = [step('build')];
  assert.deepEqual(completionPlan(original, { command: true }), original);
  const verify = [step('check', [], 'verify')];
  assert.deepEqual(completionPlan(verify), verify);
  assert.deepEqual(completionPlan([]), []);
});

test('잘못된 단계 참조와 순환은 검증 명령 여부와 관계없이 거부한다', () => {
  for (const tasks of [
    [step('x'), step('x')],
    [step('x'), task('claude')],
    [step('x', ['y'])],
    [step('x', 'y'), step('y')],
    [step('x', ['y']), step('y', ['x'])],
    [{ ...task('claude'), dependsOn: ['codex'] }, { ...task('codex'), phase: 'verify' }],
  ]) {
    for (const command of [true, false]) assert.throws(() => completionPlan(tasks, { command }), /선행 단계/u);
  }
});
