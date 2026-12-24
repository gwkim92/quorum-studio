use super::super::lab::{Lab, elsewhere};
use super::*;
use crate::isolation;

const BATCH: &str = "11111111-1111-4111-8111-111111111111";

fn click() -> Value {
    request("accept")
}

fn request(action: &str) -> Value {
    json!({"runId":"first","action":action})
}

fn result(lab: &Lab) -> Value {
    lab.view()["run"]["outcome"].clone()
}

fn text(lab: &Lab, file: &str) -> String {
    lab.look(|s| std::fs::read_to_string(s.project.join(file)).unwrap())
}

#[tokio::test]
async fn accepting_is_recorded_as_a_decision_and_not_as_a_passed_review() {
    let lab = Lab::new();
    lab.edited(&["cart.js"]);
    assert_eq!(lab.act(click()).unwrap()["runId"], "first");
    let run = lab.run();
    assert_eq!(run["status"], "done");
    assert_eq!(run["steps"][1]["status"], "failed");
    let outcome = result(&lab);
    assert_eq!(outcome["state"], "accepted");
    assert_eq!(outcome["open"][0]["id"], "r1");
    assert_eq!(lab.view()["state"], "accepted");
    assert!(!lab.actions().contains(&"accept".to_owned()));
}

#[tokio::test]
async fn a_session_that_waits_for_the_result_goes_on_once_it_is_accepted() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        room["nativeRun"]["verification"] =
            json!({"command":"npm test","ok":false,"exitCode":1,"runId":"first"});
    });
    lab.with(|s| {
        let later = json!({"id":"later","name":"Later","workspace":s.project,"messages":[],
            "tasks":[],"history":[],"prerequisites":["r"]});
        array(&mut s.data["rooms"]).unwrap().push(later);
    });
    lab.edited(&["cart.js"]);
    let admitted = || lab.look(|s| projects::admission(&s.data, "later", &s.project, true));
    assert_eq!(admitted(), Err("PREREQUISITES_BLOCKED"));
    lab.act(click()).unwrap();
    assert_eq!(admitted().unwrap()["inputRuns"][0]["runId"], "first");
}

#[tokio::test]
async fn a_click_counts_only_for_the_files_on_the_card() {
    let lab = Lab::new();
    lab.edited(&["cart.js"]);
    lab.write("cart.js", "somebody else\n");
    assert_eq!(lab.act(click()), Err(CHANGED));
    // The card is back, for the files as they are now.
    let outcome = result(&lab);
    assert_eq!(lab.run()["id"], "first");
    assert_eq!(
        (&outcome["state"], &outcome["cause"], &outcome["code"]),
        (
            &json!("unverified"),
            &json!("source_changed"),
            &json!(CHANGED)
        )
    );
    assert_eq!(outcome["open"][0]["id"], "r1");
    assert_eq!(outcome["files"]["list"][0]["path"], "cart.js");
    // What the host compares stays with the host.
    let state = &lab.run()["facts"]["state"]["files"]["cart.js"];
    let state = state.as_str().unwrap();
    assert!(!lab.view().to_string().contains(state));
    assert_eq!(
        lab.actions(),
        ["retry_review", "accept", "view_changes", "undo"]
    );
    lab.act(click()).unwrap();
    assert_eq!(result(&lab)["state"], "accepted");
    assert_eq!(text(&lab, "cart.js"), "somebody else\n");
}

#[tokio::test]
async fn other_files_and_files_taken_back_are_not_part_of_it() {
    let lab = Lab::new();
    lab.edited(&["cart.js", "pay.js"]);
    lab.write("README.md", "not of this run\n");
    lab.write("pay.js", "before the run\n");
    lab.edit(|room, _| {
        room["nativeCheckpoints"][0]["changes"][1]["undone"] = json!(true);
    });
    lab.act(click()).unwrap();
    assert_eq!(result(&lab)["state"], "accepted");
}

