// 인터랙티브 로컬 브라우저(quorum_browser_*) 서비스입니다.
// 턴마다 격리된 localhost 전용 headless Chrome 세션을 유지하며 클릭·입력·DOM·콘솔/네트워크 에러 수집을 지원합니다.
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { mkdir, mkdtemp, rm, rmdir, writeFile } from 'node:fs/promises';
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

const scriptPath = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
const browserError = (status, message) => Object.assign(Error(message), { status });
const delay = (ms, signal) => new Promise((resolve, reject) => {
  const timer = setTimeout(resolve, ms);
  signal?.addEventListener('abort', () => { clearTimeout(timer); reject(signal.reason); }, { once: true });
});

function isPrivateOrLocalHost(hostname) {
  const host = String(hostname || '').replace(/^\[|\]$/gu, '').toLowerCase();
  if (!host) return true;
  if (host === 'localhost' || host.endsWith('.localhost') || host.endsWith('.local') || host.endsWith('.internal')) return true;
  if (host === 'metadata.google.internal' || host === '::1' || host === '::' || host === '0:0:0:0:0:0:0:1') return true;
  if (/^\d+$/u.test(host) || /^0x[\da-f]+$/iu.test(host)) return true;
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/u.exec(host);
  if (v4) {
    const [a, b] = [Number(v4[1]), Number(v4[2])];
    if (a === 0 || a === 10 || a === 127) return true;
    if (a === 169 && b === 254) return true;
    if (a === 172 && b >= 16 && b <= 31) return true;
    if (a === 192 && b === 168) return true;
    if (a === 100 && b >= 64 && b <= 127) return true;
  }
  const mappedV4 = /^::ffff:(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})$/iu.exec(host);
  if (mappedV4) return isPrivateOrLocalHost(mappedV4[1]);
  if (/^(?:fc|fd|fe[89ab])/iu.test(host)) return true;
  return false;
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

