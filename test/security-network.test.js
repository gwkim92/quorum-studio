import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import {
  checkExternalUrl,
  createBrowserService,
  createHostResolver,
  isPrivateAddress,
  shouldAllowBrowserRequest,
} from '../lib/browser-control.js';

test('외부 브라우저: IPv4를 품은 IPv6 표기(16진수 포함)와 NAT64·6to4 표기를 사설 주소로 판정한다', () => {
  for (const url of [
    'http://[::ffff:127.0.0.1]:5173/',
    'http://[::ffff:7f00:1]/',
    'http://[::ffff:a00:1]/',
    'http://[::ffff:c0a8:101]/',
    'http://[::ffff:a9fe:a9fe]/',
    'http://[64:ff9b::7f00:1]/',
    'http://[64:ff9b::a00:1]/',
    'http://[64:ff9b:1::1]/',
    'http://[::7f00:1]/',
    'http://[2002:7f00:1::]/',
    'http://[fd12:3456::1]/',
    'http://[fe80::1]/',
    'http://[::]/',
  ]) {
    assert.throws(() => checkExternalUrl(url), /사설망/, url);
  }
  for (const address of ['::ffff:7f00:1', '0:0:0:0:0:ffff:7f00:1', '64:ff9b::7f00:1', '127.0.0.1', '10.1.2.3', '100.100.1.1', '224.0.0.1']) {
    assert.equal(isPrivateAddress(address), true, address);
  }
  for (const address of ['8.8.8.8', '1.1.1.1', '2606:4700::1111', '2001:4860:4860::8888', '64:ff9b::808:808', '::ffff:808:808']) {
    assert.equal(isPrivateAddress(address), false, address);
  }
  assert.equal(checkExternalUrl('http://[2606:4700::1111]/').external, true);
});

test('외부 브라우저: 외부 페이지 안의 하위 요청도 IPv6에 품은 사설 주소로는 나가지 못한다', () => {
  const allowedOrigins = new Set(['https://example.com']);
  for (const url of ['http://[::ffff:7f00:1]:3000/', 'http://[64:ff9b::7f00:1]/', 'http://[::ffff:a00:1]/']) {
    assert.equal(shouldAllowBrowserRequest({ url, currentOriginIsExternal: true, allowedOrigins }), false, url);
  }
  assert.equal(shouldAllowBrowserRequest({ url: 'https://cdn.example.net/app.js', currentOriginIsExternal: true, allowedOrigins }), true);
});

test('외부 브라우저: 이름은 DNS로 풀어 나온 주소로 판정하고, 풀지 못한 이름은 따로 알린다', async () => {
  const answers = {
    'loop.example.test': [{ address: '127.0.0.1', family: 4 }],
    'mixed.example.test': [{ address: '93.184.216.34', family: 4 }, { address: '::ffff:a00:1', family: 6 }],
    'nat64.example.test': [{ address: '64:ff9b::7f00:1', family: 6 }],
    'public.example.test': [{ address: '93.184.216.34', family: 4 }, { address: '2606:2800:220:1::1', family: 6 }],
  };
  const asked = [];
  const checkHost = createHostResolver({
    lookup: async host => {
      asked.push(host);
      if (!answers[host]) throw Object.assign(new Error('not found'), { code: 'ENOTFOUND' });
      return answers[host];
    },
  });
  assert.equal(await checkHost('loop.example.test'), 'private');
  assert.equal(await checkHost('mixed.example.test'), 'private');
  assert.equal(await checkHost('nat64.example.test'), 'private');
  assert.equal(await checkHost('public.example.test'), 'public');
  assert.equal(await checkHost('missing.example.test'), 'unresolved');
  assert.equal(await checkHost('localhost'), 'private');
  assert.equal(await checkHost('[::ffff:7f00:1]'), 'private');
  assert.equal(await checkHost('8.8.8.8'), 'public');
  // 주소를 직접 적은 경우와 localhost는 DNS를 묻지 않고, 같은 이름은 잠시 기억합니다.
  assert.equal(await checkHost('public.example.test'), 'public');
  assert.deepEqual(asked, ['loop.example.test', 'mixed.example.test', 'nat64.example.test', 'public.example.test', 'missing.example.test']);
});

