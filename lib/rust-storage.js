// A trusted native build implements the same synchronous room-store
// interface as lib/store.js. The active JS objects stay owned by collaboration.
import { isAbsolute, join, resolve } from 'node:path';
import { backupInterval, seed, storageError } from './store.js';
import { settleBrief } from './room-brief.js';

const now = () => new Date().toISOString();
const messages = new Map([
  ['STORE_VERSION', '현재 앱에서 열 수 없는 채팅 데이터 버전입니다.'],
  ['CORRUPT', '채팅 데이터를 읽을 수 없습니다. 유효한 백업을 확인하세요.'],
  ['UNSUPPORTED_JSON', '저장 형식을 읽을 수 없어 기존 데이터를 보존했습니다.'],
  ['INVALID_BACKUP', '백업 형식 또는 체크섬이 올바르지 않습니다.'],
  ['NOT_EMPTY', '복원 대상은 비어 있는 폴더여야 합니다.'],
  ['NOT_FOUND', '이 백업을 찾을 수 없습니다.'],
  ['BACKUP_BUDGET', '자동 백업 폴더의 저장 한도에 도달했습니다.'],
  ['CLOSED', '이미 닫힌 저장소입니다.'],
]);

// Only native error codes cross the API. Do not surface a path, query or
// arbitrary contents of a damaged session in an HTTP error or a log.
function invoke(call) {
  try { return call(); }
  catch (error) {
    const code = error.code === 'GenericFailure' && /^[A-Z_]+$/u.test(error.message) ? error.message : 'IO';
    const failure = storageError({ code });
    if (messages.has(code)) failure.message = messages.get(code);
    if (code === 'NOT_FOUND') failure.status = 404;
    throw failure;
  }
}

function mirror(handle, dir) {
  const file = join(dir, 'quorum.sqlite');
  let closed = false;
  const query = (op, value = {}) => invoke(() => JSON.parse(handle.sqlite(op, JSON.stringify(value))));
  return {
    file,
    syncAll(data) {
      return !closed && Array.isArray(data?.rooms) && query('syncAll', { data, now: now() });
    },
    syncRoom(room) {
      return !closed && Boolean(room?.id) && query('syncRoom', { room, now: now() });
    },
    readRooms: () => closed ? null : query('readRooms'),
    appendEvent(roomId, event, payload) {
      if (closed || !roomId || !event) return 0;
      return query('appendEvent', {
        roomId: String(roomId), event: String(event), now: Date.now(),
        payload: typeof payload === 'string' ? payload : JSON.stringify(payload),
      });
    },
    eventsSince(roomId, afterSeq, limit = 100) {
      const seq = Number(afterSeq);
      if (closed || !roomId || !Number.isSafeInteger(seq) || seq <= 0) return { ok: false, events: [] };
      return query('eventsSince', { roomId: String(roomId), afterSeq: seq, limit });
    },
    stats: () => closed ? { engine: 'sqlite-wal', closed: true } : { ...query('stats'), file },
    close() {
      if (!closed) handle.close();
      closed = true;
    },
  };
}

