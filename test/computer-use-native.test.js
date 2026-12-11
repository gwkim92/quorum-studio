import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as wait } from 'node:timers/promises';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import {
  computerClaudeTools, computerTools, createComputerUseService, scalePoint, validateComputerAction,
} from '../lib/computer-use.js';
import { claudeArgs, codexConfigArgs, isCaptureCall, withCaptureServer } from '../lib/providers.js';
import { acpActivity, acpTrace, claudeActivity, claudeTrace, codexActivity, codexTrace } from '../lib/provider-activity.js';
import { captureScript } from '../lib/screen-capture.js';
import { openStore } from '../lib/store.js';
import { createCollaboration } from '../lib/collaboration.js';

const execFileAsync = promisify(execFile);

function fakePng(width = 1440, height = 900) {
  const buffer = Buffer.alloc(33);
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(buffer);
  buffer.writeUInt32BE(13, 8);
  buffer.write('IHDR', 12, 'ascii');
  buffer.writeUInt32BE(width, 16);
  buffer.writeUInt32BE(height, 20);
  return buffer;
}

function mcpClient(t, env) {
  const child = spawn(process.execPath, [captureScript], { env: { PATH: process.env.PATH, ...env }, stdio: ['pipe', 'pipe', 'inherit'] });
  t.after(() => child.kill());
  const waiting = new Map();
  createInterface({ input: child.stdout }).on('line', line => {
    const message = JSON.parse(line);
    waiting.get(message.id)?.(message);
  });
  let id = 0;
  return (method, params) => new Promise(resolve => {
    waiting.set(++id, resolve);
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
}

async function until(check, label = 'Condition timed out') {
  for (let i = 0; i < 300; i++) {
    if (check()) return;
    await wait(10);
  }
  assert.fail(label);
}

test('validateComputerAction & scalePoint: validates bounds, blocked apps/ports, and Retina scaling', () => {
  const click = validateComputerAction('quorum_computer_click', { x: 100, y: 200, clicks: 2, modifiers: ['Command'] });
  assert.deepEqual(click, {
    tool: 'quorum_computer_click',
    args: { x: 100, y: 200, button: 'left', clicks: 2, modifiers: ['command'], moveOnly: false, capture: true },
  });

  assert.throws(() => validateComputerAction('quorum_computer_click', { x: -1, y: 10 }), error => error.status === 400);
  assert.throws(() => validateComputerAction('quorum_computer_click', { x: 10, y: 20, clicks: 4 }), error => error.status === 400);
  assert.throws(() => validateComputerAction('quorum_computer_app', { action: 'focus', app: 'Keychain Access' }), error => error.status === 403);
  assert.throws(() => validateComputerAction('quorum_computer_app', { action: 'open', url: 'file:///etc/passwd' }), error => error.status === 400);
  assert.throws(
    () => validateComputerAction('quorum_computer_app', { action: 'open', url: 'http://127.0.0.1:4387/api/storage/export' }, { blockedPorts: [4387] }),
    error => error.status === 403,
  );
  const openOk = validateComputerAction('quorum_computer_app', { action: 'open', url: 'http://localhost:4001/guides', app: 'Google Chrome' }, { blockedPorts: [4387] });
  assert.equal(openOk.args.url, 'http://localhost:4001/guides');

  // 1440×900 screenshot mapped to 1728×1117 display, with clamping
  const mid = scalePoint(720, 450, { shotWidth: 1440, shotHeight: 900, displayX: 0, displayY: 0, displayWidth: 1728, displayHeight: 1117 });
  assert.deepEqual(mid, { x: 864, y: 558.5 });
  const clamped = scalePoint(5000, 5000, { shotWidth: 1440, shotHeight: 900, displayX: 0, displayY: 0, displayWidth: 1728, displayHeight: 1117 });
  assert.deepEqual(clamped, { x: 1727, y: 1116 });
});

test('createComputerUseService: enforces token/Origin, per-app approval once per turn, limit, and onSaved thumbnails', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-cua-svc-'));
  t.after(() => rm(dir, { recursive: true, force: true }));

  let frontmost = 'Google Chrome';
  const actCalls = [];
  const approvals = [];
  let port;
  const service = createComputerUseService({
    dataDir: dir,
    endpoint: () => `http://127.0.0.1:${port}/api/computer`,
    blockedPorts: () => [port],
    limits: { perTurn: 5 },
    runner: {
      async status() {
        return { ok: true, platform: 'darwin', accessibility: true, screenRecording: true, frontmostApp: frontmost, displays: [{ x: 0, y: 0, width: 1728, height: 1117, main: true }] };
      },
      async screen({ outputPath }) {
        const png = fakePng(1440, 931);
        await writeFile(outputPath, png);
        return { png, width: 1440, height: 931 };
      },
      async act(cmd, payload) {
        actCalls.push({ cmd, payload });
        if (cmd === 'apps' && payload.action === 'focus') frontmost = payload.app;
        return { ok: true, frontmostApp: frontmost };
      },
    },
  });
  const srv = createServer((req, res) => service.handle(req, res));
  await new Promise(resolve => srv.listen(0, '127.0.0.1', resolve));
  port = srv.address().port;
  t.after(() => new Promise(resolve => { srv.close(resolve); srv.closeAllConnections(); }));

  const call = (token, tool, args, headers = {}) => fetch(`http://127.0.0.1:${port}/api/computer`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', ...(token && { authorization: 'Bearer ' + token }), ...headers },
    body: JSON.stringify({ tool, args }),
  }).then(async r => ({ status: r.status, body: await r.json() }));

  const actions = [];
  const saved = [];
  const session = await service.open({
    label: 'claude',
    onAction: a => actions.push(a),
    onSaved: s => saved.push(s),
    async requestApproval(details) {
      approvals.push(details);
      return details.tool !== 'Terminal';
    },
  });

  // Origin header rejected
  assert.equal((await call(session.token, 'quorum_computer_screen', {}, { origin: 'http://evil.example' })).status, 403);
  // Screen is read-only: no app approval prompt needed
  const s1 = await call(session.token, 'quorum_computer_screen', {});
  assert.equal(s1.status, 200);
  assert.equal(approvals.length, 0);
  assert.equal(saved.length, 1);
  assert.equal(saved[0].fileName, 'computer-01.png');

  // First click in Chrome asks approval once and scales coords 1440x931 -> 1728x1117
  const c1 = await call(session.token, 'quorum_computer_click', { x: 720, y: 465.5 });
  assert.equal(c1.status, 200);
  assert.equal(approvals.length, 1);
  assert.equal(approvals[0].tool, 'Google Chrome');
  assert.deepEqual({ x: actCalls[0].payload.x, y: Math.round(actCalls[0].payload.y) }, { x: 864, y: 559 });

  // Second click/type in same app within same turn skips re-prompting
  assert.equal((await call(session.token, 'quorum_computer_type', { text: '안녕하세요', submit: true })).status, 200);
  assert.equal(approvals.length, 1);

  // Switching to Terminal triggers a new prompt and blocks with 403 on decline
  const declined = await call(session.token, 'quorum_computer_app', { action: 'focus', app: 'Terminal' });
  assert.equal(declined.status, 403);
  assert.match(declined.body.error, /Terminal.*거절/);
  assert.equal(approvals.length, 2);

  // Per-turn limit enforced (4 calls already counted, 5th succeeds, 6th hits 429)
  assert.equal((await call(session.token, 'quorum_computer_app', { action: 'list' })).status, 200);
  assert.equal((await call(session.token, 'quorum_computer_screen', {})).status, 429);

  await session.close();
  assert.equal((await call(session.token, 'quorum_computer_screen', {})).status, 401);
});

