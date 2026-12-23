//! The names that runners give to the tests that did not pass. A test in a file
//! is named with its file, because the same name can occur in another one.
use std::collections::{BTreeSet, HashMap};

/// What the tree of the spec reporter shows.
#[derive(Default)]
pub(super) struct Tree {
    /// Failed tests without a failed child.
    pub(super) failed: Vec<String>,
    pub(super) skipped: Vec<String>,
    /// Every entry that failed, and every one that is left out or to do. Groups
    /// are among them, and entries without a place in the tree.
    pub(super) failures: usize,
    pub(super) skips: usize,
}

pub(super) fn spec(lines: &[&str]) -> Tree {
    let mut tree = Tree::default();
    let mut groups: Vec<(&str, usize)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut previous = "";
    for line in lines {
        // The run before this one lists its failures behind its totals.
        let listed = std::mem::replace(&mut previous, line).starts_with("test at ");
        if listed {
            continue;
        }
        let Some((level, sign, rest)) = spec_line(line) else {
            continue;
        };
        if sign == '▶' {
            groups.truncate(level.unwrap_or(groups.len()));
            groups.push((rest, tree.failures));
            continue;
        }
        let Some((name, to_do)) = spec_entry(rest) else {
            continue;
        };
        let left_out = to_do || sign == '﹣';
        let failures = tree.failures;
        tree.skips += usize::from(left_out);
        tree.failures += usize::from(sign == '✖' && !left_out);
        // It is a test of the open group or the end of that group.
        let ends = groups.last().is_some_and(|group| group.0 == name);
        let level = level.unwrap_or(groups.len() - usize::from(ends));
        if level > groups.len() {
            continue;
        }
        // A group is closed by a line with its own name.
        let closed = groups
            .get(level)
            .filter(|group| group.0 == name)
            .map(|group| group.1);
        groups.truncate(level);
        let path = groups.iter().map(|group| group.0).chain([name]);
        let path = path.collect::<Vec<_>>().join(" > ");
        *seen.entry(path.clone()).or_default() += 1;
        if left_out {
            tree.skipped.push(path);
        } else if tree.failures > failures && closed.is_none_or(|before| before == failures) {
            tree.failed.push(path);
        }
    }
    // A name that fits two tests names none.
    let single = |names: &mut Vec<String>| {
        if names.iter().any(|name| seen[name] > 1) {
            names.clear();
        }
    };
    single(&mut tree.failed);
    single(&mut tree.skipped);
    tree
}

/// The level, the sign and the rest of a line of the tree. Text that a test
/// prints without a line break stands in front of all that and hides the level.
fn spec_line(line: &str) -> Option<(Option<usize>, char, &str)> {
    let (at, sign) = line
        .char_indices()
        .rfind(|(_, c)| matches!(c, '▶' | '✔' | '✖' | '﹣'))?;
    let rest = line[at + sign.len_utf8()..].strip_prefix(' ')?;
    let indented = line[..at].bytes().all(|b| b == b' ');
    Some((indented.then_some(at / 2), sign, rest))
}

// `name (1.5ms)`, with a reason behind it when the test is left out or to do.
fn spec_entry(text: &str) -> Option<(&str, bool)> {
    let end = text.rfind("ms)")?;
    let rest = &text[end + 3..];
    let start = text[..end].rfind(" (")?;
    super::duration(&text[start + 2..end])?;
    (rest.is_empty() || rest.starts_with(" # ")).then_some((&text[..start], !rest.is_empty()))
}

#[derive(Default)]
pub(super) struct Failures {
    pub(super) names: Vec<String>,
    /// Files that could not be loaded. No total counts them.
    pub(super) files: usize,
}

