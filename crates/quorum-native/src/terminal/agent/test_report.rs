//! What test runners report. Names of tests, totals of a runner and opaque
//! output stay distinct: a total cannot tell which test was skipped.
mod libtest;
mod node;
mod script;
mod summary;
mod tap;

pub(super) use node::{NodeCoverage, Run};

use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

pub(crate) const TEST_REPORT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Outcome {
    Pass,
    Skip,
    Fail,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    passed: usize,
    skipped: usize,
    failed: usize,
}

impl Counts {
    fn add(&mut self, other: &Self) {
        self.passed += other.passed;
        self.skipped += other.skipped;
        self.failed += other.failed;
    }

    fn total(&self) -> usize {
        self.passed + self.skipped + self.failed
    }

    /// A counter can leave out tests that the report shows, for example those
    /// of a skipped group. The shown failures have their groups among them.
    fn or_worse(mut self, shown: &Self) -> Self {
        self.skipped = self.skipped.max(shown.skipped);
        if self.failed == 0 {
            self.failed = shown.failed;
        }
        self
    }
}

/// The totals at the end of a report of Node.
struct Counters {
    tests: usize,
    suites: Option<usize>,
    passed: usize,
    // A cancelled test did not succeed, and one that is still to do proves
    // nothing, whatever its body does.
    failed: usize,
    skipped: usize,
}

impl Counters {
    /// Reads the totals at the start of these lines and how many they take.
    fn read(lines: &[&str], mark: &str) -> Option<(Self, usize)> {
        let mut used = 0;
        let mut next = |key: &str| {
            let (name, count) = lines.get(used)?.strip_prefix(mark)?.split_once(' ')?;
            let count = (name == key && digits(count)).then(|| count.parse().ok())??;
            used += 1;
            Some(count)
        };
        let counters = Self {
            tests: next("tests")?,
            suites: next("suites"),
            passed: next("pass")?,
            failed: next("fail")? + next("cancelled")?,
            skipped: next("skipped")? + next("todo")?,
        };
        let time = lines.get(used).and_then(|line| line.strip_prefix(mark));
        used += usize::from(time.is_some_and(|text| text.starts_with("duration_ms ")));
        Some((counters, used))
    }

    /// Nothing if they do not add up.
    fn total(&self) -> Option<Counts> {
        let counts = Counts {
            passed: self.passed,
            skipped: self.skipped,
            failed: self.failed,
        };
        (counts.total() == self.tests).then_some(counts)
    }
}

/// What the reports of one command say together.
#[derive(Default)]
struct Report {
    formats: BTreeSet<&'static str>,
    seen: HashSet<String>,
    // Names that cannot tell one test from another, for example because two
    // files have a test of the same name. Such tests still count.
    unusable: HashSet<String>,
    passed: Vec<String>,
    skipped: Vec<String>,
    failed: Vec<String>,
    /// Tests that their runner only counted.
    unnamed: Counts,
    /// Whether every test that was skipped or failed has a name.
    skips_unknown: bool,
    failures_unknown: bool,
    /// Packages that passed without a word about their tests.
    packages: usize,
    /// A report that began and did not end, or that contradicts itself.
    damaged: bool,
}

impl Report {
    /// Reads everything that a command printed to one stream.
    fn read(&mut self, text: &str) {
        let lines: Vec<_> = text.lines().filter(|line| !line.is_empty()).collect();
        let outside = tap::read(&lines, self);
        libtest::read(&outside, self);
        summary::read(&outside, self);
    }

    fn found(&self) -> bool {
        self.damaged || !self.formats.is_empty()
    }

    fn len(&self) -> usize {
        self.passed.len() + self.skipped.len() + self.failed.len()
    }

