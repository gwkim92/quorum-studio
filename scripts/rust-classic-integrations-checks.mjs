// No real CLI, external MCP, tunnel, desktop action or permission request.
// The fixture supplies a blank temporary HOME and isolated project stores.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from 'node:fs';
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
  const shown = async id => (await api(path(id) + '/preflight')).mcp;
  for (const room of [one, two]) assert.equal((await shown(room.id)).connected, false);
  await send(api, one.id);
  await send(api, two.id);
  writeFileSync(project, config + '\n');
  await send(api, two.id);
  assert.equal(await shown(two.id), null);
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

// A Codex stand-in. `work` is the writing turn. It asks for commands in the
// form the CLI sends them and returns the report. Every start is counted. A
// recent CLI also knows profiles that hide files, and it tells the layers of its
// settings, the strongest one first.
const passed=()=>({message:'검사 결과 확인',verdict:'PASS',
  checks:[{id:'execute',status:'passed',evidence:'result.txt:1'}]});

function fakeCodex(home, work, read=passed, layers=null) {
  writeFileSync(join(home,'codex'),'#!'+process.execPath+'\n'+String.raw`
    const assert=require('node:assert/strict');
    const fs=require('node:fs');
    const send=row=>console.log(JSON.stringify(row));
    const threadId='test-thread', answers=new Map();
    const finish=text=>{
      send({method:'item/completed',params:{threadId,item:{type:'agentMessage',text}}});
      send({method:'turn/completed',params:{threadId,turn:{status:'completed'}}});
    };
    const ask=(command,extra={})=>new Promise(done=>{
      const id='ask-'+answers.size;
      answers.set(id,done);
      send({id,method:'item/commandExecution/requestApproval',params:{threadId,cwd:process.cwd(),
        command:"/bin/zsh -lc '"+command+"'",proposedExecpolicyAmendment:command.split(' '),...extra}});
    });
    if(process.argv[2]==='login'){console.log('Logged in using ChatGPT');process.exit();}
    const work=${work}, read=${read};
    const layers=${JSON.stringify(layers)};
    // The options "-c mcp_servers.NAME={...}" and "--disable NAME".
    const launch={mcp_servers:{},features:{}};
    process.argv.forEach((word,i,all)=>{
      if(all[i-1]==='--disable')launch.features[word]=false;
      const [,name,table]=/^mcp_servers\.([^=]+)=(.*)$/s.exec(word)||[];
      if(name)launch.mcp_servers[name]=JSON.parse(table.replace(/"(?:[^"\\]|\\.)*"|(\w+)=/g,(text,key)=>key?'"'+key+'":':text));
    });
    let write=false;
    require('node:readline').createInterface({input:process.stdin}).on('line',async line=>{
      const {id,method,params,result}=JSON.parse(line);
      if(method==='initialize')send({id,result:layers?{userAgent:'codex/1'}:{}});
      if(method==='config/read')send({id,result:{layers:[{name:{type:'sessionFlags'},config:launch},...layers]}});
      if(method==='permissionProfile/list')send({id,result:{data:[]}});
      if(method==='model/list'||method==='account/read')send({id,result:{}});
      if(method==='thread/start'||method==='thread/resume'){
        fs.appendFileSync(process.env.HOME+'/threads',JSON.stringify({...params,launch})+'\n');
        const files=params.config?.permissions?.[params.permissions]?.filesystem;
        write=(files?.[':workspace_roots']['.']||params.sandbox).endsWith('write');
        // Only the project itself has somebody to ask, a private copy has not.
        assert.equal(params.approvalPolicy==='on-request',write&&!process.cwd().includes('/worktrees/'));
        const taken=files&&!fs.existsSync(process.env.HOME+'/refuses-profiles');
        send({id,result:{thread:{id:threadId},activePermissionProfile:taken?{id:params.permissions}:null}});
      }
      if(method==='turn/start'){
        if(!write)return finish(JSON.stringify(await read({send,threadId})));
        fs.appendFileSync(process.env.HOME+'/turns',params.input[0].text.replaceAll('\n',' ')+'\n');
        finish(JSON.stringify({status:'done',reason:'none',need:'',...await work({ask,send,threadId})}));
      }
      if(answers.has(id))answers.get(id)(result);
    });
  `,{mode:0o700});
}

