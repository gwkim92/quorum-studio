//! Runner totals do not contain test identities. Keep them separate from
//! named reports, including when a package script invokes the runner.
use super::{Value, digits, duration, incomplete, json, tap_counter};

#[derive(Default)]
struct Counts {
    passed: u32,
    skipped: u32,
    failed: u32,
}

impl Counts {
    fn finish(self, expected: Option<u32>) -> Value {
        let Self {
            passed,
            skipped,
            failed,
        } = self;
        let total = passed
            .checked_add(skipped)
            .and_then(|n| n.checked_add(failed));
        if total.is_none_or(|n| n == 0 || expected.is_some_and(|tests| tests != n)) {
            return incomplete();
        }
        json!({"format":"summary","counts":{"passed":passed,"skipped":skipped,"failed":failed}})
    }
}

fn spec<'a>(mut counters: impl Iterator<Item = &'a str>) -> Option<Value> {
    let mut next = |key: &str| counters.next()?.strip_prefix(key)?.parse::<u32>().ok();
    let tests = next("tests ")?;
    next("suites ")?;
    let passed = next("pass ")?;
    let failed = next("fail ")?;
    let cancelled = next("cancelled ")?;
    let skipped = next("skipped ")?;
    let todo = next("todo ")?;
    if cancelled != 0 || todo != 0 {
        return None;
    }
    if let Some(last) = counters.next() {
        duration(last.strip_prefix("duration_ms ")?)?;
    }
    counters.next().is_none().then(|| {
        Counts {
            passed,
            skipped,
            failed,
        }
        .finish(Some(tests))
    })
}

fn fields<'a>(parts: impl Iterator<Item = &'a str>, expected: Option<u32>) -> Option<Value> {
    let mut counts = Counts::default();
    let mut seen = std::collections::HashSet::new();
    for part in parts {
        let (number, key) = part.split_once(' ')?;
        if !seen.insert(key) {
            return None;
        }
        let count = number.parse::<u32>().ok()?;
        match key {
            "passed" => counts.passed = count,
            "skipped" => counts.skipped = count,
            "failed" | "error" | "errors" => counts.failed = counts.failed.checked_add(count)?,
            "warning" | "warnings" | "deselected" if expected.is_none() => {}
            _ => return None,
        }
    }
    Some(counts.finish(expected))
}

fn pytest(line: &str) -> Option<Value> {
    let (results, elapsed) = line.trim_matches('=').trim().rsplit_once(" in ")?;
    if results != "no tests ran" && !digits(results.split_ascii_whitespace().next()?) {
        return None;
    }
    duration(elapsed.split_ascii_whitespace().next()?.strip_suffix('s')?)?;
    Some(fields(results.split(", "), None).unwrap_or_else(incomplete))
}

fn js_tests(line: &str) -> Option<Value> {
    let line = line.trim_start();
    let (parts, total, delimiter) = if let Some(row) = line.strip_prefix("Tests:") {
        let row = row.trim().strip_suffix(" total")?;
        if row == "0" {
            return Some(incomplete());
        }
        let (parts, total) = row.rsplit_once(", ")?;
        (parts, total, ", ")
    } else {
        let row = line.strip_prefix("Tests ")?.trim().strip_suffix(')')?;
        let (parts, total) = row.rsplit_once(" (")?;
        (parts, total, " | ")
    };
    if !digits(parts.split_ascii_whitespace().next()?) {
        return None;
    }
    let total = total.parse().ok()?;
    Some(fields(parts.split(delimiter), Some(total)).unwrap_or_else(incomplete))
}

fn unittest(text: &str) -> Option<Value> {
    let mut lines = text.lines().rev().filter(|s| !s.is_empty());
    let status = lines.next()?;
    let (tests, elapsed) = lines.next()?.strip_prefix("Ran ")?.split_once(" in ")?;
    duration(elapsed.strip_suffix('s')?)?;
    let total = tests
        .strip_suffix(" tests")
        .or_else(|| tests.strip_suffix(" test"))?
        .parse::<u32>()
        .ok()?;
    let skipped = if status == "OK" {
        0
    } else if let Some(n) = status
        .strip_prefix("OK (skipped=")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.parse().ok())
    {
        n
    } else {
        return Some(incomplete());
    };
    Some(
        Counts {
            passed: total.saturating_sub(skipped),
            skipped,
            failed: 0,
        }
        .finish(Some(total)),
    )
}

// go test -json interleaves packages. A terminal event only covers the
// corresponding start in this invocation, never a different package's test.
fn go_json(text: &str) -> Option<Value> {
    use super::{HashSet, Outcome, Report};
    let mut packages = HashSet::new();
    let mut pending = HashSet::new();
    let mut report = Report::default();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let event: Value = serde_json::from_str(line).ok()?;
        let action = event["Action"].as_str()?;
        if matches!(action, "build-output" | "build-fail") {
            if action == "build-fail" {
                return None;
            }
            continue;
        }
        let package = event["Package"].as_str()?;
        let test = event["Test"].as_str();
        if package.is_empty() || test == Some("") {
            return None;
        }
        if action == "start" && test.is_none() {
            if packages.len() >= 4096 || !packages.insert(package.to_owned()) {
                return None;
            }
            continue;
        }
        if !packages.contains(package) {
            return None;
        }
        let Some(name) = test else {
            match action {
                "output" => continue,
                "pass" | "skip" | "fail" => {
                    if pending.iter().any(|(p, _): &(String, String)| p == package)
                        || action == "fail" && report.failed.is_empty()
                    {
                        return None;
                    }
                    packages.remove(package);
                    continue;
                }
                _ => return None,
            }
        };
        let key = (package.to_owned(), name.to_owned());
        match action {
            "run" if pending.len() < 4096 && pending.insert(key.clone()) => {}
            "output" | "pause" | "cont" if pending.contains(&key) => {}
            "pass" | "fail" | "skip" if pending.remove(&key) => {
                let outcome = match action {
                    "pass" => Outcome::Pass,
                    "fail" => Outcome::Fail,
                    _ => Outcome::Skip,
                };
                report.record(format!("{package}::{name}"), outcome)?;
            }
            _ => return None,
        }
    }
    (packages.is_empty() && pending.is_empty() && !report.seen.is_empty()).then(|| {
        json!({
            "format":"go", "passed":report.passed, "failed":report.failed, "skipped":report.skipped
        })
    })
}

