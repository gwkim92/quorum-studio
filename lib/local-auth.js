// 이 Mac의 Quorum 화면(브라우저·설치한 앱)과 그 밖의 로컬 프로세스를 구분하는 인증입니다.
// - 쓰기·읽기 요청은 x-quorum-auth 헤더의 기기 토큰으로, 헤더를 붙일 수 없는 GET(EventSource, 이미지, 내려받기)은
//   주소의 qa= 읽기 표를 받습니다. 쿠키를 쓰지 않는 까닭: 쿠키는 포트를 가리지 않아 미리보기 iframe에 띄운 다른 로컬 서버에도 실립니다.
// - 서버는 토큰의 SHA-256만 저장하고, 저장 폴더는 데이터 폴더가 아니라 작업 폴더 샌드박스가 읽거나 쓸 수 없는 사용자 폴더에 둡니다.
// - 처음 연결은 맥 화면(대화상자)에 띄운 1회용 코드를 화면에 입력해서 합니다. HTTP만 보낼 수 있는 프로세스는 이 코드를 볼 수 없습니다.
import { spawn as nodeSpawn } from 'node:child_process';
import { createHash, randomBytes, randomUUID, timingSafeEqual } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

const CODE_TTL_MS = 10 * 60 * 1000;
const CODE_REUSE_MS = 30 * 1000;
const CODE_ATTEMPTS = 5;
const MAX_DEVICES = 40;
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
    cliTokenFile: join(dir, 'cli-token'),
    codeFile: join(dir, 'connect-code.txt'),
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
export function macCodePresenter({ spawn = nodeSpawn, platform = process.platform, env = process.env } = {}) {
  if (platform !== 'darwin' || env.QUORUM_LOCAL_AUTH_DIALOG === '0') return null;
  return ({ code, minutes }) => {
    const shown = formatConnectCode(code);
    const message = `Quorum 화면 연결 코드\\n\\n${shown}\\n\\nQuorum 창에 이 코드를 입력하세요. ${minutes}분 뒤 만료됩니다.\\n직접 요청하지 않았다면 이 창을 닫으세요.`;
    const script = `display dialog "${message}" with title "Quorum Studio" buttons {"닫기"} default button 1 with icon caution giving up after ${minutes * 60}\n`;
    try {
      const child = spawn('osascript', ['-'], { stdio: ['pipe', 'ignore', 'ignore'] });
      child.on('error', () => {});
      child.stdin.on('error', () => {});
      child.stdin.end(script);
      return { close: () => { try { child.kill('SIGTERM'); } catch {} } };
    } catch {
      return null;
    }
  };
}

