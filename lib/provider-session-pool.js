import { createHash } from 'node:crypto';

function stableValue(value) {
  if (Array.isArray(value)) return value.map(stableValue);
  if (value && typeof value === 'object') {
    const out = {};
    for (const key of Object.keys(value).sort()) {
      const val = value[key];
      if (val !== undefined) out[key] = stableValue(val);
    }
    return out;
  }
  return value;
}

export function poolKey(parts) {
  return createHash('sha256').update(JSON.stringify(stableValue(parts))).digest('hex');
}

// Resident worker process pool (inspired by T3 Code's ProviderSessionManager).
// Reuses initialized RPC worker processes (e.g. codex app-server) when CLI args, cwd,
// and env match and no turn-ephemeral MCP server is attached.
export function createProviderSessionPool({ maxEntries = 6, idleMs = 180_000 } = {}) {
  const idleQueues = new Map();
  const idleOrder = [];
  const active = new Set();
  let closed = false;
  let hits = 0;
  let misses = 0;
  let evictions = 0;

  function removeEntry(entry, { countEviction = false, stopResource = true } = {}) {
    clearTimeout(entry.timer);
    const queue = idleQueues.get(entry.key);
    if (queue) {
      const qIdx = queue.indexOf(entry);
      if (qIdx >= 0) queue.splice(qIdx, 1);
      if (!queue.length) idleQueues.delete(entry.key);
    }
    const oIdx = idleOrder.indexOf(entry);
    if (oIdx >= 0) idleOrder.splice(oIdx, 1);
    if (countEviction) evictions += 1;
    if (stopResource) {
      try { entry.resource?.stop?.(); } catch {}
    }
  }

  async function acquire(key, createFn) {
    if (closed) throw Error('Session pool is closed');
    const queue = idleQueues.get(key);
    while (queue?.length) {
      const entry = queue[queue.length - 1];
      const alive = typeof entry.resource?.isAlive === 'function' ? entry.resource.isAlive() : true;
      removeEntry(entry, { stopResource: !alive });
      if (alive) {
        hits += 1;
        active.add(entry.resource);
        return { resource: entry.resource, reused: true };
      }
    }
    misses += 1;
    const resource = await createFn();
    active.add(resource);
    return { resource, reused: false };
  }

  function release(key, resource, { reusable = true } = {}) {
    active.delete(resource);
    const alive = typeof resource?.isAlive === 'function' ? resource.isAlive() : Boolean(resource);
    if (closed || !reusable || !alive || maxEntries <= 0) {
      try { resource?.stop?.(); } catch {}
      return false;
    }
    while (idleOrder.length >= maxEntries) {
      removeEntry(idleOrder[0], { countEviction: true, stopResource: true });
    }
    const entry = { key, resource, timer: null };
    entry.timer = setTimeout(() => {
      removeEntry(entry, { countEviction: true, stopResource: true });
    }, idleMs);
    entry.timer.unref?.();
    let queue = idleQueues.get(key);
    if (!queue) {
      queue = [];
      idleQueues.set(key, queue);
    }
    queue.push(entry);
    idleOrder.push(entry);
    return true;
  }

  function stats() {
    return {
      active: active.size,
      idle: idleOrder.length,
      hits,
      misses,
      evictions,
    };
  }

  function closeAll() {
    if (closed) return;
    closed = true;
    for (const entry of [...idleOrder]) {
      removeEntry(entry, { stopResource: true });
    }
    for (const resource of [...active]) {
      try { resource?.stop?.(); } catch {}
    }
    active.clear();
  }

  return {
    acquire,
    release,
    stats,
    closeAll,
  };
}
