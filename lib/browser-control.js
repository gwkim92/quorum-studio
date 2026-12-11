// 인터랙티브 로컬 브라우저(quorum_browser_*) 서비스입니다.
// 턴마다 격리된 localhost 전용 headless Chrome 세션을 유지하며 클릭·입력·DOM·콘솔/네트워크 에러 수집을 지원합니다.
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { mkdir, mkdtemp, rm, rmdir, writeFile } from 'node:fs/promises';
import { lookup as dnsLookup } from 'node:dns/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readJsonBody, replyJson } from './mcp-http.js';
import { abortable, allowedRequest, checkCaptureUrl, chromeArgs, findChrome, pipeClient, pngSize } from './screen-capture.js';

export const browserServer = 'quorum';
export const browserTools = Object.freeze([
  'quorum_browser_open',
  'quorum_browser_click',
  'quorum_browser_type',
  'quorum_browser_inspect',
  'quorum_browser_eval',
]);
export const browserClaudeTools = Object.freeze(browserTools.map(name => `mcp__${browserServer}__${name}`));
export const browserLimits = Object.freeze({
  perTurn: 40,
  timeoutMs: 30000,
  width: [320, 2560, 1280],
  height: [320, 2000, 800],
  waitMs: [0, 10000, 400],
});
export const browserInstruction = [
  '웹 UI나 페이지를 실제로 열어 눌러 보고 입력하며 콘솔·네트워크 오류까지 검증할 때는 Quorum MCP 도구',
  '(quorum_browser_open, quorum_browser_click, quorum_browser_type, quorum_browser_inspect, quorum_browser_eval)를 사용하세요.',
  'localhost 개발 서버는 바로 열 수 있고, 외부 https:// 사이트는 사용자 승인 후 열 수 있습니다. 먼저 quorum_browser_open으로 주소를 여세요.',
  '단, quorum_browser_*는 로그인 세션이 없는 headless Chrome이므로 GitHub PR·Actions·CI 조회나 비공개 API 확인에 쓰지 말고 gh CLI(gh run/pr/workflow)를 우선 사용하세요.',
  '비공개 저장소에서 gh가 404를 반환하면 gh auth status로 다른 로그인 계정을 확인한 뒤 GH_TOKEN="$(gh auth token -u <계정>)" gh ... 형태로 조회하되, 토큰 값은 절대 출력하지 마세요.',
].join(' ');

export const headedBrowserInstruction = [
  '이 방은 에이전트 전용 Chrome 창(CDP 독립 가상 마우스) 모드가 켜져 있습니다.',
  '웹 페이지 이동·클릭·입력·확인은 모두 Quorum MCP 브라우저 도구(quorum_browser_open, quorum_browser_click, quorum_browser_type, quorum_browser_inspect, quorum_browser_eval)를 사용하세요.',
  '사용자의 실제 마우스 커서나 활성 창 포커스를 뺏지 않고 전용 Chrome 창 안에서 독립 가상 커서로 동작하며, 방별 로그인 세션이 유지됩니다.',
  'GitHub PR·Actions·CI 조회나 비공개 저장소 API 확인은 gh CLI(gh run/pr/workflow)를 우선 사용하세요.',
].join(' ');

const cursorOverlayBootstrap = `(() => {
  if (window.__quorumCursor) return;
  const colors = { anti: '#3b82f6', claude: '#ea580c', codex: '#8b5cf6' };
  let wrap = null;
  let badge = null;
  let arrowPath = null;
  let timer = 0;
  function ensure() {
    if (wrap && wrap.isConnected) return wrap;
    const root = document.body || document.documentElement;
    if (!root) return null;
    wrap = document.createElement('div');
    wrap.id = '__quorum_agent_cursor__';
    wrap.style.position = 'fixed';
    wrap.style.left = '0px';
    wrap.style.top = '0px';
    wrap.style.pointerEvents = 'none';
    wrap.style.zIndex = '2147483647';
    wrap.style.transition = 'transform 140ms cubic-bezier(0.22, 1, 0.36, 1), opacity 180ms ease';
    wrap.style.opacity = '0';
    wrap.style.transform = 'translate3d(0px, 0px, 0)';
    const ns = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(ns, 'svg');
    svg.setAttribute('width', '22');
    svg.setAttribute('height', '22');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.style.display = 'block';
    svg.style.filter = 'drop-shadow(0 1px 2px rgba(0,0,0,0.45))';
    arrowPath = document.createElementNS(ns, 'path');
    arrowPath.setAttribute('d', 'M4 2L19 13L11.5 14.5L8.5 21.5L4 2Z');
    arrowPath.setAttribute('fill', '#10a37f');
    arrowPath.setAttribute('stroke', '#ffffff');
    arrowPath.setAttribute('stroke-width', '1.6');
    arrowPath.setAttribute('stroke-linejoin', 'round');
    svg.appendChild(arrowPath);
    badge = document.createElement('span');
    badge.style.display = 'inline-block';
    badge.style.marginLeft = '12px';
    badge.style.marginTop = '-4px';
    badge.style.padding = '2px 7px';
    badge.style.borderRadius = '999px';
    badge.style.font = '600 11px/1.3 system-ui, -apple-system, sans-serif';
    badge.style.color = '#ffffff';
    badge.style.background = '#10a37f';
    badge.style.boxShadow = '0 1px 3px rgba(0,0,0,0.3)';
    badge.textContent = 'Quorum';
    wrap.appendChild(svg);
    wrap.appendChild(badge);
    root.appendChild(wrap);
    return wrap;
  }
  function pulse(x, y, color) {
    const root = document.body || document.documentElement;
    if (!root) return;
    const ring = document.createElement('div');
    ring.style.position = 'fixed';
    ring.style.left = (x - 10) + 'px';
    ring.style.top = (y - 10) + 'px';
    ring.style.width = '20px';
    ring.style.height = '20px';
    ring.style.borderRadius = '999px';
    ring.style.border = '2px solid ' + color;
    ring.style.pointerEvents = 'none';
    ring.style.zIndex = '2147483646';
    ring.style.opacity = '0.9';
    ring.style.transform = 'scale(0.6)';
    ring.style.transition = 'transform 380ms ease-out, opacity 380ms ease-out';
    root.appendChild(ring);
    requestAnimationFrame(() => {
      ring.style.transform = 'scale(2.1)';
      ring.style.opacity = '0';
    });
    setTimeout(() => { try { ring.remove(); } catch {} }, 420);
  }
  window.__quorumCursor = {
    move(x, y, opts = {}) {
      const el = ensure();
      if (!el || !Number.isFinite(x) || !Number.isFinite(y)) return;
      const color = colors[opts.agent] || '#10a37f';
      if (arrowPath) arrowPath.setAttribute('fill', color);
      if (badge) {
        badge.style.background = color;
        badge.textContent = opts.label || opts.agent || 'Quorum';
      }
      el.style.opacity = '1';
      el.style.transform = 'translate3d(' + Math.round(x) + 'px, ' + Math.round(y) + 'px, 0)';
      if (opts.click) pulse(Math.round(x), Math.round(y), color);
      clearTimeout(timer);
      timer = setTimeout(() => { if (wrap) wrap.style.opacity = '0.28'; }, 4000);
    },
  };
})();`;

