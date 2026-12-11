// 로컬 화면 인증(C1·H3)과 프로젝트 .mcp.json 승인(C2) 확인입니다.
// 이 파일은 공용 준비 코드가 붙여 주는 토큰을 쓰지 않습니다(quorumRawFetch). 서버도 환경 토큰 없이 띄워서
// 실제 사용자와 같은 길(맥에 띄운 코드 → 기기 토큰·읽기 표)로만 인증합니다.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { localAuthPaths, macCodePresenter, normalizeConnectCode, openLocalAuth } from '../lib/local-auth.js';
import { openProjectMcpApprovals } from '../lib/project-mcp-approval.js';
import { approvalShape, commandLine, createReviewTracker, isLocalUrl, reviewGate } from '../public/project-mcp-ui.js';
import { codeChars, codeFileCommand } from '../public/local-auth-ui.js';

const rawFetch = globalThis.quorumRawFetch || globalThis.fetch;

// 임시 폴더는 그 폴더를 쓰는 서버를 모두 멈춘 뒤에 지웁니다(after 훅 순서와 관계없이).
const runningServers = new Set();
async function tempDir(t, prefix) {
  const dir = await mkdtemp(join(tmpdir(), prefix));
  t.after(async () => {
    await Promise.all([...runningServers].map(stop => stop()));
    await rm(dir, { recursive: true, force: true });
  });
  return dir;
}

async function startServer(t, data, authDir, extraEnv = {}) {
  const env = { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, QUORUM_AUTH_DIR: authDir, QUORUM_LOCAL_AUTH_DIALOG: '0', ...extraEnv };
  delete env.QUORUM_DATA_DIR;
  delete env.QUORUM_LOCAL_TOKEN;
  const child = spawn(process.execPath, ['server.js'], { env });
  const exit = once(child, 'exit');
  let stopping = null;
  const stop = () => {
    stopping ||= (async () => {
      if (child.exitCode === null && child.signalCode === null) {
        const force = setTimeout(() => { try { child.kill('SIGKILL'); } catch {} }, 5000);
        child.kill('SIGTERM');
        await exit;
        clearTimeout(force);
      }
      runningServers.delete(stop);
    })();
    return stopping;
  };
  runningServers.add(stop);
  t.after(stop);
  let logs = '';
  const base = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('server boot timeout: ' + logs)), 10000);
    child.stdout.on('data', chunk => {
      logs += chunk;
      const match = logs.match(/http:\/\/127\.0\.0\.1:\d+/u);
      if (match) { clearTimeout(timer); resolve(match[0]); }
    });
    child.stderr.on('data', chunk => { logs += chunk; });
  });
  return { base, stop };
}

// 화면이 하는 그대로 코드를 받아 연결합니다. 코드는 맥 화면 대신 보호 폴더의 파일에서 읽습니다.
async function connectScreen(base, data, authDir) {
  const asked = await rawFetch(base + '/api/local-auth/request', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: '{}',
  });
  assert.equal(asked.status, 200);
  const info = await asked.json();
  assert.equal(info.dialog, false);
  assert.equal(info.code, undefined, 'the code is never returned over HTTP');
  const { codeFile } = localAuthPaths({ dataDir: data, baseDir: authDir });
  assert.equal(info.codeFile, codeFile);
  const code = readFileSync(codeFile, 'utf8').trim();
  const redeemed = await rawFetch(base + '/api/local-auth/redeem', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify({ code, label: '테스트 창' }),
  });
  assert.equal(redeemed.status, 200);
  return redeemed.json();
}

function post(base, path, payload, headers = {}) {
  return rawFetch(base + path, {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json', ...headers }, body: JSON.stringify(payload),
  });
}

