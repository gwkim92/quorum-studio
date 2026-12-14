// Only connect to the ephemeral address reported by the child started here.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { existsSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createConnection } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import test, { before } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { security } from '../lib/http-assets.js';
import { startRustHttp } from '../lib/rust-http.js';
import { rustBinary, rustLibrary } from './rust-binary.mjs';

const rawFetch = globalThis.quorumRawFetch || fetch;
const entry = fileURLToPath(new URL('../server.js', import.meta.url));
let builds;
before(() => {
  builds = [rustBinary('quorum-runtime'), rustLibrary('quorum-workflow'),
    rustLibrary('quorum-storage'), rustBinary('quorum-http')];
});

async function start(t) {
  const home = mkdtempSync(join(realpathSync(tmpdir()), 'quorum-http-'));
  const token = randomBytes(32).toString('hex');
  const absent = join(home, 'unused');
  const child = spawn(process.execPath, [entry, '--rust-dev', ...builds], {
    cwd: home, stdio: ['ignore', 'pipe', 'pipe'],
    env: {
      HOME: home, TMPDIR: home, PATH: dirname(process.execPath), PORT: '0',
      QUORUM_LOCAL_TOKEN: token, QUORUM_LOCAL_AUTH_DIALOG: '0', QUORUM_SKIP_SHELL_PATH: '1',
      QUORUM_REMOTE_PROXY_CHECK_BASE: 'off',
      QUORUM_DATA_DIR: absent, HABLYU_DATA_DIR: absent, QUORUM_AUTH_DIR: absent,
      CODEX_BIN: absent, CLAUDE_BIN: absent, AGY_BIN: absent,
    },
  });
  const exited = once(child, 'exit');
  t.after(async () => {
    if (child.exitCode === null && !child.signalCode) child.kill('SIGKILL');
    await exited;
    rmSync(home, { recursive: true, force: true });
  });
  let log = '';
  child.stderr.on('data', block => { log += block; });
  const lines = createInterface({ input: child.stdout });
  const [line] = await Promise.race([
    once(lines, 'line', { signal: AbortSignal.timeout(10_000) }), exited,
  ]);
  const base = String(line).match(/^Quorum\s+(http:\/\/127\.0\.0\.1:\d+)$/u)?.[1];
  assert.ok(base, 'Rust HTTP startup failed: ' + log.replaceAll(token, '[redacted]'));
  assert(!existsSync(absent));
  const id = readdirSync(home).find(name => /^quorum-rust-dev-[a-zA-Z0-9]{6}$/u.test(name));
  assert.ok(id);
  const data = join(home, id, 'data');
  async function request(path, expected = 200, { auth = true, headers, body, ...options } = {}) {
    const res = await rawFetch(base + path, {
      redirect: 'error', signal: AbortSignal.timeout(8000), ...options,
      ...(body && { method: 'POST', body: JSON.stringify(body) }),
      headers: {
        ...(auth && { 'x-quorum-auth': token }),
        ...(body && { origin: base, 'content-type': 'application/json' }), ...headers,
      },
    });
    assert.equal(res.status, expected);
    assert.equal(res.headers.get('x-quorum-transport'), 'rust');
    assert.equal(res.headers.has('x-quorum-bridge'), false);
    return res;
  }
  const json = async (...args) => (await request(...args)).json();
  const room = async () => '/api/rooms/' + (await json('/api/rooms', 201, { body: { name: '임시 세션' } })).id;
  async function stop(signal = 'SIGTERM') {
    child.kill(signal);
    const [code, reason] = await exited;
    if (signal === 'SIGKILL') assert.equal(reason, signal);
    else {
      assert.equal(code, 0);
      assert(!existsSync(join(data, 'server.lock')));
    }
    // A new socket avoids mistaking a stale HTTP keep-alive for a closed listener.
    for (let i = 0; i < 100; i++) {
      const socket = createConnection({ host: '127.0.0.1', port: Number(new URL(base).port) });
      try { await once(socket, 'connect'); }
      catch (error) {
        if (error.code === 'ECONNREFUSED') return;
        // Termination can reset a connection accepted during shutdown.
        // Keep probing until a fresh connection is actually refused.
        if (error.code !== 'ECONNRESET') throw error;
      }
      finally { socket.destroy(); }
      await delay(25);
    }
    assert.fail('Rust listener survived its host');
  }
  return { json, request, room, data, stop, token };
}

