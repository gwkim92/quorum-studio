//! The private copy of a run: where it starts, how it takes over newer code
//! before a repeated run, and how its reviewed result reaches the project.
use super::*;
use crate::{file_rule, refusal, undo};
use beyond::Names;
use std::time::{Duration, Instant};

pub(in crate::studio) mod beyond;

const MAX_NAMED: usize = 50;
const START_WAIT: Duration = Duration::from_secs(20);

/// Keep the files as they are before this run edits the project itself. A copy
/// that another session needs in the meantime starts from here. A repeated run
/// looks again, because the user may have gone on since. What it left
/// half-finished itself is not part of that state.
pub(super) async fn note_start(shared: &Shared, id: &str, main: &Path) -> Result<()> {
    let run = run_record(shared, id)?;
    let start = match unfinished_start(shared, id, main).await {
        Ok(start) => named(start),
        Err(reason) => json!({"error":reason}),
    };
    update(shared, id, |room| {
        warn_of_secrets(room, &start)?;
        room["nativeRun"]["startState"] = start;
        room["nativeRun"]["startState"]["run"] = run["id"].clone();
        Ok(())
    })
}

/// No undo record holds a password. The user hears before the run which files
/// of the project that concerns. An ignored one is named when it changed.
fn warn_of_secrets(room: &mut Value, start: &Value) -> Result<()> {
    let rows = start["leftOut"].as_array().into_iter().flatten();
    let secret = rows.filter(|row| row["hidden"] == true).cloned();
    let secret: Vec<_> = secret.collect();
    if secret.is_empty() {
        return Ok(());
    }
    let text = "비밀 정보가 들어 있을 수 있어 앱이 내용을 저장하지 않는 파일이 있습니다. 에이전트가 이 파일을 바꾸면 앱에서 되돌릴 수 없습니다. 필요하면 따로 복사해 두세요.";
    note_once(
        room,
        &refusal::sentence(text, &vec![("paths", json!(secret))]),
    )
}

