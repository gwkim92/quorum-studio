use super::super::receipts::{ReviewProofs, Stamp};
use super::super::verdict::judge;
use super::*;

const TEST: &str = "npm test";

fn room() -> Value {
    json!({"workspace":"/project","nativeRun":{"id":"run","classic":true,"write":true,
    "requiresEdit":true,"status":"running","steps":[
        {"stepId":"a","title":"장바구니 합계 수정","role":"work","write":true,"status":"done"},
        {"stepId":"b","role":"work","write":true,"status":"done"},
        {"stepId":"review","role":"review","write":false,"dependsOn":["a","b"]}
    ]}})
}

fn passed(id: &str) -> Value {
    json!({"id":id,"status":"passed","basis":"inspection","evidence":"a.rs:1 확인"})
}

fn command(id: &str, status: &str, evidence: &str) -> Value {
    json!({"id":id,"status":status,"basis":"command","evidence":evidence,"recheckCommand":TEST})
}

fn command_named(id: &str, name: &str) -> Value {
    let mut check = command(id, "not_run", "실행하지 못했습니다.");
    check["recheckCommand"] = json!(name);
    check
}

fn report(verdict: &str, checks: [Value; 2]) -> Value {
    json!({"message":"검토했습니다.","verdict":verdict,"findings":[],"checks":checks})
}

fn with_tool(room: &Value) -> ReviewProofs {
    let run = &room["nativeRun"];
    ReviewProofs::new(run, &run["steps"][2])
}

/// Record one run of the project's tests, as the host does.
fn ran(proofs: &ReviewProofs, tests: Value) -> Value {
    ran_for(proofs, json!({"command":TEST}), tests)
}

fn ran_for(proofs: &ReviewProofs, args: Value, tests: Value) -> Value {
    ran_at("rev", proofs, args, tests)
}

fn ran_at(revision: &str, proofs: &ReviewProofs, args: Value, tests: Value) -> Value {
    let target = proofs.target(&args, Path::new("/project"));
    let failed = !rows(&tests["failed"]).is_empty();
    let mut result = json!({"command":args["command"],"ok":!failed,"exitCode":i32::from(failed),
        "truncated":false,"timedOut":tests["timedOut"]});
    let stamp = || Some(Stamp::exact(revision.into()));
    proofs
        .record(
            target.unwrap().unwrap(),
            stamp(),
            stamp(),
            &mut result,
            tests,
        )
        .unwrap();
    result["verification"]["id"].take()
}

fn tap(passed: &[&str], skipped: &[&str], failed: &[&str]) -> Value {
    json!({"format":"tap","passed":passed,"skipped":skipped,"failed":failed})
}

fn prove(room: &mut Value, report: &Value, view: &ProofView) -> Value {
    let text = report
        .as_str()
        .map_or_else(|| report.to_string(), str::to_owned);
    let judged = judge(&text, &room["nativeRun"], 2, view);
    prove_review(room, 2, &judged, view);
    assert_eq!(
        room["nativeRun"]["steps"][2]["proof"]["status"],
        room["nativeRun"]["proof"]["status"]
    );
    room["nativeRun"]["proof"].clone()
}

fn result(proof: &Value) -> (&str, &str) {
    let word = |key: &str| proof[key].as_str().unwrap_or("none");
    (word("status"), word("cause"))
}

#[test]
fn a_pass_shows_what_the_host_counted() {
    let mut room = room();
    let proofs = with_tool(&room);
    let receipt = ran(&proofs, tap(&["합계", "할인"], &[], &[]));
    let mut row = command("b", "passed", "npm test 통과");
    row["verificationId"] = receipt;
    let report = report("PASS", [passed("a"), row]);
    let proof = prove(&mut room, &report, &proofs.view_at("rev"));
    assert_eq!(result(&proof), ("verified", "none"));
    assert_eq!(proof["open"], json!([]));
    let checks = json!({"command":TEST,"passed":2,"failed":0,"skipped":0,"source":"host"});
    assert_eq!(proof["checks"], checks);
}

#[test]
fn a_pass_without_counts_names_its_command() {
    let mut room = room();
    let proofs = with_tool(&room);
    let receipt = ran(&proofs, json!({"format":"opaque"}));
    let mut row = command("b", "passed", "검사 통과");
    row["verificationId"] = receipt;
    let report = report("PASS", [passed("a"), row]);
    let proof = prove(&mut room, &report, &proofs.view_at("rev"));
    assert_eq!(result(&proof), ("verified", "none"));
    assert_eq!(proof["checks"], Value::Null);
    assert_eq!(proof["notes"], json!(["npm test 통과"]));

    // The host ran another one afterwards, a type check for example.
    let run = &mut room["nativeRun"];
    run["verification"] = json!({"runId":"run","command":"npm run check","ok":true,
        "status":"passed","exitCode":0});
    prove_project_check(run);
    assert_eq!(result(&run["proof"]), ("verified", "none"));
    let notes = json!(["npm test 통과", "npm run check 통과"]);
    assert_eq!(run["proof"]["notes"], notes);
    run["verification"]["command"] = json!("npm run check -- --token=q8Zk2LmN4pRtVx7");
    prove_project_check(run);
    assert_eq!(run["proof"]["notes"], json!(["npm test 통과"]));
}