test('외부 브라우저: 사설 주소로 풀리는 이름은 승인 카드를 띄우기 전에 거절하고, 공개 주소는 승인 절차로 간다', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-sec-net-'));
  let apiPort = 0;
  const verdicts = { 'rebind.example.test': 'private', 'gone.example.test': 'unresolved', 'docs.example.test': 'public' };
  const service = createBrowserService({
    dataDir,
    endpoint: () => `http://127.0.0.1:${apiPort}/api/browser`,
    blockedPorts: () => [apiPort],
    checkHost: async host => verdicts[host] || 'unresolved',
  });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  apiPort = srv.address().port;
  const prompts = [];
  const session = await service.open({
    label: 'sec',
    requestApproval(details) {
      prompts.push(details.toolId);
      return Promise.resolve(false);
    },
  });
  t.after(async () => {
    await session?.close().catch(() => {});
    srv.closeAllConnections?.();
    srv.close();
    await rm(dataDir, { recursive: true, force: true });
  });
  const call = url => fetch(`http://127.0.0.1:${apiPort}/api/browser`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${session.token}` },
    body: JSON.stringify({ tool: 'quorum_browser_open', args: { url } }),
  }).then(async res => ({ status: res.status, body: await res.json() }));

  const rebind = await call('https://rebind.example.test/');
  assert.equal(rebind.status, 403);
  assert.match(rebind.body.error, /사설망·루프백/);
  const gone = await call('https://gone.example.test/');
  assert.equal(gone.status, 502);
  assert.match(gone.body.error, /이름을 찾지 못했습니다/);
  assert.deepEqual(prompts, []);

  const docs = await call('https://docs.example.test/');
  assert.equal(docs.status, 403);
  assert.match(docs.body.error, /거절/);
  assert.deepEqual(prompts, ['https://docs.example.test']);
});

// ---- 서버 단위: 프록시 뒤 로컬 판정(H3)과 원격 기기 단계 인증(M4) ----
import { spawn } from 'node:child_process';
import { request as httpRequest } from 'node:http';
import { connect } from 'node:net';
import { mkdir } from 'node:fs/promises';
import { createRemoteStepUp, macApprovalPresenter, STEP_UP_TTL_MS } from '../lib/remote-step-up.js';
import { EventEmitter } from 'node:events';

const PUBLIC_HOST = 'quorum.example.test';
const PUBLIC_ORIGIN = `https://${PUBLIC_HOST}`;
const rawFetch = (...args) => (globalThis.quorumRawFetch || fetch)(...args);

// 로컬 가짜 프록시: 모드에 따라 원래 주소·전달 헤더를 붙이거나 빼고 서버로 넘깁니다.
async function fakeProxy() {
  const state = { mode: 'good', target: 0, hits: 0 };
  const srv = createServer((req, res) => {
    state.hits += 1;
    if (state.mode === 'down') { res.writeHead(502); res.end(); return; }
    const headers = { host: `127.0.0.1:${state.target}` };
    if (state.mode === 'good') Object.assign(headers, { 'x-forwarded-host': PUBLIC_HOST, 'x-forwarded-for': '203.0.113.9', 'x-forwarded-proto': 'https' });
    if (state.mode === 'nohost') Object.assign(headers, { 'x-forwarded-for': '203.0.113.9' });
    const out = httpRequest({ host: '127.0.0.1', port: state.target, path: req.url, method: req.method, headers }, upstream => {
      res.writeHead(upstream.statusCode || 502);
      upstream.pipe(res);
    });
    out.on('error', () => { res.writeHead(502); res.end(); });
    req.pipe(out);
  });
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  return { state, url: `http://127.0.0.1:${srv.address().port}`, close: () => new Promise(r => { srv.closeAllConnections?.(); srv.close(r); }) };
}

async function startServer(t, extraEnv = {}) {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-sec-srv-'));
  const ws = join(dir, 'ws');
  await mkdir(ws, { recursive: true });
  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', QUORUM_DATA_DIR: join(dir, 'data'), QUORUM_NO_KEEP_AWAKE: '1', ...extraEnv },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dir, { recursive: true, force: true });
  });
  let logs = '';
  const base = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('boot timeout: ' + logs)), 10000);
    const onData = chunk => {
      logs += String(chunk);
      const found = logs.match(/http:\/\/127\.0\.0\.1:\d+/u);
      if (found) { clearTimeout(timer); resolve(found[0]); }
    };
    child.stdout.on('data', onData);
    child.stderr.on('data', onData);
  });
  return { base, port: Number(new URL(base).port), ws };
}

