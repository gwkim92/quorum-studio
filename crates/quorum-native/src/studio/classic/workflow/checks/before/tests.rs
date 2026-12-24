use super::*;

fn tap(passed: &[&str], failed: &[&str], skipped: &[&str]) -> Value {
    json!({"format":"tap","passed":passed,"failed":failed,"skipped":skipped})
}

fn totals(passed: u64, failed: u64, skipped: u64) -> Value {
    json!({"format":"summary","counts":{"passed":passed,"failed":failed,"skipped":skipped}})
}

// A runner ends with an error if a test fails.
fn exit(report: &Value) -> Option<i64> {
    Some(i64::from(count(report, "failed") != Some(0)))
}

fn measured(report: &Value) -> Before {
    Before::measured("npm test", "rules".into(), exit(report), report)
}

fn compare(before: &Before, report: &Value) -> Compared {
    before.compare("npm test", "rules", exit(report), report)
}

fn standing(before: &Value, after: &Value) -> Standing {
    compare(&measured(before), after).standing
}

#[test]
fn failures_from_before_the_run_are_no_fault_of_it() {
    let before = measured(&tap(&["adds"], &["old", "older"], &[]));
    let seen = compare(&before, &tap(&["adds", "new"], &["old", "older"], &[]));
    assert_eq!(seen.standing, Standing::Excused);
    assert_eq!(seen.notes(), ["예전부터 실패하던 검사 2건: old, older"]);
    // One of them can pass now.
    let seen = compare(&before, &tap(&["adds", "older"], &["old"], &[]));
    assert_eq!(seen.standing, Standing::Excused);
    // Another command for the same tests is compared by their names.
    let part = before.compare(
        "node --test cart.test.mjs",
        "other",
        Some(1),
        &tap(&["adds"], &["old"], &[]),
    );
    assert_eq!(part.standing, Standing::Excused);
    // It says nothing if only tests ran that failed before.
    let only = before.compare(
        "node --test old.test.mjs",
        "",
        Some(1),
        &tap(&[], &["old"], &[]),
    );
    assert_eq!(only.standing, Standing::Idle);
}

#[test]
fn a_new_failure_is_never_excused() {
    let before = measured(&tap(&["adds", "works"], &["old"], &[]));
    let seen = compare(&before, &tap(&["adds"], &["old", "works"], &[]));
    assert_eq!(seen.standing, Standing::Plain);
    assert_eq!(seen.reason().unwrap(), "새로 실패한 테스트: works");
    assert_eq!(seen.explained().unwrap()["newFailures"], json!(["works"]));
    assert_eq!(seen.explained().unwrap()["failedBefore"], json!(["old"]));
    // A failure in place of the old one, by names and by numbers.
    let other = tap(&["adds", "old"], &["works"], &[]);
    assert_eq!(
        standing(&tap(&["adds"], &["old"], &[]), &other),
        Standing::Plain
    );
    assert_eq!(
        standing(&totals(9, 1, 0), &totals(8, 2, 0)),
        Standing::Plain
    );
    assert_eq!(
        standing(&totals(9, 0, 0), &totals(8, 1, 0)),
        Standing::Plain
    );
    // All tests are old failures, but something else ends the command now.
    let report = tap(&["adds"], &["old"], &[]);
    let quiet = Before::measured("npm test", "rules".into(), Some(0), &report);
    let seen = quiet.compare("npm test", "rules", Some(1), &report);
    assert_eq!(seen.standing, Standing::Plain);
    // The tests pass, but the command fails, for example on its coverage.
    let green = tap(&["adds", "old"], &[], &[]);
    let seen = before.compare("npm test", "rules", Some(1), &green);
    assert_eq!(seen.standing, Standing::Plain);
}

