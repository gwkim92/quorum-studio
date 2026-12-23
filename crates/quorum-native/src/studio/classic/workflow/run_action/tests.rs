use super::lab::{Lab, ids};
use super::*;

fn action(id: &str) -> Value {
    json!({"runId":"first","action":id})
}

#[tokio::test]
async fn allowing_tests_continues_the_review_with_that_permission_only() {
    let lab = Lab::new();
    let view = lab.view();
    assert_eq!(view["run"]["outcome"]["state"], "unverified");
    assert_eq!(view["state"], "unverified");
    let first = &view["run"]["outcome"]["actions"][0];
    assert_eq!(*first, json!({"id":"allow_tests_retry","primary":true}));

    let started = lab.act(action("allow_tests_retry")).unwrap();
    assert_eq!(started["ok"], true);
    let room = lab.room();
    let run = &room["nativeRun"];
    assert_eq!(started["runId"], run["id"]);
    assert_ne!(run["id"], "first");
    assert_eq!(run["batch"], "batch");
    assert_eq!(run["steps"][0]["status"], "done");
    assert_eq!(run["steps"][1]["status"], "waiting");
    let project = Path::new(room["workspace"].as_str().unwrap());
    assert!(rooms::access(&room, project, "allowTestShell"));
    assert!(!rooms::access(&room, project, "fullAccess"));
    assert!(review_shell_access(&room, &run["steps"][1], project));
}

#[tokio::test]
async fn a_retry_takes_no_other_permission_and_is_not_refused_for_one() {
    let lab = Lab::new();
    // The room was given full access after this run had been admitted.
    lab.edit(|room, project| {
        room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
            "fullAccess":true,"allowTestShell":false,"computerUse":false});
    });
    lab.act(action("allow_tests_retry")).unwrap();
    let grant = &lab.room()["nativeRun"]["nativeAccess"];
    assert_eq!(grant["allowTestShell"], true);
    assert_eq!(grant["fullAccess"], false);
    assert!(grant["computerUse"].is_null());

    // Admitted with tests, and the room allows more today.
    let lab = Lab::new();
    lab.edit(|room, project| {
        room["nativeRun"]["nativeAccess"] =
            json!({"workspace":project,"fullAccess":false,"allowTestShell":true});
        room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
            "fullAccess":true,"allowTestShell":true,"computerUse":false});
        room["nativeRun"]["verifyCommand"] = json!("npm test");
        room["nativeClassicVerify"] = json!("npm run check");
        room["verifyCommand"] = json!("npm run check");
    });
    lab.act(action("retry_review")).unwrap();
    let run = &lab.room()["nativeRun"];
    assert_eq!(run["nativeAccess"]["allowTestShell"], true);
    assert_eq!(run["nativeAccess"]["fullAccess"], false);
    assert_eq!(run["verifyCommand"], "npm run check");
}

#[tokio::test]
async fn only_an_offered_action_on_the_current_run_is_carried_out() {
    let lab = Lab::new();
    let before = lab.room();
    for body in [
        json!({"runId":"other","action":"accept"}),
        action("fix_findings"),
        action("merge_retry"),
        action("everything"),
        action(" accept"),
        action("accept\n"),
        action("allow_tests_retry "),
    ] {
        assert_eq!(lab.act(body.clone()), Err("STALE_RUN"), "{body}");
    }
    for body in [
        json!({"action":"accept"}),
        json!({"runId":"first","action":["accept"]}),
    ] {
        assert_eq!(lab.act(body.clone()), Err(INVALID), "{body}");
    }
    assert_eq!(lab.room(), before);
}

#[tokio::test]
async fn fixing_opens_one_round_with_the_findings_for_another_agent() {
    let lab = Lab::with_finding();
    let view = lab.view();
    assert_eq!(view["state"], "needs_fix");
    assert_eq!(lab.actions()[..2], ["fix_findings", "retry_review"]);

    lab.act(action("fix_findings")).unwrap();
    let room = lab.room();
    let run = &room["nativeRun"];
    let steps = rows(&run["steps"]);
    assert_eq!(steps.len(), 3);
    let (fix, review) = (&steps[1], &steps[2]);
    assert_eq!(fix["status"], "waiting");
    assert_eq!(
        fix["reviewFeedback"]["findings"][0]["evidence"],
        "할인이 두 번 적용됩니다."
    );
    // Codex wrote what could not be repaired, so somebody else tries, and
    // nobody reviews their own fix.
    assert_ne!(fix["agent"], "codex");
    assert_ne!(review["agent"], fix["agent"]);
    assert_eq!(review["stepId"], "review");
    assert!(rows(&review["dependsOn"]).contains(&fix["stepId"]));
    // The next failure of the review stops again and waits for a click.
    let report = json!({"verdict":"FIX","checks":[],"findings":[{"id":"r1","evidence":"x"}]});
    assert!(!dispatch::may_repair(run, &report));
}

