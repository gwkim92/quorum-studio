import { spawn } from 'node:child_process';

// Prevents macOS idle sleep while agent turns are running, keeping a 60s grace
// window between back-to-back runs (inspired by T3 Code's KeepAwake.ts).
export function createKeepAwake({
  platform = process.platform,
  pid = process.pid,
  graceMs = 60_000,
  spawnFn = spawn,
} = {}) {
  const supported = platform === 'darwin';
  let activeRuns = 0;
  let child = null;
  let releaseTimer = null;
  let closed = false;
  let acquisitions = 0;

  function stopChild() {
    if (!child) return;
    const current = child;
    child = null;
    try { current.kill('SIGTERM'); } catch {}
  }

  function startChild() {
    if (closed || !supported || child) return;
    try {
      const spawned = spawnFn('caffeinate', ['-i', '-w', String(pid)], {
        stdio: 'ignore',
      });
      child = spawned;
      acquisitions += 1;
      spawned.unref?.();
      spawned.on?.('error', () => {
        if (child === spawned) child = null;
      });
      spawned.on?.('exit', () => {
        if (child === spawned) child = null;
      });
    } catch {
      child = null;
    }
  }

  function acquire() {
    if (closed) return false;
    activeRuns += 1;
    if (releaseTimer) {
      clearTimeout(releaseTimer);
      releaseTimer = null;
    }
    if (supported && !child) startChild();
    return true;
  }

  function release() {
    activeRuns = Math.max(0, activeRuns - 1);
    if (closed || activeRuns > 0 || !child || releaseTimer) return;
    releaseTimer = setTimeout(() => {
      releaseTimer = null;
      if (activeRuns === 0 && !closed) stopChild();
    }, graceMs);
    releaseTimer.unref?.();
  }

  function status() {
    return {
      supported,
      holding: Boolean(child),
      activeRuns,
      gracePending: Boolean(releaseTimer),
      acquisitions,
    };
  }

  function close() {
    if (closed) return;
    closed = true;
    activeRuns = 0;
    if (releaseTimer) {
      clearTimeout(releaseTimer);
      releaseTimer = null;
    }
    stopChild();
  }

  return {
    acquire,
    release,
    status,
    close,
  };
}
