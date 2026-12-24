//! The recovery journal is part of the operational WAL database. Old verified
//! backups remain readable in place. No new local archive files are created.
use super::{
    ladder::{self, Rung},
    *,
};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, params, types::ValueRef};
use std::{
    io::{Read, Write},
    os::unix::fs::MetadataExt,
};
use time::Duration;

/// The largest store that can be opened.
const LIMIT: u64 = 128 * 1024 * 1024;
/// What the automatic backups take on the disk, and the same for the others.
pub(super) const BUDGET: u64 = 128 * 1024 * 1024;
const INTERVAL: Duration = Duration::hours(1);
const SQL: &str = "SQLITE";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Automatic,
    /// Made by the user.
    Manual,
}

struct Entry {
    name: String,
    stamp: OffsetDateTime,
    created: String,
    sha: String,
    /// Of the text, and of what is stored for it in the journal.
    size: u64,
    stored: u64,
    kind: Kind,
    /// Written by an earlier version, outside of the journal.
    file: bool,
}
impl Entry {
    fn parse(name: String, raw: &str) -> Result<Self> {
        let valid = quorum_store::validate_backup(raw).map_err(|_| "INVALID_BACKUP")?;
        Self::new(name, &valid, raw.len() as u64)
    }
    fn new(name: String, about: &Value, size: u64) -> Result<Self> {
        let text = |key: &str| about[key].as_str().ok_or("INVALID_BACKUP");
        let created = text("createdAt")?.to_owned();
        Ok(Self {
            name,
            stamp: OffsetDateTime::parse(&created, &Rfc3339).map_err(|_| "INVALID_BACKUP")?,
            created,
            sha: text("sha256")?.to_owned(),
            size,
            stored: size,
            kind: Kind::Automatic,
            file: false,
        })
    }
    fn status(&self) -> Value {
        let kind = match self.kind {
            Kind::Automatic => "automatic",
            Kind::Manual => "manual",
        };
        json!({"name":self.name,"createdAt":self.created,"bytes":self.size,"kind":kind})
    }
}

/// One row of the journal as it is stored. An earlier version kept the plain
/// text without `info`. Damage shows without parsing every backup again.
struct Stored<'a> {
    body: ValueRef<'a>,
    info: Option<Value>,
}
impl Stored<'_> {
    fn bytes(&self) -> &[u8] {
        match self.body {
            ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes,
            _ => &[],
        }
    }
    fn text(&self) -> Result<String> {
        let mut text = String::new();
        let read = match self.body {
            ValueRef::Text(bytes) => bytes.take(LIMIT + 1).read_to_string(&mut text),
            ValueRef::Blob(bytes) => ZlibDecoder::new(bytes)
                .take(LIMIT + 1)
                .read_to_string(&mut text),
            _ => return Err("INVALID_BACKUP"),
        };
        match read {
            Ok(size) if size as u64 <= LIMIT => Ok(text),
            _ => Err("INVALID_BACKUP"),
        }
    }
    fn entry(&self, name: String) -> Result<Entry> {
        let mut entry = match &self.info {
            None => Entry::parse(name, &self.text()?)?,
            Some(info) if info["stored"] == digest(self.bytes()) => {
                let size = info["bytes"].as_u64().ok_or("INVALID_BACKUP")?;
                Entry::new(name, info, size)?
            }
            Some(_) => return Err("INVALID_BACKUP"),
        };
        entry.stored = self.bytes().len() as u64;
        if self
            .info
            .as_ref()
            .is_some_and(|info| info["manual"] == true)
        {
            entry.kind = Kind::Manual;
        }
        Ok(entry)
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn info(entry: &Entry, stored: &str) -> String {
    json!({"createdAt":entry.created,"sha256":entry.sha,"bytes":entry.size,
        "manual":entry.kind == Kind::Manual,"stored":stored})
    .to_string()
}

fn pack(text: &str) -> Result<Vec<u8>> {
    let mut packed = ZlibEncoder::new(Vec::new(), Compression::fast());
    packed.write_all(text.as_bytes()).map_err(|_| "IO")?;
    packed.finish().map_err(|_| "IO")
}

// Recovery may run before the mirror has opened. Reject links in every
// SQLite sidecar as well as the main file, and never create a DB on read.
fn database(root: &Path, write: bool) -> Result<Connection> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        match root
            .join(format!("quorum.sqlite{suffix}"))
            .symlink_metadata()
        {
            Ok(meta) if meta.is_file() && meta.nlink() == 1 => (),
            Err(error) if !suffix.is_empty() && error.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err("UNSAFE"),
        }
    }
    let mode = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let conn = Connection::open_with_flags(
        root.join("quorum.sqlite"),
        mode | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| SQL)?;
    conn.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA busy_timeout=5000; PRAGMA temp_store=MEMORY;",
    )
    .map_err(|_| SQL)?;
    Ok(conn)
}

