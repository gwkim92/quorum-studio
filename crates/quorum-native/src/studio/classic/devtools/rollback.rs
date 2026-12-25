//! Taking back what a run changed, file by file, and bringing it again.
//! Stored bytes decide, never the commit: a file goes back to what it was
//! just before the run, and only while nobody else wrote it since. Files the
//! agent never touched may hold the user's own work and stay unless asked for.
use super::{
    Alone, Call, Place, Result, Value, field,
    git::{self, git},
    hold, json,
    recovery::{local_copies, private_copy},
    revision::Move,
    room, rows,
};
use crate::{
    file_rule, isolation, refusal,
    studio::{Shared, classic::workflow, dispatch::copies::beyond::Names, unfinished},
    tools,
    undo::{self, Applied, Lines, Restore},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const STALE: &str = "STALE_RUN";
const NO_RECORD: &str = "UNDO_NO_RECORD";

fn changes(records: &[Value]) -> impl Iterator<Item = &Value> {
    records.iter().flat_map(|record| rows(&record["changes"]))
}

/// The agent changed this file, or nothing says otherwise.
fn agents(change: &Value) -> bool {
    change["touched"] != false
}

fn maybe_mine(record: &Value, change: &Value) -> bool {
    !agents(change) || change["touched"].is_null() && record["attributed"] == false
}

fn pending(change: &Value) -> bool {
    change["undone"] == false
}

/// The files with such a change, each once.
fn paths(records: &[Value], wanted: impl Fn(&Value) -> bool) -> BTreeSet<&str> {
    changes(records)
        .filter(|change| wanted(change))
        .filter_map(|change| change["path"].as_str())
        .collect()
}

fn listed<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<Value> {
    paths.into_iter().map(|path| json!({"path":path})).collect()
}

/// Somebody pressed the button before, maybe on another screen.
fn already(redo: bool, files: Vec<Value>) -> &'static str {
    let state = if redo {
        "이미 이 실행의 결과가 들어 있는"
    } else {
        "이미 되돌린"
    };
    let names = refusal::names(&files);
    let text = format!("{state} 파일입니다. 화면을 새로고침해 확인하세요. 해당 파일: {names}");
    refusal::explain(STALE, text);
    refusal::files(STALE, files)
}

fn owns_history(record: &Value, archived: &Value) -> bool {
    archived["checkpoint"]["id"].is_string()
        && archived["id"].is_string()
        && record["batch"] == archived["checkpoint"]["id"]
        && record["runId"] == archived["id"]
        && record["worktree"] == archived["worktree"]
}

fn owns_current(record: &Value, run: &Value) -> bool {
    run["batch"].is_string()
        && record["batch"] == run["batch"]
        && record["worktree"] == run["selectedWorktree"]
}

/// The recorded steps of one run, newest first.
fn records_of(r: &Value, id: &str) -> Vec<Value> {
    let run = &r["nativeRun"];
    let archived = rows(&r["history"]).iter().find(|entry| entry["id"] == id);
    rows(&r["nativeCheckpoints"])
        .iter()
        .filter(|record| {
            if run["id"] == id {
                owns_current(record, run)
            } else {
                archived.is_some_and(|entry| owns_history(record, entry))
            }
        })
        .cloned()
        .collect()
}

/// The changes of the current run that a reviewer cannot judge by a diff:
/// settings that run by themselves, secrets, new hidden files, and files
/// without a record.
pub(crate) fn notable(r: &Value) -> Vec<Value> {
    let run = &r["nativeRun"];
    let copied = rows(&run["mergedChanges"]["files"])
        .iter()
        .filter(|_| run["isolated"] == true);
    let records = records_of(r, run["id"].as_str().unwrap_or_default());
    let marked = changes(&records)
        .filter(|change| pending(change))
        .chain(copied)
        .filter(|row| {
            let new = file_rule::Reason::Unfamiliar.key();
            row["sensitive"] == true || row["hidden"] == true || row["reason"] == new
        });
    let unrecorded = records
        .iter()
        .flat_map(|record| rows(&record["unrecorded"]));
    // A step that changed nothing else has no record.
    let lost = Names::lost(run, &[]);
    let mut seen = BTreeSet::new();
    marked
        .chain(unrecorded)
        .chain(lost.rows())
        .filter(|row| seen.insert(row["path"].to_string()))
        .cloned()
        .collect()
}

/// The files nobody says an agent changed, as long as they can go back.
fn unclaimed(records: &[Value]) -> BTreeSet<&str> {
    let changes = records.iter().flat_map(|record| {
        let changes = rows(&record["changes"]).iter();
        changes.filter(move |change| pending(change) && maybe_mine(record, change))
    });
    changes
        .filter_map(|change| change["path"].as_str())
        .collect()
}

fn summary(records: &[Value]) -> Value {
    let count = |wanted: &dyn Fn(&Value, &Value) -> bool| {
        let paths = records.iter().flat_map(|record| {
            let changes = rows(&record["changes"]).iter();
            changes
                .filter(|change| wanted(record, change))
                .map(|change| &change["path"])
        });
        paths
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>()
            .len()
    };
    json!({
        "files":count(&|_, change| pending(change)),
        "maybeMine":unclaimed(records).len(),
        "undone":count(&|_, change| !pending(change)),
        "partial":records.iter().any(|record| record["skipped"].as_u64().unwrap_or_default() > 0),
    })
}

/// What no undo of these records brings back. A step of the current run that
/// changed nothing else left no record.
fn lost(r: &Value, records: &[Value]) -> Names {
    let run = &r["nativeRun"];
    let own = records.iter().any(|record| owns_current(record, run));
    Names::lost(if own { run } else { &Value::Null }, records)
}

/// What an undo of this run could do now. Null without any record.
pub(crate) fn undo_state(r: &Value, id: &Value) -> Value {
    let records = records_of(r, id.as_str().unwrap_or_default());
    if records.is_empty() {
        Value::Null
    } else {
        summary(&records)
    }
}

/// Marks the files of a run that nobody says an agent changed. A paired device
/// sees no record of the run until the person at the Mac lets it, and it has to
/// know which files need a second look.
pub(crate) fn mark_unclaimed(r: &Value, entry: &mut Value) {
    let records = records_of(r, entry["id"].as_str().unwrap_or_default());
    let unclaimed = unclaimed(&records);
    let files = entry.pointer_mut("/changes/files");
    for file in files.and_then(Value::as_array_mut).into_iter().flatten() {
        let mine = file["path"].as_str().is_some_and(|p| unclaimed.contains(p));
        if let Some(fields) = file.as_object_mut() {
            fields.shift_remove("maybeMine");
            if mine {
                fields.insert("maybeMine".into(), json!(true));
            }
        }
    }
}

pub(crate) fn filter_checkpoints(r: &Value, history: &mut [Value]) {
    for entry in history {
        if entry["checkpoint"].is_null() {
            continue;
        }
        mark_unclaimed(r, entry);
        let state = undo_state(r, &entry["id"]);
        let offered = state["files"].as_u64().unwrap_or_default() > 0;
        let Some(fields) = entry.as_object_mut() else {
            continue;
        };
        if !offered {
            fields.shift_remove("checkpoint");
            fields.shift_remove("resumePoint");
        }
        if state.is_object() {
            fields.insert("undo".into(), state);
        }
    }
}

