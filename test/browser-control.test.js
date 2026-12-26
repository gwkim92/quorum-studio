import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawn } from 'node:child_process';
import test from 'node:test';
import { browserInstruction, browserTools, createBrowserService, headedBrowserInstruction, validateBrowserAction } from '../lib/browser-control.js';
import { captureScript, chromeArgs, findChrome } from '../lib/screen-capture.js';

test('validateBrowserAction restricts targets to localhost and checks coordinates/selectors', () => {
  assert.throws(() => validateBrowserAction('quorum_browser_open', { url: 'https://example.com/' }), /로컬 주소/);
  assert.throws(() => validateBrowserAction('quorum_browser_open', { url: 'http://127.0.0.1:4387/' }, { blockedPorts: [4387] }), /Quorum 앱 화면/);
  assert.throws(() => validateBrowserAction('quorum_browser_click', {}), /selector 또는 좌표/);
  assert.throws(() => validateBrowserAction('quorum_browser_eval', { expression: '' }), /JavaScript/);

  const valid = validateBrowserAction('quorum_browser_open', { url: 'http://127.0.0.1:5173/app' }, { blockedPorts: [4387] });
  assert.equal(valid.args.url, 'http://127.0.0.1:5173/app');
  assert.equal(valid.args.width, 1280);
});

test('createBrowserService drives interactive localhost Chrome session, blocks external origins, and captures console errors', async t => {
  const chrome = await findChrome();
  if (!chrome) return t.skip('Chrome binary not available');

  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-brw-test-'));
  const targetSrv = createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    res.end(`<!doctype html><html><title>Test App</title><body>
      <h1 id="title">Initial</h1>
      <input id="name-input" type="text" />
      <button id="go-btn" onclick="document.getElementById('title').textContent = 'Hi ' + document.getElementById('name-input').value; console.error('clicked-error');">Submit</button>
      <img src="https://external.example.invalid/pixel.png" />
    </body></html>`);
  });
  targetSrv.listen(0, '127.0.0.1');
  await once(targetSrv, 'listening');
  const targetPort = targetSrv.address().port;

  let apiPort = 0;
  const service = createBrowserService({
    dataDir,
    endpoint: () => `http://127.0.0.1:${apiPort}/api/browser`,
    blockedPorts: () => [apiPort],
  });
  const apiSrv = createServer((req, res) => service.handle(req, res));
  apiSrv.listen(0, '127.0.0.1');
  await once(apiSrv, 'listening');
  apiPort = apiSrv.address().port;

  let session;
  t.after(async () => {
    await session?.close().catch(() => {});
    apiSrv.closeAllConnections?.();
    targetSrv.closeAllConnections?.();
    apiSrv.close();
    targetSrv.close();
    await rm(dataDir, { recursive: true, force: true });
  });

  const saved = [];
  const actions = [];
  session = await service.open({
    label: 'test',
    onAction: a => actions.push(a),
    onSaved: s => saved.push(s),
  });

  const post = async (tool, args = {}) => {
    const res = await fetch(`http://127.0.0.1:${apiPort}/api/browser`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${session.token}` },
      body: JSON.stringify({ tool, args }),
    });
    return { status: res.status, body: await res.json() };
  };

  assert.equal((await post('quorum_browser_inspect')).status, 400);

  const opened = await post('quorum_browser_open', { url: `http://127.0.0.1:${targetPort}/`, waitMs: 150 });
  assert.equal(opened.status, 200, JSON.stringify(opened.body));
  assert.equal(opened.body.title, 'Test App');
  assert.ok(opened.body.data.length > 100);

  const typed = await post('quorum_browser_type', { selector: '#name-input', text: 'Quorum', waitMs: 50, capture: false });
  assert.equal(typed.status, 200);

  const clicked = await post('quorum_browser_click', { selector: '#go-btn', waitMs: 100 });
  assert.equal(clicked.status, 200);
  assert.ok(clicked.body.consoleErrors.some(line => line.includes('clicked-error')));

  const evalRes = await post('quorum_browser_eval', { expression: "document.getElementById('title').textContent" });
  assert.equal(evalRes.status, 200);
  assert.match(evalRes.body.text, /Hi Quorum/);

  const inspectRes = await post('quorum_browser_inspect', { capture: false });
  assert.equal(inspectRes.status, 200);
  assert.match(inspectRes.body.text, /Hi Quorum/);
  assert.ok(saved.length >= 2);
  assert.ok(saved.every(item => /^browser-\d+\.png$/u.test(item.fileName)));

  await session.close();
  assert.equal(service.active(), 0);
});