#[tokio::test]
async fn fixing_needs_the_permission_to_edit_at_the_time_of_the_click() {
    let lab = Lab::with_finding();
    lab.edit(|room, _| room["nativeRun"]["requestedMode"] = json!("auto"));
    lab.share();
    assert_eq!(lab.actions()[0], "retry_review", "looking edits nothing");
    assert_eq!(lab.act(action("fix_findings")), Err("STALE_RUN"));
    let prepared = lab.look(|s| {
        let mut room = s.data["rooms"][0].clone();
        let mut n = room["nativeRun"].clone();
        prepare(s, &mut room, &mut n, "fix_findings", &Value::Null)
    });
    assert_eq!(prepared, Err("EDIT_DISABLED"));
}

#[tokio::test]
async fn going_on_never_lifts_the_wish_to_look_only() {
    for (next, status, error) in [
        ("resume", "stopped", "STOPPED"),
        ("switch_agent", "failed", "QUOTA_LIMIT"),
        ("allow_tests_retry", "failed", "REVIEW_BLOCKED"),
    ] {
        let lab = Lab::with_finding();
        lab.act(action("retry_review")).unwrap();
        assert_eq!(lab.run()["verifyOnly"], true);
        lab.edit(|room, _| {
            // This time only the tests are missing.
            room["messages"][1]["nativeFindings"] = json!([]);
            let run = &mut room["nativeRun"];
            for (key, value) in [("status", json!(status)), ("error", json!(error))] {
                run["steps"][1][key] = value.clone();
                run[key] = value;
            }
        });
        let id = lab.run()["id"].clone();
        lab.act(json!({"runId":id,"action":next})).unwrap();
        assert_eq!(lab.run()["verifyOnly"], true, "{next}");
        assert!(!lab.may_edit());
    }
}

#[tokio::test]
async fn a_failed_project_check_is_fixed_under_a_new_step_name() {
    let lab = Lab::new();
    lab.edit(|room, project| {
        room["verifyCommand"] = json!("npm test");
        room["nativeClassicVerify"] = json!("npm test");
        let run = &mut room["nativeRun"];
        run["nativeAccess"] = Value::Null;
        run["error"] = json!("VERIFY_FAILED");
        run["verifyCommand"] = json!("npm test");
        run["qualityRepairs"] = json!(2);
        run["verification"] = json!({"command":"npm test","status":"failed","ok":false,"exitCode":1,
            "tests":{"passed":4,"failed":1,"skipped":0,"complete":true}});
        run["steps"][1]["error"] = json!("VERIFY_FAILED");
        let earlier = json!({"stepId":"repair-quality-2","role":"work","agent":"codex","write":true,
            "status":"done","dependsOn":["edit"]});
        array(&mut run["steps"]).unwrap().insert(1, earlier);
        run["steps"][2]["dependsOn"] = json!(["edit", "repair-quality-2"]);
        assert!(project.is_absolute());
    });
    assert_eq!(lab.actions()[0], "fix_findings");
    lab.act(action("fix_findings")).unwrap();
    let run = &lab.room()["nativeRun"];
    assert_eq!(rows(&run["steps"]).len(), 4);
    assert_eq!(run["steps"][2]["stepId"], "repair-quality-3");
    assert_eq!(run["steps"][2]["status"], "waiting");
    let mut again = run.clone();
    again["steps"][2]["status"] = json!("done");
    assert!(!quality_repair(&mut again, 3, &AGENTS.map(str::to_owned)).unwrap());
}

#[tokio::test]
async fn another_agent_takes_over_the_steps_that_are_left() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        room["limitedAgents"] = json!({"codex":{"at":now()}});
        room["tasks"][0]["status"] = json!("error");
        let run = &mut room["nativeRun"];
        run["error"] = json!("QUOTA_LIMIT");
        run["steps"][0]["status"] = json!("failed");
        run["steps"][0]["error"] = json!("QUOTA_LIMIT");
        run["steps"][1]["status"] = json!("waiting");
        run["steps"][1]["error"] = Value::Null;
    });
    let view = lab.view();
    assert_eq!(view["run"]["outcome"]["cause"], "quota");
    assert_eq!(lab.actions()[..2], ["switch_agent", "resume"]);
    let mut body = action("switch_agent");
    body["agent"] = json!("codex");
    assert_eq!(lab.act(body.clone()), Err("INVALID_AGENTS"));
    body["agent"] = json!("anti");
    lab.act(body).unwrap();
    let room = lab.room();
    let steps = &room["nativeRun"]["steps"];
    assert_eq!(steps[0]["agent"], "anti");
    assert_eq!(steps[0]["status"], "waiting");
    assert_eq!(steps[1]["agent"], "claude");
    assert_eq!(room["tasks"][0]["agent"], "anti");
    assert_eq!(room["tasks"][0]["handoffFromAgent"], "codex");
}

