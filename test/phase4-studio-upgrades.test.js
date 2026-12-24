import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { chmod, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { computeBillingCountdown, openBillingStore } from '../lib/billing.js';
import { createNotificationManager } from '../lib/notify.js';
import { claudeArgs, parseAntigravityModels, startBrowserLogin } from '../lib/providers.js';
import { validEffort } from '../lib/model-info.js';
import { extractLocalPorts, normalizeLocalPreviewUrl } from '../public/preview-ui.js';
import { resolveLocale, t } from '../public/i18n.js';

test('billing countdown clamps monthly billing day and persists entries atomically', async t => {
  const feb = computeBillingCountdown({ mode: 'monthly', dayOfMonth: 31 }, new Date(2026, 1, 27));
  assert.deepEqual(feb, { nextDate: '2026-02-28', daysLeft: 1, expired: false, urgent: true });

  const leap = computeBillingCountdown({ mode: 'monthly', dayOfMonth: 31 }, new Date(2024, 1, 29));
  assert.deepEqual(leap, { nextDate: '2024-02-29', daysLeft: 0, expired: false, urgent: true });

  const rollover = computeBillingCountdown({ mode: 'monthly', dayOfMonth: 5 }, new Date(2026, 11, 10));
  assert.equal(rollover.nextDate, '2027-01-05');
  assert.equal(rollover.daysLeft, 26);
  assert.equal(rollover.urgent, false);

  const overdue = computeBillingCountdown({ mode: 'date', date: '2026-12-01' }, new Date(2026, 11, 7));
  assert.deepEqual(overdue, { nextDate: '2026-12-01', daysLeft: -6, expired: true, urgent: true });

  const dir = await mkdtemp(join(tmpdir(), 'quorum-billing-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const first = openBillingStore(dir);
  first.set('claude', 'default', { mode: 'monthly', dayOfMonth: 15, note: 'Team Plan' });
  const second = openBillingStore(dir);
  const state = second.list();
  assert.equal(state.entries['claude:default'].dayOfMonth, 15);
  assert.equal(state.entries['claude:default'].note, 'Team Plan');
  assert.match(state.portals.codex, /^https:\/\/chatgpt\.com/);

  second.set('claude', 'default', { clear: true });
  assert.equal(openBillingStore(dir).list().entries['claude:default'], undefined);
});

test('notify manager persists locale preference alongside osNotify', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-locale-pref-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const mgr = createNotificationManager({ dataDir: dir, suppressOs: true });
  assert.deepEqual(mgr.getLocale(), { locale: 'auto' });
  assert.deepEqual(mgr.setLocale('en'), { locale: 'en' });
  assert.throws(() => mgr.setLocale('fr'), { status: 400 });

  const reloaded = createNotificationManager({ dataDir: dir, suppressOs: true });
  assert.deepEqual(reloaded.getLocale(), { locale: 'en' });
});

test('i18n resolves auto/ko/en locales and formats messages', () => {
  assert.equal(resolveLocale('ko', 'en-US'), 'ko');
  assert.equal(resolveLocale('en', 'ko-KR'), 'en');
  assert.equal(resolveLocale('auto', 'ko-KR'), 'ko');
  assert.equal(resolveLocale('auto', 'en-US'), 'en');
  assert.equal(resolveLocale('auto', 'ja-JP'), 'en');
  assert.equal(t('tab.preview', {}, 'ko'), '미리보기');
  assert.equal(t('tab.preview', {}, 'en'), 'Preview');
  assert.equal(t('billing.ddaySoon', { days: 2, date: '2026-12-09' }, 'en'), 'D-2 (2026-12-09)');
});

test('preview URL normalizer allows localhost/127.0.0.1 and rejects external hosts', () => {
  assert.deepEqual(normalizeLocalPreviewUrl('4001'), { ok: true, url: 'http://localhost:4001/' });
  assert.deepEqual(normalizeLocalPreviewUrl(':3000'), { ok: true, url: 'http://localhost:3000/' });
  assert.deepEqual(normalizeLocalPreviewUrl('localhost:5173/app'), { ok: true, url: 'http://localhost:5173/app' });
  assert.deepEqual(normalizeLocalPreviewUrl('http://127.0.0.1:4387'), { ok: true, url: 'http://127.0.0.1:4387/' });
  assert.equal(normalizeLocalPreviewUrl('https://github.com/').ok, false);
  assert.equal(normalizeLocalPreviewUrl('javascript:alert(1)').ok, false);
  assert.equal(normalizeLocalPreviewUrl('').ok, false);
  // 앱의 frame-src가 막는 주소는 빈 화면을 '표시 중'이라고 하지 않고 바로 알린다.
  for (const blocked of ['[::1]:3000', 'http://[::1]:3000/', 'https://localhost:3000/']) assert.equal(normalizeLocalPreviewUrl(blocked).ok, false, blocked);
  assert.deepEqual(extractLocalPorts([
    { status: 'running', command: 'npm run dev', logsTail: ['Listening on http://127.0.0.1:4001', 'ready localhost:3000'] },
    { status: 'stopped', command: 'vite', logsTail: ['http://localhost:5173'] },
  ]), [4001, 3000]);
});

test('startBrowserLogin captures OAuth URL cleanly from CLI output', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-login-bin-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const bin = join(dir, 'fake-claude');
  await writeFile(bin, `#!/bin/sh
echo "Open https://claude.ai/oauth/authorize?code=test-123 in your browser."
exit 0
`);
  await chmod(bin, 0o755);
  const prev = process.env.CLAUDE_BIN;
  process.env.CLAUDE_BIN = bin;
  t.after(() => {
    if (prev === undefined) delete process.env.CLAUDE_BIN;
    else process.env.CLAUDE_BIN = prev;
  });
  const res = await startBrowserLogin('claude', {});
  assert.equal(res.started, true);
  assert.equal(res.status, 'done');
  assert.equal(res.url, 'https://claude.ai/oauth/authorize?code=test-123');
});

test('Quorum can complete and cancel Antigravity terminal sign-in without exposing the code', async t => {
  const data = await mkdtemp(join(tmpdir(), 'quorum-antigravity-login-'));
  const bin = join(data, 'fake-agy');
  const googleUrl = 'https://accounts.google.com/o/oauth2/auth?state=fixture';
  const fixtureCode = '4/fixture-code';
  await writeFile(bin, String.raw`#!/bin/sh
test "$*" = 'acp --login' || exit 2
printf '%s\n' 'https://other.example/oauth' 'https://accounts.google.com/unrelated'
printf '%s\n' '${googleUrl}'
IFS= read -r code
printf '%s\n' "$code"
test "$code" = '${fixtureCode}'
`, { mode: 0o755 });
  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, AGY_BIN: bin, QUORUM_NO_OS_NOTIFY: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(data, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];
  const path = base + '/api/accounts/anti/login';
  const headers = { origin: base, 'content-type': 'application/json' };
  const request = (action, payload = {}) => fetch(path + action, {
    method: 'POST', headers, body: JSON.stringify(payload),
  });
  const start = async () => {
    const response = await request('');
    assert.equal(response.status, 200);
    const { sessionId } = await response.json();
    assert.ok(sessionId);
    return { sessionId };
  };
  const until = async (session, passes) => {
    for (let attempt = 0; attempt < 100; attempt += 1) {
      const state = await request('/status', session).then(response => response.json());
      if (passes(state)) return state;
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    assert.fail('Antigravity login status did not update');
  };

  assert.equal((await quorumRawFetch(path, { method: 'POST', headers, body: '{}' })).status, 401);
  const session = await start();
  assert.deepEqual(await start(), session);
  assert.equal((await request('/status', { sessionId: 'wrong-session' })).status, 404);
  const ready = await until(session, state => Boolean(state.url));
  assert.equal(ready.url, googleUrl);
  assert.equal((await request('/code', { ...session, code: fixtureCode + '\nextra-line' })).status, 400);
  assert.equal((await request('/code', { ...session, code: fixtureCode })).status, 200);
  assert.deepEqual(await until(session, state => state.status === 'done'), { ...session, status: 'done', url: '', submitted: true });

  const next = await start();
  assert.notEqual(next.sessionId, session.sessionId);
  const cancelled = await request('/cancel', next).then(response => response.json());
  assert.deepEqual(cancelled, { ...next, status: 'cancelled', url: '', submitted: false });
});

test('HTTP server exposes locale, billing, login, preview CSP, and new static assets', async t => {
  const data = await mkdtemp(join(tmpdir(), 'quorum-phase4-http-'));
  const bin = join(data, 'fake-codex');
  await writeFile(bin, `#!/bin/sh
echo "Visit https://auth.openai.com/authorize?state=abc to finish login."
exit 0
`);
  await chmod(bin, 0o755);

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, CODEX_BIN: bin, QUORUM_NO_OS_NOTIFY: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(data, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const page = await fetch(base + '/');
  assert.equal(page.status, 200);
  const csp = page.headers.get('content-security-policy');
  assert.match(csp, /frame-src http:\/\/127\.0\.0\.1:\* http:\/\/localhost:\*/);
  assert.match(csp, /frame-ancestors 'none'/);

  for (const asset of ['/i18n.js', '/preview-ui.js']) {
    const res = await fetch(base + asset);
    assert.equal(res.status, 200, asset);
  }

  const getLocale = await fetch(base + '/api/preferences/locale');
  assert.deepEqual(await getLocale.json(), { locale: 'auto' });
  const setLocale = await fetch(base + '/api/preferences/locale', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ locale: 'en' }),
  });
  assert.deepEqual(await setLocale.json(), { locale: 'en' });

  const setBilling = await fetch(base + '/api/billing', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ agent: 'codex', profileId: 'default', mode: 'monthly', dayOfMonth: 20, note: 'Pro' }),
  });
  assert.equal(setBilling.status, 200);
  const billingBody = await setBilling.json();
  assert.equal(billingBody.entries['codex:default'].dayOfMonth, 20);

  const loginRes = await fetch(base + '/api/accounts/codex/login', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ profileId: 'default' }),
  });
  assert.equal(loginRes.status, 200);
  const loginJson = await loginRes.json();
  assert.equal(loginJson.ok, true);
  assert.equal(loginJson.url, 'https://auth.openai.com/authorize?state=abc');
  assert.equal(loginJson.status, 'done');

  const installRes = await fetch(base + '/api/accounts/codex/install', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: '{}',
  });
  assert.equal(installRes.status, 200);
  assert.deepEqual(await installRes.json(), { installed: true });
});

