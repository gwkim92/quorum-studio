//! The installed host publishes a common Node-compatible rooms.json and WAL
//! mirror from committed, locked project stores. The mirrors never grant
//! access to a project or authorize a pending run.
mod cloud;
mod import;
mod snapshots;
// These Rust-only modules have no dependency on the development N-API bridge.
#[path = "../../quorum-storage/src/records.rs"]
mod records;
#[path = "../../quorum-storage/src/sqlite.rs"]
#[allow(dead_code)]
mod sqlite;
use crate::{
    Result,
    projects::{Selection, folder_key},
};
pub(crate) use import::{import_room, prepare_import};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}

struct StatusSnapshot {
    stats: Value,
    backups: Vec<Value>,
    catalog_error: &'static str,
    combined_error: bool,
    cloud: Arc<Mutex<&'static str>>,
}
impl StatusSnapshot {
    fn render(&self) -> Value {
        let cloud = cloud::state_text(&self.cloud);
        let mut stats = self.stats.clone();
        stats["backups"] = json!(self.backups);
        stats["backupError"] = json!(if cloud == "failed" {
            "클라우드 백업을 확인하지 못했습니다. 연결과 백업 설정을 확인하세요."
        } else if self.combined_error {
            "통합 기록을 갱신하지 못했습니다. 저장 공간과 폴더 권한을 확인하세요."
        } else {
            self.catalog_error
        });
        stats["cloudBackup"] = json!(cloud);
        stats["mirrorError"] = json!(self.combined_error);
        stats
    }
}

struct HostEntry {
    group: Weak<Mutex<Group>>,
    status: Weak<Mutex<StatusSnapshot>>,
}

type Shared = Arc<Mutex<Group>>;
static HOSTS: LazyLock<Mutex<HashMap<PathBuf, HostEntry>>> = LazyLock::new(Default::default);

fn host(root: &Path) -> Option<Shared> {
    HOSTS.lock().ok()?.get(root)?.group.upgrade()
}

pub(crate) struct Group {
    root: PathBuf,
    members: Vec<(PathBuf, PathBuf)>,
    ready: HashSet<PathBuf>,
    latest: HashMap<PathBuf, Value>,
    imports: HashMap<PathBuf, Value>,
    interrupted: HashMap<PathBuf, Value>,
    seen_rooms: bool,
    mirror: Option<sqlite::Mirror>,
    mirror_stats: Value,
    catalog: snapshots::Catalog,
    cloud: cloud::Driver,
    status: Arc<Mutex<StatusSnapshot>>,
    combined_error: bool,
    preserve_combined: bool,
}
impl Group {
    fn new(root: &Path) -> Self {
        let catalog = snapshots::Catalog::open(root);
        let cloud = cloud::Driver::default();
        let mirror_stats = json!({"engine":"json"});
        let status = Arc::new(Mutex::new(StatusSnapshot {
            stats: mirror_stats.clone(),
            backups: catalog.status(),
            catalog_error: catalog.error,
            combined_error: false,
            cloud: cloud.handle(),
        }));
        Self {
            root: root.to_owned(),
            members: vec![],
            ready: HashSet::new(),
            latest: HashMap::new(),
            imports: HashMap::new(),
            interrupted: HashMap::new(),
            seen_rooms: false,
            mirror: None,
            mirror_stats,
            catalog,
            cloud,
            status,
            combined_error: false,
            preserve_combined: false,
        }
    }

    fn publish_status(&self) {
        if let Ok(mut snap) = self.status.lock() {
            snap.stats = self.mirror_stats.clone();
            snap.backups = self.catalog.status();
            snap.catalog_error = self.catalog.error;
            snap.combined_error = self.combined_error;
        }
    }

    // Read only the stores named by the installed configuration. A save may
    // already hold a Studio lock, so never acquire another Studio lock here.
    fn combined(&self) -> Result<Value> {
        self.combined_with(&mut HashMap::new())
    }