/// The step a stopped run can start again from.
fn last_step(r: &Value, body: &Value) -> Result<Vec<Value>> {
    let run = &r["nativeRun"];
    if run["id"] != field(body, "runId", 64)?
        || !matches!(run["status"].as_str(), Some("stopped" | "failed"))
    {
        return Err(STALE);
    }
    if body["confirm"] != true {
        return Err("CONFIRM_REQUIRED");
    }
    let records = records_of(r, field(body, "runId", 64)?);
    let has = |record: &&Value, wanted: fn(&Value) -> bool| {
        rows(&record["changes"])
            .iter()
            .any(|change| pending(change) && wanted(change))
    };
    let record = records
        .iter()
        .find(|record| has(record, agents))
        .or_else(|| records.iter().find(|record| has(record, |_| true)))
        .ok_or(STALE)?;
    let index = record["index"].as_u64().ok_or(STALE)? as usize;
    if run["steps"][index]["taskId"] != field(body, "taskId", 128)? {
        return Err(STALE);
    }
    Ok(vec![record.clone()])
}

/// The files that the user picked, if a choice was sent at all.
pub(super) fn named_paths(files: &Value) -> Result<Option<BTreeSet<String>>> {
    if files.is_null() {
        return Ok(None);
    }
    let files = files.as_array().ok_or("INVALID_INPUT")?;
    if files.is_empty() || files.len() > 1000 {
        return Err("INVALID_INPUT");
    }
    files
        .iter()
        .map(|path| path.as_str().map(String::from).ok_or("INVALID_INPUT"))
        .collect::<Result<_>>()
        .map(Some)
}

/// The folder these records belong to: the project, or another checkout of
/// it that the user had selected for the run.
async fn checkout(
    c: &Call<'_>,
    project: &Path,
    store: &Path,
    records: &[Value],
) -> Result<PathBuf> {
    match records[0]["worktree"].as_str() {
        None => Ok(project.to_owned()),
        Some(_) if !local_copies(c)? => Err("WORKTREE_GRANT"),
        Some(path) => {
            isolation::registered(project, store.parent().ok_or("INVALID_STORE")?, path).await
        }
    }
}

/// The other folder of a run that did not work in the project itself.
async fn hold_elsewhere(c: &Call<'_>, project: &Path, root: &Path) -> Result<Option<Place>> {
    if root == project {
        return Ok(None);
    }
    hold(c, root).await.map(Some)
}

fn read<T>(c: &Call<'_>, look: impl FnOnce(&Value) -> Result<T>) -> Result<T> {
    let s = c.entry.app.lock().map_err(|_| "STATE")?;
    look(room(&s, c.room)?)
}

/// Every file of the run, before anything is written.
pub(super) async fn files(c: &Call<'_>, project: &Path, store: &Path) -> Result<Value> {
    let id = c.param("runId");
    let (records, lost, known) = read(c, |r| {
        let records = records_of(r, &id);
        let lost = lost(r, &records);
        Ok((records, lost, commits_of(r, &id)))
    })?;
    if records.is_empty() {
        return Err(NO_RECORD);
    }
    let root = checkout(c, project, store, &records).await?;
    let held = held(&root, known).await;
    let moved = undo::moved(&root, store, &records[0]).await.unwrap_or(true);
    let undo = undo::plan(store, &records, false).await?;
    let mut redo = undo::plan(store, &records, true).await?;
    redo.retain(|file| undo.iter().all(|other| other.path != file.path));
    let listed = records.clone();
    let files = super::super::project_read(move || {
        let mut lines = Lines::default();
        let mut found = Vec::new();
        for (plan, undone) in [(&undo, false), (&redo, true)] {
            let files = plan.iter().filter(|file| !file.unchanged());
            let mut rows: Vec<_> = files
                .map(|file| describe(&listed, file, undone, &root, &mut lines))
                .collect();
            name_renamed(plan, &mut rows, &mut lines);
            found.append(&mut rows);
        }
        for row in &mut found {
            let held = held
                .iter()
                .filter(|(_, files)| files.contains(&row["path"]));
            row["commits"] = held.map(|(sha, _)| json!(sha)).collect();
        }
        found.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        Ok(found)
    })
    .await?;
    let mut out = summary(&records);
    out["runId"] = json!(id);
    out["files"] = json!(files);
    out["moved"] = json!(moved);
    out["commits"] = gathered(&records, "commits", "sha", &[]);
    out["unrecorded"] = gathered(&records, "unrecorded", "path", lost.rows());
    Ok(out)
}

/// A file with another name is a deleted one and a new one. Without its other
/// half, taking back the new one leaves neither. The new one counts the lines
/// that are different from the old one.
fn name_renamed(plan: &[Restore], found: &mut [Value], lines: &mut Lines) {
    let (gone, old): (Vec<_>, Vec<_>) = plan.iter().filter_map(|f| Some((f, f.gone()?))).unzip();
    let (made, new): (Vec<_>, Vec<_>) = plan.iter().filter_map(|f| Some((f, f.made()?))).unzip();
    for (i, j, same) in undo::renames(&old, &new) {
        let (old, new) = (gone[i], made[j]);
        for row in found.iter_mut() {
            if row["path"] == old.path {
                row["renamedTo"] = json!(new.path);
                row["same"] = json!(same);
            } else if row["path"] == new.path {
                row["renamedFrom"] = json!(old.path);
                row["same"] = json!(same);
                if let Some((added, removed)) = new.lines_from(old, lines) {
                    row["added"] = json!(added);
                    row["removed"] = json!(removed);
                }
            }
        }
    }
}

/// The commits that the app knows of for this run, as far as the branch still
/// has them, each with its files. Somebody can take back a commit in the
/// terminal, and then nothing holds the work any more.
async fn held(root: &Path, known: Vec<String>) -> Vec<(String, Vec<Value>)> {
    const ASKED: usize = 10;
    let mut held = Vec::new();
    for sha in known.into_iter().take(ASKED) {
        let hex = sha.len() >= 7 && sha.bytes().all(|byte| byte.is_ascii_hexdigit());
        let ancestor = ["merge-base", "--is-ancestor", &sha, "HEAD"];
        if !hex || git::git(root, &ancestor).await.is_err() {
            continue;
        }
        let args = [
            "diff-tree",
            "--root",
            "--no-commit-id",
            "--name-only",
            "--no-renames",
            "-r",
            "-z",
            &sha,
        ];
        if let Ok(names) = git::git(root, &args).await {
            let names = names.split_terminator('\0').map(|name| json!(name));
            held.push((sha.clone(), names.collect()));
        }
    }
    held
}

fn commits_of(r: &Value, id: &str) -> Vec<String> {
    let run = &r["nativeRun"];
    let commits = if run["id"] == id {
        &run["facts"]["commits"]
    } else {
        let entry = rows(&r["history"]).iter().find(|entry| entry["id"] == id);
        entry.map_or(&Value::Null, |entry| &entry["outcome"]["commits"])
    };
    let commits = rows(commits).iter();
    commits
        .filter_map(|commit| commit["sha"].as_str().map(str::to_owned))
        .collect()
}

/// The lists of all steps and `more` without repetitions.
fn gathered(records: &[Value], key: &str, id: &str, more: &[Value]) -> Value {
    let mut seen = BTreeSet::new();
    let all = records.iter().flat_map(|record| rows(&record[key]));
    all.chain(more)
        .filter(|row| row[id].as_str().is_some_and(|id| seen.insert(id)))
        .cloned()
        .collect()
}

