// Installed-host checks with a temporary HOME and a simulated Claude executable.
// The default case sends no navigable URLs. The optional case can only open
// this test's ephemeral loopback app inside the native host's private Chrome.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { existsSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { fixture } from './rust-classic-fixture.mjs';
import { binary } from './rust-native-fixture.mjs';

// Serialized into the fake CLI. Only spawn the exact native executable that
// the test harness used to start this host, with its live Unix socket.
async function simulatedClaude({ executable, home, url }) {
  const assert = require('node:assert/strict');
  const fs = require('node:fs');
  const { spawn } = require('node:child_process');
  const { createInterface } = require('node:readline');
  const { once } = require('node:events');
  const log = record => fs.appendFileSync(home + '/calls.jsonl', JSON.stringify(record) + '\n');
  assert.equal(process.env.HOME, home);
  fs.readFileSync(0);
  const args = process.argv.slice(2);
  const value = key => args[args.indexOf(key) + 1];
  assert.ok(args.includes('--strict-mcp-config') && args.includes('--mcp-config'));
  const { mcpServers } = JSON.parse(value('--mcp-config'));
  const tools = value('--tools');
  const config = mcpServers.quorum_browser;
  log({ tools, servers: Object.keys(mcpServers) });
  if (config) {
    assert.equal(tools, 'Read,Glob,Grep,Edit,Write');
    assert.ok(!args.includes('--resume') && !args.includes('--continue'));
    assert.ok(args.includes('mcp__quorum_browser__*'));
    assert.equal(fs.realpathSync(config.command), executable);
    assert.equal(config.args.length, 2);
    const [action, socket] = config.args;
    assert.equal(action, 'browser-stdio');
    assert.match(socket, /^\/tmp\/quorum-chrome-[a-zA-Z0-9_-]+\/mcp\.sock$/);
    assert.ok(fs.lstatSync(socket).isSocket());
    assert.equal(fs.lstatSync(require('node:path').dirname(socket)).mode & 0o777, 0o700);
    const child = spawn(executable, [action, socket], {
      env: { HOME: home, PATH: home }, stdio: ['pipe', 'pipe', 'ignore'],
    });
    const closed = once(child, 'close');
    const input = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
    let id = 0;
    let stage = 'initialize';
    const send = obj => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...obj }) + '\n');
    const rpc = async (method, params) => {
      stage = params?.name || method;
      send({ id: ++id, method, params });
      for (;;) {
        const line = await input.next();
        assert.ok(!line.done);
        const reply = JSON.parse(line.value);
        if (reply.id === undefined) continue;
        assert.equal(reply.jsonrpc, '2.0');
        assert.equal(reply.id, id);
        return reply;
      }
    };
    const call = async (suffix, parameters) => {
      const { result, error } = await rpc('tools/call', { name: 'quorum_browser_' + suffix, arguments: parameters });
      if (result?.isError && /^BROWSER_[A-Z_]+$/.test(result.content?.[0]?.text)) stage += ' ' + result.content[0].text;
      assert.ok(!error && result && !result.isError);
      return result.content.filter(v => v.type === 'text').map(v => v.text).join('\n');
    };
    const timeout = setTimeout(() => child.kill(), url ? 45000 : 10000);
    try {
      const hello = await rpc('initialize', {
        protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'fixture', version: '1' },
      });
      assert.equal(hello.result?.protocolVersion, '2025-06-18');
      assert.equal(hello.result.serverInfo.name, 'quorum-browser');
      assert.ok(hello.result.capabilities.tools);
      send({ method: 'notifications/initialized', params: {} });
      const list = await rpc('tools/list', {});
      const names = list.result.tools.map(tool => tool.name).sort();
      assert.deepEqual(names.filter(n=>n.startsWith('quorum_browser_')), ['click', 'eval', 'inspect', 'open', 'type'].map(key => 'quorum_browser_' + key));
      const shot = list.result.tools.find(tool => tool.name === 'quorum_screenshot');
      assert.equal(shot?.annotations?.readOnlyHint, true);
      assert.deepEqual(Object.keys(shot.inputSchema.properties).sort(), ['fullPage', 'height', 'url', 'waitMs', 'width']);
      const blocked = ['file:///not-a-page', 'https://example.invalid/', 'http://127.0.0.1:4387/'];
      const ownHost = fs.readFileSync(home + '/fixture-origin', 'utf8');
      for (const address of [...blocked, ownHost]) {
        for (const name of ['quorum_browser_open', 'quorum_screenshot']) {
          const reply = await rpc('tools/call', { name, arguments: { url: address } });
          assert.equal(reply.result?.isError, true);
          const [code, reason, ...rest] = reply.result.content;
          assert.deepEqual([code, rest], [{ type: 'text', text: 'BROWSER_URL' }, []]);
          assert.match(reason.text, /[가-힣].*(세요|니다)\.$/);
        }
      }
      const unopened = await rpc('tools/call', { name: 'quorum_browser_inspect', arguments: { capture: false } });
      assert.equal(unopened.result.isError, true);
      assert.equal(unopened.result.content[0].text, 'BROWSER_NOT_OPEN');
      if (url) {
        assert.match(url, /^http:\/\/127\.0\.0\.1:\d+\/$/);
        assert.match(await call('open', { url, waitMs: 250 }), /Private test page/);
        await call('type', { selector: '#word', text: 'fixture', replace: true, capture: false });
        await call('click', { selector: '#apply', capture: false });
        const page = await call('inspect', { capture: false });
        assert.match(page, /Private test page/);
        assert.match(page, /Saved fixture/);
        const read = await call('eval', { expression: "document.querySelector('#result').textContent" });
        assert.match(read, /Saved fixture/);
        const denied = await rpc('tools/call', {
          name: 'quorum_browser_eval', arguments: { expression: 'document.title = "changed"' },
        });
        assert.equal(denied.result.isError, true);
        assert.equal(denied.result.content[0].text, 'BROWSER_EXPRESSION');
        assert.match(await call('eval', { expression: 'document.title' }), /Private test page/);
        const capture = await rpc('tools/call', {
          name: 'quorum_screenshot', arguments: { url, width: 640, height: 480, waitMs: 50, fullPage: false },
        });
        if (capture.result?.isError && /^BROWSER_[A-Z_]+$/.test(capture.result.content?.[0]?.text)) {
          stage += ' ' + capture.result.content[0].text;
        }
        assert.ok(!capture.error && capture.result && !capture.result.isError);
        const [summary, image] = capture.result.content;
        assert.match(summary.text, /640×480 PNG/);
        assert.match(summary.text, /19장/);
        assert.equal(image.type, 'image');
        assert.equal(image.mimeType, 'image/png');
        const png = Buffer.from(image.data, 'base64');
        assert.equal(png.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
        assert.equal(png.readUInt32BE(16), 640);
        assert.equal(png.readUInt32BE(20), 480);
        const file = summary.text.match(/\/tmp\/quorum-captures-[a-zA-Z0-9_-]+\/capture-01\.png/)?.[0];
        assert.ok(file && fs.readFileSync(file).equals(png));
        assert.equal(fs.statSync(file).mode & 0o077, 0);
        log({ captureFile: file });
        // Taking a screenshot must not navigate or reset the interactive target.
        assert.match(await call('eval', { expression: "document.querySelector('#result').textContent" }), /Saved fixture/);
      }
      log({ socket, blocked: blocked.length, browserChecked: Boolean(url) });
    } catch (error) {
      log({ failed: stage, reason: error.code || error.name });
      throw error;
    } finally {
      child.stdin.end();
      const [code] = await closed;
      clearTimeout(timeout);
      assert.equal(code, 0);
    }
  }
  console.log(JSON.stringify({ type: 'result', result: tools === 'Read,Glob,Grep'
    ? '{"message":"화면 검증을 완료했습니다","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}' : '{"message":"요청을 확인했습니다.","status":"done","reason":"none","need":""}' }));
}

