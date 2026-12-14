// 백그라운드 개발 서버·데몬 프로세스(quorum_daemon_*) 관리 서비스입니다.
// 에이전트가 개발 서버를 띄워 로그와 준비 상태를 확인하고, 실행(run) 또는 서버 종료 시 안전하게 정리합니다.
import { randomBytes } from 'node:crypto';
import { spawn } from 'node:child_process';
import { realpath } from 'node:fs/promises';
import { isAbsolute, relative, resolve as resolvePath } from 'node:path';
import { fileURLToPath } from 'node:url';
import { classifyCommand, commandApprovalId, scrubbedEnv } from './command-policy.js';
import { readJsonBody, replyJson } from './mcp-http.js';
import { checkCaptureUrl } from './screen-capture.js';

export const daemonServer = 'quorum';
export const daemonTools = Object.freeze([
  'quorum_daemon_start',
  'quorum_daemon_logs',
  'quorum_daemon_stop',
  'quorum_daemon_list',
]);
export const daemonClaudeTools = Object.freeze(daemonTools.map(name => `mcp__${daemonServer}__${name}`));
export const daemonLimits = Object.freeze({
  maxPerSession: 4,
  maxLogs: 200,
  maxLogBytes: 32768,
  defaultWaitMs: 4000,
  maxWaitMs: 20000,
  perTurn: 40,
});
export const daemonInstruction = [
  '개발 서버나 백그라운드 프로세스를 띄워야 할 때는 터미널 명령으로 직접 백그라운드(&) 실행하지 말고 Quorum MCP 도구',
  '(quorum_daemon_start, quorum_daemon_logs, quorum_daemon_stop, quorum_daemon_list)를 사용하세요.',
  '작업이 끝나면 열린 서버를 닫거나 quorum_daemon_stop으로 정리할 수 있으며, 실행(run) 종료 시 자동으로 정리됩니다.',
].join(' ');

const scriptPath = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
const daemonError = (status, message) => Object.assign(Error(message), { status });

const safeRelDir = '(?!\\/)(?!.*\\.\\.(?:\\/|$))[A-Za-z0-9._/@-]+';
const safeDevPrefixes = [
  new RegExp(`^npm(?:\\s+(?:--prefix\\s+${safeRelDir}|(?:-w|--workspace)(?:=|\\s+)[A-Za-z0-9._/@-]+))*\\s+run\\s+(?:dev|start|preview)(?::[\\w-]+)?(?:\\s+--\\s+[^\\n;|&\`<>()]+)?$`, 'u'),
  new RegExp(`^pnpm(?:\\s+(?:--filter(?:=|\\s+)[A-Za-z0-9._/@*-]+|(?:-C|--dir)\\s+${safeRelDir}))*\\s+(?:dev|start|preview|run\\s+(?:dev|start|preview)(?::[\\w-]+)?|exec\\s+(?:next|vite)\\b[^\\n;|&\`<>()]*)(?:\\s+--\\s+[^\\n;|&\`<>()]+)?$`, 'u'),
  new RegExp(`^yarn(?:\\s+--cwd\\s+${safeRelDir})?\\s+(?:dev|start|preview)(?:\\s+[^\\n;|&\`<>()]+)?$`, 'u'),
  /^npx\s+(?:vite|next\s+(?:dev|start))(?:\s+[^\n;|&`<>()]+)?$/u,
  // node는 옵션 없이 프로젝트 안 상대 경로의 스크립트만 받습니다(스크립트 인자에도 경로 바깥 표기는 받지 않습니다).
  new RegExp(`^node\\s+(?!-)${safeRelDir}(?:\\s+(?![/~])(?!\\S*\\.\\.)[A-Za-z0-9._=:/@-]+)*$`, 'u'),
  // 정적 파일 서버는 포트와 로컬 주소 지정만 받습니다(다른 폴더를 여는 --directory는 승인을 묻습니다).
  /^python3?\s+-m\s+http\.server(?:\s+\d+)?(?:\s+--bind\s+(?:127\.0\.0\.1|localhost|::1))?$/u,
];

function referencesBlockedPort(command, blockedPorts = []) {
  if (!Array.isArray(blockedPorts) || !blockedPorts.length) return false;
  for (const port of blockedPorts) {
    if (!Number.isInteger(port) || port <= 0) continue;
    const p = String(port);
    const re = new RegExp(`(?:[:=\\s]|--port[=\\s]+|-p\\s+)${p}(?:\\b|$)`, 'u');
    if (re.test(command)) return true;
  }
  return false;
}

export function classifyDaemonCommand(command, { blockedPorts = [] } = {}) {
  const base = classifyCommand(command);
  if (base.decision === 'block') return { decision: 'deny', reason: base.reason };
  const trimmed = command.trim();
  if (referencesBlockedPort(trimmed, blockedPorts)) {
    return { decision: 'deny', reason: 'Quorum 앱 자체 포트를 사용하는 서버 명령은 실행할 수 없습니다.' };
  }
  const stripped = trimmed.replace(/^(?:(?:PORT|HOST|HOSTNAME|NODE_ENV|NEXT_TELEMETRY_DISABLED)=[A-Za-z0-9._:-]+\s+)+/u, '').trim();
  // 계속 허용 키는 정규화한 전체 명령이며, 여러 명령을 이은 경우에는 만들지 않습니다(이번만 허용).
  const toolId = commandApprovalId(trimmed, 'bg');
  if (!/[;&|`$<>~]/u.test(trimmed) && safeDevPrefixes.some(re => re.test(stripped))) {
    return { decision: 'allow', reason: '안전한 개발 서버 실행 패턴입니다.', ...(toolId && { toolId }) };
  }
  return {
    decision: 'approve',
    reason: '사용자 승인 후 백그라운드 프로세스로 실행할 수 있습니다.',
    ...(toolId && { toolId }),
  };
}