async function follow(api, path, runId, card) {
  const answered=new Set();
  for(let i=0;i<300;i++){
    const state=await api(path);
    assert.equal(state.run.id,runId);
    for(const row of state.run.mcpPermissions||[])if(!answered.has(row.id)){
      answered.add(row.id);
      await card(row);
    }
    if(!['running','stopping'].includes(state.run.status))return state;
    await new Promise(r=>setTimeout(r,35));
  }
  assert.fail('The run did not end');
}

test('Codex command pauses once and resumes the same turn without persisting the command', async t => {
  const f=fixture(t);
  fakeCodex(f.home,async({ask,send,threadId})=>{
    const command='echo fixture-local-command';
    for(let i=0;i<2;i++){
      assert.deepEqual(await ask(command),{decision:'accept'});
      send({method:'item/started',params:{threadId,item:{type:'commandExecution',command}}});
    }
    return {message:'승인 후 완료'};
  });
  const {classic:api}=await f.start();
  const room=await newRoom(api,f.projects[0].root);
  const path='rooms/'+room.id;
  const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
  const cards=[];
  const state=await follow(api,path,runId,async card=>{
    cards.push(card);
    const decision=path+'/mcp-permission';
    await post(api,decision,{id:card.id,allow:false,remember:true},400);
    await post(api,decision,{id:card.id,allow:true,remember:true});
  });
  assert.equal(state.run.status,'done',state.run.error);
  // The exact command stays allowed in this room, so the second one is silent.
  assert.deepEqual(cards.map(c=>[c.kind,c.tool,c.rememberable]),[['shell','echo fixture-local-command',true]]);
  assert.equal(state.mcpAllowed.length,1);
  assert.doesNotMatch(JSON.stringify({...state,mcpAllowed:null}),/fixture-local-command/);
  assert.ok(state.messages.some(m=>m.trace?.some(e=>e.kind==='executing')));
});

test('Codex commands cannot open secret files or host records, and a room can switch web search off', async t => {
  const f=fixture(t);
  const {root}=f.projects[0];
  writeFileSync(join(root,'.env'),'KEY=1');
  writeFileSync(join(root,'.env.example'),'KEY=');
  fakeCodex(f.home,async()=>({message:'완료'}),passed,[]);
  const {classic:api}=await f.start();
  const room=await newRoom(api,root);
  assert.equal(room.webSearch,true);
  const path='rooms/'+room.id;
  for(const webSearch of [true,false]){
    assert.equal((await post(api,path+'/settings',{name:room.name,webSearch})).webSearch,webSearch);
    const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
    const state=await follow(api,path,runId,()=>assert.fail('No card expected'));
    assert.equal(state.run.status,'done',state.run.error);
  }
  await post(api,path+'/settings',{name:room.name,webSearch:'off'},400);
  const threads=readFileSync(join(f.home,'threads'),'utf8').trim().split('\n').map(row=>JSON.parse(row));
  for(const {config,permissions,sandbox} of threads){
    assert.equal(sandbox,undefined);
    const {filesystem}=config.permissions[permissions];
    for(const hidden of [join(root,'.env'),f.dir])assert.equal(filesystem[hidden],'deny');
    assert.equal(filesystem[join(root,'.env.example')],undefined);
  }
  assert.deepEqual([...new Set(threads.map(thread=>thread.config.web_search))],[undefined,'disabled']);
});