fn describe(
    records: &[Value],
    file: &Restore,
    undone: bool,
    root: &Path,
    lines: &mut Lines,
) -> Value {
    let cells: Vec<_> = file
        .cells
        .iter()
        .map(|&(i, j)| (&records[i], &records[i]["changes"][j]))
        .collect();
    let any = |key: &str| cells.iter().any(|(_, change)| change[key] == true);
    let mine = |&&(record, change): &&(&Value, &Value)| maybe_mine(record, change);
    let mine = cells.iter().filter(mine).count();
    let mut row = json!({"path":file.path,"kind":file.kind(),"undone":undone,
        "touched":if any("touched") {
            json!(true)
        } else if cells.iter().all(|(_, change)| change["touched"] == false) {
            json!(false)
        } else {
            Value::Null
        },
        "maybeMine":mine == cells.len(),
        "mixed":(1..cells.len()).contains(&mine),
        "changedSince":file.changed_since(root),
        "committed":any("committed")});
    // The result of the run is gone without an undo in the app.
    if !undone && file.done(root) {
        row["asBefore"] = json!(true);
    }
    if let Some((added, removed)) = file.lines(lines) {
        row["added"] = json!(added);
        row["removed"] = json!(removed);
    }
    // An older record does not tell. Then only a possible secret counts as one.
    let known = file.readable() && cells.iter().all(|(_, change)| change["known"] != false);
    file_rule::describe(&mut row, &file.path, known);
    row
}

/// The change of one file as the run left it. Beside a restore button this
/// is exactly what the button takes back.
pub(super) async fn diff(c: &Call<'_>, project: &Path, store: &Path, path: &str) -> Result<Value> {
    let from = c.param("from");
    let hidden = |path: &str| !path.is_empty() && !file_rule::readable(path, true);
    if hidden(path) || hidden(&from) {
        return Ok(git::no_diff(path, "denied"));
    }
    let id = c.param("runId");
    let records = read(c, |r| Ok(records_of(r, &id)))?;
    let undone = |redo: bool| {
        let (records, from) = (records.clone(), from.clone());
        async move {
            let mut plan = undo::plan(store, &records, redo).await?;
            let old = plan.iter().position(|file| file.path == from);
            let old = old.map(|at| plan.swap_remove(at));
            let file = plan.into_iter().find(|file| file.path == path);
            Ok::<_, &'static str>(file.map(|file| (file, old)))
        }
    };
    let ((file, old), redo) = if let Some(found) = undone(false).await? {
        (found, false)
    } else if let Some(found) = undone(true).await? {
        (found, true)
    } else {
        // A result that waits in its private copy has no record yet.
        let copy = private_copy(c, project, store, &c.param("worktree")).await?;
        let (copy, base) = copy.ok_or_else(|| not_by_this_run(path))?;
        return git::diff_since(&copy, &base, path).await;
    };
    let root = checkout(c, project, store, &records).await?;
    let old = old.as_ref().filter(|old| old.gone().is_some());
    let mut out = match file.diff_from(old.unwrap_or(&file)) {
        _ if !file.readable() || old.is_some_and(|old| !old.readable()) => {
            git::no_diff(path, "denied")
        }
        None => git::no_diff(path, "binary"),
        Some(text) => {
            let content: String = text.chars().take(80_000).collect();
            let new = file.kind() == "add" && old.is_none();
            let kind = if new { "new" } else { "diff" };
            json!({"path":path,"kind":kind,"truncated":content.len() < text.len(),"content":content})
        }
    };
    if old.is_none() && file.new_program() && git::keeps_modes(&root).await {
        out["program"] = json!(true);
    }
    out["runId"] = json!(id);
    out["undone"] = json!(redo);
    let changed = |file: &Restore| file.changed_since(&root);
    out["changedSince"] = json!(changed(&file) || old.is_some_and(changed));
    if !redo && file.done(&root) && old.is_none_or(|old| old.done(&root)) {
        out["asBefore"] = json!(true);
    }
    Ok(out)
}

fn not_by_this_run(path: &str) -> &'static str {
    let text = format!(
        "이 실행이 이 파일을 바꾼 기록이 없습니다. 지금 파일의 변경은 변경 목록에서 확인하세요. 해당 파일: {path}"
    );
    refusal::explain(refusal::file(NO_RECORD, path), text)
}

pub(super) async fn rollback(
    c: &Call<'_>,
    project: PathBuf,
    store: PathBuf,
    guard: Alone,
) -> Result<Value> {
    let step = c.action == "restore-step";
    let redo = match c.body.get("redo") {
        None => false,
        Some(value) => value.as_bool().ok_or("INVALID_INPUT")?,
    };
    let confirmed = match c.body.get("confirmedHead") {
        None => None,
        Some(_) if step || redo => return Err("INVALID_INPUT"),
        Some(value) => Some(value.as_str().ok_or("INVALID_INPUT")?.to_owned()),
    };
    let (records, lost) = read(c, |r| {
        if step {
            let records = last_step(r, c.body)?;
            let lost = Names::lost(&Value::Null, &records);
            return Ok((records, lost));
        }
        let records = records_of(r, field(c.body, "runId", 64)?);
        let lost = lost(r, &records);
        Ok((records, lost))
    })?;
    if paths(&records, |change| pending(change) != redo).is_empty() {
        let known = listed(paths(&records, |_| true));
        return Err(if known.is_empty() {
            STALE
        } else {
            already(redo, known)
        });
    }
    let root = checkout(c, &project, &store, &records).await?;
    let work = Work {
        _place: hold_elsewhere(c, &project, &root).await?,
        app: c.entry.app.clone(),
        room: c.room.to_owned(),
        root,
        store,
        records,
        lost,
        chosen: named_paths(&c.body["files"])?,
        confirmed,
        step,
        redo,
    };
    // The HTTP client may disappear after the first file is replaced.
    // Keep the host's checkout gate until commit or compensation finishes.
    let mut out = refusal::detached(async move {
        let _guard = guard;
        work.run().await
    })
    .await?;
    if step {
        return Ok(out["room"].take());
    }
    Ok(out)
}

/// One file goes back to what it was before the run that changed it last.
pub(super) async fn restore_file(
    c: &Call<'_>,
    project: PathBuf,
    store: PathBuf,
    guard: Alone,
) -> Result<Value> {
    // The bytes only go back into their own place, so the history does not
    // matter. What is a secret either way has no record.
    let path = c.body["path"]
        .as_str()
        .filter(|path| file_rule::readable(path, true))
        .ok_or("SOURCE_UNAVAILABLE")?
        .to_owned();
    let requested = match c.body.get("worktree") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_str().ok_or("INVALID_INPUT")?),
    };
    let requested = requested.filter(|tree| Some(*tree) != project.to_str());
    if let Some(tree) = requested {
        if let Some((copy, base)) = private_copy(c, &project, &store, tree).await? {
            let done = restore_in_copy(copy, base, store, path, guard).await;
            if done.is_err() {
                unfinished::settle(&c.entry.app).await;
            }
            return done;
        }
    }
    let find = |r: &Value| -> Vec<Value> {
        let holds = |record: &Value| {
            let mut changes = rows(&record["changes"]).iter();
            changes.any(|change| pending(change) && change["path"] == path.as_str())
        };
        if let Some(id) = c.body["runId"].as_str() {
            return records_of(r, id);
        }
        let all = rows(&r["nativeCheckpoints"]);
        let newest = all
            .iter()
            .find(|record| record["worktree"].as_str() == requested && holds(record));
        newest.map_or_else(Vec::new, |newest| {
            let same = |record: &&Value| {
                record["batch"] == newest["batch"] && record["worktree"] == newest["worktree"]
            };
            all.iter().filter(same).cloned().collect()
        })
    };
    let (records, lost) = read(c, |r| {
        let records = find(r);
        let lost = lost(r, &records);
        Ok((records, lost))
    })?;
    let found = changes(&records).any(|change| pending(change) && change["path"] == path.as_str());
    if !found {
        return Err(refusal::file(NO_RECORD, &path));
    }
    let root = checkout(c, &project, &store, &records).await?;
    let work = Work {
        _place: hold_elsewhere(c, &project, &root).await?,
        app: c.entry.app.clone(),
        room: c.room.to_owned(),
        root,
        store,
        records,
        lost,
        chosen: Some(BTreeSet::from([path.clone()])),
        confirmed: None,
        step: false,
        redo: false,
    };
    let mut out = refusal::detached(async move {
        let _guard = guard;
        work.run().await
    })
    .await?;
    out["path"] = json!(path);
    Ok(out)
}