#[tokio::test]
async fn accepting_is_recorded_as_a_decision_and_not_as_a_passed_review() {
    let lab = Lab::new();
    let result = lab.act(action("accept")).unwrap();
    assert_eq!(result["runId"], "first");
    let room = lab.room();
    let run = &room["nativeRun"];
    assert_eq!(run["status"], "done");
    assert_eq!(run["steps"][1]["status"], "failed");
    let view = lab.view();
    let outcome = &view["run"]["outcome"];
    assert_eq!(outcome["state"], "accepted");
    assert_eq!(outcome["open"][0]["id"], "r1");
    assert_eq!(view["state"], "accepted");
    assert!(!lab.actions().contains(&"accept".to_owned()));
}

#[tokio::test]
async fn a_limit_counts_only_until_the_quota_may_be_back() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        let review = &mut room["nativeRun"]["steps"][1];
        review["error"] = json!("QUOTA_LIMIT");
        room["nativeRun"]["error"] = json!("QUOTA_LIMIT");
        room["enabledAgents"] = json!(["codex", "claude"]);
        room["limitedAgents"] = json!({"codex":{"at":now()}});
    });
    let offered = |lab: &Lab| lab.actions().contains(&"switch_agent".to_owned());
    assert!(!offered(&lab), "nobody is left who could answer");
    lab.edit(|room, _| {
        room["limitedAgents"]["codex"]["at"] = json!("2026-01-01T00:00:00Z");
    });
    assert!(offered(&lab));
}

#[tokio::test]
async fn tests_approved_on_a_card_are_for_the_review_of_this_attempt_only() {
    let lab = Lab::new();
    let may_test = |lab: &Lab| {
        lab.look(|s| {
            let room = &s.data["rooms"][0];
            let steps = rows(&room["nativeRun"]["steps"]);
            review_shell_access(room, steps.last().unwrap(), &s.project)
        })
    };
    assert!(!may_test(&lab));
    lab.edit(|room, project| approve_checks(room, false, project).unwrap());
    assert!(may_test(&lab));
    let room = lab.room();
    let project = Path::new(room["workspace"].as_str().unwrap());
    assert!(!rooms::access(&room, project, "allowTestShell"));
    lab.act(action("retry_review")).unwrap();
    assert!(!may_test(&lab), "the next attempt needs its own permission");
}

/// The result is in a copy of its own.
fn isolate(room: &mut Value) {
    let run = &mut room["nativeRun"];
    run["isolated"] = json!(true);
    run["worktree"] = json!({"path":"/copy","base":"abc"});
}

#[tokio::test]
async fn a_copy_of_its_own_has_its_buttons_until_it_is_merged() {
    let copy = |lab: &Lab| {
        let ours = |id: &String| id.ends_with("_copy") || id == "merge_retry";
        lab.actions().into_iter().filter(ours).collect::<Vec<_>>()
    };
    let lab = Lab::new();
    assert!(copy(&lab).is_empty());
    lab.edit(|room, _| isolate(room));
    assert_eq!(copy(&lab), ["keep_copy", "discard_copy"]);
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["error"] = json!("WORKTREE_CONFLICT");
        run["steps"][1]["status"] = json!("done");
    });
    assert_eq!(lab.view()["state"], "merge_pending");
    assert_eq!(copy(&lab), ["merge_retry", "keep_copy", "discard_copy"]);
    lab.finish();
    lab.edit(|room, _| room["nativeRun"]["error"] = Value::Null);
    assert_eq!(lab.view()["state"], "done");
    assert!(copy(&lab).is_empty());
}

#[tokio::test]
async fn accepting_merges_a_copy_once() {
    let lab = Lab::new();
    lab.edit(|room, _| isolate(room));
    let started = lab.act(action("accept")).unwrap();
    let run = lab.run();
    assert_eq!(started["runId"], run["id"]);
    assert_ne!(run["id"], "first");
    assert_eq!(run["accepted"]["code"], "REVIEW_BLOCKED");
    assert_eq!(run["steps"][1]["status"], "failed", "nobody reviews it now");

    // Merged already. Only the commit that was asked for is left.
    let lab = Lab::new();
    lab.finish();
    lab.edit(|room, _| {
        isolate(room);
        let run = &mut room["nativeRun"];
        run["error"] = Value::Null;
        run["merge"] = json!({"head":"def","patched":true});
        run["commitAsked"] = json!(true);
        run["facts"] = json!({"files":[],"commits":[],"uncommitted":1});
    });
    assert_eq!(lab.view()["state"], "blocked");
    assert_eq!(lab.act(action("accept")).unwrap()["runId"], "first");
    let run = lab.run();
    assert_eq!(
        (&run["id"], &run["status"]),
        (&json!("first"), &json!("done"))
    );
    assert_eq!(lab.view()["state"], "accepted");
}

