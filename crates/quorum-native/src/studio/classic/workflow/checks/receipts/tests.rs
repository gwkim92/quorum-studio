use super::*;

const TYPECHECK: &str = "npm run typecheck";
const RECOVERED: &str = "테스트 1개 건너뜀, 별도 실행 2개 통과";

fn run() -> Value {
    json!({"id":"run","classic":true,"steps":[
        {"role":"work","stepId":"A","write":true},
        {"role":"work","stepId":"B","write":true},
        {"role":"review","stepId":"review","dependsOn":["A","B"],"write":false}
    ]})
}

fn report() -> Value {
    json!({"message":"Review","verdict":"BLOCKED","findings":[],"checks":[
        {"id":"A","status":"passed","evidence":"app.rs:17","verificationId":"","recheckCommand":""},
        {"id":"B","status":"not_run","evidence":"waiting for dependencies",
         "verificationId":"","recheckCommand":TYPECHECK}
    ]})
}

fn record(
    proofs: &ReviewProofs,
    check: &str,
    command: &str,
    revision: &str,
    report: Value,
) -> Value {
    let mut result = json!({"command":command,"ok":true,"exitCode":0,"truncated":false});
    proofs
        .record(
            check.to_owned(),
            Some(revision.into()),
            Some(revision.into()),
            &mut result,
            report,
        )
        .unwrap();
    result["verification"].take()
}

fn evaluate(run: &Value, proofs: &ReviewProofs, revision: &str, report: &Value) -> ReviewOutcome {
    let mut view = proofs.state.lock().unwrap().clone();
    view.revision = Some(revision.into());
    verified_outcome(&report.to_string(), run, 2, &view)
}

fn schedule(run: &mut Value, proofs: &ReviewProofs, report: &Value) -> ReviewProofs {
    let ReviewOutcome::Correct(mut detail) = evaluate(run, proofs, "rev1", report) else {
        panic!("expected a targeted recheck");
    };
    assert_eq!(detail["issue"], "recheck");
    assert_eq!(detail["checkIds"], json!(["B"]));
    assert_eq!(detail["pending"].as_array().unwrap().len(), 1);
    assert_eq!(detail["pending"][0]["command"], TYPECHECK);
    detail["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = detail;
    ReviewProofs::new(run, &run["steps"][2])
}

fn pass(report: &mut Value, receipt: &Value) {
    report["verdict"] = json!("PASS");
    report["checks"][1] = json!({"id":"B","status":"passed","evidence":"npm run typecheck exit 0",
        "verificationId":receipt["id"],"recheckCommand":""});
}

#[test]
fn recheck_preserves_only_unchanged_recovered_evidence_and_requires_a_fresh_receipt() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let mut report = report();
    record(
        &proofs,
        "A",
        "npm test",
        "rev1",
        json!({"format":"tap","passed":["one"],"skipped":["two"]}),
    );
    let recovered = record(
        &proofs,
        "A",
        "npm test",
        "rev1",
        json!({"format":"tap","passed":["two","one"]}),
    );
    assert_eq!(recovered["recovered"], true);
    report["checks"][0]["evidence"] = json!(RECOVERED);
    report["checks"][0]["verificationId"] = recovered["id"].clone();
    let retry = schedule(&mut run, &proofs, &report);
    let prior = &run["steps"][2]["reviewCorrection"];
    assert_eq!(prior["recovered"], json!(["A"]));
    assert!(prior["report"]["checks"][0].get("verificationId").is_none());

    report["checks"][0]["verificationId"] = json!("");
    let fresh = record(&retry, "B", TYPECHECK, "rev1", json!({"format":"command"}));
    pass(&mut report, &fresh);
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Pass
    ));
    assert!(matches!(
        evaluate(&run, &retry, "rev2", &report),
        ReviewOutcome::Blocked
    ));
    for (index, field, value) in [
        (0usize, "evidence", json!("app.rs:18")),
        (0, "verificationId", recovered["id"].clone()),
        (1, "verificationId", recovered["id"].clone()),
        (1, "verificationId", json!("")),
    ] {
        let mut altered = report.clone();
        altered["checks"][index][field] = value;
        assert!(
            matches!(
                evaluate(&run, &retry, "rev1", &altered),
                ReviewOutcome::Blocked
            ),
            "{altered}"
        );
    }
}

