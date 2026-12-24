//! Results that wait in a private copy while their session does something
//! else. The room lists them for the user. It also keeps the records of the
//! runs, so that any of them can become the current one again.
use super::*;
use crate::isolation;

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
/// In the record of a copy: it holds something besides the published result,
/// so only the user can let it go.
pub(super) const UNIQUE: &str = "unique";

/// Whether the private copy of an ended run is the only place of its result.
pub(super) fn unfinished(run: &Value) -> bool {
    run["worktree"].is_object()
        && !published(run)
        && matches!(run["status"].as_str(), Some("failed" | "stopped"))
}

fn published(run: &Value) -> bool {
    run["merge"]["head"].is_string()
}

/// New files of the current result that are in the project but in no commit,
/// because the user has not agreed to them yet.
pub(super) fn uncommitted(room: &Value) -> Option<Value> {
    let run = &room["nativeRun"];
    let records = room["nativeCheckpoints"].as_array().into_iter().flatten();
    let records = records.filter(|record| record["runId"] == run["id"]);
    let undone: Vec<_> = records
        .flat_map(|record| record["changes"].as_array().into_iter().flatten())
        .filter(|change| change["undone"] == true)
        .map(|change| &change["path"])
        .collect();
    let mut rows = run["merge"]["uncommitted"].as_array()?.clone();
    rows.retain(|row| !undone.contains(&&row["path"]));
    (!rows.is_empty()).then(|| json!(rows))
}

/// The user agreed to these files.
pub(super) fn committed(room: &mut Value, paths: &[String]) {
    let rows = room.pointer_mut("/nativeRun/merge/uncommitted");
    if let Some(rows) = rows.and_then(Value::as_array_mut) {
        rows.retain(|row| !paths.iter().any(|path| row["path"] == **path));
    }
}

/// The current run and those that were set aside.
pub(super) fn runs(room: &Value) -> impl Iterator<Item = &Value> {
    let kept = room[RUNS].as_array().into_iter().flatten();
    std::iter::once(&room["nativeRun"]).chain(kept)
}

/// The folders of a run: its own copy and those of parallel steps.
pub(super) fn trees(run: &Value) -> impl Iterator<Item = &Value> {
    let main = (run["merge"]["retained"] != false).then_some(&run["worktree"]);
    let steps = run["steps"].as_array().into_iter().flatten();
    let parallel = steps.map(|step| &step["parallelTree"]);
    main.into_iter()
        .chain(parallel.filter(|tree| tree["removed"] != true))
        .filter(|tree| tree.is_object())
}

fn runs_mut(room: &mut Value) -> impl Iterator<Item = &mut Value> {
    let fields = room.as_object_mut().into_iter().flatten();
    fields.flat_map(|(key, value)| match key.as_str() {
        "nativeRun" => std::slice::from_mut(value),
        RUNS => value.as_array_mut().map_or(&mut [][..], Vec::as_mut_slice),
        _ => &mut [],
    })
}

pub(super) fn run_mut<'a>(room: &'a mut Value, run_id: &str) -> Option<&'a mut Value> {
    runs_mut(room).find(|run| run["id"] == run_id)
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
    let mut row = json!({"id":tree["id"],"runId":run["id"],"path":tree["path"],"base":tree["base"],
        "at":now(),"request":request,"why":why});
    if why == MERGED {
        // The run itself is only in the history from here on.
        row["record"] = tree.clone();
    }
    row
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
    if published(run) {
        // Merged, but not every folder could go.
        let left: Vec<_> = trees(run).map(|tree| row(run, tree, MERGED)).collect();
        if !left.is_empty() {
            list(room, ROWS)?.extend(left);
        }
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
    let why = |run| if published(run) { MERGED } else { ASKED };
    let mut left: Vec<_> = runs(room)
        .flat_map(|run| trees(run).map(move |tree| row(run, tree, why(run))))
        .collect();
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

/// What a private copy on the disk is about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum State {
    /// Its session uses it at this moment.
    Working,
    /// Its result is not in the project yet.
    Waiting,
    /// Its result is in the project.
    Merged,
    /// Nobody can go on with it.
    Left,
}

/// The folders of one result, for the list of the storage.
pub(super) struct Holding {
    pub(super) state: State,
    /// `runId`, `request` and `at`, and the session as `roomId` and `room`.
    pub(super) about: Value,
    pub(super) trees: Vec<Value>,
}

