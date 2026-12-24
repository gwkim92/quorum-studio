import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { buildNotificationPayload, createNotificationManager } from '../lib/notify.js';
import { createRemoteAccess } from '../lib/remote-access.js';

test('buildNotificationPayload formats all kinds and sanitizes control chars', () => {
  const approval = buildNotificationPayload({
    kind: 'approval',
    roomName: '예시\n개발',
    agentName: '코덱',
    detail: '명령 실행 / git push\r\norigin',
  });
  assert.equal(approval.title, 'Quorum · 승인 필요');
  assert.equal(approval.subtitle, '예시 개발');
  assert.equal(approval.body, '코덱 · 명령 실행 / git push origin');
  assert.equal(approval.sound, 'Ping');

  assert.equal(buildNotificationPayload({ kind: 'question' }).title, 'Quorum · 답변 대기');
  assert.equal(buildNotificationPayload({ kind: 'error' }).sound, 'Basso');
  assert.equal(buildNotificationPayload({ kind: 'partial' }).title, 'Quorum · 확인 필요');
  assert.equal(buildNotificationPayload({ kind: 'done', stage: '완료' }).body, '완료');
});

test('createNotificationManager persists preferences, dedupes within window, and respects demo/off flags', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-notify-pref-'));
  t.after(() => rm(dataDir, { recursive: true, force: true }));

  const sent = [];
  const mgr = createNotificationManager({
    dataDir,
    notifyImpl: async payload => { sent.push(payload); },
    dedupeMs: 3000,
  });

  assert.equal(mgr.getPreferences().osNotify, true);
  assert.equal(mgr.notify({ roomId: 'r1', roomName: '방1', kind: 'done', stage: '완료', key: 'run1' }), true);
  assert.equal(mgr.notify({ roomId: 'r1', roomName: '방1', kind: 'done', stage: '완료', key: 'run1' }), false);
  assert.equal(mgr.notify({ roomId: 'demo', roomName: '예시', demo: true, kind: 'done', key: 'run2' }), false);
  assert.equal(sent.length, 1);

  mgr.setPreferences({ osNotify: false });
  assert.equal(mgr.notify({ roomId: 'r1', roomName: '방1', kind: 'done', stage: '완료', key: 'run3' }), false);
  const raw = JSON.parse(await readFile(join(dataDir, 'preferences.json'), 'utf8'));
  assert.equal(raw.osNotify, false);

  const mgrReloaded = createNotificationManager({ dataDir, notifyImpl: async () => {} });
  assert.equal(mgrReloaded.getPreferences().osNotify, false);
});

test('GET and POST /api/preferences/notify persist settings without firing OS notify under QUORUM_NO_OS_NOTIFY', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-notify-http-'));
  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', QUORUM_DATA_DIR: dataDir, QUORUM_NO_OS_NOTIFY: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dataDir, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const get1 = await fetch(`${base}/api/preferences/notify`);
  assert.equal(get1.status, 200);
  const body1 = await get1.json();
  assert.equal(body1.osNotify, true);

  const bad = await fetch(`${base}/api/preferences/notify`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ osNotify: 'yes' }),
  });
  assert.equal(bad.status, 400);

  const post = await fetch(`${base}/api/preferences/notify`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ osNotify: false }),
  });
  assert.equal(post.status, 200);
  const body2 = await post.json();
  assert.equal(body2.osNotify, false);
});

test('remote-access translates cloudflared 429 rate-limit into clear Korean guidance', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-remote-429-'));
  t.after(() => rm(dataDir, { recursive: true, force: true }));

  const remote = createRemoteAccess({
    dataDir,
    port: 4387,
    execFileImpl: async (bin, args) => {
      if (bin === 'which' && args[0] === 'cloudflared') return { stdout: '/opt/homebrew/bin/cloudflared\n', stderr: '' };
      throw new Error('not found');
    },
    spawnImpl: () => {
      const proc = new EventEmitter();
      proc.stdout = new EventEmitter();
      proc.stderr = new EventEmitter();
      proc.kill = () => {};
      setTimeout(() => {
        proc.stderr.emit('data', 'quick tunnel provisioning failed with status 429: [10000] Tunnelstore request failed\n');
        proc.emit('exit', 1);
      }, 20);
      return proc;
    },
  });

  await assert.rejects(
    () => remote.enable({ provider: 'cloudflared' }),
    err => err.status === 502 && /일시 제한\(429\)/.test(err.message) && /Tailscale/.test(err.message),
  );
  remote.shutdown();
});

test('the one settings dialog and #app-toast are present in index.html cleanly without CSP violations', () => {
  const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  assert.match(html, /id="app-toast" class="app-toast" role="status"/);
  assert.equal((html.match(/class="settings-nav"/g) || []).length, 1, 'one navigation instead of a copy in each dialog');
  for (const target of ['connection-dialog', 'mcp-dialog', 'remote-dialog', 'storage-dialog']) {
    assert.equal((html.match(new RegExp(`aria-controls="${target}"`, 'g')) || []).length, 1);
  }
  assert.doesNotMatch(html, /\sonclick=|\sstyle="/i);
});
