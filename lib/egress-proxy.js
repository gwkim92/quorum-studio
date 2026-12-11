// 외부 사이트를 열 수 있는 브라우저(Chrome)가 쓰는 연결 필터 프록시입니다. 127.0.0.1의 임시 포트에서 브라우저 하나만을 위해 열립니다.
// - 이름은 프록시가 한 번만 조회하고, 그 조회 결과로 판정한 IP에 직접 연결합니다. 판정과 연결이 같은 결과를 씁니다.
// - 모드는 프록시(=브라우저 프로세스)마다 한 번 정하고 바꾸지 않습니다.
//   external: 공개 주소만 연결합니다. 조회된 주소 가운데 하나라도 루프백·사설 등이면 거절합니다.
//   local: localhost, 127.0.0.1, [::1]만 연결하고 Quorum 앱 포트와 프록시 자신의 포트는 거절합니다(이름 조회 없음).
// - HTTPS는 풀지 않고 CONNECT 터널로만 넘깁니다(WebSocket도 CONNECT로 지납니다).
// - 브라우저마다 임의의 자격(Basic)을 만들고, 자격 없는 요청은 407로 거절합니다.
// - 이름 조회에는 시간 제한을, 판정·연결 중인 요청과 전체 연결에는 상한을 두고 넘으면 거절합니다.
// - 거절·실패는 이름별로 잠시 기록해, 브라우저 서비스가 에이전트에게 이유를 알려 줄 수 있게 합니다.
import { randomBytes, timingSafeEqual } from 'node:crypto';
import { lookup as dnsLookup } from 'node:dns/promises';
import { createServer, request as httpRequest } from 'node:http';
import { connect as netConnect, isIP } from 'node:net';
import { isPrivateAddress } from './private-address.js';

const CONNECT_TIMEOUT_MS = 10000;
const LOOKUP_TIMEOUT_MS = 5000;
const LOCAL_NAMES = new Set(['localhost', '127.0.0.1', '::1']);
const MAX_PENDING = 32;
const MAX_CONNECTIONS = 256;
const FAILURE_KEEP = 64;
const HOP_HEADERS = new Set([
  'proxy-authorization', 'proxy-connection', 'connection', 'keep-alive', 'te', 'trailer', 'transfer-encoding', 'upgrade',
]);

function sameSecret(expected, given) {
  const a = Buffer.from(expected);
  const b = Buffer.from(String(given || ''));
  return a.length === b.length && timingSafeEqual(a, b);
}

// 'host:port' 또는 '[v6]:port'를 나눕니다. 형식이 틀리면 null입니다.
export function splitHostPort(value, defaultPort) {
  const text = String(value || '').trim();
  const bracket = /^\[([^\]]+)\](?::(\d{1,5}))?$/u.exec(text);
  const plain = /^([^:[\]]+)(?::(\d{1,5}))?$/u.exec(text);
  const found = bracket || plain;
  if (!found) return null;
  const port = Number(found[2] || defaultPort);
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
  const host = found[1].toLowerCase().replace(/\.$/u, '');
  if (!host) return null;
  return { host, port };
}

// 이름을 URL 규칙으로 정규화합니다(숫자 IPv4 변형·대소문자·끝 점). IPv6는 대괄호 없이 돌려줍니다. 형식이 틀리면 null입니다.
export function canonicalHost(host) {
  const text = String(host || '').replace(/^\[|\]$/gu, '');
  if (!text) return null;
  try {
    const name = new URL('http://' + (text.includes(':') ? `[${text}]` : text) + '/').hostname;
    return name.replace(/^\[|\]$/gu, '').replace(/\.$/u, '').toLowerCase() || null;
  } catch {
    return null;
  }
}

