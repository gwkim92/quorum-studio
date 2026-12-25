//! Reads the report of Node: a tree of tests and suites, then its counters.
use super::super::{Counters, Counts};
use super::{Outcome, Report, directive, is_counter, is_header, is_marker, judged, verdict};
use std::iter::Peekable;

/// One whole report of Node with all of its names.
pub(in super::super) fn document(text: &str) -> Option<Report> {
    let lines: Vec<_> = text.lines().filter(|line| !line.is_empty()).collect();
    let (header, lines) = lines.split_first()?;
    let start = lines
        .iter()
        .rposition(|line| line.starts_with("# tests "))?;
    let (counters, length) = Counters::read(&lines[start..], "# ")?;
    (is_header(header) && start + length == lines.len())
        .then(|| points(&lines[..start], &counters))
        .flatten()
}

/// A report of Node up to its counters, or nothing if it has none. Without a
/// tree that fits them the names are lost, but not what it shows.
pub(super) fn read(lines: &[&str], report: &mut Report) -> Option<usize> {
    let (start, (counters, length)) = (0..lines.len())
        .rev()
        .filter(|&i| lines[i].starts_with("# tests "))
        .find_map(|i| Some((i, Counters::read(&lines[i..], "# ")?)))?;
    let bailed = lines[..start]
        .iter()
        .any(|line| line.trim_start().starts_with("Bail out!"));
    match (points(&lines[..start], &counters), counters.total()) {
        _ if bailed => report.damaged = true,
        (Some(own), _) => report.merge("tap", own),
        (None, Some(total)) => report.totals("tap", total.or_worse(&shown(&lines[..start]))),
        (None, None) => report.damaged = true,
    }
    Some(start + length)
}

// Points at any depth that did not pass. Groups are among them.
fn shown(lines: &[&str]) -> Counts {
    let mut counts = Counts::default();
    for (passed, text) in lines.iter().filter_map(|line| verdict(line.trim_start())) {
        match judged(passed, directive(text).1) {
            Outcome::Skip => counts.skipped += 1,
            Outcome::Fail => counts.failed += 1,
            Outcome::Pass => {}
        }
    }
    counts
}

/// The tests of a tree of Node if all of its counters fit.
fn points(lines: &[&str], counters: &Counters) -> Option<Report> {
    let mut tree = Tree::default();
    let mut lines = lines.iter().copied().peekable();
    tree.group(&mut lines, "", "")?;
    let Tree {
        tests,
        suites,
        hidden,
    } = tree;
    let ran = tests.len() - hidden;
    let expected = (ran, tests.passed.len(), tests.failed.len());
    let counted = (counters.tests, counters.passed, counters.failed);
    (lines.next().is_none()
        && counted == expected
        && counters.suites.unwrap_or_default() == suites
        && counters.skipped == tests.skipped.len() - hidden)
        .then_some(tests)
}

#[derive(Default)]
struct Tree {
    tests: Report,
    suites: usize,
    // Groups that are skipped or to do as a whole. No counter has them.
    hidden: usize,
}

