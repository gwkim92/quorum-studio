//! Results that wait in a private copy while their session does something
//! else. The room lists them for the user. It also keeps the records of the
//! runs, so that any of them can become the current one again.
use super::*;

/// What the user sees.
const ROWS: &str = "savedTrees";
/// The complete records, oldest first. No reply contains them.
const RUNS: &str = "nativeKeptRuns";
/// Copies whose session was deleted. A field of the project, not of a room.
pub(super) const LEFT: &str = "nativeCopies";
const RECORDS: usize = 10;
const REQUEST: usize = 240;

/// Why a result waits.
pub(super) const ASKED: &str = "requested";
const REPLACED: &str = "new_request";
const MERGED: &str = "merged";
/// Not a reason: its folder is being cleared out at this moment.
const LEAVING: &str = "discarding";

/// Whether the private copy of an ended run is the only place of its result.
pub(super) fn unfinished(run: &Value) -> bool {
    run["worktree"].is_object()
        && !published(run)
        && matches!(run["status"].as_str(), Some("failed" | "stopped"))
}

fn published(run: &Value) -> bool {
    run["merge"]["head"].is_string()
}

/// The current run and those that were set aside.
pub(super) fn runs(room: &Value) -> impl Iterator<Item = &Value> {
    let kept = room[RUNS].as_array().into_iter().flatten();
    std::iter::once(&room["nativeRun"]).chain(kept)
}

pub(super) fn run_mut<'a>(room: &'a mut Value, run_id: &str) -> Option<&'a mut Value> {
    if room["nativeRun"]["id"] == run_id {
        return room.get_mut("nativeRun");
    }
    let mut kept = present(room, RUNS)?.iter_mut();
    kept.find(|run| run["id"] == run_id)
}

/// The run whose result still waits: the current one, or one set aside.
pub(super) fn waiting<'a>(room: &'a Value, run_id: &str) -> Result<&'a Value> {
    let rows = room[ROWS].as_array().into_iter().flatten();
    if rows
        .into_iter()
        .any(|row| row["runId"] == run_id && row["why"] == LEAVING)
    {
        return Err("BUSY");
    }
    runs(room)
        .find(|run| run["id"] == run_id && unfinished(run))
        .ok_or("STALE_RUN")
}

fn list<'a>(owner: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>> {
    if owner[key].is_null() {
        owner[key] = json!([]);
    }
    owner[key].as_array_mut().ok_or("INVALID_STORE")
}

/// Unlike an index, this adds no empty field to a record without the list.
fn present<'a>(owner: &'a mut Value, key: &str) -> Option<&'a mut Vec<Value>> {
    owner.get_mut(key)?.as_array_mut()
}

fn row(run: &Value, tree: &Value, why: &str) -> Value {
    let request = run["text"].as_str().unwrap_or_default();
    let request: String = request.chars().take(REQUEST).collect();
    json!({"id":tree["id"],"runId":run["id"],"path":tree["path"],"base":tree["base"],
        "at":now(),"request":request,"why":why})
}

fn shelve(room: &mut Value, run: Value, why: &str) -> Result<()> {
    if run["classic"] == true {
        // The history takes the record from its usual place.
        let current = std::mem::replace(&mut room["nativeRun"], run.clone());
        let archived = classic::workflow::archive(room);
        room["nativeRun"] = current;
        archived?;
    }
    mark(room, &run["id"], "kept");
    list(room, ROWS)?.push(row(&run, &run["worktree"], why));
    let runs = list(room, RUNS)?;
    runs.push(run);
    let excess = runs.len().saturating_sub(RECORDS);
    runs.drain(..excess);
    Ok(())
}