#[test]
fn defects_and_failed_checks_are_failures() {
    let mut room = room();
    let text = "store.rs:10 중복 저장됩니다. 같은 주문을 두 번 보내면 두 건이 남습니다.";
    let mut wrong = report("FIX", [passed("a"), passed("b")]);
    wrong["findings"] = json!([{"scope":"review","evidence":text}]);
    let proof = prove(&mut room, &wrong, &ProofView::default());
    assert_eq!(result(&proof), ("failed", "defect"));
    let item = json!([{"id":"finding1","kind":"defect","label":"store.rs:10 중복 저장됩니다.",
        "evidence":text,"command":""}]);
    assert_eq!(proof["open"], item);

    let proofs = with_tool(&room);
    ran(&proofs, tap(&["합계"], &[], &["할인"]));
    let red = report(
        "FIX",
        [command("a", "failed", "할인 테스트 실패"), passed("b")],
    );
    let proof = prove(&mut room, &red, &proofs.view_at("rev"));
    assert_eq!(result(&proof), ("failed", "check_failed"));
    assert_eq!(proof["open"][0]["label"], "장바구니 합계 수정");
    assert_eq!(proof["open"][0]["command"], TEST);
    assert_eq!(proof["checks"]["failed"], 1);
}

#[test]
fn a_failure_that_the_reviewer_calls_a_pass_names_its_command() {
    let mut room = room();
    let proofs = with_tool(&room);
    let args = json!({"command":TEST,"checkId":"b"});
    ran_for(&proofs, args, tap(&["합계"], &[], &["할인"]));
    let mut claimed = command("b", "passed", "npm test 통과");
    claimed["recheckCommand"] = json!("");
    let report = report("PASS", [passed("a"), claimed]);
    let proof = prove(&mut room, &report, &proofs.view_at("rev"));
    assert_eq!(result(&proof), ("failed", "check_failed"));
    let open = &proof["open"][0];
    assert_eq!([&open["id"], &open["command"]], ["b", TEST]);
    assert_eq!(
        open["evidence"],
        "실패한 테스트: 할인 · 통과했다는 보고와 달리 Quorum이 실행한 검사는 실패했습니다."
    );
}

#[test]
fn a_check_that_nobody_could_run_names_the_missing_permission() {
    let said = "실행하지 못했습니다.";
    let open = report("BLOCKED", [passed("a"), command("b", "not_run", said)]);
    let claimed = report(
        "PASS",
        [passed("a"), command("b", "passed", "npm test 통과")],
    );
    let unseen = "통과했다는 보고는 있지만 실행 기록이 없습니다.";
    for (report, evidence) in [(open, said), (claimed, unseen)] {
        for (field, value, cause) in [
            ("write", json!(true), "permission_tests"),
            (
                "nativeAccess",
                json!({"allowTestShell":true}),
                "tests_unavailable",
            ),
            ("automationId", json!("schedule"), "tests_unavailable"),
        ] {
            let mut room = room();
            room["nativeRun"][field] = value;
            let proof = prove(&mut room, &report, &ProofView::default());
            assert_eq!(result(&proof), ("unverified", cause), "{field}");
            assert_eq!(proof["open"].as_array().unwrap().len(), 1);
            assert_eq!(proof["open"][0]["id"], "b");
            assert_eq!(proof["open"][0]["evidence"], evidence, "{field}");
        }
    }
}

#[test]
fn a_requirement_that_was_only_claimed_stays_open() {
    let mut room = room();
    let criterion = "할인이 상품 금액에만 적용된다";
    let run = &mut room["nativeRun"];
    run["requirements"] = json!([{"id":"R1","criterion":criterion}]);
    run["steps"][2] = json!({"stepId":"review","role":"review","write":false,"dependsOn":["a"],
        "requirementIds":["R1"]});
    let claims = report("PASS", ["a", "R1"].map(|id| command(id, "passed", "통과")));
    // The host had a result for one of them. The reviewer named it neither when
    // it was asked nor in the correction, and ran nothing.
    let pending = json!([{"check":"a","command":TEST,"revision":"rev","names":"cases:1"}]);
    room["nativeRun"]["steps"][2]["reviewCorrection"] = json!({"runId":"run","revision":"rev",
        "issue":"insufficient_evidence","checkIds":["a","R1"],"report":claims,"pending":pending});
    let view = with_tool(&room).view_at("rev");
    let proof = prove(&mut room, &claims, &view);
    assert_eq!(result(&proof), ("unverified", "report_incomplete"));
    assert_eq!(proof["open"][0]["label"], criterion);
    assert_eq!(proof["open"][0]["evidence"], UNRECORDED);

    let run = &room["nativeRun"];
    let judged = judge(&claims.to_string(), run, 2, &view);
    let stats = view.statistics(run, &run["steps"][2], &judged);
    assert_eq!(
        (&stats["passed"], &stats["pending"]),
        (&json!(0), &json!(2))
    );
}

#[test]
fn skipped_and_unfinished_tests_are_named() {
    for (tests, cause, evidence) in [
        (
            tap(&["합계"], &["할인"], &[]),
            "check_failed",
            "건너뛴 테스트: 할인",
        ),
        (
            json!({"format":"summary","counts":{"passed":3,"skipped":2,"failed":0}}),
            "check_failed",
            "건너뛴 테스트가 2개 있습니다.",
        ),
        (
            json!({"format":"incomplete","timedOut":true}),
            "timeout",
            "통과했다는 보고는 있지만 실행 기록이 없습니다.",
        ),
    ] {
        let mut room = room();
        let proofs = with_tool(&room);
        let mut row = command("b", "passed", "npm test 통과");
        row["verificationId"] = ran(&proofs, tests);
        room["nativeRun"]["steps"][2]["reviewCorrection"] = json!({"runId":"other"});
        let report = report("PASS", [passed("a"), row]);
        let proof = prove(&mut room, &report, &proofs.view_at("rev"));
        assert_eq!(result(&proof), ("unverified", cause));
        let open = &proof["open"];
        assert_eq!(open[0]["evidence"], evidence, "{open}");
    }
}

