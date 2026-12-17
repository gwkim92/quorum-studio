//! The WAL mirror is a secondary copy. Only committed writes are visible to
//! readers, including a room's metadata and its bounded SSE replay window.
use quorum_store::stringify;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const MAX_EVENTS: i64 = 200;
const SQL: &str = "SQLITE";
const INVALID: &str = "INVALID_INPUT";
const UPSERT_META: &str = "INSERT INTO meta(key, value) VALUES (?, ?)
    ON CONFLICT(key) DO UPDATE SET value = excluded.value";
const UPSERT_ROOM: &str = "INSERT INTO rooms(id, updated_at, json) VALUES (?, ?, ?)
    ON CONFLICT(id) DO UPDATE SET updated_at = excluded.updated_at, json = excluded.json";

// Resolve platform aliases such as macOS /var before SQLite's own NOFOLLOW
// check. Never accept links in place of a database or a journal file.
fn private_file(file: &Path) -> Result<PathBuf, &'static str> {
    let parent = file.parent().ok_or("UNSAFE")?;
    let name = file.file_name().ok_or("UNSAFE")?;
    if !fs::symlink_metadata(parent).map_err(|_| SQL)?.is_dir() {
        return Err("UNSAFE");
    }
    let dir = parent.canonicalize().map_err(|_| SQL)?;
    let path = dir.join(name);
    let mut exists = false;
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut leaf = name.to_owned();
        leaf.push(suffix);
        match fs::symlink_metadata(dir.join(leaf)) {
            Ok(meta) if !meta.is_file() || meta.nlink() != 1 => return Err("UNSAFE"),
            Ok(_) => exists |= suffix.is_empty(),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(SQL),
        }
    }
    if !exists {
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|_| SQL)?;
    }
    Ok(path)
}

pub(crate) struct Mirror {
    db: Connection,
    baseline: Option<Baseline>,
}

// Native edits are relative to the last complete snapshot on this connection.
// The roster tracks snapshot order, which need not match historical rowids.
struct Baseline {
    ids: Vec<String>,
    data_version: i64,
}

