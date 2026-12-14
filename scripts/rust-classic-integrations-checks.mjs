// No real CLI, external MCP, tunnel, desktop action or permission request.
// The fixture supplies a blank temporary HOME and isolated project stores.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, readFileSync, symlinkSync, unlinkSync, writeFileSync } from 'node:fs';
import { createServer, request } from 'node:http';
import { join } from 'node:path';
import test from 'node:test';
import { fixture } from './rust-classic-fixture.mjs';

const post = (api, path, body, status = 200) => api(path, { body, status });
const newRoom = (api, workspace) => post(api, 'rooms', { name: 'Test', workspace }, 201);

test('only a confirmed stdio probe starts the reviewed fixture and it cannot call tools', async t => {
  const f = fixture(t);
  const command = join(f.home, 'stdio-simulator');
  const log = join(f.home, 'methods');
  writeFileSync(command, '#!' + process.execPath + '\n' + `
    require('node:readline').createInterface({input:process.stdin}).on('line',line=>{
      const {id,method}=JSON.parse(line);
      require('node:fs').appendFileSync(process.env.HOME+'/methods',method+'\\n');
      if(!id)return;
      const result=method==='initialize'?{serverInfo:{name:'private-fixture'},protocolVersion:'2025-11-25'}
        :{tools:[{name:'get_addon_status'},{name:'get_scene_info'}]};
      console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
    });
  `, { mode: 0o700 });
  const { classic: api } = await f.start();
  const catalog = await post(api, 'mcp/servers', {
    name: 'simulator', transport: 'stdio', command, args: [], enabled: true, confirmed: true,
  });
  const { key } = catalog.servers.find(s => s.name === 'simulator');
  const path = 'mcp/servers/simulator/probe';
  await post(api, path, { key }, 403);
  await post(api, path, { key: 'custom:stale', confirmed: true }, 409);
  assert.equal(existsSync(log), false);
  const result = await post(api, path, { key, confirmed: true });
  assert.ok(result.ok);
  assert.equal(result.toolCount, 2);
  assert.doesNotMatch(JSON.stringify(result), /private-fixture/);
  assert.deepEqual(readFileSync(log, 'utf8').trim().split('\n'), ['initialize', 'notifications/initialized', 'tools/list']);
});

test('MCP catalog requires explicit grants, keeps room choices separate and rejects stale operations', async t => {
  const f = fixture(t);
  const { classic: api } = await f.start();
  const first = await newRoom(api, f.projects[0].root);
  const second = await newRoom(api, f.projects[0].root);
  const choice = id => 'rooms/' + id + '/project-mcp';
  const entry = { name: 'Sample', transport: 'http', url: 'https://example.org/mcp', enabled: true };
  await api('mcp/servers', { key: null, status: 401 });
  await post(api, 'mcp/servers', entry, 403);
  const registered = await post(api, 'mcp/servers', { ...entry, confirmed: true });
  const { key } = registered.servers.find(s => s.name === entry.name);
  assert.ok(key.startsWith('custom:'));
  assert.equal(registered.enabledCount, 1);
  await post(api, 'mcp/servers/Sample/probe', { key }, 403);
  await post(api, 'mcp/blender/preview', { roomId: first.id }, 403);
  await post(api, 'mcp/blender/preview', { roomId: first.id, confirmed: true }, 403);
  await post(api, choice(first.id), { decision: 'select', key }, 403);
  const selected = await post(api, choice(first.id), { decision: 'select', key, confirmed: true });
  assert.equal(selected.selectedKey, key);
  assert.ok(!(await api(choice(second.id))).selectedKey);
  const off = await post(api, 'mcp/servers/Sample/toggle', { key, enabled: false, confirmed: false });
  assert.equal(off.enabledCount, 0);
  await post(api, 'mcp/servers/Sample/delete', { key }, 409);
  const disabled = off.servers.find(s => s.name === entry.name);
  await post(api, 'mcp/servers/Sample/toggle', { key: disabled.key, enabled: true, confirmed: false }, 403);
  const after = await post(api, 'mcp/servers/Sample/delete', { key: disabled.key });
  assert.ok(!after.servers.some(s => s.name === entry.name));
});

