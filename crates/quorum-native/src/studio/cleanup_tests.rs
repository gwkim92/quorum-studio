//! Reopen durable cleanup checkpoints without a Git repository or live agents.
use super::*;

fn fixture() -> (tempfile::TempDir, Shared, Value) {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("output.txt"), "published").unwrap();
    let app = Studio::open(&tmp.path().join("data"), &project, true, None).unwrap();
    let data = app.lock().unwrap().file.parent().unwrap().to_owned();
    let trees = data.join("worktrees");
    fs::DirBuilder::new().mode(0o700).create(&trees).unwrap();
    let batch = uuid();
    let child = uuid();
    let room = json!({
        "id":"r","name":"room","messages":[],"outputFiles":["output.txt"],
        "tasks":[{"id":"t","status":"running","messages":[],"worktree":trees.join(&child)}],
        "nativeRun":{
            "id":"run","batch":batch,"classic":true,"mode":"ship","isolated":true,"write":true,
            "status":"running","stage":"cleanup","stopping":true,
            "merge":{"head":"a".repeat(40),"retained":true,"changed":true},
            "worktree":{"id":batch,"path":trees.join(&batch)},
            "steps":[
                {"role":"work","taskId":"t","status":"done",
                 "parallelTree":{"id":child,"parent":batch,"path":trees.join(&child),"integrated":true}},
                {"role":"review","status":"done"}
            ]
        }
    });
    (tmp, app, room)
}

fn save(app: &Shared, room: Value) {
    let mut studio = app.lock().unwrap();
    let mut next = studio.data.clone();
    next["rooms"] = json!([room]);
    studio.commit(next).unwrap();
}

fn reopen(tmp: &tempfile::TempDir) -> Value {
    let app = Studio::open(
        &tmp.path().join("data"),
        &tmp.path().join("project"),
        true,
        None,
    )
    .unwrap();
    app.lock().unwrap().data["rooms"][0].clone()
}

#[test]
fn published_automation_finishes_once_after_both_removals() {
    let (tmp, app, mut room) = fixture();
    {
        let s = app.lock().unwrap();
        room["nativeScheduleScope"] = json!(automation::scope(&s.file, &s.project).unwrap());
    }
    room["nativeRun"]["automationId"] = json!("job");
    room["nativeAutomations"] = json!([{"id":"job","lastStatus":"running"}]);
    save(&app, room);
    drop(app);
    let r = reopen(&tmp);
    let run = &r["nativeRun"];
    assert_eq!(run["status"], "done");
    assert_eq!(run["stage"], "done");
    assert_eq!(run["stopping"], false);
    assert!(run["endedAt"].is_string());
    assert_eq!(run["merge"]["retained"], false);
    assert_eq!(run["steps"][0]["parallelTree"]["removed"], true);
    assert_eq!(r["tasks"][0]["status"], "done");
    assert!(r["tasks"][0].get("worktree").is_none());
    assert_eq!(r["nativeAutomations"][0]["lastStatus"], "done");
    assert_eq!(run["quality"]["ok"], true);
    assert_eq!(run["quality"]["files"][0]["bytes"], 9);
    assert_eq!(r["artifacts"].as_array().unwrap().len(), 1);
    assert_eq!(r["messages"], json!([]));
    fs::write(tmp.path().join("project/output.txt"), "later edit").unwrap();
    let again = reopen(&tmp);
    assert_eq!(again["nativeRun"], *run);
    assert_eq!(again["artifacts"], r["artifacts"]);
}

