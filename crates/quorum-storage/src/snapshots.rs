//! rooms.json and backups share the same canonical body. The in-memory
//! snapshot advances only after an atomic write, so exporting after a failed
//! save never exposes unsaved changes.
use crate::files;
use quorum_store::{stringify, validate_backup, validate_data};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;
const BUDGET: u64 = 128 * 1024 * 1024;
const GENERATIONS: usize = 3;

pub(crate) fn timestamp(t: OffsetDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}

fn ensure_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|_| "IO")?;
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("UNSAFE");
    }
    Ok(())
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

// Incompatible versions and valid JSON beyond serde's representational limits
// must not trigger automatic replacement with an older backup.
fn decode(text: &str) -> Result<Value> {
    let mut value: Value = serde_json::from_str(text).map_err(|e| {
        let msg = e.to_string();
        if msg.contains("recursion limit")
            || msg.contains("number out of range")
            || msg.contains("surrogate")
            || msg.contains("unicode escape")
        {
            "UNSUPPORTED_JSON"
        } else {
            "CORRUPT"
        }
    })?;
    let map = value.as_object_mut().ok_or("CORRUPT")?;
    let legacy = !map.contains_key("version");
    if legacy {
        map.insert("version".into(), json!(1));
    } else if map["version"].as_f64() != Some(1.0) {
        return Err("STORE_VERSION");
    }
    let checksum = map.shift_remove("checksum");
    validate_data(&value).map_err(|_| "CORRUPT")?;
    if !legacy && checksum.as_ref().and_then(Value::as_str) != Some(&digest(&stringify(&value))) {
        return Err("CORRUPT");
    }
    Ok(value)
}

fn encode(body: &str, sha: &str) -> String {
    format!("{},\"checksum\":\"{}\"}}", &body[..body.len() - 1], sha)
}

pub(crate) fn read_backup(path: &Path) -> Result<Value> {
    validate_backup(&files::read(path)?).map_err(|_| "INVALID_BACKUP")
}

pub(crate) fn restore(source: &Path, dir: &Path) -> Result<usize> {
    let backup = read_backup(source)?;
    let data = &backup["data"];
    let body = stringify(data);
    files::restore(dir, &encode(&body, &digest(&body)))?;
    Ok(data["rooms"].as_array().ok_or("INVALID_BACKUP")?.len())
}

struct Entry {
    name: String,
    created: String,
    sha: String,
    bytes: u64,
}

impl Entry {
    fn status(&self) -> Value {
        json!({"name":self.name,"createdAt":self.created,"bytes":self.bytes})
    }

    fn verified(dir: &Path, name: String, bytes: u64) -> Result<Self> {
        let snapshot = read_backup(&dir.join(&name))?;
        let created = snapshot["createdAt"]
            .as_str()
            .ok_or("INVALID_BACKUP")?
            .to_owned();
        let sha = snapshot["sha256"]
            .as_str()
            .ok_or("INVALID_BACKUP")?
            .to_owned();
        Ok(Self {
            name,
            created,
            sha,
            bytes,
        })
    }

    fn time(&self) -> Option<OffsetDateTime> {
        OffsetDateTime::parse(&self.created, &Rfc3339).ok()
    }
}

fn scan(dir: &Path) -> Result<Vec<Entry>> {
    let mut entries: Vec<_> = files::list(dir)?
        .into_iter()
        .filter(|(_, bytes)| *bytes <= BUDGET)
        .filter_map(|(name, bytes)| Entry::verified(dir, name, bytes).ok())
        .collect();
    entries.sort_by_cached_key(|e| std::cmp::Reverse(e.time()));
    Ok(entries)
}

pub(crate) struct Snapshots {
    dir: PathBuf,
    backups: Vec<Entry>,
    pub(crate) scan_failed: bool,
    body: String,
    pub(crate) sha: String,
    pub(crate) last_saved: String,
}

