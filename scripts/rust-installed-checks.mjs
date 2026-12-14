// Exercise an installed bundle without using the user's port, accounts or data.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { cpSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { rustBinary, rustLibrary } from './rust-binary.mjs';

const source = fileURLToPath(new URL('../', import.meta.url));
const rawFetch = globalThis.quorumRawFetch || fetch;

test('설치판은 빌드 누락 시 시작을 거부하고 재시작 후 같은 포트와 세션을 유지한다', { timeout: 45_000 }, async t => {
  const builds = [rustBinary('quorum-runtime'), rustBinary('quorum-http'),
    rustLibrary('quorum-storage'), rustLibrary('quorum-workflow')];
  const home = mkdtempSync(join(realpathSync(tmpdir()), 'quorum-installed-'));
  const app = join(home, 'Quorum Studio');
  const data = join(home, 'sessions');
  const release = join(app, 'target', 'release');
  const absent = join(home, 'missing-cli');
  const token = randomBytes(32).toString('hex');
  let child, closed;
  t.after(async () => {
    if (child && child.exitCode === null && !child.signalCode) child.kill('SIGKILL');
    await closed;
    rmSync(home, { recursive: true, force: true });
  });
  mkdirSync(release, { recursive: true });
  for (const name of ['package.json', 'server.js', 'lib']) {
    cpSync(join(source, name), join(app, name), { recursive: true });
  }
  for (const name of ['public', 'node_modules']) symlinkSync(join(source, name), join(app, name), 'dir');

  const probe = createServer().listen(0, '127.0.0.1');
  await once(probe, 'listening');
  const { port } = probe.address();
  await new Promise(resolve => probe.close(resolve));
  assert.notEqual(port, 4387);
  const base = 'http://127.0.0.1:' + port;
  async function start(installed) {
    child = spawn(process.execPath, [join(app, 'server.js'), '--rust-app'], {
      cwd: app, stdio: ['ignore', 'pipe', 'pipe'],
      env: {
        PATH: dirname(process.execPath), HOME: home, TMPDIR: home, PORT: String(port),
        QUORUM_DATA_DIR: data, QUORUM_AUTH_DIR: join(home, 'auth'), QUORUM_LOCAL_TOKEN: token,
        QUORUM_LOCAL_AUTH_DIALOG: '0', QUORUM_SKIP_SHELL_PATH: '1', QUORUM_REMOTE_PROXY_CHECK_BASE: 'off',
        QUORUM_NO_AUTOMATIONS: '1', QUORUM_NO_KEEP_AWAKE: '1', QUORUM_NO_OS_NOTIFY: '1',
        CODEX_BIN: absent, CLAUDE_BIN: absent, AGY_BIN: absent,
      },
    });
    closed = once(child, 'close');
    let log = '';
    child.stderr.on('data', block => { log += block; });
    const lines = createInterface({ input: child.stdout });
    const first = once(lines, 'line', { signal: AbortSignal.timeout(10_000) });
    const [line] = await Promise.race([first, closed]);
    if (!installed) {
      assert.ok(Number.isInteger(line) && line > 0, 'Missing Rust artifacts must fail startup');
      assert.match(log, /quorum-runtime/u);
      assert(!existsSync(data));
      return;
    }
    assert.equal(line, 'Quorum  ' + base, log.replaceAll(token, '[redacted]'));
    assert(existsSync(join(data, 'server.lock')));
    assert(!existsSync(join(app, '.data')));
  }
  async function stop() {
    child.kill('SIGTERM');
    assert.deepEqual(await closed, [0, null]);
    assert(!existsSync(join(data, 'server.lock')));
  }
  async function request(path, body) {
    const response = await rawFetch(base + '/api/' + path, {
      headers: { origin: base, 'x-quorum-auth': token, 'content-type': 'application/json', connection: 'close' },
      ...(body && { method: 'POST', body: JSON.stringify(body) }),
      signal: AbortSignal.timeout(5000), redirect: 'error',
    });
    assert.equal(response.headers.get('x-quorum-transport'), 'rust');
    assert(response.ok, 'HTTP ' + response.status);
    return response.json();
  }
  await start(false);
  for (const file of builds) symlinkSync(file, join(release, basename(file)));
  await start(true);
  const { id } = await request('rooms', { name: '재시작 검사' });
  await stop();
  await start(true);
  assert.equal((await request('rooms/' + id)).name, '재시작 검사');
  const storage = await request('storage');
  assert.equal(storage.backend, 'rust');
  assert.equal(storage.engine, 'sqlite-wal');
  await stop();
});