/// Let the session go on without this result.
pub(super) fn set_aside(room: &mut Value, run: Value, why: &str) -> Result<()> {
    let text = if why == ASKED {
        "작업 결과를 프로젝트에 반영하지 않고 따로 보관했습니다. 나중에 다시 반영하거나 버릴 수 있습니다."
    } else {
        "이전 요청의 결과를 프로젝트에 반영하지 않고 따로 보관했습니다. 나중에 다시 반영하거나 버릴 수 있습니다."
    };
    let mut said = message("system", text);
    said["runId"] = run["id"].clone();
    list(room, "messages")?.push(said);
    shelve(room, run, why)
}

/// Free the place of the current run for the next one. A question only borrows
/// it: the unfinished result comes back when the answer is there.
pub(super) fn make_way(room: &mut Value, next: &mut Value, write: bool) -> Result<()> {
    classic::workflow::give_back(room)?;
    let run = &room["nativeRun"];
    if unfinished(run) {
        let run = room["nativeRun"].take();
        if write {
            return set_aside(room, run, REPLACED);
        }
        next["pendingWorktreeRun"] = run;
        return Ok(());
    }
    if published(run) && run["merge"]["retained"] != false {
        // Merged, but its folder still holds something of its own.
        let row = row(run, &run["worktree"], MERGED);
        list(room, ROWS)?.push(row);
    }
    if room["nativeRun"]["classic"] == true {
        classic::workflow::archive(room)?;
    }
    Ok(())
}

/// Work that a coordinator started leaves the copy it was told about.
pub(super) fn replace(room: &mut Value, run: Value) -> Result<()> {
    set_aside(room, run, REPLACED)
}

/// Make the run the current one again. The one in its place leaves as if a
/// new request had come.
pub(super) fn take_up(room: &mut Value, run_id: &str) -> Result<()> {
    if room["nativeRun"]["id"] == run_id {
        return Ok(());
    }
    let run = forget(room, run_id).ok_or("STALE_RUN")?;
    make_way(room, &mut Value::Null, true)?;
    // It comes back with everything that happens to it from now on.
    list(room, "history")?.retain(|entry| entry["id"] != run_id);
    room["nativeRun"] = run;
    Ok(())
}

/// Go on with a task that belongs to a result on the list.
pub(super) fn take_up_task(room: &mut Value, task: &Value) -> Result<()> {
    let owns = |run: &&Value| {
        let steps = run["steps"].as_array().into_iter().flatten();
        steps
            .into_iter()
            .any(|step| step["taskId"] == *task && step["status"] != "done")
    };
    let id = runs(room).find(owns).and_then(|run| run["id"].as_str());
    match id.map(str::to_owned) {
        Some(id) => take_up(room, &id),
        None => Ok(()),
    }
}

/// The user gave the result up. It stays on the list while its folder is
/// cleared out, so that nothing is lost if the app ends before.
pub(super) fn leave(room: &mut Value, run_id: &str) -> Result<Leaving> {
    let current = room["nativeRun"]["id"] == run_id;
    if current {
        let run = room["nativeRun"].take();
        shelve(room, run, LEAVING)?;
    }
    let row = list(room, ROWS)?
        .iter_mut()
        .find(|row| row["runId"] == run_id)
        .ok_or("STALE_RUN")?;
    let why = if current {
        json!(ASKED)
    } else {
        row["why"].clone()
    };
    row["why"] = json!(LEAVING);
    Ok(Leaving { current, why })
}

pub(super) struct Leaving {
    current: bool,
    why: Value,
}

impl Leaving {
    /// Its folder could not be cleared out. Everything is as it was before.
    pub(super) fn undo(self, room: &mut Value, run_id: &str) -> Result<()> {
        let rows = list(room, ROWS)?.iter_mut();
        for row in rows.filter(|row| row["runId"] == run_id) {
            row["why"] = self.why.clone();
        }
        if self.current && room["nativeRun"].is_null() {
            take_up(room, run_id)?;
        }
        Ok(())
    }
}

/// Take the result off the list and hand out the record of its run.
pub(super) fn forget(room: &mut Value, run_id: &str) -> Option<Value> {
    if let Some(rows) = present(room, ROWS) {
        rows.retain(|row| row["runId"] != run_id);
    }
    let runs = present(room, RUNS)?;
    let at = runs.iter().position(|run| run["id"] == run_id)?;
    Some(runs.remove(at))
}