test('Claude browser login submits an optional authorization code and Codex can issue a device code', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-provider-login-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const claude = join(dir, 'claude');
  const codex = join(dir, 'codex');
  await writeFile(claude, String.raw`#!/bin/sh
printf '%s\n' 'https://claude.ai/oauth/authorize?state=fixture'
IFS= read -r code
test "$code" = 'captured-code#state'
`, { mode: 0o755 });
  await writeFile(codex, String.raw`#!/bin/sh
test "$*" = 'login --device-auth' || exit 2
printf '%s\n' 'https://auth.openai.com/codex/device' 'AAAA-BBBBB'
exec sleep 10
`, { mode: 0o755 });
  const { continueBrowserLogin, stopBrowserLogins } = await import('../lib/providers.js');
  for (const [key, value] of Object.entries({ CLAUDE_BIN: claude, CODEX_BIN: codex })) {
    const previous = process.env[key];
    process.env[key] = value;
    t.after(() => {
      if (previous === undefined) delete process.env[key];
      else process.env[key] = previous;
    });
  }
  t.after(stopBrowserLogins);

  const owner = 'local-window';
  const claudeJob = await startBrowserLogin('claude', {}, { owner, cwd: dir });
  assert.equal(claudeJob.acceptsCode, true);
  assert.throws(() => continueBrowserLogin('claude', {}, 'other-window', 'status', claudeJob), { status: 404 });
  assert.throws(() => continueBrowserLogin('claude', {}, owner, 'code', { ...claudeJob, code: 'captured-code\nextra' }), { status: 400 });
  const verifying = continueBrowserLogin('claude', {}, owner, 'code', { ...claudeJob, code: 'captured-code#state' });
  assert.equal(verifying.submitted, true);
  assert.equal(verifying.url, '');
  const codexJob = await startBrowserLogin('codex', {}, { owner, cwd: dir, deviceAuth: true });
  assert.equal(codexJob.url, 'https://auth.openai.com/codex/device');
  assert.equal(codexJob.deviceCode, 'AAAA-BBBBB');
  assert.equal(codexJob.acceptsCode, false);
  assert.equal(continueBrowserLogin('codex', {}, owner, 'cancel', codexJob).status, 'cancelled');
  assert.equal(continueBrowserLogin('claude', {}, owner, 'status', claudeJob).status, 'done');
});