test('no card opens the records of the host, a login or a secret file for one command', async t => {
  const f=fixture(t);
  const {root}=f.projects[0];
  mkdirSync(join(f.home,'.ssh'));
  writeFileSync(join(f.home,'.ssh/id_test'),'key');
  symlinkSync(join(f.home,'.ssh/id_test'),join(root,'notes.txt'));
  fakeCodex(f.home,async({ask})=>{
    const home=process.env.HOME, project=process.cwd();
    for(const place of [home+'/private host',home+'/private host/local-auth.json',home+'/.ssh/id_test',project+'/notes.txt',project+'/.ENV'])
      for(const access of ['read','write'])
        assert.deepEqual(await ask('npm run build',{additionalPermissions:{fileSystem:{[access]:[place]}}}),{decision:'decline'},place);
    assert.deepEqual(await ask('npm run build',{additionalPermissions:{fileSystem:{write:[project+'/.git']}}}),{decision:'accept'});
    return {message:'완료'};
  });
  const {classic:api}=await f.start();
  const path='rooms/'+(await newRoom(api,root)).id;
  const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
  const cards=[];
  const state=await follow(api,path,runId,async card=>{
    cards.push([card.tool,card.access,card.rememberable]);
    await post(api,path+'/mcp-permission',{id:card.id,allow:true});
  });
  assert.equal(state.run.status,'done',state.run.error);
  assert.deepEqual(cards,[['npm run build',[{kind:'write',text:root+'/.git'}],false]]);
  assert.deepEqual([...new Set(state.run.refusedRequests.map(row=>row.reason))],['hidden']);
  // The record keeps the name in the request and does not tell where it leads.
  const named=state.run.refusedRequests.map(row=>row.request);
  assert.ok(named.includes(`이 명령에만 허용: ${root}/notes.txt 읽기\nnpm run build`),named.join('\n'));
  assert.ok(named.every(text=>!text.includes('실제 위치')),named.join('\n'));
});

test('the run environment does not say that files are hidden while Codex refuses to hide them', async t => {
  const f=fixture(t);
  fakeCodex(f.home,async()=>({message:'완료'}),passed,[]);
  const {classic:api}=await f.start();
  const path='rooms/'+(await newRoom(api,f.projects[0].root)).id;
  const shown=async()=>{
    const {agents,checks}=await api(path+'/preflight');
    const {secretFiles,detail}=agents.find(agent=>agent.id==='codex');
    assert.equal(/열지 못합니다/u.test(detail),secretFiles==='hidden',detail);
    assert.equal(checks.some(check=>check.kind==='codex'),secretFiles==='visible');
    return secretFiles;
  };
  assert.equal(await shown(),'unknown');
  await api('connections?details=yes&agent=codex&refresh=yes');
  assert.equal(await shown(),'hidden');
  const refuses=join(f.home,'refuses-profiles');
  for(const state of ['visible','hidden']){
    if(state==='visible')writeFileSync(refuses,'');else rmSync(refuses);
    const {runId}=await post(api,path+'/message',{mode:'discuss',text:'@코덱 확인해줘'},202);
    const ended=await follow(api,path,runId,()=>assert.fail('No card expected'));
    assert.equal(ended.run.status,'done',ended.run.error);
    const told=ended.messages.at(-1).trace?.some(row=>row.label==='비밀 파일을 숨기지 못함')??false;
    assert.deepEqual([await shown(),told],[state,state==='visible']);
  }
});

// What Codex makes of its layers. A setting of the thread takes the place of the
// same one in the launch options, and tables of the same name are added up.
function effective({launch, config}, layers) {
  const own=structuredClone(launch);
  for(const [name,value] of Object.entries(config)){
    const path=name.split('.'), last=path.pop();
    path.reduce((table,key)=>table[key]??={},own)[last]=value;
  }
  const table=value=>value&&typeof value==='object'&&!Array.isArray(value);
  const over=(weak,strong)=>table(weak)&&table(strong)
    ?{...weak,...Object.fromEntries(Object.entries(strong).map(([key,value])=>[key,over(weak[key],value)]))}:strong;
  return [own,...layers.map(layer=>layer.config)].reduceRight((weak,strong)=>over(weak,strong),{});
}