// HTTP/1.0으로 보낸 요청의 상태 코드를 돌려줍니다(nginx 기본 전달 방식과 같은 모양).
function http10Status(port, path) {
  return new Promise((resolve, reject) => {
    const socket = connect(port, '127.0.0.1', () => {
      socket.write(`GET ${path} HTTP/1.0\r\nHost: 127.0.0.1:${port}\r\n\r\n`);
    });
    let data = '';
    socket.setEncoding('utf8');
    socket.on('data', chunk => { data += chunk; });
    socket.on('end', () => resolve(Number(/^HTTP\/1\.[01] (\d{3})/u.exec(data)?.[1] || 0)));
    socket.on('error', reject);
  });
}

const localPost = (base, path, payload) => fetch(base + path, {
  method: 'POST',
  headers: { origin: base, 'content-type': 'application/json' },
  body: JSON.stringify(payload),
});

test('프록시 뒤 로컬 판정: Host만 로컬인 요청은 프록시 흔적이 있으면 로컬로 보지 않고, 직접 입력 주소는 확인 요청으로 헤더를 검사한다', async t => {
  const proxy = await fakeProxy();
  t.after(() => proxy.close());
  const { base, port } = await startServer(t, { QUORUM_REMOTE_PROXY_CHECK_BASE: proxy.url });
  proxy.state.target = port;

  // 이 Mac의 직접 요청은 그대로입니다.
  assert.equal((await rawFetch(`${base}/api/version`)).status, 200);
  assert.equal((await rawFetch(`${base}/api/local-auth/status`)).status, 200);
  assert.equal((await fetch(`${base}/api/rooms`)).status, 200);
  assert.equal((await rawFetch(`${base}/api/rooms`)).status, 401);

  // 프록시가 붙이는 헤더·HTTP/1.0 요청은 Host가 로컬이어도 원격으로 다룹니다(리모트가 꺼져 있으면 거절).
  for (const headers of [{ via: '1.1 proxy' }, { 'x-real-ip': '203.0.113.9' }, { forwarded: 'for=203.0.113.9' }, { 'true-client-ip': '203.0.113.9' }]) {
    assert.equal((await fetch(`${base}/api/version`, { headers })).status, 403, JSON.stringify(headers));
    assert.equal((await rawFetch(`${base}/api/local-auth/status`, { headers })).status, 403, JSON.stringify(headers));
  }
  assert.equal(await http10Status(port, '/api/version'), 403);
  assert.equal(await http10Status(port, '/api/local-auth/status'), 403);

  // 원래 주소·전달 헤더를 넘기지 않는 프록시로는 직접 입력 리모트를 켜지 않습니다.
  for (const mode of ['strip', 'nohost']) {
    proxy.state.mode = mode;
    const refused = await localPost(base, '/api/remote/enable', { provider: 'custom', customUrl: PUBLIC_ORIGIN, preventSleep: false });
    assert.equal(refused.status, 409, mode);
    assert.match((await refused.json()).error, /X-Forwarded-For/);
    const status = await (await fetch(`${base}/api/remote/status`)).json();
    assert.equal(status.enabled, false, mode);
  }

  // 확인 요청이 닿지 않으면 예전처럼 켜고, 상태에 확인하지 못했다고 남깁니다.
  proxy.state.mode = 'down';
  const unverified = await localPost(base, '/api/remote/enable', { provider: 'custom', customUrl: PUBLIC_ORIGIN, preventSleep: false });
  assert.equal(unverified.status, 200);
  assert.equal((await unverified.json()).proxyCheck, 'unreachable');

  // 헤더를 제대로 넘기는 프록시는 켜지고, 그 프록시를 거친 요청은 원격 기기 인증을 요구합니다.
  proxy.state.mode = 'good';
  const enabled = await localPost(base, '/api/remote/enable', { provider: 'custom', customUrl: PUBLIC_ORIGIN, preventSleep: false });
  assert.equal(enabled.status, 200);
  const enabledBody = await enabled.json();
  assert.equal(enabledBody.enabled, true);
  assert.equal(enabledBody.proxyCheck, 'ok');
  const viaProxy = await rawFetch(`${proxy.url}/api/rooms`);
  assert.equal(viaProxy.status, 401);

  // 리모트 주소의 페이지에서 보낸 요청(Origin·Referer)은 Host가 로컬이어도 로컬 토큰으로 열리지 않습니다.
  assert.equal((await fetch(`${base}/api/rooms`, { headers: { origin: PUBLIC_ORIGIN } })).status, 403);
  assert.equal((await fetch(`${base}/api/rooms`, { headers: { referer: `${PUBLIC_ORIGIN}/` } })).status, 403);
  assert.equal((await fetch(`${base}/api/rooms`)).status, 200);

  // 확인 경로는 모르는 값에는 응답하지 않습니다.
  assert.equal((await rawFetch(`${base}/.well-known/quorum-proxy-check/AAAAAAAAAAAAAAAAAAAAAAAA`)).status, 404);
});

