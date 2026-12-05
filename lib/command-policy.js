// 통합 안전 명령 실행 정책·실행기(quorum_run_command)와 dotfile 안전 화이트리스트입니다.
// 세 에이전트(Claude·Codex·Antigravity)가 빌드·테스트·검증 명령을 공통 정책 아래 실행하도록 합니다.
import { randomBytes } from 'node:crypto';
import { spawn } from 'node:child_process';
import { realpath } from 'node:fs/promises';
import { join, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readJsonBody, replyJson } from './mcp-http.js';

export const shellServer = 'quorum';
export const shellTool = 'quorum_run_command';
export const shellClaudeTool = `mcp__${shellServer}__${shellTool}`;
export const shellLimits = Object.freeze({
  perTurn: 30,
  timeoutMs: 120000,
  maxOutputBytes: 16384,
});
export const shellInstruction = [
  `빌드·테스트·타입체크·린트 등 검증 명령을 실행할 때는 Quorum MCP 도구 ${shellTool}(서버 ${shellServer})을 사용하세요.`,
  '위험 명령이나 프로젝트 밖 접근은 차단되며, 일반 설치·스크립트 실행은 사용자 승인 카드 후 실행됩니다.',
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
];

const safeSegmentPatterns = [
  /^npm\s+(?:test|run\s+(?:test|build|lint|typecheck|check|format:check)(?::[\w-]+)?)(?:\s+--\s+[^\n;|&`]+)?$/u,
  /^pnpm\s+(?:test|run\s+(?:test|build|lint|typecheck|check)(?::[\w-]+)?|exec\s+(?:vitest|jest|tsc|eslint)\b[^\n;|&`]*)$/u,
  /^yarn\s+(?:test|build|lint|typecheck|check)(?:\s+[^\n;|&`]+)?$/u,
  /^npx\s+(?:vitest|jest|tsc|eslint|prettier\s+--check)(?:\s+[^\n;|&`]+)?$/u,
  /^node\s+(?:--test|--check)(?:\s+[^\n;|&`]+)?$/u,
  /^bun\s+(?:test|run\s+(?:test|build|lint|typecheck|check)(?::[\w-]+)?)(?:\s+[^\n;|&`]+)?$/u,
  /^(?:pytest|go\s+(?:test|build|vet)|cargo\s+(?:test|check|build))(?:\s+[^\n;|&`]+)?$/u,
  /^git\s+(?:status|diff|log|branch|rev-parse)(?:\s+[^\n;|&`]+)?$/u,
  /^(?:ls|pwd|wc)(?:\s+[^\n;|&`]+)?$/u,
  /^(?:rg|grep)\s+[^\n;|&`]+$/u,
];

function commandToolId(command) {
  const parts = command.trim().split(/\s+/u).slice(0, 2);
  return 'cmd:' + parts.join(' ');
}

export function classifyCommand(command) {
  if (typeof command !== 'string') return { decision: 'block', reason: '실행할 명령을 문자열로 입력하세요.' };
  const trimmed = command.trim();
  if (!trimmed || trimmed.length > 1000) {
    return { decision: 'block', reason: '명령 길이는 1자 이상 1,000자 이하로 입력하세요.' };
  }
  if (/[\r\n\0]/u.test(trimmed)) {
    return { decision: 'block', reason: '여러 줄 또는 제어 문자가 포함된 명령은 허용하지 않습니다.' };
  }
  for (const pattern of blockedPatterns) {
    if (pattern.test(trimmed)) {
      return { decision: 'block', reason: '보안상 파괴적이거나 민감한 정보에 접근하는 명령은 차단되었습니다.' };
    }
  }
  // 치환/백틱/세미콜론/OR/파이프가 포함된 복합 명령은 수동 승인을 거칩니다.
  if (/[;|`]|\$\(|\|\||<\(|>\(/u.test(trimmed)) {
    return { decision: 'approve', toolId: commandToolId(trimmed) };
  }
  const segments = trimmed.split(/\s*&&\s*/u).map(s => s.trim()).filter(Boolean);
  if (segments.length && segments.every(seg => safeSegmentPatterns.some(pat => pat.test(seg)))) {
    return { decision: 'allow', category: 'safe' };
  }
  return { decision: 'approve', toolId: commandToolId(trimmed) };
}

function sanitizedEnv() {
  const env = { ...process.env, NO_COLOR: '1', CI: '1' };
  for (const key of Object.keys(env)) {
    if (key.startsWith('QUORUM_') && key.endsWith('_TOKEN')) delete env[key];
    if (key.startsWith('QUORUM_') && key.endsWith('_URL')) delete env[key];
  }
  return env;
}

export function runShellCommand(command, {
  cwd, signal, timeoutMs = shellLimits.timeoutMs, maxOutputBytes = shellLimits.maxOutputBytes,
} = {}) {
  const startedAt = Date.now();
  return new Promise(resolve => {
    const child = spawn('/bin/sh', ['-lc', command], {
      cwd,
      env: sanitizedEnv(),
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: true,
    });
    const chunks = [];
    let totalBytes = 0;
    let truncated = false;
    let timedOut = false;
    let aborted = false;
    let settled = false;

    const append = chunk => {
      if (totalBytes >= maxOutputBytes) {
        truncated = true;
        return;
      }
      const room = maxOutputBytes - totalBytes;
      const slice = chunk.length > room ? chunk.subarray(0, room) : chunk;
      if (chunk.length > room) truncated = true;
      chunks.push(slice);
      totalBytes += slice.length;
    };
    child.stdout.on('data', append);
    child.stderr.on('data', append);

    const killGroup = () => {
      if (!child.pid) return;
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
    };

    const onAbort = () => {
      aborted = true;
      killGroup();
    };
    if (signal?.aborted) onAbort();
    signal?.addEventListener('abort', onAbort, { once: true });

    const timer = setTimeout(() => {
      timedOut = true;
      killGroup();
    }, timeoutMs);
    timer.unref?.();

    const finish = code => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener('abort', onAbort);
      let output = Buffer.concat(chunks).toString('utf8').trimEnd();
      if (truncated) output += '\n... (출력이 16KiB 상한에 도달해 잘렸습니다)';
      resolve({
        ok: code === 0 && !timedOut && !aborted,
        exitCode: typeof code === 'number' ? code : 1,
        timedOut,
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

  async function open({ cwd, label = 'turn', onAction, requestApproval } = {}) {
    const resolvedCwd = cwd ? await realpath(cwd).catch(() => cwd) : '';
    const token = randomBytes(32).toString('base64url');
    const controller = new AbortController();
    const session = {
      token, cwd: resolvedCwd, label, count: 0, controller,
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
        const verdict = classifyCommand(command);
        if (verdict.decision === 'block') throw shellError(403, verdict.reason);

        // Quorum 자체 서버 포트로 요청을 보내는 명령도 차단합니다.
        for (const port of blockedPorts()) {
          if (new RegExp(`(?:127\\.0\\.0\\.1|localhost|\\[::1\\]):${port}(?:\\b|/)`, 'u').test(command)) {
            throw shellError(403, 'Quorum 앱 포트로 접근하는 명령은 허용하지 않습니다.');
          }
        }

        if (session.count >= settings.perTurn) {
          throw shellError(429, `한 턴에 명령 실행은 ${settings.perTurn}회까지 실행할 수 있습니다.`);
        }
        session.count += 1;

        const timeoutMs = Number.isInteger(raw.timeoutMs)
          ? Math.max(1000, Math.min(settings.timeoutMs, raw.timeoutMs))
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
        session.onAction?.({ tool: shellTool, detail: command.slice(0, 80) });
        const result = await runner(command, {
          cwd: session.cwd,
          signal: combinedSignal,
          timeoutMs,
          maxOutputBytes: settings.maxOutputBytes,
        });

        const summary = result.ok
          ? `명령 완료 (exit 0 · ${result.durationMs}ms)`
          : result.timedOut ? `시간 초과 (${Math.round(timeoutMs / 1000)}초)` : `명령 실패 (exit ${result.exitCode} · ${result.durationMs}ms)`;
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
