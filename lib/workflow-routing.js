// Statistics stay with the room and never include prompts, outputs or account IDs.
import { modelInfo } from './model-info.js';
import { orderPlanSteps } from './collab-protocol.js';

// Unknown versions only compete on unversioned history. Never transfer a past
// generation's score to an explicitly selected replacement.
export function routingModel(room, agent, link) {
  return modelInfo(room.preferredModels?.[agent], 'selected')?.id
    || modelInfo(link?.defaultModel?.id, 'default')?.id
    || modelInfo(room.lastObservedModels?.[agent], 'recorded')?.id
    || modelInfo(room.models?.[agent]?.id, 'recorded')?.id || '';
}

export function recordAttempt(room, task, entry, started, now = Date.now()) {
  if (!task || task.commandGate || room.demo || !room.workspace ||
      !['done', 'error', 'blocked', 'unverified'].includes(task.status) ||
      ['permission', 'dependency', 'external'].includes(task.blockedReason)) return;
  const modelId = modelInfo(entry.model?.id, 'reported')?.id || modelInfo(room.preferredModels?.[task.agent], 'selected')?.id;
  const sample = {
    ...(modelId && { modelId }),
    agent: task.agent, phase: task.phase || 'implement', ok: task.status === 'done',
    ms: Math.max(1, now - started), at: now,
    ...(Number.isFinite(entry.context?.used) && { tokens: entry.context.used }),
  };
  room.routingSamples = [...(room.routingSamples || []), sample].slice(-180);
}

export function rankAgents(room, pool, links, phase, now = Date.now()) {
  const rows = pool.flatMap(agent => {
    const link = links.find(item => item.id === agent);
    if (link && (link.installed === false || link.loggedIn === false || link.connectionIssue)) return [];
    const windows = (link?.quota || []).filter(q => !q.disabled && Number.isFinite(q.remaining) &&
      (!q.resetAt || Date.parse(q.resetAt) > now));
    const remaining = windows.length ? Math.min(...windows.map(q => q.remaining)) : null;
    if (remaining === 0) return [];
    const modelId = routingModel(room, agent, link);
    const samples = (room.routingSamples || []).filter(s => s.agent === agent && s.phase === phase &&
      (s.modelId || '') === modelId && now >= s.at && now - s.at < 30 * 86400000).slice(-30);
    const count = samples.length;
    const successes = samples.filter(s => s.ok).length;
    const times = samples.filter(s => s.ok).map(s => s.ms).sort((a,b) => a-b);
    const tokens = samples.filter(s => Number.isFinite(s.tokens)).map(s => s.tokens).sort((a,b) => a-b);
    const median = items => items.length ? items[Math.floor(items.length / 2)] : null;
    return [{ agent, modelId, count, successes, ms: median(times), tokens: median(tokens), remaining }];
  });
  // A cold start gets a neutral prior. Neither an immediate failure nor missing
  // telemetry should earn a speed or context bonus.
  for (const row of rows) {
    const relative = key => {
      const values = rows.map(r => r[key]).filter(n => n > 0);
      if (values.length < 2 || !row[key]) return 0.5;
      const mean = values.reduce((sum, n) => sum + n, 0) / values.length;
      return mean / (mean + row[key]);
    };
    const success = (row.successes + 2) / (row.count + 3);
    const capacity = (row.remaining ?? 60) / 100;
    row.score = Math.round(60 * success + 15 * relative('ms') + 10 * relative('tokens') + 15 * capacity);
  }
  return rows.sort((a,b) => b.score - a.score);
}

export function routeSteps(plan, room, pool, links = []) {
  const chosen = new Map();
  const rankings = {};
  // A verifier can precede its writer in the coordinator's display order.
  const ordered = plan.every(step => step.stepId) ? orderPlanSteps(plan) : plan;
  if (!ordered) throw Error('계획의 선행 단계가 누락됐거나 순환합니다.');
  const steps = ordered.map(step => {
    const phase = step.phase || 'implement';
    const rows = rankings[phase] ??= rankAgents(room, pool, links, phase);
    if (step.computerUse || !step.stepId && plan.length > 1) {
      if (step.stepId) chosen.set(step.stepId, step.agent);
      return step;
    }
    const dependencies = (step.dependsOn || []).map(id => chosen.get(id));
    const candidates = phase === 'verify' && rows.some(r => !dependencies.includes(r.agent))
      ? rows.filter(r => !dependencies.includes(r.agent)) : rows;
    const current = candidates.find(row => row.agent === step.agent);
    const best = candidates[0];
    // Keep the coordinator's choice unless there is a clear measured advantage.
    const change = best && (!current || (best.score >= current.score + 7 &&
      (best.count >= 3 || current.count >= 3 || current.remaining <= 15 && current.remaining !== null)));
    const agent = change ? best.agent : step.agent;
    chosen.set(step.stepId, agent);
    return { ...step, agent };
  });
  if (ordered === plan) return { steps, rankings };
  const byId = new Map(steps.map(step => [step.stepId, step]));
  return { steps: plan.map(step => byId.get(step.stepId)), rankings };
}
