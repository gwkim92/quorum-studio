// 영구 리모트 접속(Tailscale / ngrok / cloudflared / Custom HTTPS), 1회용 QR 페어링, 180일 롤링 기기 인증 및 맥 잠자기 방지 관리 모듈입니다.
import { execFile as nodeExecFile, spawn as nodeSpawn } from 'node:child_process';
import { createHash, randomBytes, randomUUID, timingSafeEqual } from 'node:crypto';
import { Resolver } from 'node:dns/promises';
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import https from 'node:https';
import { join } from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(nodeExecFile);
const DEVICE_TTL_MS = 180 * 24 * 60 * 60 * 1000;
const DEVICE_MAX_AGE_SEC = 180 * 24 * 60 * 60;
const ROLLING_REFRESH_MS = 24 * 60 * 60 * 1000;
const PAIRING_TTL_MS = 10 * 60 * 1000;
const MAX_PAIRING_CODES = 20;
const PROVIDERS = new Set(['tailscale', 'ngrok', 'cloudflared', 'custom']);
const COOKIE_NAME = 'quorum_device';

const errorWith = (status, message) => Object.assign(new Error(message), { status });
export const PROXY_CHECK_PATH = '/.well-known/quorum-proxy-check/';
const PROXY_CHECK_MS = 6000;
const proxyHeaderGuide = '프록시가 원래 주소와 전달 헤더를 넘기지 않아 리모트를 켜지 않았습니다. 프록시 설정에서 원래 주소(Host 또는 X-Forwarded-Host)와 X-Forwarded-For 헤더를 넘기도록 한 뒤 다시 켜세요.';
const sha256Hex = value => createHash('sha256').update(String(value || '')).digest('hex');

export function normalizeHost(hostHeader) {
  const raw = String(hostHeader || '').split(',')[0].trim().toLowerCase();
  if (!raw) return '';
  if (raw.startsWith('[')) {
    const end = raw.indexOf(']');
    if (end === -1) return raw;
    const rest = raw.slice(end + 1);
    return rest === ':80' || rest === ':443' ? raw.slice(0, end + 1) : raw;
  }
  return raw.replace(/:(?:80|443)$/u, '');
}

export function parseUserAgentName(ua = '') {
  const s = String(ua || '');
  let device = '브라우저';
  if (/iPhone/i.test(s)) device = 'iPhone';
  else if (/iPad/i.test(s)) device = 'iPad';
  else if (/Android/i.test(s)) device = 'Android';
  else if (/Macintosh|Mac OS X/i.test(s)) device = 'Mac';
  else if (/Windows/i.test(s)) device = 'Windows';
  else if (/Linux/i.test(s)) device = 'Linux';

  let browser = '';
  if (/CriOS|Chrome/i.test(s) && !/Edg/i.test(s)) browser = 'Chrome';
  else if (/FxiOS|Firefox/i.test(s)) browser = 'Firefox';
  else if (/EdgiOS|Edg/i.test(s)) browser = 'Edge';
  else if (/Safari/i.test(s)) browser = 'Safari';

  return browser ? `${device} · ${browser}` : device;
}

function parseCookies(header) {
  const map = new Map();
  for (const part of String(header || '').split(';')) {
    const idx = part.indexOf('=');
    if (idx <= 0) continue;
    const key = part.slice(0, idx).trim();
    const val = part.slice(idx + 1).trim();
    if (key) map.set(key, val);
  }
  return map;
}

function writeJsonAtomic(filePath, data) {
  const part = `${filePath}.part`;
  writeFileSync(part, JSON.stringify(data, null, 2) + '\n', { mode: 0o600 });
  renameSync(part, filePath);
}

function validateHttpsUrl(raw) {
  const text = String(raw || '').trim();
  if (!text) return null;
  const candidate = /^https?:\/\//i.test(text) ? text : `https://${text}`;
  let parsed;
  try {
    parsed = new URL(candidate);
  } catch {
    return null;
  }
  if (parsed.protocol !== 'https:' || !parsed.hostname) return null;
  return {
    origin: parsed.origin.toLowerCase(),
    host: normalizeHost(parsed.host),
  };
}