#[tokio::test]
async fn an_unknown_state_is_refused_once_and_then_known() {
    // An edit without a record, on a card from before the host kept a state.
    let lab = Lab::new();
    assert_eq!(lab.act(click()), Err(CHANGED));
    let outcome = result(&lab);
    assert_eq!(outcome["cause"], "permission_tests", "nothing has changed");
    assert_eq!(outcome["actions"][0]["id"], "allow_tests_retry");
    // Nobody can say where that edit was, so every file counts.
    lab.write("any.js", "somebody else\n");
    assert_eq!(lab.act(click()), Err(CHANGED));
    assert_eq!(result(&lab)["cause"], "source_changed");
    lab.act(click()).unwrap();
    assert_eq!(result(&lab)["state"], "accepted");
}

#[tokio::test]
async fn a_folder_that_cannot_be_read_changes_nothing() {
    let lab = Lab::new();
    lab.edited(&["cart.js"]);
    let (before, project) = (lab.room(), lab.look(|s| s.project.clone()));
    let away = project.with_file_name("away");
    std::fs::rename(&project, &away).unwrap();
    assert_eq!(lab.act(click()), Err("FILES_UNKNOWN"));
    assert_eq!(lab.room(), before);
    std::fs::rename(&away, &project).unwrap();
    lab.act(click()).unwrap();
}

#[tokio::test]
async fn a_protected_file_of_the_run_counts_too() {
    let lab = Lab::new();
    lab.commit();
    lab.write(".env", "TOKEN=1\n");
    lab.edited(&["cart.js"]);
    assert_eq!(result(&lab)["files"]["hidden"], 1);
    let kept = lab.run()["facts"].to_string();
    assert!(!kept.contains(".env"), "{kept}");
    lab.write(".env", "TOKEN=12\n");
    assert_eq!(lab.act(click()), Err(CHANGED));
    // Git cannot say any more which protected files there are.
    let git = lab.look(|s| s.project.join(".git"));
    std::fs::rename(git.join("HEAD"), git.join("away")).unwrap();
    assert_eq!(lab.act(click()), Err("FILES_UNKNOWN"));
    std::fs::rename(git.join("away"), git.join("HEAD")).unwrap();
    lab.act(click()).unwrap();
}

#[tokio::test]
async fn an_open_run_is_compared_like_the_latest_one() {
    let lab = Lab::new();
    lab.edited(&["cart.js"]);
    lab.answer();
    lab.write("cart.js", "somebody else\n");
    assert_eq!(lab.act(click()), Err(CHANGED));
    let view = lab.view();
    assert_eq!(view["run"]["id"], "question");
    assert_eq!(view["openRun"]["outcome"]["cause"], "source_changed");
    lab.act(click()).unwrap();
    let room = lab.room();
    assert_eq!(room["nativeRun"]["id"], "first");
    assert!(room["nativeOpenRun"].is_null());
    assert_eq!(result(&lab)["state"], "accepted");
}

#[tokio::test]
async fn a_passed_review_stays_when_only_the_commit_is_left() {
    let lab = Lab::new();
    lab.commit();
    lab.finish();
    lab.edit(|room, _| {
        room["nativeRun"]["error"] = Value::Null;
        room["nativeRun"]["commitAsked"] = json!(true);
    });
    lab.edited(&["cart.js"]);
    assert_eq!(result(&lab)["state"], "blocked");
    lab.write("cart.js", "somebody else\n");
    assert_eq!(lab.act(click()), Err(CHANGED));
    let outcome = result(&lab);
    assert_eq!(
        (&outcome["state"], &outcome["cause"]),
        (&json!("blocked"), &json!("user_action"))
    );
    let note = json!("결과가 나온 뒤에 파일이 바뀌었습니다.");
    assert!(rows(&outcome["notes"]).contains(&note), "{outcome}");
    assert_eq!(lab.run()["steps"][1]["status"], "done");
    // A commit of the same files takes nothing away from the result.
    lab.commit();
    lab.act(click()).unwrap();
    assert_eq!(result(&lab)["state"], "accepted");
}

#[tokio::test]
async fn whatever_happens_during_the_comparison_comes_first() {
    let lab = Lab::new();
    lab.edited(&["cart.js"]);
    let taken = lab.send_while("run-action", click(), || {
        lab.edit(|room, _| room["nativeRun"]["steps"][1]["error"] = json!("TIMEOUT"));
    });
    assert_eq!(taken, Err("STALE_RUN"));
    let started = lab.send_while("run-action", click(), || lab.start("review"));
    assert_eq!(started, Err("BUSY"));
}

