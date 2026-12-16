// Project links refer only to local session IDs. Provider conversations and
// workflow step IDs never cross the session boundary.
import { storedCheckStatus } from './check-result.js';
import { createHash } from 'node:crypto';
import { checkOutputs } from './output-checks.js';
import { handoffText } from './project-memory.js';

const fail = (status, message) => Object.assign(Error(message), { status });
const digest = value => createHash('sha256').update(JSON.stringify(value)).digest('hex');
const writing = run => ['work', 'team', 'heal-ci', 'ship'].includes(run?.mode);
const active = room => ['running', 'stopping'].includes(room.run?.status);
const sources = room => room.prerequisites || [];
const title = room => handoffText(room?.name) || '세션';
const fileKey = path => path.normalize('NFC').toLowerCase();
export function sharedOutputs(room, peer) {
  const declared = new Set((room.outputFiles || []).map(fileKey));
  return (peer.outputFiles || []).filter(path => declared.has(fileKey(path)));
}
const localRooms = (data, room) => room.workspace && !room.demo
  ? (data.rooms || []).filter(r => !r.demo && r.workspace === room.workspace) : [];
const revision = (data, room) => data.projects?.[room.workspace]?.brief?.revision || 0;
const lastWrite = room => writing(room.run) ? room.run : room.history?.findLast(writing);
export const outputPolicy = room => digest([room.verifyCommand || '', [...(room.outputFiles || [])].sort()]);

// Include membership and settings, not activity ticks, in the editor token.
function version(members) {
  return digest(members.map(r => [r.id, r.workspace, r.name, sources(r), !!r.protectOutputs, outputPolicy(r)]));
}

// Bind approvals only to this session and its upstream configuration.
// Unrelated rooms and new successful runs must not invalidate an approval.
export function connectionScope(data, target) {
  if (!sources(target).length && !target.protectOutputs) return undefined;
  const byId = new Map(localRooms(data, target).map(r => [r.id, r]));
  const ids = new Set([target.id]);
  const members = [];
  for (const id of ids) {
    const member = byId.get(id);
    if (!member) throw fail(409, '삭제되거나 이동한 선행 세션을 다시 연결하세요.');
    members.push(member);
    for (const parent of sources(member)) ids.add(parent);
  }
  return version(members);
}

export function checkCoordinationVersion(data, room, expected) {
  if (expected !== version(localRooms(data, room))) throw fail(409, '세션 구성이나 설정이 바뀌었습니다. 다시 열어 확인하세요.');
}

function reaches(byId, id, target) {
  const queue = [id];
  const seen = new Set();
  while (queue.length) {
    const next = queue.pop();
    if (next === target) return true;
    if (seen.has(next)) continue;
    seen.add(next);
    const member = byId.get(next);
    if (member) queue.push(...sources(member));
  }
  return false;
}

export function saveCoordination(store, room, input) {
  const members = localRooms(store.data, room);
  const byId = new Map(members.map(r => [r.id, r]));
  if (!byId.has(room.id) || input.version !== version(members)) throw fail(409, '세션 구성이나 설정이 바뀌었습니다. 다시 열어 확인하세요.');
  const required = input.prerequisites;
  if (!Array.isArray(required) || required.length > 16 || new Set(required).size !== required.length ||
      required.some(id => typeof id !== 'string' || !byId.has(id)) || typeof input.protectOutputs !== 'boolean') {
    throw fail(400, '같은 프로젝트의 선행 세션을 최대 16개까지 선택하세요.');
  }
  if (required.some(id => reaches(byId, id, room.id))) throw fail(400, '자신이나 후속 세션을 선행 세션으로 지정할 수 없습니다.');
  if (members.some(r => active(r) && reaches(byId, r.id, room.id))) throw fail(409, '이 세션 또는 후속 작업이 끝난 뒤 변경하세요.');
  const previous = { prerequisites: room.prerequisites, protectOutputs: room.protectOutputs };
  room.prerequisites = [...required];
  room.protectOutputs = input.protectOutputs;
  try { store.save(); } catch (error) {
    for (const [key, value] of Object.entries(previous)) {
      if (value === undefined) delete room[key];
      else room[key] = value;
    }
    throw error;
  }
}

function invalidDelivery(room, run, current) {
  if (room.followup?.status === 'waiting') return '후속 작업 예약 대기';
  if (room.followup?.status === 'held') return '후속 작업 재승인 필요';
  if (!run?.id) return '완료된 작업 없음';
  if (['running', 'stopping'].includes(run.status)) return '작업 중';
  if (run.awaitingReply) return '답변 대기';
  if (run.status !== 'done') return '선행 작업 미완료';
  if (run.mode === 'heal-ci' && (run.ciStatus !== 'failed' || (storedCheckStatus(run) !== 'passed' && run.quality?.ok !== true))) {
    return 'CI 수리 결과 검증 필요';
  }
  if (run.worktree) return '별도 사본 확인 필요';
  if ((run.projectRevision || 0) !== current) return '이전 프로젝트 기준';
  const tasks = room.tasks?.filter(t => run.workflowId ? t.workflowId === run.workflowId : run.taskIds?.includes(t.id)) || [];
  if (run.taskIds?.some(id => !tasks.some(t => t.id === id)) || run.workflowId && !tasks.length) return '선행 단계 기록 누락';
  if (tasks.some(t => t.pendingIntegration || t.worktree)) return '작업 사본 반영 필요';
  if (tasks.some(t => t.status !== 'done' && !t.recoveredByHandoff)) return '미완료 단계 있음';
  if (tasks.some(t => t.status === 'done' && (t.projectRevision || 0) !== current)) return '이전 기준의 완료 단계 포함';
  if (run.outputPolicy && run.outputPolicy !== outputPolicy(room)) return '검증 설정 변경';
  const check = storedCheckStatus(run, tasks);
  if ((check || room.verifyCommand) && check !== 'passed') return '검증 명령 확인 필요';
  if ((run.quality || room.outputFiles?.length) && run.quality?.ok !== true || (room.outputFiles || []).some(path =>
    !run.quality?.files?.some(f => f.path === path && f.sha256 && !f.error))) return '필수 결과물 검사 필요';
  return '';
}