const scriptPath = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
const browserError = (status, message) => Object.assign(Error(message), { status });
const delay = (ms, signal) => new Promise((resolve, reject) => {
  const timer = setTimeout(resolve, ms);
  signal?.addEventListener('abort', () => { clearTimeout(timer); reject(signal.reason); }, { once: true });
});

// IPv4 주소 앞 두 칸을 받아 사설·루프백·링크 로컬·공유(CGNAT)·멀티캐스트·예약 대역이면 true입니다.
function privateV4(a, b) {
  if (a === 0 || a === 10 || a === 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 168) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a >= 224) return true;
  return false;
}

// IPv6 표기를 16바이트로 바꿉니다(::, 끝의 IPv4 점 표기 포함). 형식이 틀리면 null입니다.
function parseIpv6(text) {
  let host = String(text || '').toLowerCase();
  const zone = host.indexOf('%');
  if (zone >= 0) host = host.slice(0, zone);
  if (!host.includes(':')) return null;
  let tail = [];
  const dotted = /(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/u.exec(host);
  if (dotted) {
    const parts = dotted.slice(1).map(Number);
    if (parts.some(n => n > 255)) return null;
    tail = [(parts[0] << 8) | parts[1], (parts[2] << 8) | parts[3]];
    const prefix = host.slice(0, dotted.index);
    if (prefix.endsWith('::')) host = prefix;
    else if (prefix.endsWith(':')) host = prefix.slice(0, -1);
    else return null;
  }
  const halves = host.split('::');
  if (halves.length > 2) return null;
  const toWords = part => (part ? part.split(':') : []).map(word => (/^[0-9a-f]{1,4}$/u.test(word) ? parseInt(word, 16) : NaN));
  const head = toWords(halves[0]);
  const rest = halves.length === 2 ? toWords(halves[1]) : [];
  if ([...head, ...rest].some(Number.isNaN)) return null;
  const total = head.length + rest.length + tail.length;
  let words;
  if (halves.length === 2) {
    if (total > 7) return null;
    words = [...head, ...new Array(8 - total).fill(0), ...rest, ...tail];
  } else {
    if (total !== 8) return null;
    words = [...head, ...tail];
  }
  return words;
}

// IP 주소 문자열(IPv4·IPv6)이 외부 브라우저가 닿으면 안 되는 주소인지 판정합니다.
// IPv6 안에 IPv4를 품은 표기(매핑 ::ffff:, 호환 ::, NAT64 64:ff9b::, 6to4 2002::)는 안의 IPv4로 다시 판정합니다.
export function isPrivateAddress(address) {
  const host = String(address || '').replace(/^\[|\]$/gu, '').toLowerCase();
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/u.exec(host);
  if (v4) {
    const parts = v4.slice(1).map(Number);
    if (parts.some(n => n > 255)) return true;
    return privateV4(parts[0], parts[1]);
  }
  const words = parseIpv6(host);
  if (!words) return false;
  const embedded = (hi, lo) => privateV4(hi >> 8, hi & 0xff) || (hi === 0 && lo === 0);
  const zeroUntil = n => words.slice(0, n).every(word => word === 0);
  if (words.every(word => word === 0)) return true; // ::
  if (zeroUntil(7) && words[7] === 1) return true; // ::1
  if (zeroUntil(5) && words[5] === 0xffff) return embedded(words[6], words[7]); // ::ffff:a.b.c.d
  if (zeroUntil(6)) return embedded(words[6], words[7]); // ::a.b.c.d(옛 호환 표기)
  if (words[0] === 0x64 && words[1] === 0xff9b) {
    if (words[2] === 1) return true; // 64:ff9b:1::/48 사설 NAT64
    if (words.slice(2, 6).every(word => word === 0)) return embedded(words[6], words[7]);
  }
  if (words[0] === 0x2002) return embedded(words[1], words[2]); // 6to4
  if (words[0] === 0x2001 && words[1] === 0) return true; // Teredo: 안의 주소를 믿을 수 없어 막습니다.
  const first = words[0];
  if ((first & 0xfe00) === 0xfc00) return true; // fc00::/7 고유 로컬
  if ((first & 0xffc0) === 0xfe80 || (first & 0xffc0) === 0xfec0) return true; // 링크 로컬·옛 사이트 로컬
  if ((first & 0xff00) === 0xff00) return true; // 멀티캐스트
  return false;
}

function isPrivateOrLocalHost(hostname) {
  const host = String(hostname || '').replace(/^\[|\]$/gu, '').toLowerCase().replace(/\.$/u, '');
  if (!host) return true;
  if (host === 'localhost' || host.endsWith('.localhost') || host.endsWith('.local') || host.endsWith('.internal')) return true;
  if (/^\d+$/u.test(host) || /^0x[\da-f]+$/iu.test(host)) return true;
  if (/^[\d.]+$/u.test(host) || host.includes(':')) return isPrivateAddress(host) || (host.includes(':') && !parseIpv6(host));
  return false;
}

const lookupCacheMs = 5 * 1000;
// 주소의 이름을 DNS로 풀어 'public' | 'private' | 'unresolved'로 판정합니다. 풀린 주소 가운데 하나라도 사설·루프백이면 'private'입니다.
// lookup은 시험에서 바꿔 끼울 수 있습니다. 결과는 5초 동안 기억합니다.
export function createHostResolver({ lookup = dnsLookup, now = () => Date.now() } = {}) {
  const cache = new Map();
  return async function checkHost(hostname) {
    const host = String(hostname || '').replace(/^\[|\]$/gu, '').toLowerCase().replace(/\.$/u, '');
    if (isPrivateOrLocalHost(host)) return 'private';
    if (/^[\d.]+$/u.test(host) || host.includes(':')) return 'public';
    const hit = cache.get(host);
    if (hit && hit.until > now()) return hit.value;
    let value;
    try {
      const found = await lookup(host, { all: true, verbatim: true });
      const list = (Array.isArray(found) ? found : [found]).filter(Boolean);
      value = !list.length ? 'unresolved' : list.some(item => isPrivateAddress(item.address ?? item)) ? 'private' : 'public';
    } catch {
      value = 'unresolved';
    }
    cache.set(host, { value, until: now() + lookupCacheMs });
    if (cache.size > 500) cache.delete(cache.keys().next().value);
    return value;
  };
}

export function checkExternalUrl(rawUrl, blockedPorts = []) {
  if (typeof rawUrl !== 'string' || !rawUrl.trim() || rawUrl.length > 2000) {
    throw browserError(400, '열 주소(url)를 입력하세요.');
  }
  let url;
  try { url = new URL(rawUrl.trim()); } catch { throw browserError(400, '주소 형식을 확인하세요.'); }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw browserError(400, 'http 또는 https 주소만 열 수 있습니다.');
  }
  if (url.username || url.password) {
    throw browserError(403, '인증 정보가 포함된 URL은 열 수 없습니다.');
  }
  if (isPrivateOrLocalHost(url.hostname)) {
    throw browserError(403, '사설망·메타데이터 주소는 외부 브라우저로 열 수 없습니다.');
  }
  const port = Number(url.port || (url.protocol === 'https:' ? 443 : 80));
  if (Array.isArray(blockedPorts) && blockedPorts.includes(port)) {
    throw browserError(403, 'Quorum 앱 포트는 열 수 없습니다.');
  }
  return { url: url.href, origin: url.origin, external: true };
}