#[test]
fn a_report_that_nobody_can_read_leaves_every_check_open() {
    let mut room = room();
    let text = json!("모두 확인했습니다.");
    let proof = prove(&mut room, &text, &ProofView::default());
    assert_eq!(result(&proof), ("unverified", "report_incomplete"));
    let ids: Vec<_> = rows(&proof["open"]).iter().map(|v| &v["id"]).collect();
    assert_eq!(ids, ["a", "b"]);
}

#[test]
fn moved_and_unreadable_files_are_named() {
    let good = report("PASS", [passed("a"), passed("b")]);
    for (stats, expected, detail) in [
        (
            json!({"changedFiles":["src/cart.js","package.json"]}),
            ("unverified", "source_changed"),
            "검토하는 동안 바뀐 파일: package.json, src/cart.js",
        ),
        (
            json!({"unreadable":"data/locked.json"}),
            ("unverified", "user_action"),
            "읽을 수 없는 항목이 있어 검사 결과를 확인하지 못했습니다: data/locked.json",
        ),
    ] {
        let mut room = room();
        room["nativeRun"]["steps"][2]["reviewStats"] = stats;
        let judged = judge(
            &good.to_string(),
            &room["nativeRun"],
            2,
            &ProofView::default(),
        );
        let blocked = Judgement {
            outcome: ReviewOutcome::Blocked,
            ..judged
        };
        prove_review(&mut room, 2, &blocked, &ProofView::default());
        let proof = &room["nativeRun"]["proof"];
        assert_eq!(result(proof), expected);
        assert_eq!(proof["detail"], detail);
    }
}

#[test]
fn a_block_without_an_open_check_still_has_a_reason() {
    // The words of the reviewer can say that all is well.
    for (verdict, detail) in [
        (
            "BLOCKED",
            "검토자가 통과로 판정하지 않았지만 남은 항목을 적지 않았습니다.",
        ),
        ("PASS", "통과했다는 보고가 실행 기록과 맞지 않습니다."),
    ] {
        let mut room = room();
        let run = &room["nativeRun"];
        let said = report(verdict, [passed("a"), passed("b")]).to_string();
        let blocked = Judgement {
            outcome: ReviewOutcome::Blocked,
            ..judge(&said, run, 2, &ProofView::default())
        };
        prove_review(&mut room, 2, &blocked, &ProofView::default());
        let proof = &room["nativeRun"]["proof"];
        assert_eq!(result(proof), ("unverified", "report_incomplete"));
        assert_eq!(proof["open"], json!([]));
        assert_eq!(proof["detail"], detail);
    }
}

/// The step `a` changed what the user sees, and nobody could open a page.
fn unseen_room() -> Value {
    let mut room = room();
    let run = &mut room["nativeRun"];
    run["requirements"] = json!([{"id":"screen","source":"화면","criterion":"합계가 화면에 보임",
        "stepIds":["a","b"],"browser":true}]);
    run["steps"][2]["agent"] = json!("claude");
    run["steps"][2]["browserRequired"] = json!(true);
    run["steps"][2]["requirementIds"] = json!(["screen"]);
    run["steps"][2]["browserProof"] = crate::browser::unavailable(run, &run["steps"][2]);
    room
}

fn screen(status: &str, evidence: &str) -> Value {
    json!({"id":"screen","status":status,"basis":"inspection","evidence":evidence})
}

#[test]
fn a_missing_look_at_the_screen_is_its_own_cause() {
    let missing = "확인할 로컬 페이지 주소와 컴퓨터 사용 권한이 필요합니다.";
    // A pass is only a claim there, and a report may forget the check.
    for row in [
        Some(screen("not_run", "화면을 열 수 없었습니다.")),
        Some(screen("passed", "pay.css:3 오른쪽 정렬을 확인했습니다.")),
        None,
    ] {
        let mut report = report("BLOCKED", [passed("a"), passed("b")]);
        report["checks"].as_array_mut().unwrap().extend(row);
        let proof = prove(&mut unseen_room(), &report, &ProofView::default());
        assert_eq!(result(&proof), ("unverified", "browser_check"));
        assert_eq!(proof["detail"], missing);
        assert_eq!(
            proof["open"],
            json!([{"id":"screen","kind":"requirement","label":"합계가 화면에 보임",
                "evidence":missing,"command":""}])
        );
    }
}

#[test]
fn a_reviewer_that_had_the_page_says_itself_what_is_left() {
    let mut room = unseen_room();
    let step = &mut room["nativeRun"]["steps"][2];
    step["browserProof"]["reason"] = json!("BROWSER_ACTION_REQUIRED");
    let look = &mut step["browserProof"]["checks"][0];
    look["reason"] = json!("BROWSER_ACTION_REQUIRED");
    look["opened"] = json!(true);
    let mut open = |row: Value| {
        let mut report = report("BLOCKED", [passed("a"), passed("b")]);
        report["checks"].as_array_mut().unwrap().push(row);
        let proof = prove(&mut room, &report, &ProofView::default());
        assert_eq!(result(&proof), ("unverified", "browser_check"));
        proof["open"][0]["evidence"].clone()
    };
    let login = "로그인 화면이 열려 합계를 볼 수 없었습니다.";
    assert_eq!(open(screen("not_run", login)), login);
    assert_eq!(
        open(screen("passed", "합계가 보입니다.")),
        "검토자가 화면에서 클릭하거나 입력하지 않았습니다."
    );
}

