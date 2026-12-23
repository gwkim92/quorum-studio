//! Reads runners that count their tests but name only some of them.
mod go;
mod names;

use super::{Counters, Counts, Outcome, Report, digits, duration};

/// Adds the totals of every runner that printed something in these lines.
pub(super) fn read(lines: &[&str], report: &mut Report) {
    for read in [spec, javascript, bun, mocha, pytest, unittest, go::read] {
        if read(lines, report).is_none() {
            report.damaged = true;
        }
    }
}

// The usual output of newer versions of Node: a tree of all tests, then totals.
fn spec(lines: &[&str], report: &mut Report) -> Option<()> {
    let mut start = 0;
    let first = |start: usize| (start..lines.len()).find(|&i| lines[i].starts_with("ℹ tests "));
    while let Some(at) = first(start) {
        let (counters, length) = Counters::read(&lines[at..], "ℹ ")?;
        let total = counters.total()?;
        let tree = names::spec(&lines[start..at]);
        // Skipped groups are listed, but no counter has them.
        let groups = tree.skips.saturating_sub(total.skipped);
        let known = groups <= counters.suites.unwrap_or_default();
        let total = total.or_worse(&Counts {
            passed: 0,
            skipped: tree.skips,
            failed: tree.failures,
        });
        let mut own = Report::default();
        own.count(total.passed, Outcome::Pass);
        own.listed(
            total.skipped,
            tree.skipped.into_iter().filter(|_| known).collect(),
            Outcome::Skip,
        );
        // A test fails with its children, whose names say it all. A group
        // looks like such a test, but it does not count.
        let parents = total.failed.checked_sub(tree.failed.len());
        match parents.filter(|_| !tree.failed.is_empty() && total.failed <= tree.failures) {
            Some(parents) => {
                own.listed(tree.failed.len(), tree.failed, Outcome::Fail);
                own.unnamed.failed += parents;
            }
            None => own.count(total.failed, Outcome::Fail),
        }
        report.merge("summary", own);
        start = at + length;
    }
    Some(())
}

// `Tests:  1 failed, 2 passed, 3 total` or `Tests  1 failed | 2 passed (3)`.
fn javascript(lines: &[&str], report: &mut Report) -> Option<()> {
    let totals: Vec<_> = lines
        .iter()
        .filter_map(|line| javascript_total(line))
        .collect();
    if totals.is_empty() {
        return Some(());
    }
    let mut all = Counts::default();
    for total in totals {
        all.add(&total?);
    }
    let failures = names::javascript(lines);
    let mut own = Report::default();
    own.count(all.passed, Outcome::Pass);
    own.count(all.skipped, Outcome::Skip);
    // A file that did not even load has no test in the totals.
    own.listed(all.failed + failures.files, failures.names, Outcome::Fail);
    report.merge("summary", own);
    Some(())
}

fn javascript_total(line: &str) -> Option<Option<Counts>> {
    // Jest indents what a test prints, but not its own totals.
    let (parts, total, separator) = if let Some(row) = line.strip_prefix("Tests:") {
        let row = row.trim().strip_suffix(" total")?;
        let (parts, total) = row.rsplit_once(", ").unwrap_or(("", row));
        (parts, total, ", ")
    } else {
        let row = line.trim_start().strip_prefix("Tests ")?;
        let row = row.trim().strip_suffix(')')?;
        let (parts, total) = row.rsplit_once(" (")?;
        (parts, total, " | ")
    };
    let first = parts.split(' ').next().unwrap_or_default();
    if !digits(total) || !parts.is_empty() && !digits(first) {
        return None;
    }
    let parts = parts.split(separator).filter(|part| !part.is_empty());
    let counts = fields(parts).filter(|counts| total.parse() == Ok(counts.total()));
    Some(counts)
}

/// Counts with their words. A word that is unknown spoils the sum.
fn fields<'a>(parts: impl Iterator<Item = &'a str>) -> Option<Counts> {
    let mut counts = Counts::default();
    for part in parts {
        let (number, word) = part.trim().split_once(' ')?;
        let number = number.parse::<usize>().ok()?;
        match word {
            "passed" | "xpassed" => counts.passed += number,
            "failed" | "error" | "errors" | "subtests failed" => counts.failed += number,
            // A test that is known to fail proves nothing.
            "skipped" | "todo" | "xfailed" | "expected fail" | "subtests skipped" => {
                counts.skipped += number;
            }
            "warning" | "warnings" | "deselected" | "rerun" | "subtests passed" => {}
            _ => return None,
        }
    }
    Some(counts)
}

// ` 3 pass`, ` 1 skip` and so on, then `Ran 4 tests across 2 files. [9.00ms]`.
fn bun(lines: &[&str], report: &mut Report) -> Option<()> {
    let count = |line: &str, word: &str| {
        let (number, unit) = line.strip_prefix(' ')?.split_once(' ')?;
        (unit == word).then(|| number.parse::<usize>().ok())?
    };
    let mut start = 0;
    for (at, line) in lines.iter().enumerate() {
        let Some(ran) = bun_total(line) else {
            continue;
        };
        let own = &lines[start..at];
        let totals = &own[own.iter().rposition(|line| count(line, "pass").is_some())?..];
        let sum = |word| totals.iter().filter_map(|line| count(line, word)).sum();
        let (passed, skipped, failed): (usize, usize, usize) =
            (sum("pass"), sum("skip") + sum("todo"), sum("fail"));
        if passed + skipped + failed != ran {
            return None;
        }
        let tests = names::bun(own);
        let mut own = Report::default();
        own.count(passed, Outcome::Pass);
        own.listed(skipped, tests.skipped, Outcome::Skip);
        own.listed(failed, tests.failed, Outcome::Fail);
        report.merge("summary", own);
        start = at + 1;
    }
    Some(())
}

