//! Line differences between two recorded versions: the numbers that
//! `git diff --numstat` shows and the text that `git diff` prints. A very
//! large rewrite gets an estimate instead of a long wait.
use super::Image;
use std::collections::HashMap;

const CELLS: usize = 8_000_000;
const CONTEXT: usize = 3;

pub(crate) struct Lines {
    remaining: usize,
}

impl Default for Lines {
    fn default() -> Self {
        Self { remaining: CELLS }
    }
}

impl Lines {
    /// Added and removed lines. None for binary content.
    pub(super) fn count(
        &mut self,
        old: Option<&Image>,
        new: Option<&Image>,
    ) -> Option<(usize, usize)> {
        let old = old.map_or(&[][..], |i| &i.bytes);
        let new = new.map_or(&[][..], |i| &i.bytes);
        self.between(old, new)
    }

    pub(crate) fn between(&mut self, old: &[u8], new: &[u8]) -> Option<(usize, usize)> {
        if old.contains(&0) || new.contains(&0) {
            return None;
        }
        let pair = Pair::new(old, new);
        let common = if pair.cells() > self.remaining {
            pair.shared()
        } else {
            self.remaining -= pair.cells();
            pair.table()[0] as usize
        };
        let (old, new) = pair.middle();
        Some((new.len() - common, old.len() - common))
    }
}

/// Whether two texts are versions of one file: most of the longer one is in
/// both of them. Two empty files have nothing in common.
pub(crate) fn alike(old: &[u8], new: &[u8]) -> bool {
    let most = |bytes: usize| bytes * 5 >= old.len().max(new.len()) * 3;
    if old.is_empty() || !most(old.len().min(new.len())) || old.contains(&0) || new.contains(&0) {
        return false;
    }
    let mut left: HashMap<&[u8], usize> = HashMap::new();
    for line in old.split_inclusive(|byte| *byte == b'\n') {
        *left.entry(line).or_default() += 1;
    }
    let both = new.split_inclusive(|byte| *byte == b'\n').filter(|line| {
        let count = left.get_mut(line).filter(|count| **count > 0);
        count.map(|count| *count -= 1).is_some()
    });
    most(both.map(<[u8]>::len).sum())
}

/// The text of `git diff` with three lines of context.
pub(crate) fn unified(path: &str, old: Option<&str>, new: Option<&str>) -> String {
    let (from, to) = (
        old.map_or("/dev/null".into(), |_| format!("a/{path}")),
        new.map_or("/dev/null".into(), |_| format!("b/{path}")),
    );
    let mut out = format!("--- {from}\n+++ {to}\n");
    let pair = Pair::new(
        old.unwrap_or_default().as_bytes(),
        new.unwrap_or_default().as_bytes(),
    );
    let edits = pair.edits();
    let mut shown = vec![false; edits.len()];
    for (i, _) in edits.iter().enumerate().filter(|(_, edit)| edit.0 != ' ') {
        let end = (i + CONTEXT + 1).min(edits.len());
        shown[i.saturating_sub(CONTEXT)..end].fill(true);
    }
    let (mut before, mut after, mut i) = (1, 1, 0);
    while i < edits.len() {
        let hunk = shown[i..].iter().take_while(|show| **show).count();
        let count = |other: char| {
            let rows = edits[i..i + hunk].iter();
            rows.filter(|edit| edit.0 != other).count()
        };
        let (removed, added) = (count('+'), count('-'));
        if hunk == 0 {
            // Outside of a hunk both sides are the same.
            before += 1;
            after += 1;
            i += 1;
            continue;
        }
        // An empty side starts at line zero.
        let start = |line: usize, count: usize| if count == 0 { line - 1 } else { line };
        out += &format!(
            "@@ -{},{removed} +{},{added} @@\n",
            start(before, removed),
            start(after, added)
        );
        for (mark, line) in &edits[i..i + hunk] {
            out.push(*mark);
            out += &String::from_utf8_lossy(line);
            if !line.ends_with(b"\n") {
                out += "\n\\ No newline at end of file\n";
            }
        }
        before += removed;
        after += added;
        i += hunk;
    }
    out
}

/// Two versions as numbered lines, with the common start and end set apart.
struct Pair<'a> {
    old: Vec<&'a [u8]>,
    new: Vec<&'a [u8]>,
    ids: (Vec<usize>, Vec<usize>),
    head: usize,
    tail: usize,
}

