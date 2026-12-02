import assert from 'node:assert/strict';
import fs from 'node:fs';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { syncBuiltinESMExports } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
// 계약: import { openStore, readBackup, restoreBackupToDirectory } from '../lib/store.js'
// 네임스페이스로 가져와 아직 없는 내보내기가 있어도 파일 전체가 아니라 해당 테스트만 실패하게 한다.
import * as storeModule from '../lib/store.js';

const { openStore, readBackup, restoreBackupToDirectory } = storeModule;

function tempDir(t, label) {
  const dir = mkdtempSync(join(tmpdir(), `hablyu-${label}-`));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function filesUnder(dir) {
  const found = [];
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) found.push(...filesUnder(path));
    else found.push(path);
  }
  return found;
}

function backupPath(dir, backup) {
  return join(dir, 'backups', backup.name);
}

// 버전 필드가 없는 기존 형식의 rooms.json. 방 세션과 하위 작업 세션은 각 도구의 native session ID다.
function legacyData(marker = 'legacy') {
  return {
    rooms: [{
      id: `room-${marker}`, name: `기존 방 ${marker}`, workspace: '',
      sessions: { codex: `codex-thread-${marker}`, claude: `claude-session-${marker}`, anti: `anti-session-${marker}` },
      tasks: [{
        id: `task-${marker}`, title: '하위 작업', agent: 'codex', status: 'done',
        session: `codex-child-${marker}`, instruction: '기존 작업', createdAt: '2026-11-01T00:00:00.000Z',
        messages: [{ id: `tm-${marker}`, author: 'codex', text: '완료했습니다.', at: '2026-11-01T00:01:00.000Z' }],
      }],
      run: null,
      messages: [{ id: `m-${marker}`, author: 'user', text: '안녕하세요', at: '2026-11-01T00:00:00.000Z' }],
    }],
  };
}

function writeRooms(dir, data) {
  writeFileSync(join(dir, 'rooms.json'), typeof data === 'string' ? data : JSON.stringify(data));
}

function assertSessions(room, marker) {
  assert.equal(room.id, `room-${marker}`);
  assert.deepEqual(room.sessions, {
    codex: `codex-thread-${marker}`, claude: `claude-session-${marker}`, anti: `anti-session-${marker}`,
  });
  assert.equal(room.tasks.find(task => task.id === `task-${marker}`)?.session, `codex-child-${marker}`);
}

test('저장 공간이 부족하면 이전 내보내기와 디스크 기록을 유지하고 상태에 표시한다', t => {
  const dir = tempDir(t, 'disk-full');
  writeRooms(dir, legacyData('disk-full'));
  const store = openStore(dir);
  const original = readFileSync(join(dir, 'rooms.json'), 'utf8');
  const originalStat = fs.statfsSync;
  fs.statfsSync = () => ({ bavail: 1n, bsize: 4096n });
  syncBuiltinESMExports();
  try {
    store.data.rooms[0].name = '저장하지 못한 방 이름';
    assert.throws(() => store.save(), error => error.status === 507);
    assert.equal(store.status().health, 'error');
    assert.match(store.status().saveError, /공간이 부족/);
    assert.equal(readFileSync(join(dir, 'rooms.json'), 'utf8'), original);
    assert.equal(JSON.parse(store.exportBackup()).data.rooms[0].name, '기존 방 disk-full');
  } finally {
    fs.statfsSync = originalStat;
    syncBuiltinESMExports();
  }
  store.save();
  assert.equal(store.status().health, 'ok');
});

test('① 버전 없는 기존 rooms.json의 방과 native session ID를 그대로 열고 다시 저장해도 유지한다', t => {
  const dir = tempDir(t, 'legacy');
  writeRooms(dir, legacyData('legacy'));

  const store = openStore(dir);
  assert.equal(store.data.rooms.length, 1, '기존 방이 예시 방으로 바뀌면 안 됩니다');
  assertSessions(store.data.rooms[0], 'legacy');
  assert.equal(store.data.rooms[0].messages[0].text, '안녕하세요');

  store.save();
  const reopened = openStore(dir);
  assertSessions(reopened.data.rooms[0], 'legacy');
  const status = reopened.status();
  assert.equal(typeof status.health, 'string');
  assert.ok(!status.recoveredAt, '정상 파일을 열었을 때는 복구 시각이 없어야 합니다');
  assert.ok(Array.isArray(status.backups));
});