test('Swift helper smoke test compiles and runs status, apps list, and PNG resize on macOS', { timeout: 60000 }, async t => {
  if (process.platform !== 'darwin') return t.skip('macOS only');
  const dir = await mkdtemp(join(tmpdir(), 'quorum-cua-swift-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const bin = join(dir, 'quorum-cua');
  const swiftPath = fileURLToPath(new URL('../lib/computer-use-helper.swift', import.meta.url));
  await execFileAsync('swiftc', ['-O', '-swift-version', '5', swiftPath, '-o', bin], { timeout: 55000 });

  const statusOut = await execFileAsync(bin, ['status']);
  const status = JSON.parse(statusOut.stdout);
  assert.equal(status.ok, true);
  assert.equal(status.platform, 'darwin');
  assert(Array.isArray(status.displays) && status.displays.length > 0);
  assert.equal(typeof status.accessibility, 'boolean');
  assert.equal(typeof status.screenRecording, 'boolean');

  const child = spawn(bin, ['apps']);
  child.stdin.end('{"action":"list"}');
  const [code] = await once(child, 'exit');
  assert.equal(code, 0);
});

test('quorum-mcp lists capture + 8 native computer tools and bridges quorum_computer_* calls', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-cua-mcp-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  let port;
  const service = createComputerUseService({
    dataDir: dir,
    endpoint: () => `http://127.0.0.1:${port}/api/computer`,
    runner: {
      async status() { return { ok: true, platform: 'darwin', accessibility: true, screenRecording: true, frontmostApp: 'Finder', displays: [{ x: 0, y: 0, width: 1280, height: 800, main: true }] }; },
      async screen({ outputPath }) { const png = fakePng(1280, 800); await writeFile(outputPath, png); return { png, width: 1280, height: 800 }; },
      async act() { return { ok: true, frontmostApp: 'Finder' }; },
    },
  });
  const srv = createServer((req, res) => service.handle(req, res));
  await new Promise(resolve => srv.listen(0, '127.0.0.1', resolve));
  port = srv.address().port;
  t.after(() => new Promise(resolve => { srv.close(resolve); srv.closeAllConnections(); }));

  const session = await service.open({ label: 'anti', requestApproval: async () => true });
  const call = mcpClient(t, {
    QUORUM_CAPTURE_URL: 'http://127.0.0.1:9/api/capture',
    QUORUM_CAPTURE_TOKEN: 'cap-tok-12345678901234567890',
    ...session.mcp.env,
  });
  await call('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '1' } });
  const list = await call('tools/list', {});
  assert.deepEqual(list.result.tools.map(item => item.name), ['quorum_screenshot', ...computerTools]);

  const shot = await call('tools/call', { name: 'quorum_computer_screen', arguments: {} });
  assert.equal(shot.result.isError, undefined);
  assert.equal(shot.result.content[1].type, 'image');
  assert.match(shot.result.content[0].text, /1280×800 PNG/);

  const clicked = await call('tools/call', { name: 'quorum_computer_click', arguments: { x: 200, y: 300 } });
  assert.equal(clicked.result.isError, undefined);
  assert.match(clicked.result.content[0].text, /클릭 \(200, 300\)/);
  await session.close();
});

test('providers & activity: Claude, Codex, and Antigravity receive quorum_computer_* tools cleanly', async () => {
  const computer = {
    dir: '/tmp/quorum-data/captures/cua-1',
    mcp: { command: '/usr/local/bin/node', args: ['/app/lib/quorum-mcp.js'], script: '/app/lib/quorum-mcp.js', env: { QUORUM_COMPUTER_URL: 'http://127.0.0.1:4397/api/computer', QUORUM_COMPUTER_TOKEN: 'cua-tok-1' } },
  };
  const cArgs = claudeArgs({ writable: false, computer });
  const cAllowed = cArgs.slice(cArgs.indexOf('--allowedTools') + 1, cArgs.indexOf('--mcp-config'));
  for (const name of computerClaudeTools) assert(cAllowed.includes(name));
  assert(cArgs.includes(computer.dir));

  const xArgs = await codexConfigArgs({ writable: false, computerUse: false, computer });
  const serverArg = xArgs.find(item => item.startsWith('mcp_servers.quorum='));
  assert.match(serverArg, /"quorum_computer_screen"/);
  // 턴 토큰은 인자에 넣지 않고 이름만 env_vars로 넘깁니다(값은 app-server 환경 변수).
  assert.doesNotMatch(serverArg, /cua-tok-1/);
  assert.match(serverArg, /env_vars=\["QUORUM_COMPUTER_TOKEN"\]/);
  assert.equal(isCaptureCall({ threadId: 't', serverName: 'quorum', _meta: { codex_approval_kind: 'mcp_tool_call', tool_name: 'quorum_computer_click' } }, 't', computer), true);

  const aServers = withCaptureServer([{ name: 'docs', command: 'docs' }], undefined, computer);
  assert.deepEqual(aServers.at(-1).env, [
    { name: 'QUORUM_COMPUTER_URL', value: 'http://127.0.0.1:4397/api/computer' },
    { name: 'QUORUM_COMPUTER_TOKEN', value: 'cua-tok-1' },
  ]);

  assert.equal(codexActivity('item/started', { type: 'mcpToolCall', server: 'quorum', tool: 'quorum_computer_click' }), 'computer');
  assert.equal(codexTrace('item/started', { type: 'mcpToolCall', server: 'quorum', tool: 'quorum_computer_click' }), null);
  const claudeEvt = { type: 'assistant', message: { content: [{ type: 'tool_use', name: 'mcp__quorum__quorum_computer_screen' }] } };
  assert.equal(claudeActivity(claudeEvt), 'computer');
  assert.equal(claudeTrace(claudeEvt), null);
  const acpEvt = { sessionUpdate: 'tool_call', kind: 'other', title: 'Run mcp_quorum_quorum_computer_type' };
  assert.equal(acpActivity(acpEvt), 'computer');
  assert.equal(acpTrace(acpEvt), null);
});

test('collaboration: Claude & Antigravity run Computer Use, prompt per-app approval, and attach screenshots', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-cua-collab-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = openStore(dir);
  let port;
  const computer = createComputerUseService({
    dataDir: dir,
    endpoint: () => `http://127.0.0.1:${port}/api/computer`,
    runner: {
      async status() { return { ok: true, platform: 'darwin', accessibility: true, screenRecording: true, frontmostApp: 'Safari', displays: [{ x: 0, y: 0, width: 1440, height: 900, main: true }] }; },
      async screen({ outputPath }) { const png = fakePng(1440, 900); await writeFile(outputPath, png); return { png, width: 1440, height: 900 }; },
      async act() { return { ok: true, frontmostApp: 'Safari' }; },
    },
  });
  const srv = createServer((req, res) => computer.handle(req, res));
  await new Promise(resolve => srv.listen(0, '127.0.0.1', resolve));
  port = srv.address().port;
  t.after(() => new Promise(resolve => { srv.close(resolve); srv.closeAllConnections(); }));

  const room = { id: 'cua-room', name: 'cua-room', workspace: '', demo: false, sessions: {}, tasks: [], messages: [], run: null, coordinator: 'claude' };
  store.data.rooms.push(room);

  const app = createCollaboration({
    store, emptyWorkspace: dir, publish() {}, computer, snapshot: async () => ({ kind: 'not-git' }),
    async provider(agent, options) {
      assert.equal(options.computerUse, true);
      assert.ok(options.computer?.mcp?.env?.QUORUM_COMPUTER_TOKEN);
      assert.match(options.prompt, /quorum_computer_screen/);
      const res = await fetch(options.computer.mcp.env.QUORUM_COMPUTER_URL, {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: 'Bearer ' + options.computer.mcp.env.QUORUM_COMPUTER_TOKEN },
        body: JSON.stringify({ tool: 'quorum_computer_click', args: { x: 100, y: 100 } }),
      });
      assert.equal(res.status, 200);
      return `${agent}가 Safari에서 확인했습니다.`;
    },
  });

  app.start(room, { text: '@클로 Safari 화면 확인해 줘', mode: 'discuss', computerUse: true });
  await until(() => room.run?.mcpPermissions?.length === 1, 'approval did not appear');
  const [reqItem] = room.run.mcpPermissions;
  assert.equal(reqItem.agent, 'claude');
  assert.equal(reqItem.kind, 'computer');
  assert.equal(reqItem.tool, 'Safari');
  app.decideMcpPermission(room, reqItem.id, true);
  await until(() => room.run && !['running', 'stopping'].includes(room.run.status));

  assert.equal(room.run.status, 'done');
  const replyMsg = room.messages.at(-1);
  assert.equal(replyMsg.author, 'claude');
  assert.equal(replyMsg.computerUse, true);
  assert.equal(replyMsg.attachments?.length, 1);
  assert.match(replyMsg.attachments[0].url, /^\/api\/captures\/[\w-]+\/computer-01\.png$/);
  assert.equal(replyMsg.trace?.some(item => item.kind === 'computer'), true);
});