#[test]
fn texts_of_agents_are_bounded_and_never_carry_a_secret() {
    let mut room = room();
    let mut wrong = report("FIX", [passed("a"), passed("b")]);
    let secret = "config.js:1 password=hunter2-hunter2 노출";
    let long = "가".repeat(400);
    wrong["findings"] = json!([
        {"scope":"review","evidence":secret},
        {"scope":"review","evidence":format!("첫 줄\u{7}\n{long}")},
        {"scope":"review","evidence":"ghp_4fK9sLq2Zt7Vb1Xc"},
    ]);
    wrong["checks"][1] = command("b", "failed", "로그인 실패");
    wrong["checks"][1]["recheckCommand"] = json!("curl -u shop:hunter2-hunter2 https://shop.test");
    let proof = prove(&mut room, &wrong, &ProofView::default());
    assert!(!proof.to_string().contains("hunter2") && !proof.to_string().contains("ghp_"));
    // The rest of the line tells where the problem is.
    let label = "config.js:1 password=[redacted] 노출";
    assert_eq!(proof["open"][0]["label"], label);
    assert_eq!(proof["open"][1]["label"], "첫 줄");
    assert_eq!(proof["open"][2]["label"], HIDDEN);
    let failed = &proof["open"][3];
    assert_eq!([&failed["id"], &failed["command"]], ["b", ""]);
    let evidence = proof["open"][1]["evidence"].as_str().unwrap();
    assert_eq!(evidence.chars().count(), EVIDENCE);
    assert!(!evidence.contains(char::is_control));
}

#[test]
fn no_line_shows_a_secret_in_a_form_that_was_once_shown() {
    for case in source::measured() {
        let shown = line(&format!("실패: {}", case.text), 9999).unwrap();
        let mut secrets = case.secrets.iter();
        let left = secrets.any(|secret| shown.contains(secret.as_str()));
        assert_eq!(left, case.harmless, "{}: {shown}", case.name);
        assert!(shown.starts_with("실패: "), "{shown}");
    }
}

#[test]
fn a_project_check_speaks_for_itself() {
    let check = |status: &str, passed: u64, failed: u64, skipped: u64| {
        json!({"runId":"run","command":TEST,"ok":status == "passed","status":status,"exitCode":i32::from(failed > 0),
            "tests":{"passed":passed,"failed":failed,"skipped":skipped,"complete":status == "passed"}})
    };
    let mut slow = check("not_run", 0, 0, 0);
    slow["timedOut"] = json!(true);
    for (stored, expected) in [
        (check("passed", 5, 0, 0), ("verified", "none")),
        (check("failed", 4, 1, 0), ("failed", "check_failed")),
        (check("not_run", 4, 0, 1), ("unverified", "check_failed")),
        (
            check("not_run", 0, 0, 0),
            ("unverified", "tests_unavailable"),
        ),
        (slow, ("unverified", "timeout")),
    ] {
        let mut run = room()["nativeRun"].take();
        run["verification"] = stored;
        prove_project_check(&mut run);
        assert_eq!(result(&run["proof"]), expected);
        // The result of another run says nothing about this one.
        run.as_object_mut().unwrap().shift_remove("proof");
        run["verification"]["runId"] = json!("earlier");
        prove_project_check(&mut run);
        assert!(run["proof"].is_null());
    }
}

#[test]
fn the_worst_result_counts_until_a_step_starts_again() {
    let mut run = room()["nativeRun"].take();
    let open = |id: &str| json!([item(id, "check", id, "확인하지 못했습니다.", "")]);
    run["steps"][2]["proof"] = json!({"status":"unverified","cause":"permission_tests","open":open("b"),
        "notes":["메모"],"checks":null});
    let mut second = run["steps"][2].clone();
    second["proof"] = json!({"status":"failed","cause":"defect","open":open("c"),"notes":["메모"],
        "checks":{"command":TEST}});
    run["steps"].as_array_mut().unwrap().push(second);
    prove_project_check(&mut run);
    assert_eq!(result(&run["proof"]), ("failed", "defect"));
    // The same words for two checks are one line.
    assert_eq!(run["proof"]["open"].as_array().unwrap().len(), 1);
    assert_eq!(run["proof"]["notes"], json!(["메모"]));
    assert_eq!(run["proof"]["checks"]["command"], TEST);

    outdate_proof(&mut run, &[3]);
    assert_eq!(result(&run["proof"]), ("unverified", "permission_tests"));
    // Only a review that passed can leave a result that nobody has to look at,
    // and everything else that is open has to be of that kind.
    let mut passed = run.clone();
    for (first, second, command, reviewed) in [
        (true, None, None, true),
        (false, None, None, false),
        (true, Some("verified"), None, true),
        (true, Some("unverified"), None, false),
        (true, Some("failed"), None, false),
        (true, None, Some(0), true),
        // The command from the settings keeps its own rule.
        (true, None, Some(1), false),
        (true, None, Some(2), false),
    ] {
        passed["steps"][2]["proof"]["reviewed"] = json!(first);
        passed["steps"][3]["proof"] = second.map_or(Value::Null, |status| json!({"status":status}));
        passed["verification"] = command.map_or(Value::Null, |exit: u8| {
            let status = ["passed", "failed", "not_run"][usize::from(exit)];
            json!({"runId":"run","command":"make check","status":status,"ok":exit == 0,
                "exitCode":(exit < 2).then_some(exit)})
        });
        prove_project_check(&mut passed);
        let told = &passed["proof"]["reviewed"];
        assert_eq!(*told, reviewed, "{first} {second:?} {command:?}");
    }
    // One reviewer only read what another one tested.
    let check = item("project-check", "check", "프로젝트 검사", "", TEST);
    let read = json!({"status":"unverified","cause":"permission_tests","open":[check],
        "notes":[],"checks":null});
    for (command, expected) in [
        (TEST, ("verified", "none")),
        ("npm run lint", ("unverified", "permission_tests")),
    ] {
        let mut run = run.clone();
        run["steps"][2]["proof"] = read.clone();
        run["steps"][3]["proof"] = json!({"status":"verified","cause":null,"open":[],
            "notes":[],"checks":{"command":command}});
        prove_project_check(&mut run);
        assert_eq!(result(&run["proof"]), expected);
    }
    outdate_proof(&mut run, &[0]);
    assert!(run["proof"].is_null() && run["steps"][2]["proof"].is_null());
}

