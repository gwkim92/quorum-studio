// macOS 네이티브 컴퓨터 사용(quorum_computer_*) 서비스입니다.
// 에이전트(Claude·Codex·Antigravity)는 Quorum MCP 브리지(lib/quorum-mcp.js)를 통해 턴마다 발급된
// 일회용 토큰으로 호스트(/api/computer)에 요청을 보내며, 실제 화면 캡처(screencapture)와 입력(Swift CGEvent)은
// 호스트가 앱별 사용자 승인, 좌표 변환, 즉시 중단을 거쳐 안전하게 실행합니다.
import { execFile, spawn } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { constants } from 'node:fs';
import { access, mkdir, readFile, rename, rm, rmdir, unlink, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { readJsonBody, replyJson } from './mcp-http.js';

const execFileAsync = promisify(execFile);

export const computerServer = 'quorum';
export const computerTools = Object.freeze([
  'quorum_computer_screen',
  'quorum_computer_click',
  'quorum_computer_drag',
  'quorum_computer_type',
  'quorum_computer_key',
  'quorum_computer_scroll',
  'quorum_computer_app',
  'quorum_computer_wait',
]);
export const computerClaudeTools = Object.freeze(computerTools.map(name => `mcp__${computerServer}__${name}`));
export const computerLimits = Object.freeze({
  perTurn: 60,
  timeoutMs: 30000,
  maxWidth: 1440,
  waitMs: [0, 10000],
});
export const blockedApps = new Set(['keychain access', '키체인 접근', 'passwords', '암호']);

export const computerInstruction = [
  '실제 Mac 화면과 앱을 보고 조작할 때는 Quorum MCP 도구(quorum_computer_screen, quorum_computer_click, quorum_computer_drag, quorum_computer_type, quorum_computer_key, quorum_computer_scroll, quorum_computer_app, quorum_computer_wait)를 사용하세요.',
  '먼저 quorum_computer_screen으로 현재 화면을 확인한 뒤, 돌려받은 이미지의 가로·세로 픽셀 좌표(0부터 이미지 크기 미만)로 클릭·드래그·스크롤 좌표를 지정하세요.',
  '웹 페이지를 확인할 때도 백그라운드 브라우저나 셸로 우회하지 말고, quorum_computer_app(action="open", url="...") 또는 quorum_computer_app(action="focus", app="Google Chrome")으로 실제 Mac 브라우저나 앱을 앞으로 가져와 직접 조작하세요.',
  '사용자가 특정 앱의 제어를 거절하면 해당 앱 조작을 즉시 멈추고 보고하세요.',
].join(' ');

const swiftSourcePath = fileURLToPath(new URL('./computer-use-helper.swift', import.meta.url));
const captureScript = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
const screencaptureBin = '/usr/sbin/screencapture';
const allowedButtons = new Set(['left', 'right', 'middle']);
const allowedModifiers = new Set(['command', 'cmd', 'meta', 'super', 'shift', 'option', 'alt', 'control', 'ctrl']);
const allowedKeys = new Set([
  'return', 'enter', 'escape', 'esc', 'tab', 'space', 'delete', 'backspace', 'forwarddelete',
  'up', 'down', 'left', 'right', 'home', 'end', 'pageup', 'pagedown',
  'f1', 'f2', 'f3', 'f4', 'f5', 'f6', 'f7', 'f8', 'f9', 'f10', 'f11', 'f12',
  'f13', 'f14', 'f15', 'f16', 'f17', 'f18', 'f19', 'f20',
  '-', '=', '[', ']', '\\', ';', '\'', ',', '.', '/', '`',
  ...'abcdefghijklmnopqrstuvwxyz0123456789',
]);
const mutatingTools = new Set([
  'quorum_computer_click',
  'quorum_computer_drag',
  'quorum_computer_type',
  'quorum_computer_key',
  'quorum_computer_scroll',
]);
const computerError = (status, message) => Object.assign(Error(message), { status });
const portOf = url => Number(url.port || (url.protocol === 'https:' ? 443 : 80));
const isLocalHost = name => name === 'localhost' || name === '127.0.0.1' || name === '[::1]';

function abortable(promise, signal) {
  if (!signal) return promise;
  if (signal.aborted) return Promise.reject(computerError(499, '요청이 취소되었습니다.'));
  return new Promise((resolve, reject) => {
    const onAbort = () => reject(computerError(499, '요청이 취소되었습니다.'));
    signal.addEventListener('abort', onAbort, { once: true });
    promise.then(resolve, reject).finally(() => signal.removeEventListener('abort', onAbort));
  });
}

function checkCoord(value, label) {
  if (typeof value !== 'number' || !Number.isFinite(value) || value < 0 || value > 20000) {
    throw computerError(400, `${label} 좌표는 0 이상 20000 이하 숫자여야 합니다.`);
  }
  return value;
}

function checkModifiers(value) {
  if (value === undefined) return [];
  if (!Array.isArray(value) || value.length > 4) throw computerError(400, '보조 키(modifiers) 형식을 확인하세요.');
  const list = [];
  for (const item of value) {
    if (typeof item !== 'string') throw computerError(400, '보조 키(modifiers)는 문자열이어야 합니다.');
    const key = item.trim().toLowerCase();
    if (!allowedModifiers.has(key)) throw computerError(400, `지원하지 않는 보조 키입니다: ${item}`);
    list.push(key);
  }
  return list;
}

function checkCaptureFlag(value) {
  if (value !== undefined && typeof value !== 'boolean') throw computerError(400, 'capture 값은 불리언이어야 합니다.');
  return value !== false;
}

function checkAppName(value, required = false) {
  if (value === undefined || value === null || value === '') {
    if (required) throw computerError(400, '앱 이름(app)을 입력하세요.');
    return undefined;
  }
  if (typeof value !== 'string') throw computerError(400, '앱 이름(app)은 문자열이어야 합니다.');
  const name = value.trim();
  if (!name || name.length > 120) throw computerError(400, '앱 이름(app)은 1~120자로 입력하세요.');
  if (blockedApps.has(name.toLowerCase())) throw computerError(403, `보안상 ${name} 앱은 제어할 수 없습니다.`);
  return name;
}

export function validateComputerAction(tool, args = {}, { blockedPorts = [] } = {}) {
  if (typeof tool !== 'string' || !computerTools.includes(tool)) {
    throw computerError(400, `지원하지 않는 컴퓨터 도구입니다: ${String(tool)}`);
  }
  if (!args || Array.isArray(args) || typeof args !== 'object') {
    throw computerError(400, '도구 인자(args) 형식을 확인하세요.');
  }
  switch (tool) {
    case 'quorum_computer_screen':
      return { tool, args: {} };
    case 'quorum_computer_click': {
      const x = checkCoord(args.x, 'x');
      const y = checkCoord(args.y, 'y');
      const button = args.button === undefined ? 'left' : String(args.button).toLowerCase();
      if (!allowedButtons.has(button)) throw computerError(400, 'button은 left, right, middle 중 하나여야 합니다.');
      const clicks = args.clicks === undefined ? 1 : args.clicks;
      if (!Number.isInteger(clicks) || clicks < 1 || clicks > 3) throw computerError(400, 'clicks는 1~3 정수여야 합니다.');
      if (args.moveOnly !== undefined && typeof args.moveOnly !== 'boolean') throw computerError(400, 'moveOnly는 불리언이어야 합니다.');
      const modifiers = checkModifiers(args.modifiers);
      const capture = checkCaptureFlag(args.capture);
      return { tool, args: { x, y, button, clicks, modifiers, moveOnly: Boolean(args.moveOnly), capture } };
    }
    case 'quorum_computer_drag': {
      const fromX = checkCoord(args.fromX, 'fromX');
      const fromY = checkCoord(args.fromY, 'fromY');
      const toX = checkCoord(args.toX, 'toX');
      const toY = checkCoord(args.toY, 'toY');
      const steps = args.steps === undefined ? 12 : args.steps;
      if (!Number.isInteger(steps) || steps < 4 || steps > 40) throw computerError(400, 'steps는 4~40 정수여야 합니다.');
      const durationMs = args.durationMs === undefined ? 240 : args.durationMs;
      if (!Number.isInteger(durationMs) || durationMs < 60 || durationMs > 3000) throw computerError(400, 'durationMs는 60~3000 정수여야 합니다.');
      const capture = checkCaptureFlag(args.capture);
      return { tool, args: { fromX, fromY, toX, toY, steps, durationMs, capture } };
    }
    case 'quorum_computer_scroll': {
      const x = checkCoord(args.x, 'x');
      const y = checkCoord(args.y, 'y');
      const deltaX = args.deltaX === undefined ? 0 : args.deltaX;
      const deltaY = args.deltaY === undefined ? -300 : args.deltaY;
      if (typeof deltaX !== 'number' || !Number.isFinite(deltaX) || Math.abs(deltaX) > 4000) {
        throw computerError(400, 'deltaX는 -4000~4000 숫자여야 합니다.');
      }
      if (typeof deltaY !== 'number' || !Number.isFinite(deltaY) || Math.abs(deltaY) > 4000) {
        throw computerError(400, 'deltaY는 -4000~4000 숫자여야 합니다.');
      }
      const capture = checkCaptureFlag(args.capture);
      return { tool, args: { x, y, deltaX, deltaY, capture } };
    }
    case 'quorum_computer_type': {
      if (typeof args.text !== 'string' || !args.text.length || args.text.length > 4000) {
        throw computerError(400, 'text는 1자 이상 4,000자 이하 문자열이어야 합니다.');
      }
      if (args.submit !== undefined && typeof args.submit !== 'boolean') throw computerError(400, 'submit은 불리언이어야 합니다.');
      const capture = checkCaptureFlag(args.capture);
      return { tool, args: { text: args.text, submit: Boolean(args.submit), capture } };
    }
    case 'quorum_computer_key': {
      if (typeof args.key !== 'string' || !args.key.trim() || args.key.length > 40) {
        throw computerError(400, '입력할 키(key)를 지정하세요.');
      }
      const key = args.key.trim().toLowerCase();
      if (!allowedKeys.has(key)) throw computerError(400, `지원하지 않는 키입니다: ${args.key}`);
      const modifiers = checkModifiers(args.modifiers);
      const capture = checkCaptureFlag(args.capture);
      return { tool, args: { key, modifiers, capture } };
    }
    case 'quorum_computer_app': {
      const action = typeof args.action === 'string' ? args.action.trim().toLowerCase() : '';
      if (!['list', 'focus', 'open'].includes(action)) {
        throw computerError(400, 'action은 list, focus, open 중 하나여야 합니다.');
      }
      if (action === 'list') return { tool, args: { action: 'list' } };
      if (action === 'focus') {
        const app = checkAppName(args.app, true);
        const capture = checkCaptureFlag(args.capture);
        return { tool, args: { action: 'focus', app, capture } };
      }
      if (typeof args.url !== 'string' || !args.url.trim() || args.url.length > 2000) {
        throw computerError(400, '열 주소(url)를 입력하세요.');
      }
      let parsed;
      try { parsed = new URL(args.url.trim()); } catch { throw computerError(400, '주소 형식을 확인하세요.'); }
      if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
        throw computerError(400, 'http 또는 https 주소만 열 수 있습니다.');
      }
      if (isLocalHost(parsed.hostname) && Array.isArray(blockedPorts) && blockedPorts.includes(portOf(parsed))) {
        throw computerError(403, 'Quorum 앱 주소는 열 수 없습니다.');
      }
      const app = checkAppName(args.app, false);
      const capture = checkCaptureFlag(args.capture);
      return { tool, args: { action: 'open', url: parsed.href, ...(app && { app }), capture } };
    }
    case 'quorum_computer_wait': {
      const waitMs = args.waitMs === undefined ? 1000 : args.waitMs;
      if (!Number.isInteger(waitMs) || waitMs < computerLimits.waitMs[0] || waitMs > computerLimits.waitMs[1]) {
        throw computerError(400, `waitMs는 ${computerLimits.waitMs[0]}~${computerLimits.waitMs[1]} 정수여야 합니다.`);
      }
      const capture = checkCaptureFlag(args.capture);
      return { tool, args: { waitMs, capture } };
    }
  }
}

