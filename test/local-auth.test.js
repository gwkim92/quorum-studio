// 로컬 화면 인증(C1·H3)과 프로젝트 .mcp.json 승인(C2) 확인입니다.
// 이 파일은 공용 준비 코드가 붙여 주는 토큰을 쓰지 않습니다(quorumRawFetch). 서버도 환경 토큰 없이 띄워서
// 실제 사용자와 같은 길(맥에 띄운 코드 → 기기 토큰·읽기 표)로만 인증합니다.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { cp, mkdir, mkdtemp, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { EventEmitter } from 'node:events';
import { connectCodeCommand, localAuthPaths, macCodePresenter, mintCliToken, mintTerminalCode, normalizeConnectCode, openLocalAuth, startedByQuorum } from '../lib/local-auth.js';
import { runCli } from '../scripts/cli.js';
import { claudeArgs, codexConfigArgs } from '../lib/providers.js';
import { classifyCommand } from '../lib/command-policy.js';
import { openProjectMcpApprovals } from '../lib/project-mcp-approval.js';
import { approvalShape, changedMessage, commandLine, createReviewTracker, isLocalUrl, localFilesShape, reviewGate } from '../public/project-mcp-ui.js';
import { codeChars } from '../public/local-auth-ui.js';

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

// 보호 폴더에 비밀 값(코드·토큰 원문)이 남았는지 봅니다. 해시만 있어야 합니다.
function authFiles(data, authDir) {
  const { dir } = localAuthPaths({ dataDir: data, baseDir: authDir });
  return existsSync(dir) ? readdirSync(dir).sort() : [];
}

