// 통합 안전 명령 실행 정책·실행기(quorum_run_command)와 dotfile 안전 화이트리스트입니다.
// 세 에이전트(Claude·Codex·Antigravity)가 빌드·테스트·검증 명령을 공통 정책 아래 실행하도록 합니다.
import { randomBytes } from 'node:crypto';
import { spawn } from 'node:child_process';
import { realpath } from 'node:fs/promises';
import { join, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { maskSecret } from './gh-accounts.js';
import { readJsonBody, replyJson } from './mcp-http.js';

export const shellServer = 'quorum';
export const shellTool = 'quorum_run_command';
export const shellClaudeTool = `mcp__${shellServer}__${shellTool}`;
export const shellLimits = Object.freeze({
  perTurn: 40,
  timeoutMs: 300000,
  maxTimeoutMs: 900000,
  maxOutputBytes: 32768,
});
export const shellInstruction = [
  `빌드·테스트·타입체크·린트 등 검증 명령과 호스트 Git/GitHub 작업(git branch/add/commit/push, gh run/pr)은 Quorum MCP 도구 ${shellTool}(서버 ${shellServer})을 사용해 실행할 수 있습니다.`,
  '특히 에이전트 샌드박스가 .git/ 쓰기나 SSH/네트워크를 막을 경우에도 quorum_run_command를 사용하세요. 위험 명령이나 프로젝트 밖 접근은 차단되며, 일반 실행은 승인 후(전체 권한 모드에서는 자동 승인) 실행됩니다.',
  '비공개 GitHub 저장소 조회 시 gh가 404를 반환하면 로그인 없는 headless 브라우저로 우회하지 말고, gh auth status로 다른 로그인 계정을 확인한 뒤 GH_TOKEN="$(gh auth token -u <계정>)" gh ... 형태로 조회하세요(토큰 값은 절대 출력 금지).',
].join(' ');

export const readOnlyShellInstruction = [
  `읽기 전용(질문·판단) 턴에서도 조회 목적의 명령(gh run/pr/workflow/release/repo/api, git status/log/diff/show/ls-remote, GET curl 등)은 Quorum MCP 도구 ${shellTool}(서버 ${shellServer})으로 바로 실행해 직접 확인할 수 있습니다.`,
  '자체 샌드박스가 외부 네트워크나 gh 실행을 막을 때는 quorum_run_command로 실행하세요. 파일 수정·push·배포 실행 등 변경 명령은 읽기 전용 턴에서 차단됩니다.',
].join(' ');

const scriptPath = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
const shellError = (status, message) => Object.assign(Error(message), { status });

const safeDotRoots = new Set([
  '.gitignore',
  '.gitattributes',
  '.editorconfig',
  '.nvmrc',
  '.node-version',
  '.npmrc',
  '.env.example',
  '.env.sample',
  '.prettierignore',
  '.eslintignore',
]);

export function isSafeDotPath(relPath) {
  if (typeof relPath !== 'string' || !relPath) return false;
  const parts = relPath.split(/[\\/]+/u).filter(Boolean);
  if (!parts.length) return false;
  const first = parts[0];
  // 비밀키·Git 내부·에이전트/클라우드 자격 폴더는 무조건 차단합니다.
  if (['.git', '.aws', '.ssh', '.claude', '.codex', '.gnupg'].includes(first)) return false;
  if (first === '.env' || (first.startsWith('.env.') && first !== '.env.example' && first !== '.env.sample')) return false;
  if (first === '.github') return true;
  if (first === '.vscode') {
    return parts.length === 2 && ['settings.json', 'extensions.json'].includes(parts[1]);
  }
  if (parts.length === 1) {
    if (safeDotRoots.has(first)) return true;
    if (/^\.(?:eslint|prettier|stylelint|babelrc)/u.test(first)) return true;
  }
  return !parts.some(part => part.startsWith('.'));
}

const blockedPatterns = [
  /\b(?:sudo|su|doas)\b/u,
  /\b(?:mkfs(?:\.\w+)?|fdisk|diskutil\s+erase|shutdown|reboot|halt|poweroff)\b/u,
  /\bdd\s+if=/u,
  /\brm\s+-[^\s]*r[^\s]*f[^\s]*\s+(?:\/|~|\$HOME|\.\.)(?:\s|$|\/)/u,
  /\bchmod\s+(?:-R\s+)?777\s+(?:\/|~|\$HOME)/u,
  /\b(?:curl|wget)\b[^|]*\|\s*(?:sh|bash|zsh)\b/u,
  /~\/\.(?:ssh|aws|gnupg|npmrc|netrc)|\$HOME\/\.(?:ssh|aws|gnupg)/u,
  /\bsecurity\s+find-/u,
  /(?:^|\s)(?:cat|head|tail|less|more|sed|awk|grep|rg|bat|strings|base64|xxd)\s+(?:[^\n]*[\s/])?\.env(?!(?:\.example|\.sample)(?:\s|$))(?:\.[^\s/]+)?(?:\s|$)/iu,
  /<\s*(?:[^\s]*\/)?\.env(?!(?:\.example|\.sample)(?:\s|$))(?:\.[^\s/]+)?(?:\s|$)/iu,
  /\bgit\s+push\b[^\n]*?(?:--force\b|\s-f\b)/u,
  /\bgit\s+reset\s+--hard\s+origin/u,
  // 화면 인증·승인 기록이 있는 보호 폴더와, 터미널 토큰·연결 코드를 만드는 명령입니다. 사람이 자기 터미널에서만 씁니다.
  /Application(?:\\?\s|%20)Support\/Quorum(?:\\?\s|%20)Studio/iu,
  /\.local\/state\/quorum-studio/iu,
  /(?:cli\.js|\bquorum)["']?\s+(?:local-token|connect-code)\b/u,
];

const safeRelArg = '(?!\\/)(?!.*\\.\\.(?:\\/|$))[A-Za-z0-9._/@-]+';
const safeSegmentPatterns = [
  new RegExp(`^npm(?:\\s+(?:--prefix\\s+${safeRelArg}|(?:-w|--workspace)(?:=|\\s+)[A-Za-z0-9._/@-]+))*\\s+(?:test|run\\s+(?:test|build|lint|typecheck|check|format:check)(?::[\\w-]+)?)(?:\\s+--\\s+[^\\n;|&\`]+)?$`, 'u'),
  new RegExp(`^pnpm(?:\\s+(?:--filter(?:=|\\s+)[A-Za-z0-9._/@*-]+|(?:-C|--dir)\\s+${safeRelArg}))*\\s+(?:test|run\\s+(?:test|build|lint|typecheck|check|format:check)(?::[\\w-]+)?|exec\\s+(?:vitest|jest|tsc|eslint|next)\\b[^\\n;|&\`]*)(?:\\s+--\\s+[^\\n;|&\`]+)?$`, 'u'),
  new RegExp(`^yarn(?:\\s+--cwd\\s+${safeRelArg})?\\s+(?:test|build|lint|typecheck|check)(?:\\s+[^\\n;|&\`]+)?$`, 'u'),
  /^npx\s+(?:vitest|jest|tsc|eslint|prettier\s+--check)(?:\s+[^\n;|&`]+)?$/u,
  /^node\s+(?:--test|--check)(?:\s+[^\n;|&`]+)?$/u,
  /^bun\s+(?:test|run\s+(?:test|build|lint|typecheck|check)(?::[\w-]+)?)(?:\s+[^\n;|&`]+)?$/u,
  /^(?:pytest|go\s+(?:test|build|vet)|cargo\s+(?:test|check|build))(?:\s+[^\n;|&`]+)?$/u,
  /^git\s+(?:status|diff|log|branch|rev-parse)(?:\s+[^\n;|&`]+)?$/u,
  /^gh\s+(?:run|pr|issue|workflow)\s+(?:list|view|status|checks|watch)(?:\s+[^\n;|&`]+)?$/u,
  /^gh\s+auth\s+status$/u,
  new RegExp(`^cd\\s+${safeRelArg}$`, 'u'),
  /^(?:ls|pwd|wc)(?:\s+[^\n;|&`]+)?$/u,
  /^lsof(?:\s+-[A-Za-z0-9:]+)+$/u,
  /^which\s+[A-Za-z0-9._-]+$/u,
  /^(?:rg|grep)\s+[^\n;|&`]+$/u,
];

const readOnlySimpleCmdPattern = new RegExp(
  `^(?:ls|pwd|wc|head|tail|cat|rg|grep|jq|sort|uniq|cut|tr|awk|lsof|which|file|stat|date|uname)(?:\\s+.*)?$`
  + `|^sed\\s+-n(?:\\s+.*)?$`
  + `|^cd\\s+${safeRelArg}$`,
  'u',
);

function splitUnquotedSegments(command) {
  const segments = [];
  let current = '';
  let quote = '';
  for (let i = 0; i < command.length; i++) {
    const ch = command[i];
    if (quote) {
      if (ch === '\\' && quote === '"' && i + 1 < command.length) {
        current += ch + command[i + 1];
        i++;
        continue;
      }
      if (ch === quote) quote = '';
      current += ch;
      continue;
    }
    if (ch === '\'' || ch === '"') {
      quote = ch;
      current += ch;
      continue;
    }
    if (ch === '\\' && i + 1 < command.length) {
      current += ch + command[i + 1];
      i++;
      continue;
    }
    if (ch === ';' || ch === '`' || ch === '>') return null;
    if (ch === '<' && command[i + 1] === '(') return null;
    if (ch === '$' && command[i + 1] === '(') return null;
    if (ch === '&' && command[i + 1] === '&') {
      segments.push(current.trim());
      current = '';
      i++;
      continue;
    }
    if (ch === '|') {
      if (command[i + 1] === '|') return null;
      segments.push(current.trim());
      current = '';
      continue;
    }
    current += ch;
  }
  if (quote) return null;
  segments.push(current.trim());
  return segments.every(Boolean) ? segments : null;
}

function isReadOnlySegment(seg) {
  if (/^gh\s+(?:run|pr|issue|workflow|release|repo)\s+(?:list|view|status|checks|watch)(?:\s|$)/u.test(seg)) return true;
  if (/^gh\s+auth\s+status(?:\s|$)/u.test(seg)) return true;
  if (/^gh\s+api(?:\s|$)/u.test(seg)) {
    const methodMatch = seg.match(/(?:^|\s)(?:-X|--method)(?:=|\s+)['"]?([A-Za-z]+)['"]?/iu);
    if (methodMatch && !/^(?:GET|HEAD)$/iu.test(methodMatch[1])) return false;
    if (/(?:^|\s)(?:-f|-F|--field|--raw-field|--input)(?:=|\s|$)/u.test(seg)) return false;
    return true;
  }
  if (/^git\s+(?:status|diff|log|show|rev-parse|ls-remote|describe|shortlog)(?:\s|$)/u.test(seg)) return true;
  if (/^git\s+branch(?:\s|$)/u.test(seg)) {
    return !/(?:^|\s)(?:-[dDmMcC]|--delete|--move|--copy)(?:\s|$)/u.test(seg);
  }
  if (/^git\s+tag(?:\s+(?:-l|--list)(?:\s|$))?$/u.test(seg)) return true;
  if (/^curl(?:\s|$)/u.test(seg)) {
    const reqMatch = seg.match(/(?:^|\s)(?:-X|--request)(?:=|\s+)['"]?([A-Za-z]+)['"]?/iu);
    if (reqMatch && !/^(?:GET|HEAD)$/iu.test(reqMatch[1])) return false;
    if (/(?:^|\s)(?:-d|--data(?:-[a-z-]+)?|-F|--form|-T|--upload-file|-o|--output|-O|--remote-name)(?:=|\s|$)/iu.test(seg)) return false;
    return true;
  }
  if (/^sed\b/u.test(seg) && /(?:^|\s)(?:-[a-zA-Z]*i|--in-place)\b/u.test(seg)) return false;
  if (/^awk\b/u.test(seg) && /\bsystem\s*\(/u.test(seg)) return false;
  return readOnlySimpleCmdPattern.test(seg);
}

export function isReadOnlyCommand(command) {
  const verdict = classifyCommand(command);
  if (verdict.decision === 'block') return false;
  const segments = splitUnquotedSegments(command.trim());
  if (!segments || !segments.length) return false;
  return segments.every(isReadOnlySegment);
}

function commandToolId(command) {
  const parts = command.trim().split(/\s+/u).slice(0, 2);
  return 'cmd:' + parts.join(' ');
}

export function classifyCommand(command, { full = false } = {}) {
  if (typeof command !== 'string') return { decision: 'block', reason: '실행할 명령을 문자열로 입력하세요.' };
  const trimmed = command.trim();
  const maxLen = full ? 8000 : 1000;
  if (!trimmed || trimmed.length > maxLen) {
    return { decision: 'block', reason: `명령 길이는 1자 이상 ${maxLen.toLocaleString('en-US')}자 이하로 입력하세요.` };
  }
  if (/\0/u.test(trimmed)) {
    return { decision: 'block', reason: '제어 문자가 포함된 명령은 허용하지 않습니다.' };
  }
  if (!full && /[\r\n]/u.test(trimmed)) {
    return { decision: 'block', reason: '여러 줄 또는 제어 문자가 포함된 명령은 허용하지 않습니다.' };
  }
  for (const pattern of blockedPatterns) {
    if (pattern.test(trimmed)) {
      return { decision: 'block', reason: '보안상 파괴적이거나 민감한 정보에 접근하는 명령은 차단되었습니다.' };
    }
  }
  if (full && /[\r\n]/u.test(trimmed)) {
    return { decision: 'approve', toolId: commandToolId(trimmed) };
  }
  // 치환/백틱/세미콜론/OR/파이프가 포함된 복합 명령은 수동 승인을 거칩니다.
  if (/[;|`]|\$\(|\|\||<\(|>\(/u.test(trimmed)) {
    return { decision: 'approve', toolId: commandToolId(trimmed) };
  }
  // 출력을 파일로 보내는 명령은 자동 허용 목록에 있어도 묻습니다. 출력 합치기(2>&1)와 /dev/null 버리기는 그대로 둡니다.
  if (/>/u.test(trimmed.replace(/[12&]?>\s*\/dev\/null|2>&1/gu, ''))) {
    return { decision: 'approve', toolId: commandToolId(trimmed) };
  }
  const segments = trimmed.split(/\s*&&\s*/u).map(s => s.trim()).filter(Boolean);
  if (segments.length && segments.every(seg => safeSegmentPatterns.some(pat => pat.test(seg)))) {
    return { decision: 'allow', category: 'safe' };
  }
  return { decision: 'approve', toolId: commandToolId(trimmed) };
}

function sanitizedEnv(extraEnv = {}) {
  const env = { ...process.env };
  if (extraEnv && typeof extraEnv === 'object') {
    for (const [key, value] of Object.entries(extraEnv)) {
      if (typeof value === 'string' && value && !/[\r\n\0]/u.test(value)) env[key] = value;
    }
  }
  env.NO_COLOR = '1';
  env.CI = '1';
  for (const key of Object.keys(env)) {
    if (key.startsWith('QUORUM_') && key.endsWith('_TOKEN')) delete env[key];
    if (key.startsWith('QUORUM_') && key.endsWith('_URL')) delete env[key];
  }
  return env;
}

export function runShellCommand(command, {
  cwd, signal, timeoutMs = shellLimits.timeoutMs, maxTimeoutMs, maxOutputBytes = shellLimits.maxOutputBytes, env, secrets, onOutput,
} = {}) {
  const startedAt = Date.now();
  return new Promise(resolve => {
    const child = spawn('/bin/sh', ['-lc', command], {
      cwd,
      env: sanitizedEnv(env),
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: true,
    });
    const headLimit = Math.floor(maxOutputBytes * 0.25);
    const tailLimit = maxOutputBytes - headLimit;
    const headChunks = [];
    let headBytes = 0;
    const tailChunks = [];
    let tailBytes = 0;
    let truncated = false;
    let timedOut = false;
    let timeoutReason = '';
    let aborted = false;
    let settled = false;

    const killGroup = () => {
      if (!child.pid) return;
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
    };

    const hardCapMs = typeof maxTimeoutMs === 'number' && maxTimeoutMs > timeoutMs ? maxTimeoutMs : timeoutMs;
    const useSliding = hardCapMs > timeoutMs;
    let idleTimer;
    let hardTimer;
    let lastResetAt = startedAt;
    const resetThrottleMs = timeoutMs < 1000 ? 0 : 500;

    const armIdleTimer = () => {
      clearTimeout(idleTimer);
      idleTimer = setTimeout(() => {
        timedOut = true;
        timeoutReason = useSliding ? 'idle' : '';
        killGroup();
      }, timeoutMs);
      idleTimer.unref?.();
    };
    armIdleTimer();
    if (useSliding) {
      hardTimer = setTimeout(() => {
        timedOut = true;
        timeoutReason = 'hard';
        killGroup();
      }, hardCapMs);
      hardTimer.unref?.();
    }

    const append = chunk => {
      const now = Date.now();
      if (useSliding && !settled && now - lastResetAt >= resetThrottleMs) {
        lastResetAt = now;
        armIdleTimer();
      }
      onOutput?.();
      if (headBytes < headLimit) {
        const room = headLimit - headBytes;
        const slice = chunk.length > room ? chunk.subarray(0, room) : chunk;
        headChunks.push(slice);
        headBytes += slice.length;
        chunk = chunk.length > room ? chunk.subarray(room) : null;
      }
      if (!chunk || !chunk.length) return;
      truncated = true;
      if (chunk.length >= tailLimit) {
        tailChunks.length = 0;
        tailChunks.push(chunk.subarray(chunk.length - tailLimit));
        tailBytes = tailLimit;
        return;
      }
      tailChunks.push(chunk);
      tailBytes += chunk.length;
      while (tailBytes > tailLimit && tailChunks.length) {
        const excess = tailBytes - tailLimit;
        const first = tailChunks[0];
        if (first.length <= excess) {
          tailChunks.shift();
          tailBytes -= first.length;
        } else {
          tailChunks[0] = first.subarray(excess);
          tailBytes -= excess;
        }
      }
    };
    child.stdout.on('data', append);
    child.stderr.on('data', append);

    const onAbort = () => {
      aborted = true;
      killGroup();
    };
    if (signal?.aborted) onAbort();
    signal?.addEventListener('abort', onAbort, { once: true });

    const finish = code => {
      if (settled) return;
      settled = true;
      clearTimeout(idleTimer);
      clearTimeout(hardTimer);
      signal?.removeEventListener('abort', onAbort);
      const headStr = Buffer.concat(headChunks).toString('utf8');
      const tailStr = tailChunks.length ? Buffer.concat(tailChunks).toString('utf8') : '';
      let output = truncated
        ? (headStr + `\n... (중간 출력 생략, 상한 ${Math.round(maxOutputBytes / 1024)}KiB) ...\n` + tailStr).trimEnd()
        : (headStr + tailStr).trimEnd();
      output = maskSecret(output, secrets);
      resolve({
        ok: code === 0 && !timedOut && !aborted,
        exitCode: typeof code === 'number' ? code : 1,
        timedOut,
        ...(timeoutReason && { timeoutReason }),
        aborted,
        durationMs: Date.now() - startedAt,
        output,
      });
    };

    child.on('error', err => {
      append(Buffer.from(String(err.message || '명령 실행 실패'), 'utf8'));
      finish(1);
    });
    child.on('exit', code => finish(code));
  });
}

function abortable(promise, signal) {
  if (!signal) return promise;
  if (signal.aborted) return Promise.reject(shellError(499, '명령 실행 요청이 취소되었습니다.'));
  return new Promise((resolve, reject) => {
    const onAbort = () => reject(shellError(499, '명령 실행 요청이 취소되었습니다.'));
    signal.addEventListener('abort', onAbort, { once: true });
    promise.then(resolve, reject).finally(() => signal.removeEventListener('abort', onAbort));
  });
}

export function createShellService({ endpoint, blockedPorts = () => [], runner = runShellCommand, limits = {} }) {
  const settings = { ...shellLimits, ...limits };
  const sessions = new Map();

  async function open({ cwd, label = 'turn', env, secrets, readOnly = false, fullAccess = false, onAction, requestApproval } = {}) {
    const resolvedCwd = cwd ? await realpath(cwd).catch(() => cwd) : '';
    const token = randomBytes(32).toString('base64url');
    const controller = new AbortController();
    const session = {
      token, cwd: resolvedCwd, label, env, secrets, readOnly: Boolean(readOnly), fullAccess: Boolean(fullAccess), count: 0, controller,
      pendingApprovals: new Map(), onAction, requestApproval,
    };
    sessions.set(token, session);
    return {
      token,
      mcp: {
        command: process.execPath, args: [scriptPath], script: scriptPath,
        env: { QUORUM_SHELL_URL: endpoint(), QUORUM_SHELL_TOKEN: token },
      },
      async close() {
        if (sessions.get(token) !== session) return;
        sessions.delete(token);
        controller.abort();
      },
    };
  }

  async function handle(req, res) {
    try {
      if (req.headers.origin || req.headers['sec-fetch-site']) throw shellError(403, '이 주소는 Quorum 도구만 사용할 수 있습니다.');
      if (req.method !== 'POST') throw shellError(405, '지원하지 않는 요청입니다.');
      const token = /^Bearer ([\w-]{20,100})$/u.exec(req.headers.authorization || '')?.[1];
      const session = token && sessions.get(token);
      if (!session) throw shellError(401, '명령 실행 권한이 없거나 만료되었습니다.');

      const reqCtrl = new AbortController();
      const onResClose = () => { if (!res.writableEnded) reqCtrl.abort(); };
      res.on('close', onResClose);
      const combinedSignal = AbortSignal.any([session.controller.signal, reqCtrl.signal]);

      try {
        const raw = await readJsonBody(req, 32000, shellError);
        const command = typeof raw.command === 'string' ? raw.command.trim() : '';
        const verdict = classifyCommand(command, { full: !session.readOnly && session.fullAccess });
        if (verdict.decision === 'block') throw shellError(403, verdict.reason);

        // Quorum 자체 서버 포트로 요청을 보내는 명령도 차단합니다.
        for (const port of blockedPorts()) {
          if (new RegExp(`(?:127\\.0\\.0\\.1|localhost|\\[::1\\]):${port}(?:\\b|/)`, 'u').test(command)) {
            throw shellError(403, 'Quorum 앱 포트로 접근하는 명령은 허용하지 않습니다.');
          }
        }

        if (session.readOnly && !isReadOnlyCommand(command)) {
          throw shellError(403, '읽기 전용(질문·판단) 턴에서는 조회 명령만 실행할 수 있습니다. 수정·푸시·배포 실행은 작업(work) 단계에서 진행하세요.');
        }

        if (session.count >= settings.perTurn) {
          throw shellError(429, `한 턴에 명령 실행은 ${settings.perTurn}회까지 실행할 수 있습니다.`);
        }
        session.count += 1;

        const maxTimeoutMs = Math.max(settings.timeoutMs, settings.maxTimeoutMs ?? settings.timeoutMs);
        const timeoutMs = Number.isInteger(raw.timeoutMs)
          ? Math.max(1000, Math.min(maxTimeoutMs, raw.timeoutMs))
          : settings.timeoutMs;

        if (verdict.decision === 'approve') {
          const key = verdict.toolId || command;
          let pending = session.pendingApprovals.get(key);
          if (!pending) {
            const p = Promise.resolve(
              session.requestApproval?.({
                kind: 'shell', server: '명령 실행', tool: command, toolId: verdict.toolId,
              }, combinedSignal),
            ).finally(() => {
              if (session.pendingApprovals.get(key)?.promise === p) session.pendingApprovals.delete(key);
            });
            pending = { promise: p };
            session.pendingApprovals.set(key, pending);
          }
          const ok = await abortable(pending.promise, combinedSignal);
          if (!ok) throw shellError(403, `사용자가 명령 실행을 거절했습니다: ${command}`);
        }

        if (!session.cwd) throw shellError(400, '프로젝트 폴더가 지정되지 않아 명령을 실행할 수 없습니다.');
        const detail = command.slice(0, 80);
        session.onAction?.({ tool: shellTool, detail });
        let lastHeartbeatAt = Date.now();
        const result = await runner(command, {
          cwd: session.cwd,
          signal: combinedSignal,
          timeoutMs,
          maxTimeoutMs,
          maxOutputBytes: settings.maxOutputBytes,
          onOutput() {
            const now = Date.now();
            if (now - lastHeartbeatAt >= 5000) {
              lastHeartbeatAt = now;
              session.onAction?.({ tool: shellTool, detail });
            }
          },
          ...(session.env && { env: session.env }),
          ...(session.secrets && { secrets: session.secrets }),
        });

        const summary = result.ok
          ? `명령 완료 (exit 0 · ${result.durationMs}ms)`
          : result.timedOut
            ? `시간 초과 (${Math.round((result.timeoutReason === 'hard' ? maxTimeoutMs : timeoutMs) / 1000)}초${result.timeoutReason === 'idle' ? ' 무응답' : ''})`
            : `명령 실패 (exit ${result.exitCode} · ${result.durationMs}ms)`;
        const text = result.output ? `${summary}\n\n${result.output}` : summary;
        replyJson(res, 200, {
          ok: result.ok,
          exitCode: result.exitCode,
          timedOut: result.timedOut,
          durationMs: result.durationMs,
          text,
          remaining: settings.perTurn - session.count,
        });
      } finally {
        res.off('close', onResClose);
      }
    } catch (error) {
      if (error?.status) return replyJson(res, error.status, { error: error.message });
      replyJson(res, 500, { error: '명령 실행 요청을 처리하지 못했습니다.' });
    }
  }

  return { open, handle, active: () => sessions.size };
}