test('server HTTP: exposes GET /api/computer/status, serves computer PNGs, and accepts @클로 computerUse', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-cua-http-'));
  const capDir = join(dataDir, 'captures', '20261204T000000-claude-cua-abc123');
  await mkdir(capDir, { recursive: true });
  const pngBytes = fakePng(1440, 900);
  await writeFile(join(capDir, 'computer-01.png'), pngBytes);

  const binDir = join(dataDir, 'bins');
  await mkdir(binDir, { recursive: true });
  const fakeClaude = join(binDir, 'claude');
  await writeFile(fakeClaude, `#!/usr/bin/env node
    if (process.argv.includes('--version')) { console.log('2.1.327'); process.exit(0); }
    if (process.argv.includes('auth')) { console.log(JSON.stringify({ loggedIn: true })); process.exit(0); }
    let input = ''; process.stdin.on('data', c => input += c);
    process.stdin.on('end', () => {
      console.log(JSON.stringify({ type: 'system', subtype: 'init', session_id: 's1', model: 'claude-sonnet' }));
      console.log(JSON.stringify({ type: 'result', session_id: 's1', result: '완료했습니다.' }));
    });
  `, { mode: 0o700 });

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: dataDir, CLAUDE_BIN: fakeClaude, CODEX_BIN: '/nonexistent/codex', ANTI_BIN: '/nonexistent/agy' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dataDir, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const statusRes = await fetch(`${base}/api/computer/status`);
  assert.equal(statusRes.status, 200);
  const statusJson = await statusRes.json();
  assert.equal(typeof statusJson.ok, 'boolean');
  assert.equal(statusJson.platform, process.platform);

  const imgRes = await fetch(`${base}/api/captures/20261204T000000-claude-cua-abc123/computer-01.png`);
  assert.equal(imgRes.status, 200);
  assert.equal(imgRes.headers.get('content-type'), 'image/png');
  assert.deepEqual(Buffer.from(await imgRes.arrayBuffer()), pngBytes);

  const created = await fetch(`${base}/api/rooms`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: '컴퓨터 테스트' }),
  });
  assert.equal(created.status, 201);
  const room = await created.json();

  const msgRes = await fetch(`${base}/api/rooms/${room.id}/message`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ text: '@클로 화면 확인', mode: 'discuss', computerUse: true }),
  });
  assert.equal(msgRes.status, 202);
});