/// The result is in a private copy of a repository. Returns where that is.
fn apart(lab: &Lab) -> std::path::PathBuf {
    lab.write("cart.js", "before the run\n");
    lab.commit();
    let (main, data) = lab.look(|s| (s.project.clone(), s.file.parent().unwrap().to_owned()));
    let tree = elsewhere(|| isolation::prepare(&main, &data, BATCH)).unwrap();
    let copy = std::path::PathBuf::from(tree["path"].as_str().unwrap());
    std::fs::write(copy.join("cart.js"), "of the run\n").unwrap();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["isolated"] = json!(true);
        run["worktree"] = tree;
    });
    lab.show();
    copy
}

#[tokio::test]
async fn a_private_copy_is_merged_only_as_its_card_showed_it() {
    let lab = Lab::new();
    let copy = apart(&lab);
    std::fs::write(copy.join("late.js"), "before the click\n").unwrap();
    assert_eq!(lab.act(click()), Err(CHANGED));
    let outcome = result(&lab);
    assert_eq!(outcome["cause"], "source_changed");
    assert_eq!(outcome["files"]["count"], 2);
    assert!(lab.run()["worktree"]["reviewTree"].is_null());

    let shown = lab.run()["facts"]["state"]["tree"].clone();
    let started = lab.act(click()).unwrap();
    let run = lab.run();
    assert_eq!(started["runId"], run["id"]);
    assert_ne!(run["id"], "first");
    assert_eq!(run["accepted"]["code"], CHANGED);
    assert_eq!(run["steps"][1]["status"], "failed", "nobody reviews it now");
    assert_eq!(run["worktree"]["reviewTree"], shown);
    // The merge compares the copy with the same state once more.
    std::fs::write(copy.join("late.js"), "after the click\n").unwrap();
    let (main, data) = lab.look(|s| (s.project.clone(), s.file.parent().unwrap().to_owned()));
    let merged = elsewhere(|| isolation::merge(&main, &data, &run["worktree"], json!({})));
    assert_eq!(merged.err(), Some(CHANGED));
    assert!(!main.join("late.js").exists());
}

#[tokio::test]
async fn nothing_goes_on_in_a_private_copy_that_is_gone() {
    // It is gone when the run ends, or only later when the user clicks.
    for later in [false, true] {
        let lab = Lab::new();
        let copy = apart(&lab);
        let notes = || result(&lab)["notes"].to_string();
        let shown = lab.actions();
        for id in ["allow_tests_retry", "accept", "keep_copy", "discard_copy"] {
            assert!(shown.iter().any(|a| a == id), "{id}");
        }
        let aside = copy.with_extension("aside");
        std::fs::rename(&copy, &aside).unwrap();
        if later {
            assert_eq!(lab.act(click()), Err("FILES_UNKNOWN"));
        } else {
            lab.show();
        }
        let left = ["view_changes", "keep_copy", "discard_copy"];
        assert_eq!(lab.actions(), left);
        assert!(notes().contains("작업 결과 버리기"), "{}", notes());
        for action in ["accept", "allow_tests_retry", "retry_review"] {
            assert_eq!(lab.act(request(action)), Err("STALE_RUN"), "{action}");
        }
        // Another end of the run explains itself in the same way.
        lab.edit(|room, _| {
            room["nativeRun"]["status"] = json!("stopped");
            room["nativeRun"]["error"] = json!("INTERRUPTED");
        });
        assert_eq!(lab.actions(), left);
        assert!(notes().contains("작업 결과 버리기"), "{}", notes());
        lab.edit(|room, _| {
            room["nativeRun"]["status"] = json!("failed");
            room["nativeRun"]["error"] = json!("REVIEW_BLOCKED");
        });
        // The user has put the folder back.
        std::fs::rename(&aside, &copy).unwrap();
        assert_eq!(lab.actions(), shown);
        assert!(!notes().contains("작업 사본"), "{}", notes());
        // Nobody knows whether these are the files of the card.
        assert_eq!(lab.act(click()), Err(CHANGED));
        lab.act(click()).unwrap();
    }
}

