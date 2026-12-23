//! Reads the reports of other producers. A subtest is a report of its own,
//! indented in front of the point that sums it up. Nobody marks what a test
//! prints, so a line that does not fit leaves the whole report open.
use super::super::Counts;
use super::*;

const INDENT: usize = 4;
const DEPTH: usize = 16;

/// Adds the reports in these lines and passes on the lines outside of them.
pub(super) fn read<'a>(lines: &[&'a str], report: &mut Report, outside: &mut Vec<&'a str>) {
    let mut reading = Reading::default();
    let mut lines = lines.iter().copied();
    let mut whole = true;
    while let Some(line) = lines.next() {
        let (indent, text) = indented(line);
        if text == "---" && reading.details(indent) {
            whole &= skip_details(&mut lines, indent);
        } else if let Some(line) = Line::of(text) {
            whole &= reading.line(indent, line).is_some();
        } else {
            outside.push(line);
        }
    }
    match reading.finish().filter(|_| whole) {
        Some(own) => report.merge("tap", own),
        None => report.damaged = true,
    }
}

fn indented(line: &str) -> (usize, &str) {
    let text = line.trim_start_matches(' ');
    (line.len() - text.len(), text)
}

/// Details have an end of their own. A line that is not indented like them is
/// none of them, and the test that printed their start hides it.
fn skip_details<'a>(lines: &mut impl Iterator<Item = &'a str>, start: usize) -> bool {
    lines
        .map(indented)
        .find(|&(indent, text)| indent < start || (indent, text) == (start, "..."))
        .is_some_and(|(indent, _)| indent == start)
}

enum Line<'a> {
    Plan {
        count: usize,
        skipped: bool,
    },
    Point {
        passed: bool,
        text: &'a str,
    },
    Subtest,
    /// A test that was left out without a point.
    LeftOut(&'a str),
    /// One of the totals of the producer.
    Total(&'a str, usize),
    BailOut,
}

impl<'a> Line<'a> {
    fn of(text: &'a str) -> Option<Self> {
        if is_plan(text) {
            let (count, rest) = text[3..].split_once(' ').unwrap_or((&text[3..], ""));
            let count = count.parse().ok()?;
            let skipped = directive(rest).1;
            return Some(Self::Plan { count, skipped });
        }
        if let Some((passed, text)) = verdict(text) {
            // "ok" without a number is a message of another program.
            let numbered = digits(text.split(' ').next().unwrap_or_default());
            let point = numbered || !passed || directive(text).1;
            return point.then_some(Self::Point { passed, text });
        }
        if text.starts_with("Bail out!") {
            return Some(Self::BailOut);
        }
        let comment = text.strip_prefix("# ")?;
        if comment.starts_with("Subtest: ") {
            return Some(Self::Subtest);
        }
        let (word, rest) = comment.split_once(' ')?;
        let rest = rest.trim();
        match (word, rest.parse()) {
            ("tests" | "fail" | "cancelled" | "skip" | "skipped" | "todo", Ok(count)) => {
                Some(Self::Total(word, count))
            }
            ("SKIP" | "TODO", _) => Some(Self::LeftOut(rest)),
            _ => None,
        }
    }
}

/// One report while it is read.
#[derive(Default)]
struct Document {
    tests: Vec<(String, Outcome)>,
    points: usize,
    plan: Option<usize>,
    // The plan says that nothing ran.
    skipped: bool,
    // A subtest was announced, so its report has to follow.
    announced: bool,
    // What the producer itself counted.
    total: usize,
    counted: Counts,
}

impl Document {
    fn complete(&self) -> bool {
        self.plan == Some(self.points) && !self.announced
    }

    /// Whether the report shows everything that its producer counted.
    fn shows_all(&self) -> bool {
        let count = |wanted: fn(&Outcome) -> bool| {
            let tests = self.tests.iter();
            tests.filter(|(_, outcome)| wanted(outcome)).count()
        };
        self.total <= self.points
            && self.counted.failed <= count(|o| matches!(o, Outcome::Fail))
            && self.counted.skipped <= count(|o| matches!(o, Outcome::Skip))
    }

    fn total(&mut self, word: &str, count: usize) {
        match word {
            "tests" => self.total += count,
            "fail" | "cancelled" => self.counted.failed += count,
            _ => self.counted.skipped += count,
        }
    }

    fn point(&mut self, passed: bool, text: &str, inner: Option<Self>) -> Option<()> {
        let (number, rest) = text.split_once(' ').unwrap_or((text, ""));
        let text = if digits(number) {
            (number.parse() == Ok(self.points + 1)).then_some(rest)?
        } else {
            text
        };
        let (name, flagged) = directive(text.strip_prefix("- ").unwrap_or(text));
        self.points += 1;
        // Node announces every test. Without its counters the report is cut.
        if std::mem::take(&mut self.announced) && inner.is_none() {
            return None;
        }
        let inner = inner.unwrap_or_default();
        let result = judged(passed, flagged || inner.skipped);
        // The tests inside say more than the point that sums them up.
        let failed = |(_, outcome): &(String, Outcome)| matches!(outcome, Outcome::Fail);
        let explained = match result {
            Outcome::Pass => !inner.tests.is_empty(),
            Outcome::Fail => inner.tests.iter().any(failed),
            Outcome::Skip => false,
        };
        if !explained {
            self.tests.push((name.to_owned(), result));
        }
        for (test, mut outcome) in inner.tests {
            if flagged && matches!(outcome, Outcome::Fail) {
                outcome = Outcome::Skip;
            }
            self.tests.push((format!("{name} > {test}"), outcome));
        }
        self.counted.add(&inner.counted);
        Some(())
    }
}

/// The reports that are open, each inside of the one before it.
struct Reading {
    open: Vec<Document>,
    closed: Vec<Document>,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            open: vec![Document::default()],
            closed: Vec::new(),
        }
    }
}