export function scalePoint(x, y, space = {}) {
  const displayX = Number.isFinite(space.displayX) ? space.displayX : 0;
  const displayY = Number.isFinite(space.displayY) ? space.displayY : 0;
  const displayWidth = Math.max(1, Number.isFinite(space.displayWidth) ? space.displayWidth : 1440);
  const displayHeight = Math.max(1, Number.isFinite(space.displayHeight) ? space.displayHeight : 900);
  const shotWidth = Math.max(1, Number.isFinite(space.shotWidth) ? space.shotWidth : displayWidth);
  const shotHeight = Math.max(1, Number.isFinite(space.shotHeight) ? space.shotHeight : displayHeight);

  const rawX = displayX + (x * displayWidth) / shotWidth;
  const rawY = displayY + (y * displayHeight) / shotHeight;
  const clamp = (val, min, max) => Math.min(max, Math.max(min, val));
  return {
    x: Number(clamp(rawX, displayX, displayX + displayWidth - 1).toFixed(2)),
    y: Number(clamp(rawY, displayY, displayY + displayHeight - 1).toFixed(2)),
  };
}

function actionDetail(tool, args) {
  switch (tool) {
    case 'quorum_computer_screen': return '화면 확인';
    case 'quorum_computer_click':
      return `${args.moveOnly ? '포인터 이동' : args.clicks > 1 ? `클릭(${args.clicks}회)` : args.button === 'right' ? '우클릭' : '클릭'} (${Math.round(args.x)}, ${Math.round(args.y)})`;
    case 'quorum_computer_drag':
      return `드래그 (${Math.round(args.fromX)}, ${Math.round(args.fromY)}) → (${Math.round(args.toX)}, ${Math.round(args.toY)})`;
    case 'quorum_computer_scroll':
      return `스크롤 (${Math.round(args.x)}, ${Math.round(args.y)})`;
    case 'quorum_computer_type':
      return `입력 (${args.text.length}자${args.submit ? ', Enter' : ''})`;
    case 'quorum_computer_key':
      return `키 ${(args.modifiers?.length ? [...args.modifiers, args.key].join('+') : args.key)}`;
    case 'quorum_computer_app':
      return args.action === 'list' ? '실행 앱 목록' : args.action === 'focus' ? `앱 전환: ${args.app}` : `주소 열기: ${args.url}`;
    case 'quorum_computer_wait':
      return `대기 ${args.waitMs}ms`;
    default: return tool;
  }
}

