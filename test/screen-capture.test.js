import assert from 'node:assert/strict';
import test from 'node:test';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, readFile, readdir, rm, stat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as wait } from 'node:timers/promises';
import {
  allowedRequest, captureClaudeTool, captureInstruction, captureOptions, capturePage, captureScript, checkCaptureUrl,
  createCaptureService, findChrome, pngSize,
} from '../lib/screen-capture.js';
import { claudeArgs, codexConfigArgs, isCaptureCall, withCaptureServer } from '../lib/providers.js';
import { acpActivity, acpTrace, claudeActivity, claudeTrace, codexActivity, codexTrace } from '../lib/provider-activity.js';
import { openStore } from '../lib/store.js';
import { createCollaboration, stripResultLine } from '../lib/collaboration.js';

// 1×1 PNG 대신 머리만 맞춘 가짜 PNG(가로 640, 세로 480)입니다.
function fakePng(width = 640, height = 480) {
  const buffer = Buffer.alloc(33);
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(buffer);
  buffer.writeUInt32BE(13, 8);
  buffer.write('IHDR', 12, 'ascii');
  buffer.writeUInt32BE(width, 16);
  buffer.writeUInt32BE(height, 20);
  return buffer;
}

async function temp(t) {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-capture-test-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

async function captureHost(t, options = {}) {
  const dataDir = await temp(t);
  let port;
  const calls = [];
  const service = createCaptureService({
    dataDir, endpoint: () => `http://127.0.0.1:${port}/api/capture`,
    capture: options.capture || (async input => { calls.push(input); return { png: fakePng(input.width, input.height), width: input.width, height: input.height, finalUrl: input.url, blocked: [] }; }),
    blockedPorts: () => [port],
    ...options.service,
  });
  const server = createServer((req, res) => service.handle(req, res));
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  port = server.address().port;
  t.after(() => new Promise(resolve => { server.close(resolve); server.closeAllConnections(); }));
  const post = (token, input, headers = {}) => fetch(`http://127.0.0.1:${port}/api/capture`, {
    method: 'POST', headers: { 'content-type': 'application/json', ...(token && { authorization: 'Bearer ' + token }), ...headers },
    body: JSON.stringify(input),
  }).then(async response => ({ status: response.status, body: await response.json() }));
  return { service, post, calls, dataDir, port: () => port };
}

test('capture addresses accept only http(s) on localhost, 127.0.0.1 and [::1]', () => {
  for (const url of ['http://127.0.0.1:5173/', 'https://localhost/app?x=1', 'http://[::1]:8080/a', 'http://LOCALHOST:3000']) {
    assert.match(checkCaptureUrl(url), /^https?:\/\//u);
  }
  for (const url of [
    'https://example.com/', 'file:///etc/passwd', 'http://127.0.0.2/', 'http://localhost.example.com/', 'http://127.0.0.1@example.com/',
    'javascript:alert(1)', 'data:text/html,hi', 'ftp://127.0.0.1/', 'http://0.0.0.0/', 'http://192.168.0.10/', '', 42, 'not a url',
  ]) {
    assert.throws(() => checkCaptureUrl(url), error => error.status === 400, String(url));
  }
  assert.equal(allowedRequest('ws://localhost:5173/hmr'), true);
  assert.equal(allowedRequest('data:image/png;base64,AA=='), true);
  assert.equal(allowedRequest('https://fonts.example.com/a.woff2'), false);
  assert.equal(allowedRequest('http://192.0.2.1/x.png'), false);
  assert.equal(allowedRequest('wss://example.com/socket'), false);
});

test("captures refuse Quorum's own port for the page, in-page requests and redirects", () => {
  assert.throws(() => checkCaptureUrl('http://127.0.0.1:4387/', [4387]), error => error.status === 400 && /Quorum/u.test(error.message));
  assert.throws(() => checkCaptureUrl('http://localhost:4387/api/storage/export', [4387]), error => error.status === 400);
  assert.throws(() => checkCaptureUrl('http://[::1]:4387/', [4387]), error => error.status === 400);
  assert.throws(() => checkCaptureUrl('http://localhost/', [80]), error => error.status === 400);
  assert.equal(checkCaptureUrl('http://127.0.0.1:5173/', [4387]), 'http://127.0.0.1:5173/');
  assert.equal(allowedRequest('http://127.0.0.1:4387/api/rooms', [4387]), false);
  assert.equal(allowedRequest('ws://localhost:4387/', [4387]), false);
  assert.equal(allowedRequest('http://127.0.0.1:5173/app.js', [4387]), true);
});

test('capture size, wait and page options stay within the fixed limits', () => {
  assert.deepEqual(captureOptions({ url: 'http://127.0.0.1:3000/' }), { url: 'http://127.0.0.1:3000/', width: 1280, height: 800, fullPage: false, waitMs: 500 });
  assert.deepEqual(captureOptions({ url: 'http://localhost/', width: 320, height: 2000, fullPage: true, waitMs: 10000 }).height, 2000);
  for (const bad of [{ width: 319 }, { width: 2561 }, { height: 319 }, { height: 2001 }, { waitMs: -1 }, { waitMs: 10001 }, { width: 800.5 }, { width: '800' }, { fullPage: 'yes' }]) {
    assert.throws(() => captureOptions({ url: 'http://localhost/', ...bad }), error => error.status === 400, JSON.stringify(bad));
  }
  assert.throws(() => captureOptions(null), error => error.status === 400);
});

test('capture limit errors use the right particle for each field', () => {
  const message = input => { try { captureOptions({ url: 'http://localhost/', ...input }); } catch (error) { return error.message; } };
  assert.equal(message({ width: 3000 }), '너비(width)는 320~2560 사이 정수로 입력하세요.');
  assert.equal(message({ height: 100 }), '높이(height)는 320~2000 사이 정수로 입력하세요.');
  assert.equal(message({ waitMs: 20000 }), '대기 시간(waitMs)은 0~10000 사이 정수로 입력하세요.');
});

test('a turn token works only while the turn is open and saves the PNG under the data folder', async t => {
  const host = await captureHost(t);
  const seen = [];
  const session = await host.service.open({ label: 'codex', onCapture: url => seen.push(url) });
  assert(session.dir.startsWith(join(host.dataDir, 'captures')));
  assert.equal(session.mcp.env.QUORUM_CAPTURE_TOKEN, session.token);
  assert.equal(session.mcp.args[0], captureScript);
  const ok = await host.post(session.token, { url: 'http://127.0.0.1:5173/', width: 1024, height: 700 });
  assert.equal(ok.status, 200);
  assert.deepEqual([ok.body.width, ok.body.height], [1024, 700]);
  assert(ok.body.path.startsWith(session.dir));
  assert.deepEqual(pngSize(await readFile(ok.body.path)), { width: 1024, height: 700 });
  assert.deepEqual(seen, ['http://127.0.0.1:5173/']);
  assert.equal((await host.post('x'.repeat(43), { url: 'http://127.0.0.1:5173/' })).status, 401);
  assert.equal((await host.post(session.token, { url: 'http://127.0.0.1:5173/' }, { origin: 'http://127.0.0.1:4387' })).status, 403);
  assert.equal((await host.post(session.token, { url: 'https://example.com/' })).status, 400);
  const self = await host.post(session.token, { url: `http://127.0.0.1:${host.port()}/` });
  assert.equal(self.status, 400);
  assert.match(self.body.error, /Quorum 앱/u);
  await session.close();
  const expired = await host.post(session.token, { url: 'http://127.0.0.1:5173/' });
  assert.equal(expired.status, 401);
  assert.match(expired.body.error, /만료/u);
  assert.equal(host.calls.length, 1);
  assert.equal(host.service.active(), 0);
});

test('a turn can take at most 20 captures and an unused turn leaves no folder', async t => {
  const host = await captureHost(t);
  const session = await host.service.open({ label: 'claude' });
  for (let index = 0; index < 20; index++) {
    assert.equal((await host.post(session.token, { url: 'http://localhost:3000/' })).status, 200);
  }
  const over = await host.post(session.token, { url: 'http://localhost:3000/' });
  assert.equal(over.status, 429);
  assert.match(over.body.error, /20장/u);
  await session.close();
  assert.equal((await readdir(session.dir)).length, 20);
  const empty = await host.service.open({ label: 'anti' });
  await empty.close();
  await assert.rejects(stat(empty.dir));
});

test('closing a turn aborts a capture that is still running', async t => {
  let started;
  const host = await captureHost(t, { capture: (input, { signal }) => new Promise((resolve, reject) => {
    started();
    signal.addEventListener('abort', () => reject(signal.reason), { once: true });
  }) });
  const session = await host.service.open();
  const begun = new Promise(resolve => { started = resolve; });
  const pending = host.post(session.token, { url: 'http://localhost:3000/' });
  await begun;
  await session.close();
  const result = await pending;
  assert.equal(result.status, 410);
});

test('a missing Chrome gives a clear error naming QUORUM_CHROME_BIN', async () => {
  assert.equal(await findChrome('/nonexistent/chrome'), null);
  await assert.rejects(capturePage(captureOptions({ url: 'http://127.0.0.1:9/' }), { chromeBin: '/nonexistent/chrome' }),
    error => error.status === 503 && /QUORUM_CHROME_BIN/u.test(error.message));
});

test('headless Chrome captures the requested size and blocks requests and redirects that leave the local host', { timeout: 90000 }, async t => {
  const chrome = await findChrome();
  if (!chrome) return t.skip('Chrome이 없어 실제 캡처를 건너뜁니다.');
  const quorum = createServer((req, res) => res.end('quorum'));
  await new Promise(resolve => quorum.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => { quorum.close(resolve); quorum.closeAllConnections(); }));
  const quorumPort = quorum.address().port;
  const page = createServer((req, res) => {
    if (req.url === '/self') {
      res.writeHead(302, { location: `http://localhost:${quorumPort}/api/storage/export` });
      return res.end();
    }
    if (req.url === '/away') {
      res.writeHead(302, { location: 'http://example.invalid/landing' });
      return res.end();
    }
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    res.end('<!doctype html><title>t</title><body><h1>로컬</h1><img src="http://192.0.2.1/pixel.png">'
      + '<link rel="stylesheet" href="https://example.invalid/style.css"><div style="height:1500px"></div></body>');
  });
  await new Promise(resolve => page.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => { page.close(resolve); page.closeAllConnections(); }));
  const base = `http://127.0.0.1:${page.address().port}`;
  const shot = await capturePage(captureOptions({ url: base + '/', width: 900, height: 640, waitMs: 0 }), { chromeBin: chrome });
  assert.deepEqual(pngSize(shot.png), { width: 900, height: 640 });
  assert(shot.blocked.includes('http://192.0.2.1/pixel.png'), shot.blocked.join(','));
  assert(shot.blocked.includes('https://example.invalid/style.css'), shot.blocked.join(','));
  const full = await capturePage(captureOptions({ url: base + '/', width: 400, height: 320, fullPage: true, waitMs: 0 }), { chromeBin: chrome });
  assert.equal(pngSize(full.png).width, 400);
  assert(pngSize(full.png).height > 1500);
  await assert.rejects(capturePage(captureOptions({ url: base + '/away', waitMs: 0 }), { chromeBin: chrome }),
    error => error.status === 403 && error.message.includes('http://example.invalid/landing'));
  await assert.rejects(capturePage(captureOptions({ url: base + '/self', waitMs: 0 }), { chromeBin: chrome, blockedPorts: [quorumPort] }),
    error => error.status === 403 && error.message.includes(`localhost:${quorumPort}/api/storage/export`));
});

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

