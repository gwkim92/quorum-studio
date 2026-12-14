// 이 Mac의 Quorum 화면(브라우저·설치한 앱)과 그 밖의 로컬 프로세스를 구분하는 인증입니다.
// - 쓰기·읽기 요청은 x-quorum-auth 헤더의 기기 토큰으로, 헤더를 붙일 수 없는 GET(EventSource, 이미지, 내려받기)은
//   주소의 qa= 읽기 표를 받습니다. 쿠키를 쓰지 않는 까닭: 쿠키는 포트를 가리지 않아 미리보기 iframe에 띄운 다른 로컬 서버에도 실립니다.
// - 서버는 토큰의 SHA-256만 저장하고, 저장 폴더는 데이터 폴더가 아니라 작업 폴더 샌드박스가 읽거나 쓸 수 없는 사용자 폴더에 둡니다.
// - 처음 연결은 맥 화면(대화상자)에 띄운 1회용 코드를 화면에 입력해서 합니다. 대화상자에 띄운 코드는 메모리에만 둡니다.
// - 대화상자를 띄우지 못하면 사용자가 터미널에서 `quorum connect-code`를 직접 실행해 코드를 받습니다. 그 코드는 느린 해시(scrypt)로만 남깁니다.
// - 터미널 도구용 토큰은 `quorum local-token`을 실행할 때만 만들고, 보호 폴더에는 해시만 둡니다. 보호 폴더에 비밀 값을 그대로 두지 않습니다.
import { execFileSync, spawn as nodeSpawn } from 'node:child_process';
import { createHash, randomBytes, randomUUID, scrypt as scryptCb, timingSafeEqual } from 'node:crypto';
import { chmodSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { promisify } from 'node:util';

const CODE_TTL_MS = 10 * 60 * 1000;
const CODE_REUSE_MS = 30 * 1000;
const CODE_ATTEMPTS = 5;
const MAX_DEVICES = 40;
const CLI_TOKEN_TTL_MS = 24 * 60 * 60 * 1000;
const MAX_CLI_TOKENS = 5;
// 대화상자가 이 시간 안에 오류로 끝나지 않으면 화면에 떴다고 봅니다.
const DIALOG_SETTLE_MS = 700;
const SCRYPT = { N: 2 ** 14, r: 8, p: 1, maxmem: 64 * 1024 * 1024 };
const scrypt = promisify(scryptCb);
const CODE_ALPHABET = 'ABCDEFGHJKMNPQRSTVWXYZ23456789';
const TOKEN_PATTERN = /^qa1\.([a-f0-9-]{36})\.([A-Za-z0-9_-]{43})$/u;
const TICKET_PATTERN = /^qt1\.([a-f0-9-]{36})\.([A-Za-z0-9_-]{43})$/u;

export const LOCAL_AUTH_HEADER = 'x-quorum-auth';
export const LOCAL_TICKET_PARAM = 'qa';

const sha256Hex = value => createHash('sha256').update(String(value)).digest('hex');

function sameHex(a, b) {
  if (typeof a !== 'string' || typeof b !== 'string' || a.length !== b.length) return false;
  return timingSafeEqual(Buffer.from(a, 'hex'), Buffer.from(b, 'hex'));
}

function writePrivate(filePath, text) {
  const tmp = `${filePath}.${process.pid}.${randomBytes(4).toString('hex')}.tmp`;
  writeFileSync(tmp, text, { mode: 0o600 });
  chmodSync(tmp, 0o600);
  renameSync(tmp, filePath);
}

// 저장 위치의 기본값입니다. macOS는 ~/Library/Application Support, 그 밖은 XDG 상태 폴더를 씁니다.
// Codex 일반 샌드박스(hablyu_local)는 최소 읽기 + 작업 폴더만 허용하므로 이 폴더를 읽거나 쓸 수 없습니다.
export function defaultLocalAuthBase({ env = process.env, platform = process.platform, home = homedir() } = {}) {
  if (env.QUORUM_AUTH_DIR) return resolve(env.QUORUM_AUTH_DIR);
  if (platform === 'darwin') return join(home, 'Library', 'Application Support', 'Quorum Studio');
  return join(env.XDG_STATE_HOME ? resolve(env.XDG_STATE_HOME) : join(home, '.local', 'state'), 'quorum-studio');
}

// 데이터 폴더마다 따로 둡니다. 미리보기(임시 데이터 폴더)와 라이브가 같은 기기 목록·승인을 나누지 않습니다.
export function localAuthPaths({ dataDir, baseDir } = {}) {
  const base = resolve(baseDir || defaultLocalAuthBase());
  const scope = sha256Hex(resolve(String(dataDir || ''))).slice(0, 16);
  const dir = join(base, 'instances', scope);
  return {
    base,
    dir,
    stateFile: join(dir, 'local-auth.json'),
    // 터미널 명령이 만든 토큰·코드의 해시입니다. 서버는 다시 시작하지 않고 이 파일을 읽어 확인합니다.
    cliDevicesFile: join(dir, 'cli-devices.json'),
    terminalCodeFile: join(dir, 'terminal-code.json'),
    pidFile: join(dir, 'server.pid'),
    // 예전 버전이 비밀 값을 그대로 두던 파일입니다. 서버가 시작할 때 지웁니다.
    legacyFiles: [join(dir, 'cli-token'), join(dir, 'connect-code.txt')],
    projectMcpFile: join(dir, 'project-mcp-approvals.json'),
  };
}

export function ensurePrivateDir(dir) {
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  try { chmodSync(dir, 0o700); } catch {}
}

export function formatConnectCode(code) {
  return `${code.slice(0, 4)}-${code.slice(4)}`;
}

export function normalizeConnectCode(value) {
  return String(value || '').toUpperCase().replace(/[^A-Z0-9]/gu, '').slice(0, 16);
}

function newConnectCode() {
  const bytes = randomBytes(8);
  let code = '';
  for (const byte of bytes) code += CODE_ALPHABET[byte % CODE_ALPHABET.length];
  return code;
}

function cleanLabel(value, fallback) {
  const text = String(value || '').replace(/[\u0000-\u001f\u007f]/gu, ' ').replace(/\s+/gu, ' ').trim().slice(0, 60);
  return text || fallback;
}

// 맥 화면에 코드를 띄웁니다. 스크립트는 표준 입력으로 넘겨서 코드가 프로세스 인자(ps)에 드러나지 않게 합니다.
export function macCodePresenter({ spawn = nodeSpawn, platform = process.platform, env = process.env, settleMs = DIALOG_SETTLE_MS } = {}) {
  if (platform !== 'darwin' || env.QUORUM_LOCAL_AUTH_DIALOG === '0') return null;
  return ({ code, minutes }) => {
    const shown = formatConnectCode(code);
    const message = `Quorum 화면 연결 코드\\n\\n${shown}\\n\\nQuorum 창에 이 코드를 입력하세요. ${minutes}분 뒤 만료됩니다.\\n직접 요청하지 않았다면 이 창을 닫으세요.`;
    const script = `display dialog "${message}" with title "Quorum Studio" buttons {"닫기"} default button 1 with icon caution giving up after ${minutes * 60}\n`;
    let child;
    try {
      child = spawn('osascript', ['-'], { stdio: ['pipe', 'ignore', 'ignore'] });
    } catch {
      return Promise.resolve(null);
    }
    const handle = { close: () => { try { child.kill('SIGTERM'); } catch {} } };
    // 실행만 되고 곧바로 오류로 끝나면(화면 세션 없음, 권한 거부 등) 띄우지 못한 것으로 봅니다.
    return new Promise(resolveShown => {
      let settled = false;
      const settle = value => { if (!settled) { settled = true; clearTimeout(timer); resolveShown(value); } };
      const timer = setTimeout(() => settle(handle), settleMs);
      child.on('error', () => settle(null));
      child.on('exit', code => settle(code === 0 ? handle : null));
      child.stdin.on('error', () => {});
      child.stdin.end(script);
    });
  };
}

function readJson(filePath) {
  try { return JSON.parse(readFileSync(filePath, 'utf8')); } catch { return null; }
}

async function codeHash(code, salt) {
  return (await scrypt(code, Buffer.from(salt, 'hex'), 32, SCRYPT)).toString('hex');
}

export function openLocalAuth({ dataDir, baseDir, authPolicy, env = process.env, presenter = macCodePresenter({ env }), now = () => Date.now(), terminalCommand = '', pid = process.pid } = {}) {
  const paths = localAuthPaths({ dataDir, baseDir });
  ensurePrivateDir(paths.dir);
  let state = { version: 1, devices: [] };
  const parsed = readJson(paths.stateFile);
  if (Array.isArray(parsed?.devices)) state = { version: 1, devices: parsed.devices.filter(item => item && typeof item.id === 'string') };
  // 테스트·자동화가 미리 정한 토큰입니다(32자 이상). 라이브 서비스는 이 값을 두지 않습니다.
  const envToken = typeof env.QUORUM_LOCAL_TOKEN === 'string' && env.QUORUM_LOCAL_TOKEN.length >= 32 ? env.QUORUM_LOCAL_TOKEN : '';
  let pending = null;
  let presented = null;
  let inflight = null;
  // 터미널 코드 시도 횟수입니다. 해시 계산(비동기) 전에 동기로 올려서, 동시에 보낸 요청이 같은 횟수를 읽고 한도를 넘지 못하게 합니다.
  const terminalAttempts = new Map();

  const save = () => writePrivate(paths.stateFile, JSON.stringify(state, null, 2));

  // 예전 버전이 남긴 터미널 토큰·코드 파일과 그 토큰을 지웁니다. 터미널 도구는 `quorum local-token`으로 새 토큰을 받습니다.
  for (const file of paths.legacyFiles) { try { rmSync(file, { force: true }); } catch {} }
  if (state.devices.some(item => item.kind === 'cli')) {
    state.devices = state.devices.filter(item => item.kind !== 'cli');
    save();
  }
  // 터미널 명령이 이 서버가 띄운 프로세스 안에서 실행되는지 알아보는 데 씁니다.
  try { writePrivate(paths.pidFile, `${pid}\n`); } catch {}

  function addDevice({ kind, label }) {
    const id = randomUUID();
    const secret = randomBytes(32).toString('base64url');
    const ticketSecret = randomBytes(32).toString('base64url');
    const device = {
      id,
      kind,
      label,
      createdAt: new Date(now()).toISOString(),
      tokenHash: sha256Hex(secret),
      ticketHash: sha256Hex(ticketSecret),
    };
    state.devices = [...state.devices, device].slice(-MAX_DEVICES);
    save();
    return { device, token: `qa1.${id}.${secret}`, ticket: `qt1.${id}.${ticketSecret}` };
  }

  // 터미널 명령이 만든 토큰입니다. 요청마다 파일을 다시 읽으므로 서버를 다시 시작하지 않아도 새 토큰이 통합니다.
  function cliDevice(id) {
    const tokens = readJson(paths.cliDevicesFile)?.tokens;
    if (!Array.isArray(tokens)) return null;
    const item = tokens.find(entry => entry?.id === id);
    if (!item || typeof item.tokenHash !== 'string' || !(Date.parse(item.expiresAt) > now())) return null;
    return { id: item.id, kind: 'cli', label: '터미널 도구', createdAt: item.createdAt, tokenHash: item.tokenHash };
  }

  // Only consult the terminal file for an unknown header ID. Never cache
  // terminal credentials: an external CLI can mint or evict one at any time.
  function nativeAccess(method, header, ticket) {
    header = typeof header === 'string' ? header : '';
    ticket = typeof ticket === 'string' ? ticket : '';
    const id = TOKEN_PATTERN.exec(header)?.[1];
    const ticketId = method === 'GET' && TICKET_PATTERN.exec(ticket)?.[1];
    const candidates = state.devices.filter(d => d.id === id || d.id === ticketId);
    const candidate = id && !candidates.some(d => d.id === id)
      ? readJson(paths.cliDevicesFile)?.tokens : null;
    const cli = Array.isArray(candidate) ? candidate.find(d => d?.id === id) : null;
    const result = authPolicy({
      op: 'authorize', kind: 'local', now: now(), method, header, ticket, env: envToken,
      devices: candidates.map(({ id, tokenHash, ticketHash }) => ({ id, tokenHash, ticketHash })),
      cli: cli && { id, tokenHash: cli.tokenHash, expires: Date.parse(cli.expiresAt) },
    });
    if (!result) return null;
    let device;
    if (result.source === 'browser') device = state.devices.find(d => d.id === result.id);
    if (result.source === 'env') device = { id: 'env', kind: 'env', label: '환경 변수' };
    if (result.source === 'cli' && cli && result.id === id) {
      device = { id, kind: 'cli', label: '터미널 도구', createdAt: cli.createdAt, tokenHash: cli.tokenHash };
    }
    return device ? { device, readOnly: result.readOnly } : null;
  }

  function verifyToken(value) {
    if (authPolicy) return nativeAccess('POST', value, '')?.device || null;
    if (typeof value !== 'string' || !value) return null;
    if (envToken && value.length === envToken.length && timingSafeEqual(Buffer.from(value), Buffer.from(envToken))) {
      return { id: 'env', kind: 'env', label: '환경 변수' };
    }
    const match = TOKEN_PATTERN.exec(value);
    if (!match) return null;
    const device = state.devices.find(item => item.id === match[1]) || cliDevice(match[1]);
    return device && sameHex(device.tokenHash, sha256Hex(match[2])) ? device : null;
  }

  function verifyTicket(value) {
    if (authPolicy) return nativeAccess('GET', '', value)?.device || null;
    if (typeof value !== 'string' || !value) return null;
    if (envToken && value.length === envToken.length && timingSafeEqual(Buffer.from(value), Buffer.from(envToken))) {
      return { id: 'env', kind: 'env', label: '환경 변수' };
    }
    const match = TICKET_PATTERN.exec(value);
    if (!match) return null;
    const device = state.devices.find(item => item.id === match[1]);
    return device && device.ticketHash && sameHex(device.ticketHash, sha256Hex(match[2])) ? device : null;
  }

  // 헤더 토큰은 모든 요청을, 읽기 표는 GET만 엽니다.
  function authorize(req, url) {
    const header = req?.headers?.[LOCAL_AUTH_HEADER];
    const token = Array.isArray(header) ? header[0] : header;
    if (authPolicy) return nativeAccess(req?.method, token, url?.searchParams?.get(LOCAL_TICKET_PARAM));
    const byHeader = verifyToken(token);
    if (byHeader) return { device: byHeader, readOnly: false };
    if (req?.method === 'GET') {
      const byTicket = verifyTicket(url?.searchParams?.get(LOCAL_TICKET_PARAM) || '');
      if (byTicket) return { device: byTicket, readOnly: true };
    }
    return null;
  }

  function clearPending() {
    authPolicy?.({ op: 'dismiss', now: now() });
    presented?.close?.();
    presented = null;
    pending = null;
  }

  function liveCode() {
    if (pending && pending.expiresAt <= now()) clearPending();
    return pending;
  }

  function terminalCode() {
    const saved = readJson(paths.terminalCodeFile);
    if (!saved || typeof saved.hash !== 'string' || typeof saved.salt !== 'string') return null;
    if (!(Date.parse(saved.expiresAt) > now()) || Number(saved.attempts || 0) >= CODE_ATTEMPTS) {
      try { rmSync(paths.terminalCodeFile, { force: true }); } catch {}
      return null;
    }
    return saved;
  }

  // 맥 화면에 코드를 띄웁니다. 대화상자가 실제로 떴을 때만 코드를 메모리에 두고, 파일에는 쓰지 않습니다.
  // 띄우지 못하면 코드를 만들지 않고, 사용자가 터미널에서 직접 실행할 명령만 알려 줍니다.
  async function requestCode() {
    const current = liveCode();
    if (current && now() - current.createdAt < CODE_REUSE_MS) {
      return { expiresAt: new Date(current.expiresAt).toISOString(), dialog: true, command: terminalCommand };
    }
    if (inflight) return inflight;
    inflight = (async () => {
      clearPending();
      const code = newConnectCode();
      const shown = presenter ? await Promise.resolve(presenter({ code, minutes: Math.round(CODE_TTL_MS / 60000) })).catch(() => null) : null;
      if (!shown) return { dialog: false, command: terminalCommand };
      presented = shown;
      const createdAt = now();
      pending = authPolicy
        ? { createdAt, expiresAt: authPolicy({ op: 'dialog', code, now: createdAt }).expiresAt }
        : { code, createdAt, expiresAt: createdAt + CODE_TTL_MS, attempts: 0 };
      return { expiresAt: new Date(pending.expiresAt).toISOString(), dialog: true, command: terminalCommand };
    })();
    try { return await inflight; } finally { inflight = null; }
  }

  function sameCode(expectedCode, code) {
    const expected = Buffer.from(expectedCode);
    const given = Buffer.from(code.padEnd(expectedCode.length, '_').slice(0, expectedCode.length));
    return code.length === expectedCode.length && timingSafeEqual(expected, given);
  }

  // 대화상자 코드와 터미널 코드 가운데 맞는 것으로 연결합니다. 틀릴 때마다 두 코드 모두 시도 횟수가 늘고, 다섯 번이면 버립니다.
  async function redeemCode(input, { label } = {}) {
    const current = liveCode();
    const saved = terminalCode();
    const code = normalizeConnectCode(input);
    if ((!current && !saved) || !code) return null;
    let ok = false;
    if (current && authPolicy) {
      const status = authPolicy({ op: 'check', code, now: now() });
      ok = status === 'ok';
      if (status !== 'retry') clearPending();
    } else if (current) {
      ok = sameCode(current.code, code);
      if (ok) clearPending();
      else if ((current.attempts += 1) >= CODE_ATTEMPTS) clearPending();
    }
    if (!ok && saved) {
      const used = Math.max(terminalAttempts.get(saved.salt) || 0, Number(saved.attempts || 0)) + 1;
      terminalAttempts.set(saved.salt, used);
      if (used > CODE_ATTEMPTS) {
        try { rmSync(paths.terminalCodeFile, { force: true }); } catch {}
        return null;
      }
      try { writePrivate(paths.terminalCodeFile, JSON.stringify({ ...saved, attempts: used })); } catch {}
      const hash = await codeHash(code, saved.salt).catch(() => '');
      // 해시를 계산하는 동안 다른 요청이 코드를 쓰거나 버렸으면 이 요청도 실패입니다.
      const still = readJson(paths.terminalCodeFile);
      if (still?.salt === saved.salt && sameHex(hash, saved.hash)) {
        ok = true;
        try { rmSync(paths.terminalCodeFile, { force: true }); } catch {}
      } else if (used >= CODE_ATTEMPTS) {
        try { rmSync(paths.terminalCodeFile, { force: true }); } catch {}
      }
    }
    if (!ok) return null;
    const created = addDevice({ kind: 'browser', label: cleanLabel(label, '이 Mac의 브라우저') });
    return { token: created.token, ticket: created.ticket, device: publicDevice(created.device) };
  }

  function publicDevice(device) {
    return { id: device.id, kind: device.kind, label: device.label, createdAt: device.createdAt };
  }

  function close() {
    clearPending();
    try { if (readFileSync(paths.pidFile, 'utf8').trim() === String(pid)) rmSync(paths.pidFile, { force: true }); } catch {}
  }

  return {
    paths,
    authorize,
    verifyToken,
    verifyTicket,
    requestCode,
    redeemCode,
    pendingCode: () => Boolean(liveCode() || terminalCode()),
    devices: () => state.devices.map(publicDevice),
    close,
  };
}

// 터미널 명령이 Quorum 서버가 띄운 프로세스(에이전트 턴, 명령 실행 도구) 안에서 실행되었는지 봅니다.
// 조상 프로세스 가운데 이 보호 폴더에 기록된 서버 pid가 있으면 거절합니다. 조상을 알 수 없으면 거절합니다.
// 같은 사용자 권한으로 부모를 끊고 따로 실행한 프로세스까지 가려내지는 못합니다.
export function startedByQuorum({ baseDir, pid = process.pid, listProcesses } = {}) {
  const base = resolve(baseDir || defaultLocalAuthBase());
  const serverPids = new Set();
  try {
    for (const scope of readdirSync(join(base, 'instances'))) {
      const value = Number.parseInt(readFileSync(join(base, 'instances', scope, 'server.pid'), 'utf8'), 10);
      if (Number.isInteger(value) && value > 1) serverPids.add(value);
    }
  } catch {}
  let table;
  try {
    const text = listProcesses ? listProcesses() : execFileSync('ps', ['-A', '-o', 'pid=,ppid='], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
    table = new Map(String(text).split('\n').map(line => line.trim().split(/\s+/u).map(Number)).filter(([a, b]) => Number.isInteger(a) && Number.isInteger(b)));
  } catch {
    return { refused: true, reason: 'unknown' };
  }
  if (!table.has(pid)) return { refused: true, reason: 'unknown' };
  const seen = new Set();
  for (let current = table.get(pid); current && current > 1 && !seen.has(current); current = table.get(current)) {
    if (serverPids.has(current)) return { refused: true, reason: 'quorum' };
    seen.add(current);
  }
  return { refused: false };
}

// 터미널 도구용 토큰을 새로 만듭니다(`quorum local-token`). 보호 폴더에는 해시만 두고, 토큰은 실행한 사람에게만 보여 줍니다.
// 최근 다섯 개까지 24시간 동안 통합니다.
export function mintCliToken({ dataDir, baseDir, now = Date.now() } = {}) {
  const paths = localAuthPaths({ dataDir, baseDir });
  ensurePrivateDir(paths.dir);
  const id = randomUUID();
  const secret = randomBytes(32).toString('base64url');
  const saved = readJson(paths.cliDevicesFile);
  const kept = (Array.isArray(saved?.tokens) ? saved.tokens : []).filter(item => item && Date.parse(item.expiresAt) > now);
  const entry = { id, tokenHash: sha256Hex(secret), createdAt: new Date(now).toISOString(), expiresAt: new Date(now + CLI_TOKEN_TTL_MS).toISOString() };
  writePrivate(paths.cliDevicesFile, JSON.stringify({ version: 1, tokens: [...kept, entry].slice(-MAX_CLI_TOKENS) }, null, 2));
  return `qa1.${id}.${secret}`;
}

// 대화상자를 띄우지 못했을 때 쓰는 연결 코드를 만듭니다(`quorum connect-code`). 보호 폴더에는 느린 해시만 둡니다.
export async function mintTerminalCode({ dataDir, baseDir, now = Date.now() } = {}) {
  const paths = localAuthPaths({ dataDir, baseDir });
  ensurePrivateDir(paths.dir);
  const code = newConnectCode();
  const salt = randomBytes(16).toString('hex');
  const expiresAt = new Date(now + CODE_TTL_MS).toISOString();
  writePrivate(paths.terminalCodeFile, JSON.stringify({ hash: await codeHash(code, salt), salt, createdAt: new Date(now).toISOString(), expiresAt, attempts: 0 }));
  return { code: formatConnectCode(code), expiresAt, minutes: Math.round(CODE_TTL_MS / 60000) };
}

// 화면에 보여 줄 터미널 명령입니다. 기본 위치가 아닌 데이터·보호 폴더를 쓰면 그 값을 앞에 붙입니다.
export function connectCodeCommand({ cliPath, dataDir, defaultDataDir, authDir }) {
  const quote = value => `"${String(value).replace(/(["\\$`])/gu, '\\$1')}"`;
  return [
    ...(dataDir && resolve(dataDir) !== resolve(defaultDataDir || '') ? [`QUORUM_DATA_DIR=${quote(resolve(dataDir))}`] : []),
    ...(authDir ? [`QUORUM_AUTH_DIR=${quote(resolve(authDir))}`] : []),
    'node', quote(cliPath), 'connect-code',
  ].join(' ');
}
