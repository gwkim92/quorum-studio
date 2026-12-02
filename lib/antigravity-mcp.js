import { access, readFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';

const customizationFolders = ['.agents', '.agent', '_agents', '_agent'];
const exists = path => access(path).then(() => true, () => false);

async function projectFolders(cwd) {
  const folders = [];
  for (let folder = cwd; ; folder = dirname(folder)) {
    folders.unshift(folder);
    if (await exists(join(folder, '.git'))) return folders;
    if (folder === dirname(folder)) return [cwd];
  }
}

async function readConfiguredServers(path) {
  try {
    const parsed = JSON.parse(await readFile(path, 'utf8'));
    return Object.entries(parsed.mcpServers || {});
  } catch {
    return [];
  }
}

function pairs(value) {
  return Object.entries(value || {}).flatMap(([name, value]) => typeof value === 'string' ? [{ name, value }] : []);
}

function acpServer(name, server, capabilities) {
  if (!server || server.disabled === true || server.enabled === false) return null;
  if (typeof server.command === 'string' && server.command.trim()) {
    const args = Array.isArray(server.args) ? server.args.filter(arg => typeof arg === 'string') : [];
    return { name, command: server.command, args, env: pairs(server.env) };
  }
  const url = server.serverUrl || server.httpUrl || server.url;
  if (typeof url !== 'string' || !/^https?:\/\//iu.test(url)) return null;
  const type = server.type === 'sse' || server.transport === 'sse' ? 'sse' : 'http';
  if (capabilities?.[type] === false) return null;
  return { type, name, url, headers: pairs(server.headers) };
}

export async function antigravityMcpServers(cwd, capabilities = {}, userConfig = join(homedir(), '.gemini/config/mcp_config.json')) {
  const layers = [userConfig];
  for (const folder of await projectFolders(cwd)) {
    layers.push(...customizationFolders.toReversed().map(name => join(folder, name, 'mcp_config.json')));
  }
  const entries = new Map((await Promise.all(layers.map(readConfiguredServers))).flat());
  return [...entries].map(([name, value]) => acpServer(name, value, capabilities)).filter(Boolean);
}
