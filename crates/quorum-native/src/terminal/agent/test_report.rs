//! Keep named results, runner totals and opaque commands distinct. Aggregate
//! counts cannot identify which skipped cases ran in a subsequent invocation.
mod node;
mod summary;

pub(super) use node::NodeCoverage;
mod script;

use serde_json::{Value, json};
use std::collections::HashSet;
use std::iter::Peekable;

pub(crate) const TEST_REPORT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct Report {
    seen: HashSet<String>,
    // Names that cannot tell one test from another, for example because two
    // files have a test of the same name. Such tests still count.
    unusable: HashSet<String>,
    suites: usize,
    passed: Vec<String>,
    skipped: Vec<String>,
    failed: Vec<String>,
}

#[derive(Clone, Copy)]
enum Outcome {
    Pass,
    Skip,
    Fail,
}

impl Report {
    fn len(&self) -> usize {
        self.passed.len() + self.skipped.len() + self.failed.len()
    }

    fn record(&mut self, name: String, outcome: Outcome) {
        let plain = super::checked(&name, 1024).is_ok_and(|text| text == name);
        if !plain || !self.seen.insert(name.clone()) {
            self.unusable.insert(name.clone());
        }
        match outcome {
            Outcome::Pass => self.passed.push(name),
            Outcome::Skip => self.skipped.push(name),
            Outcome::Fail => self.failed.push(name),
        }
    }

    /// The names of these tests, if each of them stands for one test only.
    fn identities<'a>(&self, names: &'a [String]) -> Option<&'a [String]> {
        let usable = names.iter().all(|name| !self.unusable.contains(name));
        usable.then_some(names)
    }

    fn named(&self, format: &str) -> Value {
        if self.unusable.is_empty() {
            return json!({
                "format": format, "passed": self.passed,
                "skipped": self.skipped, "failed": self.failed,
            });
        }
        json!({
            "format": "summary",
            "counts": {"passed":self.passed.len(), "skipped":self.skipped.len(),
                "failed":self.failed.len()},
            "names": {"skipped":self.identities(&self.skipped),
                "failed":self.identities(&self.failed)},
        })
    }
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn tap_counter(line: &str) -> bool {
    match line.split_once(' ') {
        Some(("tests" | "suites" | "pass" | "fail" | "cancelled" | "skipped" | "todo", count)) => {
            digits(count)
        }
        Some(("duration_ms", value)) => duration(value).is_some(),
        _ => false,
    }
}

fn tap_marker(line: &str) -> bool {
    line.strip_prefix("TAP version ").is_some_and(digits)
        || line.starts_with("Bail out!")
        || line.starts_with("# Subtest: ")
        || line.strip_prefix("# ").is_some_and(tap_counter)
        || line.strip_prefix("1..").is_some_and(digits)
        || line
            .strip_prefix("ok ")
            .or_else(|| line.strip_prefix("not ok "))
            .and_then(|point| point.split_once(" - "))
            .is_some_and(|(ordinal, _)| digits(ordinal))
}

// A protocol fragment must not fall back to a successful command. Keep plain
// log lines (including "ok" and "running" messages) out of this decision.
fn looks_like_report(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let line = line.trim_start();
        tap_marker(line)
            || line.starts_with("test result: ok. ")
            || line.starts_with("test result: FAILED. ")
            || line
                .strip_prefix("running ")
                .and_then(|header| header.split_once(' '))
                .is_some_and(|(count, unit)| digits(count) && matches!(unit, "test" | "tests"))
            || line
                .strip_prefix("test ")
                .and_then(|point| point.split_once(" ... "))
                .is_some_and(|(_, result)| libtest_outcome(result).is_some())
    })
}

fn incomplete() -> Value {
    json!({"format":"incomplete"})
}

