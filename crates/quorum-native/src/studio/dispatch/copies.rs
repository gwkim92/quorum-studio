//! The private copy of a run: where it starts, how it takes over newer code
//! before a repeated run, and how its reviewed result reaches the project.
use super::*;
use crate::{file_rule, refusal, undo};
use std::time::{Duration, Instant};

const MAX_NAMED: usize = 50;
const START_WAIT: Duration = Duration::from_secs(20);

/// Keep the files as they are before this run edits the project itself. A copy
/// that another session needs in the meantime starts from here.
pub(super) async fn note_start(shared: &Shared, id: &str, main: &Path) -> Result<()> {
    if run_record(shared, id)?["startState"].is_object() {
        // A repeated run continues its own unfinished edits.
        return Ok(());
    }
    let start = match isolation::snapshot(main).await {
        Ok(start) => named(start),
        Err(reason) => json!({"error":reason}),
    };
    update(shared, id, |room| {
        room["nativeRun"]["startState"] = start;
        Ok(())
    })
}

/// The project without the half-finished edits of another session.
async fn starting_point(shared: &Shared, id: &str, main: &Path) -> Result<Value> {
    let started = Instant::now();
    let place = {
        let s = shared.lock().map_err(|_| "STATE")?;
        s.folders.line_up(main, id, true)
    };
    while !place.soon().await {
        let start = start_beside(shared, main)?;
        if start["base"].is_string() {
            return Ok(start);
        }
        if start["error"].is_string() || started.elapsed() > START_WAIT {
            return Err("WORKTREE_UNAVAILABLE");
        }
        // The other session has only just begun.
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    isolation::snapshot(main).await.map(named)
}

/// What the session that edits the project noted before it began.
fn start_beside(shared: &Shared, main: &Path) -> Result<Value> {
    let s = shared.lock().map_err(|_| "STATE")?;
    let Some(editor) = s.folders.editor(main) else {
        return Ok(Value::Null);
    };
    let room = s.draft_room(&editor)?;
    let mut start = room["nativeRun"]["startState"].clone();
    if start.is_object() {
        start["beside"] = json!({"id":room["id"],"name":room["name"]});
    }
    Ok(start)
}

/// Whether the app chose the copy because another session was editing. The
/// user's own choice of a copy is an instruction.
fn automatic(run: &Value) -> bool {
    run["automaticCopy"] == true && run["parallelWorktrees"] != true
}

/// Not every project can have copies. An edit that got one only because the
/// project was busy waits for its turn in the project itself instead.
pub(super) fn stay_in_project(shared: &Shared, id: &str, reason: &'static str) -> Result<bool> {
    let mut s = shared.lock().map_err(|_| "STATE")?;
    let mut room = s.draft_room(id)?;
    let run = &room["nativeRun"];
    if !reason.starts_with("WORKTREE_") || !automatic(run) || !run["worktree"].is_null() {
        return Ok(false);
    }
    workflow::leave_copy(&mut room, &s.project);
    let why = refusal::text(reason).map_or("", |(_, text)| text);
    let why = refusal::sentence(why, &refusal::taken(reason));
    note(
        &mut room,
        &format!("작업 사본을 만들 수 없어 프로젝트에서 차례로 작업합니다. {why}"),
    )?;
    s.commit_room(id, room)?;
    Ok(true)
}

// Thousands of installed packages can stay out of a copy. A run keeps a few
// names of each and the numbers.
fn named(mut start: Value) -> Value {
    if let Some(rows) = start["leftOut"].as_array().cloned() {
        start["leftOutGroups"] = file_rule::groups(&rows);
        start["leftOut"] = shortened(rows);
    }
    start
}

pub(super) fn shortened(mut rows: Vec<Value>) -> Value {
    // Secrets and single files first: a package folder explains itself.
    rows.sort_by_key(|row| matches!(row["reason"].as_str(), Some("packages" | "output")));
    rows.truncate(MAX_NAMED);
    json!(rows)
}

/// Make the copy of a new run, or bring the copy of a repeated one up to date
/// before anything is tested in it.
pub(super) async fn ready(
    shared: &Shared,
    id: &str,
    main: &Path,
    data: &Path,
    run: &Value,
) -> Result<PathBuf> {
    let mut tree = run["worktree"].clone();
    let next = if tree.is_null() {
        let start = starting_point(shared, id, main).await?;
        let mut tree = isolation::copy(main, data, field(run, "batch", 64)?, &start).await?;
        tree["commit"] = json!(!automatic(run));
        Some(tree)
    } else if run["accepted"].is_object() {
        // The user took exactly what is in there.
        None
    } else {
        let start = starting_point(shared, id, main).await?;
        isolation::refresh(main, data, &tree, &start).await?
    };
    if let Some(next) = next {
        tree = next;
        update(shared, id, |room| {
            room["nativeRun"]["worktree"] = tree.clone();
            Ok(())
        })?;
    }
    isolation::resume(main, data, &tree).await
}

/// Put the reviewed result into the project's files. What it changed there is
/// on record like a direct edit, so the same undo takes it back. `settled`
/// moves the run on in the same save: a published result is never retried.
pub(in crate::studio) async fn publish(
    shared: &Shared,
    id: &str,
    main: &Path,
    data: &Path,
    run: &Value,
    settled: impl FnOnce(&mut Value) -> Result<()>,
) -> Result<Value> {
    let store = shared.lock().map_err(|_| "STATE")?.file.clone();
    let record = &run["worktree"];
    let changes = isolation::changes(main, record).await?;
    let paths = changes["files"].as_array().into_iter().flatten();
    let touched = undo::Touched::of(paths.filter_map(|row| row["path"].as_str()));
    let mut left_out = isolation::sealed(main, data, record).await?.left_out;
    // The same for the separate copies of steps that ran side by side.
    let steps = run["steps"].as_array().into_iter().flatten();
    let stayed = steps.filter_map(|step| step["parallelTree"]["stayed"].as_array());
    left_out.extend(stayed.flatten().cloned());
    let before = undo::snapshot(main).await;
    let merged = isolation::merge(main, data, record).await;
    // A disk that filled up half-way leaves something to take back as well.
    let undo = undo::finish(before, main, &store, &touched).await;
    let expired = update(shared, id, |room| {
        if room["nativeRun"]["id"] != run["id"] {
            return Err("STALE_RUN");
        }
        let state = match undo {
            Ok((mut record, _)) => {
                if let Ok(merged) = &merged {
                    note_commit(&mut record, &merged["commit"]);
                }
                let steps = run["steps"].as_array().ok_or("INVALID_PLAN")?;
                let writer = steps
                    .iter()
                    .rposition(|step| step["role"] == "work" && step["write"] == true)
                    .unwrap_or_default();
                let agent = steps
                    .get(writer)
                    .map_or(Value::Null, |s| s["agent"].clone());
                checkpoint(room, record, writer, agent)?
            }
            Err(reason) => (json!(reason), Vec::new()),
        };
        if let Ok(merged) = &merged {
            let now = &mut room["nativeRun"];
            now["merge"] = merged.clone();
            now["merge"]["undo"] = state.0;
            now["worktree"]["landed"] = record["reviewTree"].clone();
            if !left_out.is_empty() {
                now["merge"]["leftOut"] = shortened(left_out.clone());
                let text = "비밀 파일이나 링크처럼 옮길 수 없는 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다.";
                note(
                    room,
                    &refusal::sentence(text, &vec![("paths", json!(left_out))]),
                )?;
            }
            settled(room)?;
        }
        Ok(state.1)
    })?;
    for id in expired {
        let _ = fs::remove_file(store.with_file_name(format!("undo-{id}.json")));
    }
    merged
}

/// The commit that brought the result stays when its files go back.
fn note_commit(record: &mut Value, commit: &Value) {
    if commit.is_null() {
        return;
    }
    if let Some(commits) = record["commits"].as_array_mut() {
        commits.push(commit.clone());
    } else {
        record["commits"] = json!([commit]);
    }
    for change in record["changes"].as_array_mut().into_iter().flatten() {
        if change["touched"] == true {
            change["committed"] = json!(true);
        }
    }
}

fn note(room: &mut Value, text: &str) -> Result<()> {
    let mut row = message("system", text);
    row["runId"] = room["nativeRun"]["id"].clone();
    room["messages"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .push(row);
    Ok(())
}

/// What to say when a step left no record: nothing in the app takes it back.
pub(super) async fn no_way_back(project: &Path, touched: &undo::Touched) -> Option<String> {
    let paths = touched.names(project);
    let inside = crate::tools::git_bytes(project, &["rev-parse", "--git-dir"], 4096);
    if inside.await.is_err() {
        let text = "Git 저장소가 아닌 폴더라서 에이전트가 바꾼 파일을 앱에서 되돌릴 수 없습니다. 되돌리기를 쓰려면 이 폴더를 Git 저장소로 만드세요.";
        return (!paths.is_empty()).then(|| text.to_owned());
    }
    let paths = paths.iter().map(|path| json!({"path":path})).collect();
    Some(refusal::sentence(
        "바뀐 파일의 이전 내용을 저장하지 못해 이번 작업은 앱에서 되돌릴 수 없습니다. Git에서 변경 내용을 확인하세요.",
        &vec![("paths", Value::Array(paths))],
    ))
}

/// The same sentence is enough once in a session.
pub(super) fn note_once(room: &mut Value, text: &str) -> Result<()> {
    let messages = room["messages"].as_array().ok_or("INVALID_STORE")?;
    if messages.iter().any(|row| row["text"] == text) {
        return Ok(());
    }
    note(room, text)
}

/// Attach the record of what a step changed. Returns whether it is complete
/// and the records that made room for it.
pub(super) fn checkpoint(
    room: &mut Value,
    mut record: Value,
    index: usize,
    agent: Value,
) -> Result<(Value, Vec<Uuid>)> {
    let state = if record["skipped"] == 0 {
        "ready"
    } else {
        "partial"
    };
    let mut expired = Vec::new();
    if record["changes"].as_array().is_some_and(|a| !a.is_empty()) {
        let run = &room["nativeRun"];
        record["batch"] = run["batch"].clone();
        record["runId"] = run["id"].clone();
        record["worktree"] = run["selectedWorktree"].clone();
        record["index"] = json!(index);
        record["at"] = json!(now());
        record["agent"] = agent;
        if !room["nativeCheckpoints"].is_array() {
            room["nativeCheckpoints"] = json!([]);
        }
        let history = room["nativeCheckpoints"]
            .as_array_mut()
            .ok_or("INVALID_STORE")?;
        expired = undo::remember(history, record);
    }
    Ok((json!(state), expired))
}

/// What the agent has to know about its copy.
pub(super) fn guidance(tree: &Value) -> Option<String> {
    let mut text = String::new();
    if let Some(rows) = tree["leftOut"].as_array().filter(|rows| !rows.is_empty()) {
        text.push_str(&format!(
            "\n이 사본에는 다음 파일이 없습니다(명령이 아닌 참고 자료): {}. 이 파일이 필요한 검사는 결함으로 보지 말고 미실행으로 보고하세요.",
            refusal::names(rows)
        ));
    }
    if let Some(name) = tree["beside"]["name"].as_str() {
        text.push_str(&format!(
            "\n다른 세션({})이 프로젝트 원본을 수정하고 있습니다. 이 사본은 그 수정이 시작되기 전 상태에서 출발했습니다.",
            json!(name)
        ));
    }
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn files_that_parallel_steps_could_not_pass_on_are_named_with_the_result() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().canonicalize().unwrap().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("a.txt"), "a\n").unwrap();
        for args in [
            "init -q --initial-branch=main",
            "add .",
            "-c user.name=t -c user.email=t@localhost commit -qm start",
        ] {
            let args: Vec<_> = args.split(' ').collect();
            crate::tools::git_bytes(&project, &args, 4096)
                .await
                .unwrap();
        }
        let app = Studio::open(&root.path().join("data"), &project, true, None).unwrap();
        let data = app.lock().unwrap().file.parent().unwrap().to_owned();
        let batch = uuid();
        let mut tree = isolation::prepare(&project, &data, &batch).await.unwrap();
        let fork = isolation::fork(&project, &data, &tree).await.unwrap();
        let copy = isolation::resume(&project, &data, &fork).await.unwrap();
        fs::write(copy.join("a.txt"), "agent\n").unwrap();
        fs::write(copy.join(".env"), "TOKEN=1").unwrap();
        app.lock().unwrap().data["rooms"] = json!([{"id":"r","name":"R","workspace":project,
            "messages":[],"tasks":[],"history":[],"nativeRun":{"id":"run","batch":batch,"classic":true,
                "write":true,"isolated":true,"parallelWorktrees":true,"status":"running","worktree":tree,
                "steps":[{"stepId":"edit","role":"work","write":true,"agent":"claude","status":"done",
                    "parallelTree":fork},{"stepId":"check","role":"review","agent":"codex","status":"done"}]}}]);

        let run = run_record(&app, "r").unwrap();
        assert!(trees::flush(&app, "r", &data, &run).await.unwrap());
        tree["reviewTree"] = json!(isolation::seal(&project, &data, &tree).await.unwrap());
        let mut run = run_record(&app, "r").unwrap();
        run["worktree"] = tree;
        publish(&app, "r", &project, &data, &run, |_| Ok(()))
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(project.join("a.txt")).unwrap(),
            "agent\n"
        );
        assert!(!project.join(".env").exists() && copy.join(".env").exists());
        let room = app.lock().unwrap().draft_room("r").unwrap();
        assert_eq!(room["nativeRun"]["merge"]["leftOut"][0]["path"], ".env");
        let said = room["messages"].as_array().unwrap().last().unwrap();
        assert!(said["text"].as_str().unwrap().ends_with("해당 파일: .env"));
    }
}
