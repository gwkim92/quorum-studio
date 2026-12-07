import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { classifyDaemonCommand, createDaemonService, daemonTools } from '../lib/daemon-service.js';
import { captureScript } from '../lib/screen-capture.js';

test('classifyDaemonCommand differentiates allow, approve, and blocked/port-conflicting commands', () => {
  assert.equal(classifyDaemonCommand('npm run dev').decision, 'allow');
  assert.equal(classifyDaemonCommand('node server.js', { blockedPorts: [4387] }).decision, 'allow');
  assert.equal(classifyDaemonCommand('PORT=45951 pnpm --filter @beatoz/developer dev', { blockedPorts: [4387] }).decision, 'allow');
  assert.equal(classifyDaemonCommand('PORT=45951 npx next start -p 45951', { blockedPorts: [4387] }).decision, 'allow');
  assert.equal(classifyDaemonCommand('PORT=4387 pnpm --filter @beatoz/developer dev', { blockedPorts: [4387] }).decision, 'deny');
  assert.equal(classifyDaemonCommand('PORT=4387 node server.js', { blockedPorts: [4387] }).decision, 'deny');
  assert.equal(classifyDaemonCommand('sudo node server.js').decision, 'deny');
  assert.equal(classifyDaemonCommand('npm run dev && echo hi').decision, 'approve');
});

test('createDaemonService starts, waits for readyPattern, streams logs, lists, stops, and closes cleanly', async t => {
  const workDir = await mkdtemp(join(tmpdir(), 'quorum-daemon-test-'));
  let apiPort = 0;
  const service = createDaemonService({
    endpoint: () => `http://127.0.0.1:${apiPort}/api/daemon`,
    blockedPorts: () => [apiPort],
  });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  apiPort = srv.address().port;

  let session;
  t.after(async () => {
    await session?.close().catch(() => {});
    await service.closeAll().catch(() => {});
    srv.closeAllConnections?.();
    srv.close();
    await rm(workDir, { recursive: true, force: true });
  });

  const actions = [];
  session = service.open({
    roomId: 'room-1',
    cwd: workDir,
    label: 'test',
    onAction: a => actions.push(a),
  });

  const post = async (tool, args = {}) => {
    const res = await fetch(`http://127.0.0.1:${apiPort}/api/daemon`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${session.token}` },
      body: JSON.stringify({ tool, args }),
    });
    return { status: res.status, body: await res.json() };
  };

  // Write a real script file so `node server.mjs` runs via safe allowlist
  await writeFile(join(workDir, 'server.mjs'), "console.log('SERVER_READY'); setInterval(() => console.log('tick'), 150);\n");

  const started = await post('quorum_daemon_start', {
    name: 'tick',
    command: 'node server.mjs',
    readyPattern: 'SERVER_READY',
    waitMs: 4000,
  });
  assert.equal(started.status, 200, JSON.stringify(started.body));
  assert.equal(started.body.ready, true);
  assert.equal(started.body.status, 'running');
  assert.ok(started.body.pid > 0);
  const id = started.body.id;

  const listRes = await post('quorum_daemon_list');
  assert.equal(listRes.status, 200);
  assert.equal(listRes.body.daemons.length, 1);
  assert.equal(listRes.body.daemons[0].id, id);

  assert.equal(service.listByRoom('room-1').length, 1);

  const logsRes = await post('quorum_daemon_logs', { id, tail: 20 });
  assert.equal(logsRes.status, 200);
  assert.ok(logsRes.body.logs.some(line => line.includes('SERVER_READY')));

  // Custom command requires approval
  const unapproved = await post('quorum_daemon_start', { name: 'custom', command: 'echo hello && sleep 1' });
  assert.equal(unapproved.status, 403);

  const stopped = await post('quorum_daemon_stop', { id });
  assert.equal(stopped.status, 200);
  assert.equal(stopped.body.status, 'exited');
  assert.ok(actions.some(a => a.tool === 'quorum_daemon_start'));
});

test('quorum-mcp bridges quorum_daemon_* tools when QUORUM_DAEMON_URL and TOKEN are set', async t => {
  const workDir = await mkdtemp(join(tmpdir(), 'quorum-daemon-mcp-'));
  let apiPort = 0;
  const service = createDaemonService({
    endpoint: () => `http://127.0.0.1:${apiPort}/api/daemon`,
    blockedPorts: () => [apiPort],
  });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  apiPort = srv.address().port;

  const session = service.open({ roomId: 'r1', cwd: workDir });
  const mcp = spawn(process.execPath, [captureScript], {
    env: { ...process.env, ...session.mcp.env },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  t.after(async () => {
    mcp.kill();
    await session.close();
    srv.closeAllConnections?.();
    srv.close();
    await rm(workDir, { recursive: true, force: true });
  });

  mcp.stdout.setEncoding('utf8');
  const readMsg = () => new Promise((resolve, reject) => {
    let buf = '';
    const onData = chunk => {
      buf += chunk;
      const nl = buf.indexOf('\n');
      if (nl !== -1) { mcp.stdout.off('data', onData); resolve(JSON.parse(buf.slice(0, nl))); }
    };
    mcp.stdout.on('data', onData);
    mcp.once('error', reject);
  });

  mcp.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list', params: {} }) + '\n');
  const list = await readMsg();
  assert.deepEqual(list.result.tools.map(x => x.name), [...daemonTools]);

  mcp.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'quorum_daemon_list', arguments: {} } }) + '\n');
  const call = await readMsg();
  assert.match(call.result.content[0].text, /실행 중인 백그라운드 프로세스가 없습니다/);
});