test('the quorum MCP process lists quorum_screenshot and returns the image with its saved path', async t => {
  const host = await captureHost(t);
  const session = await host.service.open({ label: 'codex' });
  const call = mcpClient(t, session.mcp.env);
  const init = await call('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '1' } });
  assert.equal(init.result.serverInfo.name, 'quorum');
  const list = await call('tools/list', {});
  assert.deepEqual(list.result.tools.map(tool => tool.name), ['quorum_screenshot']);
  assert.deepEqual(list.result.tools[0].inputSchema.required, ['url']);
  const shot = await call('tools/call', { name: 'quorum_screenshot', arguments: { url: 'http://127.0.0.1:4397/', width: 800, height: 600 } });
  const [text, image] = shot.result.content;
  assert.equal(image.type, 'image');
  assert.equal(image.mimeType, 'image/png');
  assert.deepEqual(pngSize(Buffer.from(image.data, 'base64')), { width: 800, height: 600 });
  assert.match(text.text, new RegExp('저장 경로: ' + session.dir.replace(/[.*+?^${}()|[\]\\]/gu, '\\$&')));
  const refused = await call('tools/call', { name: 'quorum_screenshot', arguments: { url: 'file:///etc/hosts' } });
  assert.equal(refused.result.isError, true);
  await session.close();
  const expired = await call('tools/call', { name: 'quorum_screenshot', arguments: { url: 'http://127.0.0.1:4397/' } });
  assert.equal(expired.result.isError, true);
  assert.match(expired.result.content[0].text, /만료/u);
  const outside = mcpClient(t, {});
  assert.equal((await outside('tools/call', { name: 'quorum_screenshot', arguments: { url: 'http://localhost/' } })).result.isError, true);
});

const capture = {
  dir: '/tmp/quorum-data/captures/turn-1',
  mcp: { command: '/usr/local/bin/node', args: ['/app/lib/quorum-mcp.js'], script: '/app/lib/quorum-mcp.js', env: { QUORUM_CAPTURE_URL: 'http://127.0.0.1:4397/api/capture', QUORUM_CAPTURE_TOKEN: 'token-1' } },
};

test('Claude gets the quorum MCP server and its tool in read-only and writing turns', () => {
  for (const writable of [false, true]) {
    const args = claudeArgs({ writable, allowTestShell: true, capture });
    const config = JSON.parse(args[args.indexOf('--mcp-config') + 1]);
    assert.deepEqual(config.mcpServers.quorum, { type: 'stdio', command: capture.mcp.command, args: capture.mcp.args, env: capture.mcp.env });
    const allowed = args.slice(args.indexOf('--allowedTools') + 1, args.indexOf('--mcp-config'));
    assert(allowed.includes(captureClaudeTool));
    assert.equal(allowed.some(item => item.startsWith('Bash(')), writable);
    assert.equal(args[args.indexOf(capture.dir) - 1], '--add-dir');
  }
  const plain = claudeArgs({ writable: false });
  assert(!plain.includes('--mcp-config') && !plain.includes('--allowedTools'));
});

test('Codex gets the quorum MCP server, approves only its own tool and can read the capture folder inside the sandbox', async () => {
  for (const writable of [false, true]) {
    const args = await codexConfigArgs({ writable, capture });
    const server = args[args.findIndex(item => item.startsWith('mcp_servers.quorum='))];
    assert.match(server, /command="\/usr\/local\/bin\/node"/u);
    // 턴 토큰은 인자에 넣지 않고 이름만 env_vars로 넘깁니다(값은 app-server 환경 변수).
    assert.doesNotMatch(server, /token-1/u);
    assert.match(server, /env_vars=\["QUORUM_CAPTURE_TOKEN"\]/u);
    assert.match(server, /default_tools_approval_mode="approve"/u);
    const filesystem = args.find(item => item.startsWith('permissions.hablyu_local.filesystem='));
    for (const path of [capture.dir, capture.mcp.script, '/System/Library/OpenSSL']) assert(filesystem.includes(JSON.stringify(path) + '="read"'), path);
    assert(filesystem.includes(`"."="${writable ? 'write' : 'read'}"`));
  }
  assert(!(await codexConfigArgs({ writable: false })).some(item => item.includes('quorum')));
  const meta = { codex_approval_kind: 'mcp_tool_call', tool_name: 'quorum_screenshot' };
  assert.equal(isCaptureCall({ threadId: 't', serverName: 'quorum', _meta: meta }, 't'), true);
  assert.equal(isCaptureCall({ threadId: 'other', serverName: 'quorum', _meta: meta }, 't'), false);
  assert.equal(isCaptureCall({ threadId: 't', serverName: 'github', _meta: meta }, 't'), false);
  assert.equal(isCaptureCall({ threadId: 't', serverName: 'quorum', _meta: { ...meta, tool_name: 'other' } }, 't'), false);
});

test('Antigravity sessions get the quorum MCP server in place of a same-named user entry', () => {
  const servers = withCaptureServer([{ name: 'quorum', command: 'user' }, { name: 'docs', command: 'docs' }], capture);
  assert.deepEqual(servers.map(item => item.name), ['docs', 'quorum']);
  assert.deepEqual(servers.at(-1), { name: 'quorum', command: capture.mcp.command, args: capture.mcp.args, env: [
    { name: 'QUORUM_CAPTURE_URL', value: capture.mcp.env.QUORUM_CAPTURE_URL }, { name: 'QUORUM_CAPTURE_TOKEN', value: 'token-1' },
  ] });
  assert.deepEqual(withCaptureServer([{ name: 'docs' }], undefined), [{ name: 'docs' }]);
});

test('capture tool calls show as screen capture activity and leave the URL trace to the server', () => {
  const item = { type: 'mcpToolCall', server: 'quorum', tool: 'quorum_screenshot', arguments: { url: 'http://localhost/' } };
  assert.equal(codexActivity('item/started', item), 'capture');
  assert.equal(codexTrace('item/started', item), null);
  assert.equal(codexTrace('item/started', { ...item, server: 'docs' }).label, 'MCP 도구');
  const claude = { type: 'assistant', message: { content: [{ type: 'tool_use', name: 'mcp__quorum__quorum_screenshot', input: { url: 'http://localhost/' } }] } };
  assert.equal(claudeActivity(claude), 'capture');
  assert.equal(claudeTrace(claude), null);
  const acp = { sessionUpdate: 'tool_call', kind: 'other', title: 'Run mcp_quorum_quorum_screenshot' };
  assert.equal(acpActivity(acp), 'capture');
  assert.equal(acpTrace(acp), null);
});

test('each real turn opens its own capture token, tells the agent to use it and records captured URLs', async t => {
  const directory = await temp(t);
  const store = openStore(directory);
  const room = { id: 'capture-room', name: 'c', workspace: '', demo: false, sessions: {}, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  const opened = [];
  const captures = {
    async open({ label, onCapture }) {
      const session = { label, onCapture, closed: false, dir: '/data/captures/' + label, mcp: { command: 'node', args: ['q.js'], env: { QUORUM_CAPTURE_TOKEN: 'tok-' + opened.length } } };
      opened.push(session);
      return { dir: session.dir, mcp: session.mcp, async close() { session.closed = true; } };
    },
  };
  const calls = [];
  const app = createCollaboration({ store, emptyWorkspace: directory, publish() {}, captures, async provider(agent, options) {
    calls.push(options);
    assert.equal(opened.at(-1).closed, false);
    opened.at(-1).onCapture('http://127.0.0.1:5173/');
    return '화면을 확인했습니다.\nHABLYU_RESULT done';
  } });
  app.start(room, { text: '@코덱 화면 봐 줘', mode: 'discuss' });
  for (let index = 0; index < 100 && room.run?.status !== 'done'; index++) await wait(20);
  assert.equal(room.run.status, 'done');
  assert.equal(opened.length, 1);
  assert(opened.every(session => session.closed));
  assert.equal(calls[0].capture.mcp.env.QUORUM_CAPTURE_TOKEN, 'tok-0');
  assert(calls[0].prompt.includes(captureInstruction));
  const reply = room.messages.at(-1);
  assert.equal(reply.text, '화면을 확인했습니다.');
  assert.deepEqual(reply.trace.map(item => [item.kind, item.label, item.detail]), [['capture', '화면 캡처', 'http://127.0.0.1:5173/']]);
  const demoRoom = { ...structuredClone(room), id: 'demo-room', demo: true, messages: [], run: null };
  store.data.rooms.push(demoRoom);
  app.start(demoRoom, { text: '안녕', mode: 'discuss' });
  for (let index = 0; index < 100 && demoRoom.run?.status !== 'done'; index++) await wait(20);
  assert.equal(opened.length, 1);
});

test('read-only replies drop a trailing result tag line but keep the rest of the message', () => {
  assert.equal(stripResultLine('확인했습니다.\nHABLYU_RESULT done'), '확인했습니다.');
  assert.equal(stripResultLine('확인했습니다.\n\n**HABLYU_RESULT blocked**\n'), '확인했습니다.');
  assert.equal(stripResultLine('본문\nHABLYU_RESULT done\n추가 설명'), '본문\nHABLYU_RESULT done\n추가 설명');
  assert.equal(stripResultLine('`HABLYU_RESULT` 표시는 쓰기 턴에서만 씁니다.'), '`HABLYU_RESULT` 표시는 쓰기 턴에서만 씁니다.');
  assert.equal(stripResultLine('태그 없음'), '태그 없음');
});