// A configured project command can have its own exit-code contract. Return
// None for opaque output so the caller can distinguish it from a broken report.
pub(crate) fn summarize_test_run(
    command: &str,
    stdout: &[u8],
    stderr: &[u8],
    truncated: bool,
) -> Option<Value> {
    let truncated = truncated || stdout.len().max(stderr.len()) > TEST_REPORT_BYTES;
    if truncated && super::review_test(command) {
        return Some(incomplete());
    }
    let mut report = None;
    for stream in [stdout, stderr] {
        let raw = String::from_utf8_lossy(&stream[..stream.len().min(TEST_REPORT_BYTES)]);
        if raw.contains(['\u{fffd}', '\0']) && super::review_test(command) {
            return Some(incomplete());
        }
        let candidate = if looks_like_report(&raw) {
            Some(parse(&raw).unwrap_or_else(incomplete))
        } else {
            summary::parse(command, &raw)
        };
        if let Some(candidate) = candidate {
            // Separate streams have no shared ordering. Never combine two
            // reports, or let an intact one obscure an incomplete second one.
            if truncated || report.is_some() {
                return Some(incomplete());
            }
            report = Some(candidate);
        }
    }
    // Prefer actual runner evidence if a wrapper ignored the listing flag.
    // An inventory can never satisfy the project gate (zero executed cases).
    if report.is_none() && requests_inventory(command) && super::review_test(command) {
        return Some(if inventory(stdout) {
            json!({"format":"inventory"})
        } else {
            incomplete()
        });
    }
    // Direct test runners have a known report contract. Build-only modes,
    // empty output or custom reporters cannot stand in for a completed run.
    report
        .or_else(|| {
            let mut words = command.split_ascii_whitespace();
            matches!(
                (words.next(), words.next(), words.next()),
                (Some("node"), Some("--test"), _)
                    | (Some("cargo" | "go"), Some("test"), _)
                    | (Some("pytest" | "jest" | "vitest"), _, _)
                    | (
                        Some("python" | "python3"),
                        Some("-m"),
                        Some("pytest" | "unittest")
                    )
                    | (Some("npx"), Some("vitest" | "jest"), _)
            )
            .then(incomplete)
        })
        .filter(|r| r["format"] != "packages")
}

// An inventory request is still subject to the normal test execution policy.
// Only runner options count, never filenames, script names or human output.
pub(crate) fn requests_inventory(command: &str) -> bool {
    let words = command.split_ascii_whitespace().collect::<Vec<_>>();
    super::test_args(&words).is_some_and(|args| {
        args.iter().any(|arg| {
            matches!(
                *arg,
                "--list" | "--listTests" | "--list-tests" | "--collect-only" | "--co"
            )
        }) || matches!(
            words.as_slice(),
            ["vitest", "list", ..] | ["npx", "vitest", "list", ..]
        )
    })
}

// Package managers may prefix stdout with their own launch banner. Require
// a complete machine-readable inventory, not arbitrary log lines or a zero exit.
fn inventory(bytes: &[u8]) -> bool {
    let Ok(mut text) = std::str::from_utf8(bytes) else {
        return false;
    };
    text = text.trim();
    while text.starts_with("> ") {
        let Some((_, rest)) = text.split_once('\n') else {
            return false;
        };
        text = rest.trim_start();
    }
    let items = |v: &Value| {
        v.as_array().is_some_and(|list| {
            list.iter()
                .all(|item| item.as_str().is_some_and(|s| !s.is_empty()))
        })
    };
    serde_json::from_str::<Value>(text).is_ok_and(|v| {
        items(&v)
            || v.as_object()
                .is_some_and(|fields| fields.values().any(items))
    })
}

// An opaque project script can establish its own exit status, never coverage
// of a missing or previously skipped test.
pub(super) fn review_report(
    command: &str,
    stdout: &[u8],
    stderr: &[u8],
    truncated: bool,
) -> Option<Value> {
    summarize_test_run(command, stdout, stderr, truncated)
        .or_else(|| super::review_test(command).then(|| json!({"format":"opaque"})))
}

fn parse(stdout: &str) -> Option<Value> {
    if stdout.len() > TEST_REPORT_BYTES || stdout.contains(['\u{fffd}', '\0']) {
        return None;
    }
    let mut lines = stdout
        .lines()
        .filter(|line| !line.is_empty())
        .skip_while(|line| line.starts_with("> "))
        .peekable();
    let mut report = Report::default();
    let format = if lines.next_if_eq(&"TAP version 13").is_some() {
        tap(lines, &mut report)?;
        "tap"
    } else {
        libtest(lines, &mut report)?;
        "libtest"
    };
    (report.len() > 0).then(|| report.named(format))
}

