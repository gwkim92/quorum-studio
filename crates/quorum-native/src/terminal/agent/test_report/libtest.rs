//! Reads the reports of Rust test programs. Cargo starts one program after
//! another, and a test can start such a program itself.
use super::{Counts, Outcome, Report, digits, duration};

/// Adds every report in these lines.
pub(super) fn read(lines: &[&str], report: &mut Report) {
    if let Some(own) = named(lines) {
        report.merge("libtest", own);
    } else if lines.iter().any(|line| is_marker(line)) {
        match totals(lines) {
            Some(counts) => report.totals("libtest", counts),
            None => report.damaged = true,
        }
    }
}

fn header(line: &str) -> Option<usize> {
    let (count, unit) = line.strip_prefix("running ")?.split_once(' ')?;
    (digits(count) && matches!(unit, "test" | "tests")).then_some(())?;
    count.parse().ok()
}

fn point(line: &str) -> Option<(&str, Outcome)> {
    let (name, result) = line.strip_prefix("test ")?.split_once(" ... ")?;
    let outcome = match result {
        "ok" => Outcome::Pass,
        "FAILED" => Outcome::Fail,
        "ignored" => Outcome::Skip,
        _ if result.starts_with("ignored, ") => Outcome::Skip,
        _ => return None,
    };
    Some((
        name.strip_suffix(" - should panic").unwrap_or(name),
        outcome,
    ))
}

fn is_result(line: &str) -> bool {
    line.starts_with("test result: ok. ") || line.starts_with("test result: FAILED. ")
}

fn is_marker(line: &str) -> bool {
    header(line).is_some() || is_result(line) || point(line).is_some()
}

/// The totals of one program. A measured test ran like any other.
fn result(line: &str) -> Option<Counts> {
    let (status, rest) = line.strip_prefix("test result: ")?.split_once(". ")?;
    let mut parts = rest.split("; ");
    let mut next = |unit: &str| {
        let count = parts.next()?.strip_suffix(unit)?.strip_suffix(' ')?;
        digits(count).then(|| count.parse::<usize>().ok()).flatten()
    };
    let (passed, failed, skipped) = (next("passed")?, next("failed")?, next("ignored")?);
    let measured = next("measured")?;
    next("filtered out")?;
    let time = parts.next()?.strip_prefix("finished in ")?;
    duration(time.strip_suffix('s')?)?;
    (parts.next().is_none() && (status == "ok") == (failed == 0)).then_some(Counts {
        passed: passed + measured,
        skipped,
        failed,
    })
}

/// Every test by its name, if the programs ran one after another.
fn named(lines: &[&str]) -> Option<Report> {
    let mut all = Report::default();
    let mut programs = 0;
    let mut lines = lines.iter();
    while let Some(line) = lines.next() {
        let Some(count) = header(line) else {
            // Other steps of a script print between two programs.
            (!is_marker(line)).then_some(())?;
            continue;
        };
        programs += 1;
        let mut own = Report::default();
        let counted = loop {
            let line = lines.next()?;
            if is_result(line) {
                break result(line)?;
            }
            if let Some((name, outcome)) = point(line) {
                own.record(name.to_owned(), outcome);
            } else if is_marker(line) {
                return None;
            }
        };
        if own.len() != count || own.counts() != counted {
            return None;
        }
        all.merge("libtest", own);
    }
    (programs > 0).then_some(all)
}

/// A test that prints the report of another program mixes the lines of both.
/// Their totals still say how many tests ran, and no line that shows a test
/// that did not pass may get lost.
fn totals(lines: &[&str]) -> Option<Counts> {
    let headers: Vec<_> = lines.iter().filter_map(|line| header(line)).collect();
    let results: Vec<_> = lines.iter().filter(|line| is_result(line)).collect();
    let mut all = Counts::default();
    for line in &results {
        all.add(&result(line)?);
    }
    let mut shown = Counts::default();
    for (_, outcome) in lines.iter().filter_map(|line| point(line)) {
        match outcome {
            Outcome::Pass => {}
            Outcome::Skip => shown.skipped += 1,
            Outcome::Fail => shown.failed += 1,
        }
    }
    (headers.len() == results.len() && headers.iter().sum::<usize>() == all.total())
        .then(|| all.or_worse(&shown))
}
