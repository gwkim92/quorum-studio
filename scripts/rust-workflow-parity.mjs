// Differential checks use in-memory snapshots. No store, server, Git or agent is started.
import assert from 'node:assert/strict';
import test from 'node:test';
import { buildExecutionWaves, orderPlanSteps } from '../lib/collab-protocol.js';
import { completionPlan } from '../lib/completion-plan.js';
import { createRustWorkflow } from '../lib/rust-workflow.js';
import { invalidateChecks, parallelWave } from '../lib/workflow-execution.js';
import { rankAgents, routeSteps } from '../lib/workflow-routing.js';
import { pickCrossReviewer, pickEscalationAgent, runVerifyLoop, verifiedPass } from '../lib/verify-loop.js';
import { applyRecovery, recoveryPreview } from '../lib/project-recovery.js';
import { rustLibrary } from './rust-binary.mjs';

const workflow = createRustWorkflow(rustLibrary('quorum-workflow'));
const pool = ['codex', 'anti', 'claude'];
const step = (stepId, agent, dependsOn = [], attrs = {}) => ({
  stepId, agent, dependsOn, title: '단계 ' + stepId, instruction: '작업 ' + stepId, ...attrs,
});

test('검증이 먼저 표시되어도 실제 구현 담당자를 결정한 후 독립 검증자를 배정한다', () => {
  const tasks = [step('review', 'codex', ['write'], { phase: 'verify' }), step('write', 'codex')];
  for (const route of [routeSteps, workflow.routeSteps]) {
    const { steps } = route(tasks, {}, ['codex', 'claude']);
    assert.deepEqual(steps.map(s => [s.stepId, s.agent]), [['review', 'claude'], ['write', 'codex']]);
    const links = [{ id: 'codex', loggedIn: false }];
    assert.deepEqual(route(tasks, {}, pool, links).steps.map(s => s.agent), ['claude', 'anti']);
  }
});

test('구형 병렬 계획 순서를 보존하고 단계 재개 시 완료 항목과 명령 검사를 실행 대기열에서 뺀다', () => {
  const legacy = [{ agent: 'codex', dependsOn: ['anti'] }, { agent: 'anti' }, { agent: 'claude' }];
  assert.deepEqual(workflow.buildExecutionWaves(legacy), buildExecutionWaves(legacy));
  const tasks = [step('b', 'codex', ['a'], { status: 'stopped' }),
    step('a', 'codex', [], { status: 'done' }), step('gate', 'codex', ['b'], { commandGate: true })];
  const schedule = workflow.schedule(tasks);
  assert.deepEqual(schedule.ordered.map(s => s.stepId), ['a', 'b', 'gate']);
  assert.equal(schedule.remaining.length, 1);
  assert.equal(schedule.remaining[0], tasks[0]);
  assert.equal(workflow.schedule(tasks.slice(0, 1)), null);
  assert.equal(workflow.verificationGate(tasks, tasks[2], ''), 'wait');
  tasks[0].status = 'done';
  assert.equal(workflow.verificationGate(tasks, tasks[2], ''), 'missing');
  assert.equal(workflow.verificationGate(tasks, tasks[2], 'npm test'), 'ready');
});

test('검증 담당자와 재배정 후보를 구분하고 모순·생략·근거 없는 통과를 보류한다', () => {
  for (const enabled of [[], ['claude'], ['anti', 'anti', 'codex'], pool]) {
    for (const excluded of [[], ['codex'], ['anti', 'claude'], pool]) {
      assert.equal(workflow.pickCrossReviewer(enabled, excluded), pickCrossReviewer(enabled, excluded));
      assert.equal(workflow.pickEscalationAgent(enabled, excluded), pickEscalationAgent(enabled, excluded));
    }
  }
  const evidence = '실패 예시와 skipped 행 표시 확인';
  const report = { verdict: 'PASS', checks: [{ id: 'review', status: 'passed', evidence }] };
  for (const raw of [evidence + '\nVERIFY_VERDICT PASS', report, { ...report, checks: [] },
    { ...report, checks: [...report.checks, { id: 'other', status: 'not_run', evidence }] },
    { ...report, status: 'blocked' }, { ...report, verdict: 'FIX' }]) {
    for (const observed of [[], ['passed'], ['failed'], ['not_run']]) {
      assert.equal(workflow.verifiedPass(raw, observed), verifiedPass(raw, observed));
    }
  }
  assert.equal(workflow.verifiedPass(report), true);
});

