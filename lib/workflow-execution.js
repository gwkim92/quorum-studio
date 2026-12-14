import {
  applyWorktreePatch, commitWorktreeChanges, createTaskWorktree, hasWorkflowEdits,
  removeTaskWorktree, workflowBase,
} from './git-checkpoints.js';
import { orderPlanSteps } from './collab-protocol.js';

export function awaitingIntegration(steps) {
  return steps.some(step => step.pendingIntegration && step.worktree);
}

export function releaseTaskWorktree(step) {
  delete step.worktree;
  if (!step.pendingIntegration) return;
  delete step.pendingIntegration;
  step.session = null;
  delete step.accountSessions;
  delete step.context;
}

// The topological order is stable. Only newly queued independent implementation
// steps with distinct owners may share a wave. Retry sessions keep their own cwd.
export function parallelWave(remaining, steps, enabled) {
  const used = new Set();
  const wave = [];
  const done = new Set(steps.filter(step => step.status === 'done').map(step => step.stepId));
  for (const step of remaining) {
    if (step.phase === 'verify' || step.computerUse) break;
    if (used.has(step.agent) || !enabled.includes(step.agent) || step.attempts || step.worktree ||
        step.status !== 'queued' || step.dependsOn?.some(id => !done.has(id))) continue;
    used.add(step.agent);
    wave.push(step);
  }
  return wave[0] === remaining[0] && wave.length > 1 ? wave : [];
}

export async function runIsolatedWave({ workspace, wave, signal, save, execute, report }) {
  const allocated = [];
  let base;
  try {
    base = await workflowBase(workspace);
    if (!base) return false;
    for (const step of wave) {
      signal.throwIfAborted();
      const wt = await createTaskWorktree(workspace, step.id, { index: allocated.length, baseCommit: base, signal });
      allocated.push({ wt, step });
    }
  } catch {
    for (const { wt } of allocated) await removeTaskWorktree(workspace, wt.root, wt.branch);
    signal.throwIfAborted();
    return false;
  }
  for (const { wt, step } of allocated) {
    step.worktree = wt.root;
    step.pendingIntegration = true;
  }
  save();
  // Always join every writer before integration, failure handling, or shutdown.
  const results = await Promise.allSettled(allocated.map(({ wt, step }) => execute(step, wt.path)));
  for (const [index, { wt, step }] of allocated.entries()) {
    const settled = results[index];
    let result = settled.status === 'fulfilled' ? settled.value : {
      id: step.agent, ok: false, taskStatus: 'error', text: '격리 작업 실행 오류',
    };
    try {
      if (signal.aborted || !result.ok) {
        if (await hasWorkflowEdits(wt.root, base)) throw Error('미반영 변경이 남아 있습니다.');
        step.status = signal.aborted ? 'stopped' : result.taskStatus || 'error';
      } else {
        await commitWorktreeChanges(wt.path, 'Quorum: ' + step.title);
        signal.throwIfAborted();
        const leftover = await hasWorkflowEdits(wt.root, 'HEAD');
        if (leftover) throw Error('자동 반영할 수 없는 변경이 있습니다.');
        await applyWorktreePatch(workspace, wt.root, base);
        step.status = 'done';
      }
    } catch (error) {
      step.status = 'blocked';
      step.blockedReason = 'conflict';
      step.waitingFor = '작업 사본 확인 필요 · ' + String(error.message).slice(0, 240);
      result = { ...result, ok: false, taskStatus: 'blocked', blockedReason: 'conflict', text: step.waitingFor };
      report(step, result);
      continue;
    }
    releaseTaskWorktree(step);
    report(step, result);
    await removeTaskWorktree(workspace, wt.root, wt.branch);
  }
  signal.throwIfAborted();
  return true;
}

// Traverse the declared dependencies, including intermediate implementation
// tasks. Never repeat a write when refreshing verification evidence.
export function invalidateChecks(ordered, writer) {
  const affected = new Set(writer ? [writer.stepId] : []);
  const stale = [];
  for (const step of ordered) {
    if (writer && !step.dependsOn?.some(id => affected.has(id))) continue;
    affected.add(step.stepId);
    if (step.phase !== 'verify' || step.commandGate || step.status !== 'done') continue;
    stale.push(step);
  }
  return markStale(stale);
}

export function markStale(stale) {
  for (const step of stale) {
    step.status = 'unverified';
    step.waitingFor = '수정된 결과 재검증 필요';
  }
  return stale;
}

export function pendingDependencies(task, steps) {
  return (task.dependsOn || []).filter(id => steps.find(step => step.stepId === id)?.status !== 'done');
}

export function schedule(steps) {
  const ordered = orderPlanSteps(steps);
  return ordered && { ordered, remaining: ordered.filter(step => !step.commandGate && step.status !== 'done') };
}

export function nextStep(remaining, steps, enabled, parallel) {
  const first = remaining[0];
  return {
    wave: parallel ? parallelWave(remaining, steps, enabled) : [],
    blockedBy: first ? pendingDependencies(first, steps) : [],
    disabled: Boolean(first && !enabled.includes(first.agent)),
  };
}

export function repair(ordered, check, enabled) {
  // Only repair work within this verifier's approved dependency chain.
  const ancestors = new Set(check.dependsOn || []);
  for (const step of [...ordered].reverse()) {
    if (ancestors.has(step.stepId)) for (const dep of step.dependsOn || []) ancestors.add(dep);
  }
  const writer = ordered.findLast(step => ancestors.has(step.stepId) && step.phase !== 'verify' &&
    step.status === 'done' && enabled.includes(step.agent) && !step.pendingIntegration);
  return { writer, stale: writer ? invalidateChecks(ordered, writer) : [] };
}

export function verificationGate(steps, gate, command) {
  if (steps.some(child => !child.commandGate && child.status !== 'done')) return 'wait';
  if (gate && !command && (gate.requiresCommand || !gate.outputFiles?.length)) return 'missing';
  return 'ready';
}