impl Holding {
    fn of_run(room: &Value, run: &Value) -> Option<Self> {
        let trees: Vec<_> = trees(run).cloned().collect();
        let mut about = row(run, trees.first()?, ASKED);
        about["at"] = run["startedAt"].clone();
        let free = |id: &str| waiting(room, id).is_ok();
        let state = match run["status"].as_str() {
            Some("running" | "stopping") => State::Working,
            _ if published(run) => State::Merged,
            _ if run["id"].as_str().is_some_and(free) => State::Waiting,
            // It is being cleared out, or a question borrows its place.
            _ => State::Working,
        };
        Some(Self {
            state,
            about,
            trees,
        })
    }

    fn of_row(row: &Value) -> Self {
        Self {
            state: if row["why"] == MERGED {
                State::Merged
            } else {
                State::Left
            },
            about: row.clone(),
            trees: vec![match &row["record"] {
                Value::Null => row.clone(),
                record => record.clone(),
            }],
        }
    }

    /// It holds something that is nowhere else, as far as the app knows.
    pub(super) fn unique(&self) -> bool {
        self.trees.iter().any(|tree| tree[UNIQUE] != false)
    }

    pub(super) fn holds(&self, id: &str) -> bool {
        self.trees.iter().any(|tree| tree["id"] == id)
    }
}

pub(super) fn holdings(data: &Value) -> Vec<Holding> {
    let rooms = data["rooms"].as_array().into_iter().flatten();
    let left = data[LEFT].as_array().into_iter().flatten();
    rooms
        .flat_map(of_session)
        .chain(left.map(Holding::of_row))
        .collect()
}

fn of_session(room: &Value) -> Vec<Holding> {
    let borrowed = &room["nativeRun"]["pendingWorktreeRun"];
    let runs = runs(room).chain([borrowed]);
    let mut found: Vec<_> = runs.filter_map(|run| Holding::of_run(room, run)).collect();
    for row in room[ROWS].as_array().into_iter().flatten() {
        let id = row["id"].as_str().unwrap_or_default();
        if !found.iter().any(|held| held.holds(id)) {
            found.push(Holding::of_row(row));
        }
    }
    for held in &mut found {
        held.about["roomId"] = room["id"].clone();
        held.about["room"] = room["name"].clone();
    }
    found
}

/// These folders are gone. Nothing in the session may point to them.
pub(super) fn release(room: &mut Value, trees: &[Value]) {
    let gone = |tree: &Value| trees.iter().any(|gone| gone["id"] == tree["id"]);
    if let Some(rows) = present(room, ROWS) {
        rows.retain(|row| !gone(row));
    }
    for run in runs_mut(room) {
        if run["worktree"].is_object() && gone(&run["worktree"]) && published(run) {
            run["merge"]["retained"] = json!(false);
        }
        for step in present(run, "steps").into_iter().flatten() {
            if step["parallelTree"].is_object() && gone(&step["parallelTree"]) {
                step["parallelTree"]["removed"] = json!(true);
            }
        }
    }
    for task in present(room, "tasks").into_iter().flatten() {
        let place = &task["worktree"];
        if place.is_string() && trees.iter().any(|gone| gone["path"] == *place) {
            for key in ["worktree", "pendingIntegration"] {
                task.as_object_mut().map(|task| task.shift_remove(key));
            }
        }
    }
}

/// The same for all sessions, and for copies that belong to none.
pub(super) fn release_everywhere(data: &mut Value, trees: &[Value]) {
    if let Some(rows) = present(data, LEFT) {
        rows.retain(|row| !trees.iter().any(|tree| tree["id"] == row["id"]));
    }
    for room in present(data, "rooms").into_iter().flatten() {
        release(room, trees);
    }
}

/// Remember whether these folders hold something of their own.
fn note_unique(data: &mut Value, trees: &[Value], unique: bool) {
    let note = |tree: &mut Value| {
        if trees.iter().any(|known| known["id"] == tree["id"]) {
            tree[UNIQUE] = json!(unique);
        }
    };
    for row in present(data, LEFT).into_iter().flatten() {
        if let Some(record) = row.get_mut("record") {
            note(record);
        }
    }
    for room in present(data, "rooms").into_iter().flatten() {
        for row in present(room, ROWS).into_iter().flatten() {
            if let Some(record) = row.get_mut("record") {
                note(record);
            }
        }
        for run in runs_mut(room) {
            if run["worktree"].is_object() {
                note(&mut run["worktree"]);
            }
            for step in present(run, "steps").into_iter().flatten() {
                if step["parallelTree"].is_object() {
                    note(&mut step["parallelTree"]);
                }
            }
        }
    }
}