function open(handle, dir, { onState = () => {} } = {}) {
  const initial = invoke(() => JSON.parse(handle.load()));
  const data = initial.data || { ...seed(), version: 1 };
  for (const id of initial.interrupted) {
    const room = data.rooms.find(r => r.id === id);
    try {
      const brief = settleBrief(room.brief, { runId: room.run.id, now: room.run.endedAt, status: 'stopped' });
      if (brief) room.brief = brief;
    } catch {}
  }
  let report = JSON.parse(handle.status());
  let sqlite = null;
  let backupError = initial.backupFailed ? '백업 폴더나 저장 상태를 확인하세요.' : '';
  let saveError = '';
  let lastBackupAttempt = 0;
  let closed = false;

  function status() {
    return {
      ...report, backend: 'rust', health: saveError ? 'error' : data.recoveredAt ? 'recovered' : 'ok',
      recoveredAt: data.recoveredAt || '', recoveredBackupAt: data.recoveredBackupAt || '',
      backups: report.backups.map(entry => ({ ...entry })), saveError, backupError,
    };
  }

  function ensureOpen() {
    if (closed) throw Object.assign(Error(messages.get('CLOSED')), { code: 'CLOSED', status: 503 });
  }

  function createBackup() {
    ensureOpen();
    let entry;
    try {
      entry = invoke(() => JSON.parse(handle.createBackup()));
    } catch (failure) {
      backupError = failure.code === 'BACKUP_BUDGET' ? failure.message : '백업을 만들지 못했습니다. 저장 공간 또는 폴더 권한을 확인하세요.';
      report = JSON.parse(handle.status());
      onState(status());
      throw Object.assign(failure, { message: backupError });
    }
    const notify = backupError || !report.backups.some(b => b.name === entry.name);
    backupError = '';
    report = JSON.parse(handle.status());
    if (notify) onState(status());
    return entry;
  }

  function save({ autoBackup = true } = {}) {
    ensureOpen();
    try {
      invoke(() => handle.save(JSON.stringify(data)));
    } catch (failure) {
      if (saveError !== failure.message) {
        saveError = failure.message;
        onState(status());
      }
      throw failure;
    }
    report = JSON.parse(handle.status());
    if (!sqlite && report.engine === 'sqlite-wal') sqlite = mirror(handle, dir);
    const degraded = sqlite && report.engine !== 'sqlite-wal';
    if (degraded) {
      sqlite.close();
      sqlite = null;
    }
    if (degraded || saveError) {
      saveError = '';
      onState(status());
    }
    if (autoBackup && Date.now() - Math.max(lastBackupAttempt, Date.parse(report.backups[0]?.createdAt) || 0) >= backupInterval) {
      lastBackupAttempt = Date.now();
      try { createBackup(); } catch {}
    }
  }

  save();
  return {
    data, status, save, createBackup,
    exportBackup: () => invoke(() => handle.exportBackup()),
    downloadBackup: name => invoke(() => handle.downloadBackup(name)),
    get sqlite() { return sqlite; },
    saveRoom(room) {
      ensureOpen();
      if (!sqlite) return save({ autoBackup: false });
      const saved = sqlite.syncRoom(room);
      if (saved) report.lastSavedAt = now();
      return saved;
    },
    appendEvent(...args) {
      try { return sqlite?.appendEvent(...args) || 0; }
      catch { return 0; }
    },
    eventsSince(...args) {
      try { return sqlite?.eventsSince(...args) || { ok: false, events: [] }; }
      catch { return { ok: false, events: [] }; }
    },
    close() {
      closed = true;
      sqlite?.close();
    },
  };
}

export function createRustStorage(library) {
  if (!isAbsolute(library)) throw TypeError('Expected an absolute storage library path');
  const addon = { exports: {} };
  process.dlopen(addon, library);
  const { AuthV1, StorageV1, readBackupV1, restoreBackupV1 } = addon.exports;
  if (![AuthV1, StorageV1, readBackupV1, restoreBackupV1].every(fn => typeof fn === 'function')) {
    throw Error('Unsupported storage library');
  }
  return Object.freeze({
    createAuthPolicy() {
      const policy = new AuthV1();
      return input => JSON.parse(policy.decide(JSON.stringify(input)));
    },
    openStore(directory, options) {
      const dir = resolve(directory);
      const handle = invoke(() => new StorageV1(dir));
      try { return open(handle, dir, options); }
      catch (error) { handle.close(); throw error; }
    },
    readBackup: path => invoke(() => JSON.parse(readBackupV1(resolve(path)))),
    restoreBackupToDirectory: (file, target) => ({ rooms: invoke(() => restoreBackupV1(resolve(file), resolve(target))) }),
  });
}
