//! The private copies of a run. Paths in imported records are untrusted: only
//! a copy that native execution created is eligible for a project write.
use super::{Call, Result, Value, field, json, rollback::named_paths, room, rows, save};
use crate::{
    isolation, refusal,
    studio::{classic::workflow, dispatch::copies, kept},
};
use std::path::{Path, PathBuf};

fn current(c: &Call<'_>) -> Result<Value> {
    let s = c.entry.app.lock().map_err(|_| "STATE")?;
    Ok(room(&s, c.room)?["nativeRun"].clone())
}
/// The run that works in this copy. It can be one that was set aside.
fn owner(c: &Call<'_>, requested: &str) -> Result<Value> {
    let s = c.entry.app.lock().map_err(|_| "STATE")?;
    let r = room(&s, c.room)?;
    let found = kept::runs(r).find(|run| run["worktree"]["path"] == requested);
    Ok(found.unwrap_or(&r["nativeRun"]).clone())
}
fn tree<'a>(run: &'a Value, requested: &str) -> Result<&'a Value> {
    let tree = &run["worktree"];
    if requested.is_empty()
        || tree["path"] != requested
        || run["isolated"] != true
        || !run["batch"].is_string()
        || tree["id"] != run["batch"]
        || run["merge"]["retained"] == false
    {
        return Err("WORKTREE_GRANT");
    }
    Ok(tree)
}
pub(super) async fn target(
    c: &Call<'_>,
    project: &Path,
    store: &Path,
    requested: &str,
) -> Result<PathBuf> {
    if requested.is_empty() || Some(requested) == project.to_str() {
        return Ok(project.to_owned());
    }
    if let Some((path, _)) = private_copy(c, project, store, requested).await? {
        return Ok(path);
    }
    if !local_copies(c)? {
        return Err("WORKTREE_GRANT");
    }
    isolation::registered(project, store.parent().ok_or("INVALID_STORE")?, requested).await
}

/// The folder and the start of a copy that belongs to the present run.
pub(super) async fn private_copy(
    c: &Call<'_>,
    project: &Path,
    store: &Path,
    requested: &str,
) -> Result<Option<(PathBuf, String)>> {
    let run = owner(c, requested)?;
    let parallel = || {
        rows(&run["steps"])
            .iter()
            .map(|step| &step["parallelTree"])
            .find(|t| {
                t["parent"].is_string()
                    && t["parent"] == run["batch"]
                    && t["path"] == requested
                    && t["removed"] != true
            })
    };
    let Some(record) = tree(&run, requested).ok().or_else(parallel) else {
        return Ok(None);
    };
    let data = store.parent().ok_or("INVALID_STORE")?;
    let path = isolation::resume(project, data, record).await?;
    let base = record["base"].as_str().ok_or("WORKTREE_MISSING")?;
    Ok(Some((path, base.to_owned())))
}

pub(super) fn local_copies(c: &Call<'_>) -> Result<bool> {
    let s = c.entry.app.lock().map_err(|_| "STATE")?;
    Ok(s.edits && !s.remote_room(room(&s, c.room)?))
}

// Preview and manual publication must agree. A completed peer review cannot
// release a retained tree while another step or required check is unfinished.
fn reviewed_tree(run: &Value) -> bool {
    let steps = rows(&run["steps"]);
    run["worktree"]["reviewTree"].is_string()
        && steps.last().is_some_and(|step| step["role"] == "review")
        && steps.iter().all(|step| step["status"] == "done")
        && workflow::requirements::complete(run)
}

