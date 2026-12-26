use super::*;

mod shared;

impl From<&str> for Stamp {
    fn from(revision: &str) -> Self {
        Self::exact(revision.to_owned())
    }
}

fn primary(check: &str) -> Target {
    asked(check, "")
}

fn asked(check: &str, command: &str) -> Target {
    Target {
        request: None,
        check: check.to_owned(),
        cwd: String::new(),
        args: json!({"command":command}),
        receipt: None,
        origin: Origin::Reviewer,
    }
}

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
            primary(check),
            Some(revision.into()),
            Some(revision.into()),
            &mut result,
            report,
        )
        .unwrap();
    result["verification"].take()
}

fn evaluate(run: &Value, proofs: &ReviewProofs, revision: &str, report: &Value) -> ReviewOutcome {
    verified_outcome(&report.to_string(), run, 2, &proofs.view_at(revision))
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
fn a_missing_requirement_receipt_rechecks_only_that_id_and_keeps_the_full_report() {
    let mut run = run();
    run["requirements"] = json!([{"id":"R1","source":"Check types","criterion":"typecheck passes",
        "stepIds":["A","B"],"browser":false}]);
    run["steps"][2]["requirementIds"] = json!(["R1"]);
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let mut report = report();
    report["checks"][1]["id"] = json!("R1");
    report["checks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"B","status":"passed","evidence":"module.rs:11"}));
    let ReviewOutcome::Correct(mut correction) = evaluate(&run, &proofs, "rev1", &report) else {
        panic!("expected a targeted correction")
    };
    assert_eq!(correction["checkIds"], json!(["R1"]));
    correction["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = correction;
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    assert_eq!(retry.ids, ["R1"]);
    let fresh = record(&retry, "R1", TYPECHECK, "rev1", json!({"format":"command"}));
    pass(&mut report, &fresh);
    report["checks"][1]["id"] = json!("R1");
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Pass
    ));
    // Other words for a settled check change nothing.
    report["checks"][0]["evidence"] = json!("different");
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Pass
    ));
    // Without the row that was asked for, the reviewer is asked for it.
    report["checks"].as_array_mut().unwrap().remove(1);
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Ask(_)
    ));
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
    for (index, field, value, settled) in [
        (0usize, "evidence", json!("app.rs:18"), true),
        (0, "verificationId", recovered["id"].clone(), true),
        (1, "verificationId", recovered["id"].clone(), false),
        (1, "verificationId", json!(""), false),
    ] {
        let mut altered = report.clone();
        altered["checks"][index][field] = value;
        let outcome = evaluate(&run, &retry, "rev1", &altered);
        assert_eq!(matches!(outcome, ReviewOutcome::Pass), settled, "{altered}");
        assert!(settled || matches!(outcome, ReviewOutcome::Blocked));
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
            primary("B"),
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

/// The stored plan of a correction has no value of a password in its commands.
#[test]
fn a_command_with_a_value_can_be_run_again_after_it_was_stored() {
    let root = Path::new("/project");
    let command = "npm test -- --grep=pin_secret=Inv1ntedZq7kP9wLx1";
    let mut run = run();
    let mut report = report();
    report["checks"][1]["recheckCommand"] = json!(command);
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let ReviewOutcome::Correct(mut plan) = evaluate(&run, &proofs, "rev1", &report) else {
        panic!("expected a targeted recheck");
    };
    assert_eq!(
        plan["pending"][0]["command"],
        "npm test -- --grep=pin_secret=[redacted]"
    );
    assert!(!plan.to_string().contains("Inv1nted"), "{plan}");
    plan["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = plan;
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    let asked = |command: &str| retry.target(&json!({"command":command,"checkId":"B"}), root);
    assert!(asked(command).unwrap().is_some());
    assert!(asked("npm test -- --grep=other").is_err());
    let mut failed = json!({"command":command,"ok":false,"exitCode":1,"truncated":false});
    let at = || Some("rev1".into());
    let format = json!({"format":"command"});
    retry
        .record(primary("B"), at(), at(), &mut failed, format)
        .unwrap();
    let view = retry.view_at("rev1");
    assert!(view.failed_recheck("B", &run["steps"][2]["reviewCorrection"]));
    let good = record(&retry, "B", command, "rev1", json!({"format":"command"}));
    pass(&mut report, &good);
    let outcome = evaluate(&run, &retry, "rev1", &report);
    assert!(matches!(outcome, ReviewOutcome::Pass));
}

/// What the store keeps of a command with a value: its text without the value,
/// and a digest that tells it from the same command with another one.
#[test]
fn a_stored_command_is_the_same_call_only_with_the_same_value() {
    let root = Path::new("/project");
    let named = |value: &str| format!("npm test -- --grep=pin_secret={value}");
    let command = &*named("Inv1ntedZq7kP9wLx1");
    let run = run();
    let mut report = report();
    report["checks"][1]["recheckCommand"] = json!(command);
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let ReviewOutcome::Correct(mut plan) = evaluate(&run, &proofs, "rev1", &report) else {
        panic!("expected a targeted recheck");
    };
    plan["runId"] = run["id"].clone();
    let retry = |plan: &Value| {
        let mut run = run.clone();
        run["steps"][2]["reviewCorrection"] = plan.clone();
        ReviewProofs::new(&run, &run["steps"][2])
    };
    let may = |plan: &Value, check: &str, command: &str| {
        let args = json!({"command":command,"checkId":check});
        retry(plan).target(&args, root).is_ok()
    };
    let others = [
        "Inv2ntedZq7kP9wLx1",
        "Zq7$(date)kP9wLx1",
        "[redacted]",
        "$PIN_SECRET",
    ]
    .map(named);
    assert!(may(&plan, "B", command));
    let kept = Suite::stored(&plan["pending"][0]).unwrap();
    assert!(kept.calls(command) && kept.command == named("[redacted]"));
    for other in &others {
        assert!(!may(&plan, "B", other), "{other}");
        assert!(!kept.calls(other), "{other}");
    }
    assert!(crate::terminal::review_test(&others[0]));

    // Another check without a command of its own may not take this one either.
    let mut open = plan.clone();
    open["issue"] = json!("insufficient_evidence");
    open["checkIds"] = json!(["A", "B"]);
    assert!(may(&open, "A", "npm test"));
    assert!(!may(&open, "A", command));

    // A failure with another value is not the one that was asked for.
    let fails = |command: &str| {
        let retry = retry(&plan);
        let mut failed = json!({"command":command,"ok":false,"exitCode":1,"truncated":false});
        let at = || Some("rev1".into());
        let format = json!({"format":"command"});
        retry
            .record(primary("B"), at(), at(), &mut failed, format)
            .unwrap();
        retry.view_at("rev1").failed_recheck("B", &plan)
    };
    assert!(fails(command));
    assert!(!fails(&others[0]));

    // After a restart nobody can tell, so the check stays open.
    let mut unknown = open.clone();
    unknown["pending"][0]["call"] = json!("0".repeat(64));
    for check in ["A", "B"] {
        assert!(!may(&unknown, check, command), "{check}");
    }
    let settles = |rows: Value| {
        let mut run = run.clone();
        run["steps"][2]["pendingVerification"] = rows;
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        record(&proofs, "B", command, "rev1", json!({"format":"command"}));
        !proofs.view_at("rev1").missing("B")
    };
    let row = &plan["pending"][0];
    assert!(settles(json!([row])));
    assert!(!settles(json!([unknown["pending"][0]])));
    // The same text is not one command with one value.
    assert!(!settles(json!([row, unknown["pending"][0]])));

    // A room of an earlier version has the whole command and no digest.
    let mut earlier = plan.clone();
    let row = earlier["pending"][0].as_object_mut().unwrap();
    row.insert("command".into(), json!(command));
    row.shift_remove("call");
    assert!(may(&earlier, "B", command));
    assert!(!may(&earlier, "B", &others[0]));
    let row = &earlier["pending"][0];
    assert!(settles(json!([row])));
    let mut run = run.clone();
    run["steps"][2]["pendingVerification"] = json!([row]);
    let mut step = json!({});
    ReviewProofs::new(&run, &run["steps"][2])
        .view_at("rev1")
        .preserve_unfinished(&mut step);
    for key in ["command", "call"] {
        let kept = &step["pendingVerification"][0][key];
        assert_eq!(*kept, plan["pending"][0][key], "{step}");
    }
}

#[tokio::test]
async fn a_recheck_reopens_previously_verified_files_even_outside_the_checkout_stamp() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let file = root.join("build/receipt");
    std::fs::create_dir(root.join("build")).unwrap();
    std::fs::write(&file, "original").unwrap();
    let revision = crate::undo::verification_stamp(&root).await.unwrap();
    let digest = checksum_digest(&root, &root, "build/receipt")
        .await
        .unwrap();
    let command = "sha256sum build/receipt";
    let mut run = run();
    let mut report = report();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let receipt = record(&proofs, "A", command, &digest, json!({"format":"command"}));
    report["checks"][0]["verificationId"] = receipt["id"].clone();
    let view = proofs.finish_review(&root, "", &[]).await.unwrap();
    let ReviewOutcome::Correct(mut detail) = verified_outcome(&report.to_string(), &run, 2, &view)
    else {
        panic!("expected recheck of B only");
    };
    assert_eq!(detail["checkIds"], json!(["B"]));
    assert_eq!(detail["fileDigests"][command], digest);
    detail["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = detail;
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    let fresh = record(
        &retry,
        "B",
        TYPECHECK,
        &revision,
        json!({"format":"command"}),
    );
    report["checks"][0]["verificationId"] = json!("");
    pass(&mut report, &fresh);
    let view = retry.finish_review(&root, "", &[]).await.unwrap();
    assert!(matches!(
        verified_outcome(&report.to_string(), &run, 2, &view),
        ReviewOutcome::Pass
    ));
    std::fs::write(&file, "modified").unwrap();
    let view = retry.finish_review(&root, "", &[]).await.unwrap();
    assert_eq!(view.primary.revision.as_ref(), Some(&revision));
    assert!(matches!(
        verified_outcome(&report.to_string(), &run, 2, &view),
        ReviewOutcome::Blocked
    ));
    std::fs::remove_file(&file).unwrap();
    assert!(retry.finish_review(&root, "", &[]).await.unwrap().invalid);
    std::fs::write(root.join("build/other"), "original").unwrap();
    std::os::unix::fs::symlink("other", &file).unwrap();
    assert!(retry.finish_review(&root, "", &[]).await.unwrap().invalid);
}

#[test]
fn a_file_only_recheck_cannot_carry_any_unsealed_project_pass_or_test() {
    let run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let view = proofs.state.lock().unwrap().clone();
    let mut report = report();
    report["checks"][1]["recheckCommand"] = json!("sha256sum receipt");
    let outcome = |report: &Value| verified_outcome(&report.to_string(), &run, 2, &view);
    assert!(matches!(outcome(&report), ReviewOutcome::Blocked));
    report["checks"][0]["status"] = json!("not_run");
    report["checks"][0]["recheckCommand"] = json!(TYPECHECK);
    assert!(matches!(outcome(&report), ReviewOutcome::Blocked));
    report["checks"][0]["recheckCommand"] = json!("shasum -a 256 other");
    assert!(
        matches!(outcome(&report), ReviewOutcome::Correct(detail) if detail["issue"]=="recheck")
    );
}

#[test]
fn host_results_take_precedence_over_the_same_report_in_any_language() {
    let run = run();
    let mut report = report();
    report["checks"][1]["basis"] = json!("command");
    for (exit, execution) in [
        (1, json!({"format":"command"})),
        (0, json!({"format":"tap","passed":["a"],"skipped":["b"]})),
        (
            0,
            json!({"format":"summary","counts":{"passed":2,"skipped":0,"failed":1}}),
        ),
        (
            0,
            json!({"format":"summary","counts":{"passed":0,"skipped":0,"failed":0}}),
        ),
        (0, json!({"format":"incomplete"})),
    ] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let mut result =
            json!({"command":"npm test","ok":exit==0,"exitCode":exit,"truncated":false});
        proofs
            .record(
                primary("B"),
                Some("v1".into()),
                Some("v1".into()),
                &mut result,
                execution,
            )
            .unwrap();
        assert_eq!(result["verification"]["complete"], false);
        pass(&mut report, &result["verification"]);
        for evidence in ["조회 2건 통과", "success", "exécution réussie"] {
            report["checks"][1]["evidence"] = json!(evidence);
            assert!(!matches!(
                evaluate(&run, &proofs, "v1", &report),
                ReviewOutcome::Pass
            ));
        }
    }
    for result in [
        json!({"format":"tap","passed":["real"]}),
        json!({"format":"summary","counts":{"passed":2,"skipped":0,"failed":0}}),
    ] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let verified = record(&proofs, "B", "npm test", "v1", result);
        assert_eq!(verified["complete"], true);
        pass(&mut report, &verified);
        report["checks"][1]["basis"] = json!("command");
        for text in [
            "Plan/Apply/Sync/Smoke skipped, install success",
            "실측값 200. 다르면 실패.",
            "exit code 1 is returned on invalid input",
            "外部検査は対象外",
        ] {
            report["checks"][1]["evidence"] = json!(text);
            assert!(matches!(
                evaluate(&run, &proofs, "v1", &report),
                ReviewOutcome::Pass
            ));
        }
    }
}