/// A later question in the same room, answered normally.
fn answer(room: &mut Value) {
    let mut next = json!({"id":"question","batch":"other","write":false,"deciding":false});
    keep_open(room, &next);
    archive(room).unwrap();
    next["classic"] = json!(true);
    next["mode"] = json!("discuss");
    next["status"] = json!("done");
    next["steps"] = json!([{"stepId":"answer","role":"work","agent":"claude","status":"done"}]);
    room["nativeRun"] = next;
}

#[tokio::test]
async fn a_later_answer_neither_closes_the_open_run_nor_turns_the_room_green() {
    let lab = Lab::new();
    lab.edit(|room, _| answer(room));
    let view = lab.view();
    assert_eq!(view["run"]["outcome"]["state"], "answered");
    assert_eq!(view["state"], "unverified");
    let open = &view["openRun"];
    assert_eq!(open["id"], "first");
    assert_eq!(open["outcome"]["state"], "unverified");
    assert_eq!(ids(&open["outcome"]["actions"])[0], "allow_tests_retry");
    let history = rows(&view["history"]);
    let entry = history.iter().find(|h| h["id"] == "first").unwrap();
    assert_eq!(entry["outcome"], open["outcome"]);

    // Its buttons still work, and the answer stays in the history.
    lab.act(action("allow_tests_retry")).unwrap();
    let room = lab.room();
    assert_eq!(room["nativeRun"]["batch"], "batch");
    assert!(room["nativeOpenRun"].is_null());
    assert!(rows(&room["history"]).iter().any(|h| h["id"] == "question"));
}

#[tokio::test]
async fn new_work_or_a_later_edit_of_the_same_files_ends_the_open_run() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        answer(room);
        room["nativeCheckpoints"] = json!([
            {"id":"c1","batch":"batch","runId":"first","at":"2026-01-01T00:00:00Z",
             "changes":[{"path":"src/a.js","undone":false}]},
            {"id":"c2","batch":"later","runId":"later","at":"2026-01-02T00:00:00Z",
             "changes":[{"path":"src/b.js","undone":false}]}]);
    });
    let offers = |lab: &Lab| ids(&lab.view()["openRun"]["outcome"]["actions"]);
    assert!(offers(&lab).contains(&"allow_tests_retry".to_owned()));
    // The findings of the review describe text that is gone.
    lab.edit(|room, _| {
        room["nativeCheckpoints"][1]["changes"][0]["path"] = json!("src/a.js");
    });
    assert!(!offers(&lab).contains(&"allow_tests_retry".to_owned()));
    assert_eq!(lab.act(action("allow_tests_retry")), Err("STALE_RUN"));

    lab.edit(|room, _| keep_open(room, &json!({"id":"new","batch":"new","write":true})));
    let view = lab.view();
    assert!(view["openRun"].is_null());
    assert_eq!(view["state"], "answered");
}

#[test]
fn an_imported_room_brings_no_run_that_could_go_on() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let open = |data: &str, import: Option<&Path>| {
        Studio::open(&root.path().join(data), &project, true, import).unwrap()
    };
    let room = Lab::new().room();
    let saved = open("old", None);
    {
        let mut s = saved.lock().unwrap();
        let mut next = s.data.clone();
        next["rooms"] = json!([{"id":"r","name":"R","workspace":s.project,"history":[],"tasks":[],
            "messages":[],"nativeOpenRun":room["nativeRun"]}]);
        s.commit(next).unwrap();
    }
    let copy = open("new", Some(&root.path().join("old/native-rooms.json")));
    let s = copy.lock().unwrap();
    assert_eq!(s.data["rooms"][0]["id"], "r");
    assert!(s.data["rooms"][0]["nativeOpenRun"].is_null());
    assert!(rooms::view(&s, "r").unwrap()["openRun"].is_null());
}

#[test]
fn an_agent_names_the_buttons_as_the_screen_does() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/run-state.js");
    let screen = std::fs::read_to_string(path).unwrap();
    for id in [
        "allow_tests_retry",
        "accept",
        "merge_retry",
        "keep_copy",
        "discard_copy",
        "undo",
        "login",
        "environment",
    ] {
        let shown = format!("{id}: {{ label: '{}'", label(id).unwrap());
        assert!(screen.contains(&shown), "{id}");
    }
}
