use super::*;

fn work() -> Value {
    json!({
        "action":"work","write":true,"message":"two changes",
        "tasks":[{"agent":"codex","stepId":"edit","title":"Edit","instruction":"Change both",
            "scope":"workspace","phase":"implement","dependsOn":[],"computerUse":false}],
        "requirements":[
            {"id":"R1","source":"S1","criterion":"settings stored","stepIds":["edit"],"browser":false},
            {"id":"R2","source":"S2","criterion":"button works","stepIds":["edit"],"browser":true}
        ]
    })
}

fn room() -> Value {
    let mut room = json!({"id":"room","workspace":"/project","coordinator":"codex",
        "enabledAgents":["codex","claude"],"tasks":[],"messages":[],"history":[]});
    let body = json!({"mode":"auto","text":"Save file.cfg. 按鈕也要能使用。"});
    let project = Path::new("/project");
    let mut run = prepare(&room, &body, true, project).unwrap();
    automatic_turn::arm(&room, &mut run, &body, true, project).unwrap();
    run["id"] = json!("run");
    run["status"] = json!("running");
    room["nativeRun"] = run;
    room
}

fn report(ids: &[&str]) -> Value {
    json!({"message":"Checked","verdict":"PASS","findings":[],
        "checks":ids.iter().map(|id| json!({"id":id,"status":"passed","evidence":format!("observed {id}")})).collect::<Vec<_>>()})
}

#[test]
fn automatic_omissions_are_corrected_before_any_task_is_materialized() {
    for (field, value) in [
        ("source", json!("S1")),
        ("source", json!("Unrelated sentence")),
        ("criterion", json!(" ")),
        ("stepIds", json!(["unknown"])),
        ("stepIds", json!(["edit", "edit"])),
        ("stepIds", json!([])),
        ("browser", json!("false")),
        ("skip", json!(true)),
    ] {
        let mut room = room();
        let mut proposal = work();
        proposal["requirements"][1][field] = value;
        decision(&mut room, 0, &proposal.to_string(), None).unwrap();
        assert_eq!(
            room["nativeRun"]["decisionRetry"], INVALID_PLAN,
            "{proposal}"
        );
        assert!(rows(&room["tasks"]).is_empty());
        assert!(room["nativeRun"]["requirements"].is_null());
        decision(&mut room, 0, &work().to_string(), None).unwrap();
        assert_eq!(
            room["nativeRun"]["steps"][1]["requirementIds"],
            json!(["R1", "R2"])
        );
    }
}

#[test]
fn a_name_that_is_already_taken_is_never_kept() {
    for name in [
        json!("edit"),
        json!("R1"),
        json!("repair2"),
        json!("기준 2"),
        json!(7),
    ] {
        // A decision that edits goes back to its author first.
        let mut room = room();
        let mut proposal = work();
        proposal["requirements"][1]["id"] = name;
        decision(&mut room, 0, &proposal.to_string(), None).unwrap();
        assert_eq!(room["nativeRun"]["decisionRetry"], INVALID_PLAN);
        decision(&mut room, 0, &proposal.to_string(), None).unwrap();
        let run = &room["nativeRun"];
        assert_eq!(run["steps"][1]["requirementIds"], json!(["R1", "R2"]));
        assert_eq!(run["requirements"][1]["criterion"], "button works");
        assert_eq!(browser_ids(run, &run["steps"][1]), ["R2"]);
        // A team plans within what it already may do.
        let mut team = json!({"classic":true,"mode":"team","write":true,"text":run["text"],
            "steps":[{"stepId":"plan","role":"plan","agent":"codex"}]});
        let plan = slips::plan(&team, &proposal.to_string());
        let mut steps = [step("edit", "codex", "work", "x", &[], true)];
        bind(&mut team, &reply::decode(&plan), &mut steps).unwrap();
        assert_eq!(team["requirements"][1]["id"], "R2");
    }
}