export function createRemoteAccess({
  dataDir, authPolicy,
  port,
  platform = process.platform,
  arch = process.arch,
  execFileImpl = execFileAsync,
  spawnImpl = nodeSpawn,
  fetchImpl = globalThis.fetch,
  fileExists = existsSync,
  installCloudflaredImpl,
  probePublicUrlImpl,
  probeIntervalMs = 800,
  // 직접 입력(Custom) 주소를 켤 때 그 주소로 확인 요청을 한 번 보냅니다. 시험에서는 바꿔 끼웁니다.
  proxyCheckImpl = url => fetchImpl(url, { redirect: 'manual', signal: AbortSignal.timeout(PROXY_CHECK_MS) }),
  proxyCheckMs = PROXY_CHECK_MS,
} = {}) {
  mkdirSync(dataDir, { recursive: true, mode: 0o700 });
  const statePath = join(dataDir, 'remote.json');
  const localCloudflaredBin = join(dataDir, 'bin', platform === 'win32' ? 'cloudflared.exe' : 'cloudflared');

  function loadState() {
    let parsed = null;
    if (fileExists(statePath)) {
      try {
        parsed = JSON.parse(readFileSync(statePath, 'utf8'));
      } catch {
        parsed = null;
      }
    }
    const base = {
      version: 1,
      secret: typeof parsed?.secret === 'string' && parsed.secret.length >= 32
        ? parsed.secret
        : randomBytes(32).toString('hex'),
      enabled: parsed?.enabled === true,
      provider: PROVIDERS.has(parsed?.provider) ? parsed.provider : 'cloudflared',
      publicUrl: typeof parsed?.publicUrl === 'string' ? parsed.publicUrl : '',
      customUrl: typeof parsed?.customUrl === 'string' ? parsed.customUrl : '',
      cloudflaredToken: typeof parsed?.cloudflaredToken === 'string' ? parsed.cloudflaredToken : '',
      allowedHosts: Array.isArray(parsed?.allowedHosts)
        ? [...new Set(parsed.allowedHosts.map(normalizeHost).filter(Boolean))]
        : [],
      preventSleep: parsed?.preventSleep === true,
      devices: Array.isArray(parsed?.devices)
        ? parsed.devices.filter(d => d && typeof d.id === 'string' && typeof d.tokenHash === 'string')
        : [],
    };
    if (!parsed) writeJsonAtomic(statePath, base);
    return base;
  }

  let state = loadState();
  const pairingCodes = new Map();
  let tunnelProc = null;
  let sleepProc = null;
  let reconnectTimer = null;
  let reconnectAttempt = 0;
  let stoppingTunnel = false;
  let lastTunnelError = '';
  // 직접 입력 주소의 프록시 확인 결과입니다: '' | 'ok' | 'unreachable'. 메모리에만 둡니다.
  let proxyCheck = '';
  const proxyChecks = new Map();

  // 확인 요청이 서버에 도착하면 server.js가 부릅니다. 이 Mac의 직접 요청처럼 보였는지(direct)와 넘어온 주소(host)를 기록합니다.
  function recordProxyCheck(nonce, { direct = false, host = '' } = {}) {
    const entry = proxyChecks.get(String(nonce || ''));
    if (!entry) return false;
    entry.resolve({ direct: Boolean(direct), host: normalizeHost(host) });
    return true;
  }

  // 'ok' | 'stripped'(전달 헤더 없이 이 Mac의 요청처럼 도착) | 'host-mismatch'(원래 주소가 넘어오지 않음) | 'unreachable'
  async function checkCustomProxy(origin, expectedHost) {
    const nonce = randomBytes(18).toString('base64url');
    let resolve;
    const arrived = new Promise(r => { resolve = r; });
    proxyChecks.set(nonce, { resolve });
    let timer;
    try {
      const timeout = new Promise(r => { timer = setTimeout(() => r(null), proxyCheckMs); });
      // 응답이 돌아왔는데도 도착 기록이 없으면(다른 곳에서 답함) 잠깐 기다린 뒤 닿지 않은 것으로 봅니다.
      const answered = Promise.resolve()
        .then(() => proxyCheckImpl(`${origin}${PROXY_CHECK_PATH}${nonce}`))
        .catch(() => {})
        .then(() => new Promise(r => setTimeout(() => r(null), 300)));
      const seen = await Promise.race([arrived, answered, timeout]);
      if (!seen) return 'unreachable';
      if (seen.direct) return 'stripped';
      return seen.host === expectedHost ? 'ok' : 'host-mismatch';
    } finally {
      clearTimeout(timer);
      proxyChecks.delete(nonce);
    }
  }
  let cachedProviders = null;
  let cachedProvidersAt = 0;

  function clearReconnectTimer() {
    if (reconnectTimer) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
  }

  function saveState() {
    writeJsonAtomic(statePath, state);
  }

  function clearPairingCodes() {
    pairingCodes.clear();
    authPolicy?.({ op: 'clear', now: Date.now() });
  }

  function prunePairingCodes(inserting = false) {
    const now = Date.now();
    for (const [code, entry] of pairingCodes) {
      if (entry.expiresAt <= now) pairingCodes.delete(code);
    }
    while (inserting && pairingCodes.size >= MAX_PAIRING_CODES) {
      const oldest = pairingCodes.keys().next().value;
      if (!oldest) break;
      pairingCodes.delete(oldest);
    }
  }

  async function findBinary(candidates) {
    for (const bin of candidates) {
      if (bin.startsWith('/')) {
        if (fileExists(bin)) return bin;
        continue;
      }
      try {
        const { stdout } = await execFileImpl('which', [bin], { timeout: 2000 });
        const found = String(stdout || '').trim().split('\n')[0]?.trim();
        if (found) return found;
      } catch {}
    }
    return '';
  }

  async function detectProviders({ refresh = false } = {}) {
    if (!refresh && cachedProviders && Date.now() - cachedProvidersAt < 15000) {
      return cachedProviders;
    }

    const tailscaleBin = await findBinary([
      'tailscale',
      '/Applications/Tailscale.app/Contents/MacOS/Tailscale',
      '/opt/homebrew/bin/tailscale',
      '/usr/local/bin/tailscale',
    ]);
    let tailscale = {
      installed: Boolean(tailscaleBin),
      bin: tailscaleBin,
      running: false,
      dnsName: '',
      hint: tailscaleBin
        ? 'Tailscale 앱이 켜져 있고 로그인되어 있어야 합니다.'
        : 'Tailscale 앱(tailscale.com)을 맥과 폰에 설치하면 가장 안전하고 주소가 바뀌지 않습니다.',
    };
    if (tailscaleBin) {
      try {
        const { stdout } = await execFileImpl(tailscaleBin, ['status', '--json'], { timeout: 3500 });
        const info = JSON.parse(String(stdout || '{}'));
        const running = info?.BackendState === 'Running';
        const dnsName = typeof info?.Self?.DNSName === 'string'
          ? info.Self.DNSName.replace(/\.$/u, '').toLowerCase()
          : '';
        tailscale = {
          installed: true,
          bin: tailscaleBin,
          running,
          dnsName,
          hint: !running
            ? 'Tailscale 앱을 열어 로그인(연결)한 뒤 새로고침하세요.'
            : !dnsName
              ? 'Tailscale 관리 콘솔(DNS 탭)에서 MagicDNS 및 HTTPS 인증서를 활성화하세요.'
              : `준비됨 (${dnsName}) · 재부팅/업데이트 후에도 주소가 고정됩니다.`,
        };
      } catch {
        tailscale.hint = 'Tailscale 데몬 상태를 읽지 못했습니다. Tailscale 앱이 실행 중인지 확인하세요.';
      }
    }

    const ngrokBin = await findBinary(['ngrok', '/opt/homebrew/bin/ngrok', '/usr/local/bin/ngrok']);
    const cloudflaredBin = await findBinary([
      localCloudflaredBin,
      'cloudflared',
      '/opt/homebrew/bin/cloudflared',
      '/usr/local/bin/cloudflared',
    ]);

    cachedProviders = {
      tailscale,
      ngrok: {
        installed: Boolean(ngrokBin),
        bin: ngrokBin,
        hint: ngrokBin
          ? '설치됨 · 고정 도메인이 없으면 재시작 시 URL이 바뀔 수 있습니다.'
          : 'ngrok CLI가 설치되어 있지 않습니다.',
      },
      cloudflared: {
        installed: Boolean(cloudflaredBin),
        bin: cloudflaredBin,
        hint: cloudflaredBin
          ? '준비됨 · 버튼 한 번으로 바로 QR 생성 (보유 도메인 토큰을 넣으면 고정 주소 사용)'
          : '미설치 · "리모트 켜기"를 누르면 자동으로 설치하고 바로 QR 코드를 생성합니다.',
      },
      custom: {
        installed: true,
        hint: '이미 외부 HTTPS 리버스 프록시(Caddy, Nginx, Cloudflare Named Tunnel 등)가 있다면 주소를 직접 입력하세요.',
      },
    };
    cachedProvidersAt = Date.now();
    return cachedProviders;
  }

  function stopChildProc(proc) {
    if (!proc) return;
    try { proc.kill('SIGTERM'); } catch {}
  }

  function syncSleepGuard() {
    if (state.enabled && state.preventSleep && platform === 'darwin') {
      if (sleepProc && sleepProc.exitCode === null) return;
      try {
        const proc = spawnImpl('/usr/bin/caffeinate', ['-i', '-w', String(process.pid)], {
          stdio: 'ignore',
          detached: false,
        });
        proc.on?.('error', () => {
          if (sleepProc === proc) sleepProc = null;
        });
        proc.on?.('exit', () => {
          if (sleepProc === proc) sleepProc = null;
        });
        sleepProc = proc;
      } catch {
        sleepProc = null;
      }
      return;
    }
    if (sleepProc) {
      const proc = sleepProc;
      sleepProc = null;
      stopChildProc(proc);
    }
  }

  async function startNgrok(bin, customUrl) {
    const parsed = customUrl ? validateHttpsUrl(customUrl) : null;
    if (customUrl && !parsed) {
      throw errorWith(400, 'ngrok 고정 도메인 형식을 확인하세요. (예: https://my-app.ngrok-free.app)');
    }
    const args = ['http', ...(parsed ? [`--url=${parsed.host}`] : []), `127.0.0.1:${port}`];
    const proc = spawnImpl(bin, args, { stdio: ['ignore', 'pipe', 'pipe'] });
    tunnelProc = proc;
    let stderr = '';
    proc.stderr?.on?.('data', chunk => { stderr = (stderr + chunk).slice(-1200); });
    let exited = false;
    let exitCode = null;
    proc.on?.('exit', code => {
      exited = true;
      exitCode = code;
      if (tunnelProc === proc) tunnelProc = null;
    });

    const deadline = Date.now() + 8000;
    while (Date.now() < deadline) {
      if (exited) break;
      try {
        const res = await fetchImpl('http://127.0.0.1:4040/api/tunnels');
        if (res.ok) {
          const data = await res.json();
          const tunnels = Array.isArray(data?.tunnels) ? data.tunnels : [];
          const match = tunnels.find(t =>
            typeof t?.public_url === 'string' && t.public_url.startsWith('https://')
            && (!t.config?.addr || String(t.config.addr).includes(String(port))),
          ) || tunnels.find(t => typeof t?.public_url === 'string' && t.public_url.startsWith('https://'));
          if (match) {
            const url = validateHttpsUrl(match.public_url);
            if (url) return url;
          }
        }
      } catch {}
      await new Promise(r => setTimeout(r, 350));
    }
    stopChildProc(proc);
    if (tunnelProc === proc) tunnelProc = null;
    throw errorWith(502, `ngrok 터널을 열지 못했습니다.${stderr ? ' ' + stderr.trim() : exited ? ` (exit ${exitCode})` : ''}`);
  }

  async function ensureCloudflared() {
    const info = await detectProviders({ refresh: true });
    if (info.cloudflared.bin) return info.cloudflared.bin;
    if (typeof installCloudflaredImpl === 'function') {
      const installed = await installCloudflaredImpl({ dataDir, binPath: localCloudflaredBin });
      cachedProvidersAt = 0;
      if (installed) return installed;
      const recheck = await detectProviders({ refresh: true });
      if (recheck.cloudflared.bin) return recheck.cloudflared.bin;
      throw errorWith(502, 'cloudflared 자동 설치에 실패했습니다.');
    }

    if (platform === 'darwin') {
      const brewBin = await findBinary(['brew', '/opt/homebrew/bin/brew', '/usr/local/bin/brew']);
      if (brewBin) {
        try {
          await execFileImpl(brewBin, ['install', 'cloudflared'], { timeout: 180_000 });
          const afterBrew = await detectProviders({ refresh: true });
          if (afterBrew.cloudflared.bin) return afterBrew.cloudflared.bin;
        } catch {}
      }
    }

    const releaseName = platform === 'darwin'
      ? (arch === 'arm64' ? 'cloudflared-darwin-arm64.tgz' : arch === 'x64' ? 'cloudflared-darwin-amd64.tgz' : '')
      : platform === 'linux'
        ? (arch === 'arm64' ? 'cloudflared-linux-arm64' : arch === 'x64' ? 'cloudflared-linux-amd64' : '')
        : '';
    if (!releaseName) {
      throw errorWith(400, '이 운영체제에서는 cloudflared를 직접 설치해 주세요.');
    }

    const binDir = join(dataDir, 'bin');
    mkdirSync(binDir, { recursive: true, mode: 0o700 });
    const downloadUrl = `https://github.com/cloudflare/cloudflared/releases/latest/download/${releaseName}`;
    const res = await fetchImpl(downloadUrl);
    if (!res?.ok) {
      throw errorWith(502, `cloudflared 다운로드에 실패했습니다 (HTTP ${res?.status || 'ERR'}).`);
    }
    const buf = Buffer.from(await res.arrayBuffer());
    if (releaseName.endsWith('.tgz')) {
      const tgzPath = join(binDir, releaseName);
      writeFileSync(tgzPath, buf, { mode: 0o600 });
      try {
        await execFileImpl('tar', ['-xzf', tgzPath, '-C', binDir], { timeout: 30_000 });
      } finally {
        try { writeFileSync(tgzPath, ''); } catch {}
      }
      if (!fileExists(localCloudflaredBin)) {
        throw errorWith(502, 'cloudflared 압축 해제에 실패했습니다.');
      }
      chmodSync(localCloudflaredBin, 0o755);
    } else {
      const part = `${localCloudflaredBin}.part`;
      writeFileSync(part, buf, { mode: 0o755 });
      renameSync(part, localCloudflaredBin);
    }
    cachedProvidersAt = 0;
    return localCloudflaredBin;
  }

  function scrubSecret(text, secret) {
    const out = String(text || '');
    return secret && out.includes(secret) ? out.split(secret).join('***') : out;
  }

  function isRateLimitLog(text) {
    return /status\s+429|\b10000\b|rate\s*limit/iu.test(String(text || ''));
  }

  const rateLimitMessage = 'Cloudflare 무료 임시 주소 발급이 일시 제한(429)됐습니다. 잠시 후 자동 재시도합니다. 보유 도메인 토큰을 연결하거나 Tailscale을 쓰면 제한 없이 바로 연결됩니다.';

  function scheduleReconnect(rateLimited = false) {
    clearReconnectTimer();
    if (!state.enabled || state.provider !== 'cloudflared') return;
    if (rateLimited) reconnectAttempt = Math.max(reconnectAttempt, 2);
    const delays = [5000, 15000, 30000, 60000, 120000];
    const waitMs = delays[Math.min(reconnectAttempt, delays.length - 1)];
    reconnectAttempt += 1;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      if (!state.enabled || state.provider !== 'cloudflared') return;
      enable({ provider: 'cloudflared', customUrl: state.customUrl, preventSleep: state.preventSleep }).catch(err => {
        const limited = isRateLimitLog(err?.message);
        lastTunnelError = limited ? rateLimitMessage : (err?.message || 'cloudflared 재연결에 실패했습니다.');
        scheduleReconnect(limited);
      });
    }, waitMs);
    reconnectTimer.unref?.();
  }

  const cfDns = new Resolver();
  cfDns.setServers(['1.1.1.1']);
  const googleDns = new Resolver();
  googleDns.setServers(['8.8.8.8']);

  function checkHttpsEdgeIp(ip, hostname) {
    return new Promise(resolve => {
      const req = https.request({
        host: ip,
        port: 443,
        path: '/api/version',
        method: 'GET',
        servername: hostname,
        headers: { host: hostname },
        timeout: 3000,
      }, res => {
        const ok = Boolean(res.statusCode && res.statusCode > 0 && res.statusCode < 500);
        res.resume();
        resolve(ok);
      });
      req.on('timeout', () => {
        req.destroy();
        resolve(false);
      });
      req.on('error', () => resolve(false));
      req.end();
    });
  }

  async function probePublicUrl(origin) {
    if (typeof probePublicUrlImpl === 'function') {
      return Boolean(await probePublicUrlImpl(origin));
    }
    try {
      const hostname = new URL(origin).hostname;
      if (!hostname) return false;
      const [cfIps, googleIps] = await Promise.all([
        cfDns.resolve4(hostname).catch(() => []),
        googleDns.resolve4(hostname).catch(() => []),
      ]);
      const ip = cfIps[0];
      if (!ip || !googleIps.length) return false;
      return await checkHttpsEdgeIp(ip, hostname);
    } catch {
      return false;
    }
  }

  async function waitForPublicReachable(origin, { timeoutMs = 12000, intervalMs = probeIntervalMs, isCancelled = () => false } = {}) {
    const deadline = Date.now() + timeoutMs;
    while (!isCancelled() && Date.now() < deadline) {
      if (await probePublicUrl(origin).catch(() => false)) return true;
      if (isCancelled()) return false;
      const wait = Math.min(intervalMs, Math.max(0, deadline - Date.now()));
      if (wait > 0) await new Promise(r => setTimeout(r, wait));
    }
    return false;
  }

  async function startCloudflared(bin, { tunnelToken = '', customUrl = '' } = {}) {
    const cleanToken = typeof tunnelToken === 'string' ? tunnelToken.trim() : '';
    const isNamed = Boolean(cleanToken);
    let namedTarget = null;
    if (isNamed) {
      if (/[\s\r\n\0]/u.test(cleanToken) || cleanToken.length < 20) {
        throw errorWith(400, '유효한 Cloudflare Tunnel 토큰을 입력하세요.');
      }
      namedTarget = validateHttpsUrl(customUrl);
      if (!namedTarget) {
        throw errorWith(400, '고정 터널을 쓰려면 외부 HTTPS 주소(예: https://quorum.내도메인)도 함께 입력하세요.');
      }
    }

    const args = isNamed
      ? ['tunnel', '--no-autoupdate', 'run']
      : ['tunnel', '--no-autoupdate', '--url', `http://127.0.0.1:${port}`];
    const spawnOpts = isNamed
      ? { stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, TUNNEL_TOKEN: cleanToken } }
      : { stdio: ['ignore', 'pipe', 'pipe'] };
    const proc = spawnImpl(bin, args, spawnOpts);
    tunnelProc = proc;
    stoppingTunnel = false;
    return new Promise((resolve, reject) => {
      let settled = false;
      let verifying = false;
      let exited = false;
      let quickTarget = null;
      let registered = false;
      let quickFallbackTimer = null;
      let log = '';
      const clearTimers = () => {
        clearTimeout(timer);
        if (quickFallbackTimer) {
          clearTimeout(quickFallbackTimer);
          quickFallbackTimer = null;
        }
      };
      const timer = setTimeout(() => {
        if (settled) return;
        settled = true;
        clearTimers();
        stoppingTunnel = true;
        stopChildProc(proc);
        if (tunnelProc === proc) tunnelProc = null;
        reject(errorWith(502, isNamed
          ? 'Cloudflare 고정 터널 연결을 30초 안에 확인하지 못했습니다. 토큰과 네트워크 상태를 확인하세요.'
          : 'cloudflared 터널 준비를 30초 안에 확인하지 못했습니다.'));
      }, 30000);
      timer.unref?.();

      const verifyAndResolve = async target => {
        if (settled || verifying || !target) return;
        verifying = true;
        if (quickFallbackTimer) {
          clearTimeout(quickFallbackTimer);
          quickFallbackTimer = null;
        }
        await waitForPublicReachable(target.origin, {
          timeoutMs: isNamed ? 12000 : 18000,
          intervalMs: probeIntervalMs,
          isCancelled: () => exited || settled || stoppingTunnel,
        });
        if (settled || exited || stoppingTunnel) return;
        settled = true;
        clearTimers();
        reconnectAttempt = 0;
        resolve(target);
      };

      const onChunk = chunk => {
        log = scrubSecret((log + String(chunk || '')).slice(-2800), cleanToken);
        if (settled) return;
        if (/Registered tunnel connection|Connection [a-f0-9-]+ registered/iu.test(log)) {
          registered = true;
        }
        if (isNamed) {
          if (registered) void verifyAndResolve(namedTarget);
          return;
        }
        if (!quickTarget) {
          const match = /https:\/\/[a-z0-9-]+\.trycloudflare\.com/iu.exec(log);
          if (match) quickTarget = validateHttpsUrl(match[0]);
        }
        if (quickTarget && registered) {
          void verifyAndResolve(quickTarget);
        } else if (quickTarget && !quickFallbackTimer && !verifying) {
          quickFallbackTimer = setTimeout(() => {
            quickFallbackTimer = null;
            if (!settled && !verifying && quickTarget) void verifyAndResolve(quickTarget);
          }, 3000);
          quickFallbackTimer.unref?.();
        }
      };
      proc.stdout?.on?.('data', onChunk);
      proc.stderr?.on?.('data', onChunk);
      proc.on?.('error', err => {
        exited = true;
        const msg = scrubSecret(err?.message, cleanToken);
        if (tunnelProc === proc) tunnelProc = null;
        if (!settled) {
          settled = true;
          clearTimers();
          reject(errorWith(502, `cloudflared 실행 실패: ${msg}`));
        }
      });
      proc.on?.('exit', code => {
        exited = true;
        if (tunnelProc === proc) tunnelProc = null;
        if (!settled) {
          settled = true;
          clearTimers();
          const detail = log.trim().split(/\r?\n/u).slice(-2).join(' ').trim();
          reject(errorWith(502, isRateLimitLog(detail)
            ? rateLimitMessage
            : `cloudflared가 종료되었습니다 (exit ${code}).${detail ? ' ' + detail.slice(-200) : ''}`));
          return;
        }
        if (!stoppingTunnel && state.enabled && state.provider === 'cloudflared') {
          const limited = isRateLimitLog(log);
          lastTunnelError = limited ? rateLimitMessage : `cloudflared 연결이 끊어져 다시 연결하는 중입니다 (exit ${code}).`;
          scheduleReconnect(limited);
        }
      });
    });
  }

  async function enable({ provider = state.provider, customUrl = '', tunnelToken, clearTunnelToken = false, preventSleep } = {}) {
    if (!PROVIDERS.has(provider)) throw errorWith(400, '지원하지 않는 리모트 방식입니다.');
    const info = await detectProviders({ refresh: true });
    lastTunnelError = '';
    clearReconnectTimer();

    if (tunnelProc) {
      stoppingTunnel = true;
      stopChildProc(tunnelProc);
      tunnelProc = null;
    }

    let nextPublicUrl = '';
    let nextAllowedHosts = [];
    let nextCustomUrl = clearTunnelToken
      ? ''
      : (typeof customUrl === 'string' ? customUrl.trim() : state.customUrl);
    let nextCloudflaredToken = state.cloudflaredToken;

    if (provider === 'tailscale') {
      if (!info.tailscale.installed) throw errorWith(400, 'Tailscale이 설치되어 있지 않습니다. 먼저 Tailscale 앱을 설치하세요.');
      if (!info.tailscale.running || !info.tailscale.dnsName) {
        throw errorWith(400, info.tailscale.hint || 'Tailscale 연결 상태를 확인하세요.');
      }
      await execFileImpl(info.tailscale.bin, ['serve', '--bg', '--https=443', `http://127.0.0.1:${port}`], {
        timeout: 8000,
      }).catch(err => {
        const msg = String(err?.stderr || err?.message || '').trim();
        throw errorWith(502, `tailscale serve 시작 실패: ${msg || 'Tailscale 설정(HTTPS 활성화)을 확인하세요.'}`);
      });
      nextPublicUrl = `https://${info.tailscale.dnsName}`;
      nextAllowedHosts = [info.tailscale.dnsName];
    } else if (provider === 'ngrok') {
      if (!info.ngrok.installed) throw errorWith(400, 'ngrok이 설치되어 있지 않습니다.');
      const started = await startNgrok(info.ngrok.bin, nextCustomUrl);
      nextPublicUrl = started.origin;
      nextAllowedHosts = [started.host];
    } else if (provider === 'cloudflared') {
      const cfBin = await ensureCloudflared();
      nextCloudflaredToken = clearTunnelToken
        ? ''
        : (typeof tunnelToken === 'string' && tunnelToken.trim() ? tunnelToken.trim() : state.cloudflaredToken);
      if (clearTunnelToken) nextCustomUrl = '';
      const started = await startCloudflared(cfBin, {
        tunnelToken: nextCloudflaredToken,
        customUrl: nextCloudflaredToken ? nextCustomUrl : '',
      });
      nextPublicUrl = started.origin;
      nextAllowedHosts = [started.host];
    } else if (provider === 'custom') {
      const validated = validateHttpsUrl(nextCustomUrl);
      if (!validated) throw errorWith(400, '올바른 https:// 리모트 주소를 입력하세요.');
      // 원래 주소·전달 헤더를 넘기지 않는 프록시 뒤에서는 바깥 요청이 이 Mac의 요청처럼 보이므로 켜지 않습니다.
      const checked = await checkCustomProxy(validated.origin, validated.host);
      if (checked === 'stripped' || checked === 'host-mismatch') throw errorWith(409, proxyHeaderGuide);
      proxyCheck = checked;
      nextPublicUrl = validated.origin;
      nextAllowedHosts = [validated.host];
    }

    state.enabled = true;
    state.provider = provider;
    state.publicUrl = nextPublicUrl;
    state.customUrl = nextCustomUrl;
    state.cloudflaredToken = nextCloudflaredToken;
    state.allowedHosts = nextAllowedHosts;
    if (typeof preventSleep === 'boolean') state.preventSleep = preventSleep;
    saveState();
    syncSleepGuard();
    return status({ refresh: false });
  }

  async function disable() {
    clearPairingCodes();
    lastTunnelError = '';
    clearReconnectTimer();
    stoppingTunnel = true;
    if (tunnelProc) {
      stopChildProc(tunnelProc);
      tunnelProc = null;
    }
    if (state.provider === 'tailscale') {
      const info = await detectProviders({ refresh: false }).catch(() => null);
      if (info?.tailscale?.bin) {
        await execFileImpl(info.tailscale.bin, ['serve', '--https=443', 'off'], { timeout: 5000 }).catch(() => {});
      }
    }
    state.enabled = false;
    saveState();
    syncSleepGuard();
    return status({ refresh: false });
  }

  function setPreventSleep(enabled) {
    state.preventSleep = Boolean(enabled);
    saveState();
    syncSleepGuard();
    return status({ refresh: false });
  }

  async function restoreOnBoot() {
    if (!state.enabled) return;
    syncSleepGuard();
    if (state.provider === 'tailscale') {
      const info = await detectProviders({ refresh: true }).catch(() => null);
      if (info?.tailscale?.dnsName && !state.allowedHosts.includes(info.tailscale.dnsName)) {
        state.allowedHosts = [...new Set([...state.allowedHosts, info.tailscale.dnsName])];
        if (!state.publicUrl) state.publicUrl = `https://${info.tailscale.dnsName}`;
        saveState();
      }
      return;
    }
    if (state.provider === 'ngrok' || state.provider === 'cloudflared') {
      try {
        await enable({ provider: state.provider, customUrl: state.customUrl, preventSleep: state.preventSleep });
      } catch (err) {
        const limited = isRateLimitLog(err?.message);
        lastTunnelError = limited ? rateLimitMessage : (err.message || '터널 자동 복구에 실패했습니다.');
        if (state.provider === 'cloudflared') scheduleReconnect(limited);
      }
    }
  }

  function shutdown() {
    clearPairingCodes();
    clearReconnectTimer();
    stoppingTunnel = true;
    if (tunnelProc) {
      stopChildProc(tunnelProc);
      tunnelProc = null;
    }
    if (sleepProc) {
      stopChildProc(sleepProc);
      sleepProc = null;
    }
  }

  function createPairingCode({ label = '' } = {}) {
    const code = randomBytes(24).toString('base64url');
    const createdAt = Date.now();
    const name = typeof label === 'string' ? label.trim().slice(0, 48).toWellFormed() : '';
    const expiresAt = authPolicy
      ? authPolicy({ op: 'issue', code, label: name, now: createdAt }).expiresAt
      : createdAt + PAIRING_TTL_MS;
    if (!authPolicy) {
      prunePairingCodes(true);
      pairingCodes.set(code, { code, label: name, createdAt, expiresAt });
    }
    const base = state.publicUrl || `http://127.0.0.1:${port}`;
    return {
      code,
      expiresAt: new Date(expiresAt).toISOString(),
      pairUrl: `${base}/pair?code=${encodeURIComponent(code)}`,
    };
  }

  function pairingEntry(code, consume) {
    if (typeof code !== 'string' || !code.trim()) return null;
    const clean = code.trim();
    if (authPolicy) {
      const entry = authPolicy({ op: consume ? 'redeem' : 'peek', code: clean, now: Date.now() });
      return entry && { ...entry, code: clean };
    }
    prunePairingCodes();
    const entry = pairingCodes.get(clean);
    if (consume) pairingCodes.delete(clean);
    return entry || null;
  }

  function getPairingEntry(code) {
    return pairingEntry(code, false);
  }

  function cookieHeader(cookieValue, { secure = false } = {}) {
    return `${COOKIE_NAME}=${cookieValue}; Path=/; HttpOnly; SameSite=Lax; Max-Age=${DEVICE_MAX_AGE_SEC}${secure ? '; Secure' : ''}`;
  }

  function redeemPairingCode(code, { userAgent = '', label = '' } = {}) {
    const entry = pairingEntry(code, true);
    if (!entry) return null;

    const now = new Date();
    const id = randomUUID();
    const rawToken = randomBytes(32).toString('base64url');
    const name = (typeof label === 'string' && label.trim().slice(0, 48))
      || entry.label
      || parseUserAgentName(userAgent);
    const device = {
      id,
      name,
      tokenHash: sha256Hex(rawToken),
      createdAt: now.toISOString(),
      lastSeenAt: now.toISOString(),
      expiresAt: new Date(now.getTime() + DEVICE_TTL_MS).toISOString(),
    };
    state.devices = [device, ...state.devices.filter(d => Date.parse(d.expiresAt) > Date.now())].slice(0, 50);
    saveState();
    return {
      device: {
        id: device.id,
        name: device.name,
        createdAt: device.createdAt,
        lastSeenAt: device.lastSeenAt,
        expiresAt: device.expiresAt,
      },
      cookieValue: `${id}.${rawToken}`,
    };
  }

  function authenticate(req, res, { secure = false } = {}) {
    const cookies = parseCookies(req?.headers?.cookie);
    const raw = cookies.get(COOKIE_NAME);
    if (!raw) return null;
    const dot = raw.indexOf('.');
    if (dot <= 0) return null;
    const id = raw.slice(0, dot);
    const token = raw.slice(dot + 1);
    if (!id || !token) return null;

    const device = state.devices.find(d => d.id === id);
    if (!device) return null;
    const expiresMs = Date.parse(device.expiresAt);
    const nowMs = Date.now();
    const lastSeenMs = Date.parse(device.lastSeenAt);
    const decision = authPolicy?.({
      op: 'authorize', kind: 'remote', cookie: raw, now: nowMs,
      device: { id, tokenHash: device.tokenHash, expires: expiresMs, seen: lastSeenMs },
    });
    if (authPolicy && (decision?.id !== id || !['accept', 'renew', 'expire'].includes(decision.action))) return null;
    if (authPolicy ? decision.action === 'expire' : !Number.isFinite(expiresMs) || expiresMs <= nowMs) {
      state.devices = state.devices.filter(d => d.id !== id);
      saveState();
      return null;
    }

    if (!authPolicy) {
      const expected = Buffer.from(device.tokenHash, 'hex');
      const actual = Buffer.from(sha256Hex(token), 'hex');
      if (expected.length !== actual.length || !timingSafeEqual(expected, actual)) return null;
    }
    if (authPolicy ? decision.action === 'renew' : !Number.isFinite(lastSeenMs) || nowMs - lastSeenMs > ROLLING_REFRESH_MS) {
      device.lastSeenAt = new Date(nowMs).toISOString();
      device.expiresAt = new Date(nowMs + DEVICE_TTL_MS).toISOString();
      saveState();
      if (res && !res.headersSent) {
        const cookie = cookieHeader(`${id}.${token}`, { secure });
        const existing = res.getHeader('Set-Cookie');
        if (existing) {
          res.setHeader('Set-Cookie', [...(Array.isArray(existing) ? existing : [existing]), cookie]);
        } else {
          res.setHeader('Set-Cookie', cookie);
        }
      }
    }

    return {
      id: device.id,
      name: device.name,
      createdAt: device.createdAt,
      lastSeenAt: device.lastSeenAt,
      expiresAt: device.expiresAt,
    };
  }

  function revokeDevice(id) {
    const before = state.devices.length;
    state.devices = state.devices.filter(d => d.id !== id);
    if (state.devices.length !== before) saveState();
    return state.devices.length !== before;
  }

  function revokeAllDevices() {
    clearPairingCodes();
    const count = state.devices.length;
    if (count) {
      state.devices = [];
      saveState();
    }
    return count;
  }

  function isAllowedHost(hostHeader) {
    const normalized = normalizeHost(hostHeader);
    if (!normalized) return false;
    if (state.allowedHosts.includes(normalized)) return true;
    const pub = validateHttpsUrl(state.publicUrl);
    if (pub && pub.host === normalized) return true;
    if (state.provider === 'tailscale' && cachedProviders?.tailscale?.dnsName === normalized) return true;
    return false;
  }

  async function status({ refresh = false } = {}) {
    const providers = await detectProviders({ refresh });
    return {
      enabled: state.enabled,
      provider: state.provider,
      publicUrl: state.publicUrl,
      customUrl: state.customUrl,
      hasCloudflaredToken: Boolean(state.cloudflaredToken),
      cloudflaredMode: state.cloudflaredToken && state.customUrl ? 'named' : 'quick',
      allowedHosts: [...state.allowedHosts],
      preventSleep: state.preventSleep,
      sleepActive: Boolean(sleepProc && sleepProc.exitCode === null),
      tunnelError: lastTunnelError,
      proxyCheck: state.provider === 'custom' ? proxyCheck : '',
      devices: state.devices
        .filter(d => Date.parse(d.expiresAt) > Date.now())
        .map(({ id, name, createdAt, lastSeenAt, expiresAt }) => ({ id, name, createdAt, lastSeenAt, expiresAt })),
      providers: {
        tailscale: {
          installed: providers.tailscale.installed,
          running: providers.tailscale.running,
          dnsName: providers.tailscale.dnsName,
          hint: providers.tailscale.hint,
        },
        ngrok: {
          installed: providers.ngrok.installed,
          hint: providers.ngrok.hint,
        },
        cloudflared: {
          installed: providers.cloudflared.installed,
          hint: providers.cloudflared.hint,
        },
        custom: {
          installed: true,
          hint: providers.custom.hint,
        },
      },
    };
  }

  return {
    isEnabled: () => state.enabled,
    publicUrl: () => state.publicUrl,
    isAllowedHost,
    recordProxyCheck,
    cookieHeader,
    enable,
    disable,
    setPreventSleep,
    restoreOnBoot,
    shutdown,
    createPairingCode,
    getPairingEntry,
    redeemPairingCode,
    authenticate,
    revokeDevice,
    revokeAllDevices,
    status,
  };
}
