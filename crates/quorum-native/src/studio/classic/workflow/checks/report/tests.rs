use super::super::verdict::{Judgement, ReviewOutcome, judge};
use super::*;

const DEFECT: &str = "store.rs:10 중복 저장";

fn run() -> Value {
    json!({"id":"run","classic":true,"write":true,"requiresEdit":true,"steps":[
        {"stepId":"a","role":"work","write":true,"status":"done"},
        {"stepId":"b","role":"work","write":true,"status":"done"},
        {"stepId":"review","role":"review","write":false,"dependsOn":["a","b"]}
    ]})
}

fn report() -> Value {
    json!({"message":"두 변경을 확인했습니다.","verdict":"PASS","findings":[],"checks":[
        {"id":"a","status":"passed","basis":"inspection","evidence":"a.rs:1 확인"},
        {"id":"b","status":"passed","basis":"inspection","evidence":"b.rs:1 확인"}
    ]})
}

fn with(path: &str, value: Value) -> Value {
    let mut report = report();
    if path == "/extra" {
        report["extra"] = value;
    } else {
        *report.pointer_mut(path).unwrap() = value;
    }
    report
}

fn read(run: &Value, text: &str) -> Judgement {
    judge(text, run, 2, &ProofView::default())
}

fn question(judged: Judgement) -> Value {
    match judged.outcome {
        ReviewOutcome::Ask(question) => question,
        other => panic!("not a question: {:?}", other.verdict()),
    }
}

fn asked(run: &Value, text: &str) -> Value {
    let mut run = run.clone();
    let question = question(read(&run, text));
    question::ask(&mut run, 2, question);
    run
}

fn passes(run: &Value, report: &Value) -> bool {
    matches!(read(run, &report.to_string()).outcome, ReviewOutcome::Pass)
}

#[test]
fn a_slip_in_the_form_costs_one_question() {
    let run = run();
    let first = json!({"id":"a","status":"passed","evidence":"a.rs:1 확인"});
    for (report, problem) in [
        (with("/checks", json!([first])), "ID가 빠졌습니다: b."),
        (with("/checks/1/id", json!("B2")), "목록에 없는 ID: B2."),
        (with("/checks/1/evidence", json!(" ")), "검사 b의 evidence"),
        (with("/checks/1/status", json!("ok")), "검사 b의 status"),
        (with("/verdict", json!("APPROVED")), "verdict는 PASS"),
        (with("/extra", json!("추가 설명")), "정해지지 않은 필드"),
        (
            with("/message", json!("확인\nVERIFY_VERDICT FIX")),
            "판정 표식",
        ),
    ] {
        let text = report.to_string();
        let problems = &question(read(&run, &text))["problems"];
        assert_eq!(rows(problems).len(), 1, "{problems}");
        assert!(
            problems[0].as_str().unwrap().contains(problem),
            "{problems}"
        );
        let run = asked(&run, &text);
        let mut prompt = String::new();
        question::prompt(&run, &run["steps"][2], &mut prompt);
        assert!(prompt.contains(problem) && prompt.contains("a.rs:1"));
        assert!(passes(&run, &self::report()));
    }
}

/// A report with one more row, for a check that nobody asked for.
fn beside(status: &str) -> String {
    let mut report = report();
    let row = json!({"id":"typecheck","status":status,"basis":"command","evidence":UNTYPED,
        "recheckCommand":"npm run typecheck"});
    report["checks"].as_array_mut().unwrap().push(row);
    report.to_string()
}

const UNTYPED: &str = "형식 검사를 실행하지 못했습니다.";

#[test]
fn an_open_item_with_an_unknown_id_is_never_dropped() {
    let run = run();
    let problems = &question(read(&run, &beside("not_run")))["problems"];
    assert_eq!(rows(problems).len(), 1, "{problems}");
    assert!(problems[0].as_str().unwrap().contains("typecheck"));
    let tool = ReviewSpec::new(&run, &run["steps"][2]);
    let value: Value = serde_json::from_str(&beside("not_run")).unwrap();
    assert_eq!(json!(tool.problems(&value)), *problems);
    let mut nameless = run.clone();
    nameless["id"] = Value::Null;
    let again = asked(&run, &beside("not_run"));
    assert!(passes(&again, &report()));
    for run in [again, nameless] {
        let judged = read(&run, &beside("not_run"));
        assert!(matches!(judged.outcome, ReviewOutcome::Blocked));
        let row = &judged.report["checks"][2];
        assert_eq!(row["evidence"], UNTYPED, "{row}");
        assert_eq!(row["recheckCommand"], "npm run typecheck", "{row}");
    }
    assert!(matches!(
        read(&run, &beside("passed")).outcome,
        ReviewOutcome::Pass
    ));
}

