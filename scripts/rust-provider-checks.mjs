// Run only with the temporary stdio providers below. No server or login required.
import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after, before } from 'node:test';
import { createProviderSessionPool } from '../lib/provider-session-pool.js';
import { rustBinary, rustLibrary } from './rust-binary.mjs';

const overrides = { codex: 'CODEX_BIN', claude: 'CLAUDE_BIN', anti: 'AGY_BIN' };
const previous = { ...process.env };
let home, rust, node, executable, library, storageLibrary, httpExecutable;
before(async () => {
  executable = rustBinary('quorum-runtime');
  library = rustLibrary('quorum-workflow');
  storageLibrary = rustLibrary('quorum-storage');
  httpExecutable = rustBinary('quorum-http');
  home = mkdtempSync(join(realpathSync(tmpdir()), 'quorum-rust-providers-'));
  // providers.js captures the environment on import. Keep real credentials and
  // account folders out of both the reference runner and its Rust counterpart.
  for (const key of Object.keys(process.env)) if (!key.startsWith('NODE_TEST_')) delete process.env[key];
  Object.assign(process.env, {
    PATH: dirname(process.execPath), HOME: home, TMPDIR: home, QUORUM_AUTH_DIR: join(home, 'auth'),
    QUORUM_SKIP_SHELL_PATH: '1', QUORUM_TURN_TIMEOUT: '10000',
  });
  const fixture = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url));
  for (const [id, key] of Object.entries(overrides)) {
    process.env[key] = join(home, id + '.mjs');
    writeFileSync(process.env[key], fixture, { mode: 0o700 });
  }
  const { runProvider, createRustProvider } = await import('../lib/providers.js');
  node = runProvider;
  rust = createRustProvider(executable);
});
after(() => {
  for (const key of Object.keys(process.env)) if (!(key in previous)) delete process.env[key];
  Object.assign(process.env, previous);
  if (home) rmSync(home, { recursive: true, force: true });
});

