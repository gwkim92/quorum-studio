import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { createServer, request as httpRequest } from 'node:http';
import { connect as netConnect, createServer as createTcpServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { createBrowserService } from '../lib/browser-control.js';
import { createEgressProxy, splitHostPort } from '../lib/egress-proxy.js';
import { findChrome } from '../lib/screen-capture.js';

const PUBLIC_A = '203.0.113.10';
const PUBLIC_B = '203.0.113.11';

async function listen(server) {
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return server.address().port;
}

// 프록시에 CONNECT를 보내고 응답 상태 코드를 돌려줍니다. 열리면 소켓도 돌려줍니다.
function connectThrough(proxyPort, target, auth) {
  return new Promise((resolve, reject) => {
    const socket = netConnect(proxyPort, '127.0.0.1', () => {
      socket.write(`CONNECT ${target} HTTP/1.1\r\nHost: ${target}\r\n${auth ? `Proxy-Authorization: ${auth}\r\n` : ''}\r\n`);
    });
    let data = '';
    const onData = chunk => {
      data += chunk.toString('latin1');
      const end = data.indexOf('\r\n\r\n');
      if (end < 0) return;
      socket.off('data', onData);
      const status = Number(/^HTTP\/1\.1 (\d{3})/u.exec(data)?.[1] || 0);
      resolve({ status, socket, rest: data.slice(end + 4) });
    };
    socket.on('data', onData);
    socket.on('error', reject);
    socket.on('end', () => resolve({ status: Number(/^HTTP\/1\.1 (\d{3})/u.exec(data)?.[1] || 0), socket }));
  });
}

// 프록시에 일반 HTTP 요청(절대 주소 형식)을 보냅니다.
function getThrough(proxyPort, url, auth) {
  return new Promise((resolve, reject) => {
    const req = httpRequest({ host: '127.0.0.1', port: proxyPort, path: url, method: 'GET', headers: { host: new URL(url).host, ...(auth && { 'proxy-authorization': auth }) } }, res => {
      let text = '';
      res.setEncoding('utf8');
      res.on('data', chunk => { text += chunk; });
      res.on('end', () => resolve({ status: res.statusCode, text }));
    });
    req.on('error', reject);
    req.end();
  });
}

// 대역 연결기: 공개 주소처럼 보이는 IP를 로컬 대역 서버로 돌리고, 어느 IP로 연결했는지 기록합니다.
function fakeConnector(map) {
  const dialed = [];
  const connect = ({ host, port }) => {
    dialed.push(`${host}:${port}`);
    const to = map[host];
    if (!to) {
      const socket = netConnect({ host: '127.0.0.1', port: 9 });
      return socket;
    }
    return netConnect({ host: '127.0.0.1', port: to });
  };
  return { connect, dialed };
}

test('연결 필터: 자격 없는 요청은 407이고, 브라우저마다 자격이 다르다', async t => {
  const a = createEgressProxy({ mode: () => 'external' });
  const b = createEgressProxy({ mode: () => 'external' });
  const { port } = await a.start();
  await b.start();
  t.after(async () => { await a.close(); await b.close(); });
  assert.notEqual(a.password, b.password);
  assert.equal((await connectThrough(port, 'example.test:443')).status, 407);
  assert.equal((await connectThrough(port, 'example.test:443', b.authHeader())).status, 407);
  assert.equal((await getThrough(port, 'http://example.test/')).status, 407);
});

test('연결 필터: 이름은 한 번만 조회하고 판정한 IP로만 연결한다(조회 결과가 바뀌어도 바뀐 주소로는 가지 않는다)', async t => {
  const origin = createServer((req, res) => { res.end(`origin ${req.headers.host} auth=${req.headers['proxy-authorization'] ? 'leaked' : 'none'}`); });
  const originPort = await listen(origin);
  const secret = createServer((req, res) => { secretHits += 1; res.end('secret'); });
  let secretHits = 0;
  const secretPort = await listen(secret);
  let calls = 0;
  const answers = [];
  const lookup = async name => {
    calls += 1;
    // 같은 이름이 조회할 때마다 공개 주소와 루프백을 번갈아 돌려줍니다.
    const address = calls % 2 === 1 ? PUBLIC_A : '127.0.0.1';
    answers.push(`${name}=${address}`);
    return [{ address, family: 4 }];
  };
  const { connect, dialed } = fakeConnector({ [PUBLIC_A]: originPort, '127.0.0.1': secretPort });
  const proxy = createEgressProxy({ mode: () => 'external', lookup, connect });
  const { port } = await proxy.start();
  t.after(async () => { await proxy.close(); origin.close(); secret.close(); });

  const first = await getThrough(port, `http://flip.example.test:${originPort}/page`, proxy.authHeader());
  assert.equal(first.status, 200);
  assert.equal(first.text, `origin flip.example.test:${originPort} auth=none`);
  const second = await getThrough(port, `http://flip.example.test:${originPort}/page`, proxy.authHeader());
  assert.equal(second.status, 403);
  const third = await connectThrough(port, `flip.example.test:${originPort}`, proxy.authHeader());
  assert.equal(third.status, 200);
  third.socket.destroy();
  assert.equal(calls, 3);
  assert.deepEqual(dialed, [`${PUBLIC_A}:${originPort}`, `${PUBLIC_A}:${originPort}`]);
  assert.equal(secretHits, 0);
});

test('연결 필터(외부 모드): 사설·루프백·IPv6에 품은 IPv4 주소와 그런 주소로 풀리는 이름은 연결하지 않는다', async t => {
  const lookup = async name => ({
    'private.example.test': [{ address: '10.0.0.5', family: 4 }],
    'mixed.example.test': [{ address: PUBLIC_A, family: 4 }, { address: '::ffff:7f00:1', family: 6 }],
    'nat64.example.test': [{ address: '64:ff9b::7f00:1', family: 6 }],
    localhost: [{ address: '127.0.0.1', family: 4 }],
  }[name] || (() => { throw new Error('ENOTFOUND'); })());
  const { connect, dialed } = fakeConnector({});
  const proxy = createEgressProxy({ mode: () => 'external', lookup, connect, blockedPorts: () => [4387] });
  const { port } = await proxy.start();
  t.after(() => proxy.close());
  const auth = proxy.authHeader();
  for (const target of [
    '127.0.0.1:4387', '127.0.0.1:5173', 'localhost:5173', '[::1]:443', '[::ffff:7f00:1]:443', '[::ffff:a00:1]:80',
    '[64:ff9b::7f00:1]:443', '169.254.169.254:80', '192.168.1.1:443', '100.64.0.1:443',
    'private.example.test:443', 'mixed.example.test:443', 'nat64.example.test:443', `127.0.0.1:${port}`,
  ]) {
    assert.equal((await connectThrough(port, target, auth)).status, 403, target);
  }
  assert.equal((await getThrough(port, 'http://169.254.169.254/latest/meta-data', auth)).status, 403);
  assert.equal((await getThrough(port, 'http://localhost:4387/api/rooms', auth)).status, 403);
  assert.equal((await connectThrough(port, 'missing.example.test:443', auth)).status, 502);
  assert.equal((await connectThrough(port, 'example.test:notaport', auth)).status, 400);
  assert.deepEqual(dialed, []);
});

test('연결 필터(로컬 모드): localhost 개발 서버만 열고 Quorum 앱 포트·프록시 자신·바깥 주소는 거절한다', async t => {
  const dev = createServer((req, res) => res.end('dev ok'));
  const devPort = await listen(dev);
  let lookups = 0;
  const proxy = createEgressProxy({ mode: () => 'local', blockedPorts: () => [4387], lookup: async () => { lookups += 1; return [{ address: PUBLIC_A, family: 4 }]; } });
  const { port } = await proxy.start();
  t.after(async () => { await proxy.close(); dev.close(); });
  const auth = proxy.authHeader();
  assert.deepEqual(await getThrough(port, `http://localhost:${devPort}/`, auth), { status: 200, text: 'dev ok' });
  assert.deepEqual(await getThrough(port, `http://127.0.0.1:${devPort}/`, auth), { status: 200, text: 'dev ok' });
  assert.equal((await getThrough(port, 'http://127.0.0.1:4387/api/rooms', auth)).status, 403);
  assert.equal((await connectThrough(port, `127.0.0.1:${port}`, auth)).status, 403);
  assert.equal((await connectThrough(port, 'example.test:443', auth)).status, 403);
  assert.equal((await connectThrough(port, '192.168.1.1:80', auth)).status, 403);
  assert.equal(lookups, 0);
});

test('연결 필터: CONNECT 터널은 내용을 풀지 않고 그대로 넘기며, 닫으면 더는 받지 않는다', async t => {
  const echo = createTcpServer(socket => socket.on('data', chunk => socket.write(chunk)));
  const echoPort = await listen(echo);
  const { connect } = fakeConnector({ [PUBLIC_B]: echoPort });
  const proxy = createEgressProxy({ mode: () => 'external', lookup: async () => [{ address: PUBLIC_B, family: 4 }], connect });
  const { port } = await proxy.start();
  t.after(async () => { await proxy.close(); echo.close(); });
  const opened = await connectThrough(port, 'tunnel.example.test:443', proxy.authHeader());
  assert.equal(opened.status, 200);
  opened.socket.write('\x16\x03\x01raw-bytes');
  const [echoed] = await once(opened.socket, 'data');
  assert.equal(echoed.toString('latin1'), '\x16\x03\x01raw-bytes');
  await proxy.close();
  assert.equal(proxy.isListening(), false);
  await assert.rejects(connectThrough(port, 'tunnel.example.test:443', proxy.authHeader()));
});

test('splitHostPort는 IPv6 대괄호와 포트를 나누고 잘못된 값은 거절한다', () => {
  assert.deepEqual(splitHostPort('[::1]:8080', 443), { host: '::1', port: 8080 });
  assert.deepEqual(splitHostPort('Example.TEST.', 80), { host: 'example.test', port: 80 });
  assert.equal(splitHostPort('a:b:c', 443), null);
  assert.equal(splitHostPort('example.test:0', 443), null);
  assert.equal(splitHostPort('example.test:70000', 443), null);
});

// ---- 실제 Chrome: 외부 사이트를 연 브라우저의 모든 연결이 필터를 지나는지 ----
test('실제 Chrome: 외부 사이트 페이지의 문서·fetch·WebSocket·리다이렉트는 판정한 공개 IP로만 가고, 사설 주소로는 나가지 않으며, 필터가 꺼지면 연결되지 않는다', async t => {
  const chrome = await findChrome();
  if (!chrome) return t.skip('Chrome binary not available');
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-egress-chrome-'));

  // 로컬 대역 서버들: 사설 주소 역할(비밀 서버·WebSocket 서버)과 공개 사이트 역할(origin), 로컬 개발 서버.
  let secretHits = 0;
  const secret = createServer((req, res) => { secretHits += 1; res.writeHead(200, { 'access-control-allow-origin': '*' }); res.end('secret'); });
  const secretPort = await listen(secret);
  let privateUpgrades = 0;
  const privateWs = createServer();
  privateWs.on('upgrade', (req, socket) => { privateUpgrades += 1; socket.destroy(); });
  const privateWsPort = await listen(privateWs);
  let publicUpgrades = 0;
  const origin = createServer((req, res) => {
    if (req.url === '/redir') { res.writeHead(302, { location: `http://127.0.0.1:${secretPort}/via-redirect` }); res.end(); return; }
    if (req.url === '/redir-name') { res.writeHead(302, { location: `http://private.example.test:${secretPort}/via-redirect-name` }); res.end(); return; }
    if (req.url === '/data') { res.end('public-data'); return; }
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    res.end(`<!doctype html><title>pub</title><script>
      window.results = {};
      const note = (k, v) => { window.results[k] = v; };
      fetch('/data').then(r => r.text()).then(v => note('data', v), () => note('data', 'err'));
      fetch('http://private.example.test:${secretPort}/name').then(() => note('privName', 'ok'), () => note('privName', 'err'));
      fetch('http://[::ffff:7f00:1]:${secretPort}/mapped').then(() => note('mapped', 'ok'), () => note('mapped', 'err'));
      fetch('/redir').then(() => note('redir', 'ok'), () => note('redir', 'err'));
      fetch('/redir-name').then(() => note('redirName', 'ok'), () => note('redirName', 'err'));
      const ws1 = new WebSocket('ws://private.example.test:${privateWsPort}/ws'); ws1.onerror = () => note('wsPrivName', 'err'); ws1.onopen = () => note('wsPrivName', 'open');
      const ws2 = new WebSocket('ws://127.0.0.1:${privateWsPort}/ws'); ws2.onerror = () => note('wsLoopback', 'err'); ws2.onopen = () => note('wsLoopback', 'open');
      const ws3 = new WebSocket('ws://' + location.host + '/ws'); ws3.onopen = () => note('wsPublic', 'open'); ws3.onerror = () => note('wsPublic', 'err');
    </script>`);
  });
  origin.on('upgrade', (req, socket) => {
    publicUpgrades += 1;
    const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC525B1').digest('base64');
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  });
  const originPort = await listen(origin);
  const dev = createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end('<!doctype html><title>dev preview</title><h1>dev</h1>'); });
  const devPort = await listen(dev);

  const lookup = async name => {
    if (name === 'pub.example.test') return [{ address: PUBLIC_A, family: 4 }];
    if (name === 'private.example.test') return [{ address: '127.0.0.1', family: 4 }];
    throw new Error('ENOTFOUND');
  };
  const { connect, dialed } = fakeConnector({ [PUBLIC_A]: originPort });
  const realConnect = ({ host, port }) => (host === PUBLIC_A ? connect({ host, port }) : (dialed.push(`${host}:${port}`), netConnect({ host, port })));
  let proxy;
  let apiPort = 0;
  const service = createBrowserService({
    dataDir,
    endpoint: () => `http://127.0.0.1:${apiPort}/api/browser`,
    blockedPorts: () => [apiPort],
    checkHost: async host => (host === 'pub.example.test' ? 'public' : 'private'),
    egress: { lookup, connect: realConnect, onStart: p => { proxy = p; } },
  });
  const apiSrv = createServer((req, res) => service.handle(req, res));
  apiPort = await listen(apiSrv);
  const session = await service.open({ label: 'egress', requestApproval: () => Promise.resolve(true) });
  t.after(async () => {
    await session?.close().catch(() => {});
    for (const srv of [apiSrv, secret, privateWs, origin, dev]) { srv.closeAllConnections?.(); srv.close(); }
    await rm(dataDir, { recursive: true, force: true });
  });
  const call = (tool, args) => fetch(`http://127.0.0.1:${apiPort}/api/browser`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${session.token}` },
    body: JSON.stringify({ tool, args }),
  }).then(async res => ({ status: res.status, body: await res.json() }));

  // 외부 사이트를 열기 전 로컬 미리보기는 예전처럼 로컬 전용 브라우저로 열립니다(연결 필터 없음).
  const localFirst = await call('quorum_browser_open', { url: `http://127.0.0.1:${devPort}/` });
  assert.equal(localFirst.status, 200, JSON.stringify(localFirst.body));
  assert.equal(proxy, undefined);

  const opened = await call('quorum_browser_open', { url: `http://pub.example.test:${originPort}/`, waitMs: 1500 });
  assert.equal(opened.status, 200, JSON.stringify(opened.body));
  const evald = await call('quorum_browser_eval', { expression: 'new Promise(r => setTimeout(() => r(window.results), 800))' });
  assert.equal(evald.status, 200, JSON.stringify(evald.body));
  const results = JSON.parse(/평가 결과:\n([\s\S]*?\n\})/u.exec(evald.body.text)[1]);
  assert.equal(results.data, 'public-data');
  for (const key of ['privName', 'mapped', 'redir', 'redirName', 'wsPrivName', 'wsLoopback']) assert.equal(results[key], 'err', key);
  assert.ok(proxy?.isListening(), '외부를 연 브라우저는 연결 필터를 씁니다');
  // 공개 주소로 가는 WebSocket은 필터를 지나 확인한 IP의 서버까지 핸드셰이크가 도착합니다(대역 서버는 핸드셰이크만 받습니다).
  assert.equal(publicUpgrades, 1);
  assert.equal(secretHits, 0);
  assert.equal(privateUpgrades, 0);
  assert.ok(dialed.every(item => item.startsWith(`${PUBLIC_A}:`) || item === `127.0.0.1:${devPort}` || item === `::1:${devPort}`), dialed.join(','));

  // 같은 브라우저(연결 필터 사용 중)에서 로컬 미리보기로 돌아가도 열립니다.
  const localAgain = await call('quorum_browser_open', { url: `http://localhost:${devPort}/` });
  assert.equal(localAgain.status, 200, JSON.stringify(localAgain.body));
  assert.match(localAgain.body.text, /dev preview/u);
  assert.ok(dialed.some(item => item.endsWith(`:${devPort}`)));

  // 필터가 꺼지면 외부 연결은 직접 연결로 넘어가지 않고 실패합니다.
  await proxy.close();
  const before = dialed.length;
  const afterClose = await call('quorum_browser_open', { url: `http://pub.example.test:${originPort}/data` });
  assert.notEqual(afterClose.status, 200);
  assert.equal(dialed.length, before);
  assert.equal(secretHits, 0);
});
