// 에이전트용 화면 캡처(quorum_screenshot).
// Codex 격리 안에서는 Chrome이 macOS 서비스 등록 단계에서 죽기 때문에, 격리 밖에서 도는 Quorum 서버가
// headless Chrome을 띄워 로컬 페이지만 찍습니다. 에이전트 쪽 MCP 프로세스(lib/quorum-mcp.js)는 턴마다 발급한
// 일회용 토큰으로 이 서버의 /api/capture에 요청만 전달합니다. 클릭·입력·스크립트 실행 기능은 없습니다.
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { access, mkdir, mkdtemp, readdir, rm, rmdir, stat, writeFile } from 'node:fs/promises';
import { constants } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readJsonBody, replyJson } from './mcp-http.js';

export const captureServer = 'quorum';
export const captureTool = 'quorum_screenshot';
export const captureClaudeTool = `mcp__${captureServer}__${captureTool}`;
export const captureScript = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
export const defaultChrome = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
export const captureLimits = Object.freeze({
  width: [320, 2560, 1280], height: [320, 2000, 800], waitMs: [0, 10000, 500],
  perTurn: 20, timeoutMs: 30000, fullPageMax: 10000, concurrent: 2,
});
export const captureInstruction = `로컬 웹 화면을 확인할 때는 MCP 도구 ${captureTool}(서버 ${captureServer})로 찍어 보세요. 브라우저를 직접 띄우지 마세요. localhost·127.0.0.1·[::1] 주소만 찍을 수 있습니다.`;

const localHosts = new Set(['localhost', '127.0.0.1', '[::1]']);
const pageProtocols = new Set(['http:', 'https:']);
const requestProtocols = new Set(['http:', 'https:', 'ws:', 'wss:']);
const captureError = (status, text) => Object.assign(Error(text), { status });
const portOf = url => Number(url.port || (url.protocol === 'https:' || url.protocol === 'wss:' ? 443 : 80));
// Quorum 자신의 포트(blockedPorts)는 찍지 않습니다. 격리 밖 Chrome이 다른 방의 대화나 백업(/api/storage/export)을 읽어 에이전트에게 넘기지 않게 합니다.
const selfPort = (url, blockedPorts) => Array.isArray(blockedPorts) && blockedPorts.includes(portOf(url));

// 찍을 주소: http/https이고 호스트가 정확히 localhost, 127.0.0.1, [::1]일 때만 받습니다.
export function checkCaptureUrl(value, blockedPorts = []) {
  if (typeof value !== 'string' || !value.trim() || value.length > 2000) throw captureError(400, '찍을 주소(url)를 입력하세요.');
  let url;
  try { url = new URL(value.trim()); } catch { throw captureError(400, '주소 형식을 확인하세요.'); }
  if (!pageProtocols.has(url.protocol)) throw captureError(400, 'http 또는 https 주소만 찍을 수 있습니다.');
  if (!localHosts.has(url.hostname)) throw captureError(400, '로컬 주소(localhost, 127.0.0.1, [::1])만 찍을 수 있습니다.');
  if (selfPort(url, blockedPorts)) throw captureError(400, 'Quorum 앱 화면은 찍을 수 없습니다. 확인할 개발 서버의 주소를 입력하세요.');
  return url.href;
}

// 페이지 안에서 나가는 요청(하위 자원·이동·리다이렉트·웹소켓)도 로컬 호스트만 허용합니다.
export function allowedRequest(value, blockedPorts = []) {
  try {
    const url = new URL(value);
    if (url.protocol === 'data:' || url.protocol === 'blob:' || url.href === 'about:blank') return true;
    return requestProtocols.has(url.protocol) && localHosts.has(url.hostname) && !selfPort(url, blockedPorts);
  } catch { return false; }
}

// label에는 받침에 맞는 조사까지 넣어 넘깁니다(예: '너비(width)는').
function bounded(name, value, label) {
  const [min, max, fallback] = captureLimits[name];
  if (value === undefined || value === null) return fallback;
  if (!Number.isInteger(value) || value < min || value > max) {
    throw captureError(400, `${label} ${min}~${max} 사이 정수로 입력하세요.`);
  }
  return value;
}