// Non-verbose Go reports describe packages, not individual tests. Never
// turn package counts into case counts or penalize a mixed workspace for a
// package containing no tests.
fn go(text: &str, json: bool) -> Option<Value> {
    if json {
        return text
            .trim_start()
            .starts_with('{')
            .then(|| go_json(text).unwrap_or_else(incomplete));
    }
    let (mut empty, mut tested) = (false, false);
    for line in text.lines().map(str::trim_start) {
        if line.starts_with("--- SKIP: ") || line.starts_with("--- FAIL: ") {
            return Some(incomplete());
        }
        let mut words = line.split_ascii_whitespace();
        match (words.next(), words.next(), words.next()) {
            (Some("?"), Some(_), _) if line.ends_with("[no test files]") => empty = true,
            (Some("ok"), Some(_), Some(_)) if line.ends_with("[no tests to run]") => empty = true,
            (Some("ok"), Some(_), Some(time))
                if time == "(cached)" || time.strip_suffix('s').and_then(duration).is_some() =>
            {
                tested = true
            }
            _ => {}
        }
    }
    if tested {
        Some(json!({"format":"packages"}))
    } else {
        empty.then(incomplete)
    }
}

pub(super) fn parse(command: &str, text: &str) -> Option<Value> {
    let mut counters = text
        .lines()
        .filter_map(|line| line.strip_prefix("ℹ "))
        .filter(|line| tap_counter(line))
        .peekable();
    if counters.peek().is_some() {
        return Some(spec(counters).unwrap_or_else(incomplete));
    }
    let mut words = command.split_ascii_whitespace();
    let last = text.trim_end().lines().next_back()?;
    match (words.next()?, words.next(), words.next()) {
        ("pytest", ..) | ("python" | "python3", Some("-m"), Some("pytest")) => pytest(last),
        ("python" | "python3", Some("-m"), Some("unittest")) => unittest(text),
        ("go", Some("test"), _) => go(text, command.split_ascii_whitespace().any(|s| s == "-json")),
        ("jest" | "vitest" | "npx" | "npm" | "pnpm" | "yarn" | "bun", ..) => {
            let mut summaries = text.lines().filter_map(js_tests);
            let report = summaries.next()?;
            Some(if summaries.next().is_some() {
                incomplete()
            } else {
                report
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let cmd = "go test -json ./...";
        assert_eq!(
            parse(cmd, stream),
            Some(
                json!({"format":"go","passed":["a::TestOne"],"skipped":["b::TestOne"],"failed":[]})
            )
        );
        assert_eq!(
            parse(cmd, &stream.replace("skip", "pass")).unwrap()["passed"],
            json!(["a::TestOne", "b::TestOne"])
        );
        for invalid in [
            stream.rsplit_once('\n').unwrap().0.to_owned(),
            stream.replace("skip", "output"),
            stream.replace("run", "pass"),
            stream.replace("TestOne", ""),
        ] {
            assert_eq!(parse(cmd, &invalid), Some(incomplete()));
        }
    }

    #[test]
    fn spec_counts_stay_unnamed_and_must_reconcile() {
        let spec = "✔ sample (1.3ms)\nℹ tests 2\nℹ suites 0\nℹ pass 1\nℹ fail 0\nℹ cancelled 0\nℹ skipped 1\nℹ todo 0\nℹ duration_ms 1.5";
        let observed = parse("npm test", spec).unwrap();
        assert_eq!(
            observed,
            json!({"format":"summary","counts":{"passed":1,"skipped":1,"failed":0}})
        );
        for invalid in [
            spec.replace("tests 2", "tests 0"),
            spec.replace("fail 0", "fail 1"),
            spec.replace("skipped 1", "skipped 0"),
            spec.replace("ℹ todo 0", ""),
            spec.replace("cancelled 0", "cancelled 1"),
            format!("{spec}\n{spec}"),
        ] {
            assert_eq!(parse("npm test", &invalid), Some(incomplete()));
        }
    }

    #[test]
    fn runner_summaries_distinguish_skips_empty_selections_and_normal_build_logs() {
        let counts = json!({"format":"summary","counts":{"passed":3,"skipped":1,"failed":0}});
        for (command, output) in [
            (
                "pytest",
                "===== 3 passed, 1 skipped, 2 warnings in 0.07s =====",
            ),
            ("python -m pytest -q", "3 passed, 1 skipped in 0.12s"),
            ("npx jest", "Tests:       1 skipped, 3 passed, 4 total"),
            ("vitest run", "     Tests  3 passed | 1 skipped (4)"),
            (
                "python3 -m unittest",
                "...s\n---\nRan 4 tests in 0.002s\n\nOK (skipped=1)\n",
            ),
        ] {
            assert_eq!(parse(command, output), Some(counts.clone()));
            assert_eq!(parse("cargo build", output), None);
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
        ] {
            assert_eq!(parse(command, output), Some(incomplete()));
        }
        assert_eq!(
            parse("go test ./...", "? pkg/a [no test files]\nok pkg/b 0.123s"),
            Some(json!({"format":"packages"}))
        );
    }
}