impl Snapshots {
    // Return None only for a genuinely new data folder. Never seed a database
    // over a broken snapshot, an unreadable backup directory or an orphaned DB.
    pub(crate) fn open(dir: &Path) -> Result<(Self, Option<Value>)> {
        ensure_dir(dir)?;
        let folder = dir.join("backups");
        let entries = scan(&folder);
        let mut this = Self {
            dir: dir.to_owned(),
            scan_failed: entries.is_err(),
            backups: entries.unwrap_or_default(),
            body: String::new(),
            sha: String::new(),
            last_saved: String::new(),
        };
        let path = dir.join("rooms.json");
        let data = match files::read(&path) {
            Ok(text) => match decode(&text) {
                Ok(value) => {
                    let body = stringify(&value);
                    let sha = digest(&body);
                    if encode(&body, &sha) == text {
                        this.body = body;
                        this.sha = sha;
                        this.last_saved = timestamp(
                            fs::metadata(&path)
                                .and_then(|m| m.modified())
                                .map_err(|_| "IO")?
                                .into(),
                        );
                    }
                    Some(value)
                }
                Err("CORRUPT") => Some(this.recover(true)?),
                Err(code) => return Err(code),
            },
            Err("INVALID_UTF8") => Some(this.recover(true)?),
            Err("ENOENT") if !this.backups.is_empty() => Some(this.recover(false)?),
            Err("ENOENT")
                if !this.scan_failed
                    && folder
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    && dir
                        .join("quorum.sqlite")
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                None
            }
            Err("ENOENT") => return Err("CORRUPT"),
            Err(code) => return Err(code),
        };
        Ok((this, data))
    }

    fn recover(&self, preserve: bool) -> Result<Value> {
        let newest = self.backups.first().ok_or("CORRUPT")?;
        let mut backup = self.download(&newest.name)?;
        let mut data = backup["data"].take();
        if preserve {
            files::preserve(&self.dir)?;
        }
        data["recoveredAt"] = json!(timestamp(OffsetDateTime::now_utc()));
        data["recoveredBackupAt"] = json!(newest.created);
        Ok(data)
    }

    pub(crate) fn save(&mut self, data: &Value, now: &str) -> Result<bool> {
        if data.get("checksum").is_some() || data["version"].as_f64() != Some(1.0) {
            return Err("STORE_VERSION");
        }
        validate_data(data).map_err(|_| "INVALID_DATA")?;
        let body = stringify(data);
        if self.body == body {
            return Ok(false);
        }
        let sha = digest(&body);
        files::write(&self.dir.join("rooms.json"), &encode(&body, &sha))?;
        self.body = body;
        self.sha = sha;
        self.last_saved = now.to_owned();
        Ok(true)
    }

    pub(crate) fn status(&self) -> Value {
        json!({"lastSavedAt":self.last_saved,"backups":self.backups.iter().map(Entry::status).collect::<Vec<_>>()})
    }

    pub(crate) fn export(&self, now: OffsetDateTime) -> Result<String> {
        if self.sha.is_empty() {
            return Err("NO_SNAPSHOT");
        }
        Ok(format!(
            "{{\"backupVersion\":1,\"createdAt\":\"{}\",\"sha256\":\"{}\",\"data\":{}}}",
            timestamp(now),
            self.sha,
            self.body
        ))
    }

    pub(crate) fn download(&self, name: &str) -> Result<Value> {
        let entry = self
            .backups
            .iter()
            .find(|e| e.name == name)
            .ok_or("NOT_FOUND")?;
        if !files::is_backup_name(name) {
            return Err("NOT_FOUND");
        }
        let backup = read_backup(&self.dir.join("backups").join(name))?;
        if backup["sha256"] != entry.sha || backup["createdAt"] != entry.created {
            return Err("INVALID_BACKUP");
        }
        Ok(backup)
    }

    pub(crate) fn create_backup(&mut self) -> Result<Value> {
        let dir = self.dir.join("backups");
        ensure_dir(&dir)?;
        // Recheck on disk. A corrupt or removed duplicate must never suppress
        // a new copy. Count damaged files against the budget without deleting them.
        self.backups = scan(&dir)?;
        if let Some(duplicate) = self.backups.iter().find(|e| e.sha == self.sha) {
            let mut value = duplicate.status();
            value["sha256"] = json!(duplicate.sha);
            return Ok(value);
        }
        let now = OffsetDateTime::now_utc();
        let latest = self.backups.first().and_then(Entry::time);
        let created = match latest {
            Some(t) if (now - t).whole_milliseconds() <= 0 => t
                .checked_add(time::Duration::milliseconds(1))
                .ok_or("INVALID_BACKUP")?,
            _ => now,
        };
        let text = self.export(created)?;
        let total = files::list(&dir)?
            .into_iter()
            .fold(text.len() as u64, |sum, (_, n)| sum.saturating_add(n));
        if total > BUDGET {
            return Err("BACKUP_BUDGET");
        }
        let name = format!(
            "rooms-{}-{}.json",
            timestamp(created).replace([':', '.'], "-"),
            Uuid::new_v4()
        );
        files::write(&dir.join(&name), &text)?;
        let entry = Entry::verified(&dir, name, text.len() as u64)?;
        if entry.sha != self.sha {
            return Err("INVALID_BACKUP");
        }
        let mut result = entry.status();
        result["sha256"] = json!(entry.sha);
        self.backups.insert(0, entry);
        while self.backups.len() > GENERATIONS {
            let last = self.backups.last().ok_or("IO")?;
            files::remove(&dir, &last.name)?;
            self.backups.pop();
        }
        self.scan_failed = false;
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
