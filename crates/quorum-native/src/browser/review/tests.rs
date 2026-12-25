use super::*;

const TARGET: &str = "http://127.0.0.1:52531/app";
fn run() -> Value {
    json!({"id":"current","write":true,"classic":true,"requiresEdit":true,"status":"running",
        "nativeAccess":{"workspace":"/project","computerUse":true},
        "text":format!("Verify saving at {TARGET}"), "browserVerification":{"url":TARGET},
        "requirements":[{"id":"R1","browser":true},{"id":"R2","browser":true},{"id":"R3","browser":false}],
        "steps":[
            {"stepId":"edit","role":"work","write":true,"status":"done"},
            {"stepId":"check","role":"review","write":false,"status":"running","agent":"claude",
             "browserRequired":true,"dependsOn":["edit"],"requirementIds":["R1","R2","R3"]}]})
}

#[test]
fn browser_review_needs_a_frozen_local_grant_and_an_explicit_review_target() {
    let project = Path::new("/project");
    let ok = run();
    let binding = Binding::read(&ok, 1, project).unwrap();
    assert_eq!(binding.ids, ["R1", "R2"]);
    assert!(Binding::read(&ok, 0, project).is_none());
    assert!(Binding::read(&ok, 1, Path::new("/another")).is_none());
    for (path, value) in [
        ("/nativeAccess/computerUse", json!(false)),
        ("/steps/1/browserRequired", json!(false)),
        ("/steps/1/status", json!("done")),
        ("/steps/1/role", json!("work")),
        ("/steps/1/write", json!(true)),
        ("/status", json!("stopped")),
        ("/requiresEdit", json!(false)),
        ("/text", json!("No approved browser target")),
        ("/text", json!("Verify http://127.0.0.1:52531/another")),
        (
            "/text",
            json!(format!("Verify {TARGET} or http://localhost:52531/another")),
        ),
    ] {
        let mut invalid = ok.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        assert!(Binding::read(&invalid, 1, project).is_none(), "{path}");
    }
    for key in [
        "stopping",
        "computerUse",
        "demo",
        "remote",
        "isolated",
        "transfer",
        "fromRoom",
        "retry",
        "automationId",
        "followupId",
        "mailId",
        "mailCall",
        "mcp",
        "selectedWorktree",
        "worktree",
    ] {
        let mut invalid = ok.clone();
        invalid[key] = json!(true);
        assert!(Binding::read(&invalid, 1, project).is_none(), "{key}");
    }
    for url in [
        "",
        "file:///project",
        "https://example.invalid/",
        "http://localhost/",
        "http://local@localhost:52531/",
        "http://127.0.0.1:4387/",
        "http://[::1]:52531/",
        "http://127.0.0.1:52531/app?token=private",
    ] {
        let mut invalid = ok.clone();
        invalid["browserVerification"]["url"] = json!(url);
        assert!(Binding::read(&invalid, 1, project).is_none(), "{url}");
        let result = unavailable(&invalid, &invalid["steps"][1]);
        assert_eq!(result["status"], "not_run");
        assert_eq!(result["reason"], URL);
    }
    assert!(unavailable(&ok, &ok["steps"][0]).is_null());
}

#[test]
fn browser_review_limits_the_catalog_and_each_request_to_one_named_check() {
    let mut access = Binding::read(&run(), 1, Path::new("/project")).unwrap();
    let tools = access.tools();
    assert_eq!(tools.len(), 4);
    for (i, t) in tools.iter().enumerate() {
        assert_eq!(t["name"], NAMES[i]);
        let input = &t["inputSchema"];
        assert!(
            input["required"]
                .as_array()
                .unwrap()
                .contains(&json!("checkId"))
        );
        assert_eq!(input["properties"]["checkId"]["enum"], json!(["R1", "R2"]));
    }
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["url"]["enum"],
        json!([TARGET])
    );
    for name in [
        NAMES[4],
        NAMES[5],
        "quorum_run_command",
        "quorum_computer_click",
    ] {
        assert_eq!(access.request(name, &json!({"checkId":"R1"})), Err(DENIED));
    }
    for input in [
        json!({}),
        json!({"checkId":null}),
        json!({"checkId":"R3"}),
        json!({"checkId":"R1","clearErrors":true}),
        json!({"checkId":"R1","result":"pass"}),
    ] {
        assert!(access.request(NAMES[3], &input).is_err());
    }
    for url in [
        "http://127.0.0.1:52531/other",
        "http://localhost:52531/app",
        "http://127.0.0.1:52531/app?new=1",
    ] {
        assert_eq!(
            access.request(NAMES[0], &json!({"url":url,"checkId":"R1"})),
            Err(URL)
        );
    }
    assert_eq!(
        access.request(NAMES[0], &json!({"url":TARGET,"checkId":"R2"})),
        Ok((1, json!({"url":TARGET})))
    );
    access.ids.truncate(1);
    assert_eq!(access.request(NAMES[3], &json!({})), Ok((0, json!({}))));
}

