import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import {
  discoverLocalMcpServers, maskValue, openMcpRegistry, sanitizeServerForClient,
  toAntigravityMcpList, toClaudeMcpMap, toCodexMcpArgs, validateMcpServer,
} from '../lib/mcp-registry.js';
import { accountEnv, claudeArgs, codexConfigArgs, enrichUnityMcpServers, isUnityProjectDir } from '../lib/providers.js';
import { createCollaboration } from '../lib/collaboration.js';

test('validateMcpServer validates names, reserved names, and stdio/http transports', () => {
  assert.throws(() => validateMcpServer({ name: 'quorum', transport: 'stdio', command: 'npx' }), /예약어/);
  assert.throws(() => validateMcpServer({ name: 'cua_repl', transport: 'stdio', command: 'npx' }), /예약어/);
  assert.throws(() => validateMcpServer({ name: '1bad', transport: 'stdio', command: 'npx' }), /이름/);
  assert.throws(() => validateMcpServer({ name: 'web', transport: 'http', url: 'ftp://example.com' }), /http 또는 https/);

  const stdio = validateMcpServer({ name: 'context7', transport: 'stdio', command: 'npx', args: ['-y', '@upstash/context7-mcp'], env: { API_KEY: 'secret-val' } });
  assert.equal(stdio.enabled, true);
  assert.deepEqual(stdio.args, ['-y', '@upstash/context7-mcp']);

  const remote = validateMcpServer({ name: 'docs', transport: 'http', url: 'https://mcp.example.com/v1', headers: { Authorization: 'Bearer xyz' } });
  assert.equal(remote.url, 'https://mcp.example.com/v1');
});

test('openMcpRegistry persists with 0600, masks secrets for client, and preserves unchanged secret on edit', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-mcp-reg-'));
  t.after(() => rm(dir, { recursive: true, force: true }));

  const reg = openMcpRegistry(dir);
  reg.upsert({ name: 'context7', transport: 'stdio', command: 'npx', args: ['-y', 'c7'], env: { CONTEXT7_API_KEY: 'real-secret-999', MODE: 'fast' } });

  const mode = (await stat(join(dir, 'mcp-servers.json'))).mode & 0o777;
  assert.equal(mode, 0o600);

  const clientList = reg.listForClient();
  assert.equal(clientList.length, 1);
  assert.equal(clientList[0].env.CONTEXT7_API_KEY, maskValue);
  assert.equal(clientList[0].env.MODE, 'fast');
  assert.deepEqual(clientList[0].secretEnvKeys, ['CONTEXT7_API_KEY']);

  // Submitting masked value keeps original stored secret intact
  reg.upsert({ name: 'context7', transport: 'stdio', command: 'npx', args: ['-y', 'c7', '--v2'], env: { CONTEXT7_API_KEY: maskValue, MODE: 'safe' } });
  assert.equal(reg.enabledServers()[0].env.CONTEXT7_API_KEY, 'real-secret-999');

  reg.toggle('context7', false);
  assert.equal(reg.enabledCount(), 0);
  reg.toggle('context7', true);
  assert.equal(reg.enabledCount(), 1);
  reg.remove('context7');
  assert.equal(reg.list().length, 0);
});

test('discoverLocalMcpServers parses Antigravity JSON, Claude JSON, and Codex TOML while skipping reserved names', async t => {
  const home = await mkdtemp(join(tmpdir(), 'quorum-mcp-home-'));
  t.after(() => rm(home, { recursive: true, force: true }));

  await mkdir(join(home, '.gemini/config'), { recursive: true });
  await mkdir(join(home, '.codex'), { recursive: true });
  await writeFile(join(home, '.gemini/config/mcp_config.json'), JSON.stringify({
    mcpServers: {
      quorum: { command: 'bad' },
      context7: { command: 'npx', args: ['-y', '@upstash/context7-mcp'] },
    },
  }));
  await writeFile(join(home, '.claude.json'), JSON.stringify({
    mcpServers: {
      figma: { url: 'https://mcp.figma.com/mcp', headers: { Authorization: 'Bearer tok' } },
    },
  }));
  await writeFile(join(home, '.codex/config.toml'), `
[mcp_servers.cua_repl]
command = "/bin/false"

[mcp_servers.playwright]
command = "npx"
args = ["-y", "@playwright/mcp"]
`);

  const { servers } = await discoverLocalMcpServers({ homeDir: home });
  assert.deepEqual(servers.map(s => [s.name, s.source]).sort(), [
    ['context7', 'antigravity'],
    ['figma', 'claude'],
    ['playwright', 'codex'],
  ]);
  assert.equal(sanitizeServerForClient(servers.find(s => s.name === 'figma')).headers.Authorization, maskValue);
});