#[test]
fn one_writer_owes_every_criterion_after_a_repair_and_browser_evidence_must_match() {
    let mut room = room();
    decision(&mut room, 0, &work().to_string(), None).unwrap();
    let run = &mut room["nativeRun"];
    assert_eq!(run["requirements"][0]["source"], "Save file.cfg.");
    assert_eq!(run["requirements"][1]["source"], "按鈕也要能使用。");
    let review = &run["steps"][1];
    assert_eq!(review["browserRequired"], true);
    assert_eq!(browser_ids(run, review), ["R2"]);
    assert_eq!(checks::review_ids(run, review), ["edit", "R1", "R2"]);
    let prompt = review_prompt(run, review);
    assert!(prompt.contains("button works"));
    let mut writer_prompt = String::new();
    reply::prompt(run, &run["steps"][0], &mut writer_prompt);
    assert!(writer_prompt.contains("settings stored"));
    assert_eq!(
        review_decision(&report(&["edit", "R1"]).to_string(), run, 1),
        None
    );
    let mut first = report(&["edit", "R1", "R2"]);
    first["checks"][1]["status"] = json!("failed");
    first["checks"][2]["status"] = json!("not_run");
    first["verdict"] = json!("FIX");
    assert_eq!(review_decision(&first.to_string(), run, 1), Some("FIX"));
    link_repair(
        &mut run["steps"][1],
        "repair1",
        Some(rows(&first["checks"])),
    )
    .unwrap();
    run["steps"][0]["status"] = json!("done");
    array(&mut run["steps"]).unwrap().insert(1,json!({
        "stepId":"repair1","status":"done","role":"work","agent":"codex","write":true,"dependsOn":["edit"]
    }));
    let review = &run["steps"][2];
    assert_eq!(checks::review_ids(run, review), ["repair1", "R1", "R2"]);
    assert_eq!(browser_ids(run, review), ["R2"]);
    assert_eq!(
        review_decision(&report(&["repair1"]).to_string(), run, 2),
        None
    );
    let accepted = report(&["repair1", "R1", "R2"]);
    assert_eq!(review_decision(&accepted.to_string(), run, 2), Some("PASS"));
    let mut row = json!({"text":accepted.to_string(),"nativeReview":true});
    reply::interpret(&mut room, 2, &mut row).unwrap();
    let run = &mut room["nativeRun"];
    run["steps"][2]["status"] = json!("done");
    run["steps"][2]["reviewAccepted"] = json!(true);
    assert!(!complete(run));
    assert_eq!(status(run, &run["requirements"][0]), "passed");
    assert_eq!(status(run, &run["requirements"][1]), "not_run");
    run["steps"][2]["browserProof"] = json!({"runId":"run","stepId":"final-review","status":"observed",
        "checks":[{"id":"R1","status":"observed"}]});
    assert!(!complete(run));
    run["steps"][2]["browserProof"]["checks"][0]["id"] = json!("R2");
    assert!(complete(run));
    run["steps"][2]["browserProof"]["runId"] = json!("earlier");
    assert!(!complete(run));
    run["steps"][2]["browserProof"]["runId"] = json!("run");
    run["id"] = json!("retry");
    assert!(complete(run)); // A new attempt retains completed steps.
    let mut incomplete = run.clone();
    incomplete["requirements"].as_array_mut().unwrap().pop();
    assert!(!complete(&incomplete));
    incomplete
        .as_object_mut()
        .unwrap()
        .shift_remove("requirements");
    assert!(!complete(&incomplete));
    run["steps"][2]["reviewAccepted"] = json!(false);
    assert!(!complete(run));
    run["steps"][2]["reviewAccepted"] = json!(true);
    // A test that did not run holds nothing up if the run needs none.
    run["steps"][2]["requirementChecks"][0]["status"] = json!("not_run");
    assert!(!complete(run));
    for (state, done) in [("verified", true), ("unverified", false)] {
        run["steps"][2]["proof"] = json!({"status":state});
        assert_eq!(complete(run), done, "{state}");
    }
    run["steps"][2]["requirementChecks"] = json!([]);
    assert!(!complete(run));
}

#[test]
fn an_appended_fix_keeps_old_checks_and_renames_conflicting_ids() {
    let mut room = room();
    decision(&mut room, 0, &work().to_string(), None).unwrap();
    let mut run = room["nativeRun"].take();
    let incoming = run.clone();
    let mut steps = rows(&run["steps"]).to_vec();
    steps.insert(1, step("fix-edit", "claude", "work", "fix", &[], true));
    let renames = HashMap::from([("edit".into(), "fix-edit".into())]);
    append(&mut run, &incoming, &renames, &mut steps).unwrap();
    assert_eq!(run["requirements"][0]["stepIds"], json!(["edit"]));
    assert_eq!(run["requirements"][2]["stepIds"], json!(["fix-edit"]));
    assert_eq!(
        steps[2]["requirementIds"],
        json!(["R1", "R2", "followup-1", "followup-2"])
    );
    assert_eq!(browser_ids(&run, &steps[2]), ["R2", "followup-2"]);
}

