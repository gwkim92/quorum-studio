import { agents } from './agents.js';
import { message } from './store.js';

export const MAX_OVERDUE_ARM_MS = 24 * 60 * 60 * 1000;
const DEFAULT_LIMIT_COOLDOWN_MS = 30 * 60 * 1000;

function validFutureReset(resetMs, nowMs) {
  if (!Number.isFinite(resetMs)) return '';
  if (resetMs <= nowMs) return '';
  if (resetMs - nowMs > MAX_OVERDUE_ARM_MS) return '';
  return new Date(resetMs).toISOString();
}

function tzFormatter(timeZone) {
  const opts = {
    hourCycle: 'h23',
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    ...(timeZone ? { timeZone: timeZone.trim() } : {}),
  };
  try {
    return new Intl.DateTimeFormat('en-US', opts);
  } catch {
    const { timeZone: _omit, ...fallbackOpts } = opts;
    return new Intl.DateTimeFormat('en-US', fallbackOpts);
  }
}

function zonedParts(ms, fmt) {
  const out = {};
  for (const part of fmt.formatToParts(new Date(ms))) {
    if (part.type !== 'literal') out[part.type] = Number(part.value);
  }
  return out;
}

function zonedWallClockToUtcMs({ year, month, day, hour, minute }, fmt, approxMs) {
  const targetUtc = Date.UTC(year, month - 1, day, hour, minute, 0, 0);
  let guess = approxMs;
  for (let i = 0; i < 2; i += 1) {
    const p = zonedParts(guess, fmt);
    const asUtc = Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute, p.second, 0);
    const offset = asUtc - guess;
    guess = targetUtc - offset;
  }
  return guess;
}

function nextClockResetMs(nowMs, hour, minute, timeZone) {
  const fmt = tzFormatter(timeZone);
  const nowParts = zonedParts(nowMs, fmt);
  let candidate = zonedWallClockToUtcMs({ year: nowParts.year, month: nowParts.month, day: nowParts.day, hour, minute }, fmt, nowMs);
  if (candidate <= nowMs) {
    const tomorrow = new Date(Date.UTC(nowParts.year, nowParts.month - 1, nowParts.day + 1));
    candidate = zonedWallClockToUtcMs({
      year: tomorrow.getUTCFullYear(),
      month: tomorrow.getUTCMonth() + 1,
      day: tomorrow.getUTCDate(),
      hour,
      minute,
    }, fmt, nowMs + 24 * 60 * 60 * 1000);
  }
  return candidate;
}

