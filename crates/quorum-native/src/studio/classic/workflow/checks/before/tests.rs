use super::Outcome::*;
use super::*;

fn tap(passed: &[&str], failed: &[&str], skipped: &[&str]) -> Value {
    json!({"format":"tap","passed":passed,"failed":failed,"skipped":skipped})
}

fn totals(passed: u64, failed: u64, skipped: u64) -> Value {
    json!({"format":"summary","counts":{"passed":passed,"failed":failed,"skipped":skipped}})
}

fn silent() -> Value {
    json!({"format":"opaque"})
}

// A runner ends with an error if a test fails.
fn exit(report: &Value) -> Option<i64> {
    Some(i64::from(count(report, "failed") != Some(0)))
}

fn measured(report: &Value) -> Before {
    Before::measured("npm test", exit(report), report)
}

fn compare(before: &Before, report: &Value) -> Compared {
    before.compare("npm test", exit(report), report)
}

fn outcome(before: &Value, after: &Value) -> Outcome {
    compare(&measured(before), after).outcome
}

#[test]
fn failures_from_before_the_run_are_told_by_their_names() {
    let before = measured(&tap(&["adds"], &["old", "older"], &[]));
    let seen = compare(&before, &tap(&["adds", "new"], &["old", "older"], &[]));
    assert_eq!(seen.outcome, Old);
    assert_eq!(seen.notes(), ["작업 전부터 실패한 테스트: old, older"]);
    assert_eq!(seen.reason(), None);
    // One of them can pass now.
    let seen = compare(&before, &tap(&["adds", "older"], &["old"], &[]));
    assert_eq!(seen.outcome, Old);
    // Another command for the same tests is compared by their names.
    let report = tap(&["adds"], &["old"], &[]);
    let part = before.compare("node --test cart.test.mjs", Some(1), &report);
    assert_eq!(part.outcome, Old);
}

#[test]
fn a_new_failure_is_never_called_an_old_one() {
    let before = measured(&tap(&["adds", "works"], &["old"], &[]));
    let seen = compare(&before, &tap(&["adds"], &["old", "works"], &[]));
    assert_eq!(seen.outcome, New);
    assert_eq!(seen.reason().unwrap(), "새로 실패한 테스트: works");
    let told = seen.explained().unwrap();
    assert_eq!(told["newFailures"], json!(["works"]));
    assert_eq!(told["failedBefore"], json!(["old"]));
    // A failure in place of the old one.
    let other = tap(&["adds", "old"], &["works"], &[]);
    assert_eq!(outcome(&tap(&["adds"], &["old"], &[]), &other), New);
    // It passed before.
    assert_eq!(outcome(&totals(9, 0, 0), &totals(8, 1, 0)), New);
    let green = Before::measured("npm run lint", Some(0), &silent());
    let seen = green.compare("npm run lint", Some(1), &silent());
    assert_eq!(seen.outcome, New);
    // All tests are old failures, but something else ends the command now.
    let report = tap(&["adds"], &["old"], &[]);
    let quiet = Before::measured("npm test", Some(0), &report);
    assert_eq!(quiet.compare("npm test", Some(1), &report).outcome, New);
}

// A reviewer may choose a test that the check of the project never runs.
#[test]
fn a_test_of_another_command_is_not_called_new() {
    let before = measured(&tap(&["adds"], &["old"], &[]));
    let report = tap(&["pays"], &["refunds"], &[]);
    let seen = before.compare("node --test pay.test.mjs", Some(1), &report);
    assert_eq!(seen.outcome, New);
    assert_eq!(seen.reason().unwrap(), "작업 전 검사에 없던 실패: refunds");
    let told = seen.explained().unwrap();
    assert_eq!(told["newFailures"], json!(["refunds"]));
    let meaning = told["meaning"].as_str().unwrap();
    assert!(meaning.contains("다른 명령"), "{meaning}");
}