/// A database without its journal files cannot be read before somebody makes
/// them again, and only a connection that may write does that. Any program
/// that closes the database last can take them away.
fn reader(root: &Path) -> Result<Connection> {
    let db = database(root, false)?;
    let code = match db.query_row("PRAGMA schema_version", [], |_| Ok(())) {
        Ok(()) => return Ok(db),
        Err(error) => error.sqlite_error_code(),
    };
    if !matches!(code, Some(ErrorCode::CannotOpen | ErrorCode::ReadOnly)) {
        return Err(SQL);
    }
    let db = database(root, true)?;
    db.execute_batch("PRAGMA query_only=ON;").map_err(|_| SQL)?;
    Ok(db)
}

// sync_all removes obsolete rows. Never point that operation at an
// unrelated database that happened to be named quorum.sqlite.
pub(super) fn open_mirror(root: &Path) -> Result<sqlite::Mirror> {
    let path = root.join("quorum.sqlite");
    let owner = folder_key(root);
    let existing = match path.symlink_metadata() {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => return Err("UNSAFE"),
    };
    if existing {
        let db = reader(root)?;
        let marker: String = db
            .query_row("SELECT value FROM meta WHERE key='nativeOwner'", [], |r| {
                r.get(0)
            })
            .map_err(|_| "UNSAFE")?;
        if marker != owner {
            return Err("UNSAFE");
        }
    }
    let mirror = sqlite::Mirror::open(&path)?;
    if !existing {
        database(root, true)?
            .execute(
                "INSERT INTO meta(key,value) VALUES('nativeOwner',?)",
                [&owner],
            )
            .map_err(|_| SQL)?;
    }
    Ok(mirror)
}

/// A table that an earlier version made has no `info`.
fn prepare(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS native_revisions(
            seq INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE,
            body TEXT NOT NULL, info TEXT);",
    )
    .map_err(|_| SQL)?;
    if db.prepare("SELECT info FROM native_revisions").is_err() {
        db.execute_batch("ALTER TABLE native_revisions ADD COLUMN info TEXT;")
            .map_err(|_| SQL)?;
    }
    Ok(())
}

/// The names and sizes of damaged rows. They are evidence, not generations:
/// counting them could hide or rotate away the last intact backup.
type Damaged = Vec<(String, u64)>;

fn journal(db: &Connection) -> Result<(Vec<Entry>, Damaged)> {
    let query = |info: &str| {
        db.prepare(&format!(
            "SELECT name, body, {info} FROM native_revisions ORDER BY seq DESC"
        ))
    };
    let (mut entries, mut damaged) = (Vec::new(), Vec::new());
    let Ok(mut statement) = query("info").or_else(|_| query("NULL")) else {
        return Ok((entries, damaged));
    };
    let mut rows = statement.query([]).map_err(|_| SQL)?;
    while let Some(row) = rows.next().map_err(|_| SQL)? {
        let Ok(name) = row.get::<_, String>(0) else {
            continue;
        };
        let info: Option<String> = row.get(2).unwrap_or(Some(String::new()));
        let stored = Stored {
            body: row.get_ref(1).map_err(|_| SQL)?,
            info: info.map(|text| serde_json::from_str(&text).unwrap_or_default()),
        };
        let bytes = stored.bytes().len() as u64;
        let known = quorum_files::is_backup_name(&name).then(|| stored.entry(name.clone()));
        match known {
            Some(Ok(entry)) => entries.push(entry),
            _ => damaged.push((name, bytes)),
        }
    }
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.stamp));
    Ok((entries, damaged))
}

fn files(root: &Path) -> Result<Vec<Entry>> {
    let dir = root.join("backups");
    let mut valid = Vec::new();
    for (name, _) in quorum_files::list(&dir)? {
        let raw = quorum_files::read_bounded(&dir.join(&name), LIMIT);
        if let Ok(entry) = raw.and_then(|raw| Entry::parse(name, &raw)) {
            valid.push(Entry {
                file: true,
                ..entry
            });
        }
    }
    Ok(valid)
}