export function captureOptions(input, { blockedPorts = [] } = {}) {
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw captureError(400, '요청 형식을 확인하세요.');
  if (input.fullPage !== undefined && typeof input.fullPage !== 'boolean') throw captureError(400, 'fullPage는 true 또는 false로 입력하세요.');
  return {
    url: checkCaptureUrl(input.url, blockedPorts),
    width: bounded('width', input.width, '너비(width)는'),
    height: bounded('height', input.height, '높이(height)는'),
    fullPage: input.fullPage === true,
    waitMs: bounded('waitMs', input.waitMs, '대기 시간(waitMs)은'),
  };
}

export async function findChrome(configured = process.env.QUORUM_CHROME_BIN) {
  const file = configured || defaultChrome;
  try {
    await access(file, constants.X_OK);
    return file;
  } catch { return null; }
}

// PNG 머리(IHDR)의 가로·세로입니다. 테스트와 확인에서 씁니다.
export function pngSize(buffer) {
  if (!Buffer.isBuffer(buffer) || buffer.length < 24 || buffer.readUInt32BE(0) !== 0x89504e47) return null;
  return { width: buffer.readUInt32BE(16), height: buffer.readUInt32BE(20) };
}

// keepsProfile: 작업이 끝나도 프로필을 남겨 로그인을 이어 쓰는 브라우저입니다.
export function chromeArgs(profile, { allowExternal = false, headed = false, keepsProfile = false } = {}) {
  return [
    ...(headed ? ['--window-size=1280,860', '--new-window', '--disable-infobars'] : ['--headless=new', '--hide-scrollbars']),
    '--remote-debugging-pipe', '--user-data-dir=' + profile,
    '--no-first-run', '--no-default-browser-check', '--disable-extensions', '--disable-sync',
    '--disable-background-networking', '--disable-component-update', '--disable-default-apps',
    '--disable-domain-reliability', '--disable-client-side-phishing-detection', '--no-pings',
    '--dns-prefetch-disable', '--mute-audio',
    // 쓰고 지우는 빈 프로필은 사용자의 로그인 키체인을 쓰지 않습니다. 쓰면 키체인을 찾지 못한 macOS가 사용자에게 창을 띄웁니다.
    // 남기는 프로필은 저장된 로그인이 그 키로 잠겨 있어, 키를 바꾸면 읽지 못하므로 그대로 둡니다.
    ...(keepsProfile ? [] : ['--use-mock-keychain']),
    // macOS Chrome은 켜질 때마다 앱 전체(파일 약 2천 개)를 임시 폴더에 복제하고 정상 종료할 때만 지웁니다. 강제로 끝내면
    // 그대로 쌓여 재부팅이 멈출 수 있어 끕니다. --disable-features는 마지막 하나만 적용되므로 한 줄에 모두 적습니다.
    '--disable-features=Translate,MediaRouter,OptimizationHints,MacAppCodeSignClone',
    ...(allowExternal ? [] : [
      // 바깥으로 나가는 연결을 세 겹으로 막습니다: 로컬 외 이름은 풀지 않고, 로컬 외 연결은 닫힌 프록시로 보내고,
      // CDP 요청 가로채기(Fetch)로 페이지 요청과 리다이렉트를 하나씩 검사합니다.
      '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1, EXCLUDE [::1]',
      '--proxy-server=http://127.0.0.1:9', '--proxy-bypass-list=localhost;127.0.0.1;[::1]',
    ]),
    '--force-webrtc-ip-handling-policy=disable_non_proxied_udp',
    'about:blank',
  ];
}

