import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  formatCapabilitiesSummary, formatDiagnosticsRows, renderDiagnosticsSummary,
} from '../public/diagnostics-ui.js';

test('diagnostics-ui formats runtime diagnostics rows and provider capabilities cleanly', () => {
  const rows = formatDiagnosticsRows({
    ok: true,
    storage: { engine: 'sqlite-wal', sqlite: { roomCount: 4, eventCount: 42 } },
    sessionPool: { hits: 5, misses: 2, idle: 1, active: 0 },
    keepAwake: { supported: true, holding: true, activeRuns: 2 },
    limitRecovery: { running: true, resumedCount: 1 },
    eventLoop: { meanMs: 20.5, p95Ms: 22.1 },
    memory: { rssMb: 90, heapUsedMb: 40 },
    sse: { connections: 3, eventsSent: 15, backpressureDrops: 0 },
  });
  const map = Object.fromEntries(rows);
  assert.match(map['저장 엔진'], /sqlite-wal.*방 4.*이벤트 42/);
  assert.match(map['Codex 세션 풀'], /적중 5.*미스 2.*대기 1/);
  assert.match(map['절전 방지'], /유지 중 \(활성 2\)/);
  assert.match(map['한도 자동 복구'], /활성 \(재개 1건\)/);
  assert.match(map['SSE 스트림'], /연결 3.*전송 15건.*드롭 0건/);

  const capText = formatCapabilitiesSummary({
    streaming: true,
    sessionResume: true,
    nativeStructuredOutput: true,
    nativeComputerUse: true,
    mcpTransport: 'cli-override',
  });
  assert.match(capText, /스트리밍/);
  assert.match(capText, /네이티브 컴퓨터 사용/);
  assert.match(capText, /MCP\(cli-override\)/);

  const appended = [];
  const badge = { className: '', textContent: '' };
  const container = { replaceChildren: (...nodes) => appended.push(...nodes) };
  const fakeNode = (tag, cls, txt) => {
    const el = { tag, cls, textContent: txt || '', children: [], append(...kids) { this.children.push(...kids); } };
    return el;
  };
  renderDiagnosticsSummary({
    container,
    badge,
    diag: { ok: true, storage: { engine: 'sqlite-wal' } },
    node: fakeNode,
    statusText: (el, val) => { el.textContent = val; },
  });
  assert.equal(badge.textContent, '정상');
  assert.match(badge.className, /is-ok/);
  assert.equal(appended.length, 1);
});

test('Phase 5 UI modules pass strict CSP audit and index.html exposes new controls', async () => {
  const [diagSrc, accountSrc, storageSrc, htmlSrc] = await Promise.all([
    readFile(new URL('../public/diagnostics-ui.js', import.meta.url), 'utf8'),
    readFile(new URL('../public/account-ui.js', import.meta.url), 'utf8'),
    readFile(new URL('../public/storage-ui.js', import.meta.url), 'utf8'),
    readFile(new URL('../public/index.html', import.meta.url), 'utf8'),
  ]);
  for (const [name, src] of [
    ['diagnostics-ui.js', diagSrc],
    ['account-ui.js', accountSrc],
    ['storage-ui.js', storageSrc],
  ]) {
    assert.doesNotMatch(src, /innerHTML\s*=|\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]/u, `${name} violates strict CSP`);
  }
  assert.ok(htmlSrc.includes('id="settings-auto-resume-limit"'));
  assert.ok(htmlSrc.includes('id="runtime-diagnostics-meta"'));
  assert.ok(htmlSrc.includes('id="runtime-diagnostics-status"'));
});

test('server serves /diagnostics-ui.js & /account-ui.js and persists autoResumeOnLimit via /settings', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-phase5-ui-'));
  const data = join(dir, 'data');
  const ws = join(dir, 'ws');
  await mkdir(data, { recursive: true });
  await mkdir(ws, { recursive: true });

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, QUORUM_NO_KEEP_AWAKE: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dir, { recursive: true, force: true });
  });

  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  for (const asset of ['/diagnostics-ui.js', '/account-ui.js']) {
    const res = await fetch(base + asset);
    assert.equal(res.status, 200);
    assert.match(res.headers.get('content-type'), /text\/javascript/);
  }

  const room = await fetch(base + '/api/rooms', {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: '한도복구 설정 테스트', workspace: ws }),
  }).then(r => r.json());

  const enabledRes = await fetch(`${base}/api/rooms/${room.id}/settings`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: '한도복구 설정 테스트', workspace: ws, notes: '', autoResumeOnLimit: true }),
  });
  assert.equal(enabledRes.status, 200);
  assert.equal((await enabledRes.json()).autoResumeOnLimit, true);

  const disabledRes = await fetch(`${base}/api/rooms/${room.id}/settings`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: '한도복구 설정 테스트', workspace: ws, notes: '', autoResumeOnLimit: false }),
  });
  assert.equal(disabledRes.status, 200);
  assert.equal((await disabledRes.json()).autoResumeOnLimit, undefined);
});