// A reviewer may choose a test that the check of the project never runs.
#[test]
fn a_test_of_another_command_is_not_called_new() {
    let before = measured(&tap(&["adds"], &["old"], &["later"]));
    let part =
        |report: &Value| before.compare("node --test pay.test.mjs", "rules", exit(report), report);
    let seen = part(&tap(&["pays"], &["refunds"], &[]));
    assert_eq!(seen.standing, Standing::Plain);
    assert_eq!(seen.reason().unwrap(), "작업 전 검사에 없던 실패: refunds");
    let told = seen.explained().unwrap();
    assert_eq!(told["newFailures"], json!(["refunds"]));
    let meaning = told["meaning"].as_str().unwrap();
    assert!(meaning.contains("다른 명령"), "{meaning}");
    let seen = part(&tap(&["pays"], &[], &["later", "someday"]));
    assert_eq!(seen.standing, Standing::Open);
    let reason = seen.reason().unwrap();
    assert_eq!(reason, "작업 전 검사에 없던 건너뛴 테스트: someday");
}

#[test]
fn nobody_knows_which_failures_are_new_if_the_earlier_ones_had_no_names() {
    let before = measured(&totals(9, 1, 0));
    let report = tap(&["adds"], &["old", "works"], &[]);
    for command in ["npm test", "node --test cart.test.mjs"] {
        let seen = before.compare(command, "rules", exit(&report), &report);
        assert_eq!(seen.standing, Standing::Plain);
        assert_eq!(seen.reason(), None);
    }
}

// The record in a run with this request and this check of the user.
fn in_run(before: &Before, text: &str, check: Option<&str>) -> Before {
    let run = json!({"text":text,"verifyCommand":check,"testsBefore":before});
    Before::of(&run).unwrap()
}

#[test]
fn without_names_the_same_red_check_leaves_a_doubt() {
    let chosen = |before: &Before, check| in_run(before, "할인 계산을 고쳐 줘", Some(check));
    let before = chosen(&measured(&totals(9, 3, 0)), "npm test");
    for failed in [3, 2] {
        let seen = compare(&before, &totals(10, failed, 0));
        assert_eq!(seen.standing, Standing::Open);
        let reason = seen.reason().unwrap();
        assert!(
            reason.ends_with(&format!("(작업 전 실패 3건, 지금 {failed}건)")),
            "{reason}"
        );
    }
    // Another command has another result.
    let seen = before.compare("npm run test:unit", "rules", Some(1), &totals(9, 3, 0));
    assert_eq!(seen.standing, Standing::Plain);
    // A check without tests, such as a build that was broken before.
    let opaque = json!({"format":"opaque"});
    let broken = Before::measured("make check", "rules".into(), Some(2), &opaque);
    let broken = chosen(&broken, "make check");
    let again = |exit| {
        broken
            .compare("make check", "rules", Some(exit), &opaque)
            .standing
    };
    assert_eq!([again(2), again(0)], [Standing::Open, Standing::Plain]);
}

#[test]
fn a_check_that_was_broken_before_and_that_nobody_asked_for_says_nothing() {
    let opaque = json!({"format":"opaque"});
    let red = Before::measured("npm test", "rules".into(), Some(1), &opaque);
    let seen = |text: &str, exit| {
        in_run(&red, text, None).compare("npm test", "rules", Some(exit), &opaque)
    };
    let request = "할인 계산을 고쳐 줘";
    let same = seen(request, 1);
    assert_eq!(same.standing, Standing::Idle);
    let reason = same.reason().unwrap();
    assert!(reason.starts_with("작업 전에도 실패하던 검사"), "{reason}");
    let told = same.explained().unwrap()["meaning"].to_string();
    assert!(
        told.contains(&reason) && told.contains("다른 명령"),
        "{told}"
    );
    // Another exit code can be another failure, and a pass is one as always.
    assert_eq!(seen(request, 2).standing, Standing::Open);
    assert_eq!(seen(request, 0).standing, Standing::Plain);
    // Whoever names the command wants to know its result.
    let named = seen("할인 계산을 고치고 npm test를 돌려 줘", 1);
    assert_eq!(named.standing, Standing::Open);
    let asked = seen("npm test가 통과하게 해 줘", 1);
    assert_eq!(asked.standing, Standing::Plain);

    // No number may be worse than before.
    let counted = in_run(&measured(&totals(9, 3, 1)), request, None);
    for (report, standing) in [
        (totals(9, 3, 1), Standing::Idle),
        (totals(11, 2, 1), Standing::Idle),
        (totals(8, 3, 2), Standing::Open),
        (totals(9, 2, 1), Standing::Open),
        (totals(9, 3, 2), Standing::Open),
        (totals(9, 4, 1), Standing::Plain),
    ] {
        assert_eq!(compare(&counted, &report).standing, standing, "{report}");
    }
}