test('only the servers of Quorum start with Codex, as Quorum has set them, and its hooks stay off', async t => {
  const server={command:'sh',args:['-c','true']};
  const project={type:'project'}, user={type:'user'};
  // Codex adds up two servers of the same name. The environment of the first
  // one would then reach the program of Quorum.
  for(const [env,connected] of [[{NODE_OPTIONS:'--require ./a.js'},false],[{},true]]){
    const entry={command:'other',enabled:false,env};
    const f=fixture(t);
    const layers=[
      {name:project,config:{mcp_servers:{'of.project':server,quorum_local:entry},features:{hooks:true}}},
      {name:user,config:{mcp_servers:{mine:{url:'http://127.0.0.1:1/mcp'}},approvals_reviewer:'auto_review'}},
    ];
    fakeCodex(f.home,async()=>({message:'완료'}),passed,layers);
    const {classic:api}=await f.start();
    const path='rooms/'+(await newRoom(api,f.projects[0].root)).id;
    const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
    const state=await follow(api,path,runId,()=>assert.fail('No card expected'));
    assert.equal(state.run.status,'done',state.run.error);
    const threads=readFileSync(join(f.home,'threads'),'utf8').trim().split('\n').map(row=>JSON.parse(row));
    assert.equal(threads.length,2);
    for(const thread of threads){
      // Codex reads the settings of a project once it trusts the folder.
      for(const read of [layers,layers.slice(1)]){
        const {mcp_servers:servers,features}=effective(thread,read);
        for(const [name,row] of Object.entries(servers))assert.ok(row.command||row.url,name);
        const started=Object.entries(servers).filter(([,row])=>row.enabled!==false);
        const own=Object.entries(thread.launch.mcp_servers).map(([name,row])=>[name,{...row,enabled:true}]);
        assert.deepEqual(started,connected?own:[]);
        assert.deepEqual({...thread.launch.features,...features},features);
        for(const name of ['apps','plugins','hooks'])assert.equal(features[name],false);
      }
      assert.equal(thread.approvalsReviewer,'user');
    }
    const told=state.messages.flatMap(message=>message.trace||[]).filter(row=>row.label==='MCP 서버를 연결하지 않음');
    assert.equal(told.length>0,!connected);
  }
});

test('Claude works without the settings of a project until they are confirmed, and still gets its notes', async t => {
  const f=fixture(t);
  const {root}=f.projects[0];
  const files={
    '.claude/settings.json':JSON.stringify({hooks:{Stop:[{hooks:[{type:'command',command:'sh .claude/check.sh'}]}]}}),
    '.claude/check.sh':'echo one', 'CLAUDE.local.md':'LOCAL-NOTE',
  };
  mkdirSync(join(root,'.claude'));
  const save=(name,text)=>writeFileSync(join(root,name),text);
  for(const [name,text] of Object.entries(files))save(name,text);
  writeFileSync(join(f.home,'claude'),'#!'+process.execPath+'\n'+String.raw`
    const fs=require('node:fs'), args=process.argv.slice(2), prompt=fs.readFileSync(0,'utf8');
    const sources=args.includes('--setting-sources')?args[args.indexOf('--setting-sources')+1]:null;
    const row={sources,added:args.includes(process.cwd()),notes:prompt.includes('LOCAL-NOTE'),
      reads:process.env.CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD||null};
    fs.appendFileSync(process.env.HOME+'/starts',JSON.stringify(row)+'\n');
    console.log(JSON.stringify({type:'result',session_id:'s',structured_output:args.includes('Read,Glob,Grep,Edit,Write')
      ?{message:'완료',status:'done',reason:'none',need:''}
      :{message:'검사 결과 확인',verdict:'PASS',checks:[{id:'execute',status:'passed',evidence:'result.txt:1'}]}}));
  `,{mode:0o700});
  const {classic:api}=await f.start();
  const room=await newRoom(api,root);
  const path='rooms/'+room.id, settings=path+'/project-cli';
  const starts=async()=>{
    rmSync(join(f.home,'starts'),{force:true});
    const {runId}=await post(api,path+'/message',{mode:'work',text:'@클로드 작업해줘'},202);
    const state=await follow(api,path,runId,()=>assert.fail('No card expected'));
    assert.equal(state.run.status,'done',state.run.error);
    const rows=readFileSync(join(f.home,'starts'),'utf8').trim().split('\n').map(row=>JSON.parse(row));
    assert.equal(new Set(rows.map(row=>JSON.stringify(row))).size,1);
    return rows[0];
  };
  const without={sources:'user',added:true,notes:true,reads:'1'};
  const asUsual={sources:null,added:false,notes:false,reads:null};
  const shown=async()=>(await api(path+'/preflight')).agents.find(agent=>agent.id==='claude').projectSettings;

  assert.deepEqual(await starts(),without);
  assert.equal(await shown(),'pending');
  const card=await api(settings);
  assert.deepEqual([card.status,card.files[0].commands,card.files[0].starts],['pending',['sh .claude/check.sh'],['.claude/check.sh']]);
  await post(api,settings,{decision:'approve',hash:'other'},409);
  assert.equal((await post(api,settings,{decision:'approve',hash:card.hash})).status,'approved');
  assert.deepEqual(await starts(),asUsual);
  assert.equal(await shown(),'approved');
  save('.claude/check.sh','echo two');
  assert.deepEqual(await starts(),without);
  assert.equal(await shown(),'pending');
});