#[tokio::test]
async fn only_the_folder_of_the_copy_itself_can_be_missing() {
    let lab = Lab::new();
    let copy = apart(&lab);
    let shown = lab.actions();
    // The project is away for a while, for example on a drive.
    let main = lab.look(|s| s.project.clone());
    let aside = main.with_extension("aside");
    std::fs::rename(&main, &aside).unwrap();
    lab.show();
    assert_eq!(lab.actions(), shown);
    assert_eq!(result(&lab)["notes"], json!([]));
    assert_eq!(lab.act(click()), Err("FILES_UNKNOWN"));
    assert_eq!(result(&lab)["notes"], json!([]));
    std::fs::rename(&aside, &main).unwrap();
    // The repository has forgotten the copy, but its files are still there.
    let known = main.join(".git/worktrees").join(copy.file_name().unwrap());
    std::fs::rename(&known, known.with_extension("aside")).unwrap();
    lab.show();
    let notes = result(&lab)["notes"].to_string();
    assert!(notes.contains("Git 상태가 바뀌어"), "{notes}");
    assert!(!lab.actions().iter().any(|a| a == "accept"));
    std::fs::rename(known.with_extension("aside"), &known).unwrap();
    lab.show();
    assert_eq!(lab.actions(), shown);
    // A run that stopped before it had a copy has none that could be gone.
    lab.edit(|room, _| room["nativeRun"]["worktree"] = Value::Null);
    lab.show();
    assert_eq!(lab.run()["facts"]["unreadable"], Value::Null);
}

/// The user took the copy as it was, but it met a conflict on its way into the
/// project. Returns where the copy is.
fn stuck(lab: &Lab) -> std::path::PathBuf {
    let copy = apart(lab);
    lab.edit(|room, _| {
        room["nativeRun"]["batch"] = json!(BATCH);
        room["messages"][1]["nativeBatch"] = json!(BATCH);
        room["tasks"][0]["workflowId"] = json!(BATCH);
    });
    lab.act(click()).unwrap();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["status"] = json!("failed");
        run["error"] = json!("WORKTREE_CONFLICT");
        run["refused"] = json!({"code":"WORKTREE_CONFLICT","paths":[{"path":"cart.js"}]});
    });
    copy
}

#[tokio::test]
async fn whatever_an_agent_does_in_an_accepted_copy_is_reviewed() {
    let more = json!({"action":"work","write":true,"message":"버튼 색도 바꿉니다.","tasks":[{
        "agent":"codex","stepId":"blue","title":"버튼 색","instruction":"파랗게 바꾸기",
        "phase":"implement","scope":"workspace","dependsOn":[],"computerUse":false}]});
    let again = json!({"action":"resume","write":false,"taskId":"review","message":"다시 봅니다."});
    for (text, decision, left) in [
        ("버튼 색도 파랗게 바꿔줘", more, 2),
        ("합계가 맞는지 다시 검토해줄래?", again, 1),
    ] {
        let lab = Lab::new();
        stuck(&lab);
        lab.edit(|room, _| {
            room["nativeRun"]["proof"] = json!({"status":"unverified"});
            room["nativeRun"]["browserRetry"] = json!({"prior":"first"});
        });
        assert!(lab.run()["accepted"].is_object());
        lab.say(text);
        let run = lab.decide(decision).unwrap();
        assert_eq!(run["batch"], BATCH, "{run}");
        for key in ["accepted", "proof", "refused", "browserRetry"] {
            assert!(run[key].is_null(), "{key}: {run}");
        }
        assert_eq!(run_action::unfinished(&run).count(), left);
    }
}

