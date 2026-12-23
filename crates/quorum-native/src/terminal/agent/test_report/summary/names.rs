//! The names that runners give to the tests that did not pass. A test in a file
//! is named with its file, because the same name can occur in another one.
use std::collections::{BTreeSet, HashMap};

/// What the tree of the spec reporter shows.
#[derive(Default)]
pub(super) struct Tree {
    /// Failed tests without a failed child.
    pub(super) failed: Vec<String>,
    pub(super) skipped: Vec<String>,
    /// Every failed entry, groups included.
    pub(super) failures: usize,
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
        let text = line.trim_start_matches(' ');
        let level = (line.len() - text.len()) / 2;
        let Some((sign, rest)) = text.split_once(' ') else {
            continue;
        };
        if sign == "▶" {
            groups.truncate(level);
            groups.push((rest, tree.failures));
            continue;
        }
        let Some((name, to_do)) = spec_entry(rest).filter(|_| level <= groups.len()) else {
            continue;
        };
        // A group is closed by a line with its own name.
        let closed = groups
            .get(level)
            .filter(|group| group.0 == name)
            .map(|group| group.1);
        groups.truncate(level);
        let path = groups.iter().map(|group| group.0).chain([name]);
        let path = path.collect::<Vec<_>>().join(" > ");
        *seen.entry(path.clone()).or_default() += 1;
        match sign {
            "﹣" => tree.skipped.push(path),
            "✔" | "✖" if to_do => tree.skipped.push(path),
            "✖" => {
                if closed.is_none_or(|failures| failures == tree.failures) {
                    tree.failed.push(path);
                }
                tree.failures += 1;
            }
            _ => {}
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
