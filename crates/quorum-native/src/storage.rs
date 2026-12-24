//! The installed host publishes a common Node-compatible rooms.json and WAL
//! mirror from committed, locked project stores. The mirrors never grant
//! access to a project or authorize a pending run.
mod cloud;
mod combined;
mod encoding;
mod import;
mod ladder;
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
use combined::{Combined, Member};
use encoding::Encoded;
pub(crate) use import::{import_room, prepare_import, share, share_room};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use snapshots::Kind;
use std::{
    collections::HashMap,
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

pub(crate) type Shared = Arc<Mutex<Group>>;
static HOSTS: LazyLock<Mutex<HashMap<PathBuf, HostEntry>>> = LazyLock::new(Default::default);

fn host(root: &Path) -> Option<Shared> {
    HOSTS.lock().ok()?.get(root)?.group.upgrade()
}

pub(crate) struct Group {
    root: PathBuf,
    members: Vec<Member>,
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

fn sync_mirror(
    db: &mut sqlite::Mirror,
    snapshot: &Value,
    edited: Option<&str>,
    at: &str,
) -> Result<bool> {
    if let Some(id) = edited {
        if db.sync_edited_room(snapshot, id, at)? {
            return Ok(true);
        }
    }
    db.sync_all(snapshot, at)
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
    fn aggregate_backup(&mut self, originals: HashMap<PathBuf, Value>) -> Result<String> {
        let combined = Combined::new(&mut self.members, originals)?;
        crate::encode(combined.data(), true)
    }

    fn position(&self, file: &Path) -> Result<usize> {
        self.members
            .iter()
            .position(|member| member.file == file)
            .ok_or("WRONG_PROJECT")
    }

    fn sync(&mut self, file: &Path, data: &Value, encoded: Encoded) -> Result<()> {
        if self.members.is_empty() {
            return self.write_common(Some(data), None, Encoded::default());
        }
        let position = self.position(file)?;
        let change = self.members[position].accept(data, encoded);
        let bytes = Encoded::combined(&self.members);
        if bytes.bytes() > encoding::MAX_CACHED_BYTES {
            self.members[position].encoded = Encoded::default();
        }
        // The prior aggregate must have reached disk before its database
        // is eligible for a delta. Failed publishes leave all rows dirty.
        let edited = change.filter(|_| !self.combined_error);
        self.write_common(None, edited, bytes)
    }

    // A standalone store brings its own data. A host writes the common file
    // first, once every registered project has reported its records.
    fn write_common(
        &mut self,
        alone: Option<&Value>,
        edited: Option<String>,
        bytes: Encoded,
    ) -> Result<()> {
        let grouped = alone.is_none();
        if grouped && !self.members.iter().all(Member::ready) {
            return Ok(());
        }
        let combined = if grouped {
            let combined = Combined::new(&mut self.members, HashMap::new())?;
            let destination = self.root.join("rooms.json");
            let text = bytes.envelope(combined.data())?;
            if self.preserve_combined {
                quorum_files::preserve(&self.root)?;
                self.preserve_combined = false;
            }
            quorum_files::write(&destination, &text)?;
            Some(combined)
        } else {
            None
        };
        let snapshot = combined
            .as_ref()
            .map(Combined::data)
            .or(alone)
            .ok_or("INVALID_STORE")?;
        if self.mirror.is_none() {
            self.mirror = snapshots::open_mirror(&self.root).ok();
        }
        if self
            .mirror
            .as_mut()
            .is_some_and(|db| sync_mirror(db, snapshot, edited.as_deref(), &now()) != Ok(true))
        {
            self.mirror = None;
        }
        self.mirror_stats = self
            .mirror
            .as_mut()
            .and_then(|db| db.request("stats", Value::Null).ok())
            .unwrap_or_else(|| json!({"engine":"json"}));
        let populated = snapshot["rooms"]
            .as_array()
            .is_some_and(|rooms| !rooms.is_empty());
        drop(combined);
        // As in the original host, preserve the interrupted run independently
        // of the hourly timer. Wait until every project has its store lock.
        if !self.interrupted.is_empty() {
            let originals = std::mem::take(&mut self.interrupted);
            if let Ok(text) = self.aggregate_backup(originals) {
                let _ = self.checkpoint(&text, Kind::Automatic);
            }
        }
        // An empty installed host starts its hourly timer without storing
        // an empty revision. Standalone stores start at the first message.
        if !grouped && !populated {
            return Ok(());
        }
        self.seen_rooms |= populated;
        if self.catalog.due(OffsetDateTime::now_utc())
            && (self.seen_rooms || self.catalog.has_entries())
        {
            let backup = match alone {
                Some(data) => crate::encode(data, true),
                None => self.aggregate_backup(HashMap::new()),
            };
            if let Ok(text) = backup {
                let _ = self.checkpoint(&text, Kind::Automatic);
            }
        }
        Ok(())
    }

    // The list of projects changed without a new commit in any of them.
    fn refresh(&mut self) {
        if self.members.is_empty() {
            return;
        }
        let bytes = Encoded::combined(&self.members);
        self.combined_error = self.write_common(None, None, bytes).is_err();
        self.publish_status();
    }

    fn checkpoint(&mut self, text: &str, kind: Kind) -> Result<()> {
        if self.mirror.is_none() {
            self.catalog.error =
                "백업 파일(quorum.sqlite)을 열 수 없습니다. 저장 공간과 폴더 권한을 확인하세요.";
            self.publish_status();
            return Err("SAVE_FAILED");
        }
        match self.catalog.create(&self.root, text, kind) {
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
        group.members.push(Member::new(
            &entry.root,
            entry.data.join("native-rooms.json"),
        ));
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

fn record(root: &Path, project: &Path) -> PathBuf {
    root.join("projects")
        .join(folder_key(project))
        .join("native-rooms.json")
}

fn change_members(root: &Path, change: impl FnOnce(&mut Group) -> Result<()>) -> Result<()> {
    let shared = host(root).ok_or("STATE")?;
    let mut group = shared.lock().map_err(|_| "STATE")?;
    change(&mut group)
}

/// A project is about to open. Until it reported its records, or was set
/// aside, the common file keeps its last complete state.
pub(crate) fn enroll(root: &Path, project: &Path) -> Result<()> {
    change_members(root, |group| {
        let file = record(root, project);
        if group.position(&file).is_err() {
            group.members.push(Member::new(project, file));
        }
        Ok(())
    })
}

/// The records of this project cannot be opened. Its last known section stays
/// in the common file, so a save of another project never drops it.
pub(crate) fn set_aside(root: &Path, project: &Path) -> Result<()> {
    change_members(root, |group| {
        let index = group.position(&record(root, project))?;
        match recover(root, project, true) {
            Some(known) => {
                let rooms = known["rooms"].as_array().ok_or("INVALID_STORE")?;
                let encoded = Encoded::prepare(rooms, vec![], encoding::MAX_CACHED_BYTES);
                group.members[index].accept(&known, encoded);
            }
            None => {
                group.members.remove(index);
            }
        }
        group.refresh();
        Ok(())
    })
}

/// The project was removed from the list. Its own files stay where they are.
pub(crate) fn forget(root: &Path, project: &Path) -> Result<()> {
    change_members(root, |group| {
        let file = record(root, project);
        group.members.retain(|member| member.file != file);
        group.refresh();
        Ok(())
    })
}

/// How many conversations of a set aside project the common file still has.
pub(crate) fn known_rooms(root: &Path, project: &Path) -> usize {
    let file = record(root, project);
    host(root)
        .and_then(|shared| {
            let group = shared.lock().ok()?;
            Some(group.members[group.position(&file).ok()?].rooms())
        })
        .unwrap_or_default()
}

/// The sessions of a backup by the folder of their project. Those of a
/// backup from the Node host name it themselves, or belong to `general`.
pub(crate) fn sessions<'a>(data: &'a Value, general: &Path) -> Vec<(PathBuf, Vec<&'a Value>)> {
    let rooms = data["rooms"].as_array().map_or(&[][..], Vec::as_slice);
    let mut found: Vec<(PathBuf, Vec<&Value>)> = Vec::new();
    if let Some(sources) = data["nativeSources"].as_object() {
        for path in data["projects"].as_object().into_iter().flatten() {
            let path = PathBuf::from(path.0);
            let at = &sources.get(&folder_key(&path)).unwrap_or(&Value::Null);
            let bound = |key: &str| at[key].as_u64().and_then(|at| usize::try_from(at).ok());
            let range = bound("first").zip(bound("end"));
            if let Some(rooms) = range.and_then(|(first, end)| rooms.get(first..end)) {
                found.push((path, rooms.iter().collect()));
            }
        }
        return found;
    }
    for room in rooms {
        let path = match room["workspace"].as_str() {
            Some(path) if !path.is_empty() => Path::new(path),
            _ => general,
        };
        match found.iter_mut().find(|(known, _)| known == path) {
            Some((_, rooms)) => rooms.push(room),
            None => found.push((path.to_owned(), vec![room])),
        }
    }
    found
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

pub(crate) struct Store {
    file: PathBuf,
    group: Shared,
    grouped: bool,
    /// What the file held after the last successful read or write, and what a
    /// failed write may have left there.
    known: String,
    attempted: String,
    pub save_error: &'static str,
}

// The checksum inside a valid file, else that of the whole text.
fn fingerprint(raw: &str) -> String {
    quorum_store::validate_store(raw)
        .ok()
        .and_then(|value| value["checksum"].as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{:x}", Sha256::digest(raw)))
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
                    .is_ok_and(|g| g.members.iter().any(|member| member.file == file))
            });
        let grouped = shared.is_some();
        Self {
            file: file.to_owned(),
            group: shared.unwrap_or_else(|| Arc::new(Mutex::new(Group::new(dir)))),
            grouped,
            known: String::new(),
            attempted: String::new(),
            save_error: "",
        }
    }

    /// For a project without records. It keeps the common file of the host in
    /// use, but has no part in it.
    pub fn none(file: &Path, group: Shared) -> Self {
        Self {
            file: file.to_owned(),
            group,
            grouped: true,
            known: String::new(),
            attempted: String::new(),
            save_error: "",
        }
    }

    pub fn open(&mut self, project: &Path, import: bool) -> Result<Option<Value>> {
        let missing = match quorum_files::read(&self.file) {
            Ok(raw) => {
                if import {
                    return Err("NOT_EMPTY");
                }
                self.known = fingerprint(&raw);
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

    pub fn attach_host(&mut self, root: &Path, project: &Path, data: &Value) -> Result<()> {
        if self.file != record(root, project) {
            return Err("WRONG_PROJECT");
        }
        enroll(root, project)?;
        self.group = host(root).ok_or("STATE")?;
        self.grouped = true;
        self.saved(data);
        Ok(())
    }

    /// These saved records moved to the place of the new project folder.
    pub fn relocate(&mut self, project: &Path, file: &Path, data: &Value) -> Result<()> {
        if self.grouped {
            let mut group = self.group.lock().map_err(|_| "STATE")?;
            let index = group.position(&self.file)?;
            group.members[index] = Member::new(project, file.to_owned());
        }
        self.file = file.to_owned();
        self.known = fingerprint(&quorum_files::read(file)?);
        self.saved(data);
        Ok(())
    }

    /// Only records that this process wrote or read may be replaced. Memory
    /// is no measure for that: live progress changes it without a save.
    pub fn verify_retry(&self) -> Result<()> {
        let found = match quorum_files::read(&self.file) {
            Ok(raw) => fingerprint(&raw),
            Err("ENOENT") => return Ok(()),
            Err(_) => return Err("SAVE_FAILED"),
        };
        if found == self.known || found == self.attempted {
            Ok(())
        } else {
            Err("SAVE_FAILED")
        }
    }

    pub fn failed(&mut self, code: &str) {
        self.save_error = if matches!(code, "EDQUOT" | "ENOSPC") {
            "저장 공간이 부족합니다. 공간을 확보한 뒤 다시 시도하세요."
        } else {
            "채팅을 저장하지 못했습니다. 폴더 권한을 확인한 뒤 다시 시도하세요."
        };
    }
    pub fn persist(&mut self, data: &Value) -> Result<()> {
        quorum_store::validate_data(data).map_err(|_| "INVALID_STORE")?;
        let rooms = data["rooms"].as_array().ok_or("INVALID_STORE")?;
        let encoded = if self.grouped {
            let reuse = self
                .group
                .lock()
                .ok()
                .and_then(|group| {
                    group
                        .members
                        .iter()
                        .find(|member| member.file == self.file)
                        .map(|member| member.reusable(rooms))
                })
                .unwrap_or_default();
            Encoded::prepare(rooms, reuse, encoding::MAX_CACHED_BYTES)
        } else {
            Encoded::default()
        };
        // No other Studio may publish this project while we hold its lock.
        // Retain no candidate bytes if the authoritative write fails.
        let text = encoded.envelope(data)?;
        let (_, checksum) = text.rsplit_once(r#""checksum":""#).ok_or("INVALID_STORE")?;
        let checksum = checksum.trim_end_matches(r#""}"#).to_owned();
        if let Err(code) = quorum_files::write(&self.file, &text) {
            self.attempted = checksum;
            return Err(code);
        }
        self.known = checksum;
        self.publish(data, encoded);
        Ok(())
    }

    pub fn saved(&mut self, data: &Value) {
        self.publish(data, Encoded::default());
    }

    /// This session is about to go. Only a backup can bring it back.
    pub fn preserve(&self, data: &Value, room: &Value) {
        let empty = |key: &str| room[key].as_array().is_none_or(Vec::is_empty);
        let Ok(mut group) = self.group.lock() else {
            return;
        };
        if empty("messages") && empty("tasks") || group.catalog.holds(&group.root, room) {
            return;
        }
        let text = if self.grouped {
            group.aggregate_backup(HashMap::new())
        } else {
            crate::encode(data, true)
        };
        if let Ok(text) = text {
            let _ = group.checkpoint(&text, Kind::Automatic);
        }
    }

    fn publish(&mut self, data: &Value, encoded: Encoded) {
        self.save_error = "";
        if let Ok(mut group) = self.group.lock() {
            group.combined_error = group.sync(&self.file, data, encoded).is_err();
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
/// A backup that the user asked for.
pub(crate) fn backup(root: &Path, text: &str) -> Result<()> {
    let shared = host(root).ok_or("STATE")?;
    let mut group = shared.lock().map_err(|_| "STATE")?;
    group.checkpoint(text, Kind::Manual)
}
pub(crate) fn export(root: &Path) -> Result<String> {
    let shared = host(root).ok_or("STATE")?;
    let mut group = shared.lock().map_err(|_| "STATE")?;
    group.aggregate_backup(HashMap::new())
}
pub(crate) fn download(root: &Path, name: &str) -> Result<String> {
    snapshots::download(root, name)
}

#[cfg(test)]
mod tests;