test('project approvals are tied to the workspace and exact reviewed bytes across restart', async t => {
  const f = fixture(t);
  const contents = JSON.stringify({ mcpServers: { example: { url: 'https://example.org/mcp' } } });
  for (const p of f.projects) writeFileSync(join(p.root, '.mcp.json'), contents);
  const { classic: api, close } = await f.start();
  const first = await newRoom(api, f.projects[0].root);
  const other = await newRoom(api, f.projects[1].root);
  const path = id => 'rooms/' + id + '/project-mcp';
  const initial = await api(path(first.id));
  assert.equal(initial.status, 'pending');
  assert.equal(initial.servers[0].url, 'https://example.org/mcp');
  const decision = { decision: 'approve', hash: initial.hash };
  assert.equal((await post(api, path(first.id), decision)).status, 'approved');
  assert.equal((await api(path(other.id))).status, 'pending');
  await close();
  const { classic: reopened } = await f.start();
  assert.equal((await reopened(path(first.id))).status, 'approved');
  writeFileSync(join(f.projects[0].root, '.mcp.json'), contents + '\n');
  await post(reopened, path(first.id), decision, 409);
  const changed = await reopened(path(first.id));
  assert.equal(changed.status, 'pending');
  assert.equal(changed.changedPart, 'config');
  const denied = await post(reopened, path(first.id), { decision: 'reject', hash: changed.hash });
  assert.equal(denied.status, 'rejected');
});

test('local discovery skips unsupported credentials and import rechecks the displayed endpoints', async t => {
  const f = fixture(t);
  const save = url => writeFileSync(join(f.home, '.claude.json'), JSON.stringify({ mcpServers: {
    candidate: { url }, rejected: { url, headers: { Authorization: 'not-a-real-key' } },
  } }));
  save('https://example.org/mcp');
  const { classic: api } = await f.start();
  const first = await api('mcp/discover');
  assert.deepEqual(first.servers.map(s => s.name), ['candidate']);
  const grant = res => ({ names: ['candidate'], confirmed: true, reviews: {
    candidate: { fingerprint: res.servers[0].fingerprint },
  } });
  save('https://example.net/mcp');
  await post(api, 'mcp/import', grant(first), 409);
  assert.equal((await api('mcp/servers')).enabledCount, 0);
  const accepted = await post(api, 'mcp/import', grant(await api('mcp/discover')));
  assert.equal(accepted.imported, 1);
  assert.equal(accepted.servers.find(s => s.name === 'candidate').url, 'https://example.net/mcp');
});

test('local remote settings require scoped consent, never redeem codes or authorize desktop control', async t => {
  const f = fixture(t);
  const { classic: api } = await f.start();
  const room = await newRoom(api, f.projects[1].root);
  await api('remote/status', { key: null, status: 401 });
  const status = await api('remote/status?refresh=yes');
  assert.equal(status.enabled, false);
  assert.equal(status.isRemoteClient, false);
  assert.deepEqual(status.devices, []);
  assert.equal(typeof status.providers.tailscale.installed, 'boolean');
  const attempt = { roomId: room.id, provider: 'cloudflared', confirmed: true };
  assert.equal((await post(api, 'remote/enable', attempt, 400)).code, 'REMOTE_PUBLIC_CONFIRM');
  await post(api, 'remote/pair-code', { confirmed: true }, 400);
  await post(api, 'remote/pair-code', { ...attempt, roomId: 'missing' }, 404);
  assert.equal((await post(api, 'remote/pair-code', attempt, 400)).code, 'REMOTE_INACTIVE');
  await post(api, 'remote/pair', { code: 'example' }, 404);
  await post(api, 'computer', {}, 404);
  await api('computer/status', { key: null, status: 401 });
});

async function send(api, id) {
  const path = 'rooms/' + id;
  const run = await post(api, path + '/message', { text: '@클로 작업해줘', mode: 'work' }, 202);
  for (let i = 0; i < 140; i++) {
    const room = await api(path);
    if (room.run?.id === run.runId && room.run.status !== 'running') {
      assert.equal(room.run.status, 'done', room.run.error);
      return;
    }
    await new Promise(resolve => setTimeout(resolve, 40));
  }
  assert.fail('Local fixture did not finish');
}

function simulatedClaude(f) {
  writeFileSync(join(f.home, 'claude'), '#!' + process.execPath + '\n' + `
    const fs=require('node:fs'), args=process.argv.slice(2);
    fs.readFileSync(0);
    const config=JSON.parse(args[args.indexOf('--mcp-config')+1]);
    const write=args.includes('Read,Glob,Grep,Edit,Write');
    fs.appendFileSync(process.env.HOME+'/mock-turns',JSON.stringify([write,Object.keys(config.mcpServers).filter(key=>key!=='quorum_local').sort()])+'\\n');
    console.log(JSON.stringify({type:'result',session_id:write?'fixture-edit':'fixture-read',
      structured_output:write?{"message":"완료","status":"done","reason":"none","need":""}:{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}}));
  `, {mode: 0o700});
}