#[test]
fn published_followup_finishes_before_disarming_and_keeps_existing_copies() {
    let (tmp, app, mut room) = fixture();
    room["nativeRun"]["followupId"] = json!("follow");
    room["followup"] = json!({"id":"follow","status":"started"});
    let parent = PathBuf::from(room["nativeRun"]["worktree"]["path"].as_str().unwrap());
    let child = PathBuf::from(room["tasks"][0]["worktree"].as_str().unwrap());
    for path in [&parent, &child] {
        fs::create_dir(path).unwrap();
        fs::write(path.join("local"), "unverified").unwrap();
    }
    save(&app, room);
    drop(app);
    let r = reopen(&tmp);
    assert_eq!(r["followup"]["status"], "done");
    assert_eq!(r["followup"]["runId"], "run");
    assert_eq!(r["nativeClassicMemoryRun"], "run");
    assert_eq!(r["nativeRun"]["merge"]["retained"], true);
    assert_eq!(r["tasks"][0]["worktree"], json!(child));
    for path in [&parent, &child] {
        assert_eq!(
            fs::read_to_string(path.join("local")).unwrap(),
            "unverified"
        );
    }
}

#[test]
fn retrying_a_failed_save_preserves_unknown_paths_and_unintegrated_children() {
    let (_tmp, app, mut room) = fixture();
    room["nativeRun"]["worktree"]["path"] = json!("other");
    room["nativeRun"]["steps"][0]["parallelTree"]["integrated"] = json!(false);
    save(&app, room);
    let mut s = app.lock().unwrap();
    s.fault = true;
    s.retry_persistence().unwrap();
    let r = &s.data["rooms"][0];
    assert_eq!(r["nativeRun"]["status"], "done");
    assert_eq!(r["nativeRun"]["merge"]["retained"], true);
    assert!(r["tasks"][0]["worktree"].is_string());
    assert_eq!(r["nativeRun"]["quality"]["ok"], true);
}

#[tokio::test]
async fn late_stop_does_not_replace_a_durable_merge_with_a_retryable_failure() {
    let (_tmp, app, room) = fixture();
    save(&app, room);
    let (_stop, rx) = watch::channel(true);
    dispatch::drive(app.clone(), "r".into(), rx).await;
    let s = app.lock().unwrap();
    let r = &s.data["rooms"][0];
    assert_eq!(r["nativeRun"]["status"], "done");
    assert_eq!(r["nativeRun"]["merge"]["retained"], false);
    assert!(r["nativeRun"]["error"].is_null());
    assert_eq!(r["messages"], json!([]));
}

#[tokio::test]
async fn whoever_sees_the_result_can_go_on_at_once() {
    let (tmp, app, room) = fixture();
    save(&app, room);
    let folder = tmp.path().join("project");
    let (turn, next) = {
        let mut s = app.lock().unwrap();
        s.active
            .insert("r".into(), Live::new(watch::channel(false).0));
        let turn = s.folders.line_up(&folder, "r", false);
        assert!(turn.take());
        assert_eq!(s.admit("r", true, None), Err("BUSY"));
        (turn, s.folders.line_up(&folder, "other", false))
    };
    dispatch::finish(&app, "r", Some(true)).await.unwrap();
    // The task that did the work has not ended yet.
    let s = app.lock().unwrap();
    assert_eq!(s.data["rooms"][0]["nativeRun"]["status"], "done");
    assert_eq!(s.admit("r", true, None), Ok(()));
    assert!(next.take());
    drop(turn);
    assert_eq!(s.folders.editor(&folder).as_deref(), Some("other"));
}

#[test]
fn incomplete_publication_is_still_an_interruption() {
    let (_tmp, app, room) = fixture();
    let s = app.lock().unwrap();
    for (stage, head) in [("merging", json!("a".repeat(40))), ("cleanup", Value::Null)] {
        let mut r = room.clone();
        r["nativeRun"]["stage"] = json!(stage);
        r["nativeRun"]["merge"]["head"] = head;
        settle_interrupted(&mut r, "INTERRUPTED", &s.project, &s.file).unwrap();
        assert_eq!(r["nativeRun"]["status"], "stopped");
        assert_eq!(r["nativeRun"]["error"], "INTERRUPTED");
        assert!(r["nativeRun"]["quality"].is_null());
        assert_eq!(r["nativeRun"]["merge"]["retained"], true);
    }
}
