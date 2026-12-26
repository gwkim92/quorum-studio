//! One locked native store per project. The project path and maximum
//! permissions come only from startup arguments, never from an imported room.
pub(crate) mod admission;
mod automation;
pub(crate) mod classic;
#[cfg(test)]
mod cleanup_tests;
mod dispatch;
pub(crate) mod kept;
mod listing;
pub(crate) mod local;
mod moved;
mod preferences;
mod routing;
mod saving;
pub(crate) mod unfinished;
use crate::{
    Result, agent, coordinator, media, projects::folder, undo, web::local_messages as messages,
};
pub(crate) use dispatch::catch_up;
pub(crate) use moved::carry_over;
use nix::fcntl::{Flock, FlockArg};
use preferences::{change_lead, preference, preferences};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, File},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::watch;
use uuid::Uuid;

pub type Shared = Arc<Mutex<Studio>>;
enum Origin<'a> {
    Local,
    Remote(&'a str),
    Schedule(&'a str),
}
struct Live {
    stop: watch::Sender<bool>,
    streams: std::collections::BTreeMap<usize, String>,
    // When the first readable words of a step came. A time for each word would
    // make a whole room of every short update.
    spoke: std::collections::BTreeMap<usize, String>,
    // Steps that write something nobody can read yet.
    composing: std::collections::BTreeSet<usize>,
    // What the user allowed on a card for the review of this turn alone.
    checks: Vec<String>,
}
impl Live {
    fn new(stop: watch::Sender<bool>) -> Self {
        Self {
            stop,
            streams: Default::default(),
            spoke: Default::default(),
            composing: Default::default(),
            checks: Vec::new(),
        }
    }

    // Only the standalone client needs all agents in a single string.
    fn combined(&self) -> String {
        self.streams
            .values()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

pub struct Studio {
    pub(crate) terminal: crate::terminal::Terminal,
    storage: crate::storage::Store,
    tool_access: classic::integrations::ToolAccess,
    /// Held while this project is registered. Nothing is saved without it.
    lock: Option<Flock<File>>,
    file: PathBuf,
    project: PathBuf,
    /// Set while the project folder cannot be used.
    folder: Option<folder::Problem>,
    edits: bool,
    data: Value,
    transcripts: classic::rooms::TranscriptCache,
    uncommitted: classic::rooms::Uncommitted,
    active: HashMap<String, Live>,
    review_caches: HashMap<String, classic::workflow::ReviewCache>,
    project_watches: HashMap<String, classic::preflight::Watch>,
    /// Checks of this project that did not end before the first edit, each with
    /// the files that decided about it. A new host tries them again.
    slow_checks: Vec<(String, Value)>,
    shared_rooms: Vec<String>,
    revision: u64,
    pub(crate) updates: Arc<crate::projects::Updates>,
    fault: bool,
    /// By session: edits that ended while nothing could be saved.
    unsaved_edits: Vec<(String, dispatch::copies::Edits)>,
    last_saved: Option<std::time::SystemTime>,
    recovery: Arc<tokio::sync::Semaphore>,
    folders: admission::Folders,
}
pub(crate) fn blocking<T>(work: impl FnOnce() -> T) -> T {
    if tokio::runtime::Handle::try_current()
        .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
    {
        tokio::task::block_in_place(work)
    } else {
        work()
    }
}
fn uuid() -> String {
    Uuid::new_v4().to_string()
}
fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}
fn message(author: &str, text: &str) -> Value {
    json!({"id":uuid(),"author":author,"text":text,"at":now()})
}
fn field<'a>(v: &'a Value, k: &str, limit: usize) -> Result<&'a str> {
    v[k].as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= limit && !s.contains('\0'))
        .ok_or("INVALID_INPUT")
}
fn find<'a>(data: &'a mut Value, id: &str) -> Result<&'a mut Value> {
    data["rooms"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .iter_mut()
        .find(|r| r["id"] == id)
        .ok_or("ROOM_NOT_FOUND")
}
fn decode_id(input: &str) -> Result<String> {
    let mut chars = input.bytes();
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        if c == b'%' {
            let mut nibble = || {
                chars
                    .next()
                    .and_then(|n| (n as char).to_digit(16))
                    .ok_or("INVALID_INPUT")
            };
            out.push((nibble()? * 16 + nibble()?) as u8);
        } else {
            out.push(c);
        }
    }
    String::from_utf8(out).map_err(|_| "INVALID_INPUT")
}
fn steps(body: &Value, write: bool) -> Result<Vec<Value>> {
    let agents = body["agents"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 8)
        .ok_or("INVALID_AGENTS")?;
    let mut plan = Vec::new();
    let mut add = |agent: &Value, role: &str| -> Result<()> {
        let name = agent.as_str().ok_or("INVALID_AGENTS")?;
        agent::program(name)?;
        plan.push(json!({"agent":name,"role":role,"status":"waiting"}));
        Ok(())
    };
    let complex = write
        || body["text"]
            .as_str()
            .is_some_and(|text| text.chars().count() > 500 || text.lines().count() > 5);
    if complex {
        add(&agents[0], "plan")?;
    }
    for (i, agent) in agents.iter().enumerate() {
        add(
            agent,
            if i > 0 && i + 1 == agents.len() {
                "review"
            } else {
                "work"
            },
        )?;
    }
    if complex && agents.len() == 1 {
        add(&agents[0], "review")?;
    }
    Ok(plan)
}
fn settle_interrupted(r: &mut Value, reason: &str, project: &Path, file: &Path) -> Result<()> {
    if r["nativeRun"]["status"] == "running"
        && !dispatch::recover_cleanup(r, project, file)?
        && !dispatch::recover_finished(r, project)?
    {
        cut_off(r, reason)?;
    }
    Ok(())
}