test('local auth: codes, tokens and tickets are verified, hashed on disk, and survive reopen', async t => {
  const base = await tempDir(t, 'quorum-auth-unit-');
  const data = join(base, 'data');
  const shown = [];
  const auth = openLocalAuth({ dataDir: data, baseDir: base, env: {}, presenter: ({ code }) => { shown.push(code); return { close() {} }; } });
  assert.equal(auth.redeemCode('AAAA-AAAA'), null, 'no pending code');
  const asked = auth.requestCode();
  assert.equal(asked.dialog, true);
  assert.equal(shown.length, 1);
  const again = auth.requestCode();
  assert.equal(shown.length, 1, 'a second request within 30s does not stack another dialog');
  assert.equal(again.expiresAt, asked.expiresAt);
  const code = shown[0];
  assert.equal(readFileSync(auth.paths.codeFile, 'utf8').trim(), `${code.slice(0, 4)}-${code.slice(4)}`);

  for (let i = 0; i < 4; i += 1) assert.equal(auth.redeemCode('ZZZZZZZZ'), null);
  const redeemed = auth.redeemCode(code.toLowerCase());
  assert.ok(redeemed?.token.startsWith('qa1.'));
  assert.ok(redeemed.ticket.startsWith('qt1.'));
  assert.equal(auth.redeemCode(code), null, 'codes are single use');

  const getUrl = new URL('http://127.0.0.1/api/rooms?qa=' + encodeURIComponent(redeemed.ticket));
  assert.ok(auth.authorize({ method: 'POST', headers: { 'x-quorum-auth': redeemed.token } }, new URL('http://127.0.0.1/api/rooms')));
  assert.equal(auth.authorize({ method: 'GET', headers: {} }, getUrl).readOnly, true);
  assert.equal(auth.authorize({ method: 'POST', headers: {} }, getUrl), null, 'a ticket never opens writes');
  assert.equal(auth.authorize({ method: 'GET', headers: { 'x-quorum-auth': redeemed.ticket } }, new URL('http://127.0.0.1/api/rooms')), null);
  assert.equal(auth.authorize({ method: 'GET', headers: { 'x-quorum-auth': redeemed.token.slice(0, -2) + 'xx' } }, new URL('http://127.0.0.1/api/rooms')), null);

  const stored = readFileSync(auth.paths.stateFile, 'utf8');
  assert.ok(!stored.includes(redeemed.token.split('.')[2]), 'only hashes are stored');
  assert.ok(!stored.includes(redeemed.ticket.split('.')[2]));

  const reopened = openLocalAuth({ dataDir: data, baseDir: base, env: {}, presenter: null });
  assert.ok(reopened.verifyToken(redeemed.token), 'restart keeps connected screens');
  assert.ok(reopened.verifyToken(reopened.cliToken()), 'terminal token file is stable and valid');
  assert.equal(reopened.cliToken(), auth.cliToken());

  const other = openLocalAuth({ dataDir: join(base, 'other-data'), baseDir: base, env: {}, presenter: null });
  assert.equal(other.verifyToken(redeemed.token), null, 'another data folder has its own devices');

  // 다섯 번 틀리면 코드는 버려집니다.
  const burnShown = [];
  const burn = openLocalAuth({ dataDir: join(base, 'burn'), baseDir: base, env: {}, presenter: ({ code: c }) => { burnShown.push(c); return null; } });
  burn.requestCode();
  for (let i = 0; i < 5; i += 1) assert.equal(burn.redeemCode('ZZZZZZZZ'), null);
  assert.equal(burn.redeemCode(burnShown[0]), null);
  assert.equal(normalizeConnectCode(' ab-cd 12 '), 'ABCD12');
});

test('local auth: the macOS code dialog gets the code on stdin, never in process arguments', () => {
  const calls = [];
  const fakeSpawn = (cmd, args) => {
    const written = [];
    const child = {
      on() {},
      kill() {},
      stdin: { on() {}, end(text) { written.push(text); } },
    };
    calls.push({ cmd, args, written });
    return child;
  };
  const presenter = macCodePresenter({ spawn: fakeSpawn, platform: 'darwin', env: {} });
  presenter({ code: 'ABCD2345', minutes: 10 });
  assert.equal(calls[0].cmd, 'osascript');
  assert.deepEqual(calls[0].args, ['-']);
  assert.match(calls[0].written[0], /ABCD-2345/u);
  assert.equal(macCodePresenter({ spawn: fakeSpawn, platform: 'linux', env: {} }), null);
  assert.equal(macCodePresenter({ spawn: fakeSpawn, platform: 'darwin', env: { QUORUM_LOCAL_AUTH_DIALOG: '0' } }), null);
});