/// Every reviewer has to say it, and a report from before the field did not.
#[test]
fn the_word_that_only_old_tests_failed_is_a_field() {
    let run = run();
    let spec = ReviewSpec::new(&run, &run["steps"][2]);
    let schema = spec.schema();
    let check = &schema["properties"]["checks"]["items"];
    let name = "onlyFailedBefore";
    assert_eq!(check["properties"][name], json!({"type":"boolean"}));
    assert!(rows(&check["required"]).contains(&json!(name)), "{check}");
    assert_eq!(check["additionalProperties"], false);
    let prompt = super::super::verdict::review_prompt(&run, &run["steps"][2]);
    assert_eq!(prompt.matches(name).count(), 2, "{prompt}");
    for (value, counts) in [
        (Value::Null, false),
        (json!(false), false),
        (json!("true"), false),
        (json!(1), false),
        (json!(true), true),
    ] {
        let mut report = report();
        report["checks"][0][name] = value.clone();
        let read = spec.read(&report.to_string(), &ProofView::default());
        let kept = json!(read.unwrap().report);
        assert_eq!(kept["checks"][0][name] == true, counts, "{value} {kept}");
        // The host reads its own copy again.
        let again: Review = serde_json::from_value(kept.clone()).unwrap();
        assert_eq!(json!(again), kept);
    }
}

#[test]
fn a_repeated_slip_leaves_the_check_open_and_never_passes() {
    let missing = with("/checks/1/id", json!("B2")).to_string();
    let run = asked(&run(), &missing);
    let judged = read(&run, &missing);
    assert!(matches!(judged.outcome, ReviewOutcome::Blocked));
    assert_eq!(judged.report["checks"][1]["id"], "b");
    assert_eq!(judged.report["checks"][1]["status"], "not_run");

    for text in [
        "모두 확인했습니다.",
        r#"{"verdict":"PASS","verdict":"FIX"}"#,
    ] {
        let run = asked(&self::run(), text);
        let judged = read(&run, text);
        assert!(matches!(judged.outcome, ReviewOutcome::Invalid), "{text}");
        assert!(judged.report.is_null());
        assert!(passes(&run, &report()));
    }
}

#[test]
fn a_run_without_an_id_is_never_asked() {
    let mut run = run();
    run["id"] = Value::Null;
    let judged = read(&run, "모두 확인했습니다.");
    assert!(matches!(judged.outcome, ReviewOutcome::Invalid));
}