function tryExternalRequest(rawUrl, blockedPorts) {
  try {
    return checkExternalUrl(rawUrl, blockedPorts);
  } catch {
    return null;
  }
}

export function shouldAllowBrowserRequest({
  url,
  resourceType = '',
  isMainFrame = false,
  currentOriginIsExternal = false,
  allowedOrigins = new Set(),
  selfPorts = [],
}) {
  try {
    const parsed = new URL(url);
    if (parsed.protocol === 'data:' || parsed.protocol === 'blob:' || parsed.href === 'about:blank') return true;
  } catch {
    return false;
  }
  if (!currentOriginIsExternal) {
    return allowedRequest(url, selfPorts);
  }
  // 외부 사이트가 열려 있을 때는 로컬호스트(다른 개발 서버·DB 어드민 포함)로의 SSRF 요청을 전면 차단합니다.
  const ext = tryExternalRequest(url, selfPorts);
  if (!ext) return false;
  if (isMainFrame) return Boolean(allowedOrigins?.has(ext.origin));
  return true;
}

function checkDim(name, value, label) {
  const [min, max, fallback] = browserLimits[name];
  if (value === undefined || value === null) return fallback;
  if (!Number.isInteger(value) || value < min || value > max) {
    throw browserError(400, `${label} ${min}~${max} 사이 정수로 입력하세요.`);
  }
  return value;
}

export function validateBrowserAction(tool, args = {}, { blockedPorts = [], allowExternal = false } = {}) {
  if (typeof tool !== 'string' || !browserTools.includes(tool)) {
    throw browserError(400, `지원하지 않는 브라우저 도구입니다: ${String(tool)}`);
  }
  if (!args || Array.isArray(args) || typeof args !== 'object') {
    throw browserError(400, '브라우저 도구 인자(args) 형식을 확인하세요.');
  }
  const waitMs = checkDim('waitMs', args.waitMs, '대기 시간(waitMs)은');
  const capture = args.capture !== false;

  switch (tool) {
    case 'quorum_browser_open': {
      let target;
      try {
        target = { url: checkCaptureUrl(args.url, blockedPorts), external: false, origin: new URL(args.url.trim()).origin };
      } catch (err) {
        if (allowExternal && /로컬 주소/.test(err.message)) {
          target = checkExternalUrl(args.url, blockedPorts);
        } else {
          throw err;
        }
      }
      return {
        tool,
        args: {
          url: target.url,
          origin: target.origin,
          external: target.external,
          width: checkDim('width', args.width, '너비(width)는'),
          height: checkDim('height', args.height, '높이(height)는'),
          waitMs,
        },
      };
    }
    case 'quorum_browser_click': {
      const hasSelector = typeof args.selector === 'string' && args.selector.trim().length > 0;
      const hasCoords = typeof args.x === 'number' && Number.isFinite(args.x) && typeof args.y === 'number' && Number.isFinite(args.y);
      if (!hasSelector && !hasCoords) {
        throw browserError(400, '클릭할 selector 또는 좌표(x, y)를 지정하세요.');
      }
      if (hasSelector && args.selector.trim().length > 400) throw browserError(400, 'selector는 400자 이하로 입력하세요.');
      if (hasCoords && (args.x < 0 || args.y < 0 || args.x > 10000 || args.y > 20000)) {
        throw browserError(400, '클릭 좌표 범위를 확인하세요.');
      }
      return {
        tool,
        args: {
          ...(hasSelector && { selector: args.selector.trim() }),
          ...(hasCoords && { x: args.x, y: args.y }),
          waitMs,
          capture,
        },
      };
    }
    case 'quorum_browser_type': {
      if (typeof args.text !== 'string' || args.text.length > 4000) {
        throw browserError(400, '입력할 text는 4,000자 이하 문자열이어야 합니다.');
      }
      const selector = typeof args.selector === 'string' && args.selector.trim() ? args.selector.trim() : undefined;
      if (selector && selector.length > 400) throw browserError(400, 'selector는 400자 이하로 입력하세요.');
      if (!selector && !args.text.length) throw browserError(400, '입력할 text 또는 selector를 지정하세요.');
      return {
        tool,
        args: {
          ...(selector && { selector }),
          text: args.text,
          replace: args.replace !== false,
          submit: args.submit === true,
          waitMs,
          capture,
        },
      };
    }
    case 'quorum_browser_inspect':
      return {
        tool,
        args: {
          fullPage: args.fullPage === true,
          clearErrors: args.clearErrors === true,
          capture,
        },
      };
    case 'quorum_browser_eval': {
      if (typeof args.expression !== 'string' || !args.expression.trim() || args.expression.length > 2000) {
        throw browserError(400, '실행할 JavaScript expression은 1~2,000자로 입력하세요.');
      }
      return { tool, args: { expression: args.expression.trim() } };
    }
  }
}