export function parseUsageLimitResetAt(text, nowMs = Date.now()) {
  const raw = String(text || '');
  if (!raw.trim()) return '';

  const isoMatch = /\b20\d{2}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:?\d{2})\b/iu.exec(raw);
  if (isoMatch) {
    const normalized = isoMatch[0].replace(/([+-]\d{2})(\d{2})$/u, '$1:$2');
    const parsed = validFutureReset(Date.parse(normalized), nowMs);
    if (parsed) return parsed;
  }

  const epochMatch = /"(?:resets?_?at|resetAt|usageLimitResetAt)"\s*:\s*(\d{10,13})\b|(?:resets?_?at|reset_at)\s*[=:]\s*(\d{10,13})\b/iu.exec(raw);
  if (epochMatch) {
    const num = Number(epochMatch[1] || epochMatch[2]);
    const ms = num < 1e12 ? num * 1000 : num;
    const parsed = validFutureReset(ms, nowMs);
    if (parsed) return parsed;
  }

  const retryAfterMatch = /retry[_-]?after\s*[=:]\s*(\d+(?:\.\d+)?)\b/iu.exec(raw);
  if (retryAfterMatch) {
    const sec = Number(retryAfterMatch[1]);
    const parsed = validFutureReset(nowMs + Math.round(sec * 1000), nowMs);
    if (parsed) return parsed;
  }

  let relMs = 0;
  const enHour = /\b(?:in|after)\s+(?:(\d+)\s*(?:hours?|hrs?|h)\s*)?(?:(\d+)\s*(?:minutes?|mins?|m)\s*)?(?:(\d+)\s*(?:seconds?|secs?|s))?/iu.exec(raw);
  if (enHour && (enHour[1] || enHour[2] || enHour[3])) {
    relMs = (Number(enHour[1] || 0) * 3600 + Number(enHour[2] || 0) * 60 + Number(enHour[3] || 0)) * 1000;
  }
  if (!relMs) {
    const koRel = /(?:(\d+)\s*시간\s*)?(?:(\d+)\s*분\s*)?(?:(\d+)\s*초\s*)?(?:후|뒤)/u.exec(raw);
    if (koRel && (koRel[1] || koRel[2] || koRel[3])) {
      relMs = (Number(koRel[1] || 0) * 3600 + Number(koRel[2] || 0) * 60 + Number(koRel[3] || 0)) * 1000;
    }
  }
  if (relMs > 0) return validFutureReset(nowMs + relMs, nowMs);

  const clockMatch = /\bresets?\s+(?:at\s+)?(\d{1,2})(?::(\d{2})\s*(am|pm)?|\s*(am|pm))(?:\s*\(([^)]+)\))?(?=\s|$|[.,;·])/iu.exec(raw);
  if (clockMatch) {
    let hour = Number(clockMatch[1]);
    const minute = Number(clockMatch[2] || 0);
    const meridiem = (clockMatch[3] || clockMatch[4] || '').toLowerCase();
    const tz = clockMatch[5] || '';
    if (minute >= 0 && minute <= 59) {
      if (meridiem) {
        if (hour >= 1 && hour <= 12) {
          if (meridiem === 'pm' && hour < 12) hour += 12;
          else if (meridiem === 'am' && hour === 12) hour = 0;
          return validFutureReset(nextClockResetMs(nowMs, hour, minute, tz), nowMs);
        }
      } else if (hour >= 0 && hour <= 23) {
        return validFutureReset(nextClockResetMs(nowMs, hour, minute, tz), nowMs);
      }
    }
  }
  return '';
}

export function hasAvailableQuota(link) {
  if (!link || !Array.isArray(link.quota) || !link.quota.length) return false;
  if (link.id === 'anti') {
    return link.quota.some(q => !q?.disabled && typeof q?.remaining === 'number' && q.remaining > 0);
  }
  const hasNumeric = link.quota.some(q => typeof q?.remaining === 'number' && q.remaining > 0);
  return hasNumeric && link.quota.every(q => !q?.disabled && (typeof q?.remaining !== 'number' || q.remaining > 0));
}

export function reconcileRecoveredAgents({
  room,
  isActive = false,
  nowMs = Date.now(),
  forceAgents = null,
  via = 'reset',
} = {}) {
  if (!room || room.demo || !room.limitedAgents || typeof room.limitedAgents !== 'object') return [];
  const forceSet = forceAgents ? new Set(forceAgents) : null;
  const recovered = [];
  for (const [agent, info] of Object.entries(room.limitedAgents)) {
    const resetMs = info?.resetAt ? Date.parse(info.resetAt) : NaN;
    const atMs = info?.at ? Date.parse(info.at) : NaN;
    const activeUntil = Number.isFinite(resetMs)
      ? resetMs
      : Number.isFinite(atMs)
        ? atMs + DEFAULT_LIMIT_COOLDOWN_MS
        : 0;
    if (forceSet?.has(agent) || activeUntil <= nowMs) {
      delete room.limitedAgents[agent];
      (room.rejoinedAgents ??= {})[agent] = {
        at: new Date(nowMs).toISOString(),
        previousResetAt: info?.resetAt || '',
        via,
      };
      recovered.push({ agent, previousResetAt: info?.resetAt || '', via, isActive });
    }
  }
  if (recovered.length) {
    room.messages ??= [];
    const names = recovered.map(item => agents[item.agent]?.name || item.agent).join('·');
    const suffix = via === 'account' ? ' (계정 전환)' : via === 'quota' ? ' (사용량 회복 감지)' : '';
    room.messages.push(message('system', `${names}의 사용 한도가 해제되어 팀에 자동 편입되었습니다${suffix}.`));
  }
  return recovered;
}