impl Mirror {
    pub(crate) fn open(file: &Path) -> Result<Self, &'static str> {
        let path = private_file(file)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let db = Connection::open_with_flags(path, flags).map_err(|_| SQL)?;
        db.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA trusted_schema = OFF;
             PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA checkpoint_fullfsync = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA journal_size_limit = 134217728;
             BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS rooms (
                 id TEXT PRIMARY KEY, updated_at TEXT NOT NULL, json TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS checkpoints (
                 room_id TEXT PRIMARY KEY, base TEXT NOT NULL, digest TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS events (
                 seq INTEGER PRIMARY KEY AUTOINCREMENT, room_id TEXT NOT NULL,
                 event TEXT NOT NULL, payload TEXT NOT NULL, created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_events_room_seq ON events(room_id, seq);
             COMMIT;",
        )
        .map_err(|_| SQL)?;
        Ok(Self { db, baseline: None })
    }

    pub(crate) fn request(&mut self, op: &str, input: Value) -> Result<Value, &'static str> {
        match op {
            "syncRoom" => {
                let room = &input["room"];
                let Some(id) = room_id(room) else {
                    return Ok(Value::Bool(false));
                };
                let now = input["now"].as_str().ok_or(INVALID)?;
                let tx = self
                    .db
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|_| SQL)?;
                let body = upsert(&tx, id, room, now).map_err(|_| SQL)?;
                if let Some(base) = text(&input["base"]) {
                    tx.execute(
                        "INSERT INTO checkpoints(room_id, base, digest) VALUES (?, ?, ?)
                         ON CONFLICT(room_id) DO UPDATE SET base=excluded.base, digest=excluded.digest",
                         [id, base, &digest(&body)]
                    ).map_err(|_| SQL)?;
                } else {
                    tx.execute("DELETE FROM checkpoints WHERE room_id = ?", [id])
                        .map_err(|_| SQL)?;
                }
                tx.execute(UPSERT_META, ["updatedAt", now])
                    .map_err(|_| SQL)?;
                tx.commit().map_err(|_| SQL)?;
                self.baseline = None;
                Ok(Value::Bool(true))
            }
            "syncAll" => self
                .sync_all(&input["data"], input["now"].as_str().ok_or(INVALID)?)
                .map(Value::Bool),
            "readRooms" => self.read_rooms().map_err(|_| SQL),
            "appendEvent" => {
                let (Some(id), Some(event)) = (text(&input["roomId"]), text(&input["event"]))
                else {
                    return Ok(json!(0));
                };
                let payload = input["payload"].as_str().ok_or(INVALID)?;
                let now = input["now"].as_i64().ok_or(INVALID)?;
                self.append(id, event, payload, now).map_err(|_| SQL)
            }
            "eventsSince" => {
                let (Some(id), Some(after)) = (
                    text(&input["roomId"]),
                    input["afterSeq"].as_i64().filter(|n| *n > 0),
                ) else {
                    return Ok(json!({"ok":false,"events":[]}));
                };
                self.since(id, after, input["limit"].as_i64().unwrap_or(100))
                    .map_err(|_| SQL)
            }
            "stats" => self.stats().map_err(|_| SQL),
            _ => Err(INVALID),
        }
    }

    pub(crate) fn sync_all(&mut self, data: &Value, now: &str) -> Result<bool, &'static str> {
        self.baseline = None;
        let Some(rooms) = data["rooms"].as_array() else {
            return Ok(false);
        };
        let keep: HashSet<_> = rooms.iter().filter_map(room_id).collect();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| SQL)?;
        tx.execute("DELETE FROM checkpoints", []).map_err(|_| SQL)?;
        let ids = tx
            .prepare_cached("SELECT id FROM rooms")
            .map_err(|_| SQL)?
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|_| SQL)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| SQL)?;
        for id in ids {
            if !keep.contains(id.as_str()) {
                tx.execute("DELETE FROM rooms WHERE id = ?", [&id])
                    .map_err(|_| SQL)?;
            }
        }
        for room in rooms {
            if let Some(id) = room_id(room) {
                upsert(&tx, id, room, now).map_err(|_| SQL)?;
            }
        }
        sync_metadata(&tx, data, now).map_err(|_| SQL)?;
        let version = data_version(&tx)?;
        tx.commit().map_err(|_| SQL)?;
        if keep.len() == rooms.len() && supported_version(data) {
            self.baseline = Some(Baseline {
                ids: rooms
                    .iter()
                    .filter_map(room_id)
                    .map(str::to_owned)
                    .collect(),
                data_version: version,
            });
        }
        Ok(true)
    }

    /// The host proves that only this room's contents changed. Return false
    /// before writing if the caller must resync the entire snapshot instead.
    #[allow(dead_code)] // Only the native host supplies an edit hint.
    pub(crate) fn sync_edited_room(
        &mut self,
        data: &Value,
        id: &str,
        now: &str,
    ) -> Result<bool, &'static str> {
        let (Some(base), Some(rooms)) = (self.baseline.take(), data["rooms"].as_array()) else {
            return Ok(false);
        };
        if !supported_version(data)
            || rooms.len() != base.ids.len()
            || !rooms
                .iter()
                .zip(&base.ids)
                .all(|(room, old)| room_id(room) == Some(old.as_str()))
        {
            return Ok(false);
        }
        let Some(index) = base.ids.iter().position(|old| old == id) else {
            return Ok(false);
        };
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| SQL)?;
        // Compare under the write lock so another connection cannot change an
        // unrelated row between the check and commit.
        if data_version(&tx)? != base.data_version {
            return Ok(false);
        }
        tx.execute("DELETE FROM checkpoints", []).map_err(|_| SQL)?;
        // Tasks and messages live inside this row, including their deletions.
        // Unedited rooms without updatedAt keep their last write's fallback time.
        upsert(&tx, id, &rooms[index], now).map_err(|_| SQL)?;
        sync_metadata(&tx, data, now).map_err(|_| SQL)?;
        tx.commit().map_err(|_| SQL)?;
        self.baseline = Some(base);
        Ok(true)
    }

    // Restore only complete checkpoints made against this exact persisted
    // snapshot. A different DB writer can update rooms without these hashes.
    pub(crate) fn checkpoints(&self, base: &str) -> Result<Vec<Value>, &'static str> {
        let mut stmt = self
            .db
            .prepare(
                "SELECT r.id, r.json, c.digest FROM rooms r
             JOIN checkpoints c ON c.room_id=r.id WHERE c.base = ?",
            )
            .map_err(|_| SQL)?;
        let mut rows = stmt.query([base]).map_err(|_| SQL)?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().map_err(|_| SQL)? {
            let (Ok(id), Ok(body), Ok(expected)) = (
                row.get::<_, String>(0),
                row.get::<_, String>(1),
                row.get::<_, String>(2),
            ) else {
                continue;
            };
            if digest(&body) != expected {
                continue;
            }
            let Ok(room) = decode(&body) else { continue };
            if room_id(&room) != Some(&id) {
                continue;
            }
            let mut snapshot = json!({"version":1});
            snapshot["rooms"] = Value::Array(vec![room]);
            if quorum_store::validate_data(&snapshot).is_ok() {
                found.push(snapshot["rooms"][0].take());
            }
        }
        Ok(found)
    }

    fn read_rooms(&mut self) -> rusqlite::Result<Value> {
        let tx = self.db.transaction()?;
        let mut rooms = Vec::new();
        {
            let mut stmt = tx.prepare_cached("SELECT json FROM rooms ORDER BY rowid ASC")?;
            let mut cursor = stmt.query([])?;
            while let Some(row) = cursor.next()? {
                let body: String = row.get(0)?;
                rooms.push(decode(&body)?);
            }
        }
        if rooms.is_empty() {
            return Ok(Value::Null);
        }
        let meta = |key| {
            tx.query_row("SELECT value FROM meta WHERE key = ?", [key], |row| {
                row.get::<_, String>(0)
            })
            .optional()
        };
        let next = meta("nextId")?
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|n| n.is_finite() && *n > 0.0)
            .unwrap_or((rooms.len() + 1) as f64);
        let projects = decode(&meta("projects")?.unwrap_or_else(|| "{}".into()))?;
        tx.commit()?;
        let mut result = json!({"nextId": next});
        result["rooms"] = Value::Array(rooms);
        if projects.as_object().is_some_and(|p| !p.is_empty()) {
            result["projects"] = projects;
        }
        Ok(result)
    }

    fn append(
        &mut self,
        id: &str,
        event: &str,
        payload: &str,
        now: i64,
    ) -> rusqlite::Result<Value> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.prepare_cached(
            "INSERT INTO events(room_id, event, payload, created_at) VALUES (?, ?, ?, ?)",
        )?
        .execute(params![id, event, payload, now])?;
        let seq = tx.last_insert_rowid();
        tx.prepare_cached(
            "DELETE FROM events WHERE room_id = ?1 AND seq < (
               SELECT seq FROM events WHERE room_id = ?1 ORDER BY seq DESC LIMIT 1 OFFSET ?2
             )",
        )?
        .execute(params![id, MAX_EVENTS - 1])?;
        tx.commit()?;
        Ok(json!(seq))
    }

    fn since(&mut self, id: &str, after: i64, limit: i64) -> rusqlite::Result<Value> {
        // Bounds and replay must reflect one read snapshot even during trimming.
        let tx = self.db.transaction()?;
        let first = tx
            .prepare_cached("SELECT MIN(seq) FROM events WHERE room_id = ?")?
            .query_row([id], |row| row.get::<_, Option<i64>>(0))?;
        if first.is_none_or(|seq| after < seq.saturating_sub(1)) {
            return Ok(json!({"ok":false,"gap":true,"events":[]}));
        }
        let mut stmt = tx.prepare_cached(
            "SELECT seq, event, payload FROM events WHERE room_id = ? AND seq > ? ORDER BY seq LIMIT ?")?;
        let events = stmt
            .query_map(params![id, after, limit], |row| {
                Ok(
                    json!({"seq":row.get::<_, i64>(0)?,"event":row.get::<_, String>(1)?,
                "data":row.get::<_, String>(2)?}),
                )
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if events.len() as i64 >= limit {
            return Ok(json!({"ok":false,"tooMany":true,"events":[]}));
        }
        let mut result = json!({"ok":true});
        result["events"] = Value::Array(events);
        Ok(result)
    }

    fn stats(&self) -> rusqlite::Result<Value> {
        let mode: String = self
            .db
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        self.db.query_row(
            "SELECT (SELECT COUNT(*) FROM rooms), (SELECT COUNT(*) FROM events),
                    (SELECT COALESCE(MAX(seq), 0) FROM events)",
            [],
            |row| {
                Ok(
                    json!({"engine":"sqlite-wal","journalMode":mode.to_lowercase(),
                    "roomCount": row.get::<_, i64>(0)?, "eventCount": row.get::<_, i64>(1)?,
                    "latestSeq": row.get::<_, i64>(2)?}),
                )
            },
        )
    }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty())
}