#[test]
fn an_unexecuted_check_cannot_authorize_a_repair_or_be_hidden_by_an_observation() {
    let run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    proofs.unexecuted(asked("B", TYPECHECK), "DENIED").unwrap();
    let mut report = report();
    report["checks"][1] =
        json!({"id":"B","basis":"command","status":"failed","evidence":"test refused"});
    report["verdict"] = json!("FIX");
    assert!(
        matches!(evaluate(&run,&proofs,"rev1",&report),ReviewOutcome::Correct(v) if v["issue"]=="recheck")
    );
    report["verdict"] = json!("PASS");
    report["checks"][1]["status"] = json!("passed");
    report["checks"][1]["basis"] = json!("inspection");
    assert!(!matches!(
        evaluate(&run, &proofs, "rev1", &report),
        ReviewOutcome::Pass
    ));
    let unrelated = record(
        &proofs,
        "B",
        "npm run lint",
        "rev1",
        json!({"format":"command"}),
    );
    pass(&mut report, &unrelated);
    assert!(!matches!(
        evaluate(&run, &proofs, "rev1", &report),
        ReviewOutcome::Pass
    ));
    let fresh = record(&proofs, "B", TYPECHECK, "rev1", json!({"format":"command"}));
    pass(&mut report, &fresh);
    assert!(matches!(
        evaluate(&run, &proofs, "rev1", &report),
        ReviewOutcome::Pass
    ));
}

#[test]
fn a_real_failure_requires_the_same_suite_after_repair() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let failure = record(
        &proofs,
        "B",
        "npm test",
        "rev1",
        json!({"format":"tap","failed":["a"]}),
    );
    assert_eq!(failure["complete"], false);
    let mut report = report();
    report["checks"][1] = json!({"id":"B","status":"failed","basis":"command","evidence":"case a"});
    report["verdict"] = json!("FIX");
    let ReviewOutcome::Fix(fix) = evaluate(&run, &proofs, "rev1", &report) else {
        panic!("confirmed failure")
    };
    assert_eq!(fix["pendingVerification"][0]["command"], "npm test");
    run["steps"][2]["pendingVerification"] = fix["pendingVerification"].clone();
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    for (name, expected) in [("different", false), ("a", true)] {
        let result = record(
            &retry,
            "B",
            "npm test",
            "rev2",
            json!({"format":"tap","passed":[name]}),
        );
        pass(&mut report, &result);
        assert_eq!(
            matches!(evaluate(&run, &retry, "rev2", &report), ReviewOutcome::Pass),
            expected
        );
    }
}

#[test]
fn totals_must_include_the_previously_skipped_tests() {
    let run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let mut reply = report();
    for (passed, skipped, expected) in [(3, 1, false), (3, 0, false), (4, 0, true)] {
        let receipt = record(
            &proofs,
            "B",
            "pytest",
            "rev1",
            json!({"format":"summary","counts":{"passed":passed,"skipped":skipped,"failed":0}}),
        );
        pass(&mut reply, &receipt);
        assert_eq!(
            matches!(evaluate(&run, &proofs, "rev1", &reply), ReviewOutcome::Pass),
            expected
        );
    }
}

#[test]
fn verdict_corrections_preserve_skips_even_without_a_declared_command() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let mut reply = report();
    reply["checks"][1]["recheckCommand"] = json!("");
    reply["findings"] = json!([{"scope":"review","evidence":"a.rs:1 invalid key"}]);
    record(
        &proofs,
        "B",
        "npm test",
        "rev1",
        json!({"format":"tap","skipped":["case"]}),
    );
    let ReviewOutcome::Correct(mut detail) = evaluate(&run, &proofs, "rev1", &reply) else {
        panic!("correction")
    };
    assert_eq!(detail["issue"], "mixed_block");
    detail["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = detail;
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    reply["verdict"] = json!("FIX");
    let ReviewOutcome::Partial(partial) = evaluate(&run, &retry, "rev1", &reply) else {
        panic!("expected partial")
    };
    assert_eq!(partial["pendingVerification"][0]["command"], "npm test");
    assert_eq!(
        partial["pendingVerification"],
        run["steps"][2]["reviewCorrection"]["pending"]
    );
}

#[test]
fn missing_executables_and_empty_collection_are_not_defects() {
    let run = run();
    for (command, exit) in [
        ("npm test", 126),
        ("npm test", 127),
        ("pytest", 5),
        ("python3 -m pytest", 5),
    ] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let mut result = json!({"command":command,"ok":false,"exitCode":exit});
        assert_eq!(verification_status(&result), Some("not_run"));
        proofs
            .record(
                primary("B"),
                Some("rev1".into()),
                Some("rev1".into()),
                &mut result,
                json!({"format":"incomplete"}),
            )
            .unwrap();
        let mut reply = report();
        reply["checks"][1] =
            json!({"id":"B","basis":"command","status":"failed","evidence":"no report"});
        reply["verdict"] = json!("FIX");
        assert!(
            matches!(evaluate(&run,&proofs,"rev1",&reply),ReviewOutcome::Correct(v) if v["issue"]=="recheck")
        );
    }
    assert_eq!(
        verification_status(&json!({"command":"npm test","exitCode":5})),
        Some("failed")
    );
}

