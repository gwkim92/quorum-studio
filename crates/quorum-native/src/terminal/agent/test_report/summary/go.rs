//! Reads `go test`. Its usual output counts packages, not tests, and names the
//! tests that failed. With -json or -v it names every test.
use super::super::{Outcome, Report, duration};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub(super) fn read(lines: &[&str], report: &mut Report) -> Option<()> {
    let mut events = Vec::new();
    let mut text = Vec::new();
    for line in lines {
        match event(line) {
            Some(event) => events.push(event),
            None => text.push(*line),
        }
    }
    if !events.is_empty() {
        report.merge("go", read_events(&events)?);
    }
    read_text(&text, report)
}

/// The tests of one package until its own result.
#[derive(Default)]
struct Tests {
    running: HashSet<String>,
    ended: Vec<(String, Outcome)>,
    // Results of tests that nobody saw starting.
    others: Vec<(String, Outcome)>,
}

impl Tests {
    fn start(&mut self, name: &str) -> Option<()> {
        (!name.is_empty() && self.running.insert(name.to_owned())).then_some(())
    }

    fn silent(&self) -> bool {
        self.running.is_empty() && self.ended.is_empty() && self.others.is_empty()
    }

    // A test ends once. A second result was printed by the test itself, and
    // nobody can say which one that is.
    fn end(&mut self, name: &str, outcome: Outcome) -> Option<()> {
        if self.running.remove(name) {
            self.ended.push((name.to_owned(), outcome));
        } else if self.ended.iter().any(|(ended, _)| ended == name) {
            return None;
        } else if !matches!(outcome, Outcome::Pass) {
            self.others.push((name.to_owned(), outcome));
        }
        Some(())
    }

    fn close(mut self, package: &str, passed: bool, report: &mut Report) -> Option<()> {
        if self.running.is_empty() && self.ended.is_empty() {
            // Without -v only failures have a line.
            self.ended = self.others;
        } else if !self.others.is_empty() {
            return None;
        }
        // These tests ended together with their program.
        let mut cut: Vec<_> = self.running.into_iter().collect();
        cut.sort_unstable();
        let cut = cut.into_iter().map(|name| (name, Outcome::Fail));
        self.ended.extend(cut);
        // A test fails with the tests inside of it, and they say it all.
        let failed = |(name, outcome): &(String, Outcome)| {
            matches!(outcome, Outcome::Fail).then(|| name.clone())
        };
        let failures: Vec<_> = self.ended.iter().filter_map(failed).collect();
        let groups: HashSet<_> = failures
            .iter()
            .flat_map(|name| name.match_indices('/').map(|(at, _)| &name[..at]))
            .collect();
        if passed != failures.is_empty() {
            if passed {
                return None;
            }
            // It did not compile, or it ended on its own.
            report.record(package.to_owned(), Outcome::Fail);
        }
        for (name, outcome) in &self.ended {
            if !matches!(outcome, Outcome::Fail) || !groups.contains(name.as_str()) {
                report.record(format!("{package}::{name}"), *outcome);
            }
        }
        Some(())
    }
}

fn read_text(lines: &[&str], report: &mut Report) -> Option<()> {
    let mut tests = Tests::default();
    let mut own = Report::default();
    let mut found = false;
    for line in lines {
        if let Some(name) = started(line) {
            tests.start(name)?;
        } else if let Some((name, outcome)) = ended(line) {
            tests.end(name, outcome)?;
        } else if let Some(package) = package(line) {
            found = true;
            if let Some((name, passed)) = package {
                let tests = std::mem::take(&mut tests);
                own.packages += usize::from(passed && tests.silent());
                tests.close(name, passed, &mut own)?;
            }
        }
    }
    if found {
        let named = !own.passed.is_empty() || !own.skipped.is_empty();
        report.merge(if named { "go" } else { "packages" }, own);
    }
    // A test without the result of its package is half of a report.
    tests.silent().then_some(())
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

// What a test prints without a line break stands in front of these lines.
fn started(line: &str) -> Option<&str> {
    let mark = "=== RUN   ";
    let name = line[line.rfind(mark)? + mark.len()..].trim_end();
    (!name.is_empty() && !name.contains(' ')).then_some(name)
}

// Tests inside of a test are indented and have their full name.
fn ended(line: &str) -> Option<(&str, Outcome)> {
    let mark = "--- ";
    let (status, rest) = line[line.rfind(mark)? + mark.len()..].split_once(": ")?;
    let outcome = match status {
        "PASS" => Outcome::Pass,
        "FAIL" => Outcome::Fail,
        "SKIP" => Outcome::Skip,
        _ => return None,
    };
    let (name, time) = rest.rsplit_once(" (")?;
    duration(time.strip_suffix("s)")?)?;
    Some((name, outcome))
}

/// One line of `go test -json`. Other programs print JSON as well.
fn event(line: &str) -> Option<Value> {
    if !line.starts_with('{') || !line.contains("\"Action\"") {
        return None;
    }
    let event: Value = serde_json::from_str(line).ok()?;
    let known = matches!(
        event["Action"].as_str()?,
        "start"
            | "run"
            | "pause"
            | "cont"
            | "pass"
            | "bench"
            | "fail"
            | "output"
            | "skip"
            | "build-output"
            | "build-fail"
    );
    (known && (event["Package"].is_string() || event["ImportPath"].is_string())).then_some(event)
}

// The events of several packages are mixed. What a test prints is one of them,
// so it cannot pass for a result.
fn read_events(events: &[Value]) -> Option<Report> {
    let mut packages: BTreeMap<&str, Tests> = BTreeMap::new();
    let mut report = Report::default();
    for event in events {
        let Some(package) = event["Package"].as_str() else {
            continue;
        };
        let outcome = match event["Action"].as_str()? {
            "pass" => Outcome::Pass,
            "fail" => Outcome::Fail,
            "skip" => Outcome::Skip,
            "run" => {
                let tests = packages.entry(package).or_default();
                tests.start(event["Test"].as_str()?)?;
                continue;
            }
            "start" => {
                packages.entry(package).or_default();
                continue;
            }
            _ => continue,
        };
        let tests = packages.entry(package).or_default();
        if let Some(name) = event["Test"].as_str() {
            tests.running.contains(name).then_some(())?;
            tests.end(name, outcome)?;
        } else {
            let tests = packages.remove(package)?;
            // A package without test files is skipped as a whole.
            if !matches!(outcome, Outcome::Skip) {
                let passed = matches!(outcome, Outcome::Pass);
                tests.close(package, passed, &mut report)?;
            }
        }
    }
    packages.is_empty().then_some(report)
}