    fn combined_with(&self, originals: &mut HashMap<PathBuf, Value>) -> Result<Value> {
        let mut rooms = vec![];
        let mut mail = vec![];
        let mut projects = json!({});
        let mut sources = json!({});
        for (project, file) in &self.members {
            let mut data = match originals.remove(file) {
                Some(data) => data,
                None => match self.latest.get(file) {
                    Some(data) => data.clone(),
                    None => crate::load(file)?,
                },
            };
            let path = project.to_str().ok_or("PROJECT")?;
            if data["nativeProject"] != path {
                return Err("WRONG_PROJECT");
            }
            if data["nativePendingRoomMove"].is_object() {
                return Err("BUSY");
            }
            let mut prefs = data["projects"][path].clone();
            if !prefs.is_object() {
                prefs = json!({});
            }
            if let Some(name) = data["nativePreferences"]["projectName"]
                .as_str()
                .filter(|n| !n.is_empty())
            {
                prefs["name"] = json!(name);
            }
            projects[path] = prefs;
            let mut manifest = json!({"first":rooms.len(),"mailFirst":mail.len()});
            for key in [
                "nativePreferences",
                "nextId",
                "recoveredAt",
                "recoveredBackupAt",
            ] {
                if let Some(value) = data.get(key) {
                    manifest[key] = value.clone();
                }
            }
            rooms.append(data["rooms"].as_array_mut().ok_or("INVALID_STORE")?);
            if let Some(list) = data["sessionThreads"].as_array_mut() {
                mail.append(list);
            }
            manifest["end"] = json!(rooms.len());
            manifest["mailEnd"] = json!(mail.len());
            sources[folder_key(project)] = manifest;
        }
        let mut value = json!({"version":1,"projects":projects,"nativeSources":sources});
        value["rooms"] = Value::Array(rooms);
        value["sessionThreads"] = Value::Array(mail);
        quorum_store::validate_data(&value).map_err(|_| "INVALID_STORE")?;
        Ok(value)
    }

    fn sync(&mut self, file: &Path, data: &Value) -> Result<()> {
        let grouped = !self.members.is_empty();
        let combined;
        let data = if grouped {
            self.ready.insert(file.to_owned());
            self.latest.insert(file.to_owned(), data.clone());
            if self.ready.len() != self.members.len() {
                return Ok(());
            }
            combined = self.combined()?;
            let destination = self.root.join("rooms.json");
            let text = crate::encode(combined.clone(), false)?;
            if self.preserve_combined {
                quorum_files::preserve(&self.root)?;
                self.preserve_combined = false;
            }
            quorum_files::write(&destination, &text)?;
            &combined
        } else {
            data
        };
        if self.mirror.is_none() {
            self.mirror = snapshots::open_mirror(&self.root).ok();
        }
        if self
            .mirror
            .as_mut()
            .is_some_and(|db| db.sync_all(data, &now()) != Ok(true))
        {
            self.mirror = None;
        }
        self.mirror_stats = self
            .mirror
            .as_mut()
            .and_then(|db| db.request("stats", Value::Null).ok())
            .unwrap_or_else(|| json!({"engine":"json"}));
        // As in the original host, preserve the interrupted run independently
        // of the hourly timer. Wait until every project has its store lock.
        if !self.interrupted.is_empty() {
            let mut originals = std::mem::take(&mut self.interrupted);
            if let Ok(text) = self
                .combined_with(&mut originals)
                .and_then(|value| crate::encode(value, true))
            {
                let _ = self.checkpoint(&text);
            }
        }
        let populated = data["rooms"]
            .as_array()
            .is_some_and(|rooms| !rooms.is_empty());
        // An empty installed host starts its hourly timer without storing
        // an empty revision. Standalone stores start at the first message.
        if !grouped && !populated {
            return Ok(());
        }
        self.seen_rooms |= populated;
        if self.catalog.due(OffsetDateTime::now_utc())
            && (self.seen_rooms || self.catalog.has_entries())
        {
            if let Ok(text) = crate::encode(data.clone(), true) {
                let _ = self.checkpoint(&text);
            }
        }
        Ok(())
    }