#[tokio::test]
async fn a_manifest_that_nobody_could_read_keeps_the_result_open() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let write = |text: &str| std::fs::write(root.join("package.json"), text).unwrap();
    let manifest = json!({"scripts":{"test":"node --test"}}).to_string();
    write(&manifest);
    let mut room = room();
    room["nativeRun"]["declaredBefore"] = json!(declared::Declared::read(&root).await);
    changes::record_edits(&mut room["nativeRun"]);
    let report = report("PASS", [passed("a"), passed("b")]);
    let proofs = with_tool(&room);
    write("half of a manife");
    let lost = proofs.miss(&root).await;
    let told = lost.told_to_reviewers().unwrap();
    assert!(told.contains("package.json"), "{told}");
    let proof = prove(&mut room, &report, &proofs.view_at("rev"));
    // Its check cannot be found any more, and the user reads why.
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert_eq!(proof["open"][0]["command"], TEST);
    let told = proof["notes"].to_string();
    assert!(
        told.contains("읽지 못한 항목") && told.contains("package.json"),
        "{proof}"
    );

    // Somebody could read it in the next turn.
    write(&manifest);
    let lost = proofs.miss(&root).await;
    assert_eq!(lost.told_to_reviewers(), None);
    let proof = prove(&mut room, &report, &proofs.view_at("rev"));
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    let told = "프로젝트 테스트(npm test) 결과를 확인하지 못했습니다.";
    assert_eq!(proof["detail"], told);
    assert_eq!(proof["notes"], json!([]));
}

// A good result says nothing if nobody knows what the check was before.
#[tokio::test]
async fn a_project_that_nobody_could_read_confirms_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let manifest = json!({"scripts":{"test":"node --test"}}).to_string();
    std::fs::write(root.join("package.json"), manifest).unwrap();
    let mut read = json!(declared::Declared::read(&root).await);
    for (unread, failed, state) in [
        (json!([]), &[][..], ("verified", "none")),
        (
            json!(["프로젝트 폴더"]),
            &[],
            ("unverified", "tests_unread"),
        ),
        (
            json!(["프로젝트 폴더"]),
            &["할인"],
            ("failed", "check_failed"),
        ),
    ] {
        let mut room = room();
        read["unread"] = unread;
        room["nativeRun"]["declaredBefore"] = read.clone();
        changes::record_edits(&mut room["nativeRun"]);
        let proofs = with_tool(&room);
        ran(&proofs, tap(&["합계"], &[], failed));
        proofs.miss(&root).await;
        let report = report("PASS", [passed("a"), passed("b")]);
        let proof = prove(&mut room, &report, &proofs.view_at("rev"));
        assert_eq!(result(&proof), state, "{proof}");
    }
}

#[test]
fn another_review_takes_back_only_what_it_has_proven() {
    let mut run = room()["nativeRun"].take();
    let other = "pytest";
    let open = |command: &str| item("project-check", "check", "프로젝트 검사", "", command);
    run["steps"][2]["proof"] = json!({"status":"unverified","cause":"tests_unavailable",
        "open":[open(TEST),open(other)],"notes":[],"checks":null});
    let mut second = run["steps"][2].clone();
    second["proof"] = json!({"status":"verified","cause":null,"open":[],"notes":[],
        "checks":{"command":TEST}});
    run["steps"].as_array_mut().unwrap().push(second);
    prove_project_check(&mut run);
    assert_eq!(result(&run["proof"]), ("unverified", "tests_unavailable"));
    let left = rows(&run["proof"]["open"])
        .iter()
        .map(|open| &open["command"]);
    assert_eq!(left.collect::<Vec<_>>(), [other]);
}