#[tokio::test]
async fn linked_recheck_preserves_each_checkout_and_revalidates_its_grant_and_stamp() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let root = home.join("project");
    let related = home.join("other project");
    for path in [&root, &related] {
        std::fs::create_dir(path).unwrap();
        std::fs::write(path.join("test.mjs"), "first").unwrap();
    }
    let live = std::slice::from_ref(&related);
    let command = "node --test test.mjs";
    let mut run = run();
    let mut report = report();
    report["checks"][1]["recheckCommand"] = json!(command);
    report["checks"][1]["recheckCwd"] = json!(related);
    let mut proofs = ReviewProofs::new(&run, &run["steps"][2]);
    proofs.linked_roots = live.to_vec();
    let primary_stamp = crate::undo::verification_stamp(&root).await.unwrap();
    record(
        &proofs,
        "B",
        command,
        &primary_stamp,
        json!({"format":"tap","skipped":["same"]}),
    );
    let view = proofs
        .finish_review(&root, &report.to_string(), live)
        .await
        .unwrap();
    let ReviewOutcome::Correct(mut detail) = verified_outcome(&report.to_string(), &run, 2, &view)
    else {
        panic!("expected recheck");
    };
    assert_eq!(rows(&detail["pending"]).len(), 2);
    assert_eq!(detail["pending"][1]["cwd"], json!(related));
    detail["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = detail;
    let mut retry = ReviewProofs::new(&run, &run["steps"][2]);
    retry.linked_roots = live.to_vec();
    let tap = json!({"format":"tap","passed":["same"]});
    let green = record(&retry, "B", command, &primary_stamp, tap.clone());
    pass(&mut report, &green);
    let view = retry.finish_review(&root, "", live).await.unwrap();
    assert!(matches!(
        verified_outcome(&report.to_string(), &run, 2, &view),
        ReviewOutcome::Blocked
    ));
    let mut result = json!({"command":command,"ok":true,"exitCode":0,"truncated":false});
    let target = retry
        .target(
            &json!({"cwd":related,"checkId":"B","command":command}),
            &root,
        )
        .unwrap()
        .unwrap();
    let linked = Stamp::exact(verification_stamp(&related).await.unwrap());
    retry
        .record(target, Some(linked.clone()), Some(linked), &mut result, tap)
        .unwrap();
    pass(&mut report, &result["verification"]);
    let view = retry.finish_review(&root, "", live).await.unwrap();
    assert!(matches!(
        verified_outcome(&report.to_string(), &run, 2, &view),
        ReviewOutcome::Pass
    ));
    assert!(retry.finish_review(&root, "", &[]).await.unwrap().invalid);
    std::fs::write(related.join("test.mjs"), "later").unwrap();
    assert!(retry.finish_review(&root, "", live).await.unwrap().invalid);
}

#[tokio::test]
async fn a_linked_repository_keeps_its_name_when_a_report_adds_a_slash() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let [root, linked] = ["project", "linked"].map(|name| home.join(name));
    for path in [&root, &linked] {
        std::fs::create_dir(path).unwrap();
    }
    let run = run();
    let mut proofs = ReviewProofs::new(&run, &run["steps"][2]);
    proofs.linked_roots.push(linked.clone());
    let mut report = report();
    report["checks"][1]["recheckCommand"] = json!("node --test");
    report["checks"][1]["recheckCwd"] = json!(format!("{}/", linked.display()));
    let text = report.to_string();
    let live = proofs.linked_roots.clone();
    let view = proofs.finish_review(&root, &text, &live).await.unwrap();
    let ReviewOutcome::Correct(detail) = verified_outcome(&text, &run, 2, &view) else {
        panic!("expected recheck");
    };
    assert_eq!(detail["pending"][0]["cwd"], json!(linked));
}

#[tokio::test]
async fn linked_only_recheck_preserves_no_other_pass_when_primary_is_unavailable() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let root = home.join("primary");
    let related = home.join("linked");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&related).unwrap();
    // Nobody knows which folder this will be a moment later.
    std::fs::remove_dir(&root).unwrap();
    std::os::unix::fs::symlink(&related, &root).unwrap();
    let run = run();
    let mut proofs = ReviewProofs::new(&run, &run["steps"][2]);
    proofs.linked_roots.push(related.clone());
    let mut report = report();
    for check in report["checks"].as_array_mut().unwrap() {
        check["status"] = json!("not_run");
        check["recheckCommand"] = json!("node --test");
        check["recheckCwd"] = json!(related);
    }
    let view = proofs
        .finish_review(&root, &report.to_string(), &proofs.linked_roots)
        .await
        .unwrap();
    assert!(view.primary.revision.is_none());
    assert!(matches!(verified_outcome(&report.to_string(),&run,2,&view),
        ReviewOutcome::Correct(detail) if detail["issue"]=="recheck" && detail["pending"][0]["revision"].as_str().is_some_and(|s| s.len()==64)));
    report["checks"][0] =
        json!({"id":"A","status":"passed","basis":"inspection","evidence":"file:1"});
    assert!(matches!(
        verified_outcome(&report.to_string(), &run, 2, &view),
        ReviewOutcome::Blocked
    ));
}

#[tokio::test]
async fn legacy_inventories_require_fresh_discovery_and_real_tests_at_the_same_target() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let list = "npm test -- --list";
    let mut run = run();
    run["steps"][2]["pendingVerification"] =
        json!([{"command":list,"check":"B","revision":"old","names":""}]);
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let inventory = json!({"format":"inventory"});
    let tests = json!({"format":"tap","passed":["search"]});
    assert!(record(&proofs, "B", list, &rev, inventory.clone()).is_null());
    record(&proofs, "A", "npm test", &rev, tests.clone());
    record(&proofs, "B", TYPECHECK, &rev, json!({"format":"command"}));
    assert!(
        proofs
            .finish_review(&root, "", &[])
            .await
            .unwrap()
            .missing("B")
    );
    let real = record(&proofs, "B", "npm test", &rev, tests.clone());
    let view = proofs.finish_review(&root, "", &[]).await.unwrap();
    assert!(view.confirms("B", real["id"].as_str().unwrap(), false));
    let mut reply = report();
    pass(&mut reply, &real);
    assert!(matches!(
        verified_outcome(&reply.to_string(), &run, 2, &view),
        ReviewOutcome::Pass
    ));

    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    record(&proofs, "B", "npm test", &rev, tests.clone());
    record(&proofs, "B", list, "stale", inventory.clone());
    assert!(
        proofs
            .finish_review(&root, "", &[])
            .await
            .unwrap()
            .missing("B")
    );
    record(&proofs, "B", list, &rev, inventory.clone());
    record(&proofs, "B", list, &rev, json!({"format":"incomplete"}));
    assert!(
        proofs
            .finish_review(&root, "", &[])
            .await
            .unwrap()
            .missing("B")
    );

    run["steps"][2]["pendingVerification"][0]["names"] = json!("total:1");
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    record(&proofs, "B", list, &rev, inventory);
    record(&proofs, "B", "npm test", &rev, tests);
    assert!(
        proofs
            .finish_review(&root, "", &[])
            .await
            .unwrap()
            .missing("B")
    );
}

#[test]
fn a_named_rerun_can_upgrade_aggregate_coverage_but_never_the_reverse() {
    let run = run();
    let summary = json!({"format":"summary","counts":{"passed":2,"skipped":0,"failed":0}});
    let skipped = json!({"format":"summary","counts":{"passed":1,"skipped":1,"failed":0}});
    for (prior, latest, covered) in [
        (
            skipped.clone(),
            json!({"format":"tap","passed":["one"]}),
            false,
        ),
        (
            skipped.clone(),
            json!({"format":"tap","passed":["one","two","three"]}),
            false,
        ),
        (
            skipped.clone(),
            json!({"format":"tap","passed":["one"],"skipped":["two"]}),
            false,
        ),
        (
            skipped,
            json!({"format":"tap","passed":["one","two"]}),
            true,
        ),
        (
            json!({"format":"tap","passed":["one"],"skipped":["two"]}),
            summary,
            false,
        ),
    ] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        record(&proofs, "B", "npm test", "rev", prior);
        let id = record(&proofs, "B", "npm test", "rev", latest);
        let mut reply = report();
        pass(&mut reply, &id);
        assert_eq!(id["recovered"], covered);
        assert_eq!(
            matches!(evaluate(&run, &proofs, "rev", &reply), ReviewOutcome::Pass),
            covered
        );
    }
}