export function openLocalAuth({ dataDir, baseDir, env = process.env, presenter = macCodePresenter({ env }), now = () => Date.now() } = {}) {
  const paths = localAuthPaths({ dataDir, baseDir });
  ensurePrivateDir(paths.dir);
  let state = { version: 1, devices: [] };
  try {
    const parsed = JSON.parse(readFileSync(paths.stateFile, 'utf8'));
    if (Array.isArray(parsed?.devices)) state = { version: 1, devices: parsed.devices.filter(item => item && typeof item.id === 'string') };
  } catch {}
  // 테스트·자동화가 미리 정한 토큰입니다(32자 이상). 라이브 서비스는 이 값을 두지 않습니다.
  const envToken = typeof env.QUORUM_LOCAL_TOKEN === 'string' && env.QUORUM_LOCAL_TOKEN.length >= 32 ? env.QUORUM_LOCAL_TOKEN : '';
  let pending = null;
  let presented = null;

  const save = () => writePrivate(paths.stateFile, JSON.stringify(state, null, 2));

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
    const kept = state.devices.filter(item => item.kind !== 'cli' || kind !== 'cli');
    state.devices = [...kept, device].slice(-MAX_DEVICES);
    save();
    return { device, token: `qa1.${id}.${secret}`, ticket: `qt1.${id}.${ticketSecret}` };
  }

  // 터미널 도구(smoke, 운영 확인)용 토큰입니다. 같은 보호 폴더에 0600으로 둡니다.
  function cliToken() {
    try {
      const saved = readFileSync(paths.cliTokenFile, 'utf8').trim();
      const match = TOKEN_PATTERN.exec(saved);
      const device = match && state.devices.find(item => item.id === match[1] && item.kind === 'cli');
      if (device && sameHex(device.tokenHash, sha256Hex(match[2]))) return saved;
    } catch {}
    const created = addDevice({ kind: 'cli', label: '터미널 도구' });
    writePrivate(paths.cliTokenFile, created.token + '\n');
    return created.token;
  }
  cliToken();

  function verifyToken(value) {
    if (typeof value !== 'string' || !value) return null;
    if (envToken && value.length === envToken.length && timingSafeEqual(Buffer.from(value), Buffer.from(envToken))) {
      return { id: 'env', kind: 'env', label: '환경 변수' };
    }
    const match = TOKEN_PATTERN.exec(value);
    if (!match) return null;
    const device = state.devices.find(item => item.id === match[1]);
    return device && sameHex(device.tokenHash, sha256Hex(match[2])) ? device : null;
  }

  function verifyTicket(value) {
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
    const byHeader = verifyToken(Array.isArray(header) ? header[0] : header);
    if (byHeader) return { device: byHeader, readOnly: false };
    if (req?.method === 'GET') {
      const byTicket = verifyTicket(url?.searchParams?.get(LOCAL_TICKET_PARAM) || '');
      if (byTicket) return { device: byTicket, readOnly: true };
    }
    return null;
  }

  function clearPending() {
    presented?.close?.();
    presented = null;
    pending = null;
    try { rmSync(paths.codeFile, { force: true }); } catch {}
  }

  function liveCode() {
    if (pending && pending.expiresAt <= now()) clearPending();
    return pending;
  }

  // 코드를 새로 만들어 맥 화면에 띄웁니다. 30초 안에 다시 누르면 같은 코드를 그대로 둡니다(대화상자를 겹쳐 띄우지 않음).
  function requestCode() {
    const current = liveCode();
    if (current && now() - current.createdAt < CODE_REUSE_MS) {
      return { expiresAt: new Date(current.expiresAt).toISOString(), dialog: current.dialog, codeFile: paths.codeFile };
    }
    clearPending();
    const code = newConnectCode();
    pending = { code, createdAt: now(), expiresAt: now() + CODE_TTL_MS, attempts: 0, dialog: false };
    writePrivate(paths.codeFile, `${formatConnectCode(code)}\n`);
    if (presenter) {
      presented = presenter({ code, minutes: Math.round(CODE_TTL_MS / 60000) }) || null;
      pending.dialog = Boolean(presented);
    }
    return { expiresAt: new Date(pending.expiresAt).toISOString(), dialog: pending.dialog, codeFile: paths.codeFile };
  }

  function redeemCode(input, { label } = {}) {
    const current = liveCode();
    const code = normalizeConnectCode(input);
    if (!current || !code) return null;
    current.attempts += 1;
    const expected = Buffer.from(current.code);
    const given = Buffer.from(code.padEnd(current.code.length, '_').slice(0, current.code.length));
    const ok = code.length === current.code.length && timingSafeEqual(expected, given);
    if (!ok) {
      if (current.attempts >= CODE_ATTEMPTS) clearPending();
      return null;
    }
    clearPending();
    const created = addDevice({ kind: 'browser', label: cleanLabel(label, '이 Mac의 브라우저') });
    return { token: created.token, ticket: created.ticket, device: publicDevice(created.device) };
  }

  function publicDevice(device) {
    return { id: device.id, kind: device.kind, label: device.label, createdAt: device.createdAt };
  }

  return {
    paths,
    authorize,
    verifyToken,
    verifyTicket,
    requestCode,
    redeemCode,
    cliToken,
    pendingCode: () => Boolean(liveCode()),
    devices: () => state.devices.map(publicDevice),
    close: clearPending,
  };
}

// 터미널 도구가 서버와 같은 규칙으로 토큰 파일을 찾습니다(파일은 서버가 처음 시작할 때 만듭니다).
export function readCliToken({ dataDir, baseDir } = {}) {
  const { cliTokenFile } = localAuthPaths({ dataDir, baseDir });
  if (!existsSync(cliTokenFile)) return '';
  try { return readFileSync(cliTokenFile, 'utf8').trim(); } catch { return ''; }
}