test('백업은 같은 내용이면 중복 저장하지 않고 <dir>/backups에 남는다', t => {
  const dir = tempDir(t, 'dedupe');
  writeRooms(dir, legacyData('dedupe'));
  const store = openStore(dir);

  const first = store.createBackup();
  assert.equal(typeof first.name, 'string');
  assert.equal(typeof first.createdAt, 'string');
  assert.ok(!Number.isNaN(Date.parse(first.createdAt)));
  assert.ok(Number.isInteger(first.bytes) && first.bytes > 0);
  assert.ok(existsSync(backupPath(dir, first)), '백업 파일은 <dir>/backups/<name>에 있어야 합니다');

  const again = store.createBackup();
  assert.equal(again.name, first.name, '같은 내용은 새 백업을 만들지 않아야 합니다');
  assert.equal(store.status().backups.length, 1);

  store.data.rooms[0].name = '바뀐 이름';
  store.save();
  const second = store.createBackup();
  assert.notEqual(second.name, first.name);
  assert.equal(store.status().backups.length, 2);
  for (const backup of store.status().backups) {
    assert.deepEqual(Object.keys(backup).sort(), ['bytes', 'createdAt', 'name']);
  }

  const read = readBackup(backupPath(dir, second));
  assert.equal(read.createdAt, second.createdAt);
  assert.equal(read.data.rooms[0].name, '바뀐 이름');
  assertSessions(read.data.rooms[0], 'dedupe');
});

test('세대 회전을 지키고 JSON 형식이 유효해도 체크섬 변화는 자동 복구한다', t => {
  const dir = tempDir(t, 'rotation');
  writeRooms(dir, legacyData('rotation'));
  const store = openStore(dir);
  for (let index = 1; index <= 5; index++) {
    store.data.rooms[0].name = '보관 세대 ' + index;
    store.save();
    store.createBackup();
  }
  const recent = store.status().backups;
  assert.equal(recent.length, 3);
  assert.equal(readdirSync(join(dir, 'backups')).length, 3);
  const current = JSON.parse(readFileSync(join(dir, 'rooms.json'), 'utf8'));
  current.rooms[0].name = '검증되지 않은 수정';
  writeRooms(dir, current);
  const repaired = openStore(dir);
  assert.equal(repaired.status().health, 'recovered');
  assert.equal(repaired.data.rooms[0].name, '보관 세대 5');
});

test('② rooms.json이 손상되면 가장 최근 정상 백업으로 자동 복구하고 손상된 원본은 따로 보존한다', t => {
  const dir = tempDir(t, 'recover');
  writeRooms(dir, legacyData('recover'));
  const store = openStore(dir);
  store.createBackup();
  store.data.rooms[0].name = '최신 백업 이름';
  store.save();
  store.createBackup();
  const healthyStatus = store.status();

  const corrupted = '{"rooms":[{"id":"room-recover", 잘린 쓰기';
  writeRooms(dir, corrupted);

  const recovered = openStore(dir);
  assert.equal(recovered.data.rooms[0].name, '최신 백업 이름', '가장 최근 정상 백업을 써야 합니다');
  assertSessions(recovered.data.rooms[0], 'recover');

  const status = recovered.status();
  assert.ok(status.recoveredAt, '복구 시각이 기록되어야 합니다');
  assert.ok(!Number.isNaN(Date.parse(status.recoveredAt)));
  assert.notEqual(status.health, healthyStatus.health, '복구된 상태는 정상 상태와 구분되어야 합니다');

  const preserved = filesUnder(dir).filter(path =>
    path !== join(dir, 'rooms.json') && readFileSync(path, 'utf8') === corrupted);
  assert.equal(preserved.length, 1, '손상된 원본 내용이 다른 파일 하나로 그대로 보존되어야 합니다');

  assert.doesNotThrow(() => JSON.parse(readFileSync(join(dir, 'rooms.json'), 'utf8')));
  assertSessions(openStore(dir).data.rooms[0], 'recover');
});

