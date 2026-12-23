//! A test that was left out or that failed never gets lost while its report is
//! read. Output of Node, Go, Bun and unittest is real, with other names.
use super::*;

fn sorted(report: Option<Value>, key: &str) -> Vec<String> {
    let report = report.unwrap_or_default();
    let mut names: Vec<_> = report[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} in {report}"))
        .iter()
        .map(|name| name.as_str().unwrap().to_owned())
        .collect();
    names.sort_unstable();
    names
}

fn lines(raw: &str) -> String {
    let lines: Vec<_> = raw.lines().map(|line| format!("{line}\n")).collect();
    lines.concat()
}

const GO: &str = "# shop/broken [shop/broken.test]
broken/b_test.go:5:28: undefined: undefined
=== RUN   TestTable
=== RUN   TestTable/good_case
=== RUN   TestTable/bad/case_(x)
    api_test.go:7: bad
--- FAIL: TestTable (0.00s)
    --- PASS: TestTable/good_case (0.00s)
    --- FAIL: TestTable/bad/case_(x) (0.00s)
FAIL
FAIL\tshop/api\t0.745s
FAIL\tshop/broken [build failed]
=== RUN   TestParent
=== RUN   TestParent/adds
=== RUN   TestParent/later
    cart_test.go:10: no server
=== RUN   TestParent/deep
=== RUN   TestParent/deep/er
    cart_test.go:11: deeper
--- PASS: TestParent (0.00s)
    --- PASS: TestParent/adds (0.00s)
    --- SKIP: TestParent/later (0.00s)
    --- PASS: TestParent/deep (0.00s)
        --- SKIP: TestParent/deep/er (0.00s)
=== RUN   TestPrints
no newline--- PASS: TestPrints (0.00s)
=== RUN   TestPrintsReport
--- PASS: TestFake (0.00s)
    --- PASS: TestPrintsReport/fake (0.00s)
--- PASS: TestPrintsReport (0.00s)
=== RUN   TestParallel
=== RUN   TestParallel/a
=== PAUSE TestParallel/a
=== RUN   TestParallel/b
=== PAUSE TestParallel/b
=== CONT  TestParallel/a
in a
=== CONT  TestParallel/b
in b
--- PASS: TestParallel (0.00s)
    --- PASS: TestParallel/a (0.00s)
    --- PASS: TestParallel/b (0.00s)
=== RUN   ExampleAdd
--- PASS: ExampleAdd (0.00s)
PASS
ok  \tshop/cart\t(cached)
";

#[test]
fn go_shows_the_tests_inside_of_tests() {
    let report = parse(GO);
    assert_eq!(
        sorted(report.clone(), "skipped"),
        [
            "shop/cart::TestParent/deep/er",
            "shop/cart::TestParent/later"
        ]
    );
    // A test only fails with the one inside of it, which says it all.
    assert_eq!(
        sorted(report.clone(), "failed"),
        ["shop/api::TestTable/bad/case_(x)", "shop/broken"]
    );
    assert_eq!(sorted(report, "passed").len(), 10);
}