#[test]
fn a_blocked_correction_keeps_new_obligations_without_reusing_receipts() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let correction = schedule(&mut run, &proofs, &report());
    let passed = record(
        &correction,
        "B",
        TYPECHECK,
        "rev1",
        json!({"format":"command"}),
    );
    record(
        &correction,
        "B",
        "npm test",
        "rev1",
        json!({"format":"tap","skipped":["one"]}),
    );
    correction
        .state
        .lock()
        .unwrap()
        .preserve_unfinished(&mut run["steps"][2]);
    run["id"] = json!("fresh");
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    let pending = &run["steps"][2]["pendingVerification"];
    assert_eq!(rows(pending).len(), 1);
    assert_eq!(pending[0]["command"], "npm test");
    assert!(!pending.to_string().contains(passed["id"].as_str().unwrap()));
    let mut reply = report();
    pass(&mut reply, &passed);
    assert!(!matches!(
        evaluate(&run, &retry, "rev2", &reply),
        ReviewOutcome::Pass
    ));
    let complete = record(
        &retry,
        "B",
        "npm test",
        "rev2",
        json!({"format":"tap","passed":["one"]}),
    );
    pass(&mut reply, &complete);
    assert!(matches!(
        evaluate(&run, &retry, "rev2", &reply),
        ReviewOutcome::Pass
    ));
}

fn tap_cases(passed: &[&str], skipped: &[&str], failed: &[&str]) -> Value {
    let ids = |names: &[&str]| {
        names
            .iter()
            .map(|name| format!("{:x}", Sha256::digest(format!("test.mjs:1:1:{name}"))))
            .collect::<Vec<_>>()
    };
    json!({"format":"tap","passed":passed,"skipped":skipped,"failed":failed,
        "cases":{"passed":ids(passed),"skipped":ids(skipped),"failed":ids(failed)}})
}

async fn accepts_tap(run: &Value, proofs: &ReviewProofs, root: &Path, receipt: &Value) -> bool {
    let mut reply = report();
    pass(&mut reply, receipt);
    reply["checks"][1]["basis"] = json!("command");
    reply["checks"][1]["evidence"] = json!("TAP results");
    let text = reply.to_string();
    let view = proofs
        .finish_review(root, &text, &proofs.linked_roots)
        .await
        .unwrap();
    matches!(verified_outcome(&text, run, 2, &view), ReviewOutcome::Pass)
}

#[tokio::test]
async fn complementary_tap_runs_issue_one_citable_result_until_a_later_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let observe = |command, cases| record(&proofs, "B", command, &rev, cases);
    let first = observe("npm test", tap_cases(&["one"], &["two"], &[]));
    assert_ne!(first["coverage"]["complete"], true);
    let last = observe("node --test", tap_cases(&["two"], &["one"], &[]));
    assert_eq!(last["complete"], false);
    assert_eq!(last["coverage"]["complete"], true);
    assert!(accepts_tap(&run, &proofs, &root, &last).await);
    assert!(!accepts_tap(&run, &proofs, &root, &first).await);
    observe("npm test", tap_cases(&["one"], &[], &["two"]));
    assert!(!accepts_tap(&run, &proofs, &root, &last).await);
}

#[tokio::test]
async fn only_identified_skips_can_be_covered_by_another_command() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let run = run();
    let skipped = tap_cases(&["one"], &["two"], &[]);
    let passed = tap_cases(&["two"], &[], &[]);
    let mut other_file = passed.clone();
    other_file["cases"]["passed"][0] = json!(format!("{:x}", Sha256::digest("other.mjs:1:1:two")));
    let mut malformed = skipped.clone();
    malformed["cases"]["skipped"] = json!(["z".repeat(64)]);
    let mut malformed_pass = passed.clone();
    malformed_pass["cases"]["passed"] = malformed["cases"]["skipped"].clone();
    let mut mismatched = skipped.clone();
    mismatched["cases"]["passed"] = json!([]);
    for (prior, latest) in [
        (skipped.clone(), other_file),
        (skipped, json!({"format":"tap","passed":["two"]})),
        (malformed, malformed_pass),
        (mismatched, passed.clone()),
        (tap_cases(&["one"], &[], &["two"]), passed),
    ] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        record(&proofs, "B", "npm test", &rev, prior.clone());
        let last = record(&proofs, "B", "node --test", &rev, latest.clone());
        assert_ne!(last["coverage"]["complete"], true, "{prior} {latest}");
        assert!(
            !accepts_tap(&run, &proofs, &root, &last).await,
            "{prior} {latest}"
        );
    }
}

#[tokio::test]
async fn tap_coverage_stays_with_its_check_checkout_and_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let linked = tempfile::tempdir().unwrap();
    let other = linked.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let other_rev = crate::undo::verification_stamp(&other).await.unwrap();
    let run = run();
    for (check, cwd, stamp) in [
        ("A", "", &rev),
        ("B", "", &"0".repeat(64)),
        ("B", other.to_str().unwrap(), &other_rev),
    ] {
        let mut proofs = ReviewProofs::new(&run, &run["steps"][2]);
        proofs.linked_roots.push(other.clone());
        let target = Target {
            cwd: cwd.into(),
            ..primary(check)
        };
        let mut result = json!({"command":"node --test","ok":true,"exitCode":0,"truncated":false});
        proofs
            .record(
                target,
                Some(stamp.as_str().into()),
                Some(stamp.as_str().into()),
                &mut result,
                tap_cases(&["two"], &[], &[]),
            )
            .unwrap();
        let last = record(
            &proofs,
            "B",
            "npm test",
            &rev,
            tap_cases(&["one"], &["two"], &[]),
        );
        assert_ne!(last["coverage"]["complete"], true);
        assert!(!accepts_tap(&run, &proofs, &root, &last).await);
    }
}

#[tokio::test]
async fn each_legacy_total_needs_an_exact_rerun_even_when_environments_complement_each_other() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let mut run = run();
    run["steps"][2]["pendingVerification"] = json!([
        {"command":"npm test","check":"B","revision":"old","names":"total:2"},
        {"command":"npm test","check":"B","revision":"old","names":"total:3"}
    ]);
    for (environment, passed, expected) in [
        ("b", &["two"][..], false),
        ("b", &["two", "three", "four"][..], false),
        ("a", &["two", "three"][..], false),
        ("b", &["two", "three"][..], true),
    ] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let mut first = tap_cases(&["one"], &["two"], &[]);
        first["environment"] = json!("a".repeat(64));
        record(&proofs, "B", "npm test", &rev, first);
        let mut second = tap_cases(passed, &["one"], &[]);
        second["environment"] = json!(environment.repeat(64));
        let last = record(&proofs, "B", "npm test", &rev, second);
        assert_eq!(last["coverage"]["complete"] == true, expected, "{last}");
        assert_eq!(
            accepts_tap(&run, &proofs, &root, &last).await,
            expected,
            "{last}"
        );
    }
}

#[tokio::test]
async fn case_identity_never_downgrades_to_a_label_or_a_different_file_on_the_same_command() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let run = run();
    let skipped = tap_cases(&[], &["same"], &[]);
    let passed = tap_cases(&["same"], &[], &[]);
    let mut foreign = passed.clone();
    foreign["cases"]["passed"][0] = json!("c".repeat(64));
    for (first, next, allowed) in [
        (skipped.clone(), foreign, false),
        (
            skipped.clone(),
            json!({"format":"tap","passed":["same"]}),
            false,
        ),
        (
            json!({"format":"tap","skipped":["same"]}),
            passed.clone(),
            true,
        ),
        (skipped, passed, true),
    ] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        record(&proofs, "B", "npm test", &rev, first);
        let latest = record(&proofs, "B", "npm test", &rev, next);
        assert_eq!(accepts_tap(&run, &proofs, &root, &latest).await, allowed);
    }
}

#[tokio::test]
async fn a_skip_after_failure_needs_new_evidence_even_across_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let observe = |cmd, data| record(&proofs, "B", cmd, &rev, data);
    observe("node --test", tap_cases(&["x"], &[], &[]));
    observe("npm test", tap_cases(&[], &[], &["x"]));
    let skip = observe("npm test", tap_cases(&[], &["x"], &[]));
    assert_ne!(skip["coverage"]["complete"], true);
    assert!(!accepts_tap(&run, &proofs, &root, &skip).await);
    let fresh = observe("node --test", tap_cases(&["x"], &[], &[]));
    assert_eq!(fresh["coverage"]["complete"], true);
    assert!(accepts_tap(&run, &proofs, &root, &fresh).await);
}

fn repaired_run(fingerprints: &[&str]) -> Value {
    let mut run = run();
    let pending: Vec<_> = fingerprints
        .iter()
        .map(|name| {
            json!({
                "check":"B","command":"npm test","revision":"previous","names":name
            })
        })
        .collect();
    run["repaired"] = json!(true);
    run["steps"][1]["status"] = json!("done");
    run["steps"][1]["reviewFeedback"] = json!({"pendingVerification":pending});
    run["steps"][2]["pendingVerification"] = json!(pending);
    run
}

#[tokio::test]
async fn repaired_inventory_must_prove_each_old_name_when_adding_regressions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let hash = format!(
        "{:x}",
        Sha256::digest(json!(["tap", ["b", "d"]]).to_string())
    );
    for (cases, repaired, allowed) in [
        (&["a", "b", "c", "d"][..], true, true),
        (&["a", "b", "c", "d"][..], false, false),
        (&["b", "c", "x", "y"][..], true, false),
    ] {
        let mut run = repaired_run(&[&hash]);
        run["repaired"] = json!(repaired);
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        assert_eq!(proofs.needs_cases(&asked("B", "npm test")), repaired);
        assert!(!proofs.needs_cases(&asked("A", "npm test")));
        assert!(!proofs.needs_cases(&asked("B", "npm test -- --list")));
        assert!(!proofs.needs_cases(&asked("B", "node --test --test-reporter=spec")));
        let last = record(&proofs, "B", "npm test", &rev, tap_cases(cases, &[], &[]));
        assert_eq!(accepts_tap(&run, &proofs, &root, &last).await, allowed);
    }
}

