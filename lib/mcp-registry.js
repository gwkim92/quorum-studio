import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { join } from 'node:path';

export const reservedMcpNames = new Set(['quorum', 'cua_repl']);
export const maskValue = '••••••••';

export const RECOMMENDED_MCP_PRESETS = Object.freeze([
  Object.freeze({
    name: 'uistacks',
    label: 'UI Stacks (무료 MIT 72개 UI 컴포넌트)',
    description: 'React + Tailwind 무료 MIT 컴포넌트·블록 검색 및 코드 조회 (API 키 불필요)',
    transport: 'http',
    url: 'https://uistacks.dev/mcp',
    enabled: true,
    free: true,
  }),
]);

const namePattern = /^[a-zA-Z][a-zA-Z0-9_-]{0,47}$/u;
const sensitiveKeyPattern = /(?:token|secret|key|pass|auth|cookie)/iu;
const singleLine = value => typeof value === 'string' && !/[\r\n\0]/u.test(value);

export function isSensitiveKey(key) {
  return typeof key === 'string' && sensitiveKeyPattern.test(key);
}

function cleanPairs(input, maxEntries, label) {
  if (input === undefined || input === null) return {};
  if (typeof input !== 'object' || Array.isArray(input)) {
    throw Object.assign(Error(`${label} 항목 형식이 올바르지 않습니다.`), { status: 400 });
  }
  const out = {};
  const entries = Object.entries(input);
  if (entries.length > maxEntries) {
    throw Object.assign(Error(`${label} 항목은 최대 ${maxEntries}개까지 입력할 수 있습니다.`), { status: 400 });
  }
  for (const [rawKey, rawVal] of entries) {
    const key = String(rawKey).trim();
    if (!key) continue;
    if (!singleLine(key) || key.length > 120) {
      throw Object.assign(Error(`${label} 키 이름이 유효하지 않습니다: ${key}`), { status: 400 });
    }
    if (typeof rawVal !== 'string' || !singleLine(rawVal) || rawVal.length > 4000) {
      throw Object.assign(Error(`${label} 값이 올바른 단일 줄 문자열이 아닙니다: ${key}`), { status: 400 });
    }
    out[key] = rawVal;
  }
  return out;
}

export function validateMcpServer(input) {
  if (!input || typeof input !== 'object' || Array.isArray(input)) {
    throw Object.assign(Error('MCP 서버 설정 객체가 필요합니다.'), { status: 400 });
  }
  const name = typeof input.name === 'string' ? input.name.trim() : '';
  if (!namePattern.test(name)) {
    throw Object.assign(Error('MCP 이름은 영문으로 시작하는 1~48자의 영문·숫자·_- 조합이어야 합니다.'), { status: 400 });
  }
  if (reservedMcpNames.has(name.toLowerCase())) {
    throw Object.assign(Error(`"${name}" 이름은 내장 도구 예약어입니다.`), { status: 400 });
  }
  const transport = input.transport === 'http' || input.transport === 'sse' || input.transport === 'stdio'
    ? input.transport
    : '';
  if (!transport) {
    throw Object.assign(Error('전송 방식(stdio, http, sse)을 선택하세요.'), { status: 400 });
  }
  const enabled = input.enabled === undefined ? true : Boolean(input.enabled);

  if (transport === 'stdio') {
    const command = typeof input.command === 'string' ? input.command.trim() : '';
    if (!command || !singleLine(command) || command.length > 500) {
      throw Object.assign(Error('실행 명령(command)을 단일 줄로 입력하세요.'), { status: 400 });
    }
    const rawArgs = input.args === undefined ? [] : input.args;
    if (!Array.isArray(rawArgs) || rawArgs.length > 40) {
      throw Object.assign(Error('인자(args)는 최대 40개의 문자열 배열이어야 합니다.'), { status: 400 });
    }
    const args = rawArgs.map(item => {
      if (typeof item !== 'string' || !singleLine(item) || item.length > 1000) {
        throw Object.assign(Error('인자(args) 각 항목은 단일 줄 문자열이어야 합니다.'), { status: 400 });
      }
      return item;
    });
    const env = cleanPairs(input.env, 30, '환경변수');
    return {
      name,
      transport,
      enabled,
      command,
      args,
      ...(Object.keys(env).length && { env }),
    };
  }

  const rawUrl = typeof input.url === 'string' ? input.url.trim() : '';
  let parsedUrl;
  try {
    parsedUrl = new URL(rawUrl);
  } catch {
    throw Object.assign(Error('유효한 http 또는 https URL을 입력하세요.'), { status: 400 });
  }
  if (!['http:', 'https:'].includes(parsedUrl.protocol)) {
    throw Object.assign(Error('MCP 원격 URL은 http 또는 https만 허용됩니다.'), { status: 400 });
  }
  const headers = cleanPairs(input.headers, 20, 'HTTP 헤더');
  return {
    name,
    transport,
    enabled,
    url: parsedUrl.toString(),
    ...(Object.keys(headers).length && { headers }),
  };
}