test('Rust 리스너는 전용 소켓에만 연결하고 처리기가 사라지면 요청을 중복 실행하지 않는다', { timeout: 15_000 }, async t => {
  let lost = false;
  const http = await startRustHttp({
    executable: builds[3], staticFiles: new Map(), proxyHeaderNames: ['via'], onLost: () => { lost = true; },
  });
  const received = [];
  const app = createServer((req, res) => {
    const accepted = http.accepts(req);
    received.push([accepted, req.httpVersion, req.headers['x-quorum-bridge']]);
    res.writeHead(accepted ? 200 : 403);
    res.end();
  });
  t.after(async () => {
    app.closeAllConnections();
    if (app.listening) app.close();
    await http.close();
  });
  app.listen(http.socket);
  await once(app, 'listening');
  http.ready();
  const base = 'http://127.0.0.1:' + http.port;
  async function legacy(path) {
    const socket = createConnection(path);
    try {
      await once(socket, 'connect');
      socket.write('GET /api/version HTTP/1.0\r\nHost: 127.0.0.1:' + http.port + '\r\n\r\n');
      let text = '';
      for await (const data of socket) text += data;
      return Number(text.split(' ')[1]);
    } finally { socket.destroy(); }
  }
  assert.equal(await legacy(http.socket), 403);
  assert.equal(await legacy({ port: http.port, host: '127.0.0.1' }), 200);
  const res = await rawFetch(base + '/api/rooms', {
    method: 'POST', duplex: 'half', body: (async function* () { yield '{}'; })(),
  });
  assert.equal(res.status, 200);
  const overLimit = await rawFetch(base + '/api/rooms', {
    method: 'POST', duplex: 'half', body: (async function* () {
      const block = new Uint8Array(256 * 1024);
      for (let i = 0; i < 36; ++i) yield block;
      yield 'x';
    })(),
  });
  assert.equal(overLimit.status, 413);
  assert.deepEqual(received, [[false, '1.0', undefined], [true, '1.0', undefined], [true, '1.1', undefined]]);
  await new Promise(resolve => app.close(resolve));
  assert.equal((await rawFetch(base + '/api/rooms', { method: 'POST', body: '{}' })).status, 502);
  await http.close();
  assert(!existsSync(dirname(http.socket)));
  assert.equal(lost, false);
});

test('Rust HTTP가 버전이 붙은 화면과 정적 파일을 기존 보안 헤더로 제공한다', { timeout: 20_000 }, async t => {
  const { request, json, stop } = await start(t);
  const { version, runningRooms } = await json('/api/version', 200, { auth: false });
  assert.equal(runningRooms, 0);
  assert.match(version, /^[a-f0-9]{12}$/u);
  const protections = new Headers();
  security({ setHeader: (name, value) => protections.set(name, value) });
  for (const [path, mime] of [['/', 'text/html'], ['/styles.css', 'text/css'], ['/app.js', 'text/javascript']]) {
    const res = await request(path + '?v=' + version, 200, { auth: false });
    assert.equal(res.headers.get('x-quorum-asset'), 'rust');
    assert.equal(res.headers.get('content-type'), mime + '; charset=utf-8');
    for (const [key, value] of protections) assert.equal(res.headers.get(key), value, key);
    const text = await res.text();
    if (path === '/') {
      assert.ok(text.includes('/app.js?v=' + version));
      assert.ok(text.includes('/styles.css?v=' + version));
    } else assert.ok(text === readFileSync(new URL('../public' + path, import.meta.url), 'utf8'), path);
  }
  await request('/package.json', 404, { auth: false });
  await stop();
});

test('Rust HTTP가 인증·출처·프록시 구분을 유지하고 읽기 표로 쓰기를 허용하지 않는다', { timeout: 20_000 }, async t => {
  const { request, json, stop, token } = await start(t);
  const path = '/api/rooms';
  assert.equal((await json(path, 401, { auth: false })).localAuthRequired, true);
  await request(path, 400, { headers: { 'x-quorum-bridge': 'invalid' } });
  await request(path, 401, { headers: { 'x-quorum-auth': 'invalid' } });
  await request(path, 403, { method: 'POST' });
  await request(path + '?qa=' + token, 401, { auth: false, body: { name: '금지' } });
  for (const headers of [{ origin: 'https://example.invalid' }, { 'x-forwarded-for': '127.0.0.1' }, { via: 'proxy' }]) {
    await request(path, 403, { headers });
    await request('/app.js', 403, { headers, auth: false });
  }
  await request(path, 415, { body: {}, headers: { 'content-type': 'text/plain' } });
  await request(path, 413, { body: { name: 'x'.repeat(48_000) } });
  assert.ok(!(await json(path)).some(r => r.name === '금지'));
  await stop();
});

