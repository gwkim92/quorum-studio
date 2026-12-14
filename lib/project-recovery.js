// Rebuild a stopped workflow from durable steps, never from a provider's chat.
import { createHash } from 'node:crypto';
import { connectionScope } from './project-coordination.js';
import { agents, agentIds } from './agents.js';
import { enabledAgentsOf, activeLimitedAgents } from './collab-decision.js';
import { orderPlanSteps, retryable } from './collab-protocol.js';
import { containsProjectSecret, handoffText } from './project-memory.js';
import { rankAgents, routingModel } from './workflow-routing.js';

const fail = (message, status = 409) => Object.assign(Error(message), { status });
const title = task => handoffText(task.title) || '제목 생략';
const detail = value => typeof value === 'string' && !containsProjectSecret(value) ? value.trim() : '';

export function unfinishedPlans(room) {
  if (!room.workspace || room.demo) return [];
  const plans = new Map();
  for (const task of room.tasks || []) {
    if (!task.workflowId) continue;
    if (!plans.has(task.workflowId)) plans.set(task.workflowId, []);
    plans.get(task.workflowId).push(task);
  }
  return [...plans].reverse().flatMap(([id, steps]) => {
    const ready = steps.find(t => retryable.has(t.status) && t.blockedReason !== 'dependency')
      || steps.find(t => retryable.has(t.status));
    if (!ready || steps.some(t => t.status === 'running')) return [];
    return [{ id, title: title(ready), done: steps.filter(t => t.status === 'done').length,
      total: steps.length, createdAt: steps[0].createdAt }];
  });
}

function recoveryDecision(ordered, room, revision, scores, team) {
  const pending = ordered.filter(t => t.status !== 'done');
  const anchor = pending.find(t => retryable.has(t.status));
  if (!anchor) throw fail('재개할 단계가 없습니다.');
  if (ordered.some(t => (t.worktree || room.workspace) !== (anchor.worktree || room.workspace))) {
    throw fail('단계별 작업 폴더가 다릅니다. 작업 사본을 먼저 확인하세요.');
  }
  const gate = pending.find(t => t.commandGate);
  if (gate && !room.verifyCommand && (gate.requiresCommand || !gate.outputFiles?.length)) {
    throw fail('세션 설정에서 검증 명령을 복원하세요.');
  }
  const owners = new Map();
  const steps = ordered.map(t => {
    const phase = t.phase === 'verify' ? 'verify' : 'implement';
    const fixed = t.status === 'done' || Boolean(t.commandGate);
    const dependencies = (t.dependsOn || []).map(key => owners.get(key));
    const options = scores[phase];
    const known = options.filter(row => team.find(a => a.id === row.agent).connected);
    const available = known.length ? known : options;
    const independent = phase === 'verify' && available.some(row => !dependencies.includes(row.agent));
    const candidates = independent ? available.filter(row => !dependencies.includes(row.agent)) : available;
    const current = candidates.find(row => row.agent === t.agent);
    const pick = current || candidates[0];
    const suggested = fixed ? t.agent : pick?.agent || '';
    owners.set(t.stepId, suggested);
    const required = (t.dependsOn || []).map(key => ordered.find(s => s.stepId === key));
    return { id: t.id, fixed, suggested, waiting: required.filter(s => s.status !== 'done').map(s => s.id),
      requires: required.map(s => s.id), stale: (t.status === 'done' || t.attempts > 0) && (t.projectRevision || 0) !== revision,
      basis: fixed || !pick ? '' : current ? '기존 담당 유지' : independent ? '선행 작업과 분리 검증'
        : pick.count ? '가용 후보 중 역할별 성과 우선' : '가용 후보 중 배정' };
  });
  return { anchorId: anchor.id, steps };
}

function recoveryChanges(preview, assignments) {
  const editable = preview.steps.filter(s => !s.fixed);
  if (!Array.isArray(assignments) || assignments.length !== editable.length) throw fail('남은 단계별 담당자를 선택하세요.', 400);
  const changes = [];
  for (const step of editable) {
    const selection = assignments.find(a => a?.id === step.id);
    const member = preview.team.find(person => person.id === selection?.agent);
    if (!member || member.reason || typeof selection.fresh !== 'boolean') throw fail('사용 가능한 담당자를 선택하세요.', 400);
    if (step.agent !== member.id || selection.fresh) changes.push({ id: step.id, agent: member.id });
  }
  return changes;
}

export const nodeRecovery = { orderPlanSteps, rankAgents, recoveryDecision, recoveryChanges };

