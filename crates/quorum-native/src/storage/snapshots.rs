//! The recovery journal is part of the operational WAL database. Old verified
//! backups remain readable in place. No new local archive files are created.
use super::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::os::unix::fs::MetadataExt;
use time::Duration;

pub(super) const BUDGET: u64 = 128 * 1024 * 1024;
const INTERVAL: Duration = Duration::hours(1);
const GENERATIONS: usize = 3;
const SQL: &str = "SQLITE";

pub(super) fn preflight(used: u64, legacy: &[(String, u64)], next: u64) -> Result<()> {
    let total = legacy
        .iter()
        .fold(used, |sum, (_, size)| sum.saturating_add(*size));
    if total.saturating_add(next) > BUDGET {
        return Err("BACKUP_BUDGET");
    }
    Ok(())
}

struct Entry {
    name: String,
    stamp: OffsetDateTime,
    created: String,
    sha: String,
    size: u64,
    journal: bool,
}
impl Entry {
    fn parse(name: String, raw: &str, journal: bool) -> Result<Self> {
        let valid = quorum_store::validate_backup(raw).map_err(|_| "INVALID_BACKUP")?;
        let created = valid["createdAt"]
            .as_str()
            .ok_or("INVALID_BACKUP")?
            .to_string();
        Ok(Self {
            name,
            stamp: OffsetDateTime::parse(&created, &Rfc3339).map_err(|_| "INVALID_BACKUP")?,
            created,
            sha: valid["sha256"]
                .as_str()
                .ok_or("INVALID_BACKUP")?
                .to_string(),
            size: raw.len() as u64,
            journal,
        })
    }
    fn status(&self) -> Value {
        json!({"name":self.name,"createdAt":self.created,"bytes":self.size})
    }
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
        let db = database(root, false)?;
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

fn entries(root: &Path) -> Result<Vec<Entry>> {
    let dir = root.join("backups");
    let legacy = quorum_files::list(&dir);
    let mut valid = Vec::new();
    for (name, size) in legacy.as_deref().unwrap_or_default() {
        if *size > BUDGET {
            continue;
        }
        let Ok(raw) = quorum_files::read_bounded(&dir.join(name), BUDGET) else {
            continue;
        };
        if let Ok(entry) = Entry::parse(name.clone(), &raw, false) {
            valid.push(entry);
        }
    }
    if let Ok(db) = database(root, false) {
        // Corrupt rows are evidence, not generations. Filtering by count
        // before validation can hide the last intact revision.
        let query = "SELECT name, body FROM native_revisions
            WHERE length(CAST(body AS BLOB))<=? ORDER BY seq DESC";
        if let Ok(mut statement) = db.prepare(query) {
            let mut rows = statement.query([BUDGET]).map_err(|_| SQL)?;
            while let Some(row) = rows.next().map_err(|_| SQL)? {
                let (Ok(name), Ok(raw)) = (row.get::<_, String>(0), row.get::<_, String>(1)) else {
                    continue;
                };
                if quorum_files::is_backup_name(&name) {
                    if let Ok(entry) = Entry::parse(name, &raw, true) {
                        valid.push(entry);
                    }
                }
            }
        }
    }
    if valid.is_empty() {
        legacy?;
    }
    valid.sort_by_key(|e| std::cmp::Reverse(e.stamp));
    Ok(valid)
}

pub(super) fn download(root: &Path, name: &str) -> Result<String> {
    if !quorum_files::is_backup_name(name) {
        return Err("INVALID_BACKUP");
    }
    if let Ok(db) = database(root, false) {
        let query = "SELECT body FROM native_revisions
            WHERE name=?1 AND length(CAST(body AS BLOB))<=?2";
        if let Ok(Some(body)) = db
            .query_row(query, params![name, BUDGET], |row| row.get::<_, String>(0))
            .optional()
        {
            return Ok(body);
        }
    }
    quorum_files::read_bounded(&root.join("backups").join(name), BUDGET)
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

#[derive(Default)]
pub(super) struct Catalog {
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
        self.list
            .iter()
            .take(GENERATIONS)
            .map(Entry::status)
            .collect()
    }
    pub fn has_entries(&self) -> bool {
        !self.list.is_empty()
    }
    pub fn due(&mut self, at: OffsetDateTime) -> bool {
        let last = self.attempted.max(self.list.first().map(|e| e.stamp));
        if last.is_some_and(|t| at - t < INTERVAL) {
            return false;
        }
        self.attempted = Some(at);
        true
    }
    pub fn create(&mut self, root: &Path, text: &str) -> Result<bool> {
        let result = self.write(root, text);
        self.error = match result {
            Ok(_) => "",
            Err("BACKUP_BUDGET") => "복구 기록의 저장 한도에 도달했습니다.",
            Err(_) => "복구 기록을 저장하지 못했습니다. 저장 공간과 폴더 권한을 확인하세요.",
        };
        result
    }
    fn write(&mut self, root: &Path, text: &str) -> Result<bool> {
        if text.len() as u64 > BUDGET {
            return Err("BACKUP_BUDGET");
        }
        let at = OffsetDateTime::now_utc();
        let prefix = at.format(&Rfc3339).map_err(|_| "TIME")?[..19].replace(':', "-");
        let name = format!(
            "rooms-{prefix}-{:03}Z-{}.json",
            at.millisecond(),
            uuid::Uuid::new_v4()
        );
        let next = Entry::parse(name, text, true)?;
        self.list = entries(root)?;
        if self.list.iter().any(|e| e.sha == next.sha) {
            return Ok(false);
        }
        let mut db = database(root, true)?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| SQL)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS native_revisions(
            seq INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, body TEXT NOT NULL
        );",
        )
        .map_err(|_| SQL)?;
        let used: u64 = tx
            .query_row(
                "SELECT COALESCE(SUM(length(CAST(body AS BLOB))),0) FROM native_revisions",
                [],
                |r| r.get(0),
            )
            .map_err(|_| SQL)?;
        // Match the original preflight: even damaged bytes count, and
        // rotation cannot be used to make room for a pending write.
        preflight(used, &quorum_files::list(&root.join("backups"))?, next.size)?;
        tx.execute(
            "INSERT INTO native_revisions(name,body) VALUES (?1,?2)",
            params![next.name, text],
        )
        .map_err(|_| SQL)?;
        let verified: bool = tx
            .query_row(
                "SELECT body=?1 FROM native_revisions WHERE name=?2",
                params![text, next.name],
                |row| row.get(0),
            )
            .map_err(|_| SQL)?;
        if !verified {
            return Err("INVALID_BACKUP");
        }
        // Only prune verified journal entries. Legacy files remain intact.
        let mut removed = HashSet::new();
        for old in self.list.iter().skip(GENERATIONS - 1).filter(|e| e.journal) {
            tx.execute("DELETE FROM native_revisions WHERE name=?", [&old.name])
                .map_err(|_| SQL)?;
            removed.insert(old.name.clone());
        }
        tx.commit().map_err(|_| SQL)?;
        self.list.retain(|entry| !removed.contains(&entry.name));
        self.list.insert(0, next);
        Ok(true)
    }
}