async function exercise(t, url = '') {
  const f = fixture(t, { env: { QUORUM_LOCAL_AUTH_DIALOG: '0' } });
  const workspace = f.projects[0].root;
  const options = { executable: realpathSync(binary), home: f.home, url };
  const source = '#!' + process.execPath + '\n(' + simulatedClaude.toString() + ')(' + JSON.stringify(options) + ');\n';
  writeFileSync(join(f.home, 'claude'), source, { mode: 0o700 });
  const { address, classic } = await f.start();
  writeFileSync(join(f.home, 'fixture-origin'), address, { mode: 0o600 });
  const name = 'Private browser';
  const room = await classic('rooms', { body: { name, workspace }, status: 201 });
  const path = 'rooms/' + room.id;
  const settings = (body, status = 200) => classic(path + '/settings', { body: { name, workspace, ...body }, status });
  const request = { mode: 'work', computerUse: true, text: '@클로 화면 확인' };
  const reject = async (change = {}) => {
    const response = await classic(path + '/message', { body: { ...request, ...change }, status: 403 });
    assert.equal(response.code, 'PERMISSION_REQUIRED');
  };
  const log = join(f.home, 'calls.jsonl');
  const records = () => readFileSync(log, 'utf8').trim().split('\n').map(s => JSON.parse(s));
  async function run(body) {
    const { runId } = await classic(path + '/message', { body, status: 202 });
    const end = Date.now() + (url ? 55000 : 16000);
    while (Date.now() < end) {
      const view = await classic(path);
      if (view.run?.id === runId && !['running', 'stopping'].includes(view.run.status)) {
        const failure = existsSync(log) && records().find(row => row.failed);
        assert.equal(view.run.status, 'done', failure ? failure.failed + ' ' + failure.reason : view.run.error);
        return view;
      }
      await delay(45);
    }
    assert.fail('The isolated browser turn did not finish');
  }
  await reject();
  await settings({ computerUse: true }, 403);
  await settings({ computerUse: true, nativeConfirmAccess: room.id });
  assert.equal((await classic(path)).computerUse, true);
  for (const change of [{ mode: 'discuss' }, { mode: 'team' }, { text: '/review' }, { isolate: true },
    { taskId: 'prior' }, { automationId: 'job' }, { followupId: 'next' }, { mcp: 'other' }]) await reject(change);
  assert.equal(existsSync(log), false);
  await run({ mode: 'work', text: '@클로 일반 요청' });
  // Subscribe before launch to exercise the real shared preview transport.
  async function checkFrame() {
    const { ticket } = await classic('local-auth/status');
    const signed = path => new URL(path + '?qa=' + encodeURIComponent(ticket), address);
    const events = await fetch(signed('/api/' + path + '/events'), { signal: AbortSignal.timeout(50000) });
    assert.equal(events.status, 200);
    const reader = events.body.pipeThrough(new TextDecoderStream()).getReader();
    let pending = '';
    try {
      for (;;) {
        const chunk = await reader.read();
        assert.equal(chunk.done, false);
        const parts = (pending + chunk.value).split('\n\n');
        pending = parts.pop();
        for (const event of parts) {
          if (!event.startsWith('event: room-browser\ndata: ')) continue;
          const frame = JSON.parse(event.split('\ndata: ')[1]);
          if (!frame.imageUrl) continue;
          assert.equal(frame.url, new URL(url).origin);
          assert.equal(frame.agent, 'claude');
          assert.equal(frame.agentName, 'Claude');
          assert.equal(frame.width, 1280);
          assert.equal(frame.height, 800);
          assert.ok(Number.isInteger(frame.consoleErrorCount));
          assert.ok(Number.isInteger(frame.networkErrorCount));
          assert.ok(frame.imageUrl.startsWith('/api/' + path + '/captures/live-'));
          const img = await fetch(signed(frame.imageUrl));
          assert.equal(img.status, 200);
          assert.match(img.headers.get('content-type'), /^image\/(png|jpeg)/);
          assert.ok((await img.arrayBuffer()).byteLength > 100);
          return signed(frame.imageUrl);
        }
      }
    } finally {
      await reader.cancel();
    }
  }
  const [result, frame] = await Promise.all([run(request), url ? checkFrame() : undefined]);
  if (frame) assert.equal((await fetch(frame)).status, 404);
  assert.equal(result.run.computerUse, true);
  const rows = records();
  const write = { tools: 'Read,Glob,Grep,Edit,Write', servers: ['quorum_local'] };
  const review = { tools: 'Read,Glob,Grep', servers: [] };
  assert.deepEqual(rows.filter(r => r.tools), [write, review, { ...write, servers: ['quorum_browser'] }, review]);
  const sessions = rows.filter(r => r.socket);
  const captures = rows.filter(r => r.captureFile);
  assert.equal(captures.length, url ? 1 : 0);
  if (url) {
    assert.equal(existsSync(captures[0].captureFile), false);
    assert.ok(!JSON.stringify(result).includes(captures[0].captureFile));
  }
  assert.equal(sessions.length, 1);
  assert.equal(sessions[0].blocked, 3);
  assert.equal(sessions[0].browserChecked, Boolean(url));
  assert.equal(existsSync(sessions[0].socket), false);
  assert.ok(!JSON.stringify(result).includes(sessions[0].socket));
  await settings({ computerUse: false });
  await reject();
}