/// Remove the folders of published results that could not go at that moment.
/// Asked at the start and after each run, while nobody waits for it.
pub(crate) async fn tidy(shared: &Shared) {
    let Ok((project, data, left)) = shared.lock().map(|s| {
        let merged = holdings(&s.data)
            .into_iter()
            .filter(|held| s.edits && held.state == State::Merged);
        let trees = merged.flat_map(|held| held.trees);
        // Without a record of its landing, a copy waits for the user.
        let left: Vec<_> = trees
            .filter(|tree| tree[UNIQUE] != true && tree["reviewTree"].is_string())
            .collect();
        (s.project.clone(), s.file.clone(), left)
    }) else {
        return;
    };
    let Some(data) = data.parent().filter(|_| !left.is_empty()) else {
        return;
    };
    let (mut gone, mut unique) = (Vec::new(), Vec::new());
    for tree in left {
        match isolation::cleanup_again(&project, data, &tree).await {
            Ok(()) => gone.push(tree),
            Err("WORKTREE_UNIQUE") => unique.push(tree),
            // The next time may be better.
            Err(_) => {}
        }
    }
    if gone.is_empty() && unique.is_empty() {
        return;
    }
    let Ok(mut s) = shared.lock() else { return };
    let mut next = s.data.clone();
    release_everywhere(&mut next, &gone);
    note_unique(&mut next, &unique, true);
    // Without a save the list only names a folder that is gone by now.
    let _ = s.commit(next);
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
    fn files_that_wait_for_a_commit_are_named_until_they_are_in_one_or_gone() {
        let names = |room: &Value| -> Vec<String> {
            let rows = uncommitted(room).unwrap_or_default();
            let rows = rows.as_array().into_iter().flatten();
            rows.map(|row| row["path"].as_str().unwrap().to_owned())
                .collect()
        };
        let mut room = room(run("a"));
        assert!(uncommitted(&room).is_none());
        let rows = json!([{"path":".mcp.json"},{"path":".tool/a"},{"path":".tool/b"}]);
        room["nativeRun"]["merge"] = json!({"head":"h","uncommitted":rows});
        assert_eq!(names(&room), [".mcp.json", ".tool/a", ".tool/b"]);
        committed(&mut room, &[".tool/a".to_owned(), "other".to_owned()]);
        assert_eq!(names(&room), [".mcp.json", ".tool/b"]);
        let change = json!({"path":".mcp.json","undone":true});
        room["nativeCheckpoints"] = json!([
            {"runId":"a","changes":[change,{"path":".tool/b","undone":false}]},
            {"runId":"other","changes":[{"path":".tool/b","undone":true}]}]);
        assert_eq!(names(&room), [".tool/b"]);
        committed(&mut room, &[".tool/b".to_owned()]);
        assert!(uncommitted(&room).is_none());
        // Nothing is added to a room without such files.
        for plain in [
            json!({"id":"r"}),
            json!({"nativeRun":{"merge":{"head":"h"}}}),
        ] {
            let mut room = plain.clone();
            committed(&mut room, &[".tool/b".to_owned()]);
            assert_eq!(room, plain);
        }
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
        done["worktree"]["reviewTree"] = json!("sealed");
        done["steps"][0]["parallelTree"] = json!({"id":"fork","path":"/data/worktrees/fork"});
        done["steps"][1]["parallelTree"] = json!({"id":"gone","removed":true});
        let mut other = room(done);
        free(&mut other);
        assert_eq!(other[ROWS][0]["why"], "merged");
        assert_eq!(other[RUNS], Value::Null);
        assert_eq!(listed(&other)[0]["actions"], json!([]));
        assert!(listed(&other)[0]["record"].is_null());

        // The next run takes its place. What the app needs to remove the
        // folders later is still there, and what it finds out about them.
        other["nativeRun"] = json!({"id":"next","status":"running"});
        let mut data = json!({"rooms":[other]});
        let copies = |data: &Value| -> Vec<_> {
            let held = holdings(data).into_iter();
            held.map(|held| (held.trees[0]["id"].clone(), held.state, held.unique()))
                .collect()
        };
        assert_eq!(holdings(&data)[0].trees[0]["reviewTree"], "sealed");
        let own = |id: &str| json!([{"id":id}]).as_array().unwrap().clone();
        note_unique(&mut data, &own("batch-a"), true);
        note_unique(&mut data, &own("fork"), false);
        assert_eq!(
            copies(&data),
            [
                (json!("batch-a"), State::Merged, true),
                (json!("fork"), State::Merged, false)
            ]
        );
        // Not even a deleted session makes a published result a lost one.
        leave_behind(&mut data, "r").unwrap();
        data["rooms"] = json!([]);
        assert_eq!(copies(&data).len(), 2);
        assert!(copies(&data).iter().all(|copy| copy.1 == State::Merged));
        release_everywhere(&mut data, &own("fork"));
        assert_eq!(copies(&data).len(), 1);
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
        assert_eq!(ids, ["batch-a", "fork", "old"]);
        assert!(rows.iter().all(|row| row["room"] == "이름"));
        assert_eq!(rows[0]["request"], "request a");
    }

    #[test]
    fn every_copy_is_listed_with_what_can_become_of_it() {
        let mut question = json!({"id":"q","status":"running"});
        question["pendingWorktreeRun"] = run("lent");
        let mut asked = room(question);
        asked["name"] = json!("이름");
        let mut merged = run("merged");
        merged["status"] = json!("done");
        merged["merge"] = json!({"head":"h","retained":true});
        merged["steps"][0]["parallelTree"] = json!({"id":"fork","path":"/data/worktrees/fork"});
        merged["steps"][1]["parallelTree"] = json!({"id":"gone","removed":true});
        asked[RUNS] = json!([run("kept"), merged]);
        asked[ROWS] = json!([
            {"id":"batch-kept","runId":"kept"},
            {"id":"old","runId":"old","why":ASKED},
            {"id":"rest","runId":"rest","why":MERGED}]);
        let mut busy = room(run("busy"));
        busy["nativeRun"]["status"] = json!("running");
        let mut data = json!({"rooms":[asked,busy]});
        data[LEFT] = json!([{"id":"left","room":"지운 세션"}]);

        let listed: Vec<_> = holdings(&data)
            .iter()
            .map(|held| {
                let ids: Vec<_> = held.trees.iter().map(|tree| tree["id"].clone()).collect();
                (json!(ids), held.state, held.about["room"].clone())
            })
            .collect();
        assert_eq!(
            listed,
            [
                (json!(["batch-kept"]), State::Waiting, json!("이름")),
                (
                    json!(["batch-merged", "fork"]),
                    State::Merged,
                    json!("이름")
                ),
                (json!(["batch-lent"]), State::Working, json!("이름")),
                (json!(["old"]), State::Left, json!("이름")),
                (json!(["rest"]), State::Merged, json!("이름")),
                (json!(["batch-busy"]), State::Working, Value::Null),
                (json!(["left"]), State::Left, json!("지운 세션")),
            ]
        );
    }

    #[test]
    fn nothing_points_to_a_folder_that_is_gone() {
        let mut merged = run("a");
        merged["merge"] = json!({"head":"h","retained":true});
        merged["steps"][0]["parallelTree"] = json!({"id":"fork","path":"/data/worktrees/fork"});
        let mut one = room(merged);
        one["tasks"] = json!([
            {"id":"t","worktree":"/data/worktrees/fork","pendingIntegration":true},
            {"id":"other","worktree":"/data/worktrees/other"}]);
        one[ROWS] = json!([{"id":"batch-a","runId":"a"},{"id":"other","runId":"b"}]);
        let trees: Vec<_> = trees(&one["nativeRun"]).cloned().collect();
        let mut data = json!({"rooms":[one]});
        data[LEFT] = json!([{"id":"fork"},{"id":"left"}]);
        release_everywhere(&mut data, &trees);
        assert_eq!(data[LEFT], json!([{"id":"left"}]));
        let one = &data["rooms"][0];
        assert_eq!(ids(&one[ROWS]), ["b"]);
        assert_eq!(one["nativeRun"]["merge"]["retained"], false);
        assert_eq!(
            one["nativeRun"]["steps"][0]["parallelTree"]["removed"],
            true
        );
        assert_eq!(one["tasks"][0], json!({"id":"t"}));
        assert_eq!(one["tasks"][1]["worktree"], "/data/worktrees/other");
        assert_eq!(holdings(&data).len(), 2);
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
