import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { executeHealCiRun, executeShipRun } from '../lib/collab-autopilot.js';
import { executeConsensusRun } from '../lib/collab-consensus.js';
import { createAssetRegistry, errorWith, security, validImageBuffer } from '../lib/http-assets.js';
import { createProviderSessionPool, poolKey } from '../lib/provider-session-pool.js';
import {
  createAntiWireHandler, createClaudeWireHandler,
  createCodexWireHandler, replayJsonl,
} from '../lib/provider-wire.js';
import { runProvider } from '../lib/providers.js';

const rootDir = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = fileURLToPath(new URL('./fixtures/replay/', import.meta.url));

test('recorded replay fixtures drive Claude, Codex, and Antigravity wire state machines accurately', async () => {
  // 1. Claude replay
  const claudeRaw = await readFile(join(fixtureDir, 'claude-turn.jsonl'), 'utf8');
  const claudeEvents = { sessions: [], models: [], contexts: [], texts: [], activities: [], traces: [] };
  const claudeWire = createClaudeWireHandler({
    onSession: s => claudeEvents.sessions.push(s),
    onModel: m => claudeEvents.models.push(m),
    onContext: c => claudeEvents.contexts.push(c),
    onText: t => claudeEvents.texts.push(t),
    onActivity: a => claudeEvents.activities.push(a),
    onTrace: tr => claudeEvents.traces.push(tr),
  });
  assert.equal(replayJsonl(claudeRaw, claudeWire.onLine), 6);
  const claudeOutput = claudeWire.finish(0, '');
  assert.equal(claudeEvents.sessions[0], 'claude-sess-replay-1');
  assert.equal(claudeEvents.models.at(-1).id, 'claude-sonnet-4-6');
  assert.deepEqual(claudeEvents.contexts.at(-1), {
    limit: 200000, scope: 'input', used: 2000, maxOutput: 64000,
  });
  assert.equal(claudeEvents.texts.at(-1), '테스트 검증을 마쳤습니다.');
  assert.ok(claudeEvents.activities.includes('reading'));
  assert.deepEqual(JSON.parse(claudeOutput), { action: 'answer', message: '테스트 검증을 마쳤습니다.' });

  // 2. Codex replay (including ::browser-complete strip & reroute)
  const codexRaw = await readFile(join(fixtureDir, 'codex-turn.jsonl'), 'utf8');
  const codexEvents = { models: [], contexts: [], texts: [], activities: [], traces: [], completed: [] };
  const codexWire = createCodexWireHandler({
    computerUse: true,
    legacyComputer: true,
    onModel: m => codexEvents.models.push(m),
    onContext: c => codexEvents.contexts.push(c),
    onText: t => codexEvents.texts.push(t),
    onActivity: a => codexEvents.activities.push(a),
    onTrace: tr => codexEvents.traces.push(tr),
    onCompleted: turn => codexEvents.completed.push(turn),
  });
  codexWire.setThreadId('codex-thread-1');
  assert.equal(replayJsonl(codexRaw, ev => codexWire.notify(ev.method, ev.params)), 7);
  assert.equal(codexEvents.models[0].id, 'gpt-6.2-sol');
  assert.equal(codexEvents.contexts[0].limit, 256000);
  assert.equal(codexEvents.contexts[0].used, 4200);
  assert.equal(codexWire.visibleText(), '모든 테스트가 통과했습니다.');
  assert.equal(codexEvents.completed[0].status, 'completed');
  assert.ok(codexEvents.activities.includes('executing'));

  // 3. Antigravity ACP replay
  const antiRaw = await readFile(join(fixtureDir, 'anti-turn.jsonl'), 'utf8');
  const antiEvents = { models: [], contexts: [], texts: [], activities: [], traces: [] };
  const antiWire = createAntiWireHandler({
    onModel: m => antiEvents.models.push(m),
    onContext: c => antiEvents.contexts.push(c),
    onText: t => antiEvents.texts.push(t),
    onActivity: a => antiEvents.activities.push(a),
    onTrace: tr => antiEvents.traces.push(tr),
  });
  antiWire.setReceiving(true);
  antiWire.trackEdit('edit-1');
  assert.equal(replayJsonl(antiRaw, ev => antiWire.notify(ev.method, ev.params)), 7);
  const antiState = antiWire.getState();
  assert.equal(antiEvents.models[0].id, 'gemini-2.5-pro');
  assert.equal(antiEvents.contexts[0].limit, 1000000);
  assert.equal(antiEvents.contexts[0].used, 15000);
  assert.equal(antiState.text, '안티가 수정을 완료했습니다.');
  assert.deepEqual(antiState.outline, ['1단계 확인', '2단계 검증']);
  assert.equal(antiState.completedEdits, 1);
});