test('원격 기기 단계 인증: 확인 창을 띄울 수 없으면 터미널·전체 권한·MCP 서버 변경을 거절하고, 일반 사용과 로컬 화면은 그대로다', async t => {
  const proxy = await fakeProxy();
  t.after(() => proxy.close());
  const { base, port, ws } = await startServer(t, { QUORUM_REMOTE_PROXY_CHECK_BASE: proxy.url });
  proxy.state.target = port;
  assert.equal((await localPost(base, '/api/remote/enable', { provider: 'custom', customUrl: PUBLIC_ORIGIN, preventSleep: false })).status, 200);
  const { code } = await (await localPost(base, '/api/remote/pair-code', { label: '시험 폰' })).json();
  const remoteHeaders = { 'x-forwarded-host': PUBLIC_HOST, 'x-forwarded-proto': 'https', 'x-forwarded-for': '203.0.113.9' };
  const paired = await rawFetch(`${base}/pair?code=${encodeURIComponent(code)}`, { headers: remoteHeaders, redirect: 'manual' });
  assert.equal(paired.status, 302);
  const cookie = (paired.headers.get('set-cookie') || '').split(';')[0];
  const remote = (path, payload) => rawFetch(base + path, payload === undefined
    ? { headers: { ...remoteHeaders, cookie } }
    : { method: 'POST', headers: { ...remoteHeaders, cookie, origin: PUBLIC_ORIGIN, 'content-type': 'application/json' }, body: JSON.stringify(payload) });

  const room = await (await localPost(base, '/api/rooms', { name: '단계 인증', workspace: ws })).json();

  // 원격: 일반 사용은 그대로입니다.
  assert.equal((await remote('/api/rooms')).status, 200);
  assert.equal((await remote('/api/rooms', { name: '폰에서 만든 방' })).status, 201);
  const rename = await remote(`/api/rooms/${room.id}/settings`, { name: '이름만 바꿈', notes: '' });
  assert.equal(rename.status, 200);

  // 원격: Mac 화면 허용이 필요한 요청은 까닭과 다음 행동을 담아 거절합니다.
  const checks = [
    [`/api/rooms/${room.id}/terminal`, { command: 'echo from-remote' }],
    [`/api/rooms/${room.id}/settings`, { name: '이름만 바꿈', notes: '', fullAccess: true }],
    ['/api/mcp/servers', { name: 'remote-added', transport: 'stdio', command: 'node', args: [], enabled: true }],
    ['/api/mcp/import', {}],
    [`/api/rooms/${room.id}/settings`, { name: '이름만 바꿈', notes: '', allowTestShell: true }],
    [`/api/rooms/${room.id}/settings`, { name: '이름만 바꿈', notes: '', computerUse: true }],
    [`/api/rooms/${room.id}/settings`, { name: '이름만 바꿈', notes: '', verifyCommand: 'npm test' }],
    [`/api/rooms/${room.id}/message`, { text: '화면을 조작해 줘', mode: 'discuss', computerUse: true }],
  ];
  for (const [path, payload] of checks) {
    const res = await remote(path, payload);
    assert.equal(res.status, 403, path);
    const bodyJson = await res.json();
    assert.equal(bodyJson.stepUp, 'unavailable', path);
    assert.match(bodyJson.error, /Mac 화면에서 허용해야 합니다\. Mac에서 직접 실행하세요/u, path);
  }
  const after = await (await fetch(`${base}/api/rooms/${room.id}`)).json();
  assert.notEqual(after.fullAccess, true);
  assert.notEqual(after.allowTestShell, true);
  assert.notEqual(after.computerUse, true);
  assert.equal(after.verifyCommand || '', '');
  assert.equal(after.run, null);
  const servers = await (await fetch(`${base}/api/mcp/servers`)).json();
  assert.equal(servers.servers.some(item => item.name === 'remote-added'), false);

  // 로컬 화면 요청은 단계 인증과 상관없습니다.
  const localTerm = await localPost(base, `/api/rooms/${room.id}/terminal`, { command: 'echo local-ok' });
  assert.equal(localTerm.status, 200);
  assert.match((await localTerm.json()).stdout, /local-ok/);
  assert.equal((await localPost(base, `/api/rooms/${room.id}/settings`, { name: '이름만 바꿈', notes: '', fullAccess: true })).status, 200);
  assert.equal((await (await fetch(`${base}/api/rooms/${room.id}`)).json()).fullAccess, true);
  assert.equal(Array.isArray(servers.servers), true);
});