test('classic work injects exactly the selected MCP, never into read-only review or another room', async t => {
  const f = fixture(t);
  const root = f.projects[0].root;
  const log = join(f.home, 'mock-turns');
  const project = join(root, '.mcp.json');
  const config = JSON.stringify({ mcpServers: { scoped: { url: 'https://project.example.org/mcp' } } });
  writeFileSync(project, config);
  simulatedClaude(f);
  const { classic: api } = await f.start();
  const one = await newRoom(api, root);
  const two = await newRoom(api, root);
  const path = id => 'rooms/' + id;
  const grant = path(one.id) + '/project-mcp';
  await post(api, grant, { decision: 'approve', hash: (await api(grant)).hash });
  const registered = await post(api, 'mcp/servers', {
    name: 'chosen', transport: 'http', url: 'https://global.example.org/mcp', enabled: true, confirmed: true,
  });
  const key = registered.servers.find(s => s.name === 'chosen').key;
  await post(api, grant, { decision: 'select', key, confirmed: true });
  await send(api, one.id);
  await send(api, two.id);
  writeFileSync(project, config + '\n');
  await send(api, two.id);
  assert.deepEqual(readFileSync(log, 'utf8').trim().split('\n').map(s => JSON.parse(s)), [
    [true, ['chosen']], [false, []], [true, ['scoped']], [false, []], [true, []], [false, []],
  ]);
});

