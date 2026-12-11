import test from 'node:test';
import assert from 'node:assert/strict';
import net from 'node:net';
import { spawn } from 'node:child_process';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { encodeQrMatrix, renderQrSvg } from '../lib/qr-svg.js';
import { createRemoteAccess, normalizeHost, parseUserAgentName } from '../lib/remote-access.js';
import {
  consensusDraftSchema,
  consensusSynthesisSchema,
  consensusVoteSchema,
} from '../lib/consensus.js';
import {
  concludeSchema,
  decisionSchema,
  discussionReply,
  discussionSchema,
  resultSchema,
  summarySchema,
  taskSchema,
  teamPlanSchema,
} from '../lib/collab-protocol.js';
import { briefSchema } from '../lib/room-brief.js';

const repoRoot = fileURLToPath(new URL('..', import.meta.url));

function assertStrictSchema(schema, label) {
  if (!schema || typeof schema !== 'object') return;
  if (schema.type === 'object') {
    assert.equal(schema.additionalProperties, false, `${label}: additionalProperties must be false`);
    const propKeys = Object.keys(schema.properties || {});
    const req = Array.isArray(schema.required) ? schema.required : [];
    for (const key of propKeys) {
      assert.ok(req.includes(key), `${label}: required is missing '${key}'`);
      assertStrictSchema(schema.properties[key], `${label}.${key}`);
    }
  } else if (schema.type === 'array' && schema.items) {
    assertStrictSchema(schema.items, `${label}[]`);
  }
}

async function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.once('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      srv.close(() => resolve(addr.port));
    });
  });
}

async function startServerInstance(dataDir, port) {
  const proc = spawn(process.execPath, [join(repoRoot, 'server.js')], {
    cwd: repoRoot,
    // 직접 입력 주소 확인 요청을 바깥으로 보내지 않습니다.
    env: { ...process.env, QUORUM_DATA_DIR: dataDir, PORT: String(port), QUORUM_REMOTE_PROXY_CHECK_BASE: 'off' },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let logs = '';
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`Server boot timeout: ${logs}`)), 8000);
    const onData = chunk => {
      logs += String(chunk);
      if (logs.includes(`http://127.0.0.1:${port}`)) {
        clearTimeout(timer);
        resolve();
      }
    };
    proc.stdout.on('data', onData);
    proc.stderr.on('data', onData);
    proc.once('exit', code => {
      clearTimeout(timer);
      reject(new Error(`Server exited early (${code}): ${logs}`));
    });
  });
  return {
    stop: async () => {
      if (proc.exitCode !== null) return;
      await new Promise(resolve => {
        const timer = setTimeout(() => {
          try { proc.kill('SIGKILL'); } catch {}
          resolve();
        }, 3000);
        proc.once('exit', () => {
          clearTimeout(timer);
          resolve();
        });
        proc.kill('SIGTERM');
      });
    },
  };
}

test('all structured output schemas satisfy Codex strict required invariant', () => {
  const schemas = {
    consensusDraftSchema,
    consensusVoteSchema,
    consensusSynthesisSchema,
    taskSchema,
    resultSchema,
    summarySchema,
    discussionReply,
    concludeSchema,
    discussionSchema,
    teamPlanSchema,
    decisionSchema,
    briefSchema,
  };
  for (const [name, schema] of Object.entries(schemas)) {
    assertStrictSchema(schema, name);
  }
});

test('qr-svg encodes Finder patterns and renders valid crisp SVG across URL lengths', () => {
  for (const text of [
    'https://mac.ts.net/pair?code=abc123',
    'https://long-tailnet-host.tail12345.ts.net/pair?code=' + 'Z'.repeat(80),
  ]) {
    const { size, modules } = encodeQrMatrix(text);
    assert.equal(modules.length, size);
    // Top-left 7x7 finder outer border must all be dark (1) and center 3x3 dark (1)
    for (let i = 0; i < 7; i++) {
      assert.equal(modules[0][i], 1);
      assert.equal(modules[6][i], 1);
      assert.equal(modules[i][0], 1);
      assert.equal(modules[i][6], 1);
    }
    assert.equal(modules[3][3], 1);
    assert.equal(modules[size - 8][8], 1); // Dark module

    const svg = renderQrSvg(text, { margin: 4 });
    assert.match(svg, /^<svg xmlns="http:\/\/www\.w3\.org\/2000\/svg" viewBox="0 0 \d+ \d+"/);
    assert.ok(svg.includes('<path d="M'));
  }
});