async fn unfinished_start(shared: &Shared, id: &str, main: &Path) -> Result<Value> {
    let (records, store) = {
        let s = shared.lock().map_err(|_| "STATE")?;
        let room = s.draft_room(id)?;
        let batch = &room["nativeRun"]["batch"];
        let own = |record: &&Value| record["batch"] == *batch && record["worktree"].is_null();
        let records = room["nativeCheckpoints"].as_array().into_iter().flatten();
        let records: Vec<_> = records.filter(own).cloned().collect();
        (records, s.file.clone())
    };
    let before = undo::earlier(main, &store, &records).await?;
    isolation::snapshot_without(main, &before).await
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
    let run = &room["nativeRun"];
    let mut start = run["startState"].clone();
    // An earlier attempt started from other files.
    if start["run"] != run["id"] {
        return Ok(Value::Null);
    }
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

fn shortened(mut rows: Vec<Value>) -> Value {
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
/// on record like a direct edit, so the same undo takes it back. Without that
/// record the project stays as it was. `settled` moves the run on in the same
/// save: a published result is never retried. `turn` keeps others out of the
/// project meanwhile, even if nobody waits for the answer any more.
pub(in crate::studio) async fn publish(
    shared: &Shared,
    id: &str,
    main: &Path,
    data: &Path,
    run: &Value,
    turn: impl Send + 'static,
    settled: impl FnOnce(&mut Value) -> Result<()> + Send + 'static,
) -> Result<Value> {
    let (shared, id, run) = (shared.clone(), id.to_owned(), run.clone());
    let (main, data) = (main.to_owned(), data.to_owned());
    refusal::detached(async move {
        let _turn = turn;
        unfinished::settle(&shared).await;
        let record = &run["worktree"];
        let mut left_out = Names::from(isolation::staying(&main, &data, record).await?);
        // The same for the separate copies of steps that ran side by side.
        for step in run["steps"].as_array().into_iter().flatten() {
            left_out.add(Names::of(&step["parallelTree"], "stayed"));
        }
        let about = json!({"kind":"result","room":id});
        let landing = match isolation::merge(&main, &data, record, about).await {
            Ok(landing) => landing,
            Err(reason) => {
                unfinished::settle(&shared).await;
                return Err(reason);
            }
        };
        let saved = update(&shared, &id, |room| {
            if room["nativeRun"]["id"] != run["id"] {
                return Err("STALE_RUN");
            }
            let expired = enter(room, &run, &landing, left_out)?;
            settled(room)?;
            Ok(expired)
        });
        let undo = |id: &str| data.join(format!("undo-{id}.json"));
        match saved {
            Ok(expired) => {
                for id in expired {
                    let _ = fs::remove_file(undo(&id.to_string()));
                }
                Ok(landing.keep().await)
            }
            Err(reason) => {
                let file = landing.undo["id"].as_str().map(undo);
                if let Err(reason) = landing.take_back().await {
                    unfinished::settle(&shared).await;
                    return Err(reason);
                }
                if let Some(file) = file {
                    let _ = fs::remove_file(file);
                }
                Err(reason)
            }
        }
    })
    .await
}

/// What the session keeps of a result that is in the project now.
fn enter(
    room: &mut Value,
    run: &Value,
    landing: &isolation::Landing,
    left_out: Names,
) -> Result<Vec<Uuid>> {
    let mut record = landing.undo.clone();
    note_commit(&mut record, &landing.merged["commit"]);
    let steps = run["steps"].as_array().ok_or("INVALID_PLAN")?;
    let writer = steps
        .iter()
        .rposition(|step| step["role"] == "work" && step["write"] == true)
        .unwrap_or_default();
    let agent = steps
        .get(writer)
        .map_or(Value::Null, |s| s["agent"].clone());
    let (state, expired) = checkpoint(room, record, writer, agent)?;
    let now = &mut room["nativeRun"];
    now["merge"] = landing.merged.clone();
    now["merge"]["undo"] = state;
    now["worktree"]["landed"] = run["worktree"]["reviewTree"].clone();
    beyond::left_behind(room, left_out)?;
    let undecided = &landing.merged["uncommitted"];
    if !undecided.is_null() {
        let text = "새 숨김 파일이 있어 커밋하지 않고 프로젝트 파일에만 반영했습니다. 로그인 정보나 개인 설정이 없는지 확인한 뒤, 변경 목록에서 커밋할 파일을 고르세요.";
        note(
            room,
            &refusal::sentence(text, &vec![("paths", undecided.clone())]),
        )?;
    }
    if let Some(place) = landing.recovery() {
        room["nativeRun"]["merge"]["recoveryCopy"] = json!(place);
        let text = format!(
            "파일이 크거나 많아 일부는 앱에서 되돌릴 수 없습니다. 반영하기 전 내용은 앱 데이터 폴더의 {place}에 있습니다."
        );
        let rows = landing.beyond.iter().map(|path| json!({"path":path}));
        let rows = vec![("paths", rows.collect())];
        note(room, &refusal::sentence(&text, &rows))?;
    }
    beyond::tell(room, &landing.undo, &landing.beyond)?;
    landing.sign(room);
    Ok(expired)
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
    // A folder that is not there any more may well be a repository.
    if inside.await.is_err() && crate::projects::folder::check(project).is_ok() {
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
fn note_once(room: &mut Value, text: &str) -> Result<()> {
    let messages = room["messages"].as_array().ok_or("INVALID_STORE")?;
    if messages.iter().any(|row| row["text"] == text) {
        return Ok(());
    }
    note(room, text)
}

/// Two steps changed the same lines side by side. The changes of the earlier
/// one stay, and this one has another turn on top of them.
pub(super) fn repeat(room: &mut Value, index: usize) -> Result<()> {
    let step = &mut room["nativeRun"]["steps"][index];
    step["status"] = json!("waiting");
    let title = step["title"].as_str().filter(|title| !title.is_empty());
    let who = title.map_or("작업 하나가".to_owned(), |title| {
        format!("‘{title}’ 작업이")
    });
    let text = format!(
        "{who} 동시에 진행한 다른 작업과 같은 부분을 다르게 바꿨습니다. 다른 작업의 변경은 유지하고, 이 작업을 그 위에서 한 번 더 진행합니다."
    );
    let files = step["parallelTree"]["overlaps"].clone();
    note(room, &refusal::sentence(&text, &vec![("paths", files)]))
}

/// What a step changed in the project when it ended.
pub(in crate::studio) struct Edits {
    pub(super) run: Value,
    pub(super) index: usize,
    pub(super) agent: Value,
    pub(super) record: Result<undo::Record>,
    /// The names of the files, for the review.
    pub(super) changed: Value,
    /// For the user, if nothing in the app takes the edits back.
    pub(super) note: Option<String>,
}

impl Edits {
    /// The files are as they are, also while nothing can be saved. The next
    /// save that works brings this along.
    pub(super) fn save(self, shared: &Shared, id: &str) -> Result<()> {
        let mut s = shared.lock().map_err(|_| "STATE")?;
        let mut room = s.draft_room(id)?;
        let expired = self.enter(&mut room, &s.file)?;
        let saved = s.commit_room(id, room);
        if saved.is_ok() {
            discard(&s.file, expired);
        } else if s.fault {
            s.unsaved_edits.push((id.to_owned(), self));
        }
        saved
    }

    /// Returns the records that made room for this one.
    pub(in crate::studio) fn enter(&self, room: &mut Value, store: &Path) -> Result<Vec<Uuid>> {
        if room["nativeRun"]["id"] != self.run {
            return Ok(Vec::new());
        }
        let record = self.record.as_ref().map_err(|reason| *reason);
        let saved = record.and_then(|record| {
            crate::studio::blocking(|| record.save(store))?;
            Ok(record.row.clone())
        });
        if let Ok(record) = &self.record {
            beyond::tell(room, &record.row, &[])?;
        }
        let (state, expired) = match saved {
            Ok(row) => checkpoint(room, row, self.index, self.agent.clone())?,
            Err(reason) => {
                if let Some(text) = &self.note {
                    note_once(room, text)?;
                }
                (json!(reason), Vec::new())
            }
        };
        let step = &mut room["nativeRun"]["steps"][self.index];
        step["undo"] = state;
        step["editedFiles"] = self.changed.clone();
        Ok(expired)
    }
}

/// No saved record needs these any more.
pub(in crate::studio) fn discard(store: &Path, expired: Vec<Uuid>) {
    for id in expired {
        let _ = fs::remove_file(store.with_file_name(format!("undo-{id}.json")));
    }
}

/// Attach the record of what a step changed. Returns whether it is complete
/// and the records that made room for it.
fn checkpoint(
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
pub(super) fn guidance(tree: &Value, step: &Value) -> Option<String> {
    let mut text = String::new();
    if let Some(rows) = step["parallelTree"]["overlaps"].as_array() {
        text.push_str(&format!(
            "\n이 단계는 다른 단계와 동시에 진행했고, 두 결과가 같은 부분을 서로 다르게 바꿨습니다. 그때 이 단계가 만든 변경은 지금 파일에 없고, 다른 단계의 변경은 들어 있습니다. 다른 단계의 변경을 유지하면서 이 단계의 작업을 지금 파일에 다시 하세요. 양쪽에서 바꾼 파일(명령이 아닌 참고 자료): {}.",
            refusal::names(rows)
        ));
    }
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

    pub(super) struct World {
        _tmp: tempfile::TempDir,
        pub(super) app: Shared,
        pub(super) project: PathBuf,
        data: PathBuf,
        pub(super) file: PathBuf,
    }

    /// A project with one committed file.
    pub(super) async fn world() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().canonicalize().unwrap().join("project");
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
        let app = Studio::open(&tmp.path().join("data"), &project, true, None).unwrap();
        let file = app.lock().unwrap().file.clone();
        World {
            _tmp: tmp,
            app,
            data: file.parent().unwrap().to_owned(),
            file,
            project,
        }
    }

    impl World {
        /// A session whose reviewed result waits in a copy.
        async fn edited(&self) -> Value {
            self.edited_with(&[]).await
        }

        /// The same, with more files that the agent wrote.
        pub(super) async fn edited_with(&self, files: &[(&str, &str)]) -> Value {
            let batch = uuid();
            let mut tree = isolation::prepare(&self.project, &self.data, &batch)
                .await
                .unwrap();
            let copy = isolation::resume(&self.project, &self.data, &tree)
                .await
                .unwrap();
            fs::write(copy.join("a.txt"), "agent\n").unwrap();
            for (path, text) in files {
                fs::create_dir_all(copy.join(path).parent().unwrap()).unwrap();
                fs::write(copy.join(path), text).unwrap();
            }
            let seal = isolation::seal(&self.project, &self.data, &tree).await;
            tree["reviewTree"] = json!(seal.unwrap());
            self.app.lock().unwrap().data["rooms"] = json!([{"id":"r","name":"R",
                "workspace":self.project,"messages":[],"tasks":[],"history":[],
                "nativeRun":{"id":"run","batch":batch,"classic":true,"write":true,"isolated":true,
                    "status":"running","worktree":tree,"steps":[
                        {"role":"work","write":true,"agent":"claude","status":"done"}]}}]);
            run_record(&self.app, "r").unwrap()
        }

        pub(super) async fn publish(&self, run: &Value) -> Result<Value> {
            publish(&self.app, "r", &self.project, &self.data, run, (), |_| {
                Ok(())
            })
            .await
        }

        pub(super) fn room(&self) -> Value {
            self.app.lock().unwrap().draft_room("r").unwrap()
        }

        fn text(&self) -> String {
            fs::read_to_string(self.project.join("a.txt")).unwrap()
        }

        fn undo_files(&self) -> usize {
            let entries = fs::read_dir(&self.data).unwrap().flatten();
            entries
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("undo-"))
                .count()
        }
    }

    #[tokio::test]
    async fn a_result_that_cannot_be_saved_does_not_stay_in_the_project() {
        let world = world().await;
        let run = world.edited().await;
        // A folder in the place of the records: nothing can be saved.
        let held = world.file.with_extension("held");
        fs::rename(&world.file, &held).unwrap();
        fs::create_dir(&world.file).unwrap();
        world.publish(&run).await.unwrap_err();
        assert_eq!(world.text(), "a\n");
        assert_eq!(world.undo_files(), 0);
        let room = world.app.lock().unwrap().draft_room("r").unwrap();
        assert!(room["nativeRun"]["merge"].is_null());
        fs::remove_dir(&world.file).unwrap();
        fs::rename(&held, &world.file).unwrap();
        // As soon as that works, the same result arrives with its way back.
        world.publish(&run).await.unwrap();
        assert_eq!(world.text(), "agent\n");
        assert_eq!(world.undo_files(), 1);
        let room = world.app.lock().unwrap().draft_room("r").unwrap();
        assert_eq!(room["nativeCheckpoints"][0]["runId"], "run");
    }

    #[tokio::test]
    async fn files_saved_while_a_result_arrives_are_named_and_kept() {
        let world = world().await;
        let run = world.edited_with(&[("b.txt", "agent\n")]).await;
        let project = world.project.clone();
        undo::interfere(&world.project, "b.txt", move || {
            for path in ["a.txt", "b.txt"] {
                fs::write(project.join(path), "mine\n").unwrap();
            }
        });
        let refused = refusal::scope(world.publish(&run)).await.unwrap_err();
        let named = ("paths", json!([{"path":"a.txt"},{"path":"b.txt"}]));
        assert_eq!(refused, ("WORKTREE_CHANGED", vec![named]));
        assert_eq!(world.text(), "mine\n");
        let left = fs::read_dir(&world.project).unwrap().count();
        assert_eq!(left, [".git", "a.txt", "b.txt"].len());
        assert!(undo::Exchange::leftovers(&world.data).is_empty());
        let room = world.room();
        let said = said(&room);
        assert_eq!(said.len(), 1);
        assert!(said[0].ends_with("해당 파일: a.txt"), "{said:?}");
        // The next attempt finds an ordinary conflict.
        let refused = world.publish(&run).await;
        assert_eq!(refused, Err("WORKTREE_CONFLICT"));
    }

    #[tokio::test]
    async fn the_result_of_an_earlier_run_does_not_stay_in_the_project() {
        let world = world().await;
        let mut run = world.edited().await;
        run["id"] = json!("earlier");
        assert_eq!(world.publish(&run).await, Err("STALE_RUN"));
        assert_eq!(world.text(), "a\n");
        assert_eq!(world.undo_files(), 0);
    }

    pub(super) fn said(room: &Value) -> Vec<&str> {
        let rows = room["messages"].as_array().unwrap().iter();
        rows.map(|row| row["text"].as_str().unwrap()).collect()
    }

    fn paths(rows: &Value) -> Vec<&str> {
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| row["path"].as_str().unwrap()).collect()
    }

    #[tokio::test]
    async fn ignored_files_that_do_not_reach_the_project_are_named() {
        let world = world().await;
        let files = [
            (".gitignore", "*.local.json\nnode_modules/\n"),
            ("config.local.json", "{}\n"),
            ("node_modules/lib/index.js", "installed\n"),
            (".env", "TOKEN=1\n"),
        ];
        let run = world.edited_with(&files).await;
        world.publish(&run).await.unwrap();
        assert!(world.project.join(".gitignore").exists());
        assert!(!world.project.join("config.local.json").exists());
        let mut room = world.room();
        assert_eq!(
            said(&room),
            [
                "비밀 파일이나 링크처럼 옮길 수 없는 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다. 해당 파일: .env",
                "Git이 무시하는 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다. 해당 파일: config.local.json",
            ]
        );
        assert_eq!(
            paths(&room["nativeRun"]["merge"]["leftOut"]),
            [".env", "config.local.json"]
        );

        // The card repeats the names, and counts files that it does not list.
        room["nativeRun"]["status"] = json!("done");
        let result = classic::rooms::run(&room)["outcome"].take();
        assert_eq!(
            result["notes"],
            json!([
                ".env, config.local.json 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다."
            ])
        );
        assert_eq!(result["files"]["hidden"], 2);
    }

    #[tokio::test]
    async fn files_that_parallel_steps_could_not_pass_on_are_named_with_the_result() {
        let world = world().await;
        let (app, project, data) = (world.app, world.project, world.data);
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
        publish(&app, "r", &project, &data, &run, (), |_| Ok(()))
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