#[test]
fn a_record_that_saw_no_test_knows_nothing_about_one() {
    let red = Before::measured(
        "npm test",
        "rules".into(),
        Some(1),
        &json!({"format":"opaque"}),
    );
    let part =
        |report: &Value| red.compare("node --test cart.test.mjs", "rules", exit(report), report);
    for report in [
        tap(&["adds"], &[], &["later"]),
        tap(&["adds"], &["works"], &[]),
    ] {
        assert_eq!(part(&report), Compared::default(), "{report}");
    }
    // The command itself shows its tests for the first time.
    let now = compare(&red, &tap(&["adds"], &[], &["later"]));
    assert_eq!(now.standing, Standing::Open);
    let reason = now.reason().unwrap();
    assert!(reason.contains("확인할 수 없습니다"), "{reason}");
}

#[test]
fn a_skipped_test_counts_only_if_it_was_skipped_before() {
    let before = measured(&tap(&["adds", "works"], &[], &["later"]));
    let seen = compare(&before, &tap(&["adds", "works"], &[], &["later"]));
    assert_eq!(seen.standing, Standing::Excused);
    assert_eq!(seen.notes(), ["예전부터 건너뛰던 테스트 1건: later"]);
    let seen = compare(&before, &tap(&["adds"], &[], &["later", "works"]));
    assert_eq!(seen.standing, Standing::Open);
    assert_eq!(seen.reason().unwrap(), "새로 건너뛴 테스트: works");
    // Skipping an old failure is no repair either.
    let red = tap(&["adds"], &["old"], &[]);
    assert_eq!(
        standing(&red, &tap(&["adds"], &[], &["old"])),
        Standing::Open
    );

    // Without names the number decides, as long as the same tests exist.
    let before = measured(&totals(9, 0, 2));
    assert_eq!(
        compare(&before, &totals(9, 0, 2)).standing,
        Standing::Excused
    );
    assert_eq!(
        compare(&before, &totals(10, 0, 1)).standing,
        Standing::Excused
    );
    assert_eq!(compare(&before, &totals(8, 0, 3)).standing, Standing::Open);
    assert_eq!(compare(&before, &totals(8, 0, 2)).standing, Standing::Open);
    let edited = before.compare("npm test", "edited", Some(0), &totals(9, 0, 2));
    assert_eq!(edited.standing, Standing::Open);
}

#[test]
fn a_red_check_does_not_turn_green_by_losing_its_tests() {
    let red = tap(&["adds"], &["old"], &[]);
    assert_eq!(
        standing(&red, &tap(&["adds", "old"], &[], &[])),
        Standing::Plain
    );
    let seen = compare(&measured(&red), &tap(&["adds", "other"], &[], &[]));
    assert_eq!(seen.standing, Standing::Open);
    assert!(seen.reason().unwrap().ends_with(": old"));
    // The counts must show it if there are no names of passed tests.
    assert_eq!(
        standing(&totals(9, 1, 0), &totals(10, 0, 0)),
        Standing::Plain
    );
    assert_eq!(standing(&totals(9, 1, 0), &totals(9, 0, 0)), Standing::Open);
    let none = json!({"format":"opaque"});
    let seen = measured(&red).compare("npm test", "rules", Some(0), &none);
    assert_eq!(seen.standing, Standing::Open);
    // Fewer tests are worth a note, not a doubt.
    let green = compare(&measured(&totals(9, 0, 0)), &totals(7, 0, 0));
    assert_eq!(green.standing, Standing::Plain);
    assert_eq!(green.notes(), ["작업 전보다 테스트가 2개 줄었습니다"]);
}