#[tokio::test]
async fn only_a_completed_repair_can_grow_both_observed_environments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    for (status, second, eligible) in [
        ("done", &["b", "c", "d", "e"][..], true),
        ("done", &["b", "c", "d", "e", "f"][..], false),
        ("waiting", &["b", "c", "d", "e"][..], false),
        ("done", &["other", "c", "d", "e"][..], false),
    ] {
        let mut run = repaired_run(&["total:2", "total:4"]);
        run["steps"][1]["status"] = json!(status);
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let first = record(
            &proofs,
            "B",
            "npm test",
            &rev,
            tap_cases(&["a", "c"], &["b"], &[]),
        );
        assert_ne!(first["coverage"]["complete"], true);
        let mut after = tap_cases(second, &["a"], &[]);
        after["environment"] = json!("e".repeat(64));
        let last = record(&proofs, "B", "npm test", &rev, after);
        assert_eq!(last["coverage"]["complete"] == true, eligible, "{last}");
        assert_eq!(accepts_tap(&run, &proofs, &root, &last).await, eligible);
    }
}

fn chained_repairs(first_pair: [usize; 2]) -> Value {
    let mut steps = vec![json!({"role":"work","stepId":"B","write":true,"status":"done"})];
    let mut dependencies = json!(["B"]);
    let mut pending = Vec::<Value>::new();
    for (id, sizes) in [
        ("repair1", first_pair),
        ("repair2", [4, 6]),
        ("repair3", [7, 9]),
    ] {
        // Each review carries older obligations forward without their stamp.
        for suite in &mut pending {
            suite["revision"] = json!("");
        }
        for size in sizes {
            pending.push(json!({"check":"B","command":"npm test",
                "revision":format!("before-{id}"),"names":format!("total:{size}")}));
        }
        steps.push(
            json!({"role":"work","stepId":id,"write":true,"status":"done",
            "dependsOn":dependencies,"reviewFeedback":{"pendingVerification":pending}}),
        );
        dependencies = json!([id, "B"]);
    }
    steps.push(json!({"role":"review","stepId":"review","write":false,
        "dependsOn":dependencies,"pendingCheckIds":["B"],"pendingVerification":pending}));
    json!({"id":"run","classic":true,"repaired":true,"repairCount":3,"steps":steps})
}

fn rerun_repaired_environments(run: &Value, first_rev: &str, rev: &str) -> (ReviewProofs, Value) {
    let proofs = ReviewProofs::new(run, &run["steps"][4]);
    let mut first = tap_cases(&["a", "c", "d", "e", "f", "g", "h"], &["b"], &[]);
    first["environment"] = json!("a".repeat(64));
    let partial = record(&proofs, "B", "npm test", first_rev, first);
    assert_eq!(partial["coverage"]["complete"], false);
    let mut second = tap_cases(&["b", "c", "d", "e", "f", "g", "h", "i", "j"], &["a"], &[]);
    second["environment"] = json!("b".repeat(64));
    let last = record(&proofs, "B", "npm test", rev, second);
    (proofs, last)
}

#[tokio::test]
async fn fresh_environments_must_cover_every_revision_in_the_repair_chain() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let rev = crate::undo::verification_stamp(&root).await.unwrap();
    let run = chained_repairs([1, 3]);
    // The fresh pair (8, 10) grows both environments by 7, 4 and 1 respectively.
    let (proofs, last) = rerun_repaired_environments(&run, &rev, &rev);
    assert_eq!(last["coverage"]["remaining"], 0);
    assert_eq!(last["coverage"]["complete"], true);
    let mut reply = report();
    pass(&mut reply, &last);
    reply["checks"][0]["id"] = json!("repair3");
    reply["checks"][1]["basis"] = json!("command");
    reply["checks"][1]["evidence"] = json!("TAP results");
    let text = reply.to_string();
    let view = proofs.finish_review(&root, &text, &[]).await.unwrap();
    assert!(matches!(
        verified_outcome(&text, &run, 4, &view),
        ReviewOutcome::Pass
    ));

    record(&proofs, "B", "npm test", &rev, tap_cases(&[], &[], &["b"]));
    let failed = proofs.finish_review(&root, &text, &[]).await.unwrap();
    assert!(failed.missing("B"));
    assert!(!matches!(
        verified_outcome(&text, &run, 4, &failed),
        ReviewOutcome::Pass
    ));
}

#[test]
fn missing_or_unrelated_repair_history_cannot_authorize_growth() {
    let run = chained_repairs([1, 3]);
    let mut missing = run.clone();
    missing["steps"][1]["reviewFeedback"]["pendingVerification"] = json!([]);
    let mut unrelated = run.clone();
    unrelated["steps"][2]["dependsOn"] = json!(["B"]);
    let mut unfinished = run.clone();
    unfinished["steps"][2]["status"] = json!("waiting");
    for (reason, run, first_rev) in [
        ("missing first pair", missing, "now"),
        ("unrelated first repair", unrelated, "now"),
        ("unfinished middle repair", unfinished, "now"),
        ("different gap", chained_repairs([1, 2]), "now"),
        ("stale first environment", run, "stale"),
    ] {
        let (_, last) = rerun_repaired_environments(&run, first_rev, "now");
        assert_eq!(last["coverage"]["complete"], false, "{reason}");
        assert!(
            last["coverage"]["remaining"].as_u64().unwrap() > 0,
            "{reason}"
        );
    }
}

fn pending_row(check: &str, command: &str, rev: &str, label: &str) -> Value {
    json!({"command":command, "check":check, "revision":rev, "names":label})
}

#[test]
fn carried_obligations_are_unique_without_spending_the_live_limit_on_replays() {
    let task = json!({"role":"work","stepId":"write","write":true});
    let mut step = json!({"role":"review","dependsOn":["write"]});
    let run = json!({"id":"run","classic":true,"steps":[task]});
    let row = pending_row("write", "npm test", "old", "total:2");
    step["pendingVerification"] = json!(vec![row; 64]);
    step["pendingVerification"][1]["revision"] = json!("older");
    let proofs = ReviewProofs::new(&run, &step);
    {
        let view = proofs.state.lock().unwrap();
        assert!(!view.invalid);
        assert_eq!(view.pending.len(), 1);
        assert_eq!(view.pending[0].revision, "");
    }
    for skipped in [1, 0] {
        let mut result = json!({"command":"npm test","ok":true,"exitCode":0});
        let counts = json!({"passed":2-skipped,"failed":0,"skipped":skipped});
        proofs
            .record(
                primary("write"),
                Some("new".into()),
                Some("new".into()),
                &mut result,
                json!({"format":"summary","counts":counts}),
            )
            .unwrap();
        let view = proofs.state.lock().unwrap();
        assert!(!view.invalid);
        assert_eq!(view.pending.len(), skipped);
    }
}

#[test]
fn different_obligations_and_correction_stamps_remain_distinct() {
    let rows = [
        pending_row("a", "npm test", "old", "total:1"),
        pending_row("a", "npm test", "new", "total:1"),
        pending_row("a", "npm test", "old", "total:2"),
        pending_row("a", "node --test", "old", "total:1"),
        pending_row("b", "npm test", "old", "total:1"),
        json!({"check":"a","command":"npm test","cwd":"/other","revision":"old","names":"total:1"}),
    ];
    let run = json!({"id":"run","classic":true,"steps":[
        {"role":"work","stepId":"a","write":true},{"role":"work","stepId":"b","write":true}
    ]});
    let mut step = json!({"role":"review","dependsOn":["a","b"],"pendingVerification":rows});
    let next = ReviewProofs::new(&run, &step);
    assert_eq!(next.state.lock().unwrap().pending.len(), 5);
    step["reviewCorrection"] = json!({"runId":"run","pending":rows});
    let correction = ReviewProofs::new(&run, &step);
    assert_eq!(correction.state.lock().unwrap().pending.len(), 6);
}

#[test]
fn prompt_keeps_feedback_and_shows_only_the_current_obligations_once() {
    let mut run = chained_repairs([1, 3]);
    run["steps"][3]["reviewFeedback"]["findings"] = json!([{"evidence":"still important"}]);
    let saved = run.clone();
    let prompt = review_prompt(&run, &run["steps"][4]);
    assert_eq!(prompt.matches("\"command\":\"npm test\"").count(), 1);
    for count in [1, 3, 4, 6, 7, 9] {
        assert!(prompt.contains(&format!("total:{count}")));
    }
    assert!(prompt.contains("still important"));
    assert_eq!(run, saved);
}

#[test]
fn an_overflow_of_distinct_expectations_is_still_rejected() {
    let mut run = run();
    let queue: Vec<_> = (0..65)
        .map(|i| pending_row("B", "npm test", "before", &format!("total:{}", i + 1)))
        .collect();
    run["steps"][2]["pendingVerification"] = json!(queue);
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    assert!(proofs.state.lock().unwrap().invalid);
}

