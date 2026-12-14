//! Versioned Node-API boundary. Each handle owns one isolated store and WAL
//! connection; callers cannot send SQL, table names or file paths to it.
use crate::{
    checkpoint, records,
    snapshots::{self, Snapshots, timestamp},
    sqlite::Mirror,
};
use napi::Error;
use napi_derive::napi;
use quorum_store::stringify;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use time::OffsetDateTime;

fn error(code: &'static str) -> Error {
    Error::from_reason(code)
}

fn now() -> String {
    timestamp(OffsetDateTime::now_utc())
}

fn parse(text: &str) -> napi::Result<Value> {
    serde_json::from_str(text).map_err(|_| error("INVALID_DATA"))
}

#[napi]
pub fn read_backup_v1(file: String) -> napi::Result<String> {
    snapshots::read_backup(Path::new(&file))
        .map(|v| stringify(&v))
        .map_err(error)
}

#[napi]
pub fn restore_backup_v1(file: String, dir: String) -> napi::Result<u32> {
    snapshots::restore(Path::new(&file), Path::new(&dir))
        .and_then(|n| n.try_into().map_err(|_| "INVALID_BACKUP"))
        .map_err(error)
}

#[napi]
pub struct StorageV1 {
    snapshots: Snapshots,
    mirror: Option<Mirror>,
    initial: Option<String>,
    first_sync: Option<PathBuf>,
}

#[napi]
impl StorageV1 {
    #[napi(constructor)]
    pub fn new(directory: String) -> napi::Result<Self> {
        let dir = Path::new(&directory);
        if !dir.is_absolute() {
            return Err(error("UNSAFE"));
        }
        let (mut snapshots, mut data) = Snapshots::open(dir).map_err(error)?;
        // Don't leave an orphan database if seeding a new store fails. Only
        // interrupted snapshots need to consult SQLite before the first save.
        let path = dir.join("quorum.sqlite");
        let mut mirror = None;
        let mut interrupted = Vec::new();
        let mut backup_failed = snapshots.scan_failed;
        if let Some(value) = data.as_mut() {
            if value["rooms"].as_array().is_some_and(|rooms| {
                rooms.iter().any(|room| {
                    matches!(room["run"]["status"].as_str(), Some("running" | "stopping"))
                })
            }) {
                if !snapshots.sha.is_empty() {
                    backup_failed = snapshots.create_backup().is_err();
                    mirror = Mirror::open(&path).ok();
                    if let Some(db) = &mirror {
                        if let Ok(updates) = db.checkpoints(&snapshots.sha) {
                            checkpoint::merge(value, &updates);
                        }
                    }
                }
                interrupted = records::recover(value, &now()).map_err(error)?;
            }
        }
        let mut initial = json!({"interrupted":interrupted,"backupFailed":backup_failed});
        initial["data"] = data.unwrap_or(Value::Null);
        Ok(Self {
            snapshots,
            mirror,
            initial: Some(stringify(&initial)),
            first_sync: Some(path),
        })
    }

    #[napi]
    pub fn load(&mut self) -> napi::Result<String> {
        self.initial.take().ok_or_else(|| error("ALREADY_LOADED"))
    }

    #[napi]
    pub fn save(&mut self, body: String) -> napi::Result<bool> {
        let data = parse(&body)?;
        let at = now();
        let changed = self.snapshots.save(&data, &at).map_err(error)?;
        // The JSON commit is authoritative. Discard a failed cache connection
        // rather than reporting that a completed primary write was rolled back.
        if changed || self.first_sync.is_some() {
            if let Some(path) = self.first_sync.take() {
                if self.mirror.is_none() {
                    self.mirror = Mirror::open(&path).ok();
                }
            }
            if self
                .mirror
                .as_mut()
                .is_some_and(|db| db.sync_all(&data, &at).is_err())
            {
                self.mirror = None;
            }
        }
        Ok(changed)
    }

    #[napi]
    pub fn status(&self) -> String {
        let mut report = self.snapshots.status();
        report["engine"] = json!(if self.mirror.is_some() {
            "sqlite-wal"
        } else {
            "json"
        });
        report.to_string()
    }

    #[napi]
    pub fn export_backup(&self) -> napi::Result<String> {
        self.snapshots
            .export(OffsetDateTime::now_utc())
            .map_err(error)
    }

    #[napi]
    pub fn create_backup(&mut self) -> napi::Result<String> {
        self.snapshots
            .create_backup()
            .map(|v| v.to_string())
            .map_err(error)
    }

    #[napi]
    pub fn download_backup(&self, name: String) -> napi::Result<String> {
        self.snapshots
            .download(&name)
            .map(|v| stringify(&v))
            .map_err(error)
    }

    #[napi]
    pub fn sqlite(&mut self, op: String, request: String) -> napi::Result<String> {
        let db = self.mirror.as_mut().ok_or_else(|| error("SQLITE"))?;
        let mut input = parse(&request)?;
        if !input.is_object() {
            return Err(error("INVALID_INPUT"));
        }
        if op == "syncRoom" {
            input["base"] = json!(self.snapshots.sha);
        }
        db.request(&op, input).map(|v| stringify(&v)).map_err(error)
    }

    #[napi]
    pub fn close(&mut self) {
        self.mirror = None;
    }
}

#[derive(Default)]
#[napi]
pub struct AuthV1 {
    codes: crate::auth::Codes,
}

#[napi]
impl AuthV1 {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    #[napi]
    pub fn decide(&mut self, request: String) -> String {
        // Errors are denials, never include auth input in a diagnostic.
        serde_json::from_str(&request)
            .ok()
            .and_then(|input| self.codes.run(&input))
            .unwrap_or(Value::Null)
            .to_string()
    }
}
