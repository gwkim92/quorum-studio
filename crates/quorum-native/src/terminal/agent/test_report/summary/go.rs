//! Reads `go test`. Its usual output counts packages, not tests, and names the
//! tests that failed. With -json or -v it names every test.
use super::super::{Outcome, Report, duration};
use serde_json::Value;
use std::collections::HashSet;

pub(super) fn read(lines: &[&str], report: &mut Report) -> Option<()> {
    if lines
        .first()
        .is_some_and(|line| line.starts_with('{') && line.contains("\"Action\""))
    {
        report.merge("go", events(lines)?);
        return Some(());
    }
    let mut tests = Vec::new();
    let mut own = Report::default();
    let mut found = false;
    for line in lines {
        if let Some(test) = test(line) {
            tests.push(test);
            continue;
        }
        let Some(package) = package(line) else {
            continue;
        };
        found = true;
        let Some((name, passed)) = package else {
            continue;
        };
        own.packages += usize::from(passed);
        let explained = tests
            .iter()
            .any(|(_, outcome)| matches!(outcome, Outcome::Fail));
        if !passed && !explained {
            // It did not compile, or it ended on its own.
            own.record(name.to_owned(), Outcome::Fail);
        }
        for (test, outcome) in tests.drain(..) {
            own.record(format!("{name}::{test}"), outcome);
        }
    }
    if found {
        report.merge(
            if own.passed.is_empty() {
                "packages"
            } else {
                "go"
            },
            own,
        );
    }
    // A test without the result of its package is half of a report.
    tests.is_empty().then_some(())
}

/// A package and whether it passed. One without tests has no result.
fn package(line: &str) -> Option<Option<(&str, bool)>> {
    let mut words = line.split_ascii_whitespace();
    let (status, name, rest) = (words.next()?, words.next()?, words.next());
    let timed = rest.is_some_and(|rest| {
        rest == "(cached)"
            || rest
                .strip_suffix('s')
                .is_some_and(|time| duration(time).is_some())
    });
    match status {
        "?" if line.ends_with("[no test files]") => Some(None),
        "ok" if timed && line.ends_with("[no tests to run]") => Some(None),
        "ok" if timed => Some(Some((name, true))),
        "FAIL" if timed || matches!(rest, Some("[build" | "[setup")) => Some(Some((name, false))),
        _ => None,
    }
}

// Tests inside of a test are indented. The outer one stands for them.
fn test(line: &str) -> Option<(&str, Outcome)> {
    let (status, rest) = line.strip_prefix("--- ")?.split_once(": ")?;
    let outcome = match status {
        "PASS" => Outcome::Pass,
        "FAIL" => Outcome::Fail,
        "SKIP" => Outcome::Skip,
        _ => return None,
    };
    Some((rest.rsplit_once(" (")?.0, outcome))
}

// go test -json interleaves packages. A terminal event only covers the
// corresponding start in this invocation, never a different package's test.
fn events(lines: &[&str]) -> Option<Report> {
    let mut packages = HashSet::new();
    let mut pending = HashSet::new();
    let mut report = Report::default();
    for line in lines {
        let event: Value = serde_json::from_str(line).ok()?;
        let action = event["Action"].as_str()?;
        if action == "build-output" {
            continue;
        }
        let package = event["Package"].as_str()?;
        let test = event["Test"].as_str();
        if package.is_empty() || test == Some("") {
            return None;
        }
        if action == "start" && test.is_none() {
            if !packages.insert(package.to_owned()) {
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
            "run" if pending.insert(key.clone()) => {}
            "output" | "pause" | "cont" if pending.contains(&key) => {}
            "pass" | "fail" | "skip" if pending.remove(&key) => {
                let outcome = match action {
                    "pass" => Outcome::Pass,
                    "fail" => Outcome::Fail,
                    _ => Outcome::Skip,
                };
                report.record(format!("{package}::{name}"), outcome);
            }
            _ => return None,
        }
    }
    (packages.is_empty() && pending.is_empty() && report.len() > 0).then_some(report)
}