#[test]
fn evidence_correction_executes_only_missing_proof_and_preserves_failures_for_repair() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let mut reply = report();
    let failing = "npm test";
    let root = Path::new("/project");
    reply["checks"][0] = json!({"id":"A","status":"failed","basis":"command","evidence":"case A"});
    reply["checks"][1] = json!({"id":"B","status":"passed","basis":"command","evidence":"scope B"});
    reply["verdict"] = json!("FIX");
    reply["findings"] = json!([{"scope":"review","evidence":"missing boundary check"}]);
    record(
        &proofs,
        "A",
        failing,
        "rev1",
        json!({"format":"tap","failed":["a"]}),
    );
    let ReviewOutcome::Correct(mut correction) = evaluate(&run, &proofs, "rev1", &reply) else {
        panic!("expected proof correction")
    };
    assert_eq!(correction["issue"], "insufficient_evidence");
    assert_eq!(correction["checkIds"], json!(["B"]));
    correction["runId"] = run["id"].clone();
    let step = &mut run["steps"][2];
    step["reviewCorrection"] = correction;
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    assert_eq!(retry.ids, ["B"]);
    let prompt = review_prompt(&run, &run["steps"][2]);
    assert!(!prompt.contains(failing), "{prompt}");
    for args in [
        json!({"command":failing,"checkId":"A"}),
        json!({"command":failing}),
        json!({"command":failing,"checkId":"B"}),
        json!({"command":"cargo build","checkId":"A"}),
    ] {
        assert!(retry.target(&args, root).is_err(), "{args}");
    }
    assert!(
        retry
            .target(&json!({"command":"git status --short"}), root)
            .unwrap()
            .is_none()
    );
    let args = json!({"command":TYPECHECK,"checkId":"B"});
    assert!(retry.target(&args, root).unwrap().is_some());
    let fresh = record(&retry, "B", TYPECHECK, "rev1", json!({"format":"command"}));
    reply["checks"][1]["verificationId"] = fresh["id"].clone();
    let ReviewOutcome::Fix(fix) = evaluate(&run, &retry, "rev1", &reply) else {
        panic!("do not lose a verified failure while correcting a different ID")
    };
    assert_eq!(
        fix["pendingVerification"],
        run["steps"][2]["reviewCorrection"]["pending"]
    );
    let mut paraphrased = reply.clone();
    paraphrased["checks"][0]["evidence"] = json!("rephrased failure");
    paraphrased["findings"] = json!([]);
    let ReviewOutcome::Fix(retained) = evaluate(&run, &retry, "rev1", &paraphrased) else {
        panic!("the host must keep the original confirmed failure")
    };
    assert_eq!(retained, fix);
    paraphrased["verdict"] = json!("PASS");
    paraphrased["checks"][0]["status"] = json!("passed");
    assert!(!matches!(
        evaluate(&run, &retry, "rev1", &paraphrased),
        ReviewOutcome::Pass
    ));
    assert!(matches!(
        evaluate(&run, &retry, "rev2", &reply),
        ReviewOutcome::Blocked
    ));
    run["id"] = json!("fresh");
    let next = ReviewProofs::new(&run, &run["steps"][2]);
    assert_eq!(next.ids, ["A", "B"]);
    assert!(!next.state.lock().unwrap().failed("A"));
}

#[test]
fn recheck_limits_commands_without_narrowing_the_review_contract() {
    let mut run = run();
    let original = ReviewProofs::new(&run, &run["steps"][2]);
    let retry = schedule(&mut run, &original, &report());
    let root = Path::new("/project");
    assert_eq!(retry.ids, ["B"]);
    assert_eq!(review_ids(&run, &run["steps"][2]), ["A", "B"]);
    for command in ["npm test", " make test ", "sha256sum secret", "cargo build"] {
        assert!(
            retry.target(&json!({"command":command}), root).is_err(),
            "{command}"
        );
    }
    assert!(
        retry
            .target(&json!({"command":TYPECHECK,"checkId":"A"}), root)
            .is_err()
    );
    assert!(
        retry
            .target(&json!({"command":TYPECHECK}), root)
            .unwrap()
            .is_some()
    );
    assert!(
        retry
            .target(&json!({"command":TYPECHECK,"cwd":"subdir"}), root)
            .is_err()
    );
}

#[test]
fn fresh_failure_on_the_requested_recheck_can_reach_repair_but_unavailability_cannot() {
    for (cmd, exit, expected) in [
        (TYPECHECK, 1, true),
        (TYPECHECK, 127, false),
        ("npm run lint", 1, false),
    ] {
        let mut run = run();
        let mut reply = report();
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let retry = schedule(&mut run, &proofs, &reply);
        let mut result = json!({"command":cmd,"ok":false,"exitCode":exit,"truncated":false});
        retry
            .record(
                primary("B"),
                Some("rev1".into()),
                Some("rev1".into()),
                &mut result,
                json!({"format":"command"}),
            )
            .unwrap();
        reply["verdict"] = json!("FIX");
        reply["checks"][1] =
            json!({"id":"B","status":"failed","basis":"command","evidence":"src/api:12"});
        assert_eq!(
            matches!(evaluate(&run,&retry,"rev1",&reply),ReviewOutcome::Fix(detail)
            if detail["pendingVerification"][0]["command"]==TYPECHECK),
            expected,
            "{cmd}, {exit}"
        );
        assert!(matches!(
            evaluate(&run, &retry, "rev2", &reply),
            ReviewOutcome::Blocked
        ));
        reply["checks"][0]["status"] = json!("failed");
        assert!(matches!(
            evaluate(&run, &retry, "rev1", &reply),
            ReviewOutcome::Blocked
        ));
    }
}

#[test]
fn an_unpinned_evidence_correction_can_reveal_a_fresh_failure_for_that_check_only() {
    let mut run = run();
    let mut reply = report();
    pass(&mut reply, &json!({"id":""}));
    reply["checks"][1]["basis"] = json!("command");
    let original = ReviewProofs::new(&run, &run["steps"][2]);
    let ReviewOutcome::Correct(mut detail) = evaluate(&run, &original, "rev1", &reply) else {
        panic!("expected missing receipt")
    };
    assert_eq!(detail["issue"], "insufficient_evidence");
    assert_eq!(detail["checkIds"], json!(["B"]));
    assert_eq!(detail["pending"], json!([]));
    detail["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = detail;
    let retry = || ReviewProofs::new(&run, &run["steps"][2]);
    let root = Path::new("/project");
    let args = json!({"command":"npm test","checkId":"B"});
    let proofs = retry();
    let target = proofs.target(&args, root).unwrap().unwrap();
    for bad in [
        json!({"command":"npm test","checkId":"A"}),
        json!({"command":"npm test","checkId":"B","cwd":"unapproved"}),
    ] {
        assert!(proofs.target(&bad, root).is_err());
    }
    reply["verdict"] = json!("FIX");
    reply["checks"][1] = json!({"id":"B","basis":"command","status":"failed","evidence":"case B"});
    let blocked = |proofs: &ReviewProofs, rev| {
        assert!(!matches!(
            evaluate(&run, proofs, rev, &reply),
            ReviewOutcome::Fix(_) | ReviewOutcome::Partial(_) | ReviewOutcome::Pass
        ));
    };
    blocked(&proofs, "rev1");
    let denied = retry();
    denied.unexecuted(target.clone(), "DENIED").unwrap();
    blocked(&denied, "rev1");
    let mut invented = reply.clone();
    invented["findings"] = json!([{"scope":"review","evidence":"new unverified defect"}]);
    assert!(matches!(
        evaluate(&run, &denied, "rev1", &invented),
        ReviewOutcome::Blocked
    ));
    for (id, command, exit, revision, report) in [
        (
            "B",
            "node --test absent.test.mjs",
            1,
            "rev1",
            json!({"format":"incomplete"}),
        ),
        ("B", "npm test", 1, "rev1", json!({"format":"opaque"})),
        (
            "B",
            "npm test",
            1,
            "rev1",
            json!({"format":"tap","passed":["ok"],"failed":[]}),
        ),
        ("A", "npm test", 1, "rev1", json!({"format":"command"})),
        ("B", "npm test", 127, "rev1", json!({"format":"command"})),
        ("B", "npm test", 1, "old", json!({"format":"command"})),
        (
            "B",
            "npm test",
            0,
            "rev1",
            json!({"format":"tap","skipped":["b"]}),
        ),
        (
            "B",
            "npm test -- --list",
            1,
            "rev1",
            json!({"format":"inventory"}),
        ),
    ] {
        let other = retry();
        let mut result = json!({"command":command,"exitCode":exit,"ok":exit==0,"truncated":false});
        other
            .record(
                primary(id),
                Some(revision.into()),
                Some(revision.into()),
                &mut result,
                report,
            )
            .unwrap();
        blocked(&other, "rev1");
    }
    let mut result = json!({"command":"npm test","exitCode":1,"ok":false,"truncated":false});
    proofs
        .record(
            target,
            Some("rev1".into()),
            Some("rev1".into()),
            &mut result,
            json!({"format":"tap","failed":["b"]}),
        )
        .unwrap();
    blocked(&proofs, "rev2");
    let ReviewOutcome::Fix(fix) = evaluate(&run, &proofs, "rev1", &reply) else {
        panic!("the targeted command failed on the original checkout")
    };
    assert_eq!(fix["checks"][0]["status"], "passed");
    assert_eq!(fix["checks"][1], reply["checks"][1]);
    assert_eq!(fix["pendingVerification"][0]["check"], "B");
    assert_eq!(fix["pendingVerification"][0]["command"], "npm test");
}

#[test]
fn a_part_of_a_command_is_no_record_of_a_claim_that_names_the_whole() {
    let run = run();
    for (ran, named, counts) in [
        ("npm test", "npm test", true),
        ("npm run test", "npm test", true),
        ("npm test -- cart.test.mjs", "npm test", false),
        ("npm test -- -t cart", "npm test", false),
        ("npm test -- --grep cart", "npm test", false),
        ("npm test --workspace=web", "npm test", false),
        ("npm test -w web", "npm test", false),
        ("cargo test cart", "cargo test", false),
        ("cargo test -p shop", "cargo test", false),
        ("npm test", "npm run lint", false),
        ("npm test", "", false),
    ] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let tests = json!({"format":"tap","passed":["a"]});
        let receipt = record(&proofs, "B", ran, "rev1", tests);
        assert_eq!(receipt["complete"], true, "{ran} {receipt}");
        let mut claim = report();
        claim["verdict"] = json!("PASS");
        claim["checks"][1] = json!({"id":"B","status":"passed","basis":"command",
            "evidence":"it passed","verificationId":"","recheckCommand":named});
        let done = matches!(evaluate(&run, &proofs, "rev1", &claim), ReviewOutcome::Pass);
        assert_eq!(done, counts, "{ran} for {named}");
        // Not for the files from after a later edit.
        assert!(!matches!(
            evaluate(&run, &proofs, "rev2", &claim),
            ReviewOutcome::Pass
        ));
    }
}