async function scriptInside(cwd, script) {
  const root = await realpath(cwd).catch(() => '');
  const real = root && await realpath(resolvePath(root, script)).catch(() => '');
  if (!real) return false;
  const rel = relative(root, real);
  return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel));
}

function appendLines(entry, chunk, settings) {
  entry.partial = (entry.partial || '') + chunk;
  const parts = entry.partial.split(/\r?\n/u);
  entry.partial = parts.pop() || '';
  for (const raw of parts) {
    const line = raw.slice(0, 600);
    entry.logs.push(line);
    entry.logBytes += Buffer.byteLength(line, 'utf8') + 1;
    while (entry.logs.length > settings.maxLogs || entry.logBytes > settings.maxLogBytes) {
      const removed = entry.logs.shift();
      if (removed === undefined) break;
      entry.logBytes = Math.max(0, entry.logBytes - Buffer.byteLength(removed, 'utf8') - 1);
    }
  }
  for (const waiter of [...entry.waiters]) waiter();
}

async function killProcessGroup(entry) {
  if (!entry || entry.status !== 'running' || !entry.child?.pid) return;
  try { process.kill(-entry.child.pid, 'SIGTERM'); } catch {}
  await Promise.race([
    entry.exited,
    new Promise(resolve => setTimeout(resolve, 1200)),
  ]);
  if (entry.status === 'running') {
    try { process.kill(-entry.child.pid, 'SIGKILL'); } catch {}
  }
}