#[tokio::test]
async fn an_accepted_copy_needs_no_review_for_a_second_try() {
    let lab = Lab::new();
    stuck(&lab);
    let outcome = result(&lab);
    assert_eq!(outcome["state"], "merge_pending");
    assert_eq!(outcome["actions"][0]["id"], "merge_retry");
    let tried = lab.run()["id"].clone();
    lab.on_copy("worktree-remerge").await.unwrap();
    let run = lab.run();
    assert_ne!(run["id"], tried);
    assert_eq!(run["steps"][1]["status"], "failed", "nobody reviews it now");
    let said = lab.room()["messages"].as_array().unwrap().last().cloned();
    assert_eq!(
        said.unwrap()["text"],
        "작업 결과를 지금 프로젝트에 다시 반영합니다."
    );
    let run = lab.drive();
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(result(&lab)["state"], "accepted");
    assert_eq!(text(&lab, "cart.js"), "of the run\n");
}

/// The private copy has passed its review and waits for its turn in the
/// project. Returns where the copy is.
fn reviewed(lab: &Lab) -> std::path::PathBuf {
    let copy = apart(lab);
    lab.edit(|room, _| {
        room["tasks"][0]["workflowId"] = json!(BATCH);
        let run = &mut room["nativeRun"];
        run["batch"] = json!(BATCH);
        run["worktree"]["reviewTree"] = run["facts"]["state"]["tree"].clone();
        run["requirements"][0]["stepIds"] = json!(["edit"]);
        let review = &mut run["steps"][1];
        review["status"] = json!("done");
        review["error"] = Value::Null;
        review["reviewAccepted"] = json!(true);
        review["requirementChecks"] = json!([{"id":"r1","status":"passed"}]);
        // No CLI has this name, so none can start.
        review["agent"] = json!("nobody");
    });
    copy
}

/// The run was on its way into the project when it was cut off.
fn cut_off_on_the_way(lab: &Lab, by_user: bool) {
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["status"] = json!("running");
        run["stage"] = json!("mergeWait");
        run["error"] = Value::Null;
    });
    let run = lab.cut_off(by_user);
    let code = ["INTERRUPTED", "STOPPED"][usize::from(by_user)];
    assert_eq!(
        (&run["status"], &run["error"]),
        (&json!("stopped"), &json!(code))
    );
}

#[tokio::test]
async fn a_finished_copy_that_was_cut_off_still_gets_into_the_project() {
    for (by_user, cause) in [(true, "stopped_user"), (false, "interrupted")] {
        for ready in [reviewed, stuck] {
            let lab = Lab::new();
            ready(&lab);
            cut_off_on_the_way(&lab, by_user);
            let outcome = result(&lab);
            assert_eq!(
                (&outcome["state"], &outcome["cause"]),
                (&json!("merge_pending"), &json!(cause))
            );
            let detail = outcome["detail"].as_str().unwrap_or_default();
            assert!(
                detail.contains("아직 프로젝트에 반영하지 않았습니다"),
                "{detail}"
            );
            let shown = ["merge_retry", "view_changes", "keep_copy", "discard_copy"];
            assert_eq!(lab.actions(), shown);
            assert_eq!(outcome["actions"][0]["primary"], true);
            assert_eq!(lab.view()["state"], "merge_pending");
            lab.on_copy("worktree-remerge").await.unwrap();
            let run = lab.drive();
            assert_eq!(run["status"], "done", "{run}");
            assert_eq!(text(&lab, "cart.js"), "of the run\n");
        }
    }
}

#[tokio::test]
async fn a_cut_off_merge_is_told_as_finished_work() {
    for (by_user, said) in [
        (true, "요청을 중단했습니다."),
        (
            false,
            "작업은 마쳤지만 앱이 다시 시작되면서 결과를 프로젝트에 반영하지 못했습니다. 다시 반영하세요.",
        ),
    ] {
        let lab = Lab::new();
        reviewed(&lab);
        cut_off_on_the_way(&lab, by_user);
        let room = lab.room();
        let row = room["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(row["text"], said);
        assert_eq!(row["failure"]["kind"], "stopped");
        // Whoever stopped it knows about it already.
        assert!(!needs_review(&room));
    }
}

#[tokio::test]
async fn a_copy_with_work_left_or_without_its_folder_is_not_ready_for_the_project() {
    let lab = Lab::new();
    apart(&lab);
    lab.edit(|room, _| {
        room["nativeRun"]["status"] = json!("running");
        room["nativeRun"]["steps"][1]["status"] = json!("running");
    });
    lab.cut_off(true);
    assert_eq!(result(&lab)["state"], "stopped");
    assert_eq!(lab.actions()[0], "resume");

    let lab = Lab::new();
    let copy = reviewed(&lab);
    cut_off_on_the_way(&lab, false);
    std::fs::rename(&copy, copy.with_extension("aside")).unwrap();
    lab.show();
    assert_eq!(result(&lab)["state"], "interrupted");
    assert_eq!(lab.actions(), ["view_changes", "keep_copy", "discard_copy"]);
}

/// The reviewed copy, with these files besides the first one, is in the
/// project by now.
async fn landed(lab: &Lab, others: &[&str]) {
    let copy = reviewed(lab);
    for file in others {
        std::fs::write(copy.join(file), "of the run\n").unwrap();
    }
    cut_off_on_the_way(lab, true);
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["worktree"]["reviewTree"] = run["facts"]["state"]["tree"].clone();
    });
    lab.on_copy("worktree-remerge").await.unwrap();
    let run = lab.drive();
    assert_eq!(run["status"], "done", "{run}");
}