function evaluate(data, target, members) {
  const byId = new Map(members.map(r => [r.id, r]));
  const current = revision(data, target);
  const records = new Map();
  const visiting = new Set([target.id]);
  const inputs = new Map();
  const shareable = new Set();
  function visit(id) {
    if (records.has(id)) return records.get(id);
    const room = byId.get(id);
    if (!room) return { id, name: '삭제되거나 이동한 세션', reason: '연결 해제 필요' };
    if (visiting.has(id)) return { id, name: title(room), reason: '순환 연결' };
    if (visiting.size > 128) return { id, name: title(room), reason: '선행 관계가 너무 깊습니다' };
    visiting.add(id);
    const run = lastWrite(room);
    const row = { id, name: title(room), runId: run?.id, reason: invalidDelivery(room, run, current) };
    if (['waiting', 'held'].includes(room.followup?.status)) row.reserved = true;
    if (!row.reason) {
      const prior = run.inputRuns || [];
      for (const key of sources(room)) {
        const parent = visit(key);
        if (parent.reason) { row.reason = (parent.name + ' · ' + parent.reason).slice(0, 240); break; }
        if (!prior.some(ref => ref.id === key && ref.runId === parent.runId)) {
          row.reason = '선행 결과 갱신 · 다시 실행 필요';
          break;
        }
      }
      if (!row.reason && prior.length !== sources(room).length) row.reason = '선행 관계 변경';
    }
    if (!row.reason) {
      for (const file of run.quality?.files || []) {
        if (file.error || !file.sha256) { row.reason = '결과물 검사 필요'; break; }
        const old = inputs.get(file.path);
        if (old && old !== file.sha256) { row.reason = '선행 결과물 간 해시 불일치'; break; }
        inputs.set(file.path, file.sha256);
        if (room.autoSessionMemory !== false) shareable.add(file.path);
      }
    }
    visiting.delete(id);
    records.set(id, row);
    return row;
  }
  const required = sources(target).map(visit);
  const conflicts = [];
  let blocked = '';
  for (const peer of members) {
    if (peer.id === target.id) continue;
    const busy = active(peer) && writing(peer.run);
    const paths = sharedOutputs(target, peer);
    if (paths.length) {
      const protectedPair = !!(peer.protectOutputs || target.protectOutputs);
      conflicts.push({ id: peer.id, name: title(peer), paths, busy, protectedPair });
      if (busy && protectedPair) blocked ||= title(peer) + ' 작업 중 · 같은 결과물 ' + paths[0];
    }
    if (busy && reaches(byId, peer.id, target.id)) blocked ||= title(peer) + '에서 이 세션의 결과를 사용 중입니다.';
  }
  const waiting = required.find(r => r.reason);
  if (waiting) blocked = waiting.name + ' · ' + waiting.reason;
  if (inputs.size > 128) blocked = '선행 결과물 128개 초과 · 연결을 줄여 주세요.';
  const state = { required, conflicts, blocked, files: inputs.size, protectOutputs: !!target.protectOutputs };
  const key = digest([target.id, current, required, [...inputs], blocked]);
  return { state, key, inputs, shareable };
}

export function prerequisiteState(data, target) {
  return evaluate(data, target, localRooms(data, target)).state;
}

export function projectCoordination(data, target) {
  const members = localRooms(data, target);
  return { version: version(members), states: members.map(r => ({ id: r.id, ...evaluate(data, r, members).state })) };
}

// The synchronous reservation check runs before replacing a previous run.
// Disk access is confined to a manual check or a transition to writing.
export function writeConditions(data, room) {
  if (!room.workspace || room.demo) return null;
  const members = localRooms(data, room);
  if (!sources(room).length && !members.some(r => r.id !== room.id && active(r) && writing(r.run))) return null;
  const result = evaluate(data, room, members);
  if (result.state.blocked) throw fail(409, '세션 작업 대기 · ' + result.state.blocked);
  return sources(room).length ? result : null;
}

export async function verifyInputs(data, room, expected, workspace, signal) {
  const entries = [...expected.inputs];
  for (const root of new Set([room.workspace, workspace])) {
    for (let i = 0; i < entries.length; i += 16) {
      const paths = entries.slice(i, i + 16).map(([path]) => path);
      const { files } = await checkOutputs(root, paths, signal);
      for (const file of files) {
        if (file.error || file.sha256 !== expected.inputs.get(file.path)) {
          throw fail(409, '선행 결과물 확인 필요 · ' + file.path + ' · ' + (file.error || '검사 이후 내용 변경'));
        }
      }
    }
  }
  signal?.throwIfAborted();
  if (writeConditions(data, room)?.key !== expected.key) throw fail(409, '검사 중 선행 상태가 바뀌었습니다. 다시 확인하세요.');
  return expected.state.required.map(({ id, runId }) => ({ id, runId }));
}