#[test]
fn open_or_unchanged_page_or_missing_result_or_stale_checkout_cannot_complete_review() {
    let revision = Some("a");
    let mut proof = Observation::default();
    assert_eq!(proof.reason(revision), Some(MISSING));
    proof.revision = Some("a".into());
    assert_eq!(proof.reason(revision), Some("BROWSER_ACTION_REQUIRED"));
    proof.clicks = 1;
    proof.before = Some("before".into());
    assert_eq!(proof.reason(revision), Some("BROWSER_RESULT_REQUIRED"));
    proof.inspected = true;
    proof.digest = proof.before.clone();
    assert_eq!(proof.reason(revision), Some("BROWSER_UNCHANGED"));
    proof.digest = Some("after".into());
    assert_eq!(proof.reason(revision), None);
    assert_eq!(proof.reason(None), Some(STALE));
    assert_eq!(proof.reason(Some("b")), Some(STALE));
    let passed = proof.summary("R1", revision);
    assert_eq!(passed["status"], "observed");
    assert_eq!(
        summary("run", "review", revision, vec![passed.clone()])["status"],
        "observed"
    );
    proof.error = Some("BROWSER_TIMEOUT");
    let mixed = summary(
        "run",
        "review",
        revision,
        vec![passed, proof.summary("R2", revision)],
    );
    assert_eq!(mixed["status"], "not_run");
    assert_eq!(mixed["reason"], "BROWSER_TIMEOUT");
    assert_eq!(
        summary("run", "review", revision, vec![])["status"],
        "not_run"
    );
}

#[test]
fn command_correction_preserves_only_complete_matching_browser_evidence() {
    let project = Path::new("/project");
    let mut run = run();
    let binding = Binding::read(&run, 1, project).unwrap();
    let revision = "a".repeat(64);
    let proof = Observation {
        revision: Some(revision.clone()),
        before: Some("b".repeat(64)),
        digest: Some("c".repeat(64)),
        clicks: 1,
        inspected: true,
        ..Observation::default()
    };
    let checks = binding
        .ids
        .iter()
        .map(|id| proof.summary(id, Some(&revision)))
        .collect();
    let mut report = summary(&binding.run, &binding.step, Some(&revision), checks);
    report["seal"] = json!(binding.seal);
    run["steps"][1]["browserProof"] = report;
    assert!(binding.previous(&run, &run["steps"][1]).is_none());
    run["steps"][1]["reviewCorrection"] = json!({"runId":"current","issue":"recheck",
        "checkout":revision,"checkIds":["edit"],"report":{"checks":[
            {"id":"edit","status":"not_run"},{"id":"R1","status":"passed"},{"id":"R2","status":"passed"}]}});
    let previous = |run: &Value| Binding::read(run, 1, project)?.previous(run, &run["steps"][1]);
    let observations = previous(&run).unwrap();
    assert_eq!(observations.len(), 2);
    assert_eq!(observations[0].reason(Some(&revision)), None);
    assert_eq!(observations[0].reason(Some("new-revision")), Some(STALE));
    for (path, value) in [
        ("/id", json!("other")),
        ("/steps/1/stepId", json!("other-step")),
        (
            "/browserVerification/url",
            json!("http://localhost:52531/other"),
        ),
        ("/steps/1/reviewCorrection/checkout", json!("other")),
        ("/steps/1/reviewCorrection/checkIds", json!(["R2"])),
        ("/steps/1/browserProof/checks/0/id", json!("R2")),
        ("/steps/1/browserProof/checks/0/clicks", json!(0)),
        ("/steps/1/browserProof/checks/0/inspected", json!(false)),
        (
            "/steps/1/browserProof/checks/1/beforeDigest",
            json!("c".repeat(64)),
        ),
        (
            "/steps/1/browserProof/checks/1/digest",
            json!("not-a-digest"),
        ),
        (
            "/steps/1/reviewCorrection/report/checks/2/status",
            json!("not_run"),
        ),
    ] {
        let mut invalid = run.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        assert!(previous(&invalid).is_none(), "{path}");
    }
}