#[test]
fn wrong_receipt_cannot_be_replaced_by_running_an_unrelated_green_command() {
    let mut run = run();
    let mut reply = report();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let command = "npm test";
    record(
        &proofs,
        "B",
        command,
        "rev1",
        json!({"format":"tap","passed":["abc"]}),
    );
    pass(&mut reply, &json!({"id":"not-the-live-id"}));
    reply["checks"][1]["basis"] = json!("command");
    // It was told the right ID and still names another one.
    run["steps"][2]["reportQuestion"] = json!({"runId":run["id"],"answered":true});
    let ReviewOutcome::Correct(mut detail) = evaluate(&run, &proofs, "rev1", &reply) else {
        panic!()
    };
    assert_eq!(detail["issue"], "insufficient_evidence");
    assert_eq!(detail["pending"][0]["command"], command);
    detail["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = detail;
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    assert!(
        retry
            .target(
                &json!({"command":"sha256sum package.json","checkId":"B"}),
                Path::new("/project")
            )
            .is_err()
    );
    let unrelated = record(&retry, "B", TYPECHECK, "rev1", json!({"format":"command"}));
    pass(&mut reply, &unrelated);
    assert!(!matches!(
        evaluate(&run, &retry, "rev1", &reply),
        ReviewOutcome::Pass
    ));
    let mut fix = reply.clone();
    fix["verdict"] = json!("FIX");
    fix["checks"][1] = json!({"id":"B","basis":"command","status":"failed","evidence":"case abc"});
    let unrelated_failure = ReviewProofs::new(&run, &run["steps"][2]);
    record(
        &unrelated_failure,
        "B",
        TYPECHECK,
        "rev1",
        json!({"format":"tap","failed":["other"]}),
    );
    assert!(matches!(
        evaluate(&run, &unrelated_failure, "rev1", &fix),
        ReviewOutcome::Invalid
    ));
    record(
        &retry,
        "B",
        command,
        "rev1",
        json!({"format":"tap","failed":["abc"]}),
    );
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &fix),
        ReviewOutcome::Fix(_)
    ));
    let green = record(
        &retry,
        "B",
        command,
        "rev1",
        json!({"format":"tap","passed":["abc"]}),
    );
    pass(&mut reply, &green);
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &reply),
        ReviewOutcome::Pass
    ));
}