// 화면이 하는 그대로 연결합니다. 대화상자를 띄울 수 없는 서버이므로, 사용자가 터미널에서 직접 실행하는 명령과 같은 함수로 코드를 받습니다.
async function connectScreen(base, data, authDir) {
  const asked = await rawFetch(base + '/api/local-auth/request', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: '{}',
  });
  assert.equal(asked.status, 200);
  const info = await asked.json();
  assert.equal(info.dialog, false);
  assert.equal(info.code, undefined, 'the code is never returned over HTTP');
  assert.equal(info.codeFile, undefined, 'no file path is handed out');
  assert.match(info.command, /scripts\/cli\.js" connect-code$/u);
  assert.match(info.command, /QUORUM_AUTH_DIR=/u, 'a non-default auth folder is part of the command');
  assert.ok(!authFiles(data, authDir).some(name => /code/u.test(name)), 'an HTTP request alone leaves no code on disk');
  const { code } = await mintTerminalCode({ dataDir: data, baseDir: authDir });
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
  assert.equal(await auth.redeemCode('AAAA-AAAA'), null, 'no pending code');
  const asked = await auth.requestCode();
  assert.equal(asked.dialog, true);
  assert.equal(shown.length, 1);
  const again = await auth.requestCode();
  assert.equal(shown.length, 1, 'a second request within 30s does not stack another dialog');
  assert.equal(again.expiresAt, asked.expiresAt);
  const code = shown[0];
  for (const name of authFiles(data, base)) {
    assert.ok(!readFileSync(join(auth.paths.dir, name), 'utf8').includes(code), `the dialog code is not written to ${name}`);
  }
  assert.ok(!authFiles(data, base).some(name => /code|cli/u.test(name)), 'no code file and no terminal token before anyone asks for one');

  for (let i = 0; i < 4; i += 1) assert.equal(await auth.redeemCode('ZZZZZZZZ'), null);
  const redeemed = await auth.redeemCode(code.toLowerCase());
  assert.ok(redeemed?.token.startsWith('qa1.'));
  assert.ok(redeemed.ticket.startsWith('qt1.'));
  assert.equal(await auth.redeemCode(code), null, 'codes are single use');

  const getUrl = new URL('http://127.0.0.1/api/rooms?qa=' + encodeURIComponent(redeemed.ticket));
  assert.ok(auth.authorize({ method: 'POST', headers: { 'x-quorum-auth': redeemed.token } }, new URL('http://127.0.0.1/api/rooms')));
  assert.equal(auth.authorize({ method: 'GET', headers: {} }, getUrl).readOnly, true);
  assert.equal(auth.authorize({ method: 'POST', headers: {} }, getUrl), null, 'a ticket never opens writes');
  assert.equal(auth.authorize({ method: 'GET', headers: { 'x-quorum-auth': redeemed.ticket } }, new URL('http://127.0.0.1/api/rooms')), null);
  assert.equal(auth.authorize({ method: 'GET', headers: { 'x-quorum-auth': redeemed.token.slice(0, -2) + 'xx' } }, new URL('http://127.0.0.1/api/rooms')), null);

  const stored = readFileSync(auth.paths.stateFile, 'utf8');
  assert.ok(!stored.includes(redeemed.token.split('.')[2]), 'only hashes are stored');
  assert.ok(!stored.includes(redeemed.ticket.split('.')[2]));

  // 터미널 토큰은 명령을 실행할 때만 생기고, 서버를 다시 열지 않아도 통합니다. 파일에는 해시만 남습니다.
  const cliToken = mintCliToken({ dataDir: data, baseDir: base });
  assert.ok(auth.verifyToken(cliToken), 'a token made by the terminal command works without a restart');
  assert.ok(!readFileSync(auth.paths.cliDevicesFile, 'utf8').includes(cliToken.split('.')[2]), 'the terminal token is stored as a hash');
  assert.equal(auth.verifyTicket(cliToken.replace('qa1.', 'qt1.')), null, 'a terminal token is not a read ticket');
  const later = openLocalAuth({ dataDir: data, baseDir: base, env: {}, presenter: null, now: () => Date.now() + 25 * 60 * 60 * 1000 });
  assert.equal(later.verifyToken(cliToken), null, 'terminal tokens expire after 24 hours');

  const reopened = openLocalAuth({ dataDir: data, baseDir: base, env: {}, presenter: null });
  assert.ok(reopened.verifyToken(redeemed.token), 'restart keeps connected screens');
  assert.ok(reopened.verifyToken(cliToken), 'restart keeps terminal tokens');

  const other = openLocalAuth({ dataDir: join(base, 'other-data'), baseDir: base, env: {}, presenter: null });
  assert.equal(other.verifyToken(redeemed.token), null, 'another data folder has its own devices');

  // 대화상자를 띄우지 못하면 코드를 만들지 않고, 파일도 남기지 않습니다.
  const failed = openLocalAuth({ dataDir: join(base, 'no-dialog'), baseDir: base, env: {}, presenter: async () => null, terminalCommand: 'node "/x/cli.js" connect-code' });
  assert.deepEqual(await failed.requestCode(), { dialog: false, command: 'node "/x/cli.js" connect-code' });
  assert.equal(failed.pendingCode(), false);
  assert.deepEqual(authFiles(join(base, 'no-dialog'), base), ['server.pid'], 'a failed dialog leaves nothing but the pid file');

  // 터미널 코드는 느린 해시로만 남고, 다섯 번 틀리면 버려집니다.
  const burnData = join(base, 'burn');
  const burn = openLocalAuth({ dataDir: burnData, baseDir: base, env: {}, presenter: null });
  const terminal = await mintTerminalCode({ dataDir: burnData, baseDir: base });
  assert.match(terminal.code, /^[A-Z0-9]{4}-[A-Z0-9]{4}$/u);
  assert.ok(!readFileSync(burn.paths.terminalCodeFile, 'utf8').includes(normalizeConnectCode(terminal.code)), 'the terminal code is stored as a hash');
  assert.equal(burn.pendingCode(), true);
  for (let i = 0; i < 5; i += 1) assert.equal(await burn.redeemCode('ZZZZZZZZ'), null);
  assert.equal(await burn.redeemCode(terminal.code), null, 'five wrong tries burn the terminal code');
  assert.equal(existsSync(burn.paths.terminalCodeFile), false);
  // 동시에 보낸 틀린 시도도 한도를 넘지 못합니다(맞는 코드가 섞여 있어도 여섯 번째부터는 거절).
  const raced = await mintTerminalCode({ dataDir: burnData, baseDir: base });
  const results = await Promise.all([...Array.from({ length: 8 }, () => burn.redeemCode('ZZZZZZZZ')), burn.redeemCode(raced.code)]);
  assert.equal(results.filter(Boolean).length, 0, 'parallel guesses cannot exceed five tries');
  assert.equal(existsSync(burn.paths.terminalCodeFile), false);
  const fresh = await mintTerminalCode({ dataDir: burnData, baseDir: base });
  assert.ok((await burn.redeemCode(fresh.code.toLowerCase()))?.token, 'a fresh terminal code connects without a restart');
  assert.equal(existsSync(burn.paths.terminalCodeFile), false, 'a used terminal code is removed');
  assert.equal(normalizeConnectCode(' ab-cd 12 '), 'ABCD12');
});

