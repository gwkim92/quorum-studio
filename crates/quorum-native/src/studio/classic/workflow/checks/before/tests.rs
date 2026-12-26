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
    let fewer = "작업 전보다 실행된 테스트가 1개 줄었습니다.";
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
    assert_eq!(
        seen.notes(),
        ["작업 전보다 실행된 테스트가 2개 줄었습니다."]
    );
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

fn copied(before: &Before, mode: &str) -> Before {
    Before::of(&json!({"isolated":true,"mode":mode,"testsBefore":before})).unwrap()
}

// Files that Git ignores can be missing in a private copy, so its red results
// say nothing about the project.
#[test]
fn a_check_that_never_passed_in_a_private_copy_needs_names() {
    let text = "make test는 파일을 고치기 전에도 작업 사본에서 통과하지 못했습니다. Git에 올리지 않는 파일이 작업 사본에 없어서일 수 있습니다.";
    let red = |exit, report: &Value| Before::measured("make test", Some(exit), report);
    let named = tap(&["adds"], &["works"], &[]);
    for before in [
        red(2, &silent()),
        red(127, &silent()),
        red(1, &totals(9, 3, 0)),
    ] {
        let here = copied(&before, "work");
        for command in ["make test", "make unit"] {
            for report in [silent(), totals(9, 3, 0), named.clone()] {
                let seen = here.compare(command, Some(1), &report);
                assert_eq!(seen.outcome, Unusable, "{command} {report}");
                assert!(seen.lacking);
                // Nobody has measured the other one before the edit.
                let told = match command {
                    "make test" => text.to_owned(),
                    _ => format!("make unit는 통과하지 못했습니다. {text}"),
                };
                assert_eq!(seen.reason().unwrap(), told);
                // In the project itself it stays open or is new.
                let there = before.compare(command, Some(1), &report);
                assert!(there.outcome >= Unclear, "{command} {report}");
                // A repair of the CI has to get everything to pass.
                let repair = copied(&before, "heal-ci").compare(command, Some(1), &report);
                assert_eq!(repair.outcome, New, "{command} {report}");
            }
            let green = here.compare(command, Some(0), &totals(12, 0, 0));
            assert_eq!((green.outcome, green.lacking), (Passed, false));
        }
    }
}

// What the same check has counted in the same copy can be compared to a certain
// degree.
#[test]
fn a_check_that_got_worse_in_a_private_copy_is_for_the_user_to_look_at() {
    let text = "npm test는 작업 사본에서 작업 전에도 실패했습니다. 이번 변경으로 더 나빠졌는지 알 수 없습니다.";
    let named = tap(&["adds", "works"], &["old"], &[]);
    let file = tap(&["adds"], &["test/cart.test.mjs"], &[]);
    for (before, after) in [
        // The names are gone.
        (&named, &silent()),
        (&named, &totals(2, 1, 0)),
        (&named, &totals(3, 0, 0)),
        (&named, &file),
        // More tests fail.
        (&totals(9, 3, 0), &totals(8, 4, 0)),
        (&totals(9, 1, 0), &tap(&["adds"], &["old", "works"], &[])),
        (&file, &tap(&[], &["test/cart.test.mjs", "works"], &[])),
    ] {
        let here = copied(&measured(before), "work");
        let seen = here.compare("npm test", Some(1), after);
        let case = format!("{before} {after}");
        assert_eq!((seen.outcome, seen.lacking), (Unclear, false), "{case}");
        assert_eq!(seen.reason().unwrap(), text, "{case}");
        // Another command is another check.
        let other = here.compare("npm run unit", Some(1), after);
        assert_eq!((other.outcome, other.lacking), (Unusable, true), "{case}");
        let told = seen.within(true).explained().unwrap()["meaning"].to_string();
        assert!(told.contains("findings"), "{told}");
        assert!(told.contains("이번 변경의 결함이 아닙니다"), "{told}");
    }
    // Nothing was counted before, or no more tests fail than before.
    for (before, after) in [
        (silent(), totals(8, 4, 0)),
        (totals(9, 3, 0), totals(9, 3, 0)),
        (totals(9, 3, 0), totals(10, 2, 0)),
        (totals(9, 3, 0), silent()),
    ] {
        let here = copied(&measured(&before), "work");
        let seen = here.compare("npm test", Some(1), &after);
        let case = format!("{before} {after}");
        assert_eq!((seen.outcome, seen.lacking), (Unusable, true), "{case}");
    }
}

#[test]
fn names_and_a_green_check_count_in_a_private_copy_as_everywhere() {
    let before = measured(&tap(&["adds", "works"], &["old"], &[]));
    let here = copied(&before, "work");
    let same = compare(&here, &tap(&["adds", "works"], &["old"], &[]));
    assert_eq!((same.outcome, same.lacking), (Old, false));
    let seen = compare(&here, &tap(&["adds"], &["old", "works"], &[]));
    assert_eq!(seen.outcome, New);
    assert_eq!(seen.reason().unwrap(), "새로 실패한 테스트: works");
    // It was green there, so nothing is missing.
    let green = copied(&measured(&totals(9, 0, 0)), "work");
    assert_eq!(compare(&green, &totals(8, 1, 0)).outcome, New);
    let build = copied(&Before::measured("make", Some(0), &silent()), "work");
    assert_eq!(build.compare("make", Some(2), &silent()).outcome, New);
}

