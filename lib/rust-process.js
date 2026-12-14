// Private stdio channel for the development runtime. The host sends one
// launch header, then RPC frames or a single Claude prompt. Closing the
// channel terminates the worker, including during an idle session pool lease.
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';

function connectionError() {
  return Object.assign(Error('Rust runtime connection closed'), { code: 'ECONNRESET' });
}

export function rustLines(executable, provider, session) {
  return (program, args, { cwd, env, signal, onLine }) => {
    signal?.throwIfAborted();
    // Never put prompts, agent configuration, or credentials in the worker argv.
    // Provider profiles and per-turn MCP credentials are intentional. The
    // local web server's credentials and storage paths belong to the host.
    const workerEnv = { ...env };
    for (const key of ['QUORUM_DATA_DIR', 'HABLYU_DATA_DIR', 'QUORUM_AUTH_DIR', 'QUORUM_LOCAL_TOKEN', 'QUORUM_LOCAL_AUTH_DIALOG']) {
      delete workerEnv[key];
    }
    const child = spawn(executable, [], { cwd, env: workerEnv, stdio: ['pipe', 'pipe', 'ignore'] });
    let stopping = false;
    let closed = false;
    let failure;
    let status;
    const alive = () => !closed && !stopping && !failure && !status && child.exitCode === null && child.signalCode === null;
    function stop() {
      if (closed || stopping) return;
      stopping = true;
      child.stdin.destroy();
      // Cancellation must also interrupt a host pipe blocked on a slow CLI.
      if (child.pid && child.exitCode === null && child.signalCode === null) child.kill('SIGTERM');
    }
    function fail() {
      failure = connectionError();
      failure.code = 'RUNTIME_PROTOCOL';
      stop();
    }
    const send = value => {
      if (!alive()) return false;
      return child.stdin.write(JSON.stringify(value) + '\n');
    };
    const reader = createInterface({ input: child.stdout });
    reader.on('error', fail);
    child.stdin.on('error', () => {
      // An early provider exit may still have a diagnostic in the output pipe.
      if (!closed && !stopping && !status) child.stdin.destroy();
    });
    child.on('error', fail);
    reader.on('line', line => {
      if (closed || stopping) return;
      try {
        const frame = JSON.parse(line);
        if (status) return fail();
        if (frame.kind === 'line') onLine(frame.value);
        else if (frame.kind === 'exit') status = { code: frame.code, stderr: frame.stderr };
        else fail();
      } catch { fail(); }
    });
    const done = new Promise((resolve, reject) => {
      child.once('close', code => {
        closed = true;
        signal?.removeEventListener('abort', stop);
        reader.close();
        if (signal?.aborted) reject(signal.reason);
        else if (failure) reject(failure);
        else if (stopping) resolve({ code: null, stderr: '' });
        else if (code !== 0 || !status) reject(connectionError());
        else resolve(status);
      });
    });
    done.catch(() => {});
    signal?.addEventListener('abort', stop, { once: true });
    send({ version: 1, program, args, provider, session: provider === 'claude' ? session || null : null });
    return { send, stdin: { end: send }, done, stop, isAlive: alive };
  };
}