#[test]
fn what_two_plans_leave_out_is_given_to_the_last_editor_and_checked_on_its_own() {
    let mut run = room()["nativeRun"].take();
    run["steps"][0]["role"] = json!("plan");
    let mut steps = [
        step("edit", "codex", "work", "save settings", &[], true),
        step(
            "review",
            "claude",
            "review",
            "review",
            &["edit".into()],
            false,
        ),
    ];
    let mut proposal = work();
    proposal["requirements"] = json!([]);
    assert!(!admit_plan(&mut run, 0, &proposal.to_string(), &mut steps).unwrap());
    assert_eq!(run["steps"][0]["status"], "waiting");
    assert!(run.get("requirements").is_none());
    let refused = run.clone();
    assert!(admit_plan(&mut run, 0, &work().to_string(), &mut steps).unwrap());
    assert_eq!(steps[1]["requirementIds"], json!(["R1", "R2"]));
    assert_eq!(steps[0]["instruction"], "save settings");
    // Without any list the older, weaker format is no way out either.
    let mut unlisted = proposal.clone();
    unlisted
        .as_object_mut()
        .unwrap()
        .shift_remove("requirements");
    for plan in [proposal, unlisted] {
        let (mut run, mut steps) = (refused.clone(), steps.clone());
        assert!(admit_plan(&mut run, 0, &plan.to_string(), &mut steps).unwrap());
        let listed: Vec<_> = rows(&run["requirements"])
            .iter()
            .map(|r| (r["criterion"].as_str().unwrap(), r["stepIds"].clone()))
            .collect();
        assert_eq!(
            listed,
            [
                ("요청 내용: Save file.cfg.", json!(["edit"])),
                ("요청 내용: 按鈕也要能使用。", json!(["edit"]))
            ]
        );
        assert_eq!(steps[1]["requirementIds"], json!(["added-1", "added-2"]));
        let work = steps[0]["instruction"].as_str().unwrap();
        assert!(work.starts_with("save settings\n"));
        assert!(work.contains("Save file.cfg.") && work.contains("按鈕也要能使用。"));
    }
}

#[test]
fn a_list_that_stays_wrong_keeps_what_can_be_checked() {
    let mut run = room()["nativeRun"].take();
    slips::send_back(&mut run, &[], &Value::Null);
    let edit = |id: &str| step(id, "codex", "work", &format!("do {id}"), &[], true);
    let mut steps = [edit("edit"), edit("toggle"), edit("help")];
    let proposal = json!({"requirements":[
        {"id":"R1","source":"S1","criterion":"","stepIds":["edit"],"browser":"true"},
        {"id":"R2","source":"S9","criterion":"looks right","stepIds":["gone"],"browser":false,"skip":true},
        "not a requirement"
    ]});
    bind(&mut run, &proposal, &mut steps).unwrap();
    let list: Vec<_> = rows(&run["requirements"])
        .iter()
        .map(|r| json!([r["id"], r["criterion"], r["stepIds"], r["browser"]]))
        .collect();
    assert_eq!(
        list,
        [
            json!(["R1", "Save file.cfg.", ["edit"], true]),
            json!(["R2", "looks right", ["help"], false]),
            json!(["added-1", "요청 내용: 按鈕也要能使用。", ["help"], false]),
            json!(["added-2", "과제: do toggle", ["toggle"], false]),
        ]
    );
    // It is checked against everything, because nobody knows which part it meant.
    assert_eq!(run["requirements"][1]["source"], run["text"]);
    assert!(
        rows(&run["requirements"])
            .iter()
            .all(|r| r.get("skip").is_none())
    );
}

#[test]
fn structured_plans_and_approval_preserve_only_selected_writers() {
    let mut plan = work();
    plan.as_object_mut().unwrap().shift_remove("action");
    plan.as_object_mut().unwrap().shift_remove("write");
    let mut second = plan["tasks"][0].clone();
    second["stepId"] = json!("toggle");
    array(&mut plan["tasks"]).unwrap().push(second);
    let mut run = room()["nativeRun"].take();
    run["mode"] = json!("plan");
    let mut steps = coordinator::decide(&plan.to_string(), &["codex".into()], true).unwrap();
    assert!(!steps.fallback);
    for raw in [json!([]), json!(null), plan["requirements"].clone()] {
        let mut missing = plan.clone();
        missing["requirements"] = raw;
        assert_eq!(
            bind_plan(&mut run, &missing.to_string(), &mut steps.steps),
            Err(INVALID_PLAN)
        );
    }
    plan["requirements"][1]["source"] = json!("按鈕也要能使用。");
    plan["requirements"][1]["stepIds"] = json!(["toggle"]);
    bind_plan(&mut run, &plan.to_string(), &mut steps.steps).unwrap();
    assert!(complete(&run));
    let mut executing = json!({"mode":"work"});
    approved(&mut executing, &run, &steps.steps[1..]).unwrap();
    assign(&executing, &mut steps.steps[1..]).unwrap();
    assert_eq!(rows(&executing["requirements"]).len(), 1);
    assert_eq!(executing["partialApproval"], true);
    assert_eq!(steps.steps[2]["requirementIds"], json!(["R2"]));
    assert_eq!(steps.steps[2]["browserRequired"], true);
    assert!(!complete(&executing));
}