impl Reading {
    // Details stand two columns behind their point.
    fn details(&self, indent: usize) -> bool {
        indent % INDENT == 2 && indent / INDENT < self.open.len()
    }

    fn line(&mut self, indent: usize, line: Line<'_>) -> Option<()> {
        let level = indent / INDENT;
        if indent % INDENT != 0 || level > self.open.len() || level > DEPTH {
            return None;
        }
        let first = level == self.open.len();
        if first {
            self.open.push(Document::default());
        }
        let deeper = self.open.len() - level - 1;
        match line {
            Line::BailOut => return None,
            Line::Total(word, count) => self.open[level].total(word, count),
            // It stands in front of the report or is its first line.
            Line::Subtest if deeper == 0 => self.open[level].announced = !first,
            Line::LeftOut(name) => {
                let test = (name.to_owned(), Outcome::Skip);
                self.open[level].tests.push(test);
            }
            Line::Plan { count, skipped } if deeper == 0 => {
                self.next_report(level, true)?;
                let document = &mut self.open[level];
                document.plan = Some(count);
                document.skipped = skipped;
            }
            Line::Point { passed, text } if deeper <= 1 => {
                let inner = (deeper == 1).then(|| self.open.pop()).flatten();
                if inner.as_ref().is_some_and(|inner| !inner.complete()) {
                    return None;
                }
                self.next_report(level, false)?;
                self.open[level].point(passed, text, inner)?;
            }
            _ => return None,
        }
        Some(())
    }

    // A script can run several producers one after another.
    fn next_report(&mut self, level: usize, plan: bool) -> Option<()> {
        let current = &mut self.open[level];
        let ended = current.complete() && (plan || current.points > 0 || current.skipped);
        if ended && level == 0 {
            self.closed.push(std::mem::take(current));
        } else if plan && current.plan.is_some() {
            return None;
        }
        Some(())
    }

    fn finish(mut self) -> Option<Report> {
        // A subtest without its point.
        if self.open.len() > 1 {
            return None;
        }
        self.closed.append(&mut self.open);
        let mut report = Report::default();
        for document in self.closed {
            if !document.complete() || !document.shows_all() {
                return None;
            }
            if document.skipped {
                report.count(1, Outcome::Skip);
            }
            for (name, outcome) in document.tests {
                report.record(name, outcome);
            }
        }
        Some(report)
    }
}