test('검증 실패 후 수정 횟수 제한과 중단 신호를 지킨다', async () => {
  for (const stop of ['pass', 'abort', 'limit', 'refused']) {
    const execute = async loop => {
      const controller = new AbortController();
      const actions = [];
      const run = await loop({
        signal: controller.signal, command: 'fixture', maxFixAttempts: 2,
        async runCommand() {
          actions.push('run');
          const ok = stop === 'pass' && actions.length > 1;
          return { ok, exitCode: ok ? 0 : 1 };
        },
        async onFix() {
          actions.push('fix');
          if (stop === 'abort') controller.abort();
          return stop !== 'refused';
        },
      });
      return { actions, run };
    };
    assert.deepEqual(await execute(workflow.runVerifyLoop), await execute(runVerifyLoop));
  }
});

test('복구 승인 키와 미리보기, 재배정 검증, 저장 실패 시 원상 복구가 일치한다', () => {
  const room = {
    id: 'room', workspace: '/example', enabledAgents: pool, verifyCommand: 'npm test',
    tasks: [
      step('prep', 'codex', [], { status: 'done' }),
      step('test', 'codex', ['prep'], { status: 'blocked', phase: 'verify', attempts: 1 }),
      step('gate', 'codex', ['test'], { status: 'blocked', commandGate: true, requiresCommand: true }),
    ].map(t => ({ ...t, id: t.stepId, workflowId: 'plan', session: 'private-session' })),
  };
  const options = { revision: 2, links: pool.map(id => ({ id, loggedIn: id !== 'anti' })) };
  const preview = () => recoveryPreview(room, 'plan', { ...options, workflow });
  const plan = preview();
  assert.deepEqual(plan, recoveryPreview(room, 'plan', options));
  assert.equal(plan.steps[1].suggested, 'claude');
  assert.doesNotMatch(JSON.stringify(plan), /private-session/);
  const tasks = room.tasks;
  const input = { key: plan.key, assignments: [{ id: 'test', agent: 'claude', fresh: true }] };
  const apply = body => applyRecovery(room, preview(), body, () => {
    assert.equal(room.tasks[1].session, null);
    assert.equal(room.tasks[0], tasks[0]);
    throw Error('fixture write failed');
  }, workflow);
  assert.throws(() => apply(input), /fixture write failed/);
  assert.equal(room.tasks, tasks);
  for (const change of [{ id: 'prep' }, { agent: 'anti' }, { fresh: 'yes' }]) {
    assert.throws(() => apply({ ...input, assignments: [{ ...input.assignments[0], ...change }] }), { status: 400 });
  }
  room.fullAccess = true;
  assert.throws(() => apply(input), { status: 409 });
  room.tasks[0].worktree = '/other';
  assert.throws(preview, { status: 409 });
  delete room.tasks[0].worktree;
  delete room.verifyCommand;
  assert.throws(preview, /검증 명령/);
});

// Fixed sequence and explicit case numbers make a mismatch reproducible.
function random(seed) {
  return n => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return Math.floor(seed / 2 ** 32 * n);
  };
}

