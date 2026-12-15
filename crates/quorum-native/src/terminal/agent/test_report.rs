//! Accept complete, named test results only. Aggregate counts alone cannot
//! identify which skipped cases ran in a subsequent invocation.
use serde_json::{Value, json};
use std::collections::HashSet;
use std::iter::Peekable;

#[derive(Default)]
struct Report {
    seen: HashSet<String>,
    suites: usize,
    passed: Vec<String>,
    skipped: Vec<String>,
    failed: Vec<String>,
}

enum Outcome {
    Pass,
    Skip,
    Fail,
}

impl Report {
    fn record(&mut self, name: String, outcome: Outcome) -> Option<()> {
        if self.seen.len() >= 4096
            || name.len() > 1024
            || super::checked(&name, 1024).ok()? != name
            || !self.seen.insert(name.clone())
        {
            return None;
        }
        match outcome {
            Outcome::Pass => self.passed.push(name),
            Outcome::Skip => self.skipped.push(name),
            Outcome::Fail => self.failed.push(name),
        }
        Some(())
    }
}

fn tap_counter(line: &str) -> bool {
    matches!(
        line.split_ascii_whitespace().next(),
        Some(
            "tests" | "suites" | "pass" | "fail" | "cancelled" | "skipped" | "todo" | "duration_ms"
        )
    )
}

fn tap_marker(line: &str) -> bool {
    line.starts_with("TAP version")
        || line.starts_with("Bail out!")
        || line.starts_with("# Subtest:")
        || line.strip_prefix("# ").is_some_and(tap_counter)
        || line.starts_with("1..")
        || line.starts_with("ok ")
        || line.starts_with("not ok ")
}

// A recognizable fragment must never fall back to an ordinary successful check.
pub(super) fn looks_like_report(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let line = line.trim_start();
        tap_marker(line)
            || line.starts_with("test result:")
            || line.starts_with("running ") && line.contains(" test")
            || line.starts_with("test ") && line.contains(" ...")
    })
}

pub(super) fn parse(stdout: &str) -> Option<Value> {
    if stdout.len() > 2 * 1024 * 1024 || stdout.contains(['\u{fffd}', '\0']) {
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
    (!report.seen.is_empty()).then(|| {
        json!({
            "format": format, "passed": report.passed,
            "skipped": report.skipped, "failed": report.failed,
        })
    })
}

fn duration(value: &str) -> Option<()> {
    let mut parts = value.split('.');
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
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
    if name.len() > 2048 || name.trim() != name || name.is_empty() {
        return None;
    }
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
    (decoded.len() <= 1024 && super::checked(&decoded, 1024).is_ok()).then_some(decoded)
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
    let mut siblings = HashSet::new();
    let mut label = None;
    loop {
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
            return (label.is_none() && line == format!("1..{}", siblings.len())).then_some(());
        }
        let nested = line.starts_with("    ");
        let previous_failures = report.failed.len();
        if nested {
            let group = tap_name(parent, label?)?;
            tap_group(lines, report, &format!("{indent}    "), &group)?;
        }
        let point = lines.next()?.strip_prefix(indent)?;
        let (name, outcome) = tap_point(point, siblings.len() + 1)?;
        if label.take().is_some_and(|s| s != name) || !siblings.insert(name) {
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
            Some("'test'") => report.record(full_name, outcome)?,
            None if !nested => report.record(full_name, outcome)?,
            _ => return None,
        }
    }
}

fn tap<'a>(lines: impl Iterator<Item = &'a str>, report: &mut Report) -> Option<()> {
    let mut lines = lines.peekable();
    tap_group(&mut lines, report, "", "")?;
    if lines.next()? != format!("# tests {}", report.seen.len()) {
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

// Cargo may run more than one test binary. Check each binary independently,
// then require unambiguous names over the entire invocation.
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
            if let Some(point) = line.strip_prefix("test ") {
                let (name, result) = point.split_once(" ... ")?;
                let outcome = match result {
                    "ok" => Outcome::Pass,
                    "FAILED" => Outcome::Fail,
                    "ignored" => Outcome::Skip,
                    _ if result.starts_with("ignored, ") => Outcome::Skip,
                    _ => return None,
                };
                let name = name.strip_suffix(" - should panic").unwrap_or(name);
                report.record(name.to_owned(), outcome)?;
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
            NESTED.replace(
                "\nok 2 - status",
                r"
ok 2 - API \#1 > status",
            ),
        ] {
            assert!(parse(&sample).is_none(), "{sample}");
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
    fn tap_rejects_ambiguous_incomplete_or_contradictory_results() {
        for sample in [
            TAP.replace("서버 연결", r"reads \#tag"),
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
            TAP.replace("reads", &"x".repeat(1025)),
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
            RUST.replace("io::write", "io::read"),
            RUST.replace("test io::read ... ok", ""),
            RUST.replace("1 ignored", "0 ignored"),
            RUST.replace(" ... ok", " ... FAILED"),
            RUST.replace("ok. 1", "FAILED. 1"),
            RUST.split_once("test result:").unwrap().0.to_owned(),
            format!("{RUST}{RUST}"),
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