// CDP over --remote-debugging-pipe: fd 3으로 보내고 fd 4로 받습니다. 메시지는 NUL로 끝나는 JSON입니다.
export function pipeClient(child) {
  const output = child.stdio[3];
  const input = child.stdio[4];
  const pending = new Map();
  const listeners = new Set();
  let seq = 0;
  let buffer = Buffer.alloc(0);
  let closed;
  input.on('data', chunk => {
    buffer = Buffer.concat([buffer, chunk]);
    for (let end = buffer.indexOf(0); end >= 0; end = buffer.indexOf(0)) {
      const raw = buffer.subarray(0, end).toString('utf8');
      buffer = buffer.subarray(end + 1);
      let message;
      try { message = JSON.parse(raw); } catch { continue; }
      if (message.id !== undefined && pending.has(message.id)) {
        const { resolve, reject } = pending.get(message.id);
        pending.delete(message.id);
        if (message.error) reject(Error(message.error.message || 'CDP error'));
        else resolve(message.result || {});
      } else if (message.method) {
        for (const listener of listeners) listener(message);
      }
    }
  });
  const fail = error => {
    closed ??= error;
    for (const { reject } of pending.values()) reject(closed);
    pending.clear();
  };
  input.on('error', fail);
  output.on('error', fail);
  input.on('close', () => fail(Error('Chrome 연결이 끊겼습니다.')));
  return {
    send(method, params = {}, sessionId) {
      if (closed) return Promise.reject(closed);
      const id = ++seq;
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject });
        output.write(JSON.stringify({ id, method, params, ...(sessionId && { sessionId }) }) + '\0');
      });
    },
    on(listener) { listeners.add(listener); return () => listeners.delete(listener); },
    fail,
  };
}

export function abortable(promise, signal) {
  if (!signal) return promise;
  return new Promise((resolve, reject) => {
    const abort = () => reject(signal.reason);
    if (signal.aborted) return abort();
    signal.addEventListener('abort', abort, { once: true });
    promise.then(resolve, reject).finally(() => signal.removeEventListener('abort', abort));
  });
}

const delay = (ms, signal) => new Promise((resolve, reject) => {
  const timer = setTimeout(resolve, ms);
  signal?.addEventListener('abort', () => { clearTimeout(timer); reject(signal.reason); }, { once: true });
});

