//! Local developer tools for an existing room. Never take a checkout or a
//! storage directory from the HTTP payload or an imported room's workspace.
#[cfg(test)]
mod agent_checks;
mod ci;
mod code;
mod diagnostics;
mod git;
mod github_merge;
mod github_read;
pub(crate) use github_merge::{
    Topic, inspect_merge, inspect_status as inspect_merge_status, merge_topic,
};
pub(crate) use github_read::{fetch_branch, repository_status};
pub(crate) use github_read::{valid_branch, valid_oid};
pub(crate) use publish::{publish_topic, push_topic};

pub(crate) async fn github_origin(project: &std::path::Path) -> Result<String> {
    check_verification_repo(project).await?;
    let (read, write) = tokio::try_join!(
        git::git(project, &["remote", "get-url", "--all", "origin"]),
        git::git(project, &["remote", "get-url", "--push", "--all", "origin"]),
    )?;
    let repo = publish::github_repo(&read).ok_or("GH_REMOTE")?;
    if publish::github_repo(&write) != Some(repo) {
        return Err("GH_REMOTE");
    }
    github_read::validate_repo(repo)?;
    Ok(repo.to_owned())
}

mod publish;
mod recovery;
mod revision;
mod script;
mod typecheck;

use super::{Call, rooms};
use crate::{
    Result,
    studio::{Studio, field, find, message, now},
};
pub(crate) use ci::{GhRead, ci};
pub(crate) use git::fingerprint;
pub(crate) use recovery::filter_checkpoints;
use serde_json::{Value, json};

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn room<'a>(s: &'a Studio, id: &str) -> Result<&'a Value> {
    rows(&s.data["rooms"])
        .iter()
        .find(|r| r["id"] == id)
        .ok_or("ROOM_NOT_FOUND")
}