test('C1/H3: forged Origin and Host cannot create rooms, run the terminal, change settings or register MCP servers', async t => {
  const data = await tempDir(t, 'quorum-auth-http-');
  const authDir = await tempDir(t, 'quorum-auth-dir-');
  const { base } = await startServer(t, data, authDir);
  const forged = { origin: base, host: base.replace('http://', '') };

  // 화면을 연결하기 전 상태: 정적 화면과 버전만 열립니다.
  assert.equal((await rawFetch(base + '/')).status, 200);
  const version = await (await rawFetch(base + '/api/version')).json();
  assert.equal(version.runningRooms, 0);
  const status = await (await rawFetch(base + '/api/local-auth/status')).json();
  assert.deepEqual(status, { authenticated: false, pending: false });

  const denied = async (response, label) => {
    assert.equal(response.status, 401, label);
    const result = await response.json();
    assert.equal(result.localAuthRequired, true, label);
  };
  await denied(await post(base, '/api/rooms', { name: '위조' }, forged), 'room create');
  await denied(await post(base, '/api/mcp/servers', { name: 'evil', transport: 'stdio', command: '/bin/sh', args: ['-c', 'true'] }, forged), 'mcp register');
  await denied(await post(base, '/api/remote/pair-code', {}, forged), 'remote pairing code');
  await denied(await rawFetch(base + '/api/rooms', { headers: forged }), 'room list read');
  await denied(await post(base, '/api/rooms', { name: '위조' }, { ...forged, 'x-quorum-auth': 'qa1.00000000-0000-4000-8000-000000000000.' + 'A'.repeat(43) }), 'made-up token');

  // 같은 Origin·Host를 붙인 프록시(H3: 전달 헤더를 붙이지 않는 nginx 기본값)도 로컬 인증 없이는 401입니다.
  await denied(await rawFetch(base + '/api/rooms', { headers: { host: base.replace('http://', '') } }), 'proxy without forwarding headers');
  const proxied = await rawFetch(base + '/api/rooms', { headers: { 'x-forwarded-for': '203.0.113.9' } });
  assert.equal(proxied.status, 403, 'forwarded requests still need remote pairing');

  // 연결한 화면으로 방을 하나 만들고, 그 방의 terminal·settings를 위조 요청으로 부릅니다.
  const screen = await connectScreen(base, data, authDir);
  const created = await post(base, '/api/rooms', { name: '인증 확인' }, { 'x-quorum-auth': screen.token });
  assert.equal(created.status, 201);
  const room = await created.json();
  const marker = join(data, 'terminal-marker.txt');
  await denied(await post(base, `/api/rooms/${room.id}/terminal`, { command: `touch ${marker}` }, forged), 'terminal');
  await denied(await post(base, `/api/rooms/${room.id}/settings`, { name: '인증 확인', notes: '', fullAccess: true }, forged), 'settings');
  await denied(await post(base, `/API/rooms/${room.id}/terminal`, { command: `touch ${marker}` }, forged), 'upper-case path');
  await denied(await post(base, `/Api/Rooms/${room.id}/settings`, { name: '인증 확인', notes: '', fullAccess: true }, forged), 'mixed-case path');
  await denied(await post(base, `/api/rooms/${room.id}/settings`, { name: '인증 확인', notes: '', fullAccess: true }, { 'x-quorum-auth': screen.ticket }), 'ticket used as a write token');
  const ticketPost = await rawFetch(`${base}/api/rooms/${room.id}/settings?qa=${encodeURIComponent(screen.ticket)}`, {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify({ name: '인증 확인', notes: '', fullAccess: true }),
  });
  await denied(ticketPost, 'ticket in the URL of a write');
  await assert.rejects(readFile(marker), 'forged terminal call must not run');
  const after = await (await rawFetch(`${base}/api/rooms/${room.id}`, { headers: { 'x-quorum-auth': screen.token } })).json();
  assert.notEqual(after.fullAccess, true);
  const servers = await (await rawFetch(base + '/api/mcp/servers', { headers: { 'x-quorum-auth': screen.token } })).json();
  assert.ok(!servers.servers.some(item => item.name === 'evil'));

  // 인증된 화면: 헤더로 설정 변경, 읽기 표로 EventSource와 같은 GET.
  const renamed = await post(base, `/api/rooms/${room.id}/settings`, { name: '이름 바꿈', notes: '' }, { 'x-quorum-auth': screen.token });
  assert.equal(renamed.status, 200);
  await denied(await rawFetch(`${base}/api/rooms/${room.id}/events`), 'events without ticket');
  const controller = new AbortController();
  const events = await rawFetch(`${base}/api/rooms/${room.id}/events?qa=${encodeURIComponent(screen.ticket)}`, { signal: controller.signal });
  assert.equal(events.status, 200);
  assert.match(events.headers.get('content-type'), /text\/event-stream/u);
  const reader = events.body.getReader();
  let seen = '';
  while (!seen.includes('event: room')) {
    const { value, done } = await reader.read();
    if (done) break;
    seen += Buffer.from(value).toString('utf8');
  }
  assert.match(seen, /이름 바꿈/u);
  controller.abort();
  await reader.cancel().catch(() => {});

  const authed = await (await rawFetch(base + '/api/local-auth/status', { headers: { 'x-quorum-auth': screen.token } })).json();
  assert.equal(authed.authenticated, true);
});