export function createDaemonService({ endpoint, blockedPorts = () => [], onUpdate, limits = {} }) {
  const settings = { ...daemonLimits, ...limits };
  const sessions = new Map();
  const updateTimers = new Map();

  function emitUpdate(roomId, immediate = false) {
    if (typeof onUpdate !== 'function' || !roomId) return;
    if (immediate) {
      const pending = updateTimers.get(roomId);
      if (pending) { clearTimeout(pending); updateTimers.delete(roomId); }
      onUpdate(roomId, listByRoom(roomId));
      return;
    }
    if (updateTimers.has(roomId)) return;
    const timer = setTimeout(() => {
      updateTimers.delete(roomId);
      onUpdate(roomId, listByRoom(roomId));
    }, 800);
    timer.unref?.();
    updateTimers.set(roomId, timer);
  }

  async function probeUrl(url, signal) {
    try {
      const res = await fetch(url, { signal: AbortSignal.any([signal, AbortSignal.timeout(800)].filter(Boolean)) });
      await res.body?.cancel().catch(() => {});
      return true;
    } catch {
      return false;
    }
  }

  async function startDaemon(session, args = {}, signal) {
    const name = typeof args.name === 'string' ? args.name.trim() : '';
    const command = typeof args.command === 'string' ? args.command.trim() : '';
    if (!name || name.length > 48) throw daemonError(400, '프로세스 이름(name)을 1~48자로 입력하세요.');
    if (!command || command.length > 500) throw daemonError(400, '실행할 명령(command)을 1~500자로 입력하세요.');
    const readyPattern = typeof args.readyPattern === 'string' && args.readyPattern.trim() ? args.readyPattern.trim().slice(0, 120) : '';
    if (args.readyPattern !== undefined && typeof args.readyPattern !== 'string') throw daemonError(400, 'readyPattern은 문자열이어야 합니다.');
    const selfPorts = blockedPorts();
    const readyUrl = args.readyUrl ? checkCaptureUrl(args.readyUrl, selfPorts) : '';
    let waitMs = settings.defaultWaitMs;
    if (args.waitMs !== undefined && args.waitMs !== null) {
      if (!Number.isInteger(args.waitMs) || args.waitMs < 0 || args.waitMs > settings.maxWaitMs) {
        throw daemonError(400, `대기 시간(waitMs)은 0~${settings.maxWaitMs} 사이 정수로 입력하세요.`);
      }
      waitMs = args.waitMs;
    }

    const runningCount = [...session.daemons.values()].filter(d => d.status === 'running').length;
    if (runningCount >= settings.maxPerSession) {
      throw daemonError(429, `동시에 실행할 수 있는 백그라운드 프로세스는 최대 ${settings.maxPerSession}개입니다.`);
    }

    let verdict = classifyDaemonCommand(command, { blockedPorts: selfPorts });
    if (verdict.decision === 'deny') throw daemonError(403, verdict.reason);
    // 자동 허용한 node 스크립트도 실제 위치(링크를 따라간 위치)가 프로젝트 밖이면 승인을 묻습니다.
    const nodeScript = verdict.decision === 'allow' && /^(?:[A-Z_]+=\S+\s+)*node\s+(\S+)/u.exec(command.trim())?.[1];
    if (nodeScript && !(await scriptInside(session.cwd, nodeScript))) verdict = { decision: 'approve', onceReason: 'outside' };
    if (verdict.decision === 'approve') {
      if (typeof session.requestApproval !== 'function') {
        throw daemonError(403, '승인되지 않은 백그라운드 명령은 실행할 수 없습니다.');
      }
      const allowed = await session.requestApproval({
        kind: 'daemon',
        server: '백그라운드 서버',
        tool: command,
        ...(verdict.onceReason ? { onceReason: verdict.onceReason } : { toolId: verdict.toolId }),
      }, signal);
      if (!allowed) throw daemonError(403, '사용자가 백그라운드 명령 실행을 거절했습니다.');
    }

    const cwd = await realpath(session.cwd);
    const id = randomBytes(6).toString('hex');
    const startedAt = new Date().toISOString();
    const child = spawn('/bin/sh', ['-lc', command], {
      cwd,
      env: scrubbedEnv(process.env, session.workspaceOnly),
      detached: true,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    let resolveExit;
    const exited = new Promise(resolve => { resolveExit = resolve; });
    const entry = {
      id,
      name,
      command,
      pid: child.pid || 0,
      startedAt,
      status: 'running',
      exitCode: null,
      logs: [],
      logBytes: 0,
      partial: '',
      waiters: new Set(),
      child,
      exited,
    };
    session.daemons.set(id, entry);

    child.stdout.setEncoding('utf8');
    child.stderr.setEncoding('utf8');
    child.stdout.on('data', chunk => { appendLines(entry, chunk, settings); emitUpdate(session.roomId, false); });
    child.stderr.on('data', chunk => { appendLines(entry, chunk, settings); emitUpdate(session.roomId, false); });
    const finish = code => {
      if (entry.partial) {
        appendLines(entry, '\n', settings);
      }
      if (entry.status === 'running') {
        entry.status = 'exited';
        entry.exitCode = code ?? null;
      }
      for (const waiter of [...entry.waiters]) waiter();
      emitUpdate(session.roomId, true);
      resolveExit(code);
    };
    child.once('exit', code => finish(code));
    child.once('error', error => {
      appendLines(entry, `[spawn error] ${error.message}\n`, settings);
      finish(1);
    });

    emitUpdate(session.roomId, true);
    let ready = false;
    if (waitMs > 0) {
      const deadline = Date.now() + waitMs;
      await new Promise(resolve => {
        let timer;
        let pollTimer;
        let stopped = false;
        const done = () => {
          if (stopped) return;
          stopped = true;
          clearTimeout(timer);
          clearTimeout(pollTimer);
          entry.waiters.delete(check);
          resolve();
        };
        const check = () => {
          if (entry.status !== 'running') return done();
          if (readyPattern && entry.logs.some(line => line.includes(readyPattern))) {
            ready = true;
            return done();
          }
        };
        entry.waiters.add(check);
        if (readyUrl) {
          const poll = async () => {
            if (stopped || entry.status !== 'running') return done();
            if (await probeUrl(readyUrl, signal)) {
              ready = true;
              return done();
            }
            if (!stopped && entry.status === 'running' && Date.now() < deadline) {
              pollTimer = setTimeout(poll, 250);
            }
          };
          poll();
        }
        timer = setTimeout(done, Math.max(0, deadline - Date.now()));
        signal?.addEventListener('abort', done, { once: true });
        check();
      });
    } else if (!readyPattern && !readyUrl) {
      ready = entry.status === 'running';
    }
    if (!readyPattern && !readyUrl && entry.status === 'running') ready = true;

    const logsTail = entry.logs.slice(-40);
    return {
      id: entry.id,
      name: entry.name,
      pid: entry.pid,
      status: entry.status,
      exitCode: entry.exitCode,
      ready,
      logsTail,
      text: [
        `백그라운드 프로세스 ${entry.name} (id: ${entry.id}, pid: ${entry.pid})`,
        `상태: ${entry.status}${entry.exitCode !== null ? ` (exit ${entry.exitCode})` : ''}, 준비: ${ready ? '완료' : '대기'}`,
        logsTail.length ? '최근 로그:\n' + logsTail.join('\n') : '로그: 없음',
      ].join('\n'),
    };
  }

  function summarize(entry) {
    return {
      id: entry.id,
      name: entry.name,
      command: entry.command,
      pid: entry.pid,
      startedAt: entry.startedAt,
      status: entry.status,
      exitCode: entry.exitCode,
      lineCount: entry.logs.length,
      logsTail: entry.logs.slice(-30),
    };
  }

  async function stopDaemon(session, id) {
    const entry = session.daemons.get(id);
    if (!entry) throw daemonError(404, `실행 중인 백그라운드 프로세스를 찾지 못했습니다: ${id}`);
    await killProcessGroup(entry);
    return {
      id: entry.id,
      name: entry.name,
      status: entry.status,
      exitCode: entry.exitCode,
      text: `백그라운드 프로세스 ${entry.name} (${entry.id})을 종료했습니다(status: ${entry.status}, exit: ${entry.exitCode ?? '-'}).`,
    };
  }

  async function stopAllInSession(session) {
    const list = [...session.daemons.values()];
    await Promise.all(list.map(entry => killProcessGroup(entry)));
  }

  function open({ roomId = '', cwd, label = 'run', workspaceOnly = false, onAction, requestApproval } = {}) {
    const token = randomBytes(32).toString('base64url');
    const controller = new AbortController();
    const session = {
      token,
      roomId,
      cwd,
      label,
      workspaceOnly,
      count: 0,
      daemons: new Map(),
      controller,
      onAction,
      requestApproval,
    };
    sessions.set(token, session);
    return {
      token,
      mcp: {
        command: process.execPath,
        args: [scriptPath],
        script: scriptPath,
        env: { QUORUM_DAEMON_URL: endpoint(), QUORUM_DAEMON_TOKEN: token },
      },
      list: () => [...session.daemons.values()].map(summarize),
      stop: id => stopDaemon(session, id),
      async close() {
        if (sessions.get(token) !== session) return;
        sessions.delete(token);
        controller.abort();
        await stopAllInSession(session);
      },
    };
  }

  function findDaemon(session, daemonId) {
    const direct = session.daemons.get(daemonId);
    if (direct) return { entry: direct, ownerSession: session };
    if (session.roomId) {
      for (const peer of sessions.values()) {
        if (peer.roomId !== session.roomId) continue;
        const found = peer.daemons.get(daemonId);
        if (found) return { entry: found, ownerSession: peer };
      }
    }
    return null;
  }

  function listVisible(session) {
    if (!session.roomId) return [...session.daemons.values()].map(summarize);
    return listByRoom(session.roomId);
  }

  async function handle(req, res) {
    try {
      if (req.headers.origin || req.headers['sec-fetch-site']) throw daemonError(403, '이 주소는 Quorum 도구만 사용할 수 있습니다.');
      if (req.method !== 'POST') throw daemonError(405, '지원하지 않는 요청입니다.');
      const token = /^Bearer ([\w-]{20,100})$/u.exec(req.headers.authorization || '')?.[1];
      const session = token && sessions.get(token);
      if (!session) throw daemonError(401, '백그라운드 서버 제어 권한이 없거나 만료되었습니다.');

      const raw = await readJsonBody(req, 32000, daemonError);
      const tool = raw.tool;
      const args = raw.args && !Array.isArray(raw.args) && typeof raw.args === 'object' ? raw.args : {};
      if (!daemonTools.includes(tool)) throw daemonError(400, `지원하지 않는 데몬 도구입니다: ${String(tool)}`);
      if (session.count >= settings.perTurn) throw daemonError(429, `백그라운드 도구는 최대 ${settings.perTurn}회까지 실행할 수 있습니다.`);
      session.count += 1;

      const reqCtrl = new AbortController();
      const signal = AbortSignal.any([session.controller.signal, reqCtrl.signal]);
      const onClose = () => { if (!res.writableEnded) reqCtrl.abort(); };
      res.on('close', onClose);
      try {
        session.onAction?.({ tool, detail: String(args.name || args.id || args.command || tool).slice(0, 80) });
        if (tool === 'quorum_daemon_start') {
          const out = await startDaemon(session, args, signal);
          return replyJson(res, 200, out);
        }
        if (tool === 'quorum_daemon_logs') {
          const id = typeof args.id === 'string' ? args.id.trim() : '';
          const found = id ? findDaemon(session, id) : null;
          const entry = found?.entry;
          if (!entry) throw daemonError(404, `프로세스를 찾지 못했습니다: ${id || '(없음)'}`);
          const tail = Number.isInteger(args.tail) && args.tail >= 1 && args.tail <= settings.maxLogs ? args.tail : 60;
          const lines = entry.logs.slice(-tail);
          return replyJson(res, 200, {
            id: entry.id,
            name: entry.name,
            status: entry.status,
            exitCode: entry.exitCode,
            logs: lines,
            text: `프로세스 ${entry.name} (${entry.status}${entry.exitCode !== null ? `, exit ${entry.exitCode}` : ''})\n` + (lines.length ? lines.join('\n') : '(로그 없음)'),
          });
        }
        if (tool === 'quorum_daemon_stop') {
          const id = typeof args.id === 'string' ? args.id.trim() : '';
          if (!id) throw daemonError(400, '종료할 프로세스 id를 지정하세요.');
          const found = findDaemon(session, id);
          if (!found) throw daemonError(404, `실행 중인 백그라운드 프로세스를 찾지 못했습니다: ${id}`);
          const out = await stopDaemon(found.ownerSession, id);
          return replyJson(res, 200, out);
        }
        const items = listVisible(session);
        return replyJson(res, 200, {
          daemons: items,
          text: items.length
            ? items.map(item => `- ${item.name} (${item.id}, pid ${item.pid}): ${item.status}${item.exitCode !== null ? ` (exit ${item.exitCode})` : ''} — ${item.command}`).join('\n')
            : '실행 중인 백그라운드 프로세스가 없습니다.',
        });
      } finally {
        res.off('close', onClose);
      }
    } catch (error) {
      replyJson(res, error.status || 500, { error: error.status ? error.message : '백그라운드 서버 요청을 처리하지 못했습니다.' });
    }
  }

  function listByRoom(roomId) {
    const items = [];
    for (const session of sessions.values()) {
      if (session.roomId !== roomId) continue;
      for (const entry of session.daemons.values()) items.push(summarize(entry));
    }
    return items;
  }

  async function stopByRoom(roomId, daemonId) {
    for (const session of sessions.values()) {
      if (session.roomId !== roomId) continue;
      if (session.daemons.has(daemonId)) return stopDaemon(session, daemonId);
    }
    throw daemonError(404, '해당 백그라운드 프로세스를 찾지 못했습니다.');
  }

  async function closeAll() {
    const all = [...sessions.values()];
    sessions.clear();
    for (const session of all) session.controller.abort();
    await Promise.allSettled(all.map(session => stopAllInSession(session)));
  }

  return { open, handle, listByRoom, stopByRoom, closeAll, active: () => sessions.size };
}
