import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { createServer, request as httpRequest } from 'node:http';
import { connect as netConnect, createServer as createTcpServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { createBrowserService, externalOpenFailure } from '../lib/browser-control.js';
import { canonicalHost, createEgressProxy, splitHostPort } from '../lib/egress-proxy.js';
import { isPrivateAddress } from '../lib/private-address.js';
import { findChrome } from '../lib/screen-capture.js';

// 대역 공개 주소: 실제로는 대역 연결기가 로컬 서버로 돌립니다(198.18/15는 공개로 보는 대역).
const PUBLIC_A = '198.18.0.10';
const PUBLIC_B = '198.18.0.11';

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
  const a = createEgressProxy();
  const b = createEgressProxy();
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
  let secretHits = 0;
  const secret = createServer((req, res) => { secretHits += 1; res.end('secret'); });
  const secretPort = await listen(secret);
  let calls = 0;
  const lookup = async () => {
    calls += 1;
    // 같은 이름이 조회할 때마다 공개 주소와 루프백을 번갈아 돌려줍니다.
    return [{ address: calls % 2 === 1 ? PUBLIC_A : '127.0.0.1', family: 4 }];
  };
  const { connect, dialed } = fakeConnector({ [PUBLIC_A]: originPort, '127.0.0.1': secretPort });
  const proxy = createEgressProxy({ lookup, connect });
  const { port } = await proxy.start();
  t.after(async () => { await proxy.close(); origin.close(); secret.close(); });

  const first = await getThrough(port, `http://flip.example.test:${originPort}/page`, proxy.authHeader());
  assert.equal(first.status, 200);
  assert.equal(first.text, `origin flip.example.test:${originPort} auth=none`);
  const second = await getThrough(port, `http://flip.example.test:${originPort}/page`, proxy.authHeader());
  assert.equal(second.status, 403);
  assert.equal(proxy.failureFor('flip.example.test'), 'private');
  const third = await connectThrough(port, `flip.example.test:${originPort}`, proxy.authHeader());
  assert.equal(third.status, 200);
  third.socket.destroy();
  assert.equal(calls, 3);
  assert.deepEqual(dialed, [`${PUBLIC_A}:${originPort}`, `${PUBLIC_A}:${originPort}`]);
  assert.equal(secretHits, 0);
});

test('연결 필터: 사설·루프백·예약 주소, 숫자 변형 IPv4, IPv6에 품은 IPv4, 그런 주소로 풀리는 이름은 연결하지 않는다', async t => {
  const lookups = [];
  const lookup = async name => {
    lookups.push(name);
    const table = {
      'private.example.test': [{ address: '10.0.0.5', family: 4 }],
      'mixed.example.test': [{ address: PUBLIC_A, family: 4 }, { address: '::ffff:7f00:1', family: 6 }],
      'nat64.example.test': [{ address: '64:ff9b::7f00:1', family: 6 }],
      'siit.example.test': [{ address: '::ffff:0:7f00:1', family: 6 }],
      'dslite.example.test': [{ address: '192.0.0.8', family: 4 }],
    };
    if (table[name]) return table[name];
    throw new Error('ENOTFOUND');
  };
  const { connect, dialed } = fakeConnector({});
  const proxy = createEgressProxy({ lookup, connect });
  const { port } = await proxy.start();
  t.after(() => proxy.close());
  const auth = proxy.authHeader();
  for (const target of [
    '127.0.0.1:4387', '127.0.0.1:5173', 'localhost:5173', 'LOCALHOST.:5173', '[::1]:443', '[::ffff:7f00:1]:443', '[::ffff:a00:1]:80',
    '[::ffff:0:7f00:1]:443', '[64:ff9b::7f00:1]:443', '169.254.169.254:80', '192.168.1.1:443', '100.64.0.1:443', '192.0.0.8:443',
    'app.localhost:443', '0177.0.0.1:443', '0x7f.1:443', '2130706433:443', '127.1:443', '0.0.0.0:443',
    'private.example.test:443', 'mixed.example.test:443', 'nat64.example.test:443', 'siit.example.test:443', 'dslite.example.test:443',
    `127.0.0.1:${port}`,
  ]) {
    assert.equal((await connectThrough(port, target, auth)).status, 403, target);
  }
  assert.equal((await getThrough(port, 'http://169.254.169.254/latest/meta-data', auth)).status, 403);
  assert.equal((await getThrough(port, 'http://localhost:4387/api/rooms', auth)).status, 403);
  assert.equal((await connectThrough(port, 'missing.example.test:443', auth)).status, 502);
  assert.equal(proxy.failureFor('missing.example.test'), 'unresolved');
  assert.equal((await connectThrough(port, 'example.test:notaport', auth)).status, 400);
  assert.deepEqual(dialed, []);
  // 숫자 변형 IPv4는 이름으로 조회하지 않고 IP로 바로 판정합니다.
  assert.ok(!lookups.some(name => /^[0-9x.]+$/u.test(name)), lookups.join(','));
});

