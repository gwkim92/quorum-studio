// 프로젝트 폴더의 .mcp.json 승인 기록입니다. 사용자가 승인한 내용이 그대로일 때만 턴에 붙고, 바뀌면 다시 묻습니다.
// 승인 해시는 .mcp.json 바이트와, stdio 서버의 명령·인자가 가리키는 작업 폴더 안 파일의 내용을 함께 묶습니다.
// 작업 폴더 안 파일은 에이전트가 고칠 수 있으므로, 그 내용이 바뀌어도 다시 묻습니다. 그 파일이 불러오는 다른 파일까지는 보지 않습니다.
// 기록은 작업 폴더 샌드박스가 쓸 수 없는 보호 폴더(lib/local-auth.js의 instances/<scope>)에 둡니다.
import { createHash, randomBytes } from 'node:crypto';
import { chmodSync, createReadStream, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { lstat, open, realpath, stat } from 'node:fs/promises';
import { isAbsolute, join, relative, resolve, sep } from 'node:path';
import { parseProjectMcpText, resolveMcpServersForWorkspace } from './mcp-registry.js';

const MAX_BYTES = 256 * 1024;
// 이보다 많은 작업 폴더 안 경로를 가리키면 확인할 수 없는 설정으로 보고 붙이지 않습니다.
const MAX_LOCAL_FILES = 64;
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

const insideRoot = (root, target) => {
  const rel = relative(root, target);
  return Boolean(rel) && !rel.startsWith('..') && !isAbsolute(rel);
};

function hashFile(filePath) {
  return new Promise((resolveHash, reject) => {
    const hash = createHash('sha256');
    createReadStream(filePath).on('error', reject).on('data', chunk => hash.update(chunk)).on('end', () => resolveHash(hash.digest('hex')));
  });
}

// stdio 서버의 명령·인자가 가리키는 작업 폴더 안 파일과 폴더입니다. 명령은 '/'가 있을 때만 경로로 봅니다(없으면 PATH에서 찾음).
// 인자는 그대로와 '--opt=값'의 값을 봅니다. 작업 폴더 자체는 빼고, 실제로 있는 것만 담습니다.
async function localTargets(servers, root) {
  const found = new Map();
  for (const server of servers) {
    if (server?.transport !== 'stdio') continue;
    const candidates = [
      ...(String(server.command || '').includes('/') ? [server.command] : []),
      ...(server.args || []).flatMap(arg => {
        const text = String(arg || '');
        const eq = /^--?[\w.-]+=(.+)$/u.exec(text);
        return eq ? [text, eq[1]] : [text];
      }),
    ];
    for (const candidate of candidates) {
      if (!candidate || candidate.length > 4096 || /[\0\n]/u.test(candidate)) continue;
      const lexical = isAbsolute(candidate) ? resolve(candidate) : resolve(root, candidate);
      if (!insideRoot(root, lexical)) continue;
      const rel = relative(root, lexical).split(sep).join('/');
      if (found.has(rel)) { found.get(rel).servers.add(server.name); continue; }
      const link = await lstat(lexical).catch(() => null);
      if (!link) continue;
      const real = await realpath(lexical).catch(() => '');
      const info = real ? await stat(real).catch(() => null) : null;
      const kind = info?.isDirectory() ? 'dir' : info?.isFile() ? 'file' : 'other';
      const inside = Boolean(real && insideRoot(root, real));
      // 작업 사본(worktree)에서도 같은 해시가 나오도록, 작업 폴더 안의 실제 위치는 작업 폴더 기준 상대 경로로 둡니다.
      const where = inside ? relative(root, real).split(sep).join('/') : real;
      found.set(rel, { path: rel, kind, real, where, inside, size: info?.size || 0, servers: new Set([server.name]) });
      if (found.size > MAX_LOCAL_FILES) return null;
    }
  }
  return [...found.values()];
}

// 승인 해시입니다. 작업 폴더 안을 가리키는 것이 없으면 예전처럼 .mcp.json 바이트의 SHA-256 그대로입니다(기존 승인 유지).
// 있으면 각 경로의 실제 위치와 파일 내용 해시를 함께 묶습니다. 링크가 바뀌거나 파일 내용이 바뀌면 해시가 달라집니다.
async function approvalHash(bytes, targets) {
  const base = sha256Hex(bytes);
  if (!targets.length) return base;
  const parts = [];
  for (const target of [...targets].sort((a, b) => a.path.localeCompare(b.path))) {
    let content = '-';
    if (target.kind === 'file' && target.inside) {
      // 크기와 관계없이 전체를 스트리밍으로 해시합니다. 읽지 못하면 승인할 수 없는 상태로 둡니다.
      content = await hashFile(target.real).catch(() => null);
      if (content === null) return null;
    }
    parts.push([target.path, target.kind, target.where, content]);
  }
  return sha256Hex(Buffer.from(JSON.stringify({ v: 2, mcp: base, files: parts })));
}

function publicTarget(target) {
  return { path: target.path, kind: target.kind === 'dir' ? 'dir' : 'file', servers: [...target.servers] };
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
    const configHash = sha256Hex(read.bytes);
    let servers;
    try {
      servers = parseProjectMcpText(read.bytes.toString('utf8'));
    } catch {
      return { status: 'invalid', hash: configHash, file: read.filePath, reason: 'JSON 형식이 아닙니다.' };
    }
    if (!servers.length) return { status: 'none', hash: configHash };
    const resolved = resolveMcpServersForWorkspace(servers, read.root);
    const targets = await localTargets(resolved, read.root);
    const hash = targets && await approvalHash(read.bytes, targets);
    if (!hash) return { status: 'invalid', hash: configHash, file: read.filePath, reason: `작업 폴더 안 경로가 ${MAX_LOCAL_FILES}개보다 많거나, 실행할 파일을 읽을 수 없어 내용을 확인하지 못했습니다.` };
    const entry = state.workspaces[read.root];
    const status = entry?.hash === hash ? (entry.decision === 'approve' ? 'approved' : 'rejected') : 'pending';
    const changed = Boolean(entry && entry.hash !== hash);
    // 바뀐 것이 .mcp.json인지, 그대로인데 실행할 파일만 바뀌었는지 구분합니다(예전 기록은 .mcp.json 해시를 따로 두지 않았음).
    const configSame = entry && (entry.configHash ? entry.configHash === configHash : entry.hash === configHash);
    return {
      status,
      hash,
      configHash,
      file: read.filePath,
      changed,
      ...(changed ? { changedPart: configSame ? 'files' : 'config' } : {}),
      localFiles: targets.map(publicTarget),
      servers: resolveMcpServersForWorkspace(servers, cwd).map(displayServer),
    };
  }

  // 사용자가 본 해시와 지금 파일의 해시가 같을 때만 기록합니다. 그 사이 파일이 바뀌었으면 다시 보여 줍니다.
  async function decide(cwd, hash, decision) {
    const info = await inspect(cwd);
    if (!['pending', 'approved', 'rejected'].includes(info.status)) throw errorWith(409, '승인할 .mcp.json이 없습니다.');
    if (info.hash !== hash) throw errorWith(409, '.mcp.json 내용이 바뀌었습니다. 새 내용을 확인한 뒤 다시 고르세요.');
    const key = await approvalKey(cwd);
    state.workspaces[key] = { hash, configHash: info.configHash, decision: decision === 'approve' ? 'approve' : 'reject', at: now().toISOString() };
    save();
    return inspect(cwd);
  }

  // 턴에 붙일 서버입니다. 승인한 해시와 지금 해시(.mcp.json과 실행할 작업 폴더 안 파일)가 같을 때만, 그 바이트로 만든 목록을 돌려줍니다.
  // approvalRoot: 작업 사본(worktree)에서 도는 턴은 방 폴더의 승인을 쓰되 내용은 작업 사본 파일로 다시 확인합니다.
  async function approvedServers(cwd, { approvalRoot } = {}) {
    const read = await readProjectFile(cwd);
    if (!read?.bytes) return [];
    const key = await approvalKey(approvalRoot || cwd);
    const entry = state.workspaces[key];
    if (!entry || entry.decision !== 'approve') return [];
    let servers;
    try {
      servers = parseProjectMcpText(read.bytes.toString('utf8'));
    } catch {
      return [];
    }
    const targets = await localTargets(resolveMcpServersForWorkspace(servers, read.root), read.root);
    const hash = targets && await approvalHash(read.bytes, targets);
    return hash && entry.hash === hash ? servers : [];
  }

  return { inspect, decide, approvedServers };
}