#[test]
fn go_says_the_same_in_both_of_its_formats() {
    let run = |test: &str| format!(r#"{{"Action":"run","Package":"shop/api","Test":"{test}"}}"#);
    let end = |action: &str, test: &str| {
        format!(r#"{{"Action":"{action}","Package":"shop/api","Test":"{test}","Elapsed":0}}"#)
    };
    let events = [
        r#"{"ImportPath":"shop/broken [shop/broken.test]","Action":"build-output","Output":"broken/b_test.go:5:28: undefined\n"}"#.to_owned(),
        r#"{"ImportPath":"shop/broken [shop/broken.test]","Action":"build-fail"}"#.to_owned(),
        r#"{"Action":"start","Package":"shop/api"}"#.to_owned(),
        r#"{"Action":"start","Package":"shop/broken"}"#.to_owned(),
        r#"{"Action":"output","Package":"shop/broken","Output":"FAIL\tshop/broken [build failed]\n"}"#.to_owned(),
        r#"{"Action":"fail","Package":"shop/broken","Elapsed":0,"FailedBuild":"shop/broken [shop/broken.test]"}"#.to_owned(),
        run("TestTable"),
        run("TestTable/later"),
        r#"{"Action":"output","Package":"shop/api","Test":"TestTable/later","Output":"--- FAIL: TestFake (0.00s)\n"}"#.to_owned(),
        end("skip", "TestTable/later"),
        run("TestTable/bad"),
        end("fail", "TestTable/bad"),
        end("fail", "TestTable"),
        r#"{"Action":"output","Package":"shop/api","Output":"FAIL\tshop/api\t0.588s\n"}"#.to_owned(),
        r#"{"Action":"fail","Package":"shop/api","Elapsed":0.591}"#.to_owned(),
    ]
    .join("\n");
    let text = "# shop/broken [shop/broken.test]
broken/b_test.go:5:28: undefined
=== RUN   TestTable
=== RUN   TestTable/later
=== RUN   TestTable/bad
--- FAIL: TestTable (0.00s)
    --- SKIP: TestTable/later (0.00s)
    --- FAIL: TestTable/bad (0.00s)
FAIL
FAIL\tshop/api\t0.588s
FAIL\tshop/broken [build failed]
FAIL
";
    let banner = "\n> shop@1.0.0 test\n> go test -json ./...\n\n";
    let (events, text) = (parse(&format!("{banner}{events}")), parse(text));
    for key in ["passed", "skipped", "failed"] {
        assert_eq!(sorted(events.clone(), key), sorted(text.clone(), key));
    }
    assert_eq!(sorted(text, "skipped"), ["shop/api::TestTable/later"]);
    let empty = r#"{"Action":"start","Package":"p"}
{"Action":"output","Package":"p","Output":"testing: warning: no tests to run\n"}
{"Action":"pass","Package":"p","Elapsed":0.2}"#;
    assert_eq!(parse(empty), None);
}

#[test]
fn every_test_of_go_has_one_result_of_its_own() {
    let passed = "=== RUN   TestA\n--- PASS: TestA (0.00s)\nPASS\nok  \tp\t0.2s\n";
    assert_eq!(parse(passed).unwrap()["passed"], json!(["p::TestA"]));
    for unclear in [
        // Printed by the test: a second result, one of a test that never
        // started, and none at all.
        passed.replace("---", "--- SKIP: TestA (0.00s)\n---"),
        passed.replace("---", "--- SKIP: TestB (0.00s)\n---"),
        passed.replace("---", "--- FAIL: TestB (0.00s)\n---"),
        passed.replace("---", "=== RUN   TestB\n---"),
        passed.replace("ok  \tp\t0.2s", ""),
        passed.replace("PASS: TestA", "FAIL: TestA"),
    ] {
        assert_eq!(parse(&unclear), None, "{unclear}");
    }
    // The program ended before the tests did.
    let panicked = "=== RUN   TestA
--- PASS: TestA (0.00s)
=== RUN   TestB
=== RUN   TestC
--- FAIL: TestC (0.00s)
panic: boom [recovered, repanicked]
FAIL\tp\t1.078s
FAIL
";
    let report = parse(panicked);
    assert_eq!(sorted(report.clone(), "failed"), ["p::TestB", "p::TestC"]);
    let alone = panicked.replace("--- FAIL: TestC (0.00s)\n", "");
    assert_eq!(sorted(parse(&alone), "failed"), ["p::TestB", "p::TestC"]);
    // No test failed, but the package did.
    let exited = passed.replace("ok  \tp", "FAIL\tp");
    assert_eq!(parse(&exited).unwrap()["failed"], json!(["p"]));
}

#[test]
fn a_silent_package_of_go_can_have_skipped_tests() {
    let silent = "ok  \tshop/cart\t0.2s\n";
    let both = parse(&format!("{silent}{TAP}")).unwrap();
    assert_eq!(both["counts"]["skipped"], 1);
    let none = TAP.replace(" # SKIP missing database", "");
    let none = none
        .replace("pass 1", "pass 2")
        .replace("skipped 1", "skipped 0");
    let both = parse(&format!("{silent}{none}")).unwrap();
    assert_eq!(
        both,
        json!({"format":"summary","counts":{"passed":2,"failed":0}})
    );
}

const GROUPS: &str = "TAP version 13
# Subtest: passed parent
    # Subtest: inner
    ok 1 - inner
      ---
      type: 'test'
      ...
    # Subtest: inner skipped
    ok 2 - inner skipped # SKIP no server
      ---
      type: 'test'
      ...
    1..2
ok 1 - passed parent
  ---
  type: 'test'
  ...
# Subtest: skipped group
ok 2 - skipped group # SKIP
  ---
  type: 'suite'
  ...
# Subtest: group
    # Subtest: works
    ok 1 - works
      ---
      type: 'test'
      ...
    # Subtest: inner group
    ok 2 - inner group # SKIP
      ---
      type: 'suite'
      ...
    1..2
ok 3 - group
  ---
  type: 'suite'
  ...
# Subtest: group to do
    # Subtest: a
    ok 1 - a
      ---
      type: 'test'
      ...
    1..1
ok 4 - group to do # TODO
  ---
  type: 'suite'
  ...
1..4
# tests 5
# suites 4
# pass 4
# fail 0
# cancelled 0
# skipped 1
# todo 0
# duration_ms 51.2
";

#[test]
fn groups_of_node_that_are_left_out_are_in_no_counter() {
    let skipped = [
        "group > inner group",
        "group to do",
        "passed parent > inner skipped",
        "skipped group",
    ];
    // Version 24, then 22, which marks the tests of the group as well.
    assert_eq!(sorted(parse(GROUPS), "skipped"), skipped);
    let older = GROUPS
        .replace("ok 1 - a\n", "ok 1 - a # TODO\n")
        .replace("# pass 4", "# pass 3")
        .replace("# todo 0", "# todo 1");
    assert_eq!(sorted(parse(&older), "skipped").len(), 5);
    // Their number stays when the tree cannot be read.
    let torn = GROUPS.replace("1..4\n", "1..5\n");
    assert_eq!(parse(&torn), Some(totals(4, 4, 0)));

    let spec = "▶ passed parent
  ✔ inner (1.107167ms)
  ﹣ inner skipped (0.111208ms) # no server
✔ passed parent (1.863084ms)
﹣ skipped group (0.067667ms) # SKIP
▶ group
  ✔ works (0.104334ms)
  ﹣ inner group (0.054583ms) # SKIP
✔ group (0.37725ms)
▶ group to do
  ✔ a (0.055541ms)
✔ group to do (0.10175ms) # TODO
ℹ tests 5
ℹ suites 4
ℹ pass 4
ℹ fail 0
ℹ cancelled 0
ℹ skipped 1
ℹ todo 0
";
    let report = parse(spec).unwrap();
    assert_eq!(report["counts"], totals(4, 4, 0)["counts"]);
    assert_eq!(sorted(Some(report["names"].clone()), "skipped"), skipped);
    // A test printed something in front of the entry.
    for (entry, glued) in [
        ("﹣ skipped group", "no newline﹣ skipped group"),
        ("▶ group\n", "no newline▶ group\n"),
        ("  ﹣ inner group", "no newline  ﹣ inner group"),
        ("✔ group (", "no newline✔ group ("),
    ] {
        assert_eq!(parse(&spec.replace(entry, glued)), parse(spec), "{glued}");
    }
    // More entries than there are groups have another origin.
    let printed = spec.replace("▶ group\n", "﹣ printed (1ms) # SKIP\n▶ group\n");
    let printed = printed.replace("ℹ suites 4", "ℹ suites 3");
    assert_eq!(parse(&printed), Some(totals(4, 5, 0)));
}

#[test]
fn what_the_tree_of_node_shows_is_never_better_than_its_totals() {
    // A hook of a group fails after all of its tests passed.
    let hook = "▶ group\n  ✔ works (0.1ms)\n✖ group (0.37ms)\nℹ tests 1\nℹ suites 1\nℹ pass 1\nℹ fail 0\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\n";
    let failed = json!({"failed":["group"]});
    assert_eq!(parse(hook), Some(with_names(totals(1, 0, 1), failed)));
}

#[test]
fn a_report_that_a_test_of_node_prints_is_none_of_its_own() {
    // As TAP the output of tests is marked.
    let marked = "TAP version 13
# TAP version 13
# ok 1 - fake
#     not ok 2 - fake nested
# 1..2
# \\# tests 9
# \\# skipped 0
# no newline
# Subtest: prints a report
ok 1 - prints a report
  ---
  type: 'test'
  ...
# Subtest: left out
ok 2 - left out # SKIP
  ---
  type: 'test'
  ...
1..2
# tests 2
# suites 0
# pass 1
# fail 0
# cancelled 0
# skipped 1
# todo 0
";
    assert_eq!(
        parse(marked),
        Some(json!({"format":"tap","passed":["prints a report"],
            "skipped":["left out"],"failed":[]}))
    );
    // In the tree nothing tells it from a report of another program.
    let raw = "TAP version 13
ok 1 - fake
    not ok 2 - fake nested
1..2
# tests 9
# skipped 0
no newline✔ prints a report (0.741583ms)
﹣ left out (0.037625ms) # SKIP
ℹ tests 2
ℹ suites 0
ℹ pass 1
ℹ fail 0
ℹ cancelled 0
ℹ skipped 1
ℹ todo 0
";
    assert_eq!(parse(raw), None);
}

#[test]
fn a_report_inside_of_a_report_counts() {
    let nested = "TAP version 14
# Subtest: test/cart.test.js
    # Subtest: adds
        ok 1 - should be equal
        ok 2 - rounds # SKIP no rates
        1..2
    ok 1 - adds # time=3.1ms

    # Subtest: removes
        not ok 1 - should be equal
          ---
          found: 1
          diff: |
            ok 2 - no point
          ...
        1..1
    not ok 2 - removes # time=1.2ms

    1..2
    # time=12.3ms
not ok 1 - test/cart.test.js # time=500.1ms

ok 2 - test/api.test.js # TODO
1..2
# time=600.4ms
";
    assert_eq!(
        parse(nested),
        Some(json!({"format":"tap",
            "passed":["test/cart.test.js > adds > should be equal"],
            "skipped":["test/cart.test.js > adds > rounds","test/api.test.js"],
            "failed":["test/cart.test.js > removes > should be equal"]}))
    );
    // Perl announces a subtest inside of it.
    let inside = "    # Subtest: first
    ok 1 - works
    1..1
ok 1 - first
    # Subtest: second
    1..0 # SKIP no server
ok 2 # skip no server
1..2
";
    assert_eq!(parse(inside), Some(totals(1, 1, 0)));
    // A failure inside counts, whatever the test around it says.
    let hidden = inside.replace("    ok 1 - works", "    not ok 1 - works");
    let failed = json!({"failed":["first > works"]});
    assert_eq!(parse(&hidden), Some(with_names(totals(0, 1, 1), failed)));
    for unclear in [
        inside.replace("    1..1\n", ""),
        inside.replace("    1..1\n", "    1..2\n"),
        inside.replace("    1..1\n", "    Bail out!\n    1..1\n"),
        inside.replace("ok 1 - first\n", ""),
        inside.replace("    ok 1 - works", "  ok 1 - works"),
        inside.replace("    ok 1 - works", "        ok 1 - works"),
        nested.replace(
            "    # Subtest: adds\n",
            "    # Subtest: adds\n    ok 1 - adds\n",
        ),
        nested.replace("          ...\n", ""),
    ] {
        assert_eq!(parse(&unclear), None, "{unclear}");
    }
}

#[test]
fn a_test_without_a_point_of_its_own_counts() {
    let tape = "TAP version 13
# adds
ok 1 should be equal
# SKIP removes
# TODO rounds
not ok 2 should be equal # TODO
  ---
    operator: equal
  ...

1..2
# tests 2
# pass  2
# todo  1

# ok
";
    // Two of the assertions have the same text.
    assert_eq!(parse(tape), Some(totals(1, 3, 0)));
    let nothing = "1..0 # SKIP no server\n";
    assert_eq!(parse(nothing), Some(totals(0, 1, 0)));
    // The word can stand directly behind the number.
    for flag in ["# SKIP later", "# skip", "# Skipped: later", "# todo later"] {
        let bats = format!("1..2\nok 1 adds\nok 2 {flag}\n");
        assert_eq!(parse(&bats), Some(totals(1, 1, 0)), "{flag}");
    }
    let number = "1..2\nok 1 adds\nok 2 closes issue #12\n";
    assert_eq!(
        parse(number).unwrap()["passed"],
        json!(["adds", "closes issue #12"])
    );
}

#[test]
fn a_text_that_looks_like_a_point_leaves_the_report_open() {
    let report = "1..3\nok 1 adds\nok 2 removes # skip\nok 3 rounds\n";
    let expected =
        json!({"format":"tap","passed":["adds","rounds"],"skipped":["removes"],"failed":[]});
    assert_eq!(parse(report), Some(expected.clone()));
    // A message of another step of the script.
    for around in ["ok build finished\n", "ok\n", "built in 3ms\n"] {
        assert_eq!(parse(&format!("{around}{report}")), Some(expected.clone()));
        assert_eq!(parse(&format!("{report}{around}")), Some(expected.clone()));
    }
    for printed in [
        "ok 2 removes",
        "ok 9 fake",
        "not ok fake",
        "ok fake # SKIP",
        "1..1",
        "    ok 1 fake",
        "    1..1",
        "Bail out! no server",
        "# fail 1",
        "# tests 4",
        "# skip 2",
        "# Subtest: fake",
        // It would hide the point behind it.
        "  ---",
    ] {
        let mixed = report.replace("ok 2 ", &format!("{printed}\nok 2 "));
        assert_eq!(parse(&mixed), None, "{printed}");
    }
    let hidden = report.replace("ok 2", "  ---\nok 2") + "  ...\n";
    assert_eq!(parse(&hidden), None);
}

#[test]
fn every_report_of_a_flat_producer_counts() {
    let first = "1..2\nok 1 adds\nok 2 removes # skip\n";
    let second = "ok 1 - rounds\nnot ok 2 - divides\n1..2\n";
    for both in [
        format!("{first}{second}"),
        format!("{second}{first}"),
        format!("{first}\n> next\n{second}"),
    ] {
        let report = parse(&both);
        assert_eq!(sorted(report.clone(), "passed"), ["adds", "rounds"]);
        assert_eq!(sorted(report.clone(), "skipped"), ["removes"]);
        assert_eq!(sorted(report, "failed"), ["divides"]);
    }
    let go = "ok  \tshop/cart\t0.2s\n--- FAIL: TestOld (0.00s)\nFAIL\nFAIL\tshop/api\t0.3s\n";
    let mixed = parse(&format!("{first}{go}")).unwrap();
    assert_eq!(mixed["counts"], totals(1, 1, 1)["counts"]);
    assert_eq!(
        parse(&format!("{first}{}", second.replace("1..2", ""))),
        None
    );
}

#[test]
fn bun_names_every_test_that_did_not_pass() {
    let raw = lines(
        "bun test v1.3.5 (1e86cebd)

b.test.js:
(pass) one [0.35ms]

a.test.js:
(pass) adds [1.77ms]
(skip) left out
(todo) to do
(skip) group > x
1 | test('bad', () => { expect(1).toBe(2); });
                                  ^
error: expect(received).toBe(expected)

Expected: 2
Received: 1

      at <anonymous> (/shop/a.test.js:6:57)
(fail) inner > bad [5.12ms]
3 pass
 9 pass
(pass) inner > prints [0.94ms]

 3 pass
 2 skip
 1 todo
 1 fail
 2 expect() calls
Ran 7 tests across 2 files. [200.00ms]",
    );
    let names = json!({"failed":["a.test.js: inner > bad"],
        "skipped":["a.test.js: left out","a.test.js: to do","a.test.js: group > x"]});
    assert_eq!(parse(&raw), Some(with_names(totals(3, 3, 1), names)));
    // A file that does not load has no name, and a snapshot is no test.
    let broken = "a.test.js:

# Unhandled error between tests
-------------------------------
error: Cannot find module './missing.js'
-------------------------------


 1 pass
 1 fail
 1 error
Ran 2 tests across 2 files. [153.00ms]
";
    assert_eq!(parse(broken), Some(totals(1, 0, 1)));
    let snapshot = "(pass) one [6.49ms]\n\n 1 pass\n 0 fail\nsnapshots: +1 added\n 1 expect() calls\nRan 1 test across 1 file. [57.00ms]\n";
    assert_eq!(parse(snapshot), Some(totals(1, 0, 0)));
    assert_eq!(parse(&raw.replace("Ran 7", "Ran 8")), None);
}

#[test]
fn unittest_can_skip_more_than_it_ran() {
    // Three parts of one test, a class and a class whose setup skipped it.
    let raw = "x.sss
----------------------------------------------------------------------
Ran 4 tests in 0.000s

OK (skipped=3, expected failures=1)
";
    assert_eq!(parse(raw), Some(totals(1, 4, 0)));
    let verbose = "test_expected (test_a.A.test_expected) ... expected failure
test_ok (test_a.A.test_ok) ... ok
test_sub (test_a.A.test_sub) ...
  test_sub (test_a.A.test_sub) (i=1) ... skipped 'one'
test_b (test_a.B.test_b) ... skipped 'whole'
setUpClass (test_a.C) ... skipped 'no server'

----------------------------------------------------------------------
Ran 4 tests in 0.000s

OK (skipped=3, expected failures=1)
";
    assert_eq!(parse(verbose), Some(totals(1, 4, 0)));
    let nothing = "s\n---\nRan 0 tests in 0.000s\n\nNO TESTS RAN (skipped=1)\n";
    assert_eq!(parse(nothing), Some(totals(0, 1, 0)));
}

#[test]
fn the_words_of_a_total_are_all_known_or_it_proves_nothing() {
    for (line, expected) in [
        // A part of a test that failed or was left out.
        (
            "== 1 failed, 2 passed, 1 subtests failed, 3 subtests passed in 0.10s ==",
            Some(totals(2, 0, 2)),
        ),
        (
            "2 passed, 1 subtests skipped in 0.10s",
            Some(totals(2, 1, 0)),
        ),
        // A test that is known to fail proves nothing.
        (
            "      Tests  2 passed | 1 expected fail (3)",
            Some(totals(2, 1, 0)),
        ),
        ("3 passed, 1 surprised in 0.10s", None),
        ("Tests:       1 surprised, 3 passed, 4 total", None),
        ("      Tests  3 passed | 1 surprised (4)", None),
    ] {
        assert_eq!(parse(line), expected, "{line}");
        let report = summarize_test_run("npm test", line.as_bytes(), b"", false);
        assert_eq!(report, expected.or(Some(incomplete())), "{line}");
    }
    // What Jest shows for a test is indented, its own total is not.
    let printed =
        "  console.log\n    Tests:       1 failed, 1 total\n\nTests:       3 passed, 3 total\n";
    assert_eq!(parse(printed), Some(totals(3, 0, 0)));
    for log in ["3 warnings in 0.2s", "2 modules, 1 asset in 0.35s"] {
        let report = summarize_test_run("npm test", log.as_bytes(), b"", false);
        assert_eq!(report, None, "{log}");
    }
}