#[test]
fn a_missing_program_counts_for_a_private_copy_only_if_the_check_was_red_there() {
    let seen = |before: &Before, command: &str, exit| {
        let seen = Compared::of(
            Some(before),
            Origin::Reviewer,
            command,
            Some(exit),
            &silent(),
        );
        (seen.outcome, seen.lacking)
    };
    let red = Before::measured("npm test", Some(127), &silent());
    assert_eq!(
        seen(&copied(&red, "work"), "npx jest", 127),
        (Unusable, true)
    );
    assert_eq!(seen(&red, "npx jest", 127), (Unusable, false));
    let green = copied(&measured(&totals(9, 0, 0)), "work");
    assert_eq!(seen(&green, "npx jest", 127), (Unusable, false));
    // It started, and it found no test.
    assert_eq!(seen(&copied(&red, "work"), "pytest", 5), (Empty, false));
}

#[test]
fn a_result_from_a_private_copy_says_where_it_comes_from() {
    let red = tap(&["adds"], &["old"], &[]);
    let seen = compare(&copied(&measured(&red), "work"), &red);
    let missing = Compared::of(None, Origin::Host, "npm test", Some(127), &silent());
    assert_eq!(seen.notes(), ["작업 전부터 실패한 테스트: old"]);
    let (seen, missing) = (seen.within(true), missing.within(true));
    assert_eq!(
        seen.notes(),
        ["작업 사본에서 작업 전부터 실패한 테스트: old"]
    );
    let text = "필요한 프로그램을 찾을 수 없습니다. Git에 올리지 않는 파일이 작업 사본에 없어서일 수 있습니다.";
    assert_eq!(missing.reason().unwrap(), text);
    let meaning = |seen: &Compared| seen.explained().unwrap()["meaning"].to_string();
    for seen in [seen, missing] {
        let told = meaning(&seen);
        assert!(
            told.contains("작업 사본에는 Git이 무시하는 파일이"),
            "{told}"
        );
        assert!(told.contains("이번 변경의 결함이 아닙니다"), "{told}");
        assert!(!meaning(&seen.within(false)).contains("이번 변경의 결함"));
    }
    // A new failure is one there, too.
    let new = compare(&measured(&tap(&["adds"], &[], &[])), &red).within(true);
    assert!(!new.explained().unwrap().to_string().contains("작업 사본"));
}

#[test]
fn a_reviewer_learns_which_fields_speak_for_an_old_failure() {
    let mut text = String::new();
    let run = json!({"testsBefore":measured(&tap(&[], &[], &["old"]))});
    prompt(&run, &mut text);
    assert!(text.contains("failedBefore의 테스트 이름"), "{text}");
    assert!(text.contains("onlyFailedBefore를 true로"), "{text}");
}

#[test]
fn a_reviewer_learns_that_the_check_was_red_in_a_private_copy() {
    let told = |isolated: bool, mode: &str, report: &Value| {
        let mut text = String::new();
        let run = json!({"isolated":isolated,"mode":mode,"testsBefore":measured(report)});
        prompt(&run, &mut text);
        text.contains("이 검사는 작업 사본에서 실행했습니다")
            && text.contains("이번 변경의 결함이 아닙니다")
    };
    let (red, green) = (totals(9, 1, 0), totals(9, 0, 0));
    assert!(told(true, "work", &red));
    assert!(!told(false, "work", &red) && !told(true, "work", &green));
    assert!(!told(true, "heal-ci", &red));
}

// The changed code can need a program that nobody needed before.
#[test]
fn only_a_program_that_was_missing_before_is_no_result() {
    let text = |names: &[&str]| {
        let names: Vec<_> = names.iter().map(|name| name.to_string()).collect();
        crate::terminal::no_program(&names)
    };
    let many = ["ava", "c8", "jest", "nyc"];
    for (was, now, outcome) in [
        (&["jest"][..], &["vitest"][..], Unclear),
        (&["jest"], &["jest", "vitest"], Unclear),
        (&[], &["jest"], Unclear),
        (&["jest"], &[], Unclear),
        (&["jest", "vitest"], &["vitest"], Unusable),
        (&["jest", "vitest"], &["vitest", "jest"], Unusable),
        // The text only counts the last one.
        (&many, &["nyc"], Unclear),
        (&many, &many, Unclear),
        (&many, &["jest", "ava"], Unusable),
    ] {
        for copy in [false, true] {
            let shown = |names| match copy {
                true => in_copy(&text(names)),
                false => text(names),
            };
            let before = Before::measured("make test", Some(2), &silent());
            let before = before.missed(Some(&shown(was)));
            let run = json!({"isolated":copy,"testsBefore":before});
            let before = Before::of(&run).unwrap();
            let missed = shown(now);
            let seen = |command| {
                let report = silent();
                Compared::of(Some(&before), Origin::Reviewer, command, Some(1), &report)
                    .without_program(Some(&before), &report, Some(&missed))
            };
            let same = seen("make test");
            let case = format!("{was:?} {now:?} {copy}");
            if copy {
                // It is quiet there, but only a missing program is no red result.
                // How another command ended before is not known.
                for (seen, red) in [(same, outcome == Unclear), (seen("make unit"), true)] {
                    assert!(seen.lacking && seen.outcome == Unusable, "{case}");
                    assert_eq!(seen.red(), red, "{case}");
                }
            } else {
                assert_eq!((same.outcome, same.red()), (outcome, false), "{case}");
            }
        }
    }
    // A record without the names knows of none.
    let mut old =
        json!(Before::measured("make test", Some(2), &silent()).missed(Some(&text(&["jest"]))));
    old.as_object_mut().unwrap().shift_remove("programs");
    let before = Before::of(&json!({"testsBefore":old})).unwrap();
    let seen = before.compare("make test", Some(2), &silent());
    let seen = seen.without_program(Some(&before), &silent(), Some(&text(&["jest"])));
    assert_eq!(seen.outcome, Unclear);
}