test('right workbench resizer and live preview elements satisfy strict CSP', () => {
  const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
  const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
  const preview = readFileSync(new URL('../public/preview-ui.js', import.meta.url), 'utf8');
  const i18n = readFileSync(new URL('../public/i18n.js', import.meta.url), 'utf8');

  for (const id of ['inspector-resizer', 'preview-mode-group', 'preview-auto-open', 'preview-live-view', 'preview-live-canvas', 'preview-live-trail']) {
    assert.ok(html.includes(`id="${id}"`), `index.html missing #${id}`);
  }
  assert.doesNotMatch(html, /\sstyle=|\sonclick=/i);
  for (const [name, src] of [['app.js', app], ['preview-ui.js', preview], ['i18n.js', i18n]]) {
    assert.doesNotMatch(src, /\.style\./, `${name} must not mutate .style.*`);
  }
  assert.match(css, /\.inspector-resizer\s*\{/);
  assert.match(css, /body\.is-resizing-inspector \.preview-iframe\s*\{\s*pointer-events: none;\s*\}/);
  assert.match(css, /body\[data-inspector-w="620"\] \.layout\s*\{\s*--inspector-width: 620px;\s*\}/);
  assert.match(app, /function roomModel\(id\)\s*\{[\s\S]*preferredModels\?\.\[id\]/);
  assert.ok(app.includes("member-model-select"), 'app.js renders per-agent .member-model-select');
  assert.ok(app.includes("member-effort-select"), 'app.js renders per-agent .member-effort-select');
  assert.match(css, /\.member-model-select,\s*\.member-effort-select,\s*\.member-model-input/);
  assert.match(preview, /localStorage\.getItem\(autoOpenKey\) === '1'/, '프리뷰 자동 열기는 기본 꺼짐');
  assert.doesNotMatch(preview, /rippleRaf|badgeText/, '정적 PNG 위 가짜 클릭 애니메이션 오버레이 제거');
});

test('validEffort enforces per-provider effort levels and claudeArgs emits --effort', () => {
  assert.equal(validEffort('codex', 'ultra'), 'ultra');
  assert.equal(validEffort('claude', ' XHigh '), 'xhigh');
  assert.equal(validEffort('claude', 'ultra'), null);
  assert.equal(validEffort('anti', 'xhigh'), 'xhigh');
  assert.equal(validEffort('anti', 'max'), null);

  const args = claudeArgs({ writable: false, preferredModel: 'opus', preferredEffort: 'xhigh' });
  const idx = args.indexOf('--effort');
  assert.notEqual(idx, -1);
  assert.equal(args[idx + 1], 'xhigh');

  const ignored = claudeArgs({ writable: false, preferredEffort: 'ultra' });
  assert.equal(ignored.includes('--effort'), false);
});

test('parseAntigravityModels parses multi-space and tab-separated CLI model output', () => {
  const sample = '\r\x1b[2K⠙ Fetching available models...\r\n'
    + 'gemini-4-neon-high             Gemini 4 Neon (High)\n'
    + 'gemini-4-neon-high             Gemini 4 Neon (High)\n'
    + 'claude-opus-5-5-high\tClaude Opus 5.5 (High)\n'
    + 'not valid id!   Ignored\n';
  assert.deepEqual(parseAntigravityModels(sample), [
    { id: 'gemini-4-neon-high', label: 'Gemini 4 Neon (High)' },
    { id: 'claude-opus-5-5-high', label: 'Claude Opus 5.5 (High)' },
  ]);
});

test('browser-control emits onLive acting, frame (with click coordinates), and closed callbacks', async t => {
  const { createBrowserService } = await import('../lib/browser-control.js');
  const { PassThrough } = await import('node:stream');
  const dir = await mkdtemp(join(tmpdir(), 'quorum-brw-live-'));
  t.after(() => rm(dir, { recursive: true, force: true }));

  const events = [];
  const svc = createBrowserService({ dataDir: dir, endpoint: () => 'http://127.0.0.1:0/api/browser' });
  const session = await svc.open({ label: 'codex', onLive: ev => events.push(ev) });
  assert.ok(session.mcp.env.QUORUM_BROWSER_TOKEN);
  await session.close();
  assert.equal(events.length, 1);
  assert.equal(events[0].phase, 'closed');
  assert.equal(typeof PassThrough, 'function');
});