test('createProviderSessionPool handles reuse, key canonicalization, dead skips, LRU & TTL eviction', async t => {
  assert.equal(poolKey({ b: 2, a: { y: 2, x: 1 } }), poolKey({ a: { x: 1, y: 2 }, b: 2 }));

  const stopped = [];
  const pool = createProviderSessionPool({ maxEntries: 2, idleMs: 60 });
  t.after(() => pool.closeAll());

  let seq = 0;
  const makeRes = label => {
    const id = ++seq;
    let alive = true;
    return {
      id,
      label,
      isAlive: () => alive,
      killLocally: () => { alive = false; },
      stop: () => { alive = false; stopped.push(label + '#' + id); },
    };
  };

  const a1 = await pool.acquire('k1', async () => makeRes('a'));
  assert.equal(a1.reused, false);
  pool.release('k1', a1.resource);

  const a2 = await pool.acquire('k1', async () => makeRes('a-new'));
  assert.equal(a2.reused, true);
  assert.equal(a2.resource.id, a1.resource.id);
  pool.release('k1', a2.resource);
  assert.equal(pool.stats().hits, 1);
  assert.equal(pool.stats().misses, 1);

  // Dead idle entry should be skipped & stopped on acquire
  a1.resource.killLocally();
  const a3 = await pool.acquire('k1', async () => makeRes('a-fresh'));
  assert.equal(a3.reused, false);
  assert.equal(pool.stats().misses, 2);

  // Fill past maxEntries=2 to verify LRU eviction
  const b1 = await pool.acquire('k2', async () => makeRes('b'));
  const c1 = await pool.acquire('k3', async () => makeRes('c'));
  pool.release('k1', a3.resource);
  pool.release('k2', b1.resource);
  pool.release('k3', c1.resource); // evicts k1 (oldest)
  assert.ok(pool.stats().evictions >= 1);
  assert.equal(pool.stats().idle, 2);

  // Wait for idleMs=60 expiry
  await new Promise(r => setTimeout(r, 110));
  assert.equal(pool.stats().idle, 0);
  assert.ok(stopped.length >= 3);
});