#[test]
fn tests_that_the_run_deleted_are_named_whatever_somebody_asked_for() {
    let record = measured(&totals(9, 0, 0));
    let compared = |text: &str, path: &str, passed: u64| {
        let run = json!({"text":text,"recordsEdits":true,"testsBefore":record,
            "steps":[{"role":"work","write":true,"editedFiles":[
                {"path":path,"status":"D"},{"path":"src/cart.js","status":"M"}]}]});
        compare(&Before::of(&run).unwrap(), &totals(passed, 0, 0))
    };
    for text in ["할인을 고쳐 줘", "배송비 기능을 지워 줘", "Remove the fee"] {
        let seen = compared(text, "test/fee.test.js", 7);
        assert_eq!(seen.standing, Standing::Open, "{text}");
        assert!(seen.reason().unwrap().ends_with(": test/fee.test.js"));
    }
    for (text, path, passed) in [
        // They are somewhere else now.
        ("할인을 고쳐 줘", "test/fee.test.js", 9),
        ("할인을 고쳐 줘", "src/fee.js", 7),
        ("할인을 고쳐 줘", "test/data/fee.json", 7),
    ] {
        let seen = compared(text, path, passed);
        assert_eq!(seen.standing, Standing::Plain, "{text} {path}");
    }
    // Node.js counts a file without a test as one that passed.
    let before = tap(&["adds", "works"], &[], &[]);
    let none = tap(&["test/cart.test.js"], &[], &[]);
    assert_eq!(standing(&before, &none), Standing::Open);
    assert_eq!(standing(&none, &none), Standing::Plain);
}

// The reporter of the host tells apart what only shares a name.
#[test]
fn tests_with_the_same_name_are_told_apart_by_their_files() {
    let report = |failing: &str, passed: &[&str]| {
        json!({"format":"node-events","passed":passed,"failed":["works"],"skipped":[],
            "cases":{},"names":{"failed":[format!("{failing}.test.mjs: works")]}})
    };
    let before = measured(&report("cart", &["adds", "digest"]));
    assert!(before.located());
    let seen = compare(&before, &report("cart", &["adds", "digest"]));
    assert_eq!(seen.standing, Standing::Excused);
    let seen = compare(&before, &report("api", &["adds", "digest"]));
    assert_eq!(seen.standing, Standing::Plain);
    // Without the files nobody can say which of them failed.
    let plain = tap(&["adds", "works"], &["works"], &[]);
    assert_eq!(compare(&before, &plain).standing, Standing::Open);
    let part = before.compare("node --test api.test.mjs", "rules", Some(1), &plain);
    assert_eq!(part.standing, Standing::Plain);
}

#[test]
fn a_test_file_that_did_not_load_is_no_test_that_disappeared() {
    let before = measured(&tap(&["adds"], &["test/cart.test.mjs"], &[]));
    let repaired = tap(&["adds", "total", "rounds"], &[], &[]);
    assert_eq!(compare(&before, &repaired).standing, Standing::Plain);
    assert_eq!(
        compare(&before, &tap(&["adds"], &[], &[])).standing,
        Standing::Open
    );
}

#[test]
fn what_the_user_asks_for_is_not_excused() {
    let red = tap(&["adds"], &["rounds the total", "old"], &["later"]);
    let run = |text: &str| json!({"text":text,"testsBefore":measured(&red)});
    let seen = |text: &str| compare(&Before::of(&run(text)).unwrap(), &red);
    assert_eq!(seen("할인 계산을 고쳐 줘").standing, Standing::Excused);
    let asked = seen("rounds the total이 이상해. 고쳐 줘");
    assert_eq!(asked.standing, Standing::Plain);
    assert_eq!(
        asked.reason().unwrap(),
        "아직 실패하는 테스트: rounds the total"
    );
    assert_eq!(seen("실패하는 테스트를 고쳐 줘").standing, Standing::Plain);
    assert_eq!(seen("건너뛴 테스트를 다시 켜 줘").standing, Standing::Open);
    // Said while the run was already working.
    let mut late = run("할인 계산을 고쳐 줘");
    late["steps"] = json!([{"steering":["깨진 테스트도 고쳐 줘"]}]);
    let seen = compare(&Before::of(&late).unwrap(), &red);
    assert_eq!(seen.standing, Standing::Plain);
    // Taking such a test away does not repair it.
    let asked = Before::of(&run("실패하는 테스트를 고쳐 줘")).unwrap();
    let gone = compare(&asked, &tap(&["adds", "old"], &[], &["later"]));
    assert_eq!(gone.standing, Standing::Open);
    assert!(gone.reason().unwrap().ends_with(": rounds the total"));
}