fn room_id(room: &Value) -> Option<&str> {
    text(&room["id"])
}

fn supported_version(data: &Value) -> bool {
    data.get("version").is_none_or(|v| v.as_f64() == Some(1.0))
}

fn data_version(db: &Connection) -> Result<i64, &'static str> {
    db.query_row("PRAGMA data_version", [], |r| r.get(0))
        .map_err(|_| SQL)
}

fn sync_metadata(db: &Connection, data: &Value, now: &str) -> rusqlite::Result<()> {
    let mut stmt = db.prepare_cached(UPSERT_META)?;
    if let Some(value) = data.get("nextId") {
        let id = value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| stringify(value));
        stmt.execute(["nextId", &id])?;
    }
    let projects = data
        .get("projects")
        .filter(|p| p.is_object())
        .map(stringify)
        .unwrap_or_else(|| "{}".into());
    stmt.execute(["projects", &projects])?;
    stmt.execute(["updatedAt", now])?;
    Ok(())
}

fn upsert(db: &Connection, id: &str, room: &Value, now: &str) -> rusqlite::Result<String> {
    let body = stringify(room);
    db.prepare_cached(UPSERT_ROOM)?.execute(params![
        id,
        text(&room["updatedAt"]).unwrap_or(now),
        body
    ])?;
    Ok(body)
}