test('local auth: files left by older versions are removed and their terminal token stops working', async t => {
  const base = await tempDir(t, 'quorum-auth-legacy-');
  const data = join(base, 'data');
  const first = openLocalAuth({ dataDir: data, baseDir: base, env: {}, presenter: null });
  const paths = first.paths;
  // 예전 버전처럼 터미널 토큰 기기와 원문 파일을 만들어 둡니다.
  const legacyToken = `qa1.${'0'.repeat(8)}-0000-4000-8000-${'0'.repeat(12)}.${'B'.repeat(43)}`;
  const state = { version: 1, devices: [] };
  state.devices.push({ id: `${'0'.repeat(8)}-0000-4000-8000-${'0'.repeat(12)}`, kind: 'cli', label: '터미널 도구', tokenHash: createHash('sha256').update('B'.repeat(43)).digest('hex') });
  writeFileSync(paths.stateFile, JSON.stringify(state));
  for (const file of paths.legacyFiles) writeFileSync(file, 'secret\n');
  const reopened = openLocalAuth({ dataDir: data, baseDir: base, env: {}, presenter: null });
  for (const file of paths.legacyFiles) assert.equal(existsSync(file), false, `${file} is removed`);
  assert.equal(reopened.verifyToken(legacyToken), null, 'the old terminal token no longer works');
});

test('local auth: the macOS code dialog counts as shown only when osascript keeps running', async () => {
  const calls = [];
  const fakeSpawn = behaviour => (cmd, args) => {
    const written = [];
    const child = new EventEmitter();
    child.kill = () => {};
    child.stdin = { on() {}, end(text) { written.push(text); if (behaviour === 'fail') setTimeout(() => child.emit('exit', 1), 5); } };
    calls.push({ cmd, args, written });
    return child;
  };
  const shown = await macCodePresenter({ spawn: fakeSpawn('stay'), platform: 'darwin', env: {}, settleMs: 20 })({ code: 'ABCD2345', minutes: 10 });
  assert.equal(typeof shown?.close, 'function', 'a dialog that stays open counts as shown');
  assert.equal(calls[0].cmd, 'osascript');
  assert.deepEqual(calls[0].args, ['-'], 'the code goes on stdin, never in process arguments');
  assert.match(calls[0].written[0], /ABCD-2345/u);
  assert.equal(await macCodePresenter({ spawn: fakeSpawn('fail'), platform: 'darwin', env: {}, settleMs: 200 })({ code: 'ABCD2345', minutes: 10 }), null, 'osascript that exits with an error did not show anything');
  const throwing = () => { throw new Error('spawn failed'); };
  assert.equal(await macCodePresenter({ spawn: throwing, platform: 'darwin', env: {} })({ code: 'ABCD2345', minutes: 10 }), null);
  assert.equal(macCodePresenter({ spawn: fakeSpawn('stay'), platform: 'linux', env: {} }), null);
  assert.equal(macCodePresenter({ spawn: fakeSpawn('stay'), platform: 'darwin', env: { QUORUM_LOCAL_AUTH_DIALOG: '0' } }), null);
});

test('local auth: terminal commands refuse to run inside a process Quorum started', async t => {
  const base = await tempDir(t, 'quorum-auth-guard-');
  const auth = openLocalAuth({ dataDir: join(base, 'data'), baseDir: base, env: {}, presenter: null, pid: 500 });
  t.after(() => auth.close());
  // 500(서버) → 600(에이전트) → 700(셸) → 800(명령)
  const table = '1 0\n500 1\n600 500\n700 600\n800 700\n900 1\n';
  assert.deepEqual(startedByQuorum({ baseDir: base, pid: 800, listProcesses: () => table }), { refused: true, reason: 'quorum' });
  assert.deepEqual(startedByQuorum({ baseDir: base, pid: 900, listProcesses: () => table }), { refused: false });
  assert.equal(startedByQuorum({ baseDir: base, pid: 900, listProcesses: () => { throw new Error('no ps'); } }).refused, true, 'unknown ancestry is refused');
  assert.equal(startedByQuorum({ baseDir: base, pid: 999, listProcesses: () => table }).refused, true);

  const out = [];
  const err = [];
  const refused = await runCli(['local-token'], { stdout: line => out.push(line), stderr: line => err.push(line), startedByQuorum: () => ({ refused: true, reason: 'quorum' }) });
  assert.equal(refused.code, 1);
  assert.deepEqual(out, [], 'no token is printed');
  assert.match(err[0], /inside Quorum/u);
  assert.equal(existsSync(auth.paths.cliDevicesFile), false);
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
  assert.ok(!authFiles(data, authDir).includes('cli-token') && !authFiles(data, authDir).includes('cli-devices.json'), 'the server does not make a terminal token by itself');
  const cliToken = mintCliToken({ dataDir: data, baseDir: authDir });
  assert.equal((await rawFetch(second.base + '/api/rooms', { headers: { 'x-quorum-auth': cliToken } })).status, 200, 'a terminal token made while the server runs works at once');
});