test('③ 체크섬이 맞지 않는 백업은 읽기와 복원을 거부한다', t => {
  const dir = tempDir(t, 'checksum');
  const marker = 'CHECKSUM-MARKER-0001';
  writeRooms(dir, legacyData(marker));
  const backup = openStore(dir).createBackup();
  const path = backupPath(dir, backup);

  const original = readFileSync(path, 'utf8');
  assert.ok(original.includes(marker), '변조 테스트를 위해 백업 본문에 방 데이터가 평문으로 있어야 합니다');
  // 길이와 JSON 형식은 유지하고 내용만 바꿔, 형식 검사가 아니라 체크섬 검사로만 잡히게 한다.
  writeFileSync(path, original.replaceAll(marker, 'CHECKSUM-MARKER-9999'));

  assert.throws(() => readBackup(path));
  const target = join(tempDir(t, 'checksum-target'), 'restore');
  assert.throws(() => restoreBackupToDirectory(path, target));
  assert.ok(!existsSync(join(target, 'rooms.json')), '거부한 복원은 파일을 남기면 안 됩니다');
});

test('③ 파일이 있는 기존 폴더에는 복원하지 않고, 새 빈 폴더에는 복원한다', t => {
  const dir = tempDir(t, 'restore');
  writeRooms(dir, legacyData('restore'));
  const path = backupPath(dir, openStore(dir).createBackup());

  const occupied = tempDir(t, 'occupied');
  const existing = JSON.stringify({ rooms: [{ id: 'keep-me', sessions: {}, tasks: [], messages: [], run: null }] });
  writeRooms(occupied, existing);
  assert.throws(() => restoreBackupToDirectory(path, occupied));
  assert.equal(readFileSync(join(occupied, 'rooms.json'), 'utf8'), existing, '기존 파일은 그대로 있어야 합니다');

  const other = tempDir(t, 'occupied-other');
  writeFileSync(join(other, 'note.txt'), '다른 파일');
  assert.throws(() => restoreBackupToDirectory(path, other));
  assert.ok(!existsSync(join(other, 'rooms.json')));

  const empty = tempDir(t, 'empty');
  restoreBackupToDirectory(path, empty);
  assertSessions(openStore(empty).data.rooms[0], 'restore');
});

test('④ 앱 재시작으로 중단된 부분 응답을 text나 partialText에 남기고 방·하위 native session ID를 보존한다', t => {
  const dir = tempDir(t, 'partial');
  const data = legacyData('partial');
  const room = data.rooms[0];
  const roomPartial = '첫 번째 원인은 저장 순서이고, 두 번째는';
  const taskPartial = '테스트 세 개 중 두 개를 고쳤고 남은 하나는';
  room.run = { id: 'run-partial', status: 'running', mode: 'work', stage: '작업 중', agents: { codex: {} }, taskIds: ['task-partial'] };
  room.messages.push({ id: 'pending-room', author: 'claude', text: roomPartial, pending: true, at: '2026-11-01T00:02:00.000Z' });
  Object.assign(room.tasks[0], { status: 'running' });
  room.tasks[0].messages.push({ id: 'pending-task', author: 'codex', text: taskPartial, pending: true, at: '2026-11-01T00:03:00.000Z' });
  writeRooms(dir, data);

  const assertKept = (current, label) => {
    assertSessions(current, 'partial');
    const roomMessage = current.messages.find(item => item.id === 'pending-room');
    const taskMessage = current.tasks[0].messages.find(item => item.id === 'pending-task');
    for (const [item, partial] of [[roomMessage, roomPartial], [taskMessage, taskPartial]]) {
      assert.ok(item, `${label}: 중단된 메시지가 남아 있어야 합니다`);
      assert.ok(!item.pending, `${label}: 중단된 메시지는 진행 중 상태가 아니어야 합니다`);
      assert.ok(
        String(item.text ?? '').includes(partial) || item.partialText === partial,
        `${label}: 받은 부분 응답이 text 또는 partialText에 남아야 합니다 (text=${JSON.stringify(item.text)}, partialText=${JSON.stringify(item.partialText)})`,
      );
    }
    assert.notEqual(current.run?.status, 'running');
    assert.notEqual(current.tasks[0].status, 'running');
  };

  assertKept(openStore(dir).data.rooms[0], '첫 재시작');
  assertKept(openStore(dir).data.rooms[0], '두 번째 재시작');
});