/// The run ends here. What its agents had said so far stays.
fn cut_off(r: &mut Value, reason: &str) -> Result<()> {
    let run = &mut r["nativeRun"];
    run["status"] = json!("stopped");
    run["error"] = json!(reason);
    for step in run["steps"].as_array_mut().ok_or("INVALID_STORE")? {
        if step["status"] == "running" {
            step["status"] = json!("stopped");
        }
    }
    dispatch::recover_partials(r)?;
    automation::sync_status(r);
    classic::workflow::sync(r)?;
    classic::workflow::restore_pending_worktree(r)
}

/// Nothing that another store or an earlier time allowed, started or planned
/// is valid here. Only the records that are named stay: one that nobody
/// thought of cannot bring a permission along.
fn disarm(r: &mut Value) -> Result<()> {
    // The coordinator that the user chose, and files for the next message.
    const KEPT: [&str; 2] = ["nativeCoordinator", "nativeUploads"];
    let room = r.as_object_mut().ok_or("INVALID_STORE")?;
    room.retain(|key, _| {
        key != "savedTrees" && (!key.starts_with("native") || KEPT.contains(&key.as_str()))
    });
    let tasks = room.get_mut("tasks").and_then(Value::as_array_mut);
    for task in tasks.into_iter().flatten() {
        if let Some(task) = task.as_object_mut() {
            task.shift_remove("nativeSession");
        }
    }
    Ok(())
}

impl Studio {
    pub(crate) fn attach_host(&mut self, root: &Path) -> Result<()> {
        self.storage.attach_host(root, &self.project, &self.data)
    }
    pub(crate) fn edits_enabled(&self) -> bool {
        self.edits
    }
    pub fn open(
        dir: &Path,
        workspace: &Path,
        edits: bool,
        import: Option<&Path>,
    ) -> Result<Shared> {
        let project = workspace.canonicalize().map_err(|_| "PROJECT")?;
        if !project.is_dir() {
            return Err("PROJECT");
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|_| "DATA_DIR")?;
        Self::load(dir, project, edits, import, false)
    }

    /// A registered project opens from its records alone. Its folder may have
    /// another name or be on a disk that is not connected right now.
    pub(crate) fn open_registered(dir: &Path, project: &Path, edits: bool) -> Result<Shared> {
        Self::load(dir, project.to_owned(), edits, None, true)
    }