/// The session is about to be deleted, its private copies stay. The list of
/// the storage names them from here on.
pub(super) fn leave_behind(data: &mut Value, id: &str) -> Result<()> {
    let room = find(data, id)?;
    let mut left = Vec::new();
    for run in runs(room) {
        let steps = run["steps"].as_array().into_iter().flatten();
        let main = &run["worktree"];
        let trees = steps
            .map(|step| &step["parallelTree"])
            .filter(|tree| tree["removed"] != true)
            .chain((run["merge"]["retained"] != false).then_some(main));
        left.extend(
            trees
                .filter(|tree| tree.is_object())
                .map(|tree| row(run, tree, ASKED)),
        );
    }
    let rows = room[ROWS].as_array().into_iter().flatten();
    let named = |row: &&Value| !left.iter().any(|known| known["id"] == row["id"]);
    let others: Vec<_> = rows.filter(named).cloned().collect();
    left.extend(others);
    let name = room["name"].clone();
    for row in &mut left {
        row["room"] = name.clone();
    }
    if !left.is_empty() {
        list(data, LEFT)?.extend(left);
    }
    Ok(())
}

/// Say in the history what became of a result: `kept` or `discarded`.
pub(super) fn mark(room: &mut Value, run_id: &Value, fate: &str) {
    let history = present(room, "history").into_iter().flatten();
    for entry in history.filter(|entry| entry["id"] == *run_id) {
        entry["copy"] = json!(fate);
    }
}

/// The list for the screen, with what can be done about each result.
pub(super) fn listed(room: &Value) -> Value {
    let rows = room[ROWS].as_array().into_iter().flatten();
    rows.map(|row| {
        let mut out = json!({});
        for key in ["id", "runId", "path", "at", "request", "why"] {
            out[key] = row[key].clone();
        }
        let run = row["runId"].as_str().map(|id| waiting(room, id));
        out["actions"] = if let Some(Ok(run)) = run {
            let ready = finished(run);
            out["unfinished"] = json!(!ready);
            let on = if ready { "merge_retry" } else { "resume" };
            json!([{"id":on,"primary":true},{"id":"discard_copy","primary":false}])
        } else {
            json!([])
        };
        out
    })
    .collect()
}

/// All of its work is done. Only the review and the way into the project may
/// be left.
pub(super) fn finished(run: &Value) -> bool {
    run["steps"].as_array().is_some_and(|steps| {
        steps
            .iter()
            .all(|step| step["status"] == "done" || step["role"] == "review")
    })
}

