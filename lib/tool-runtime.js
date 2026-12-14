// Only server startup selects the native worker. No environment variable,
// session, MCP definition or request can switch the running host to a new one.
import { execFile, spawn } from 'node:child_process';
import { isAbsolute } from 'node:path';
import { createInterface } from 'node:readline';
import { promisify } from 'node:util';

const nodeExec = promisify(execFile);
let runtime;
export function installToolRuntime(binary) {
  if (runtime || !isAbsolute(binary)) throw Error('Invalid tool runtime');
  runtime = binary;
}
export const nativeTools = () => Boolean(runtime);

function workerError(code) {
  return Object.assign(Error('외부 도구를 실행하지 못했습니다.'), { code });
}

const failures = new Map([
  ['missing', 'ENOENT'], ['permission', 'EACCES'], ['buffer', 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER'],
  ['protocol', 'protocol'], ['empty', 'empty'], ['outdated', 'outdated'], ['process', 'process'],
]);

// Keep stdin open as a cancellation channel. Credentials and commands go only
// to the private pipe, never to the worker's argv or the worker environment.
function invoke(request, { cwd, env = process.env, signal, timeout, onFrame }) {
  return new Promise((resolve, reject) => {
    signal?.throwIfAborted();
    const filtered = Object.fromEntries(Object.entries(env).filter(([key, value]) =>
      typeof value === 'string' && !/^QUORUM_.*_(?:TOKEN|URL)$/.test(key)
      && !['QUORUM_DATA_DIR', 'HABLYU_DATA_DIR', 'QUORUM_AUTH_DIR', 'QUORUM_LOCAL_AUTH_DIALOG'].includes(key)));
    const header = JSON.stringify({ ...request, version: 1, env: filtered });
    const worker = spawn(runtime, ['--tool-v1'], { cwd, env: {}, stdio: ['pipe', 'pipe', 'ignore'] });
    const lines = createInterface({ input: worker.stdout });
    let terminal, failure, force;
    const stop = error => {
      if (failure) return;
      failure = error;
      worker.stdin.destroy();
      if (worker.pid && worker.exitCode == null && !worker.signalCode) {
        worker.kill('SIGTERM');
        force = setTimeout(() => worker.kill('SIGKILL'), 3500);
        force.unref();
      }
    };
    const abort = () => stop(Object.assign(workerError('ABORT_ERR'), { name: 'AbortError', killed: true }));
    const timer = timeout > 0 ? setTimeout(() => stop(Object.assign(workerError('ETIMEDOUT'), { killed: true })), timeout) : undefined;
    timer?.unref();
    signal?.addEventListener('abort', abort, { once: true });
    lines.on('error', () => stop(workerError('RUNTIME_PROTOCOL')));
    worker.on('error', err => stop(workerError(err.code)));
    worker.stdin.on('error', () => worker.stdin.destroy());
    lines.on('line', line => {
      if (failure) return;
      try {
        const frame = JSON.parse(line);
        if (terminal) throw Error();
        if (frame.kind === 'line') onFrame(frame.value);
        else if (frame.kind === 'exit' || frame.kind === 'error') terminal = frame;
        else throw Error();
      } catch { stop(workerError('RUNTIME_PROTOCOL')); }
    });
    worker.once('close', code => {
      clearTimeout(timer);
      clearTimeout(force);
      signal?.removeEventListener('abort', abort);
      lines.close();
      if (failure) return reject(failure);
      if (terminal?.kind === 'error') return reject(workerError(failures.get(terminal.reason) || 'RUNTIME_PROTOCOL'));
      if (code !== 0 || terminal?.kind !== 'exit') return reject(workerError('RUNTIME_PROTOCOL'));
      resolve(terminal.code);
    });
    worker.stdin.write(header + '\n');
  });
}

function decode(frame) {
  if (!['stdout','stderr'].includes(frame.stream) || typeof frame.data !== 'string') throw Error();
  return Buffer.from(frame.data, 'base64');
}

export async function executeTool(program, args, options = {}) {
  if (!runtime) return nodeExec(program, args, options);
  const kind = program === process.execPath ? 'node' : program === 'npx' ? 'tsc' : program;
  if (!['git', 'gh', 'node', 'tsc'].includes(kind)) throw workerError('UNSUPPORTED_TOOL');
  const chunks = { stdout: [], stderr: [] };
  const read = key => {
    const buffer = Buffer.concat(chunks[key]);
    return options.encoding === 'buffer' || options.encoding === null ? buffer : buffer.toString(options.encoding || 'utf8');
  };
  let code;
  try {
    code = await invoke({ kind, program, args, maxBuffer: options.maxBuffer }, {
      ...options, onFrame(frame) {
        const bytes = decode(frame);
        chunks[frame.stream].push(bytes);
      },
    });
  } catch (error) {
    throw Object.assign(error, { stdout: read('stdout'), stderr: read('stderr') });
  }
  const result = { stdout: read('stdout'), stderr: read('stderr') };
  if (code !== 0) throw Object.assign(workerError(code), result);
  return result;
}

export function runNativeShell(command, options, append) {
  return invoke({ kind: 'shell', program: '/bin/sh', args: ['-lc', command] },
    { ...options, onFrame: frame => append(decode(frame)) });
}

export function probeNativeMcp(server, options, info) {
  return invoke({ kind: 'mcp', program: server.command, args: server.args ?? [], name: server.name }, {
    ...options,
    onFrame(frame) {
      if (['tools', 'addon', 'scene'].includes(frame.stage)) info.stage = frame.stage;
      else if (Number.isSafeInteger(frame.toolCount)) info.toolCount = frame.toolCount;
      else if (typeof frame.editorTools === 'boolean') info.editorTools = frame.editorTools;
      else if (typeof frame.blenderVersion === 'string' && /^\d+\.\d+(?:\.\d+)?$/.test(frame.blenderVersion)) info.blenderVersion = frame.blenderVersion;
      else throw Error();
    },
  });
}
