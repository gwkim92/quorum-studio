import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, mkdir, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { agentEffortLevels } from '../lib/model-info.js';
import { capabilitiesOf, providerCapabilities } from '../lib/provider-capabilities.js';
import { resolveTurnPolicy } from '../lib/turn-policy.js';
import { openSqliteMirror } from '../lib/sqlite-store.js';
import { openStore } from '../lib/store.js';

const makeRoom = ({ id = 'r-1', name = '테스트', ...extra } = {}) => ({
  id,
  name,
  messages: [],
  tasks: [],
  sessions: {},
  history: [],
  ...extra,
});

function parseSseFrames(chunkText) {
  return chunkText.split('\n\n').filter(Boolean).map(block => {
    const out = {};
    for (const line of block.split('\n')) {
      if (line.startsWith('id: ')) out.id = Number(line.slice(4));
      else if (line.startsWith('event: ')) out.event = line.slice(7);
      else if (line.startsWith('data: ')) out.data = line.slice(6);
    }
    return out;
  });
}

test('providerCapabilities exposes honest per-provider declarations matching effort levels', () => {
  assert.deepEqual(capabilitiesOf('claude').effortLevels, agentEffortLevels.claude);
  assert.deepEqual(capabilitiesOf('codex').effortLevels, agentEffortLevels.codex);
  assert.deepEqual(capabilitiesOf('anti').effortLevels, agentEffortLevels.anti);

  assert.equal(providerCapabilities.claude.nativeComputerUse, false);
  assert.equal(providerCapabilities.codex.nativeComputerUse, true);
  assert.equal(providerCapabilities.anti.nativeStructuredOutput, false);
  assert.equal(providerCapabilities.claude.nativeStructuredOutput, true);

  const fallback = capabilitiesOf('unknown-agent');
  assert.equal(fallback.streaming, false);
  assert.equal(fallback.mcpTransport, 'none');
});

test('resolveTurnPolicy centralizes shell, daemon, browser, gh, and protocol rules', () => {
  const baseRoom = makeRoom({ id: 'r-1', name: '테스트' });

  // Read-only review without fullAccess or ghAccount must keep shell disabled (verify-loop parity)
  const reviewRestricted = resolveTurnPolicy({
    agent: 'claude',
    room: baseRoom,
    stage: 'review',
    writable: false,
    targetCwd: '/tmp/repo',
    deciding: true,
    reportsBrief: false,
  });
  assert.equal(reviewRestricted.shell.enabled, false);
  assert.equal(reviewRestricted.daemon.enabled, false);
  assert.deepEqual(reviewRestricted.protocol.tools, ['quorum_submit_decision']);

  // Read-only review with ghAccount allows read-only shell for gh access
  const reviewWithGh = resolveTurnPolicy({
    agent: 'codex',
    room: { ...baseRoom, ghAccount: 'example-writer' },
    stage: 'review',
    writable: false,
    targetCwd: '/tmp/repo',
  });
  assert.equal(reviewWithGh.shell.enabled, true);
  assert.equal(reviewWithGh.shell.readOnly, true);
  assert.equal(reviewWithGh.gh.enabled, true);
  assert.equal(reviewWithGh.gh.account, 'example-writer');

  // Writable turn with allowTestShell enables shell & daemon & quorum_report_result
  const workPolicy = resolveTurnPolicy({
    agent: 'codex',
    room: { ...baseRoom, allowTestShell: true },
    stage: 'work',
    writable: true,
    targetCwd: '/tmp/repo',
    useComputer: true,
    reportsBrief: true,
  });
  assert.equal(workPolicy.shell.enabled, true);
  assert.equal(workPolicy.shell.readOnly, false);
  assert.equal(workPolicy.daemon.enabled, true);
  assert.equal(workPolicy.computer.native, true);
  assert.deepEqual(workPolicy.protocol.tools, ['quorum_report_result', 'quorum_request_permission', 'quorum_update_brief']);

  // Demo room locks down all tools
  const demoPolicy = resolveTurnPolicy({
    agent: 'codex',
    room: { ...baseRoom, demo: true, fullAccess: true, ghAccount: 'example-writer' },
    stage: 'work',
    writable: true,
    targetCwd: '/tmp/repo',
    deciding: true,
  });
  assert.equal(demoPolicy.fullAccess, false);
  assert.equal(demoPolicy.shell.enabled, false);
  assert.equal(demoPolicy.daemon.enabled, false);
  assert.equal(demoPolicy.browser.enabled, false);
  assert.equal(demoPolicy.protocol.enabled, false);
  assert.equal(demoPolicy.gh.enabled, false);
});