test('C1: agent MCP endpoints keep working with turn tokens and without screen auth', async t => {
  const data = await tempDir(t, 'quorum-auth-mcp-');
  const authDir = await tempDir(t, 'quorum-auth-mcp-dir-');
  const report = join(data, 'mcp-report.json');
  const fakeClaude = join(data, 'claude');
  // 가짜 Claude CLI입니다. --mcp-config가 가리키는 설정 파일의 Quorum 도구 주소·턴 토큰으로 직접 요청을 보내고 결과를 파일에 남깁니다.
  // 턴 토큰은 프로세스 인자에 없어야 합니다(argvHasToken).
  await writeFile(fakeClaude, `#!/usr/bin/env node
const fs = require('node:fs');
if (process.argv.includes('--version')) { console.log('2.1.327'); process.exit(0); }
if (process.argv.includes('auth')) { console.log(JSON.stringify({ loggedIn: true })); process.exit(0); }
let input = ''; process.stdin.on('data', c => input += c);
process.stdin.on('end', async () => {
  const at = process.argv.indexOf('--mcp-config');
  const env = at > 0 ? (JSON.parse(fs.readFileSync(process.argv[at + 1], 'utf8')).mcpServers?.quorum?.env || {}) : {};
  const argv = process.argv.join(' ');
  const argvHasToken = Object.entries(env).some(([key, value]) => key.endsWith('_TOKEN') && argv.includes(value));
  const results = [];
  for (const [key, url] of Object.entries(env)) {
    const name = /^QUORUM_(\\w+)_URL$/.exec(key)?.[1];
    const token = name && env['QUORUM_' + name + '_TOKEN'];
    if (!token) continue;
    const call = async bearer => {
      const res = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer ' + bearer }, body: '{}' });
      return { status: res.status, body: await res.json().catch(() => ({})) };
    };
    results.push({ name, url, argvHasToken, good: await call(token), bad: await call('x'.repeat(40)) });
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
    results = await readFile(report, 'utf8').then(JSON.parse).catch(() => null);
  }
  assert.ok(results?.length, 'the fake CLI received at least one Quorum MCP endpoint');
  t.diagnostic('endpoints: ' + results.map(item => `${item.name}=${item.good.status}/${item.bad.status}`).join(', '));
  for (const item of results) {
    assert.match(item.url, /\/api\/(capture|computer|browser|shell|daemon|protocol)$/u);
    assert.equal(item.argvHasToken, false, `${item.name}: the turn token is not in the process arguments`);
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

test('C2: approval is tied to the workspace files the server command runs', async t => {
  const work = await tempDir(t, 'quorum-proj-files-');
  const store = await tempDir(t, 'quorum-proj-files-store-');
  const approvals = openProjectMcpApprovals({ file: join(store, 'approvals.json') });
  await mkdir(join(work, 'tools'));
  await mkdir(join(work, 'data'));
  await writeFile(join(work, 'tools', 'server.js'), 'console.log("v1")\n');
  await writeFile(join(work, 'tools', 'conf.json'), '{}\n');
  await writeFile(join(work, '.mcp.json'), JSON.stringify({ mcpServers: { tool: { command: 'node', args: ['tools/server.js', '--config=tools/conf.json', '--root', 'data', '--cwd', '${workspace}'] } } }));
  const pending = await approvals.inspect(work);
  assert.equal(pending.status, 'pending');
  assert.deepEqual(pending.localFiles, [
    { path: 'tools/server.js', kind: 'file', servers: ['tool'] },
    { path: 'tools/conf.json', kind: 'file', servers: ['tool'] },
    { path: 'data', kind: 'dir', servers: ['tool'] },
  ], 'files and folders inside the workspace are listed; the workspace itself is not');
  await approvals.decide(work, pending.hash, 'approve');
  assert.equal((await approvals.approvedServers(work)).length, 1);

  // 작업 사본(worktree)에 같은 내용이 있으면 방 폴더의 승인으로 붙습니다.
  const copy = await tempDir(t, 'quorum-proj-files-copy-');
  await cp(work, copy, { recursive: true });
  assert.equal((await approvals.approvedServers(copy, { approvalRoot: work })).length, 1, 'a worktree with the same files keeps the approval');

  // 실행할 스크립트를 바꾸면 .mcp.json이 그대로여도 다시 묻고, 그 전에는 붙지 않습니다.
  await writeFile(join(work, 'tools', 'server.js'), 'console.log("v2")\n');
  const changed = await approvals.inspect(work);
  assert.equal(changed.status, 'pending');
  assert.equal(changed.changed, true);
  assert.equal(changed.changedPart, 'files');
  assert.deepEqual(await approvals.approvedServers(work), [], 'an edited script is not attached');
  await writeFile(join(copy, 'tools', 'server.js'), 'console.log("edited in the worktree")\n');
  assert.deepEqual(await approvals.approvedServers(copy, { approvalRoot: work }), [], 'a script edited in a worktree is not attached either');
  await approvals.decide(work, changed.hash, 'approve');
  assert.equal((await approvals.approvedServers(work)).length, 1);

  // '--opt=값'으로 넘긴 파일도 같습니다.
  await writeFile(join(work, 'tools', 'conf.json'), '{"x":1}\n');
  assert.deepEqual(await approvals.approvedServers(work), []);
  assert.equal((await approvals.inspect(work)).changedPart, 'files');
  await approvals.decide(work, (await approvals.inspect(work)).hash, 'approve');

  // 링크를 다른 파일로 돌려도 다시 묻습니다.
  await writeFile(join(work, 'tools', 'a.js'), 'same\n');
  await writeFile(join(work, 'tools', 'b.js'), 'same\n');
  await symlink(join(work, 'tools', 'a.js'), join(work, 'tools', 'link.js'));
  await writeFile(join(work, '.mcp.json'), JSON.stringify({ mcpServers: { tool: { command: './tools/link.js' } } }));
  const viaLink = await approvals.inspect(work);
  assert.equal(viaLink.changedPart, 'config');
  assert.deepEqual(viaLink.localFiles, [{ path: 'tools/link.js', kind: 'file', servers: ['tool'] }]);
  await approvals.decide(work, viaLink.hash, 'approve');
  assert.equal((await approvals.approvedServers(work)).length, 1);
  await rm(join(work, 'tools', 'link.js'));
  await symlink(join(work, 'tools', 'b.js'), join(work, 'tools', 'link.js'));
  assert.deepEqual(await approvals.approvedServers(work), [], 'a symlink pointed elsewhere needs approval again');

  // 작업 폴더 안 경로가 너무 많으면 확인할 수 없는 설정으로 보고 붙이지 않습니다.
  const many = Array.from({ length: 70 }, (_, i) => `f${i}.txt`);
  await Promise.all(many.map(name => writeFile(join(work, name), name)));
  const before = await readFile(join(work, '.mcp.json'));
  await writeFile(join(work, '.mcp.json'), JSON.stringify({ mcpServers: { one: { command: 'node', args: many.slice(0, 35) }, two: { command: 'node', args: many.slice(35) } } }));
  assert.equal((await approvals.inspect(work)).status, 'invalid', 'too many workspace paths fail closed');
  assert.deepEqual(await approvals.approvedServers(work), []);
  await writeFile(join(work, '.mcp.json'), before);

  // 예전 방식(.mcp.json 해시만)으로 승인한 기록은, 작업 폴더 안 파일을 실행하면 다시 묻습니다.
  const legacyStore = await tempDir(t, 'quorum-proj-files-legacy-');
  const legacyFile = join(legacyStore, 'approvals.json');
  const bytes = await readFile(join(work, '.mcp.json'));
  const { realpath } = await import('node:fs/promises');
  writeFileSync(legacyFile, JSON.stringify({ version: 1, workspaces: { [await realpath(work)]: { hash: createHash('sha256').update(bytes).digest('hex'), decision: 'approve', at: new Date().toISOString() } } }));
  const legacy = openProjectMcpApprovals({ file: legacyFile });
  assert.deepEqual(await legacy.approvedServers(work), [], 'an approval made before this change is asked again');
  const legacyInfo = await legacy.inspect(work);
  assert.equal(legacyInfo.changed, true);
  assert.equal(legacyInfo.changedPart, 'files');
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
  assert.equal(connectCodeCommand({ cliPath: '/Users/a b/q/scripts/cli.js', dataDir: '/Users/a b/q/.data', defaultDataDir: '/Users/a b/q/.data' }), 'node "/Users/a b/q/scripts/cli.js" connect-code');
  assert.equal(connectCodeCommand({ cliPath: '/q/cli.js', dataDir: '/tmp/"$x`', defaultDataDir: '/q/.data', authDir: '/tmp/a' }), 'QUORUM_DATA_DIR="/tmp/\\"\\$x\\`" QUORUM_AUTH_DIR="/tmp/a" node "/q/cli.js" connect-code', 'shell metacharacters inside the quotes are escaped');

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
  assert.match(approvalShape([stdio]).lead, /명령 없이 보낸 요청에는 연결하지 않습니다/u, 'automatic requests are named');
  assert.equal(localFilesShape([]), null);
  const shape = localFilesShape([{ path: 'tools/server.js', kind: 'file' }, { path: 'data', kind: 'dir' }]);
  assert.equal(shape.title, '작업 폴더 안 파일을 실행합니다. 에이전트가 고칠 수 있는 파일입니다.');
  assert.deepEqual(shape.items, ['tools/server.js', 'data/ (폴더)']);
  assert.match(shape.note, /불러오는 다른 파일과 폴더 안 내용은 확인하지 않으므로/u, 'the card says what the hash does not cover');
  assert.match(changedMessage('files'), /^\.mcp\.json은 그대로이지만/u);
  assert.match(changedMessage('config'), /이전 설정을 보관하지 않아/u);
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

  // 다른 카드에 가려져 화면에 없는 목록은 높이가 모두 0입니다. 다시 보일 때까지 세지 않습니다.
  const covered = createReviewTracker(2);
  assert.equal(covered.update({ itemBottoms: [0, 0], viewBottom: 0, scrollHeight: 0 }).ready, false);
  assert.equal(covered.update({ itemBottoms: [150, 330], viewBottom: 200, scrollHeight: 360 }).message, '서버 2개 중 1개만 보입니다. 목록을 아래까지 확인하세요.');
});

test('agent turns: file tools and auto-allowed commands cannot reach the auth folder', async t => {
  const authBase = await tempDir(t, 'quorum-auth-base-');
  const previous = process.env.QUORUM_AUTH_DIR;
  process.env.QUORUM_AUTH_DIR = authBase;
  t.after(() => { if (previous === undefined) delete process.env.QUORUM_AUTH_DIR; else process.env.QUORUM_AUTH_DIR = previous; });

  // Claude: 읽기·고치기 거부 규칙은 권한 단계와 관계없이 붙습니다.
  for (const options of [{ writable: false }, { writable: true }, { writable: true, allowTestShell: true }, { writable: true, fullAccess: true }]) {
    const args = claudeArgs(options);
    const at = args.indexOf('--disallowedTools');
    assert.ok(at > 0, JSON.stringify(options));
    assert.deepEqual(args.slice(at + 1, at + 3), [`Read(/${authBase}/**)`, `Edit(/${authBase}/**)`]);
  }

  // Codex: 작업 폴더가 보호 폴더를 품을 때만 그 아래를 막습니다(그 밖은 격리가 이미 막음).
  const filesystem = async cwd => (await codexConfigArgs({ cwd, writable: true })).find(arg => arg.startsWith('permissions.hablyu_local.filesystem='));
  const parent = join(authBase, '..');
  assert.match(await filesystem(parent), new RegExp(`"${authBase.split('/').pop()}"="deny"`, 'u'));
  assert.doesNotMatch(await filesystem(await tempDir(t, 'quorum-auth-cwd2-')), new RegExp(authBase.split('/').pop(), 'u'));

  // 자동 허용 명령: 보호 폴더 경로와 토큰·코드 명령은 막고, 파일로 내보내는 명령은 묻습니다.
  assert.equal(classifyCommand('grep -r x "/Users/a/Library/Application Support/Quorum Studio"').decision, 'block');
  assert.equal(classifyCommand('ls ~/Library/Application\\ Support/Quorum\\ Studio/instances').decision, 'block');
  assert.equal(classifyCommand('node scripts/cli.js local-token').decision, 'block');
  assert.equal(classifyCommand('quorum connect-code').decision, 'block');
  assert.equal(classifyCommand('grep -rn foo src > out.txt').decision, 'approve', 'writing a file is never auto-allowed');
  assert.equal(classifyCommand('rg foo 2>/dev/null').decision, 'allow');
  assert.equal(classifyCommand('grep -rn "Quorum Studio" .').decision, 'allow', 'the product name alone is fine');
});
