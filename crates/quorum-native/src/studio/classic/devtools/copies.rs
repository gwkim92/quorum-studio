//! What the user decides about a result that waits in its private copy: keep
//! it for later, throw it away, or bring it into the project as that is now.
//! None of it touches the work of another session.
use super::{Call, Result, Value, field, find, json, room, rows, save, save_room};
use crate::{
    isolation, refusal,
    studio::{Shared, admission::Obstacle, classic::workflow, kept},
    undo::Keeper,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) async fn act(c: &Call<'_>, project: PathBuf, store: PathBuf) -> Result<Value> {
    let run = decided(c)?;
    match c.action {
        "worktree-keep" => keep(c, &run),
        "worktree-discard" => {
            let work = Discard {
                app: c.entry.app.clone(),
                room: c.room.to_owned(),
                project,
                store,
                run,
            };
            // The client may disappear while the folder is cleared out.
            refusal::detached(work.run()).await
        }
        _ => bring_in(c, &project, &store, &run).await,
    }
}

/// The run that the user means, if nothing else is happening to it.
fn decided(c: &Call<'_>) -> Result<Value> {
    let s = c.entry.app.lock().map_err(|_| "STATE")?;
    let r = room(&s, c.room)?;
    if !s.edits || s.remote_room(r) {
        return Err("EDIT_DISABLED");
    }
    if s.fault {
        return Err("SAVE_FAILED");
    }
    if c.body["confirmed"] != true {
        return Err("CONFIRM_REQUIRED");
    }
    let run = kept::waiting(r, field(c.body, "runId", 64)?)?;
    // A result on the list can go while its session works on something else.
    if c.action != "worktree-discard" && s.active.contains_key(c.room) {
        return Err(s.busy(Obstacle::Own, c.room));
    }
    Ok(run.clone())
}

fn keep(c: &Call<'_>, run: &Value) -> Result<Value> {
    save(c, json!({"ok":true}), None, |r| {
        if r["nativeRun"]["id"] != run["id"] {
            return Err("STALE_RUN");
        }
        let run = r["nativeRun"].take();
        kept::set_aside(r, run, kept::ASKED)
    })
}

struct Discard {
    app: Shared,
    room: String,
    project: PathBuf,
    store: PathBuf,
    run: Value,
}

impl Discard {
    async fn run(self) -> Result<Value> {
        let id = field(&self.run, "id", 64)?;
        let mut leaving = None;
        save_room(&self.app, &self.room, json!({}), None, |r| {
            kept::waiting(r, id)?;
            leaving = Some(kept::leave(r, id)?);
            Ok(())
        })?;
        let label = match self.clear_out().await {
            Ok(label) => label,
            Err(reason) => {
                save_room(&self.app, &self.room, json!({}), None, |r| {
                    leaving.take().map_or(Ok(()), |l| l.undo(r, id))
                })?;
                return Err(reason);
            }
        };
        let text = match &label {
            Some(label) => format!(
                "작업 결과를 버렸습니다. 변경 내용은 앱 데이터 폴더의 {label}에 보관했습니다."
            ),
            None => "작업 결과를 버렸습니다. 작업 사본에 남은 변경 내용은 없었습니다.".to_owned(),
        };
        let out = json!({"ok":true,"recoveryCopy":label});
        save_room(&self.app, &self.room, out, Some(&text), |r| {
            kept::forget(r, id);
            kept::mark(r, &json!(id), "discarded");
            Ok(())
        })
    }

    /// Everything that exists only in the copies of this run is kept first.
    async fn clear_out(&self) -> Result<Option<String>> {
        let data = self.store.parent().ok_or("INVALID_STORE")?;
        let keeper = Keeper::new(&self.store);
        let folder = keeper.folder()?;
        let main = &self.run["worktree"];
        let done = match isolation::discard(&self.project, data, main, &folder, "result").await {
            // Somebody removed the folder. Only the record is left.
            Err("WORKTREE_MISSING") if !exists(main) => Ok(()),
            result => result,
        };
        if done.is_ok() {
            for (index, step) in rows(&self.run["steps"]).iter().enumerate() {
                let tree = &step["parallelTree"];
                if tree.is_object() && tree["removed"] != true {
                    // What stays is still in the list of the storage.
                    let name = format!("step-{}", index + 1);
                    let _ = isolation::discard(&self.project, data, tree, &folder, &name).await;
                }
            }
        }
        // Only an empty folder goes.
        let empty = fs::remove_dir(&folder).is_ok();
        keeper.expire();
        done.map(|()| (!empty).then(|| keeper.label()))
    }
}