test('openSqliteMirror uses WAL, syncs rooms, trims event journal to 200 per room, and detects gaps', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-sqlite-'));
  t.after(() => rm(dir, { recursive: true, force: true }));

  const mirror = openSqliteMirror(dir);
  t.after(() => mirror.close());

  const stats = mirror.stats();
  assert.equal(stats.engine, 'sqlite-wal');
  assert.equal(stats.journalMode, 'wal');

  const r1 = makeRoom({ id: 'room-1', name: '첫번째' });
  mirror.syncAll({ nextId: 2, rooms: [r1] });
  const loaded = mirror.readRooms();
  assert.equal(loaded.rooms.length, 1);
  assert.equal(loaded.rooms[0].name, '첫번째');

  r1.messages.push({ id: 'm-1', sender: 'user', text: '부분 업데이트' });
  mirror.syncRoom(r1);
  assert.equal(mirror.readRooms().rooms[0].messages.length, 1);

  // Append 215 events for room-1; table must trim to 200 per room
  let lastSeq = 0;
  for (let i = 1; i <= 215; i += 1) {
    lastSeq = mirror.appendEvent('room-1', 'room-delta', JSON.stringify({ n: i }));
  }
  assert.equal(mirror.stats().eventCount, 200);

  // Replay last 5 events (< 100 missed)
  const okReplay = mirror.eventsSince('room-1', lastSeq - 5, 100);
  assert.equal(okReplay.ok, true);
  assert.equal(okReplay.events.length, 5);
  assert.equal(okReplay.events.at(-1).seq, lastSeq);

  // Trimmed seq (< minSeq - 1) forces snapshot fallback
  const gapReplay = mirror.eventsSince('room-1', 5, 100);
  assert.equal(gapReplay.ok, false);
  assert.equal(gapReplay.gap, true);

  // >= 100 missed events forces snapshot fallback
  const tooMany = mirror.eventsSince('room-1', lastSeq - 105, 100);
  assert.equal(tooMany.ok, false);
  assert.equal(tooMany.tooMany, true);
});

test('openStore integrates sqlite-wal engine and fast saveRoom without rewriting rooms.json', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-store-wal-'));
  t.after(() => rm(dir, { recursive: true, force: true }));

  const store = openStore(dir);
  t.after(() => store.close());

  assert.equal(store.status().engine, 'sqlite-wal');
  const firstRoom = store.data.rooms[0];
  const beforeJson = await readFile(join(dir, 'rooms.json'), 'utf8');

  firstRoom.messages.push({ id: 'm-checkpoint', sender: 'codex', text: 'streaming checkpoint' });
  assert.equal(store.saveRoom(firstRoom), true);

  // SQLite mirror has the checkpoint, while rooms.json was not rewritten for the tick
  const mirrored = store.sqlite.readRooms();
  assert.equal(mirrored.rooms[0].messages.at(-1).text, 'streaming checkpoint');
  const afterJson = await readFile(join(dir, 'rooms.json'), 'utf8');
  assert.equal(afterJson, beforeJson);
});

test('SSE /api/rooms/:id/events emits monotonic ids and replays missed deltas via Last-Event-ID', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-sse-replay-'));
  const data = join(dir, 'data');
  const ws = join(dir, 'ws');
  await mkdir(data, { recursive: true });
  await mkdir(ws, { recursive: true });

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dir, { recursive: true, force: true });
  });

  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const storageRes = await fetch(base + '/api/storage').then(r => r.json());
  assert.equal(storageRes.engine, 'sqlite-wal');

  const created = await fetch(base + '/api/rooms', {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: 'SSE 재연결 테스트', workspace: join(dir, 'ws') }),
  }).then(r => r.json());

  // 1) Open SSE, wait for initial burst, then trigger a room update to observe a monotonic event id
  const ac1 = new AbortController();
  const sseRes1 = await fetch(`${base}/api/rooms/${created.id}/events`, { signal: ac1.signal });
  const reader1 = sseRes1.body.getReader();
  const decoder = new TextDecoder();

  let buf1 = '';
  const initialDeadline = Date.now() + 3000;
  while (Date.now() < initialDeadline) {
    const { value, done } = await reader1.read();
    if (done) break;
    buf1 += decoder.decode(value, { stream: true });
    if (buf1.includes('event: storage')) break;
  }

  const upd1 = await fetch(`${base}/api/rooms/${created.id}/settings`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: 'SSE 업데이트 1', notes: 'note-1' }),
  });
  assert.equal(upd1.status, 200);

  let observedId = 0;
  const deadline1 = Date.now() + 3000;
  while (Date.now() < deadline1) {
    const { value, done } = await reader1.read();
    if (done) break;
    buf1 += decoder.decode(value, { stream: true });
    const frames = parseSseFrames(buf1);
    const withId = frames.find(f => Number.isInteger(f.id) && f.id > 0);
    if (withId) {
      observedId = withId.id;
      break;
    }
  }
  ac1.abort();
  assert.ok(observedId > 0, 'SSE frames must carry monotonic numeric id');

  // Trigger two updates while disconnected
  for (const label of ['SSE 업데이트 2', 'SSE 업데이트 3']) {
    const r = await fetch(`${base}/api/rooms/${created.id}/settings`, {
      method: 'POST',
      headers: { origin: base, 'content-type': 'application/json' },
      body: JSON.stringify({ name: label, notes: label }),
    });
    assert.equal(r.status, 200);
  }

  // 2) Reconnect with Last-Event-ID -> must replay missed events > observedId without full snapshot duplication
  const ac2 = new AbortController();
  const sseRes2 = await fetch(`${base}/api/rooms/${created.id}/events`, {
    headers: { 'last-event-id': String(observedId) },
    signal: ac2.signal,
  });
  const reader2 = sseRes2.body.getReader();
  let buf2 = '';
  const deadline2 = Date.now() + 3000;
  while (Date.now() < deadline2) {
    const { value, done } = await reader2.read();
    if (done) break;
    buf2 += decoder.decode(value, { stream: true });
    if (buf2.includes('event: storage')) break;
  }
  ac2.abort();

  const replayed = parseSseFrames(buf2).filter(f => f.event === 'room' || f.event === 'room-delta');
  assert.equal(replayed.length, 2, 'Expected exact 2 missed events replayed on Last-Event-ID reconnect');
  assert.ok(replayed.every(f => Number.isInteger(f.id) && f.id > observedId), 'All replayed events must have seq > Last-Event-ID');
  assert.ok(replayed[1].data.includes('SSE 업데이트 3'));
});