test('모의 리모트 화면은 페어링 쿠키가 필요하고 기기 해제 즉시 접근이 차단된다', { timeout: 20_000 }, async t => {
  const { request, json, room, stop } = await start(t);
  const image = Buffer.from('89504e470d0a1a0a0000000d', 'hex');
  const { url } = await json((await room()) + '/attachments', 201, {
    body: { name: 'mobile.png', mimeType: 'image/png', dataBase64: image.toString('base64') },
  });
  // Only the loopback child is contacted. The custom proxy probe is disabled.
  const origin = 'https://remote.example.invalid';
  await json('/api/remote/enable', 200, { body: { provider: 'custom', customUrl: origin, preventSleep: false } });
  const { code } = await json('/api/remote/pair-code', 201, { body: { label: '가상 기기' } });
  const headers = { 'x-forwarded-host': new URL(origin).host, 'x-forwarded-proto': 'https' };
  const locked = await request('/', 401, { auth: false, headers });
  assert.equal(locked.headers.has('x-quorum-asset'), false);
  assert.equal((await json('/api/rooms', 401, { headers })).authRequired, true);
  await request(url, 401, { auth: false, headers });
  const pair = await request('/pair?code=' + encodeURIComponent(code), 302, { auth: false, headers, redirect: 'manual' });
  assert.equal(pair.headers.get('location'), '/');
  const cookie = pair.headers.get('set-cookie');
  assert.match(cookie, /HttpOnly/u);
  assert.match(cookie, /Secure/u);
  headers.cookie = cookie.split(';')[0];
  await request('/api/rooms', 200, { auth: false, headers });
  await request('/api/protocol', 403, { auth: false, headers: { ...headers, origin }, body: {} });
  const media = await request(url, 200, { auth: false, headers });
  assert.equal(media.headers.get('x-quorum-media'), 'rust');
  assert.ok(Buffer.from(await media.arrayBuffer()).equals(image));
  const pending = await json('/api/remote/pair-code', 201, { body: { label: '대기 기기' } });
  await json('/api/remote/devices/revoke', 200, { body: { all: true } });
  await request('/pair?code=' + encodeURIComponent(pending.code), 401, { auth: false, headers, redirect: 'manual' });
  await request('/api/rooms', 401, { auth: false, headers });
  const revoked = await request(url, 401, { auth: false, headers });
  assert.equal(revoked.headers.has('x-quorum-media'), false);
  await stop();
});

async function events(res) {
  assert.match(res.headers.get('content-type'), /^text\/event-stream/u);
  assert.equal(res.headers.get('x-accel-buffering'), 'no');
  const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
  let pending = '';
  async function next(type) {
    while (!pending.includes('\n\n')) {
      const { value, done } = await reader.read();
      assert.equal(done, false, 'stream closed before ' + type);
      pending += value;
    }
    const end = pending.indexOf('\n\n');
    const frame = pending.slice(0, end);
    pending = pending.slice(end + 2);
    assert.equal(frame.match(/^event: (.*)$/mu)?.[1], type);
    return { id: Number(frame.match(/^id: (\d+)$/mu)?.[1]), data: JSON.parse(frame.match(/^data: (.*)$/mu)[1]) };
  }
  await next('server-info');
  return { next, close: () => reader.cancel() };
}

test('Rust HTTP가 SSE 변경을 즉시 전달하고 해제와 Last-Event-ID 재생을 처리한다', { timeout: 25_000 }, async t => {
  const { room, json, request, token, stop } = await start(t);
  const path = await room();
  const url = path + '/events';
  await request(url, 401, { auth: false });
  const first = await events(await request(url + '?qa=' + token, 200, { auth: false }));
  assert.equal((await first.next('room')).data.name, '임시 세션');
  assert.equal((await first.next('storage')).data.backend, 'rust');
  const count = async () => (await json('/api/diagnostics')).sse.connections;
  assert.equal(await count(), 1);
  const update = name => json(path + '/settings', 200, { body: { name, notes: '' } });
  await update('첫 변경 🧭');
  const live = await first.next('room');
  assert.equal(live.data.name, '첫 변경 🧭');
  assert.ok(live.id > 0);
  await first.close();
  for (let i = 0; i < 100 && await count(); i++) await delay(25);
  assert.equal(await count(), 0);
  await update('두 번째');
  await update('세 번째');
  const replay = await events(await request(url, 200, { headers: { 'last-event-id': String(live.id) } }));
  const second = await replay.next('room');
  const third = await replay.next('room');
  assert.deepEqual([second.data.name, third.data.name], ['두 번째', '세 번째']);
  assert.ok(live.id < second.id && second.id < third.id);
  await replay.next('storage');
  await stop();
  await replay.close();
});

