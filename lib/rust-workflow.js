// The host supplies an absolute path from the trusted app build. A
// project, request or persisted room cannot enable or select a native library.
import { isAbsolute } from 'node:path';
import { automaticCheckText } from './completion-plan.js';
import { routingModel } from './workflow-routing.js';
import { markStale } from './workflow-execution.js';
import { runVerifyLoop, verificationFacts } from './verify-loop.js';

function telemetry(room, pool, links, now = Date.now()) {
  const models = Object.fromEntries(pool.map(id => [id, routingModel(room, id, links.find(link => link.id === id))]));
  return {
    pool, models, now,
    links: links.map(({ id, installed, loggedIn, connectionIssue, quota }) => ({
      id, installed, loggedIn, connectionIssue: Boolean(connectionIssue),
      quota: (quota || []).filter(q => Number.isFinite(q.remaining)).map(q => ({
        remaining: q.remaining, disabled: Boolean(q.disabled),
        resetAt: q.resetAt ? Date.parse(q.resetAt) || 0 : null,
      })),
    })),
    samples: (room.routingSamples || []).map(({ agent, phase, modelId, at, ms, tokens, ok }) =>
      ({ agent, phase, modelId, at, ms, tokens, ok })),
  };
}

// Keep all chat contents, paths, credentials and mutable objects on the host.
function graph(step) {
  return {
    stepId: Object.hasOwn(step, 'stepId') ? step.stepId ?? null : undefined,
    agent: step.agent, dependsOn: step.dependsOn, phase: step.phase,
  };
}

function state(step) {
  return {
    ...graph(step), status: step.status, attempts: step.attempts || 0,
    worktree: Boolean(step.worktree), pendingIntegration: Boolean(step.pendingIntegration),
    computerUse: Boolean(step.computerUse), commandGate: Boolean(step.commandGate),
  };
}

function lookup(steps) {
  const byId = new Map(steps.map(step => [step.stepId, step]));
  return id => {
    if (!byId.has(id)) throw Error('Unknown workflow step');
    return byId.get(id);
  };
}

export function createRustWorkflow(library) {
  if (!isAbsolute(library)) throw TypeError('Expected an absolute workflow library path');
  const addon = { exports: {} };
  process.dlopen(addon, library);
  const { workflowV1 } = addon.exports;
  if (typeof workflowV1 !== 'function') throw Error('Unsupported workflow library');
  const decide = (op, data) => JSON.parse(workflowV1(op, JSON.stringify(data)));
  const select = op => (enabled = [], excluded = [], coordinator = 'codex') =>
    decide(op, { enabled, excluded, coordinator });

  // An incompatible binary must fail before accepting any user work.
  if (decide('session-route', { path: '/api/rooms/probe' })?.[0] !== 'probe' ||
      decide('pass', verificationFacts('')) !== false) {
    throw Error('Unsupported session policy');
  }
  const session = Object.freeze(Object.fromEntries(
    ['route', 'message', 'entry', 'approval', 'dispatch', 'resume', 'queue', 'ready'].map(name => [name, facts => decide('session-' + name, facts)]),
  ));
  return Object.freeze({
    session,
    rankAgents(room, pool, links, phase, now) {
      return decide('rank', { ...telemetry(room, pool, links, now), phase });
    },
    routeSteps(plan, room, pool, links = []) {
      const { agents, rankings } = decide('route', { ...telemetry(room, pool, links), steps: plan.map(state) });
      return { steps: plan.map((step, i) => ({ ...step, agent: agents[i] })), rankings };
    },
    completionPlan(tasks, { reviewer, command = false } = {}) {
      const result = decide('complete', {
        steps: tasks.map(graph), reviewer, command,
      });
      return result.map((changes, index) => ({
        ...(index < tasks.length ? tasks[index] : automaticCheckText), ...changes,
      }));
    },
    orderPlanSteps(steps) {
      try {
        return decide('order', { steps: steps.map(graph) }).map(lookup(steps));
      } catch {
        return null;
      }
    },
    schedule(steps) {
      try {
        const plan = decide('order', { steps: steps.map(state), schedule: true });
        const get = lookup(steps);
        return { ordered: plan.ordered.map(get), remaining: plan.remaining.map(get) };
      } catch {
        return null;
      }
    },
    buildExecutionWaves(steps) {
      return decide('waves', { steps: steps.map(graph) }).map(wave => wave.map(i => steps[i]));
    },
    nextStep(remaining, steps, enabled, parallel) {
      const result = decide('next', {
        remaining: remaining.map(step => step.stepId), steps: steps.map(state), enabled, parallel,
      });
      return { ...result, wave: result.wave.map(lookup(steps)) };
    },
    repair(steps, check, enabled) {
      const result = decide('repair', { steps: steps.map(state), check: check.stepId, enabled });
      const get = lookup(steps);
      return { writer: result.writer === null ? null : get(result.writer), stale: markStale(result.stale.map(get)) };
    },
    invalidateChecks(steps, writer) {
      const stale = decide('invalidate', { steps: steps.map(state), writer: writer?.stepId });
      return markStale(stale.map(lookup(steps)));
    },
    pickCrossReviewer: select('reviewer'),
    pickEscalationAgent: select('escalate'),
    verifiedPass: (raw, observed) => decide('pass', verificationFacts(raw, observed)),
    runVerifyLoop: options => runVerifyLoop({ ...options, shouldRetry: attempt => decide('retry', attempt) }),
    verificationGate(steps, gate, command) {
      return decide('gate', {
        statuses: steps.filter(s => !s.commandGate).map(s => s.status || 'queued'),
        command: Boolean(command), hasGate: Boolean(gate),
        requiresCommand: Boolean(gate?.requiresCommand), hasOutputs: Boolean(gate?.outputFiles?.length),
      });
    },
    recoveryDecision(ordered, room, revision, scores, team) {
      const folders = new Map();
      const steps = ordered.map(step => {
        const path = step.worktree || room.workspace;
        if (!folders.has(path)) folders.set(path, folders.size);
        return {
          ...state(step), id: step.id, workspace: folders.get(path), projectRevision: step.projectRevision || 0,
          requiresCommand: Boolean(step.requiresCommand), hasOutputs: Boolean(step.outputFiles?.length),
        };
      });
      return decide('preview', {
        steps, revision, command: Boolean(room.verifyCommand), scores,
        team: team.map(({ id, connected }) => ({ id, connected })),
      });
    },
    recoveryChanges(preview, assignments) {
      return decide('assign', {
        steps: preview.steps.map(({ id, agent, fixed }) => ({ id, agent, fixed })),
        team: preview.team.map(({ id, reason }) => ({ id, available: !reason })),
        assignments: Array.isArray(assignments) ? assignments.map(item => ({
          id: item?.id, agent: item?.agent, fresh: item?.fresh,
        })) : null,
      });
    },
  });
}