fn duration(value: &str) -> Option<()> {
    let mut parts = value.split('.');
    (digits(parts.next()?) && parts.next().is_none_or(digits) && parts.next().is_none())
        .then_some(())
}

// Node escapes both '\' and '#' in names. Reject unescaped directives other
// than an explicit SKIP, and compare the optional subtest label before decoding.
fn tap_point(line: &str, ordinal: usize) -> Option<(&str, Outcome)> {
    let (passed, point) = match line.strip_prefix("ok ") {
        Some(point) => (true, point),
        None => (false, line.strip_prefix("not ok ")?),
    };
    let (number, text) = point.split_once(" - ")?;
    if number != ordinal.to_string() {
        return None;
    }
    let (name, outcome) = match text.split_once(" # ") {
        Some((name, flag))
            if passed && (flag == "SKIP" || flag.starts_with("SKIP ")) && !flag.contains(" #") =>
        {
            (name, Outcome::Skip)
        }
        Some(_) => return None,
        None if passed => (text, Outcome::Pass),
        None => (text, Outcome::Fail),
    };
    Some((name, outcome))
}

// Match Node's TestContext.fullName. A suite and its child must not both
// count as passed tests. The same leaf label may occur under distinct suites.
fn tap_name(parent: &str, name: &str) -> Option<String> {
    let mut decoded = if parent.is_empty() {
        String::new()
    } else {
        format!("{parent} > ")
    };
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        decoded.push(match c {
            '\\' => chars.next().filter(|c| matches!(c, '\\' | '#'))?,
            '#' => return None,
            _ => c,
        });
    }
    // Names add up over the levels of a tree.
    Some(decoded.chars().take(4096).collect())
}

fn tap_group<'a>(
    lines: &mut Peekable<impl Iterator<Item = &'a str>>,
    report: &mut Report,
    indent: &str,
    parent: &str,
) -> Option<()> {
    if indent.len() > 64 {
        return None;
    }
    let mut count = 0;
    let mut label = None;
    loop {
        // Node emits process stdout as column-zero TAP comments even
        // between nested tests. Do not consume labels, plans or counters.
        if !indent.is_empty()
            && lines
                .next_if(|line| {
                    line.strip_prefix("# ").is_some_and(|body| {
                        !tap_counter(body) && !body.starts_with("Subtest:") && !tap_marker(body)
                    })
                })
                .is_some()
        {
            continue;
        }
        let line = lines.peek()?.strip_prefix(indent)?;
        if let Some(comment) = line.strip_prefix("# ") {
            lines.next()?;
            if let Some(name) = comment.strip_prefix("Subtest: ") {
                if label.replace(name).is_some() {
                    return None;
                }
            } else if tap_counter(comment) || comment.starts_with("Subtest:") {
                return None;
            }
            continue;
        }
        if line.starts_with("1..") {
            lines.next()?;
            return (label.is_none() && line == format!("1..{count}")).then_some(());
        }
        let nested = line.starts_with("    ");
        let previous_failures = report.failed.len();
        if nested {
            let group = tap_name(parent, label?)?;
            tap_group(lines, report, &format!("{indent}    "), &group)?;
        }
        let point = lines.next()?.strip_prefix(indent)?;
        count += 1;
        let (name, outcome) = tap_point(point, count)?;
        if label.take().is_some_and(|s| s != name) {
            return None;
        }
        let full_name = tap_name(parent, name)?;
        let failed = matches!(outcome, Outcome::Fail);
        let mut kind = None;
        if lines
            .next_if(|s| s.strip_prefix(indent) == Some("  ---"))
            .is_some()
        {
            loop {
                let diagnostic = lines.next()?.strip_prefix(indent)?.strip_prefix("  ")?;
                if diagnostic == "..." {
                    break;
                }
                if tap_marker(diagnostic.trim_start())
                    || !failed && diagnostic.starts_with("failureType:")
                {
                    return None;
                }
                if let Some(value) = diagnostic.strip_prefix("type:") {
                    if kind.replace(value.trim()).is_some() {
                        return None;
                    }
                }
            }
        }
        let child_failed = report.failed.len() > previous_failures;
        if child_failed && !failed || nested && matches!(outcome, Outcome::Skip) {
            return None;
        }
        match kind {
            Some("'suite'") => {
                // A skipped suite hides the names of its skipped cases.
                if matches!(outcome, Outcome::Skip)
                    || failed != child_failed
                    || report.suites >= 4096
                {
                    return None;
                }
                report.suites += 1;
            }
            Some("'test'") => report.record(full_name, outcome),
            None if !nested => report.record(full_name, outcome),
            _ => return None,
        }
    }
}

