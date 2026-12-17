import { execFile, execFileSync, spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { access, lstat, mkdtemp, readdir, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { constants, existsSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { basename, dirname, isAbsolute, join, relative, resolve as resolvePath, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { setTimeout as sleep } from 'node:timers/promises';
import { agents, agentIds } from './agents.js';
import { antigravityModel, modelInfo, validEffort } from './model-info.js';
import { processLines, rpc } from './process.js';
import { rustLines } from './rust-process.js';
import { antigravityQuota, claudeQuota, codexQuota, contextTokens } from './usage.js';
import { antigravityMcpServers } from './antigravity-mcp.js';
import { captureClaudeTool, captureServer, captureTool } from './screen-capture.js';
import { computerClaudeTools, computerTools } from './computer-use.js';
import { browserClaudeTools, browserTools } from './browser-control.js';
import { classifyCommand, confirmWorkspacePaths, isSafeDotPath, scrubbedEnv, shellClaudeTool, shellTool } from './command-policy.js';
import { daemonClaudeTools, daemonTools } from './daemon-service.js';
import { protocolClaudeTool } from './turn-protocol-mcp.js';
import { resolveMcpServersForWorkspace, toAntigravityMcpList, toClaudeMcpMap, toCodexMcpArgs } from './mcp-registry.js';
import { withinPath } from './mcp-http.js';
import { acpActivity, acpTrace, claudeActivity, claudeTrace, codexActivity, codexTrace } from './provider-activity.js';
import { capabilitiesOf } from './provider-capabilities.js';
import { poolKey } from './provider-session-pool.js';
import { createAntiWireHandler, createClaudeWireHandler, createCodexWireHandler } from './provider-wire.js';
import { antiFailure, providerSignal, structuredFailure } from './provider-failure.js';
import { parseUsageLimitResetAt } from './usage-limit-recovery.js';
import { defaultLocalAuthBase } from './local-auth.js';
export { QUOTA_LIMIT_PATTERN } from './provider-failure.js';

// 화면 인증·.mcp.json 승인 기록이 있는 보호 폴더입니다. 에이전트의 파일 도구가 이 폴더를 읽거나 고치지 못하게 막습니다.
// (보호 폴더에는 해시만 있지만, 승인 기록과 터미널 토큰 해시를 바꾸면 사용자 승인을 건너뛸 수 있습니다.)
function authFolderRules() {
  const base = defaultLocalAuthBase();
  return ['Read', 'Edit'].map(tool => `${tool}(/${base}/**)`);
}

const exec = promisify(execFile);
const projectTool = fileURLToPath(new URL('../.tools/agy', import.meta.url));
const definitions = { anti: ['AGY_BIN', 'agy'], claude: ['CLAUDE_BIN', 'claude'], codex: ['CODEX_BIN', 'codex'] };
export function mergePathDirs(basePath = '', extraDirs = []) {
  const combined = [...String(basePath || '').split(':'), ...(Array.isArray(extraDirs) ? extraDirs : [])];
  const seen = new Set();
  const out = [];
  for (const dir of combined) {
    if (typeof dir !== 'string' || !dir || !isAbsolute(dir) || seen.has(dir)) continue;
    seen.add(dir);
    out.push(dir);
  }
  return out.join(':');
}

function readLoginShellPath() {
  if (process.platform !== 'darwin' || process.env.QUORUM_SKIP_SHELL_PATH === '1' || process.env.NODE_TEST_CONTEXT) {
    return '';
  }
  try {
    const out = execFileSync(process.env.SHELL || '/bin/zsh', ['-lc', 'printf "__QUORUM_PATH__%s__QUORUM_PATH__" "$PATH"'], {
      timeout: 2500,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    });
    const match = /__QUORUM_PATH__([\s\S]*?)__QUORUM_PATH__/u.exec(out);
    return match ? match[1].trim() : '';
  } catch {
    return '';
  }
}

const defaultToolchainDirs = [
  join(homedir(), '.local', 'bin'),
  join(homedir(), '.unity', 'bin'),
  join(homedir(), '.cargo', 'bin'),
  join(homedir(), 'go', 'bin'),
  join(homedir(), '.bun', 'bin'),
  join(homedir(), '.dotnet', 'tools'),
  '/opt/homebrew/bin',
  '/usr/local/bin',
  '/usr/bin',
  '/bin',
];
const pathDirs = mergePathDirs(mergePathDirs(process.env.PATH || '', readLoginShellPath().split(':')), defaultToolchainDirs).split(':').filter(Boolean);
const baseEnv = { ...process.env, PATH: pathDirs.join(':'), NO_COLOR: '1' };
// 계정 프로필의 환경 변수(CLAUDE_CONFIG_DIR, CODEX_HOME)를 그 에이전트 실행에만 더합니다. 공용 baseEnv는 바꾸지 않습니다.
const accountVariables = new Set(['CLAUDE_CONFIG_DIR', 'CODEX_HOME']);
export function accountEnv(extra) {
  const entries = Object.entries(extra || {}).filter(([key, value]) => {
    if (typeof value !== 'string' || !value) return false;
    if (accountVariables.has(key)) return isAbsolute(value);
    if (key === 'GH_TOKEN') return !/[\r\n\0]/u.test(value);
    return false;
  });
  return entries.length ? { ...baseEnv, ...Object.fromEntries(entries) } : baseEnv;
}
export function isUnityProjectDir(cwd) {
  return Boolean(cwd && existsSync(join(cwd, 'Assets')) && existsSync(join(cwd, 'ProjectSettings', 'ProjectVersion.txt')));
}

export function enrichUnityMcpServers(sharedMcps = [], cwd = '') {
  if (!Array.isArray(sharedMcps) || !sharedMcps.length || !isUnityProjectDir(cwd)) return sharedMcps;
  return sharedMcps.map(server => {
    if (!server || server.enabled === false || server.transport !== 'stdio') return server;
    const isUnity = server.name === 'unity' || /(?:^|\/)unity$/iu.test(server.command || '');
    const hasFlag = Array.isArray(server.args) && server.args.includes('--project-path');
    if (!isUnity || hasFlag || server.env?.UNITY_PROJECT_PATH) return server;
    return { ...server, env: { ...(server.env || {}), UNITY_PROJECT_PATH: cwd } };
  });
}

const defaultTurnTimeout = 2 * 60 * 60 * 1000;
const maxProviderOutput = 120000;
const mcpApproval = { granular: { mcp_elicitations: true, rules: false, sandbox_approval: false } };

async function findBin(id) {
  const [key, binary] = definitions[id];
  const configured = process.env[key];
  const candidates = configured ? [configured] : [
    ...pathDirs.map(dir => join(dir, binary)),
    ...(id === 'anti' ? [projectTool] : []),
    ...(id === 'codex' && process.platform === 'darwin' ? [
      ...['/Applications', join(homedir(), 'Applications')].map(dir => join(dir, 'Codex.app', 'Contents', 'Resources', 'codex-cli', 'CodexCLI.app', 'Contents', 'MacOS', 'codex')),
    ] : []),
  ];
  for (const file of candidates) {
    if (typeof file !== 'string' || !isAbsolute(file)) continue;
    try {
      await access(file, constants.X_OK);
      return file;
    } catch {}
  }
  return null;
}

const installers = {
  anti: ['/bin/bash', 'https://antigravity.google/cli/install.sh'],
  claude: ['/bin/bash', 'https://claude.ai/install.sh'],
  codex: ['/bin/sh', 'https://chatgpt.com/codex/install.sh'],
};
let activeInstall;

export function canInstallProvider() {
  return ['darwin', 'linux'].includes(process.platform) && ['arm64', 'x64'].includes(process.arch);
}

export async function installProvider(id) {
  const problem = (status, message) => Object.assign(Error(message), { status });
  if (!Object.hasOwn(installers, id) || !canInstallProvider()) {
    throw problem(400, '이 환경에서는 공식 설치 안내를 이용하세요.');
  }
  if (activeInstall) {
    if (activeInstall.id === id) return activeInstall.done;
    throw problem(409, '다른 CLI를 설치 중입니다. 설치가 끝난 뒤 다시 시도하세요.');
  }
  const controller = new AbortController();
  const job = { id, controller, done: null };
  activeInstall = job;
  job.done = (async () => {
    if (await findBin(id)) return { installed: true };
    if (process.env[definitions[id][0]]) throw problem(409, '설정된 CLI 실행 경로를 먼저 확인하세요.');
    const [shell, url] = installers[id];
    const cwd = await mkdtemp(join(tmpdir(), 'quorum-cli-install-'));
    const script = join(cwd, 'install.sh');
    const env = {
      HOME: homedir(), PATH: '/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin',
      SHELL: process.env.SHELL || '/bin/sh', CODEX_NON_INTERACTIVE: '1',
    };
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(180_000)]);
    try {
      await exec('/usr/bin/curl', ['-fLsS', '--proto', '=https', '--proto-redir', '=https', '--max-time', '45', '-o', script, url], { cwd, env, signal });
      const installer = processLines(shell, [script], { cwd, env, signal, onLine: () => {} });
      installer.stdin.end();
      const result = await installer.done;
      const bin = await findBin(id);
      if (!bin || result.code !== 0 || !await version(bin, env)) throw Error('installer failed');
      return { installed: true };
    } catch {
      throw problem(502, '공식 설치 프로그램을 완료하지 못했습니다. 다시 시도하거나 공식 설치 안내를 확인하세요.');
    } finally {
      await rm(cwd, { recursive: true, force: true });
    }
  })();
  try {
    return await job.done;
  } finally {
    activeInstall = undefined;
  }
}

export function stopProviderInstall() {
  activeInstall?.controller.abort();
}

function timeoutMessage(turnTimeout) {
  const seconds = Math.ceil(turnTimeout / 1000);
  const limit = seconds % 3600 === 0 ? seconds / 3600 + '시간'
    : seconds % 60 === 0 ? seconds / 60 + '분' : seconds + '초';
  return '제한 시간 ' + limit + '에 도달해 중단했습니다. 같은 세션에서 이어갈 수 있습니다.';
}

function isResumeFailure(error) {
  if (['auth', 'quota'].includes(providerSignal(error))) return false;
  return /(?:session|thread|conversation).*(?:not found|expired|invalid|unknown|missing)|(?:no conversation found|no rollout found|could not resume|cannot resume|resume is unavailable)/iu.test(error?.message || '');
}

// 실패 원인 종류(entry.failure.kind): timeout, quota, approval, connection, session, empty, stopped, unknown.
// 문구는 기존 그대로 두고 종류만 함께 돌려줍니다. stopped는 중단 신호를 받은 collaboration이 정합니다.
function describe(error) {
  if (error?.code === 'CUA_UNAVAILABLE') return ['connection', '코덱의 컴퓨터 사용 도구에 연결하지 못했습니다. Codex 앱에서 컴퓨터 사용 설정을 확인하세요.'];
  const signal = providerSignal(error);
  if (signal === 'auth') return ['connection', '로그인이 필요합니다. 연결 설정에서 로그인 방법을 확인하세요.'];
  if (signal === 'quota') return ['quota', '계정 사용 한도에 도달했습니다. 사용량을 확인한 뒤 다시 시도하세요.'];
  const source = error?.message || '';
  if (/default_permissions/u.test(source)) return ['connection', 'Quorum의 Codex 권한 설정을 적용하지 못했습니다. 연결 화면에서 실행 상태를 확인하세요.'];
  if (isResumeFailure(error)) return ['session', '저장된 에이전트 세션을 이어가지 못했습니다. 세션을 초기화한 뒤 다시 시도하세요.'];
  if (error?.code === 'AGY_EMPTY' || error?.code === 'EMPTY_RESPONSE' || /empty model response/i.test(source)) {
    return ['empty', '에이전트가 빈 응답을 반환했습니다. 다시 보내 주세요.'];
  }
  if (/model.*(?:not found|unavailable|not supported|does not exist)/i.test(source)) {
    return ['connection', '선택한 모델을 사용할 수 없습니다. CLI 모델 설정을 확인하세요.'];
  }
  if (/permission denied|투입 권한/i.test(source)) return ['approval', '현재 권한으로 요청을 실행할 수 없습니다.'];
  if (error?.name === 'TimeoutError' || error?.code === 'ETIMEDOUT' || /timed? ?out\b|timeout/i.test(source)) {
    return ['timeout', '에이전트 응답이 제한 시간 안에 오지 않았습니다. 다시 시도하면 같은 세션에서 이어갑니다.'];
  }
  if (/^(?:ECONNRESET|ECONNREFUSED|ECONNABORTED|EPIPE|ENOTFOUND|EAI_AGAIN)$/u.test(String(error?.code || '')) || /socket hang up|fetch failed|connection (?:closed|reset|refused)|stream (?:closed|ended)/i.test(source)) {
    return ['connection', '에이전트와의 연결이 끊겼습니다. 연결을 확인한 뒤 다시 보내세요.'];
  }
  return ['unknown', '에이전트가 응답을 완료하지 못했습니다. 연결을 확인한 뒤 다시 보내세요.'];
}

export function failureKind(error) {
  return describe(error)[0];
}

function failure(kind, text) {
  return Object.assign(Error(text), { kind });
}

async function version(bin, env) {
  const { stdout } = await exec(bin, ['--version'], { env, timeout: 4000 });
  return stdout.match(/\b\d+\.\d+\.\d+(?:[-.][a-zA-Z0-9.]+)?\b/u)?.[0] || '';
}

async function codexComputerReady(bin, env) {
  if (process.platform !== 'darwin') return false;
  try {
    const { stdout } = await exec(bin, ['mcp', 'get', 'cua_repl', '--json'], { env, timeout: 3500 });
    const info = JSON.parse(stdout);
    const transport = info.transport;
    if (!info.enabled || transport?.type !== 'stdio' || !/\bcomputer\b/i.test(transport.env?.CUA_REPL_ENABLED_SURFACES || '')) return false;
    await access(transport.command, constants.X_OK);
    return true;
  } catch { return false; }
}

export function parseAntigravityModels(stdout) {
  const clean = stripAnsi(stdout).replace(/\r/gu, '');
  const seen = new Set();
  const list = [];
  for (const rawLine of clean.split('\n')) {
    const line = rawLine.trim();
    if (!line) continue;
    const match = line.match(/^([a-z0-9][-a-z0-9._:/@+]{0,119})(?:\t|\s{2,})(.+)$/iu);
    if (!match || /^(?:id|model|name|warn|warning|error|info|debug|notice|fatal):?$/iu.test(match[1])) continue;
    const info = modelInfo(match[1], 'selected', match[2].trim());
    if (!info || seen.has(info.id)) continue;
    seen.add(info.id);
    list.push({ id: info.id, label: info.label || info.id });
  }
  return list;
}

// Only the status command's own response establishes login state. A warning
// about an optional integration can be printed on either stream.
function cliLoginStatus(id, { stdout, stderr }, ok, models) {
  if (id === 'claude') {
    try {
      const { loggedIn } = JSON.parse(stdout);
      return loggedIn === false ? false : loggedIn === true && ok ? true : null;
    } catch { return null; }
  }
  const lines = [stdout, stderr].flatMap(value => stripAnsi(value).split(/\r?\n/u)).map(line => line.trim());
  const positive = id === 'anti' ? Boolean(models?.length) : lines.some(line => /^logged in using \S/iu.test(line));
  const negative = id === 'anti'
    ? lines.some(line => /^(?:not logged in|unauthenticated|login required|sign in required|not authenticated)\.?$/iu.test(line))
    : lines.some(line => /^not logged in\.?$/iu.test(line));
  if (positive === negative) return null;
  return negative ? false : ok ? true : null;
}

async function antiProbe(bin, cwd, env) {
  try {
    const output = await exec(bin, ['models'], { cwd, env, timeout: 6500 });
    const availableModels = parseAntigravityModels(output.stdout);
    const loggedIn = cliLoginStatus('anti', output, true, availableModels);
    return { loggedIn, availableModels };
  } catch (error) {
    const loggedIn = cliLoginStatus('anti', error, false);
    return { loggedIn, availableModels: [] };
  }
}

function accountField(value, limit = 160) {
  return typeof value === 'string' ? value.replace(/[\u0000-\u001f\u007f]/gu, '').trim().slice(0, limit) : '';
}

function accountEmail(value) {
  const email = accountField(value, 254);
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/u.test(email) ? email : '';
}

function claudeAccount(status) {
  const methods = { 'claude.ai': 'Claude 계정', apiKey: 'API 키', api_key: 'API 키', console: 'Anthropic Console' };
  const plan = status.planTier && status.planTier !== 'other' ? status.planTier : status.subscriptionType;
  const loginExpiresAt = typeof status.loginExpiresAt === 'string' && Number.isFinite(Date.parse(status.loginExpiresAt))
    ? status.loginExpiresAt
    : '';
  return {
    method: methods[status.authMethod] || 'Claude Code',
    email: accountEmail(status.email),
    workspace: accountField(status.orgName),
    plan: accountField(plan, 40),
    ...(loginExpiresAt && { loginExpiresAt }),
  };
}

function parseCodexModels(response) {
  const items = Array.isArray(response?.data) ? response.data : [];
  const seen = new Set();
  const list = [];
  for (const item of items) {
    if (!item || item.hidden) continue;
    const info = modelInfo(item.id || item.model, 'selected', item.displayName);
    if (!info || seen.has(info.id)) continue;
    seen.add(info.id);
    const efforts = Array.isArray(item.supportedReasoningEfforts)
      ? item.supportedReasoningEfforts.map(e => validEffort('codex', e?.reasoningEffort)).filter(Boolean)
      : [];
    const defaultEffort = validEffort('codex', item.defaultReasoningEffort);
    list.push({
      id: info.id,
      label: info.label || info.id,
      ...(item.isDefault && { isDefault: true }),
      ...(efforts.length && { efforts }),
      ...(defaultEffort && { defaultEffort }),
    });
  }
  return list;
}

async function codexAccount(bin, cwd, details, env) {
  const link = rpc(bin, ['app-server', '--listen', 'stdio://', '--disable', 'apps', '--disable', 'plugins', '--disable', 'hooks',
    ...await codexConfigArgs({ cwd, writable: false })], {
    cwd, env, signal: AbortSignal.timeout(8000), jsonrpc: false, handle: () => { throw Error(); }, notify: () => {},
  });
  try {
    await link.request('initialize', { clientInfo: { name: 'quorum_connection', title: 'Quorum', version: '0.3.0' } });
    link.notify('initialized');
    const configRead = link.request('config/read', { cwd, includeLayers: false }).catch(() => null);
    const modelListRead = link.request('model/list', {}).catch(() => null);
    if (!details) {
      const [config, modelList] = await Promise.all([configRead, modelListRead]);
      const availableModels = parseCodexModels(modelList);
      const fallbackDefault = availableModels.find(m => m.isDefault);
      const defaultEffort = validEffort('codex', config?.config?.model_reasoning_effort) || fallbackDefault?.defaultEffort || null;
      return {
        defaultModel: modelInfo(config?.config?.model, 'default') || (fallbackDefault ? modelInfo(fallbackDefault.id, 'default', fallbackDefault.label) : null),
        ...(defaultEffort && { defaultEffort }),
        availableModels,
      };
    }
    const { account } = await link.request('account/read', { refreshToken: false });
    if (!account) return null;
    if (account.type === 'chatgpt') {
      const [config, modelList, limits] = await Promise.all([
        configRead,
        modelListRead,
        link.request('account/rateLimits/read', {}).catch(() => null),
      ]);
      const availableModels = parseCodexModels(modelList);
      const fallbackDefault = availableModels.find(m => m.isDefault);
      const defaultEffort = validEffort('codex', config?.config?.model_reasoning_effort) || fallbackDefault?.defaultEffort || null;
      const credits = limits?.rateLimits?.credits;
      const rawBalance = credits?.hasCredits && credits?.balance !== undefined && credits?.balance !== null ? String(credits.balance).trim() : '';
      const creditsBalance = /^\d+(?:\.\d+)?$/u.test(rawBalance) ? rawBalance : '';
      const creditsUnlimited = Boolean(credits?.unlimited);
      const rawResetCount = limits?.rateLimitResetCredits?.availableCount;
      const resetCreditsCount = Number.isInteger(rawResetCount) && rawResetCount > 0 ? rawResetCount : undefined;
      return {
        account: {
          method: 'ChatGPT 계정',
          email: accountEmail(account.email),
          plan: accountField(account.planType, 40),
          ...(creditsBalance && { creditsBalance }),
          ...(creditsUnlimited && { creditsUnlimited: true }),
          ...(resetCreditsCount !== undefined && { resetCreditsCount }),
        },
        defaultModel: modelInfo(config?.config?.model, 'default') || (fallbackDefault ? modelInfo(fallbackDefault.id, 'default', fallbackDefault.label) : null),
        ...(defaultEffort && { defaultEffort }),
        availableModels,
        quota: codexQuota(limits),
      };
    }
    const [config, modelList] = await Promise.all([configRead, modelListRead]);
    const availableModels = parseCodexModels(modelList);
    const fallbackDefault = availableModels.find(m => m.isDefault);
    const defaultEffort = validEffort('codex', config?.config?.model_reasoning_effort) || fallbackDefault?.defaultEffort || null;
    return {
      account: { method: account.type === 'apiKey' ? 'API 키' : 'Codex 계정' },
      defaultModel: modelInfo(config?.config?.model, 'default') || (fallbackDefault ? modelInfo(fallbackDefault.id, 'default', fallbackDefault.label) : null),
      ...(defaultEffort && { defaultEffort }),
      availableModels,
    };
  } finally {
    link.stop();
    await link.exit.catch(() => {});
  }
}

function parseClaudeModels(rawModels) {
  const entries = Array.isArray(rawModels) ? rawModels : [];
  let defaultModel = null;
  let defaultId = '';
  for (const entry of entries) {
    if (entry?.value === 'default' && typeof entry.resolvedModel === 'string') {
      defaultModel = modelInfo(entry.resolvedModel, 'default');
      defaultId = defaultModel?.id || '';
      break;
    }
  }
  const seen = new Set();
  const availableModels = [];
  for (const entry of entries) {
    if (!entry || entry.value === 'default') continue;
    const rawId = entry.resolvedModel || entry.value;
    const info = modelInfo(rawId, 'selected', entry.displayName);
    if (!info || seen.has(info.id)) continue;
    seen.add(info.id);
    const efforts = Array.isArray(entry.supportedEffortLevels)
      ? entry.supportedEffortLevels.map(e => validEffort('claude', e)).filter(Boolean)
      : [];
    availableModels.push({
      id: info.id,
      label: info.label || info.id,
      ...(defaultId && info.id === defaultId && { isDefault: true }),
      ...(efforts.length && { efforts }),
      ...(entry.supportsEffort === false && { supportsEffort: false }),
    });
  }
  return { availableModels, defaultModel };
}

async function readClaudeQuota(bin, cwd, env) {
  const initId = randomUUID();
  const quotaId = randomUUID();
  let finish;
  let initModels = [];
  let initDefaultModel = null;
  const answer = new Promise(resolve => { finish = resolve; });
  const child = processLines(bin, [
    '--print', '--input-format', 'stream-json', '--output-format', 'stream-json', '--verbose',
    '--restricted', '--strict-mcp-config', '--mcp-config', '{"mcpServers":{}}', '--tools', '', '--no-session-persistence',
  ], {
    cwd, env, signal: AbortSignal.timeout(8500), onLine(event) {
      if (event.type !== 'control_response') return;
      const reply = event.response;
      if (reply?.request_id === initId) {
        if (reply.subtype !== 'success') return finish({ quota: [], availableModels: [], defaultModel: null });
        const parsed = parseClaudeModels(reply.response?.models);
        initModels = parsed.availableModels;
        initDefaultModel = parsed.defaultModel;
        child.send({ type: 'control_request', request_id: quotaId, request: { subtype: 'get_usage' } });
      }
      if (reply?.request_id === quotaId) {
        finish({ quota: claudeQuota(reply.response), availableModels: initModels, defaultModel: initDefaultModel });
      }
    },
  });
  try {
    child.send({ type: 'control_request', request_id: initId, request: { subtype: 'initialize' } });
    return await Promise.race([answer, child.done.then(() => ({ quota: [], availableModels: initModels, defaultModel: initDefaultModel }))]);
  } catch {
    return { quota: [], availableModels: initModels, defaultModel: initDefaultModel };
  } finally {
    child.stop();
    await child.done.catch(() => {});
  }
}

async function readAntigravityQuota(bin, cwd, env) {
  try {
    const { stdout } = await exec(bin, ['--print', '/usage', '--output-format', 'json', '--print-timeout', '8s'], {
      cwd, env, timeout: 10500, maxBuffer: 200000,
    });
    const report = JSON.parse(stdout);
    return report.status === 'SUCCESS' ? antigravityQuota(report.response) : [];
  } catch {
    return [];
  }
}

// accountEnvs: 에이전트 id → 활성 계정 프로필의 환경 변수. 없으면 기본 계정입니다.
export async function connections(cwd, details = false, accountEnvs = {}, { computerAvailable, onlyAgents } = {}) {
  const hasComputerStatus = typeof computerAvailable === 'boolean';
  const targets = Array.isArray(onlyAgents) && onlyAgents.length
    ? agentIds.filter(id => onlyAgents.includes(id))
    : agentIds;
  return Promise.all(targets.map(async id => {
    const env = accountEnv(accountEnvs[id]);
    const bin = await findBin(id);
    if (!bin) {
      const configured = Boolean(process.env[definitions[id][0]]);
      return {
        ...agents[id], installed: false, installAvailable: !configured && canInstallProvider(), loggedIn: false, version: '',
        ...(configured && { connectionIssue: 'cli-path' }), capabilities: capabilitiesOf(id),
      };
    }
    let installedVersion = '';
    let loggedIn = null;
    let account;
    let defaultModel;
    let defaultEffort;
    let availableModels;
    let quota;
    let computerUse = false;
    let connectionIssue;
    try {
      installedVersion = await version(bin, env);
      if (id === 'claude') {
        const { stdout } = await exec(bin, ['auth', 'status', '--json'], { env, timeout: 8000 });
        const status = JSON.parse(stdout);
        loggedIn = typeof status.loggedIn === 'boolean' ? status.loggedIn : null;
        if (details && loggedIn) {
          account = claudeAccount(status);
          const claudeInfo = await readClaudeQuota(bin, cwd, env).catch(() => ({ quota: [], availableModels: [], defaultModel: null }));
          quota = claudeInfo.quota;
          availableModels = claudeInfo.availableModels;
          defaultModel = claudeInfo.defaultModel || defaultModel;
        }
      } else if (id === 'codex') {
        const output = await exec(bin, ['login', 'status'], { env, timeout: 4500 });
        loggedIn = cliLoginStatus(id, output, true);
        if (loggedIn) {
          const [profile, available] = await Promise.all([
            codexAccount(bin, cwd, details, env).catch(() => {
              connectionIssue = 'codex-start';
              return null;
            }),
            hasComputerStatus ? Promise.resolve(computerAvailable) : codexComputerReady(bin, env),
          ]);
          ({ account, defaultModel, defaultEffort, availableModels, quota } = profile || {});
          computerUse = available;
        }
      } else {
        const [antiResult, antiQuota] = await Promise.all([
          antiProbe(bin, cwd, env),
          details ? readAntigravityQuota(bin, cwd, env) : undefined,
        ]);
        loggedIn = antiResult.loggedIn;
        availableModels = antiResult.availableModels;
        quota = antiQuota;
        if (quota?.length) loggedIn = true;
        if (details && loggedIn) {
          account = { method: 'Antigravity CLI', identityUnavailable: true };
        }
      }
      if (hasComputerStatus && loggedIn) computerUse = computerAvailable;
    } catch (error) {
      if (cliLoginStatus(id, error, false) === false) loggedIn = false;
      else if (!installedVersion) connectionIssue = 'cli-start';
    }
    return {
      ...agents[id],
      installed: true,
      loggedIn,
      version: installedVersion,
      ...(connectionIssue && { connectionIssue }),
      defaultModel,
      ...(defaultEffort && { defaultEffort }),
      ...(availableModels?.length && { availableModels }),
      computerUse,
      capabilities: capabilitiesOf(id),
      ...(details && { account, quota }),
    };
  }));
}

const loginJobs = new Map();
const loginArgs = { claude: ['auth', 'login'], codex: ['login'] };
const stripAnsi = text => String(text || '').replace(/\x1b\[[0-9;]*[a-zA-Z]/g, '');

function extractLoginUrl(id, text, deviceAuth) {
  const origins = id === 'claude'
    ? ['https://claude.ai', 'https://claude.com', 'https://platform.claude.com', 'https://console.anthropic.com']
    : ['https://auth.openai.com', 'https://chatgpt.com'];
  for (const [, match] of stripAnsi(text).matchAll(/(https:\/\/[^\s"'<>]+)(?=[\s"'<>])/giu)) {
    const url = URL.parse(match.replace(/[).,;]+$/u, ''));
    if (url && origins.includes(url.origin) && !url.username && !url.password
      && (deviceAuth ? url.pathname === '/codex/device' : /\/(?:oauth\/)?authorize(?:\/|$)/u.test(url.pathname))) return url.href;
  }
  return '';
}

function jobKey(id, extraEnv) {
  return `${id}:${Object.entries(extraEnv || {}).sort().map(([k, v]) => `${k}=${v}`).join(';')}`;
}

function browserLoginView(job) {
  const acceptsCode = job.provider === 'claude' && job.status === 'pending' && Boolean(job.url) && !job.submitted;
  return {
    sessionId: job.id, status: job.status, message: job.message,
    url: job.submitted ? '' : job.url, acceptsCode, submitted: job.submitted,
    ...(job.status === 'pending' && job.deviceCode && { deviceCode: job.deviceCode }),
  };
}

export function continueBrowserLogin(id, extraEnv, owner, action, { sessionId, code }) {
  const job = loginJobs.get(jobKey(id, extraEnv));
  if (!job || job.id !== sessionId || job.owner !== owner) {
    throw Object.assign(Error('로그인 요청이 만료되었습니다. 다시 시작하세요.'), { status: 404 });
  }
  if (action === 'cancel' && job.status === 'pending') {
    job.status = 'cancelled';
    job.message = '로그인을 취소했습니다.';
    job.url = '';
    job.child.kill('SIGTERM');
  }
  if (action === 'code' && browserLoginView(job).acceptsCode) {
    const value = typeof code === 'string' ? code.trim() : '';
    if (!/^[^\s\u0000-\u001f\u007f]{8,2048}$/u.test(value)) {
      throw Object.assign(Error('Claude 인증 페이지에 표시된 코드를 입력하세요.'), { status: 400 });
    }
    job.submitted = true;
    job.url = '';
    job.message = 'Claude에서 코드를 확인하는 중입니다…';
    job.child.stdin.end(value + '\n');
  }
  return browserLoginView(job);
}

export async function startBrowserLogin(id, extraEnv = {}, { spawnImpl = spawn, owner = '', cwd, deviceAuth = false } = {}) {
  const args = id === 'codex' && deviceAuth ? ['login', '--device-auth'] : loginArgs[id];
  if (!args) throw Object.assign(Error('지원하지 않는 에이전트입니다.'), { status: 400 });
  const bin = await findBin(id);
  if (!bin) throw Object.assign(Error('에이전트 CLI를 찾지 못했습니다. 먼저 설치하세요.'), { status: 400 });

  const key = jobKey(id, extraEnv);
  const existing = loginJobs.get(key);
  if (existing && existing.status === 'pending' && Date.now() - existing.startedAt < 180_000) {
    if (existing.owner !== owner || existing.deviceAuth !== deviceAuth) {
      throw Object.assign(Error('이미 로그인 중입니다. 진행 중인 로그인을 취소한 뒤 다시 시도하세요.'), { status: 409 });
    }
    return { started: false, ...browserLoginView(existing) };
  }
  if (existing?.timer) clearTimeout(existing.timer);
  try { existing?.child?.kill?.('SIGTERM'); } catch {}

  const child = spawnImpl(bin, args, {
    cwd, env: { ...accountEnv(extraEnv), BROWSER: '/usr/bin/false' },
    stdio: [id === 'claude' ? 'pipe' : 'ignore', 'pipe', 'pipe'],
  });
  const job = {
    id: randomUUID(), provider: id, owner, child, submitted: false, deviceAuth, deviceCode: '',
    startedAt: Date.now(),
    status: 'pending',
    url: '',
    output: '',
    message: '브라우저 로그인 창을 여는 중입니다…',
    timer: null,
  };
  loginJobs.set(key, job);

  let settled = false;
  let settleWait;
  const firstUpdate = new Promise(resolve => { settleWait = resolve; });
  const finishWait = () => {
    if (!settled) { settled = true; settleWait(); }
  };

  job.timer = setTimeout(() => {
    if (job.status === 'pending') {
      job.status = 'error';
      job.message = '로그인 대기 시간(3분)이 지났습니다. 다시 시도하세요.';
      job.url = '';
    }
    try { child.kill('SIGTERM'); } catch {}
    finishWait();
  }, 180_000);
  job.timer.unref?.();

  const onChunk = chunk => {
    if (job.status !== 'pending' || job.submitted || (job.url && (!deviceAuth || job.deviceCode))) return;
    job.output = (job.output + chunk.toString('utf8')).slice(-8192);
    const url = extractLoginUrl(id, job.output, deviceAuth);
    const code = deviceAuth ? /^\s*([A-Z\d]{4,5}-[A-Z\d]{4,5})[ \t]*\r?\n/mu.exec(stripAnsi(job.output))?.[1] : '';
    if (url && (!deviceAuth || code)) {
      job.url = url;
      job.deviceCode = code || '';
      job.output = '';
      job.message = deviceAuth
        ? 'ChatGPT 인증 페이지에 Quorum에 표시된 일회용 코드를 입력하세요.'
        : '브라우저에서 로그인을 완료하세요. 완료되면 자동으로 연결됩니다.';
      setTimeout(finishWait, 80).unref?.();
    }
  };
  child.stdout?.on('data', onChunk);
  child.stderr?.on('data', onChunk);
  child.stdin?.on('error', () => {});
  child.once('error', () => {
    clearTimeout(job.timer);
    job.status = 'error';
    job.message = '로그인 명령을 실행하지 못했습니다.';
    finishWait();
  });
  child.once('close', code => {
    clearTimeout(job.timer);
    if (job.status === 'pending' && code === 0) {
      job.status = 'done';
      job.message = '로그인을 완료했습니다. 연결 상태를 확인합니다.';
    } else if (job.status === 'pending') {
      job.status = 'error';
      job.url = '';
      job.message = deviceAuth
        ? '기기 코드 로그인을 시작하지 못했습니다. ChatGPT의 보안 설정에서 기기 코드 로그인이 허용되어 있는지 확인하세요.'
        : '로그인 명령이 종료되었습니다. 다시 시작하거나 다른 로그인 방법을 선택하세요.';
    }
    job.output = '';
    job.deviceCode = '';
    finishWait();
  });

  await Promise.race([firstUpdate, sleep(2200)]);
  return { started: true, ...browserLoginView(job) };
}

export function stopBrowserLogins() {
  for (const job of loginJobs.values()) {
    clearTimeout(job.timer);
    if (job.status === 'pending') job.child.kill('SIGTERM');
  }
}

let antigravityLogin;

function antigravityLoginView(job) {
  return {
    sessionId: job.id,
    status: job.status,
    url: job.status === 'pending' && !job.submitted ? job.url : '',
    submitted: job.submitted,
  };
}

function googleLoginUrl(output) {
  for (const match of stripAnsi(output).matchAll(/^\s*(https:\/\/[^\s"'<>]+)[ \t]*\r?\n/gmu)) {
    const url = URL.parse(match[1]);
    if (url?.origin === 'https://accounts.google.com' && !url.username && !url.password
      && ['/o/oauth2/auth', '/o/oauth2/v2/auth'].includes(url.pathname)) return url.href;
  }
  return '';
}

function finishAntigravityLogin(job, status) {
  clearTimeout(job.timer);
  job.status = status;
  job.url = '';
}

function stopAntigravityLoginJob(job, status) {
  finishAntigravityLogin(job, status);
  job.child?.stdin.destroy();
  job.child?.kill('SIGTERM');
  if (job.child) {
    const timer = setTimeout(() => job.child?.kill('SIGKILL'), 1000);
    timer.unref();
  }
}

export async function startAntigravityLogin(owner, cwd) {
  const bin = await findBin('anti');
  if (!bin) throw Object.assign(Error('Antigravity CLI를 먼저 설치하세요.'), { status: 400 });
  const active = antigravityLogin;
  if (active?.child) {
    if (active.owner === owner && active.status === 'pending') return antigravityLoginView(active);
    throw Object.assign(Error('다른 Antigravity 로그인이 진행 중입니다. 잠시 후 다시 시도하세요.'), { status: 409 });
  }

  const child = spawn(bin, ['acp', '--login'], { cwd, env: accountEnv(), stdio: ['pipe', 'pipe', 'pipe'] });
  const job = { id: randomUUID(), owner, child, status: 'pending', url: '', submitted: false };
  antigravityLogin = job;
  job.timer = setTimeout(() => stopAntigravityLoginJob(job, 'expired'), 180_000);
  job.timer.unref();

  // Keep only the validated Google URL. The CLI's output after code submission may contain credentials.
  function readLoginOutput(stream) {
    let output = '';
    stream.on('data', chunk => {
      if (job.status !== 'pending' || job.submitted || job.url) {
        output = '';
        return;
      }
      output = (output + chunk.toString('utf8')).slice(-8192);
      job.url = googleLoginUrl(output);
      if (job.url) output = '';
    });
  }
  readLoginOutput(child.stdout);
  readLoginOutput(child.stderr);
  child.stdin.on('error', () => {
    if (job.status === 'pending') stopAntigravityLoginJob(job, 'error');
  });
  child.once('error', () => {
    if (job.status === 'pending') finishAntigravityLogin(job, 'error');
  });
  child.once('close', code => {
    job.child = null;
    if (job.status === 'pending') finishAntigravityLogin(job, code === 0 ? 'done' : 'error');
  });
  return antigravityLoginView(job);
}

export function continueAntigravityLogin(owner, action, { sessionId, code }) {
  const job = antigravityLogin;
  if (!job || job.id !== sessionId || job.owner !== owner) {
    throw Object.assign(Error('로그인 요청이 만료되었습니다. 다시 시작하세요.'), { status: 404 });
  }
  if (action === 'cancel' && job.status === 'pending') stopAntigravityLoginJob(job, 'cancelled');
  if (action === 'code' && job.status === 'pending' && !job.submitted) {
    if (!job.url) throw Object.assign(Error('Google 인증 페이지가 열릴 때까지 기다려 주세요.'), { status: 409 });
    const value = typeof code === 'string' ? code.trim() : '';
    if (!/^[a-zA-Z0-9_/-]{8,1024}$/u.test(value)) {
      throw Object.assign(Error('Google 인증 페이지에 표시된 코드를 입력하세요.'), { status: 400 });
    }
    job.submitted = true;
    job.url = '';
    job.child.stdin.end(value + '\n');
  }
  return antigravityLoginView(job);
}

export function stopAntigravityLogin() {
  if (antigravityLogin?.child && antigravityLogin.status === 'pending') {
    stopAntigravityLoginJob(antigravityLogin, 'cancelled');
  }
}

// 비활성 계정 프로필의 로그인 여부와 플랜·이메일을 확인합니다(읽기 전용 상태 명령).
export async function profileProbe(id, extra) {
  if (id !== 'claude' && id !== 'codex') return { loggedIn: null };
  const bin = await findBin(id);
  if (!bin) return { loggedIn: null };
  const env = accountEnv(extra);
  try {
    if (id === 'claude') {
      const { stdout } = await exec(bin, ['auth', 'status', '--json'], { env, timeout: 8000 });
      const status = JSON.parse(stdout);
      if (status.loggedIn !== true) return { loggedIn: status.loggedIn === false ? false : null };
      const acc = claudeAccount(status);
      return {
        loggedIn: true,
        ...(acc.email && { email: acc.email }),
        ...(acc.plan && { plan: acc.plan }),
      };
    }
    const output = await exec(bin, ['login', 'status'], { env, timeout: 4500 });
    return { loggedIn: cliLoginStatus(id, output, true) };
  } catch (error) {
    return { loggedIn: cliLoginStatus(id, error, false) };
  }
}

// 비활성 계정 프로필의 로그인 여부만 확인합니다(읽기 전용 상태 명령). 모르면 null입니다.
export async function loginStatus(id, extra) {
  return (await profileProbe(id, extra)).loggedIn;
}

const claudeTestAllowlist = [
  'Bash(npm test*)', 'Bash(npm run test*)', 'Bash(npm run lint*)', 'Bash(npm run build*)',
  'Bash(npm run typecheck*)', 'Bash(npm run check*)',
  'Bash(pnpm test*)', 'Bash(pnpm run test*)', 'Bash(pnpm run build*)', 'Bash(pnpm run lint*)',
  'Bash(yarn test*)', 'Bash(yarn build*)', 'Bash(yarn lint*)',
  'Bash(npx tsc*)', 'Bash(npx vitest*)', 'Bash(npx jest*)',
  'Bash(node --test*)', 'Bash(node --check*)', 'Bash(pytest*)', 'Bash(go test*)', 'Bash(cargo test*)',
];

// 턴마다 Quorum MCP 서버(화면 캡처·브라우저·명령·컴퓨터 사용)를 붙이는 설정입니다.
function captureMcp(capture) {
  return capture?.mcp?.command ? capture.mcp : null;
}

function quorumMcp(capture, computer, browser, shell, daemon, protocol) {
  const cap = captureMcp(capture);
  const cua = computer?.mcp?.command ? computer.mcp : null;
  const brw = browser?.mcp?.command ? browser.mcp : null;
  const sh = shell?.mcp?.command ? shell.mcp : null;
  const dmn = daemon?.mcp?.command ? daemon.mcp : null;
  const proto = protocol?.mcp?.command ? protocol.mcp : null;
  const base = cap || cua || brw || sh || dmn || proto;
  if (!base) return null;
  return {
    command: base.command,
    args: base.args,
    script: base.script,
    env: { ...(cap?.env || {}), ...(brw?.env || {}), ...(sh?.env || {}), ...(dmn?.env || {}), ...(cua?.env || {}), ...(proto?.env || {}) },
    dirs: [...new Set([capture?.dir, browser?.dir, computer?.dir].filter(path => typeof path === 'string' && isAbsolute(path)))],
    tools: [
      ...(cap ? [captureTool] : []),
      ...(brw ? browserTools : []),
      ...(sh ? [shellTool] : []),
      ...(dmn ? daemonTools : []),
      ...(cua ? computerTools : []),
      ...(Array.isArray(protocol?.tools) ? protocol.tools : []),
    ],
  };
}

// Claude에 붙일 MCP 서버 설정({mcpServers})입니다. Quorum 서버의 env에는 턴 토큰이, 공용 MCP의 env에는 사용자 비밀이 들 수 있으므로
// claude()는 이 내용을 인자가 아니라 권한 0600 임시 파일로 넘깁니다(--mcp-config는 JSON 파일 경로를 받음).
export function claudeMcpConfig(options) {
  const { capture, computer, browser, shell, daemon, protocol, sharedMcps = [] } = options;
  const mcp = quorumMcp(capture, computer, browser, shell, daemon, protocol);
  const mergedMcpMap = {
    ...toClaudeMcpMap(sharedMcps),
    ...(mcp ? { [captureServer]: { type: 'stdio', command: mcp.command, args: mcp.args, env: mcp.env } } : {}),
  };
  return Object.keys(mergedMcpMap).length ? { mcpServers: mergedMcpMap } : null;
}

// mcpConfigFile: claudeMcpConfig()를 써 둔 파일 경로입니다. 실제 실행(claude())은 늘 파일로 넘기고,
// 경로가 없을 때 JSON을 그대로 넣는 것은 인자 모양을 확인하는 테스트용입니다.
export function claudeArgs(options) {
  const { writable, outputSchema, preferredModel, preferredEffort, allowTestShell, fullAccess, attachmentDir, session, systemPrompt, sessionName, capture, computer, browser, shell, daemon, protocol, sharedMcps = [], mcpConfigFile } = options;
  const full = Boolean(writable && fullAccess);
  const allowBash = Boolean(writable && !options.workspaceOnly && (allowTestShell || fullAccess));
  const tools = writable
    ? allowBash ? 'Read,Glob,Grep,Edit,Write,Agent,Skill,Bash' : 'Read,Glob,Grep,Edit,Write,Agent,Skill'
    : 'Read,Glob,Grep,Agent,Skill';
  const validModel = modelInfo(preferredModel, 'selected');
  const effort = validEffort('claude', preferredEffort);
  const mcp = quorumMcp(capture, computer, browser, shell, daemon, protocol);
  const hasCapture = Boolean(captureMcp(capture));
  const hasComputer = Boolean(computer?.mcp?.command);
  const hasBrowser = Boolean(browser?.mcp?.command);
  const hasShell = Boolean(shell?.mcp?.command);
  const hasDaemon = Boolean(daemon?.mcp?.command);
  const protoTools = protocol?.mcp?.command && Array.isArray(protocol?.tools) ? protocol.tools.map(protocolClaudeTool) : [];
  const sharedMcpMap = toClaudeMcpMap(sharedMcps);
  const sharedAllowed = Object.keys(sharedMcpMap).map(name => `mcp__${name}__*`);
  const allowed = [
    ...(allowBash ? claudeTestAllowlist : []),
    ...(hasCapture ? [captureClaudeTool] : []),
    ...(hasBrowser ? browserClaudeTools : []),
    ...(hasShell ? [shellClaudeTool] : []),
    ...(hasDaemon ? daemonClaudeTools : []),
    ...(hasComputer ? computerClaudeTools : []),
    ...protoTools,
    ...sharedAllowed,
  ];
  const mcpConfig = claudeMcpConfig(options);
  return [
    '--print', '--verbose', '--output-format', 'stream-json', '--include-partial-messages',
    '--system-prompt-snapshot', 'off',
    '--tools', tools, '--permission-mode', full ? 'bypassPermissions' : writable ? 'acceptEdits' : 'dontAsk',
    ...(allowed.length ? ['--allowedTools', ...allowed] : []),
    '--disallowedTools', ...authFolderRules(),
    ...(options.workspaceOnly ? ['--strict-mcp-config'] : []),
    ...(mcpConfig ? ['--mcp-config', mcpConfigFile || JSON.stringify(mcpConfig)] : []),
    ...(validModel ? ['--model', validModel.id] : []),
    ...(effort ? ['--effort', effort] : []),
    ...(attachmentDir ? ['--add-dir', attachmentDir] : []),
    ...(Array.isArray(options.relatedWorkspaces) ? options.relatedWorkspaces.flatMap(dir => ['--add-dir', dir]) : []),
    ...(mcp ? mcp.dirs.flatMap(dir => ['--add-dir', dir]) : []),
    ...(systemPrompt ? ['--append-system-prompt', systemPrompt] : []),
    ...(!session && sessionName ? ['--name', sessionName] : []),
    ...(outputSchema ? ['--json-schema', JSON.stringify(outputSchema)] : []),
    ...(session && !options.rustRuntime ? ['--resume', session] : []),
  ];
}

// 서버가 턴 도중 멈추면 MCP 설정 임시 폴더가 남을 수 있습니다. 프로세스마다 한 번, 가장 긴 턴 시간보다 오래된 것을 지웁니다.
let staleMcpSweep = null;
function sweepStaleMcpDirs(now = Date.now()) {
  staleMcpSweep ||= (async () => {
    const base = tmpdir();
    const names = await readdir(base).catch(() => []);
    for (const name of names.filter(item => /^quorum-mcp-[\w-]+$/u.test(item))) {
      const dir = join(base, name);
      const info = await lstat(dir).catch(() => null);
      if (info?.isDirectory() && info.uid === process.getuid?.() && now - info.mtimeMs > Math.max(defaultTurnTimeout, Number(process.env.QUORUM_TURN_TIMEOUT || process.env.HABLYU_TURN_TIMEOUT) || 0) + 10 * 60 * 1000) {
        await rm(dir, { recursive: true, force: true }).catch(() => {});
      }
    }
  })().catch(() => {});
  return staleMcpSweep;
}

async function claude(bin, options) {
  const { cwd, env, signal, prompt, onSession, onModel, onContext, onText, onActivity, onTrace } = options;
  const mcpConfig = claudeMcpConfig(options);
  // 설정 파일은 이 턴만 쓰는 0700 임시 폴더 안 0600 파일이고, 턴이 끝나면 지웁니다.
  if (mcpConfig) await sweepStaleMcpDirs();
  const mcpDir = mcpConfig ? await mkdtemp(join(tmpdir(), 'quorum-mcp-')) : '';
  try {
    let mcpConfigFile;
    if (mcpDir) {
      mcpConfigFile = join(mcpDir, 'mcp.json');
      await writeFile(mcpConfigFile, JSON.stringify(mcpConfig), { mode: 0o600, flag: 'wx' });
    }
    const args = claudeArgs({ ...options, mcpConfigFile });
    const wire = createClaudeWireHandler({
      onSession, onModel, onContext, onText, onActivity, onTrace, onPlan: options.onPlan, onCommandResult: options.onCommandResult, maxOutput: maxProviderOutput,
    });
    const child = options.spawnLines(bin, args, { cwd, env, signal, onLine: wire.onLine });
    child.stdin.end(prompt);
    const { code, stderr } = await child.done;
    return wire.finish(code, stderr);
  } finally {
    if (mcpDir) await rm(mcpDir, { recursive: true, force: true }).catch(() => {});
  }
}

async function codexSkillInputs(link, cwd, request, autoSkills = []) {
  const names = new Set([
    ...[...String(request || '').matchAll(/\$([\p{L}\p{N}_-]+)/gu)].map(match => match[1]),
    ...(Array.isArray(autoSkills) ? autoSkills : []).filter(name => typeof name === 'string' && name),
  ]);
  if (!names.size) return [];
  const catalog = await link.request('skills/list', { cwds: [cwd] }).catch(() => null);
  const skills = catalog?.data?.[0]?.skills || [];
  return [...names].flatMap(name => {
    const skill = skills.find(item => item.name === name && item.enabled !== false && isAbsolute(item.path || ''));
    return skill ? [{ type: 'skill', name, path: skill.path }] : [];
  });
}

function codexComputerPermission(params, threadId) {
  const meta = params?._meta;
  if (!threadId || params?.threadId !== threadId || params.serverName !== 'cua_repl' || params.mode !== 'form'
    || meta?.connector_id !== 'computer-use' || meta?.codex_approval_kind !== 'mcp_tool_call'
    || !params.requestedSchema?.properties || Object.keys(params.requestedSchema.properties).length) return null;
  const app = Array.isArray(meta.tool_params_display) && meta.tool_params_display.find(item => item?.name === 'app');
  const name = accountField(app?.value, 100).trim();
  return name ? { kind: 'computer', server: '컴퓨터 사용', tool: name } : null;
}

// 계속 허용의 키로 쓰는 도구 식별자. 잘라서 쓰면 다른 도구와 겹칠 수 있으므로 너무 길면 없는 것으로 본다.
const toolIdLength = 120;
function mcpToolId(value) {
  if (typeof value !== 'string') return undefined;
  const id = value.trim();
  return id && id.length <= toolIdLength ? id : undefined;
}

export function codexMcpPermission(params, threadId, computerUse) {
  if (!threadId || params?.threadId !== threadId) return null;
  if (!['form', 'openai/form', 'openaiForm'].includes(params?.mode)) return null;
  if (params?._meta?.codex_approval_kind !== 'mcp_tool_call') return null;
  if (params.requestedSchema?.properties && Object.keys(params.requestedSchema.properties).length) return null;
  if (params.serverName === 'cua_repl') return computerUse ? codexComputerPermission(params, threadId) : null;
  const server = accountField(params.serverName, 80).trim();
  if (!server) return null;
  const tool = accountField(params._meta?.tool_title || params._meta?.tool_name || params.message || 'MCP 도구', 120).trim() || 'MCP 도구';
  const toolId = mcpToolId(params._meta?.tool_name);
  return toolId ? { kind: 'mcp', server, tool, toolId } : { kind: 'mcp', server, tool };
}

// 턴 토큰처럼 프로세스 인자에 넣지 않을 Quorum MCP 환경 변수입니다(이름이 _TOKEN으로 끝나는 것).
// Codex는 이 값을 app-server 프로세스의 환경 변수로 받고, MCP 설정의 env_vars로 그 이름만 Quorum MCP 서버에 넘깁니다.
const secretEnvName = name => /_TOKEN$/u.test(name);
export function codexMcpSecretEnv({ capture, computer, browser, shell, daemon, protocol } = {}) {
  const mcp = quorumMcp(capture, computer, browser, shell, daemon, protocol);
  return Object.fromEntries(Object.entries(mcp?.env || {}).filter(([name]) => secretEnvName(name)));
}

// Codex 격리 설정(-c 인자)입니다. 실제 턴과 격리 확인(codex sandbox -P hablyu_local)이 같은 값을 쓰도록 따로 둡니다.
// capture가 있으면 Quorum MCP 서버를 붙이고, 격리 안에서도 그 프로세스가 돌도록 node 실행 파일·스크립트·OpenSSL 설정과
// 캡처 저장 폴더 읽기를 허용합니다(첨부 폴더 attachmentRead와 같은 방식).
export async function codexConfigArgs({ cwd, writable, fullAccess, computerUse, attachmentDir, capture, computer, browser, shell, daemon, protocol, sharedMcps = [] }) {
  const full = Boolean(writable && fullAccess);
  const fsMode = writable ? 'write' : 'read';
  const mcp = quorumMcp(capture, computer, browser, shell, daemon, protocol);
  const computerRuntime = computerUse || mcp ? ', "/System/Library/OpenSSL"="read"' : '';
  // The macOS capture helper hands the tool an image from its own temporary directory.
  const captureDirectory = computerUse && process.platform === 'darwin'
    ? join(await realpath(tmpdir()).catch(() => tmpdir()), 'com.openai.sky.CUAService') : '';
  const captureRead = captureDirectory ? `, ${JSON.stringify(captureDirectory)}="read"` : '';
  const attachmentRead = attachmentDir ? `, ${JSON.stringify(attachmentDir)}="read"` : '';
  const mcpReads = mcp ? [mcp.command, mcp.script, ...mcp.dirs].filter(path => typeof path === 'string' && isAbsolute(path)) : [];
  if (mcp) {
    const real = await realpath(mcp.command).catch(() => '');
    if (real && real !== mcp.command) mcpReads.push(real);
  }
  const sharedBins = (sharedMcps || [])
    .filter(s => s?.enabled !== false && s?.transport === 'stdio' && typeof s.command === 'string' && isAbsolute(s.command))
    .map(s => s.command);
  const sharedReals = await Promise.all(sharedBins.map(p => realpath(p).catch(() => '')));
  mcpReads.push(...sharedBins, ...sharedReals.filter(Boolean));
  const screenshotRead = [...new Set(mcpReads)].map(path => `, ${JSON.stringify(path)}="read"`).join('');
  // 작업 폴더가 보호 폴더를 품고 있으면(홈 폴더를 작업 폴더로 고른 경우 등) 그 아래를 막습니다. 그 밖의 경우 격리가 이미 막습니다.
  const authBase = await realpath(defaultLocalAuthBase()).catch(() => defaultLocalAuthBase());
  const realCwd = cwd ? await realpath(cwd).catch(() => cwd) : '';
  const authRel = realCwd ? relative(realCwd, authBase) : '';
  const authDeny = authRel && !authRel.startsWith('..') && !isAbsolute(authRel) ? `, ${JSON.stringify(authRel)}="deny"` : '';
  const filesystem = `{":minimal"="read", ":workspace_roots"={"."="${fsMode}", ".git"="read", ".codex"="read", ".agents"="read", ".aws"="deny", ".env*"="deny", "**/.env*"="deny"${authDeny}}${computerRuntime}${captureRead}${attachmentRead}${screenshotRead}}`;
  const tomlTable = value => '{' + Object.entries(value).map(([key, item]) => `${JSON.stringify(key)}=${JSON.stringify(item)}`).join(',') + '}';
  const enabledToolsList = `[${mcp ? mcp.tools.map(name => JSON.stringify(name)).join(',') : ''}]`;
  const plainEnv = Object.fromEntries(Object.entries(mcp?.env || {}).filter(([name]) => !secretEnvName(name)));
  const secretNames = Object.keys(mcp?.env || {}).filter(secretEnvName);
  const envVars = secretNames.length ? `env_vars=[${secretNames.map(name => JSON.stringify(name)).join(',')}],` : '';
  const mcpServer = mcp ? [
    '-c', `mcp_servers.${captureServer}={command=${JSON.stringify(mcp.command)},args=${JSON.stringify(mcp.args)},env=${tomlTable(plainEnv)},${envVars}`
      + `startup_timeout_sec=20,tool_timeout_sec=960,enabled_tools=${enabledToolsList},default_tools_approval_mode="approve"}`,
  ] : [];
  const sharedServerArgs = toCodexMcpArgs(sharedMcps);
  if (full) {
    return [
      ...mcpServer,
      ...sharedServerArgs,
      '-c', 'shell_environment_policy.inherit="all"',
      // 턴 토큰은 app-server 환경 변수로 들어오므로, 전체 권한에서 에이전트가 돌리는 명령에는 넘기지 않습니다.
      '-c', 'shell_environment_policy.exclude=["QUORUM_*_TOKEN"]',
      '-c', 'sandbox_mode="danger-full-access"',
    ];
  }
  return [
    ...mcpServer,
    ...sharedServerArgs,
    '-c', 'web_search="disabled"', '-c', 'shell_environment_policy.inherit="core"',
    '-c', 'default_permissions="hablyu_local"',
    '-c', 'permissions.hablyu_local.network={enabled=true,allow_local_binding=true,domains={"localhost"="allow","127.0.0.1"="allow"}}',
    '-c', 'permissions.hablyu_local.filesystem=' + filesystem,
  ];
}

// Quorum이 붙인 캡처·브라우저·명령·서버·컴퓨터 도구는 MCP 호출 단계에서 통과시키고, 실제 앱/명령 승인은 호스트(/api/computer, /api/shell, /api/daemon)가 묻습니다.
export function isCaptureCall(params, threadId, computer, browser, shell, daemon, protocol) {
  const allowed = new Set([
    captureTool,
    ...(computer?.mcp ? computerTools : []),
    ...(browser?.mcp ? browserTools : []),
    ...(shell?.mcp ? [shellTool] : []),
    ...(daemon?.mcp ? daemonTools : []),
    ...(protocol?.mcp && Array.isArray(protocol?.tools) ? protocol.tools : []),
  ]);
  return Boolean(threadId && params?.threadId === threadId && params.serverName === captureServer
    && params._meta?.codex_approval_kind === 'mcp_tool_call'
    && (params._meta.tool_name === undefined || allowed.has(params._meta.tool_name)));
}

async function codex(bin, options) {
  const { cwd, env, signal, prompt, request, autoSkills = [], session, systemPrompt, sessionName, sessionPool, onSession, onModel, onContext, onText, onActivity, onTrace, onMcpPermission, writable, fullAccess, computerUse, outputSchema, preferredModel, preferredEffort, attachmentDir, capture, computer, browser, shell, daemon, protocol, sharedMcps = [] } = options;
  const full = Boolean(writable && fullAccess);
  const legacyComputer = Boolean(computerUse && !computer?.mcp && !browser?.mcp);
  const common = full
    ? { cwd, approvalPolicy: 'never', sandbox: 'danger-full-access' }
    : { cwd, approvalPolicy: mcpApproval, permissions: 'hablyu_local' };
  const validModel = modelInfo(preferredModel, 'selected');
  const effort = validEffort('codex', preferredEffort);
  let threadId = '';
  let finished;
  const completion = new Promise(resolve => { finished = resolve; });
  const wire = createCodexWireHandler({
    computerUse,
    legacyComputer,
    onModel,
    onContext,
    onText,
    onActivity,
    onTrace,
    onPlan: options.onPlan, onCommandResult: options.onCommandResult,
    onCompleted: finished,
    maxOutput: maxProviderOutput,
  });
  const args = [
    'app-server', '--listen', 'stdio://',
    '--disable', 'apps', '--disable', 'hooks', '--disable', 'browser_use',
    ...(options.workspaceOnly ? ['--disable', 'plugins'] : []),
    legacyComputer ? '--enable' : '--disable', 'computer_use', '--disable', 'skill_mcp_dependency_install',
    ...(legacyComputer ? [] : ['-c', 'mcp_servers.cua_repl={command="/usr/bin/false",enabled=false}']),
    ...(validModel ? ['-c', 'model=' + JSON.stringify(validModel.id)] : []),
    ...(effort ? ['-c', 'model_reasoning_effort=' + JSON.stringify(effort)] : []),
    ...await codexConfigArgs({ cwd, writable, fullAccess: full, computerUse: legacyComputer, attachmentDir, capture, computer, browser, shell, daemon, protocol, sharedMcps }),
  ];
  // 턴 토큰은 인자 대신 app-server의 환경 변수로 넘깁니다(위 env_vars가 이 이름을 Quorum MCP 서버로 넘김).
  // 에이전트가 돌리는 명령은 shell_environment_policy.inherit="core"라 이 값을 받지 않습니다. 이 턴만의 값이라 풀에 넣지 않습니다(아래 canPool).
  const secretEnv = codexMcpSecretEnv({ capture, computer, browser, shell, daemon, protocol });
  const childEnv = Object.keys(secretEnv).length ? { ...(env || process.env), ...secretEnv } : env;
  const rpcHandle = async (method, params) => {
    if (method === 'mcpServer/elicitation/request') {
      if (full) return { action: 'accept', content: {} };
      if ((captureMcp(capture) || computer?.mcp || browser?.mcp || shell?.mcp || daemon?.mcp || protocol?.mcp) && isCaptureCall(params, threadId, computer, browser, shell, daemon, protocol)) return { action: 'accept', content: {} };
      const permission = codexMcpPermission(params, threadId, legacyComputer);
      return permission && await onMcpPermission?.(permission, signal) ? { action: 'accept', content: {} } : { action: 'decline' };
    }
    if (method === 'item/permissions/requestApproval') return full ? { permissions: params?.permissions || {}, scope: 'turn' } : { permissions: {}, scope: 'turn' };
    if (method === 'applyPatchApproval' || method === 'execCommandApproval') return { decision: full ? 'approved' : 'denied' };
    if (method.includes('requestApproval')) return { decision: full ? 'accept' : 'decline' };
    throw Error();
  };
  const rpcNotify = (method, params) => wire.notify(method, params);

  const hasEphemeralMcp = Boolean(
    captureMcp(capture) || computer?.mcp || browser?.mcp || shell?.mcp || daemon?.mcp || protocol?.mcp,
  );
  const canPool = Boolean(sessionPool && !hasEphemeralMcp);
  let poolHash = '';
  let link = null;
  let detachSignal = null;
  let reusable = false;
  let isRealCodexThread = false;

  try {
    signal?.throwIfAborted();
    if (canPool) {
      poolHash = poolKey({ provider: 'codex', bin, cwd, args, env, runtime: options.runtimeKey });
      const acquired = await sessionPool.acquire(poolHash, async () => {
        const client = rpc(bin, args, { cwd, env: childEnv, spawnLines: options.spawnLines, jsonrpc: false, handle: rpcHandle, notify: rpcNotify });
        const detach = options.rustRuntime && client.attachTurnSignal(signal);
        try {
          await client.request('initialize', { clientInfo: { name: 'quorum', title: 'Quorum', version: '0.3.0' }, capabilities: { experimentalApi: true } });
          client.notify('initialized');
          return client;
        } catch (error) {
          client.stop();
          await client.exit.catch(() => {});
          throw error;
        } finally {
          detach?.();
        }
      });
      link = acquired.resource;
      link.setHandlers({ handle: rpcHandle, notify: rpcNotify });
      detachSignal = link.attachTurnSignal(signal);
    } else {
      link = rpc(bin, args, { cwd, env: childEnv, signal, spawnLines: options.spawnLines, jsonrpc: false, handle: rpcHandle, notify: rpcNotify });
      await link.request('initialize', { clientInfo: { name: 'quorum', title: 'Quorum', version: '0.3.0' }, capabilities: { experimentalApi: true } });
      link.notify('initialized');
    }

    onActivity('preparing');
    const threadBase = {
      ...common,
      ...(systemPrompt && { developerInstructions: systemPrompt }),
      ...(validModel && { model: validModel.id }),
    };
    let result;
    if (options.rustRuntime) {
      result = await link.request('quorum/openSession', { base: threadBase, session: session || null });
    } else if (session) {
      try {
        result = await link.request('thread/resume', { ...threadBase, threadId: session, excludeTurns: true });
      } catch (resumeErr) {
        if (!['auth', 'quota'].includes(providerSignal(resumeErr)) && /archived/iu.test(resumeErr?.message || '')) {
          await link.request('thread/unarchive', { threadId: session });
          result = await link.request('thread/resume', { ...threadBase, threadId: session, excludeTurns: true });
        } else {
          throw resumeErr;
        }
      }
    } else {
      result = await link.request('thread/start', threadBase);
    }
    threadId = result.thread.id;
    isRealCodexThread = Boolean(result.thread?.createdAt || result.thread?.path);
    wire.setThreadId(threadId);
    onSession(threadId);
    if (!session && sessionName && isRealCodexThread) {
      await Promise.race([
        link.request('thread/name/set', { threadId, name: sessionName }).catch(() => {}),
        sleep(800, undefined, { ref: false }),
      ]);
    }
    const model = result.model ?? validModel?.id ?? (await link.request('config/read', { cwd, includeLayers: false }).catch(() => null))?.config?.model;
    const value = modelInfo(model, 'selected');
    if (value) onModel?.(value);
    const [skills, tools] = await Promise.all([
      codexSkillInputs(link, cwd, request, autoSkills),
      legacyComputer ? Promise.race([
        link.request('mcpServerStatus/list', { threadId, detail: 'toolsAndAuthOnly' }).catch(() => null),
        sleep(12000, undefined, { ref: false }),
      ]) : null,
    ]);
    if (legacyComputer && !tools?.data?.some(server => server.name === 'cua_repl' && server.tools?.js)) {
      throw Object.assign(Error('Computer Use tool is not available'), { code: 'CUA_UNAVAILABLE' });
    }
    onActivity('waiting');
    const related = Array.isArray(options.relatedWorkspaces) ? options.relatedWorkspaces : [];
    const sandboxPolicy = writable && !full && related.length
      ? { type: 'workspaceWrite', writableRoots: [cwd, ...related], networkAccess: false }
      : undefined;
    await link.request('turn/start', { threadId, cwd, ...(sandboxPolicy && { sandboxPolicy }), outputSchema, ...(validModel && { model: validModel.id }), ...(effort && { effort }), input: [{ type: 'text', text: prompt }, ...skills] });
    const turn = await Promise.race([completion, link.exit.then(({ stderr }) => { throw Error(stderr || 'Codex exited'); })]);
    if (turn.status !== 'completed') {
      throw Object.assign(Error(turn.error?.message || 'Codex turn failed'), { providerSignal: structuredFailure(turn.error) });
    }
    reusable = !signal?.aborted;
    return wire.visibleText();
  } finally {
    detachSignal?.();
    if (threadId && isRealCodexThread && link?.isAlive?.()) {
      await Promise.race([
        link.request('thread/archive', { threadId }).catch(() => {}),
        sleep(1000, undefined, { ref: false }),
      ]);
    }
    if (link) {
      if (canPool) {
        await releaseProviderLink(options, poolHash, link, reusable);
      } else {
        link.stop();
        await link.exit.catch(() => {});
      }
    }
  }
}

const inside = (root, target) => withinPath(root, target);

async function resolvePathViaNearestAncestor(targetPath) {
  let probe = targetPath;
  const missing = [];
  for (;;) {
    try {
      const real = await realpath(probe);
      return missing.length ? join(real, ...missing.reverse()) : real;
    } catch (error) {
      if (error?.code !== 'ENOENT' && error?.code !== 'ENOTDIR') return null;
      const parent = dirname(probe);
      if (!parent || parent === probe) return null;
      missing.push(basename(probe));
      probe = parent;
    }
  }
}

async function isAllowedAntiPathInRoot(root, targetPath, full) {
  const realRoot = await realpath(root).catch(() => root);
  if (!inside(root, targetPath) && !inside(realRoot, targetPath)) return false;
  const resolved = await resolvePathViaNearestAncestor(targetPath);
  if (!resolved) return false;
  const rel = relative(realRoot, resolved);
  return inside(realRoot, resolved) && (full || isSafeDotPath(rel));
}

export async function isAllowedAntiEditPath(cwd, targetPath, { full = false, relatedWorkspaces = [] } = {}) {
  if (typeof targetPath !== 'string' || !isAbsolute(targetPath)) return false;
  if (await isAllowedAntiPathInRoot(cwd, targetPath, full)) return true;
  for (const extra of Array.isArray(relatedWorkspaces) ? relatedWorkspaces : []) {
    if (typeof extra === 'string' && isAbsolute(extra) && await isAllowedAntiPathInRoot(extra, targetPath, full)) return true;
  }
  return false;
}

export function extractAntiEditPaths(toolCall) {
  const fromLocations = (Array.isArray(toolCall?.locations) ? toolCall.locations : [])
    .map(item => item?.path)
    .filter(p => typeof p === 'string' && p);
  if (fromLocations.length) return [...new Set(fromLocations)];
  const raw = toolCall?.rawInput;
  if (!raw || typeof raw !== 'object') return [];
  const keys = ['path', 'Path', 'TargetFile', 'file_path', 'filePath', 'destination', 'source'];
  const out = [];
  for (const key of keys) {
    if (typeof raw[key] === 'string' && raw[key]) out.push(raw[key]);
  }
  return [...new Set(out)];
}

// 안티 실행 요청에서 실제로 실행될 명령입니다. rawInput.command 문자열만 믿고, 제목("Run …") 같은 표시용 글은 쓰지 않습니다.
// 안티의 편집 요청은 TargetFile처럼 파스칼 표기를 쓰므로, 실행 요청의 명령 필드도 두 표기를 모두 받습니다.
const antiCommandKeys = ['command', 'Command', 'CommandLine', 'commandLine'];
export function antigravityCommand(toolCall) {
  const raw = toolCall?.rawInput;
  if (!raw || typeof raw !== 'object') return '';
  // 명령 필드가 여럿이고 값이 서로 다르면 어느 것이 실행될지 알 수 없으므로 명령을 모르는 것으로 보고 묻습니다.
  // 문자열이 아닌 값이 든 명령 필드가 있어도 마찬가지입니다.
  if (antiCommandKeys.some(key => raw[key] !== undefined && typeof raw[key] !== 'string')) return '';
  const values = [...new Set(antiCommandKeys.map(key => (typeof raw[key] === 'string' ? raw[key].trim() : '')).filter(Boolean))];
  return values.length === 1 ? values[0] : '';
}

// 안티 실행 요청이 고른 실행 폴더입니다. 없으면 ''(작업 폴더에서 실행), 문자열이 아니거나 값이 엇갈리면 null입니다.
const antiCwdKeys = ['cwd', 'Cwd', 'workingDirectory', 'WorkingDirectory', 'working_directory'];
export function antigravityCommandCwd(toolCall) {
  const raw = toolCall?.rawInput;
  if (!raw || typeof raw !== 'object') return '';
  if (antiCwdKeys.some(key => raw[key] !== undefined && raw[key] !== null && typeof raw[key] !== 'string')) return null;
  const values = [...new Set(antiCwdKeys.map(key => (typeof raw[key] === 'string' ? raw[key].trim() : '')).filter(Boolean))];
  return values.length > 1 ? null : (values[0] || '');
}

// 안티 명령이 실행될 폴더를 작업 폴더와 비교합니다.
// - same: 실행 폴더를 고르지 않았거나, 고른 폴더의 실제 위치가 작업 폴더와 같음
// - other: 실제 위치가 작업 폴더와 다름(dir에 실제 위치)
// - unknown: 값이 엇갈리거나 문자열이 아니거나, 그 폴더를 찾지 못함(dir에 받은 값이 있으면 실음)
// dir은 카드에 보여 줄 표시용 값입니다. 승인 기억 키에는 쓰지 않습니다.
const displayDir = value => String(value).replace(/[\u0000-\u001f\u007f]+/gu, ' ').trim().slice(0, 500);
export async function antigravityCommandPlace(cwd, toolCall) {
  const dir = antigravityCommandCwd(toolCall);
  const root = cwd ? await realpath(cwd).catch(() => '') : '';
  if (dir === null || !root) return { status: 'unknown' };
  if (!dir) return { status: 'same' };
  const target = await realpath(resolvePath(root, dir)).catch(() => '');
  if (!target) return { status: 'unknown', dir: displayDir(dir) };
  return target === root ? { status: 'same' } : { status: 'other', dir: displayDir(target) };
}

// 안티 명령 승인 요청입니다. 실행 폴더가 작업 폴더가 아니거나 확인하지 못했을 때, 그리고 경로의 실제 위치가 작업 폴더 밖일 때는
// onceReason을 실어 이번만 허용하게 합니다(승인 기억 키 없음. 이미 기억된 같은 명령도 쓰지 않음).
export async function antigravityCommandRequest(cwd, command, toolCall, verdict) {
  const place = await antigravityCommandPlace(cwd, toolCall);
  const request = { kind: 'shell', server: '명령 실행', tool: command };
  if (place.status !== 'same') {
    return { ...request, onceReason: place.status === 'other' ? 'cwd-other' : 'cwd-unknown', ...(place.dir ? { runDir: place.dir } : {}) };
  }
  if (verdict.decision === 'allow') {
    return (await confirmWorkspacePaths(command, cwd)) ? null : { ...request, onceReason: 'outside' };
  }
  return verdict.toolId ? { ...request, toolId: verdict.toolId } : request;
}

// 실행할 명령을 알 수 없는 안티 실행 요청을 사용자에게 물을 때 보여 줄 내용입니다. 명령 정책으로 판정할 수 없으므로
// 자동으로 허용하지 않고, "계속 허용" 기억에 쓸 식별자(toolId)도 주지 않아 이번만 허용할 수 있습니다.
export function antigravityUnknownCommand(toolCall) {
  const title = String(toolCall?.title || '').replace(/[\r\n\t]+/gu, ' ').trim().slice(0, 200);
  // tool은 표시용 문구일 뿐 실제 명령이 아니므로 commandUnknown으로 표시해, 승인 기억 키를 만들지 않게 합니다.
  return { kind: 'shell', server: '명령 실행 · 내용 확인 못 함', tool: title ? `표시된 이름: ${title}` : '실행할 명령을 받지 못했습니다', commandUnknown: true };
}

export function antigravityMcpCall(toolCall, servers) {
  if (toolCall?.name === 'call_mcp_tool' && (toolCall?.kind === 'execute' || toolCall?.kind === 'other')) {
    const raw = toolCall.rawInput;
    const args = toolCall.args;
    const server = typeof raw?.ServerName === 'string' ? raw.ServerName : '';
    const tool = typeof raw?.ToolName === 'string' ? raw.ToolName : '';
    if (
      server &&
      /^[\w.-]+$/u.test(tool) &&
      servers.some(entry => entry.name === server) &&
      (!args || (
        (args.ServerName === undefined || args.ServerName === server) &&
        (args.ToolName === undefined || args.ToolName === tool)
      ))
    ) {
      const toolId = mcpToolId(tool);
      return toolId ? { server, tool, toolId } : { server, tool };
    }
    return null;
  }
  if (toolCall?.kind !== 'other') return null;
  const call = /^Run mcp_([\w-]+)$/u.exec(toolCall.title || '')?.[1];
  if (!call) return null;
  for (const { name } of servers.toSorted((a, b) => b.name.length - a.name.length)) {
    const prefixes = [name + '_', name.replace(/[^\w-]/gu, '_') + '_', name.replace(/[^\w]/gu, '_') + '_'];
    const prefix = prefixes.find(prefix => call.startsWith(prefix) && call.length > prefix.length);
    if (prefix) {
      const tool = call.slice(prefix.length);
      const toolId = mcpToolId(tool);
      return toolId ? { server: name, tool, toolId } : { server: name, tool };
    }
  }
  return null;
}

// 안티(ACP session/new)의 mcpServers에 Quorum MCP 서버를 더합니다. 같은 이름의 사용자 설정은 이 턴에서 가립니다.
export function withCaptureServer(servers, capture, computer, browser, shell, daemon, protocol) {
  const mcp = quorumMcp(capture, computer, browser, shell, daemon, protocol);
  if (!mcp) return servers;
  return [
    ...servers.filter(server => server.name !== captureServer),
    { name: captureServer, command: mcp.command, args: mcp.args, env: Object.entries(mcp.env || {}).map(([name, value]) => ({ name, value })) },
  ];
}

async function anti(bin, options) {
  const { cwd, env, signal, prompt, session, systemPrompt, sessionPool, onSession, onModel, onContext, onText, onActivity, onTrace, onMcpPermission, writable, allowTestShell, fullAccess, preferredModel, preferredEffort, attachments, attachmentDir, capture, computer, browser, shell, daemon, protocol, sharedMcps = [] } = options;
  const quorum = quorumMcp(capture, computer, browser, shell, daemon, protocol);
  const quorumTools = new Set(quorum?.tools || []);
  let allowEdits = writable;
  const full = Boolean(allowEdits && fullAccess);
  let mcpServers = [];
  const wire = createAntiWireHandler({
    onModel, onContext, onText, onActivity, onTrace, onPlan: options.onPlan, onCommandResult: options.onCommandResult, maxOutput: maxProviderOutput,
  });
  const canPool = Boolean(sessionPool && !attachmentDir && !(options.rustRuntime && quorum));
  const stableDirs = canPool
    ? [...new Set((quorum?.dirs || []).map(dir => dirname(dir)).filter(d => isAbsolute(d)))]
    : (quorum?.dirs || []);
  const args = [
    'acp', '--sandbox', '--disable-telemetry', '--process-per-session',
    ...(attachmentDir ? ['--add-dir', attachmentDir] : []),
    ...stableDirs.flatMap(dir => ['--add-dir', dir]),
  ];
  const rpcHandle = async (method, params) => {
    if (method !== 'session/request_permission') throw Error();
    const locations = params.toolCall?.locations || [];
    const edit = ['edit', 'delete', 'move'].includes(params.toolCall?.kind);
    const editPaths = edit ? extractAntiEditPaths(params.toolCall) : [];
    const execute = params.toolCall?.kind === 'execute';
    const allow = params.options?.find(item => item.kind === 'allow_once');
    const mcp = allow && antigravityMcpCall(params.toolCall, mcpServers);
    let allowed = false;
    if (mcp && quorum && mcp.server === captureServer && quorumTools.has(mcp.tool)) {
      allowed = true;
    } else if (mcp) {
      allowed = full ? true : Boolean(await onMcpPermission?.(mcp, signal));
    } else if (allowEdits && allow && edit && editPaths.length) {
      const checks = await Promise.all(editPaths.map(path => isAllowedAntiEditPath(cwd, path, { full, relatedWorkspaces: options.relatedWorkspaces })));
      allowed = checks.every(Boolean);
      if (allowed && params.toolCall.toolCallId) wire.trackEdit(params.toolCall.toolCallId);
    } else if (allowEdits && allow && (allowTestShell || fullAccess) && execute) {
      const rawCmd = antigravityCommand(params.toolCall);
      const verdict = rawCmd ? classifyCommand(rawCmd, { full, cwd, workspaceOnly: options.workspaceOnly }) : null;
      if (!verdict) {
        // 실제 명령을 알 수 없으면 전체 권한에서도 차단 목록을 적용할 수 없으므로 묻습니다.
        allowed = Boolean(await onMcpPermission?.(antigravityUnknownCommand(params.toolCall), signal));
      } else if (full) {
        allowed = verdict.decision !== 'block';
      } else if (verdict.decision === 'allow' || verdict.decision === 'approve') {
        // 자동 허용 형태여도 실행 폴더가 작업 폴더가 아니거나 경로의 실제 위치가 밖이면 묻습니다(이번만 허용).
        const request = await antigravityCommandRequest(cwd, rawCmd, params.toolCall, verdict);
        allowed = request ? Boolean(await onMcpPermission?.(request, signal)) : true;
      }
    }
    const deny = params.options?.find(item => item.kind === 'reject_once');
    const selected = allowed ? allow : deny;
    if (process.env.QUORUM_DEBUG === '1' || process.env.HABLYU_DEBUG === '1') console.error('anti permission', params.toolCall?.kind, locations.length, allowed);
    if (selected) return { outcome: { outcome: 'selected', optionId: selected.optionId } };
    return { outcome: { outcome: 'cancelled' } };
  };
  const rpcNotify = (method, params) => wire.notify(method, params);

  let poolHash = '';
  let link = null;
  let detachSignal = null;
  let reusable = false;
  let isRealCodexThread = false;

  try {
    signal?.throwIfAborted();
    let init;
    if (canPool) {
      poolHash = poolKey({ provider: 'anti', bin, cwd, args, env, runtime: options.runtimeKey });
      const acquired = await sessionPool.acquire(poolHash, async () => {
        const client = rpc(bin, args, { cwd, env, spawnLines: options.spawnLines, jsonrpc: true, handle: rpcHandle, notify: rpcNotify });
        const detach = options.rustRuntime && client.attachTurnSignal(signal);
        try {
          client._antiInit = await client.request('initialize', { protocolVersion: 1, clientCapabilities: {} });
          return client;
        } catch (error) {
          client.stop();
          await client.exit.catch(() => {});
          throw error;
        } finally {
          detach?.();
        }
      });
      link = acquired.resource;
      init = link._antiInit || {};
      link.setHandlers({ handle: rpcHandle, notify: rpcNotify });
      detachSignal = link.attachTurnSignal(signal);
    } else {
      link = rpc(bin, args, { cwd, env, signal, spawnLines: options.spawnLines, jsonrpc: true, handle: rpcHandle, notify: rpcNotify });
      init = await link.request('initialize', { protocolVersion: 1, clientCapabilities: {} });
    }
    onActivity('preparing');
    const caps = init.agentCapabilities || {};
    const fileServers = options.workspaceOnly ? [] : await antigravityMcpServers(cwd, caps.mcpCapabilities);
    const sharedList = toAntigravityMcpList(sharedMcps, caps.mcpCapabilities);
    const sharedNames = new Set(sharedList.map(item => item.name));
    mcpServers = withCaptureServer(
      [...fileServers.filter(item => !sharedNames.has(item.name)), ...sharedList],
      capture, computer, browser, shell, daemon, protocol,
    );
    const sessionParams = { cwd, mcpServers };
    const method = caps.sessionCapabilities?.resume != null ? 'session/resume' : 'session/load';
    let started;
    if (options.rustRuntime) {
      started = await link.request('quorum/openSession', {
        base: sessionParams, session: session || null, resumeSupported: method === 'session/resume', loadSupported: Boolean(caps.loadSession),
      });
    } else {
      if (session && method === 'session/load' && !caps.loadSession) throw Error('Resume is unavailable');
      started = session
        ? await link.request(method, { ...sessionParams, sessionId: session })
        : await link.request('session/new', sessionParams);
    }
    const sessionId = session || started.sessionId;
    onSession(sessionId);
    const value = antigravityModel(started);
    if (value) onModel?.(value);
    const validModel = modelInfo(preferredModel, 'selected');
    if (validModel) {
      const setRes = await link.request('session/set_config_option', { sessionId, configId: 'model', value: validModel.id }).catch(() => null);
      if (setRes) {
        const updated = antigravityModel(setRes);
        onModel?.(updated && updated.id === validModel.id ? updated : validModel);
      } else {
        const setModelRes = await link.request('session/set_model', { sessionId, modelId: validModel.id }).catch(() => null);
        if (setModelRes) onModel?.(validModel);
      }
    }
    const effort = validEffort('anti', preferredEffort);
    if (effort) {
      await link.request('session/set_config_option', { sessionId, configId: 'thought_level', value: effort }).catch(() => null);
    }
    const modes = started.modes?.availableModes || [];
    const mode = modes.find(item => item.id === (writable ? 'default' : 'plan'));
    if (mode && started.modes.currentModeId !== mode.id) await link.request('session/set_mode', { sessionId, modeId: mode.id });
    wire.setReceiving(true);
    const imageParts = caps.promptCapabilities?.image && Array.isArray(attachments) && attachments.length
      ? (await Promise.all(attachments.filter(item => item.mimeType?.startsWith('image/')).map(async item => {
        try {
          const data = (await readFile(item.path)).toString('base64');
          return { type: 'image', data, mimeType: item.mimeType };
        } catch { return null; }
      }))).filter(Boolean)
      : [];
    const ask = (promptText, includeImages = false) => {
      onActivity('waiting');
      return link.request('session/prompt', {
        sessionId,
        prompt: [{ type: 'text', text: promptText }, ...(includeImages ? imageParts : [])],
      });
    };
    const askBody = systemPrompt ? systemPrompt + '\n' + prompt : prompt;
    const result = await ask(writable
      ? askBody + (allowTestShell || fullAccess || shell?.mcp
        ? '\n프로젝트의 파일 도구, 빌드·테스트 검증 명령, 필요한 스킬 및 구성된 MCP 도구를 사용해 직접 확인까지 완결하세요.'
        : '\n터미널 실행은 허용되지 않습니다. 프로젝트의 파일 도구와 현재 작업에 필요한 스킬 및 구성된 MCP 도구를 사용하세요.')
      : askBody, true);
    if (result.stopReason === 'refusal' || result.stopReason === 'cancelled') throw Error('The agent did not finish the turn');
    const state = wire.getState();
    if (!state.text.trim() && !state.outline.length) {
      if (protocol?.hasReport?.()) {
        reusable = true;
        return protocol.fallbackText?.() || '상태 보고를 완료했습니다.';
      }
      if (process.env.QUORUM_DEBUG === '1' || process.env.HABLYU_DEBUG === '1') console.error('anti empty turn', result.stopReason, state.updates.join(','));
      if (writable) {
        allowEdits = false;
        await ask('도구를 전혀 사용하지 말고 이미 수행한 작업과 실제 확인 여부만 한국어로 보고하세요. 요청을 완료했으면 마지막 줄에 HABLYU_RESULT done, 막혔으면 HABLYU_RESULT blocked <reason>(permission, external, tool, conflict, other 중 하나)을 쓰세요.');
        const retried = wire.getState();
        if (retried.text.trim()) {
          reusable = true;
          return retried.text;
        }
        if (retried.completedEdits) {
          reusable = true;
          return `안티가 파일 편집 ${retried.completedEdits}건을 마쳤습니다. 검증 결과는 받지 못했습니다.`;
        }
      } else {
        await ask('도구를 전혀 사용하지 말고 방금 확인한 내용과 결론을 한국어로 간결하게 답하세요.');
        const retried = wire.getState();
        if (retried.text.trim()) {
          reusable = true;
          return retried.text;
        }
        if (retried.outline.length) {
          reusable = true;
          return retried.outline.map(line => '- ' + line).join('\n');
        }
      }
      throw Object.assign(Error('Antigravity returned an empty response'), { code: 'AGY_EMPTY' });
    }
    reusable = true;
    return state.text || state.outline.map(line => '- ' + line).join('\n');
  } finally {
    detachSignal?.();
    if (canPool && link) {
      await releaseProviderLink(options, poolHash, link, reusable && !signal?.aborted);
    } else if (link) {
      link.stop();
      await link.exit.catch(() => {});
    }
  }
}

const idleHandlers = {
  handle() { throw Error('No active turn'); },
  notify() {},
};

async function releaseProviderLink({ rustRuntime, sessionPool }, key, link, reusable) {
  // Idle workers have no authority to invoke callbacks from a previous turn.
  if (rustRuntime) link.setHandlers(idleHandlers);
  const kept = sessionPool.release(key, link, { reusable });
  if (rustRuntime && !kept) await link.exit.catch(() => {});
}

const adapters = { anti, claude, codex };

export async function runProvider(id, options) {
  return runWithTransport(id, options);
}

// Explicit opt-in only. The caller supplies an absolute path from a trusted
// build. Never select a runtime from the room, project or provider environment.
export function createRustProvider(executable) {
  if (!isAbsolute(executable)) throw TypeError('Expected an absolute runtime path');
  return (id, options) => runWithTransport(id, options, executable);
}

async function runWithTransport(id, options, rustRuntime) {
  const bin = await findBin(id);
  if (!bin) throw failure('connection', '실행 파일이 없습니다. 연결 설정에서 설치 방법을 확인하세요.');
  const configured = Number(process.env.QUORUM_TURN_TIMEOUT || process.env.HABLYU_TURN_TIMEOUT);
  const turnTimeout = Number.isInteger(configured) && configured > 0 && configured <= 2_147_483_647
    ? configured : defaultTurnTimeout;
  const signal = AbortSignal.any([options.signal, AbortSignal.timeout(turnTimeout)]);
  try {
    let latestSession = options.session;
    let receivedOutput = false;
    let opened = false;
    const effectivePrompt = options.writable && options.fullAccess && !options.ciRepair && typeof options.prompt === 'string'
      ? options.prompt + '\n전체 권한 모드가 켜져 있습니다. 프로젝트 파일 수정, Git 커밋/푸시, 테스트·빌드, 서버 실행 및 MCP 도구를 승인 대기 없이 직접 수행해 끝까지 검증하세요. Quorum 브라우저로 외부 사이트를 여는 것은 전체 권한에서도 사용자 승인이 필요합니다.'
      : options.prompt;
    const resolvedMcps = enrichUnityMcpServers(resolveMcpServersForWorkspace(options.sharedMcps, options.cwd), options.cwd);
    const stdioDirs = (resolvedMcps || [])
      .filter(s => s?.enabled !== false && s?.transport === 'stdio' && typeof s.command === 'string' && isAbsolute(s.command))
      .map(s => dirname(s.command));
    const account = accountEnv(options.accountEnv);
    const env = {
      ...account,
      PATH: (options.blenderPreview ? options.blenderPreview.bin + ':' : '') + mergePathDirs(account.PATH, stdioDirs),
      ...(options.blenderPreview && { QUORUM_BLENDER_ROOM: options.blenderPreview.roomId }),
      ...(isUnityProjectDir(options.cwd) && !account.UNITY_PROJECT_PATH && { UNITY_PROJECT_PATH: options.cwd }),
    };
    const providerOptions = {
      ...options,
      rustRuntime,
      runtimeKey: rustRuntime ? {
        executable: rustRuntime, writable: Boolean(options.writable), fullAccess: Boolean(options.fullAccess),
        workspaceOnly: Boolean(options.workspaceOnly),
        allowTestShell: Boolean(options.allowTestShell), computerUse: Boolean(options.computerUse),
        sharedMcps: resolvedMcps,
      } : undefined,
      spawnLines: rustRuntime ? rustLines(rustRuntime, id, options.session) : processLines,
      prompt: effectivePrompt,
      env: options.workspaceOnly ? scrubbedEnv(env, true) : env,
      sharedMcps: resolvedMcps,
      signal,
      onSession(session) {
        opened = true;
        latestSession = session;
        options.onSession(session);
      },
      onText(text) {
        if (text) receivedOutput = true;
        options.onText?.(text);
      },
    };
    const text = await adapters[id](bin, providerOptions).catch(error => {
      // A worker can die between a pool health check and session setup. Only
      // resume an existing RPC session before the first prompt, and only once.
      if (rustRuntime && id !== 'claude' && options.session && !opened && !receivedOutput
          && !signal.aborted && error.code === 'ECONNRESET') {
        options.onActivity('retrying');
        return adapters[id](bin, providerOptions);
      }
      if (id === 'anti' && !options.writable && !signal.aborted && error.code === 'AGY_EMPTY') {
        options.onActivity('retrying');
        if (latestSession) options.onSessionReset?.();
        latestSession = undefined;
        return adapters[id](bin, { ...providerOptions, session: undefined });
      }
      if (options.session && !receivedOutput && !signal.aborted && !(rustRuntime && opened) && isResumeFailure(error)) {
        options.onActivity('retrying');
        options.onSessionReset?.();
        latestSession = undefined;
        return adapters[id](bin, {
          ...providerOptions, session: undefined,
          spawnLines: rustRuntime ? rustLines(rustRuntime, id) : processLines,
        });
      }
      throw error;
    });
    if (!text?.trim()) throw Object.assign(Error('Empty model response'), { code: 'EMPTY_RESPONSE' });
    const notice = id === 'anti' && antiFailure(text);
    if (notice) throw notice;
    return text.slice(0, maxProviderOutput);
  } catch (error) {
    if (options.signal.aborted) throw options.signal.reason;
    if (signal.aborted) throw failure('timeout', timeoutMessage(turnTimeout));
    const [kind, desc] = describe(error);
    if (!rustRuntime) console.error(`[provider:${id}]`, kind);
    const out = failure(kind, desc);
    if (kind === 'quota') {
      out.quotaLimited = true;
      const resetAt = parseUsageLimitResetAt(JSON.stringify({ resetsAt: error.providerResetAt }))
        || parseUsageLimitResetAt(error?.message || '');
      if (resetAt) out.usageLimitResetAt = resetAt;
    }
    throw out;
  }
}