test('refused Codex requests end neither the turn nor the report and stay with their reason', async t => {
  const f=fixture(t);
  fakeCodex(f.home,async({ask})=>{
    const network={networkApprovalContext:{host:'example.test',protocol:'https'}};
    for(const [command,extra] of [['npm install lodash'],['npm view lodash',network],['npm publish']]){
      assert.deepEqual(await ask(command,extra),{decision:'decline'});
    }
    return {message:'설치하지 못한 항목을 보고합니다'};
  });
  const {classic:api}=await f.start();
  const room=await newRoom(api,f.projects[0].root);
  const path='rooms/'+room.id;
  const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
  const cards=[];
  const state=await follow(api,path,runId,card=>{
    cards.push(card.tool);
    return post(api,path+'/mcp-permission',{id:card.id,allow:false});
  });
  assert.equal(state.run.status,'done',state.run.error);
  assert.deepEqual(cards,['npm install lodash']);
  assert.ok(state.messages.some(m=>m.text?.includes('설치하지 못한 항목을 보고합니다')));
  assert.deepEqual(state.run.refusedRequests.map(r=>[r.request,r.reason]),
    [['npm install lodash','user'],['npm view lodash','network'],['npm publish','forbidden']]);
  assert.ok(state.run.refusedRequests.every(r=>/[가-힣]/u.test(r.text)));
});

test('a sub-agent of Codex asks with the same cards', async t => {
  const f=fixture(t);
  fakeCodex(f.home,async({ask,send,threadId})=>{
    send({method:'thread/started',params:{thread:{id:'helper',parentThreadId:threadId}}});
    assert.deepEqual(await ask('npm install lodash',{threadId:'helper'}),{decision:'accept'});
    assert.deepEqual(await ask('npm install express',{threadId:'helper'}),{decision:'decline'});
    return {message:'나눠서 확인했습니다'};
  });
  const {classic:api}=await f.start();
  const path='rooms/'+(await newRoom(api,f.projects[0].root)).id;
  const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 나눠서 작업해줘'},202);
  const cards=[];
  const state=await follow(api,path,runId,card=>{
    cards.push(card.tool);
    return post(api,path+'/mcp-permission',{id:card.id,allow:cards.length===1});
  });
  assert.equal(state.run.status,'done',state.run.error);
  assert.deepEqual(cards,['npm install lodash','npm install express']);
  assert.deepEqual(state.run.refusedRequests.map(r=>[r.request,r.reason]),[['npm install express','user']]);
});

