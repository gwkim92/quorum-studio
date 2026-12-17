import { nodeSession } from './session-policy.js';
// Local one-shot approvals. Only reservations armed in this process can run.
// A saved or restored room is never itself authorization to start a provider.
import { createHash, randomUUID } from 'node:crypto';
import { withinPath } from './mcp-http.js';
import { enabledAgentsOf } from './collab-decision.js';
import { containsProjectSecret } from './project-memory.js';
import { connectionScope, prerequisiteState, verifyInputs, writeConditions } from './project-coordination.js';

const fail = (status, message) => Object.assign(Error(message), { status });
const digest = value => createHash('sha256').update(JSON.stringify(value)).digest('hex');
const pending = room => room.plan?.status === 'pending' ? room.plan : null;
const settings = ['name', 'workspace', 'notes', 'enabledAgents', 'coordinator', 'preferredModels', 'preferredEfforts',
  'models', 'smartRouting', 'parallelWorktrees', 'autoReview', 'autoResumeOnLimit', 'autoSessionMemory',
  'fullAccess', 'allowTestShell', 'computerUse', 'computerMode', 'ghAccount', 'sessions', 'accountSessions'];

export function followupSummary(room) {
  if (!room.followup) return undefined;
  const { id, status, reason, trigger, at, runId } = room.followup;
  return { id, status, reason, trigger, at, runId };
}

