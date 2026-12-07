// Orca-inspired external CLI session adoption for Claude Code & Codex JSONL logs.
import { lstat, open, readdir, realpath } from 'node:fs/promises';
import { homedir } from 'node:os';
import { basename, isAbsolute, join, relative, sep } from 'node:path';

const MAX_READ_BYTES = 2 * 1024 * 1024;
const PREVIEW_SLICE_BYTES = 64 * 1024;

function isInsideRoot(root, target) {
  const rel = relative(root, target);
  return rel !== '..' && !rel.startsWith('..' + sep) && !isAbsolute(rel);
}

export function encodeClaudeProjectDir(workspace) {
  return String(workspace || '').replace(/[^a-zA-Z0-9]/gu, '-');
}

function cleanSnippet(text, max = 120) {
  const one = String(text || '').trim().replace(/\s+/gu, ' ');
  if (!one) return '';
  return one.length > max ? one.slice(0, max - 1) + '…' : one;
}

function extractTextFromContent(content) {
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  const parts = [];
  for (const part of content) {
    if (typeof part === 'string') parts.push(part);
    else if (part && typeof part.text === 'string') parts.push(part.text);
  }
  return parts.join('\n').trim();
}

function isBoilerplatePrompt(text) {
  const trimmed = String(text || '').trim();
  if (!trimmed) return true;
  if (/^<environment_context>[\s\S]*<\/environment_context>$/u.test(trimmed)) return true;
  if (trimmed.startsWith('당신은 개인용 합류 채팅의 참여자')) return true;
  return false;
}

async function readHeadTailText(filePath, byteLimit = PREVIEW_SLICE_BYTES) {
  const fh = await open(filePath, 'r');
  try {
    const info = await fh.stat();
    const size = info.size;
    if (size <= byteLimit) {
      const buf = Buffer.allocUnsafe(size);
      const { bytesRead } = await fh.read(buf, 0, size, 0);
      return { text: buf.subarray(0, bytesRead).toString('utf8'), sizeBytes: size, mtimeMs: info.mtimeMs };
    }
    const half = Math.floor(byteLimit / 2);
    const headBuf = Buffer.allocUnsafe(half);
    const tailBuf = Buffer.allocUnsafe(half);
    const h = await fh.read(headBuf, 0, half, 0);
    const t = await fh.read(tailBuf, 0, half, Math.max(0, size - half));
    return {
      text: headBuf.subarray(0, h.bytesRead).toString('utf8') + '\n' + tailBuf.subarray(0, t.bytesRead).toString('utf8'),
      sizeBytes: size,
      mtimeMs: info.mtimeMs,
    };
  } finally {
    await fh.close();
  }
}

function parseJsonLines(raw) {
  const out = [];
  for (const line of String(raw || '').split(/\r?\n/u)) {
    const trimmed = line.trim();
    if (!trimmed.startsWith('{')) continue;
    try {
      out.push(JSON.parse(trimmed));
    } catch {}
  }
  return out;
}

function extractMessageFromRecord(provider, obj) {
  if (!obj || typeof obj !== 'object') return null;
  if (provider === 'claude') {
    if ((obj.type === 'user' || obj.type === 'assistant') && obj.message) {
      const role = obj.message.role || obj.type;
      const text = extractTextFromContent(obj.message.content);
      if (!text || isBoilerplatePrompt(text)) return null;
      return { role, text, at: obj.timestamp || '' };
    }
    return null;
  }
  const msg = obj.type === 'response_item' && obj.payload?.type === 'message'
    ? obj.payload
    : obj.type === 'message'
      ? obj
      : null;
  if (!msg) return null;
  const role = msg.role === 'assistant' ? 'assistant' : msg.role === 'user' ? 'user' : '';
  if (!role) return null;
  const text = extractTextFromContent(msg.content);
  if (!text || isBoilerplatePrompt(text)) return null;
  return { role, text, at: obj.timestamp || '' };
}

function inspectRecordsMeta(provider, records, fallbackFile) {
  let sessionId = '';
  let cwd = '';
  let title = '';
  for (const obj of records) {
    if (!sessionId) {
      if (provider === 'claude' && typeof obj.sessionId === 'string') sessionId = obj.sessionId;
      else if (provider === 'codex') {
        if (obj.type === 'session_meta' && typeof obj.payload?.id === 'string') sessionId = obj.payload.id;
        else if (typeof obj.id === 'string' && !obj.type) sessionId = obj.id;
      }
    }
    if (!cwd) {
      if (typeof obj.cwd === 'string') cwd = obj.cwd;
      else if (obj.type === 'session_meta' && typeof obj.payload?.cwd === 'string') cwd = obj.payload.cwd;
      else if (typeof obj.attachment?.snapshot?.workingDirectory === 'string') cwd = obj.attachment.snapshot.workingDirectory;
      else if (obj.type === 'message' || obj.type === 'response_item') {
        const rawText = extractTextFromContent(obj.content || obj.payload?.content);
        const m = /<cwd>([^<]+)<\/cwd>/u.exec(rawText);
        if (m) cwd = m[1].trim();
      }
    }
    if (!title) {
      const msg = extractMessageFromRecord(provider, obj);
      if (msg && msg.role === 'user') title = cleanSnippet(msg.text, 72);
    }
  }
  if (!sessionId) {
    const base = basename(fallbackFile, '.jsonl');
    const uuidMatch = /([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/iu.exec(base);
    sessionId = uuidMatch ? uuidMatch[1] : base;
  }
  return { sessionId, cwd, title: title || sessionId };
}

async function collectFiles(dir, maxDepth, currentDepth = 0, out = []) {
  if (currentDepth > maxDepth) return out;
  const entries = await readdir(dir, { withFileTypes: true }).catch(() => []);
  for (const entry of entries) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      await collectFiles(full, maxDepth, currentDepth + 1, out);
    } else if (entry.isFile() && entry.name.endsWith('.jsonl')) {
      const info = await lstat(full).catch(() => null);
      if (info?.isFile() && info.size > 0) out.push({ path: full, mtimeMs: info.mtimeMs });
    }
  }
  return out;
}