function maskMap(map) {
  if (!map || typeof map !== 'object') return { masked: undefined, secretKeys: [] };
  const masked = {};
  const secretKeys = [];
  for (const [key, value] of Object.entries(map)) {
    if (isSensitiveKey(key)) {
      masked[key] = maskValue;
      secretKeys.push(key);
    } else {
      masked[key] = value;
    }
  }
  return {
    masked: Object.keys(masked).length ? masked : undefined,
    secretKeys,
  };
}

export function sanitizeServerForClient(server) {
  const { masked: env, secretKeys: secretEnvKeys } = maskMap(server.env);
  const { masked: headers, secretKeys: secretHeaderKeys } = maskMap(server.headers);
  const out = {
    name: server.name,
    transport: server.transport,
    enabled: server.enabled !== false,
    ...(server.transport === 'stdio' ? { command: server.command, args: [...(server.args || [])] } : { url: server.url }),
    ...(env && { env }),
    ...(headers && { headers }),
    ...(secretEnvKeys.length && { secretEnvKeys }),
    ...(secretHeaderKeys.length && { secretHeaderKeys }),
  };
  return out;
}

function mergeMaskedMap(incoming, previous) {
  if (!incoming || typeof incoming !== 'object') return undefined;
  const merged = {};
  for (const [key, value] of Object.entries(incoming)) {
    if (value === maskValue && previous && typeof previous[key] === 'string') {
      merged[key] = previous[key];
    } else {
      merged[key] = value;
    }
  }
  return Object.keys(merged).length ? merged : undefined;
}

