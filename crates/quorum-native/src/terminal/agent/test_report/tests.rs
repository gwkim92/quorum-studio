use super::*;

const TAP: &str = r#"
> app@1.0.0 test
> node --test

TAP version 13
# (node:42) ExperimentalWarning: SQLite is an experimental feature
# ok 1 - merely logged, never a result
# Subtest: reads \#tag
ok 1 - reads \#tag
  ---
  duration_ms: 0.123
  type: 'test'
  ...
# Subtest: 서버 연결
ok 2 - 서버 연결 # SKIP missing database
# cleanup complete
1..2
# tests 2
# suites 0
# pass 1
# fail 0
# cancelled 0
# skipped 1
# todo 0
# duration_ms 3.4
"#;

const RUST: &str = "
running 2 tests
logging an unrelated message about test foo ... ok
test io::read ... ok
test io::write ... ignored, needs a database

test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
";

const NESTED: &str = r"TAP version 13
# Subtest: API \#1
    # Subtest: GET
        # Subtest: status
        ok 1 - status
          ---
          type: 'test'
          ...
        # diagnostic
        ok 2 - retry # SKIP offline
        1..2
    ok 1 - GET
      ---
      type: 'suite'
      ...
    ok 2 - status
    1..2
ok 1 - API \#1
  ---
  type: 'suite'
  ...
ok 2 - status
1..2
# tests 4
# suites 2
# pass 3
# fail 0
# cancelled 0
# skipped 1
# todo 0
# duration_ms 2.3
";

/// The result of one text, or nothing if it has none or a damaged one.
fn read(text: &str) -> Option<Value> {
    let mut report = Report::default();
    report.read(text);
    report.value().filter(|value| *value != incomplete())
}

fn parse(text: &str) -> Option<Value> {
    let mut value = read(text)?;
    if let Some(fields) = value.as_object_mut() {
        fields.shift_remove("every");
    }
    Some(value)
}

fn totals(passed: usize, skipped: usize, failed: usize) -> Value {
    json!({"format":"summary","counts":{"passed":passed,"skipped":skipped,"failed":failed}})
}

fn with_names(mut value: Value, names: Value) -> Value {
    value["names"] = names;
    value
}

#[test]
fn opaque_output_cannot_prove_named_coverage_or_change_an_ordinary_command() {
    for log in [
        "",
        "all 42 tests passed\n0 skipped\nexit code 0",
        "ok build finished\nrunning a second test phase\n# fail safely\n# skipped migrations",
        "test configuration ... loading\n# tests took 8 seconds\n실패 없음",
        "Tests:  human summary",
        "Tests are being evaluated (10)",
    ] {
        assert_eq!(
            summarize_test_run("npm test", log.as_bytes(), b"", false),
            None
        );
        for command in ["npm test", "pnpm run test:unit"] {
            assert_eq!(
                review_report(command, log.as_bytes(), b"", false),
                Some(json!({"format":"opaque"}))
            );
        }
        for command in [
            "cargo test --no-run",
            "node --test",
            "pytest -q",
            "python3 -m pytest",
            "python -m unittest",
            "go test ./...",
            "vitest run",
            "jest --listTests",
            "npx jest --listTests",
            "npx vitest list",
        ] {
            assert_eq!(
                review_report(command, log.as_bytes(), b"", false),
                Some(incomplete()),
                "{command} {log}"
            );
        }
        for command in ["npm run check", "cargo build", "npm run verify:graph"] {
            assert_eq!(review_report(command, log.as_bytes(), b"", false), None);
        }
    }
}

