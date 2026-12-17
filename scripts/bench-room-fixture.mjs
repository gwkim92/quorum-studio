// Shared synthetic history, timing summary and authenticated room subscription.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

export const hash = value => createHash('sha256').update(value).digest('hex');
export const historyConfig = { rooms: 24, messages: 180, tasks: 6 };
const at = '2025-01-01T00:00:00Z';
export function seed(dir, root, plain = false) {
  const config = historyConfig;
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

export function summarize(times) {
  const n = times.length;
  times.sort((a, b) => a - b);
  const percentile = p => Number(times[Math.ceil(p * n) - 1].toFixed(3));
  return { count: n, medianMs: percentile(0.5), p95Ms: percentile(0.95) };
}

export async function subscribe(address,token,id,cleanup) {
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