/// Another repository has commands of the same name, and a part of a command is
/// another one.
#[test]
fn the_next_review_names_only_open_commands_of_the_project_itself() {
    let types = "npm run typecheck";
    for (command, cwd, kept) in [
        (types, "", json!([types])),
        (types, "/api", json!([])),
        ("npm run e2e -- --token=q8Zk2LmN4pRtVx7", "", json!([])),
        ("", "", json!([])),
    ] {
        let mut room = room();
        let mut open = command_named("b", command);
        open["recheckCwd"] = json!(cwd);
        let report = report("BLOCKED", [passed("a"), open]);
        prove(&mut room, &report, &ProofView::default());
        let red = &room["nativeRun"]["redChecks"];
        assert_eq!(red["unstarted"], kept, "{command} {cwd}");
        assert!(!red.to_string().contains("q8Zk2LmN4pRtVx7"), "{red}");
    }
}

fn opened(evidence: &str) -> Value {
    json!({"id":"a","status":"failed","basis":"inspection","evidence":evidence})
}

const LEFT: &str = "검토에서 확인하지 못한 항목이 있습니다: ";

/// One turn of a review in a project with one failure from before the run. The
/// room says how the files are now, if they are not as at first.
async fn beside_an_old_failure(room: &mut Value, report: &Value) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let manifest = json!({"scripts":{"test":"node --test"}}).to_string();
    std::fs::write(root.join("package.json"), manifest).unwrap();
    let tests = tap(&["합계"], &[], &["할인"]);
    let run = &mut room["nativeRun"];
    if run["testsBefore"].is_null() {
        run["testsBefore"] = json!(before::Before::measured(TEST, Some(1), &tests));
        run["declaredBefore"] = json!(declared::Declared::read(&root).await);
        changes::record_edits(run);
    }
    let now = room["revision"].as_str().unwrap_or("rev").to_owned();
    let proofs = with_tool(room);
    ran_at(&now, &proofs, json!({"command":TEST}), tests);
    proofs.miss(&root).await;
    prove(room, report, &proofs.view_at(&now))
}

/// The next attempt of the same run, whose review only reads.
async fn reads(room: &mut Value) -> Value {
    let run = &mut room["nativeRun"];
    renew(run, json!(format!("{} again", run["id"].as_str().unwrap())));
    let good = report("PASS", [passed("a"), passed("b")]);
    beside_an_old_failure(room, &good).await
}

/// Two reviewers can use the same words for what one of them leaves open.
#[test]
fn a_card_never_says_twice_what_is_open() {
    let begins = [
        "검토자가 작업 전부터 실패한 테스트 때문이라고 본 항목: ",
        "검토자가 다시 확인하고 철회한 지적: ",
        "이전 검토에만 나온 지적: ",
    ];
    let long = "가".repeat(200);
    for (said, evidence, shown) in [
        ("합계가 다릅니다.", format!("{LEFT}합계가 다릅니다."), false),
        (
            "합계가 다릅니다.\ncart.js:7",
            "합계가 다릅니다. cart.js:9".into(),
            false,
        ),
        (
            long.as_str(),
            format!("{LEFT}{}… · 배송비", &long[..59 * 3]),
            false,
        ),
        ("합계가 다릅니다.", format!("{LEFT}배송비"), true),
    ] {
        for begin in begins {
            let mut room = room();
            let run = &mut room["nativeRun"];
            run["steps"][2]["proof"] =
                json!({"status":"verified","open":[],"notes":[format!("{begin}{said}")]});
            let mut other = run["steps"][2].clone();
            other["proof"] = json!({"status":"unverified","cause":"check_failed","notes":[],
                "open":[item(LEFT_OPEN, "check", "검토 항목", &evidence, "")]});
            run["steps"].as_array_mut().unwrap().push(other);
            combine(run);
            assert_eq!(
                !rows(&run["proof"]["notes"]).is_empty(),
                shown,
                "{}",
                run["proof"]
            );
        }
    }
}

/// A later step that may have changed these files.
fn repair(room: &mut Value, files: &Value) {
    let steps = room["nativeRun"]["steps"].as_array_mut().unwrap();
    steps.push(
        json!({"stepId":"repair1","role":"work","write":true,"status":"done",
        "editedFiles":files}),
    );
}

/// The reviewer keeps an open item that is none of the required checks.
#[tokio::test]
async fn a_card_names_an_open_item_with_an_unknown_id() {
    let row = command_named("typecheck", "npm run typecheck");
    let mut said = report("PASS", [passed("a"), passed("b")]);
    said["checks"].as_array_mut().unwrap().push(row.clone());
    let check = |proof: &Value| {
        assert_eq!(proof["status"], "unverified", "{proof}");
        assert_ne!(proof["reviewed"], true, "{proof}");
        assert_eq!(rows(&proof["open"]).len(), 1, "{proof}");
        assert_eq!(proof["open"][0]["evidence"], row["evidence"], "{proof}");
        assert_eq!(proof["open"][0]["command"], row["recheckCommand"]);
    };
    let asked = || {
        let mut room = room();
        room["nativeRun"]["steps"][2]["reportQuestion"] = json!({"runId":"run"});
        room
    };
    let mut green = asked();
    let proofs = with_tool(&green);
    ran(&proofs, tap(&["합계"], &[], &[]));
    check(&prove(&mut green, &said, &proofs.view_at("rev")));
    // Beside an old failure another look at the code does not settle it.
    let mut room = asked();
    check(&beside_an_old_failure(&mut room, &said).await);
    let proof = reads(&mut room).await;
    assert_eq!(proof["reviewed"], true, "{proof}");
    assert_eq!(proof["open"][0]["command"], row["recheckCommand"]);
}

