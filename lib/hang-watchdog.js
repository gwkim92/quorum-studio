// Orca-inspired Hang Watchdog tracking active AI turns and surfacing silent stalls.

const MAX_RECENT_INCIDENTS = 30;

export function createHangWatchdog({
  warnAfterMs = 90_000,
  stallAfterMs = 240_000,
  checkIntervalMs = 15_000,
  now = () => Date.now(),
  onWarn,
  onStall,
} = {}) {
  const active = new Map();
  const recentIncidents = [];
  let timer = null;
  let warnings = 0;
  let stalls = 0;

  function recordIncident(entry, level, silenceMs) {
    const incident = {
      level,
      turnKey: entry.turnKey,
      agent: entry.meta?.agent || '',
      roomId: entry.meta?.roomId || '',
      stage: entry.meta?.stage || '',
      silenceMs,
      note: entry.lastNote || '',
      at: new Date(now()).toISOString(),
    };
    recentIncidents.push(incident);
    if (recentIncidents.length > MAX_RECENT_INCIDENTS) recentIncidents.shift();
    return incident;
  }

  function sweep() {
    const currentMs = now();
    for (const entry of active.values()) {
      if (entry.paused?.()) {
        entry.wasPaused = true;
        continue;
      }
      if (entry.wasPaused) {
        entry.wasPaused = false;
        entry.lastBeatAt = currentMs;
        entry.warned = entry.stalled = false;
      }
      const silenceMs = Math.max(0, currentMs - entry.lastBeatAt);
      if (!entry.stalled && silenceMs >= stallAfterMs) {
        entry.stalled = true;
        entry.warned = true;
        stalls += 1;
        const incident = recordIncident(entry, 'stall', silenceMs);
        try { entry.onStall?.(incident); } catch {}
        try { onStall?.(incident); } catch {}
      } else if (!entry.warned && silenceMs >= warnAfterMs) {
        entry.warned = true;
        warnings += 1;
        const incident = recordIncident(entry, 'warn', silenceMs);
        try { entry.onWarn?.(incident); } catch {}
        try { onWarn?.(incident); } catch {}
      }
    }
  }

  function ensureTimer() {
    if (timer || checkIntervalMs <= 0) return;
    timer = setInterval(sweep, checkIntervalMs);
    timer.unref?.();
  }

  function stopTimerIfIdle() {
    if (timer && active.size === 0) {
      clearInterval(timer);
      timer = null;
    }
  }

  function track(turnKey, meta = {}, callbacks = {}) {
    const ts = now();
    const entry = {
      turnKey: String(turnKey),
      meta,
      startedAt: ts,
      lastBeatAt: ts,
      lastNote: '',
      warned: false,
      stalled: false,
      paused: callbacks.paused,
      onWarn: callbacks.onWarn,
      onStall: callbacks.onStall,
    };
    active.set(entry.turnKey, entry);
    ensureTimer();

    return {
      heartbeat(note = '') {
        const cur = active.get(entry.turnKey);
        if (!cur) return;
        cur.lastBeatAt = now();
        if (note) cur.lastNote = String(note).slice(0, 120);
        cur.warned = false;
        cur.stalled = false;
      },
      finish() {
        active.delete(entry.turnKey);
        stopTimerIfIdle();
      },
    };
  }

  function stats() {
    return {
      warnAfterMs,
      stallAfterMs,
      activeTurns: active.size,
      warnings,
      stalls,
      recentIncidents: [...recentIncidents],
    };
  }

  function close() {
    if (timer) {
      clearInterval(timer);
      timer = null;
    }
    active.clear();
  }

  return { track, sweep, stats, close };
}