function execHelper(bin, subcommand, payload, { signal, timeoutMs }) {
  return new Promise((resolve, reject) => {
    const child = spawn(bin, [subcommand], { stdio: ['pipe', 'pipe', 'pipe'] });
    let stdout = '';
    let stderr = '';
    let settled = false;
    const done = (fn, value) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener('abort', onAbort);
      fn(value);
    };
    const onAbort = () => {
      try { child.kill('SIGKILL'); } catch {}
      done(reject, computerError(410, '턴이 끝나 컴퓨터 사용을 중단했습니다.'));
    };
    const timer = setTimeout(() => {
      try { child.kill('SIGKILL'); } catch {}
      done(reject, computerError(504, '컴퓨터 사용 도구가 응답하지 않습니다.'));
    }, timeoutMs);
    signal?.addEventListener('abort', onAbort, { once: true });
    child.stdout.on('data', chunk => { stdout += chunk.toString(); });
    child.stderr.on('data', chunk => { stderr += chunk.toString(); });
    child.on('error', error => done(reject, computerError(502, `컴퓨터 사용 헬퍼 실행 실패: ${error.message}`)));
    child.on('exit', code => {
      let parsed;
      try { parsed = JSON.parse(stdout.trim()); } catch {}
      if (code !== 0 || !parsed?.ok) {
        const msg = parsed?.error || stderr.trim() || stdout.trim() || `컴퓨터 사용 헬퍼 오류(${code})`;
        return done(reject, computerError(502, msg));
      }
      done(resolve, parsed);
    });
    child.stdin.end(JSON.stringify(payload ?? {}));
  });
}