#[tokio::test]
async fn a_card_names_what_an_earlier_review_left_open() {
    let first = async |evidence: &str| {
        let mut room = room();
        let open = report("FIX", [opened(evidence), passed("b")]);
        beside_an_old_failure(&mut room, &open).await;
        room
    };
    let long = "가".repeat(400);
    let cut = format!("{}…", "가".repeat(159));
    let secret = "password: q8Zk2LmN4pRtVx7";
    for (evidence, said) in [
        (
            "cart.js:7 합계가 다릅니다.\n두 번째 줄",
            "cart.js:7 합계가 다릅니다.",
        ),
        (&long, cut.as_str()),
        // Without words of its own it goes by the name of the item.
        ("", "장바구니 합계 수정"),
    ] {
        let mut room = first(evidence).await;
        for _ in 0..2 {
            let proof = reads(&mut room).await;
            assert_eq!(result(&proof), ("unverified", "check_failed"), "{proof}");
            assert_eq!(proof["reviewed"], true, "{proof}");
            assert_eq!(rows(&proof["open"]).len(), 1, "{proof}");
            assert_eq!(proof["open"][0]["evidence"], format!("{LEFT}{said}"));
        }
    }
    let mut room = first(secret).await;
    let proof = reads(&mut room).await;
    assert_eq!(proof["reviewed"], true, "{proof}");
    assert!(!room.to_string().contains("q8Zk2LmN4pRtVx7"), "{room}");
    // It is another change after a repair that is known to have changed a file.
    // In a private copy nobody knows the files, and the new state tells.
    let changed = json!([{"path":"src/cart.js","status":"M"}]);
    for (files, now, stays) in [
        (json!([]), "rev", true),
        (json!([]), "other", true),
        (Value::Null, "rev", true),
        (Value::Null, "other", false),
        (json!("unknown"), "other", false),
        (changed, "rev", false),
    ] {
        let mut room = first("cart.js:7 합계가 다릅니다.").await;
        room["revision"] = json!(now);
        repair(&mut room, &files);
        let proof = reads(&mut room).await;
        assert_eq!(proof["status"] == "unverified", stays, "{files} {proof}");
    }
    // The files can move without a repair, and an older record has no state.
    let mut room = first("cart.js:7 합계가 다릅니다.").await;
    room["revision"] = json!("other");
    assert_eq!(reads(&mut room).await["status"], "unverified");
    let mut room = first("cart.js:7 합계가 다릅니다.").await;
    let kept = &mut room["nativeRun"]["redChecks"]["reported"][0];
    let kept = kept.as_object_mut().unwrap();
    kept.retain(|key, _| ["id", "said", "command", "cwd", "edits"].contains(&key.as_str()));
    room["revision"] = json!("other");
    repair(&mut room, &Value::Null);
    assert_eq!(reads(&mut room).await["status"], "unverified");
    // Nor is anything left if the files went back.
    let mut room = first("cart.js:7 합계가 다릅니다.").await;
    room["nativeRun"]["error"] = json!("RESTORED");
    assert_eq!(reads(&mut room).await["status"], "verified");
}

#[tokio::test]
async fn one_line_names_three_open_items_whatever_another_review_proves() {
    let mut room = room();
    let run = &mut room["nativeRun"];
    let ids = ["a", "b", "c", "d", "e"];
    run["steps"][2]["dependsOn"] = json!(ids);
    for id in &ids[2..] {
        let step = json!({"stepId":id,"role":"work","write":true,"status":"done"});
        run["steps"].as_array_mut().unwrap().push(step);
    }
    let all = |verdict: &str, status: &str| {
        let row = |id: &&str| {
            json!({"id":id,"status":status,"basis":"inspection",
                "evidence":format!("{id} {}", "가".repeat(200)),
                "recheckCommand":if status == "passed" { "" } else { TEST }})
        };
        json!({"message":"검토했습니다.","verdict":verdict,"findings":[],
            "checks":ids.iter().map(row).collect::<Vec<_>>()})
    };
    beside_an_old_failure(&mut room, &all("BLOCKED", "not_run")).await;
    let proof = beside_an_old_failure(&mut room, &all("PASS", "passed")).await;
    let said = proof["open"][0]["evidence"].as_str().unwrap();
    assert!(
        said.starts_with(LEFT) && said.ends_with(" 외 2개"),
        "{said}"
    );
    assert_eq!(said.matches('…').count(), 3, "{said}");
    assert_eq!(proof["open"][0]["command"], TEST, "{proof}");
    // The other reviewer has a result of the same command.
    let run = &mut room["nativeRun"];
    let mut other = run["steps"][2].clone();
    other["proof"] = json!({"status":"verified","cause":null,"open":[],"notes":[],
        "checks":{"command":TEST}});
    run["steps"].as_array_mut().unwrap().push(other);
    combine(run);
    assert_eq!(result(&run["proof"]), ("unverified", "check_failed"));
    assert_eq!(run["proof"]["open"], proof["open"]);
}