/// The files of a run on its card and in the list of changes.
fn files(run: &Value) -> Value {
    let names = |list: &Value| -> Vec<Value> {
        let rows = rows(list).iter();
        rows.map(|file| file["path"].clone()).collect()
    };
    let shown = &run["outcome"]["files"];
    json!({"count":shown["count"],"added":shown["added"],"list":names(&shown["list"]),
        "changes":names(&run["changes"]["files"])})
}

#[tokio::test]
async fn a_merged_copy_that_was_taken_back_leaves_nothing_to_decide() {
    let lab = Lab::new();
    landed(&lab, &[]).await;
    let merged = lab.view()["run"].clone();
    let one = json!({"count":1,"added":1,"list":["cart.js"],"changes":["cart.js"]});
    assert_eq!(files(&merged), one);
    let on_run = |redo: bool| json!({"runId":merged["id"],"redo":redo});
    lab.on_files("rollback", on_run(false)).await.unwrap();
    assert_eq!(text(&lab, "cart.js"), "before the run\n");
    let run = lab.view()["run"].clone();
    assert_eq!(run["outcome"]["state"], "reverted");
    for left in [&run["outcome"]["files"], &run["changes"], &run["worktree"]] {
        assert!(left.is_null(), "{left}");
    }
    assert!(lab.actions().is_empty(), "{:?}", lab.actions());
    // It can come back, and then it counts again.
    lab.on_files("rollback", on_run(true)).await.unwrap();
    assert_eq!(text(&lab, "cart.js"), "of the run\n");
    let run = lab.view()["run"].clone();
    assert_eq!(run["outcome"]["state"], "done");
    assert_eq!(files(&run), one);
}

#[tokio::test]
async fn a_file_that_was_taken_back_is_not_a_change_of_the_run_any_more() {
    // Its folder can be left over after the result is in the project.
    for retained in [false, true] {
        let lab = Lab::new();
        landed(&lab, &["pay.js", "tax.js"]).await;
        lab.edit(|room, _| room["nativeRun"]["merge"]["retained"] = json!(retained));
        let run = lab.view()["run"].clone();
        assert_eq!(files(&run)["count"], 3);
        assert!(run["worktree"].is_null(), "{}", run["worktree"]);
        let undo = async |file: &str| {
            let body = json!({"runId":run["id"],"files":[file]});
            lab.on_files("rollback", body).await.unwrap();
        };
        undo("cart.js").await;
        let two = json!({"count":2,"added":2,"list":["pay.js","tax.js"],
            "changes":["pay.js","tax.js"]});
        let now = lab.view()["run"].clone();
        assert_eq!(now["outcome"]["state"], "done");
        assert_eq!(files(&now), two);
        // The same later, when the session has gone on.
        lab.answer();
        let earlier = || {
            let view = lab.view();
            let mut entries = rows(&view["history"]).iter();
            entries.find(|entry| entry["id"] == run["id"]).cloned()
        };
        assert_eq!(files(&earlier().unwrap()), two);
        undo("pay.js").await;
        let last = json!({"count":1,"added":1,"list":["tax.js"],"changes":["tax.js"]});
        assert_eq!(files(&earlier().unwrap()), last);
        undo("tax.js").await;
        let entry = earlier().unwrap();
        assert_eq!(entry["outcome"]["state"], "reverted");
        assert!(entry["outcome"]["files"].is_null() && entry["changes"].is_null());
        assert_eq!(entry["outcome"]["actions"], json!([]));
    }
}