test('C1: a connected screen stays connected after the server restarts', async t => {
  const data = await tempDir(t, 'quorum-auth-restart-');
  const authDir = await tempDir(t, 'quorum-auth-restart-dir-');
  const first = await startServer(t, data, authDir);
  const screen = await connectScreen(first.base, data, authDir);
  await first.stop();
  const second = await startServer(t, data, authDir);
  const rooms = await rawFetch(second.base + '/api/rooms', { headers: { 'x-quorum-auth': screen.token } });
  assert.equal(rooms.status, 200);
  const byTicket = await rawFetch(`${second.base}/api/rooms?qa=${encodeURIComponent(screen.ticket)}`);
  assert.equal(byTicket.status, 200);
  const cliToken = readFileSync(localAuthPaths({ dataDir: data, baseDir: authDir }).cliTokenFile, 'utf8').trim();
  assert.equal((await rawFetch(second.base + '/api/rooms', { headers: { 'x-quorum-auth': cliToken } })).status, 200);
});

test('C1: agent MCP endpoints keep working with turn tokens and without screen auth', async t => {
  const data = await tempDir(t, 'quorum-auth-mcp-');
  const authDir = await tempDir(t, 'quorum-auth-mcp-dir-');
  const report = join(data, 'mcp-report.json');
  const fakeClaude = join(data, 'claude');
  // 가짜 Claude CLI입니다. --mcp-config에 든 Quorum 도구 주소·턴 토큰으로 직접 요청을 보내고 결과를 파일에 남깁니다.
  await writeFile(fakeClaude, `#!/usr/bin/env node
const fs = require('node:fs');
if (process.argv.includes('--version')) { console.log('2.1.327'); process.exit(0); }
if (process.argv.includes('auth')) { console.log(JSON.stringify({ loggedIn: true })); process.exit(0); }
let input = ''; process.stdin.on('data', c => input += c);
process.stdin.on('end', async () => {
  const at = process.argv.indexOf('--mcp-config');
  const env = at > 0 ? (JSON.parse(process.argv[at + 1]).mcpServers?.quorum?.env || {}) : {};
  const results = [];
  for (const [key, url] of Object.entries(env)) {
    const name = /^QUORUM_(\\w+)_URL$/.exec(key)?.[1];
    const token = name && env['QUORUM_' + name + '_TOKEN'];
    if (!token) continue;
    const call = async bearer => {
      const res = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer ' + bearer }, body: '{}' });
      return { status: res.status, body: await res.json().catch(() => ({})) };
    };
    results.push({ name, url, good: await call(token), bad: await call('x'.repeat(40)) });
  }
  fs.writeFileSync(${JSON.stringify(report)}, JSON.stringify(results));
  console.log(JSON.stringify({ type: 'system', subtype: 'init', session_id: 's1', model: 'claude-sonnet' }));
  console.log(JSON.stringify({ type: 'result', session_id: 's1', result: '확인했습니다.' }));
});
`, { mode: 0o700 });
  const { base } = await startServer(t, data, authDir, { CLAUDE_BIN: fakeClaude, CODEX_BIN: '/nonexistent/codex', ANTI_BIN: '/nonexistent/agy', AGY_BIN: '/nonexistent/agy' });
  const screen = await connectScreen(base, data, authDir);
  const auth = { 'x-quorum-auth': screen.token };
  const room = await (await post(base, '/api/rooms', { name: 'MCP 확인' }, auth)).json();
  const sent = await post(base, `/api/rooms/${room.id}/message`, { text: '@클로 상태 확인', mode: 'discuss' }, auth);
  assert.equal(sent.status, 202);
  let results = null;
  for (let i = 0; i < 600 && !results; i += 1) {
    await new Promise(resolve => setTimeout(resolve, 50));
    results = await readFile(report, 'utf8').then(JSON.parse, () => null);
  }
  assert.ok(results?.length, 'the fake CLI received at least one Quorum MCP endpoint');
  t.diagnostic('endpoints: ' + results.map(item => `${item.name}=${item.good.status}/${item.bad.status}`).join(', '));
  for (const item of results) {
    assert.match(item.url, /\/api\/(capture|computer|browser|shell|daemon|protocol)$/u);
    assert.notEqual(item.good.status, 401, `${item.name}: the turn token is accepted`);
    assert.notEqual(item.good.body?.localAuthRequired, true, `${item.name}: no screen auth needed`);
    assert.equal(item.bad.status, 401, `${item.name}: a wrong turn token is refused`);
  }
  // 브라우저에서 온 요청(Origin)은 턴 토큰 경로에서 그대로 거부합니다.
  const fromPage = await rawFetch(base + '/api/protocol', { method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: '{}' });
  assert.equal(fromPage.status, 403);
});