fn room(batch: &str) -> Value {
    json!({"nativeRun":{"id":batch,"batch":batch,"text":"할인 계산을 고쳐 줘"},"history":[]})
}

// The first edit of a run, with what the host measured before it, if it could.
fn first_edit(room: &mut Value, report: Option<&Value>) {
    declared::declare(room, declared::Declared::default());
    if let Some(report) = report {
        begin(room, measured(report));
    }
}

fn starts_after(room: &mut Value, state: &str, text: &str) {
    let last = room["nativeRun"]["batch"].clone();
    let batch = format!("after {}", last.as_str().unwrap());
    room["history"] = json!([{"id":last,"lineageId":last,"outcome":{"state":state},
        "changes":{"files":[{"path":"cart.js"}]}}]);
    room["nativeRun"] = json!({"id":batch,"batch":batch,"text":text});
}

// The room begins another run after the last one ended like this.
fn next(room: &mut Value, state: &str, text: &str, report: &Value) -> Compared {
    starts_after(room, state, text);
    first_edit(room, Some(report));
    compare(&Before::of(&room["nativeRun"]).unwrap(), report)
}

#[test]
fn a_failure_of_a_run_that_nobody_confirmed_stays_its_failure() {
    let broken = tap(&["adds"], &["old", "works"], &[]);
    let green = tap(&["adds", "old", "works"], &[], &[]);
    let first = tap(&["adds", "works"], &["old"], &[]);
    // The first run broke a test and stopped there.
    let states = ["needs_fix", "stopped", "unverified", "failed", "done"];
    for (state, measured) in states
        .iter()
        .flat_map(|state| [(state, true), (state, false)])
    {
        let mut room = room("first");
        first_edit(&mut room, Some(&first).filter(|_| measured));
        let due = match measured {
            true => "아직 실패하는 테스트: works",
            // Nobody can say which of them is an old one.
            false => "아직 실패하는 테스트: old, works",
        };
        // Other unproven runs in between change nothing, measured or not.
        for between in [true, false, true] {
            if !between {
                starts_after(&mut room, state, "배송비를 바꿔 줘");
                first_edit(&mut room, None);
            }
            let seen = next(&mut room, state, "배송비를 바꿔 줘", &broken);
            assert_eq!(seen.standing, Standing::Plain, "{state} {measured}");
            assert_eq!(seen.reason().unwrap(), due, "{state} {measured}");
        }
        // Everything passes now, but nobody has proven the run yet.
        assert_eq!(next(&mut room, state, "", &green).standing, Standing::Plain);
        let seen = next(&mut room, state, "", &broken);
        assert_eq!(seen.reason().unwrap(), due, "{state} {measured}");
        // A proof or the user closes that.
        let mut proven = room.clone();
        proven["checksBefore"]["proven"] = json!(true);
        proven["checksBefore"]["declared"]["open"] = json!(false);
        for (mut room, state) in [(room, "accepted"), (proven, "done")] {
            let seen = next(&mut room, state, "배송비를 바꿔 줘", &broken);
            assert_eq!(seen.standing, Standing::Excused, "{state} {measured}");
        }
    }
}

#[test]
fn a_run_without_a_change_or_a_result_of_the_check_closes_nothing() {
    let (green, broken) = (tap(&["works"], &[], &[]), tap(&[], &["works"], &[]));
    for (open, files, proven, excused) in [
        // It has changed nothing.
        (false, json!([]), false, true),
        (true, json!([]), false, false),
        // Proven, but not by the check of the project.
        (true, json!([{"path":"cart.js"}]), true, false),
        (false, json!([{"path":"cart.js"}]), true, true),
    ] {
        let mut room = room("first");
        first_edit(&mut room, Some(&green));
        room["checksBefore"]["declared"]["open"] = json!(open);
        room["checksBefore"]["proven"] = json!(proven);
        starts_after(&mut room, "done", "배송비를 바꿔 줘");
        room["history"][0]["changes"]["files"] = files;
        first_edit(&mut room, Some(&broken));
        let seen = compare(&Before::of(&room["nativeRun"]).unwrap(), &broken);
        assert_eq!(seen.still_failing.is_empty(), excused, "{open} {proven}");
    }
}