fn exists(tree: &Value) -> bool {
    tree["path"]
        .as_str()
        .is_some_and(|path| Path::new(path).symlink_metadata().is_ok())
}

/// Bring the result into the project as it is now. The agents only have to
/// look at it again if the project changed since the review.
async fn bring_in(c: &Call<'_>, project: &Path, store: &Path, run: &Value) -> Result<Value> {
    if run["classic"] != true || !kept::finished(run) {
        return bring_back(c, run);
    }
    if run["computerUse"] == true {
        return Err("PERMISSION_REQUIRED");
    }
    let id = field(run, "id", 64)?;
    // Half-finished edits of another session say nothing yet. The run waits
    // until they are done.
    let edited = {
        let s = c.entry.app.lock().map_err(|_| "STATE")?;
        s.folders.editor(project).is_some()
    };
    if !edited {
        let data = store.parent().ok_or("INVALID_STORE")?;
        let mut info = isolation::preview(project, data, &run["worktree"]).await?;
        if !rows(&info["files"]).is_empty() {
            return Err(overlapping(c, id, info["files"].take())?);
        }
    }
    let mut s = c.entry.app.lock().map_err(|_| "STATE")?;
    let mut next = s.data.clone();
    let r = find(&mut next, c.room)?;
    if s.active.contains_key(c.room) {
        return Err(s.busy(Obstacle::Own, c.room));
    }
    if kept::waiting(r, id)? != run {
        return Err("STALE_RUN");
    }
    kept::take_up(r, id)?;
    if run["automationId"].is_string() {
        s.validate_scheduled_retry(r)?;
    }
    let mut n = r["nativeRun"].clone();
    workflow::retire_retries(r, &n["id"], None)?;
    n["continued"] = json!({"action":"merge_retry"});
    let started = workflow::relaunch(&mut s, &c.entry.app, next, c.room, n, &json!({}), None)?;
    Ok(json!({"ok":true,"runId":started["runId"]}))
}

/// Unfinished work has to be continued first. The session shows it again.
fn bring_back(c: &Call<'_>, run: &Value) -> Result<Value> {
    let out = json!({"ok":true,"runId":run["id"],"restored":true});
    let text = "보관한 작업을 다시 불러왔습니다. 남은 단계를 이어서 진행할 수 있습니다.";
    save(c, out, Some(text), |r| {
        if r["nativeRun"]["id"] == run["id"] {
            return Err("STALE_RUN");
        }
        kept::take_up(r, run["id"].as_str().ok_or("INVALID_STORE")?)
    })
}

/// Name the files that both sides changed, here and at the run itself.
fn overlapping(c: &Call<'_>, id: &str, files: Value) -> Result<&'static str> {
    const CONFLICT: &str = "WORKTREE_CONFLICT";
    let named: Vec<_> = rows(&files)
        .iter()
        .map(|f| json!({"path":f["path"],"kind":f["kind"],"label":f["label"]}))
        .collect();
    save(c, json!({}), None, |r| {
        let run = kept::run_mut(r, id).ok_or("STALE_RUN")?;
        let merging = |code: &str| code.starts_with("WORKTREE_");
        if run["error"].as_str().is_none_or(merging) {
            run["error"] = json!(CONFLICT);
            run["refused"] = refusal::record(CONFLICT, vec![("paths", json!(named))]);
        }
        Ok(())
    })?;
    refusal::with(CONFLICT, "files", files);
    Ok(refusal::files(CONFLICT, named))
}