// 한 장을 찍습니다. 반환: { png, width, height, finalUrl, blocked: [주소...], truncated }.
export async function capturePage(options, { chromeBin, signal, timeoutMs = captureLimits.timeoutMs, blockedPorts = [] } = {}) {
  const { url, width, height, fullPage, waitMs } = options;
  const chrome = await findChrome(chromeBin ?? process.env.QUORUM_CHROME_BIN);
  if (!chrome) throw captureError(503, 'Chrome을 찾지 못했습니다. Google Chrome을 설치하거나 QUORUM_CHROME_BIN에 실행 파일 경로를 지정하세요.');
  const deadline = AbortSignal.timeout(timeoutMs);
  const stop = signal ? AbortSignal.any([signal, deadline]) : deadline;
  const profile = await mkdtemp(join(tmpdir(), 'quorum-capture-'));
  const child = spawn(chrome, chromeArgs(profile), { stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'], detached: true });
  let stderr = '';
  child.stderr.setEncoding('utf8');
  child.stderr.on('data', chunk => { stderr = (stderr + chunk).slice(-1500); });
  const exited = new Promise(resolve => {
    child.once('exit', resolve);
    child.once('error', resolve);
  });
  const cdp = pipeClient(child);
  const blocked = [];
  let blockedNavigation = '';
  let mainFrame;
  let loaded;
  const load = new Promise(resolve => { loaded = resolve; });
  try {
    const spawnError = new Promise((_, reject) => child.once('error', error => reject(captureError(503, 'Chrome을 실행하지 못했습니다: ' + error.message))));
    const run = (async () => {
      const { targetId } = await cdp.send('Target.createTarget', { url: 'about:blank' });
      const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
      const page = (method, params) => cdp.send(method, params, sessionId);
      cdp.on(message => {
        if (message.sessionId !== sessionId) return;
        if (message.method === 'Page.loadEventFired') loaded();
        if (message.method !== 'Fetch.requestPaused') return;
        const { requestId, request, resourceType, frameId } = message.params;
        if (allowedRequest(request.url, blockedPorts)) {
          page('Fetch.continueRequest', { requestId }).catch(() => {});
          return;
        }
        if (blocked.length < 50) blocked.push(request.url.slice(0, 300));
        if (resourceType === 'Document' && (!mainFrame || frameId === mainFrame)) blockedNavigation ||= request.url.slice(0, 300);
        page('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' }).catch(() => {});
      });
      await page('Fetch.enable', { patterns: [{ urlPattern: '*', requestStage: 'Request' }] });
      await page('Page.enable');
      const tree = await page('Page.getFrameTree');
      mainFrame = tree.frameTree?.frame?.id;
      await page('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
      const navigation = await page('Page.navigate', { url });
      if (blockedNavigation) throw captureError(403, '페이지가 찍을 수 없는 주소로 이동하려 해 막았습니다: ' + blockedNavigation);
      if (navigation.errorText) throw captureError(502, `페이지를 열지 못했습니다(${navigation.errorText}). 주소와 개발 서버 실행 여부를 확인하세요.`);
      await Promise.race([load, delay(Math.max(1000, Math.min(15000, timeoutMs - 5000)))]);
      if (waitMs) await delay(waitMs);
      if (blockedNavigation) throw captureError(403, '페이지가 찍을 수 없는 주소로 이동하려 해 막았습니다: ' + blockedNavigation);
      const history = await page('Page.getNavigationHistory').catch(() => null);
      const finalUrl = history?.entries?.[history.currentIndex]?.url || url;
      let shotHeight = height;
      let truncated = false;
      if (fullPage) {
        const metrics = await page('Page.getLayoutMetrics');
        const content = Math.ceil((metrics.cssContentSize || metrics.contentSize)?.height || height);
        shotHeight = Math.min(Math.max(height, content), captureLimits.fullPageMax);
        truncated = content > captureLimits.fullPageMax;
      }
      const shot = await page('Page.captureScreenshot', {
        format: 'png', captureBeyondViewport: fullPage,
        ...(fullPage && { clip: { x: 0, y: 0, width, height: shotHeight, scale: 1 } }),
      });
      const png = Buffer.from(shot.data, 'base64');
      const size = pngSize(png) || { width, height: shotHeight };
      return { png, ...size, finalUrl, blocked, truncated };
    })();
    return await abortable(Promise.race([run, spawnError]), stop);
  } catch (error) {
    if (deadline.aborted) throw captureError(504, `${Math.round(timeoutMs / 1000)}초 안에 찍지 못했습니다. 페이지가 너무 무겁거나 응답하지 않습니다.`);
    if (signal?.aborted) throw captureError(410, '턴이 끝나 캡처를 중단했습니다.');
    if (error.status) throw error;
    throw captureError(502, '화면을 찍지 못했습니다: ' + (error.message || 'Chrome 오류') + (stderr ? ' / ' + stderr.trim().split('\n').at(-1) : ''));
  } finally {
    cdp.send('Browser.close').catch(() => {});
    const killer = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL'); } catch {} }, 1500);
    if (child.exitCode === null && child.pid) await Promise.race([exited, delay(2000)]);
    clearTimeout(killer);
    try { process.kill(-child.pid, 'SIGKILL'); } catch {}
    cdp.fail(Error('closed'));
    await rm(profile, { recursive: true, force: true, maxRetries: 3 }).catch(() => {});
  }
}

function limiter(size) {
  let running = 0;
  const queue = [];
  return async task => {
    if (running >= size) await new Promise(resolve => queue.push(resolve));
    running++;
    try { return await task(); }
    finally {
      running--;
      queue.shift()?.();
    }
  };
}

const reply = replyJson;
const readJson = (req, maxBytes = 8000) => readJsonBody(req, maxBytes, captureError);

// 캡처 서비스: 턴마다 토큰과 저장 폴더를 열고(open), 턴이 끝나면 닫습니다(close). 닫힌 토큰은 바로 무효입니다.
// endpoint(): MCP 프로세스가 요청을 보낼 주소. blockedPorts(): 찍지 않을 Quorum 자신의 포트 목록.
// capture: 테스트에서 바꿔 끼울 수 있는 찍기 함수.
export function createCaptureService({ dataDir, endpoint, blockedPorts = () => [], capture = capturePage, chromeBin, limits = {} }) {
  const settings = { ...captureLimits, ...limits };
  const root = join(dataDir, 'captures');
  const sessions = new Map();
  const queue = limiter(settings.concurrent);

  async function open({ label = 'turn', onCapture, onSaved } = {}) {
    const token = randomBytes(32).toString('base64url');
    const stamp = new Date().toISOString().replace(/[-:]/gu, '').replace(/\..*$/u, '');
    const dirName = `${stamp}-${String(label).replace(/[^\w-]/gu, '').slice(0, 40) || 'turn'}-${token.slice(0, 6)}`;
    const dir = join(root, dirName);
    await mkdir(dir, { recursive: true, mode: 0o700 });
    const controller = new AbortController();
    const session = { token, dir, dirName, count: 0, controller, onCapture, onSaved };
    sessions.set(token, session);
    return {
      token, dir, dirName,
      mcp: {
        command: process.execPath, args: [captureScript], script: captureScript,
        env: { QUORUM_CAPTURE_URL: endpoint(), QUORUM_CAPTURE_TOKEN: token },
      },
      async close() {
        if (sessions.get(token) !== session) return;
        sessions.delete(token);
        controller.abort();
        // 아무것도 찍지 않았으면 빈 폴더를 지웁니다.
        await rmdir(dir).catch(() => {});
      },
    };
  }

  async function handle(req, res) {
    try {
      // 브라우저에서 온 요청은 받지 않습니다. 브라우저는 POST에 Origin과 Sec-Fetch-Site를 붙이고,
      // MCP 프로세스(Node fetch)는 둘 다 보내지 않습니다(Sec-Fetch-Mode는 Node도 보내므로 보지 않습니다).
      if (req.headers.origin || req.headers['sec-fetch-site']) throw captureError(403, '이 주소는 Quorum 도구만 사용할 수 있습니다.');
      if (req.method !== 'POST') throw captureError(405, '지원하지 않는 요청입니다.');
      const token = /^Bearer ([\w-]{20,100})$/u.exec(req.headers.authorization || '')?.[1];
      const session = token && sessions.get(token);
      if (!session) throw captureError(401, '캡처 권한이 없거나 만료되었습니다. 이 도구는 Quorum이 연 턴 안에서만 쓸 수 있습니다.');
      const selfPorts = blockedPorts();
      const options = captureOptions(await readJson(req), { blockedPorts: selfPorts });
      if (session.count >= settings.perTurn) throw captureError(429, `한 턴에 ${settings.perTurn}장까지 찍을 수 있습니다.`);
      session.count += 1;
      const index = session.count;
      session.onCapture?.(options.url);
      const shot = await queue(() => {
        session.controller.signal.throwIfAborted();
        return capture(options, { chromeBin, signal: session.controller.signal, timeoutMs: settings.timeoutMs, blockedPorts: selfPorts });
      }).catch(error => { throw session.controller.signal.aborted && !error.status ? captureError(410, '턴이 끝나 캡처를 중단했습니다.') : error; });
      const fileName = `capture-${String(index).padStart(2, '0')}.png`;
      const file = join(session.dir, fileName);
      await writeFile(file, shot.png, { mode: 0o600 });
      const finalUrl = shot.finalUrl || options.url;
      session.onSaved?.({ dirName: session.dirName, fileName, path: file, url: finalUrl, width: shot.width, height: shot.height });
      reply(res, 200, {
        path: file, width: shot.width, height: shot.height, finalUrl,
        blocked: shot.blocked || [], truncated: Boolean(shot.truncated), remaining: settings.perTurn - session.count,
        data: shot.png.toString('base64'), mimeType: 'image/png',
      });
    } catch (error) {
      reply(res, error.status || 500, { error: error.status ? error.message : '화면을 찍지 못했습니다.' });
    }
  }

  // 오래된 캡처 폴더를 지웁니다(기본 7일). 서버 시작 때 한 번 부릅니다.
  async function prune(maxAgeMs = 7 * 24 * 60 * 60 * 1000) {
    const names = await readdir(root).catch(() => []);
    const now = Date.now();
    let removed = 0;
    for (const name of names) {
      const path = join(root, name);
      const info = await stat(path).catch(() => null);
      if (!info?.isDirectory() || now - info.mtimeMs < maxAgeMs) continue;
      await rm(path, { recursive: true, force: true }).catch(() => {});
      removed++;
    }
    return removed;
  }

  return { open, handle, prune, root, active: () => sessions.size };
}