test('연결 필터: 이름 조회에 시간 제한이 있고, 판정 중인 요청이 상한을 넘으면 바로 거절한다', async t => {
  const hung = [];
  const lookup = name => new Promise(resolve => { hung.push({ name, resolve }); });
  const quick = createEgressProxy({ lookup, lookupTimeoutMs: 150 });
  const { port: quickPort } = await quick.start();
  const busy = createEgressProxy({ lookup, lookupTimeoutMs: 60000, maxPending: 2 });
  const { port: busyPort } = await busy.start();
  t.after(async () => { await quick.close(); await busy.close(); });

  const started = Date.now();
  assert.equal((await connectThrough(quickPort, 'slow.example.test:443', quick.authHeader())).status, 502);
  assert.ok(Date.now() - started < 3000);
  assert.equal(quick.failureFor('slow.example.test'), 'unresolved');

  const waiting = [connectThrough(busyPort, 'a.example.test:443', busy.authHeader()), connectThrough(busyPort, 'b.example.test:443', busy.authHeader())];
  while (hung.filter(item => item.name !== 'slow.example.test').length < 2) await new Promise(resolve => setTimeout(resolve, 10));
  assert.equal((await connectThrough(busyPort, 'c.example.test:443', busy.authHeader())).status, 503);
  assert.equal(busy.failureFor('c.example.test'), 'busy');
  for (const item of hung) item.resolve([{ address: '10.0.0.1', family: 4 }]);
  for (const result of await Promise.all(waiting)) assert.equal(result.status, 403);
});

test('연결 필터(로컬용): localhost 개발 서버만 열고 Quorum 앱 포트·프록시 자신·바깥 주소는 거절하며 이름을 조회하지 않는다', async t => {
  const dev = createServer((req, res) => res.end('dev ok'));
  const devPort = await listen(dev);
  let lookups = 0;
  const proxy = createEgressProxy({ mode: 'local', blockedPorts: () => [4387], lookup: async () => { lookups += 1; return [{ address: PUBLIC_A, family: 4 }]; } });
  const { port } = await proxy.start();
  t.after(async () => { await proxy.close(); dev.close(); });
  const auth = proxy.authHeader();
  assert.deepEqual(await getThrough(port, `http://localhost:${devPort}/`, auth), { status: 200, text: 'dev ok' });
  assert.deepEqual(await getThrough(port, `http://127.0.0.1:${devPort}/`, auth), { status: 200, text: 'dev ok' });
  assert.equal((await getThrough(port, 'http://127.0.0.1:4387/api/rooms', auth)).status, 403);
  assert.equal((await connectThrough(port, 'localhost:4387', auth)).status, 403);
  assert.equal(proxy.failureFor('localhost'), 'self-port');
  assert.equal((await connectThrough(port, `127.0.0.1:${port}`, auth)).status, 403);
  for (const target of ['example.test:443', '192.168.1.1:80', '127.0.0.2:80', 'app.localhost:80', '8.8.8.8:443']) {
    assert.equal((await connectThrough(port, target, auth)).status, 403, target);
  }
  assert.equal((await connectThrough(port, 'example.test:443')).status, 407);
  assert.equal(lookups, 0);
  assert.throws(() => createEgressProxy({ mode: 'both' }));
});

