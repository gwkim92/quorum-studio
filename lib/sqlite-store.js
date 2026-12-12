import { DatabaseSync } from 'node:sqlite';
import { join } from 'node:path';

const MAX_EVENTS_PER_ROOM = 200;

// SQLite WAL mirror + bounded SSE event journal (inspired by T3 Code's Sqlite.ts).
// Keeps rooms.json atomic snapshots intact while giving Quorum fast incremental room checkpoints
// and replayable SSE event sequences using Node 22's built-in node:sqlite driver.
export function openSqliteMirror(dir, { filename = 'quorum.sqlite' } = {}) {
  const file = join(dir, filename);
  const db = new DatabaseSync(file);
  db.exec(`
    PRAGMA busy_timeout = 5000;
    PRAGMA foreign_keys = ON;
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    PRAGMA checkpoint_fullfsync = ON;
    PRAGMA temp_store = MEMORY;
    PRAGMA journal_size_limit = 134217728;

    CREATE TABLE IF NOT EXISTS meta (
      key TEXT PRIMARY KEY,
      value TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS rooms (
      id TEXT PRIMARY KEY,
      updated_at TEXT NOT NULL,
      json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS events (
      seq INTEGER PRIMARY KEY AUTOINCREMENT,
      room_id TEXT NOT NULL,
      event TEXT NOT NULL,
      payload TEXT NOT NULL,
      created_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_events_room_seq ON events(room_id, seq);
  `);

  const stmtJournalMode = db.prepare('PRAGMA journal_mode');
  const stmtUpsertMeta = db.prepare(
    'INSERT INTO meta(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value'
  );
  const stmtSelectMeta = db.prepare('SELECT value FROM meta WHERE key = ?');
  const stmtRoomIds = db.prepare('SELECT id FROM rooms');
  const stmtUpsertRoom = db.prepare(
    'INSERT INTO rooms(id, updated_at, json) VALUES (?, ?, ?) ON CONFLICT(id) DO UPDATE SET updated_at = excluded.updated_at, json = excluded.json'
  );
  const stmtDeleteRoom = db.prepare('DELETE FROM rooms WHERE id = ?');
  const stmtSelectRooms = db.prepare('SELECT json FROM rooms ORDER BY rowid ASC');
  const stmtInsertEvent = db.prepare(
    'INSERT INTO events(room_id, event, payload, created_at) VALUES (?, ?, ?, ?)'
  );
  const stmtTrimEvents = db.prepare(
    'DELETE FROM events WHERE room_id = ? AND seq < COALESCE((SELECT seq FROM events WHERE room_id = ? ORDER BY seq DESC LIMIT 1 OFFSET ?), 0)'
  );
  const stmtRoomEventBounds = db.prepare(
    'SELECT MIN(seq) AS minSeq, MAX(seq) AS maxSeq FROM events WHERE room_id = ?'
  );
  const stmtEventsSince = db.prepare(
    'SELECT seq, event, payload FROM events WHERE room_id = ? AND seq > ? ORDER BY seq ASC LIMIT ?'
  );
  const stmtCounts = db.prepare(
    'SELECT (SELECT COUNT(*) FROM rooms) AS roomCount, (SELECT COUNT(*) FROM events) AS eventCount, (SELECT COALESCE(MAX(seq), 0) FROM events) AS latestSeq'
  );

  let closed = false;

  function syncRoom(room) {
    if (closed || !room?.id) return false;
    const now = room.updatedAt || new Date().toISOString();
    stmtUpsertRoom.run(String(room.id), String(now), JSON.stringify(room));
    stmtUpsertMeta.run('updatedAt', new Date().toISOString());
    return true;
  }

  function syncAll(data) {
    if (closed || !data || !Array.isArray(data.rooms)) return false;
    const keepIds = new Set(data.rooms.map(r => r?.id).filter(Boolean));
    db.exec('BEGIN IMMEDIATE');
    try {
      for (const row of stmtRoomIds.all()) {
        if (!keepIds.has(row.id)) stmtDeleteRoom.run(row.id);
      }
      const now = new Date().toISOString();
      for (const room of data.rooms) {
        if (!room?.id) continue;
        stmtUpsertRoom.run(String(room.id), String(room.updatedAt || now), JSON.stringify(room));
      }
      if (data.nextId !== undefined) stmtUpsertMeta.run('nextId', String(data.nextId));
      stmtUpsertMeta.run('projects', JSON.stringify(data.projects || {}));
      stmtUpsertMeta.run('updatedAt', now);
      db.exec('COMMIT');
      return true;
    } catch (error) {
      try { db.exec('ROLLBACK'); } catch {}
      throw error;
    }
  }

  function readRooms() {
    if (closed) return null;
    const rows = stmtSelectRooms.all();
    if (!rows.length) return null;
    const rooms = [];
    for (const row of rows) {
      rooms.push(JSON.parse(row.json));
    }
    const nextIdRow = stmtSelectMeta.get('nextId');
    const nextId = nextIdRow ? Number(nextIdRow.value) : rooms.length + 1;
    const projects = JSON.parse(stmtSelectMeta.get('projects')?.value || '{}');
    return {
      rooms,
      ...(Object.keys(projects).length && { projects }),
      nextId: Number.isFinite(nextId) && nextId > 0 ? nextId : rooms.length + 1,
    };
  }

  function appendEvent(roomId, event, payload) {
    if (closed || !roomId || !event) return 0;
    const data = typeof payload === 'string' ? payload : JSON.stringify(payload);
    const info = stmtInsertEvent.run(String(roomId), String(event), data, Date.now());
    const seq = Number(info.lastInsertRowid);
    stmtTrimEvents.run(String(roomId), String(roomId), MAX_EVENTS_PER_ROOM - 1);
    return seq;
  }

  function eventsSince(roomId, afterSeq, limit = 100) {
    if (closed || !roomId) return { ok: false, events: [] };
    const seqNum = Number(afterSeq);
    if (!Number.isInteger(seqNum) || seqNum <= 0) return { ok: false, events: [] };
    const bounds = stmtRoomEventBounds.get(String(roomId));
    const minSeq = bounds?.minSeq == null ? null : Number(bounds.minSeq);
    const maxSeq = bounds?.maxSeq == null ? null : Number(bounds.maxSeq);
    if (minSeq === null || maxSeq === null) {
      return { ok: false, gap: true, events: [] };
    }
    if (seqNum < minSeq - 1) {
      return { ok: false, gap: true, events: [] };
    }
    const rows = stmtEventsSince.all(String(roomId), seqNum, limit);
    if (rows.length >= limit) {
      return { ok: false, tooMany: true, events: [] };
    }
    return {
      ok: true,
      events: rows.map(row => ({
        seq: Number(row.seq),
        event: row.event,
        data: row.payload,
      })),
    };
  }

  function stats() {
    if (closed) return { engine: 'sqlite-wal', closed: true };
    const modeRow = stmtJournalMode.get();
    const counts = stmtCounts.get();
    return {
      engine: 'sqlite-wal',
      file,
      journalMode: String(modeRow?.journal_mode || 'wal').toLowerCase(),
      roomCount: Number(counts?.roomCount || 0),
      eventCount: Number(counts?.eventCount || 0),
      latestSeq: Number(counts?.latestSeq || 0),
    };
  }

  function close() {
    if (closed) return;
    closed = true;
    try { db.close(); } catch {}
  }

  return {
    file,
    syncRoom,
    syncAll,
    readRooms,
    appendEvent,
    eventsSince,
    stats,
    close,
  };
}