fn entries(root: &Path) -> Result<Vec<Entry>> {
    let files = files(root);
    let mut valid = match reader(root) {
        Ok(db) => journal(&db)?.0,
        Err(_) => Vec::new(),
    };
    if valid.is_empty() {
        valid = files?;
    } else {
        valid.extend(files.unwrap_or_default());
    }
    valid.sort_by_key(|entry| std::cmp::Reverse(entry.stamp));
    Ok(valid)
}

pub(super) fn download(root: &Path, name: &str) -> Result<String> {
    if !quorum_files::is_backup_name(name) {
        return Err("INVALID_BACKUP");
    }
    if let Ok(db) = reader(root) {
        let query = "SELECT body FROM native_revisions WHERE name=?";
        let found = db.query_row(query, [name], |row| {
            let body = row.get_ref(0)?;
            Ok(Stored { body, info: None }.text())
        });
        if let Ok(Some(text)) = found.optional() {
            return text;
        }
    }
    quorum_files::read_bounded(&root.join("backups").join(name), LIMIT)
}

pub(super) fn recover(root: &Path, project: &Path) -> Option<Value> {
    for entry in entries(root).ok()? {
        let Ok(raw) = download(root, &entry.name) else {
            continue;
        };
        let Ok(mut record) = quorum_store::validate_backup(&raw) else {
            continue;
        };
        if record["sha256"] != entry.sha || record["createdAt"] != entry.created {
            continue;
        }
        if let Ok(mut data) = extract(&mut record["data"], project) {
            data["recoveredAt"] = json!(now());
            data["recoveredBackupAt"] = json!(entry.created);
            return Some(data);
        }
    }
    None
}

/// The names of the backups in the journal that make room for `next`.
fn surplus(entries: &[Entry], damaged: &Damaged, next: &Entry) -> Vec<String> {
    let of_kind = entries.iter().filter(|entry| entry.kind == next.kind);
    let mut names: Vec<_> = of_kind.clone().map(|entry| &entry.name).collect();
    let mut sizes: Vec<_> = of_kind.clone().map(|entry| entry.stored).collect();
    // The new one is the newest of its day.
    let mut rungs = match next.kind {
        Kind::Manual => ladder::manual(names.len() + 1),
        Kind::Automatic => {
            let stamps = std::iter::once(next.stamp).chain(of_kind.map(|entry| entry.stamp));
            ladder::automatic(&stamps.collect::<Vec<_>>())
        }
    }
    .split_off(1);
    if next.kind == Kind::Automatic {
        for (name, bytes) in damaged {
            names.push(name);
            sizes.push(*bytes);
            rungs.push(Rung::Damaged);
        }
    }
    let held: Vec<_> = rungs.into_iter().zip(sizes).collect();
    ladder::leaving(&held, next.stored, BUDGET)
        .into_iter()
        .map(|index| names[index].clone())
        .collect()
}