    fn load(
        dir: &Path,
        project: PathBuf,
        edits: bool,
        import: Option<&Path>,
        registered: bool,
    ) -> Result<Shared> {
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("DATA_DIR");
        }
        let dir = dir.canonicalize().map_err(|_| "DATA_DIR")?;
        if dir.starts_with(&project) || project.starts_with(&dir) {
            return Err("SEPARATE_DIRECTORIES");
        }
        let lock = Flock::lock(
            File::open(&dir).map_err(|_| "DATA_DIR")?,
            FlockArg::LockExclusiveNonblock,
        )
        .map_err(|_| "IN_USE")?;
        let file = dir.join("native-rooms.json");
        let mut storage = crate::storage::Store::new(&file);
        let mut data = if let Some(data) = storage.open(&project, import.is_some())? {
            data
        } else if registered {
            return Err("MISSING_STORE");
        } else {
            if fs::read_dir(&dir).map_err(|_| "DATA_DIR")?.next().is_some() {
                return Err("NOT_EMPTY");
            }
            let mut data = if let Some(path) = import {
                storage.import(path, &project)?
            } else if !edits
                && project.file_name().is_some_and(|s| s == "general")
                && project.parent().is_some_and(|base| {
                    dir == base
                        .join("host/projects")
                        .join(crate::projects::folder_key(&project))
                })
            {
                // Only the dedicated, newly provisioned general store gets a tutorial.
                json!({"version":1,"rooms":[classic::rooms::seed_demo()]})
            } else {
                json!({"version":1,"rooms":[]})
            };
            for r in data["rooms"].as_array_mut().ok_or("INVALID_STORE")? {
                if let Some(path) = import {
                    crate::storage::import_room(r)?;
                    automation::detach_classic(r)?;
                    media::migrate(r, path, &media::root(&file));
                }
                disarm(r)?;
            }
            if let Some(path) = import {
                data.as_object_mut()
                    .ok_or("INVALID_STORE")?
                    .shift_remove("nativePendingRoomMove");
                classic::media::import(&mut data, path, &file)?;
            }
            data["nativeProject"] = json!(project.to_str().ok_or("PROJECT")?);
            data
        };
        let folder = folder::check(&project).err();
        if folder.is_none() {
            data["nativeFolder"] = json!(folder::identity(&project));
        }
        for r in data["rooms"].as_array_mut().ok_or("INVALID_STORE")? {
            // Settle a committed merge before reopen disarms unfinished follow-ups.
            settle_interrupted(r, "INTERRUPTED", &project, &file)?;
            automation::reopen(r, &file, &project)?;
        }
        kept::reopen(&mut data, &dir);
        classic::media::initialize(&mut data);
        classic::media::settle(&mut data);
        let mut fault = false;
        if let Err(code) = storage.persist(&data) {
            if !registered {
                return Err(code);
            }
            // A full disk is no reason to hide the conversations.
            storage.failed(code);
            fault = true;
        }
        let last_saved = fs::symlink_metadata(&file).and_then(|f| f.modified()).ok();
        let mut app = Self::new(storage, file, project, data);
        app.lock = Some(lock);
        app.folder = folder;
        app.edits = edits;
        app.fault = fault;
        app.last_saved = last_saved;
        Ok(Arc::new(Mutex::new(app)))
    }

    /// Without records, while no project can be opened.
    pub(crate) fn stand_in(dir: &Path, project: &Path, group: crate::storage::Shared) -> Shared {
        let file = dir.join("native-rooms.json");
        let mut data = json!({"version":1,"rooms":[],"nativeProject":project});
        classic::media::initialize(&mut data);
        let storage = crate::storage::Store::none(&file, group);
        let mut app = Self::new(storage, file, project.to_owned(), data);
        app.folder = Some(folder::Problem::Store);
        Arc::new(Mutex::new(app))
    }

    fn new(storage: crate::storage::Store, file: PathBuf, project: PathBuf, data: Value) -> Self {
        Self {
            storage,
            tool_access: Default::default(),
            terminal: Default::default(),
            lock: None,
            file,
            project,
            folder: None,
            edits: false,
            data,
            transcripts: Default::default(),
            uncommitted: Default::default(),
            active: HashMap::new(),
            review_caches: HashMap::new(),
            project_watches: HashMap::new(),
            slow_checks: Vec::new(),
            shared_rooms: Vec::new(),
            revision: 1,
            updates: Default::default(),
            fault: false,
            unsaved_edits: Vec::new(),
            last_saved: None,
            recovery: Arc::new(tokio::sync::Semaphore::new(1)),
            folders: Default::default(),
        }
    }

    fn changed(&mut self) {
        self.revision += 1;
        self.updates.commits.send_replace(());
    }

    fn draft_room(&self, id: &str) -> Result<Value> {
        self.data["rooms"]
            .as_array()
            .ok_or("INVALID_STORE")?
            .iter()
            .find(|r| r["id"] == id)
            .cloned()
            .ok_or("ROOM_NOT_FOUND")
    }

    #[cfg(target_os = "macos")]
    pub fn snapshot(&self) -> PathBuf {
        self.file.clone()
    }
    pub fn project(&self) -> PathBuf {
        self.project.clone()
    }
    pub fn media_root(&self) -> PathBuf {
        media::root(&self.file)
    }
    pub fn state(&self) -> Value {
        let rows: Vec<_> = self.data["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let live = r["id"].as_str().and_then(|id| self.active.get(id));
                let tasks:Vec<_>=r["tasks"].as_array().into_iter().flatten().map(|t|json!({
                    "title":t["title"].as_str(),"agent":t["agent"].as_str(),"status":t["status"].as_str(),"messages":messages(t)
                })).collect();
                let mut row=json!({"id":r["id"],"name":r["name"],"coordinator":preference(r),
                    "createdAt":r["createdAt"].as_str(),"updatedAt":r["updatedAt"].as_str(),"messages":messages(r),"tasks":tasks,
              "routing":routing::summary(r),"automationRemote":self.remote_room(r),"automations":r["nativeAutomations"].as_array(),"savedTrees":kept::listed(r),"checkpoints":r["nativeCheckpoints"].as_array(),"partial":live.map(Live::combined)});
                row["run"]=classic::workflow::shown_run(&r["nativeRun"]);
                if let Some(other)=self.waiting_for(r) {
                    row["run"]["waitingFor"]=other;
                }
                if let Some(progress)=classic::workflow::metrics::project(&r["nativeRun"]) {
                    row["run"]["reviewProgress"]=progress;
                }
                row
            })
            .collect();
        json!({"rooms":rows,"preferences":preferences(&self.data),"project":self.project,"edits":self.edits,"revision":self.revision,"fault":self.fault})
    }
    pub fn revision(&self) -> Value {
        json!({"revision":self.revision})
    }
    pub fn stop_all(&self) {
        for live in self.active.values() {
            let _ = live.stop.send(true);
        }
    }
    pub fn idle(&self) -> bool {
        self.active.is_empty() && self.recovery.available_permits() > 0 && self.folders.idle()
    }
    // A CLI can be interrupted. Publishing Git refs or changing the checkout
    // must finish before the runtime drops its outstanding futures.
    pub fn changing_checkout(&self) -> bool {
        self.recovery.available_permits() == 0
            || self.folders.settling()
            || self.data["rooms"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|room| {
                    room["id"]
                        .as_str()
                        .is_some_and(|id| self.active.contains_key(id))
                        && matches!(
                            room["nativeRun"]["stage"].as_str(),
                            Some("preparing" | "merging" | "cleanup")
                        )
                })
    }
    fn relay(&mut self, mut next: Value, from: &str, body: &Value) -> Result<Value> {
        let target = field(body, "to", 512)?;
        if target == from {
            return Err("SAME_ROOM");
        }
        let kind = field(body, "kind", 32)?;
        if !matches!(kind, "message" | "request" | "result") {
            return Err("INVALID_INPUT");
        }
        let name = find(&mut next, from)?["name"].clone();
        let other = find(&mut next, target)?["name"].clone();
        let text = field(body, "text", 480000)?;
        let files = media::resolve(&self.media_root(), body)?;
        let id = uuid();
        let mut row = message("mail", text);
        row["nativeMedia"] = json!(files);
        row["mail"] = json!({"id":id,"kind":kind,"from":from,"to":target,"sender":name,"recipient":other,"unread":true});
        if let Some(reply) = body["replyTo"].as_str() {
            let source = find(&mut next, from)?;
            let original = source["messages"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|m| {
                    m["mail"]["id"] == reply
                        && m["mail"]["from"] == target
                        && m["mail"]["to"] == from
                })
                .ok_or("UNKNOWN_MAIL")?;
            original["mail"]["unread"] = json!(false);
            row["mail"]["replyTo"] = json!(reply);
        }
        find(&mut next, target)?["messages"]
            .as_array_mut()
            .unwrap()
            .push(row.clone());
        row["mail"]["unread"] = json!(false);
        find(&mut next, from)?["messages"]
            .as_array_mut()
            .unwrap()
            .push(row);
        self.commit(next)?;
        Ok(json!({"id":id}))
    }
    pub async fn restore(shared: &Shared, body: Value, preview: bool) -> Result<Value> {
        let id = field(&body, "room", 512)?;
        let checkpoint = field(&body, "checkpoint", 64)?;
        let file = body["index"]
            .as_u64()
            .filter(|n| *n < 250)
            .ok_or("INVALID_INPUT")? as usize;
        let redo = body["redo"].as_bool().ok_or("INVALID_INPUT")?;
        if !preview && body["confirm"] != true {
            return Err("CONFIRM_REQUIRED");
        }
        let (_permit, project, path, mut next, record_index) = {
            let mut s = shared.lock().map_err(|_| "STATE")?;
            if !preview && !s.edits {
                return Err("EDIT_DISABLED");
            }
            if let Some(other) = s.active.keys().next() {
                return Err(s.busy(admission::Obstacle::Working, other));
            }
            if body["revision"] != s.revision {
                return Err("STALE_RUN");
            }
            if !preview {
                s.retry_persistence()?;
            }
            let permit = s.recovery.clone().try_acquire_owned().map_err(|_| "BUSY")?;
            let mut data = s.data.clone();
            let room = find(&mut data, id)?;
            let idx = room["nativeCheckpoints"]
                .as_array()
                .and_then(|rows| rows.iter().position(|r| r["id"] == checkpoint))
                .ok_or("STALE_RUN")?;
            (permit, s.project.clone(), s.file.clone(), data, idx)
        };
        let room = find(&mut next, id)?;
        let record = &mut room["nativeCheckpoints"][record_index];
        if preview {
            return undo::preview(&path, record, file, redo);
        }
        let target = if let Some(p) = record["worktree"].as_str() {
            crate::isolation::registered(&project, path.parent().ok_or("INVALID_STORE")?, p).await?
        } else {
            project.clone()
        };
        unfinished::settle(shared).await;
        let mut plan = undo::plan(&path, std::slice::from_ref(record), redo).await?;
        plan.retain(|entry| entry.cells == [(0, file)]);
        if plan.is_empty() {
            return Err("UNDO_CONFLICT");
        }
        let data = path.parent().ok_or("INVALID_STORE")?;
        let own = record["worktree"].is_null();
        let kind = if redo { "redo" } else { "undo" };
        let about = json!({"kind":kind,"room":id,"head":undo::head(&target).await});
        let done = undo::apply(&target, data, own, plan, about).await?;
        record["changes"][file]["undone"] = json!(!redo);
        let batch = record["batch"].clone();
        let step = record["index"].as_u64().unwrap_or_default();
        let run = &mut room["nativeRun"];
        if !batch.is_null() && batch == run["batch"] {
            let cell = (format!("{checkpoint}/{file}"), step);
            if let Err(reason) = classic::devtools::settle(run, &[cell], redo, true) {
                done.take_back().await?;
                return Err(reason);
            }
        }
        done.sign(room);
        let saved = shared.lock().map_err(|_| "STATE")?.commit(next);
        if saved.is_ok() {
            done.close().await;
        } else {
            done.take_back().await?;
        }
        saved.map(|()| json!({"ok":true}))
    }
    pub fn change(shared: &Shared, path: &str, body: Value) -> Result<Value> {
        Self::change_from(shared, path, body, None)
    }

    // Remote clients can only submit a fresh message. They have no route
    // to grant edits, select profiles, retry old work, attach files or set MCP.
    pub fn remote_message(
        shared: &Shared,
        room_id: &str,
        agent: &str,
        text: &str,
        device_name: &str,
    ) -> Result<Value> {
        let encoded = room_id.replace('%', "%25").replace('/', "%2F");
        Self::change_from(
            shared,
            &format!("/api/rooms/{encoded}/message"),
            json!({"text":text,"agents":[agent]}),
            Some(device_name),
        )
    }
    fn change_from(
        shared: &Shared,
        path: &str,
        body: Value,
        device: Option<&str>,
    ) -> Result<Value> {
        let mut s = shared.lock().map_err(|_| "STATE")?;
        let mut next = s.data.clone();
        s.undisturbed()?;
        if path == "/api/preferences" && device.is_none() {
            next["nativePreferences"] = preferences::patch(&preferences(&next), &body)?;
            s.commit(next)?;
            return Ok(preferences(&s.data));
        }
        if path == "/api/rooms" {
            let name = field(&body, "name", 240)?;
            let id = uuid();
            let mut room = json!({"id":id,"name":name,"messages":[],"tasks":[],"sessions":{},"createdAt":now()});
            change_lead(&mut room, &body)?;
            next["rooms"].as_array_mut().unwrap().insert(0, room);
            s.commit(next)?;
            return Ok(json!({"id":id}));
        }
        let (encoded, action) = path
            .strip_prefix("/api/rooms/")
            .and_then(|p| p.split_once('/'))
            .ok_or("UNKNOWN_ROUTE")?;
        let decoded = decode_id(encoded)?;
        let id = decoded.as_str();
        let r = find(&mut next, id)?;
        if device.is_some()
            && r["nativeRun"]["remote"] != true
            && matches!(
                r["nativeRun"]["status"].as_str(),
                Some("stopped" | "failed")
            )
        {
            return Err("BUSY");
        }
        if device.is_none() {
            if action == "automation" {
                return s.automation(shared, next, id, &body);
            }
            if action == "routing" {
                if body.as_object().is_none_or(|fields| fields.len() != 1)
                    || !body["enabled"].is_boolean()
                {
                    return Err("INVALID_INPUT");
                }
                r["nativeSmartRouting"] = body["enabled"].clone();
                s.commit(next)?;
                return Ok(json!({"ok":true}));
            }
        }
        if action == "mail" {
            return s.relay(next, id, &body);
        }
        if action == "read" {
            let mail = field(&body, "mailId", 64)?;
            let row = r["messages"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|m| m["mail"]["id"] == mail && m["mail"]["to"] == id)
                .ok_or("UNKNOWN_MAIL")?;
            row["mail"]["unread"] = json!(false);
            s.commit(next)?;
            return Ok(json!({"ok":true}));
        }
        if action == "stop" {
            if r["nativeRun"]["id"] != body["runId"] {
                return Err("STALE_RUN");
            }
            if matches!(
                r["nativeRun"]["stage"].as_str(),
                Some("merging" | "cleanup")
            ) {
                return Err("BUSY");
            }
            let live = s.active.get(id).ok_or("NOT_RUNNING")?;
            let _ = live.stop.send(true);
            r["nativeRun"]["stopping"] = json!(true);
            s.commit(next)?;
            return Ok(json!({"ok":true}));
        }
        if s.active.contains_key(id) {
            return Err(s.busy(admission::Obstacle::Own, id));
        }
        if action == "keep" {
            let run = &r["nativeRun"];
            if !s.edits
                || body["confirmed"] != true
                || run["id"] != body["runId"]
                || !kept::unfinished(run)
            {
                return Err("STALE_RUN");
            }
            let run = r["nativeRun"].take();
            kept::set_aside(r, run, kept::ASKED)?;
            s.commit(next)?;
            return Ok(json!({"ok":true}));
        }
        if action == "settings" && device.is_none() {
            if !body.as_object().is_some_and(|fields| {
                !fields.is_empty()
                    && fields
                        .keys()
                        .all(|k| matches!(k.as_str(), "name" | "coordinator"))
            }) {
                return Err("INVALID_INPUT");
            }
            if body.get("name").is_some() {
                r["name"] = json!(field(&body, "name", 240)?);
            }
            change_lead(r, &body)?;
            s.commit(next)?;
            return Ok(json!({"id":id}));
        }
        if action == "rename" {
            r["name"] = json!(field(&body, "name", 240)?);
            s.commit(next)?;
            return Ok(json!({"id":id}));
        }
        s.enqueue(
            shared,
            next,
            id,
            action,
            body,
            device.map_or(Origin::Local, Origin::Remote),
        )
    }
    // The caller holds the project lock from admission through the durable claim.
    fn enqueue(
        &mut self,
        shared: &Shared,
        mut next: Value,
        id: &str,
        action: &str,
        body: Value,
        origin: Origin<'_>,
    ) -> Result<Value> {
        let admission =
            classic::projects::admission(&next, id, &self.project, body["write"] == true)?;
        let s = self;
        let r = find(&mut next, id)?;
        if r["demo"] == true {
            return Err("DEMO_ROOM");
        }
        let device = if let Origin::Remote(name) = origin {
            Some(name)
        } else {
            None
        };
        let write = body["write"] == true;
        let isolated = if action == "retry" {
            r["nativeRun"]["isolated"] == true
        } else {
            body["isolate"] == true
        };
        if isolated && !write {
            return Err("RETRY_GRANT");
        }
        if action == "retry" && isolated != (body["isolate"] == true) {
            return Err("WORKTREE_GRANT");
        }
        let mcp = body["mcp"].as_str().filter(|name| !name.is_empty());
        s.admit(id, write, mcp)?;
        let run_id = uuid();
        match action {
            "message" => {
                let text = field(&body, "text", 36000)?;
                let automatic = body["auto"] == true && device.is_none();
                let discover = automatic && body.get("agents").is_none();
                let pool = if discover {
                    let mut providers =
                        vec!["codex".to_owned(), "claude".to_owned(), "anti".to_owned()];
                    // ACP has no explicit read-only grant on this transport.
                    if matches!(origin, Origin::Schedule(_)) {
                        providers.retain(|p| p != "anti");
                    }
                    // Prefer the session host, then use the remaining connected CLIs.
                    providers.sort_by_key(|provider| provider != preference(r));
                    providers
                } else if automatic {
                    let mut chosen = Vec::new();
                    for provider in body["agents"]
                        .as_array()
                        .filter(|a| !a.is_empty() && a.len() <= 3)
                        .ok_or("INVALID_AGENTS")?
                    {
                        let provider = provider.as_str().ok_or("INVALID_AGENTS")?.to_owned();
                        agent::program(&provider)?;
                        if chosen.contains(&provider) {
                            return Err("INVALID_AGENTS");
                        }
                        chosen.push(provider);
                    }
                    chosen
                } else {
                    Vec::new()
                };
                let plan = if automatic {
                    coordinator::start(&pool, write)?
                } else {
                    steps(&body, write)?
                };
                let mut profiles = crate::profiles::validate(&body["profiles"])?;
                if let Some(map) = profiles.as_object_mut() {
                    map.retain(|key, _| {
                        pool.contains(key) || plan.iter().any(|step| step["agent"] == key.as_str())
                    });
                }
                let attachments = media::resolve(&s.media_root(), &body)?;
                let mut input = message("user", text);
                if let Some(name) = device {
                    input["deviceName"] = json!(name);
                }
                if let Origin::Schedule(job) = origin {
                    input["text"] = json!(automation::message_text(r, job, text));
                    input["automationId"] = json!(job);
                }
                input["nativeMedia"] = json!(attachments);
                r["messages"].as_array_mut().unwrap().push(input);
                let mut run = json!({"batch":uuid(),"steps":plan,"isolated":isolated,"automatic":automatic,"discover":discover,"pool":pool,"profiles":profiles,"remote":device.is_some(),"text":text,"write":write,"requiresEdit":write,"attachments":attachments,
                    "routeByHistory":discover && r["nativeSmartRouting"] != false});
                let earlier = r["nativeRun"].clone();
                kept::make_way(r, &mut run, write)?;
                r["nativeRun"] = run;
                if let Origin::Schedule(job) = origin {
                    r["nativeRun"]["automationId"] = json!(job);
                    automation::configure_run(r, job)?;
                }
                classic::workflow::leave_open(r, earlier);
            }
            "retry" => {
                let run = &r["nativeRun"];
                if run["computerUse"] == true {
                    return Err("RETRY_GRANT");
                }
                if run["automationId"].is_string() {
                    s.validate_scheduled_retry(r)?;
                }
                if write != (run["requiresEdit"] == true) || mcp != run["mcp"].as_str() {
                    return Err("RETRY_GRANT");
                }
                if !matches!(run["status"].as_str(), Some("failed" | "stopped"))
                    || run["id"] != body["runId"]
                {
                    return Err("STALE_RUN");
                }
                if body.get("profiles").is_some() && body["profiles"] != run["profiles"] {
                    return Err("RETRY_GRANT");
                }
                crate::profiles::validate(&run["profiles"])?;
            }
            _ => return Err("UNKNOWN_ROUTE"),
        }
        let run = &mut r["nativeRun"];
        if let Some(fields) = run.as_object_mut() {
            fields.shift_remove("rollback");
        }
        run["mcp"] = json!(mcp);
        run["write"] = json!(write);
        run["status"] = json!("running");
        run["stage"] = json!("queued");
        run["startedAt"] = json!(now());
        classic::projects::pin(run, admission);
        classic::workflow::renew(run, json!(run_id));
        run["error"] = Value::Null;
        automation::sync_status(r);
        s.launch(shared, next, id)?;
        Ok(json!({"runId":run_id}))
    }
    fn launch(&mut self, shared: &Shared, next: Value, id: &str) -> Result<()> {
        self.commit(next)?;
        self.start_committed(shared, id);
        Ok(())
    }
    fn start_committed(&mut self, shared: &Shared, id: &str) {
        let (stop, rx) = watch::channel(false);
        self.review_caches.insert(id.into(), Default::default());
        self.active.insert(id.into(), Live::new(stop));
        tokio::spawn(dispatch::drive(shared.clone(), id.into(), rx));
    }
}
fn prerequisite_messages(
    messages: &[Value],
    deps: &[Value],
    batch: &Value,
    visible: impl Fn(&Value) -> bool,
) -> Vec<Option<usize>> {
    // A prerequisite can be older than the entire ordinary history window.
    // Keep only its newest visible index and stop once all are accounted for.
    let mut selected = vec![None; deps.len()];
    if batch.is_string() && !deps.is_empty() {
        let mut missing = deps.len();
        for (i, m) in messages.iter().enumerate().rev() {
            if m["nativeBatch"] != *batch || !visible(m) {
                continue;
            }
            for (id, slot) in deps.iter().zip(&mut selected) {
                if slot.is_none() && m["nativeStep"] == *id {
                    *slot = Some(i);
                    missing -= 1;
                }
            }
            if missing == 0 {
                break;
            }
        }
    }
    selected
}