export function createBrowserService({ dataDir, endpoint, blockedPorts = () => [], chromeBin, limits = {} }) {
  const settings = { ...browserLimits, ...limits };
  const root = join(dataDir, 'captures');
  const sessions = new Map();
  const serialize = limiter();

  async function launchSessionChrome(session, selfPorts) {
    const chrome = await findChrome(chromeBin ?? process.env.QUORUM_CHROME_BIN);
    if (!chrome) throw browserError(503, 'Chrome을 찾지 못했습니다. Google Chrome을 설치하거나 QUORUM_CHROME_BIN에 실행 파일 경로를 지정하세요.');
    const allowExternal = Boolean(session.allowExternal);
    const profile = await mkdtemp(join(tmpdir(), 'quorum-browser-'));
    const child = spawn(chrome, chromeArgs(profile, { allowExternal }), { stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'], detached: true });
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
        const { targetId } = await cdp.send('Target.createTarget', { url: 'about:blank' });
        const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
        const page = (method, params) => cdp.send(method, params, sessionId);

        cdp.on(message => {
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
          } else if (message.method === 'Network.responseReceived') {
            const resp = message.params?.response;
            if (resp && resp.status >= 400 && networkErrors.length < 40) {
              networkErrors.push(`HTTP ${resp.status} ${resp.url?.slice(0, 200) || ''}`);
            }
          } else if (message.method === 'Fetch.requestPaused') {
            const { requestId, request, resourceType, frameId } = message.params;
            const isMainDoc = resourceType === 'Document' && (!mainFrame || frameId === mainFrame);
            if (shouldAllowBrowserRequest({
              url: request.url,
              resourceType,
              isMainFrame: isMainDoc,
              currentOriginIsExternal: Boolean(session.currentOriginIsExternal),
              allowedOrigins: session.allowedOrigins,
              selfPorts,
            })) {
              page('Fetch.continueRequest', { requestId }).catch(() => {});
              return;
            }
            if (blocked.length < 40) blocked.push(request.url.slice(0, 240));
            if (isMainDoc) blockedNavigation ||= request.url.slice(0, 240);
            page('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' }).catch(() => {});
          }
        });

        await page('Fetch.enable', { patterns: [{ urlPattern: '*', requestStage: 'Request' }] });
        await page('Page.enable');
        await page('Runtime.enable');
        await page('Network.enable');
        const tree = await page('Page.getFrameTree');
        mainFrame = tree.frameTree?.frame?.id || '';
        return {
          allowExternal,
          page,
          waitLoad,
          state: { consoleErrors, pageErrors, networkErrors, blocked },
          getBlockedNav: () => blockedNavigation,
          clearBlockedNav: () => { blockedNavigation = ''; },
          clearErrors: () => {
            consoleErrors.length = 0;
            pageErrors.length = 0;
            networkErrors.length = 0;
            blocked.length = 0;
          },
          close: async () => {
            cdp.send('Browser.close').catch(() => {});
            const killer = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL'); } catch {} }, 1200);
            if (child.exitCode === null && child.pid) await Promise.race([exited, delay(1500).catch(() => {})]);
            clearTimeout(killer);
            try { process.kill(-child.pid, 'SIGKILL'); } catch {}
            cdp.fail(Error('closed'));
            await rm(profile, { recursive: true, force: true, maxRetries: 3 }).catch(() => {});
          },
          isAlive: () => child.exitCode === null && !child.killed,
          getStderr: () => stderr,
        };
      })();

      session.browser = await abortable(Promise.race([init, spawnError]), session.controller.signal);
      return session.browser;
    } catch (error) {
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
      cdp.fail(Error('failed'));
      await rm(profile, { recursive: true, force: true, maxRetries: 3 }).catch(() => {});
      if (error.status) throw error;
      throw browserError(502, '브라우저 세션을 시작하지 못했습니다: ' + (error.message || 'Chrome 오류'));
    }
  }

  async function ensureBrowser(session, selfPorts) {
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

  async function open({ label = 'turn', onAction, onSaved, onLive, requestApproval, isOriginApproved } = {}) {
    const token = randomBytes(32).toString('base64url');
    const stamp = new Date().toISOString().replace(/[-:]/gu, '').replace(/\..*$/u, '');
    const dirName = `${stamp}-${String(label).replace(/[^\w-]/gu, '').slice(0, 32) || 'turn'}-brw-${token.slice(0, 6)}`;
    const dir = join(root, dirName);
    await mkdir(dir, { recursive: true, mode: 0o700 });
    const controller = new AbortController();
    const session = {
      token, dir, dirName, count: 0, shotCount: 0, width: 1280, height: 800, lastUrl: '',
      opened: false, browser: null, allowExternal: false, currentOriginIsExternal: false, allowedOrigins: new Set(),
      controller, onAction, onSaved, onLive, requestApproval, isOriginApproved,
    };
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
        if (session.browser) await session.browser.close().catch(() => {});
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
          await page('Emulation.setDeviceMetricsOverride', { width: args.width, height: args.height, deviceScaleFactor: 1, mobile: false });
          const nav = await page('Page.navigate', { url: args.url });
          if (br.getBlockedNav()) throw browserError(403, '페이지가 로컬 밖 주소로 이동하려 해 막았습니다: ' + br.getBlockedNav());
          if (nav.errorText) throw browserError(502, `페이지를 열지 못했습니다(${nav.errorText}). 개발 서버 실행 여부를 확인하세요.`);
          await br.waitLoad(Math.min(12000, settings.timeoutMs - 3000));
          if (args.waitMs) await delay(args.waitMs, session.controller.signal);
          if (br.getBlockedNav()) throw browserError(403, '페이지가 로컬 밖 주소로 이동하려 해 막았습니다: ' + br.getBlockedNav());
          session.opened = true;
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

  async function closeAll() {
    const activeSessions = [...sessions.values()];
    sessions.clear();
    await Promise.allSettled(activeSessions.map(async s => {
      s.controller.abort();
      if (s.browser) await s.browser.close().catch(() => {});
      if (s.shotCount === 0) await rmdir(s.dir).catch(() => {});
    }));
  }

  return { open, handle, root, closeAll, active: () => sessions.size };
}