#[tokio::test]
async fn a_result_that_was_given_up_has_no_place_any_more() {
    let lab = Lab::new();
    reviewed(&lab);
    let id = lab.run()["id"].clone();
    let place = |lab: &Lab| {
        let view = lab.view();
        let mut entries = rows(&view["history"]).iter();
        let entry = entries.find(|entry| entry["id"] == id).unwrap();
        (entry["copy"].clone(), entry["worktree"].clone())
    };
    lab.on_copy("worktree-keep").await.unwrap();
    let (kept, path) = place(&lab);
    assert_eq!(kept, "kept");
    assert!(path.is_string(), "{path}");
    let body = json!({"runId":id,"confirmed":true});
    lab.on_files("worktree-discard", body).await.unwrap();
    assert_eq!(place(&lab), (json!("discarded"), Value::Null));
}

/// The same line was changed in the project while the card was waiting.
#[tokio::test]
async fn a_conflict_after_the_click_is_told_with_its_file() {
    for lab in [Lab::new(), Lab::with_finding()] {
        apart(&lab);
        lab.write("cart.js", "changed in the project\n");
        lab.commit();
        lab.act(click()).unwrap();
        let run = lab.drive();
        assert_eq!(run["error"], "WORKTREE_CONFLICT", "{run}");
        assert_eq!(run["steps"][1]["error"], "REVIEW_BLOCKED", "as accepted");
        let room = lab.room();
        let told = rows(&room["messages"]).last().unwrap();
        assert_eq!(told["failure"]["code"], "WORKTREE_CONFLICT", "{told}");
        assert_eq!(told["failure"]["cause"], "merge_conflict");
        assert_eq!(told["author"], "codex", "the review said nothing new");
        let text = told["text"].as_str().unwrap();
        assert!(text.ends_with("해당 파일: cart.js"), "{text}");
        let outcome = result(&lab);
        assert_eq!(outcome["state"], "merge_pending");
        assert_eq!(outcome["cause"], "merge_conflict");
        assert_eq!(outcome["detail"], "해당 파일: cart.js");
    }
}

#[tokio::test]
async fn a_cut_off_merge_of_an_accepted_copy_is_not_told_as_its_review() {
    for by_user in [true, false] {
        let lab = Lab::new();
        apart(&lab);
        lab.act(click()).unwrap();
        lab.cut_off(by_user);
        let room = lab.room();
        let told = rows(&room["messages"]).last().unwrap();
        let code = if by_user { "STOPPED" } else { "INTERRUPTED" };
        assert_eq!(told["failure"]["code"], code, "{told}");
        assert_eq!(told["interrupted"], true);
    }
}

#[tokio::test]
async fn a_private_copy_can_be_taken_while_its_session_is_shared() {
    let lab = Lab::new();
    apart(&lab);
    lab.edit(|room, _| {
        room["nativeRun"]["batch"] = json!(BATCH);
        room["nativeRun"]["verifyCommand"] = json!("npm test");
        room["nativeRun"]["parallelWorktrees"] = json!(true);
    });
    lab.permit_tests();
    lab.share();
    assert_eq!(lab.actions(), ["accept", "view_changes"]);
    lab.act(click()).unwrap();
    let run = lab.run();
    // Another attempt can use its permission as soon as nobody else sees it.
    assert_eq!(run["nativeAccess"]["allowTestShell"], true);
    let run = lab.drive();
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(text(&lab, "cart.js"), "of the run\n");
    assert_eq!(lab.actions(), ["view_changes", "commit", "undo"]);
    let body = json!({"runId":run["id"],"redo":false});
    lab.on_files("rollback", body).await.unwrap();
    assert_eq!(text(&lab, "cart.js"), "before the run\n");
}