export function openMcpRegistry(dataDir) {
  mkdirSync(dataDir, { recursive: true });
  const filePath = join(dataDir, 'mcp-servers.json');
  let servers = [];

  try {
    const raw = JSON.parse(readFileSync(filePath, 'utf8'));
    const list = Array.isArray(raw?.servers) ? raw.servers : Array.isArray(raw) ? raw : [];
    const seen = new Set();
    for (const item of list) {
      try {
        const clean = validateMcpServer(item);
        if (seen.has(clean.name)) continue;
        seen.add(clean.name);
        servers.push(clean);
      } catch {}
    }
  } catch {}

  function save() {
    const tmpPath = `${filePath}.${process.pid}.${Date.now()}.tmp`;
    writeFileSync(tmpPath, JSON.stringify({ version: 1, servers }, null, 2), { mode: 0o600 });
    renameSync(tmpPath, filePath);
  }

  return {
    list: () => servers.map(item => structuredClone(item)),
    listForClient: () => servers.map(sanitizeServerForClient),
    enabledServers: () => servers.filter(item => item.enabled !== false).map(item => structuredClone(item)),
    enabledCount: () => servers.filter(item => item.enabled !== false).length,
    upsert(input) {
      const clean = validateMcpServer(input);
      const existing = servers.find(item => item.name === clean.name);
      if (existing) {
        if (clean.transport === 'stdio' && existing.transport === 'stdio' && clean.env) {
          const merged = mergeMaskedMap(clean.env, existing.env);
          if (merged) clean.env = merged;
          else delete clean.env;
        }
        if (clean.transport !== 'stdio' && existing.transport !== 'stdio' && clean.headers) {
          const merged = mergeMaskedMap(clean.headers, existing.headers);
          if (merged) clean.headers = merged;
          else delete clean.headers;
        }
        servers = servers.map(item => (item.name === clean.name ? clean : item));
      } else {
        servers = [...servers, clean];
      }
      save();
      return clean;
    },
    toggle(name, enabled) {
      const target = servers.find(item => item.name === name);
      if (!target) throw Object.assign(Error('MCP 서버를 찾을 수 없습니다.'), { status: 404 });
      target.enabled = Boolean(enabled);
      save();
      return structuredClone(target);
    },
    remove(name) {
      const before = servers.length;
      servers = servers.filter(item => item.name !== name);
      if (servers.length === before) throw Object.assign(Error('MCP 서버를 찾을 수 없습니다.'), { status: 404 });
      save();
      return true;
    },
    importMany(list) {
      let imported = 0;
      for (const item of list || []) {
        try {
          const clean = validateMcpServer(item);
          const idx = servers.findIndex(existing => existing.name === clean.name);
          if (idx >= 0) servers[idx] = clean;
          else servers.push(clean);
          imported += 1;
        } catch {}
      }
      if (imported > 0) save();
      return imported;
    },
  };
}

function normalizeJsonServer(name, entry, source) {
  if (!entry || typeof entry !== 'object' || entry.disabled === true || entry.enabled === false) return null;
  if (reservedMcpNames.has(String(name).toLowerCase())) return null;
  const candidate = { name: String(name), enabled: true };
  if (typeof entry.command === 'string' && entry.command.trim()) {
    candidate.transport = 'stdio';
    candidate.command = entry.command.trim();
    if (Array.isArray(entry.args)) candidate.args = entry.args.filter(arg => typeof arg === 'string');
    if (entry.env && typeof entry.env === 'object') candidate.env = entry.env;
  } else {
    const rawUrl = entry.url || entry.serverUrl || entry.httpUrl;
    if (typeof rawUrl !== 'string' || !rawUrl.trim()) return null;
    candidate.transport = entry.type === 'sse' || entry.transport === 'sse' ? 'sse' : 'http';
    candidate.url = rawUrl.trim();
    if (entry.headers && typeof entry.headers === 'object') candidate.headers = entry.headers;
  }
  try {
    return { ...validateMcpServer(candidate), source };
  } catch {
    return null;
  }
}

// 프로젝트 .mcp.json 본문(이미 읽은 바이트)에서 서버 목록을 만듭니다. 승인 해시와 실제로 붙는 내용이 같은 바이트에서 나오게 합니다.
export function parseProjectMcpText(text) {
  const parsed = JSON.parse(String(text));
  return Object.entries(parsed?.mcpServers || {}).map(([name, val]) => normalizeJsonServer(name, val, 'project')).filter(Boolean);
}

async function readJsonMcpFile(path, source) {
  try {
    const parsed = JSON.parse(await readFile(path, 'utf8'));
    const entries = Object.entries(parsed?.mcpServers || {});
    return entries.map(([name, val]) => normalizeJsonServer(name, val, source)).filter(Boolean);
  } catch {
    return [];
  }
}

function unquoteToml(token) {
  const s = token.trim();
  if ((s.startsWith('"') && s.endsWith('"')) || (s.startsWith("'") && s.endsWith("'"))) {
    return s.slice(1, -1);
  }
  return s;
}