// It is there, and the change can have taken its right to run.
#[test]
fn another_command_that_nobody_may_start_is_red_in_a_private_copy() {
    for (run, origin, command, exit, red, absent) in [
        (
            json!({"isolated":true}),
            Origin::Reviewer,
            "make unit",
            126,
            true,
            false,
        ),
        (
            json!({"isolated":true}),
            Origin::Reviewer,
            "make unit",
            127,
            false,
            true,
        ),
        // The one from before the run did not start either.
        (
            json!({"isolated":true}),
            Origin::Reviewer,
            "make test",
            126,
            false,
            false,
        ),
        (
            json!({"isolated":true}),
            Origin::Host,
            "make test",
            127,
            false,
            false,
        ),
        // The project itself lacks nothing.
        (json!({}), Origin::Reviewer, "make unit", 126, false, false),
        (json!({}), Origin::Reviewer, "make unit", 127, false, false),
        (
            json!({"isolated":true,"mode":"heal-ci"}),
            Origin::Reviewer,
            "make unit",
            126,
            false,
            false,
        ),
    ] {
        let mut run = run;
        run["testsBefore"] = json!(Before::measured("make test", Some(126), &silent()));
        let before = Before::of(&run);
        let seen = Compared::of(before.as_ref(), origin, command, Some(exit), &silent());
        let case = format!("{run} {command} {exit}");
        assert_eq!((seen.red(), seen.absent()), (red, absent), "{case}");
        assert_eq!(seen.outcome, Unusable, "{case}");
        let told = seen.reason().unwrap();
        assert_eq!(
            told.starts_with("make unit는 통과하지 못했습니다."),
            red,
            "{told}"
        );
    }
    // A check that was green before the run has a result of its own.
    let green =
        json!({"isolated":true,"testsBefore":Before::measured("make test", Some(0), &silent())});
    let before = Before::of(&green);
    let seen = Compared::of(
        before.as_ref(),
        Origin::Reviewer,
        "make unit",
        Some(126),
        &silent(),
    );
    assert!(!seen.red() && !seen.absent());
}

// A recipe or a script ends with an exit code of its own.
#[test]
fn a_program_that_was_missing_before_and_after_gives_no_result() {
    let jest = crate::terminal::no_program(&["jest".into()]);
    let variable =
        "빈 홈 폴더와 기본 환경 변수로 실행해 실패했을 수 있습니다. 없는 항목: 환경 변수 SHOP_URL";
    let seen = |was: (i64, Value, Option<&str>), now: (i64, Value, Option<&str>)| {
        let before = Before::measured("make test", Some(was.0), &was.1).missed(was.2);
        // It is stored between the two.
        let before = Before::of(&json!({"testsBefore":before})).unwrap();
        let (exit, report, missed) = now;
        Compared::of(
            Some(&before),
            Origin::Host,
            "make test",
            Some(exit),
            &report,
        )
        .without_program(Some(&before), &report, missed)
    };
    let missing = |exit| (exit, silent(), Some(jest.as_str()));
    for exit in [1, 2] {
        let both = seen(missing(2), missing(exit));
        assert_eq!(both.outcome, Unusable);
        assert_eq!(both.reason().unwrap(), jest);
    }
    for (was, now, outcome) in [
        // One side says something else.
        ((2, silent(), None), missing(2), Unclear),
        (missing(2), (2, silent(), None), Unclear),
        (missing(2), (2, silent(), Some(variable)), Unclear),
        ((2, silent(), Some(variable)), missing(2), Unclear),
        // Tests ran on one side.
        (
            missing(2),
            (1, totals(3, 1, 0), Some(jest.as_str())),
            Unclear,
        ),
        (
            (1, totals(3, 1, 0), Some(jest.as_str())),
            missing(2),
            Unclear,
        ),
        // It is this run that took the program away.
        ((0, silent(), None), missing(2), New),
        (missing(2), (0, silent(), None), Passed),
    ] {
        let told = format!("{was:?} {now:?}");
        assert_eq!(seen(was, now).outcome, outcome, "{told}");
    }
}