function defaultRunner({ dataDir, timeoutMs }) {
  const binDir = join(dataDir, 'bin');
  let compiling;
  let compiledBin;

  async function ensureBin() {
    if (process.platform !== 'darwin') throw computerError(501, 'macOS에서만 컴퓨터 사용을 지원합니다.');
    if (compiledBin) {
      const ok = await access(compiledBin, constants.X_OK).then(() => true, () => false);
      if (ok) return compiledBin;
    }
    if (compiling) return compiling;
    compiling = (async () => {
      const src = await readFile(swiftSourcePath);
      const hash = createHash('sha256').update(src).digest('hex').slice(0, 12);
      const target = join(binDir, `quorum-cua-${hash}`);
      const exists = await access(target, constants.X_OK).then(() => true, () => false);
      if (exists) {
        compiledBin = target;
        return target;
      }
      await mkdir(binDir, { recursive: true, mode: 0o700 });
      const tmp = `${target}.tmp-${process.pid}-${randomBytes(4).toString('hex')}`;
      try {
        await execFileAsync('swiftc', ['-O', '-swift-version', '5', swiftSourcePath, '-o', tmp], { timeout: 60000 });
        await rename(tmp, target);
        compiledBin = target;
        return target;
      } catch (error) {
        await unlink(tmp).catch(() => {});
        throw computerError(502, '컴퓨터 사용 헬퍼를 준비하지 못했습니다: ' + (error.stderr || error.message));
      } finally {
        compiling = null;
      }
    })();
    return compiling;
  }

  async function status({ signal } = {}) {
    if (process.platform !== 'darwin') {
      return { ok: false, platform: process.platform, accessibility: false, screenRecording: false, frontmostApp: '', displays: [], reason: 'unsupported' };
    }
    try {
      const bin = await ensureBin();
      const info = await execHelper(bin, 'status', {}, { signal, timeoutMs: 8000 });
      const accessibility = Boolean(info.accessibility);
      const screenRecording = Boolean(info.screenRecording);
      const ok = accessibility && screenRecording;
      return {
        ok,
        platform: 'darwin',
        accessibility,
        screenRecording,
        frontmostApp: info.frontmostApp || '',
        displays: Array.isArray(info.displays) ? info.displays : [],
        ...(ok ? {} : { reason: 'permission' }),
      };
    } catch {
      return { ok: false, platform: process.platform, accessibility: false, screenRecording: false, frontmostApp: '', displays: [], reason: 'unavailable' };
    }
  }

  async function screen({ outputPath, maxWidth = computerLimits.maxWidth, signal } = {}) {
    const bin = await ensureBin();
    const raw = `${outputPath}.raw.png`;
    try {
      await execFileAsync(screencaptureBin, ['-x', '-t', 'png', raw], { signal, timeout: timeoutMs });
      const resized = await execHelper(bin, 'resize', { inputPath: raw, outputPath, maxWidth }, { signal, timeoutMs });
      const png = await readFile(outputPath);
      return { png, width: resized.width, height: resized.height };
    } catch (error) {
      if (signal?.aborted || error.name === 'AbortError') throw computerError(410, '턴이 끝나 컴퓨터 사용을 중단했습니다.');
      if (error.status) throw error;
      throw computerError(502, 'Mac 화면을 찍지 못했습니다: ' + (error.stderr || error.message));
    } finally {
      await unlink(raw).catch(() => {});
    }
  }

  async function act(cmd, payload, { signal } = {}) {
    const bin = await ensureBin();
    return execHelper(bin, cmd, payload, { signal, timeoutMs });
  }

  return { status, screen, act };
}

