//! `find` with folders in front, the usual tests and `-delete`.
use super::{Removal, commands::Turn, text::Word};
use std::path::Path;

/// What the files of Git end with.
const OF_GIT: [&str; 10] = [
    "pack", "idx", "rev", "keep", "bitmap", "graph", "lock", "sample", "promisor", "mtimes",
];

pub(super) fn check(words: &[Word], turn: &Turn<'_>) -> Result<(), Removal> {
    let unclear = Err(Removal::Unclear);
    let is_test = |word: &Word| word.text.starts_with('-') || word.text == "!";
    let folders = words.iter().take_while(|word| !is_test(word)).count();
    let (folders, tests) = words.split_at(folders);
    if folders.is_empty() || words.iter().any(|word| word.pattern.is_some()) {
        return unclear;
    }
    let (mut deletes, mut narrow, mut not) = (false, false, false);
    // Whether the tests leave out what Git keeps in the folder.
    let mut spares = false;
    let mut tests = tests.iter().map(|word| word.text.as_str());
    while let Some(test) = tests.next() {
        let negated = std::mem::take(&mut not);
        match test {
            "!" | "-not" if !negated => not = true,
            "-delete" if !negated && !deletes => deletes = true,
            "-print" if !negated => (),
            "-empty" => narrow |= !negated,
            "-name" | "-iname" | "-path" | "-ipath" | "-wholename" => {
                let Some(pattern) = tests.next().filter(|text| is_pattern(text)) else {
                    return unclear;
                };
                if deletes {
                    // What stands behind the deletion does not limit it.
                    return unclear;
                }
                let names = matches!(test, "-name" | "-iname");
                let history = pattern.to_ascii_lowercase().contains(".git/");
                if history && !negated {
                    return Err(Removal::Whole);
                }
                spares |= match negated {
                    true => matches!(pattern, "./.git/*" | "*/.git/*"),
                    false if names => is_other_kind(pattern),
                    false => is_elsewhere(pattern),
                };
                narrow |= !negated && pattern.contains(char::is_alphanumeric);
            }
            "-type" if tests.next().is_some_and(|kind| "fdlsp".contains(kind)) => (),
            "-maxdepth" | "-mindepth" if !negated => {
                let count = tests.next().and_then(|text| text.parse::<u32>().ok());
                if count.is_none() {
                    return unclear;
                }
            }
            "-mtime" | "-mmin" | "-ctime" | "-cmin" | "-atime" | "-amin" | "-size"
                if tests.next().is_some_and(is_amount) => {}
            _ => return unclear,
        }
        if deletes && !matches!(test, "-delete" | "-print") {
            return unclear;
        }
    }
    if not {
        return unclear;
    }
    if !deletes {
        return Ok(());
    }
    folders.iter().try_for_each(|folder| {
        let place = turn.places.find(turn.folder()?, &folder.text, true)?;
        turn.is_known(&place)?;
        if !narrow {
            return turn.places.may_go(&place);
        }
        // It takes some files, and the folder itself is not one of them.
        turn.places.may_change(&place)?;
        let history = place.join(".git").symlink_metadata().is_ok();
        (spares || !history).then_some(()).ok_or(Removal::Whole)
    })
}

/// Whether a name says with its last letters that it is no file of Git.
fn is_other_kind(name: &str) -> bool {
    let kind = Path::new(name).extension().and_then(|kind| kind.to_str());
    let kind = kind.or(name.strip_prefix('.'));
    kind.is_some_and(|kind| {
        let kind = kind.to_ascii_lowercase();
        let plain = |c: char| c.is_ascii_alphanumeric() || "_-~".contains(c);
        kind != "git" && kind.chars().all(plain) && !OF_GIT.contains(&kind.as_str())
    })
}

/// Whether a path starts with another folder than the one of Git.
fn is_elsewhere(path: &str) -> bool {
    let first = path
        .strip_prefix("./")
        .and_then(|path| path.split('/').next());
    first.is_some_and(|first| {
        !first.contains(['*', '?']) && !first.is_empty() && !first.eq_ignore_ascii_case(".git")
    })
}

fn is_pattern(text: &str) -> bool {
    !text.is_empty() && !text.contains(['[', '\\'])
}

fn is_amount(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let digits = digits.strip_suffix(|c: char| c.is_ascii_alphabetic());
    let digits = digits.unwrap_or(text.trim_start_matches(['+', '-']));
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}