export async function listExternalSessions({
  workspace = '',
  claudeRoot = join(homedir(), '.claude', 'projects'),
  codexRoot = join(homedir(), '.codex', 'sessions'),
  limit = 16,
} = {}) {
  const realWs = workspace ? await realpath(workspace).catch(() => workspace) : '';
  const candidates = [];

  const realClaudeRoot = await realpath(claudeRoot).catch(() => '');
  if (realClaudeRoot) {
    const encodedSet = new Set([
      workspace ? encodeClaudeProjectDir(workspace) : '',
      realWs ? encodeClaudeProjectDir(realWs) : '',
    ].filter(Boolean));
    const subDirs = await readdir(realClaudeRoot, { withFileTypes: true }).catch(() => []);
    const orderedDirs = subDirs
      .filter(d => d.isDirectory())
      .sort((a, b) => Number(encodedSet.has(b.name)) - Number(encodedSet.has(a.name)))
      .slice(0, 12);
    for (const dir of orderedDirs) {
      const files = await collectFiles(join(realClaudeRoot, dir.name), 0);
      for (const f of files) candidates.push({ provider: 'claude', ...f });
    }
  }

  const realCodexRoot = await realpath(codexRoot).catch(() => '');
  if (realCodexRoot) {
    const files = await collectFiles(realCodexRoot, 3);
    for (const f of files) candidates.push({ provider: 'codex', ...f });
  }

  candidates.sort((a, b) => b.mtimeMs - a.mtimeMs);
  const items = [];
  for (const cand of candidates.slice(0, Math.max(limit * 3, 24))) {
    const slice = await readHeadTailText(cand.path).catch(() => null);
    if (!slice) continue;
    const records = parseJsonLines(slice.text);
    const meta = inspectRecordsMeta(cand.provider, records, cand.path);
    const realCwd = meta.cwd ? await realpath(meta.cwd).catch(() => meta.cwd) : '';
    const matchesWorkspace = Boolean(
      (realWs && realCwd && (realCwd === realWs || realCwd.startsWith(realWs + sep)))
      || (workspace && meta.cwd && (meta.cwd === workspace || meta.cwd.startsWith(workspace + sep))),
    );
    items.push({
      provider: cand.provider,
      sessionId: meta.sessionId,
      filePath: cand.path,
      cwd: meta.cwd,
      title: meta.title,
      updatedAt: new Date(slice.mtimeMs).toISOString(),
      sizeBytes: slice.sizeBytes,
      matchesWorkspace,
    });
  }

  items.sort((a, b) => Number(b.matchesWorkspace) - Number(a.matchesWorkspace) || Date.parse(b.updatedAt) - Date.parse(a.updatedAt));
  return items.slice(0, limit);
}

export async function readExternalSessionTranscript({
  provider,
  filePath,
  claudeRoot = join(homedir(), '.claude', 'projects'),
  codexRoot = join(homedir(), '.codex', 'sessions'),
  maxMessages = 10,
} = {}) {
  if (provider !== 'claude' && provider !== 'codex') {
    throw Object.assign(Error('Claude 또는 Codex 세션만 가져올 수 있습니다.'), { status: 400 });
  }
  if (typeof filePath !== 'string' || !filePath.trim()) {
    throw Object.assign(Error('세션 파일 경로를 지정하세요.'), { status: 400 });
  }
  const rootPath = provider === 'claude' ? claudeRoot : codexRoot;
  const realRoot = await realpath(rootPath).catch(() => '');
  const realFile = await realpath(filePath).catch(() => '');
  if (!realRoot || !realFile || !isInsideRoot(realRoot, realFile) || !realFile.endsWith('.jsonl')) {
    throw Object.assign(Error('허용된 로컬 CLI 세션 경로가 아닙니다.'), { status: 403 });
  }
  const st = await lstat(realFile);
  if (!st.isFile() || st.size > MAX_READ_BYTES) {
    throw Object.assign(Error('세션 파일이 너무 크거나 일반 파일이 아닙니다.'), { status: 413 });
  }
  const fh = await open(realFile, 'r');
  let raw = '';
  try {
    const buf = Buffer.allocUnsafe(st.size);
    const { bytesRead } = await fh.read(buf, 0, st.size, 0);
    raw = buf.subarray(0, bytesRead).toString('utf8');
  } finally {
    await fh.close();
  }
  const records = parseJsonLines(raw);
  const meta = inspectRecordsMeta(provider, records, realFile);
  const extracted = [];
  for (const obj of records) {
    const msg = extractMessageFromRecord(provider, obj);
    if (msg) extracted.push(msg);
  }
  const recent = extracted.slice(-maxMessages);
  const summaryLines = recent.map(m => `- **${m.role === 'user' ? '사용자' : provider.toUpperCase()}**: ${cleanSnippet(m.text, 220)}`);
  return {
    provider,
    sessionId: meta.sessionId,
    cwd: meta.cwd,
    title: meta.title,
    messages: recent,
    summaryText: summaryLines.join('\n'),
  };
}