test('loopback-only fake Serve validates project isolation, one-use pairing and joint revocation', async t => {
  const f = fixture(t);
  mkdirSync(join(f.home, 'project'));
  writeFileSync(join(f.home, 'project', '.fixture'), 'fixture');
  writeFileSync(join(f.home, 'reserve-443'), 'unrelated service');
  const fake = readFileSync(new URL('./fixtures/native-tailscale.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath);
  writeFileSync(join(f.home, 'tailscale'), fake, { mode: 0o700 });
  const { classic: api } = await f.start();
  const shared = await newRoom(api, f.projects[1].root);
  const other = await newRoom(api, f.projects[0].root);
  const grant = { roomId: shared.id, confirmed: true };
  const status = await post(api, 'remote/enable', { ...grant, provider: 'tailscale' });
  assert.equal(status.publicUrl, 'https://mac.mock.ts.net:8444');
  assert.equal((await api('remote/status')).enabled, true);
  await post(api, 'remote/pair-code', { ...grant, roomId: other.id }, 400);
  const invite = await post(api, 'remote/pair-code', grant, 201);
  assert.equal(invite.pairUrl, status.publicUrl + '/#' + invite.code);
  const target = readFileSync(join(f.home, 'fake-target'), 'utf8');
  assert.match(target, /^http:\/\/127\.0\.0\.1:\d+$/u);
  const device = (path, token, body) => new Promise((resolve, reject) => {
    const req = request(target + '/api/' + path, {
      method: body ? 'POST' : 'GET', agent: false, signal: AbortSignal.timeout(3000),
      headers: { host: 'mac.mock.ts.net:8444', 'x-forwarded-proto': 'https', origin: status.publicUrl,
        'content-type': 'application/json', 'x-quorum-auth': token },
    }, res => {
      const chunks = [];
      res.on('data', chunk => chunks.push(chunk));
      res.on('end', () => resolve({ status: res.statusCode, data: JSON.parse(Buffer.concat(chunks).toString()) }));
    });
    req.on('error', reject);
    req.end(body ? JSON.stringify(body) : undefined);
  });
  const redeem = code => device('pair', '', { name: 'Fixture', code });
  const paired = await redeem(invite.code);
  assert.equal(paired.status, 200);
  assert.equal((await redeem(invite.code)).status, 403);
  const { token } = paired.data;
  assert.equal((await device('mcp/servers', token)).status, 404);
  const visible = await device('state', token);
  assert.deepEqual(visible.data.rooms.map(r => r.id), [shared.id]);
  assert.equal(visible.data.ask, false);
  const pending = await post(api, 'remote/pair-code', grant, 201);
  assert.equal((await api('remote/status')).devices.length, 1);
  const revoked = await post(api, 'remote/devices/revoke', { all: true });
  assert.deepEqual(revoked.devices, []);
  assert.equal((await device('state', token)).status, 403);
  assert.equal((await redeem(pending.code)).status, 403);
  assert.equal((await post(api, 'remote/disable', {})).enabled, false);
});

test('Unity path follows physical markers in the registered workspace and never the inherited environment', async t => {
  const f = fixture(t, {env: {UNITY_PROJECT_PATH: '/outside/inherited'}});
  const root = f.projects[0].root;
  const marker = join(root, 'ProjectSettings', 'ProjectVersion.txt');
  mkdirSync(join(root, 'ProjectSettings'));
  mkdirSync(join(root, 'Assets'));
  mkdirSync(join(f.home, '.unity', 'bin'), {recursive: true});
  // Existence only. The simulated Claude adapter records configuration without invoking Unity.
  writeFileSync(join(f.home, '.unity', 'bin', 'unity'), '#!/bin/sh\nexit 1\n', {mode: 0o700});
  writeFileSync(join(f.home, 'claude'), '#!' + process.execPath + '\n' + `
    const fs = require('node:fs'), args = process.argv.slice(2);
    fs.readFileSync(0);
    const write = args.includes('Read,Glob,Grep,Edit,Write');
    const cfg = JSON.parse(args[args.indexOf('--mcp-config') + 1]);
    const record = [write, process.env.UNITY_PROJECT_PATH, cfg.mcpServers.unity?.env?.UNITY_PROJECT_PATH];
    fs.appendFileSync(process.env.HOME + '/unity-turns', JSON.stringify(record) + '\\n');
    console.log(JSON.stringify({type:'result', session_id:write?'fixture-edit':'fixture-read',
      structured_output:write?{"message":"완료","status":"done","reason":"none","need":""}:{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}}));
  `, {mode: 0o700});
  const { classic: api } = await f.start();
  const room = await newRoom(api, root);
  await post(api, 'rooms/' + room.id + '/project-mcp', {
    decision: 'select', key: 'unity', confirmed: true, env: { UNITY_PROJECT_PATH: '/outside/request' },
  });
  const external = join(f.home, 'external-version');
  writeFileSync(external, 'fixture');
  symlinkSync(external, marker);
  await send(api, room.id);
  unlinkSync(marker);
  writeFileSync(marker, 'fixture');
  await send(api, room.id);
  const turns = readFileSync(join(f.home, 'unity-turns'), 'utf8').trim().split('\n').map(s => JSON.parse(s));
  assert.deepEqual(turns, [
    [true, null, null], [false, null, null],
    [true, root, root], [false, root, null],
  ]);
});

test('installed tunnel restart requires local opt-in, drops pairing and cancels in-flight restore', {timeout: 35000}, async t => {
  const f = fixture(t);
  const launches = join(f.home, 'mock-launches');
  const approval = join(f.dir, 'remote-restore.json');
  const stalled = join(f.home, 'stall');
  const disconnect = join(f.home, 'disconnect');
  // Never contacts an external address. A marker can withhold the banner to
  // exercise cancellation while the local host waits for a connection.
  writeFileSync(join(f.home, 'cloudflared'), '#!' + process.execPath + '\n' + `
    const fs = require('node:fs');
    if (!process.argv.some(arg => arg.startsWith('http://127.0.0.1:'))) process.exit(1);
    fs.appendFileSync(${JSON.stringify(launches)}, 'x');
    if (!fs.existsSync(${JSON.stringify(stalled)})) {
      console.error('| https://unit.trycloudflare.com |');
      console.error('INF Registered tunnel connection connIndex=0');
    }
    const disconnect = ${JSON.stringify(disconnect)};
    setInterval(() => {
      if (fs.existsSync(disconnect)) {
        fs.unlinkSync(disconnect);
        process.exit(0);
      }
    }, 50);
  `, {mode: 0o700});
  const first = await f.start();
  const room = await newRoom(first.classic, f.projects[1].root);
  const grant = {roomId: room.id, confirmed: true, provider: 'cloudflared', publicConfirmed: true, autoRestore: true};
  await post(first.classic, 'remote/enable', grant, 400);
  assert.equal(existsSync(launches), false);
  const enabled = await post(first.classic, 'remote/enable', {...grant, restoreConfirmed: true});
  assert.equal(enabled.autoRestore, true);
  const pairing = await post(first.classic, 'remote/pair-code', {roomId: room.id, confirmed: true}, 201);
  const config = JSON.parse(readFileSync(approval, 'utf8'));
  assert.deepEqual(Object.keys(config).sort(), ['host','project','provider','publicConfirmed','restoreConfirmed','version']);
  assert.equal(JSON.stringify(config).includes(pairing.code), false);
  assert.equal(JSON.stringify(config).includes(room.id), false);
  await first.close();
  const second = await f.start();
  const waitUntil = async (predicate, polls = 80) => {
    for (let i = 0; i < polls; ++i) {
      if (await predicate()) return;
      await new Promise(resolve => setTimeout(resolve, 50));
    }
    assert.fail('Local tunnel fixture did not reach expected state');
  };
  await waitUntil(async () => (await second.classic('remote/status')).enabled);
  const restored = await second.classic('remote/status');
  assert.equal(restored.provider, 'cloudflared');
  assert.equal(restored.pairId, null);
  assert.deepEqual(restored.devices, []);
  await post(second.classic, 'remote/pair-code', {roomId: room.id, confirmed: true}, 201);
  // Wait for the actual production retry interval, without an accelerated
  // clock setting or a test-only switch in the installed host.
  const start = Date.now();
  writeFileSync(disconnect, 'drop');
  await waitUntil(() => readFileSync(launches, 'utf8') === 'xxx', 400);
  assert.ok(Date.now() - start > 10000);
  await waitUntil(async () => (await second.classic('remote/status')).enabled);
  assert.equal((await second.classic('remote/status')).pairId, null);
  await second.close();
  writeFileSync(stalled, 'wait');
  const third = await f.start();
  await waitUntil(() => readFileSync(launches, 'utf8') === 'xxxx');
  const waiting = await third.classic('remote/status');
  assert.equal(waiting.autoRestore, true);
  assert.equal(waiting.enabled, false);
  assert.equal((await post(third.classic, 'remote/disable', {})).enabled, false);
  assert.equal(existsSync(approval), false);
  await third.close();
  const last = await f.start();
  const stopped = await last.classic('remote/status');
  assert.equal(stopped.enabled, false);
  assert.equal(Boolean(stopped.autoRestore), false);
  assert.equal(readFileSync(launches, 'utf8'), 'xxxx');
});

test('multiple shared and project MCP grants survive restart and fail closed on any changed member', async t => {
  const f = fixture(t);
  simulatedClaude(f);
  const root = f.projects[0].root;
  const command = join(root, 'local-handler');
  writeFileSync(command, '#!/bin/sh\nexit 1\n', {mode: 0o700});
  writeFileSync(join(root, '.mcp.json'), JSON.stringify({mcpServers: {
    projectOne: {url: 'https://one.example.org/mcp'},
    projectTwo: {command: './local-handler', args: ['--example']},
    off: {url: 'https://ignored.example.org/mcp', disabled: true},
  }}));
  const first = await f.start();
  const api = first.classic;
  const selected = await newRoom(api, root);
  const other = await newRoom(api, root);
  const grant = 'rooms/' + selected.id + '/project-mcp';
  const pending = await api(grant);
  assert.deepEqual(pending.servers.map(s => s.name).sort(), ['projectOne', 'projectTwo']);
  const add = async name => {
    const result = await post(api, 'mcp/servers', {
      name, transport: 'http', url: 'https://shared.example.org/' + name, enabled: true, confirmed: true,
    });
    return result.servers.find(s => s.name === name).key;
  };
  const a = await add('sharedOne'), b = await add('sharedTwo'), clash = await add('PROJECTONE');
  const choice = { decision: 'select', keys: [a, b], projectHash: pending.hash, confirmed: true, choiceHash: pending.choiceHash };
  await post(api, grant, choice, 409);
  await post(api, grant, {decision: 'approve', hash: pending.hash});
  await post(api, grant, {...choice, keys: [a, a]}, 400);
  await post(api, grant, {...choice, keys: [clash]}, 400);
  await post(api, grant, {...choice, keys: [a, 'custom:stale']}, 409);
  const chosen = await post(api, grant, choice);
  assert.deepEqual(chosen.selectedKeys, [a, b]);
  await post(api, grant, {...choice, keys: [a]}, 409);
  await first.close();
  const {classic: restarted} = await f.start();
  assert.deepEqual((await restarted(grant)).selectedKeys, [a, b]);
  await send(restarted, selected.id);
  await send(restarted, other.id);
  const attempts = () => readFileSync(join(f.home, 'mock-turns'), 'utf8').trim().split('\n').map(s => JSON.parse(s));
  assert.deepEqual(attempts(), [
    [true, ['projectOne', 'projectTwo', 'sharedOne', 'sharedTwo']], [false, []],
    [true, ['projectOne', 'projectTwo']], [false, []],
  ]);
  writeFileSync(command, '#!/bin/sh\nexit 2\n');
  const changed=await restarted(grant);
  assert.equal(changed.changed,true);
  assert.equal(changed.status,'pending');
  assert.notEqual(changed.hash,pending.hash);
  assert.equal(changed.changedPart,'files');
  assert.equal(changed.projectHash,pending.hash);
  await post(restarted,grant,{decision:'approve',hash:pending.hash},409);
  const tryWork = () => post(restarted, 'rooms/' + selected.id + '/message', {
    mode: 'work', text: '@클로 작업해줘', mcp: clash,
  }, 409);
  assert.equal((await tryWork()).code,'CUSTOM_CHANGED');
  await post(restarted, grant, {...choice, choiceHash: chosen.choiceHash, projectHash: null});
  await post(restarted, 'mcp/servers/sharedOne/toggle', {key: a, enabled: false});
  assert.equal((await tryWork()).code,'CUSTOM_CHANGED');
  assert.equal(attempts().length, 4);
});

test('tool relay waits for room approval, supports one-shot, recall, rejection, cancellation and traces', {timeout: 35000}, async t => {
  const f = fixture(t, {env:{GH_TOKEN:'ambient-only',GH_CONFIG_DIR:'/fixture/default-gh'}});
  const command = join(f.home, 'approved-simulator');
  const log = join(f.home, 'observed-tools');
  writeFileSync(command, '#!' + process.execPath + '\n' + String.raw`
    const fs = require('node:fs');
    require('node:assert').equal(process.env.FIXTURE_KEY,'private-env-omitted');
    require('node:assert').equal(process.env.GH_CONFIG_DIR,'/dev/null');
    require('node:assert').ok(!process.env.GH_TOKEN && !process.env.GITHUB_TOKEN);
    require('node:readline').createInterface({input:process.stdin}).on('line',line=>{
      const {id,method,params}=JSON.parse(line);
      if(!id)return;
      if(method==='tools/call') fs.appendFileSync(process.env.HOME+'/observed-tools',params.name+'\n');
      const result = method==='initialize' ? {protocolVersion:'2025-06-18',serverInfo:{name:'fixture'}} :
        method==='tools/list' ? {tools:[{name:'alpha'},{name:'beta'}]} : {content:[]};
      console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
    });
  `, {mode:0o700});
  writeFileSync(join(f.home, 'claude'), '#!' + process.execPath + '\n' + String.raw`
    const fs = require('node:fs'), args=process.argv.slice(2);
    const prompt = fs.readFileSync(0,'utf8');
    const config=JSON.parse(args[args.indexOf('--mcp-config')+1]).mcpServers.vault;
    const done=()=>console.log(JSON.stringify({type:'result',structured_output:config?{"message":"완료","status":"done","reason":"none","need":""}:{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}}));
    if(!config){done();process.exit(0);}
    require('node:assert').equal(config.args[0],'tool-stdio');
    require('node:assert').ok(!JSON.stringify(args).includes('private-env-omitted')&&!process.env.FIXTURE_KEY);
    console.log(JSON.stringify({type:'assistant',message:{content:[{type:'tool_use',name:'Bash',input:{command:'private-command-omitted'}}]}}));
    const child=require('node:child_process').spawn(config.command,config.args,{stdio:['pipe','pipe','ignore']});
    const next = (id,method,params={})=>child.stdin.write(JSON.stringify({jsonrpc:'2.0',id,method,params})+'\n');
    const tool=prompt.endsWith('beta')?'beta':'alpha';
    require('node:readline').createInterface({input:child.stdout}).on('line',line=>{
      const {id}=JSON.parse(line);
      if(id===1){next(undefined,'notifications/initialized');next(2,'tools/list');}
      if(id===2)next(3,'tools/call',{name:'unlisted'});
      if(id===3)next(4,'tools/call',{name:tool,arguments:{irrelevant:'private-payload-omitted'}});
      if(id===4){child.stdin.end();done();}
    });
    next(1,'initialize',{protocolVersion:'2025-06-18'});
  `,{mode:0o700});
  const first=await f.start();
  const api=first.classic;
  const room=await post(api,'rooms',{name:'Test',workspace:f.projects[0].root,ghAccount:'room-reader'},201);
  const other=await newRoom(api,f.projects[0].root);
  const path='rooms/'+room.id;
  const catalog=await post(api,'mcp/servers',{name:'vault',transport:'stdio',command,args:[],env:{FIXTURE_KEY:'private-env-omitted'},enabled:true,confirmed:true});
  assert.doesNotMatch(JSON.stringify(catalog),/private-env-omitted/);
  const key=catalog.servers.find(s=>s.name==='vault').key;
  await post(api,path+'/project-mcp',{decision:'select',key,confirmed:true});
  const call=()=>post(api,path+'/message',{mode:'work',text:'@클로 작업해줘'},202);
  const until=async predicate=>{
    for(let i=0;i<180;i++){
      const latest=await api(path);
      assert.doesNotMatch(JSON.stringify(latest),/private-(command|payload|env)-omitted/);
      if(predicate(latest))return latest;
      if(latest.run.status!=='running'&&latest.run.status!=='stopping')assert.fail('Unexpected end '+latest.run.status+' '+latest.run.error);
      await new Promise(r=>setTimeout(r,30));
    }
    assert.fail('Timed out waiting for tool state');
  };
  const wait=async()=> {
    const state=await until(s=>s.run.mcpPermissions?.length);
    assert.equal((await api('rooms')).find(r=>r.id===room.id).attention,'approval');
    assert.ok(state.messages.some(m=>m.pending&&m.trace?.some(e=>e.kind==='executing')));
    const card=state.run.mcpPermissions[0];
    assert.equal(card.server,'vault');
    assert.equal(card.tool,'alpha');
    assert.equal(card.rememberable,true);
    return card.id;
  };
  const finish=()=>until(s=>s.run.status==='done');
  const permissions=path+'/mcp-permission';
  await call();
  const once=await wait();
  assert.ok(!existsSync(log));
  await post(api,'rooms/'+other.id+'/mcp-permission',{id:once,allow:true},409);
  await post(api,permissions,{id:once,allow:false,remember:true},400);
  await post(api,permissions,{id:once,allow:true});
  await post(api,permissions,{id:once,allow:true},409);
  const complete=await finish();
  assert.ok(complete.messages.some(m=>m.trace?.some(e=>e.kind==='tool'&&e.detail==='vault / alpha')));
  assert.deepEqual(complete.mcpAllowed,[]);
  await call();
  await post(api,permissions,{id:await wait(),allow:true,remember:true});
  const grant={agent:'claude',server:'vault',tool:'alpha'};
  assert.deepEqual((await finish()).mcpAllowed,[grant]);
  assert.deepEqual((await api('rooms/'+other.id)).mcpAllowed,[]);
  await call();
  await finish();
  assert.equal(readFileSync(log,'utf8'),'alpha\nalpha\nalpha\n');
  assert.deepEqual((await post(api,path+'/mcp-allowed',grant)).mcpAllowed,[]);
  await call();
  await post(api,permissions,{id:await wait(),allow:false});
  await finish();
  await call();
  const interrupted=await wait();
  await post(api,path+'/stop',{});
  await until(s=>s.run.status==='stopped');
  await post(api,permissions,{id:interrupted,allow:true},409);
  assert.equal(readFileSync(log,'utf8'),'alpha\nalpha\nalpha\n');
});

test('HTTP and legacy SSE probes keep credentials in the transport and prevent masked reuse at a new URL', {timeout:20000}, async t => {
  const f=fixture(t);
  const methods=[];
  const secret='Bearer fixture-value-only';
  let stream;
  const local=createServer((req,res)=>{
    if(req.headers.authorization!==secret){res.writeHead(401);res.end();return;}
    if(req.method==='GET'&&req.url==='/sse'){
      stream=res;
      res.writeHead(200,{'content-type':'text/event-stream'});
      res.write('event: endpoint\ndata: /messages?session=fixture\n\n');
      return;
    }
    if(req.method!=='POST'||!['/messages?session=fixture','/http'].includes(req.url)){
      res.writeHead(400);res.end();return;
    }
    let body='';
    req.on('data',buf=>{body+=buf;});
    req.on('end',()=>{
      const {id,method}=JSON.parse(body);
      methods.push(method);
      const result=method==='initialize'?{protocolVersion:'2025-06-18',serverInfo:{name:'fixture'}}:{tools:[{name:'echo'}]};
      const reply=JSON.stringify({jsonrpc:'2.0',id,result});
      if(req.url==='/http'&&id){res.writeHead(200,{'content-type':'application/json'});res.end(reply);return;}
      res.writeHead(202);res.end();
      if(id)stream.write('event: message\ndata: '+reply+'\n\n');
    });
  });
  await new Promise(resolve=>local.listen(0,'127.0.0.1',resolve));
  t.after(()=>{local.closeAllConnections();local.close();});
  const base='http://127.0.0.1:'+local.address().port;
  const {classic:api}=await f.start();
  for(const transport of ['http','sse']){
    const name=transport+'Example';
    const entry={name,transport,url:base+'/'+transport,enabled:true,confirmed:true,headers:{Authorization:secret}};
    const catalog=await post(api,'mcp/servers',entry);
    assert.ok(!JSON.stringify(catalog).includes(secret));
    const {key,headers}=catalog.servers.find(row=>row.name===name);
    assert.equal(headers.Authorization,'••••••••');
    await post(api,'mcp/servers',{...entry,key,headers,url:base+'/changed'},409);
    await post(api,'mcp/servers',{...entry,key,headers});
    const check=await post(api,'mcp/servers/'+name+'/probe',{key,confirmed:true});
    assert.equal(check.ok,true);
    assert.equal(check.toolCount,1);
    assert.ok(!JSON.stringify(check).includes(secret));
    assert.deepEqual(methods.splice(0),['initialize','notifications/initialized','tools/list']);
  }
  const {root}=f.projects[0];
  const file=join(root,'.mcp.json');
  const config=value=>writeFileSync(file,JSON.stringify({mcpServers:{local:{type:'sse',url:base+'/sse',headers:{Authorization:value}}}}));
  config(secret);
  const room=await newRoom(api,root);
  const path='rooms/'+room.id+'/project-mcp';
  const preview=await api(path);
  assert.deepEqual(preview.servers[0].headers,['Authorization']);
  assert.ok(!JSON.stringify(preview).includes(secret));
  assert.equal((await post(api,path,{decision:'approve',hash:preview.hash})).status,'approved');
  config('updated-fixture-value');
  assert.equal((await api(path)).status,'pending');
});

test('Codex command pauses once and resumes the same turn without persisting the command', async t => {
  const f=fixture(t);
  writeFileSync(join(f.home,'codex'),'#!'+process.execPath+'\n'+String.raw`
    const assert=require('node:assert/strict');
    const send=row=>console.log(JSON.stringify(row));
    const threadId='test-thread';
    const finish=text=>{
      send({method:'item/completed',params:{threadId,item:{type:'agentMessage',text}}});
      send({method:'turn/completed',params:{threadId,turn:{status:'completed'}}});
    };
    let write=false;
    require('node:readline').createInterface({input:process.stdin}).on('line',line=>{
      const {id,method,params,result}=JSON.parse(line);
      if(method==='initialize')send({id,result:{}});
      if(method==='thread/start'){
        write=params.sandbox==='workspace-write';
        assert.equal(params.approvalPolicy,write?'on-request':'never');
        send({id,result:{thread:{id:threadId}}});
      }
      if(method==='turn/start'){
        if(!write)return finish('{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}');
        send({id:'once',method:'item/commandExecution/requestApproval',params:{threadId,cwd:process.cwd(),command:'echo fixture-local-command'}});
      }
      if(id==='once'){
        assert.equal(result.decision,'accept');
        send({method:'item/started',params:{threadId,item:{type:'commandExecution',command:'echo fixture-local-command'}}});
        finish('{"message":"승인 후 완료","status":"done","reason":"none","need":""}');
      }
    });
  `,{mode:0o700});
  const {classic:api}=await f.start();
  const room=await newRoom(api,f.projects[0].root);
  const path='rooms/'+room.id;
  const run=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
  let decided=false;
  for(let i=0;i<190;i++){
    const state=await api(path);
    assert.equal(state.run.id,run.runId);
    const card=state.run.mcpPermissions?.[0];
    if(card&&!decided){
      assert.equal(card.kind,'shell');
      assert.equal(card.rememberable,false);
      assert.equal(card.tool,'echo fixture-local-command');
      await post(api,path+'/mcp-permission',{id:card.id,allow:true,remember:true},400);
      await post(api,path+'/mcp-permission',{id:card.id,allow:true});
      decided=true;
    }
    if(state.run.status!=='running'){
      assert.equal(state.run.status,'done',state.run.error);
      assert.ok(decided);
      assert.doesNotMatch(JSON.stringify(state),/fixture-local-command/);
      assert.ok(state.messages.some(m=>m.trace?.some(e=>e.kind==='executing')));
      return;
    }
    await new Promise(r=>setTimeout(r,35));
  }
  assert.fail('Command approval timed out');
});