test('원격 기기 단계 인증: 허용은 기기별로 12시간 유지되고, 거부·확인 창 실패는 거절이며, 확인 창은 한 번에 하나만 띄운다', async () => {
  let clock = 1_000_000;
  const shown = [];
  let answer = 'allow';
  const stepUp = createRemoteStepUp({
    now: () => clock,
    presenter: async details => { shown.push(details); return answer; },
  });
  const phone = { id: 'dev-1', name: '내 폰' };
  const tablet = { id: 'dev-2', name: '태블릿' };

  assert.deepEqual(await stepUp.request(phone, 'terminal'), { ok: true });
  assert.equal(shown.length, 1);
  assert.equal(shown[0].deviceName, '내 폰');
  assert.equal(shown[0].action, '터미널 명령 실행');
  assert.equal(shown[0].hours, 12);
  assert.deepEqual(await stepUp.request(phone, 'fullAccess'), { ok: true });
  assert.equal(shown.length, 1);

  clock += STEP_UP_TTL_MS + 1;
  answer = 'deny';
  assert.deepEqual(await stepUp.request(phone, 'terminal'), { ok: false, reason: 'denied' });
  assert.deepEqual(await stepUp.request(phone, 'terminal'), { ok: false, reason: 'cooldown' });
  assert.equal(shown.length, 2);
  clock += 61_000;
  answer = null;
  assert.deepEqual(await stepUp.request(phone, 'terminal'), { ok: false, reason: 'unavailable' });

  // 같은 기기의 동시 요청은 확인 창 하나로 묶습니다.
  answer = 'allow';
  const [a, b] = await Promise.all([stepUp.request(tablet, 'mcpServers'), stepUp.request(tablet, 'mcpServers')]);
  assert.deepEqual([a, b], [{ ok: true }, { ok: true }]);
  assert.equal(shown.filter(item => item.deviceName === '태블릿').length, 1);
  assert.equal(stepUp.isAllowed('dev-1'), false);
  stepUp.revoke('dev-2');
  assert.equal(stepUp.isAllowed('dev-2'), false);

  const noDialog = createRemoteStepUp({ presenter: null });
  assert.deepEqual(await noDialog.request(phone, 'terminal'), { ok: false, reason: 'unavailable' });
});

test('원격 기기 단계 인증: 맥 확인 창은 실제로 띄우지 않고 결과(허용·거부·시간 초과·실행 실패)만 읽는다', async () => {
  assert.equal(macApprovalPresenter({ platform: 'linux', env: {} }), null);
  assert.equal(macApprovalPresenter({ platform: 'darwin', env: { QUORUM_LOCAL_AUTH_DIALOG: '0' } }), null);
  assert.equal(macApprovalPresenter({ platform: 'darwin', env: { QUORUM_REMOTE_STEP_UP_DIALOG: '0' } }), null);
  const scripts = [];
  const fakeSpawn = (stdout, code, { fail = false } = {}) => (cmd, args) => {
    if (fail) throw new Error('spawn failed');
    const child = new EventEmitter();
    child.stdout = new EventEmitter();
    child.stdout.setEncoding = () => {};
    child.stdin = new EventEmitter();
    child.stdin.end = script => {
      scripts.push({ cmd, args, script });
      setImmediate(() => { if (stdout) child.stdout.emit('data', stdout); child.emit('exit', code); });
    };
    return child;
  };
  const run = (stdout, code, opts) => macApprovalPresenter({ platform: 'darwin', env: {}, spawn: fakeSpawn(stdout, code, opts) })({ deviceName: '폰 "따옴표" \\ 이름', action: '터미널 명령 실행', hours: 12 });
  assert.equal(await run('button returned:허용, gave up:false\n', 0), 'allow');
  assert.equal(await run('button returned:허용, gave up:true\n', 0), 'deny');
  assert.equal(await run('', 1), 'deny');
  assert.equal(await run('', 2), null);
  assert.equal(await run('', 0, { fail: true }), null);
  assert.equal(scripts[0].cmd, 'osascript');
  assert.deepEqual(scripts[0].args, ['-']);
  assert.match(scripts[0].script, /폰 따옴표 이름/u);
  assert.match(scripts[0].script, /buttons \{"거부", "허용"\} default button "거부" cancel button "거부"/u);
});