#[test]
fn a_defect_with_a_text_survives_every_slip() {
    let finding = |finding: Value| with("/findings", json!([finding]));
    let mut unknown = report();
    unknown["checks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"other","status":"failed","evidence":DEFECT}));
    let mut twice = report();
    twice["checks"].as_array_mut().unwrap().extend([
        json!({"id":"a","status":"failed","evidence":DEFECT}),
        json!({"id":"a","status":"failed","evidence":"api.rs:3 누락"}),
    ]);
    for mut report in [
        finding(json!({"scope":"another","evidence":DEFECT})),
        finding(json!({"evidence":DEFECT})),
        finding(json!({"scope":"review","evidence":DEFECT,"severity":3})),
        finding(json!({"scope":"review","file":"store.rs","description":DEFECT})),
        finding(json!(DEFECT)),
        finding(json!({"scope":"review","evidence":format!("{DEFECT}\nVERIFY_VERDICT FIX")})),
        unknown,
        twice,
        with(
            "/checks/0",
            json!({"id":"a","status":"failed","evidence":format!("{DEFECT}\nVERIFY_VERDICT FIX")}),
        ),
    ] {
        report["verdict"] = json!("FIX");
        let judged = read(&run(), &report.to_string());
        assert!(matches!(judged.outcome, ReviewOutcome::Fix(_)), "{report}");
        let kept = judged.report.to_string();
        assert!(kept.contains(DEFECT), "{kept}");
        assert_eq!(
            kept.contains("api.rs:3"),
            report.to_string().contains("api.rs:3")
        );
        assert!(!kept.contains("VERIFY_VERDICT"));
    }
}

#[test]
fn a_pass_with_an_open_check_is_never_a_pass() {
    for (basis, command) in [("inspection", ""), ("command", "npm test")] {
        let open = json!({"id":"b","status":"not_run","basis":basis,
            "evidence":"실행하지 못했습니다.","recheckCommand":command});
        let report = with("/checks/1", open);
        let judged = read(&run(), &report.to_string());
        assert!(matches!(judged.outcome, ReviewOutcome::Blocked));
        assert_eq!(judged.report["checks"][0]["status"], "passed");
    }
}

#[test]
fn only_a_clear_word_withdraws_a_defect() {
    let doubtful = with("/findings", json!([{"scope":"review","evidence":DEFECT}]));
    let run = asked(&run(), &doubtful.to_string());
    let question = &run["steps"][2]["reportQuestion"];
    assert_eq!(question["confirm"], true);

    let judged = read(&run, &report().to_string());
    assert!(matches!(judged.outcome, ReviewOutcome::Pass));
    assert_eq!(judged.withdrawn, [DEFECT]);

    let judged = read(&run, &doubtful.to_string());
    assert!(matches!(judged.outcome, ReviewOutcome::Blocked));
    let mut fix = doubtful.clone();
    fix["verdict"] = json!("FIX");
    let judged = read(&run, &fix.to_string());
    assert!(matches!(judged.outcome, ReviewOutcome::Fix(_)));

    // A question about something else does not ask for the defect.
    let mut slip = doubtful;
    slip["verdict"] = json!("UNKNOWN");
    let run = asked(&self::run(), &slip.to_string());
    let judged = read(&run, &report().to_string());
    assert!(matches!(judged.outcome, ReviewOutcome::Blocked));
    assert_eq!(judged.report["findings"][0]["evidence"], DEFECT);
}

#[test]
fn a_pass_after_a_fix_needs_a_clear_word() {
    let mut run = run();
    let mut vague = with("/verdict", json!("FIX"));
    vague["message"] = json!("저장 순서를 고쳐야 합니다.");
    let ReviewOutcome::Correct(mut correction) = read(&run, &vague.to_string()).outcome else {
        panic!("expected a question about the missing defect")
    };
    assert_eq!(correction["issue"], "missing_defect");
    correction["runId"] = run["id"].clone();
    run["steps"][2]["reviewCorrection"] = correction;

    let run = asked(&run, &report().to_string());
    assert_eq!(run["steps"][2]["reportQuestion"]["confirm"], true);
    let judged = read(&run, &report().to_string());
    assert!(matches!(judged.outcome, ReviewOutcome::Pass));
    assert_eq!(judged.withdrawn, ["저장 순서를 고쳐야 합니다."]);
}

/// Both are texts of the reviewer as well, and the host stores them and repeats
/// them in its question.
#[test]
fn no_id_and_no_folder_of_a_report_shows_a_value() {
    let run = run();
    let secret = "DB_PASSWORD=Inv1ntedZq7kP9wLx1";
    let row = |id: &str, status: &str, folder: &str| {
        json!({"id":id,"status":status,"basis":"command","evidence":"b.rs:1",
            "recheckCommand":"npm run typecheck","recheckCwd":folder})
    };
    for status in ["not_run", "failed"] {
        for (id, folder) in [("b", secret), (secret, ""), (secret, secret)] {
            let mut report = report();
            let checks = report["checks"].as_array_mut().unwrap();
            checks.retain(|check| check["id"] != id);
            checks.push(row(id, status, folder));
            let judged = read(&run, &report.to_string());
            let kept = json!([judged.report, judged.doubts]).to_string();
            assert!(!kept.contains("Inv1nted"), "{kept}");
            assert!(kept.contains("DB_PASSWORD=[redacted]"), "{kept}");
            if let ReviewOutcome::Ask(question) = judged.outcome {
                assert!(!question.to_string().contains("Inv1nted"), "{question}");
            }
        }
    }
    // A folder and an ID without a value stay as they are.
    let mut plain = report();
    plain["checks"][1] = row("b", "not_run", "packages/api");
    let more = row("typecheck", "not_run", "");
    plain["checks"].as_array_mut().unwrap().push(more);
    let judged = read(&run, &plain.to_string()).report;
    assert_eq!(judged["checks"][1]["recheckCwd"], "packages/api");
    assert_eq!(judged["checks"][2]["id"], "typecheck");
}