test('direct local work alone gets a temporary browser MCP and rejects unsafe URLs without launching Chrome',
  { skip: process.platform !== 'darwin' }, t => exercise(t));

test('private Chrome opens, types, clicks and reads only the ephemeral fixture app',
  { skip: process.platform !== 'darwin' || process.env.QUORUM_TEST_PRIVATE_CHROME !== '1' }, async t => {
    const app = createServer((req, res) => {
      if (req.method !== 'GET' || req.url !== '/') return res.writeHead(404).end();
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' });
      res.end(`<!doctype html><title>Private test page</title>
        <label>Word <input id="word"></label><button id="apply">Save</button><p id="result">Ready</p>
        <script>document.querySelector('#apply').onclick = () => {
          document.querySelector('#result').textContent = 'Saved ' + document.querySelector('#word').value;
        };</script>`);
    });
    app.listen(0, '127.0.0.1');
    await once(app, 'listening');
    t.after(() => new Promise(resolve => { app.close(resolve); app.closeAllConnections(); }));
    await exercise(t, 'http://127.0.0.1:' + app.address().port + '/');
  });

test('live preview restores five safe routes and draws only the real target', async t => {
  const {createPreviewController, normalizeLocalPreviewUrl}=await import('../public/preview-ui.js');
  assert.equal(normalizeLocalPreviewUrl('http://user:password@localhost:5173/app').ok,false);
  const points=[];
  const ctx={clearRect(){},drawImage(){},save(){},restore(){},beginPath(){},stroke(){},arc(x,y){points.push([x,y]);}};
  const node=(tag,cls,textContent)=>({tag,cls,textContent,children:[],
    append(...items){this.children.push(...items);}, replaceChildren(...items){this.children=items;}});
  const items={
    'preview-live-action':node('span'),
    'preview-live-trail':node('ul'),
    'preview-live-canvas':{getContext:()=>ctx},
  };
  function install(key,value){
    const old=Object.getOwnPropertyDescriptor(globalThis,key);
    Object.defineProperty(globalThis,key,{value,configurable:true});
    t.after(()=>{if(old) Object.defineProperty(globalThis,key,old); else delete globalThis[key];});
  }
  install('document',{querySelectorAll:()=>[]});
  install('getComputedStyle',()=>({getPropertyValue:()=> 'blue'}));
  install('Image',class {
    complete=true;
    naturalWidth=640;
    naturalHeight=400;
    set src(value){this.onload();}
  });
  const {handleAgentBrowserEvent}=createPreviewController({$:id=>items[id],node});
  const base={tool:'quorum_browser_click',agent:'codex',url:'http://localhost:5173/docs/start?token=private#secret',
    detail:'sensitive-selector',point:{x:40,y:60,kind:'click'}};
  handleAgentBrowserEvent({...base,phase:'frame',trail:Array(6).fill(base),
    width:1280,height:800,imageUrl:'/api/rooms/r/captures/live-x'});
  assert.deepEqual(points.at(-1),[20,30]);
  assert.equal(items['preview-live-trail'].children.length,5);
  assert.match(items['preview-live-action'].textContent,/docs\/start/u);
  assert.doesNotMatch(JSON.stringify(items),/private|secret|sensitive-selector/u);
  handleAgentBrowserEvent({phase:'closed',clear:true});
  assert.equal(items['preview-live-trail'].children.length,0);
  assert.equal(items['preview-live-canvas'].hidden,true);
});