fn prerequisite_line(m: &Value, cap: usize) -> String {
    let mut line = format!(
        "[선행 단계 {} · {}] ",
        m["nativeStep"].as_str().unwrap_or_default(),
        m["author"].as_str().unwrap_or_default()
    );
    let text = m["text"].as_str().unwrap_or_default();
    if text.len() > cap {
        let mut head = cap / 2;
        let mut tail = text.len() - head;
        while !text.is_char_boundary(head) {
            head -= 1;
        }
        while !text.is_char_boundary(tail) {
            tail += 1;
        }
        line.push_str(&text[..head]);
        line.push_str(" … ");
        line.push_str(&text[tail..]);
    } else {
        line.push_str(text);
    }
    line
}

// Keep an excerpt from each prerequisite, even when another agent's
// response alone exceeds the history budget. Never include hidden or mail rows.
fn context(room: &Value, step: &Value) -> String {
    let run = &room["nativeRun"];
    let deps = step["dependsOn"].as_array().map_or(&[][..], Vec::as_slice);
    let messages = room["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let batch = &run["batch"];
    let automated = run["automationId"].is_string();
    let consensus = run["mode"] == "consensus";
    let classic_peers = run["classic"] == true && !consensus && !automated;
    let retry_discussion = run["retry"] == true && run["mode"] == "discuss" && batch.is_string();
    let visible = |m: &Value| {
        (!automated || m["nativeBatch"] == *batch)
            && m["author"] != "mail"
            && m["hidden"] != true
            && m["internal"] != true
            && m["private"] != true
            && m["pending"] != true
            && m["error"] != true
            && m["interrupted"] != true
            && m["relayed"] != true
            // Legacy consultations can predate the relayed flag. The
            // classic prompt selects peers by request and dependency.
            && !(classic_peers
                && (m["opinion"] == true
                    || (retry_discussion
                        && m["nativeBatch"] == *batch
                        && m["runId"] != run["id"]
                        && m["stepId"] == "conclude")))
            && (!consensus || m["nativeBatch"] != *batch || deps.contains(&m["nativeStep"]))
            && m["text"].is_string()
    };

    let selected = prerequisite_messages(messages, deps, batch, visible);
    let mut lines = Vec::new();
    let mut remaining = 60_000;
    for &i in selected.iter().flatten() {
        let line = prerequisite_line(&messages[i], 40_000 / deps.len());
        remaining -= line.len();
        lines.push((i, line));
    }
    for (i, m) in messages.iter().enumerate().rev() {
        if selected.contains(&Some(i)) || !visible(m) {
            continue;
        }
        let text = &*classic::workflow::for_agents(m);
        let author = m["author"].as_str().unwrap_or("user");
        if author.len() + 2 + text.len() > remaining {
            if remaining > 256 {
                // Avoid copying an oversized tool report just to keep its tail.
                let line;
                let source = if text.len() >= remaining {
                    text
                } else {
                    line = format!("{author}: {text}");
                    &line
                };
                let mut start = source.len() - remaining;
                while !source.is_char_boundary(start) {
                    start += 1;
                }
                lines.push((i, format!("…{}", &source[start..])));
            }
            break;
        }
        let line = format!("{author}: {text}");
        remaining -= line.len();
        lines.push((i, line));
    }
    lines.sort_unstable_by_key(|row| row.0);
    lines
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_from_elsewhere_keeps_only_the_records_that_are_named() {
        let mut room = json!({"id":"r","name":"room","messages":[],"savedTrees":[{"id":"copy"}],
            "tasks":[{"id":"t","nativeSession":{"id":"s"}}],
            "nativeCoordinator":"codex","nativeUploads":[{"id":"file"}],
            "nativeRun":{"id":"run"},"nativeOpenRun":{"id":"earlier"},
            "nativeClassicAccess":{"fullAccess":true},"nativeFromALaterVersion":true});
        disarm(&mut room).unwrap();
        assert_eq!(
            room,
            json!({"id":"r","name":"room","messages":[],"tasks":[{"id":"t"}],
                "nativeCoordinator":"codex","nativeUploads":[{"id":"file"}]})
        );
    }

    #[test]
    fn recent_history_keeps_the_latest_visible_prerequisite_outside_the_window() {
        let report = "가🧪".repeat(20_000);
        let room = json!({"nativeRun":{"batch":"b"},"messages":[
            {"author":"claude","nativeStep":"a","nativeBatch":"b","text":"superseded"},
            {"author":"claude","nativeStep":"a","nativeBatch":"b","text":"completed"},
            {"author":"claude","nativeStep":"a","nativeBatch":"b","private":true,"text":"private"},
            {"author":"codex","text":format!("start{report}")},
            {"author":"user","text":"next"}
        ]});
        let history = context(&room, &json!({"dependsOn":["a","missing"]}));
        let prefix = "[선행 단계 a · claude] completed";
        let tail = history
            .strip_prefix(&format!("{prefix}\n…"))
            .unwrap()
            .strip_suffix("\nuser: next")
            .unwrap();
        let budget = 60_000 - prefix.len() - "user: next".len();
        assert!(report.ends_with(tail));
        assert!((budget - 3..=budget).contains(&tail.len()));
    }

    #[test]
    fn restricted_history_filters_both_prerequisites_and_ordinary_rows() {
        let mut room = json!({"nativeRun":{"batch":"b","mode":"consensus"},"messages":[
            {"author":"user","nativeBatch":"other","text":"older"},
            {"author":"claude","nativeStep":"a","nativeBatch":"b","text":"first"},
            {"author":"codex","nativeStep":"b","nativeBatch":"b","text":"peer"},
            {"author":"claude","nativeStep":"a","nativeBatch":"b","text":"latest"},
            {"author":"claude","nativeStep":"a","nativeBatch":"b","pending":true,"text":"pending"},
            {"author":"claude","nativeStep":"a","nativeBatch":"other","text":"unrelated"}
        ]});
        let step = json!({"dependsOn":["a"]});
        let expected = "claude: first\n[선행 단계 a · claude] latest";
        assert_eq!(
            context(&room, &step),
            format!("user: older\n{expected}\nclaude: unrelated")
        );
        room["nativeRun"]["automationId"] = json!("timer");
        assert_eq!(context(&room, &step), expected);
    }

    #[test]
    fn parallel_results_keep_both_ends_and_omit_private_rows() {
        let long = "결과".repeat(20_000);
        let room = json!({"nativeRun":{"batch":"current"},"messages":[
            {"author":"claude","nativeStep":"a","nativeBatch":"current","text":format!("alpha{long}first")},
            {"author":"codex","nativeStep":"b","nativeBatch":"current","text":format!("beta{long}last")},
            {"author":"mail","nativeStep":"a","nativeBatch":"current","text":"private"},
            {"author":"codex","nativeStep":"b","nativeBatch":"current","hidden":true,"text":"private"},
            {"author":"codex","internal":true,"text":"private"},
            {"author":"anti","error":true,"text":"private","nativeStep":"b","nativeBatch":"current"},
            {"author":"claude","interrupted":true,"text":"private"}
        ]});
        let history = context(&room, &json!({"dependsOn":["b","a"]}));
        assert!(history.len() <= 60_000 && !history.contains("private"));
        assert!(history.starts_with("[선행 단계 a · claude] alpha"));
        assert!(history.contains("first\n[선행 단계 b · codex] beta"));
        assert!(history.ends_with("last"));
    }
}