test('runProvider(codex) reuses pooled app-server across matching turns and isolates sandbox/ephemeral turns', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-codex-pool-'));
  const work = join(dir, 'repo');
  const counterFile = join(dir, 'spawns.txt');
  const fakeCodex = join(dir, 'codex');
  await writeFile(counterFile, '', 'utf8');

  // Fake codex app-server that logs every process spawn and serves multiple initialize/thread/turn requests
  await writeFile(fakeCodex, `#!/usr/bin/env node
import { appendFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
appendFileSync(${JSON.stringify(counterFile)}, '1\\n');
let seq = 0;
const rl = createInterface({ input: process.stdin });
rl.on('line', line => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') return process.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\\n');
  if (msg.method === 'thread/start') {
    const tid = 'thread-' + (++seq);
    return process.stdout.write(JSON.stringify({ id: msg.id, result: { thread: { id: tid }, model: 'gpt-6.2-sol' } }) + '\\n');
  }
  if (msg.method === 'turn/start') {
    const tid = msg.params.threadId;
    process.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\\n');
    const answer = '응답-' + tid + ':' + msg.params.input[0].text;
    process.stdout.write(JSON.stringify({ method: 'item/completed', params: { threadId: tid, item: { type: 'agentMessage', text: answer } } }) + '\\n');
    process.stdout.write(JSON.stringify({ method: 'turn/completed', params: { threadId: tid, turn: { status: 'completed' } } }) + '\\n');
  }
});
`, { mode: 0o700 });

  await import('node:fs/promises').then(fs => fs.mkdir(work, { recursive: true }));
  const prevBin = process.env.CODEX_BIN;
  process.env.CODEX_BIN = fakeCodex;
  const sessionPool = createProviderSessionPool({ maxEntries: 4, idleMs: 30_000 });
  t.after(async () => {
    sessionPool.closeAll();
    if (prevBin === undefined) delete process.env.CODEX_BIN;
    else process.env.CODEX_BIN = prevBin;
    await rm(dir, { recursive: true, force: true });
  });

  const baseOpts = () => ({
    cwd: work,
    signal: new AbortController().signal,
    writable: false,
    fullAccess: false,
    sessionPool,
    onSession() {},
    onActivity() {},
    onText() {},
  });

  const out1 = await runProvider('codex', { ...baseOpts(), prompt: '첫턴' });
  const out2 = await runProvider('codex', { ...baseOpts(), prompt: '둘째턴' });
  assert.equal(out1, '응답-thread-1:첫턴');
  assert.equal(out2, '응답-thread-2:둘째턴');
  assert.equal(sessionPool.stats().misses, 1);
  assert.equal(sessionPool.stats().hits, 1);

  // Different writable sandbox flags -> must spawn a distinct worker
  const out3 = await runProvider('codex', { ...baseOpts(), writable: true, prompt: '쓰기턴' });
  assert.equal(out3, '응답-thread-1:쓰기턴');
  assert.equal(sessionPool.stats().misses, 2);
  assert.equal(sessionPool.stats().hits, 1);

  // Ephemeral MCP attached -> bypasses pool (spawn increments without touching pool hits)
  const out4 = await runProvider('codex', {
    ...baseOpts(),
    protocol: { mcp: { command: '/usr/bin/true', args: [] }, tools: ['quorum_submit_decision'] },
    prompt: '임시MCP턴',
  });
  assert.equal(out4, '응답-thread-1:임시MCP턴');
  assert.equal(sessionPool.stats().hits, 1);

  const spawns = (await readFile(counterFile, 'utf8')).trim().split('\n').filter(Boolean);
  assert.equal(spawns.length, 3, '4 turns should result in only 3 process spawns (1 pool hit saved a cold start)');
});

test('extracted HTTP asset registry and collaboration modules expose intact contracts', () => {
  const assets = createAssetRegistry({ root: rootDir, publicDir: join(rootDir, 'public') });
  assert.match(assets.appVersion, /^[a-f0-9]{12}$/u);
  assert.ok(assets.versionedIndexHtml.includes('/app.js?v=' + assets.appVersion));
  assert.ok(assets.pairingPublicAssets.has('/styles.css'));
  assert.match(assets.pairingHtml({ invalid: true }), /연결 코드가 만료/);

  const headers = {};
  security({ setHeader: (k, v) => { headers[k] = v; } });
  assert.match(headers['Content-Security-Policy'], /script-src 'self'/);
  assert.equal(validImageBuffer(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0, 0, 0, 0, 0, 0, 0, 0]), 'image/png'), true);
  assert.equal(errorWith(418, 'teapot').status, 418);

  assert.equal(typeof executeConsensusRun, 'function');
  assert.equal(typeof executeShipRun, 'function');
  assert.equal(typeof executeHealCiRun, 'function');
});