test('Rust 배정은 모델별 이력, 가용량과 역할별 순위에 따라 기존 담당자 선택을 재현한다', () => {
  const choose = random(7391);
  const now = Date.now();
  const day = 86_400_000;
  const plan = [
    step('edit', 'codex'), step('ui', 'anti', [], { computerUse: true }),
    step('check', 'codex', ['edit', 'ui'], { phase: 'verify' }),
  ];
  for (let i = 0; i < 64; i++) {
    const links = pool.map(id => ({
      id, installed: choose(10) !== 0, loggedIn: choose(10) !== 0,
      connectionIssue: choose(12) === 0 ? 'offline' : '',
      defaultModel: { id: 'gen2' },
      quota: [
        { remaining: choose(101), disabled: choose(4) === 0 },
        { remaining: 0, resetAt: [new Date(now - day).toISOString(), new Date(now + day).toISOString(), 'invalid'][choose(3)] },
      ],
    }));
    const room = {
      preferredModels: { codex: 'gen3' },
      routingSamples: Array.from({ length: 120 }, () => ({
        agent: pool[choose(3)], phase: choose(2) ? 'implement' : 'verify',
        modelId: choose(2) ? 'gen2' : 'gen3', ok: Boolean(choose(2)),
        ms: choose(30000) + 1, at: now - (choose(36) - 1) * day,
        ...(choose(3) && { tokens: choose(2001) }),
      })),
    };
    for (const phase of ['implement', 'verify']) {
      assert.deepEqual(workflow.rankAgents(room, pool, links, phase, now),
        rankAgents(room, pool, links, phase, now), 'rank ' + phase + ' ' + i);
    }
    const expected = routeSteps(plan, room, pool, links);
    assert.deepEqual(workflow.routeSteps(plan, room, pool, links), expected, 'route ' + i);
  }
});

test('Rust는 구형 담당자 참조와 별도 검증 명령, 검증 제목, ID 충돌을 구분한다', () => {
  for (const tasks of [
    [],
    [{ agent: 'codex', title: '작성', instruction: '구현' },
      { agent: 'anti', title: '확인', instruction: '검증', phase: 'verify' }],
    [step('auto-verify', 'codex'), step('auto-verify-2', 'codex', ['auto-verify'], { phase: 'verify' }),
      step('build', 'codex', ['auto-verify-2'])],
    ...['테스트 실행', '테스트 갱신', '검증'].map(instruction => [
      step('a', 'codex'), step('b', 'codex', ['a'], { title: '테스트', instruction }),
    ]),
  ]) {
    for (const options of [{}, { reviewer: 'claude' }, { command: true }]) {
      const before = structuredClone(tasks);
      assert.deepEqual(workflow.completionPlan(tasks, options), completionPlan(before, options));
      assert.deepEqual(tasks, before);
    }
  }
});

test('Rust는 중복 ID, 누락된 단계와 순환을 실행 전에 거부한다', () => {
  for (const tasks of [
    [step(' ', 'codex')], [step('a', 'codex'), step('a', 'anti')],
    [step('a', 'codex', ['b'])], [step('a', 'codex', ['b']), step('b', 'anti', ['a'])],
  ]) {
    assert.equal(orderPlanSteps(tasks), null);
    assert.equal(workflow.orderPlanSteps(tasks), null);
    for (const command of [true, false]) {
      assert.throws(() => completionPlan(tasks, { command }));
      assert.throws(() => workflow.completionPlan(tasks, { command }));
    }
  }
});

function compareNext(remaining, tasks, enabled, parallel) {
  const first = remaining[0];
  const expected = parallel ? parallelWave(remaining, tasks, enabled) : [];
  const blockedBy = (first?.dependsOn || []).filter(id => tasks.find(t => t.stepId === id)?.status !== 'done');
  const decision = workflow.nextStep(remaining, tasks, enabled, parallel);
  assert.deepEqual(decision, { wave: expected, blockedBy, disabled: Boolean(first && !enabled.includes(first.agent)) });
  expected.forEach((task, i) => assert.equal(decision.wave[i], task));
}