/// Only a full pass of the same call in the same folder settles an item, and
/// beside green tests the card has no word about it.
#[test]
fn a_result_settles_what_its_command_was_named_for() {
    for (named, cwd, green, left) in [
        (TEST, "", true, false),
        ("npm t", "", true, false),
        ("npm test -- test/cart.test.js", "", true, true),
        (TEST, "/api", true, true),
        ("", "", true, true),
        ("npm run typecheck", "", true, true),
        (TEST, "", false, true),
    ] {
        let mut room = room();
        let mut open = command_named("b", named);
        open["recheckCwd"] = json!(cwd);
        let open = report("BLOCKED", [passed("a"), open]);
        prove(&mut room, &open, &ProofView::default());
        let proofs = with_tool(&room);
        let mut row = passed("b");
        if green {
            let id = ran(&proofs, tap(&["합계"], &[], &[]));
            row = command("b", "passed", "npm test 통과");
            row["verificationId"] = id;
        }
        let good = report("PASS", [passed("a"), row]);
        let proof = prove(&mut room, &good, &proofs.view_at("rev"));
        assert_eq!(result(&proof), ("verified", "none"), "{named} {proof}");
        assert!(
            !proof.to_string().contains("실행하지 못했습니다"),
            "{proof}"
        );
        let reported = &room["nativeRun"]["redChecks"]["reported"];
        assert_eq!(!rows(reported).is_empty(), left, "{named} {cwd} {green}");
    }
}

/// The digest of its command is from another start of the app then. Nobody can
/// compare it, and the item stays open.
#[test]
fn an_item_about_a_command_with_a_value_stays_open_after_a_restart() {
    let secret = "npm test -- --grep=pin_secret=hunter2";
    for (named, restarted, left) in [
        (secret, false, false),
        (secret, true, true),
        (TEST, true, false),
    ] {
        let mut room = room();
        let open = report("BLOCKED", [passed("a"), command_named("b", named)]);
        prove(&mut room, &open, &ProofView::default());
        let kept = &mut room["nativeRun"]["redChecks"]["reported"][0]["call"];
        if restarted && kept.as_str().unwrap().len() == 64 {
            *kept = json!("0".repeat(64));
        }
        let proofs = with_tool(&room);
        let id = ran_for(&proofs, json!({"command":named}), tap(&["합계"], &[], &[]));
        let mut row = command_named("b", named);
        row["status"] = json!("passed");
        row["verificationId"] = id;
        let good = report("PASS", [passed("a"), row]);
        prove(&mut room, &good, &proofs.view_at("rev"));
        let reported = &room["nativeRun"]["redChecks"]["reported"];
        assert_eq!(!rows(reported).is_empty(), left, "{named} {restarted}");
    }
}

/// A row that the reviewer forgot or wrote in a wrong form is no open item.
#[tokio::test]
async fn a_slip_in_the_form_is_nothing_that_a_review_left_open() {
    let mut unknown = passed("a");
    unknown["status"] = json!("ok");
    let mut empty = passed("a");
    empty["evidence"] = json!("");
    for slip in [unknown, empty, passed("other")] {
        let mut room = room();
        let said = report("PASS", [slip, passed("b")]);
        beside_an_old_failure(&mut room, &said).await;
        assert_eq!(reads(&mut room).await["status"], "verified", "{said}");
    }
}

/// The recipe of the check that passed has the other one as its step.
#[tokio::test]
async fn a_check_inside_another_one_needs_no_word() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::write(root.join("test_cart.py"), "import unittest\n").unwrap();
    for (recipe, failed, told) in [
        ("python3 -m unittest", &[][..], false),
        ("python3 -m unittest || true", &[], true),
        ("python3 -m unittest", &["할인"], true),
    ] {
        std::fs::write(root.join("Makefile"), format!("test:\n\t{recipe}\n")).unwrap();
        let mut room = room();
        let declared = declared::Declared::record(&root, &Value::Null).await;
        room["nativeRun"]["declaredBefore"] = json!(declared);
        changes::record_edits(&mut room["nativeRun"]);
        let proofs = with_tool(&room);
        ran_for(
            &proofs,
            json!({"command":"make test"}),
            tap(&["합계"], &[], failed),
        );
        proofs.miss(&root).await;
        let good = report("PASS", [passed("a"), passed("b")]);
        let proof = prove(&mut room, &good, &proofs.view_at("rev"));
        let state = if failed.is_empty() {
            "verified"
        } else {
            "failed"
        };
        assert_eq!(proof["status"], state, "{proof}");
        let notes = proof["notes"].to_string();
        assert_eq!(notes.contains("python3 -m unittest"), told, "{proof}");
    }
}

/// Nobody can say that a failure is new without a result from before the edit,
/// whoever ran the check.
#[tokio::test]
async fn a_failure_without_an_earlier_result_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let manifest = json!({"scripts":{"test":"node --test"}}).to_string();
    std::fs::write(root.join("package.json"), manifest).unwrap();
    let green = json!(before::Before::measured(
        TEST,
        Some(0),
        &tap(&["할인"], &[], &[])
    ));
    for (measured, says) in [(Value::Null, true), (green, false)] {
        for verdict in ["FIX", "PASS"] {
            let mut room = room();
            let run = &mut room["nativeRun"];
            run["testsBefore"] = measured.clone();
            run["declaredBefore"] = json!(declared::Declared::read(&root).await);
            changes::record_edits(run);
            let proofs = with_tool(&room);
            ran(&proofs, tap(&["합계"], &[], &["할인"]));
            proofs.miss(&root).await;
            let status = if verdict == "FIX" { "failed" } else { "passed" };
            let row = command("b", status, "할인 테스트가 실패했습니다.");
            let said = report(verdict, [passed("a"), row]);
            let proof = prove(&mut room, &said, &proofs.view_at("rev"));
            assert_eq!(result(&proof), ("failed", "check_failed"), "{proof}");
            let told = proof.to_string().matches(before::UNMEASURED).count();
            assert_eq!(told, usize::from(says), "{verdict} {proof}");
        }
    }
}
