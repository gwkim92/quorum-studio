import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { checkExternalUrl, createBrowserService, shouldAllowBrowserRequest, validateBrowserAction } from '../lib/browser-control.js';

test('checkExternalUrl rejects SSRF/private IPs and allows public https URLs', () => {
  assert.throws(() => checkExternalUrl('https://169.254.169.254/latest/meta-data'), /사설망/);
  assert.throws(() => checkExternalUrl('http://10.0.0.1/admin'), /사설망/);
  assert.throws(() => checkExternalUrl('http://192.168.1.50:3000/'), /사설망/);
  assert.throws(() => checkExternalUrl('http://172.16.0.5/'), /사설망/);
  assert.throws(() => checkExternalUrl('http://[::1]:8080/'), /사설망/);
  assert.throws(() => checkExternalUrl('http://user:pass@example.com/'), /인증 정보/);
  assert.throws(() => checkExternalUrl('file:///etc/passwd'), /http 또는 https/);

  const ok = checkExternalUrl('https://docs.example.org/guide', [4387]);
  assert.equal(ok.origin, 'https://docs.example.org');
  assert.equal(ok.external, true);
});

test('validateBrowserAction keeps localhost-only default and supports allowExternal flag', () => {
  assert.throws(() => validateBrowserAction('quorum_browser_open', { url: 'https://example.com/' }), /로컬 주소/);
  const ext = validateBrowserAction('quorum_browser_open', { url: 'https://example.com/docs' }, { allowExternal: true, blockedPorts: [4387] });
  assert.equal(ext.args.external, true);
  assert.equal(ext.args.origin, 'https://example.com');

  assert.throws(
    () => validateBrowserAction('quorum_browser_open', { url: 'http://127.0.0.1:4387/' }, { allowExternal: true, blockedPorts: [4387] }),
    /Quorum 앱 화면/,
  );
  assert.throws(
    () => validateBrowserAction('quorum_browser_open', { url: 'http://169.254.169.254/' }, { allowExternal: true }),
    /사설망/,
  );
});

test('createBrowserService gates external origins behind requestApproval and honors denial', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-brw-ext-'));
  let apiPort = 0;
  const service = createBrowserService({
    dataDir,
    endpoint: () => `http://127.0.0.1:${apiPort}/api/browser`,
    blockedPorts: () => [apiPort],
    // 시험에서는 실제 DNS를 쓰지 않습니다.
    checkHost: async () => 'public',
  });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  apiPort = srv.address().port;

  let session;
  const prompts = [];
  t.after(async () => {
    await session?.close().catch(() => {});
    srv.closeAllConnections?.();
    srv.close();
    await rm(dataDir, { recursive: true, force: true });
  });

  session = await service.open({
    label: 'ext',
    requestApproval(details) {
      prompts.push(details);
      return Promise.resolve(false);
    },
  });

  const denied = await fetch(`http://127.0.0.1:${apiPort}/api/browser`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${session.token}` },
    body: JSON.stringify({ tool: 'quorum_browser_open', args: { url: 'https://example.com/' } }),
  });
  assert.equal(denied.status, 403);
  const deniedBody = await denied.json();
  assert.match(deniedBody.error, /거절/);
  assert.equal(prompts.length, 1);
  assert.equal(prompts[0].kind, 'browser');
  assert.equal(prompts[0].toolId, 'https://example.com');
});

test('shouldAllowBrowserRequest strictly isolates external origins from localhost SSRF targets', () => {
  const allowed = new Set(['https://example.com']);
  // Localhost page can fetch other localhost ports (except selfPorts)
  assert.equal(shouldAllowBrowserRequest({
    url: 'http://127.0.0.1:4001/api',
    currentOriginIsExternal: false,
    selfPorts: [4387],
  }), true);
  assert.equal(shouldAllowBrowserRequest({
    url: 'http://127.0.0.1:4387/api/rooms',
    currentOriginIsExternal: false,
    selfPorts: [4387],
  }), false);

  // External page MUST NEVER reach localhost or private IPs
  assert.equal(shouldAllowBrowserRequest({
    url: 'http://127.0.0.1:4001/secret',
    currentOriginIsExternal: true,
    allowedOrigins: allowed,
    selfPorts: [4387],
  }), false);
  assert.equal(shouldAllowBrowserRequest({
    url: 'http://localhost:3000/',
    currentOriginIsExternal: true,
    allowedOrigins: allowed,
    selfPorts: [4387],
  }), false);
  assert.equal(shouldAllowBrowserRequest({
    url: 'https://example.com/page',
    isMainFrame: true,
    currentOriginIsExternal: true,
    allowedOrigins: allowed,
  }), true);
  assert.equal(shouldAllowBrowserRequest({
    url: 'https://other-site.com/phish',
    isMainFrame: true,
    currentOriginIsExternal: true,
    allowedOrigins: allowed,
  }), false);
});
