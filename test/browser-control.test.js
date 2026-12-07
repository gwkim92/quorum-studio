import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawn } from 'node:child_process';
import test from 'node:test';
import { browserInstruction, browserTools, createBrowserService, validateBrowserAction } from '../lib/browser-control.js';
import { captureScript, findChrome } from '../lib/screen-capture.js';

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
});
