import { monitorEventLoopDelay } from 'node:perf_hooks';

const roundMs = ns => (Number.isFinite(ns) ? Math.round((ns / 1e6) * 100) / 100 : 0);

export function createEventLoopMonitor({ resolutionMs = 20 } = {}) {
  const hist = monitorEventLoopDelay({ resolution: resolutionMs });
  hist.enable();
  let closed = false;

  function snapshot() {
    if (closed) return { minMs: 0, meanMs: 0, p95Ms: 0, maxMs: 0, closed: true };
    return {
      minMs: roundMs(hist.min),
      meanMs: roundMs(hist.mean),
      p95Ms: roundMs(hist.percentile(95)),
      maxMs: roundMs(hist.max),
    };
  }

  function close() {
    if (closed) return;
    closed = true;
    try { hist.disable(); } catch {}
  }

  return { snapshot, close };
}

export function createStreamBudget({ maxQueuedBytes = 2_000_000 } = {}) {
  let eventsSent = 0;
  let bytesSent = 0;
  let backpressureDrops = 0;

  function write(res, frame) {
    if (!res || res.writableEnded || res.destroyed || res.writable === false) return false;
    if ((res.writableLength || 0) > maxQueuedBytes) {
      backpressureDrops += 1;
      try { res.end(); } catch {}
      return false;
    }
    try {
      res.write(frame);
    } catch {
      try { res.destroy?.(); } catch {}
      return false;
    }
    eventsSent += 1;
    bytesSent += Buffer.byteLength(String(frame || ''), 'utf8');
    return true;
  }

  function stats() {
    return {
      maxQueuedBytes,
      eventsSent,
      bytesSent,
      backpressureDrops,
    };
  }

  return { write, stats };
}

export function buildRuntimeDiagnostics({
  startedAt,
  appVersion,
  store,
  sessionPool,
  keepAwake,
  collaboration,
  streams,
  eventLoop,
  streamBudget,
  limitRecovery,
  hangWatchdog,
  automations,
} = {}) {
  const mem = process.memoryUsage();
  const toMb = bytes => Math.round((bytes / (1024 * 1024)) * 10) / 10;
  return {
    ok: true,
    version: appVersion || '',
    startedAt: startedAt || '',
    uptimeSec: Math.round(process.uptime()),
    pid: process.pid,
    nodeVersion: process.version,
    memory: {
      rssMb: toMb(mem.rss),
      heapUsedMb: toMb(mem.heapUsed),
      heapTotalMb: toMb(mem.heapTotal),
    },
    eventLoop: eventLoop?.snapshot?.() || null,
    storage: {
      ...(store?.status?.() || {}),
      sqlite: store?.sqlite?.stats?.() || null,
    },
    sessionPool: sessionPool?.stats?.() || null,
    keepAwake: keepAwake?.status?.() || null,
    activeRuns: collaboration?.activeRuns?.() || [],
    sse: {
      connections: streams?.size || 0,
      ...(streamBudget?.stats?.() || {}),
    },
    limitRecovery: limitRecovery?.status?.() || null,
    hangWatchdog: hangWatchdog?.stats?.() || null,
    automations: automations?.stats?.() || null,
  };
}