function limiter() {
  let tail = Promise.resolve();
  return task => {
    const run = tail.then(task, task);
    tail = run.catch(() => {});
    return run;
  };
}

export function createBrowserService({ dataDir, endpoint, blockedPorts = () => [], chromeBin, limits = {}, checkHost = createHostResolver() }) {
  const settings = { ...browserLimits, ...limits };
  const root = join(dataDir, 'captures');
  const profilesRoot = join(dataDir, 'browser-profiles');
  const sessions = new Map();
  const roomBrowsers = new Map();
  const serialize = limiter();

  function safeRoomDir(roomId) {
    return String(roomId || '').replace(/[^\w-]/gu, '').slice(0, 64) || 'room';
  }

  async function launchSessionChrome(session, selfPorts) {
    const chrome = await findChrome(chromeBin ?? process.env.QUORUM_CHROME_BIN);
    if (!chrome) throw browserError(503, 'Chrome을 찾지 못했습니다. Google Chrome을 설치하거나 QUORUM_CHROME_BIN에 실행 파일 경로를 지정하세요.');
    const headed = Boolean(session.headed);
    const persistent = Boolean(headed && session.roomId);
    const allowExternal = Boolean(session.allowExternal || headed);
    let profile;
    if (persistent) {
      profile = join(profilesRoot, safeRoomDir(session.roomId));
      await mkdir(profile, { recursive: true, mode: 0o700 });
    } else {
      profile = await mkdtemp(join(tmpdir(), 'quorum-browser-'));
    }
    const child = spawn(chrome, chromeArgs(profile, { allowExternal, headed }), { stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'], detached: true });
    let stderr = '';
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', chunk => { stderr = (stderr + chunk).slice(-1500); });
    const exited = new Promise(resolve => {
      child.once('exit', resolve);
      child.once('error', resolve);
    });
    const cdp = pipeClient(child);
    const consoleErrors = [];
    const pageErrors = [];
    const networkErrors = [];
    const blocked = [];
    let blockedNavigation = '';
    let mainFrame = '';
    let loadResolvers = [];
    let activeSession = session;
    const persisted = {
      opened: Boolean(session.opened),
      lastUrl: session.lastUrl || '',
      currentOriginIsExternal: Boolean(session.currentOriginIsExternal),
      allowedOrigins: new Set(session.allowedOrigins || []),
    };

    let targetId = '';
    let sessionId = '';
    let targetDead = false;
    let handle = null;
    const waitLoad = async timeout => {
      await Promise.race([
        new Promise(resolve => loadResolvers.push(resolve)),
        delay(timeout),
      ]);
    };

    try {
      const spawnError = new Promise((_, reject) => {
        child.once('error', error => reject(browserError(503, 'Chrome을 실행하지 못했습니다: ' + error.message)));
      });
      const init = (async () => {
        if (headed) {
          await cdp.send('Target.setDiscoverTargets', { discover: true }).catch(() => {});
          const listed = await cdp.send('Target.getTargets').catch(() => null);
          const existingPage = (listed?.targetInfos || []).find(t => t.type === 'page');
          if (existingPage?.targetId) targetId = existingPage.targetId;
        }
        if (!targetId) {
          ({ targetId } = await cdp.send('Target.createTarget', { url: 'about:blank' }));
        }
        ({ sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true }));
        const page = (method, params) => cdp.send(method, params, sessionId);

        cdp.on(message => {
          if (
            (message.method === 'Target.detachedFromTarget' && sessionId && message.params?.sessionId === sessionId)
            || (message.method === 'Target.targetDestroyed' && targetId && message.params?.targetId === targetId)
          ) {
            targetDead = true;
            if (activeSession?.browser === handle) activeSession.browser = null;
            if (persistent && handle && roomBrowsers.get(session.roomId) === handle) {
              roomBrowsers.delete(session.roomId);
            }
            handle?.close?.().catch(() => {});
            return;
          }
          if (message.sessionId !== sessionId) return;
          if (message.method === 'Page.loadEventFired') {
            const waiters = loadResolvers;
            loadResolvers = [];
            for (const fn of waiters) fn();
          } else if (message.method === 'Runtime.consoleAPICalled') {
            const type = message.params?.type;
            if (type === 'error' || type === 'warning') {
              const text = (message.params.args || []).map(a => a.value ?? a.description ?? a.type).join(' ').slice(0, 300);
              if (text && consoleErrors.length < 40) consoleErrors.push(`[${type}] ${text}`);
            }
          } else if (message.method === 'Runtime.exceptionThrown') {
            const details = message.params?.exceptionDetails;
            const msg = details?.exception?.description || details?.text || 'Uncaught exception';
            if (pageErrors.length < 40) pageErrors.push(String(msg).slice(0, 300));
          } else if (message.method === 'Network.loadingFailed') {
            const { errorText, canceled } = message.params || {};
            if (!canceled && errorText && networkErrors.length < 40) networkErrors.push(`${errorText}`);
          } else if (message.method === 'Network.webSocketCreated') {
            // CDP 요청 가로채기(Fetch)는 WebSocket을 거치지 않습니다. 외부 사이트를 연 동안 사설·루프백 주소로 가는 WebSocket이 생기면
            // 막힌 것으로 기록해 이번 조작을 실패로 돌리고 페이지를 비웁니다(연결 시작 자체를 미리 막지는 못합니다).
            const external = Boolean(activeSession?.currentOriginIsExternal ?? persisted.currentOriginIsExternal);
            const wsUrl = String(message.params?.url || '');
            let wsHost = '';
            try { wsHost = new URL(wsUrl).hostname; } catch {}
            if (external && wsHost) {
              checkHost(wsHost).then(verdict => {
                if (verdict === 'public') return;
                if (blocked.length < 40) blocked.push(wsUrl.slice(0, 240));
                blockedNavigation ||= wsUrl.slice(0, 240);
                page('Page.navigate', { url: 'about:blank' }).catch(() => {});
              }, () => {});
            }
          } else if (message.method === 'Network.responseReceived') {
            const resp = message.params?.response;
            if (resp && resp.status >= 400 && networkErrors.length < 40) {
              networkErrors.push(`HTTP ${resp.status} ${resp.url?.slice(0, 200) || ''}`);
            }
          } else if (message.method === 'Fetch.requestPaused') {
            const { requestId, request, resourceType, frameId } = message.params;
            const isMainDoc = resourceType === 'Document' && (!mainFrame || frameId === mainFrame);
            const external = Boolean(activeSession?.currentOriginIsExternal ?? persisted.currentOriginIsExternal);
            const finish = allow => {
              if (allow) {
                page('Fetch.continueRequest', { requestId }).catch(() => {});
                return;
              }
              if (blocked.length < 40) blocked.push(request.url.slice(0, 240));
              if (isMainDoc) blockedNavigation ||= request.url.slice(0, 240);
              page('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' }).catch(() => {});
            };
            const allowed = shouldAllowBrowserRequest({
              url: request.url,
              resourceType,
              isMainFrame: isMainDoc,
              currentOriginIsExternal: external,
              allowedOrigins: activeSession?.allowedOrigins || persisted.allowedOrigins,
              selfPorts,
            });
            if (!allowed || !external) return finish(allowed);
            // 외부 사이트를 연 동안에는 이름을 풀어 나온 주소까지 확인합니다.
            let host = '';
            try {
              const parsed = new URL(request.url);
              if (parsed.protocol === 'http:' || parsed.protocol === 'https:') host = parsed.hostname;
            } catch {}
            if (!host) return finish(true);
            checkHost(host).then(verdict => finish(verdict === 'public'), () => finish(false));
          }
        });

        await page('Fetch.enable', { patterns: [{ urlPattern: '*', requestStage: 'Request' }] });
        await page('Page.enable');
        if (headed) {
          await page('Page.addScriptToEvaluateOnNewDocument', { source: cursorOverlayBootstrap }).catch(() => {});
        }
        await page('Runtime.enable');
        await page('Network.enable');
        const tree = await page('Page.getFrameTree');
        mainFrame = tree.frameTree?.frame?.id || '';

        handle = {
          allowExternal,
          headed,
          persistent,
          targetId,
          persisted,
          cdp,
          page,
          waitLoad,
          state: { consoleErrors, pageErrors, networkErrors, blocked },
          setSession(nextSession) {
            activeSession = nextSession;
            persisted.opened = Boolean(persisted.opened || nextSession?.opened);
            if (nextSession?.lastUrl) persisted.lastUrl = nextSession.lastUrl;
            if (nextSession?.currentOriginIsExternal) persisted.currentOriginIsExternal = true;
            if (nextSession?.allowedOrigins) {
              for (const o of nextSession.allowedOrigins) persisted.allowedOrigins.add(o);
              for (const o of persisted.allowedOrigins) nextSession.allowedOrigins.add(o);
            }
          },
          syncFromSession(curr) {
            if (!curr) return;
            persisted.opened = Boolean(curr.opened);
            persisted.lastUrl = curr.lastUrl || persisted.lastUrl;
            persisted.currentOriginIsExternal = Boolean(curr.currentOriginIsExternal);
            for (const o of curr.allowedOrigins || []) persisted.allowedOrigins.add(o);
          },
          getBlockedNav: () => blockedNavigation,
          clearBlockedNav: () => { blockedNavigation = ''; },
          clearErrors: () => {
            consoleErrors.length = 0;
            pageErrors.length = 0;
            networkErrors.length = 0;
            blocked.length = 0;
          },
          close: async () => {
            if (persistent && roomBrowsers.get(session.roomId) === handle) roomBrowsers.delete(session.roomId);
            cdp.send('Browser.close').catch(() => {});
            const killer = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL'); } catch {} }, 1200);
            if (child.exitCode === null && child.pid) await Promise.race([exited, delay(1500).catch(() => {})]);
            clearTimeout(killer);
            try { process.kill(-child.pid, 'SIGKILL'); } catch {}
            cdp.fail(Error('closed'));
            if (!persistent) {
              await rm(profile, { recursive: true, force: true, maxRetries: 3 }).catch(() => {});
            }
          },
          isAlive: () => !targetDead && child.exitCode === null && !child.killed,
          getStderr: () => stderr,
        };
        if (persistent) {
          roomBrowsers.set(session.roomId, handle);
          exited.then(() => {
            if (roomBrowsers.get(session.roomId) === handle) roomBrowsers.delete(session.roomId);
          });
        }
        return handle;
      })();

      session.browser = await abortable(Promise.race([init, spawnError]), session.controller.signal);
      return session.browser;
    } catch (error) {
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
      cdp.fail(Error('failed'));
      if (!persistent) {
        await rm(profile, { recursive: true, force: true, maxRetries: 3 }).catch(() => {});
      }
      if (error.status) throw error;
      throw browserError(502, '브라우저 세션을 시작하지 못했습니다: ' + (error.message || 'Chrome 오류'));
    }
  }

  async function ensureBrowser(session, selfPorts) {
    if (session.headed && session.roomId) {
      const existing = roomBrowsers.get(session.roomId);
      if (existing?.isAlive()) {
        const probeOk = await Promise.race([
          existing.cdp.send('Target.getTargetInfo', { targetId: existing.targetId }).then(() => true, () => false),
          delay(800).then(() => false),
        ]);
        if (probeOk) {
          existing.setSession(session);
          session.browser = existing;
          return existing;
        }
      }
      if (existing) await existing.close().catch(() => {});
    }
    if (session.browser?.isAlive() && (!session.allowExternal || session.browser.allowExternal)) return session.browser;
    if (session.browser) await session.browser.close().catch(() => {});
    session.browser = null;
    return launchSessionChrome(session, selfPorts);
  }

  async function saveShot(session, page, { width = 1280, height = 800, fullPage = false } = {}) {
    let shotHeight = height;
    let truncated = false;
    if (fullPage) {
      const metrics = await page('Page.getLayoutMetrics');
      const content = Math.ceil((metrics.cssContentSize || metrics.contentSize)?.height || height);
      shotHeight = Math.min(Math.max(height, content), 10000);
      truncated = content > 10000;
    }
    const shot = await page('Page.captureScreenshot', {
      format: 'png',
      captureBeyondViewport: fullPage,
      ...(fullPage && { clip: { x: 0, y: 0, width, height: shotHeight, scale: 1 } }),
    });
    const png = Buffer.from(shot.data, 'base64');
    session.shotCount += 1;
    const fileName = `browser-${String(session.shotCount).padStart(2, '0')}.png`;
    const filePath = join(session.dir, fileName);
    await writeFile(filePath, png, { mode: 0o600 });
    const size = pngSize(png) || { width, height: shotHeight };
    const history = await page('Page.getNavigationHistory').catch(() => null);
    const currentUrl = history?.entries?.[history.currentIndex]?.url || '';
    session.onSaved?.({
      dirName: session.dirName,
      fileName,
      path: filePath,
      url: currentUrl,
      label: `브라우저 (${size.width}×${size.height})`,
      width: size.width,
      height: size.height,
    });
    return { png, fileName, filePath, currentUrl, width: size.width, height: size.height, truncated };
  }

  async function inspectDom(page) {
    const res = await page('Runtime.evaluate', {
      expression: `(() => {
        const title = document.title || '';
        const url = location.href;
        const text = (document.body?.innerText || '').replace(/\\n{3,}/g, '\\n\\n').trim().slice(0, 2400);
        const els = [...document.querySelectorAll('a[href],button,input,select,textarea,[role="button"]')]
          .map(el => {
            const r = el.getBoundingClientRect();
            if (r.width <= 0 || r.height <= 0) return null;
            const style = getComputedStyle(el);
            if (style.visibility === 'hidden' || style.display === 'none') return null;
            const label = (el.innerText || el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.name || el.id || el.tagName).replace(/\\s+/g, ' ').trim().slice(0, 60);
            return {
              tag: el.tagName.toLowerCase(),
              ...(el.id && { id: el.id }),
              ...(el.type && { type: el.type }),
              label,
              x: Math.round(r.left + r.width / 2),
              y: Math.round(r.top + r.height / 2),
            };
          })
          .filter(Boolean)
          .slice(0, 35);
        return { title, url, text, interactive: els };
      })()`,
      returnByValue: true,
    });
    return res.result?.value || { title: '', url: '', text: '', interactive: [] };
  }

  async function moveVirtualCursor(page, pt, session, click = false) {
    if (!session.headed || !pt) return;
    await page('Runtime.evaluate', {
      expression: `(() => {
        if (!window.__quorumCursor) { ${cursorOverlayBootstrap} }
        window.__quorumCursor?.move(${Number(pt.x)}, ${Number(pt.y)}, ${JSON.stringify({
          agent: session.agentId || '',
          label: session.agentName || 'Quorum',
          click,
        })});
      })()`,
    }).catch(() => {});
  }

  async function open({ label = 'turn', roomId = '', headed = false, agentId = '', agentName = '', onAction, onSaved, onLive, requestApproval, isOriginApproved } = {}) {
    const token = randomBytes(32).toString('base64url');
    const stamp = new Date().toISOString().replace(/[-:]/gu, '').replace(/\..*$/u, '');
    const dirName = `${stamp}-${String(label).replace(/[^\w-]/gu, '').slice(0, 32) || 'turn'}-brw-${token.slice(0, 6)}`;
    const dir = join(root, dirName);
    await mkdir(dir, { recursive: true, mode: 0o700 });
    const controller = new AbortController();
    const existing = headed && roomId ? roomBrowsers.get(roomId) : null;
    const aliveExisting = existing?.isAlive() ? existing : null;
    const session = {
      token, dir, dirName, roomId, headed: Boolean(headed), agentId, agentName,
      count: 0, shotCount: 0, width: 1280, height: 800,
      lastUrl: aliveExisting?.persisted?.lastUrl || '',
      opened: Boolean(aliveExisting?.persisted?.opened),
      browser: aliveExisting || null,
      allowExternal: Boolean(headed),
      currentOriginIsExternal: Boolean(aliveExisting?.persisted?.currentOriginIsExternal),
      allowedOrigins: new Set(aliveExisting?.persisted?.allowedOrigins || []),
      controller, onAction, onSaved, onLive, requestApproval, isOriginApproved,
    };
    if (aliveExisting) aliveExisting.setSession(session);
    sessions.set(token, session);
    return {
      token, dir, dirName,
      mcp: {
        command: process.execPath, args: [scriptPath], script: scriptPath,
        env: { QUORUM_BROWSER_URL: endpoint(), QUORUM_BROWSER_TOKEN: token },
      },
      async close() {
        if (sessions.get(token) !== session) return;
        sessions.delete(token);
        session.onLive?.({ phase: 'closed', url: session.lastUrl, at: new Date().toISOString() });
        controller.abort();
        if (session.browser) {
          if (session.browser.persistent) {
            session.browser.syncFromSession?.(session);
          } else {
            await session.browser.close().catch(() => {});
          }
        }
        await rmdir(dir).catch(() => {});
      },
    };
  }

  async function handle(req, res) {
    try {
      if (req.headers.origin || req.headers['sec-fetch-site']) throw browserError(403, '이 주소는 Quorum 도구만 사용할 수 있습니다.');
      if (req.method !== 'POST') throw browserError(405, '지원하지 않는 요청입니다.');
      const token = /^Bearer ([\w-]{20,100})$/u.exec(req.headers.authorization || '')?.[1];
      const session = token && sessions.get(token);
      if (!session) throw browserError(401, '브라우저 제어 권한이 없거나 만료되었습니다.');

      const selfPorts = blockedPorts();
      const raw = await readJsonBody(req, 32000, browserError);
      const { tool, args } = validateBrowserAction(raw.tool, raw.args || {}, {
        blockedPorts: selfPorts,
        allowExternal: Boolean(session.requestApproval || session.isOriginApproved),
      });
      if (session.count >= settings.perTurn) throw browserError(429, `한 턴에 브라우저 조작은 ${settings.perTurn}회까지 실행할 수 있습니다.`);
      session.count += 1;

      const reqCtrl = new AbortController();
      const signal = AbortSignal.any([session.controller.signal, reqCtrl.signal]);
      const onClose = () => { if (!res.writableEnded) reqCtrl.abort(); };
      res.on('close', onClose);
      try {
        if (tool === 'quorum_browser_open' && args.external) {
          const verdict = await checkHost(new URL(args.url).hostname);
          if (verdict === 'private') throw browserError(403, '이 주소는 사설망·루프백 주소로 연결되어 외부 브라우저로 열 수 없습니다.');
          if (verdict !== 'public') throw browserError(502, '주소의 이름을 찾지 못했습니다. 주소와 인터넷 연결을 확인하세요.');
          const already = session.allowedOrigins.has(args.origin) || Boolean(session.isOriginApproved?.(args.origin));
          if (!already) {
            if (typeof session.requestApproval !== 'function') {
              throw browserError(403, '승인되지 않은 외부 사이트는 열 수 없습니다: ' + args.origin);
            }
            const ok = await session.requestApproval({
              kind: 'browser',
              server: '외부 브라우저',
              tool: args.origin,
              toolId: args.origin,
            }, signal);
            if (!ok) throw browserError(403, '외부 사이트 열기 요청이 거절되었습니다: ' + args.origin);
          }
          session.allowedOrigins.add(args.origin);
          session.allowExternal = true;
        }

        const out = await serialize(async () => {
        session.controller.signal.throwIfAborted();
        if (session.headed && session.roomId) {
          const existing = roomBrowsers.get(session.roomId);
          if (existing?.isAlive() && existing.persisted.opened) {
            session.opened = true;
            session.lastUrl ||= existing.persisted.lastUrl;
          }
        }
        if (tool !== 'quorum_browser_open' && !session.opened) {
          throw browserError(400, '먼저 quorum_browser_open으로 로컬 웹 주소를 여세요.');
        }

        const br = await ensureBrowser(session, selfPorts);
        const { page, state } = br;
        const detailMap = {
          quorum_browser_open: () => args.url,
          quorum_browser_click: () => args.selector || `(${args.x}, ${args.y})`,
          quorum_browser_type: () => `${args.selector ? args.selector + ' ' : ''}(${args.text.length}자)`,
          quorum_browser_inspect: () => '화면 · 콘솔 검사',
          quorum_browser_eval: () => '스크립트 확인',
        };
        const actionDetail = String(detailMap[tool]?.() || '').slice(0, 80);
        session.onAction?.({ tool, detail: actionDetail });
        session.onLive?.({
          phase: 'acting',
          tool,
          detail: actionDetail,
          url: tool === 'quorum_browser_open' ? args.url : session.lastUrl,
          at: new Date().toISOString(),
        });

        let extraText = '';
        let shot = null;
        let actionPoint = null;

        if (tool === 'quorum_browser_open') {
          br.clearBlockedNav();
          session.currentOriginIsExternal = Boolean(args.external);
          session.width = args.width;
          session.height = args.height;
          if (!session.headed) {
            await page('Emulation.setDeviceMetricsOverride', { width: args.width, height: args.height, deviceScaleFactor: 1, mobile: false });
          } else if (args.width !== 1280 || args.height !== 800) {
            const win = await br.cdp.send('Browser.getWindowForTarget', { targetId: br.targetId }).catch(() => null);
            if (win?.windowId !== undefined) {
              await br.cdp.send('Browser.setWindowBounds', {
                windowId: win.windowId,
                bounds: { width: args.width, height: args.height + 80 },
              }).catch(() => {});
            }
          }
          const nav = await page('Page.navigate', { url: args.url });
          if (br.getBlockedNav()) throw browserError(403, '페이지가 로컬 밖 주소로 이동하려 해 막았습니다: ' + br.getBlockedNav());
          if (nav.errorText) throw browserError(502, `페이지를 열지 못했습니다(${nav.errorText}). 개발 서버 실행 여부를 확인하세요.`);
          await br.waitLoad(Math.min(12000, settings.timeoutMs - 3000));
          if (args.waitMs) await delay(args.waitMs, session.controller.signal);
          if (br.getBlockedNav()) throw browserError(403, '페이지가 로컬 밖 주소로 이동하려 해 막았습니다: ' + br.getBlockedNav());
          session.opened = true;
          br.syncFromSession?.(session);
          shot = await saveShot(session, page, { width: args.width, height: args.height });
        } else if (tool === 'quorum_browser_click') {
          let pt;
          if (args.selector) {
            const evalRes = await page('Runtime.evaluate', {
              expression: `(() => {
                const el = document.querySelector(${JSON.stringify(args.selector)});
                if (!el) return null;
                el.scrollIntoView({ block: 'center', inline: 'center' });
                const r = el.getBoundingClientRect();
                return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
              })()`,
              returnByValue: true,
            });
            pt = evalRes.result?.value;
            if (!pt) throw browserError(404, `선택자 요소를 찾지 못했습니다: ${args.selector}`);
          } else {
            pt = { x: args.x, y: args.y };
          }
          actionPoint = { x: Math.round(pt.x), y: Math.round(pt.y), kind: 'click' };
          await moveVirtualCursor(page, pt, session, true);
          await page('Input.dispatchMouseEvent', { type: 'mouseMoved', x: pt.x, y: pt.y });
          await page('Input.dispatchMouseEvent', { type: 'mousePressed', x: pt.x, y: pt.y, button: 'left', clickCount: 1 });
          await page('Input.dispatchMouseEvent', { type: 'mouseReleased', x: pt.x, y: pt.y, button: 'left', clickCount: 1 });
          if (args.waitMs) await delay(args.waitMs, session.controller.signal);
          if (br.getBlockedNav()) throw browserError(403, '클릭 뒤 로컬 밖 주소로 이동하려 해 막았습니다: ' + br.getBlockedNav());
          if (args.capture) shot = await saveShot(session, page, { width: session.width, height: session.height });
        } else if (tool === 'quorum_browser_type') {
          if (args.selector) {
            const okRes = await page('Runtime.evaluate', {
              expression: `(() => {
                const el = document.querySelector(${JSON.stringify(args.selector)});
                if (!el) return null;
                el.scrollIntoView({ block: 'center', inline: 'center' });
                el.focus();
                if (${JSON.stringify(args.replace)} && 'value' in el) {
                  el.value = '';
                  el.dispatchEvent(new Event('input', { bubbles: true }));
                }
                const r = el.getBoundingClientRect();
                return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
              })()`,
              returnByValue: true,
            });
            const typePt = okRes.result?.value;
            if (!typePt) throw browserError(404, `입력창 요소를 찾지 못했습니다: ${args.selector}`);
            actionPoint = { x: Math.round(typePt.x), y: Math.round(typePt.y), kind: 'type' };
            await moveVirtualCursor(page, typePt, session, false);
          }
          if (args.text.length) await page('Input.insertText', { text: args.text });
          if (args.submit) {
            await page('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 });
            await page('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13 });
          }
          if (args.waitMs) await delay(args.waitMs, session.controller.signal);
          if (args.capture) shot = await saveShot(session, page, { width: session.width, height: session.height });
        } else if (tool === 'quorum_browser_inspect') {
          if (args.capture) shot = await saveShot(session, page, { width: session.width, height: session.height, fullPage: args.fullPage });
        } else if (tool === 'quorum_browser_eval') {
          const evalRes = await page('Runtime.evaluate', {
            expression: args.expression,
            awaitPromise: true,
            returnByValue: true,
          });
          if (evalRes.exceptionDetails) {
            throw browserError(400, evalRes.exceptionDetails.exception?.description || evalRes.exceptionDetails.text || '스크립트 실행 오류');
          }
          extraText = JSON.stringify(evalRes.result?.value ?? null, null, 2).slice(0, 4000);
        }

        const dom = await inspectDom(page).catch(() => ({ title: '', url: '', text: '', interactive: [] }));
        session.lastUrl = dom.url || shot?.currentUrl || session.lastUrl;
        br.syncFromSession?.(session);
        session.onLive?.({
          phase: 'frame',
          tool,
          detail: actionDetail,
          url: session.lastUrl,
          title: dom.title || '',
          width: shot?.width || session.width,
          height: shot?.height || session.height,
          ...(actionPoint && { point: actionPoint }),
          ...(shot?.fileName && { imageUrl: `/api/captures/${encodeURIComponent(session.dirName)}/${encodeURIComponent(shot.fileName)}` }),
          consoleErrorCount: state.consoleErrors.length + state.pageErrors.length,
          networkErrorCount: state.networkErrors.length,
          at: new Date().toISOString(),
        });
        const errSummary = [
          state.pageErrors.length ? `페이지 예외(${state.pageErrors.length}): ${state.pageErrors.slice(-5).join(' | ')}` : '',
          state.consoleErrors.length ? `콘솔(${state.consoleErrors.length}): ${state.consoleErrors.slice(-5).join(' | ')}` : '',
          state.networkErrors.length ? `네트워크(${state.networkErrors.length}): ${state.networkErrors.slice(-5).join(' | ')}` : '',
          state.blocked.length ? `외부 요청 차단(${state.blocked.length}): ${state.blocked.slice(0, 3).join(', ')}` : '',
        ].filter(Boolean);
        if (tool === 'quorum_browser_inspect' && args.clearErrors) br.clearErrors();

        const lines = [
          `제목: ${dom.title || '(없음)'} · 주소: ${dom.url || shot?.currentUrl || ''}`,
          shot ? `화면 캡처: ${shot.width}×${shot.height} PNG (저장 경로: ${shot.filePath})` : '',
          extraText ? `평가 결과:\n${extraText}` : '',
          errSummary.length ? errSummary.join('\n') : '콘솔·페이지·네트워크 오류: 없음',
          tool === 'quorum_browser_inspect' && dom.interactive?.length
            ? `주요 요소(${dom.interactive.length}): ` + dom.interactive.slice(0, 20).map(el => `${el.tag}[${el.label}](${el.x},${el.y})`).join(', ')
            : '',
          tool === 'quorum_browser_inspect' && dom.text ? `본문 요약:\n${dom.text}` : '',
          `남은 브라우저 조작 횟수: ${settings.perTurn - session.count}회`,
        ].filter(Boolean);

        return {
          text: lines.join('\n'),
          url: dom.url,
          title: dom.title,
          consoleErrors: [...state.consoleErrors],
          pageErrors: [...state.pageErrors],
          networkErrors: [...state.networkErrors],
          remaining: settings.perTurn - session.count,
          ...(shot && {
            path: shot.filePath,
            width: shot.width,
            height: shot.height,
            data: shot.png.toString('base64'),
            mimeType: 'image/png',
          }),
        };
      }).catch(error => {
        if ((session.controller.signal.aborted || reqCtrl.signal.aborted) && !error.status) throw browserError(410, '턴이 끝나 브라우저 조작을 중단했습니다.');
        throw error;
      });

      replyJson(res, 200, out);
      } finally {
        res.off('close', onClose);
      }
    } catch (error) {
      replyJson(res, error.status || 500, { error: error.status ? error.message : '브라우저 조작 요청을 처리하지 못했습니다.' });
    }
  }

  async function closeRoom(roomId) {
    const br = roomBrowsers.get(roomId);
    if (!br) return false;
    roomBrowsers.delete(roomId);
    await br.close().catch(() => {});
    return true;
  }

  async function isAvailable() {
    const chrome = await findChrome(chromeBin ?? process.env.QUORUM_CHROME_BIN);
    return Boolean(chrome);
  }

  async function closeAll() {
    const activeSessions = [...sessions.values()];
    sessions.clear();
    const persistentBrowsers = [...roomBrowsers.values()];
    roomBrowsers.clear();
    await Promise.allSettled([
      ...activeSessions.map(async s => {
        s.controller.abort();
        if (s.browser && !s.browser.persistent) await s.browser.close().catch(() => {});
        if (s.shotCount === 0) await rmdir(s.dir).catch(() => {});
      }),
      ...persistentBrowsers.map(br => br.close().catch(() => {})),
    ]);
  }

  return {
    open, handle, root, closeRoom, closeAll, isAvailable,
    active: () => sessions.size,
    activeRoomBrowsers: () => roomBrowsers.size,
  };
}