#[test]
fn not_run_needs_a_target_and_only_the_requested_command_can_clear_it() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let mut report = report();
    report["checks"][1]
        .as_object_mut()
        .unwrap()
        .shift_remove("recheckCommand");
    assert!(matches!(
        evaluate(&run, &proofs, "rev1", &report),
        ReviewOutcome::Blocked
    ));
    report["checks"][1]["recheckCommand"] = json!(TYPECHECK);
    let retry = schedule(&mut run, &proofs, &report);
    let lint = record(
        &retry,
        "B",
        "npm run lint",
        "rev1",
        json!({"format":"command"}),
    );
    let other = record(&retry, "A", TYPECHECK, "rev1", json!({"format":"command"}));
    assert_eq!(lint["complete"], true);
    assert_eq!(other["complete"], true);
    pass(&mut report, &lint);
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Blocked
    ));
    let expected = record(&retry, "B", TYPECHECK, "rev1", json!({"format":"command"}));
    for unrelated in [&lint, &other] {
        pass(&mut report, unrelated);
        assert!(matches!(
            evaluate(&run, &retry, "rev1", &report),
            ReviewOutcome::Blocked
        ));
    }
    pass(&mut report, &expected);
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Pass
    ));
}

#[test]
fn repair_keeps_both_a_skipped_suite_and_a_declared_command_on_the_new_revision() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let mut report = report();
    report["verdict"] = json!("FIX");
    report["findings"] = json!([{"scope":"review","evidence":"app.rs:17 returns the wrong key"}]);
    record(
        &proofs,
        "A",
        "npm test",
        "rev1",
        json!({"format":"tap","skipped":["case"]}),
    );
    let ReviewOutcome::Partial(partial) = evaluate(&run, &proofs, "rev1", &report) else {
        panic!("expected repair with pending checks");
    };
    assert_eq!(partial["checks"][0]["status"], "not_run");
    assert_eq!(partial["pendingVerification"].as_array().unwrap().len(), 2);
    run["steps"][2]["pendingVerification"] = partial["pendingVerification"].clone();
    let mut unsupported = report.clone();
    unsupported["findings"] = json!([]);
    unsupported["verdict"] = json!("PASS");
    unsupported["checks"][1]["status"] = json!("passed");
    assert!(matches!(
        verified_outcome(&unsupported.to_string(), &run, 2, &ProofView::default()),
        ReviewOutcome::Blocked
    ));
    let repair = ReviewProofs::new(&run, &run["steps"][2]);
    report["findings"] = json!([]);
    let receipt = record(&repair, "B", TYPECHECK, "rev2", json!({"format":"command"}));
    pass(&mut report, &receipt);
    let wrong = record(
        &repair,
        "A",
        "npm test",
        "rev2",
        json!({"format":"tap","passed":["other"]}),
    );
    report["checks"][0]["verificationId"] = wrong["id"].clone();
    assert!(
        matches!(evaluate(&run, &repair, "rev2", &report), ReviewOutcome::Correct(detail) if detail["checkIds"] == json!(["A"]))
    );
    let rerun = record(
        &repair,
        "A",
        "npm test",
        "rev2",
        json!({"format":"tap","passed":["case"]}),
    );
    assert_eq!(rerun["recovered"], true);
    report["checks"][0]["verificationId"] = rerun["id"].clone();
    assert!(matches!(
        evaluate(&run, &repair, "rev2", &report),
        ReviewOutcome::Pass
    ));
}

#[test]
fn declared_static_check_keeps_its_grant_and_new_failure_invalidates_prior_pass() {
    let mut run = run();
    let mut report = report();
    let command = "npm run verify:graph";
    report["checks"][1]["recheckCommand"] = json!(command);
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let ReviewOutcome::Correct(mut detail) = evaluate(&run, &proofs, "rev1", &report) else {
        panic!("missing static check")
    };
    assert_eq!(detail["pending"][0]["command"], command);
    assert!(!crate::terminal::review_check(
        "npm run verify:graph -- --fix"
    ));
    assert!(!crate::terminal::review_check("npm run publish"));
    detail["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = detail;
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    let receipt = record(&retry, "B", command, "rev1", json!({"format":"command"}));
    pass(&mut report, &receipt);
    report["checks"][1]["evidence"] = json!("npm run verify:graph exit 0");
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Pass
    ));
    let mut failed = json!({"command":command,"ok":false,"exitCode":1,"truncated":false});
    retry
        .record(
            "B".into(),
            Some("rev1".into()),
            Some("rev1".into()),
            &mut failed,
            json!({"format":"command"}),
        )
        .unwrap();
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Blocked
    ));
    let new = record(&retry, "B", command, "rev1", json!({"format":"command"}));
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Blocked
    ));
    report["checks"][1]["verificationId"] = new["id"].clone();
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Pass
    ));
}