function workspace(scenario = '') {
  const cwd = mkdtempSync(join(home, '작업 사본 '));
  writeFileSync(join(cwd, '.fixture'), scenario);
  const rows = () => readFileSync(join(cwd, 'calls.jsonl'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
  return {
    cwd, rows, starts: () => rows().filter(row => row.pid), methods: () => rows().flatMap(row => row.method || []),
    async ready(field) {
      const log = join(cwd, 'calls.jsonl');
      const deadline = Date.now() + 6000;
      while (Date.now() < deadline) {
        // The fixture creates the file before its first write. While it is
        // running, only parse complete JSONL records. Final reads stay strict.
        if (existsSync(log)) {
          const lines = readFileSync(log, 'utf8').split('\n');
          lines.pop();
          if (lines.some(line => JSON.parse(line)[field])) return;
        }
        await delay(20);
      }
      assert.fail('test provider did not reach ' + field);
    },
    async turn(id, opts = {}, runner = rust) {
      assert.equal(process.env[overrides[id]], join(home, id + '.mjs'));
      const events = [];
      const text = await runner(id, {
        cwd, prompt: '한글\n"입력" 🧭', writable: false, signal: new AbortController().signal,
        ...Object.fromEntries(['Session', 'SessionReset', 'Text', 'Activity', 'Model', 'Context']
          .map(name => ['on' + name, value => events.push([name, value])])),
        ...opts,
      });
      return { text, events };
    },
  };
}

for (const id of Object.keys(overrides)) {
  test(id + ' 실제 표준 입출력과 세션 재개 결과가 기존 실행기와 일치한다', async () => {
    const ref = workspace();
    const actual = workspace();
    for (const opts of [{}, { session: 'previous' }]) {
      const result = await actual.turn(id, opts);
      assert.deepEqual(result, await ref.turn(id, opts, node));
      assert.equal(result.text, id === 'claude' ? '{"message":"안녕 🧭"}' : '안녕 🧭');
      assert.ok(result.events.some(([kind, value]) => kind === 'Session' && value === (opts.session || 'new-session')));
      assert.deepEqual(result.events.filter(([kind]) => kind === 'Text').map(([, value]) => value), ['안녕 ', '안녕 🧭']);
    }
    assert.deepEqual(actual.rows().flatMap(row => row.prompt || []), ['한글\n"입력" 🧭', '한글\n"입력" 🧭']);
    assert.deepEqual(actual.methods(), ref.methods());
    assert.deepEqual(actual.starts().map(row => row.args), ref.starts().map(row => row.args));
    assert.ok(actual.starts().every(row => row.provider === id && row.parent !== process.pid));
    assert.ok(ref.starts().every(row => row.parent === process.pid));
    const args = actual.starts().at(-1).args;
    assert.ok(!args.some(arg => arg.includes('한글')));
    if (id === 'claude') {
      assert.ok(args.includes('--print') && args.includes('stream-json'));
      assert.equal(args[args.indexOf('--permission-mode') + 1], 'dontAsk');
      assert.equal(args[args.indexOf('--resume') + 1], 'previous');
    } else {
      assert.equal(args[0], id === 'codex' ? 'app-server' : 'acp');
      assert.ok(args.includes(id === 'codex' ? 'stdio://' : '--sandbox'));
      assert.ok(actual.methods().includes(id === 'codex' ? 'thread/resume' : 'session/resume'));
    }
  });

  test(id + ' 만료된 세션은 응답을 받기 전에 한 번만 초기화한다', async () => {
    const app = workspace();
    const { events } = await app.turn(id, { session: 'expired' });
    assert.deepEqual(app.rows().flatMap(row => row.session || []), ['expired', 'new-session']);
    assert.equal(events.filter(([kind]) => kind === 'SessionReset').length, 1);
    assert.ok(events.some(([kind, value]) => kind === 'Session' && value === 'new-session'));
  });
}

test('보관된 Codex 스레드와 구형 ACP 세션을 기존 ID로 복구한다', async () => {
  const app = workspace('legacy');
  await app.turn('codex', { session: 'archived' });
  await app.turn('anti', { session: 'previous' });
  assert.deepEqual(app.methods().filter(m => m.startsWith('thread/')), ['thread/resume', 'thread/unarchive', 'thread/resume']);
  assert.ok(app.methods().includes('session/load'));
  assert.ok(!app.methods().includes('session/new'));
});

test('재개 기능이 없는 ACP는 누락된 명령을 호출하지 않고 새 세션으로 전환한다', async () => {
  const app = workspace('no-resume');
  const { events } = await app.turn('anti', { session: 'previous' });
  assert.deepEqual(app.methods().filter(m => m.startsWith('session/')), ['session/new', 'session/prompt']);
  assert.equal(events.filter(([kind]) => kind === 'SessionReset').length, 1);
});

test('Codex 승인 응답은 사용자 선택을 따르고 읽기 전용 ACP 편집은 거부한다', async () => {
  const app = workspace();
  const calls = [];
  await app.turn('codex', { prompt: 'permission' });
  for (const consent of [false, true]) {
    await app.turn('codex', { prompt: 'permission', onMcpPermission: async p => { calls.push(p.toolId); return consent; } });
  }
  await app.turn('anti', { prompt: 'permission' });
  assert.deepEqual(calls, ['example', 'example']);
  const [unanswered, deny, allow, edit] = app.rows().flatMap(row => row.permission || []);
  assert.equal(unanswered.action, 'decline');
  assert.equal(deny.action, 'decline');
  assert.equal(allow.action, 'accept');
  assert.equal(edit.outcome.optionId, 'no');
});

test('풀 대기 중 들어온 승인은 이전 턴에 전달하지 않고 다음 턴에 새 콜백을 연결한다', async t => {
  const app = workspace();
  const pool = createProviderSessionPool();
  let idle;
  const sessionPool = {
    ...pool,
    release(key, link, opts) { idle = link; return pool.release(key, link, opts); },
  };
  t.after(async () => {
    pool.closeAll();
    await idle?.exit;
  });
  const calls = [];
  await app.turn('codex', { sessionPool, onMcpPermission() { calls.push('old'); return true; } });
  assert.equal(pool.stats().idle, 1);
  idle.notify('fixture/latePermission', {});
  await app.ready('lateReply');
  assert.equal(app.rows().find(row => row.lateReply).lateReply.code, -32601);
  await app.turn('codex', { sessionPool, prompt: 'permission', onMcpPermission() { calls.push('new'); return true; } });
  assert.equal(pool.stats().hits, 1);
  assert.deepEqual(calls, ['new']);
});

test('일회성 Codex MCP 환경은 재사용하거나 명령행에 노출하지 않는다', async t => {
  const app = workspace();
  const sessionPool = createProviderSessionPool();
  t.after(() => sessionPool.closeAll());
  const shell = { mcp: { command: process.execPath, args: [], env: { QUORUM_SHELL_TOKEN: 'temporary-mcp-secret' } } };
  for (let i = 0; i < 2; i++) await app.turn('codex', { sessionPool, shell });
  assert.equal(sessionPool.stats().idle, 0);
  assert.equal(app.starts().length, 2);
  for (const { args, hasTurnToken } of app.starts()) {
    assert.equal(hasTurnToken, true);
    assert.ok(args.some(arg => arg.includes('QUORUM_SHELL_TOKEN')));
    assert.ok(args.every(arg => !arg.includes('temporary-mcp-secret')));
  }
});

test('한도 오류를 전달하고 이미 출력한 작업을 새 세션으로 중복 실행하지 않는다', async () => {
  const app = workspace('partial');
  await assert.rejects(app.turn('codex', { prompt: 'quota' }), { kind: 'quota', quotaLimited: true });
  await assert.rejects(app.turn('claude', { session: 'previous', writable: true }), { kind: 'session' });
  assert.equal(app.starts().length, 2);
});

test('세션이 이미 열린 뒤에는 텍스트가 없어도 같은 작업을 다시 보내지 않는다', async () => {
  for (const id of Object.keys(overrides)) {
    const app = workspace('after-open');
    await assert.rejects(app.turn(id, { session: 'previous', writable: true }), { kind: 'session' });
    assert.equal(app.rows().filter(row => row.prompt).length, 1, id);
    assert.equal(app.starts().length, 1, id);
  }
});

for (const id of ['codex', 'anti']) {
  test(id + ' 같은 실행 환경만 재사용하고 종료된 작업자를 교체한다', { timeout: 30_000 }, async t => {
    const app = workspace();
    const pool = createProviderSessionPool();
    const workers = new Set();
    const sessionPool = {
      ...pool,
      release(key, client, opts) { workers.add(client); return pool.release(key, client, opts); },
    };
    t.after(async () => {
      pool.closeAll();
      await Promise.allSettled([...workers].map(worker => worker.exit));
    });
    await app.turn(id, { sessionPool }, node);
    await app.turn(id, { sessionPool });
    await app.turn(id, { sessionPool, prompt: 'exit-after-turn' });
    assert.equal(app.starts().length, 2);
    assert.equal(pool.stats().hits, 1);
    await [...workers].at(-1).exit;
    await app.turn(id, { sessionPool, session: 'previous' });
    assert.equal(app.starts().length, 3);
    await app.turn(id, { sessionPool, writable: true });
    assert.equal(app.starts().length, 4);
    const profile = join(home, 'separate');
    await app.turn(id, { sessionPool, accountEnv: { CODEX_HOME: profile } });
    assert.equal(app.starts().length, 5);
    assert.equal(app.starts().at(-1).profile, profile);
    assert.equal(pool.stats().active, 0);
  });
}

function assertStopped(app) {
  assert.equal(app.starts().length, 1);
  const { pid } = app.starts()[0];
  assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' });
}

for (const id of ['codex', 'anti']) {
  test(id + ' 세션 재개 중 연결이 끊기면 같은 ID로 한 번만 재연결한다', async () => {
    const app = workspace('disconnect-once');
    const { text, events } = await app.turn(id, { session: 'saved' });
    assert.equal(text, '안녕 🧭');
    assert.deepEqual(app.rows().flatMap(row => row.session || []), ['saved', 'saved']);
    assert.equal(app.rows().filter(row => row.prompt).length, 1);
    assert.equal(events.filter(([kind, value]) => kind === 'Activity' && value === 'retrying').length, 1);
    assert(!events.some(([kind]) => kind === 'SessionReset'));
    const offline = workspace('disconnect-always');
    await assert.rejects(offline.turn(id, { session: 'saved' }), { kind: 'connection' });
    assert.equal(offline.starts().length, 2);
    const inFlight = workspace('disconnect-after-prompt');
    await assert.rejects(inFlight.turn(id, { session: 'saved', writable: true }), { kind: 'connection' });
    assert.equal(inFlight.rows().filter(row => row.prompt).length, 1);
    assertStopped(inFlight);
  });
}

test('서로 다른 세션의 실행을 개별 취소하고 프로세스 종료까지 기다린다', async t => {
  const pool = createProviderSessionPool();
  t.after(() => pool.closeAll());
  const runs = ['codex', 'anti', 'claude'].map(id => {
    const app = workspace('hang');
    const controller = new AbortController();
    const turn = app.turn(id, { sessionPool: pool, signal: controller.signal });
    turn.catch(() => {});
    return { app, controller, turn };
  });
  t.after(async () => {
    for (const run of runs) run.controller.abort();
    await Promise.allSettled(runs.map(run => run.turn));
  });
  await Promise.all(runs.map(run => run.app.ready('prompt')));
  for (const [index, run] of runs.entries()) {
    const reason = Error('cancel-' + index);
    run.controller.abort(reason);
    await assert.rejects(run.turn, err => err === reason);
    assertStopped(run.app);
    for (const other of runs.slice(index + 1)) process.kill(other.app.starts()[0].pid, 0);
  }
  assert.equal(pool.stats().active + pool.stats().idle, 0);
});

test('연결 초기화 중 제한 시간을 넘긴 프로세스는 풀에 남지 않는다', async t => {
  const app = workspace('hang-init');
  const pool = createProviderSessionPool();
  t.after(() => pool.closeAll());
  const timeout = process.env.QUORUM_TURN_TIMEOUT;
  process.env.QUORUM_TURN_TIMEOUT = '1500';
  try {
    await assert.rejects(app.turn('codex', { sessionPool: pool }), { kind: 'timeout' });
    assert.equal(pool.stats().active + pool.stats().idle, 0);
    assertStopped(app);
  } finally {
    process.env.QUORUM_TURN_TIMEOUT = timeout;
  }
});

test('호스트 입력이 끊기면 요청을 기다리던 CLI까지 종료한다', async t => {
  const app = workspace('hang-init');
  const worker = spawn(executable, [], { cwd: app.cwd, stdio: ['pipe', 'pipe', 'pipe'] });
  const closed = once(worker, 'close');
  t.after(() => { if (worker.exitCode === null) worker.kill('SIGTERM'); });
  let diagnostics = '';
  for (const pipe of [worker.stdout, worker.stderr]) pipe.on('data', buf => { diagnostics += buf; });
  worker.stdin.write(JSON.stringify({
    version: 1, provider: 'anti', program: process.env.AGY_BIN, args: ['acp', '--sandbox'],
  }) + '\n');
  await app.ready('pid');
  worker.stdin.end();
  const [code] = await closed;
  assert.equal(code, 1);
  assert(!diagnostics.includes(home));
  assertStopped(app);
});

test('큰 표준 오류 출력으로 결과 전달이 멈추지 않는다', async () => {
  const app = workspace('noisy');
  const { text } = await app.turn('claude');
  assert.equal(JSON.parse(text).message, '안녕 🧭');
  assertStopped(app);
});

test('실행기 경로가 잘못되면 다른 실행기로 대체하지 않고 연결 오류를 반환한다', async () => {
  const { createRustProvider } = await import('../lib/providers.js');
  assert.throws(() => createRustProvider('quorum-runtime'), TypeError);
  const app = workspace();
  await assert.rejects(app.turn('anti', {}, createRustProvider(join(home, 'missing'))), { kind: 'connection' });
  assert(!existsSync(join(app.cwd, 'calls.jsonl')));
});

async function isolatedServer(t, ...options) {
  const token = randomBytes(32).toString('hex');
  const inherited = join(home, 'must-stay-absent');
  const entry = fileURLToPath(new URL('../server.js', import.meta.url));
  const server = spawn(process.execPath, [entry, '--rust-dev', ...options, executable, library, storageLibrary, httpExecutable], {
    cwd: home, stdio: ['ignore', 'pipe', 'pipe'],
    env: {
      ...process.env, PORT: '0', QUORUM_LOCAL_TOKEN: token, QUORUM_LOCAL_AUTH_DIALOG: '0',
      QUORUM_DATA_DIR: inherited, HABLYU_DATA_DIR: inherited, QUORUM_AUTH_DIR: inherited,
    },
  });
  const closed = once(server, 'close');
  t.after(async () => {
    if (server.exitCode === null && !server.signalCode) server.kill('SIGTERM');
    await closed;
  });
  let startup = '';
  server.stderr.on('data', block => { startup += block; });
  const [output] = await once(server.stdout, 'data', { signal: AbortSignal.timeout(10_000) });
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)?.[0];
  assert.ok(base);
  const api = async (route, body) => {
    const response = await fetch(base + '/api' + route, {
      method: body ? 'POST' : 'GET',
      headers: { origin: base, 'content-type': 'application/json', 'x-quorum-auth': token },
      body: body && JSON.stringify(body),
      signal: AbortSignal.timeout(5000),
    });
    assert.equal(response.headers.get('x-quorum-transport'), 'rust');
    assert.ok(response.ok, 'HTTP ' + response.status);
    return response.json();
  };
  async function send(app, text) {
    const { id } = await api('/rooms', { name: '격리 검사', workspace: app.cwd, coordinator: 'codex' });
    await api('/rooms/' + id + '/message', { text });
    for (let i = 0; i < 300; i++) {
      const room = await api('/rooms/' + id);
      if (room.run && !['running', 'stopping'].includes(room.run.status)) {
        assert(!existsSync(inherited));
        for (const start of app.starts()) {
          assert.equal(start.hasHostState, false);
          assert.notEqual(start.parent, server.pid);
        }
        return room;
      }
      await delay(40);
    }
    assert.fail('session did not finish');
  }
  const status = await api('/storage');
  assert.equal(status.backend, 'rust');
  assert.equal(status.engine, 'sqlite-wal');
  const devId = startup.match(/--resume (quorum-rust-dev-[a-zA-Z0-9]{6})/u)?.[1];
  assert.ok(devId);
  return { send, api, devId, async interrupt() { server.kill('SIGKILL'); await closed; } };
}

test('개발 서버가 상속된 저장 위치를 무시하고 HTTP 세션 요청을 Rust 실행기로 보낸다', { timeout: 30_000 }, async t => {
  const { send } = await isolatedServer(t);
  const app = workspace();
  const room = await send(app, '@코덱 이 프로젝트 설명해줘');
  assert.equal(room.run.status, 'done');
  assert.ok(room.messages.some(m => m.author === 'codex' && m.text.includes('안녕 🧭')));
  assert.equal(app.starts()[0].provider, 'codex');
});

test('HTTP 요청 한 건으로 세 에이전트가 단계별로 구현하고 자동 검증한다', { timeout: 30_000 }, async t => {
  const { send } = await isolatedServer(t);
  const app = workspace('workflow');
  const room = await send(app, '값을 정하고 fixture.txt 파일에 저장한 뒤 결과를 검증해줘');
  assert.equal(room.run.status, 'done');
  assert.deepEqual(room.tasks.map(s => [s.agent, s.stepId, s.status]), [
    ['codex', 'prepare', 'done'], ['claude', 'write', 'done'], ['anti', 'auto-verify', 'done'],
  ]);
  assert.equal(readFileSync(join(app.cwd, 'fixture.txt'), 'utf8'), 'ready');
  assert.deepEqual(room.tasks.at(-1).dependsOn, ['prepare', 'write']);
  assert.deepEqual(new Set(app.starts().map(s => s.provider)), new Set(Object.keys(overrides)));
});

test('격리한 서버에서 저장하고 별도 서버로 복원해도 세션과 검증 기록을 유지한다', { timeout: 30_000 }, async t => {
  const { send, api } = await isolatedServer(t);
  const app = workspace('workflow');
  const saved = await send(app, '값을 정하고 fixture.txt 파일에 저장한 뒤 결과를 검증해줘');
  const result = await api('/storage/backup', {});
  assert.equal(result.health, 'ok');
  const exported = await api('/storage/export');
  const snapshot = await api('/storage/backups/' + result.backups[0].name);
  assert.equal(exported.sha256, snapshot.sha256);
  const file = join(home, 'restore-test.json');
  writeFileSync(file, JSON.stringify(snapshot));
  const before = app.rows();
  const restored = await isolatedServer(t, '--restore', file);
  const room = await restored.api('/rooms/' + saved.id);
  assert.equal(room.run.status, 'done');
  assert.deepEqual(room.tasks, saved.tasks);
  assert.deepEqual(room.messages, saved.messages);
  assert.deepEqual(room.history, saved.history);
  assert.deepEqual(app.rows(), before);
});

test('개발 서버가 비정상 종료되어도 같은 개발 ID로 다시 열면 완료된 작업을 다시 호출하지 않는다', { timeout: 30_000 }, async t => {
  const first = await isolatedServer(t);
  const app = workspace('workflow');
  const room = await first.send(app, '값을 정하고 fixture.txt 파일에 저장한 뒤 결과를 검증해줘');
  await first.interrupt();
  const before = app.rows();
  const reopened = await isolatedServer(t, '--resume', first.devId);
  const restored = await reopened.api('/rooms/' + room.id);
  assert.deepEqual(restored.tasks, room.tasks);
  assert.deepEqual(restored.history, room.history);
  assert.deepEqual(app.rows(), before);
});