fn digest(body: &str) -> String {
    format!("{:x}", Sha256::digest(body.as_bytes()))
}

fn decode(body: &str) -> rusqlite::Result<Value> {
    serde_json::from_str(body).map_err(|_| rusqlite::Error::InvalidQuery)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::tempdir;

    const NOW: &str = "2026-12-14T00:00:00.000Z";

    fn snapshot() -> Value {
        json!({"nextId":9,"projects":{"/test":{"revision":1}},
            "rooms":[{"id":"r","name":"검사 📁","messages":[],"tasks":[]}]})
    }

    #[test]
    fn edited_room_matches_full_sync_without_rewriting_other_transcripts() {
        let dir = tempdir().unwrap();
        let mut db = Mirror::open(&dir.path().join("edited.sqlite")).unwrap();
        let mut full = Mirror::open(&dir.path().join("full.sqlite")).unwrap();
        let mut data = snapshot();
        data["version"] = json!(1);
        data["rooms"][0]["messages"] = json!([{"text":"remove me"}]);
        data["rooms"][0]["tasks"] = json!([
            {"id":"one","messages":[{"text":"old"}]}, {"id":"two","messages":[]}
        ]);
        for i in 1..64 {
            data["rooms"].as_array_mut().unwrap().push(json!({
                "id":format!("other-{i}"),"name":"unchanged",
                "messages":[{"text":"transcript".repeat(1024)}],"tasks":[]
            }));
        }
        for mirror in [&mut db, &mut full] {
            mirror.sync_all(&data, NOW).unwrap();
            mirror.append("r", "room", "{}", 0).unwrap();
        }
        data["rooms"][0]["messages"] = json!([]);
        data["rooms"][0]["tasks"] = json!([{"id":"one","messages":[],"extra":{"b":1,"a":2}}]);
        data["projects"] = json!({"/test":{"revision":2,"unknown":true}});
        data["nextId"] = json!("42");
        let changes = db.db.total_changes();
        let all_changes = full.db.total_changes();
        assert_eq!(db.sync_edited_room(&data, "r", "later"), Ok(true));
        full.sync_all(&data, "later").unwrap();
        assert_eq!(db.db.total_changes() - changes, 1 + 3);
        assert_eq!(full.db.total_changes() - all_changes, 64 + 3);
        assert_eq!(
            stringify(&db.read_rooms().unwrap()),
            stringify(&full.read_rooms().unwrap())
        );
        assert_eq!(db.stats().unwrap(), full.stats().unwrap());
        assert_eq!(db.stats().unwrap()["eventCount"], 1);
        let timestamp = |id: &str| {
            db.db
                .query_row("SELECT updated_at FROM rooms WHERE id=?", [id], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap()
        };
        assert_eq!(timestamp("r"), "later");
        assert_eq!(timestamp("other-1"), NOW);

        // Reuse the committed baseline. Missing nextId retains its last value.
        data.as_object_mut().unwrap().shift_remove("nextId");
        data["projects"] = Value::Null;
        data["rooms"][1]["messages"] = json!([]);
        assert_eq!(db.sync_edited_room(&data, "other-1", "again"), Ok(true));
        let read = db.read_rooms().unwrap();
        assert_eq!(read["rooms"], data["rooms"]);
        assert_eq!(read["nextId"].as_f64(), Some(42.0));
        assert!(read.get("projects").is_none());
    }

    #[test]
    fn edits_require_a_known_roster_and_no_intervening_writes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("quorum.sqlite");
        let mut db = Mirror::open(&path).unwrap();
        let mut data = snapshot();
        data["rooms"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"s","name":"s","messages":[],"tasks":[]}));
        assert_eq!(db.sync_edited_room(&data, "r", NOW), Ok(false));
        for (id, candidate) in [
            ("missing", data.clone()),
            ("r", snapshot()),
            ("r", json!({"rooms":[{"id":"s"},{"id":"r"}]})),
            ("r", json!({"rooms":[{"id":"r"},{"id":"r"}]})),
            ("r", json!({"version":2,"rooms":data["rooms"]})),
        ] {
            db.sync_all(&data, NOW).unwrap();
            let changes = db.db.total_changes();
            assert_eq!(db.sync_edited_room(&candidate, id, NOW), Ok(false));
            assert_eq!(db.db.total_changes(), changes);
        }
        db.sync_all(&data, NOW).unwrap();
        let mut writer = Mirror::open(&path).unwrap();
        writer.sync_all(&snapshot(), NOW).unwrap();
        assert_eq!(db.sync_edited_room(&data, "r", NOW), Ok(false));
        assert_eq!(db.stats().unwrap()["roomCount"], 1);
        db.sync_all(&data, NOW).unwrap();
        db.request(
            "syncRoom",
            json!({"room":data["rooms"][1],"now":NOW,"base":"base"}),
        )
        .unwrap();
        assert_eq!(db.sync_edited_room(&data, "r", NOW), Ok(false));
        assert_eq!(db.checkpoints("base").unwrap().len(), 1);
        db.sync_all(&data, NOW).unwrap();
        assert!(db.checkpoints("base").unwrap().is_empty());
    }

    #[test]
    fn failed_edit_rolls_back_room_metadata_and_checkpoint_clear() {
        let dir = tempdir().unwrap();
        let mut db = Mirror::open(&dir.path().join("quorum.sqlite")).unwrap();
        let mut data = snapshot();
        db.sync_all(&data, NOW).unwrap();
        db.db
            .execute(
                "INSERT INTO checkpoints VALUES ('r', 'base', ?)",
                [digest(&stringify(&data["rooms"][0]))],
            )
            .unwrap();
        db.db
            .execute_batch(
                "CREATE TRIGGER fixture BEFORE UPDATE ON meta WHEN NEW.key='updatedAt'
             BEGIN SELECT RAISE(ABORT,'private fixture diagnostic'); END;",
            )
            .unwrap();
        let before = db.read_rooms().unwrap();
        data["rooms"][0]["name"] = json!("edit");
        data["nextId"] = json!(12);
        data["projects"] = json!({});
        assert_eq!(db.sync_edited_room(&data, "r", "later"), Err(SQL));
        assert_eq!(db.read_rooms().unwrap(), before);
        assert_eq!(db.checkpoints("base").unwrap().len(), 1);
        assert_eq!(db.sync_edited_room(&data, "r", "later"), Ok(false));
    }

    #[test]
    fn committed_checkpoints_survive_reopen_and_require_both_hashes() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("quorum.sqlite");
        let before = snapshot();
        let base = digest(&stringify(&before));
        let mut room = before["rooms"][0].clone();
        room["messages"] = json!([{"text":"부분 응답"}]);
        {
            let mut db = Mirror::open(&file).unwrap();
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(db.stats().unwrap()["journalMode"], "wal");
            db.sync_all(&before, NOW).unwrap();
            db.request("syncRoom", json!({"room":room, "now":NOW,"base":base}))
                .unwrap();
        }
        let mut db = Mirror::open(&file).unwrap();
        let mirrored = db.read_rooms().unwrap();
        assert_eq!(mirrored["rooms"][0], room);
        assert_eq!(mirrored["projects"], before["projects"]);
        assert_eq!(mirrored["nextId"].as_f64(), Some(9.0));
        assert_eq!(db.checkpoints(&base).unwrap(), vec![room.clone()]);
        assert!(db.checkpoints("other").unwrap().is_empty());
        db.db
            .execute(
                "UPDATE rooms SET json = ?",
                [stringify(&before["rooms"][0])],
            )
            .unwrap();
        assert!(db.checkpoints(&base).unwrap().is_empty());
        db.request("syncRoom", json!({"room":room,"now":NOW,"base":base}))
            .unwrap();
        db.request("syncRoom", json!({"room":room,"now":NOW}))
            .unwrap();
        assert!(db.checkpoints(&base).unwrap().is_empty());
        db.request("syncRoom", json!({"room":{"id":"r"},"now":NOW,"base":base}))
            .unwrap();
        assert!(db.checkpoints(&base).unwrap().is_empty());
        db.request("syncRoom", json!({"room":room,"now":NOW,"base":base}))
            .unwrap();
        db.sync_all(&before, NOW).unwrap();
        assert!(db.checkpoints(&base).unwrap().is_empty());
    }

    #[test]
    fn wal_reader_keeps_a_consistent_snapshot_during_another_commit() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("quorum.sqlite");
        let mut writer = Mirror::open(&file).unwrap();
        writer.sync_all(&snapshot(), NOW).unwrap();
        let mut reader = Mirror::open(&file).unwrap();
        let tx = reader.db.transaction().unwrap();
        let count = || {
            tx.query_row("SELECT COUNT(*) FROM rooms", [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(count(), 1);
        writer.sync_all(&json!({"rooms":[]}), NOW).unwrap();
        assert_eq!(count(), 1);
        tx.commit().unwrap();
        assert!(reader.read_rooms().unwrap().is_null());
    }

    #[test]
    fn failed_full_sync_rolls_back_deletes_metadata_and_checkpoint_clear() {
        let dir = tempdir().unwrap();
        let mut db = Mirror::open(&dir.path().join("quorum.sqlite")).unwrap();
        let data = snapshot();
        db.sync_all(&data, NOW).unwrap();
        db.request(
            "syncRoom",
            json!({"room":data["rooms"][0],"now":NOW,"base":"base"}),
        )
        .unwrap();
        let before = db.read_rooms().unwrap();
        db.db
            .execute_batch(
                "CREATE TRIGGER fixture BEFORE UPDATE ON meta WHEN NEW.key='updatedAt'
             BEGIN SELECT RAISE(ABORT,'private fixture diagnostic'); END;",
            )
            .unwrap();
        let replacement = json!({"nextId":12,"rooms":[{"id":"other"}]});
        assert_eq!(db.sync_all(&replacement, NOW), Err(SQL));
        assert_eq!(db.read_rooms().unwrap(), before);
        assert_eq!(db.checkpoints("base").unwrap().len(), 1);
        db.db.execute_batch("DROP TRIGGER fixture").unwrap();
        db.sync_all(&json!({"rooms":[]}), NOW).unwrap();
        assert!(db.read_rooms().unwrap().is_null());
    }

    #[test]
    fn each_room_has_a_bounded_replay_window_across_reopens() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("quorum.sqlite");
        let mut db = Mirror::open(&path).unwrap();
        db.append("b", "room", "{}", 0).unwrap();
        for i in 1..=215 {
            db.append("a", "room-delta", "일부", i).unwrap();
        }
        drop(db);
        let mut db = Mirror::open(&path).unwrap();
        assert_eq!(db.stats().unwrap()["eventCount"], 201);
        assert_eq!(db.since("a", 15, 300).unwrap()["gap"], true);
        assert_eq!(db.since("a", 16, 200).unwrap()["tooMany"], true);
        assert_eq!(
            db.since("a", 16, 201).unwrap()["events"]
                .as_array()
                .unwrap()
                .len(),
            200
        );
        assert_eq!(
            db.since("a", 215, 100).unwrap()["events"],
            json!([{"seq":216,"event":"room-delta","data":"일부"}])
        );
        assert_eq!(
            db.since("b", 1, 100).unwrap(),
            json!({"ok":true,"events":[]})
        );
        assert_eq!(db.append("b", "room", "{}", 0).unwrap(), 217);
    }

    #[test]
    fn rejects_database_and_journal_links_before_creating_the_database() {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let dir = tempdir().unwrap();
            let file = dir.path().join("quorum.sqlite");
            let other = dir.path().join("original");
            fs::write(&other, "untouched").unwrap();
            symlink(&other, dir.path().join(format!("quorum.sqlite{suffix}"))).unwrap();
            assert!(matches!(Mirror::open(&file), Err("UNSAFE")));
            assert_eq!(fs::read_to_string(&other).unwrap(), "untouched");
            if !suffix.is_empty() {
                assert!(!file.exists());
            }
        }
    }
}
