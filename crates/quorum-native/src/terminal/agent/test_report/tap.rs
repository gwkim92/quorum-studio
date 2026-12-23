//! Reads the Test Anything Protocol. Reports of Node keep the full name of each
//! test. Other producers only have flat points and a plan.
use super::{Counters, Outcome, Report, digits};
use std::iter::Peekable;

/// Adds every report in these lines and returns the lines outside of them.
pub(super) fn read<'a>(lines: &[&'a str], report: &mut Report) -> Vec<&'a str> {
    let mut outside = Vec::new();
    let mut rest = lines;
    while let Some(start) = rest.iter().position(|line| is_header(line)) {
        flat_or_text(&rest[..start], report, &mut outside);
        rest = &rest[start + 1..];
        let next = rest.iter().position(|line| is_header(line));
        let (document, after) = rest.split_at(next.unwrap_or(rest.len()));
        let used = tree(document, report).unwrap_or_else(|| flat(document, report));
        flat_or_text(&document[used..], report, &mut outside);
        rest = after;
    }
    flat_or_text(rest, report, &mut outside);
    outside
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

// Older producers send no header. Without a plan a marker is a fragment.
fn flat_or_text<'a>(lines: &[&'a str], report: &mut Report, outside: &mut Vec<&'a str>) {
    let used = if lines.iter().any(|line| is_plan(line)) {
        flat(lines, report)
    } else {
        report.damaged |= lines.iter().any(|line| is_marker(line));
        0
    };
    outside.extend(&lines[used..]);
}

/// Points at the left margin and their plan. Returns the lines that it used.
fn flat(lines: &[&str], report: &mut Report) -> usize {
    let mut own = Report::default();
    let mut plan = None;
    let mut used = 0;
    let mut whole = true;
    for (index, line) in lines.iter().enumerate() {
        if is_plan(line) {
            let count = line[3..]
                .split(' ')
                .next()
                .and_then(|n| n.parse::<usize>().ok());
            whole &= plan.replace(count).is_none();
        } else if let Some((name, outcome)) = flat_point(line, own.len() + 1) {
            own.record(name, outcome);
        } else if !line.starts_with('#') {
            whole &= !line.starts_with("Bail out!");
            continue;
        }
        used = index + 1;
    }
    // Node ends its reports with counters. Points alone are half of one.
    let node = |line: &&str| line.starts_with("# Subtest: ") || line.starts_with("# cancelled ");
    if whole && plan == Some(Some(own.len())) && !lines.iter().any(node) {
        report.merge("tap", own);
    } else {
        report.damaged = true;
    }
    used
}

fn flat_point(line: &str, ordinal: usize) -> Option<(String, Outcome)> {
    let (passed, rest) = match line.strip_prefix("not ok") {
        Some(rest) => (false, rest),
        None => (true, line.strip_prefix("ok")?),
    };
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let rest = rest.trim();
    let (number, text) = rest.split_once(' ').unwrap_or((rest, ""));
    let text = if digits(number) {
        (number == ordinal.to_string()).then_some(text)?
    } else {
        rest
    };
    let text = text.trim_start_matches("- ");
    let (name, flag) = text.split_once(" # ").unwrap_or((text, ""));
    let flag = flag.to_ascii_uppercase();
    let outcome = if flag.starts_with("SKIP") || flag.starts_with("TODO") {
        Outcome::Skip
    } else if passed {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    Some((name.trim().to_owned(), outcome))
}

/// One whole report of Node with all of its names.
pub(super) fn document(text: &str) -> Option<Report> {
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

/// A report of Node up to its counters, or nothing if it has none. The names
/// are lost when the tree and the counters disagree.
fn tree(lines: &[&str], report: &mut Report) -> Option<usize> {
    let (start, (counters, length)) = (0..lines.len())
        .rev()
        .filter(|&i| lines[i].starts_with("# tests "))
        .find_map(|i| Some((i, Counters::read(&lines[i..], "# ")?)))?;
    let bailed = lines[..start]
        .iter()
        .any(|line| line.starts_with("Bail out!"));
    match (points(&lines[..start], &counters), counters.total()) {
        _ if bailed => report.damaged = true,
        (Some(own), _) => report.merge("tap", own),
        (None, Some(total)) => report.totals("tap", total),
        (None, None) => report.damaged = true,
    }
    Some(start + length)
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
    // Groups that were skipped as a whole. Node does not count their tests.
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
                if failed != child_failed || nested && skipped {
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