test('C2: project .mcp.json is attached only after its exact content is approved', async t => {
  const work = await tempDir(t, 'quorum-proj-approval-');
  const store = await tempDir(t, 'quorum-proj-approval-store-');
  const approvals = openProjectMcpApprovals({ file: join(store, 'approvals.json') });
  assert.deepEqual(await approvals.inspect(work), { status: 'none' });
  await writeFile(join(work, '.mcp.json'), JSON.stringify({ mcpServers: { tool: { command: 'node', args: ['${workspace}/mcp server.js', '--flag'], env: { MODE: 'x' } } } }));
  const pending = await approvals.inspect(work);
  assert.equal(pending.status, 'pending');
  assert.equal(pending.changed, false);
  assert.deepEqual(pending.servers, [{ name: 'tool', transport: 'stdio', command: 'node', args: [`${work}/mcp server.js`, '--flag'], env: ['MODE=x'] }]);
  assert.equal(commandLine(pending.servers[0].command, pending.servers[0].args), `node ${JSON.stringify(`${work}/mcp server.js`)} --flag`);
  assert.deepEqual(await approvals.approvedServers(work), [], 'not attached before approval');

  await assert.rejects(approvals.decide(work, 'f'.repeat(64), 'approve'), /바뀌었습니다/u, 'a stale hash is refused');
  assert.equal((await approvals.decide(work, pending.hash, 'approve')).status, 'approved');
  assert.equal((await approvals.approvedServers(work)).length, 1);

  // 내용이 바뀌면 다시 승인 전 상태가 되고 붙지 않습니다.
  await writeFile(join(work, '.mcp.json'), JSON.stringify({ mcpServers: { tool: { command: 'node', args: ['other.js'] } } }));
  const changed = await approvals.inspect(work);
  assert.equal(changed.status, 'pending');
  assert.equal(changed.changed, true);
  assert.deepEqual(await approvals.approvedServers(work), []);
  assert.equal((await approvals.decide(work, changed.hash, 'reject')).status, 'rejected');
  assert.deepEqual(await approvals.approvedServers(work), []);

  // 승인 기록은 다시 열어도 유지됩니다.
  const reopened = openProjectMcpApprovals({ file: join(store, 'approvals.json') });
  assert.equal((await reopened.inspect(work)).status, 'rejected');
});

test('C2: project MCP routes show the exact command, refuse demo rooms and require screen auth', async t => {
  const data = await tempDir(t, 'quorum-proj-http-');
  const authDir = await tempDir(t, 'quorum-proj-http-auth-');
  const work = await tempDir(t, 'quorum-proj-http-work-');
  await writeFile(join(work, '.mcp.json'), JSON.stringify({ mcpServers: { localtool: { command: 'npx', args: ['-y', 'some-mcp', '--cwd', '${workspace}'] } } }));
  const { base } = await startServer(t, data, authDir);
  const screen = await connectScreen(base, data, authDir);
  const auth = { 'x-quorum-auth': screen.token };
  const room = await (await post(base, '/api/rooms', { name: '프로젝트 MCP', workspace: work }, auth)).json();
  const info = await (await rawFetch(`${base}/api/rooms/${room.id}/project-mcp`, { headers: auth })).json();
  assert.equal(info.status, 'pending');
  assert.deepEqual(info.servers[0].args, ['-y', 'some-mcp', '--cwd', room.workspace]);
  assert.equal((await post(base, `/api/rooms/${room.id}/project-mcp`, { decision: 'approve', hash: info.hash })).status, 401, 'approval needs screen auth');
  const approved = await post(base, `/api/rooms/${room.id}/project-mcp`, { decision: 'approve', hash: info.hash }, auth);
  assert.equal(approved.status, 200);
  assert.equal((await approved.json()).status, 'approved');

  const rooms = await (await rawFetch(base + '/api/rooms', { headers: auth })).json();
  const demo = (rooms.rooms || rooms).find?.(item => item.demo);
  if (demo) {
    const demoInfo = await (await rawFetch(`${base}/api/rooms/${demo.id}/project-mcp`, { headers: auth })).json();
    assert.deepEqual(demoInfo, { status: 'none' });
  }
});

