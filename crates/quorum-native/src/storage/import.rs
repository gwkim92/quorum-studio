//! Import is explicitly selected by the owner. JSON can describe a project
//! but cannot add a grant, choose a new folder, or resume an execution.
use super::*;
use crate::studio::classic::{rooms, workflow::shown_run};
use sha2::{Digest, Sha256};
use std::io::ErrorKind;

pub(crate) fn prepare_import(source: &Path, selections: &mut [Selection]) -> Result<()> {
    if selections.is_empty() {
        return Err("PROJECT_MISSING");
    }
    for entry in selections.iter() {
        match entry.data.symlink_metadata() {
            Ok(info)
                if info.is_dir()
                    && fs::read_dir(&entry.data)
                        .map_err(|_| "DATA_DIR")?
                        .next()
                        .is_none() => {}
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            _ => return Err("NOT_EMPTY"),
        }
    }
    // register_host parses and partitions the source before opening any writers.
    for entry in selections {
        entry.import = Some(source.to_owned());
    }
    Ok(())
}

pub(super) fn split(source: &Path, selections: &[Selection]) -> Result<HashMap<PathBuf, Value>> {
    let mut data = crate::load(source)?;
    let mut groups = HashMap::new();
    let general = selections
        .iter()
        .find(|s| !s.edits && s.root.file_name().is_some_and(|name| name == "general"));
    let mut owners = HashMap::new();
    for s in selections {
        if s.import.as_deref() != Some(source) {
            return Err("INVALID_INPUT");
        }
        let key = s.root.to_str().ok_or("PROJECT")?;
        let mut row = json!({"version":1,"rooms":[]});
        if let Some(value) = data["projects"].get(key) {
            row["projects"] = json!({(key):value});
        }
        for k in ["nextId", "recoveredAt", "recoveredBackupAt"] {
            if let Some(v) = data.get(k) {
                row[k] = v.clone();
            }
        }
        groups.insert(s.root.clone(), row);
    }
    // No canonicalization of paths from an untrusted file. They must already
    // match an approved canonical workspace byte-for-byte.
    let project = data["nativeProject"].as_str().map(str::to_owned);
    for room in data["rooms"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .drain(..)
    {
        let workspace = match room.get("workspace") {
            Some(Value::String(path)) => path.as_str(),
            None | Some(Value::Null) => project.as_deref().unwrap_or(""),
            _ => return Err("WRONG_PROJECT"),
        };
        let selection = if workspace.is_empty() {
            general
        } else {
            selections
                .iter()
                .find(|s| s.root.to_str() == Some(workspace))
        }
        .ok_or("WRONG_PROJECT")?;
        owners.insert(
            room["id"].as_str().ok_or("INVALID_STORE")?.to_owned(),
            &selection.root,
        );
        groups.get_mut(&selection.root).ok_or("WRONG_PROJECT")?["rooms"]
            .as_array_mut()
            .ok_or("INVALID_STORE")?
            .push(room);
    }
    if let Some(threads) = data.get_mut("sessionThreads") {
        for thread in threads.as_array_mut().ok_or("INVALID_STORE")?.drain(..) {
            let parties = thread["parties"]
                .as_array()
                .filter(|a| a.len() == 2 && a[0] != a[1])
                .ok_or("INVALID_STORE")?;
            let owner = |party: &Value| {
                owners
                    .get(party.as_str().ok_or("INVALID_STORE")?)
                    .copied()
                    .ok_or("WRONG_PROJECT")
            };
            let root = owner(&parties[0])?;
            if root != owner(&parties[1])?
                || thread["workspace"]
                    .as_str()
                    .is_some_and(|p| Some(p) != root.to_str())
            {
                return Err("WRONG_PROJECT");
            }
            let group = groups.get_mut(root).ok_or("WRONG_PROJECT")?;
            if group["sessionThreads"].is_null() {
                group["sessionThreads"] = json!([]);
            }
            group["sessionThreads"]
                .as_array_mut()
                .ok_or("INVALID_STORE")?
                .push(thread);
        }
    }
    // Preflight every interrupted run before the first project is published.
    for data in groups.values_mut() {
        for room in data["rooms"].as_array_mut().ok_or("INVALID_STORE")? {
            import_room(room)?;
        }
        quorum_store::validate_data(data).map_err(|_| "INVALID_STORE")?;
    }
    Ok(groups)
}

// An imported native session can identify a local transcript to show in
// the picker. It cannot itself become a reusable session or carry grants.
fn session_hints(owner: &mut Value, provider: &str, saved: &Value, workspace: &str, task: bool) {
    let others = saved["byProfile"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .take(32);
    for item in std::iter::once(saved).chain(others) {
        let Some(id) = item["id"]
            .as_str()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        else {
            continue;
        };
        let Some(profile) = item["profile"].as_str() else {
            continue;
        };
        if workspace.is_empty() || item["workspace"] != workspace {
            continue;
        }
        let dest = if profile == crate::profiles::DEFAULT {
            if task {
                &mut owner["session"]
            } else {
                if !owner["sessions"].is_object() {
                    owner["sessions"] = json!({});
                }
                &mut owner["sessions"][provider]
            }
        } else {
            if uuid::Uuid::parse_str(profile).is_err() {
                continue;
            }
            if !owner["accountSessions"].is_object() {
                owner["accountSessions"] = json!({});
            }
            if task {
                &mut owner["accountSessions"][profile]
            } else {
                if !owner["accountSessions"][provider].is_object() {
                    owner["accountSessions"][provider] = json!({});
                }
                &mut owner["accountSessions"][provider][profile]
            }
        };
        *dest = json!(id);
    }
}

fn detach_sessions(room: &mut Value) -> Result<()> {
    let workspace = room["workspace"].as_str().unwrap_or("").to_owned();
    let saved = room
        .as_object_mut()
        .ok_or("INVALID_STORE")?
        .shift_remove("nativeSessions")
        .unwrap_or_default();
    for provider in ["claude", "codex"] {
        session_hints(room, provider, &saved[provider], &workspace, false);
    }
    for task in room["tasks"].as_array_mut().into_iter().flatten() {
        let saved = task
            .as_object_mut()
            .ok_or("INVALID_STORE")?
            .shift_remove("nativeSession")
            .unwrap_or_default();
        if let Some(provider) = ["claude", "codex"]
            .into_iter()
            .find(|p| task["agent"] == *p)
        {
            session_hints(task, provider, &saved, &workspace, true);
        }
    }
    Ok(())
}

pub(crate) fn import_room(room: &mut Value) -> Result<()> {
    detach_sessions(room)?;
    if matches!(room["run"]["status"].as_str(), Some("running" | "stopping")) {
        let mut data = json!({"rooms":[]});
        data["rooms"] = Value::Array(vec![room.take()]);
        records::recover(&mut data, &now())?;
        *room = data["rooms"][0].take();
    }
    archive_run(room)
}

// Keep historical records visible, without importing active native grants or
// what only the former host knew about the run.
fn archive_run(room: &mut Value) -> Result<()> {
    if !room["nativeRun"]["id"].is_string() {
        return Ok(());
    }
    let run = &mut room["nativeRun"];
    if matches!(run["status"].as_str(), Some("running" | "stopping")) {
        run["status"] = json!("stopped");
        run["endedAt"] = json!(now());
    }
    let last = rooms::run(room);
    if room["history"].is_null() {
        room["history"] = json!([]);
    }
    let history = room["history"].as_array_mut().ok_or("INVALID_STORE")?;
    match history.iter_mut().find(|run| run["id"] == last["id"]) {
        Some(known) => *known = last,
        None => history.push(last),
    }
    Ok(())
}

/// A session in a file for the user. Nobody can go on with a run from there,
/// so the latest one is a part of the history, as after an import.
pub(crate) fn share_room(room: &mut Value) -> Result<()> {
    archive_run(room)?;
    let fields = room.as_object_mut().ok_or("INVALID_STORE")?;
    for run in ["nativeRun", "nativeOpenRun", "nativeKeptRuns", "savedTrees"] {
        fields.shift_remove(run);
    }
    let earlier = fields.get_mut("previousSessions");
    for place in earlier.and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(run) = place.get_mut("nativeRun") {
            *run = shown_run(run);
        }
    }
    Ok(())
}

/// A complete backup of the host, as the user gets it.
pub(crate) fn share(text: &str) -> Result<String> {
    let mut backup = quorum_store::validate_backup(text).map_err(|_| "INVALID_BACKUP")?;
    let data = backup["data"].as_object_mut().ok_or("INVALID_BACKUP")?;
    data.shift_remove("nativeCopies");
    let rooms = backup["data"]["rooms"].as_array_mut();
    for room in rooms.ok_or("INVALID_BACKUP")? {
        share_room(room)?;
    }
    let data = quorum_store::stringify(&backup["data"]);
    backup["sha256"] = json!(format!("{:x}", Sha256::digest(data)));
    Ok(quorum_store::stringify(&backup))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_sessions_can_only_suggest_local_transcripts() {
        let id = uuid::Uuid::new_v4().to_string();
        let profile = uuid::Uuid::new_v4().to_string();
        let mut room = json!({"workspace":"/project","nativeSessions":{
            "codex":{"id":id,"workspace":"/project","profile":"default","write":true,"fullAccess":true},
            "claude":{"id":id,"workspace":"/other","profile":"default"}},
            "tasks":[{"id":"a","agent":"claude","nativeSession":{"id":id,"profile":profile,"workspace":"/project","allowTestShell":true}}]});
        import_room(&mut room).unwrap();
        let first = room.clone();
        import_room(&mut room).unwrap();
        assert_eq!(first, room);
        assert_eq!(room["sessions"]["codex"], id);
        assert!(room["sessions"]["claude"].is_null());
        assert_eq!(room["tasks"][0]["accountSessions"][&profile], id);
        assert!(room["nativeSessions"].is_null());
        assert!(room["tasks"][0]["nativeSession"].is_null());
        assert!(!room.to_string().contains("fullAccess"));
    }
}