pub(crate) fn terminal_account(s: &Studio, id: &str) -> Result<Option<String>> {
    let r = room(s, id)?;
    match &r["ghAccount"] {
        Value::Null => Ok(None),
        Value::String(login) if login.is_empty() => Ok(None),
        Value::String(login)
            if !s.remote_room(r)
                && r["workspace"].as_str() == s.project.to_str()
                && r["demo"] != true
                && crate::accounts::valid_gh(login) =>
        {
            Ok(Some(login.clone()))
        }
        _ => Err("GH_ACCOUNT"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandScope {
    Full,
    HostRetry,
    Confirm,
    ChecksOnly,
    ReadOnlyVerify,
}

// The stdio relay is scoped to the live local write step. A receiver closes
// when its Live record is removed, including failed and interrupted runs.
pub(crate) fn step_cwd_matches(
    s: &Studio,
    run: &Value,
    index: usize,
    cwd: &std::path::Path,
) -> bool {
    if run["isolated"] != true {
        return s.project == cwd;
    }
    let step = &run["steps"][index];
    let expected = step["parallelTree"]["path"]
        .as_str()
        .filter(|_| step["parallelTree"]["integrated"] != true)
        .or_else(|| run["worktree"]["path"].as_str());
    let Some(expected) = expected else {
        return false;
    };
    cwd.is_absolute()
        && !cwd
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && s.file
            .parent()
            .is_some_and(|data| cwd.starts_with(data.join("worktrees")))
        && cwd.to_str() == Some(expected)
}

/// The room and the step of a turn that is going on in this folder. It says
/// nothing about what the step may do.
pub(in crate::studio) fn live_step<'a>(
    s: &'a Studio,
    id: &str,
    index: usize,
    root: &std::path::Path,
) -> Result<(&'a Value, &'a Value, &'a crate::studio::Live)> {
    let r = room(s, id)?;
    let run = &r["nativeRun"];
    let step = &run["steps"][index];
    let live = s.active.get(id).ok_or("STALE_RUN")?;
    if !s.edits
        || s.fault
        || s.changing_checkout()
        || s.remote_room(r)
        || !step_cwd_matches(s, run, index, root)
        || run["status"] != "running"
        || step["status"] != "running"
        || *live.stop.borrow()
        || run["stopping"] == true
        || run["remote"] == true
        || run["automationId"].is_string()
        || !run["selectedWorktree"].is_null()
    {
        return Err("PERMISSION_REQUIRED");
    }
    Ok((r, step, live))
}

pub(crate) fn agent_grant(
    s: &Studio,
    id: &str,
    index: usize,
    root: &std::path::Path,
) -> Result<(CommandScope, tokio::sync::watch::Receiver<bool>)> {
    let (r, step, live) = live_step(s, id, index, root)?;
    if step["role"] == "review"
        && step["write"] == false
        && super::workflow::review_shell_access(r, step, &s.project)
    {
        return Ok((CommandScope::ReadOnlyVerify, live.stop.subscribe()));
    }
    let options = super::workflow::options(r, step, &s.project, true);
    // Automatic mode deliberately suppresses unrestricted full_access.
    // The same live, task-scoped full grant used by the provider gate still
    // admits the restricted check relay. It never admits a general shell.
    if !(options.full_access
        || options.test_shell
        || options.workspace_only && super::workflow::sandboxed_shell_access(r, step, &s.project))
    {
        return Err("PERMISSION_REQUIRED");
    }
    let scope = if options.workspace_only {
        CommandScope::ChecksOnly
    } else if options.host_access {
        CommandScope::HostRetry
    } else if options.full_access {
        CommandScope::Full
    } else {
        CommandScope::Confirm
    };
    Ok((scope, live.stop.subscribe()))
}

// Only call after agent_grant, under the same lock. The working directory
// may be an isolated copy, but related grants always belong to its owner.
pub(crate) fn verification_roots(
    s: &Studio,
    id: &str,
) -> Result<(Vec<std::path::PathBuf>, Option<String>)> {
    let r = room(s, id)?;
    let run = &r["nativeRun"];
    if run["withoutWorkspace"] == true || r["demo"] == true || run["demo"] == true {
        return Err("PERMISSION_REQUIRED");
    }
    // An agent may change HEAD. Only the host's original isolated
    // checkout record supplies a stable baseline for extra script checks.
    let base = run["worktree"]["base"]
        .as_str()
        .filter(|_| run["isolated"] == true);
    Ok((
        rooms::related_workspaces(r, &s.project),
        base.map(str::to_owned),
    ))
}

// Running a linked project's tests executes its code. A read grant or a
// capability renewed for one writer task does not extend to that checkout.
pub(crate) fn linked_test_roots(
    s: &Studio,
    id: &str,
    index: usize,
    project: &std::path::Path,
) -> Result<Vec<std::path::PathBuf>> {
    let (scope, _) = agent_grant(s, id, index, project)?;
    let r = room(s, id)?;
    let run = &r["nativeRun"];
    let retry = &run["retryScope"];
    let (related, _) = verification_roots(s, id)?;
    if scope != CommandScope::ReadOnlyVerify
        || !rooms::access(r, &s.project, "fullAccess")
        || (run["write"] == true && run["nativeAccess"]["fullAccess"] != true)
        || (retry.is_object() && retry["prior"]["fullAccess"] != true)
    {
        return Ok(Vec::new());
    }
    Ok(related)
}

pub(crate) const VERIFY_GIT_OPTIONS: &[&str] = git::OPTIONS;

pub(crate) async fn check_verification_repo(root: &std::path::Path) -> Result<()> {
    if crate::tools::locate("git")?
        .canonicalize()
        .ok()
        .is_none_or(|p| p.starts_with(root))
    {
        return Err("PERMISSION_REQUIRED");
    }
    git::check(root).await.map_err(|_| "PERMISSION_REQUIRED")
}

fn visible_artifact(a: &Value) -> bool {
    a["id"].is_string()
        && a["content"].is_string()
        && a["hidden"] != true
        && a["private"] != true
        && a["internal"] != true
}

pub(super) fn artifacts(room: &Value) -> Value {
    Value::Array(
        rows(&room["artifacts"])
            .iter()
            .filter(|a| visible_artifact(a))
            .map(|a| {
                let mut item = json!({});
                for key in [
                    "id",
                    "kind",
                    "title",
                    "content",
                    "runId",
                    "author",
                    "updatedAt",
                ] {
                    if let Some(v) = a[key].as_str() {
                        item[key] = json!(v);
                    }
                }
                item
            })
            .collect(),
    )
}

fn save(
    c: &Call<'_>,
    output: Value,
    text: Option<&str>,
    change: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<Value> {
    save_room(&c.entry.app, c.room, output, text, change)
}

fn save_room(
    app: &crate::studio::Shared,
    id: &str,
    mut output: Value,
    text: Option<&str>,
    change: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<Value> {
    let mut s = app.lock().map_err(|_| "STATE")?;
    let mut next = s.data.clone();
    let r = find(&mut next, id)?;
    change(r)?;
    if let Some(text) = text {
        r["messages"]
            .as_array_mut()
            .ok_or("INVALID_STORE")?
            .push(message("system", text));
    }
    r["updatedAt"] = json!(now());
    s.commit(next)?;
    output["room"] = rooms::view(&s, id)?;
    Ok(output)
}

fn controlled(c: &Call<'_>) -> Result<tokio::sync::OwnedSemaphorePermit> {
    let mut s = c.entry.app.lock().map_err(|_| "STATE")?;
    if !s.edits {
        return Err("EDIT_DISABLED");
    }
    s.retry_persistence()?;
    if !s.active.is_empty() || c.entry.terminal.running() {
        return Err("BUSY");
    }
    s.recovery.clone().try_acquire_owned().map_err(|_| "BUSY")
}

fn without_project(c: &Call<'_>) -> Result<Value> {
    Ok(match (c.method, c.action) {
        ("GET", "git-info" | "git-workflow") => git::empty(),
        ("GET", "tree") => json!({"dir":"","entries":[]}),
        ("GET", "files") => json!({"files":[]}),
        ("GET", "symbols") => json!({"query":"","matches":[]}),
        ("GET", "diff") => git::no_diff(&c.param("path"), "unavailable"),
        ("GET", "daemons") => json!({"daemons":[]}),
        _ => return Err("PROJECT_MISSING"),
    })
}

async fn handle(c: &Call<'_>) -> Result<Value> {
    // Artifacts are room metadata. Deleting one never deletes project files
    // or attachment blobs, including when other rooms reference them.
    if c.action == "artifacts/delete" {
        let id = field(c.body, "id", 128)?;
        let mut s = c.entry.app.lock().map_err(|_| "STATE")?;
        if s.recovery.available_permits() == 0 {
            return Err("BUSY");
        }
        let mut data = s.data.clone();
        let r = find(&mut data, c.room)?;
        let items = r["artifacts"].as_array_mut().ok_or("ARTIFACT_NOT_FOUND")?;
        let idx = items
            .iter()
            .position(|v| v["id"] == id && visible_artifact(v))
            .ok_or("ARTIFACT_NOT_FOUND")?;
        items.remove(idx);
        r["updatedAt"] = json!(now());
        s.commit(data)?;
        return Ok(json!({"deleted":id,"room":rooms::view(&s,c.room)?}));
    }
    let (project, copy, account, store) = {
        let s = c.entry.app.lock().map_err(|_| "STATE")?;
        let r = room(&s, c.room)?;
        if c.action == "artifacts" {
            return Ok(json!({"artifacts":artifacts(r)}));
        }
        if r["workspace"] == "" || r["demo"] == true {
            return without_project(c);
        }
        (
            s.project(),
            s.edits && !s.remote_room(r),
            r["ghAccount"].as_str().unwrap_or_default().to_owned(),
            s.file.clone(),
        )
    };
    let project = super::project_read(move || {
        if project.canonicalize().ok().as_ref() != Some(&project) {
            return Err("PROJECT");
        }
        Ok(project)
    })
    .await?;
    let term = &c.entry.terminal;
    match (c.method, c.action) {
        ("GET", "git-info" | "git-workflow") => {
            git::status(
                &project,
                c.action == "git-workflow",
                copy.then(|| store.parent()).flatten(),
            )
            .await
        }
        ("GET", "tree" | "file" | "files" | "symbols") => code::browse(c, project).await,
        ("GET", "daemons") => term.room_jobs(c.room),
        ("POST", "daemons/stop") => {
            term.stop_room_job(&c.entry.app, c.room, field(c.body, "id", 64)?)
        }
        ("POST", "terminal") => term.command(&c.entry.app, c.room, c.body).await,
        ("POST", "diagnostics") if c.body["probeProject"] == true => {
            let can_run = {
                let s = c.entry.app.lock().map_err(|_| "STATE")?;
                s.edits
                    && !s.fault
                    && !s.remote_room(room(&s, c.room)?)
                    && s.idle()
                    && !term.running()
            };
            let choice = if can_run {
                typecheck::choice(&project).await?
            } else {
                None
            };
            Ok(json!({"compiler":choice}))
        }
        ("POST", "diagnostics") if c.body.get("projectCompiler").is_some() => {
            let _guard = controlled(c)?;
            {
                let s = c.entry.app.lock().map_err(|_| "STATE")?;
                if s.remote_room(room(&s, c.room)?) {
                    return Err("EDIT_DISABLED");
                }
            }
            typecheck::run(&project, c.body).await
        }
        ("POST", "diagnostics") => diagnostics::run(&project).await,
        ("GET", "diff") => {
            let target = recovery::target(c, &project, &store, &c.param("worktree")).await?;
            git::diff(&target, &c.param("path")).await
        }
        ("GET", "worktree-merge") => recovery::worktree(c, &project, &store).await,
        ("POST", action) => {
            let _guard = controlled(c)?;
            match action {
                "git-commit" => publish::commit(c, &project).await,
                "git-pr" => publish::pull_request(c, &project, &account).await,
                "restore-file" => {
                    let requested = match c.body.get("worktree") {
                        None => "",
                        Some(v) => v.as_str().ok_or("INVALID_INPUT")?,
                    };
                    let target = recovery::target(c, &project, &store, requested).await?;
                    publish::restore(&target, c.body).await
                }
                "restore-step" | "rollback" => recovery::rollback(c, project, store, _guard).await,
                "worktree-merge" | "worktree-remove" => {
                    recovery::worktree(c, &project, &store).await
                }
                _ => Err("UNKNOWN_ROUTE"),
            }
        }
        _ => Err("METHOD"),
    }
}

pub(super) async fn route(c: &Call<'_>) -> Option<Result<Value>> {
    if c.room.is_empty() {
        return None;
    }
    let (read, write) = match c.action {
        "git-info" | "git-workflow" | "tree" | "file" | "files" | "symbols" | "diff"
        | "daemons" | "artifacts" => (true, false),
        "worktree-merge" => (true, true),
        "worktree-remove" | "restore-step" | "restore-file" | "rollback" | "git-commit"
        | "git-pr" | "diagnostics" | "terminal" | "daemons/stop" | "artifacts/delete" => {
            (false, true)
        }
        _ => return None,
    };
    if !((read && c.method == "GET") || (write && c.method == "POST")) {
        return Some(Err("METHOD"));
    }
    Some(handle(c).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{accounts::Accounts, projects::Projects};

    #[tokio::test]
    async fn classic_writes_honor_the_native_grant_and_never_use_imported_paths() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let projects =
            Projects::from_args(&root.path().join("state"), vec![project], false, None).unwrap();
        let entry = projects.resolve(None).unwrap();
        let accounts = Accounts::default();
        entry.app.lock().unwrap().data["rooms"] = json!([{
            "id":"room","name":"Test","workspace":"/untrusted","messages":[],"tasks":[],
            "artifacts":[{"id":"safe","content":"visible","token":"private"},{"id":"hidden","content":"secret","private":true}]
        }]);
        let body = json!({"command":"must-never-execute","confirmed":true});
        let mut c = Call {
            owner: "test",
            method: "POST",
            path: "/api/rooms/room/terminal",
            query: "",
            room: "room",
            action: "terminal",
            range: "",
            body: &body,
            projects: &projects,
            entry: &entry,
            accounts: &accounts,
            root: root.path(),
        };
        for action in [
            "terminal",
            "git-pr",
            "git-commit",
            "worktree-merge",
            "worktree-remove",
            "restore-file",
            "rollback",
            "restore-step",
        ] {
            c.action = action;
            assert_eq!(route(&c).await, Some(Err("EDIT_DISABLED")));
        }
        c.method = "GET";
        c.action = "artifacts";
        assert_eq!(
            route(&c).await.unwrap().unwrap(),
            json!({"artifacts":[{"id":"safe","content":"visible"}]})
        );
        c.action = "git-pr";
        assert_eq!(route(&c).await, Some(Err("METHOD")));
        c.action = "terminal";
        c.method = "POST";
        entry.app.lock().unwrap().edits = true;
        c.body = &Value::Null;
        assert_eq!(route(&c).await, Some(Err("CONFIRM_REQUIRED")));
        // An earlier save failed. Undo and commit try to save again.
        {
            let mut s = entry.app.lock().unwrap();
            let data = s.data.clone();
            s.commit(data).unwrap();
            s.fault = true;
        }
        let permit = controlled(&c).unwrap();
        assert!(!entry.app.lock().unwrap().fault);
        assert_eq!(route(&c).await, Some(Err("BUSY")));
        drop(permit);
        assert!(!entry.terminal.running());
    }
}
