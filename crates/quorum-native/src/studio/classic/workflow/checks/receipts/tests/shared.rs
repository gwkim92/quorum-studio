//! One result proves every check that needs the same command, in one folder on
//! one source state.
use super::*;

const TEST: &str = "npm test";

fn tests(proofs: &ReviewProofs, check: Option<&str>, report: Value) -> Value {
    let mut args = json!({"command":TEST});
    if let Some(id) = check {
        args["checkId"] = json!(id);
    }
    let target = proofs
        .target(&args, Path::new("/project"))
        .unwrap()
        .unwrap();
    let failed = !rows(&report["failed"]).is_empty();
    let mut result =
        json!({"command":TEST,"ok":!failed,"exitCode":i32::from(failed),"truncated":false});
    proofs
        .record(
            target,
            Some("rev".into()),
            Some("rev".into()),
            &mut result,
            report,
        )
        .unwrap();
    result["verification"].take()
}

fn cited(receipts: [&Value; 2]) -> Value {
    let row = |id: &str, receipt: &Value| {
        json!({"id":id,"status":"passed","basis":"command","evidence":"npm test 통과",
            "verificationId":receipt["id"],"recheckCommand":""})
    };
    json!({"message":"검토했습니다.","verdict":"PASS","findings":[],
        "checks":[row("A", receipts[0]), row("B", receipts[1])]})
}

fn passes(proofs: &ReviewProofs, report: &Value) -> bool {
    matches!(evaluate(&run(), proofs, "rev", report), ReviewOutcome::Pass)
}

#[test]
fn one_receipt_proves_every_check_with_the_same_command() {
    let run = run();
    for id in [None, Some("A"), Some("B")] {
        let proofs = ReviewProofs::new(&run, &run["steps"][2]);
        let receipt = tests(&proofs, id, tap_cases(&["합계"], &[], &[]));
        assert_eq!(receipt["complete"], true);
        assert!(passes(&proofs, &cited([&receipt, &receipt])), "{id:?}");
        // On another state it proves nothing.
        let later = evaluate(&run, &proofs, "rev2", &cited([&receipt, &receipt]));
        assert!(!matches!(later, ReviewOutcome::Pass));
    }
    // An unknown ID is refused, it never falls back to another check.
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let args = json!({"command":TEST,"checkId":"C"});
    let refused = proofs.target(&args, Path::new("/project"));
    assert_eq!(refused.err(), Some("INVALID_INPUT"));
}

#[test]
fn a_later_failure_revokes_the_shared_receipt_for_every_check() {
    let run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let receipt = tests(&proofs, Some("A"), tap_cases(&["합계"], &[], &[]));
    tests(&proofs, Some("B"), tap_cases(&[], &[], &["합계"]));
    assert!(!passes(&proofs, &cited([&receipt, &receipt])));
    // A pass clears the failure that another check saw with the same command.
    let again = tests(&proofs, Some("A"), tap_cases(&["합계"], &[], &[]));
    assert!(passes(&proofs, &cited([&again, &again])));
    assert!(!passes(&proofs, &cited([&receipt, &again])));
}

#[test]
fn a_correction_still_needs_the_result_of_the_named_check() {
    let mut run = run();
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let retry = schedule(&mut run, &proofs, &report());
    let receipt = record(&retry, "B", TYPECHECK, "rev1", json!({"format":"command"}));
    let mut report = report();
    pass(&mut report, &receipt);
    report["checks"][0]["basis"] = json!("command");
    report["checks"][0]["verificationId"] = receipt["id"].clone();
    // The settled check keeps its own row and the new receipt stays with B.
    assert!(matches!(
        evaluate(&run, &retry, "rev1", &report),
        ReviewOutcome::Pass
    ));
    assert!(
        !retry
            .view_at("rev1")
            .confirms("A", receipt["id"].as_str().unwrap(), false)
    );
}

#[tokio::test]
async fn results_are_kept_while_the_reviewer_answers_a_question() {
    let mut run = run();
    let folder = tempfile::tempdir().unwrap();
    let checkout = SourceState::read(&folder.path().canonicalize().unwrap()).await;
    let proofs = ReviewProofs::new(&run, &run["steps"][2]);
    let receipt = tests(&proofs, None, tap_cases(&["합계"], &[], &[]));
    let view = proofs.view_at("rev1");
    let checkout = Arc::new(checkout.unwrap());
    proofs.cache.hold(&run, &run["steps"][2], checkout, view);
    let next = |run: &Value| {
        let mut next = ReviewProofs::new(run, &run["steps"][2]);
        next.cache = proofs.cache.clone();
        next.resume(run, &run["steps"][2]);
        next
    };
    // Without an open question a review starts from nothing.
    assert!(!passes(&next(&run), &cited([&receipt, &receipt])));
    question::ask(&mut run, 2, json!({"problems":["ID"]}));
    assert!(passes(&next(&run), &cited([&receipt, &receipt])));
    question::answered(&mut run, 2);
    assert!(!passes(&next(&run), &cited([&receipt, &receipt])));
}