test('remote-access persists trusted devices, supports one-time pairing and rolling renewal', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-remote-unit-'));
  try {
    const execCalls = [];
    const fakeExec = async (cmd, args) => {
      execCalls.push([cmd, ...args]);
      if (cmd === 'which' && args[0] === 'tailscale') return { stdout: '/usr/local/bin/tailscale\n' };
      if (cmd === 'which') throw new Error('not found');
      if (args[0] === 'status') {
        return { stdout: JSON.stringify({ BackendState: 'Running', Self: { DNSName: 'my-mac.tail1.ts.net.' } }) };
      }
      if (args[0] === 'serve') return { stdout: '' };
      return { stdout: '' };
    };

    const r1 = createRemoteAccess({ dataDir: dir, port: 4387, execFileImpl: fakeExec, platform: 'linux' });
    const enabled = await r1.enable({ provider: 'tailscale', preventSleep: false });
    assert.equal(enabled.enabled, true);
    assert.equal(enabled.publicUrl, 'https://my-mac.tail1.ts.net');
    assert.ok(r1.isAllowedHost('my-mac.tail1.ts.net'));
    assert.ok(r1.isAllowedHost('my-mac.tail1.ts.net:443'));
    assert.equal(r1.isAllowedHost('evil.com'), false);

    const { code, pairUrl } = r1.createPairingCode({ label: '내 아이폰' });
    assert.ok(pairUrl.startsWith('https://my-mac.tail1.ts.net/pair?code='));

    const redeemed = r1.redeemPairingCode(code, { userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Safari/604.1' });
    assert.ok(redeemed);
    assert.equal(redeemed.device.name, '내 아이폰');
    // One-time code cannot be redeemed again
    assert.equal(r1.redeemPairingCode(code), null);

    // Re-create instance simulating app restart / update
    const r2 = createRemoteAccess({ dataDir: dir, port: 4387, execFileImpl: fakeExec, platform: 'linux' });
    assert.equal(r2.isEnabled(), true);
    assert.equal(r2.publicUrl(), 'https://my-mac.tail1.ts.net');

    const headers = {};
    const mockRes = {
      headersSent: false,
      getHeader: k => headers[k],
      setHeader: (k, v) => { headers[k] = v; },
    };
    const dev = r2.authenticate({ headers: { cookie: `quorum_device=${redeemed.cookieValue}` } }, mockRes, { secure: true });
    assert.equal(dev?.id, redeemed.device.id);
    // Tampered token fails
    assert.equal(r2.authenticate({ headers: { cookie: `quorum_device=${redeemed.device.id}.wrongtoken` } }), null);

    // Revoking device blocks future auth
    assert.equal(r2.revokeDevice(redeemed.device.id), true);
    assert.equal(r2.authenticate({ headers: { cookie: `quorum_device=${redeemed.cookieValue}` } }), null);
    assert.equal(normalizeHost('My-Host.TS.NET:443'), 'my-host.ts.net');
    assert.equal(parseUserAgentName('Mozilla/5.0 (iPhone; CPU iPhone OS 18_0) AppleWebKit/605 Safari/604'), 'iPhone · Safari');

    await r2.disable();
    assert.equal(r2.isEnabled(), false);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('server enforces remote auth boundary, isolates MCP routes, and preserves paired session across restarts', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-remote-http-'));
  const port = await getFreePort();
  let srv = await startServerInstance(dir, port);
  try {
    const localBase = `http://127.0.0.1:${port}`;
    const verRes = await fetch(`${localBase}/api/version`);
    assert.equal(verRes.status, 200);
    const verData = await verRes.json();
    assert.match(verData.version, /^[a-f0-9]{12}$/);

    const indexRes = await fetch(`${localBase}/`);
    assert.equal(indexRes.status, 200);
    const indexHtml = await indexRes.text();
    assert.ok(indexHtml.includes(`/app.js?v=${verData.version}`));
    assert.ok(indexHtml.includes(`/styles.css?v=${verData.version}`));

    assert.equal((await fetch(`${localBase}/remote-ui.js`)).status, 200);

    // Enable custom HTTPS remote host
    const enableRes = await fetch(`${localBase}/api/remote/enable`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', origin: localBase },
      body: JSON.stringify({ provider: 'custom', customUrl: 'https://remote-test.ts.net', preventSleep: false }),
    });
    assert.equal(enableRes.status, 200);
    const enableData = await enableRes.json();
    assert.equal(enableData.enabled, true);
    assert.equal(enableData.publicUrl, 'https://remote-test.ts.net');

    const pairCodeRes = await fetch(`${localBase}/api/remote/pair-code`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', origin: localBase },
      body: JSON.stringify({ label: '테스트 폰' }),
    });
    assert.equal(pairCodeRes.status, 201);
    const { code, qrUrl } = await pairCodeRes.json();

    const qrRes = await fetch(`${localBase}${qrUrl}`);
    assert.equal(qrRes.status, 200);
    assert.ok((qrRes.headers.get('content-type') || '').includes('image/svg+xml'));
    assert.ok((await qrRes.text()).includes('<svg'));

    // Unauthenticated proxied remote request (even with local Host header!) must be blocked
    const proxyHeaders = {
      'x-forwarded-host': 'remote-test.ts.net',
      'x-forwarded-proto': 'https',
      'x-forwarded-for': '100.64.0.5',
    };
    const blockedApi = await fetch(`${localBase}/api/rooms`, { headers: proxyHeaders });
    assert.equal(blockedApi.status, 401);
    assert.equal((await blockedApi.json()).authRequired, true);

    const lockPage = await fetch(`${localBase}/`, { headers: proxyHeaders });
    assert.equal(lockPage.status, 401);
    assert.ok((await lockPage.text()).includes('Quorum 리모트 연결'));

    // Pairing static CSS remains accessible for the lock screen
    assert.equal((await fetch(`${localBase}/styles.css`, { headers: proxyHeaders })).status, 200);

    // Disallowed host rejected
    const badHost = await fetch(`${localBase}/api/rooms`, {
      headers: { ...proxyHeaders, 'x-forwarded-host': 'evil.attacker.example' },
    });
    assert.equal(badHost.status, 403);

    // Redeem one-time code via GET /pair (simulate mobile browser redirect flow)
    const pairRedeem = await fetch(`${localBase}/pair?code=${encodeURIComponent(code)}`, {
      headers: proxyHeaders,
      redirect: 'manual',
    });
    assert.equal(pairRedeem.status, 302);
    assert.equal(pairRedeem.headers.get('location'), '/');
    const setCookie = pairRedeem.headers.get('set-cookie') || '';
    assert.ok(setCookie.includes('quorum_device='));
    assert.ok(setCookie.includes('HttpOnly'));
    const cookiePair = setCookie.split(';')[0];

    // Authenticated remote requests succeed
    const remoteAuthHeaders = { ...proxyHeaders, cookie: cookiePair };
    assert.equal((await fetch(`${localBase}/`, { headers: remoteAuthHeaders })).status, 200);
    const remoteRoomsRes = await fetch(`${localBase}/api/rooms`, { headers: remoteAuthHeaders });
    assert.equal(remoteRoomsRes.status, 200);
    const roomsList = await remoteRoomsRes.json();
    assert.ok(Array.isArray(roomsList) && roomsList.length > 0);

    const remoteStatus = await (await fetch(`${localBase}/api/remote/status`, { headers: remoteAuthHeaders })).json();
    assert.equal(remoteStatus.isRemoteClient, true);
    assert.equal(remoteStatus.device.name, '테스트 폰');

    // Remote POST with matching Origin succeeds (including when proxy adds :443 to X-Forwarded-Host)
    const createdRoomRes = await fetch(`${localBase}/api/rooms`, {
      method: 'POST',
      headers: {
        ...remoteAuthHeaders,
        'x-forwarded-host': 'remote-test.ts.net:443',
        'content-type': 'application/json',
        origin: 'https://remote-test.ts.net',
      },
      body: JSON.stringify({ name: '폰에서 만든 방' }),
    });
    assert.equal(createdRoomRes.status, 201);
    const createdRoom = await createdRoomRes.json();

    // SSE stream sends server-info with appVersion
    const sseAbort = new AbortController();
    const sseRes = await fetch(`${localBase}/api/rooms/${encodeURIComponent(createdRoom.id)}/events`, {
      headers: remoteAuthHeaders,
      signal: sseAbort.signal,
    });
    assert.equal(sseRes.status, 200);
    const reader = sseRes.body.getReader();
    const { value: firstChunk } = await reader.read();
    sseAbort.abort();
    const sseText = Buffer.from(firstChunk).toString('utf8');
    assert.ok(sseText.includes('event: server-info'));
    assert.ok(sseText.includes(verData.version));

    // Internal MCP & remote admin routes remain 403 even WITH valid remote cookie
    for (const mcpPath of ['/api/capture', '/api/computer', '/api/browser', '/api/shell', '/api/daemon']) {
      const r = await fetch(`${localBase}${mcpPath}`, {
        method: 'POST',
        headers: { ...remoteAuthHeaders, 'content-type': 'application/json', origin: 'https://remote-test.ts.net' },
        body: '{}',
      });
      assert.equal(r.status, 403, `${mcpPath} must remain loopback-only`);
    }
    for (const adminPath of ['/api/remote/enable', '/api/remote/disable', '/api/remote/pair-code']) {
      const r = await fetch(`${localBase}${adminPath}`, {
        method: 'POST',
        headers: { ...remoteAuthHeaders, 'content-type': 'application/json', origin: 'https://remote-test.ts.net' },
        body: '{}',
      });
      assert.equal(r.status, 403, `${adminPath} must remain local-only`);
    }

    // Restart server (simulating Quorum update/reboot) -> paired phone cookie STILL works without re-approval!
    await srv.stop();
    const port2 = await getFreePort();
    srv = await startServerInstance(dir, port2);
    const afterRestart = await fetch(`http://127.0.0.1:${port2}/api/rooms`, { headers: remoteAuthHeaders });
    assert.equal(afterRestart.status, 200);
  } finally {
    await srv.stop();
    await rm(dir, { recursive: true, force: true });
  }
});

test('cloudflared defaults cleanly, auto-installs missing CLI for quick QR, and isolates named TUNNEL_TOKEN in env', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-cf-unit-'));
  const { EventEmitter } = await import('node:events');
  try {
    let installedPath = '';
    const spawns = [];
    const mockSpawn = (cmd, args, opts) => {
      spawns.push({ cmd, args, env: opts?.env });
      const proc = new EventEmitter();
      proc.stdout = new EventEmitter();
      proc.stderr = new EventEmitter();
      proc.exitCode = null;
      proc.kill = () => { proc.exitCode = 0; };
      queueMicrotask(() => {
        if (args.includes('run')) {
          proc.stderr.emit('data', 'INF Registered tunnel connection connIndex=0\n');
        } else {
          proc.stderr.emit('data', 'INF Your quick Tunnel has been created! Visit it at https://auto-test.trycloudflare.com\n');
          proc.stderr.emit('data', 'INF Registered tunnel connection connIndex=0\n');
        }
      });
      return proc;
    };

    let probeCalls = 0;
    const r = createRemoteAccess({
      dataDir: dir,
      port: 4387,
      execFileImpl: async () => { throw new Error('missing'); },
      fileExists: p => Boolean(installedPath && p === installedPath) || p.endsWith('remote.json') && false,
      installCloudflaredImpl: async ({ binPath }) => {
        installedPath = binPath;
        return binPath;
      },
      probeIntervalMs: 10,
      probePublicUrlImpl: async () => {
        probeCalls += 1;
        return probeCalls >= 3;
      },
      spawnImpl: mockSpawn,
    });

    const initial = await r.status({ refresh: true });
    assert.equal(initial.provider, 'cloudflared');
    assert.equal(initial.providers.cloudflared.installed, false);

    // 1. Auto-installs cloudflared, waits for DNS/edge reachability probe, then resolves Quick Tunnel
    const quick = await r.enable({ provider: 'cloudflared', preventSleep: false });
    assert.ok(probeCalls >= 3, `Expected at least 3 DNS/edge probe attempts, got ${probeCalls}`);
    assert.ok(installedPath.endsWith('/bin/cloudflared'));
    assert.equal(quick.enabled, true);
    assert.equal(quick.publicUrl, 'https://auto-test.trycloudflare.com');
    assert.equal(quick.cloudflaredMode, 'quick');
    assert.equal(quick.hasCloudflaredToken, false);

    // 2. Switch to Fixed-domain Named Tunnel: token passed only via env, never args or status()
    const secretToken = 'eyJhIjoiMTIzNDU2Nzg5MCIsInQiOiJhYmNkZWZnaCIsInMiOiJzZWNyZXQifQ';
    const named = await r.enable({
      provider: 'cloudflared',
      customUrl: 'https://quorum.my-domain.com',
      tunnelToken: secretToken,
      preventSleep: false,
    });
    assert.equal(named.enabled, true);
    assert.equal(named.publicUrl, 'https://quorum.my-domain.com');
    assert.equal(named.cloudflaredMode, 'named');
    assert.equal(named.hasCloudflaredToken, true);
    assert.ok(!JSON.stringify(named).includes(secretToken), 'status() must never expose raw tunnel token');

    const lastSpawn = spawns.at(-1);
    assert.deepEqual(lastSpawn.args, ['tunnel', '--no-autoupdate', 'run']);
    assert.equal(lastSpawn.env?.TUNNEL_TOKEN, secretToken);

    // 3. Simulating boot restore preserves named tunnel token and URL
    const rBoot = createRemoteAccess({
      dataDir: dir,
      port: 4387,
      execFileImpl: async () => { throw new Error('not needed'); },
      installCloudflaredImpl: async () => installedPath,
      probeIntervalMs: 10,
      probePublicUrlImpl: async () => true,
      spawnImpl: mockSpawn,
    });
    await rBoot.restoreOnBoot();
    assert.equal(rBoot.publicUrl(), 'https://quorum.my-domain.com');
    assert.equal(spawns.at(-1).env?.TUNNEL_TOKEN, secretToken);

    // 4. clearTunnelToken resets back to Quick Tunnel cleanly
    const reverted = await rBoot.enable({ provider: 'cloudflared', clearTunnelToken: true, preventSleep: false });
    assert.equal(reverted.publicUrl, 'https://auto-test.trycloudflare.com');
    assert.equal(reverted.hasCloudflaredToken, false);
    assert.equal(reverted.cloudflaredMode, 'quick');
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