    fn checkpoint(&mut self, text: &str) -> Result<()> {
        if self.mirror.is_none() {
            self.catalog.error = "복구 기록을 저장할 수 없습니다. SQLite 저장소를 확인하세요.";
            self.publish_status();
            return Err("SAVE_FAILED");
        }
        match self.catalog.create(&self.root, text) {
            Ok(created) => {
                if created || self.cloud.status() == "failed" {
                    self.cloud.submit(text);
                }
                self.publish_status();
                Ok(())
            }
            Err(e) => {
                self.publish_status();
                Err(e)
            }
        }
    }
}

pub(crate) fn register_host(root: &Path, selections: &[Selection]) -> Result<Shared> {
    if selections.is_empty() {
        return Err("PROJECT_MISSING");
    }
    let mut group = Group::new(root);
    for entry in selections {
        if entry.data != root.join("projects").join(folder_key(&entry.root)) {
            return Err("WRONG_PROJECT");
        }
        group
            .members
            .push((entry.root.clone(), entry.data.join("native-rooms.json")));
    }
    let existing = root.join("rooms.json");
    let importing = selections.iter().any(|s| s.import.is_some());
    match quorum_files::read(&existing) {
        Ok(_) if importing => return Err("NOT_EMPTY"),
        Ok(raw) => match quorum_store::validate_store(&raw) {
            Ok(value) if value["nativeSources"].is_object() => (),
            Ok(_) => return Err("NOT_EMPTY"),
            Err(_) => {
                if let Ok(value) = serde_json::from_str::<Value>(&raw) {
                    if value
                        .get("version")
                        .is_some_and(|v| v.as_f64() != Some(1.0))
                    {
                        return Err("STORE_VERSION");
                    }
                    if !value["nativeSources"].is_object() {
                        return Err("NOT_EMPTY");
                    }
                }
                group.preserve_combined = true;
            }
        },
        Err("INVALID_UTF8") if !importing => group.preserve_combined = true,
        Err("ENOENT") => (),
        Err(error) => return Err(error),
    }
    // A matching, checksum-verified revision or an existing complete project
    // roster must exist before replacing any corrupt aggregate. Keep the
    // original inode for investigation once every project lock is held.
    if group.preserve_combined
        && !selections.iter().all(|s| {
            s.data
                .join("native-rooms.json")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
                || snapshots::recover(root, &s.root).is_some()
        })
    {
        return Err("INVALID_STORE");
    }
    if let Some(path) = selections.iter().find_map(|s| s.import.as_deref()) {
        group.imports = import::split(path, selections)?;
    }
    let mut hosts = HOSTS.lock().map_err(|_| "STATE")?;
    hosts.retain(|_, entry| entry.group.strong_count() != 0);
    if hosts.contains_key(root) {
        return Err("IN_USE");
    }
    let status = group.status.clone();
    let shared = Arc::new(Mutex::new(group));
    hosts.insert(
        root.to_owned(),
        HostEntry {
            group: Arc::downgrade(&shared),
            status: Arc::downgrade(&status),
        },
    );
    Ok(shared)
}

fn extract(data: &mut Value, project: &Path) -> Result<Value> {
    let path = project.to_str().ok_or("PROJECT")?;
    if data["nativeProject"] == path && data.get("checksum").is_none() {
        return Ok(data.take());
    }
    let manifest = &data["nativeSources"][folder_key(project)];
    let subset = |key: &str, start: &str, end: &str| -> Result<Value> {
        let offset = |key: &str| {
            manifest[key]
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .ok_or("INVALID_BACKUP")
        };
        let list = data[key].as_array().ok_or("INVALID_BACKUP")?;
        Ok(Value::Array(
            list.get(offset(start)?..offset(end)?)
                .ok_or("INVALID_BACKUP")?
                .to_vec(),
        ))
    };
    let mut value =
        json!({"version":1,"nativeProject":path,"projects":{(path):data["projects"][path]}});
    value["rooms"] = subset("rooms", "first", "end")?;
    value["sessionThreads"] = subset("sessionThreads", "mailFirst", "mailEnd")?;
    for key in [
        "nativePreferences",
        "nextId",
        "recoveredAt",
        "recoveredBackupAt",
    ] {
        if let Some(v) = manifest.get(key) {
            value[key] = v.clone();
        }
    }
    quorum_store::validate_data(&value).map_err(|_| "INVALID_BACKUP")?;
    Ok(value)
}