// Probe a copy because activeLimitedAgents cleans expired entries in-place.
export function recoveryPreview(room, workflowId, { revision, links, account, sharedLimits, data, workflow = nodeRecovery }) {
  const tasks = room.tasks.filter(t => t.workflowId === workflowId);
  if (room.demo || !room.workspace || !workflowId || !tasks.length) throw fail('중단된 계획을 찾을 수 없습니다.', 404);
  if (['running', 'stopping'].includes(room.run?.status) || tasks.some(t => t.status === 'running')) {
    throw fail('진행 중인 실행이 끝난 뒤 다시 확인하세요.');
  }
  if (tasks.some(t => t.pendingIntegration)) throw fail('미반영 작업 사본을 먼저 병합하거나 정리하세요.');
  const ordered = workflow.orderPlanSteps(tasks);
  if (!ordered) throw fail('선행 단계가 누락되었거나 순환합니다. 세션에서 계획을 확인하세요.');
  const enabled = enabledAgentsOf(room);
  const profileOf = id => account?.(id)?.profile || 'default';
  const limited = activeLimitedAgents({ limitedAgents: { ...room.limitedAgents } }, Date.now(),
    { sharedLimits: { ...sharedLimits }, profileOf });
  const pool = enabled.filter(id => !limited.some(a => a.agent === id));
  const scores = Object.fromEntries(['implement', 'verify'].map(phase => [phase, workflow.rankAgents(room, pool, links, phase)]));
  const team = agentIds.map(id => {
    const link = links.find(item => item.id === id);
    const reason = !enabled.includes(id) ? '세션 참여 꺼짐' : !pool.includes(id) ? '사용 한도 도달'
      : link?.installed === false ? '설치 필요' : link?.connectionIssue ? '연결 오류'
      : link?.loggedIn === false ? '로그인 필요' : !scores.implement.some(r => r.agent === id) ? '사용량 소진' : '';
    return { id, name: agents[id].product, reason, connected: !reason && link?.loggedIn === true,
      model: routingModel(room, id, link) };
  });
  let decision;
  try {
    decision = workflow.recoveryDecision(ordered, room, revision, scores, team);
  } catch (error) {
    throw fail(error.message);
  }
  const byId = new Map(ordered.map(t => [t.id, t]));
  const anchor = byId.get(decision.anchorId);
  const gate = ordered.find(t => t.commandGate && t.status !== 'done');
  const steps = decision.steps.map(({ id, fixed, waiting, requires, suggested, stale, basis }) => {
    const t = byId.get(id);
    return { id, title: title(t), instruction: fixed ? '' : detail(t.instruction),
      phase: t.phase === 'verify' ? 'verify' : 'implement', fixed, gate: Boolean(t.commandGate), status: t.status,
      reason: t.blockedReason, waiting: waiting.map(key => title(byId.get(key))), requires, agent: t.agent,
      model: t.model?.id || '', suggested, revision: t.projectRevision || 0, stale, basis };
  });
  // Bind approval to the exact steps, project, identities and scope reviewed.
  // A browser supplies choices only. Instructions, commands and paths stay local.
  const key = createHash('sha256').update(JSON.stringify([room.id, room.workspace, room.run?.id, workflowId,
    revision, connectionScope(data, room), team, enabled.map(profileOf), room.verifyCommand, room.outputFiles, room.computerUse,
    room.fullAccess, room.allowTestShell, room.computerMode, room.notes, room.preferredModels, room.preferredEfforts, room.coordinator,
    ordered.map(t => [t.id, t.stepId, t.dependsOn, t.status, t.agent, t.attempts, t.worktree, t.commandGate,
      t.phase, t.instruction, t.request, t.model, t.session, t.accountSessions, t.projectRevision, t.outputFiles, t.computerUse])])).digest('hex');
  return { key, workflowId, revision, anchorId: anchor.id, team, steps, workspace: anchor.worktree || room.workspace,
    goal: detail(anchor.request) || title(ordered[0]),
    verifyCommand: room.verifyCommand ? detail(room.verifyCommand) || '인증 정보가 포함된 명령 · 세션 설정에서 확인' : '',
    outputs: gate?.outputFiles || room.outputFiles || [], computerUse: Boolean(room.computerUse),
    fullAccess: Boolean(room.fullAccess), allowTestShell: Boolean(room.allowTestShell) };
}

export function applyRecovery(room, preview, input, start, workflow = nodeRecovery) {
  if (preview.key !== input.key) throw fail('계획, 기준 또는 연결 상태가 바뀌었습니다. 다시 열어 확인하세요.');
  let selected;
  try {
    selected = workflow.recoveryChanges(preview, input.assignments);
  } catch (error) {
    throw fail(error.message, 400);
  }
  const changes = new Map(selected.map(({ id, agent }) => [id, preview.team.find(m => m.id === agent)]));
  const original = room.tasks;
  const at = new Date().toISOString();
  room.tasks = original.map(task => {
    const member = changes.get(task.id);
    if (!member) return task;
    const event = { at, from: task.agent, to: member.id, previousModel: task.model?.id || '',
      selectedModel: member.model, revision: preview.revision };
    const next = { ...task, agent: member.id, session: null, computerUse: Boolean(task.computerUse && room.computerUse),
      transfers: [...(task.transfers || []), event].slice(-12) };
    for (const key of ['accountSessions', 'context', 'model', 'agentPlan']) delete next[key];
    return next;
  });
  try {
    return start(preview.anchorId);
  } catch (error) {
    room.tasks = original;
    throw error;
  }
}