// A type check has no names. It can fail with one error before and with three
// after, and its exit code stays the same.
#[test]
fn a_failure_without_names_on_one_side_stays_open() {
    let types = |exit| Before::measured("npm test", Some(exit), &silent());
    let seen = types(2).compare("npm test", Some(2), &silent());
    assert_eq!(seen.outcome, Unclear);
    let text = "npm test는 작업 전에도 실패했습니다. 이번 변경으로 더 나빠졌는지 알 수 없습니다.";
    assert_eq!(seen.reason().unwrap(), text);
    let told = seen.explained().unwrap()["meaning"].to_string();
    assert!(told.contains(text) && told.contains("findings"), "{told}");
    for (before, after) in [
        (totals(9, 3, 0), totals(9, 3, 0)),
        (totals(9, 3, 0), totals(10, 2, 0)),
        (totals(9, 1, 0), totals(8, 2, 0)),
        (totals(9, 1, 0), tap(&["adds"], &["old"], &[])),
        (tap(&["adds"], &["old"], &[]), totals(9, 1, 0)),
        // Two tests have the same name.
        (
            tap(&["adds"], &["old", "old"], &[]),
            tap(&["adds"], &["old", "old"], &[]),
        ),
        // Nobody knows which tests a file has that did not load.
        (
            tap(&["adds"], &["test/cart.test.mjs"], &[]),
            tap(&["adds"], &["test/cart.test.mjs"], &[]),
        ),
        // The tests pass, but the command fails, for example on its coverage.
        (silent(), totals(9, 0, 0)),
    ] {
        let seen = measured(&before).compare("npm test", Some(1), &after);
        assert_eq!(seen.outcome, Unclear, "{before} {after}");
    }
    assert_eq!(
        types(2).compare("npm test", Some(0), &silent()).outcome,
        Passed
    );
    // Another command is another check.
    let part = measured(&totals(9, 3, 0)).compare("npm run unit", Some(1), &totals(9, 3, 0));
    assert_eq!(part.outcome, New);
}

#[test]
fn a_record_that_saw_no_test_knows_nothing_about_another_command() {
    let red = Before::measured("npm test", Some(1), &silent());
    let part = |report: &Value| red.compare("node --test cart.test.mjs", exit(report), report);
    assert_eq!(part(&tap(&["adds"], &[], &["later"])).outcome, Passed);
    let seen = part(&tap(&["adds"], &["works"], &[]));
    assert_eq!((seen.outcome, seen.reason()), (New, None));
}

#[test]
fn skipped_tests_are_no_reason_against_the_check_itself() {
    let before = measured(&tap(&["adds", "works"], &[], &["later"]));
    let seen = compare(&before, &tap(&["adds", "works"], &[], &["later"]));
    assert_eq!((seen.outcome, seen.spares_skips), (Passed, true));
    assert_eq!(seen.notes(), [""; 0]);
    // Whoever skips one more test gets a note.
    let seen = compare(&before, &tap(&["adds"], &[], &["later", "works"]));
    assert_eq!((seen.outcome, seen.spares_skips), (Passed, true));
    let fewer = "작업 전보다 실행된 테스트가 1개 줄었습니다";
    assert_eq!(seen.notes(), [fewer]);
    // A reviewer has to run what its own command left out.
    let part = |skipped: &[&str]| {
        let report = tap(&["adds"], &[], skipped);
        let seen = before.compare("node --test cart.test.mjs", Some(0), &report);
        (seen.outcome, seen.spares_skips)
    };
    assert_eq!(part(&["later"]), (Passed, true));
    assert_eq!(part(&["later", "works"]), (Passed, false));
}

#[test]
fn fewer_tests_are_a_note_and_no_test_is_no_result() {
    let seen = compare(&measured(&totals(9, 0, 0)), &totals(7, 0, 0));
    assert_eq!(seen.outcome, Passed);
    assert_eq!(seen.notes(), ["작업 전보다 실행된 테스트가 2개 줄었습니다"]);
    let more = compare(&measured(&totals(9, 1, 0)), &totals(12, 0, 0));
    assert_eq!((more.outcome, more.notes().len()), (Passed, 0));
    let gone = compare(&measured(&totals(9, 0, 0)), &totals(0, 0, 0));
    assert_eq!(gone.outcome, Unusable);
    let reason = gone.reason().unwrap();
    assert!(reason.contains("테스트 9개"), "{reason}");
    // It had none before either, or it says nothing about tests at all.
    assert_eq!(outcome(&totals(0, 0, 0), &totals(0, 0, 0)), Empty);
    let build = Before::measured("make check", Some(0), &silent());
    assert_eq!(
        build.compare("make check", Some(0), &silent()).outcome,
        Passed
    );
}

