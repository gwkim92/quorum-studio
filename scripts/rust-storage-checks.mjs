// Only disposable stores. The crash test kills its own short-lived fixture
// after it has committed a streaming checkpoint, without a server or account.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {
  existsSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { createRustStorage } from '../lib/rust-storage.js';
import { rustLibrary } from './rust-binary.mjs';

const library = rustLibrary('quorum-storage');
const rust = createRustStorage(library);

function temp(t) {
  const dir = mkdtempSync(join(tmpdir(), 'quorum-rust-checkpoint-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function running(dir) {
  const store = rust.openStore(dir);
  const task = { id: 'child', agent: 'codex', session: 'native', status: 'running', messages: [
    { id: 'b', author: 'codex', text: '', pending: true },
  ] };
  store.data.rooms = [{
    id: 'work', name: '정상 저장', run: { id: 'current', status: 'running', mode: 'work', taskIds: ['child'] },
    tasks: [task], messages: [{ id: 'a', author: 'claude', text: '처음', pending: true }],
  }];
  store.save();
  return store;
}

test('실행 도중 프로세스가 종료되면 SQLite에만 있던 부분 응답을 복구하고 완료나 권한은 승계하지 않는다', t => {
  const dir = temp(t);
  const source = import.meta.url;
  const child = spawnSync(process.execPath, ['--input-type=module', '-e', [
    "import { createRustStorage } from " + JSON.stringify(new URL('../lib/rust-storage.js', source).href) + ";",
    "const rust = createRustStorage(process.argv[1]);",
    running.toString(),
    "const store = running(process.argv[2]);",
    "const room = store.data.rooms[0];",
    "room.messages[0].text = '처음부터 마지막까지';",
    "room.tasks[0].messages[0].partialText = '아직 저장 전인 응답';",
    "room.tasks[0].status = 'done';",
    "room.fullAccess = true;",
    "room.tasks[0].session = 'different';",
    "if (!store.saveRoom(room)) process.exit(3);",
    "process.kill(process.pid, 'SIGKILL');",
  ].join('\n'), library, dir], {
    cwd: dir, timeout: 10000, encoding: 'utf8', env: { HOME: dir, TMPDIR: dir },
  });
  assert.ifError(child.error);
  assert.equal(child.signal, 'SIGKILL', child.stderr);
  const snapshot = join(dir, 'rooms.json');
  assert.doesNotMatch(readFileSync(snapshot, 'utf8'), /마지막까지|저장 전인/);
  for (let i = 0; i < 2; i++) {
    const store = rust.openStore(dir);
    try {
      const room = store.data.rooms[0];
      assert.match(room.messages[0].text, /^처음부터 마지막까지/u);
      assert.match(room.tasks[0].messages[0].text, /^아직 저장 전인 응답/u);
      assert.equal(room.fullAccess, undefined);
      assert.equal(room.tasks[0].session, 'native');
      assert.equal(room.run.status, 'stopped');
      assert.equal(room.tasks[0].status, 'stopped');
      assert.equal(room.history.length, 1);
      assert.equal(room.messages.length, 2);
    } finally { store.close(); }
  }
});

test('체크포인트의 저장 기준 또는 본문이 변하면 JSON 기록을 유지한다', t => {
  for (const sql of [
    "UPDATE checkpoints SET base='wrong'",
    "UPDATE rooms SET json=replace(json,'부분 응답','가짜 응답')",
  ]) {
    const dir = temp(t);
    const store = running(dir);
    const room = store.data.rooms[0];
    room.messages[0].text = '처음 부분 응답';
    assert.ok(store.saveRoom(room));
    store.close();
    const db = new DatabaseSync(join(dir, 'quorum.sqlite'));
    try { db.exec(sql); } finally { db.close(); }
    const reopened = rust.openStore(dir);
    try {
      assert.doesNotMatch(reopened.data.rooms[0].messages[0].text, /부분 응답|가짜 응답/);
    } finally { reopened.close(); }
  }
});

test('쓰기 실패는 마지막 정상 내보내기를 유지하고 저장 경로가 복구되면 경고가 사라진다', t => {
  const dir = temp(t);
  const states = [];
  const store = rust.openStore(dir, { onState: state => states.push(state.health) });
  t.after(() => store.close());
  const previous = JSON.parse(store.exportBackup()).sha256;
  const file = join(dir, 'rooms.json');
  const kept = join(dir, 'kept.json');
  renameSync(file, kept);
  const unchanged = readFileSync(kept);
  symlinkSync(kept, file);
  store.data.rooms[0].name = '수정';
  assert.throws(() => store.save(), { status: 503 });
  assert.equal(states.at(-1), 'error');
  assert.equal(JSON.parse(store.exportBackup()).sha256, previous);
  assert.deepEqual(readFileSync(kept), unchanged);
  rmSync(file);
  renameSync(kept, file);
  store.save();
  assert.equal(states.at(-1), 'ok');
  assert.notEqual(JSON.parse(store.exportBackup()).sha256, previous);
  assert.throws(() => store.downloadBackup('../rooms.json'), { status: 404 });
  store.close();
  assert.throws(() => store.save(), { code: 'CLOSED' });
});

test('DB 파일이 손상돼도 JSON을 사용하고 주 저장본과 백업이 모두 없으면 DB를 초기화하지 않는다', t => {
  const dir = temp(t);
  const file = join(dir, 'quorum.sqlite');
  const db = 'invalid db fixture';
  writeFileSync(file, db);
  assert.throws(() => rust.openStore(dir));
  assert.equal(readFileSync(file, 'utf8'), db);
  writeFileSync(join(dir, 'rooms.json'), '{"rooms":[]}');
  const store = rust.openStore(dir);
  try {
    assert.equal(store.status().engine, 'json');
    assert.equal(store.sqlite, null);
    assert.equal(store.appendEvent('room', 'room', {}), 0);
    store.data.rooms.push({ id: 'x', name: 'json', tasks: [], messages: [] });
    store.save();
    assert.equal(JSON.parse(store.exportBackup()).data.rooms[0].id, 'x');
  } finally { store.close(); }
});

test('Rust CLI 검증과 빈 폴더 복원이 정상 백업에만 성공한다', t => {
  const dir = temp(t);
  const file = join(dir, 'backup.json');
  const target = join(dir, 'restored');
  const entry = fileURLToPath(new URL('./data.js', import.meta.url));
  const run = (...args) => spawnSync(process.execPath, [entry, '--rust', ...args], { cwd: dir, timeout: 30000, encoding: 'utf8' });
  const store = rust.openStore(dir);
  try { writeFileSync(file, store.exportBackup()); } finally { store.close(); }
  assert.equal(run('verify', file).status, 0);
  assert.equal(run('restore', file, target).status, 0);
  const saved = readFileSync(join(target, 'rooms.json'));
  assert.equal(run('restore', file, target).status, 1);
  assert.deepEqual(readFileSync(join(target, 'rooms.json')), saved);
  writeFileSync(file, 'invalid PRIVATE_SAMPLE');
  const rejected = run('restore', file, target + '-other');
  assert.equal(rejected.status, 1);
  assert.doesNotMatch(rejected.stderr, /PRIVATE_SAMPLE/);
  assert.equal(existsSync(target + '-other'), false);
});