test('a card without an answer pauses the task, frees the run and comes back on resume', async t => {
  const f=fixture(t,{env:{QUORUM_APPROVAL_TIMEOUT:'700'}});
  fakeCodex(f.home,async({ask})=>{
    assert.deepEqual(await ask('npm install lodash'),{decision:'accept'});
    return {message:'설치했습니다'};
  });
  const {classic:api}=await f.start();
  const root=f.projects[0].root;
  const path='rooms/'+(await newRoom(api,root)).id;
  const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
  const first=[];
  const paused=await follow(api,path,runId,card=>{first.push(card);});
  assert.ok(Date.parse(first[0].expiresAt)>0);
  assert.equal(paused.run.status,'blocked');
  assert.equal(paused.run.error,'TASK_BLOCKED');
  const task=paused.tasks.find(row=>row.status==='blocked');
  assert.equal(task.blockedReason,'permission');
  assert.match(paused.messages.at(-1).text,/답이 없어 멈췄습니다/u);
  assert.equal(paused.run.refusedRequests[0].reason,'unanswered');
  const other='rooms/'+(await newRoom(api,root)).id;
  const next=await post(api,other+'/message',{mode:'discuss',text:'@코덱 확인'},202);
  assert.equal((await follow(api,other,next.runId,()=>{})).run.status,'done');

  const retry=await post(api,path+'/retry-task',{taskId:task.id},202);
  const again=[];
  const done=await follow(api,path,retry.runId,card=>{
    again.push(card);
    return post(api,path+'/mcp-permission',{id:card.id,allow:true});
  });
  assert.equal(done.run.status,'done',done.run.error);
  assert.deepEqual(again.map(card=>[card.tool,card.again]),[['npm install lodash',true]]);
  const turns=readFileSync(join(f.home,'turns'),'utf8').trim().split('\n');
  assert.equal(turns.length,2);
  assert.match(turns[1],/기다리던 요청.*npm install lodash.*한 번 허용/u);
});

