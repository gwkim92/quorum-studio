// Exercise both implementations on disposable snapshots and SQLite files.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import {
  existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import * as node from '../lib/store.js';
import { createRustStorage } from '../lib/rust-storage.js';
import { rustLibrary } from './rust-binary.mjs';

const rust = createRustStorage(rustLibrary('quorum-storage'));
const snapshot = dir => join(dir, 'rooms.json');
const sha = data => createHash('sha256').update(JSON.stringify(data)).digest('hex');

function sandbox(t) {
  const dir = mkdtempSync(join(tmpdir(), 'quorum-storage-compat-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function usingStore(engine, dir, callback) {
  const store = engine.openStore(dir);
  try {
    return callback(store);
  } finally {
    store.close();
  }
}

function room(id = 'sample') {
  return {
    id, name: '세션 🧭', workspace: '', sessions: { anti: 'acp', claude: 'conversation', codex: 'thread' },
    messages: [{ id: 'm1', author: 'user', text: '검사\n"인용"\\경로\t🧪' }],
    tasks: [{ id: 't1', agent: 'codex', session: 'child', status: 'done', messages: [{ text: '완료' }],
      accountSessions: { alternate: 'other' }, title: '준비', workflowId: 'plan', stepId: 'prepare' }],
    history: [{ id: 'previous', status: 'done' }],
    metadata: { amount: 1e-7, '10': 1e21, '2': 1e-6, nested: [true, null, 0.30000000000000004] },
  };
}

test('Node 저장 → Rust 수정 → Node 재개 시 체크섬과 계정별 세션·사용자 정의 필드를 보존한다', t => {
  const dir = sandbox(t);
  const initial = usingStore(node, dir, store => {
    Object.assign(store.data, { rooms: [room()], nextId: 42, projects: { sample: { revision: 3 } } });
    store.save();
    return structuredClone(store.data);
  });
  const before = readFileSync(snapshot(dir), 'utf8');
  const changed = usingStore(rust, dir, store => {
    assert.deepEqual(store.data, initial);
    assert.equal(readFileSync(snapshot(dir), 'utf8'), before);
    store.data.rooms[0].messages.push({ author: 'claude', text: '답변 확인' });
    store.save();
    const disk = JSON.parse(readFileSync(snapshot(dir), 'utf8'));
    assert.deepEqual(disk, { ...store.data, checksum: sha(store.data) });
    assert.equal(statSync(snapshot(dir)).mode & 0o777, 0o600);
    return structuredClone(store.data);
  });
  usingStore(node, dir, store => assert.deepEqual(store.data, changed));
});

test('양쪽에서 생성한 백업을 다른 엔진으로 내려받고 검증·복원한다', t => {
  const root = sandbox(t);
  for (const [label, source, reader] of [['rust', rust, node], ['node', node, rust]]) {
    const dir = join(root, label);
    const expected = usingStore(source, dir, store => {
      store.data.rooms = [room()];
      store.save();
      const entry = store.createBackup();
      assert.equal(store.createBackup().name, entry.name);
      const path = join(dir, 'backups', entry.name);
      assert.equal(statSync(path).mode & 0o777, 0o600);
      assert.equal(statSync(path).size, entry.bytes);
      assert.deepEqual(reader.readBackup(path).data, store.data);
      return { name: entry.name, data: structuredClone(store.data) };
    });
    const download = join(root, label + '-export.json');
    usingStore(reader, dir, store => {
      const body = store.downloadBackup(expected.name);
      assert.deepEqual(JSON.parse(body).data, expected.data);
      writeFileSync(download, body);
    });
    const dest = join(root, label + '-restored');
    assert.deepEqual(reader.restoreBackupToDirectory(download, dest), { rooms: 1 });
    assert(!existsSync(join(dest, 'server.lock')));
    assert.equal(statSync(snapshot(dest)).mode & 0o777, 0o600);
    usingStore(source, dest, store => assert.deepEqual(store.data, expected.data));
  }
});

test('버전 없는 기존 기록은 읽고 미래 버전은 유효한 이전 백업이 있어도 덮어쓰지 않는다', t => {
  const dir = sandbox(t);
  const legacy = { rooms: [room()] };
  writeFileSync(snapshot(dir), JSON.stringify(legacy));
  usingStore(rust, dir, store => {
    assert.deepEqual(store.data, { ...legacy, version: 1 });
    store.createBackup();
  });
  const next = { ...legacy, version: 2 };
  const future = JSON.stringify({ ...next, checksum: sha(next) });
  writeFileSync(snapshot(dir), future);
  assert.throws(() => rust.openStore(dir));
  assert.equal(readFileSync(snapshot(dir), 'utf8'), future);
  assert(!readdirSync(dir).some(name => name.startsWith('rooms.corrupt-')));
});

test('체크섬 불일치와 유효한 체크섬이 있는 중복 ID도 원본을 유지한 채 거절한다', t => {
  const root = sandbox(t);
  for (const defect of ['checksum', 'duplicate']) {
    const data = { version: 1, rooms: defect === 'duplicate' ? [room(), room()] : [room()] };
    const checksum = sha(data);
    if (defect === 'checksum') data.rooms[0].name = 'changed';
    const dir = join(root, defect);
    mkdirSync(dir);
    const text = JSON.stringify({ ...data, checksum });
    writeFileSync(snapshot(dir), text);
    const path = join(root, defect + '.json');
    writeFileSync(path, JSON.stringify({ backupVersion: 1, createdAt: new Date().toISOString(), sha256: checksum, data }));
    for (const engine of [node, rust]) {
      assert.throws(() => engine.openStore(dir));
      assert.throws(() => engine.readBackup(path));
      assert.throws(() => engine.restoreBackupToDirectory(path, join(dir, 'empty')));
      assert.equal(readFileSync(snapshot(dir), 'utf8'), text);
      assert(!existsSync(snapshot(join(dir, 'empty'))));
    }
  }
});

test('세대 회전 후 최신 백업까지 손상되면 바로 전 정상본으로 복구하고 손상 원본을 보존한다', t => {
  const dir = sandbox(t);
  const backups = join(dir, 'backups');
  const entries = usingStore(rust, dir, store => {
    store.data.rooms = [room()];
    const saved = [];
    for (let n = 1; n <= 5; n++) {
      store.data.rooms[0].name = '세대 ' + n;
      store.save({ autoBackup: false });
      saved.push(store.createBackup());
    }
    assert.equal(store.status().backups.length, 3);
    assert.equal(readdirSync(backups).length, 3);
    return saved.slice(-3);
  });
  // Distinguish generations even on filesystems with coarse clock resolution.
  for (const [index, entry] of entries.entries()) {
    const path = join(backups, entry.name);
    const saved = node.readBackup(path);
    saved.createdAt = new Date(Date.UTC(2025, 10, index + 1)).toISOString();
    if (index === 2) saved.data.rooms[0].name = '손상';
    writeFileSync(path, JSON.stringify(saved));
  }
  const damaged = '{"rooms":[';
  writeFileSync(snapshot(dir), damaged);
  usingStore(rust, dir, store => {
    assert.equal(store.status().health, 'recovered');
    assert.equal(store.data.rooms[0].name, '세대 4');
    assert.equal(store.data.recoveredBackupAt, '2025-11-02T00:00:00.000Z');
  });
  const preserved = readdirSync(dir).filter(name => name.startsWith('rooms.corrupt-'));
  assert.equal(preserved.length, 1);
  assert.equal(readFileSync(join(dir, preserved[0]), 'utf8'), damaged);
  usingStore(node, dir, store => assert.equal(store.data.rooms[0].name, '세대 4'));
});

test('Node와 Rust가 같은 WAL을 번갈아 열어 세션과 방별 최근 이벤트 200건을 호환한다', t => {
  const dir = sandbox(t);
  const expected = usingStore(node, dir, store => {
    Object.assign(store.data, { nextId: 33, projects: { sample: { brief: '요약' } }, rooms: [room(), room('other')] });
    store.save();
    assert.equal(store.appendEvent('other', 'room', 'first'), 1);
    for (let i = 1; i <= 50; i++) assert.equal(store.appendEvent('sample', 'room-delta', { i }), i + 1);
    assert.equal(store.appendEvent('other', 'room-delta', { text: '안녕' }), 52);
    return store.sqlite.readRooms();
  });
  const since = store => [
    store.eventsSince('sample', 1), store.eventsSince('sample', 16, 201),
    store.eventsSince('sample', 117, 100), store.eventsSince('sample', 212),
    store.eventsSince('other', 1), store.eventsSince('missing', 1), store.eventsSince('sample', 217),
  ];
  const result = usingStore(rust, dir, store => {
    assert.equal(store.sqlite.stats().journalMode, 'wal');
    assert.deepEqual(store.sqlite.readRooms(), expected);
    for (let i = 51; i <= 215; i++) {
      assert.equal(store.appendEvent('sample', 'room-delta', JSON.stringify({ i })), i + 2);
    }
    assert.equal(store.sqlite.stats().eventCount, 202);
    const replay = since(store);
    assert.equal(replay[0].gap, true);
    assert.equal(replay[1].events.length, 200);
    assert.equal(replay[2].tooMany, true);
    assert.deepEqual(replay[3].events.map(e => JSON.parse(e.data).i), [211, 212, 213, 214, 215]);
    assert.deepEqual(replay[4].events, [{ seq: 52, event: 'room-delta', data: '{"text":"안녕"}' }]);
    store.data.projects.sample.brief = '다음';
    store.data.rooms.pop();
    store.save();
    return { replay, db: store.sqlite.readRooms() };
  });
  usingStore(node, dir, store => {
    assert.deepEqual(store.sqlite.readRooms(), result.db);
    assert.deepEqual(since(store), result.replay);
    assert.equal(store.appendEvent('sample', 'room', 'snapshot'), 218);
  });
  usingStore(rust, dir, store => {
    assert.deepEqual(store.eventsSince('sample', 217).events, [{ seq: 218, event: 'room', data: 'snapshot' }]);
  });
});

test('진행 중 기록을 재개 지점으로 바꾸고 원래 대화·부분 응답·이력을 한 번만 복구한다', t => {
  const dir = sandbox(t);
  usingStore(node, dir, store => {
    const r = room();
    r.run = { id: 'run', mode: 'work', status: 'running', workflowId: 'plan', taskIds: ['t1', 't2'],
      progress: { active: 't2' }, mcpPermissions: [{ id: 'stale' }] };
    r.messages.push({ id: 'pending', text: '', pending: true });
    r.tasks.push({ id: 't2', stepId: 'edit', workflowId: 'plan', title: '수정', dependsOn: ['prepare'],
      agent: 'claude', session: 'subthread', status: 'running', messages: [{ text: '', partialText: '작업 중간 결과 🧭', pending: true }] });
    store.data.rooms = [r];
    store.save({ autoBackup: false });
  });
  const restored = usingStore(rust, dir, store => {
    const r = store.data.rooms[0];
    assert.equal(r.run.status, 'stopped');
    assert.equal(r.run.resumePoint.taskId, 't2');
    assert.deepEqual(r.run.resumePoint.completed, ['t1']);
    assert.deepEqual(r.run.taskResults, [{ id: 't1', status: 'done' }, { id: 't2', status: 'stopped' }]);
    assert.deepEqual(r.run.mcpPermissions, []);
    assert.equal(r.tasks[1].session, 'subthread');
    assert.equal(r.messages[1].failure.retryable, false);
    const partial = r.tasks[1].messages[0];
    assert.match(partial.text, /^작업 중간 결과 🧭/u);
    assert.equal(partial.failure.retryable, true);
    assert(!('partialText' in partial));
    assert.deepEqual(r.history.map(run => run.id), ['previous', 'run']);
    assert(store.status().backups.some(item => {
      const original = node.readBackup(join(dir, 'backups', item.name)).data.rooms[0];
      return original?.run?.status === 'running' && original.tasks[1].messages[0].pending;
    }));
    return JSON.parse(JSON.stringify(r));
  });
  for (const engine of [node, rust]) {
    usingStore(engine, dir, store => assert.deepEqual(store.data.rooms[0], restored));
  }
});
