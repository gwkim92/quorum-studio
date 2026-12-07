import { execFile } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { access, readFile, realpath } from 'node:fs/promises';
import { constants } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { isAbsolute, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { setTimeout as sleep } from 'node:timers/promises';
import { agents, agentIds } from './agents.js';
import { antigravityModel, modelInfo } from './model-info.js';
import { processLines, rpc } from './process.js';
import { antigravityQuota, claudeQuota, codexQuota, contextTokens } from './usage.js';
import { antigravityMcpServers } from './antigravity-mcp.js';
import { captureClaudeTool, captureServer, captureTool } from './screen-capture.js';
import { computerClaudeTools, computerTools } from './computer-use.js';
import { browserClaudeTools, browserTools } from './browser-control.js';
import { classifyCommand, isSafeDotPath, shellClaudeTool, shellTool } from './command-policy.js';
import { daemonClaudeTools, daemonTools } from './daemon-service.js';
import { toAntigravityMcpList, toClaudeMcpMap, toCodexMcpArgs } from './mcp-registry.js';
import { withinPath } from './mcp-http.js';
import { acpActivity, acpTrace, claudeActivity, claudeTrace, codexActivity, codexTrace } from './provider-activity.js';

const exec = promisify(execFile);
const projectTool = fileURLToPath(new URL('../.tools/agy', import.meta.url));
const definitions = { anti: ['AGY_BIN', 'agy'], claude: ['CLAUDE_BIN', 'claude'], codex: ['CODEX_BIN', 'codex'] };
const pathDirs = [...new Set((process.env.PATH || '').split(':').filter(isAbsolute).concat(
  join(homedir(), '.local', 'bin'), '/opt/homebrew/bin', '/usr/local/bin', '/usr/bin', '/bin',
))];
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
const defaultTurnTimeout = 2 * 60 * 60 * 1000;
const maxProviderOutput = 120000;
const mcpApproval = { granular: { mcp_elicitations: true, rules: false, sandbox_approval: false } };

async function findBin(id) {
  const [key, binary] = definitions[id];
  const configured = process.env[key];
  const candidates = configured ? [configured] : [
    ...pathDirs.map(dir => join(dir, binary)),
    ...(id === 'anti' ? [projectTool] : []),
  ];
  for (const file of candidates.filter(isAbsolute)) {
    try {
      await access(file, constants.X_OK);
      return file;
    } catch {}
  }
  return null;
}

function timeoutMessage(turnTimeout) {
  const seconds = Math.ceil(turnTimeout / 1000);
  const limit = seconds % 3600 === 0 ? seconds / 3600 + '시간'
    : seconds % 60 === 0 ? seconds / 60 + '분' : seconds + '초';
  return '제한 시간 ' + limit + '에 도달해 중단했습니다. 같은 세션에서 이어갈 수 있습니다.';
}

function isResumeFailure(error) {
  return /(?:session|thread|conversation).*(?:not found|expired|invalid|unknown|missing)|(?:no conversation found|no rollout found|could not resume|cannot resume|resume is unavailable)/iu.test(error?.message || '');
}

// 실패 원인 종류(entry.failure.kind): timeout, approval, connection, session, empty, stopped, unknown.
// 문구는 기존 그대로 두고 종류만 함께 돌려줍니다. stopped는 중단 신호를 받은 collaboration이 정합니다.
function describe(error) {
  if (error?.code === 'CUA_UNAVAILABLE') return ['connection', '코덱의 컴퓨터 사용 도구에 연결하지 못했습니다. Codex 앱에서 컴퓨터 사용 설정을 확인하세요.'];
  const source = error?.message || '';
  if (isResumeFailure(error)) return ['session', '저장된 에이전트 세션을 이어가지 못했습니다. 세션을 초기화한 뒤 다시 시도하세요.'];
  if (error?.code === 'AGY_EMPTY' || error?.code === 'EMPTY_RESPONSE' || /empty model response/i.test(source)) {
    return ['empty', '에이전트가 빈 응답을 반환했습니다. 다시 보내 주세요.'];
  }
  if (/model.*(?:not found|unavailable|not supported|does not exist)/i.test(source)) {
    return ['connection', '선택한 모델을 사용할 수 없습니다. CLI 모델 설정을 확인하세요.'];
  }
  if (error?.code === -32000 && /auth/i.test(source) || /login|unauthenticated|authentication|not logged in|not authenticated|oauth|sign in|401\b/i.test(source)) {
    return ['connection', '로그인이 필요합니다. 연결 설정에서 로그인 방법을 확인하세요.'];
  }
  if (/quota|rate.limit|usage.limit|429\b|credit balance/i.test(source)) return ['connection', '계정 사용 한도에 도달했습니다. 사용량을 확인한 뒤 다시 시도하세요.'];
  if (/permission denied|투입 권한/i.test(source)) return ['approval', '현재 권한으로 요청을 실행할 수 없습니다.'];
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

async function antiProbe(bin, cwd, env) {
  try {
    const { stdout } = await exec(bin, ['models'], { cwd, env, timeout: 6500 });
    return /^[\w.-]+\t[^\r\n]+/mu.test(stdout) ? true : null;
  } catch (error) {
    return /unauthenticated|not logged in|sign in|login required|authenticate/i.test(error.stderr || error.message) ? false : null;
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
  return {
    method: methods[status.authMethod] || 'Claude Code',
    email: accountEmail(status.email),
    workspace: accountField(status.orgName),
    plan: accountField(plan, 40),
  };
}

async function codexAccount(bin, cwd, details, env) {
  const link = rpc(bin, ['app-server', '--listen', 'stdio://', '--disable', 'apps', '--disable', 'plugins', '--disable', 'hooks'], {
    cwd, env, signal: AbortSignal.timeout(8000), jsonrpc: false, handle: () => { throw Error(); }, notify: () => {},
  });
  try {
    await link.request('initialize', { clientInfo: { name: 'quorum_connection', title: 'Quorum', version: '0.3.0' } });
    link.notify('initialized');
    const configRead = link.request('config/read', { cwd, includeLayers: false }).catch(() => null);
    if (!details) {
      const config = await configRead;
      return { defaultModel: modelInfo(config?.config?.model, 'default') };
    }
    const { account } = await link.request('account/read', { refreshToken: false });
    if (!account) return null;
    if (account.type === 'chatgpt') {
      const [config, limits] = await Promise.all([configRead, link.request('account/rateLimits/read', {}).catch(() => null)]);
      return {
        account: { method: 'ChatGPT 계정', email: accountEmail(account.email), plan: accountField(account.planType, 40) },
        defaultModel: modelInfo(config?.config?.model, 'default'), quota: codexQuota(limits),
      };
    }
    const config = await configRead;
    return { account: { method: account.type === 'apiKey' ? 'API 키' : 'Codex 계정' }, defaultModel: modelInfo(config?.config?.model, 'default') };
  } finally {
    link.stop();
    await link.exit.catch(() => {});
  }
}

async function readClaudeQuota(bin, cwd, env) {
  const initId = randomUUID();
  const quotaId = randomUUID();
  let finish;
  const answer = new Promise(resolve => { finish = resolve; });
  const child = processLines(bin, [
    '--print', '--input-format', 'stream-json', '--output-format', 'stream-json', '--verbose',
    '--restricted', '--strict-mcp-config', '--mcp-config', '{"mcpServers":{}}', '--tools', '', '--no-session-persistence',
  ], {
    cwd, env, signal: AbortSignal.timeout(8500), onLine(event) {
      if (event.type !== 'control_response') return;
      const reply = event.response;
      if (reply?.request_id === initId) {
        if (reply.subtype !== 'success') return finish([]);
        child.send({ type: 'control_request', request_id: quotaId, request: { subtype: 'get_usage' } });
      }
      if (reply?.request_id === quotaId) finish(claudeQuota(reply.response));
    },
  });
  try {
    child.send({ type: 'control_request', request_id: initId, request: { subtype: 'initialize' } });
    return await Promise.race([answer, child.done.then(() => [])]);
  } catch {
    return [];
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
export async function connections(cwd, details = false, accountEnvs = {}, { computerAvailable } = {}) {
  const hasComputerStatus = typeof computerAvailable === 'boolean';
  return Promise.all(agentIds.map(async id => {
    const env = accountEnv(accountEnvs[id]);
    const bin = await findBin(id);
    if (!bin) return { ...agents[id], installed: false, loggedIn: false, version: '' };
    let installedVersion = '';
    let loggedIn = null;
    let account;
    let defaultModel;
    let quota;
    let computerUse = false;
    try {
      installedVersion = await version(bin, env);
      if (id === 'claude') {
        const { stdout } = await exec(bin, ['auth', 'status', '--json'], { env, timeout: 4500 });
        const status = JSON.parse(stdout);
        loggedIn = Boolean(status.loggedIn);
        if (details && loggedIn) {
          account = claudeAccount(status);
          quota = await readClaudeQuota(bin, cwd, env).catch(() => []);
        }
      } else if (id === 'codex') {
        const { stdout, stderr } = await exec(bin, ['login', 'status'], { env, timeout: 4500 });
        loggedIn = /logged in using/i.test(stdout + stderr);
        if (loggedIn) {
          const [profile, available] = await Promise.all([
            codexAccount(bin, cwd, details, env).catch(() => null),
            hasComputerStatus ? Promise.resolve(computerAvailable) : codexComputerReady(bin, env),
          ]);
          ({ account, defaultModel, quota } = profile || {});
          computerUse = available;
        }
      } else {
        [loggedIn, quota] = await Promise.all([
          antiProbe(bin, cwd, env),
          details ? readAntigravityQuota(bin, cwd, env) : undefined,
        ]);
        if (quota?.length) loggedIn = true;
        if (details && loggedIn) {
          account = { method: 'Antigravity CLI', identityUnavailable: true };
        }
      }
      if (hasComputerStatus && loggedIn) computerUse = computerAvailable;
    } catch (error) {
      if (/not logged in|loggedIn["\s:]+false/i.test((error.stdout || '') + (error.stderr || ''))) loggedIn = false;
    }
    return { ...agents[id], installed: true, loggedIn, version: installedVersion, defaultModel, computerUse, ...(details && { account, quota }) };
  }));
}

// 비활성 계정 프로필의 로그인 여부만 확인합니다(읽기 전용 상태 명령). 모르면 null입니다.
export async function loginStatus(id, extra) {
  if (id !== 'claude' && id !== 'codex') return null;
  const bin = await findBin(id);
  if (!bin) return null;
  const env = accountEnv(extra);
  try {
    if (id === 'claude') {
      const { stdout } = await exec(bin, ['auth', 'status', '--json'], { env, timeout: 4500 });
      return Boolean(JSON.parse(stdout).loggedIn);
    }
    const { stdout, stderr } = await exec(bin, ['login', 'status'], { env, timeout: 4500 });
    return /logged in using/i.test(stdout + stderr);
  } catch (error) {
    return /not logged in|loggedIn["\s:]+false/i.test((error.stdout || '') + (error.stderr || '')) ? false : null;
  }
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

function quorumMcp(capture, computer, browser, shell, daemon) {
  const cap = captureMcp(capture);
  const cua = computer?.mcp?.command ? computer.mcp : null;
  const brw = browser?.mcp?.command ? browser.mcp : null;
  const sh = shell?.mcp?.command ? shell.mcp : null;
  const dmn = daemon?.mcp?.command ? daemon.mcp : null;
  const base = cap || cua || brw || sh || dmn;
  if (!base) return null;
  return {
    command: base.command,
    args: base.args,
    script: base.script,
    env: { ...(cap?.env || {}), ...(brw?.env || {}), ...(sh?.env || {}), ...(dmn?.env || {}), ...(cua?.env || {}) },
    dirs: [...new Set([capture?.dir, browser?.dir, computer?.dir].filter(path => typeof path === 'string' && isAbsolute(path)))],
    tools: [
      ...(cap ? [captureTool] : []),
      ...(brw ? browserTools : []),
      ...(sh ? [shellTool] : []),
      ...(dmn ? daemonTools : []),
      ...(cua ? computerTools : []),
    ],
  };
}

export function claudeArgs(options) {
  const { writable, outputSchema, preferredModel, allowTestShell, fullAccess, attachmentDir, session, capture, computer, browser, shell, daemon, sharedMcps = [] } = options;
  const full = Boolean(writable && fullAccess);
  const allowBash = Boolean(writable && (allowTestShell || fullAccess));
  const tools = writable
    ? allowBash ? 'Read,Glob,Grep,Edit,Write,Agent,Skill,Bash' : 'Read,Glob,Grep,Edit,Write,Agent,Skill'
    : 'Read,Glob,Grep,Agent,Skill';
  const validModel = modelInfo(preferredModel, 'selected');
  const mcp = quorumMcp(capture, computer, browser, shell, daemon);
  const hasCapture = Boolean(captureMcp(capture));
  const hasComputer = Boolean(computer?.mcp?.command);
  const hasBrowser = Boolean(browser?.mcp?.command);
  const hasShell = Boolean(shell?.mcp?.command);
  const hasDaemon = Boolean(daemon?.mcp?.command);
  const allowed = [
    ...(allowBash ? claudeTestAllowlist : []),
    ...(hasCapture ? [captureClaudeTool] : []),
    ...(hasBrowser ? browserClaudeTools : []),
    ...(hasShell ? [shellClaudeTool] : []),
    ...(hasDaemon ? daemonClaudeTools : []),
    ...(hasComputer ? computerClaudeTools : []),
  ];
  const sharedMcpMap = toClaudeMcpMap(sharedMcps);
  const mergedMcpMap = {
    ...sharedMcpMap,
    ...(mcp ? { [captureServer]: { type: 'stdio', command: mcp.command, args: mcp.args, env: mcp.env } } : {}),
  };
  return [
    '--print', '--verbose', '--output-format', 'stream-json', '--include-partial-messages',
    '--system-prompt-snapshot', 'off',
    '--tools', tools, '--permission-mode', full ? 'bypassPermissions' : writable ? 'acceptEdits' : 'dontAsk',
    ...(allowed.length ? ['--allowedTools', ...allowed] : []),
    ...(Object.keys(mergedMcpMap).length ? ['--mcp-config', JSON.stringify({ mcpServers: mergedMcpMap })] : []),
    ...(validModel ? ['--model', validModel.id] : []),
    ...(attachmentDir ? ['--add-dir', attachmentDir] : []),
    ...(mcp ? mcp.dirs.flatMap(dir => ['--add-dir', dir]) : []),
    ...(outputSchema ? ['--json-schema', JSON.stringify(outputSchema)] : []),
    ...(session ? ['--resume', session] : []),
  ];
}

async function claude(bin, options) {
  const { cwd, env, signal, prompt, onSession, onModel, onContext, onText, onActivity, onTrace } = options;
  const args = claudeArgs(options);
  let answer;
  let streamed = '';
  let reportedModel = false;
  let activeModel;
  let lastInput;
  function report(id, basis) {
    const value = modelInfo(id, basis);
    if (!value || (reportedModel && basis === 'selected')) return;
    activeModel = value.id;
    if (basis === 'reported') reportedModel = true;
    onModel?.(value);
  }
  const child = processLines(bin, args, { cwd, env, signal, onLine(event) {
    if (event.type === 'system' && event.subtype === 'init') {
      if (event.session_id) onSession(event.session_id);
      report(event.model, 'selected');
      onActivity('waiting');
    }
    const activity = claudeActivity(event);
    if (activity) onActivity(activity);
    const trace = claudeTrace(event);
    if (trace) onTrace?.(trace);
    if (event.type === 'assistant') {
      if (!event.parent_tool_use_id) {
        report(event.message?.model, 'reported');
        const usage = event.message?.usage;
        if (Number.isSafeInteger(usage?.input_tokens)) {
          lastInput = usage.input_tokens + (usage.cache_creation_input_tokens || 0) + (usage.cache_read_input_tokens || 0);
        }
      }
    }
    if (event.type === 'stream_event' && !event.parent_tool_use_id && event.event?.type === 'content_block_delta') {
      const delta = event.event.delta;
      const text = delta?.type === 'text_delta' ? delta.text : undefined;
      if (typeof text === 'string') {
        streamed = (streamed + text).slice(0, maxProviderOutput);
        onText(streamed);
      }
    }
    if (event.type === 'result') answer = event;
  } });
  child.stdin.end(prompt);
  const { code, stderr } = await child.done;
  if (!answer || answer.is_error || code !== 0) throw Error(answer?.errors?.join(' ') || answer?.result || stderr || 'Claude turn failed');
  if (answer.session_id) onSession(answer.session_id);
  const modelUsage = answer.modelUsage?.[activeModel] || Object.values(answer.modelUsage || {}).find(item => item.canonicalModel === activeModel);
  const context = contextTokens(modelUsage?.contextWindow, lastInput, 'input', modelUsage?.maxOutputTokens);
  if (context) onContext?.(context);
  return answer.structured_output == null ? answer.result || streamed : JSON.stringify(answer.structured_output);
}

async function codexSkillInputs(link, cwd, request) {
  const names = new Set([...String(request || '').matchAll(/\$([\p{L}\p{N}_-]+)/gu)].map(match => match[1]));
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

// Codex 격리 설정(-c 인자)입니다. 실제 턴과 격리 확인(codex sandbox -P hablyu_local)이 같은 값을 쓰도록 따로 둡니다.
// capture가 있으면 Quorum MCP 서버를 붙이고, 격리 안에서도 그 프로세스가 돌도록 node 실행 파일·스크립트·OpenSSL 설정과
// 캡처 저장 폴더 읽기를 허용합니다(첨부 폴더 attachmentRead와 같은 방식).
export async function codexConfigArgs({ writable, fullAccess, computerUse, attachmentDir, capture, computer, browser, shell, daemon, sharedMcps = [] }) {
  const full = Boolean(writable && fullAccess);
  const fsMode = writable ? 'write' : 'read';
  const mcp = quorumMcp(capture, computer, browser, shell, daemon);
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
  const screenshotRead = [...new Set(mcpReads)].map(path => `, ${JSON.stringify(path)}="read"`).join('');
  const filesystem = `{":minimal"="read", ":workspace_roots"={"."="${fsMode}", ".git"="read", ".codex"="read", ".agents"="read", ".aws"="deny", ".env*"="deny", "**/.env*"="deny"}${computerRuntime}${captureRead}${attachmentRead}${screenshotRead}}`;
  const tomlTable = value => '{' + Object.entries(value).map(([key, item]) => `${JSON.stringify(key)}=${JSON.stringify(item)}`).join(',') + '}';
  const enabledToolsList = `[${mcp ? mcp.tools.map(name => JSON.stringify(name)).join(',') : ''}]`;
  const mcpServer = mcp ? [
    '-c', `mcp_servers.${captureServer}={command=${JSON.stringify(mcp.command)},args=${JSON.stringify(mcp.args)},env=${tomlTable(mcp.env || {})},`
      + `startup_timeout_sec=20,tool_timeout_sec=960,enabled_tools=${enabledToolsList},default_tools_approval_mode="approve"}`,
  ] : [];
  const sharedServerArgs = toCodexMcpArgs(sharedMcps);
  if (full) {
    return [
      ...mcpServer,
      ...sharedServerArgs,
      '-c', 'shell_environment_policy.inherit="all"',
      '-c', 'sandbox_mode="danger-full-access"',
    ];
  }
  return [
    ...mcpServer,
    ...sharedServerArgs,
    '-c', 'web_search="disabled"', '-c', 'shell_environment_policy.inherit="core"',
    '-c', 'permissions.hablyu_local.network={enabled=true,allow_local_binding=true,domains={"localhost"="allow","127.0.0.1"="allow"}}',
    '-c', 'permissions.hablyu_local.filesystem=' + filesystem,
  ];
}

// Quorum이 붙인 캡처·브라우저·명령·서버·컴퓨터 도구는 MCP 호출 단계에서 통과시키고, 실제 앱/명령 승인은 호스트(/api/computer, /api/shell, /api/daemon)가 묻습니다.
export function isCaptureCall(params, threadId, computer, browser, shell, daemon) {
  const allowed = new Set([
    captureTool,
    ...(computer?.mcp ? computerTools : []),
    ...(browser?.mcp ? browserTools : []),
    ...(shell?.mcp ? [shellTool] : []),
    ...(daemon?.mcp ? daemonTools : []),
  ]);
  return Boolean(threadId && params?.threadId === threadId && params.serverName === captureServer
    && params._meta?.codex_approval_kind === 'mcp_tool_call'
    && (params._meta.tool_name === undefined || allowed.has(params._meta.tool_name)));
}

async function codex(bin, options) {
  const { cwd, env, signal, prompt, request, session, onSession, onModel, onContext, onText, onActivity, onTrace, onMcpPermission, writable, fullAccess, computerUse, outputSchema, preferredModel, attachmentDir, capture, computer, browser, shell, daemon, sharedMcps = [] } = options;
  const full = Boolean(writable && fullAccess);
  const legacyComputer = Boolean(computerUse && !computer?.mcp);
  const common = full
    ? { cwd, approvalPolicy: 'never', sandbox: 'danger-full-access' }
    : { cwd, approvalPolicy: mcpApproval, permissions: 'hablyu_local' };
  const validModel = modelInfo(preferredModel, 'selected');
  let text = '';
  let threadId;
  let finished;
  const completion = new Promise(resolve => { finished = resolve; });
  const visibleText = () => legacyComputer ? text.replace(/^::browser-complete\{[^\n]*\}\s*$/gmu, '').trim() : text;
  const link = rpc(bin, [
    'app-server', '--listen', 'stdio://',
    '--disable', 'apps', '--disable', 'hooks', '--disable', 'browser_use',
    legacyComputer ? '--enable' : '--disable', 'computer_use', '--disable', 'skill_mcp_dependency_install',
    ...(legacyComputer ? [] : ['-c', 'mcp_servers.cua_repl={command="/usr/bin/false",enabled=false}']),
    ...(validModel ? ['-c', 'model=' + JSON.stringify(validModel.id)] : []),
    ...await codexConfigArgs({ writable, fullAccess: full, computerUse: legacyComputer, attachmentDir, capture, computer, browser, shell, daemon, sharedMcps }),
  ], {
    cwd, env, signal, jsonrpc: false,
    async handle(method, params) {
      if (method === 'mcpServer/elicitation/request') {
        if (full) return { action: 'accept', content: {} };
        if ((captureMcp(capture) || computer?.mcp || browser?.mcp || shell?.mcp || daemon?.mcp) && isCaptureCall(params, threadId, computer, browser, shell, daemon)) return { action: 'accept', content: {} };
        const permission = codexMcpPermission(params, threadId, legacyComputer);
        return permission && await onMcpPermission?.(permission, signal) ? { action: 'accept', content: {} } : { action: 'decline' };
      }
      if (method === 'item/permissions/requestApproval') return full ? { permissions: params?.permissions || {}, scope: 'turn' } : { permissions: {}, scope: 'turn' };
      if (method === 'applyPatchApproval' || method === 'execCommandApproval') return { decision: full ? 'approved' : 'denied' };
      if (method.includes('requestApproval')) return { decision: full ? 'accept' : 'decline' };
      throw Error();
    },
    notify(method, params) {
      if (!threadId || params?.threadId !== threadId) return;
      const activity = codexActivity(method, params.item, computerUse);
      if (activity) onActivity(activity);
      const trace = codexTrace(method, params.item, computerUse);
      if (trace) onTrace?.(trace);
      if (method === 'model/rerouted') {
        const value = modelInfo(params.toModel, 'reported');
        if (value) onModel?.(value);
      }
      if (method === 'thread/tokenUsage/updated') {
        const usage = params.tokenUsage;
        const context = contextTokens(usage?.modelContextWindow, usage?.last?.totalTokens, 'last');
        if (context) onContext?.(context);
      }
      if (method === 'item/agentMessage/delta') {
        text = (text + (params.delta || '')).slice(0, maxProviderOutput);
        onText(visibleText());
      }
      if (method === 'item/completed' && params.item?.type === 'agentMessage') {
        text = params.item.text || text;
        onText(visibleText());
      }
      if (method === 'turn/completed') finished(params.turn);
    },
  });
  try {
    await link.request('initialize', { clientInfo: { name: 'quorum', title: 'Quorum', version: '0.3.0' }, capabilities: { experimentalApi: true } });
    link.notify('initialized');
    onActivity('preparing');
    const result = session
      ? await link.request('thread/resume', { ...common, threadId: session, excludeTurns: true })
      : await link.request('thread/start', common);
    threadId = result.thread.id;
    onSession(threadId);
    const model = result.model ?? (await link.request('config/read', { cwd, includeLayers: false }).catch(() => null))?.config?.model;
    const value = modelInfo(model, 'selected');
    if (value) onModel?.(value);
    const [skills, tools] = await Promise.all([
      codexSkillInputs(link, cwd, request),
      legacyComputer ? Promise.race([
        link.request('mcpServerStatus/list', { threadId, detail: 'toolsAndAuthOnly' }).catch(() => null),
        sleep(12000, undefined, { ref: false }),
      ]) : null,
    ]);
    if (legacyComputer && !tools?.data?.some(server => server.name === 'cua_repl' && server.tools?.js)) {
      throw Object.assign(Error('Computer Use tool is not available'), { code: 'CUA_UNAVAILABLE' });
    }
    onActivity('waiting');
    await link.request('turn/start', { threadId, cwd, outputSchema, input: [{ type: 'text', text: prompt }, ...skills] });
    const turn = await Promise.race([completion, link.exit.then(({ stderr }) => { throw Error(stderr || 'Codex exited'); })]);
    if (turn.status !== 'completed') throw Error(turn.error?.message || 'Codex turn failed');
    return visibleText();
  } finally {
    link.stop();
    await link.exit.catch(() => {});
  }
}

const inside = (root, target) => withinPath(root, target);

export function antigravityMcpCall(toolCall, servers) {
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
export function withCaptureServer(servers, capture, computer, browser, shell, daemon) {
  const mcp = quorumMcp(capture, computer, browser, shell, daemon);
  if (!mcp) return servers;
  return [
    ...servers.filter(server => server.name !== captureServer),
    { name: captureServer, command: mcp.command, args: mcp.args, env: Object.entries(mcp.env || {}).map(([name, value]) => ({ name, value })) },
  ];
}

async function anti(bin, options) {
  const { cwd, env, signal, prompt, session, onSession, onModel, onContext, onText, onActivity, onTrace, onMcpPermission, writable, allowTestShell, fullAccess, preferredModel, attachments, attachmentDir, capture, computer, browser, shell, daemon, sharedMcps = [] } = options;
  const quorum = quorumMcp(capture, computer, browser, shell, daemon);
  const quorumTools = new Set(quorum?.tools || []);
  let text = '';
  let receiving = false;
  let allowEdits = writable;
  const full = Boolean(allowEdits && fullAccess);
  let outline = [];
  const edits = new Map();
  const updates = new Set();
  let mcpServers = [];
  const link = rpc(bin, [
    'acp', '--sandbox', '--disable-telemetry', '--process-per-session',
    ...(attachmentDir ? ['--add-dir', attachmentDir] : []),
    ...(quorum ? quorum.dirs.flatMap(dir => ['--add-dir', dir]) : []),
  ], {
    cwd, env, signal, jsonrpc: true,
    async handle(method, params) {
      if (method !== 'session/request_permission') throw Error();
      const locations = params.toolCall?.locations || [];
      const edit = params.toolCall?.kind === 'edit';
      const execute = params.toolCall?.kind === 'execute';
      const allow = params.options?.find(item => item.kind === 'allow_once');
      const mcp = allow && antigravityMcpCall(params.toolCall, mcpServers);
      let allowed = false;
      if (mcp && quorum && mcp.server === captureServer && quorumTools.has(mcp.tool)) {
        allowed = true;
      } else if (mcp) {
        allowed = full ? true : Boolean(await onMcpPermission?.(mcp, signal));
      } else if (allowEdits && allow && edit && locations.length) {
        const paths = await Promise.all(locations.map(async ({ path }) => {
          if (typeof path !== 'string' || !isAbsolute(path) || !inside(cwd, path)) return false;
          let resolved;
          try { resolved = await realpath(path); }
          catch {
            try { resolved = join(await realpath(join(path, '..')), path.split(sep).at(-1)); }
            catch { return false; }
          }
          const rel = relative(cwd, resolved);
          return inside(cwd, resolved) && (full || isSafeDotPath(rel));
        }));
        allowed = paths.every(Boolean);
        if (allowed && params.toolCall.toolCallId) edits.set(params.toolCall.toolCallId, { complete: false });
      } else if (allowEdits && allow && (allowTestShell || fullAccess) && execute) {
        const rawCmd = typeof params.toolCall?.rawInput?.command === 'string' ? params.toolCall.rawInput.command
          : String(params.toolCall?.title || '').replace(/^Run\s+/u, '').trim();
        const verdict = classifyCommand(rawCmd);
        if (full) {
          allowed = verdict.decision !== 'block';
        } else if (verdict.decision === 'allow') {
          allowed = true;
        } else if (verdict.decision === 'approve') {
          allowed = Boolean(await onMcpPermission?.({ kind: 'shell', server: '명령 실행', tool: rawCmd, toolId: verdict.toolId }, signal));
        }
      }
      const deny = params.options?.find(item => item.kind === 'reject_once');
      const selected = allowed ? allow : deny;
      if (process.env.QUORUM_DEBUG === '1' || process.env.HABLYU_DEBUG === '1') console.error('anti permission', params.toolCall?.kind, locations.length, allowed);
      if (selected) return { outcome: { outcome: 'selected', optionId: selected.optionId } };
      return { outcome: { outcome: 'cancelled' } };
    },
    notify(method, params) {
      if (!receiving || method !== 'session/update') return;
      const update = params.update;
      updates.add(update?.sessionUpdate);
      const activity = acpActivity(update);
      if (activity) onActivity(activity);
      const trace = acpTrace(update);
      if (trace) onTrace?.(trace);
      if (update?.sessionUpdate === 'config_option_update') {
        const value = antigravityModel(update);
        if (value) onModel?.(value);
      }
      if (update?.sessionUpdate === 'usage_update') {
        const context = contextTokens(update.size, update.used);
        if (context) onContext?.(context);
      }
      if (update?.sessionUpdate === 'agent_message_chunk' && update.content?.type === 'text') {
        text = (text + update.content.text).slice(0, maxProviderOutput);
        onText(text);
      }
      if (update?.sessionUpdate === 'plan') outline = (update.entries || []).map(entry => entry.content).filter(value => typeof value === 'string');
      if (update?.status === 'completed' && edits.has(update.toolCallId)) edits.get(update.toolCallId).complete = true;
    },
  });
  try {
    const init = await link.request('initialize', { protocolVersion: 1, clientCapabilities: {} });
    onActivity('preparing');
    const caps = init.agentCapabilities || {};
    const fileServers = await antigravityMcpServers(cwd, caps.mcpCapabilities);
    const sharedList = toAntigravityMcpList(sharedMcps, caps.mcpCapabilities);
    const sharedNames = new Set(sharedList.map(item => item.name));
    mcpServers = withCaptureServer(
      [...fileServers.filter(item => !sharedNames.has(item.name)), ...sharedList],
      capture, computer, browser, shell, daemon,
    );
    const sessionParams = { cwd, mcpServers };
    const method = caps.sessionCapabilities?.resume != null ? 'session/resume' : 'session/load';
    if (session && method === 'session/load' && !caps.loadSession) throw Error('Resume is unavailable');
    const started = session
      ? await link.request(method, { ...sessionParams, sessionId: session })
      : await link.request('session/new', sessionParams);
    const sessionId = session || started.sessionId;
    onSession(sessionId);
    const value = antigravityModel(started);
    if (value) onModel?.(value);
    const validModel = modelInfo(preferredModel, 'selected');
    if (validModel) {
      await link.request('session/set_config_option', { sessionId, configId: 'model', value: validModel.id }).catch(() => {});
    }
    const modes = started.modes?.availableModes || [];
    const mode = modes.find(item => item.id === (writable ? 'default' : 'plan'));
    if (mode && started.modes.currentModeId !== mode.id) await link.request('session/set_mode', { sessionId, modeId: mode.id });
    receiving = true;
    const imageParts = caps.promptCapabilities?.image && Array.isArray(attachments) && attachments.length
      ? (await Promise.all(attachments.map(async item => {
        try {
          const data = (await readFile(item.path)).toString('base64');
          return { type: 'image', data, mimeType: item.mimeType };
        } catch { return null; }
      }))).filter(Boolean)
      : [];
    const ask = (text, includeImages = false) => {
      onActivity('waiting');
      return link.request('session/prompt', {
        sessionId,
        prompt: [{ type: 'text', text }, ...(includeImages ? imageParts : [])],
      });
    };
    const result = await ask(writable
      ? prompt + (allowTestShell || fullAccess || shell?.mcp
        ? '\n프로젝트의 파일 도구, 빌드·테스트 검증 명령, 필요한 스킬 및 구성된 MCP 도구를 사용해 직접 확인까지 완결하세요.'
        : '\n터미널 실행은 허용되지 않습니다. 프로젝트의 파일 도구와 현재 작업에 필요한 스킬 및 구성된 MCP 도구를 사용하세요.')
      : prompt, true);
    if (result.stopReason === 'refusal' || result.stopReason === 'cancelled') throw Error('The agent did not finish the turn');
    if (!text.trim() && !outline.length) {
      if (process.env.QUORUM_DEBUG === '1' || process.env.HABLYU_DEBUG === '1') console.error('anti empty turn', result.stopReason, [...updates].join(','));
      if (writable) {
        allowEdits = false;
        await ask('도구를 전혀 사용하지 말고 이미 수행한 작업과 실제 확인 여부만 한국어로 보고하세요. 요청을 완료했으면 마지막 줄에 HABLYU_RESULT done, 막혔으면 HABLYU_RESULT blocked를 쓰세요.');
        if (text.trim()) return text;
        const completed = [...edits.values()].filter(edit => edit.complete).length;
        if (completed) return `안티가 파일 편집 ${completed}건을 마쳤습니다. 검증 결과는 받지 못했습니다.`;
      }
      throw Object.assign(Error('Antigravity returned an empty response'), { code: 'AGY_EMPTY' });
    }
    return text || outline.map(line => '- ' + line).join('\n');
  } finally {
    link.stop();
    await link.exit.catch(() => {});
  }
}

const adapters = { anti, claude, codex };

export async function runProvider(id, options) {
  const bin = await findBin(id);
  if (!bin) throw failure('connection', '실행 파일이 없습니다. 연결 설정에서 설치 방법을 확인하세요.');
  const configured = Number(process.env.QUORUM_TURN_TIMEOUT || process.env.HABLYU_TURN_TIMEOUT);
  const turnTimeout = Number.isInteger(configured) && configured > 0 && configured <= 2_147_483_647
    ? configured : defaultTurnTimeout;
  const signal = AbortSignal.any([options.signal, AbortSignal.timeout(turnTimeout)]);
  try {
    let latestSession = options.session;
    let receivedOutput = false;
    const effectivePrompt = options.writable && options.fullAccess && typeof options.prompt === 'string'
      ? options.prompt + '\n전체 권한 모드가 켜져 있습니다. 프로젝트 파일 수정, Git 커밋/푸시, 테스트·빌드, 서버 실행 및 MCP 도구를 승인 대기 없이 직접 수행해 끝까지 검증하세요.'
      : options.prompt;
    const providerOptions = {
      ...options,
      prompt: effectivePrompt,
      env: accountEnv(options.accountEnv),
      signal,
      onSession(session) {
        latestSession = session;
        options.onSession(session);
      },
      onText(text) {
        if (text) receivedOutput = true;
        options.onText?.(text);
      },
    };
    const text = await adapters[id](bin, providerOptions).catch(error => {
      if (id === 'anti' && !options.writable && error.code === 'AGY_EMPTY') {
        options.onActivity('retrying');
        return adapters[id](bin, { ...providerOptions, session: latestSession });
      }
      if (options.session && !receivedOutput && !signal.aborted && isResumeFailure(error)) {
        options.onActivity('retrying');
        options.onSessionReset?.();
        latestSession = undefined;
        return adapters[id](bin, { ...providerOptions, session: undefined });
      }
      throw error;
    });
    if (!text?.trim()) throw Object.assign(Error('Empty model response'), { code: 'EMPTY_RESPONSE' });
    return text.slice(0, maxProviderOutput);
  } catch (error) {
    if (options.signal.aborted) throw options.signal.reason;
    console.error(`[provider:${id}]`, error.code || error.name || 'Error', String(error.message || '').replace(/\s+/gu, ' ').slice(0, 220));
    if (signal.aborted) throw failure('timeout', timeoutMessage(turnTimeout));
    throw failure(...describe(error));
  }
}