export function createEgressProxy({
  mode = 'external',
  // 로컬 모드에서 거절할 포트(Quorum 앱 포트)입니다.
  blockedPorts = () => [],
  lookup = dnsLookup,
  // 시험에서 실제로 연결할 곳을 바꿔 끼웁니다. ({ host, port }) => net.Socket
  connect = ({ host, port }) => netConnect({ host, port }),
  lookupTimeoutMs = LOOKUP_TIMEOUT_MS,
  maxPending = MAX_PENDING,
  maxConnections = MAX_CONNECTIONS,
} = {}) {
  if (mode !== 'external' && mode !== 'local') throw new Error('egress mode must be external or local');
  const username = 'quorum';
  const password = randomBytes(24).toString('base64url');
  const expected = 'Basic ' + Buffer.from(`${username}:${password}`).toString('base64');
  const sockets = new Set();
  let port = 0;
  let closed = false;
  let pending = 0;
  // 이름 → { reason, at }: 최근 거절·실패 이유입니다(private | unresolved | connect | busy | not-local | self-port).
  const failures = new Map();
  function noteFailure(host, reason) {
    if (!host) return;
    failures.delete(host);
    failures.set(host, { reason, at: Date.now() });
    if (failures.size > FAILURE_KEEP) failures.delete(failures.keys().next().value);
  }

  const authorized = req => sameSecret(expected, req.headers['proxy-authorization']);

  // 연결할 IP 목록을 정합니다. 거절이면 { error }입니다. 이름 조회는 이 함수에서 한 번만 일어납니다.
  async function resolveTarget(host, targetPort) {
    if (mode === 'local') {
      if (!LOCAL_NAMES.has(host)) return { error: 403, reason: 'not-local' };
      if ([...(blockedPorts() || []), port].includes(targetPort)) return { error: 403, reason: 'self-port' };
      return { addresses: host === 'localhost' ? ['127.0.0.1', '::1'] : [host] };
    }
    // localhost 이름은 조회하지 않고 루프백으로 봅니다.
    if (host === 'localhost' || host.endsWith('.localhost')) return { error: 403, reason: 'private' };
    let addresses;
    if (isIP(host)) addresses = [host];
    else {
      let timer;
      try {
        const found = await Promise.race([
          lookup(host, { all: true, verbatim: true }),
          new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('lookup timeout')), lookupTimeoutMs); }),
        ]);
        addresses = (Array.isArray(found) ? found : [found]).map(item => item?.address ?? item).filter(Boolean);
      } catch {
        return { error: 502, reason: 'unresolved' };
      } finally {
        clearTimeout(timer);
      }
    }
    if (!addresses.length) return { error: 502, reason: 'unresolved' };
    if (addresses.some(address => isPrivateAddress(address))) return { error: 403, reason: 'private' };
    return { addresses };
  }

  // 판정한 IP에 차례로 연결해 봅니다.
  function dial(addresses, targetPort) {
    return new Promise((resolve, reject) => {
      let index = 0;
      const tryNext = lastError => {
        if (index >= addresses.length) return reject(lastError || new Error('connect failed'));
        const host = addresses[index++];
        let socket;
        try { socket = connect({ host, port: targetPort }); } catch (error) { return tryNext(error); }
        const timer = setTimeout(() => socket.destroy(new Error('timeout')), CONNECT_TIMEOUT_MS);
        socket.once('connect', () => { clearTimeout(timer); socket.removeAllListeners('error'); resolve(socket); });
        socket.once('error', error => { clearTimeout(timer); socket.destroy(); tryNext(error); });
      };
      tryNext();
    });
  }

  // 대상을 판정하고 판정한 IP에 연결합니다. 실패면 { error, reason }입니다.
  async function open(hostPort, defaultPort) {
    const where = splitHostPort(hostPort, defaultPort);
    const host = where && canonicalHost(where.host);
    if (!host) return { error: 400, reason: 'bad-target' };
    if (pending >= maxPending) { noteFailure(host, 'busy'); return { error: 503, reason: 'busy' }; }
    pending += 1;
    try {
      const decided = await resolveTarget(host, where.port);
      if (decided.error) { noteFailure(host, decided.reason); return decided; }
      try {
        return { socket: await dial(decided.addresses, where.port), host };
      } catch {
        noteFailure(host, 'connect');
        return { error: 502, reason: 'connect' };
      }
    } finally {
      pending -= 1;
    }
  }

  function track(socket) {
    sockets.add(socket);
    socket.once('close', () => sockets.delete(socket));
    socket.on('error', () => {});
  }

  function refuseSocket(socket, status) {
    const text = { 403: 'Forbidden', 407: 'Proxy Authentication Required', 502: 'Bad Gateway', 400: 'Bad Request', 503: 'Service Unavailable' }[status] || 'Forbidden';
    const extra = status === 407 ? 'Proxy-Authenticate: Basic realm="quorum"\r\n' : '';
    socket.end(`HTTP/1.1 ${status} ${text}\r\n${extra}Content-Length: 0\r\nConnection: close\r\n\r\n`);
  }

  const server = createServer(async (req, res) => {
    if (!authorized(req)) {
      res.writeHead(407, { 'proxy-authenticate': 'Basic realm="quorum"', 'content-length': '0', connection: 'close' });
      res.end();
      return;
    }
    let target;
    try { target = new URL(req.url); } catch { target = null; }
    if (!target || target.protocol !== 'http:' || target.username || target.password) {
      res.writeHead(400, { 'content-length': '0', connection: 'close' });
      res.end();
      return;
    }
    const opened = await open(target.host, 80);
    if (opened.error) {
      res.writeHead(opened.error, { 'content-length': '0', connection: 'close' });
      res.end();
      return;
    }
    const upstreamSocket = opened.socket;
    track(upstreamSocket);
    const headers = {};
    for (const [name, value] of Object.entries(req.headers)) if (!HOP_HEADERS.has(name)) headers[name] = value;
    headers.host = target.host;
    headers.connection = 'close';
    // 이미 판정한 IP로 연결한 소켓을 그대로 씁니다(다시 조회하지 않음).
    const out = httpRequest({ createConnection: () => upstreamSocket, method: req.method, path: target.pathname + target.search, headers }, upstream => {
      const back = {};
      for (const [name, value] of Object.entries(upstream.headers)) if (!HOP_HEADERS.has(name)) back[name] = value;
      res.writeHead(upstream.statusCode || 502, back);
      upstream.pipe(res);
    });
    out.on('error', () => {
      noteFailure(opened.host, 'connect');
      if (!res.headersSent) res.writeHead(502, { 'content-length': '0', connection: 'close' });
      res.end();
    });
    req.pipe(out);
  });

  server.on('connect', async (req, socket, head) => {
    track(socket);
    if (!authorized(req)) return refuseSocket(socket, 407);
    const opened = await open(req.url, 443);
    if (opened.error) return refuseSocket(socket, opened.error);
    const upstream = opened.socket;
    track(upstream);
    if (socket.destroyed) { upstream.destroy(); return; }
    socket.write('HTTP/1.1 200 Connection Established\r\n\r\n');
    if (head?.length) upstream.write(head);
    upstream.pipe(socket);
    socket.pipe(upstream);
    upstream.once('close', () => socket.destroy());
    socket.once('close', () => upstream.destroy());
  });

  // 일반 HTTP 요청의 Upgrade는 받지 않습니다(브라우저는 WebSocket을 CONNECT로 보냅니다).
  server.on('upgrade', (req, socket) => { track(socket); refuseSocket(socket, authorized(req) ? 403 : 407); });
  server.on('connection', track);
  server.maxConnections = maxConnections;
  server.on('clientError', (error, socket) => { try { socket.destroy(); } catch {} });

  async function start() {
    await new Promise((resolve, reject) => {
      server.once('error', reject);
      server.listen(0, '127.0.0.1', () => { server.off('error', reject); resolve(); });
    });
    port = server.address().port;
    return { port, username, password, url: `http://127.0.0.1:${port}` };
  }

  async function close() {
    if (closed) return;
    closed = true;
    for (const socket of sockets) socket.destroy();
    await new Promise(resolve => server.close(() => resolve()));
  }

  // since(ms) 이후 이 이름에 남은 거절·실패 이유입니다. 없으면 ''입니다.
  function failureFor(host, since = 0) {
    const entry = failures.get(canonicalHost(host) || '');
    return entry && entry.at >= since ? entry.reason : '';
  }

  return {
    start,
    close,
    failureFor,
    get port() { return port; },
    username,
    password,
    isListening: () => server.listening,
    // 시험용: 이 자격으로 붙을 Proxy-Authorization 헤더 값입니다.
    authHeader: () => expected,
  };
}