test('연결 필터: CONNECT 터널은 내용을 풀지 않고 그대로 넘기며, 닫으면 더는 받지 않는다', async t => {
  const echo = createTcpServer(socket => socket.on('data', chunk => socket.write(chunk)));
  const echoPort = await listen(echo);
  const { connect } = fakeConnector({ [PUBLIC_B]: echoPort });
  const proxy = createEgressProxy({ lookup: async () => [{ address: PUBLIC_B, family: 4 }], connect });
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

test('splitHostPort·canonicalHost는 IPv6 대괄호·포트·숫자 변형 IPv4를 정리하고 잘못된 값은 거절한다', () => {
  assert.deepEqual(splitHostPort('[::1]:8080', 443), { host: '::1', port: 8080 });
  assert.deepEqual(splitHostPort('Example.TEST.', 80), { host: 'example.test', port: 80 });
  assert.equal(splitHostPort('a:b:c', 443), null);
  assert.equal(splitHostPort('example.test:0', 443), null);
  assert.equal(splitHostPort('example.test:70000', 443), null);
  assert.equal(canonicalHost('0177.0.0.1'), '127.0.0.1');
  assert.equal(canonicalHost('0x7f.1'), '127.0.0.1');
  assert.equal(canonicalHost('2130706433'), '127.0.0.1');
  assert.equal(canonicalHost('::FFFF:127.0.0.1'), '::ffff:7f00:1');
  assert.equal(canonicalHost('Example.Test.'), 'example.test');
  assert.equal(canonicalHost('bad host'), null);
});

test('사설 판정 표: 막을 대역과 공개로 둘 대역', () => {
  const blocked = [
    '0.0.0.0', '10.1.2.3', '100.64.0.1', '127.0.0.1', '169.254.169.254', '172.16.0.1', '192.168.0.1',
    '192.0.0.8', '192.0.0.170', '192.0.2.1', '198.51.100.7', '203.0.113.5', '192.88.99.1', '224.0.0.1', '240.0.0.1', '255.255.255.255',
    '::', '::1', '::8.8.8.8', '::ffff:7f00:1', '::ffff:0:7f00:1', '::ffff:0:a00:1', '64:ff9b::7f00:1', '64:ff9b:1::1', '64:ff9b:5::1',
    '100::1', '5f00::1', '2001::1', '2001:2::1', '2001:20::1', '2001:db8::1', '3fff::1', '2002:7f00:1::', '2002:c000:201::',
    'fc00::1', 'fd12::1', 'fe80::1', 'fec0::1', 'ff02::1', '4000::1',
  ];
  const allowed = [
    '8.8.8.8', '1.1.1.1', '93.184.215.14', '192.0.1.1', '198.18.0.5', '198.19.255.1',
    '::ffff:808:808', '::ffff:0:808:808', '64:ff9b::808:808', '2002:808:808::', '2606:4700::1111', '2001:4860:4860::8888', '2001:200::1',
  ];
  for (const address of blocked) assert.equal(isPrivateAddress(address), true, address);
  for (const address of allowed) assert.equal(isPrivateAddress(address), false, address);
});

test('외부 사이트 열기 실패 문구는 연결 필터의 이유를 구분한다', () => {
  assert.match(externalOpenFailure('https://a.example/x', 'net::ERR_TUNNEL_CONNECTION_FAILED', 'connect'), /연결 필터를 거친 직접 연결에 실패/u);
  assert.match(externalOpenFailure('https://a.example/x', 'net::ERR_TUNNEL_CONNECTION_FAILED', 'private'), /사설·로컬 주소로 풀립니다/u);
  assert.match(externalOpenFailure('https://a.example/x', 'net::ERR_TUNNEL_CONNECTION_FAILED', 'unresolved'), /주소를 찾지 못했습니다/u);
  assert.match(externalOpenFailure('https://a.example/x', 'net::ERR_TUNNEL_CONNECTION_FAILED', 'busy'), /동시 연결이 너무 많아/u);
  assert.match(externalOpenFailure('https://a.example/x', 'net::ERR_NAME_NOT_RESOLVED', ''), /https:\/\/a\.example/u);
});

// ---- 실제 Chrome: 외부 사이트를 연 브라우저의 모든 연결이 필터를 지나는지 ----
test('실제 Chrome: 외부 페이지의 연결은 판정한 공개 IP로만 가고, 로컬로 돌아갈 때는 브라우저를 바꿔 외부 페이지가 로컬에 닿지 못하며, 필터가 꺼지면 연결되지 않는다', async t => {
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
  let devProbes = 0;
  let devPages = 0;
  const dev = createServer((req, res) => {
    if (req.url === '/') { devPages += 1; res.writeHead(200, { 'content-type': 'text/html' }); res.end('<!doctype html><title>dev preview</title><h1>dev</h1>'); return; }
    // 로컬 미리보기 자신의 파비콘 요청은 세지 않습니다(외부 페이지가 보낸 시도만 셉니다).
    if (req.url.startsWith('/probe')) devProbes += 1;
    res.end('probe');
  });
  dev.on('upgrade', (req, socket) => { devProbes += 1; socket.destroy(); });
  const devPort = await listen(dev);

  let publicUpgrades = 0;
  const popupLoads = [];
  const probeScript = `
    const hit = () => {
      for (const host of ['127.0.0.1', 'localhost', '[::1]']) {
        fetch('http://' + host + ':${devPort}/probe', { mode: 'no-cors' }).catch(() => {});
        try { new WebSocket('ws://' + host + ':${devPort}/probe'); } catch {}
      }
    };
    setInterval(hit, 40); hit();`;
  const origin = createServer((req, res) => {
    if (req.url === '/redir') { res.writeHead(302, { location: `http://127.0.0.1:${secretPort}/via-redirect` }); res.end(); return; }
    if (req.url === '/redir-name') { res.writeHead(302, { location: `http://private.example.test:${secretPort}/via-redirect-name` }); res.end(); return; }
    if (req.url === '/data') { res.end('public-data'); return; }
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    if (req.url.startsWith('/popup')) {
      popupLoads.push(req.url);
      res.end(`<!doctype html><title>popup</title><script>${probeScript}</script>`);
      return;
    }
    if (req.url === '/probe-page') {
      res.end(`<!doctype html><title>probe</title><a id="pop" href="/popup?via=click" target="_blank">open</a><script>
        window.open('/popup?via=script', '_blank');
        ${probeScript}
      </script>`);
      return;
    }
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
      new WebSocket('ws://' + location.host + '/ws');
    </script>`);
  });
  origin.on('upgrade', (req, socket) => {
    publicUpgrades += 1;
    const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC525B1').digest('base64');
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  });
  const originPort = await listen(origin);

  const lookup = async name => {
    if (name === 'pub.example.test') return [{ address: PUBLIC_A, family: 4 }];
    if (name === 'private.example.test') return [{ address: '127.0.0.1', family: 4 }];
    throw new Error('ENOTFOUND');
  };
  const { connect: fakeConnect, dialed } = fakeConnector({ [PUBLIC_A]: originPort });
  // 공개 주소 대역만 origin 서버로 돌리고, 로컬용 필터가 허락한 루프백 연결은 실제로 연결합니다.
  const connect = ({ host, port }) => (host === PUBLIC_A ? fakeConnect({ host, port }) : (dialed.push(`${host}:${port}`), netConnect({ host, port })));
  const proxies = [];
  let apiPort = 0;
  const service = createBrowserService({
    dataDir,
    endpoint: () => `http://127.0.0.1:${apiPort}/api/browser`,
    blockedPorts: () => [apiPort],
    checkHost: async host => (['pub.example.test', 'down.example.test'].includes(host) ? 'public' : 'private'),
    egress: { lookup, connect, onStart: p => { proxies.push(p); } },
  });
  let apiProbes = 0;
  const apiSrv = createServer((req, res) => { if (req.url.startsWith('/probe')) { apiProbes += 1; res.end(); return; } service.handle(req, res); });
  apiSrv.on('upgrade', (req, socket) => { apiProbes += 1; socket.destroy(); });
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
  const evalJson = async expression => {
    const res = await call('quorum_browser_eval', { expression });
    assert.equal(res.status, 200, JSON.stringify(res.body));
    return JSON.parse(/평가 결과:\n([\s\S]*?)\n(?:콘솔|페이지|네트워크|외부)/u.exec(res.body.text)[1]);
  };
  const pub = `http://pub.example.test:${originPort}`;

  // 1. 로컬 미리보기는 로컬용 연결 필터를 쓰는 브라우저로 열립니다. 페이지가 Quorum 앱 포트로 보내는 연결은 필터가 거절합니다.
  const localFirst = await call('quorum_browser_open', { url: `http://127.0.0.1:${devPort}/` });
  assert.equal(localFirst.status, 200, JSON.stringify(localFirst.body));
  assert.equal(proxies.length, 1);
  const localProxy = proxies[0];
  await evalJson(`(() => { for (const h of ['127.0.0.1', 'localhost']) { fetch('http://' + h + ':${apiPort}/probe', { mode: 'no-cors' }).catch(() => {}); try { new WebSocket('ws://' + h + ':${apiPort}/probe'); } catch {} } return 1; })()`);
  await new Promise(resolve => setTimeout(resolve, 500));
  assert.equal(apiProbes, 0, '로컬 페이지도 Quorum 앱 포트에는 닿지 않습니다');
  for (const host of ['127.0.0.1', 'localhost']) assert.equal(localProxy.failureFor(host), 'self-port', host);

  // 2. 외부 페이지: 연결 필터를 쓰는 새 브라우저. 사설 주소·리다이렉트·WebSocket은 막히고 공개 IP로만 갑니다.
  const opened = await call('quorum_browser_open', { url: `${pub}/`, waitMs: 1500 });
  assert.equal(opened.status, 200, JSON.stringify(opened.body));
  assert.equal(proxies.length, 2);
  assert.equal(localProxy.isListening(), false, '로컬용 브라우저와 그 필터는 닫혔습니다');
  const results = await evalJson('new Promise(r => setTimeout(() => r(window.results), 800))');
  assert.equal(results.data, 'public-data');
  for (const key of ['privName', 'mapped', 'redir', 'redirName', 'wsPrivName', 'wsLoopback']) assert.equal(results[key], 'err', key);
  assert.equal(publicUpgrades, 1, '공개 WebSocket 핸드셰이크는 확인한 IP의 서버에 도착합니다');
  assert.equal(secretHits, 0);
  assert.equal(privateUpgrades, 0);

  // 3. 외부 페이지(와 그 페이지가 연 새 창)가 로컬 개발 서버로 fetch·WebSocket을 계속 시도하는 동안 로컬 페이지로 전환합니다.
  const probing = await call('quorum_browser_open', { url: `${pub}/probe-page`, waitMs: 600 });
  assert.equal(probing.status, 200, JSON.stringify(probing.body));
  const clicked = await call('quorum_browser_click', { selector: '#pop' });
  assert.equal(clicked.status, 200, JSON.stringify(clicked.body));
  await new Promise(resolve => setTimeout(resolve, 600));
  // 사용자 조작 없이 스크립트로 연 새 창은 Chrome 팝업 차단으로 열리지 않을 수 있어, 클릭으로 연 새 창을 기준으로 확인합니다.
  assert.ok(popupLoads.some(url => url.includes('via=click')), '클릭으로 연 새 창이 실제로 열립니다: ' + popupLoads.join(','));
  assert.equal(devProbes, 0, '외부 모드에서는 로컬 개발 서버에 닿지 않습니다');
  // 시도 자체는 있었고, 연결 필터가 루프백으로 판정해 거절했습니다.
  for (const host of ['127.0.0.1', 'localhost', '::1']) assert.equal(proxies[1].failureFor(host), 'private', host);
  const back = await call('quorum_browser_open', { url: `http://localhost:${devPort}/` });
  assert.equal(back.status, 200, JSON.stringify(back.body));
  assert.match(back.body.text, /dev preview/u);
  assert.equal(proxies[1].isListening(), false, '외부용 브라우저와 그 연결 필터는 닫혔습니다');
  assert.equal(proxies.length, 3);
  await new Promise(resolve => setTimeout(resolve, 1200));
  assert.equal(devProbes, 0, '전환 뒤에도 외부 페이지·새 창의 시도는 로컬 개발 서버에 닿지 않습니다');
  assert.ok(devPages >= 2);

  // 4. 필터가 이름을 찾지 못하면 그 이유가 에이전트에게 돌아갑니다.
  const down = await call('quorum_browser_open', { url: 'https://down.example.test/' });
  assert.equal(down.status, 502);
  assert.match(down.body.error, /연결 필터가 이 이름의 주소를 찾지 못했습니다/u);
  assert.equal(proxies.length, 4);

  // 5. 필터가 꺼지면 외부 연결은 직접 연결로 넘어가지 않고 실패합니다.
  const again = await call('quorum_browser_open', { url: `${pub}/data` });
  assert.equal(again.status, 200, JSON.stringify(again.body));
  await proxies[3].close();
  const before = dialed.length;
  assert.equal(await evalJson(`fetch('${pub}/data').then(() => 'ok', () => 'err')`), 'err');
  const afterClose = await call('quorum_browser_open', { url: `${pub}/data` });
  assert.notEqual(afterClose.status, 200);
  assert.equal(dialed.length, before);
  assert.equal(secretHits, 0);
  assert.ok(dialed.every(item => item.startsWith(`${PUBLIC_A}:`) || item.endsWith(`:${devPort}`)), dialed.join(','));
});