test('quorum-mcp lists 5 quorum_browser_* tools when browser env vars are configured', async t => {
  const child = spawn(process.execPath, [captureScript], {
    env: { ...process.env, QUORUM_BROWSER_URL: 'http://127.0.0.1:9999/api/browser', QUORUM_BROWSER_TOKEN: 'tok-12345678901234567890' },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  t.after(() => child.kill('SIGKILL'));

  const pending = new Map();
  let buf = '';
  child.stdout.on('data', chunk => {
    buf += chunk.toString();
    for (let nl = buf.indexOf('\n'); nl >= 0; nl = buf.indexOf('\n')) {
      const msg = JSON.parse(buf.slice(0, nl));
      buf = buf.slice(nl + 1);
      pending.get(msg.id)?.(msg);
    }
  });
  let seq = 1;
  const rpc = (method, params) => new Promise(resolve => {
    const id = seq++;
    pending.set(id, resolve);
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });

  await rpc('initialize', { protocolVersion: '2025-06-18' });
  const list = await rpc('tools/list', {});
  assert.deepEqual(list.result.tools.map(item => item.name), [...browserTools]);
});

test('browserInstruction directs GitHub/CI lookups to gh CLI and multi-account auth check', () => {
  assert.match(browserInstruction, /gh CLI/);
  assert.match(browserInstruction, /gh auth status/);
  assert.match(browserInstruction, /GH_TOKEN=/);
  assert.match(browserInstruction, /절대 출력하지 마세요/);
  assert.match(headedBrowserInstruction, /에이전트 전용 Chrome 창/);
  assert.match(headedBrowserInstruction, /독립 가상 커서/);
});

test('chromeArgs omits --headless=new and sets window geometry when headed is true', () => {
  const headless = chromeArgs('/tmp/p1');
  assert.ok(headless.includes('--headless=new'));
  assert.ok(headless.includes('--hide-scrollbars'));

  const headed = chromeArgs('/tmp/p2', { headed: true, allowExternal: true });
  assert.equal(headed.includes('--headless=new'), false);
  assert.equal(headed.includes('--hide-scrollbars'), false);
  assert.ok(headed.includes('--window-size=1280,860'));
  assert.ok(headed.includes('--new-window'));
  assert.ok(headed.includes('--disable-infobars'));
});

// 강제로 끝낸 Chrome이 앱 복제본을 임시 폴더에 남기지 않아야 합니다. 두 서버가 같은 목록을 씁니다.
test('every private Chrome starts without a clone of the app that only a normal exit removes', async () => {
  const features = args => args.filter(arg => arg.startsWith('--disable-features='));
  const [list, ...rest] = features(chromeArgs('/tmp/p1'));
  assert.deepEqual(rest, []);
  assert.ok(list.split('=')[1].split(',').includes('MacAppCodeSignClone'));
  assert.deepEqual(features(chromeArgs('/tmp/p2', { headed: true, allowExternal: true })), [list]);

  const rust = await readFile(new URL('../crates/quorum-native/src/browser/cdp.rs', import.meta.url), 'utf8');
  assert.deepEqual(rust.match(/--disable-features=[^"]*/g), [list]);
});

// 키체인을 찾지 못한 macOS는 사용자의 화면에 창을 띄웁니다. 지울 프로필에는 지킬 비밀이 없습니다.
test('a Chrome whose profile is deleted never asks for the keychain of the user', async () => {
  for (const options of [undefined, { allowExternal: true }, { headed: true, allowExternal: true }]) {
    assert.ok(chromeArgs('/tmp/p1', options).includes('--use-mock-keychain'));
  }
  assert.equal(chromeArgs('/tmp/p2', { headed: true, allowExternal: true, keepsProfile: true }).includes('--use-mock-keychain'), false, 'a kept profile could no longer read its saved logins');
});

test('createBrowserService keeps headed room browser alive across turns and closes cleanly via closeRoom', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-headed-pool-'));
  const fakeChrome = join(dir, 'fake-chrome');
  const launchedLog = join(dir, 'launches.log');
  await writeFile(fakeChrome, `#!/usr/bin/env node
import { appendFileSync, createReadStream, createWriteStream } from 'node:fs';
appendFileSync(${JSON.stringify(launchedLog)}, JSON.stringify(process.argv.slice(2)) + '\\n');
const pipeIn = createReadStream(null, { fd: 3 });
const pipeOut = createWriteStream(null, { fd: 4 });
let buf = Buffer.alloc(0);
const send = msg => pipeOut.write(Buffer.concat([Buffer.from(JSON.stringify(msg)), Buffer.from([0])]));
const pngB64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
pipeIn.on('data', chunk => {
  buf = Buffer.concat([buf, chunk]);
  for (let end = buf.indexOf(0); end >= 0; end = buf.indexOf(0)) {
    const raw = buf.subarray(0, end).toString('utf8');
    buf = buf.subarray(end + 1);
    const msg = JSON.parse(raw);
    const res = msg.method === 'Target.getTargets' ? { targetInfos: [{ targetId: 'tab-1', type: 'page' }] }
      : msg.method === 'Target.attachToTarget' ? { sessionId: 'sess-1' }
      : msg.method === 'Page.getFrameTree' ? { frameTree: { frame: { id: 'f1' } } }
      : msg.method === 'Page.captureScreenshot' ? { data: pngB64 }
      : msg.method === 'Runtime.evaluate' && String(msg.params?.expression || '').includes('scrollIntoView') ? { result: { value: { x: 42, y: 84 } } }
      : msg.method === 'Runtime.evaluate' ? { result: { value: { title: 'Headed', url: 'http://127.0.0.1:4001/', text: 'ok', interactive: [] } } }
      : msg.method === 'Page.getNavigationHistory' ? { currentIndex: 0, entries: [{ url: 'http://127.0.0.1:4001/' }] }
      : {};
    send({ id: msg.id, result: res, ...(msg.sessionId && { sessionId: msg.sessionId }) });
    if (msg.method === 'Page.navigate') {
      send({ method: 'Page.loadEventFired', params: {}, sessionId: msg.sessionId });
    }
    if (msg.method === 'Browser.close') process.exit(0);
  }
});
setInterval(() => {}, 1000);
`, { mode: 0o700 });

  let apiPort = 0;
  const service = createBrowserService({
    dataDir: dir,
    endpoint: () => `http://127.0.0.1:${apiPort}/api/browser`,
    blockedPorts: () => [apiPort],
    chromeBin: fakeChrome,
  });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  apiPort = srv.address().port;
  t.after(async () => {
    await service.closeAll();
    srv.closeAllConnections?.();
    srv.close();
    await rm(dir, { recursive: true, force: true });
  });

  assert.equal(await service.isAvailable(), true);
  const callTool = async (token, tool, args = {}) => {
    const r = await fetch(`http://127.0.0.1:${apiPort}/api/browser`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ tool, args }),
    });
    return { status: r.status, body: await r.json() };
  };

  // Turn 1: open headed browser for room-1
  const s1 = await service.open({ label: 'codex', roomId: 'room-1', headed: true, agentId: 'codex', agentName: '코덱' });
  const rOpen = await callTool(s1.token, 'quorum_browser_open', { url: 'http://127.0.0.1:4001/' });
  assert.equal(rOpen.status, 200);
  assert.equal(service.activeRoomBrowsers(), 1);
  await s1.close();
  assert.equal(service.active(), 0);
  assert.equal(service.activeRoomBrowsers(), 1, 'headed room browser stays alive after turn close');

  // Turn 2: reuse existing room-1 Chrome & already-opened tab directly with click (without re-calling open)
  const s2 = await service.open({ label: 'codex', roomId: 'room-1', headed: true, agentId: 'codex', agentName: '코덱' });
  const rClick = await callTool(s2.token, 'quorum_browser_click', { selector: '#btn' });
  assert.equal(rClick.status, 200);
  await s2.close();

  const launches = (await import('node:fs/promises')).readFile(launchedLog, 'utf8');
  const lines = (await launches).trim().split('\n');
  assert.equal(lines.length, 1, 'Chrome should only be spawned once across both turns');
  assert.equal(JSON.parse(lines[0]).includes('--headless=new'), false);
  assert.equal(JSON.parse(lines[0]).includes('--use-mock-keychain'), false, 'the profile of the room stays, and so does the key of its logins');

  assert.equal(await service.closeRoom('room-1'), true);
  assert.equal(service.activeRoomBrowsers(), 0);
  assert.equal(await service.closeRoom('room-1'), false);
});

test('browser-control headed recovery: relaunches Chrome automatically if user closes tab/window on macOS while process stays alive', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-brw-recover-'));
  const fakeChrome = join(dir, 'fake-chrome');
  const launchedLog = join(dir, 'launches.log');
  await writeFile(fakeChrome, `#!/usr/bin/env node
import { appendFileSync, createReadStream, createWriteStream } from 'node:fs';
appendFileSync(${JSON.stringify(launchedLog)}, 'spawn\\n');
const pipeIn = createReadStream(null, { fd: 3 });
const pipeOut = createWriteStream(null, { fd: 4 });
let buf = Buffer.alloc(0);
let closedTarget = false;
const send = msg => pipeOut.write(Buffer.concat([Buffer.from(JSON.stringify(msg)), Buffer.from([0])]));
const pngB64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
pipeIn.on('data', chunk => {
  buf = Buffer.concat([buf, chunk]);
  for (let end = buf.indexOf(0); end >= 0; end = buf.indexOf(0)) {
    const msg = JSON.parse(buf.subarray(0, end).toString('utf8'));
    buf = buf.subarray(end + 1);
    if (msg.method === 'Target.getTargetInfo' && closedTarget) {
      send({ id: msg.id, error: { code: -32602, message: 'No target with given id found' } });
      continue;
    }
    if (msg.method === 'Runtime.evaluate' && String(msg.params?.expression || '').includes('__simulateWindowClose')) {
      closedTarget = true;
      send({ id: msg.id, result: { result: { value: true } }, sessionId: msg.sessionId });
      send({ method: 'Target.targetDestroyed', params: { targetId: 'tab-1' } });
      continue;
    }
    const res = msg.method === 'Target.getTargets' ? { targetInfos: [{ targetId: 'tab-1', type: 'page' }] }
      : msg.method === 'Target.attachToTarget' ? { sessionId: 'sess-1' }
      : msg.method === 'Page.getFrameTree' ? { frameTree: { frame: { id: 'f1' } } }
      : msg.method === 'Page.captureScreenshot' ? { data: pngB64 }
      : msg.method === 'Runtime.evaluate' ? { result: { value: { title: 'Headed', url: 'http://127.0.0.1:4001/', text: 'ok', interactive: [] } } }
      : msg.method === 'Page.getNavigationHistory' ? { currentIndex: 0, entries: [{ url: 'http://127.0.0.1:4001/' }] }
      : {};
    send({ id: msg.id, result: res, ...(msg.sessionId && { sessionId: msg.sessionId }) });
    if (msg.method === 'Page.navigate') {
      send({ method: 'Page.loadEventFired', params: {}, sessionId: msg.sessionId });
    }
    if (msg.method === 'Browser.close') process.exit(0);
  }
});
setInterval(() => {}, 1000);
`, { mode: 0o700 });

  let apiPort = 0;
  const service = createBrowserService({
    dataDir: dir,
    endpoint: () => `http://127.0.0.1:${apiPort}/api/browser`,
    blockedPorts: () => [apiPort],
    chromeBin: fakeChrome,
  });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  apiPort = srv.address().port;
  t.after(async () => {
    await service.closeAll();
    srv.closeAllConnections?.();
    srv.close();
    await rm(dir, { recursive: true, force: true });
  });

  const callTool = async (token, tool, args = {}) => {
    const r = await fetch(`http://127.0.0.1:${apiPort}/api/browser`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
      body: JSON.stringify({ tool, args }),
    });
    return { status: r.status, body: await r.json() };
  };

  const s1 = await service.open({ label: 'codex', roomId: 'room-rec', headed: true });
  assert.equal((await callTool(s1.token, 'quorum_browser_open', { url: 'http://127.0.0.1:4001/' })).status, 200);
  assert.equal(service.activeRoomBrowsers(), 1);
  // Trigger Target.targetDestroyed while fake Chrome process stays alive (simulating macOS closed window)
  assert.equal((await callTool(s1.token, 'quorum_browser_eval', { expression: '__simulateWindowClose' })).status, 200);
  await new Promise(r => setTimeout(r, 50));
  assert.equal(service.activeRoomBrowsers(), 0, 'destroyed target is evicted from active room browser pool');
  await s1.close();

  // Next turn recovers transparently and launches a fresh Chrome instance
  const s2 = await service.open({ label: 'anti', roomId: 'room-rec', headed: true });
  assert.equal((await callTool(s2.token, 'quorum_browser_open', { url: 'http://127.0.0.1:4001/' })).status, 200);
  assert.equal(service.activeRoomBrowsers(), 1);
  await s2.close();

  const launches = (await (await import('node:fs/promises')).readFile(launchedLog, 'utf8')).trim().split('\n');
  assert.equal(launches.length, 2, 'relaunches Chrome cleanly after window close');
});