#[test]
fn scoped_reuse_requires_an_identical_request_live_stamp_and_unrevoked_pass() {
    let mut run = run();
    run["automatic"] = json!(true);
    run["requiresEdit"] = json!(true);
    let command = "node --test tests/one.test.js";
    let root = Path::new("/project");
    let mut report = report();
    report["checks"][1]["recheckCommand"] = json!(command);
    let initial = ReviewProofs::new(&run, &run["steps"][2]);
    assert!(initial.needs_cases(&asked("B", command)));
    assert!(!initial.needs_cases(&asked("B", "node --test --test-reporter=spec")));
    let ReviewOutcome::Correct(mut detail) = evaluate(&run, &initial, "rev1", &report) else {
        panic!()
    };
    detail["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = detail;
    let retry = ReviewProofs::new(&run, &run["steps"][2]);
    let args = json!({"command":command,"checkId":"B"});
    let target = retry.target(&args, root).unwrap().unwrap();
    let mut result = json!({"command":command,"ok":true,"exitCode":0,"stdout":"private"});
    retry
        .record(
            target.clone(),
            Some("rev1".into()),
            Some("rev1".into()),
            &mut result,
            json!({"format":"tap","passed":["one"]}),
        )
        .unwrap();
    let cached = retry.reused(&target, Some(&"rev1".into()), root).unwrap();
    assert_eq!(cached["verification"]["id"], result["verification"]["id"]);
    assert!(!cached.to_string().contains("private"));
    assert!(retry.reused(&target, Some(&"rev2".into()), root).is_none());
    for extra in [json!({"caseCoverage":true}), json!({"testDatabase":{}})] {
        let mut changed = args.clone();
        changed
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let other = retry.target(&changed, root).unwrap().unwrap();
        assert!(retry.reused(&other, Some(&"rev1".into()), root).is_none());
    }
    retry.unexecuted(target.clone(), "DENIED").unwrap();
    assert!(retry.reused(&target, Some(&"rev1".into()), root).is_none());
}

#[test]
fn live_primary_pass_survives_reviewer_changes_but_not_a_new_launch_or_failure() {
    let run = run();
    let one = || ReviewProofs::new(&run, &run["steps"][2]);
    let root = Path::new("/project");
    let command = "node --test tests/one.test.js";
    let args = json!({"command":command,"checkId":"B"});
    let stamp = "a".repeat(64);
    let first = one();
    let target = first.target(&args, root).unwrap().unwrap();
    let mut result = json!({"command":command,"exitCode":0,"ok":true,"stdout":"SECRET"});
    first
        .record(
            target.clone(),
            Some(stamp.as_str().into()),
            Some(stamp.as_str().into()),
            &mut result,
            json!({"format":"tap","passed":["private_name"],"skipped":[],"failed":[]}),
        )
        .unwrap();
    let mut second = one();
    assert!(
        second
            .reused(&target, Some(&stamp.as_str().into()), root)
            .is_none()
    );
    second.cache = first.cache.clone();
    assert!(
        second
            .reused(&target, Some(&"b".repeat(64).as_str().into()), root)
            .is_none()
    );
    let reused = second
        .reused(&target, Some(&stamp.as_str().into()), root)
        .unwrap();
    assert_eq!(reused["reused"], true);
    assert_ne!(reused["verification"]["id"], result["verification"]["id"]);
    assert!(!reused.to_string().contains("SECRET") && !reused.to_string().contains("private_name"));
    {
        let mut view = second.state.lock().unwrap();
        view.primary.revision = Some(stamp.clone());
        let id = reused["verification"]["id"].as_str().unwrap();
        assert!(view.confirms("B", id, false));
        assert!(!view.confirms("B", id, true));
        assert_eq!(
            view.statistics(&run, &run["steps"][2], &ReviewOutcome::Pass.into())["reused"],
            1
        );
        assert_eq!(
            view.statistics(&run, &run["steps"][2], &ReviewOutcome::Pass.into())["executed"],
            0
        );
    }
    let mut must_run = one();
    must_run.correction = Some(Vec::new());
    must_run.cache = first.cache.clone();
    assert!(
        must_run
            .reused(&target, Some(&stamp.as_str().into()), root)
            .is_none()
    );
    let mut third = one();
    third.cache = first.cache.clone();
    third.unexecuted(target.clone(), "DENIED").unwrap();
    let mut last = one();
    last.cache = first.cache.clone();
    assert!(
        last.reused(&target, Some(&stamp.as_str().into()), root)
            .is_none()
    );
}

#[test]
fn only_scoped_named_failures_can_schedule_a_single_base_comparison() {
    let run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let stamp = "c".repeat(64);
    let mut result = json!({"command":"node --test","exitCode":1,"ok":false});
    let report = json!({"format":"tap","passed":["one"],"skipped":[],"failed":["two"]});
    proofs
        .record(
            primary("A"),
            Some(stamp.as_str().into()),
            Some(stamp.as_str().into()),
            &mut result,
            report.clone(),
        )
        .unwrap();
    let mut view = proofs.state.lock().unwrap();
    assert!(view.baseline_requests(&Value::Null).is_empty());
    view.primary.revision = Some(stamp);
    let requests = view.baseline_requests(&Value::Null);
    assert_eq!(requests.len(), 1);
    let (key, command, cases) = &requests[0];
    assert_eq!(command, "node --test");
    assert!(!cases);
    let mut base = report;
    base["passed"] = json!(["two", "one"]);
    base["failed"] = json!([]);
    let sample = view.baseline(key, &base, "base").unwrap();
    assert_eq!(
        sample["inventory"],
        view.observed_progress()[0]["inventory"]
    );
    assert!(view.baseline_requests(&json!([sample])).is_empty());
    base["environment"] = json!("1".repeat(64));
    assert!(view.baseline(key, &base, "base").is_none());
}

#[test]
fn review_counts_include_unchanged_passes_and_missing_check_without_a_command() {
    let n = run();
    let step = &n["steps"][2];
    let view = ProofView::default();
    let correction = ReviewOutcome::Correct(json!({"report":report(),"checkIds":["B"]}));
    let current = view.statistics(&n, step, &correction.into());
    assert_eq!(current["passed"], 1);
    assert_eq!(current["pending"], 1);
    let result = view.statistics(&n, step, &ReviewOutcome::Pass.into());
    assert_eq!(result["passed"], 2);
    assert_eq!(result["pending"], 0);
}

#[test]
fn large_complementary_repairs_require_a_fresh_pass_after_invalidation() {
    let run = repaired_run(&["total:4095"]);
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let labels: Vec<_> = (0..4096).map(|i| format!("case-{i}")).collect();
    let labels: Vec<_> = labels.iter().map(String::as_str).collect();
    let (left, right) = labels.split_at(2048);
    let first = tap_cases(left, right, &[]);
    let mut second = tap_cases(right, left, &[]);
    second["environment"] = json!("b".repeat(64));
    let needs_supplement = || {
        proofs
            .state
            .lock()
            .unwrap()
            .coverage
            .needs_supplement("B", "")
    };
    let revision = "a".repeat(64);
    let start = std::time::Instant::now();
    let partial = record(&proofs, "B", "npm test", &revision, first);
    assert_eq!(partial["coverage"]["complete"], false);
    assert!(needs_supplement());
    let latest = record(&proofs, "B", "npm test", &revision, second);
    assert_eq!(latest["coverage"]["complete"], true);
    let recorded = start.elapsed();
    assert!(!needs_supplement());
    eprintln!(
        "review case coverage with 2 x 4096 cases: recorded={recorded:?}, total={:?}",
        start.elapsed()
    );
    let failed = tap_cases(&[], &[], &[right[0]]);
    record(&proofs, "B", "node --test", &revision, failed);
    assert!(needs_supplement());
    let fresh = tap_cases(&[right[0]], &[], &[]);
    let recovered = record(&proofs, "B", "node --test", &revision, fresh);
    assert_eq!(recovered["coverage"]["complete"], true);
    assert!(!needs_supplement());
}

#[test]
fn read_recovery_preserves_real_obligations_and_never_creates_a_pass() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let cmd = "node --test a.test.mjs";
    assert!(proofs.reserve_read_retry().unwrap());
    assert!(!proofs.clone().reserve_read_retry().unwrap());
    record(
        &proofs,
        "B",
        cmd,
        "rev1",
        json!({"format":"tap","passed":["one"],"skipped":["two"]}),
    );
    let mut failure =
        json!({"command":cmd,"ok":false,"exitCode":1,"sourceReadError":true,"truncated":false});
    proofs
        .record(
            primary("B"),
            Some("rev1".into()),
            Some("rev1".into()),
            &mut failure,
            json!({"format":"tap","failed":["a.test.mjs"],"passed":[],"skipped":[]}),
        )
        .unwrap();
    assert_eq!(failure["verification"]["complete"], false);
    assert_eq!(failure["verification"]["reason"], "SOURCE_UNREADABLE");
    let view = proofs.state.lock().unwrap().clone();
    let stats = view.statistics(&run, &run["steps"][2], &ReviewOutcome::Blocked.into());
    assert_eq!(stats["sourceReadError"], true);
    assert_eq!(stats["failed"], 0);
    run["steps"][2]["reviewStats"] = stats;
    run["steps"][2]["reviewCorrection"] = json!({"runId":"run"});
    let correction = ReviewProofs::new(&run, &run["steps"][2]);
    assert!(!correction.reserve_read_retry().unwrap());
    record(
        &proofs,
        "B",
        cmd,
        "rev1",
        json!({"format":"tap","passed":["one"]}),
    );
    assert!(proofs.state.lock().unwrap().missing("B"));
    record(
        &proofs,
        "B",
        cmd,
        "rev1",
        json!({"format":"tap","passed":["one","two"]}),
    );
    assert!(!proofs.state.lock().unwrap().missing("B"));
    assert!(proofs.state.lock().unwrap().unreadable.is_none());
}

#[test]
fn read_recovery_requires_a_test_report_even_on_zero_exit() {
    let run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let mut result = json!({"command":"node --test a.test.mjs","ok":true,"exitCode":0,"readRetry":true,"truncated":false});
    proofs
        .record(
            primary("B"),
            Some("rev1".into()),
            Some("rev1".into()),
            &mut result,
            json!({"format":"opaque"}),
        )
        .unwrap();
    assert_eq!(result["verification"]["complete"], false);
    assert!(proofs.state.lock().unwrap().missing("B"));
}

#[test]
fn legacy_entry_point_failures_need_passing_cases_in_every_input() {
    let command = "node --test z.test.mjs src/a.test.mjs";
    let digest = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
    let files = digest(r#"["tap",["src/a.test.mjs","z.test.mjs"]]"#);
    let real = digest(r#"["tap",["another case","case"]]"#);
    let both = json!([digest("src/a.test.mjs"), digest("z.test.mjs")]);
    for (names, paired, ids, skipped, clear) in [
        (&files, true, both.clone(), false, true),
        (&files, false, both.clone(), false, false),
        (&files, true, both.clone(), true, false),
        (&files, true, json!([digest("z.test.mjs")]), false, false),
        (&files, true, Value::Null, false, false),
        (&real, true, both, false, false),
    ] {
        let mut run = run();
        let mut pending = vec![pending_row("B", command, "", names)];
        if paired {
            pending.push(pending_row("B", command, "", ""));
        }
        run["steps"][2]["pendingVerification"] = json!(pending);
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        assert_eq!(proofs.needs_cases(&asked("B", command)), names == &files);
        let mut result = tap_cases(&["one", "two"], if skipped { &["skip"] } else { &[] }, &[]);
        result["passedFileIds"] = ids;
        record(&proofs, "B", command, "new", result);
        assert_eq!(proofs.state.lock().unwrap().pending.is_empty(), clear);
    }
}

// A reviewer tries a program by both of its names.
#[test]
fn a_command_that_did_not_start_needs_no_word_if_its_check_ran() {
    let (old, new) = ("python -m pytest", "python3 -m pytest");
    for (copy, ran, named) in [
        (true, &[(old, 127)][..], &[old][..]),
        (true, &[(old, 127), (new, 127)], &[old, new]),
        (true, &[(old, 127), (new, 0)], &[]),
        (true, &[(new, 1), (old, 127)], &[]),
        (true, &[(old, 127), ("python3 -m unittest", 0)], &[old]),
        (true, &[(old, 127), ("npm test", 1)], &[old]),
        // A result says something, and so does the project's own check.
        (true, &[(old, 126)], &[]),
        (true, &[("npm test", 127)], &[]),
        (false, &[(old, 127)], &[]),
    ] {
        let mut run = run();
        run["isolated"] = json!(copy);
        let silent = json!({"format":"command"});
        run["testsBefore"] = json!(Before::measured("npm test", Some(1), &silent));
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let mut ids = BTreeMap::new();
        for (command, exit) in ran {
            let mut result =
                json!({"command":command,"ok":*exit == 0,"exitCode":exit,"truncated":false});
            let stamp = || Some("rev".into());
            proofs
                .record(primary("B"), stamp(), stamp(), &mut result, silent.clone())
                .unwrap();
            ids.insert(*command, result["verification"]["id"].take());
        }
        let view = proofs.view_at("rev");
        let left: Vec<_> = view.unstarted().into_iter().collect();
        assert_eq!(left, named, "{ran:?} {copy}");
        // A report rests on one of them by its result or by its name.
        let cited = |id: &Value, command: &str, cwd: &str| {
            let check = json!({"id":"B","status":"passed","evidence":"","verificationId":id,
                "recheckCommand":command,"recheckCwd":cwd});
            view.cited(&[serde_json::from_value(check).unwrap()])
        };
        let (first, _) = ran[0];
        let only = BTreeSet::from([first.to_owned()]);
        assert_eq!(cited(&ids[first], "", ""), only);
        assert_eq!(cited(&json!(""), first, ""), only);
        assert!(cited(&json!(""), first, "web").is_empty());
        assert!(cited(&json!("another"), "", "").is_empty());
    }
}