#[test]
fn clarification_requires_both_the_original_request_and_the_latest_answer() {
    let mut room = room();
    room["nativeRun"] = json!({"id":"first","status":"done","mode":"discuss","awaitingReply":true,
        "text":"Change the button","priorRequest":"Change the button","priorAnswers":["On mobile"]});
    let body = json!({"mode":"auto","text":"Use the primary variant"});
    let run = prepare(&room, &body, true, Path::new("/project")).unwrap();
    assert_eq!(
        sources(&run),
        ["Change the button", "On mobile", "Use the primary variant"]
    );
    let steps = [step("edit", "codex", "work", "edit", &[], true)];
    let mut entries = work()["requirements"].take();
    entries[0]["source"] = json!("S3");
    assert_eq!(validate(&run, &entries, &steps), Err(INVALID_PLAN));
    entries
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"R3","source":"S1","criterion":"button changes",
        "stepIds":["edit"],"browser":true}));
    assert!(validate(&run, &entries, &steps).is_ok());
    assert_eq!(
        legacy(&run, &steps)[0]["source"],
        "Change the button\nOn mobile\nUse the primary variant"
    );
    let current = "가".repeat(1900);
    let long = json!({"priorRequest":"initial","priorAnswers":[utf16_prefix(&current,1800)],"text":current});
    assert_eq!(sources(&long), ["initial", &current]);
}

#[test]
fn a_quotation_belongs_to_the_words_about_it() {
    let parts = |text: &str| sources(&json!({"text":text}));
    assert_eq!(
        parts("> 어느 화면을 고칠까요?\n\n결제 화면"),
        ["> 어느 화면을 고칠까요?\n결제 화면"]
    );
    assert_eq!(
        parts("합계를 고쳐줘\n> 첫 줄. 둘째 문장\n> 다음 줄\n이 부분은 빼줘. 테스트도 추가해"),
        [
            "합계를 고쳐줘",
            "> 첫 줄. 둘째 문장\n> 다음 줄\n이 부분은 빼줘.",
            "테스트도 추가해"
        ]
    );
    assert_eq!(parts("고쳐줘\n> 오류 문구"), ["고쳐줘", "> 오류 문구"]);
}

#[test]
fn one_selected_owner_can_finish_only_its_part_of_a_shared_requirement() {
    let plan = json!({"requirements":[{"id":"R1","source":"Two modules","criterion":"Both modules delivered",
        "stepIds":["selected","deferred"],"browser":false}]});
    let mut steps = [
        step("selected", "codex", "work", "Update parser only", &[], true),
        step(
            "review",
            "claude",
            "review",
            "Review",
            &["selected".into()],
            false,
        ),
    ];
    let mut run = json!({"id":"current","mode":"work"});
    approved(&mut run, &plan, &steps).unwrap();
    assign(&run, &mut steps).unwrap();
    assert_eq!(run["requirements"][0]["stepIds"], json!(["selected"]));
    assert_eq!(run["requirements"][0]["partial"], true);
    assert_eq!(
        plan["requirements"][0]["stepIds"],
        json!(["selected", "deferred"])
    );
    run["steps"] = json!(steps);
    let scoped = review_prompt(&run, &run["steps"][1]);
    assert!(scoped.contains("Update parser only"));
    assert!(!scoped.contains("Both modules delivered") && !scoped.contains("deferred"));
    run["steps"][0]["status"] = json!("done");
    run["steps"][1]["status"] = json!("done");
    run["steps"][1]["reviewAccepted"] = json!(true);
    assert!(!complete(&run));
    run["steps"][1]["requirementChecks"] = json!([{"id":"R1","status":"passed"}]);
    assert!(complete(&run));
    assert_eq!(status(&run, &run["requirements"][0]), "partial");
    assert_eq!(metrics::project(&run).unwrap()["requirements"]["done"], 0);
    run["partialApproval"] = json!(false);
    assert!(!complete(&run));
}

#[test]
fn legacy_manifests_keep_existing_ids_and_inspections_need_no_extra_review() {
    let mut room = room();
    let mut proposal = work();
    proposal
        .as_object_mut()
        .unwrap()
        .shift_remove("requirements");
    decision(&mut room, 0, &proposal.to_string(), None).unwrap();
    let run = &room["nativeRun"];
    assert_eq!(run["requirements"][0]["source"], run["text"]);
    assert_eq!(checks::review_ids(run, &run["steps"][1]), ["edit"]);
    assert!(!complete(run));
    let mut audit = json!({"classic":true,"mode":"work"});
    let mut steps = [json!({"stepId":"inspect","role":"review","write":false})];
    bind_plan(
        &mut audit,
        r#"{"message":"read only","requirements":[]}"#,
        &mut steps,
    )
    .unwrap();
    assert!(audit.get("requirements").is_none());
    assert!(complete(&audit));
    assert!(complete(&json!({"mode":"work","write":true})));
}
