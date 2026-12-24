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
    if !s.edits {
        return Err("EDIT_DISABLED");
    }
    if s.remote_room(r) {
        return Err("ROOM_SHARED");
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

/// The user gives up the result of a run.
pub(in crate::studio::classic) struct Discard {
    pub(in crate::studio::classic) app: Shared,
    pub(in crate::studio::classic) room: String,
    pub(in crate::studio::classic) project: PathBuf,
    pub(in crate::studio::classic) store: PathBuf,
    pub(in crate::studio::classic) run: Value,
}

impl Discard {
    pub(in crate::studio::classic) async fn run(self) -> Result<Value> {
        let id = field(&self.run, "id", 64)?;
        let mut leaving = None;
        save_room(&self.app, &self.room, json!({}), None, |r| {
            kept::waiting(r, id)?;
            leaving = Some(kept::leave(r, id)?);
            Ok(())
        })?;
        let trees: Vec<_> = kept::trees(&self.run).cloned().collect();
        let cleared = match clear_out(&self.project, &self.store, &trees).await {
            Ok(cleared) => cleared,
            Err(reason) => {
                save_room(&self.app, &self.room, json!({}), None, |r| {
                    leaving.take().map_or(Ok(()), |l| l.undo(r, id))
                })?;
                return Err(reason);
            }
        };
        let text = match &cleared.kept {
            Some((label, _)) => format!(
                "작업 결과를 버렸습니다. 변경 내용은 앱 데이터 폴더의 {label}에 보관했습니다."
            ),
            None => "작업 결과를 버렸습니다. 작업 사본에 남은 변경 내용은 없었습니다.".to_owned(),
        };
        save_room(&self.app, &self.room, cleared.answer(), Some(&text), |r| {
            kept::forget(r, id);
            kept::mark(r, &json!(id), "discarded");
            kept::release(r, &cleared.gone);
            Ok(())
        })
    }
}

/// What is left of private copies that were removed.
pub(in crate::studio::classic) struct Cleared {
    pub(in crate::studio::classic) gone: Vec<Value>,
    /// The place of what existed only there, and its size.
    kept: Option<(String, u64)>,
}

impl Cleared {
    pub(in crate::studio::classic) fn answer(&self) -> Value {
        let kept = self.kept.as_ref();
        json!({"ok":true,"recoveryCopy":kept.map(|(label, _)| label),
            "recoveryBytes":kept.map(|(_, bytes)| bytes)})
    }
}

/// Remove the folders of one result. Everything that exists only in them is
/// kept first. The first folder holds the result itself: if it has to stay,
/// so do the others.
pub(in crate::studio::classic) async fn clear_out(
    project: &Path,
    store: &Path,
    trees: &[Value],
) -> Result<Cleared> {
    let data = store.parent().ok_or("INVALID_STORE")?;
    let keeper = Keeper::new(store);
    let folder = keeper.folder()?;
    let mut gone = Vec::new();
    let mut failed = None;
    for (index, tree) in trees.iter().enumerate() {
        let name = match index {
            0 => "result".to_owned(),
            part => format!("part-{part}"),
        };
        match isolation::discard(project, data, tree, &folder, &name).await {
            // Somebody removed the folder. Only the records are left.
            Err("WORKTREE_MISSING") if !exists(tree) => {
                let _ = isolation::forget(project, data, tree).await;
                gone.push(tree.clone());
            }
            Ok(()) => gone.push(tree.clone()),
            Err(reason) if index == 0 => {
                failed = Some(reason);
                break;
            }
            // It is still in the list of the storage.
            Err(_) => {}
        }
    }
    // Only an empty folder goes.
    let empty = fs::remove_dir(&folder).is_ok();
    keeper.expire();
    match failed {
        Some(reason) => Err(reason),
        None => Ok(Cleared {
            gone,
            kept: (!empty).then(|| (keeper.label(), keeper.bytes())),
        }),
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
    let text = "보관한 작업을 다시 불러왔습니다. 남은 작업을 이어서 진행할 수 있습니다.";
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
