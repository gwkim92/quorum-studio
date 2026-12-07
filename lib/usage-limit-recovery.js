export const MAX_OVERDUE_ARM_MS = 24 * 60 * 60 * 1000;

function validFutureReset(resetMs, nowMs) {
  if (!Number.isFinite(resetMs)) return '';
  if (resetMs <= nowMs) return '';
  if (resetMs - nowMs > MAX_OVERDUE_ARM_MS) return '';
  return new Date(resetMs).toISOString();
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
  return relMs > 0 ? validFutureReset(nowMs + relMs, nowMs) : '';
}

// Idempotent quota/429 auto-resume planner (inspired by T3 Code's UsageLimitRecoveryWorker.ts).
export function planLimitRecovery({ room, isActive = false, nowMs = Date.now() } = {}) {
  if (!room || room.demo || room.autoResumeOnLimit !== true || isActive) return null;
  const run = room.run;
  if (!run || run.status !== 'error' || run.lastErrorClass !== 'usage_limit' || !run.id) return null;
  const resetMs = Date.parse(run.usageLimitResetAt || '');
  if (!Number.isFinite(resetMs)) return null;

  const identity = `${room.id}:${run.id}:${resetMs}`;
  if (room.limitRecovery?.dispatchedKey === identity) return null;
  if (nowMs - resetMs > MAX_OVERDUE_ARM_MS) return null;

  if (resetMs > nowMs) {
    return {
      action: 'wait',
      identity,
      resetAt: new Date(resetMs).toISOString(),
      remainingMs: resetMs - nowMs,
    };
  }
  return {
    action: 'resume',
    identity,
    resetAt: new Date(resetMs).toISOString(),
  };
}

export function createUsageLimitRecoveryWorker({
  store,
  collaboration,
  publish,
  pollMs = 30_000,
  nowFn = Date.now,
} = {}) {
  let timer = null;
  let closed = false;
  let ticks = 0;
  let resumedCount = 0;
  let lastTickAt = '';

  function tick() {
    if (closed || !store?.data?.rooms) return [];
    const nowMs = nowFn();
    ticks += 1;
    lastTickAt = new Date(nowMs).toISOString();
    const actions = [];

    for (const room of store.data.rooms) {
      const plan = planLimitRecovery({
        room,
        isActive: Boolean(collaboration?.isActive?.(room.id)),
        nowMs,
      });
      if (!plan) continue;
      if (plan.action !== 'resume') {
        actions.push({ roomId: room.id, ...plan });
        continue;
      }

      room.limitRecovery = {
        runId: room.run.id,
        resetAt: plan.resetAt,
        dispatchedKey: plan.identity,
        dispatchedAt: new Date(nowMs).toISOString(),
      };
      try { store.save?.({ autoBackup: false }); } catch {}
      publish?.(room);

      try {
        collaboration?.start?.(room, {
          text: '할당량 한도가 해제되었습니다. 중단된 지점부터 이어서 진행하세요.',
          mode: room.run.requestedMode || room.run.mode || 'auto',
          requestedMode: room.run.requestedMode,
        });
        resumedCount += 1;
        actions.push({ roomId: room.id, ...plan, started: true });
      } catch (error) {
        actions.push({ roomId: room.id, ...plan, started: false, error: error?.message || 'resume failed' });
      }
    }
    return actions;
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
    status,
    close,
  };
}