export function createFollowupQueue({ sessionPolicy = nodeSession, store, collaboration, publish, checkWorkspace, profiles, disabled = false }) {
  const armed = new WeakSet();
  let timer, running = false, closed = false;

  // Pin the graph and output requirements, but let upstream results advance.
  function scope(room) {
    return digest([connectionScope(store.data, room), store.data.projects?.[room.workspace]?.brief, room.run?.id, pending(room),
      settings.map(k => room[k]), profiles(room), collaboration.mcpAllowed(room.id)]);
  }

  function preview(room) {
    if (disabled || closed) throw fail(409, '이 서버에서는 자동 실행이 꺼져 있습니다.');
    if (!room.workspace || room.demo || !room.prerequisites?.length) throw fail(400, '선행 세션을 먼저 연결하세요.');
    if (collaboration.isActive(room.id) || ['waiting','started'].includes(room.followup?.status)) {
      throw fail(409, '이미 실행 중이거나 예약된 세션입니다.');
    }
    const plan = pending(room);
    if (plan?.transfer) throw fail(409, '가져온 계획은 세션에서 직접 검토하고 승인하세요.');
    if (plan && plan.workspace !== room.workspace) throw fail(409, '계획의 프로젝트 폴더가 바뀌었습니다.');
    const { required } = prerequisiteState(store.data, room);
    const key = digest([scope(room), room.followup?.id, room.followup?.status, required]);
    const held = room.followup?.status === 'held' ? room.followup : null;
    return { key, required, name: room.name, workspace: room.workspace, agents: enabledAgentsOf(room),
      fullAccess: !!room.fullAccess, computerUse: !!room.computerUse, testShell: !!room.allowTestShell,
      verifyCommand: room.verifyCommand && containsProjectSecret(room.verifyCommand) ? '세션 설정에서 확인' : room.verifyCommand,
      draft: held?.text || '', trigger: held?.trigger || 'ready',
      plan: plan && { request: plan.request, tasks: plan.tasks.map(({ agent, instruction }) => ({ agent, instruction })) } };
  }

  function save(room, job) {
    const previous = room.followup;
    room.followup = job;
    try { store.save(); }
    catch (error) { room.followup = previous; throw error; }
    publish(room);
    return followupSummary(room);
  }

  function schedule(room, input) {
    const view = preview(room);
    if (input.key !== view.key) throw fail(409, '세션이나 선행 결과가 바뀌었습니다. 다시 열어 확인하세요.');
    const text = typeof input.text === 'string' ? input.text.trim() : '';
    if (!['ready','next'].includes(input.trigger) || (view.plan ? input.approvePlan !== true || text : !text || text.length > 9000)) {
      throw fail(400, '작업 요청과 승인 내용을 확인하세요.');
    }
    // Cancelling a queued predecessor must not release its old delivery.
    const baseline = view.required.filter(r => r.runId && (r.reserved || (input.trigger === 'next' && !r.reason)))
      .map(r => [r.id, r.runId]);
    const job = { id: randomUUID(), at: new Date().toISOString(), status: 'waiting', trigger: input.trigger,
      baseline, text, scope: scope(room), reason: '실행 조건 확인 중' };
    armed.add(job);
    return save(room, job);
  }

  function cancel(room, id) {
    const job = room.followup;
    if (!job || job.id !== id || !['waiting','held'].includes(job.status)) throw fail(409, '이미 시작했거나 변경된 예약입니다.');
    return save(room, { ...followupSummary(room), status: 'cancelled', reason: '' });
  }

  function hold(room, reason) {
    save(room, { ...room.followup, status: 'held', reason });
  }

  function ready(room, job) {
    if (closed || !store.data.rooms.includes(room) || room.followup !== job) return;
    if (scope(room) !== job.scope || collaboration.isActive(room.id)) {
      throw fail(409, '세션, 프로젝트 기준 또는 실행 설정이 바뀌었습니다. 다시 승인하세요.');
    }
    let reason = '', conditions;
    try { conditions = writeConditions(store.data, room); }
    catch (error) {
      if (error.status !== 409) throw error;
      reason = error.message;
    }
    if (conditions) {
      const required = conditions.state.required;
      const overlap = collaboration.activeRuns().some(r => !r.demo && r.writable && r.workspace &&
        (withinPath(room.workspace, r.workspace) || withinPath(r.workspace, room.workspace)));
      const decision = sessionPolicy.ready({
        required: required.map(r => [r.id, r.runId]), baseline: job.baseline, overlap,
      });
      if (decision.state === 'wait') reason = required[decision.index].name + ' · 다음 완료 결과 대기';
      else if (decision.state === 'busy') reason = '프로젝트의 다른 작업이 끝날 때까지 대기';
      else if (decision.state === 'ready') return conditions;
    }
    if (!reason) throw fail(409, '선행 세션을 다시 확인하세요.');
    if (reason !== job.reason) {
      const next = { ...job, reason };
      armed.add(next);
      save(room, next);
    }
  }

  async function processRoom(room) {
    const job = room.followup;
    if (!job) return;
    const transition = sessionPolicy.queue({
      status: job.status, active: Boolean(collaboration.isActive(room.id)), armed: armed.has(job),
    });
    if (transition === 'stop') {
      save(room, { ...followupSummary(room), status: 'stopped', reason: '이전 실행 기록을 확인하세요.' });
      return;
    }
    if (transition === 'hold') return hold(room, '서버 재시작 또는 복원 후 다시 승인하세요.');
    if (transition !== 'check') return;
    try {
      const conditions = ready(room, job);
      if (!conditions) return;
      await checkWorkspace(room);
      if (ready(room, job)?.key !== conditions.key) return;
      await verifyInputs(store.data, room, conditions, room.workspace, AbortSignal.timeout(30000));
      if (ready(room, job)?.key !== conditions.key) return;
      // For attached plans recheck the reservation after the file read as well.
      const plan = pending(room);
      if (plan) await collaboration.approvePlan(room, { planId: plan.id, tasks: plan.tasks }, job.id,
        () => ready(room, job)?.key === conditions.key);
      else collaboration.start(room, { mode: 'work', text: job.text, followupId: job.id });
    } catch (error) {
      if (!closed && store.data.rooms.includes(room) && room.followup === job) {
        hold(room, error.status ? error.message : '실행 준비 실패 · 프로젝트와 설정을 확인하세요.');
      }
    }
  }

  async function tick() {
    if (closed || running) return;
    running = true;
    try {
      for (const room of [...store.data.rooms]) {
        if (closed) break;
        try { await processRoom(room); }
        catch (error) { console.error('Follow-up:', error.name); }
      }
    } finally { running = false; }
  }

  return { preview, schedule, cancel, tick,
    start() {
      if (!timer && !closed) timer = setInterval(tick, 2000).unref();
      return tick();
    },
    close() { closed = true; clearInterval(timer); },
  };
}
