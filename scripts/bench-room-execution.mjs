// Measure local dispatch and delivery through one open room subscription.
// The installed host sees only the temporary project's stub CLI on PATH.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { performance } from 'node:perf_hooks';
import { DatabaseSync } from 'node:sqlite';
import { hash, historyConfig, seed, subscribe, summarize } from './bench-room-fixture.mjs';
import { fixture } from './rust-classic-fixture.mjs';

const binary = resolve(process.argv[2] || 'target/release/quorum-native');
const config = { ...historyConfig, mode: 'discuss', warmups: 2, samples: 11 };
const id = 'room-0';
const reply = 'Synthetic reply';
const cleanup = [];

function readRoom(path) {
  const {checksum, ...data} = JSON.parse(readFileSync(path, 'utf8'));
  assert.equal(checksum, hash(JSON.stringify(data)));
  assert.equal(data.rooms.length, config.rooms);
  return data.rooms.find(room => room.id === id);
}

try {
  const {dir, home, projects, token, start} = fixture({ after: fn => cleanup.push(fn) }, {binary});
  const root = projects[0].root;
  const bytes = seed(dir, root);
  const store = join(dir, 'projects', hash(root), 'native-rooms.json');
  const history = readRoom(store).messages;
  writeFileSync(join(home, 'claude'), `#!/bin/sh
/bin/cat >/dev/null
echo '{"type":"result","session_id":"fixture","result":"${reply}"}'
`, {mode: 0o700});
  const {address, classic} = await start();
  const {nextRoom} = await subscribe(address, token, id, cleanup);
  const accepted = [], completed = [], expected = [];
  const transcript = messages => messages.map(m => [m.runId, m.author, m.text]);
  for (let i = 0; i < config.warmups + config.samples; i++) {
    const body = {mode: config.mode, text: '@claude Test ' + i};
    const begin = performance.now();
    const {runId} = await classic('rooms/' + id + '/message', {body, status: 202});
    const ack = performance.now() - begin;
    let room;
    do {
      room = await nextRoom();
    } while (room.run?.id !== runId || room.run.status === 'running');
    const elapsed = performance.now() - begin;
    assert.equal(room.run.status, 'done', room.run.error);
    expected.push([runId, 'user', body.text], [runId, 'claude', reply]);
    assert.deepEqual(transcript(room.messages.slice(history.length)), expected);
    if (i >= config.warmups) {
      accepted.push(ack);
      completed.push(elapsed);
    }
  }

  // Verify the actual files and SQLite row outside the timed path.
  assert.equal((await classic('storage')).health, 'ok');
  const db = new DatabaseSync(join(dir, 'quorum.sqlite'), {readOnly: true});
  try {
    const mirror = JSON.parse(db.prepare('SELECT json FROM rooms WHERE id = ?').get(id).json);
    for (const room of [readRoom(store), readRoom(join(dir, 'rooms.json')), mirror]) {
      assert.equal(room.nativeRun.status, 'done');
      assert.equal(room.nativeRun.id, expected.at(-1)[0]);
      assert.deepEqual(room.messages.slice(0, history.length), history);
      assert.deepEqual(transcript(room.messages.slice(history.length)), expected);
    }
  } finally {
    db.close();
  }
  console.log(JSON.stringify({runtime: hash(readFileSync(binary)).slice(0, 12), config, bytes,
    initialMessages: history.length, accept: summarize(accepted), sendToDone: summarize(completed)}));
} finally {
  for (const close of cleanup.reverse()) await close();
}