impl<'a> Pair<'a> {
    fn new(old: &'a [u8], new: &'a [u8]) -> Self {
        let mut known = HashMap::new();
        let mut number = |text: &'a [u8]| -> (Vec<&'a [u8]>, Vec<usize>) {
            text.split_inclusive(|byte| *byte == b'\n')
                .map(|line| {
                    let next = known.len();
                    (line, *known.entry(line).or_insert(next))
                })
                .unzip()
        };
        let ((old, a), (new, b)) = (number(old), number(new));
        let same = |pair: &(&usize, &usize)| pair.0 == pair.1;
        let head = a.iter().zip(&b).take_while(same).count();
        let tail = a[head..]
            .iter()
            .rev()
            .zip(b[head..].iter().rev())
            .take_while(same)
            .count();
        Self {
            old,
            new,
            ids: (a, b),
            head,
            tail,
        }
    }

    fn middle(&self) -> (&[usize], &[usize]) {
        let (a, b) = &self.ids;
        (
            &a[self.head..a.len() - self.tail],
            &b[self.head..b.len() - self.tail],
        )
    }

    fn cells(&self) -> usize {
        let (old, new) = self.middle();
        (old.len() + 1).saturating_mul(new.len() + 1)
    }

    /// The longest common subsequence from each pair of positions on.
    fn table(&self) -> Vec<u32> {
        let (old, new) = self.middle();
        let width = new.len() + 1;
        let mut table = vec![0; (old.len() + 1) * width];
        for i in (0..old.len()).rev() {
            for j in (0..new.len()).rev() {
                let at = i * width + j;
                table[at] = if old[i] == new[j] {
                    table[at + width + 1] + 1
                } else {
                    table[at + width].max(table[at + 1])
                };
            }
        }
        table
    }

    /// Lines both sides have, wherever they stand.
    fn shared(&self) -> usize {
        let (old, new) = self.middle();
        let mut counts = HashMap::new();
        for line in old {
            *counts.entry(line).or_insert(0usize) += 1;
        }
        new.iter()
            .filter(|line| {
                counts.get_mut(line).is_some_and(|count| {
                    let found = *count > 0;
                    *count -= usize::from(found);
                    found
                })
            })
            .count()
    }

    fn edits(&self) -> Vec<(char, &'a [u8])> {
        let (old, new) = self.middle();
        let table = (self.cells() <= CELLS).then(|| self.table());
        let width = new.len() + 1;
        let mut edits: Vec<_> = self.old[..self.head].iter().map(|l| (' ', *l)).collect();
        let (mut i, mut j) = (0, 0);
        while i < old.len() || j < new.len() {
            let (from, to) = (self.head + i, self.head + j);
            let same = table.is_some() && old.get(i).is_some() && old.get(i) == new.get(j);
            let remove = j == new.len()
                || i < old.len()
                    && table
                        .as_ref()
                        .is_none_or(|table| table[(i + 1) * width + j] >= table[i * width + j + 1]);
            if same {
                edits.push((' ', self.old[from]));
            } else if remove {
                edits.push(('-', self.old[from]));
            } else {
                edits.push(('+', self.new[to]));
            }
            i += usize::from(same || remove);
            j += usize::from(same || !remove);
        }
        let tail = &self.old[self.old.len() - self.tail..];
        edits.extend(tail.iter().map(|line| (' ', *line)));
        edits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(counter: &mut Lines, old: &str, new: &str) -> Option<(usize, usize)> {
        let image = |text: &str| Image {
            mode: 0o644,
            bytes: text.into(),
        };
        counter.count(Some(&image(old)), Some(&image(new)))
    }

    #[test]
    fn counts_match_a_line_diff() {
        let mut counter = Lines::default();
        for (old, new, expected) in [
            ("a\nb\nc\n", "a\nx\nc\n", (1, 1)),
            ("a\nb\n", "a\nb\nc\nd\n", (2, 0)),
            ("a\nb\nc\nd\n", "b\nc\nz\nd\na\n", (2, 1)),
            ("", "\n", (1, 0)),
            ("a", "a\n", (1, 1)),
            ("same\n", "same\n", (0, 0)),
        ] {
            assert_eq!(count(&mut counter, old, new), Some(expected), "{old:?}");
        }
        assert_eq!(count(&mut counter, "a\0", "b"), None);
        assert_eq!(counter.count(None, None), Some((0, 0)));
        assert_eq!(
            count(&mut Lines { remaining: 3 }, "a\nb\nc\n", "c\nx\na\n"),
            Some((1, 1))
        );
    }

    #[test]
    fn a_unified_diff_reads_like_git() {
        let old: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let new = old
            .replace("line 2\n", "line two\n")
            .replace("line 18\n", "line 18\nextra\n");
        assert_eq!(
            unified("a.txt", Some(&old), Some(&new)),
            "--- a/a.txt\n+++ b/a.txt\n@@ -1,5 +1,5 @@\n line 1\n-line 2\n+line two\n line 3\n line 4\n line 5\n\
             @@ -16,5 +16,6 @@\n line 16\n line 17\n line 18\n+extra\n line 19\n line 20\n"
        );
        assert_eq!(
            unified("n", None, Some("x")),
            "--- /dev/null\n+++ b/n\n@@ -0,0 +1,1 @@\n+x\n\\ No newline at end of file\n"
        );
        assert_eq!(
            unified("n", Some("x\n"), None),
            "--- a/n\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-x\n"
        );
    }
}