// The reporter of the host tells apart what only shares a name.
#[test]
fn tests_with_the_same_name_are_told_apart_by_their_files() {
    let report = |failing: &str| {
        json!({"format":"node-events","passed":["adds"],"failed":["works"],"skipped":[],
            "cases":{},"names":{"failed":[format!("{failing}.test.mjs: works")]}})
    };
    let before = measured(&report("cart"));
    assert!(before.located());
    assert_eq!(compare(&before, &report("cart")).outcome, Old);
    assert_eq!(compare(&before, &report("api")).outcome, New);
    // Without the files nobody can say which of them failed.
    let plain = tap(&["adds"], &["works"], &[]);
    assert_eq!(compare(&before, &plain).outcome, Unclear);
}

#[test]
fn a_repair_of_the_ci_needs_every_test() {
    let red = tap(&["adds"], &["old"], &[]);
    let run = |mode: &str, text: &str| {
        let run = json!({"mode":mode,"text":text,"testsBefore":measured(&red)});
        compare(&Before::of(&run).unwrap(), &red)
    };
    let seen = run("heal-ci", "");
    assert_eq!(seen.outcome, New);
    assert_eq!(seen.reason().unwrap(), "아직 실패하는 테스트: old");
    // The words of a request decide nothing.
    for text in [
        "keep the tests green",
        "실패하는 테스트를 고쳐 줘",
        "old를 고쳐 줘",
    ] {
        assert_eq!(run("work", text).outcome, Old, "{text}");
    }
}

#[test]
fn a_check_that_nobody_measured_speaks_for_itself() {
    let red = tap(&["adds"], &["old"], &[]);
    let seen = |origin, report: &Value| {
        let exit = exit(report);
        Compared::of(None, origin, "npm test", exit, report)
    };
    let host = seen(Origin::Host, &red);
    assert_eq!(host.outcome, New);
    let reason = host.reason().unwrap();
    assert!(
        reason.starts_with("작업 전에 실행한 결과가 없어"),
        "{reason}"
    );
    assert!(reason.ends_with("실패한 테스트: old"), "{reason}");
    assert_eq!(seen(Origin::Reviewer, &red).outcome, New);
    // The shell of an agent may have kept the test from its work.
    assert_eq!(seen(Origin::Agent, &red).outcome, Unusable);
    for origin in [Origin::Host, Origin::Reviewer, Origin::Agent] {
        assert_eq!(seen(origin, &tap(&["adds"], &[], &[])).outcome, Passed);
        assert_eq!(seen(origin, &totals(0, 0, 0)).outcome, Empty);
    }
}

#[test]
fn a_program_that_is_missing_gives_no_result() {
    let before = measured(&totals(9, 0, 0));
    for origin in [Origin::Host, Origin::Reviewer] {
        for exit in [126, 127] {
            let seen = Compared::of(Some(&before), origin, "npm test", Some(exit), &silent());
            assert_eq!(seen.outcome, Unusable, "{exit}");
            assert!(seen.reason().unwrap().contains("프로그램"));
        }
    }
    // pytest found no test.
    let seen = Compared::of(None, Origin::Host, "pytest", Some(5), &silent());
    assert_eq!(seen.outcome, Empty);
}

// The measurement before the edit counts for the command of the host only if it
// is the same one. A database of its own makes it another check, too.
#[test]
fn only_the_same_check_is_compared() {
    let before = measured(&tap(&["adds"], &["old"], &[]));
    let red = tap(&["adds"], &["old"], &[]);
    let seen = |origin, command: &str, report: &Value| {
        Compared::of(Some(&before), origin, command, Some(1), report).outcome
    };
    assert_eq!(seen(Origin::Host, "npm test", &red), Old);
    assert_eq!(seen(Origin::Host, "npm run unit", &red), New);
    assert_eq!(seen(Origin::Reviewer, "npm run unit", &red), Old);
    let mut database = red.clone();
    database["environment"] = json!("postgres");
    assert_eq!(seen(Origin::Reviewer, "npm test", &database), New);
}