#[derive(Default)]
pub(super) struct Catalog {
    /// From the newest to the oldest.
    list: Vec<Entry>,
    pub error: &'static str,
    attempted: Option<OffsetDateTime>,
}
impl Catalog {
    pub fn open(root: &Path) -> Self {
        match entries(root) {
            Ok(list) => Self {
                list,
                ..Self::default()
            },
            Err(_) => Self {
                error: "백업 폴더를 열 수 없습니다.",
                ..Self::default()
            },
        }
    }
    pub fn status(&self) -> Vec<Value> {
        self.list.iter().map(Entry::status).collect()
    }
    pub fn has_entries(&self) -> bool {
        !self.list.is_empty()
    }
    pub fn due(&mut self, at: OffsetDateTime) -> bool {
        // A clock that was wrong for a moment must not stop the backups.
        let stamps = self.list.iter().map(|entry| entry.stamp);
        let last = stamps.chain(self.attempted).filter(|t| *t <= at).max();
        if last.is_some_and(|t| at - t < INTERVAL) {
            return false;
        }
        self.attempted = Some(at);
        true
    }
    /// Does the newest backup have this session as it is now?
    pub fn holds(&self, root: &Path, room: &Value) -> bool {
        let newest = self.list.first().ok_or("INVALID_BACKUP");
        let raw = newest.and_then(|entry| download(root, &entry.name));
        let record = raw.map(|raw| quorum_store::validate_backup(&raw).unwrap_or_default());
        record.is_ok_and(|record| {
            let rooms = record["data"]["rooms"].as_array();
            rooms.is_some_and(|rooms| rooms.contains(room))
        })
    }
    pub fn create(&mut self, root: &Path, text: &str, kind: Kind) -> Result<bool> {
        let result = self.write(root, text, kind);
        self.error = match result {
            Ok(_) => "",
            Err("BACKUP_BUDGET") => {
                "대화 기록이 백업할 수 있는 크기를 넘었습니다. 필요 없는 세션을 삭제하세요."
            }
            Err(_) => "복구 기록을 저장하지 못했습니다. 저장 공간과 폴더 권한을 확인하세요.",
        };
        result
    }
    fn write(&mut self, root: &Path, text: &str, kind: Kind) -> Result<bool> {
        if text.len() as u64 > LIMIT {
            return Err("BACKUP_BUDGET");
        }
        let packed = pack(text)?;
        let next = Entry {
            stored: packed.len() as u64,
            kind,
            ..Entry::parse(new_name()?, text)?
        };
        let mut db = database(root, true)?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| SQL)?;
        prepare(&tx)?;
        let (mut list, damaged) = journal(&tx)?;
        let same = |entry: &&mut Entry| entry.sha == next.sha;
        if let Some(known) = list.iter_mut().find(same) {
            if kind == Kind::Manual && known.kind != kind {
                known.kind = kind;
                keep(&tx, known)?;
                tx.commit().map_err(|_| SQL)?;
            }
            self.replace_journal(list);
            return Ok(false);
        }
        // Make room first. The state of now is worth more than an old one.
        let gone = surplus(&list, &damaged, &next);
        for name in &gone {
            tx.execute("DELETE FROM native_revisions WHERE name=?", [name])
                .map_err(|_| SQL)?;
        }
        insert(&tx, &next, &packed, text)?;
        tx.commit().map_err(|_| SQL)?;
        list.retain(|entry| !gone.contains(&entry.name));
        list.push(next);
        self.replace_journal(list);
        Ok(true)
    }
    fn replace_journal(&mut self, journal: Vec<Entry>) {
        self.list.retain(|entry| entry.file);
        self.list.extend(journal);
        self.list
            .sort_by_key(|entry| std::cmp::Reverse(entry.stamp));
    }
}

fn new_name() -> Result<String> {
    let at = OffsetDateTime::now_utc();
    let prefix = at.format(&Rfc3339).map_err(|_| "TIME")?[..19].replace(':', "-");
    let id = uuid::Uuid::new_v4();
    Ok(format!("rooms-{prefix}-{:03}Z-{id}.json", at.millisecond()))
}

/// Only what can be read back is a backup.
fn insert(tx: &Connection, next: &Entry, packed: &[u8], text: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO native_revisions(name,body,info) VALUES (?1,?2,?3)",
        params![next.name, packed, info(next, &digest(packed))],
    )
    .map_err(|_| SQL)?;
    let query = "SELECT body FROM native_revisions WHERE name=?";
    let verified = tx.query_row(query, [&next.name], |row| {
        let body = row.get_ref(0)?;
        Ok(Stored { body, info: None }.text().as_deref() == Ok(text))
    });
    match verified {
        Ok(true) => Ok(()),
        _ => Err("INVALID_BACKUP"),
    }
}

/// The user asked for a backup of a state that has one already.
fn keep(tx: &Connection, known: &Entry) -> Result<()> {
    let query = "SELECT body FROM native_revisions WHERE name=?";
    let stored = tx
        .query_row(query, [&known.name], |row| {
            let body = row.get_ref(0)?;
            Ok(digest(Stored { body, info: None }.bytes()))
        })
        .map_err(|_| SQL)?;
    tx.execute(
        "UPDATE native_revisions SET info=?2 WHERE name=?1",
        params![known.name, info(known, &stored)],
    )
    .map_err(|_| SQL)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_backup_takes_the_space_of_the_oldest_of_its_kind() {
        const MIB: u64 = 1024 * 1024;
        let entry = |hour: i64, mib: u64, kind| Entry {
            name: hour.to_string(),
            stamp: OffsetDateTime::UNIX_EPOCH + Duration::hours(hour),
            created: String::new(),
            sha: String::new(),
            size: mib * MIB,
            stored: mib * MIB,
            kind,
            file: false,
        };
        for (kind, other) in [
            (Kind::Automatic, Kind::Manual),
            (Kind::Manual, Kind::Automatic),
        ] {
            let mut held: Vec<_> = [4, 3, 2].map(|hour| entry(hour, 40, kind)).into();
            held.push(entry(1, 100, other));
            for (mib, gone) in [(8, &[][..]), (9, &["2"]), (60, &["2", "3"])] {
                let next = entry(5, mib, kind);
                assert_eq!(surplus(&held, &Vec::new(), &next), gone, "{mib}");
            }
        }
    }
}
