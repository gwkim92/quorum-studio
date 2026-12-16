import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { structuredFailure } from './provider-failure.js';

export function processLines(bin, args, { cwd, signal, env = process.env, onLine }) {
  signal?.throwIfAborted();
  const child = spawn(bin, args, { cwd, env, detached: true, stdio: ['pipe', 'pipe', 'pipe'] });
  let stderr = '';
  let killTimer;
  let closed = false;
  function stop() {
    if (closed || !child.pid || killTimer) return;
    try { process.kill(-child.pid, 'SIGTERM'); } catch {}
    killTimer = setTimeout(() => {
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
    }, 1200);
    killTimer.unref();
  }
  signal?.addEventListener('abort', stop, { once: true });
  child.stdin.on('error', () => {});
  child.stderr.setEncoding('utf8');
  child.stderr.on('data', chunk => { stderr = (stderr + chunk).slice(-2500); });
  const lines = createInterface({ input: child.stdout });
  lines.on('line', line => {
    try {
      const value = JSON.parse(line);
      if (value && typeof value === 'object') onLine(value);
    } catch {}
  });
  const done = new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('close', code => {
      closed = true;
      clearTimeout(killTimer);
      signal?.removeEventListener('abort', stop);
      lines.close();
      if (signal?.aborted) reject(signal.reason);
      else resolve({ code, stderr });
    });
  });
  done.catch(() => {});
  return {
    send: value => child.stdin.write(JSON.stringify(value) + '\n'),
    stdin: child.stdin,
    done,
    stop,
    isAlive: () => !closed,
  };
}

export function rpc(bin, args, { jsonrpc, handle, notify, spawnLines = processLines, ...options }) {
  const pending = new Map();
  let seq = 0;
  let failure;
  let currentHandle = handle;
  let currentNotify = notify;
  const send = value => transport.send(jsonrpc ? { jsonrpc: '2.0', ...value } : value);
  function rejectAll(error) {
    failure = error;
    for (const { reject } of pending.values()) reject(error);
    pending.clear();
  }
  const abort = () => rejectAll(options.signal?.reason);
  options.signal?.addEventListener('abort', abort, { once: true });
  const transport = spawnLines(bin, args, {
    ...options,
    onLine(value) {
      if (value.method) {
        if (value.id !== undefined) {
          Promise.resolve().then(() => currentHandle(value.method, value.params)).then(
            result => send({ id: value.id, result }),
            () => send({ id: value.id, error: { code: -32601, message: 'Unsupported client request' } }),
          );
        } else currentNotify(value.method, value.params);
        return;
      }
      const request = pending.get(value.id);
      if (!request) return;
      pending.delete(value.id);
      if (value.error) {
        request.reject(Object.assign(new Error(value.error.message), {
          code: value.error.code, providerSignal: structuredFailure(value.error),
        }));
      } else request.resolve(value.result);
    },
  });
  transport.done.then(
    ({ code, stderr }) => {
      const error = new Error(stderr || `Agent process exited (${code}).`);
      // A silent transport exit is distinct from a provider RPC error. Only
      // the host can determine whether it is still safe to reconnect.
      if (!stderr && spawnLines !== processLines) error.code = 'ECONNRESET';
      rejectAll(error);
    },
    rejectAll,
  ).finally(() => options.signal?.removeEventListener('abort', abort));

  function setHandlers({ handle: nextHandle, notify: nextNotify } = {}) {
    if (nextHandle) currentHandle = nextHandle;
    if (nextNotify) currentNotify = nextNotify;
  }

  function attachTurnSignal(turnSignal) {
    if (!turnSignal) return () => {};
    const onTurnAbort = () => {
      rejectAll(turnSignal.reason);
      transport.stop();
    };
    if (turnSignal.aborted) {
      onTurnAbort();
      return () => {};
    }
    turnSignal.addEventListener('abort', onTurnAbort, { once: true });
    return () => turnSignal.removeEventListener('abort', onTurnAbort);
  }

  return {
    request(method, params) {
      if (failure) return Promise.reject(failure);
      const id = ++seq;
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject });
        send({ id, method, params });
      });
    },
    notify: (method, params) => send({ method, params }),
    setHandlers,
    attachTurnSignal,
    isAlive: () => transport.isAlive() && !failure,
    exit: transport.done,
    stop: transport.stop,
  };
}