    fn counts(&self) -> Counts {
        let mut counts = self.unnamed;
        counts.add(&Counts {
            passed: self.passed.len(),
            skipped: self.skipped.len(),
            failed: self.failed.len(),
        });
        counts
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

    /// Tests without a name.
    fn count(&mut self, count: usize, outcome: Outcome) {
        match outcome {
            Outcome::Pass => self.unnamed.passed += count,
            Outcome::Skip => {
                self.unnamed.skipped += count;
                self.skips_unknown |= count > 0;
            }
            Outcome::Fail => {
                self.unnamed.failed += count;
                self.failures_unknown |= count > 0;
            }
        }
    }

    /// Tests whose names a runner lists. An incomplete list names none.
    fn listed(&mut self, count: usize, names: Vec<String>, outcome: Outcome) {
        if names.len() == count {
            names
                .into_iter()
                .for_each(|name| self.record(name, outcome));
        } else {
            self.count(count, outcome);
        }
    }

    fn merge(&mut self, format: &'static str, other: Self) {
        self.formats.insert(format);
        for (names, outcome) in [
            (other.passed, Outcome::Pass),
            (other.skipped, Outcome::Skip),
            (other.failed, Outcome::Fail),
        ] {
            names
                .into_iter()
                .for_each(|name| self.record(name, outcome));
        }
        self.unusable.extend(other.unusable);
        self.unnamed.add(&other.unnamed);
        self.skips_unknown |= other.skips_unknown;
        self.failures_unknown |= other.failures_unknown;
        self.packages += other.packages;
        self.damaged |= other.damaged;
    }

    fn totals(&mut self, format: &'static str, counts: Counts) {
        self.formats.insert(format);
        self.count(counts.passed, Outcome::Pass);
        self.count(counts.skipped, Outcome::Skip);
        self.count(counts.failed, Outcome::Fail);
    }

    /// The names of the tests that did not pass, as far as each of them stands
    /// for one test only.
    fn names(&self) -> Value {
        let mut names = json!({});
        for (key, list, unknown) in [
            ("skipped", &self.skipped, self.skips_unknown),
            ("failed", &self.failed, self.failures_unknown),
        ] {
            let usable = list.iter().all(|name| !self.unusable.contains(name));
            if !list.is_empty() && usable && !unknown {
                names[key] = json!(list);
            }
        }
        names
    }

    fn value(&self) -> Option<Value> {
        let format = match self.formats.first() {
            _ if self.damaged => return Some(incomplete()),
            None => return None,
            Some(format) if self.formats.len() == 1 => *format,
            Some(_) => "summary",
        };
        let counts = self.counts();
        if counts.total() == 0 {
            let packages = json!({"format":"packages"});
            return Some(if self.packages > 0 {
                packages
            } else {
                incomplete()
            });
        }
        // Packages that say nothing about their tests can have skipped some.
        let silent = self.packages > 0;
        let named = self.unnamed.total() == 0 && self.unusable.is_empty() && !silent;
        if named && !matches!(format, "summary" | "packages") {
            return Some(json!({
                "format": format, "passed": self.passed,
                "skipped": self.skipped, "failed": self.failed,
            }));
        }
        let mut value = if format == "packages" {
            json!({"format":"packages","counts":{"failed":counts.failed}})
        } else {
            json!({"format":"summary","counts":{"passed":counts.passed,
                "skipped":counts.skipped,"failed":counts.failed}})
        };
        if silent && counts.skipped == 0 {
            value["counts"].as_object_mut()?.shift_remove("skipped");
        }
        let names = self.names();
        if names.as_object().is_some_and(|names| !names.is_empty()) {
            value["names"] = names;
        }
        if self.unnamed.total() == 0 && !silent {
            value["every"] = self.every();
        }
        Some(value)
    }

    /// Every test by its name, also where a name stands for several of them.
    /// They only show whether a test is still there.
    fn every(&self) -> Value {
        json!({"passed":self.passed,"skipped":self.skipped,"failed":self.failed})
    }
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn duration(value: &str) -> Option<()> {
    let mut parts = value.split('.');
    (digits(parts.next()?) && parts.next().is_none_or(digits) && parts.next().is_none())
        .then_some(())
}

/// One of the totals of Node, without the mark in front of it.
fn is_counter(line: &str) -> bool {
    match line.split_once(' ') {
        Some(("tests" | "suites" | "pass" | "fail" | "cancelled" | "skipped" | "todo", count)) => {
            digits(count)
        }
        Some(("duration_ms", value)) => duration(value).is_some(),
        _ => false,
    }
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
    let mut report = Report::default();
    for stream in [stdout, stderr] {
        let raw = String::from_utf8_lossy(&stream[..stream.len().min(TEST_REPORT_BYTES)]);
        if raw.contains(['\u{fffd}', '\0']) && super::review_test(command) {
            return Some(incomplete());
        }
        report.read(&raw);
    }
    if truncated && report.found() {
        return Some(incomplete());
    }
    let report = report.value();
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
    report.or_else(|| {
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
        // Packages that passed say nothing about their tests.
        .filter(|report| report["format"] != "packages" || report["counts"].is_object())
        .or_else(|| super::review_test(command).then(|| json!({"format":"opaque"})))
}

#[cfg(test)]
mod tests;