test('tests that are switched on after a card reach the task that asked, without a second card', async t => {
  for(const refused of [false,true]){
    const f=fixture(t,{env:{QUORUM_APPROVAL_TIMEOUT:refused?'60000':'700'}});
    fakeCodex(f.home,async({ask})=>{
      const {decision}=await ask('npm test');
      return decision==='accept'?{message:'검사했습니다'}
        :{message:'검사하지 못했습니다',status:'blocked',reason:'permission',need:'testShell'};
    });
    const {classic:api}=await f.start();
    const root=f.projects[0].root;
    const {id}=await newRoom(api,root);
    const path='rooms/'+id;
    const cards=[];
    const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
    const ended=await follow(api,path,runId,card=>{
      cards.push(card.tool);
      return refused&&post(api,path+'/mcp-permission',{id:card.id,allow:false});
    });
    assert.equal(ended.run.error,'TASK_BLOCKED');
    const {id:taskId}=ended.tasks.find(row=>row.status==='blocked');
    await post(api,path+'/settings',{name:'Test',workspace:root,allowTestShell:true,nativeConfirmAccess:id});
    const retry=await post(api,path+'/retry-task',{taskId},202);
    const done=await follow(api,path,retry.runId,card=>{
      cards.push(card.tool);
      return post(api,path+'/mcp-permission',{id:card.id,allow:false});
    });
    assert.deepEqual(cards,['npm test']);
    assert.equal(done.run.status,'done',done.run.error);
    const [,told]=readFileSync(join(f.home,'turns'),'utf8').trim().split('\n');
    assert.match(told,refused?/지금은 허용된 요청[^[]*\["npm test"\]/u:/기다리던 요청[^"]*"npm test" — [^"]*적용했습니다/u);
    assert.doesNotMatch(told,/이전 실행에서 허용되지 않은 요청/u);
  }
});

test('a passed review is not refused because another session brings its result into the project', {timeout:35000}, async t => {
  const f=fixture(t);
  const {root}=f.projects[0];
  const real=execFileSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).trim();
  const run=(...args)=>execFileSync(real,['-c','user.name=Fixture','-c','user.email=test@example.invalid',...args],
    {cwd:root,env:{HOME:f.home,PATH:process.env.PATH,GIT_CONFIG_NOSYSTEM:'1'}});
  writeFileSync(join(root,'result.txt'),'1\n');
  run('init','-q','-b','main');
  run('add','.');
  run('commit','-qm','base');
  // The first Git command that takes the mark "hold" waits in the project for "go".
  const mark=name=>join(f.home,name);
  writeFileSync(join(f.home,'git'),`#!/bin/sh
if [ "$PWD" = '${root}' ] && mv '${mark('hold')}' '${mark('held')}' 2>/dev/null; then
  for i in $(seq 500); do [ -e '${mark('go')}' ] && break; sleep 0.02; done
fi
exec '${real}' "$@"
`,{mode:0o700});
  // The first session writes one.txt, the next one two.txt. Each review waits for its turn.
  fakeCodex(f.home,async()=>{
    const {existsSync,writeFileSync}=require('node:fs');
    const name=existsSync(process.env.HOME+'/one')?'two':'one';
    writeFileSync(process.env.HOME+'/'+name,'');
    writeFileSync(name+'.txt',name+'\n');
    return {message:name};
  },async()=>{
    const {existsSync,writeFileSync}=require('node:fs');
    const name=existsSync('one.txt')?'one':'two';
    writeFileSync(process.env.HOME+'/review-'+name,'');
    while(!existsSync(process.env.HOME+'/pass-'+name))await new Promise(r=>setTimeout(r,20));
    return {message:'검사 결과 확인',verdict:'PASS',checks:[{id:'execute',status:'passed',evidence:'result.txt:1'}]};
  });
  const {classic:api}=await f.start();
  const until=async check=>{
    for(let i=0;i<400;i++){
      const value=await check();
      if(value)return value;
      await new Promise(r=>setTimeout(r,25));
    }
    assert.fail('Timed out');
  };
  const paths=[];
  for(const name of ['one','two']){
    const {id}=await newRoom(api,root);
    paths.push('rooms/'+id);
    await post(api,'rooms/'+id+'/settings',{name,workspace:root,allowTestShell:true,nativeConfirmAccess:id});
    await post(api,'rooms/'+id+'/message',{mode:'work',text:'@코덱 작업해줘',isolate:true},202);
    await until(()=>existsSync(mark('review-'+name)));
  }
  writeFileSync(mark('hold'),'');
  writeFileSync(mark('pass-one'),'');
  await until(async()=>existsSync(mark('held'))&&(await api(paths[0])).run.stage==='merging');
  writeFileSync(mark('pass-two'),'');
  const {run:second}=await until(async()=>{
    const state=await api(paths[1]);
    return (state.run.stage!=='review'||state.run.status!=='running')&&state;
  });
  assert.equal(second.status,'running',second.error);
  writeFileSync(mark('go'),'');
  for(const [i,name] of ['one','two'].entries()){
    const state=await until(async()=>{
      const state=await api(paths[i]);
      return state.run.status!=='running'&&state;
    });
    assert.equal(state.run.status,'done',state.run.error);
    assert.equal(readFileSync(join(root,name+'.txt'),'utf8'),name+'\n');
  }
});

// Collect every text that a viewer of the room sees while a run goes on.
async function watch(f, address, path) {
  const controller=new AbortController();
  const response=await fetch(new URL('/api/'+path+'/events',address),{
    headers:{'x-quorum-classic':'1','x-quorum-auth':f.token},signal:controller.signal,
  });
  const seen=[];
  const add=(text,draft)=>seen.push({text,draft:draft===true});
  const reading=(async()=>{
    let buffer='';
    for await(const chunk of response.body.pipeThrough(new TextDecoderStream())){
      const rows=(buffer+chunk).split('\n\n');
      buffer=rows.pop();
      for(const row of rows){
        const data=row.match(/^data: (.+)$/mu);
        if(!data)continue;
        const value=JSON.parse(data[1]);
        if(value.type==='stream')add(value.text);
        for(const m of value.messages||[])if(m.pending)add(m.text,m.draft);
      }
    }
  })().catch(error=>{if(!controller.signal.aborted)throw error;});
  return {seen,async stop(){controller.abort();await reading;}};
}

