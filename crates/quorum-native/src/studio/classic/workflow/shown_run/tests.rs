use super::super::{Studio, archive, lab::Lab, run_action, sync};
use super::*;
use serde_json::json;

const OUTPUT: &str = "not ok 401 of the check";
const LATER: &str = "a field from a later version";

/// The project check of this run failed. Everything that no answer names
/// carries a mark, on every level of the run.
fn marked(run: &mut Value) {
    run["error"] = json!("VERIFY_FAILED");
    run["checkOutput"] = json!(OUTPUT);
    run["verification"] =
        json!({"command":"npm test","ok":false,"status":"failed","exitCode":1,"runId":run["id"]});
    run["worktree"] = json!({"id":"copy","path":"/copy","branch":"b","base":"a".repeat(40)});
    run["merge"] = json!({"head":"b".repeat(40),"changed":true,"retained":false});
    run["rollback"] = json!({"steps":run["steps"],"status":"failed"});
    for part in [
        "",
        "/verification",
        "/worktree",
        "/merge",
        "/rollback",
        "/rollback/steps/0",
    ] {
        run.pointer_mut(part).unwrap()["later"] = json!(LATER);
    }
    for step in run["steps"].as_array_mut().unwrap() {
        step["later"] = json!(LATER);
    }
}

fn lab() -> Lab {
    let lab = Lab::new();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        let mut waiting = run.clone();
        waiting["id"] = json!("waiting");
        marked(run);
        marked(&mut waiting);
        run["pendingWorktreeRun"] = waiting;
    });
    lab
}

/// A result that was set aside: its line for the page and its complete record.
fn set_aside(room: &mut Value) {
    room["savedTrees"] = json!([{"id":"copy","runId":"kept","path":"/copy","why":"requested",
        "record":{"path":"/copy","later":LATER}}]);
    room["nativeKeptRuns"] = json!([{"id":"kept","checkOutput":OUTPUT,"later":LATER}]);
}

fn is_clean(answer: &Value) {
    let text = answer.to_string();
    for mark in [OUTPUT, LATER] {
        assert!(!text.contains(mark), "{mark}: {text}");
    }
}

#[tokio::test]
async fn no_answer_shows_a_part_of_a_run_that_nobody_named() {
    let lab = lab();
    lab.edit(|room, _| set_aside(room));
    assert_eq!(lab.view()["run"]["verification"]["exitCode"], 1);
    // First as the latest run, then as the open one behind a question.
    for latest in [true, false] {
        is_clean(&lab.view());
        let page = lab.look(Studio::state);
        if latest {
            is_clean(&page);
            is_clean(&lab.list());
            let run = &page["rooms"][0]["run"];
            assert_eq!(run["error"], "VERIFY_FAILED");
            assert_eq!(run["steps"][1]["agent"], "claude");
            assert_eq!(run["steps"][1]["dependsOn"], json!(["edit"]));
            assert_eq!(run["worktree"]["path"], "/copy");
            assert_eq!(run["merge"]["changed"], true);
            lab.answer();
        } else {
            assert_eq!(lab.view()["openRun"]["id"], "first");
            assert!(!page.to_string().contains(OUTPUT));
        }
    }
    // The host itself still has it for the repair.
    assert_eq!(lab.room()["nativeOpenRun"]["checkOutput"], OUTPUT);
}

#[tokio::test]
async fn a_run_leaves_in_a_file_only_as_the_history_shows_it() {
    let lab = lab();
    for latest in [true, false] {
        let mut room = lab.room();
        set_aside(&mut room);
        crate::storage::share_room(&mut room).unwrap();
        is_clean(&room);
        assert!(room["nativeKeptRuns"].is_null() && room["savedTrees"].is_null());
        assert!(room["nativeRun"].is_null() && room["nativeOpenRun"].is_null());
        let last = rows(&room["history"])
            .iter()
            .find(|run| run["id"] == "first");
        let last = last.unwrap();
        assert_eq!(last["request"], "합계를 고쳐줘");
        assert_eq!(last["outcome"]["state"], "needs_fix");
        // An import reads the same from the complete record of the host.
        let mut brought = lab.room();
        crate::storage::import_room(&mut brought).unwrap();
        assert_eq!(brought["history"], room["history"]);
        if latest {
            lab.answer();
        }
    }
}

#[tokio::test]
async fn a_backup_for_the_user_stays_a_valid_backup() {
    let lab = lab();
    let mut data = lab.look(|s| s.data.clone());
    set_aside(&mut data["rooms"][0]);
    data["nativeCopies"] = json!([{"id":"copy","path":"/copy","record":{"later":LATER}}]);
    let complete = crate::encode(&data, true).unwrap();
    assert!(complete.contains(OUTPUT));
    let shared = crate::storage::share(&complete).unwrap();
    let [before, after] =
        [&complete, &shared].map(|text| quorum_store::validate_backup(text).unwrap());
    is_clean(&after);
    assert_eq!(before["createdAt"], after["createdAt"]);
    assert_ne!(before["sha256"], after["sha256"]);
    let rooms = |backup: &Value| rows(&backup["data"]["rooms"]).len();
    assert_eq!(rooms(&before), rooms(&after));
    assert_eq!(
        after["data"]["rooms"][0]["messages"],
        before["data"]["rooms"][0]["messages"]
    );
    assert_eq!(crate::storage::share("{}"), Err("INVALID_BACKUP"));
    // The same for the folder that also holds the pictures.
    let folder = tempfile::tempdir().unwrap();
    let [source, copy] = ["store.json", "copy"].map(|name| folder.path().join(name));
    std::fs::write(&source, &complete).unwrap();
    crate::media::bundle(&source, &copy).unwrap();
    let copied = std::fs::read_to_string(copy.join("backup.json")).unwrap();
    is_clean(&quorum_store::validate_backup(&copied).unwrap());
}

#[tokio::test]
async fn the_output_of_a_check_is_gone_once_no_repair_can_need_it() {
    let text = |lab: &Lab| {
        lab.edit(|room, _| sync(room).unwrap());
        lab.room().to_string().contains(OUTPUT)
    };
    let kept = lab();
    assert!(text(&kept));
    kept.answer();
    assert!(text(&kept), "the open run can still be repaired");
    assert!(!rows(&kept.room()["history"]).is_empty());
    for (key, value) in [
        ("status", json!("done")),
        ("accepted", json!({"code":null})),
        ("error", json!("RESTORED")),
        ("verification", json!({"command":"npm test","ok":true})),
    ] {
        for open in [false, true] {
            let lab = lab();
            if open {
                lab.answer();
            }
            lab.edit(|room, _| {
                let run = &mut room[if open { "nativeOpenRun" } else { "nativeRun" }];
                run["pendingWorktreeRun"][key] = value.clone();
                run[key] = value.clone();
            });
            assert!(!text(&lab), "{key} {open}");
        }
    }
    // The same for a run that no page of the installed client started.
    let native = lab();
    native.edit(|room, _| {
        room["nativeRun"]["classic"] = json!(false);
        room["nativeRun"]["status"] = json!("done");
    });
    native.edit(|room, _| sync(room).unwrap());
    assert!(native.room()["nativeRun"]["checkOutput"].is_null());
    // A new edit takes its place.
    let lab = lab();
    lab.edit(|room, _| {
        archive(room).unwrap();
        run_action::replace_open(room);
        room["nativeRun"] = json!({"id":"next","classic":true,"status":"running","steps":[]});
    });
    assert!(!text(&lab));
}