fn bun_total(line: &str) -> Option<usize> {
    let (count, rest) = line.strip_prefix("Ran ")?.split_once(' ')?;
    let files = ["tests across ", "test across "]
        .iter()
        .find_map(|start| rest.strip_prefix(start))?;
    let files = files.split(' ').next()?;
    (digits(files) && line.ends_with("s]")).then(|| count.parse().ok())?
}

// The pending tests of a skipped suite are in the totals, too.
fn mocha(lines: &[&str], report: &mut Report) -> Option<()> {
    let count = |line: &str, word: &str| {
        let (number, rest) = line.strip_prefix("  ")?.split_once(' ')?;
        let rest = rest.strip_prefix(word)?;
        (digits(number) && (rest.is_empty() || rest.starts_with(" (")))
            .then(|| number.parse::<usize>().ok())
            .flatten()
    };
    let mut start = 0;
    let first = |start: usize| (start..lines.len()).find(|&i| count(lines[i], "passing").is_some());
    while let Some(at) = first(start) {
        let next = |at: usize, word| lines.get(at).and_then(|line| count(line, word));
        let mut own = Report::default();
        own.count(next(at, "passing")?, Outcome::Pass);
        start = at + 1;
        if let Some(pending) = next(start, "pending") {
            own.count(pending, Outcome::Skip);
            start += 1;
        }
        if let Some(failing) = next(start, "failing") {
            start += 1;
            own.listed(
                failing,
                names::mocha(&lines[start..], failing),
                Outcome::Fail,
            );
        }
        report.merge("summary", own);
    }
    Some(())
}

// `=== 1 failed, 2 passed in 0.12s ===`, or without the frame when quiet.
fn pytest(lines: &[&str], report: &mut Report) -> Option<()> {
    let mut start = 0;
    for (at, line) in lines.iter().enumerate() {
        let framed = line.starts_with("==") && line.ends_with("==");
        let Some(results) = pytest_results(line.trim_matches('=').trim()) else {
            continue;
        };
        // Without its frame the line has to name at least one result. Others
        // write "12 modules in 0.35s".
        let results = results.split(", ").filter(|part| *part != "no tests ran");
        if !framed && !results.clone().any(is_test_count) {
            continue;
        }
        let counts = fields(results)?;
        let mut own = Report::default();
        own.count(counts.passed, Outcome::Pass);
        own.count(counts.skipped, Outcome::Skip);
        own.listed(
            counts.failed,
            names::pytest(&lines[start..at]),
            Outcome::Fail,
        );
        report.merge("summary", own);
        start = at + 1;
    }
    Some(())
}

fn is_test_count(part: &str) -> bool {
    fields([part].into_iter()).is_some_and(|counts| counts.total() > 0)
}

fn pytest_results(line: &str) -> Option<&str> {
    let (results, elapsed) = line.rsplit_once(" in ")?;
    let starts = results == "no tests ran" || digits(results.split(' ').next()?);
    duration(elapsed.split(' ').next()?.strip_suffix('s')?)?;
    starts.then_some(results)
}

// `Ran 4 tests in 0.002s`, then `OK (skipped=1)` or `FAILED (failures=1)`.
fn unittest(lines: &[&str], report: &mut Report) -> Option<()> {
    let mut start = 0;
    for (at, line) in lines.iter().enumerate() {
        let Some(ran) = unittest_total(line) else {
            continue;
        };
        let status = lines.get(at + 1)?;
        let (status, rest) = status.split_once(" (").unwrap_or((*status, ""));
        let mut own = Report::default();
        let (mut failed, mut skipped) = (0, 0);
        for part in rest
            .trim_end_matches(')')
            .split(", ")
            .filter(|p| !p.is_empty())
        {
            let (word, number) = part.split_once('=')?;
            let number = number.parse::<usize>().ok()?;
            match word {
                "failures" | "errors" | "unexpected successes" => failed += number,
                "skipped" | "expected failures" => skipped += number,
                _ => return None,
            }
        }
        let known = matches!(status, "OK" | "FAILED" | "NO TESTS RAN");
        if !known || (status == "FAILED") != (failed > 0) {
            return None;
        }
        // Classes and parts of a test can be skipped without being counted.
        let seen = names::unittest_passes(&lines[start..at]).min(ran);
        let passed = ran.saturating_sub(failed + skipped).max(seen);
        own.count(passed, Outcome::Pass);
        own.count(skipped, Outcome::Skip);
        own.listed(failed, names::unittest(&lines[start..at]), Outcome::Fail);
        report.merge("summary", own);
        start = at + 1;
    }
    Some(())
}

fn unittest_total(line: &str) -> Option<usize> {
    let (count, elapsed) = line.strip_prefix("Ran ")?.split_once(" in ")?;
    duration(elapsed.strip_suffix('s')?)?;
    let count = count
        .strip_suffix(" tests")
        .or_else(|| count.strip_suffix(" test"))?;
    count.parse().ok()
}
