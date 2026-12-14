import { createHash, randomUUID } from 'node:crypto';
import {
  closeSync, existsSync, fsyncSync, linkSync, lstatSync, mkdirSync, openSync, readFileSync, readdirSync,
  renameSync, statfsSync, statSync, unlinkSync, writeFileSync,
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { settleBrief } from './room-brief.js';
import { openSqliteMirror } from './sqlite-store.js';

const version = 1;
export const backupInterval = 60 * 60 * 1000;
const backupCount = 3;
const backupBudget = 128 * 1024 * 1024;
const reserve = 16 * 1024 * 1024;
const backupName = /^rooms-\d{4}-\d\d-\d\dT\d\d-\d\d-\d\d-\d{3}Z-[a-f0-9-]{36}\.json$/u;
const hash = text => createHash('sha256').update(text).digest('hex');
const isRecord = value => value && typeof value === 'object' && !Array.isArray(value);
const nonempty = value => typeof value === 'string' && value.length > 0;

function validateData(data) {
  if (isRecord(data) && ![undefined, version].includes(data.version)) {
    throw Object.assign(Error('현재 앱에서 열 수 없는 채팅 데이터 버전입니다.'), { code: 'STORE_VERSION' });
  }
  if (!isRecord(data) || !Array.isArray(data.rooms)) {
    throw Error('채팅 데이터 형식을 확인할 수 없습니다.');
  }
  const uniqueIds = records => records.every(item => isRecord(item) && nonempty(item.id))
    && new Set(records.map(item => item.id)).size === records.length;
  if (!uniqueIds(data.rooms) || data.rooms.some(room =>
    !nonempty(room.name) || !Array.isArray(room.messages) || !Array.isArray(room.tasks)
    || !room.messages.every(item => isRecord(item) && typeof item.text === 'string')
    || !uniqueIds(room.tasks) || room.tasks.some(task => !Array.isArray(task.messages)
      || !task.messages.every(item => isRecord(item) && typeof item.text === 'string'))
    || (room.sessions !== undefined && !isRecord(room.sessions))
    || (room.history !== undefined && (!Array.isArray(room.history) || !uniqueIds(room.history))))) {
    throw Error('채팅방이나 작업 세션 기록이 손상됐습니다.');
  }
  return data;
}

function freeSpace(dir, bytes) {
  const space = statfsSync(dir, { bigint: true });
  if (space.bavail * space.bsize < BigInt(bytes + reserve)) {
    throw Object.assign(Error('저장 공간이 부족합니다.'), { code: 'ENOSPC' });
  }
}

function syncDirectory(dir) {
  const fd = openSync(dir, 'r');
  try { fsyncSync(fd); } finally { closeSync(fd); }
}

export function atomicWrite(file, text) {
  const dir = dirname(file);
  freeSpace(dir, Buffer.byteLength(text));
  const temporary = file + '.' + randomUUID() + '.part';
  let created = false;
  try {
    const fd = openSync(temporary, 'wx', 0o600);
    created = true;
    try {
      writeFileSync(fd, text, 'utf8');
      fsyncSync(fd);
    } finally {
      closeSync(fd);
    }
    renameSync(temporary, file);
    created = false;
    syncDirectory(dir);
  } finally {
    if (created) {
      try { unlinkSync(temporary); } catch {}
    }
  }
}

function backupText(data, createdAt = new Date().toISOString()) {
  const sha256 = hash(JSON.stringify(data));
  return JSON.stringify({ backupVersion: version, createdAt, sha256, data });
}

function encodeStore(data) {
  const body = JSON.stringify(data);
  return body.slice(0, -1) + ',"checksum":' + JSON.stringify(hash(body)) + '}';
}

function decodeStore(text) {
  const parsed = validateData(JSON.parse(text));
  const { checksum, ...data } = parsed;
  if (data.version === version && checksum !== hash(JSON.stringify(data))) {
    throw Error('채팅 파일의 체크섬이 일치하지 않습니다.');
  }
  return data;
}

export function readBackup(path) {
  const snapshot = JSON.parse(readFileSync(path, 'utf8'));
  if (!isRecord(snapshot) || snapshot.backupVersion !== version || !Number.isFinite(Date.parse(snapshot.createdAt))) {
    throw Error('합류 백업 형식을 확인할 수 없습니다.');
  }
  validateData(snapshot.data);
  if (snapshot.sha256 !== hash(JSON.stringify(snapshot.data))) throw Error('백업 체크섬이 일치하지 않습니다.');
  return snapshot;
}

export function restoreBackupToDirectory(backupPath, targetDir) {
  const { data } = readBackup(backupPath);
  const dir = resolve(targetDir);
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  if (readdirSync(dir).length) throw Error('복원 대상은 비어 있는 폴더여야 합니다.');
  const lock = join(dir, 'server.lock');
  writeFileSync(lock, process.pid + ':' + randomUUID(), { flag: 'wx', mode: 0o600 });
  try {
    if (readdirSync(dir).some(name => name !== 'server.lock')) throw Error('복원 대상에 기존 데이터가 있습니다.');
    atomicWrite(join(dir, 'rooms.json'), encodeStore({ ...data, version }));
  } finally {
    unlinkSync(lock);
  }
  return { rooms: data.rooms.length };
}

function backupEntries(dir) {
  try {
    return readdirSync(dir).filter(name => backupName.test(name)).flatMap(name => {
      try {
        const path = join(dir, name);
        const stat = lstatSync(path);
        if (!stat.isFile()) return [];
        const { createdAt, sha256 } = readBackup(path);
        return [{ name, createdAt, sha256, bytes: stat.size }];
      } catch { return []; }
    }).sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  } catch (error) {
    if (error.code === 'ENOENT') return [];
    throw error;
  }
}

export function storageError(error) {
  const full = error.code === 'ENOSPC' || error.code === 'EDQUOT';
  return Object.assign(Error(full ? '채팅을 디스크에 저장할 공간이 부족합니다.' : '채팅 데이터를 디스크에 저장하지 못했습니다.'),
    { status: full ? 507 : 503, code: error.code, cause: error });
}

export function message(author, text, extra = {}) {
  return { id: randomUUID(), author, text, at: new Date().toISOString(), ...extra };
}

export function seed() {
  const room = {
    id: 'demo', name: '협업 예시', workspace: '', demo: true, sessions: {}, tasks: [], run: null,
    messages: [
      message('user', '카드 이동 기능을 배포하기 전에 셋이 한 번 점검해 줘. 어디부터 볼까?'),
      message('anti', '드래그로 옮긴 카드가 새로고침 뒤에도 같은 열에 남는지 확인하겠습니다. 키보드로 옮길 때도 같은 동작을 기대할 수 있어야 해요.'),
      message('claude', '안티 의견에 동의해요. 이동 요청이 실패했을 때 카드 위치를 되돌리고, 사용자에게 다시 시도할 방법을 보여 주는지도 함께 보겠습니다.'),
      message('codex', '저는 카드 이동을 저장하는 코드와 테스트를 확인할게요. 안티가 찾은 재현 조건을 받으면 실패 상황을 테스트에도 추가하겠습니다.'),
    ],
  };
  room.tasks = [
    { id: 'demo-flow', title: '카드 이동 흐름 확인', agent: 'anti', status: 'done', session: 'demo-flow', instruction: '이동 후 새로고침과 키보드 동작을 확인하는 예시', messages: [
      message('anti', '예시 결과입니다. 카드 이동 후 새로고침과 키보드 이동을 검증 항목으로 정리했습니다.'),
    ], createdAt: new Date().toISOString() },
    { id: 'demo-tests', title: '실패 상황 테스트 검토', agent: 'codex', status: 'done', session: 'demo-tests', instruction: '이동 저장과 실패 복구 테스트를 정리하는 예시', messages: [
      message('codex', '예시 결과입니다. 저장 실패 시 원래 위치로 돌아오는지 확인하는 테스트가 필요합니다.'),
    ], createdAt: new Date().toISOString() },
  ];
  return { rooms: [room] };
}

export function openStore(dir, { onState = () => {} } = {}) {
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const file = join(dir, 'rooms.json');
  const backupDir = join(dir, 'backups');
  let backups = [];
  let persisted;
  let saveError = '';
  let backupError = '';
  try { backups = backupEntries(backupDir); }
  catch { backupError = '백업 폴더를 열 수 없습니다.'; }
  let lastSavedAt = '';
  let data;
  try {
    persisted = readFileSync(file, 'utf8');
    data = decodeStore(persisted);
    lastSavedAt = statSync(file).mtime.toISOString();
  } catch (error) {
    if (error.code === 'STORE_VERSION') throw error;
    persisted = undefined;
    if (backups.length) {
      data = readBackup(join(backupDir, backups[0].name)).data;
      if (existsSync(file)) {
        linkSync(file, join(dir, 'rooms.corrupt-' + randomUUID() + '.json'));
        syncDirectory(dir);
      }
      data.recoveredAt = new Date().toISOString();
      data.recoveredBackupAt = backups[0].createdAt;
    } else if (error.code === 'ENOENT' && !existsSync(backupDir)) {
      data = seed();
    } else {
      throw new Error('채팅 데이터를 읽을 수 없습니다. 유효한 백업을 확인하세요.', { cause: error });
    }
  }
  data.version = version;
  let sqlite = null;
  try { sqlite = openSqliteMirror(dir); } catch {}

  function status() {
    return {
      engine: sqlite ? 'sqlite-wal' : 'json',
      health: saveError ? 'error' : data.recoveredAt ? 'recovered' : 'ok',
      recoveredAt: data.recoveredAt || '',
      recoveredBackupAt: data.recoveredBackupAt || '',
      lastSavedAt, saveError, backupError,
      backups: backups.map(({ name, createdAt, bytes }) => ({ name, createdAt, bytes })),
    };
  }

  function emitState() {
    onState(status());
  }

  function exportBackup() {
    return backupText(decodeStore(persisted));
  }

  function downloadBackup(name) {
    if (!backups.some(item => item.name === name)) {
      throw Object.assign(Error('이 백업을 찾을 수 없습니다.'), { status: 404 });
    }
    return JSON.stringify(readBackup(join(backupDir, name)));
  }

  function createBackup() {
    try {
      const text = exportBackup();
      const snapshot = JSON.parse(text);
      let duplicate = backups.find(item => item.sha256 === snapshot.sha256 && existsSync(join(backupDir, item.name)));
      if (duplicate) {
        try { readBackup(join(backupDir, duplicate.name)); }
        catch {
          backups = backups.filter(item => item !== duplicate);
          duplicate = null;
        }
      }
      if (duplicate) {
        if (backupError) {
          backupError = '';
          emitState();
        }
        return duplicate;
      }
      mkdirSync(backupDir, { recursive: true, mode: 0o700 });
      const total = readdirSync(backupDir).filter(name => backupName.test(name))
        .reduce((sum, name) => sum + lstatSync(join(backupDir, name)).size, 0);
      if (Buffer.byteLength(text) + total > backupBudget) {
        throw Object.assign(Error('자동 백업 폴더의 저장 한도에 도달했습니다.'), { code: 'BACKUP_BUDGET' });
      }
      const name = 'rooms-' + snapshot.createdAt.replace(/[:.]/gu, '-') + '-' + randomUUID() + '.json';
      atomicWrite(join(backupDir, name), text);
      readBackup(join(backupDir, name));
      const entry = { name, createdAt: snapshot.createdAt, sha256: snapshot.sha256, bytes: Buffer.byteLength(text) };
      backups.unshift(entry);
      while (backups.length > backupCount) {
        unlinkSync(join(backupDir, backups.at(-1).name));
        backups.pop();
      }
      syncDirectory(backupDir);
      backupError = '';
      emitState();
      return entry;
    } catch (error) {
      const failure = storageError(error);
      backupError = error.code === 'BACKUP_BUDGET' ? error.message : '백업을 만들지 못했습니다. 저장 공간 또는 폴더 권한을 확인하세요.';
      emitState();
      throw Object.assign(failure, { message: backupError });
    }
  }

  let lastBackupAttempt = 0;
  function save({ autoBackup = true } = {}) {
    const text = encodeStore(data);
    if (text !== persisted || saveError) {
      try {
        atomicWrite(file, text);
        persisted = text;
        lastSavedAt = new Date().toISOString();
        try { sqlite?.syncAll(data); } catch {}
        if (saveError) {
          saveError = '';
          emitState();
        }
      } catch (error) {
        const failure = storageError(error);
        if (saveError !== failure.message) {
          saveError = failure.message;
          emitState();
        }
        throw failure;
      }
    }
    if (autoBackup && Date.now() - Math.max(lastBackupAttempt, Date.parse(backups[0]?.createdAt) || 0) >= backupInterval) {
      lastBackupAttempt = Date.now();
      try { createBackup(); } catch {}
    }
  }

  if (persisted && data.rooms.some(room => ['running', 'stopping'].includes(room.run?.status))) {
    try { createBackup(); } catch {}
  }
  for (const room of data.rooms) {
    if (!room.run || !['running', 'stopping'].includes(room.run.status)) continue;
    room.run = { ...room.run, status: 'stopped', stage: '재시작으로 중단됨', agents: {}, progress: undefined, mcpPermissions: [], endedAt: new Date().toISOString() };
    for (const task of room.tasks) {
      if (['running', 'queued'].includes(task.status)) task.status = 'stopped';
    }
    if (room.run.workflowId) {
      const steps = room.tasks.filter(t => t.workflowId === room.run.workflowId);
      const next = steps.find(t => t.status !== 'done' && (t.dependsOn || []).every(id => steps.find(s => s.stepId === id)?.status === 'done'));
      if (next) {
        room.run.interrupted = true;
        room.run.stage = '재개 가능 · ' + next.title;
        room.run.resumePoint = { taskId: next.id, title: next.title, completed: steps.filter(t => t.status === 'done').map(t => t.id),
          at: room.run.endedAt, interrupted: true };
      }
    }
    room.run.taskResults = room.tasks.filter(task => room.run.taskIds?.includes(task.id))
      .map(task => ({ id: task.id, status: task.status }));
    if (room.run.mode && room.run.mode !== 'discuss') {
      room.history = [...(room.history || []).filter(run => run.id !== room.run.id), room.run];
    }
    // 하위 작업을 만든 실행은 공용 채팅에서 다시 시도하지 않는다(작업 대화의 다시 시도를 쓴다).
    const sharedRetryable = !room.run.mailId && !room.run.taskIds?.length;
    for (const messages of [room.messages, ...room.tasks.map(task => task.messages)]) {
      const retryable = messages === room.messages ? sharedRetryable : true;
      for (const item of messages) {
        if (!item.pending) continue;
        const partial = item.text || item.partialText;
        const notice = '앱이 재시작되어 응답이 중단됐습니다.';
        Object.assign(item, {
          pending: false, error: true, text: partial ? partial + '\n\n' + notice : notice,
          failure: { kind: 'stopped', retryable },
        });
        delete item.partialText;
      }
    }
    room.messages.push(message('system', '앱이 재시작되어 진행 중이던 요청이 중단됐습니다.', room.run.id ? { runId: room.run.id } : undefined));
    try {
      const settled = settleBrief(room.brief, { runId: room.run.id, now: room.run.endedAt, status: 'stopped' });
      if (settled) room.brief = settled;
    } catch {}
  }
  function saveRoom(room) {
    if (!sqlite) return save({ autoBackup: false });
    if (!room?.id) return false;
    const ok = sqlite.syncRoom(room);
    if (ok) lastSavedAt = new Date().toISOString();
    return ok;
  }

  function appendEvent(roomId, event, payload) {
    try { return sqlite ? sqlite.appendEvent(roomId, event, payload) : 0; }
    catch { return 0; }
  }

  function eventsSince(roomId, afterSeq, limit = 100) {
    try { return sqlite ? sqlite.eventsSince(roomId, afterSeq, limit) : { ok: false, events: [] }; }
    catch { return { ok: false, events: [] }; }
  }

  function close() {
    sqlite?.close();
  }

  save();
  try { sqlite?.syncAll(data); } catch {}
  return {
    data, save, saveRoom, status, createBackup, exportBackup, downloadBackup,
    appendEvent, eventsSince, sqlite, close,
  };
}