fn tap<'a>(lines: impl Iterator<Item = &'a str>, report: &mut Report) -> Option<()> {
    let mut lines = lines.peekable();
    tap_group(&mut lines, report, "", "")?;
    if lines.next()? != format!("# tests {}", report.len()) {
        return None;
    }
    if (report.suites != 0 || lines.peek()?.starts_with("# suites"))
        && lines.next()? != format!("# suites {}", report.suites)
    {
        return None;
    }
    for (key, count) in [
        ("pass", report.passed.len()),
        ("fail", report.failed.len()),
        ("cancelled", 0),
        ("skipped", report.skipped.len()),
        ("todo", 0),
    ] {
        if lines.next()? != format!("# {key} {count}") {
            return None;
        }
    }
    if let Some(line) = lines.next() {
        duration(line.strip_prefix("# duration_ms ")?)?;
    }
    lines.next().is_none().then_some(())
}

fn libtest_outcome(result: &str) -> Option<Outcome> {
    match result {
        "ok" => Some(Outcome::Pass),
        "FAILED" => Some(Outcome::Fail),
        "ignored" => Some(Outcome::Skip),
        _ if result.starts_with("ignored, ") => Some(Outcome::Skip),
        _ => None,
    }
}

// Cargo may run more than one test binary. Check each binary independently.
fn libtest<'a>(mut lines: impl Iterator<Item = &'a str>, report: &mut Report) -> Option<()> {
    while let Some(header) = lines.next() {
        let before = (
            report.passed.len(),
            report.failed.len(),
            report.skipped.len(),
        );
        let mut failures = false;
        let summary = loop {
            let line = lines.next()?;
            if let Some(summary) = line.strip_prefix("test result: ") {
                break summary;
            }
            if let Some((name, result)) = line
                .strip_prefix("test ")
                .and_then(|point| point.split_once(" ... "))
            {
                let outcome = libtest_outcome(result)?;
                let name = name.strip_suffix(" - should panic").unwrap_or(name);
                report.record(name.to_owned(), outcome);
            } else if line == "failures:" {
                failures = true;
            } else if looks_like_report(line) {
                return None;
            }
            // --nocapture can interleave unrelated log lines with test points.
        };
        let passed = report.passed.len() - before.0;
        let failed = report.failed.len() - before.1;
        let skipped = report.skipped.len() - before.2;
        let count = passed + failed + skipped;
        let suffix = if count == 1 { "test" } else { "tests" };
        let status = if failed == 0 { "ok" } else { "FAILED" };
        let expected =
            format!("{status}. {passed} passed; {failed} failed; {skipped} ignored; 0 measured; ");
        if header != format!("running {count} {suffix}") || (failures && failed == 0) {
            return None;
        }
        // Filtered-out tests are outside this invocation's selection. They
        // supply no names and cannot cover a single case from another run.
        let (filtered, time) = summary
            .strip_prefix(&expected)?
            .split_once(" filtered out; finished in ")?;
        if filtered.parse::<usize>().ok()?.to_string() != filtered {
            return None;
        }
        duration(time.strip_suffix('s')?)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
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
                    (raw, raw, false),
                    (raw, b"", true),
                    (raw, b"TAP version 13\n1..0", false),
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
            assert!(parse(&raw.replace("diagnostic message", marker)).is_none());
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
        for sample in [
            NESTED.replacen("1..2", "1..1", 1),
            NESTED.replacen("1..2", "", 1),
            NESTED.replace("ok 1 - GET", "ok 2 - GET"),
            NESTED.replace("ok 1 - GET", "not ok 1 - GET"),
            NESTED.replace("ok 1 - GET", "ok 1 - GET # SKIP"),
            NESTED.replace("# suites 2", "# suites 1"),
            NESTED.replace("# tests 4", "# tests 6"),
            NESTED.replace("# Subtest: GET", "# Subtest: POST"),
            NESTED.replace("'suite'", "'test'"),
        ] {
            assert!(parse(&sample).is_none(), "{sample}");
        }
    }

    #[test]
    fn tests_without_a_name_of_their_own_still_count() {
        let totals = |passed, skipped: Value, failed: Value| {
            let count = |names: &Value| names.as_array().map_or(1, Vec::len);
            json!({"format":"summary","names":{"skipped":skipped,"failed":failed},
                "counts":{"passed":passed,"skipped":count(&skipped),"failed":count(&failed)}})
        };
        // The same name in two files, or in a loop.
        let twice = TAP.replace("서버 연결", r"reads \#tag");
        assert_eq!(parse(&twice), Some(totals(1, Value::Null, json!([]))));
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
        let failed = json!(["API #1 > GET > old"]);
        assert_eq!(parse(&old), Some(totals(2, Value::Null, failed)));
        // Two crates of a workspace.
        let crates = RUST.replace("io::write", "io::late");
        let report = parse(&format!("{RUST}{crates}")).unwrap();
        assert_eq!(report["counts"], json!({"passed":2,"skipped":2,"failed":0}));
        assert_eq!(report["names"]["skipped"], json!(["io::write", "io::late"]));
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
    fn tap_rejects_ambiguous_incomplete_or_contradictory_results() {
        for sample in [
            TAP.replace("ok 2 -", "ok 3 -"),
            TAP.replace("ok 2 -", "    ok 2 -"),
            TAP.replace("# SKIP", "# TODO"),
            TAP.replace("# SKIP", "# SKIP # TODO"),
            TAP.replace("type: 'test'", "type: 'suite'"),
            TAP.replace("type: 'test'", "failureType: 'testCodeFailure'"),
            TAP.replace("# cleanup complete", "Bail out!"),
            TAP.replace("1..2", "1..1"),
            TAP.replace("# tests 2", "# tests 1"),
            TAP.replace("# suites 0", "# suites 1"),
            TAP.replace("# pass 1", "# pass 2"),
            TAP.replace("# fail 0", "# fail 1"),
            TAP.replace("# cancelled 0", "# cancelled 1"),
            TAP.replace("# skipped 1", ""),
            TAP.replace("# todo 0", "# todo 1"),
            TAP.replace("# todo 0", "# todo 0\n# todo 0"),
            TAP.replace("  ...", ""),
            TAP.split_once("1..2").unwrap().0.to_owned(),
            TAP.split_once("# skipped").unwrap().0.to_owned(),
            format!("{TAP}{TAP}"),
        ] {
            assert!(looks_like_report(&sample));
            assert!(parse(&sample).is_none(), "{sample}");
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
        for sample in [
            RUST.replace("0 filtered", "-3 filtered"),
            RUST.replace("running 2", "running 3"),
            RUST.replace("logging", "  test missing ... FAILED\nlogging"),
            RUST.replace("test io::read ... ok", ""),
            RUST.replace("1 ignored", "0 ignored"),
            RUST.replace(" ... ok", " ... FAILED"),
            RUST.replace("ok. 1", "FAILED. 1"),
            RUST.split_once("test result:").unwrap().0.to_owned(),
            format!("{RUST}\nrunning 1 test\n"),
        ] {
            assert!(looks_like_report(&sample));
            assert!(parse(&sample).is_none(), "{sample}");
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
        assert!(!looks_like_report(
            "compiled successfully, all tests passed"
        ));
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
}