// Idempotent quota/429 auto-resume planner (inspired by T3 Code's UsageLimitRecoveryWorker.ts).
export function planLimitRecovery({ room, isActive = false, nowMs = Date.now(), justRecovered = [] } = {}) {
  if (!room || room.demo || room.autoResumeOnLimit !== true || isActive) return null;
  const run = room.run;
  if (!run || run.mailId || !['error', 'partial'].includes(run.status) || run.lastErrorClass !== 'usage_limit' || !run.id) return null;
  const rawResetMs = Date.parse(run.usageLimitResetAt || '');
  const recoveredNow = Array.isArray(justRecovered) && justRecovered.length > 0;
  if (!Number.isFinite(rawResetMs) && !recoveredNow) return null;

  const resetMs = recoveredNow && (!Number.isFinite(rawResetMs) || rawResetMs > nowMs)
    ? nowMs
    : rawResetMs;
  const identity = `${room.id}:${run.id}:${resetMs}`;
  if (room.limitRecovery?.dispatchedKey === identity || room.limitRecovery?.runId === run.id) return null;
  if (nowMs - resetMs > MAX_OVERDUE_ARM_MS) return null;

  const recoveredAgents = recoveredNow ? justRecovered.map(item => item.agent) : [];
  if (resetMs > nowMs) {
    return {
      action: 'wait',
      identity,
      resetAt: new Date(resetMs).toISOString(),
      remainingMs: resetMs - nowMs,
      ...(recoveredAgents.length && { recoveredAgents }),
    };
  }
  return {
    action: 'resume',
    identity,
    resetAt: new Date(resetMs).toISOString(),
    ...(recoveredAgents.length && { recoveredAgents }),
  };
}