function parseTomlStringArray(raw) {
  const inner = raw.trim().replace(/^\[|\]$/gu, '').trim();
  if (!inner) return [];
  const items = [];
  for (const m of inner.matchAll(/"([^"\\]*(?:\\.[^"\\]*)*)"|'([^'\\]*(?:\\.[^'\\]*)*)'/gu)) {
    items.push(m[1] !== undefined ? m[1].replace(/\\(.)/gu, '$1') : m[2]);
  }
  return items;
}

function parseTomlInlineTable(raw) {
  const inner = raw.trim().replace(/^\{|\}$/gu, '').trim();
  const map = {};
  if (!inner) return map;
  for (const m of inner.matchAll(/("[^"]+"|'[^']+'|[A-Za-z0-9_.-]+)\s*=\s*("([^"\\]*(?:\\.[^"\\]*)*)"|'([^'\\]*(?:\\.[^'\\]*)*)')/gu)) {
    const key = unquoteToml(m[1]);
    const val = m[3] !== undefined ? m[3].replace(/\\(.)/gu, '$1') : m[4];
    map[key] = val;
  }
  return map;
}

export function parseCodexTomlMcpServers(tomlText) {
  const blocks = new Map();
  let current = null;
  let currentSub = null;
  for (const rawLine of String(tomlText || '').split(/\r?\n/u)) {
    const line = rawLine.replace(/^\s*#.*$/u, '').trim();
    if (!line) continue;
    const sec = /^\[([^\]]+)\]$/u.exec(line);
    if (sec) {
      const header = sec[1].trim();
      const sub = /^mcp_servers\.([A-Za-z0-9_-]+)\.(env|http_headers)$/u.exec(header);
      if (sub) {
        current = sub[1];
        currentSub = sub[2];
        if (!blocks.has(current)) blocks.set(current, {});
        continue;
      }
      const rootSec = /^mcp_servers\.([A-Za-z0-9_-]+)$/u.exec(header);
      if (rootSec) {
        current = rootSec[1];
        currentSub = null;
        if (!blocks.has(current)) blocks.set(current, {});
        continue;
      }
      current = null;
      currentSub = null;
      continue;
    }
    if (!current) continue;
    const kv = /^("[^"]+"|'[^']+'|[A-Za-z0-9_.-]+)\s*=\s*(.+)$/u.exec(line);
    if (!kv) continue;
    const key = unquoteToml(kv[1]);
    const valRaw = kv[2].trim();
    const target = blocks.get(current);
    if (currentSub) {
      target[currentSub] ??= {};
      target[currentSub][key] = unquoteToml(valRaw);
    } else if (key === 'args' && valRaw.startsWith('[')) {
      target.args = parseTomlStringArray(valRaw);
    } else if ((key === 'env' || key === 'http_headers') && valRaw.startsWith('{')) {
      target[key] = parseTomlInlineTable(valRaw);
    } else if (key === 'enabled') {
      target.enabled = valRaw !== 'false';
    } else {
      target[key] = unquoteToml(valRaw);
    }
  }
  const results = [];
  for (const [name, entry] of blocks.entries()) {
    const mapped = normalizeJsonServer(name, {
      ...entry,
      ...(entry.http_headers && { headers: entry.http_headers }),
    }, 'codex');
    if (mapped) results.push(mapped);
  }
  return results;
}

function expandWorkspaceTemplate(value, cwd) {
  if (typeof value !== 'string' || !cwd) return value;
  return value.replace(/\$\{(?:workspace|cwd)\}/gu, cwd);
}

function expandPairs(map, cwd) {
  if (!map || typeof map !== 'object') return undefined;
  const out = {};
  for (const [key, val] of Object.entries(map)) {
    out[key] = expandWorkspaceTemplate(val, cwd);
  }
  return Object.keys(out).length ? out : undefined;
}

export function resolveMcpServersForWorkspace(servers = [], cwd = '') {
  if (!Array.isArray(servers) || !servers.length || !cwd) return servers;
  return servers.map(server => {
    if (!server || typeof server !== 'object') return server;
    if (server.transport === 'stdio') {
      const env = expandPairs(server.env, cwd);
      return {
        ...server,
        command: expandWorkspaceTemplate(server.command, cwd),
        args: Array.isArray(server.args) ? server.args.map(arg => expandWorkspaceTemplate(arg, cwd)) : [],
        ...(env ? { env } : {}),
      };
    }
    const headers = expandPairs(server.headers, cwd);
    return {
      ...server,
      url: expandWorkspaceTemplate(server.url, cwd),
      ...(headers ? { headers } : {}),
    };
  });
}

export async function readProjectMcpServers(cwd) {
  if (!cwd || typeof cwd !== 'string') return [];
  const filePath = join(cwd, '.mcp.json');
  if (!existsSync(filePath)) return [];
  return readJsonMcpFile(filePath, 'project');
}

export function mergeWorkspaceMcpServers(globalServers = [], projectServers = [], cwd = '') {
  const byName = new Map();
  for (const server of globalServers || []) {
    if (!server || server.enabled === false || !server.name) continue;
    byName.set(server.name, server);
  }
  for (const server of projectServers || []) {
    if (!server || server.enabled === false || !server.name || byName.has(server.name)) continue;
    byName.set(server.name, server);
  }
  return resolveMcpServersForWorkspace([...byName.values()], cwd);
}

export async function discoverLocalMcpServers({ homeDir = homedir(), cwd } = {}) {
  const sources = await Promise.all([
    readJsonMcpFile(join(homeDir, '.gemini/config/mcp_config.json'), 'antigravity'),
    readJsonMcpFile(join(homeDir, '.claude.json'), 'claude'),
    readFile(join(homeDir, '.codex/config.toml'), 'utf8').then(parseCodexTomlMcpServers, () => []),
    cwd ? readJsonMcpFile(join(cwd, '.mcp.json'), 'project') : Promise.resolve([]),
  ]);
  const byName = new Map();
  for (const list of sources) {
    for (const item of list) {
      if (!byName.has(item.name)) byName.set(item.name, item);
    }
  }
  return { servers: [...byName.values()] };
}

export function toClaudeMcpMap(servers = []) {
  const map = {};
  for (const server of servers) {
    if (!server || server.enabled === false) continue;
    if (server.transport === 'stdio') {
      map[server.name] = {
        type: 'stdio',
        command: server.command,
        args: [...(server.args || [])],
        ...(server.env && Object.keys(server.env).length && { env: { ...server.env } }),
      };
    } else {
      map[server.name] = {
        type: server.transport,
        url: server.url,
        ...(server.headers && Object.keys(server.headers).length && { headers: { ...server.headers } }),
      };
    }
  }
  return map;
}

const tomlTable = value => '{' + Object.entries(value).map(([k, v]) => `${JSON.stringify(k)}=${JSON.stringify(v)}`).join(',') + '}';

export function toCodexMcpArgs(servers = []) {
  const args = [];
  for (const server of servers) {
    if (!server || server.enabled === false) continue;
    const fields = [];
    if (server.transport === 'stdio') {
      fields.push(`command=${JSON.stringify(server.command)}`);
      fields.push(`args=${JSON.stringify(server.args || [])}`);
      if (server.env && Object.keys(server.env).length) fields.push(`env=${tomlTable(server.env)}`);
    } else {
      fields.push(`url=${JSON.stringify(server.url)}`);
      if (server.headers && Object.keys(server.headers).length) fields.push(`http_headers=${tomlTable(server.headers)}`);
    }
    fields.push('startup_timeout_sec=20', 'tool_timeout_sec=180');
    args.push('-c', `mcp_servers.${server.name}={${fields.join(',')}}`);
  }
  return args;
}

export function toAntigravityMcpList(servers = [], capabilities = {}) {
  const out = [];
  for (const server of servers) {
    if (!server || server.enabled === false) continue;
    if (server.transport === 'stdio') {
      out.push({
        name: server.name,
        command: server.command,
        args: [...(server.args || [])],
        env: Object.entries(server.env || {}).map(([name, value]) => ({ name, value })),
      });
    } else {
      if (capabilities?.[server.transport] === false) continue;
      out.push({
        type: server.transport,
        name: server.name,
        url: server.url,
        headers: Object.entries(server.headers || {}).map(([name, value]) => ({ name, value })),
      });
    }
  }
  return out;
}