function limiter() {
  let tail = Promise.resolve();
  return task => {
    const run = tail.then(task, task);
    tail = run.catch(() => {});
    return run;
  };
}

const reply = replyJson;
const readJson = (req, maxBytes = 32000) => readJsonBody(req, maxBytes, computerError);

function primaryDisplay(displays = []) {
  const main = displays.find(item => item?.main) || displays[0];
  return main
    ? { displayX: main.x || 0, displayY: main.y || 0, displayWidth: main.width || 1440, displayHeight: main.height || 900 }
    : { displayX: 0, displayY: 0, displayWidth: 1440, displayHeight: 900 };
}

export function createComputerUseService({ dataDir, endpoint, blockedPorts = () => [], runner, limits = {} }) {
  const settings = { ...computerLimits, ...limits };
  const root = join(dataDir, 'captures');
  const sessions = new Map();
  const serialize = limiter();
  const engine = runner || defaultRunner({ dataDir, timeoutMs: settings.timeoutMs });

  let statusCache = null;
  async function status({ refresh = false } = {}) {
    if (!refresh && statusCache && Date.now() - statusCache.at < 10000) return statusCache.value;
    const value = await engine.status();
    statusCache = { at: Date.now(), value };
    return value;
  }

  async function open({ label = 'turn', onAction, onSaved, requestApproval } = {}) {
    const token = randomBytes(32).toString('base64url');
    const stamp = new Date().toISOString().replace(/[-:]/gu, '').replace(/\..*$/u, '');
    const dirName = `${stamp}-${String(label).replace(/[^\w-]/gu, '').slice(0, 32) || 'turn'}-cua-${token.slice(0, 6)}`;
    const dir = join(root, dirName);
    await mkdir(dir, { recursive: true, mode: 0o700 });
    const controller = new AbortController();
    const session = {
      token, dir, dirName, count: 0, shotCount: 0, controller,
      approvedApps: new Set(), pendingApprovals: new Map(), statusCache: null,
      lastScreen: null, onAction, onSaved, requestApproval,
    };
    sessions.set(token, session);
    return {
      token, dir, dirName,
      mcp: {
        command: process.execPath, args: [captureScript], script: captureScript,
        env: { QUORUM_COMPUTER_URL: endpoint(), QUORUM_COMPUTER_TOKEN: token },
      },
      async close() {
        if (sessions.get(token) !== session) return;
        sessions.delete(token);
        controller.abort();
        await rmdir(dir).catch(() => {});
      },
    };
  }

  async function handle(req, res) {
    try {
      if (req.headers.origin || req.headers['sec-fetch-site']) throw computerError(403, '이 주소는 Quorum 도구만 사용할 수 있습니다.');
      if (req.method !== 'POST') throw computerError(405, '지원하지 않는 요청입니다.');
      const token = /^Bearer ([\w-]{20,100})$/u.exec(req.headers.authorization || '')?.[1];
      const session = token && sessions.get(token);
      if (!session) throw computerError(401, '컴퓨터 사용 권한이 없거나 만료되었습니다.');

      const reqCtrl = new AbortController();
      const onResClose = () => { if (!res.writableEnded) reqCtrl.abort(); };
      res.on('close', onResClose);
      const combinedSignal = AbortSignal.any([session.controller.signal, reqCtrl.signal]);

      const raw = await readJson(req);
      const { tool, args } = validateComputerAction(raw.tool, raw.args || {}, { blockedPorts: blockedPorts() });
      if (session.count >= settings.perTurn) throw computerError(429, `한 턴에 컴퓨터 사용은 ${settings.perTurn}회까지 실행할 수 있습니다.`);
      session.count += 1;

      const getStatus = async sig => {
        if (session.statusCache && Date.now() - session.statusCache.at < 1500) return session.statusCache.value;
        const value = await engine.status({ signal: sig });
        session.statusCache = { at: Date.now(), value };
        return value;
      };

      // 승인 대기는 전역 serialize 큐 밖에서 처리해 읽기 전용 화면 조회가 막히지 않게 하고,
      // 같은 앱에 대한 동시 승인 요청은 하나로 합칩니다.
      const needsApproval = mutatingTools.has(tool) || (tool === 'quorum_computer_app' && args.action !== 'list');
      let preStatus = null;
      let targetApp = args.app || session.lastScreen?.frontmostApp || '';
      if (needsApproval) {
        preStatus = await getStatus(combinedSignal);
        if (!args.app) targetApp = preStatus.frontmostApp || 'macOS 화면';
        if (blockedApps.has(targetApp.toLowerCase())) {
          throw computerError(403, `보안상 ${targetApp} 앱은 제어할 수 없습니다.`);
        }
        if (!session.approvedApps.has(targetApp)) {
          let pending = session.pendingApprovals.get(targetApp);
          if (!pending) {
            const p = Promise.resolve(
              session.requestApproval?.({ kind: 'computer', server: '컴퓨터 사용', tool: targetApp }, combinedSignal),
            ).finally(() => {
              if (session.pendingApprovals.get(targetApp)?.promise === p) session.pendingApprovals.delete(targetApp);
            });
            pending = { promise: p };
            session.pendingApprovals.set(targetApp, pending);
          }
          const ok = await abortable(pending.promise, combinedSignal);
          if (!ok) throw computerError(403, `사용자가 ${targetApp} 앱 제어를 거절했습니다. 해당 앱 조작을 중단하세요.`);
          session.approvedApps.add(targetApp);
        }
      }

      const out = await serialize(async () => {
        combinedSignal.throwIfAborted();
        let currentStatus = preStatus || (session.lastScreen ? null : await getStatus(combinedSignal));

        const detail = actionDetail(tool, args);
        session.onAction?.({ tool, detail });
        const space = session.lastScreen || primaryDisplay(currentStatus?.displays);
        let actionResult = {};
        let wantCapture = false;

        if (tool === 'quorum_computer_screen') {
          wantCapture = true;
        } else if (tool === 'quorum_computer_click') {
          const pt = scalePoint(args.x, args.y, space);
          actionResult = await engine.act('click', { ...args, x: pt.x, y: pt.y }, { signal: combinedSignal });
          wantCapture = args.capture;
        } else if (tool === 'quorum_computer_drag') {
          const from = scalePoint(args.fromX, args.fromY, space);
          const to = scalePoint(args.toX, args.toY, space);
          actionResult = await engine.act('drag', { ...args, fromX: from.x, fromY: from.y, toX: to.x, toY: to.y }, { signal: combinedSignal });
          wantCapture = args.capture;
        } else if (tool === 'quorum_computer_scroll') {
          const pt = scalePoint(args.x, args.y, space);
          actionResult = await engine.act('scroll', { ...args, x: pt.x, y: pt.y }, { signal: combinedSignal });
          wantCapture = args.capture;
        } else if (tool === 'quorum_computer_type') {
          actionResult = await engine.act('type', args, { signal: combinedSignal });
          wantCapture = args.capture;
        } else if (tool === 'quorum_computer_key') {
          actionResult = await engine.act('key', args, { signal: combinedSignal });
          wantCapture = args.capture;
        } else if (tool === 'quorum_computer_app') {
          session.statusCache = null;
          actionResult = await engine.act('apps', args, { signal: combinedSignal });
          wantCapture = args.action !== 'list' && args.capture;
        } else if (tool === 'quorum_computer_wait') {
          await delay(args.waitMs, undefined, { signal: combinedSignal });
          wantCapture = args.capture;
        }

        let shot;
        let fileName;
        let filePath;
        if (wantCapture) {
          const latestStatus = currentStatus?.displays?.length ? currentStatus : await getStatus(combinedSignal);
          const display = primaryDisplay(latestStatus.displays);
          session.shotCount += 1;
          fileName = `computer-${String(session.shotCount).padStart(2, '0')}.png`;
          filePath = join(session.dir, fileName);
          shot = await engine.screen({ outputPath: filePath, maxWidth: settings.maxWidth, signal: combinedSignal });
          const appName = actionResult.frontmostApp || latestStatus.frontmostApp || targetApp || 'macOS';
          session.lastScreen = {
            ...display,
            shotWidth: shot.width,
            shotHeight: shot.height,
            frontmostApp: appName,
          };
          session.onSaved?.({
            dirName: session.dirName,
            fileName,
            path: filePath,
            label: `${appName} (${shot.width}×${shot.height})`,
            width: shot.width,
            height: shot.height,
          });
        }

        const frontmostApp = actionResult.frontmostApp || session.lastScreen?.frontmostApp || currentStatus?.frontmostApp || '';
        const textLines = [
          detail + (frontmostApp ? ` · 활성 앱: ${frontmostApp}` : ''),
          shot ? `화면 크기: ${shot.width}×${shot.height} PNG (저장 경로: ${filePath})` : '',
          tool === 'quorum_computer_app' && args.action === 'list'
            ? '실행 중인 앱: ' + (actionResult.apps || []).map(item => `${item.name}${item.active ? '(활성)' : ''}`).join(', ')
            : '',
          `남은 컴퓨터 사용 횟수: ${settings.perTurn - session.count}회`,
        ].filter(Boolean);

        return {
          text: textLines.join('\n'),
          frontmostApp,
          ...(actionResult.apps && { apps: actionResult.apps }),
          remaining: settings.perTurn - session.count,
          ...(shot && {
            path: filePath,
            width: shot.width,
            height: shot.height,
            displayWidth: session.lastScreen.displayWidth,
            displayHeight: session.lastScreen.displayHeight,
            data: shot.png.toString('base64'),
            mimeType: 'image/png',
          }),
        };
      }).catch(error => {
        if (session.controller.signal.aborted && !error.status) throw computerError(410, '턴이 끝나 컴퓨터 사용을 중단했습니다.');
        if (reqCtrl.signal.aborted && !error.status) throw computerError(499, '요청이 취소되었습니다.');
        throw error;
      }).finally(() => {
        res.off('close', onResClose);
      });

      reply(res, 200, out);
    } catch (error) {
      reply(res, error.status || 500, { error: error.status ? error.message : '컴퓨터 사용 요청을 처리하지 못했습니다.' });
    }
  }

  return { open, handle, status, root, active: () => sessions.size };
}