export function createUsageLimitRecoveryWorker({
  store,
  collaboration,
  publish,
  pollMs = 30_000,
  nowFn = Date.now,
  probeQuota = null,
  probeIntervalMs = 180_000,
} = {}) {
  let timer = null;
  let closed = false;
  let ticks = 0;
  let resumedCount = 0;
  let lastTickAt = '';
  let lastProbeAt = 0;
  let probing = false;

  function processRecovered(room, recovered, isActive) {
    if (!recovered.length) return;
    try { store.save?.({ autoBackup: false }); } catch {}
    publish?.(room);
    if (isActive) {
      collaboration?.notifyAgentRecovered?.(room, recovered.map(item => item.agent));
    }
  }

  function dispatchResume(room, plan, nowMs) {
    const original = room.run;
    room.limitRecovery = {
      runId: room.run.id,
      resetAt: plan.resetAt,
      dispatchedKey: plan.identity,
      dispatchedAt: new Date(nowMs).toISOString(),
    };
    try { store.save?.({ autoBackup: false }); } catch {}
    publish?.(room);

    const names = (plan.recoveredAgents || []).map(id => agents[id]?.name || id).join('·');
    const resumeText = names
      ? `${names}의 할당량 한도가 해제되어 팀에 복귀했습니다. 중단된 지점부터 이어서 진행하세요.`
      : '할당량 한도가 해제되었습니다. 중단된 지점부터 이어서 진행하세요.';

    const current = () => !closed && room.run === original && room.autoResumeOnLimit === true &&
      room.limitRecovery?.dispatchedKey === plan.identity && store.data.rooms.includes(room);
    const started = () => {
      resumedCount += 1;
      return { roomId: room.id, ...plan, started: true };
    };
    const failed = error => {
      if (current() && original.attachmentSourceId) {
        room.messages.push(message('system', '첨부한 요청을 자동으로 재개하지 못했습니다. ' +
          (error.status ? error.message : '원래 요청의 첨부 파일을 확인하세요.')));
        try { store.save?.({ autoBackup: false }); } catch {}
        publish?.(room);
      }
      return { roomId: room.id, ...plan, started: false, error: error?.message || 'resume failed' };
    };
    try {
      const input = {
        text: resumeText,
        mode: original.requestedMode || original.mode || 'auto',
        requestedMode: original.requestedMode,
      };
      const result = collaboration.resumeLimit ? collaboration.resumeLimit(room, input, current) : collaboration.start(room, input);
      return result?.then ? result.then(started, failed) : started();
    } catch (error) { return failed(error); }
  }

  function markRecovered(agentIds = [], via = 'account') {
    if (closed || !store?.data?.rooms || !Array.isArray(agentIds) || !agentIds.length) return [];
    const nowMs = nowFn();
    const targetSet = new Set(agentIds);
    if ((via === 'quota' || via === 'reset') && store.data?.limitedProfiles && typeof store.data.limitedProfiles === 'object') {
      for (const [key, info] of Object.entries(store.data.limitedProfiles)) {
        if (targetSet.has(info?.agent)) delete store.data.limitedProfiles[key];
      }
    }
    const actions = [];
    for (const room of store.data.rooms) {
      if (!room || room.demo || !room.limitedAgents || typeof room.limitedAgents !== 'object') continue;
      if (!Object.keys(room.limitedAgents).some(id => targetSet.has(id))) continue;
      const isActive = Boolean(collaboration?.isActive?.(room.id));
      const recovered = reconcileRecoveredAgents({ room, isActive, nowMs, forceAgents: agentIds, via });
      if (!recovered.length) continue;
      processRecovered(room, recovered, isActive);
      actions.push({ roomId: room.id, action: 'rejoin', agents: recovered.map(r => r.agent), via });
      const plan = planLimitRecovery({ room, isActive, nowMs, justRecovered: recovered });
      if (plan?.action === 'resume') {
        actions.push(dispatchResume(room, plan, nowMs));
      }
    }
    return actions.some(item => item?.then) ? Promise.all(actions) : actions;
  }

  function reconcileQuota(links = []) {
    if (!Array.isArray(links) || !links.length) return [];
    const recoveredIds = links.filter(hasAvailableQuota).map(link => link.id);
    return recoveredIds.length ? markRecovered(recoveredIds, 'quota') : [];
  }

  function tick() {
    if (closed || !store?.data?.rooms) return [];
    const nowMs = nowFn();
    ticks += 1;
    lastTickAt = new Date(nowMs).toISOString();
    const actions = [];
    let hasLimitedRooms = false;
    if (store.data?.limitedProfiles && typeof store.data.limitedProfiles === 'object') {
      for (const [key, info] of Object.entries(store.data.limitedProfiles)) {
        const resetMs = info?.resetAt ? Date.parse(info.resetAt) : NaN;
        const atMs = info?.at ? Date.parse(info.at) : NaN;
        const activeUntil = Number.isFinite(resetMs) ? resetMs : Number.isFinite(atMs) ? atMs + DEFAULT_LIMIT_COOLDOWN_MS : 0;
        if (activeUntil <= nowMs) delete store.data.limitedProfiles[key];
        else hasLimitedRooms = true;
      }
    }

    for (const room of store.data.rooms) {
      if (!room) continue;
      const isActive = Boolean(collaboration?.isActive?.(room.id));
      const recovered = reconcileRecoveredAgents({ room, isActive, nowMs, via: 'reset' });
      if (recovered.length) {
        processRecovered(room, recovered, isActive);
        actions.push({ roomId: room.id, action: 'rejoin', agents: recovered.map(r => r.agent), via: 'reset' });
      }
      if (!room.demo && room.limitedAgents && Object.keys(room.limitedAgents).length > 0) {
        hasLimitedRooms = true;
      }

      const plan = planLimitRecovery({
        room,
        isActive,
        nowMs,
        justRecovered: recovered,
      });
      if (!plan) continue;
      if (plan.action !== 'resume') {
        actions.push({ roomId: room.id, ...plan });
        continue;
      }
      actions.push(dispatchResume(room, plan, nowMs));
    }

    if (probeQuota && hasLimitedRooms && !probing && nowMs - lastProbeAt >= probeIntervalMs) {
      probing = true;
      lastProbeAt = nowMs;
      Promise.resolve()
        .then(() => probeQuota())
        .then(links => { if (!closed) reconcileQuota(links); })
        .catch(() => {})
        .finally(() => { probing = false; });
    }
    return actions.some(item => item?.then) ? Promise.all(actions) : actions;
  }

  if (pollMs > 0) {
    timer = setInterval(tick, pollMs);
    timer.unref?.();
  }

  function status() {
    return {
      running: !closed && Boolean(timer),
      pollMs,
      ticks,
      resumedCount,
      lastTickAt,
    };
  }

  function close() {
    if (closed) return;
    closed = true;
    if (timer) {
      clearInterval(timer);
      timer = null;
    }
  }

  return {
    tick,
    reconcileQuota,
    markRecovered,
    status,
    close,
  };
}