/// A private copy keeps its start in Git. The user's folder is not involved.
async fn restore_in_copy(
    copy: PathBuf,
    base: String,
    store: PathBuf,
    path: String,
    guard: Alone,
) -> Result<Value> {
    refusal::detached(async move {
        let _guard = guard;
        let row = git(&copy, &["ls-tree", "-z", &base, "--", &path]).await?;
        let target = match row.split_once(" blob ") {
            None if row.is_empty() => None,
            Some((mode @ ("100644" | "100755"), _)) => {
                let blob = format!("{base}:{path}");
                let args = ["cat-file", "blob", blob.as_str()];
                let (bytes, truncated) = tools::git_bytes(&copy, &args, 8 * 1024 * 1024).await?;
                if truncated {
                    return Err(refusal::file("UNDO_LIMIT", &path));
                }
                Some((
                    u32::from_str_radix(&mode[3..], 8).map_err(|_| "GIT")?,
                    bytes,
                ))
            }
            _ => return Err(refusal::file(NO_RECORD, &path)),
        };
        let file = Restore::of_current(&copy, &path, target)?;
        let data = store.parent().ok_or("INVALID_STORE")?;
        let about = json!({"kind":"copy"});
        let done = undo::apply(&copy, data, false, vec![file], about).await?;
        let out = json!({"restored":true,"path":path,"recoveryCopy":done.recovery()});
        done.close().await;
        Ok(out)
    })
    .await
}

/// One validated request, independent of the connection that asked for it.
struct Work {
    _place: Option<Place>,
    app: Shared,
    room: String,
    root: PathBuf,
    store: PathBuf,
    records: Vec<Value>,
    lost: Names,
    chosen: Option<BTreeSet<String>>,
    confirmed: Option<String>,
    step: bool,
    redo: bool,
}

impl Work {
    async fn run(mut self) -> Result<Value> {
        unfinished::settle(&self.app).await;
        let plan = self.plan().await?;
        let movement = match &self.confirmed {
            Some(head) => Some(Move::prepare(&self.root, &self.store, &self.records, head).await?),
            None => None,
        };
        let done = self.restore(plan, movement).await;
        if done.is_err() {
            unfinished::settle(&self.app).await;
        }
        done
    }

    async fn plan(&self) -> Result<Vec<Restore>> {
        // A later commit holds these changes. Without a choice or the user's
        // word on that commit, an undo would silently contradict it.
        if !self.redo
            && !self.step
            && self.chosen.is_none()
            && self.confirmed.is_none()
            && undo::moved(&self.root, &self.store, &self.records[0]).await?
        {
            return Err("UNDO_GIT_CHANGED");
        }
        let plan = undo::plan(&self.store, &self.records, self.redo).await?;
        if let Some(chosen) = &self.chosen {
            let unavailable = |path: &&String| plan.iter().all(|file| file.path != **path);
            if let Some(path) = chosen.iter().find(unavailable) {
                let known = paths(&self.records, |change| change["path"] == path.as_str());
                return Err(if known.is_empty() {
                    refusal::file(NO_RECORD, path)
                } else {
                    already(self.redo, listed(known))
                });
            }
        }
        let plan = undo::pick(plan, &self.root, |file| {
            let own = || {
                let mut cells = file.cells.iter();
                cells.any(|&(i, j)| agents(&self.records[i]["changes"][j]))
            };
            file.unchanged()
                || match &self.chosen {
                    Some(chosen) => chosen.contains(&file.path),
                    None => self.redo || own(),
                }
        });
        if plan.iter().all(Restore::unchanged) {
            let left = paths(&self.records, |change| pending(change) != self.redo);
            return Err(refusal::files("UNDO_CHOOSE", listed(left)));
        }
        Ok(plan)
    }

    async fn restore(&mut self, plan: Vec<Restore>, movement: Option<Move>) -> Result<Value> {
        let mut about = json!({"kind":if self.redo { "redo" } else { "undo" },
            "room":self.room,"head":undo::head(&self.root).await});
        if let Some(movement) = &movement {
            about["commit"] = movement.note();
        }
        let data = self.store.parent().ok_or("INVALID_STORE")?;
        let own = self.records[0]["worktree"].is_null();
        let done = undo::apply(&self.root, data, own, plan, about).await?;
        if let Some(movement) = &movement
            && let Err(reason) = movement.transition(&self.root, true).await
        {
            done.take_back().await?;
            return Err(reason);
        }
        let cells: Vec<_> = done.files.iter().flat_map(|f| f.cells.clone()).collect();
        for &(i, j) in &cells {
            self.records[i]["changes"][j]["undone"] = json!(!self.redo);
        }
        let (out, text) = self.report(&done);
        let (records, redo) = (&self.records, self.redo);
        let saved = super::save_room(&self.app, &self.room, out, Some(&text), |r| {
            done.sign(r);
            let restored = self.step || self.taken_back(r);
            mark(r, records, &cells, redo, restored)?;
            if let (Some(head), false) = (&self.confirmed, redo) {
                workflow::commit::taken_back(r, head);
            }
            Ok(())
        });
        if saved.is_ok() {
            done.close().await;
            return saved;
        }
        if let Some(movement) = &movement {
            let back = movement.transition(&self.root, false).await;
            back.map_err(|_| "UNDO_PARTIAL")?;
        }
        done.take_back().await?;
        saved
    }

    /// Whether nothing of the run is left. A file that nobody claims can be the
    /// user's own, so it does not count beside those of the agent. But a script
    /// of the agent can have made it as well: what a review found stays open if
    /// the user only picked files and it is not about those alone.
    fn taken_back(&self, room: &Value) -> bool {
        let all = || changes(&self.records);
        if !all().any(pending) {
            return true;
        }
        if !all().any(agents) || all().any(|change| pending(change) && agents(change)) {
            return false;
        }
        let mut run = room["nativeRun"].clone();
        if run["rollback"].is_object() {
            for key in ["status", "error", "steps"] {
                run[key] = run["rollback"][key].take();
            }
        }
        if run["error"] != "REVIEW_BLOCKED" || self.chosen.is_none() {
            return true;
        }
        let left = paths(&self.records, pending);
        let mut back = paths(&self.records, |change| change["undone"] == true);
        back.retain(|path| !left.contains(path));
        workflow::solved(room, &run, &back, &left)
    }

    fn report(&self, done: &Applied) -> (Value, String) {
        let files = done.files.iter().filter(|file| !file.unchanged());
        let files: Vec<_> = files.collect();
        let remaining = paths(&self.records, pending);
        let (skipped, commits) = (
            self.lost.count(),
            gathered(&self.records, "commits", "sha", &[]),
        );
        let mut out = json!({"restored":!self.redo,"rolledBack":!self.redo,"redone":self.redo,
            "checkpointId":self.records[0]["batch"],"restoredCount":files.len(),
            "removedUntracked":files.iter().filter(|file| !self.redo && file.kind() == "add").count(),
            "files":files.iter().map(|file| &file.path).collect::<Vec<_>>(),
            "remaining":remaining,"skipped":skipped,
            "unrecorded":gathered(&self.records, "unrecorded", "path", self.lost.rows()),
            "commits":commits});
        if let Some(place) = done.recovery() {
            out["recoveryCopy"] = json!(place);
        }
        let count = files.len();
        if self.redo {
            let text = format!("되돌렸던 파일 {count}개를 이 실행의 결과로 다시 바꿨습니다.");
            return (out, text);
        }
        let mut text = format!("파일 {count}개를 이 실행 전 상태로 되돌렸습니다.");
        match (remaining.len(), &self.chosen) {
            (0, _) => {}
            (left, Some(_)) => text += &format!(" 고르지 않은 파일 {left}개는 그대로 두었습니다."),
            (left, None) => {
                text += &format!(" 직접 바꿨을 수 있는 파일 {left}개는 그대로 두었습니다.");
            }
        }
        if skipped > 0 {
            text += &format!(" 이전 내용을 저장하지 못한 파일 {skipped}개는 되돌리지 못했습니다.");
        }
        let kept = rows(&commits).len();
        if kept > 0 && self.confirmed.is_none() {
            text += &format!(" 이 실행 중에 생긴 커밋 {kept}개는 그대로 있습니다.");
        }
        (out, text)
    }
}

