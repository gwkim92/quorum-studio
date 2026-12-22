//! One locked native store per project. The project path and maximum
//! permissions come only from startup arguments, never from an imported room.
mod automation;
pub(crate) mod classic;
#[cfg(test)]
mod cleanup_tests;
mod dispatch;
mod listing;
pub(crate) mod local;
mod moved;
mod preferences;
mod routing;
use crate::{
    Result, agent, coordinator, media, projects::folder, undo, web::local_messages as messages,
};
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
}
impl Live {
    fn new(stop: watch::Sender<bool>) -> Self {
        Self {
            stop,
            streams: Default::default(),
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
    active: HashMap<String, Live>,
    review_caches: HashMap<String, classic::workflow::ReviewCache>,
    project_watches: HashMap<String, classic::preflight::Watch>,
    shared_rooms: Vec<String>,
    revision: u64,
    pub(crate) updates: Arc<crate::projects::Updates>,
    fault: bool,
    last_saved: Option<std::time::SystemTime>,
    recovery: Arc<tokio::sync::Semaphore>,
    checkout: Arc<tokio::sync::RwLock<()>>,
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
    if r["nativeRun"]["status"] == "running" && !dispatch::recover_cleanup(r, project, file)? {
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
        classic::workflow::restore_pending_worktree(r)?;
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
                let obj = r.as_object_mut().ok_or("INVALID_STORE")?;
                obj.retain(|key, _| !key.starts_with("nativeClassic"));
                if let Some(tasks) = obj.get_mut("tasks").and_then(Value::as_array_mut) {
                    for task in tasks {
                        if let Some(task) = task.as_object_mut() {
                            task.shift_remove("nativeSession");
                        }
                    }
                }
                for key in [
                    "nativeSessions",
                    "nativeRun",
                    "nativeCheckpoints",
                    "savedTrees",
                    "nativeAutomations",
                    "nativeScheduleScope",
                    "nativeSamples",
                    "nativeSmartRouting",
                ] {
                    obj.shift_remove(key);
                }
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
        Ok(Arc::new(Mutex::new(Self {
            storage,
            tool_access: Default::default(),
            terminal: Default::default(),
            lock: Some(lock),
            file,
            project,
            folder,
            edits,
            data,
            transcripts: Default::default(),
            active: HashMap::new(),
            review_caches: HashMap::new(),
            project_watches: HashMap::new(),
            shared_rooms: Vec::new(),
            revision: 1,
            updates: Default::default(),
            fault,
            last_saved,
            recovery: Arc::new(tokio::sync::Semaphore::new(1)),
            checkout: Default::default(),
        })))
    }

    // A previous failure may have happened before the rename or while
    // syncing the directory. A fresh user request can retry the last
    // committed state, but must not replace a different on-disk snapshot.
    fn retry_persistence(&mut self) -> Result<()> {
        if !self.fault {
            return Ok(());
        }
        if !self.idle() {
            return Err("BUSY");
        }
        self.commit(self.data.clone()).map_err(|_| "SAVE_FAILED")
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

    // Only the requested row is mutable in a room draft. Callers hold the
    // Studio lock from draft to commit, so no sibling state can be lost.
    fn commit_room(&mut self, id: &str, draft: Value) -> Result<()> {
        if draft["id"] != id {
            return Err("INVALID_STORE");
        }
        if self.fault || classic::media::needs_settlement(&self.data, &draft) {
            // Recovery and mail delivery are cross-room transactions.
            let mut next = self.data.clone();
            *find(&mut next, id)? = draft;
            return self.commit(next);
        }
        let position = self.data["rooms"]
            .as_array()
            .ok_or("INVALID_STORE")?
            .iter()
            .position(|r| r["id"] == id)
            .ok_or("ROOM_NOT_FOUND")?;
        let previous = std::mem::replace(&mut self.data["rooms"][position], draft);
        if let Err(e) = self.save_current() {
            self.data["rooms"][position] = previous;
            return Err(e);
        }
        self.transcripts.remove(id);
        Ok(())
    }

    fn commit(&mut self, mut next: Value) -> Result<()> {
        if self.fault {
            self.storage.verify_retry(&self.data)?;
            // Cancellation may have completed while there was no room to
            // persist its terminal state. Do not resurrect a stopped job.
            for room in next["rooms"].as_array_mut().ok_or("INVALID_STORE")? {
                if room["nativeRun"]["status"] != "running" {
                    continue;
                }
                let id = room["id"].as_str().ok_or("INVALID_STORE")?;
                if !self.active.contains_key(id)
                    && self.data["rooms"]
                        .as_array()
                        .ok_or("INVALID_STORE")?
                        .iter()
                        .any(|old| {
                            old["id"] == id
                                && old["nativeRun"]["status"] == "running"
                                && old["nativeRun"]["id"] == room["nativeRun"]["id"]
                        })
                {
                    settle_interrupted(room, "SAVE_FAILED", &self.project, &self.file)?;
                }
            }
        }
        classic::media::settle(&mut next);
        let previous = std::mem::replace(&mut self.data, next);
        if let Err(e) = self.save_current() {
            self.data = previous;
            return Err(e);
        }
        self.transcripts = Default::default();
        Ok(())
    }

    // The candidate is installed only under the exclusive Studio lock.
    // Restore the previous value before releasing that lock on failure.
    fn save_current(&mut self) -> Result<()> {
        // Keep the project lock and the original durability order. Let the
        // installed host schedule unrelated requests during fsync and SQLite.
        if self.lock.is_none() {
            return Err("PROJECT_MISSING");
        }
        let result = blocking(|| {
            self.storage.persist(&self.data)?;
            Ok(fs::symlink_metadata(&self.file)
                .and_then(|f| f.modified())
                .ok()
                .or_else(|| Some(std::time::SystemTime::now())))
        });
        let saved_at = match result {
            Ok(saved_at) => saved_at,
            Err(e) => {
                self.storage.failed(e);
                self.fault = true;
                for live in self.active.values() {
                    let _ = live.stop.send(true);
                }
                self.changed();
                return Err(e);
            }
        };
        self.fault = false;
        self.last_saved = saved_at;
        self.changed();
        Ok(())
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
                let mut run=r["nativeRun"].clone();
                if let Some(progress)=classic::workflow::metrics::project(&run) {
                    run["reviewProgress"]=progress;
                }
                let mut row=json!({"id":r["id"],"name":r["name"],"coordinator":preference(r),
                    "createdAt":r["createdAt"].as_str(),"updatedAt":r["updatedAt"].as_str(),"messages":messages(r),"tasks":tasks,
              "routing":routing::summary(r),"automationRemote":self.remote_room(r),"automations":r["nativeAutomations"].as_array(),"savedTrees":r["savedTrees"].as_array(),"checkpoints":r["nativeCheckpoints"].as_array(),"partial":live.map(Live::combined)});
                row["run"]=run;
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
        self.active.is_empty() && self.recovery.available_permits() > 0
    }
    // A CLI can be interrupted. Publishing Git refs or changing the checkout
    // must finish before the runtime drops its outstanding futures.
    pub fn changing_checkout(&self) -> bool {
        self.recovery.available_permits() == 0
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
            if !s.active.is_empty() {
                return Err("BUSY");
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
        let mut plan = undo::plan(&path, std::slice::from_ref(record), redo).await?;
        plan.retain(|entry| entry.cells == [(0, file)]);
        if plan.is_empty() {
            return Err("UNDO_CONFLICT");
        }
        let keeper = Arc::new(undo::Keeper::new(&path));
        let done = undo::apply(&target, plan, Some(keeper)).await?;
        record["changes"][file]["undone"] = json!(!redo);
        let batch = record["batch"].clone();
        let step = record["index"].as_u64().unwrap_or_default();
        let run = &mut room["nativeRun"];
        if !batch.is_null() && batch == run["batch"] {
            let cell = (format!("{checkpoint}/{file}"), step);
            classic::devtools::settle(run, &[cell], redo, true)?;
        }
        let saved = shared.lock().map_err(|_| "STATE")?.commit(next);
        if saved.is_err() {
            undo::apply(&target, done, None)
                .await
                .map_err(|_| "UNDO_PARTIAL")?;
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
        if s.recovery.available_permits() == 0 {
            return Err("BUSY");
        }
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
            return Ok(json!({"ok":true}));
        }
        if s.active.contains_key(id) {
            return Err("BUSY");
        }
        if action == "keep" {
            let run = &r["nativeRun"];
            if !s.edits
                || body["confirmed"] != true
                || run["id"] != body["runId"]
                || !run["worktree"].is_object()
                || run["status"] == "done"
            {
                return Err("STALE_RUN");
            }
            let record =
                json!({"path":run["worktree"]["path"],"base":run["worktree"]["base"],"at":now()});
            if r["savedTrees"].is_null() {
                r["savedTrees"] = json!([]);
            }
            r["savedTrees"]
                .as_array_mut()
                .ok_or("INVALID_STORE")?
                .push(record);
            r.as_object_mut()
                .ok_or("INVALID_STORE")?
                .shift_remove("nativeRun");
            s.commit(next)?;
            return Ok(json!({"ok":true}));
        }
        if action == "message"
            && r["nativeRun"]["worktree"].is_object()
            && r["nativeRun"]["status"] != "done"
        {
            return Err("WORKTREE_PENDING");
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
        s.admit(id, write, isolated, mcp)?;
        let run_id = uuid();
        match action {
            "message" => {
                if r["nativeRun"]["classic"] == true {
                    classic::workflow::archive(r)?;
                }
                if r["nativeRun"]["merge"]["retained"] == true {
                    let entry = json!({"at":now(),"base":r["nativeRun"]["worktree"]["base"],"path":r["nativeRun"]["worktree"]["path"]});
                    if r["savedTrees"].is_null() {
                        r["savedTrees"] = json!([]);
                    }
                    r["savedTrees"]
                        .as_array_mut()
                        .ok_or("INVALID_STORE")?
                        .push(entry);
                }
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
                r["nativeRun"] = json!({"batch":uuid(),"steps":plan,"isolated":isolated,"automatic":automatic,"discover":discover,"pool":pool,"profiles":profiles,"remote":device.is_some(),"text":text,"requiresEdit":write,"attachments":attachments,
                    "routeByHistory":discover && r["nativeSmartRouting"] != false});
                if let Origin::Schedule(job) = origin {
                    r["nativeRun"]["automationId"] = json!(job);
                    automation::configure_run(r, job)?;
                }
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
        run["id"] = json!(run_id);
        run["error"] = Value::Null;
        automation::sync_status(r);
        s.launch(shared, next, id)?;
        Ok(json!({"runId":run_id}))
    }
    fn admit(&self, id: &str, write: bool, isolated: bool, mcp: Option<&str>) -> Result<()> {
        let s = self;
        if s.active.contains_key(id) || s.recovery.available_permits() == 0 {
            return Err("BUSY");
        }
        if s.active.len() >= 4 {
            return Err("BUSY");
        }
        if write && !s.edits {
            return Err("EDIT_DISABLED");
        }
        if (write && !isolated && !s.active.is_empty())
            || !isolated
                && s.data["rooms"].as_array().unwrap().iter().any(|row| {
                    let run = &row["nativeRun"];
                    run["status"] == "running" && run["write"] == true && run["isolated"] != true
                })
        {
            return Err("BUSY");
        }
        if let Some(name) = mcp {
            if !write {
                return Err("EDIT_DISABLED");
            }
            self.resolve_mcp(id, name, &self.project)?;
        }
        Ok(())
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
        let text = m["text"].as_str().unwrap_or_default();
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
