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
    ] {
        assert_eq!(lab.act(body.clone()), Err("STALE_RUN"), "{body}");
    }
    assert_eq!(lab.act(json!({"action":"accept"})), Err(INVALID));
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
