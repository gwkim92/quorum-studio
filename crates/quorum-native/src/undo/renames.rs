//! A file with another name is a deleted one and a new one to Git and to the
//! records. Whoever looks at a list wants to see one file.
use super::lines::alike;

/// Every file is held against every other one, so only short lists are.
const COMPARED: usize = 400;

/// A file that is gone, or a new one, with its content.
pub(crate) type Side<'a> = (&'a str, &'a [u8]);

/// Which of the new files each of the others became, and whether nothing but
/// the name is different. Files with the same content come first, and among
/// several of them the one that kept the last part of its name.
pub(crate) fn renames(gone: &[Side<'_>], new: &[Side<'_>]) -> Vec<(usize, usize, bool)> {
    let mut found: Vec<(usize, usize, bool)> = Vec::new();
    for (same, named) in [(true, true), (true, false), (false, true), (false, false)] {
        let left = (gone.len() - found.len()) * (new.len() - found.len());
        if !same && left > COMPARED {
            break;
        }
        for (i, (old, before)) in gone.iter().enumerate() {
            if found.iter().any(|pair| pair.0 == i) {
                continue;
            }
            let at = new.iter().enumerate().position(|(j, (path, after))| {
                let kept = if named {
                    last(old) == last(path)
                } else {
                    same || kind(old) == kind(path)
                };
                kept && !found.iter().any(|pair| pair.1 == j)
                    && if same {
                        !before.is_empty() && before == after
                    } else {
                        alike(before, after)
                    }
            });
            if let Some(j) = at {
                found.push((i, j, same));
            }
        }
    }
    found
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn kind(path: &str) -> &str {
    last(path).rsplit_once('.').map_or("", |(_, kind)| kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_file_is_found_even_if_a_line_changed() {
        let guide = "# Guide\n\nHow to use it.\n\n1. Pick a name\n2. Set the value\n";
        let edited = guide.replace("Set the value", "Set a value");
        let pairs = |gone: &[(&str, &str)], new: &[(&str, &str)]| {
            let [gone, new] = [gone, new].map(|list| {
                let sides = list.iter().map(|(path, text)| (*path, text.as_bytes()));
                sides.collect::<Vec<Side<'_>>>()
            });
            renames(&gone, &new)
        };
        let old = [("docs/old.md", guide)];
        assert_eq!(pairs(&old, &[("docs/new.md", guide)]), [(0, 0, true)]);
        assert_eq!(pairs(&old, &[("docs/new.md", &edited)]), [(0, 0, false)]);
        // The same content is a better match than a similar one, and the same
        // name a better one than another.
        let several = [
            ("a.md", edited.as_str()),
            ("b.md", guide),
            ("lib/old.md", guide),
        ];
        assert_eq!(pairs(&old, &several), [(0, 2, true)]);
        // Neither of these is the old file.
        for (path, text) in [
            ("docs/new.js", edited.as_str()),
            ("new.md", "# Other\n"),
            ("e.md", ""),
        ] {
            assert_eq!(pairs(&old, &[(path, text)]), [], "{path}");
        }
        assert_eq!(pairs(&[("a", "")], &[("b", "")]), []);
        assert_eq!(pairs(&[("a", "x\0")], &[("b", "x\0y")]), []);
    }
}