fn recover(root: &Path, project: &Path, grouped: bool) -> Option<Value> {
    if grouped {
        if let Ok(mut mirror) = crate::load(&root.join("rooms.json")) {
            if let Ok(mut value) = extract(&mut mirror, project) {
                value["recoveredAt"] = json!(now());
                value["recoveredBackupAt"] = json!("");
                return Some(value);
            }
        }
    }
    snapshots::recover(root, project)
}

pub(crate) fn recoverable(store: &Path, project: &Path) -> bool {
    let Some(root) = store.parent().and_then(Path::parent) else {
        return false;
    };
    store == root.join("projects").join(folder_key(project))
        && recover(root, project, true).is_some()
}

pub(crate) struct Store {
    file: PathBuf,
    group: Shared,
    grouped: bool,
    pub save_error: &'static str,
}

impl Store {
    pub fn new(file: &Path) -> Self {
        let dir = file.parent().unwrap_or(Path::new("."));
        let shared = dir
            .parent()
            .and_then(Path::parent)
            .and_then(host)
            .filter(|g| {
                g.lock()
                    .is_ok_and(|g| g.members.iter().any(|(_, path)| path == file))
            });
        let grouped = shared.is_some();
        Self {
            file: file.to_owned(),
            group: shared.unwrap_or_else(|| Arc::new(Mutex::new(Group::new(dir)))),
            grouped,
            save_error: "",
        }
    }
    pub fn open(&self, project: &Path, import: bool) -> Result<Option<Value>> {
        let missing = match quorum_files::read(&self.file) {
            Ok(raw) => {
                if import {
                    return Err("NOT_EMPTY");
                }
                match quorum_store::validate_store(&raw) {
                    Ok(mut value) => {
                        if value["nativeProject"].as_str() != project.to_str() {
                            return Err("WRONG_PROJECT");
                        }
                        value
                            .as_object_mut()
                            .ok_or("INVALID_STORE")?
                            .shift_remove("checksum");
                        if self.grouped
                            && value["rooms"].as_array().is_some_and(|rooms| {
                                rooms.iter().any(|room| {
                                    ["run", "nativeRun"].iter().any(|key| {
                                        matches!(
                                            room[*key]["status"].as_str(),
                                            Some("running" | "stopping")
                                        )
                                    })
                                })
                            })
                        {
                            self.group
                                .lock()
                                .map_err(|_| "STATE")?
                                .interrupted
                                .insert(self.file.clone(), value.clone());
                        }
                        return Ok(Some(value));
                    }
                    Err(_) => match serde_json::from_str::<Value>(&raw) {
                        Ok(value)
                            if value
                                .get("nativeProject")
                                .is_some_and(|v| v.as_str() != project.to_str()) =>
                        {
                            return Err("WRONG_PROJECT");
                        }
                        Ok(value)
                            if value
                                .get("version")
                                .is_some_and(|v| v.as_f64() != Some(1.0)) =>
                        {
                            return Err("STORE_VERSION");
                        }
                        Err(err)
                            if [
                                "recursion limit",
                                "number out of range",
                                "surrogate",
                                "unicode escape",
                            ]
                            .iter()
                            .any(|part| err.to_string().contains(part)) =>
                        {
                            return Err("UNSUPPORTED_JSON");
                        }
                        _ => (),
                    },
                }
                false
            }
            Err("ENOENT") => true,
            Err("INVALID_UTF8") => false,
            Err(code) => return Err(code),
        };
        if import {
            return if missing { Ok(None) } else { Err("NOT_EMPTY") };
        }
        let root = self.group.lock().map_err(|_| "STATE")?.root.clone();
        if let Some(data) = recover(&root, project, self.grouped) {
            if !missing {
                let evidence = self.file.with_file_name(format!(
                    "native-rooms.corrupt-{}.json",
                    uuid::Uuid::new_v4()
                ));
                fs::hard_link(&self.file, evidence).map_err(|_| "IO")?;
                fs::File::open(self.file.parent().ok_or("DATA_DIR")?)
                    .and_then(|f| f.sync_all())
                    .map_err(|_| "IO")?;
            }
            return Ok(Some(data));
        }
        if missing && !self.grouped {
            return Ok(None);
        }
        Err("INVALID_STORE_OR_BACKUP")
    }
    pub fn import(&self, path: &Path, project: &Path) -> Result<Value> {
        if self.grouped {
            self.group
                .lock()
                .map_err(|_| "STATE")?
                .imports
                .remove(project)
                .ok_or("WRONG_PROJECT")
        } else {
            crate::load(path)
        }
    }

