//! Reads the Test Anything Protocol. Reports of Node keep the full name of each
//! test. Other producers only have points and a plan.
mod flat;
mod tree;

use super::{Outcome, Report, digits};

pub(super) use tree::document;

/// Adds every report in these lines and returns the lines outside of them.
pub(super) fn read<'a>(lines: &[&'a str], report: &mut Report) -> Vec<&'a str> {
    let mut outside = Vec::new();
    let mut rest = lines;
    while let Some(start) = rest.iter().position(|line| is_header(line)) {
        flat_or_text(&rest[..start], report, &mut outside);
        rest = &rest[start + 1..];
        let next = rest.iter().position(|line| is_header(line));
        let (document, after) = rest.split_at(next.unwrap_or(rest.len()));
        match tree::read(document, report) {
            Some(used) => flat_or_text(&document[used..], report, &mut outside),
            None => flat::read(document, report, &mut outside),
        }
        rest = after;
    }
    flat_or_text(rest, report, &mut outside);
    outside
}

// Older producers send no header. Without a plan a marker is a fragment.
fn flat_or_text<'a>(lines: &[&'a str], report: &mut Report, outside: &mut Vec<&'a str>) {
    if lines.iter().any(|line| is_plan(line)) {
        flat::read(lines, report, outside);
    } else {
        report.damaged |= lines.iter().any(|line| is_marker(line));
        outside.extend(lines);
    }
}

fn is_header(line: &str) -> bool {
    line.strip_prefix("TAP version ").is_some_and(digits)
}

fn is_plan(line: &str) -> bool {
    line.strip_prefix("1..")
        .is_some_and(|rest| digits(rest.split(' ').next().unwrap_or_default()))
}

fn is_counter(line: &str) -> bool {
    line.strip_prefix("# ").is_some_and(super::is_counter)
}

/// A line that only a report has. Log lines such as "ok build finished" are
/// none of them.
fn is_marker(line: &str) -> bool {
    is_header(line)
        || is_plan(line)
        || is_counter(line)
        || line.starts_with("Bail out!")
        || line.starts_with("# Subtest: ")
        || line
            .strip_prefix("ok ")
            .or_else(|| line.strip_prefix("not ok "))
            .and_then(|point| point.split_once(" - "))
            .is_some_and(|(ordinal, _)| digits(ordinal))
}

/// `ok` or `not ok` and the text behind it.
fn verdict(line: &str) -> Option<(bool, &str)> {
    let (passed, rest) = match line.strip_prefix("not ok") {
        Some(rest) => (false, rest),
        None => (true, line.strip_prefix("ok")?),
    };
    (rest.is_empty() || rest.starts_with(' ')).then(|| (passed, rest.trim()))
}

/// The name of a point and whether it is left out or to do. Such a test proves
/// nothing, whatever its result is.
fn directive(text: &str) -> (&str, bool) {
    let marks = text.match_indices('#').map(|(at, _)| at);
    for at in marks.filter(|&at| at == 0 || text[..at].ends_with(' ')) {
        let word = text[at + 1..].trim_start();
        let word = word.split(|c: char| !c.is_alphanumeric()).next();
        let word = word.unwrap_or_default().to_ascii_uppercase();
        if word.starts_with("SKIP") || word == "TODO" {
            return (untimed(&text[..at]), true);
        }
    }
    (untimed(text), false)
}

// Some producers add how long a test took.
fn untimed(text: &str) -> &str {
    text.split(" # time=").next().unwrap_or(text).trim()
}

fn judged(passed: bool, flagged: bool) -> Outcome {
    match (flagged, passed) {
        (true, _) => Outcome::Skip,
        (false, true) => Outcome::Pass,
        (false, false) => Outcome::Fail,
    }
}