fn mark(
    r: &mut Value,
    records: &[Value],
    cells: &[(usize, usize)],
    redo: bool,
    restored: bool,
) -> Result<()> {
    for record in records {
        let target = r["nativeCheckpoints"]
            .as_array_mut()
            .ok_or("INVALID_STORE")?
            .iter_mut()
            .find(|row| row["id"] == record["id"])
            .ok_or(STALE)?;
        *target = record.clone();
    }
    if records[0]["batch"] != r["nativeRun"]["batch"] {
        return Ok(());
    }
    let mut touched = Vec::new();
    for &(i, j) in cells {
        let record = &records[i];
        let id = record["id"].as_str().ok_or("INVALID_STORE")?;
        let step = record["index"].as_u64().ok_or("INVALID_STORE")?;
        touched.push((format!("{id}/{j}"), step));
    }
    settle(&mut r["nativeRun"], &touched, redo, restored)?;
    workflow::sync(r)
}

/// What a run says after its files went back or came again. The first undo
/// keeps the original outcome, and the redo of the last file returns it.
pub(crate) fn settle(
    run: &mut Value,
    cells: &[(String, u64)],
    redo: bool,
    restored: bool,
) -> Result<()> {
    if run["rollback"].is_null() {
        if redo {
            return Ok(());
        }
        run["rollback"] = json!({"status":run["status"],"stage":run["stage"],
            "error":run["error"],"steps":run["steps"],"files":{}});
    }
    let mut saved = run["rollback"].take();
    let files = saved["files"].as_object_mut().ok_or("INVALID_STORE")?;
    for (cell, step) in cells {
        if redo {
            files.shift_remove(cell);
        } else {
            files.insert(cell.clone(), json!(step));
        }
    }
    let first = files.values().filter_map(Value::as_u64).min();
    run["steps"] = saved["steps"].clone();
    match first.filter(|_| restored) {
        Some(first) => {
            run["status"] = json!("stopped");
            run["stage"] = json!("stopped");
            run["error"] = json!("RESTORED");
            let steps = run["steps"].as_array_mut().ok_or("INVALID_STORE")?;
            for step in steps.iter_mut().skip(first as usize) {
                step["status"] = json!("waiting");
            }
        }
        None => {
            run["status"] = saved["status"].clone();
            run["error"] = saved["error"].clone();
            if saved["stage"].is_string() {
                run["stage"] = saved["stage"].clone();
            }
        }
    }
    if first.is_some() {
        run["rollback"] = saved;
    } else if let Some(run) = run.as_object_mut() {
        run.shift_remove("rollback");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{super::lab_tests::Lab, *};

    fn record(id: &str, batch: &str, changes: Value) -> Value {
        json!({"id":id,"batch":batch,"index":0,"changes":changes})
    }

    #[test]
    fn restoration_requires_latest_native_batch_and_confirmed_step() {
        let mut r = json!({"nativeRun":{"id":"run","batch":"new","status":"stopped","steps":[{"taskId":"x"},{"taskId":"y"}]},
            "nativeCheckpoints":[
                {"index":1,"batch":"new","changes":[{"path":"a","undone":false}]},
                {"index":0,"batch":"new","changes":[{"path":"a","undone":false}]},
                {"batch":"old","changes":[{"path":"a","undone":false}]}]});
        let mut body = json!({"runId":"run","taskId":"x","confirm":true});
        assert_eq!(last_step(&r, &body), Err(STALE));
        body["taskId"] = json!("y");
        assert_eq!(last_step(&r, &body).unwrap().len(), 1);
        assert_eq!(records_of(&r, "run").len(), 2);
        // The user's own file alone does not make this the step to repeat.
        r["nativeCheckpoints"][0]["changes"][0]["touched"] = json!(false);
        assert_eq!(last_step(&r, &body), Err(STALE));
        body["confirm"] = json!(false);
        assert_eq!(last_step(&r, &body), Err("CONFIRM_REQUIRED"));
        assert!(records_of(&r, "old").is_empty());
    }

    #[test]
    fn history_rollback_matches_native_run_and_checkout_not_imported_metadata() {
        let mut room = json!({"nativeRun":{"id":"current","batch":"c","status":"done"},
            "history":[{"id":"other","checkpoint":{"id":"b"}},{"id":"older","checkpoint":{"id":"b"}},{"id":"gone","checkpoint":{"id":"expired"}}],
            "nativeCheckpoints":[{"id":"checkpoint","batch":"b","runId":"older","index":0,"changes":[{"path":"a","undone":false}]}]});
        let mut view = rows(&room["history"]).to_vec();
        filter_checkpoints(&room, &mut view);
        assert!(view[0]["checkpoint"].is_null() && view[2]["checkpoint"].is_null());
        assert_eq!(view[1]["checkpoint"]["id"], "b");
        assert_eq!(view[1]["undo"]["files"], 1);
        assert!(records_of(&room, "other").is_empty());
        room["history"][1]["worktree"] = json!("/foreign");
        assert!(records_of(&room, "older").is_empty());
        room["history"][1]["worktree"] = Value::Null;

        let mut records = records_of(&room, "older");
        records[0]["changes"][0]["undone"] = json!(true);
        let current = room["nativeRun"].clone();
        mark(&mut room, &records, &[(0, 0)], false, true).unwrap();
        assert_eq!(room["nativeRun"], current);
        let mut view = rows(&room["history"]).to_vec();
        filter_checkpoints(&room, &mut view);
        // No longer offered as an undo, but it can still come back.
        assert!(view[1]["checkpoint"].is_null());
        assert_eq!(view[1]["undo"]["undone"], 1);
        assert_eq!(records_of(&room, "older").len(), 1);
    }

    #[test]
    fn a_run_is_taken_back_only_when_nothing_of_the_agent_is_left() {
        let mut run = json!({"status":"done","stage":"done","error":null,
            "steps":[{"status":"done"},{"status":"done"},{"status":"done"}]});
        let before = run.clone();
        settle(&mut run, &[("r/0".into(), 1)], false, false).unwrap();
        assert_eq!(run["status"], "done");
        settle(&mut run, &[("r/1".into(), 1)], false, true).unwrap();
        assert_eq!(run["error"], "RESTORED");
        let statuses = |run: &Value| -> Vec<Value> {
            rows(&run["steps"])
                .iter()
                .map(|s| s["status"].clone())
                .collect()
        };
        assert_eq!(statuses(&run), ["done", "waiting", "waiting"]);
        settle(&mut run, &[("r/0".into(), 1)], true, false).unwrap();
        assert_eq!(run["status"], "done");
        settle(&mut run, &[("r/1".into(), 1)], true, false).unwrap();
        assert_eq!(run, before);
    }

    #[tokio::test]
    async fn one_file_taken_back_does_not_take_back_the_run() {
        // The files that the agent's tools name. A script made the others.
        let cases = [
            (&[][..], "a.txt", "REVIEW_BLOCKED"),
            (&[], "a.txt", ""),
            (&["a.txt"], "a.txt", "REVIEW_BLOCKED"),
        ];
        for (named, picked, error) in cases {
            let lab = Lab::new(&[("a.txt", "one\n"), ("b.txt", "one\n")]).await;
            let status = if error.is_empty() { "done" } else { "failed" };
            let error = Some(error).filter(|error| !error.is_empty());
            let run = json!({"id":"run","batch":"b","classic":true,"write":true,"status":status,
                "error":error,"steps":[{"role":"work","write":true,"status":"done"}]});
            lab.run(run.clone());
            let files = ["a.txt", "b.txt", "c.txt"];
            lab.step(&files.map(|path| (path, "agent\n")), named).await;
            let undo = |files: &[&str]| json!({"runId":"run","files":files});
            lab.post("rollback", undo(&[picked])).await.unwrap();
            let now = lab.room()["nativeRun"].take();
            assert_eq!(
                (&now["status"], &now["error"]),
                (&run["status"], &run["error"]),
                "{named:?}"
            );
            // Nothing of the run is left.
            lab.post("rollback", undo(&["b.txt", "c.txt"]))
                .await
                .unwrap();
            assert_eq!(lab.room()["nativeRun"]["error"], "RESTORED");
            let redo = json!({"runId":"run","files":["c.txt"],"redo":true});
            lab.post("rollback", redo).await.unwrap();
            let now = lab.room()["nativeRun"].take();
            assert_eq!(now["status"], run["status"], "{named:?}");
        }
    }

    #[tokio::test]
    async fn a_file_with_another_name_is_listed_with_its_other_half() {
        let lab = Lab::new(&[("a.md", "guide\n"), ("b.md", "other\n"), ("c.txt", "")]).await;
        lab.run(
            json!({"id":"run","batch":"b","classic":true,"write":true,"status":"done",
            "steps":[{"role":"work","write":true,"status":"done"}]}),
        );
        let work = || {
            for name in ["a.md", "b.md", "c.txt"] {
                std::fs::remove_file(lab.project.join(name)).unwrap();
            }
            // The text of the second one is a new one, and nothing tells two
            // empty files apart.
            lab.write(&[
                ("new-a.md", "guide\n"),
                ("new-b.md", "else\n"),
                ("new-c.txt", ""),
            ]);
        };
        lab.step_by(&["new-a.md"], work).await;
        let list = lab.get("rollback", "runId=run").await.unwrap();
        let named = |path: &str| {
            let row = rows(&list["files"]).iter().find(|row| row["path"] == path);
            let row = row.unwrap();
            (row["renamedFrom"].clone(), row["renamedTo"].clone())
        };
        assert_eq!(named("a.md"), (Value::Null, json!("new-a.md")));
        assert_eq!(named("new-a.md"), (json!("a.md"), Value::Null));
        for path in ["b.md", "new-b.md", "c.txt", "new-c.txt"] {
            assert_eq!(named(path), (Value::Null, Value::Null), "{path}");
        }

        // After an undo the two names still belong together.
        let undo = json!({"runId":"run","files":["a.md","new-a.md"]});
        lab.post("rollback", undo).await.unwrap();
        let list = lab.get("rollback", "runId=run").await.unwrap();
        let undone: Vec<_> = rows(&list["files"])
            .iter()
            .filter(|row| row["undone"] == true)
            .map(|row| (&row["path"], &row["renamedFrom"], &row["same"]))
            .collect();
        assert_eq!(
            undone,
            [
                (&json!("a.md"), &Value::Null, &json!(true)),
                (&json!("new-a.md"), &json!("a.md"), &json!(true)),
            ]
        );
    }

    #[tokio::test]
    async fn a_file_with_another_name_and_text_shows_only_what_is_new() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let new = old.replace('5', "five");
        let lab = Lab::new(&[("a.txt", old)]).await;
        lab.run(
            json!({"id":"run","batch":"b","classic":true,"write":true,"status":"done",
            "steps":[{"role":"work","write":true,"status":"done"}]}),
        );
        let work = || {
            std::fs::remove_file(lab.project.join("a.txt")).unwrap();
            lab.write(&[("b.txt", &new)]);
        };
        lab.step_by(&["b.txt"], work).await;
        let list = lab.get("rollback", "runId=run").await.unwrap();
        let row = &rows(&list["files"])[1];
        assert_eq!(
            [
                &row["path"],
                &row["renamedFrom"],
                &row["same"],
                &row["added"],
                &row["removed"]
            ],
            [
                &json!("b.txt"),
                &json!("a.txt"),
                &json!(false),
                &json!(1),
                &json!(1)
            ]
        );
        let shown = lab.get("diff", "runId=run&path=b.txt&from=a.txt").await;
        let shown = shown.unwrap();
        assert!(shown["content"].as_str().unwrap().contains("\n-5\n+five\n"));
        assert_eq!(shown["changedSince"], false);
        // Somebody writes the old name again. That half is another file now.
        lab.write(&[("a.txt", "mine\n")]);
        let shown = lab.get("diff", "runId=run&path=b.txt&from=a.txt").await;
        assert_eq!(shown.unwrap()["changedSince"], true);
    }

    #[tokio::test]
    async fn a_new_file_of_a_run_that_can_be_run_says_so() {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt};
        let lab = Lab::new(&[("old.sh", "one\n")]).await;
        lab.run(
            json!({"id":"run","batch":"b","classic":true,"write":true,"status":"done",
            "steps":[{"role":"work","write":true,"status":"done"}]}),
        );
        let names = ["new.sh", "data.bin", "old.sh", "plain.txt"];
        let work = || {
            lab.write(&names.map(|name| (name, if name == "data.bin" { "\0" } else { "two\n" })));
            for name in &names[..3] {
                let path = lab.project.join(name);
                std::fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
            }
        };
        lab.step_by(&names, work).await;
        let told = async || {
            let mut told = Vec::new();
            for name in names {
                let query = format!("runId=run&path={name}");
                let shown = lab.get("diff", &query).await.unwrap();
                told.push(shown["program"] == true);
            }
            told
        };
        // For a file that was there before, the text of the change says it.
        assert_eq!(told().await, [true, true, false, false]);
        let off = ["config", "core.fileMode", "false"];
        git::git(&lab.project, &off).await.unwrap();
        assert_eq!(told().await, [false; 4]);
    }

    #[tokio::test]
    async fn a_file_that_the_terminal_put_back_is_not_the_result_of_the_run_any_more() {
        let lab = Lab::new(&[("a.txt", "one\n")]).await;
        lab.run(
            json!({"id":"run","batch":"b","classic":true,"write":true,"status":"done",
            "steps":[{"role":"work","write":true,"status":"done"}]}),
        );
        lab.step(
            &[("a.txt", "two\n"), ("b.txt", "new\n")],
            &["a.txt", "b.txt"],
        )
        .await;
        let told = async || {
            let list = lab.get("rollback", "runId=run").await.unwrap();
            let shown = lab.get("diff", "runId=run&path=a.txt").await.unwrap();
            let mut told: Vec<_> = rows(&list["files"])
                .iter()
                .map(|row| row["asBefore"] == true)
                .collect();
            told.push(shown["asBefore"] == true);
            told
        };
        assert_eq!(told().await, [false, false, false]);
        lab.write(&[("a.txt", "one\n")]);
        assert_eq!(told().await, [true, false, true]);
        std::fs::remove_file(lab.project.join("b.txt")).unwrap();
        assert_eq!(told().await, [true, true, true]);
        lab.write(&[("a.txt", "mine\n")]);
        assert_eq!(told().await, [false, true, false]);
    }

    #[tokio::test]
    async fn a_file_names_the_commits_that_hold_it_until_they_are_gone() {
        let lab = Lab::new(&[("a.txt", "one\n"), ("b.txt", "one\n")]).await;
        let run = json!({"id":"run","batch":"b","classic":true,"write":true,"status":"done",
            "steps":[{"role":"work","write":true,"status":"done"}]});
        lab.run(run);
        lab.step(
            &[("a.txt", "agent\n"), ("b.txt", "agent\n")],
            &["a.txt", "b.txt"],
        )
        .await;
        git::git(&lab.project, &["commit", "-qm", "work", "--", "a.txt"])
            .await
            .unwrap();
        let sha = git::git(&lab.project, &["rev-parse", "HEAD"])
            .await
            .unwrap();
        lab.committed(sha.trim());
        let commits = async || {
            let list = lab.get("rollback", "runId=run").await.unwrap();
            let files = rows(&list["files"]).iter();
            files.map(|row| row["commits"].clone()).collect::<Vec<_>>()
        };
        assert_eq!(commits().await, [json!([sha.trim()]), json!([])]);
        let back = ["reset", "-q", "--hard", "HEAD~1"];
        git::git(&lab.project, &back).await.unwrap();
        assert_eq!(commits().await, [json!([]), json!([])]);
    }

    #[tokio::test]
    async fn files_saved_during_an_undo_are_named_and_nothing_else_is_left_behind() {
        let names = ["a.txt", "b.txt", "c.txt"];
        let lab = Lab::new(&names.map(|path| (path, "one\n"))).await;
        lab.run(
            json!({"id":"run","batch":"b","classic":true,"write":true,"status":"done",
            "steps":[{"role":"work","write":true,"status":"done"}]}),
        );
        lab.step(&names.map(|path| (path, "agent\n")), &names).await;
        // The first two are back already.
        let mine = lab.project.clone();
        undo::interfere(&lab.project, "c.txt", move || {
            crate::studio::classic::devtools::lab_tests::write(&mine, &[("b.txt", "mine\n")]);
            crate::studio::classic::devtools::lab_tests::write(&mine, &[("c.txt", "mine\n")]);
        });
        let undo = |files: &[&str]| json!({"runId":"run","files":files});
        let refused = refusal::scope(lab.post("rollback", undo(&names))).await;
        let (code, details) = refused.unwrap_err();
        assert_eq!(code, "UNDO_CONFLICT");
        let named = ("paths", json!([{"path":"b.txt"},{"path":"c.txt"}]));
        assert_eq!(details, [named]);
        let text = |path: &str| std::fs::read_to_string(lab.project.join(path)).unwrap();
        assert_eq!(names.map(text), ["agent\n", "mine\n", "mine\n"]);
        // Only the files of the project are left there, and the session tells
        // where the earlier content of the one that stays is.
        let mut found: Vec<_> = std::fs::read_dir(&lab.project)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        found.sort();
        assert_eq!(found, [".git", "a.txt", "b.txt", "c.txt"]);
        assert!(undo::Exchange::leftovers(&lab.data()).is_empty());
        let room = lab.room();
        let said = room["messages"][0]["text"].as_str().unwrap();
        assert!(said.contains("앱 데이터 폴더의 recovery/"), "{said}");
        assert!(said.ends_with("해당 파일: b.txt"), "{said}");
        lab.post("rollback", undo(&["a.txt"])).await.unwrap();
        assert_eq!(text("a.txt"), "one\n");
    }

    #[tokio::test]
    async fn a_run_is_taken_back_although_a_file_of_the_user_stays() {
        // Nothing waits for an answer, so what is left may be the user's own.
        for (status, error) in [("done", Value::Null), ("stopped", json!("STOPPED"))] {
            let lab = Lab::new(&[("a.txt", "one\n"), ("mine.md", "one\n")]).await;
            lab.run(
                json!({"id":"run","batch":"b","classic":true,"write":true,"status":status,
                "error":error,"steps":[{"role":"work","write":true,"status":"done"}]}),
            );
            lab.step(&[("a.txt", "agent\n"), ("mine.md", "two\n")], &["a.txt"])
                .await;
            let undo = json!({"runId":"run","files":["a.txt"]});
            lab.post("rollback", undo).await.unwrap();
            assert_eq!(lab.room()["nativeRun"]["error"], "RESTORED", "{status}");
        }
    }

    /// The state on the card, its actions and what it says about the rest.
    fn card(lab: &Lab) -> (Value, Vec<Value>, bool) {
        let result = lab.view()["run"]["outcome"].take();
        let actions = rows(&result["actions"]).iter().map(|a| a["id"].clone());
        let notes = rows(&result["notes"]).iter().filter_map(Value::as_str);
        let told = notes
            .filter(|note| note.contains("기록이 없습니다"))
            .count()
            == 1;
        (result["state"].clone(), actions.collect(), told)
    }

    #[tokio::test]
    async fn files_that_stay_keep_their_actions_when_the_run_is_taken_back() {
        let lab = Lab::new(&[("a.txt", "one\n"), ("b.txt", "one\n")]).await;
        let files = ["a.txt", "b.txt", "c.txt"];
        let row = |path: &&str| json!({"path":path,"status":"M","added":1,"removed":1});
        let run = json!({"id":"run","batch":"b","classic":true,"mode":"work","write":true,
            "status":"done","error":null,"facts":{"files":files.iter().map(row).collect::<Vec<_>>(),
                "count":3,"commits":[],"uncommitted":3,"left":files},
            "steps":[{"role":"work","write":true,"status":"done"}]});
        lab.run(run.clone());
        // One file was changed with a tool, and the others by a script.
        lab.step(&files.map(|path| (path, "agent\n")), &["a.txt"])
            .await;
        let all = ["view_changes", "commit", "undo"].map(Value::from).to_vec();
        assert_eq!(card(&lab), (json!("done"), all.clone(), false));
        let undo = |files: &[&str]| json!({"runId":"run","files":files});
        lab.post("rollback", undo(&["a.txt"])).await.unwrap();
        assert_eq!(card(&lab), (json!("reverted"), all.clone(), true));
        let shown = lab.view()["run"]["outcome"].take();
        assert_eq!(shown["files"]["count"], 2);
        assert!(
            rows(&shown["actions"])
                .iter()
                .all(|a| a["primary"] == false)
        );
        // The same on its card among the earlier runs, without the commit.
        lab.go_on();
        let entry = lab.view()["history"][0]["outcome"].take();
        assert_eq!(entry["state"], "reverted");
        assert_eq!(rows(&entry["actions"]).len(), 2);
        assert_eq!(entry["notes"], shown["notes"]);
        // Nothing is left to look at or to take back.
        lab.run(run);
        lab.step(&files.map(|path| (path, "again\n")), &["a.txt"])
            .await;
        lab.post("rollback", undo(&files)).await.unwrap();
        assert_eq!(card(&lab), (json!("reverted"), Vec::new(), false));
    }

    #[tokio::test]
    async fn a_finding_ends_with_the_file_it_is_about() {
        // The user saved the second file, or a script of the agent wrote it.
        let about = "src/a.txt 1행: 할인이 두 번 적용됩니다.";
        let found = |text: &str| json!({"scope":"r1","evidence":text});
        for (finding, evidence, settled) in [
            (found(about), about, true),
            // Not every agent keeps to the form of a report.
            (json!(about), about, true),
            (json!({}), about, true),
            (json!({}), "", false),
            (found(about), "할인이 두 번 적용됩니다.", false),
            (found("src/a.txt와 b.txt의 합계가 다릅니다."), about, false),
            (json!("src/b.txt가 비어 있습니다."), about, false),
        ] {
            let lab = Lab::new(&[("src/a.txt", "one\n"), ("src/b.txt", "one\n")]).await;
            let run = json!({"id":"run","batch":"b","classic":true,"mode":"work","write":true,
                "status":"failed","error":"REVIEW_BLOCKED","requirements":[{"id":"r1","criterion":"합계"}],
                "steps":[{"stepId":"edit","role":"work","write":true,"status":"done"},
                    {"stepId":"review","role":"review","status":"failed","error":"REVIEW_BLOCKED"}]});
            lab.run(run.clone());
            lab.reviewed(
                json!({"id":"m","author":"claude","text":"고칠 점이 있습니다.",
                "runId":"run","nativeBatch":"b","nativeStep":"review",
                "nativeFindings":[finding],
                "nativeChecks":[{"id":"r1","basis":"diff","status":"failed","evidence":evidence}]}),
            );
            let files = [("src/a.txt", "agent\n"), ("src/b.txt", "mine\n")];
            lab.step(&files, &["src/a.txt"]).await;
            assert_eq!(card(&lab).0, "needs_fix");
            let undo = json!({"runId":"run","files":["src/a.txt"]});
            lab.post("rollback", undo).await.unwrap();
            let (state, actions, told) = card(&lab);
            if settled {
                assert_eq!((state, told), (json!("reverted"), true));
                // Nobody has found the rest to be right.
                assert!(!actions.contains(&json!("commit")), "{actions:?}");
                assert!(actions.contains(&json!("undo")), "{actions:?}");
            } else {
                assert_eq!((state, told), (json!("needs_fix"), false), "{finding}");
            }
            let redo = json!({"runId":"run","files":["src/a.txt"],"redo":true});
            lab.post("rollback", redo).await.unwrap();
            assert_eq!(card(&lab).0, "needs_fix");
            assert_eq!(lab.room()["nativeRun"]["steps"], run["steps"]);
        }
    }

    #[tokio::test]
    async fn a_file_that_comes_back_later_is_on_its_card_again() {
        let row = |path: &str, added| json!({"path":path,"status":"M","added":added,"removed":1});
        // In the project itself, and in a private copy that was merged.
        for copied in [false, true] {
            let lab = Lab::new(&[("a.txt", "one\n"), ("b.txt", "one\n")]).await;
            let mut run = json!({"id":"run","batch":"b","classic":true,"mode":"work","write":true,
                "status":"done","facts":{"files":[row("a.txt",3),row("b.txt",4)],"count":2,
                    "added":7,"removed":2},
                "steps":[{"role":"work","write":true,"status":"done"}]});
            if copied {
                let file = |path| json!({"path":path,"before":"","after":" M"});
                run["isolated"] = json!(true);
                run["merge"] = json!({"head":"x","changed":true});
                run["mergedChanges"] = json!({"kind":"git","files":[file("a.txt"),file("b.txt")]});
            }
            lab.run(run);
            let files = ["a.txt", "b.txt"];
            lab.step(&files.map(|path| (path, "agent\n")), &files).await;
            let whole = lab.view()["run"].take();
            assert_eq!(whole["outcome"]["files"]["count"], 2, "{copied}");
            let undo = json!({"runId":"run","files":["a.txt"]});
            lab.post("rollback", undo).await.unwrap();
            let less = lab.view()["run"].take();
            assert_eq!(less["outcome"]["files"]["added"], 4);
            lab.go_on();
            let listed = |run: &Value| {
                let room = lab.room();
                let entry = &rows(&room["history"])[0];
                let there = workflow::changed(&room, entry).map(str::to_owned);
                let mut paths: Vec<_> = there.collect();
                paths.sort();
                let shown = |run: &Value| {
                    let files = rows(&run["changes"]["files"]).iter();
                    let mut paths: Vec<_> = files.map(|f| f["path"].clone()).collect();
                    paths.sort_by_key(Value::to_string);
                    json!(paths)
                };
                let view = lab.view();
                let earlier = &rows(&view["history"])[0];
                assert_eq!(earlier["id"], "run");
                assert_eq!(shown(earlier), json!(paths));
                assert_eq!(shown(earlier), shown(run), "{copied}");
                assert_eq!(earlier["outcome"]["files"], run["outcome"]["files"]);
                assert_eq!(earlier["outcome"]["state"], "done");
                paths.len()
            };
            assert_eq!(listed(&less), 1);
            let redo = json!({"runId":"run","files":["a.txt"],"redo":true});
            lab.post("rollback", redo).await.unwrap();
            assert_eq!(listed(&whole), 2);
        }
    }

    #[test]
    fn files_nobody_claims_are_marked_for_a_second_look() {
        let mut one = record(
            "r",
            "b",
            json!([
                {"path":"a.js","undone":false,"touched":true},
                {"path":"mine.md","undone":false,"touched":false},
                {"path":"gone.js","undone":true,"touched":true}
            ]),
        );
        one["skipped"] = json!(1);
        assert_eq!(
            summary(&[one]),
            json!({"files":2,"maybeMine":1,"undone":1,"partial":true})
        );
        // An older record says nothing about who changed a file.
        let old = record("r", "b", json!([{"path":"a.js","undone":false}]));
        assert_eq!(summary(std::slice::from_ref(&old))["maybeMine"], 0);
        let mut silent = old;
        silent["attributed"] = json!(false);
        assert_eq!(summary(&[silent])["maybeMine"], 1);
    }

    #[test]
    fn a_list_of_files_tells_which_ones_nobody_claims() {
        let changes = json!([
            {"path":"a.js","undone":false,"touched":true},
            {"path":"mine.md","undone":false,"touched":false},
            {"path":"back.md","undone":true,"touched":false}
        ]);
        let one = record("run", "b", changes);
        let run = json!({"id":"run","batch":"b","steps":[{}]});
        let room = json!({"nativeRun":run,"nativeCheckpoints":[one]});
        let files = json!([{"path":"a.js","maybeMine":true},{"path":"mine.md"},{"path":"back.md"}]);
        let mut view = vec![json!({"id":"run","checkpoint":{"id":"b"},"changes":{"files":files}})];
        filter_checkpoints(&room, &mut view);
        assert_eq!(
            view[0]["changes"]["files"],
            json!([{"path":"a.js"},{"path":"mine.md","maybeMine":true},{"path":"back.md"}])
        );
    }

    #[test]
    fn a_reviewer_hears_of_a_file_that_left_no_record() {
        let mut room = json!({"nativeRun":{"id":"run","batch":"b",
            "lost":[{"path":".env","reason":"secret","hidden":true}],"lostCount":1}});
        let named = |room: &Value| -> Vec<Value> {
            notable(room)
                .iter()
                .map(|row| row["path"].clone())
                .collect()
        };
        assert_eq!(named(&room), [".env"]);
        // Once, if a record names it as well.
        let mut one = record("r", "b", json!([{"path":"a.js","undone":false}]));
        one["skipped"] = json!(2);
        one["lost"] = json!(1);
        one["unrecorded"] = json!([{"path":".env"},{"path":"data","unsure":true}]);
        room["nativeCheckpoints"] = json!([one, one]);
        assert_eq!(named(&room), [".env", "data"]);
        let records = records_of(&room, "run");
        assert_eq!(lost(&room, &records).count(), 1);
        // An earlier run only has its records.
        room["nativeRun"] = json!({"id":"next","batch":"c","lost":[{"path":"x"}],"lostCount":1});
        assert_eq!(lost(&room, &records).rows()[0]["path"], ".env");
    }

    #[test]
    fn a_selection_names_files_and_is_never_empty() {
        assert_eq!(named_paths(&json!(null)), Ok(None));
        let one = Some(BTreeSet::from(["a".to_owned()]));
        assert_eq!(named_paths(&json!(["a", "a"])), Ok(one));
        for files in [json!([]), json!("a"), json!([1])] {
            assert_eq!(named_paths(&files), Err("INVALID_INPUT"));
        }
    }
}
