//! `git clean`, `git rm` and `git mv` in the tree around a folder.
use super::{
    Removal,
    commands::{Checked, Turn, all, letters, mv, options},
    text::Word,
};
use std::path::{Path, PathBuf};

pub(super) fn moves(words: &[Word]) -> bool {
    let command = words.first().map(|word| word.text.as_str());
    matches!(command, Some("clean" | "rm" | "mv"))
}

/// Check one of them. Returns the names that it gives to what it moves.
pub(super) fn check(words: &[Word], turn: &Turn<'_>) -> Result<Vec<PathBuf>, Removal> {
    let (command, words) = words.split_first().ok_or(Removal::Unclear)?;
    if !own_tree(turn.folder()?) {
        return Err(Removal::Unclear);
    }
    match command.text.as_str() {
        "clean" => clean(words, turn).map(|()| Vec::new()),
        "rm" => {
            let (_, paths) = options(words, |option| {
                letters(option, "rfqn")
                    || matches!(
                        option,
                        "--cached" | "--force" | "--quiet" | "--dry-run" | "--ignore-unmatch"
                    )
            })?;
            are_literal(paths)?;
            all(paths, turn).map(|()| Vec::new())
        }
        "mv" => {
            let (_, paths) = options(words, |option| {
                letters(option, "fkvn") || matches!(option, "--force" | "--verbose" | "--dry-run")
            })?;
            are_literal(paths)?;
            mv(paths, turn)
        }
        _ => Err(Removal::Unclear),
    }
}

/// Git has patterns of its own, also in quotes.
fn are_literal(paths: &[Word]) -> Checked {
    let literal = |path: &Word| {
        path.pattern.is_none()
            && !path.text.starts_with('-')
            && !path.text.contains([':', '*', '?', '[', '\\'])
    };
    let literal = paths.iter().all(literal);
    literal.then_some(()).ok_or(Removal::Unclear)
}

fn clean(words: &[Word], turn: &Turn<'_>) -> Checked {
    let (given, paths) = options(words, |option| {
        letters(option, "fdxXnq") || matches!(option, "--force" | "--dry-run" | "--quiet")
    })?;
    let forced: usize = given
        .iter()
        .map(|option| match option.text.as_str() {
            "--force" => 1,
            text if text.starts_with("--") => 0,
            text => text.matches('f').count(),
        })
        .sum();
    // Forced twice it deletes other repositories as well.
    if forced > 1 {
        return Err(Removal::Unclear);
    }
    are_literal(paths)?;
    turn.places.may_change(turn.folder()?)?;
    turn.is_known(turn.folder()?)?;
    paths
        .iter()
        .try_for_each(|path| turn.target(&path.text).map(drop))
}

/// Whether Git works in the files around this folder and nowhere else.
fn own_tree(folder: &Path) -> bool {
    let elsewhere = ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"];
    if elsewhere
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return false;
    }
    let Some(git) = folder
        .ancestors()
        .map(|folder| folder.join(".git"))
        .find(|git| git.symlink_metadata().is_ok())
    else {
        return true;
    };
    if git.is_file() {
        return true;
    }
    let names_another = |line: &str| {
        // A setting can stand behind the name of its section.
        let setting = line.rsplit(']').next().unwrap_or(line).trim_start();
        setting.to_ascii_lowercase().starts_with("worktree")
    };
    std::fs::read_to_string(git.join("config"))
        .is_ok_and(|config| !config.lines().any(names_another))
}
