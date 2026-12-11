// 프로젝트 폴더의 .mcp.json 승인 기록입니다. 파일 바이트의 SHA-256마다 사용자가 승인해야 턴에 붙고, 내용이 바뀌면 다시 묻습니다.
// 기록은 작업 폴더 샌드박스가 쓸 수 없는 보호 폴더(lib/local-auth.js의 instances/<scope>)에 둡니다.
import { createHash, randomBytes } from 'node:crypto';
import { chmodSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { open, realpath } from 'node:fs/promises';
import { join } from 'node:path';
import { parseProjectMcpText, resolveMcpServersForWorkspace } from './mcp-registry.js';

const MAX_BYTES = 256 * 1024;
const MAX_WORKSPACES = 500;
const errorWith = (status, message) => Object.assign(new Error(message), { status });
const sha256Hex = bytes => createHash('sha256').update(bytes).digest('hex');

async function readProjectFile(cwd) {
  const root = await realpath(cwd).catch(() => '');
  if (!root) return null;
  const filePath = join(root, '.mcp.json');
  const handle = await open(filePath, 'r').catch(() => null);
  if (!handle) return null;
  try {
    const info = await handle.stat();
    if (!info.isFile()) return null;
    if (info.size > MAX_BYTES) return { root, filePath, tooLarge: true };
    return { root, filePath, bytes: await handle.readFile() };
  } finally {
    await handle.close().catch(() => {});
  }
}

// 승인 카드에 보일 내용입니다. 실제로 실행될 command·args·env를 ${workspace} 치환까지 마친 그대로 보여 줍니다.
function displayServer(server) {
  if (server.transport === 'stdio') {
    return {
      name: server.name,
      transport: 'stdio',
      command: server.command,
      args: [...(server.args || [])],
      env: Object.entries(server.env || {}).map(([key, value]) => `${key}=${value}`),
    };
  }
  return { name: server.name, transport: server.transport, url: server.url, headers: Object.keys(server.headers || {}) };
}

export function openProjectMcpApprovals({ file, now = () => new Date() }) {
  let state = { version: 1, workspaces: {} };
  try {
    const parsed = JSON.parse(readFileSync(file, 'utf8'));
    if (parsed?.workspaces && typeof parsed.workspaces === 'object') state = { version: 1, workspaces: parsed.workspaces };
  } catch {}

  function save() {
    const entries = Object.entries(state.workspaces)
      .sort((a, b) => String(a[1]?.at || '').localeCompare(String(b[1]?.at || '')))
      .slice(-MAX_WORKSPACES);
    state.workspaces = Object.fromEntries(entries);
    const tmp = `${file}.${process.pid}.${randomBytes(4).toString('hex')}.tmp`;
    writeFileSync(tmp, JSON.stringify(state, null, 2), { mode: 0o600 });
    chmodSync(tmp, 0o600);
    renameSync(tmp, file);
  }

  async function approvalKey(cwd) {
    return realpath(cwd).catch(() => '');
  }

  // status: none(파일 없음·서버 없음) | invalid(읽을 수 없음) | pending(승인 전 또는 내용 바뀜) | approved | rejected
  async function inspect(cwd) {
    const read = await readProjectFile(cwd);
    if (!read) return { status: 'none' };
    if (read.tooLarge) return { status: 'invalid', file: read.filePath, reason: '파일이 너무 큽니다.' };
    const hash = sha256Hex(read.bytes);
    let servers;
    try {
      servers = parseProjectMcpText(read.bytes.toString('utf8'));
    } catch {
      return { status: 'invalid', hash, file: read.filePath, reason: 'JSON 형식이 아닙니다.' };
    }
    if (!servers.length) return { status: 'none', hash };
    const entry = state.workspaces[read.root];
    const status = entry?.hash === hash ? (entry.decision === 'approve' ? 'approved' : 'rejected') : 'pending';
    return {
      status,
      hash,
      file: read.filePath,
      changed: Boolean(entry && entry.hash !== hash),
      servers: resolveMcpServersForWorkspace(servers, cwd).map(displayServer),
    };
  }

  // 사용자가 본 해시와 지금 파일의 해시가 같을 때만 기록합니다. 그 사이 파일이 바뀌었으면 다시 보여 줍니다.
  async function decide(cwd, hash, decision) {
    const info = await inspect(cwd);
    if (!['pending', 'approved', 'rejected'].includes(info.status)) throw errorWith(409, '승인할 .mcp.json이 없습니다.');
    if (info.hash !== hash) throw errorWith(409, '.mcp.json 내용이 바뀌었습니다. 새 내용을 확인한 뒤 다시 고르세요.');
    const key = await approvalKey(cwd);
    state.workspaces[key] = { hash, decision: decision === 'approve' ? 'approve' : 'reject', at: now().toISOString() };
    save();
    return inspect(cwd);
  }

  // 턴에 붙일 서버입니다. 승인한 해시와 지금 바이트가 같을 때만, 그 바이트로 만든 목록을 돌려줍니다.
  // approvalRoot: 작업 사본(worktree)에서 도는 턴은 방 폴더의 승인을 쓰되 내용은 작업 사본 파일로 다시 확인합니다.
  async function approvedServers(cwd, { approvalRoot } = {}) {
    const read = await readProjectFile(cwd);
    if (!read?.bytes) return [];
    const key = await approvalKey(approvalRoot || cwd);
    const entry = state.workspaces[key];
    if (!entry || entry.decision !== 'approve' || entry.hash !== sha256Hex(read.bytes)) return [];
    try {
      return parseProjectMcpText(read.bytes.toString('utf8'));
    } catch {
      return [];
    }
  }

  return { inspect, decide, approvedServers };
}