/// `turn` is held while files of the project change.
pub(super) async fn worktree(
    c: &Call<'_>,
    project: &Path,
    store: &Path,
    turn: impl Clone + Send + 'static,
) -> Result<Value> {
    let (requested, run) = if c.method == "GET" {
        let path = c.param("worktree");
        let run = owner(c, &path)?;
        (path, run)
    } else {
        (field(c.body, "worktree", 4096)?.to_owned(), current(c)?)
    };
    let data = store.parent().ok_or("INVALID_STORE")?;
    // The files that the user agreed to have in the commit.
    let files = match &c.body["commitFiles"] {
        Value::Array(none) if none.is_empty() => Value::Null,
        files => json!(named_paths(files)?),
    };
    let Ok(record) = tree(&run, &requested) else {
        if !local_copies(c)? || c.action == "worktree-remove" {
            return Err("WORKTREE_GRANT");
        }
        let path = isolation::registered(project, data, &requested).await?;
        let publish = c.method == "POST";
        let result = if publish {
            let (project, data) = (project.to_owned(), data.to_owned());
            let work = async move {
                let _turn = turn;
                isolation::sibling_merge(&project, &data, &path, Some(&files)).await
            };
            refusal::detached(work).await?
        } else {
            isolation::sibling_merge(project, data, &path, None).await?
        };
        if publish {
            // The checkout existed before this request and belongs to its owner.
            return save(c, result, None, |_| Ok(()));
        }
        return Ok(result);
    };
    isolation::resume(project, data, record).await?;
    let reviewed = reviewed_tree(&run);
    let merged = run["merge"]["head"].is_string();
    let branch = record["branch"].as_str().unwrap_or("프로젝트");
    let id = field(record, "id", 64)?;
    let label = format!("detached {id}");
    if c.method == "GET" {
        let mut info = isolation::preview(project, data, record).await?;
        if !reviewed || merged || run["status"] == "running" {
            info["canMerge"] = json!(false);
        }
        if merged {
            info["aheadCount"] = json!(0);
        }
        return Ok(info);
    }
    if !reviewed {
        return Err("REVIEW_BLOCKED");
    }
    let remove = c.action == "worktree-remove";
    if remove && !merged {
        return Err("WORKTREE_UNMERGED");
    }
    if !remove && merged {
        return Err("STALE_RUN");
    }
    let cleanup = c
        .body
        .get("cleanup")
        .map_or(Some(true), Value::as_bool)
        .ok_or("INVALID_INPUT")?;
    let mut out = json!({"branch":label,"into":branch});
    if !remove {
        let mut run = run.clone();
        run["worktree"]["commitFiles"] = files;
        let app = &c.entry.app;
        let result = copies::publish(app, c.room, project, data, &run, turn, |r| {
            r["nativeRun"]["status"] = json!("done");
            r["nativeRun"]["stage"] = json!("done");
            r["nativeRun"]["error"] = Value::Null;
            workflow::sync(r)
        })
        .await?;
        out["aheadCount"] = json!(usize::from(result["changed"] == true));
        out["head"] = result["head"].clone();
        let text = format!("작업 사본 {id}을 {branch}에 반영했습니다.");
        out = save(c, out, Some(&text), |_| Ok(()))?;
        out["cleaned"] = json!(false);
        if !cleanup {
            return Ok(out);
        }
    }
    match isolation::cleanup(project, data, record).await {
        Err(e) if remove => Err(e),
        Err(e) => {
            let app = c.entry.app.clone();
            tokio::spawn(async move { kept::tidy(&app).await });
            out["cleanupError"] = json!(e);
            Ok(out)
        }
        Ok(()) => {
            out["cleaned"] = json!(true);
            if remove {
                out["removed"] = json!(true);
            }
            save(c, out, None, |r| {
                kept::release(r, std::slice::from_ref(record));
                Ok(())
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_merge_needs_all_steps_and_declared_checks_even_with_a_sealed_tree() {
        let mut run = json!({"worktree":{"reviewTree":"seal"},"steps":[
            {"stepId":"edit","role":"work","write":true,"status":"done"},
            {"stepId":"peer","role":"review","status":"done"},
            {"stepId":"final","role":"review","status":"done"}
        ]});
        assert!(reviewed_tree(&run)); // Completed before requirement tracking.
        for status in ["waiting", "running", "stopped", "failed"] {
            run["steps"][1]["status"] = json!(status);
            assert!(!reviewed_tree(&run), "{status}");
        }
        run["steps"][1]["status"] = json!("done");
        run["requirements"] = json!([{"id":"R1","stepIds":["edit"],"browser":false}]);
        assert!(!reviewed_tree(&run));
        run["steps"][2]["requirementIds"] = json!(["R1"]);
        run["steps"][2]["requirementChecks"] = json!([{"id":"R1","status":"passed"}]);
        assert!(!reviewed_tree(&run));
        run["steps"][2]["reviewAccepted"] = json!(true);
        assert!(reviewed_tree(&run));
        run["steps"][2]["requirementChecks"][0]["status"] = json!("not_run");
        assert!(!reviewed_tree(&run));
    }

    #[test]
    fn imported_worktree_path_never_grants_access() {
        let mut run = json!({"batch":"id","worktree":{"id":"id","path":"/other"}});
        assert!(tree(&run, "/other").is_err());
        run["isolated"] = json!(true);
        assert!(tree(&run, "/different").is_err());
        run["merge"] = json!({"retained":false});
        assert!(tree(&run, "/other").is_err());
    }
}