test('Rust는 독립 단계만 묶고 검증이나 화면 조작을 넘어서 병렬 실행하지 않는다', () => {
  for (const barrier of [{ phase: 'verify' }, { computerUse: true }]) {
    const tasks = [
      step('a', 'codex'), step('b', 'codex'), step('c', 'anti', ['a']), step('d', 'anti'),
      step('e', 'claude', [], barrier), step('f', 'claude'),
    ].map(t => ({ ...t, status: 'queued' }));
    compareNext(tasks, tasks, pool, true);
    compareNext(tasks, tasks, pool, false);
    compareNext(tasks, tasks, ['anti', 'claude'], true);
    compareNext(tasks.slice(2), tasks, ['claude'], true);
  }
});

test('Rust는 다양한 계획의 검증 범위, 실행 순서, 재시도 대기와 무효화 대상을 보존한다', () => {
  const choose = random(5082);
  for (let i = 0; i < 64; i++) {
    const tasks = [];
    const count = 2 + choose(10);
    for (let j = 0; j < count; j++) {
      const deps = tasks.filter(() => choose(4) === 0).map(t => t.stepId);
      tasks.push(step('s' + j, pool[choose(3)], deps, { phase: choose(3) ? 'implement' : 'verify' }));
    }
    if (i % 2) tasks.reverse();
    const expected = completionPlan(tasks);
    assert.deepEqual(workflow.completionPlan(tasks), expected, 'plan ' + i);
    const ordered = orderPlanSteps(expected);
    const actual = workflow.orderPlanSteps(expected);
    assert.equal(actual.length, ordered.length);
    ordered.forEach((t, j) => assert.equal(actual[j], t, 'order ' + i));
    for (const t of ordered) {
      t.status = ['queued', 'queued', 'done', 'blocked', 'stopped'][choose(5)];
      if (choose(8) === 0) t.attempts = 1;
      if (choose(8) === 0) t.worktree = '/example/snapshot';
    }
    const enabled = pool.slice(0, 1 + choose(3));
    const remaining = ordered.filter(t => t.status !== 'done');
    while (remaining.length) {
      compareNext(remaining, expected, enabled, true);
      remaining.shift();
    }
    compareNext([], expected, enabled, true);
    const original = structuredClone(ordered);
    const index = i % 2 ? ordered.findIndex(t => t.phase !== 'verify') : -1;
    const stale = invalidateChecks(original, original[index]);
    const changed = workflow.invalidateChecks(ordered, ordered[index]);
    assert.deepEqual(ordered, original, 'state ' + i);
    assert.deepEqual(changed, stale, 'stale ' + i);
    changed.forEach((t, j) => assert.equal(t, ordered[original.indexOf(stale[j])]));
  }
});

test('Rust 수정은 허용된 마지막 선행 구현과 그 결과를 검증한 단계만 선택한다', () => {
  const verify = { phase: 'verify' };
  for (const enabled of [pool, ['codex'], ['anti']]) {
    const tasks = [
      step('base', 'codex'), step('proof', 'anti', ['base'], verify),
      step('build', 'claude', ['proof']), step('sign', 'claude', ['build'], { pendingIntegration: true }),
      step('test', 'anti', ['build'], verify), step('other', 'anti'),
      step('independent', 'codex', ['other'], verify),
      step('gate', 'codex', ['sign'], { ...verify, commandGate: true }),
      step('check', 'anti', ['sign', 'test'], verify),
    ].map(t => ({ ...t, status: t.stepId === 'check' ? 'blocked' : 'done' }));
    const expected = structuredClone(tasks);
    const writerId = enabled.includes('claude') ? 'build' : enabled.includes('codex') ? 'base' : null;
    const writer = expected.find(t => t.stepId === writerId);
    const stale = writer ? invalidateChecks(expected, writer) : [];
    const result = workflow.repair(tasks, tasks.at(-1), enabled);
    assert.equal(result.writer, tasks.find(t => t.stepId === writerId) || null);
    assert.deepEqual(result.stale, stale);
    assert.deepEqual(tasks, expected);
    result.stale.forEach((t, i) => assert.equal(t, tasks[expected.indexOf(stale[i])]));
  }
});
