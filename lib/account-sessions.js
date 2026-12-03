// 계정 프로필별 공급자 세션 ID 보관입니다. 기존 필드(sessions[agent], task.session)는 '기본' 프로필의 세션이고,
// 다른 프로필의 세션은 덧붙인 accountSessions에 둡니다. 계정을 바꿔도 어떤 세션 ID도 지우거나 덮어쓰지 않습니다.
// 형식: docs/account-profiles.md
import { defaultProfileId } from './accounts.js';

const isRecord = value => value && typeof value === 'object' && !Array.isArray(value);

// owner: room 또는 작업 사본 협업의 team. sessions[agent] / accountSessions[agent][profile]
export function sharedSession(owner, agent, profile = defaultProfileId) {
  if (profile === defaultProfileId) return owner?.sessions?.[agent];
  const value = owner?.accountSessions?.[agent];
  return isRecord(value) ? value[profile] : undefined;
}

export function setSharedSession(owner, agent, profile, session) {
  if (profile === undefined || profile === defaultProfileId) {
    if (session) (owner.sessions ??= {})[agent] = session;
    else if (owner.sessions) delete owner.sessions[agent];
    return;
  }
  if (session) {
    if (!isRecord(owner.accountSessions)) owner.accountSessions = {};
    if (!isRecord(owner.accountSessions[agent])) owner.accountSessions[agent] = {};
    owner.accountSessions[agent][profile] = session;
    return;
  }
  const byProfile = owner.accountSessions?.[agent];
  if (!isRecord(byProfile)) return;
  delete byProfile[profile];
  if (!Object.keys(byProfile).length) delete owner.accountSessions[agent];
  if (!Object.keys(owner.accountSessions).length) delete owner.accountSessions;
}

// 하위 작업: task.session / task.accountSessions[profile]
export function taskSession(task, profile = defaultProfileId) {
  if (profile === defaultProfileId) return task?.session;
  return (isRecord(task?.accountSessions) ? task.accountSessions[profile] : undefined) ?? null;
}

export function setTaskSession(task, profile, session) {
  if (profile === undefined || profile === defaultProfileId) {
    task.session = session || null;
    return;
  }
  if (session) {
    if (!isRecord(task.accountSessions)) task.accountSessions = {};
    task.accountSessions[profile] = session;
    return;
  }
  if (!isRecord(task.accountSessions)) return;
  delete task.accountSessions[profile];
  if (!Object.keys(task.accountSessions).length) delete task.accountSessions;
}