impl Tree {
    fn group<'a>(
        &mut self,
        lines: &mut Peekable<impl Iterator<Item = &'a str>>,
        indent: &str,
        parent: &str,
    ) -> Option<()> {
        if indent.len() > 64 {
            return None;
        }
        let mut count = 0;
        let mut label = None;
        loop {
            // Node shows what a test prints as comments at the left margin,
            // even between nested tests.
            let printed = |line: &&str| {
                line.strip_prefix("# ").is_some_and(|text| {
                    !is_marker(line) && !text.starts_with("Subtest:") && !is_marker(text)
                })
            };
            if !indent.is_empty() && lines.next_if(printed).is_some() {
                continue;
            }
            let line = lines.peek()?.strip_prefix(indent)?;
            if let Some(comment) = line.strip_prefix("# ") {
                lines.next()?;
                if let Some(name) = comment.strip_prefix("Subtest: ") {
                    if label.replace(name).is_some() {
                        return None;
                    }
                } else if is_counter(line) || comment.starts_with("Subtest:") {
                    return None;
                }
                continue;
            }
            if line.starts_with("1..") {
                lines.next()?;
                return (label.is_none() && line == format!("1..{count}")).then_some(());
            }
            count += 1;
            self.point(lines, indent, parent, label.take(), count)?;
        }
    }

    // One test or suite with everything inside of it.
    fn point<'a>(
        &mut self,
        lines: &mut Peekable<impl Iterator<Item = &'a str>>,
        indent: &str,
        parent: &str,
        label: Option<&str>,
        ordinal: usize,
    ) -> Option<()> {
        let failures = self.tests.failed.len();
        let nested = lines.peek()?.strip_prefix(indent)?.starts_with("    ");
        if nested {
            let inner = format!("{indent}    ");
            self.group(lines, &inner, &full_name(parent, label?)?)?;
        }
        let point = lines.next()?.strip_prefix(indent)?;
        let (name, outcome) = node_point(point, ordinal)?;
        if label.is_some_and(|label| label != name) {
            return None;
        }
        let kind = kind(lines, indent, &outcome)?;
        let failed = matches!(outcome, Outcome::Fail);
        let skipped = matches!(outcome, Outcome::Skip);
        let child_failed = self.tests.failed.len() > failures;
        let name = full_name(parent, name)?;
        match kind {
            Some("'suite'") => {
                if failed != child_failed && !skipped {
                    return None;
                }
                self.suites += 1;
                if skipped {
                    self.hidden += 1;
                    self.tests.record(name, outcome);
                }
            }
            None if nested => return None,
            Some("'test'") | None if !child_failed || !matches!(outcome, Outcome::Pass) => {
                self.tests.record(name, outcome);
            }
            _ => return None,
        }
        Some(())
    }
}

// The kind of a point stands in the block of details behind it. A passed test
// has no reason for a failure.
fn kind<'a>(
    lines: &mut Peekable<impl Iterator<Item = &'a str>>,
    indent: &str,
    outcome: &Outcome,
) -> Option<Option<&'a str>> {
    let passed = matches!(outcome, Outcome::Pass);
    let mut kind = None;
    let opens = |line: &&str| line.strip_prefix(indent) == Some("  ---");
    if lines.next_if(opens).is_none() {
        return Some(None);
    }
    loop {
        let detail = lines.next()?.strip_prefix(indent)?.strip_prefix("  ")?;
        if detail == "..." {
            return Some(kind);
        }
        if is_marker(detail.trim_start()) || passed && detail.starts_with("failureType:") {
            return None;
        }
        if let Some(value) = detail.strip_prefix("type:") {
            if kind.replace(value.trim()).is_some() {
                return None;
            }
        }
    }
}

// Node escapes both '\' and '#' in names.
fn node_point(line: &str, ordinal: usize) -> Option<(&str, Outcome)> {
    let (passed, point) = match line.strip_prefix("ok ") {
        Some(point) => (true, point),
        None => (false, line.strip_prefix("not ok ")?),
    };
    let (number, text) = point.split_once(" - ")?;
    if number != ordinal.to_string() {
        return None;
    }
    let is = |flag: &str, word: &str| flag == word || flag.starts_with(&format!("{word} "));
    match text.split_once(" # ") {
        Some((_, flag)) if flag.contains(" #") => None,
        Some((name, flag)) if passed && is(flag, "SKIP") || is(flag, "TODO") => {
            Some((name, Outcome::Skip))
        }
        Some(_) => None,
        None if passed => Some((text, Outcome::Pass)),
        None => Some((text, Outcome::Fail)),
    }
}

// Match Node's TestContext.fullName. The same label may occur in two suites.
fn full_name(parent: &str, name: &str) -> Option<String> {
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