/// Put the lists in order when the app starts. A result leaves them when its
/// folder is gone: only an exact place below this data folder counts, and only
/// a clear answer that nothing is there.
pub(super) fn reopen(data: &mut Value, folder: &Path) {
    let root = folder.join("worktrees");
    let readable = root.symlink_metadata().is_ok_and(|meta| meta.is_dir());
    let gone = |tree: &Value| {
        let path = tree["path"].as_str().map(Path::new);
        path.filter(|path| readable && path.parent() == Some(&root))
            .is_some_and(|path| {
                matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            })
    };
    if let Some(rows) = present(data, LEFT) {
        rows.retain(|row| !gone(row));
    }
    for room in present(data, "rooms").into_iter().flatten() {
        if let Some(rows) = present(room, ROWS) {
            rows.retain(|row| !gone(row));
            for row in rows.iter_mut().filter(|row| row["why"] == LEAVING) {
                row["why"] = json!(ASKED);
            }
        }
        if let Some(runs) = present(room, RUNS) {
            runs.retain(|run| !gone(&run["worktree"]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: &str) -> Value {
        json!({"id":id,"classic":true,"batch":format!("batch-{id}"),"status":"failed","mode":"work",
            "text":format!("request {id}"),"isolated":true,
            "worktree":{"id":format!("batch-{id}"),"path":format!("/data/worktrees/{id}"),"base":"b"},
            "steps":[{"role":"work","write":true,"status":"done"},{"role":"review","status":"failed"}]})
    }
    fn room(current: Value) -> Value {
        json!({"id":"r","messages":[],"tasks":[],"history":[],"nativeRun":current})
    }
    fn free(room: &mut Value) {
        make_way(room, &mut json!({}), true).unwrap();
    }
    fn ids(list: &Value) -> Vec<&str> {
        let rows = list.as_array().into_iter().flatten();
        rows.filter_map(|row| row["runId"].as_str().or(row["id"].as_str()))
            .collect()
    }

    #[test]
    fn a_new_request_takes_the_place_and_the_result_can_come_back() {
        let mut room = room(run("a"));
        free(&mut room);
        assert!(room["nativeRun"].is_null());
        assert_eq!(ids(&room[ROWS]), ["a"]);
        assert_eq!(room[ROWS][0]["why"], "new_request");
        assert_eq!(room[ROWS][0]["request"], "request a");
        assert_eq!(room["history"][0]["copy"], "kept");
        assert_eq!(room["messages"][0]["runId"], "a");
        assert_eq!(waiting(&room, "a").unwrap()["batch"], "batch-a");
        assert_eq!(listed(&room)[0]["unfinished"], false);
        assert_eq!(listed(&room)[0]["actions"][0]["id"], "merge_retry");

        // Another unfinished result is current by now. The two trade places.
        room["nativeRun"] = run("b");
        take_up(&mut room, "a").unwrap();
        assert_eq!(room["nativeRun"]["id"], "a");
        assert_eq!(ids(&room[ROWS]), ["b"]);
        assert_eq!(ids(&room[RUNS]), ["b"]);
        assert_eq!(ids(&room["history"]), ["b"]);
        assert_eq!(take_up(&mut room, "missing"), Err("STALE_RUN"));
    }

    #[test]
    fn a_record_without_history_stays_valid() {
        let mut one = run("a");
        one["classic"] = json!(false);
        let mut room = json!({"id":"r","name":"r","messages":[],"tasks":[],"nativeRun":one});
        free(&mut room);
        assert_eq!(ids(&room[ROWS]), ["a"]);
        quorum_store::validate_data(&json!({"version":1,"rooms":[room]})).unwrap();
    }

    #[test]
    fn a_question_only_borrows_the_place() {
        let mut room = room(run("a"));
        let mut question = json!({"id":"q","classic":true,"status":"done","text":"?"});
        make_way(&mut room, &mut question, false).unwrap();
        assert!(room[ROWS].is_null() && room["nativeRun"].is_null());
        room["nativeRun"] = question;
        // Even if nobody gave the place back, the next request finds it.
        free(&mut room);
        assert_eq!(ids(&room[ROWS]), ["a"]);
        assert_eq!(ids(&room["history"]), ["q", "a"]);
    }

    #[test]
    fn a_finished_run_leaves_only_what_was_not_cleaned_up() {
        let mut done = run("a");
        done["status"] = json!("done");
        let mut one = room(done.clone());
        free(&mut one);
        assert!(one[ROWS].is_null());
        assert_eq!(ids(&one["history"]), ["a"]);
        done["merge"] = json!({"head":"h","retained":true});
        let mut other = room(done);
        free(&mut other);
        assert_eq!(other[ROWS][0]["why"], "merged");
        assert_eq!(other[RUNS], Value::Null);
        assert_eq!(listed(&other)[0]["actions"], json!([]));
    }

    #[test]
    fn a_deleted_session_leaves_the_names_of_its_copies() {
        let mut current = run("a");
        current["steps"][0]["parallelTree"] = json!({"id":"fork","path":"/data/worktrees/fork"});
        current["steps"][1]["parallelTree"] = json!({"id":"gone","removed":true});
        let mut one = room(current);
        one["name"] = json!("이름");
        one[ROWS] = json!([{"id":"old","path":"/data/worktrees/old","base":"b","at":"then"}]);
        let mut other = room(run("b"));
        other["id"] = json!("other");
        other["nativeRun"]["merge"] = json!({"head":"h","retained":false});
        let mut data = json!({"rooms":[one,other]});
        leave_behind(&mut data, "other").unwrap();
        assert!(data[LEFT].is_null());
        leave_behind(&mut data, "r").unwrap();
        let rows = data[LEFT].as_array().unwrap();
        let ids: Vec<_> = rows.iter().map(|row| row["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["fork", "batch-a", "old"]);
        assert!(rows.iter().all(|row| row["room"] == "이름"));
        assert_eq!(rows[1]["request"], "request a");
    }

    #[test]
    fn many_results_keep_their_rows_and_the_newest_records() {
        let mut room = room(Value::Null);
        for n in 0..RECORDS + 2 {
            room["nativeRun"] = run(&format!("{n}"));
            free(&mut room);
        }
        assert_eq!(ids(&room[ROWS]).len(), RECORDS + 2);
        assert_eq!(ids(&room[RUNS]).len(), RECORDS);
        assert!(waiting(&room, "1").is_err() && waiting(&room, "2").is_ok());
        assert_eq!(listed(&room)[1]["actions"], json!([]));
    }

    #[test]
    fn a_task_of_a_result_brings_it_back() {
        let mut one = run("a");
        one["steps"][1]["taskId"] = json!("t");
        let mut room = room(one);
        free(&mut room);
        take_up_task(&mut room, &json!("other")).unwrap();
        assert!(room["nativeRun"].is_null());
        take_up_task(&mut room, &json!("t")).unwrap();
        assert_eq!(room["nativeRun"]["id"], "a");
        assert_eq!(room[ROWS], json!([]));
    }

    #[test]
    fn a_result_that_cannot_be_cleared_out_is_as_it_was() {
        let mut one = room(run("a"));
        let leaving = leave(&mut one, "a").unwrap();
        assert!(one["nativeRun"].is_null());
        assert_eq!(waiting(&one, "a"), Err("BUSY"));
        assert_eq!(listed(&one)[0]["actions"], json!([]));
        leaving.undo(&mut one, "a").unwrap();
        assert_eq!(one["nativeRun"]["id"], "a");
        assert_eq!(one[ROWS], json!([]));

        // The session went on in the meantime.
        let leaving = leave(&mut one, "a").unwrap();
        one["nativeRun"] = json!({"id":"next","status":"running"});
        leaving.undo(&mut one, "a").unwrap();
        assert_eq!(one["nativeRun"]["id"], "next");
        assert_eq!(one[ROWS][0]["why"], ASKED);
        assert!(waiting(&one, "a").is_ok());
    }

    #[test]
    fn a_result_leaves_the_list_only_when_its_own_folder_is_gone() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("worktrees");
        std::fs::create_dir_all(root.join("here")).unwrap();
        let place = |path: &Path| json!({"path":path});
        let mut left = place(&root.join("here"));
        left["why"] = json!(LEAVING);
        let mut stored = json!({"rooms":[{}]});
        stored[LEFT] = json!([place(&root.join("gone"))]);
        let room = &mut stored["rooms"][0];
        room[ROWS] = json!([
            left,
            place(&root.join("gone")),
            place(&root.join("../elsewhere")),
        ]);
        room[RUNS] = json!([{"worktree":place(&root.join("gone"))}]);
        reopen(&mut stored, data.path());
        assert_eq!(stored[LEFT], json!([]));
        let room = &stored["rooms"][0];
        assert_eq!(room[ROWS].as_array().unwrap().len(), 2);
        assert_eq!(room[ROWS][0]["why"], ASKED);
        assert_eq!(room[RUNS], json!([]));
    }
}