#[test]
fn inventory_requires_an_option_and_intact_data_and_never_masks_test_results() {
    let cmd = "npm test -- --list --filter module";
    let data = "> suite@1 test\n> runner --list\n\n{\"파일\":[\"a.js\",\"b.js\"]}".as_bytes();
    for (command, bytes) in [
        (cmd, data),
        ("npx jest --listTests", br#"["a.test.js"]"#.as_slice()),
    ] {
        assert_eq!(
            review_report(command, bytes, b"", false),
            Some(json!({"format":"inventory"}))
        );
        assert_eq!(review_report(command, bytes, b"", true), Some(incomplete()));
        assert_eq!(
            review_report(command, bytes, b"TAP version 13", false),
            Some(incomplete())
        );
    }
    for bytes in [
        b"".as_slice(),
        b"passed",
        b"{}",
        b"[1]",
        b"[",
        b"[]\0",
        b"[] ERROR",
    ] {
        assert_eq!(review_report(cmd, bytes, b"", false), Some(incomplete()));
    }
    for command in [
        "npm test -- file--list",
        "npm run test:list",
        "npm test -- --list-all",
        "npm run build -- --list",
    ] {
        assert!(!requests_inventory(command));
    }
    let tap = b"TAP version 13\nok 1 - first # SKIP\nnot ok 2 - second\n1..2\n# tests 2\n# pass 0\n# fail 1\n# cancelled 0\n# skipped 1\n# todo 0\n";
    let report = review_report(cmd, tap, b"", false).unwrap();
    assert_eq!(report["skipped"], json!(["first"]));
    assert_eq!(report["failed"], json!(["second"]));
}

#[test]
fn direct_runners_require_real_results_but_accept_normal_default_output() {
    assert_eq!(
        review_report("npx jest --listTests", b"/tmp/test.js\n", b"", false),
        Some(incomplete())
    );
    assert_eq!(
        review_report("pytest", b"collected 2 items\n", b"", false),
        Some(incomplete())
    );
    assert_eq!(
        review_report("pytest -q", b"..\n2 passed in 0.58s", b"", false).unwrap()["counts"]["passed"],
        2
    );
    assert_eq!(
        review_report(
            "go test ./...",
            b"ok\tpkg/a\t0.008s\n?\tpkg/b\t[no test files]",
            b"",
            false
        )
        .unwrap()["format"],
        "opaque"
    );
}

#[test]
fn report_integrity_is_independent_of_command_alias_and_exit_status() {
    for command in ["npm run check", "npm test"] {
        for sample in [TAP, NESTED, RUST] {
            let raw = sample.as_bytes();
            let expected = parse(sample).unwrap();
            assert_eq!(
                review_report(command, raw, b"warning", false),
                Some(expected.clone())
            );
            assert_eq!(review_report(command, b"", raw, false), Some(expected));
            for (stdout, stderr, cut) in [
                (raw, b"".as_slice(), true),
                (raw, b"TAP version 13\nok 1 - unfinished", false),
                (b"running 2 tests\n", raw, false),
            ] {
                assert_eq!(
                    review_report(command, stdout, stderr, cut),
                    Some(incomplete())
                );
            }
        }
        for fragment in [
            "TAP version 13\n1..0\n# tests 0\n# suites 0\n# pass 0\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0",
            "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s",
            "TAP version 13\nok 1 - unfinished",
            "running 1 test\ntest crate::waiting ... ignored",
            "# tests 1\n# pass 1\n# fail 0\n# skipped 0",
        ] {
            assert_eq!(
                summarize_test_run(command, fragment.as_bytes(), b"", false),
                Some(incomplete())
            );
        }
    }
    assert_eq!(
        summarize_test_run("npm test", b"", b"", true),
        Some(incomplete())
    );
    assert_eq!(
        summarize_test_run("npm test", b"\xff", b"", false),
        Some(incomplete())
    );
    assert_eq!(summarize_test_run("npm run build", b"", b"", true), None);
}

#[test]
fn protocol_comments_and_interleaved_logs_cannot_change_named_results() {
    let tap = TAP.replace(
        "# cleanup complete",
        "# skipped cache\n# tests ready\n# fail fast",
    );
    let rust = RUST.replace(
        "logging",
        "test fixture ready\nrunning some test cases\nok ready\nlogging",
    );
    assert_eq!(parse(&tap), parse(TAP));
    assert_eq!(parse(&rust), parse(RUST));
}

#[test]
fn nested_node_output_accepts_outer_diagnostics_but_keeps_protocol_boundaries() {
    let raw = "TAP version 13\n# Subtest: batch\n    ok 1 - first\n# diagnostic message\n    ok 2 - second\n    1..2\nok 1 - batch\n  ---\n  type: 'test'\n  ...\n1..1\n# tests 3\n# pass 3\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n";
    assert_eq!(
        parse(raw).unwrap()["passed"],
        json!(["batch > first", "batch > second", "batch"])
    );
    for marker in [
        "tests 3",
        "pass 3",
        "Subtest: foreign",
        "1..1",
        "TAP version 13",
        "not ok 2 - wrong",
    ] {
        let mixed = parse(&raw.replace("diagnostic message", marker));
        assert!(
            mixed.is_none_or(|report| report == totals(3, 0, 0)),
            "{marker}"
        );
    }
}

#[test]
fn nested_tap_keeps_full_names_and_reconciles_each_plan_and_suite() {
    assert_eq!(
        parse(NESTED).unwrap(),
        json!({
            "format":"tap",
            "passed":["API #1 > GET > status","API #1 > status","status"],
            "skipped":["API #1 > GET > retry"],
            "failed":[]
        })
    );
    for (sample, skipped, failed) in [
        // What a broken tree still shows counts beside the totals.
        (NESTED.replace("ok 1 - GET", "not ok 1 - GET"), 1, 1),
        (NESTED.replace("ok 1 - API", "ok 1 - API # TODO"), 2, 0),
    ] {
        assert_eq!(parse(&sample), Some(totals(3, skipped, failed)), "{sample}");
    }
    for sample in [
        NESTED.replacen("1..2", "1..1", 1),
        NESTED.replacen("1..2", "", 1),
        NESTED.replace("ok 1 - GET", "ok 2 - GET"),
        NESTED.replace("# suites 2", "# suites 1"),
        NESTED.replace("# Subtest: GET", "# Subtest: POST"),
        NESTED.replace("'suite'", "'test'"),
    ] {
        assert_eq!(parse(&sample), Some(totals(3, 1, 0)), "{sample}");
    }
    assert_eq!(parse(&NESTED.replace("# tests 4", "# tests 6")), None);
}

#[test]
fn tests_without_a_name_of_their_own_still_count() {
    // The same name in two files, or in a loop.
    let twice = TAP.replace("서버 연결", r"reads \#tag");
    assert_eq!(parse(&twice), Some(totals(1, 1, 0)));
    // A name that only one test has still identifies it.
    let old = NESTED
        .replace(
            "# Subtest: status\n        ok 1 - status",
            "# Subtest: old\n        not ok 1 - old",
        )
        .replace("ok 1 - GET", "not ok 1 - GET")
        .replace("ok 1 - API", "not ok 1 - API")
        .replace("\n    ok 2 - status", "\n    ok 2 - GET > retry")
        .replace("# pass 3", "# pass 2")
        .replace("# fail 0", "# fail 1");
    let names = json!({"failed":["API #1 > GET > old"]});
    assert_eq!(parse(&old), Some(with_names(totals(2, 1, 1), names)));
    // Two crates of a workspace.
    let crates = RUST.replace("io::write", "io::late");
    let names = json!({"skipped":["io::write","io::late"]});
    let both = parse(&format!("{RUST}{crates}"));
    assert_eq!(both, Some(with_names(totals(2, 2, 0), names)));
    for name in [" reads", "reads\u{200d}", &"x".repeat(1025)] {
        let report = parse(&TAP.replace(r"reads \#tag", name)).unwrap();
        assert_eq!(report["counts"]["passed"], 1, "{name:?}");
    }
    let many = 5000;
    let points: String = (1..=many).map(|n| format!("ok {n} - t{n}\n")).collect();
    let large = format!(
        "TAP version 13\n{points}1..{many}\n# tests {many}\n# pass {many}\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n"
    );
    let report = parse(&large).unwrap();
    assert_eq!(report["passed"].as_array().unwrap().len(), many);
}

// Whoever only asks if a test is still there needs all of them.
#[test]
fn numbers_come_with_every_name_if_each_test_has_one() {
    let twice = TAP.replace("서버 연결", r"reads \#tag");
    let both = json!({"passed":["reads #tag"],"skipped":["reads #tag"],"failed":[]});
    assert_eq!(read(&twice).unwrap()["every"], both);
    assert!(read(TAP).unwrap()["every"].is_null());
    let some = format!("{TAP}\n      Tests  3 passed (3)\n");
    assert!(read(&some).unwrap()["every"].is_null());
}

#[test]
fn every_run_of_a_script_counts_and_its_other_output_does_not() {
    let around = format!("> tsc\nbuilt 3 files\n{TAP}\nok done\n");
    assert_eq!(parse(&around), parse(TAP));
    let second = TAP
        .replace(r"reads \#tag", "writes")
        .replace("서버 연결", "queue");
    assert_eq!(
        parse(&format!("{TAP}\nbundled\n{second}")),
        Some(json!({"format":"tap","passed":["reads #tag","writes"],
            "skipped":["서버 연결","queue"],"failed":[]}))
    );
    assert_eq!(parse(&format!("{TAP}{TAP}")), Some(totals(2, 2, 0)));
    // One half of a run spoils the sum.
    let half = second.split_once("1..2").unwrap().0;
    assert_eq!(parse(&format!("{TAP}{half}")), None);
    assert_eq!(parse(&format!("{half}{TAP}")), None);
    // Tests in two languages, and a test that starts a test program itself.
    let mixed = parse(&format!("{TAP}{RUST}\n      Tests  3 passed (3)\n"));
    let names = json!({"skipped":["서버 연결","io::write"]});
    assert_eq!(mixed, Some(with_names(totals(5, 2, 0), names)));
    let inner = "running 1 test\ntest inner ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 823 filtered out; finished in 0.98s\n";
    let outer = RUST.replace("logging", &format!("{inner}logging"));
    assert_eq!(parse(&outer), Some(totals(2, 1, 0)));
}

#[test]
fn a_test_that_is_left_out_is_named_and_never_counts_as_passed() {
    // Node 22 and 24: a group that is skipped, one test to do, one that fails
    // although it is still to do.
    let raw = "TAP version 13
# Subtest: works
ok 1 - works
  ---
  type: 'test'
  ...
# Subtest: later
ok 2 - later # TODO
  ---
  type: 'test'
  ...
# Subtest: half done
not ok 3 - half done # TODO soon
  ---
  type: 'test'
  failureType: 'testCodeFailure'
  ...
# Subtest: hidden group
ok 4 - hidden group # SKIP
  ---
  type: 'suite'
  ...
1..4
# tests 3
# suites 1
# pass 1
# fail 0
# cancelled 0
# skipped 0
# todo 2
# duration_ms 40.1
";
    assert_eq!(
        parse(raw),
        Some(json!({"format":"tap","passed":["works"],
            "skipped":["later","half done","hidden group"],"failed":[]}))
    );
    let cancelled = TAP
        .replace("ok 1 - reads", "not ok 1 - reads")
        .replace("# pass 1", "# pass 0")
        .replace("# cancelled 0", "# cancelled 1");
    assert_eq!(parse(&cancelled).unwrap()["failed"], json!(["reads #tag"]));
}

#[test]
fn flat_reports_of_other_producers_are_counted_by_their_points() {
    let bats = "1..4\nok 1 adds two numbers\nnot ok 2 divides\n# (in test file math.bats, line 8)\n#   `[ 1 -eq 2 ]' failed\nok 3 needs a server # skip offline\nok 4 last\n";
    assert_eq!(
        parse(bats),
        Some(json!({"format":"tap","passed":["adds two numbers","last"],
            "skipped":["needs a server"],"failed":["divides"]}))
    );
    let tape = "TAP version 13\n# timing\nok 1 should be equal\nok 2 should be equal\n\n1..2\n# tests 2\n# pass  2\n\n# ok\n";
    assert_eq!(parse(tape), Some(totals(2, 0, 0)));
    for broken in [
        bats.replace("1..4", "1..5"),
        bats.replace("ok 4", "ok 5"),
        format!("{bats}Bail out!\n"),
        bats.replace("1..4\n", "") + "# tests 4\n",
    ] {
        assert_eq!(parse(&broken), None, "{broken}");
    }
}

#[test]
fn tap_preserves_exact_names_without_promoting_skips_or_diagnostics() {
    assert_eq!(
        parse(&TAP.replace('\n', "\r\n")).unwrap(),
        json!({"format":"tap","passed":["reads #tag"],"skipped":["서버 연결"],"failed":[]})
    );
    let failed = TAP
        .replace("ok 1 - reads", "not ok 1 - reads")
        .replace("# pass 1", "# pass 0")
        .replace("# fail 0", "# fail 1");
    assert_eq!(parse(&failed).unwrap()["failed"], json!(["reads #tag"]));
}

#[test]
fn totals_stand_when_the_list_of_names_is_broken() {
    for sample in [
        TAP.replace("ok 2 -", "ok 3 -"),
        TAP.replace("ok 2 -", "    ok 2 -"),
        TAP.replace("# SKIP", "# SKIP # TODO"),
        TAP.replace("type: 'test'", "type: 'suite'"),
        TAP.replace("type: 'test'", "failureType: 'testCodeFailure'"),
        TAP.replace("1..2", "1..1"),
        TAP.replace("# suites 0", "# suites 1"),
        TAP.replace("  ...", ""),
    ] {
        assert_eq!(parse(&sample), Some(totals(1, 1, 0)), "{sample}");
    }
}

#[test]
fn tap_rejects_incomplete_or_contradictory_results() {
    for sample in [
        TAP.replace("# cleanup complete", "Bail out!"),
        TAP.replace("# tests 2", "# tests 1"),
        TAP.replace("# pass 1", "# pass 2"),
        TAP.replace("# fail 0", "# fail 1"),
        TAP.replace("# cancelled 0", "# cancelled 1"),
        TAP.replace("# skipped 1", ""),
        TAP.replace("# todo 0", "# todo 1"),
        TAP.replace("# todo 0", "# todo 0\n# todo 0"),
        TAP.split_once("1..2").unwrap().0.to_owned(),
        TAP.split_once("# skipped").unwrap().0.to_owned(),
    ] {
        let mut report = Report::default();
        report.read(&sample);
        assert_eq!(report.value(), Some(incomplete()), "{sample}");
    }
}

#[test]
fn libtest_validates_each_binary_and_its_named_results() {
    let failed = "
running 1 test
test api::write ... FAILED
failures:
api::write
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.12s
";
    assert_eq!(
        parse(&format!("{RUST}{failed}")).unwrap(),
        json!({"format":"libtest","passed":["io::read"],"skipped":["io::write"],"failed":["api::write"]})
    );
    let missing = RUST.replace("test io::read ... ok", "");
    assert_eq!(parse(&missing), Some(totals(1, 1, 0)));
    let more = RUST.replace("logging", "test missing ... FAILED\nlogging");
    assert_eq!(parse(&more), Some(totals(1, 1, 1)));
    for sample in [
        RUST.replace("0 filtered", "-3 filtered"),
        RUST.replace("running 2", "running 3"),
        RUST.replace("1 ignored", "0 ignored"),
        RUST.replace("ok. 1", "FAILED. 1"),
        RUST.split_once("test result:").unwrap().0.to_owned(),
        format!("{RUST}\nrunning 1 test\n"),
    ] {
        let mut report = Report::default();
        report.read(&sample);
        assert_eq!(report.value(), Some(incomplete()), "{sample}");
    }
}

#[test]
fn rust_filters_never_add_unnamed_tests_or_allow_an_empty_run() {
    let filtered = RUST.replace("0 filtered", "317 filtered");
    assert_eq!(
        parse(&filtered).unwrap(),
        json!({"format":"libtest","passed":["io::read"],"skipped":["io::write"],"failed":[]})
    );
    let empty = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 317 filtered out; finished in 0.00s\n";
    assert!(parse(empty).is_none());
    assert_eq!(parse(&format!("{empty}{filtered}")), parse(&filtered));
    assert!(parse(&filtered.replace("1 passed", "318 passed")).is_none());
}

#[test]
fn prose_empty_suites_and_summary_only_output_have_no_named_coverage() {
    for sample in [
        "",
        "everything passed, exit code 0",
        "TAP version 13\n1..0\n# tests 0\n# pass 0\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0",
        "# tests 1\n# pass 1\n# fail 0\n# skipped 0",
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s",
    ] {
        assert!(parse(sample).is_none(), "{sample}");
    }
}

#[test]
fn the_tree_of_the_spec_reporter_names_what_did_not_pass() {
    // Node 22 and 24, both with the same output.
    let raw = "✔ works (0.345ms)
✖ old one (x) (0.307042ms)
﹣ later (0.039458ms) # SKIP
✖ half done (0.25ms) # soon
▶ group
  ✖ inner (0.409541ms)
  ✔ fine (0.045375ms)
✖ group (0.574125ms)
▶ parent
  ✖ child (0.151667ms)
✖ parent (0.430167ms)
ℹ tests 8
ℹ suites 1
ℹ pass 2
ℹ fail 4
ℹ cancelled 0
ℹ skipped 1
ℹ todo 1
ℹ duration_ms 45.313667

✖ failing tests:

test at test/a.test.mjs:2:26
✖ old one (x) (0.307042ms)
  AssertionError [ERR_ASSERTION]: 1 == 2
";
    let names = json!({"skipped":["later","half done"],
        "failed":["old one (x)","group > inner","parent > child"]});
    assert_eq!(parse(raw), Some(with_names(totals(2, 2, 4), names)));
    // The failures that the first run lists are none of the second one.
    let green = "✔ works (0.3ms)\nℹ tests 1\nℹ suites 0\nℹ pass 1\nℹ fail 0\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\n";
    let both = parse(&format!("{raw}{green}")).unwrap();
    assert_eq!(both["counts"], json!({"passed":3,"skipped":2,"failed":4}));
    assert_eq!(both["names"]["failed"].as_array().unwrap().len(), 3);
    // Without the tree, or with one name for two tests, only totals are left.
    let bare = raw.split_once("ℹ tests").unwrap().1;
    assert_eq!(parse(&format!("ℹ tests{bare}")), Some(totals(2, 2, 4)));
    let twice = raw.replace("✔ works", "✔ old one (x)");
    assert_eq!(
        parse(&twice).unwrap()["names"],
        json!({"skipped":["later","half done"]})
    );
    for invalid in [
        raw.replace("tests 8", "tests 9"),
        raw.replace("fail 4", "fail 3"),
        raw.replace("ℹ skipped 1\n", ""),
        raw.replace("cancelled 0", "cancelled 1"),
    ] {
        assert_eq!(parse(&invalid), None);
    }
}

#[test]
fn runners_that_only_count_give_totals_and_name_their_failures() {
    let jest = "FAIL test/a.test.js
  ● Console

    console.log

  ● cart › old

    expect(received).toBe(expected)

FAIL test/b.test.js
  ● Test suite failed to run

    Cannot find module './missing'

Summary of all failing tests
FAIL test/a.test.js
  ● cart › old

Test Suites: 2 failed, 1 passed, 3 total
Tests:       1 failed, 1 skipped, 2 passed, 4 total
";
    let failed = json!({"failed":["test/a.test.js: cart › old",
        "test/b.test.js: Test suite failed to run"]});
    assert_eq!(parse(jest), Some(with_names(totals(2, 1, 2), failed)));
    let vitest = "
 FAIL  test/b.test.js [ test/b.test.js ]
Error: Cannot find module './missing'
 FAIL  test/a.test.js > cart > old
AssertionError: expected 1 to be 2

 Test Files  2 failed | 1 passed (3)
      Tests  1 failed | 2 passed | 1 todo (4)
";
    let failed =
        json!({"failed":["test/a.test.js > cart > old","test/b.test.js [ test/b.test.js ]"]});
    assert_eq!(parse(vitest), Some(with_names(totals(2, 1, 2), failed)));
    let mocha = "
  cart
    ✔ adds
    - later
    1) old

  1 passing (5ms)
  1 pending
  2 failing

  1) cart
       old:

      AssertionError [ERR_ASSERTION]: 1 == 2

  2) cart
       \"before each\" hook for \"new\":
     Error: boom