    #[cfg(target_os = "macos")]
    pub fn attach_host(&mut self, root: &Path, project: &Path, data: &Value) -> Result<()> {
        let file = root
            .join("projects")
            .join(folder_key(project))
            .join("native-rooms.json");
        if self.file != file {
            return Err("WRONG_PROJECT");
        }
        let shared = host(root).ok_or("STATE")?;
        {
            let mut group = shared.lock().map_err(|_| "STATE")?;
            if !group.members.iter().any(|(_, f)| f == &file) {
                group.members.push((project.to_owned(), file));
            }
        }
        self.group = shared;
        self.grouped = true;
        self.saved(data);
        Ok(())
    }

    pub fn verify_retry(&self, committed: &Value) -> Result<()> {
        let raw = quorum_files::read(&self.file).map_err(|_| "SAVE_FAILED")?;
        let mut disk = quorum_store::validate_store(&raw).map_err(|_| "SAVE_FAILED")?;
        disk.as_object_mut()
            .ok_or("SAVE_FAILED")?
            .shift_remove("checksum");
        if &disk != committed {
            return Err("SAVE_FAILED");
        }
        Ok(())
    }

    pub fn failed(&mut self, code: &str) {
        self.save_error = if matches!(code, "EDQUOT" | "ENOSPC") {
            "저장 공간이 부족합니다. 공간을 확보한 뒤 다시 시도하세요."
        } else {
            "채팅을 저장하지 못했습니다. 폴더 권한을 확인한 뒤 다시 시도하세요."
        };
    }
    pub fn saved(&mut self, data: &Value) {
        self.save_error = "";
        if let Ok(mut group) = self.group.lock() {
            group.combined_error = group.sync(&self.file, data).is_err();
            group.publish_status();
        }
    }
}
pub(crate) fn status(root: &Path) -> Result<Value> {
    let snapshot = {
        let hosts = HOSTS.lock().map_err(|_| "STATE")?;
        let entry = hosts
            .get(root)
            .filter(|entry| entry.group.strong_count() != 0)
            .ok_or("STATE")?;
        entry.status.upgrade().ok_or("STATE")?
    };
    let snap = snapshot.lock().map_err(|_| "STATE")?;
    Ok(snap.render())
}
pub(crate) fn backup(root: &Path, text: &str) -> Result<()> {
    let shared = host(root).ok_or("STATE")?;
    let mut group = shared.lock().map_err(|_| "STATE")?;
    group.checkpoint(text)
}
pub(crate) fn export(root: &Path) -> Result<String> {
    let shared = host(root).ok_or("STATE")?;
    let group = shared.lock().map_err(|_| "STATE")?;
    crate::encode(group.combined()?, true)
}
pub(crate) fn download(root: &Path, name: &str) -> Result<String> {
    snapshots::download(root, name)
}

#[cfg(test)]
mod tests;
