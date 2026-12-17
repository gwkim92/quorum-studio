// Run against an explicitly chosen installed-mode executable with synthetic
// projects, private credentials and an ephemeral loopback server.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { performance } from 'node:perf_hooks';
import { fixture } from './rust-classic-fixture.mjs';

const binary = resolve(process.argv.slice(2).find(arg => !arg.startsWith('--')) || 'target/release/quorum-native');
const chrome = process.argv.includes('--chrome');
const plain = process.argv.includes('--plain');
const hash = value => createHash('sha256').update(value).digest('hex');
const config = { rooms: 24, messages: 180, tasks: 6, samples: 33 };
const at = '2025-01-01T00:00:00Z';
function seed(dir, root) {
  const message = i => ({ id: 'message-' + i, author: i % 2 ? 'codex' : 'user',
    at, text: 'Synthetic benchmark content. '.repeat(12) + i,
    trace: plain ? undefined : [{ label: 'check', kind: 'tool', at, detail: 'test complete' }] });
  const rooms = Array.from({length: config.rooms}, (_, i) => ({
    id: 'room-' + i, name: 'Workspace ' + i, workspace: root, createdAt: at, coordinator: 'codex',
    messages: Array.from({length: i ? config.messages : config.messages * 8}, (_, j) => message(j)),
    tasks: Array.from({length: config.tasks}, (_, k) => ({
      id: 'task-' + k, title: 'Review ' + k, agent: 'codex', status: 'done', messages: [message(k)],
    })),
  }));
  const data = { version: 1, rooms, nativeProject: root };
  const bytes = JSON.stringify({ ...data, checksum: hash(JSON.stringify(data)) });
  writeFileSync(join(dir, 'projects', hash(root), 'native-rooms.json'), bytes, {mode: 0o600});
  return bytes.length;
}

async function sample(action, n = config.samples) {
  const times = [];
  for (let i = 0; i < n + 3; i++) {
    const start = performance.now();
    await action(i);
    if (i >= 3) times.push(performance.now() - start);
  }
  times.sort((a, b) => a - b);
  const percentile = p => Number(times[Math.ceil(p * n) - 1].toFixed(3));
  return { count: n, medianMs: percentile(0.5), p95Ms: percentile(0.95) };
}

const cleanup = [];
try {
  const {dir, home, projects, token, start} = fixture({ after: fn => cleanup.push(fn) }, {binary});
  const bytes = seed(dir, projects[0].root);
  const {address, classic} = await start();
  const list = () => classic('rooms');
  const read = i => classic('rooms/room-' + i);
  const readLong = async () => assert.equal((await read(0)).messages.length, config.messages * 8);
  const results = { runtime: hash(readFileSync(binary)).slice(0, 12), config, bytes };
  if (chrome) {
    const {measureRoom} = await import('./bench-room-browser.mjs');
    results.browser = await measureRoom({home, address, classic, token, messages:config.messages * 8, sample});
    results.plain = plain;
  } else {
    results.list = await sample(async () => assert.equal((await list()).length, config.rooms));
    results.longRoom = await sample(readLong);
    results.switchRoom = await sample(async i => {
      const id = i % (config.rooms - 1) + 1;
      assert.equal((await read(id)).id, 'room-' + id);
    });
    results.parallel = await sample(() => Promise.all([readLong(), readLong(), list(), list()]), 15);
    results.rename = await sample(async i => {
      const name = 'changed-' + i;
      await classic('rooms/room-0/rename', { body: {name} });
      assert.equal((await read(0)).name, name);
      assert.equal((await list()).find(r => r.id === 'room-0').name, name);
    }, 9);
    async function subscribers(id, count) {
      const streams = await Promise.all(Array.from({length:count}, () => subscribe(address,token,id)));
      const rename = async i => {
        const name = 'notification-' + count + '-' + i;
        await classic('rooms/' + id + '/rename', { body: {name} });
        await Promise.all(streams.map(async stream => assert.equal((await stream.nextRoom()).name,name)));
      };
      const timings = await sample(rename, count === 1 ? 11 : 7);
      await Promise.all(streams.map(stream => stream.close()));
      return timings;
    }
    results.saveToEvent = await subscribers('room-1', 1);
    results.eightViewers = await subscribers('room-0', 8);
  }
  console.log(JSON.stringify(results));
} finally {
  for (const close of cleanup.reverse()) await close();
}


async function subscribe(address,token,id) {
  const controller = new AbortController();
  cleanup.push(() => controller.abort());
  const response = await fetch(new URL('/api/rooms/' + id + '/events', address), {
    headers: { 'x-quorum-auth': token, 'x-quorum-classic': '1' },
    signal: AbortSignal.any([controller.signal, AbortSignal.timeout(90000)]),
  });
  assert.equal(response.status, 200);
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = '';
  async function nextRoom() {
    while (true) {
      const end = buffer.indexOf('\n\n');
      if (end >= 0) {
        const frame = buffer.slice(0, end);
        buffer = buffer.slice(end + 2);
        const room = frame.match(/(?:^|\n)event: room\ndata: (.+)$/u);
        if (room) return JSON.parse(room[1]);
      } else {
        const { value, done } = await reader.read();
        assert.equal(done, false);
        buffer += value;
      }
    }
  }
  assert.equal((await nextRoom()).id, id);
  return {nextRoom, close: () => reader.cancel()};
}