#[tokio::test]
async fn a_copy_that_was_changed_since_the_click_is_not_the_accepted_one() {
    let lab = Lab::new();
    let copy = stuck(&lab);
    // Its reviewer is not in the session any more, so no agent can start here.
    lab.edit(|room, _| room["enabledAgents"] = json!(["codex"]));
    std::fs::write(copy.join("cart.js"), "solved by hand\n").unwrap();
    lab.on_copy("worktree-remerge").await.unwrap();
    let run = lab.drive();
    assert_eq!(run["status"], "failed", "{run}");
    assert!(run["accepted"].is_null());
    let outcome = result(&lab);
    assert_eq!(
        (&outcome["state"], &outcome["cause"]),
        (&json!("unverified"), &json!("source_changed"))
    );
    assert_eq!(text(&lab, "cart.js"), "before the run\n");
}

#[test]
fn a_changed_copy_is_reviewed_again_by_whoever_is_there() {
    let lab = Lab::new();
    lab.edit(|room, _| room["nativeRun"]["accepted"] = json!({"code":"REVIEW_BLOCKED"}));
    let mut room = lab.room();
    review_again(&mut room).unwrap();
    let run = &room["nativeRun"];
    assert!(run["accepted"].is_null());
    assert_eq!(run["steps"][0]["status"], "done");
    assert_eq!(run["steps"][1]["status"], "waiting");
    assert!(run["steps"][1]["error"].is_null());
    room = lab.room();
    room["enabledAgents"] = json!(["codex"]);
    assert_eq!(review_again(&mut room), Err(CHANGED));
}

#[tokio::test]
async fn only_a_passed_review_or_the_click_lets_a_private_copy_in() {
    // The user can also have taken what an earlier attempt left.
    for (accepted, status) in [("", "failed"), ("earlier", "failed"), ("first", "done")] {
        let lab = Lab::new();
        apart(&lab);
        // Every step has ended, but none of them was a review. An older run
        // has no list of what a review must check either.
        lab.edit(|room, _| {
            let run = &mut room["nativeRun"];
            run.as_object_mut().unwrap().shift_remove("requirements");
            run["steps"].as_array_mut().unwrap().truncate(1);
            run["steps"][0]["requirementIds"] = Value::Null;
            run["status"] = json!("running");
            run["error"] = Value::Null;
            run["worktree"]["reviewTree"] = run["facts"]["state"]["tree"].clone();
            if !accepted.is_empty() {
                run["accepted"] = json!({"code":null,"runId":accepted});
            }
        });
        let run = lab.drive();
        assert_eq!(run["status"], status, "{run}");
        let landed = status == "done";
        let error = (!landed).then_some("REVIEW_BLOCKED");
        assert_eq!(run["error"], json!(error));
        let now = ["before the run\n", "of the run\n"][usize::from(landed)];
        assert_eq!(text(&lab, "cart.js"), now);
    }
}

#[tokio::test]
async fn a_merged_copy_is_accepted_without_merging_it_again() {
    let lab = Lab::new();
    apart(&lab);
    lab.finish();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["error"] = Value::Null;
        run["worktree"]["reviewTree"] = run["facts"]["state"]["tree"].clone();
        run["merge"] = json!({"head":"def","changed":true,"patched":true});
        run["commitAsked"] = json!(true);
    });
    lab.write("cart.js", "of the run\n");
    lab.show();
    assert_eq!(result(&lab)["state"], "blocked");
    assert_eq!(lab.act(click()).unwrap()["runId"], "first");
    assert_eq!(lab.run()["status"], "done");
    assert_eq!(result(&lab)["state"], "accepted");
}

#[test]
fn a_result_about_other_files_has_no_review_and_no_decision_left() {
    let mut run = json!({"error":"REVIEW_BLOCKED","accepted":{"code":null},"steps":[
        {"role":"work","status":"done"},{"role":"review","status":"done"}]});
    outdated(&mut run);
    assert_eq!(run["error"], CHANGED);
    assert!(run["accepted"].is_null());
    assert_eq!(run["steps"][0], json!({"role":"work","status":"done"}));
    let review = json!({"role":"review","status":"failed","error":CHANGED});
    assert_eq!(run["steps"][1], review);
}