";
    let failed = json!({"failed":["cart > old","cart > \"before each\" hook for \"new\""]});
    assert_eq!(parse(mocha), Some(with_names(totals(1, 1, 2), failed)));
    let pytest = "
=================================== FAILURES ===================================
=========================== short test summary info ============================
FAILED tests/test_a.py::test_old - assert 1 == 2
FAILED tests/test_a.py::test_values[a-1]
ERROR tests/test_b.py - ModuleNotFoundError: No module named 'x'
========= 2 failed, 3 passed, 1 skipped, 1 xfailed, 1 error in 0.12s =========
";
    let failed = json!({"failed":["tests/test_a.py::test_old","tests/test_a.py::test_values[a-1]",
        "tests/test_b.py (error)"]});
    assert_eq!(parse(pytest), Some(with_names(totals(3, 2, 3), failed)));
    // Real output of Python 3.12.
    let unittest = "Es.FE
======================================================================
ERROR: test_err (tests.test_a.A.test_err)
----------------------------------------------------------------------
RuntimeError: x

======================================================================
ERROR: tests.test_b (unittest.loader._FailedTest.tests.test_b)
----------------------------------------------------------------------
ImportError: Failed to import test module: tests.test_b

======================================================================
FAIL: test_old (tests.test_a.A.test_old)
----------------------------------------------------------------------
AssertionError: 1 != 2