test('toClaudeMcpMap, toCodexMcpArgs, toAntigravityMcpList and collaboration share MCPs uniformly across 3 providers', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-mcp-collab-'));
  t.after(() => rm(work, { recursive: true, force: true }));

  const shared = [
    { name: 'context7', transport: 'stdio', enabled: true, command: 'npx', args: ['-y', 'c7'], env: { API_KEY: 'abc' } },
    { name: 'figma', transport: 'http', enabled: true, url: 'https://mcp.figma.com/mcp', headers: { Authorization: 'Bearer 1' } },
  ];

  const cArgs = claudeArgs({ writable: false, sharedMcps: shared });
  const mcpIdx = cArgs.indexOf('--mcp-config');
  assert.notEqual(mcpIdx, -1);
  const cJson = JSON.parse(cArgs[mcpIdx + 1]);
  assert.equal(cJson.mcpServers.context7.command, 'npx');
  assert.equal(cJson.mcpServers.figma.url, 'https://mcp.figma.com/mcp');

  const xArgs = await codexConfigArgs({ writable: false, sharedMcps: shared });
  assert.ok(xArgs.some(a => a.includes('mcp_servers.context7={')));
  assert.ok(xArgs.some(a => a.includes('mcp_servers.figma={')));

  const agList = toAntigravityMcpList(shared, { http: true });
  assert.equal(agList.length, 2);
  assert.deepEqual(agList[0].env, [{ name: 'API_KEY', value: 'abc' }]);
  assert.equal(toAntigravityMcpList(shared, { http: false }).length, 1);
  assert.ok(toClaudeMcpMap(shared).context7);
  assert.ok(toCodexMcpArgs(shared).length >= 2);

  const regDir = await mkdtemp(join(tmpdir(), 'quorum-mcp-reg2-'));
  t.after(() => rm(regDir, { recursive: true, force: true }));
  const mcpRegistry = openMcpRegistry(regDir);
  mcpRegistry.upsert({ name: 'context7', transport: 'stdio', command: 'npx', args: ['-y', 'c7'] });

  const room = { id: 'r1', name: 'Test', workspace: work, demo: false, notes: '', sessions: {}, tasks: [], messages: [], history: [], models: {}, contexts: {} };
  const store = { data: { rooms: [room] }, save() {} };
  let seenOpts;
  const collab = createCollaboration({
    store,
    emptyWorkspace: `${work}-empty`,
    publish() {},
    publishDelta() {},
    snapshot: async () => ({ kind: 'not-git' }),
    mcpRegistry,
    provider: async (_id, opts) => {
      seenOpts = opts;
      return 'ok';
    },
  });
  collab.start(room, { text: '@코덱 확인', mode: 'discuss' });
  const end = Date.now() + 5000;
  while (Date.now() < end && !['done', 'partial', 'error'].includes(room.run?.status)) {
    await new Promise(r => setTimeout(r, 20));
  }
  assert.equal(room.run?.status, 'done');
  assert.equal(seenOpts.sharedMcps.length, 1);
  assert.equal(seenOpts.sharedMcps[0].name, 'context7');
  assert.match(seenOpts.prompt, /Quorum 공용 MCP 서버\(context7\)/);
});

test('MCP UI preserves strict CSP and server serves /mcp-ui.js', async () => {
  const [html, mcpUi, serverJs] = await Promise.all([
    readFile(new URL('../public/index.html', import.meta.url), 'utf8'),
    readFile(new URL('../public/mcp-ui.js', import.meta.url), 'utf8'),
    readFile(new URL('../server.js', import.meta.url), 'utf8'),
  ]);
  for (const id of ['open-mcp', 'mcp-sidebar-badge', 'mcp-dialog', 'mcp-server-list', 'mcp-server-form', 'mcp-discover-btn']) {
    assert.ok(html.includes(`id="${id}"`), `index.html missing #${id}`);
  }
  assert.ok(serverJs.includes("'/mcp-ui.js'"), 'server.js must serve /mcp-ui.js');
  assert.doesNotMatch(mcpUi, /innerHTML\s*=/, 'mcp-ui.js must not use innerHTML under strict CSP');
});

test('providers expose ~/.unity/bin PATH, Claude mcp__* allowlist, Codex binary read allowlist, and UNITY_PROJECT_PATH', async t => {
  assert.match(accountEnv().PATH || '', /\.unity(?:\/|\\)bin/u);

  const shared = [
    { name: 'unity', transport: 'stdio', enabled: true, command: process.execPath, args: ['mcp', '--cli-tools'] },
  ];
  const cArgs = claudeArgs({ writable: false, sharedMcps: shared });
  const allowedIdx = cArgs.indexOf('--allowedTools');
  assert.notEqual(allowedIdx, -1);
  assert.ok(cArgs.slice(allowedIdx + 1).includes('mcp__unity__*'));

  const xArgs = await codexConfigArgs({ writable: false, sharedMcps: shared });
  const fsArg = xArgs.find(arg => arg.startsWith('permissions.hablyu_local.filesystem='));
  assert.ok(fsArg && fsArg.includes(process.execPath), 'codex sandbox filesystem must allow reading absolute stdio MCP binary');

  const unityDir = await mkdtemp(join(tmpdir(), 'quorum-unity-proj-'));
  const nonUnityDir = await mkdtemp(join(tmpdir(), 'quorum-plain-proj-'));
  t.after(async () => {
    await rm(unityDir, { recursive: true, force: true });
    await rm(nonUnityDir, { recursive: true, force: true });
  });
  await mkdir(join(unityDir, 'Assets'), { recursive: true });
  await mkdir(join(unityDir, 'ProjectSettings'), { recursive: true });
  await writeFile(join(unityDir, 'ProjectSettings', 'ProjectVersion.txt'), 'm_EditorVersion: 6000.3.10f1\n');

  assert.equal(isUnityProjectDir(unityDir), true);
  assert.equal(isUnityProjectDir(nonUnityDir), false);

  const enriched = enrichUnityMcpServers(shared, unityDir);
  assert.equal(enriched[0].env?.UNITY_PROJECT_PATH, unityDir);
  assert.equal(enrichUnityMcpServers(shared, nonUnityDir)[0].env, undefined);

  const pinned = [{ name: 'unity', transport: 'stdio', enabled: true, command: process.execPath, args: ['mcp', '--project-path', '/custom'] }];
  assert.equal(enrichUnityMcpServers(pinned, unityDir)[0].env, undefined);
});