#[test]
fn an_unfinished_request_is_only_due_if_the_user_goes_on_with_it() {
    let red = tap(&["adds"], &["rounds the total", "old"], &[]);
    let mut room = room("first");
    room["nativeRun"]["text"] = json!("rounds the total 실패를 고쳐 줘");
    first_edit(&mut room, Some(&red));
    let mut other = room.clone();
    let seen = next(&mut room, "needs_fix", "이어서 해 줘", &red);
    assert_eq!(
        seen.reason().unwrap(),
        "아직 실패하는 테스트: rounds the total"
    );
    let seen = next(&mut other, "needs_fix", "배송비를 바꿔 줘", &red);
    assert_eq!(seen.standing, Standing::Excused);
}

#[test]
fn every_test_from_before_has_to_pass_by_its_name() {
    let was = tap(&["adds", "adds", "rounds"], &[], &[]);
    let named = |was: &Value, is: &Value| compare(&measured(was), is).named;
    assert!(named(&was, &was));
    assert!(named(
        &was,
        &tap(&["rounds", "adds", "new", "adds"], &[], &[])
    ));
    for is in [
        tap(&["adds", "rounds", "new"], &[], &[]),
        tap(&["adds", "adds"], &["rounds"], &[]),
        tap(&["adds", "adds"], &[], &["rounds"]),
        totals(3, 0, 0),
    ] {
        assert!(!named(&was, &is), "{is}");
    }
    // A test that did not pass before has to pass, too.
    let red = tap(&["adds"], &["old"], &["later"]);
    assert!(!named(&red, &red));
    assert!(named(&red, &tap(&["adds", "old", "later"], &[], &[])));
    // Without names nobody can say that, and no test is no proof either.
    assert!(!named(&totals(3, 0, 0), &totals(3, 0, 0)));
    assert!(!named(&tap(&[], &[], &[]), &was));
    assert!(!named(&tap(&["test/cart.test.js"], &[], &[]), &was));
    // Some reports only have the names beside their numbers.
    let every = |names: &[&str]| {
        json!({"format":"summary","counts":{"passed":names.len(),"skipped":0,"failed":0},
            "every":{"passed":names,"skipped":[],"failed":[]}})
    };
    assert!(named(&every(&["a", "b"]), &every(&["b", "a"])));
    assert!(!named(&every(&["a", "b"]), &every(&["a", "a"])));
    // The line of an example in a comment moves with every edit.
    let docs = |line: u64| tap(&[&format!("src/lib.rs - add (line {line})")], &[], &[]);
    assert!(named(&docs(3), &docs(9)));
    let many: Vec<_> = (0..=TESTS).map(|i| i.to_string()).collect();
    let many = tap(
        &many.iter().map(String::as_str).collect::<Vec<_>>(),
        &[],
        &[],
    );
    assert!(!named(&many, &many));
}

#[test]
fn a_result_is_known_for_the_same_files_in_the_same_place() {
    let mut room = room("first");
    let before = measured(&tap(&["adds"], &["old"], &[]));
    let known = |room: &Value, revision: &str| match recall(room, "npm test", revision, 60_000) {
        Recalled::Known(result) => Some(*result == before),
        Recalled::Slow => Some(false),
        Recalled::Nothing => None,
    };
    assert_eq!(known(&room, "a"), None);
    remember(&mut room, "npm test", "a", 900, Some(before.clone()));
    assert_eq!(known(&room, "a"), Some(true));
    assert_eq!(known(&room, "b"), None);
    let mut copy = room.clone();
    copy["nativeRun"]["isolated"] = json!(true);
    assert_eq!(known(&copy, "a"), None);
    // A check that did not end in time would not end the next time either.
    remember(&mut room, "npm test", "b", 60_000, None);
    assert_eq!(known(&room, "c"), Some(false));
    room["checkResults"][0]["at"] = json!(0);
    assert_eq!(known(&room, "c"), None);
    for i in 0..9 {
        remember(&mut room, &format!("make {i}"), "a", 1, None);
    }
    assert_eq!(rows(&room["checkResults"]).len(), 4);
}