#[test]
fn only_explicit_review_retry_can_open_a_fresh_browser_under_the_original_grant() {
    let project = Path::new("/project");
    let mut run = run();
    run["retry"] = json!(true);
    assert!(Binding::read(&run, 1, project).is_none());
    run["browserRetry"] = json!({"prior":"old","stepId":"check","url":TARGET,
        "grant":run["nativeAccess"]});
    let fresh = Binding::read(&run, 1, project).unwrap();
    assert_eq!(fresh.run, "current");
    assert!(fresh.previous(&run, &run["steps"][1]).is_none());
    // A direct, explicitly requested browser check predates the planner's
    // requirement IDs. The final reviewer still owes the original edit ID.
    let mut direct = run.clone();
    direct.as_object_mut().unwrap().shift_remove("requirements");
    direct["steps"][1]
        .as_object_mut()
        .unwrap()
        .shift_remove("requirementIds");
    assert_eq!(Binding::read(&direct, 1, project).unwrap().ids, ["edit"]);
    direct["authoredBrowserTarget"] = Value::Null;
    assert!(Binding::read(&direct, 1, project).is_none());
    for (path, value) in [
        ("/browserRetry/prior", json!("current")),
        ("/browserRetry/stepId", json!("other")),
        ("/browserRetry/url", json!("http://localhost:52531/app")),
        ("/browserRetry/grant/computerUse", json!(false)),
        ("/nativeAccess/computerUse", json!(false)),
        ("/steps/0/status", json!("waiting")),
    ] {
        let mut invalid = run.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        assert!(Binding::read(&invalid, 1, project).is_none(), "{path}");
    }
    for field in ["quotaRetryOf", "retryScope"] {
        let mut invalid = run.clone();
        invalid[field] = json!("old");
        assert!(Binding::read(&invalid, 1, project).is_none(), "{field}");
    }
}

#[test]
#[cfg(target_os = "macos")]
fn the_address_and_the_permission_may_come_after_the_run_has_ended() {
    let project = Path::new("/project");
    let mut ended = run();
    ended["text"] = json!("Verify saving");
    ended["mode"] = json!("work");
    ended["browserVerification"] = Value::Null;
    ended["nativeAccess"] = Value::Null;
    ended["status"] = json!("failed");
    ended["steps"][1]["status"] = json!("failed");
    let room = json!({"id":"room","workspace":"/project","nativeClassicAccess":{"workspace":"/project",
        "roomId":"room","fullAccess":false,"allowTestShell":false,"computerUse":true}});
    workflow::look_again(&room, &mut ended, project, false, &json!(TARGET)).unwrap();
    let mut next = ended;
    for (path, value) in [
        ("/id", json!("next")),
        ("/status", json!("running")),
        ("/steps/1/status", json!("running")),
    ] {
        *next.pointer_mut(path).unwrap() = value;
    }
    next["retry"] = json!(true);
    let binding = Binding::read(&next, 1, project).unwrap();
    assert_eq!((binding.url.as_str(), binding.ids.len()), (TARGET, 2));
    assert_eq!(binding.run, "next");
}

fn seen(revision: &str) -> Observation {
    Observation {
        revision: Some(revision.to_owned()),
        before: Some("b".repeat(64)),
        digest: Some("c".repeat(64)),
        clicks: 1,
        inspected: true,
        ..Observation::default()
    }
}

#[test]
fn an_answer_about_the_report_keeps_the_screen_only_on_the_same_checkout() {
    let project = Path::new("/project");
    let mut run = run();
    let binding = Binding::read(&run, 1, project).unwrap();
    let revision = "a".repeat(64);
    let checks = binding.ids.iter();
    let checks = checks.map(|id| seen(&revision).summary(id, Some(&revision)));
    let mut proof = summary(
        &binding.run,
        &binding.step,
        Some(&revision),
        checks.collect(),
    );
    proof["seal"] = json!(binding.seal);
    run["steps"][1]["browserProof"] = proof;
    let kept = |question: Value| {
        let mut run = run.clone();
        run["steps"][1]["reportQuestion"] = question;
        binding.previous(&run, &run["steps"][1]).is_some()
    };
    assert!(kept(json!({"runId":"current","checkout":revision})));
    assert!(!kept(json!({"runId":"current","checkout":"other"})));
    assert!(!kept(json!({"runId":"current"})));
    assert!(!kept(json!({"runId":"earlier","checkout":revision})));
    assert!(!kept(
        json!({"runId":"current","checkout":revision,"answered":true})
    ));
}

// The browser permission exists on macOS only.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_screen_counts_only_for_the_whole_checkout_it_was_seen_on() {
    use crate::studio::local::{change_room, fixture};
    let (_tmp, app, project, _) = fixture();
    let access = json!({"workspace":project,"roomId":"one","computerUse":true,
        "fullAccess":false,"allowTestShell":false});
    let mut live = run();
    live["nativeAccess"] = access.clone();
    change_room(&app, |room| {
        room["nativeClassicAccess"] = access;
        room["nativeRun"] = live.clone();
    });
    let revision = verification_stamp(&project).await.unwrap();
    let finish = async || {
        let binding = Binding::read(&live, 1, &project).unwrap();
        let mut session = Session::new("one", binding.ids.len());
        session.observations = binding.ids.iter().map(|_| seen(&revision)).collect();
        let review = Review {
            app: app.clone(),
            room: "one".into(),
            project: project.clone(),
            index: 1,
            binding,
            reused: false,
            session: Arc::new(Mutex::new(session)),
        };
        review.finish().await.unwrap()
    };
    assert_eq!(finish().await["status"], "observed");
    // A note is no file of the run, and the page may still show it.
    std::fs::write(project.join("README.md"), "later").unwrap();
    let stale = finish().await;
    assert_eq!(stale["status"], "not_run");
    assert_eq!(stale["reason"], STALE);
}