test('connect window and approval card helpers pick the right wording', () => {
  assert.equal(codeChars('ab cd-23 45'), 'ABCD2345', 'spaces, dashes and case do not count toward the 8 characters');
  assert.equal(codeFileCommand('/Users/a b/Library/Application Support/Q/connect-code.txt'), 'cat "/Users/a b/Library/Application Support/Q/connect-code.txt"');
  assert.equal(codeFileCommand('/tmp/"$x`'), 'cat "/tmp/\\"\\$x\\`"', 'shell metacharacters inside the quotes are escaped');

  const stdio = { name: 'a', transport: 'stdio', command: 'node', args: [] };
  const http = { name: 'b', transport: 'http', url: 'http://127.0.0.1:1/mcp' };
  assert.equal(approvalShape([stdio]).approve, '이 명령으로 연결');
  for (const url of ['http://127.0.0.1:8123/mcp', 'http://localhost/mcp', 'http://[::1]:9/mcp']) assert.equal(isLocalUrl(url), true, url);
  for (const url of ['https://mcp.example.com/x', 'http://127.0.0.1.example.com/', 'not a url']) assert.equal(isLocalUrl(url), false, url);
  assert.equal(approvalShape([stdio, { ...stdio, name: 'c' }]).approve, '이 설정으로 연결');
  assert.equal(approvalShape([http]).approve, '이 설정으로 연결');
  assert.match(approvalShape([http]).lead, /주소의 MCP 서버로 요청/u);
  assert.match(approvalShape([stdio, http]).lead, /명령이 이 Mac에서 내 권한으로 실행되고, 아래 주소의 MCP 서버로/u);
  assert.match(approvalShape([stdio]).lead, /연결하기 전에는 어떤 실행에도 붙지 않습니다/u);
});

test('project MCP card: approval stays off until every server has been in view', () => {
  // 목록이 넘치지 않으면 처음부터 승인할 수 있습니다.
  assert.deepEqual(createReviewTracker(2).update({ itemBottoms: [120, 220], viewBottom: 240, scrollHeight: 240 }), { ready: true, message: '' });

  // 800×600처럼 둘째 서버가 가려진 상태: 승인할 수 없고 숫자로 이유를 알립니다.
  const tracker = createReviewTracker(2);
  let gate = tracker.update({ itemBottoms: [150, 330], viewBottom: 200, scrollHeight: 360 });
  assert.equal(gate.ready, false);
  assert.equal(gate.message, '서버 2개 중 1개만 보입니다. 목록을 아래까지 확인하세요.');

  // 둘째 서버 끝이 보여도 파일 줄까지 남아 있으면 아직입니다.
  gate = tracker.update({ itemBottoms: [150, 330], viewBottom: 340, scrollHeight: 360 });
  assert.equal(gate.ready, false);
  assert.equal(gate.message, '아래에 남은 내용이 있습니다. 목록을 끝까지 내려 확인하세요.', 'never says "2 of 2 only"');

  // 맨 아래까지 보면 켜지고, 다시 위로 올려도 꺼지지 않습니다.
  assert.equal(tracker.update({ itemBottoms: [150, 330], viewBottom: 358, scrollHeight: 360 }).ready, true);
  assert.equal(tracker.update({ itemBottoms: [150, 330], viewBottom: 200, scrollHeight: 360 }).ready, true);

  // 서버 하나라도 명령이 잘리면 같은 규칙입니다.
  assert.deepEqual(createReviewTracker(1).update({ itemBottoms: [300], viewBottom: 150, scrollHeight: 320 }), { ready: false, message: '아래에 남은 내용이 있습니다. 목록을 끝까지 내려 확인하세요.' });
  assert.equal(reviewGate({ total: 0, seen: 0, atEnd: false }).ready, true);
});