/// Jest prints ` ● suite › test` below `FAIL file`, and at the end of a long run
/// once more. Vitest prints ` FAIL  file > suite > test`.
pub(super) fn javascript(lines: &[&str]) -> Failures {
    let mut names = BTreeSet::new();
    let mut files = BTreeSet::new();
    let mut file = "";
    for line in lines {
        if let Some(name) = line.strip_prefix(" FAIL  ") {
            if name.ends_with(" ]") {
                files.insert(name.to_owned());
            }
            names.insert(name.trim_end().to_owned());
        } else if let Some(rest) = line.strip_prefix("FAIL ") {
            file = rest.split(" (").next().unwrap_or(rest).trim();
        } else if let Some(title) = line
            .strip_prefix("  ● ")
            .filter(|title| *title != "Console")
        {
            let name = format!("{file}: {title}");
            if title == "Test suite failed to run" {
                files.insert(name.clone());
            }
            names.insert(name);
        }
    }
    Failures {
        names: names.into_iter().collect(),
        files: files.len(),
    }
}

/// Mocha numbers its failures: `  1) suite`, then the titles below it, the last
/// one with a colon.
pub(super) fn mocha(lines: &[&str], count: usize) -> Vec<String> {
    let mut names = Vec::new();
    let mut lines = lines.iter();
    while names.len() < count {
        let mark = format!("  {}) ", names.len() + 1);
        let Some(first) = lines.find_map(|line| line.strip_prefix(mark.as_str())) else {
            break;
        };
        let mut titles = vec![first.trim()];
        while !titles.last().is_some_and(|title| title.ends_with(':')) && titles.len() < 16 {
            let Some(title) = lines.next() else {
                return Vec::new();
            };
            titles.push(title.trim());
        }
        names.push(titles.join(" > ").trim_end_matches(':').to_owned());
    }
    names
}

/// `FAILED tests/test_a.py::test_old - assert 1 == 2`, or `ERROR` when a test or
/// its file could not start.
pub(super) fn pytest(lines: &[&str]) -> Vec<String> {
    let entry = |line: &&str| {
        let (name, note) = match line.strip_prefix("FAILED ") {
            Some(rest) => (rest, ""),
            None => (line.strip_prefix("ERROR ")?, " (error)"),
        };
        let name = name.split(" - ").next().unwrap_or(name).trim_end();
        Some(format!("{name}{note}"))
    };
    let start = lines
        .iter()
        .rposition(|line| line.contains(" short test summary info "));
    let lines = start.map_or(&[][..], |start| &lines[start..]);
    lines.iter().filter_map(entry).collect()
}

#[derive(Default)]
pub(super) struct Unpassed {
    pub(super) skipped: Vec<String>,
    pub(super) failed: Vec<String>,
}

/// Bun prints `(fail) suite > test [0.08ms]` below `file:`.
pub(super) fn bun(lines: &[&str]) -> Unpassed {
    let mut tests = Unpassed::default();
    let mut file = "";
    for line in lines {
        let (list, entry) = match line.split_once(") ") {
            Some(("(fail", entry)) => (&mut tests.failed, entry),
            Some(("(skip" | "(todo", entry)) => (&mut tests.skipped, entry),
            _ => {
                if let Some(path) = line.strip_suffix(':').filter(|path| !path.contains(' ')) {
                    file = path;
                }
                continue;
            }
        };
        let name = match entry.rsplit_once(" [") {
            Some((name, time)) if time.ends_with("s]") => name,
            _ => entry,
        };
        list.push(format!("{file}: {name}"));
    }
    tests
}

/// The tests that passed: a dot for each of them, or a line that ends with "ok".
pub(super) fn unittest_passes(lines: &[&str]) -> usize {
    let passes = |line: &&str| match line.bytes().all(|b| b".sxuFE".contains(&b)) {
        true => line.bytes().filter(|b| *b == b'.').count(),
        false => usize::from(line.ends_with(" ... ok")),
    };
    lines.iter().map(passes).sum()
}

/// `FAIL: test_old (tests.test_a.A.test_old)` below a double line.
pub(super) fn unittest(lines: &[&str]) -> Vec<String> {
    let entry = |pair: &[&str]| {
        let name = pair[1]
            .strip_prefix("FAIL: ")
            .or_else(|| pair[1].strip_prefix("ERROR: "))?;
        pair[0].starts_with("=====").then(|| name.to_owned())
    };
    lines.windows(2).filter_map(entry).collect()
}