----------------------------------------------------------------------
Ran 5 tests in 0.000s

FAILED (failures=1, errors=2, skipped=1)
";
    let failed = json!({"failed":["test_err (tests.test_a.A.test_err)",
        "tests.test_b (unittest.loader._FailedTest.tests.test_b)",
        "test_old (tests.test_a.A.test_old)"]});
    assert_eq!(parse(unittest), Some(with_names(totals(1, 1, 3), failed)));
    // A list that is shorter than the total names nothing.
    for (report, name) in [
        (jest, "  ● cart › old"),
        (vitest, " FAIL  test/a.test.js > cart > old"),
        (mocha, "  1) cart\n       old:"),
        (pytest, "FAILED tests/test_a.py::test_old - assert 1 == 2"),
        (unittest, "FAIL: test_old (tests.test_a.A.test_old)"),
    ] {
        let report = parse(&report.replace(name, "")).unwrap();
        assert!(report.get("names").is_none(), "{report}");
        assert!(report["counts"]["failed"].as_u64() > Some(1), "{report}");
    }
}

#[test]
fn runner_totals_distinguish_skips_empty_selections_and_normal_build_logs() {
    for (command, output) in [
        (
            "pytest",
            "===== 3 passed, 1 skipped, 2 warnings in 0.07s =====",
        ),
        ("python -m pytest -q", "3 passed, 1 skipped in 0.12s"),
        ("make test", "3 passed, 1 skipped in 65.12s (0:01:05)"),
        ("npx jest", "Tests:       1 skipped, 3 passed, 4 total"),
        ("vitest run", "     Tests  3 passed | 1 skipped (4)"),
        ("npm test", "  3 passing (5ms)\n  1 pending"),
        (
            "python3 -m unittest",
            "...s\n---\nRan 4 tests in 0.002s\n\nOK (skipped=1)\n",
        ),
        (
            "npm test",
            "Tests:  2 passed, 2 total\n> next\nTests:  1 skipped, 1 passed, 2 total",
        ),
    ] {
        let report = summarize_test_run(command, b"", output.as_bytes(), false);
        assert_eq!(report, Some(totals(3, 1, 0)), "{output}");
    }
    for (command, output) in [
        ("pytest", "no tests ran in 0.04s"),
        ("pytest", "1 deselected in 0.03s"),
        ("python3 -m unittest", "Ran 0 tests in 0.000s\n\nOK"),
        ("go test ./...", "?   pkg/path  [no test files]"),
        ("go test -v", "--- SKIP: TestCase (0.00s)\nPASS"),
        (
            "go test -json",
            r#"{"Action":"skip","Package":"p","Test":"TestA"}"#,
        ),
        ("go test -json", r#"{"Action":"pass","Package":"p"}"#),
        ("npm test", "Tests:  0 total"),
        ("npm test", "Tests:  1 skipped, 3 passed, 3 total"),
        ("npm test", "== 3 passed, 1 surprised in 0.10s =="),
    ] {
        let report = summarize_test_run(command, output.as_bytes(), b"", false);
        assert_eq!(report, Some(incomplete()), "{output}");
    }
    for log in [
        "12 modules in 0.35s",
        "Compiled 3 files in 0.5s",
        "  3 passing thoughts",
        "ok let us go",
    ] {
        assert_eq!(parse(log), None, "{log}");
        assert_eq!(
            summarize_test_run("npm test", log.as_bytes(), b"", false),
            None
        );
    }
}

#[test]
fn go_names_failures_and_counts_packages_only_when_it_says_more() {
    // Real output of Go 1.2x with one failing test and one package that does
    // not compile.
    let plain = "# example.com/shop/three [example.com/shop/three.test]
three/a_test.go:3:29: undefined: undefined
--- FAIL: TestOld (0.00s)
    --- FAIL: TestOld/sub (0.00s)
        a_test.go:4: boom
FAIL
FAIL\texample.com/shop/one\t0.343s
FAIL\texample.com/shop/three [build failed]
ok  \texample.com/shop/two\t0.764s
FAIL
";
    assert_eq!(
        parse(plain),
        Some(json!({"format":"packages","counts":{"failed":2},
            "names":{"failed":["example.com/shop/one::TestOld/sub","example.com/shop/three"]}}))
    );
    let passed = "?   \tpkg/a\t[no test files]\nok  \tpkg/b\t(cached)";
    assert_eq!(parse(passed), Some(json!({"format":"packages"})));
    let verbose = "=== RUN   TestOK\n--- PASS: TestOK (0.00s)\n=== RUN   TestLater\n--- SKIP: TestLater (0.00s)\nPASS\nok  \tpkg/b\t0.2s\n";
    assert_eq!(
        parse(verbose),
        Some(json!({"format":"go","passed":["pkg/b::TestOK"],
            "skipped":["pkg/b::TestLater"],"failed":[]}))
    );
}

#[test]
fn go_json_requires_every_test_and_package_to_finish() {
    let stream = r#"{"Action":"start","Package":"a"}
{"Action":"start","Package":"b"}
{"Action":"run","Package":"a","Test":"TestOne"}
{"Action":"run","Package":"b","Test":"TestOne"}
{"Action":"pass","Package":"a","Test":"TestOne"}
{"Action":"pass","Package":"a"}
{"Action":"skip","Package":"b","Test":"TestOne"}
{"Action":"pass","Package":"b"}"#;
    assert_eq!(
        parse(stream),
        Some(json!({"format":"go","passed":["a::TestOne"],"skipped":["b::TestOne"],"failed":[]}))
    );
    assert_eq!(
        parse(&stream.replace("skip", "pass")).unwrap()["passed"],
        json!(["a::TestOne", "b::TestOne"])
    );
    for invalid in [
        stream.rsplit_once('\n').unwrap().0.to_owned(),
        stream.replace("skip", "output"),
        stream.replace("run", "pass"),
        stream.replace("TestOne", ""),
    ] {
        assert_eq!(parse(&invalid), None);
    }
}

mod visible;