test('Rust HTTP가 첨부 파일과 영상의 부분 요청을 유지하고 호스트 강제 종료 시 포트를 닫는다', { timeout: 20_000 }, async t => {
  const { room, request, json, data, stop } = await start(t);
  const path = await room();
  const image = Buffer.alloc(256 * 1024, 0x8c);
  image.set([0x89, 0x50, 0x4e, 0x47]);
  const { url } = await json(path + '/attachments', 201, {
    body: { name: '화면.png', mimeType: 'image/png', dataBase64: image.toString('base64') },
  });
  await request(url, 401, { auth: false });
  const picture = await request(url, 200, { headers: { range: 'bytes=8-12', 'x-quorum-attachment': 'untrusted' } });
  assert.equal(picture.headers.get('x-quorum-media'), 'rust');
  assert.equal(picture.headers.has('x-quorum-attachment'), false);
  assert.equal(picture.headers.get('content-type'), 'image/png');
  assert.equal(picture.headers.get('cache-control'), 'no-store');
  assert.ok(Buffer.from(await picture.arrayBuffer()).equals(image));
  const file = 'a'.repeat(36) + '.mp4';
  const movie = Buffer.from('000000106674797069736f6d00000000', 'hex');
  writeFileSync(join(data, 'attachments', path.split('/').at(-1), file), movie, { flag: 'wx' });
  const clip = path + '/attachments/' + file;
  const denied = await request(clip, 401, { auth: false, headers: { 'x-quorum-attachment': 'untrusted' } });
  assert.equal(denied.headers.has('x-quorum-media'), false);
  const full = await request(clip);
  assert.equal(full.headers.get('accept-ranges'), 'bytes');
  assert.equal(full.headers.get('x-quorum-media'), 'rust');
  assert.ok(Buffer.from(await full.arrayBuffer()).equals(movie));
  for (const [range, start, end] of [['bytes=-5',11,16], ['BYTES=3-',3,16], ['bytes=14-99',14,16], ['bytes=0-0',0,1]]) {
    const res = await request(clip, 206, { headers: { range } });
    assert.equal(res.headers.get('content-range'), 'bytes ' + start + '-' + (end - 1) + '/16');
    assert.ok(Buffer.from(await res.arrayBuffer()).equals(movie.subarray(start,end)));
  }
  const part = await request(clip, 206, { headers: { range: 'bytes=4-11' } });
  assert.equal(part.headers.get('content-type'), 'video/mp4');
  assert.equal(part.headers.get('content-range'), 'bytes 4-11/16');
  assert.equal(part.headers.get('content-length'), '8');
  assert.equal(await part.text(), 'ftypisom');
  const invalid = await request(clip, 416, { headers: { range: 'bytes=100-' } });
  assert.equal(invalid.headers.get('content-range'), 'bytes */16');
  assert.equal(await invalid.text(), '');
  for (const range of ['items=0-1', 'bytes=0-1,4-5', 'bytes=-0', 'bytes=5-4']) {
    const res = await request(clip, 416, { headers: { range } });
    assert.equal(res.headers.get('x-quorum-media'), 'rust');
    assert.equal(await res.text(), '');
  }
  const large = Buffer.concat([movie, randomBytes(2 * 1024 * 1024)]);
  writeFileSync(join(data, 'attachments', path.split('/').at(-1), file), large);
  const segment = await request(clip, 206, { headers: { range: 'bytes=65534-500000' } });
  assert.ok(Buffer.from(await segment.arrayBuffer()).equals(large.subarray(65534,500001)));
  await Promise.all([0, 63000, 78945, 1000100, 1800000].map(async start => {
    const end = start + 180000;
    const res = await request(clip, 206, { headers: { range: 'bytes=' + start + '-' + end } });
    assert.ok(Buffer.from(await res.arrayBuffer()).equals(large.subarray(start, end + 1)));
  }));
  const reader = (await request(clip)).body.getReader();
  await reader.read();
  await reader.cancel();
  assert.ok(Buffer.from(await (await request(clip)).arrayBuffer()).equals(large));
  await stop('SIGKILL');
});

test('Rust 세션 API는 잘못된 경로와 실행 옵션을 거부하고 기존 세션 상태를 유지한다', { timeout: 20_000 }, async t => {
  const { room, request, json, stop } = await start(t);
  const path = await room();
  const before = await json(path);
  const id = 'a'.repeat(36);
  for (const action of ['message', 'delete', 'stop', 'settings', 'retry-task', 'approve-plan']) {
    await request(path + '/' + action + '/' + id, 404, { body: { text: 'invalid', name: 'invalid' } });
  }
  for (const fields of [{ mode: 'other' }, { taskId: 1 }, { fromRoom: true },
    { computerUse: 'on' }, { mode: 'work', worktree: '/tmp' }, { mode: 'consensus', computerUse: true }]) {
    await request(path + '/message', 400, { body: { text: '잘못된 요청', ...fields } });
  }
  await request(path + '/approve-plan', 409, { body: { planId: id, tasks: [] } });
  const after = await json(path);
  for (const field of ['id', 'name', 'tasks', 'messages', 'run', 'plan']) assert.deepEqual(after[field], before[field]);
  await stop();
});