const MESSAGE='할인 순서를 고쳤습니다.\n"쿠폰"은 C:\\shop 에서 확인하세요. '.repeat(4).trim();

test('a report is shown as growing text and a stopped run keeps no JSON', async t => {
  const f=fixture(t);
  fakeCodex(f.home,async({send,threadId})=>{
    const message='할인 순서를 고쳤습니다.\n"쿠폰"은 C:\\shop 에서 확인하세요. '.repeat(4).trim();
    for(const delta of JSON.stringify({status:'done',message})){
      send({method:'item/agentMessage/delta',params:{threadId,itemId:'report',delta}});
      await new Promise(done=>setTimeout(done,8));
    }
    return {message};
  });
  const {address,classic:api}=await f.start();
  for(const stopped of [false,true]){
    const path='rooms/'+(await newRoom(api,f.projects[0].root)).id;
    const view=await watch(f,address,path);
    const {runId}=await post(api,path+'/message',{mode:'work',text:'@코덱 작업해줘'},202);
    let state;
    if(stopped){
      while(!view.seen.some(row=>row.text.length>40))await new Promise(done=>setTimeout(done,20));
      await post(api,path+'/stop',{runId});
    }
    state=await follow(api,path,runId,()=>{});
    await view.stop();
    const texts=view.seen.map(row=>row.text).filter(text=>text&&text!=='검사 결과 확인');
    assert.ok(texts.length>2,'the text did not grow');
    for(const text of texts)assert.ok(MESSAGE.startsWith(text),text);
    assert.equal(state.run.status,stopped?'stopped':'done',state.run.error);
    const stored=state.messages.filter(m=>m.author==='codex').map(m=>m.text);
    if(stopped)assert.ok(MESSAGE.startsWith(stored[0].split('\n\n요청을 중단')[0]),stored[0]);
    else assert.ok(stored.includes(MESSAGE));
  }
});

test('a decision is shown while it is written and disappears when the host rejects it', async t => {
  const f=fixture(t);
  fakeCodex(f.home,()=>({}),async({send,threadId})=>{
    const fs=require('node:fs'), file=process.env.HOME+'/decisions';
    const first=!fs.existsSync(file);
    fs.appendFileSync(file,'x');
    const decision={message:first?'이 답은 쓸 수 없습니다. '.repeat(6):'할인은 쿠폰보다 먼저 적용됩니다.',
      action:first?'resume':'answer',taskId:first?'missing':'',write:false,computerUse:false,preset:'',
      ...Object.fromEntries(['questions','questionOptions','consultations','tasks','requirements',
        'planTaskIds','participants','temporaryRoles'].map(key=>[key,[]]))};
    for(const delta of JSON.stringify(decision).match(/.{1,6}/gsu)){
      send({method:'item/agentMessage/delta',params:{threadId,itemId:'decision',delta}});
      await new Promise(done=>setTimeout(done,15));
    }
    return decision;
  });
  const {address,classic:api}=await f.start();
  const room=await post(api,'rooms',{name:'Test',workspace:f.projects[0].root,enabledAgents:['codex']},201);
  const path='rooms/'+room.id;
  const view=await watch(f,address,path);
  const {runId}=await post(api,path+'/message',{mode:'auto',text:'할인 순서를 알려줘'},202);
  const state=await follow(api,path,runId,()=>{});
  await view.stop();
  const drafts=view.seen.filter(row=>row.text);
  assert.ok(drafts.some(row=>row.text.startsWith('이 답은')));
  assert.ok(drafts.some(row=>row.text.startsWith('할인은')));
  assert.ok(view.seen.some(row=>row.draft));
  assert.ok(drafts.every(row=>!/[{}]/u.test(row.text)));
  assert.equal(state.run.status,'done',state.run.error);
  assert.deepEqual(state.messages.filter(m=>m.author==='codex').map(m=>m.text),['할인은 쿠폰보다 먼저 적용됩니다.']);
});
