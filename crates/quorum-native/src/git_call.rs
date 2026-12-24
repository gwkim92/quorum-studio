//! What goes along with every Git command, whoever asks for it. A project can
//! come from anywhere. Nobody may start one of its programs just by looking at
//! it, neither one that its settings name nor one of a repository inside it.
//! Each place that starts Git passes its arguments through here.
use crate::{Result, tools};
use std::{collections::BTreeSet, path::Path};

const GIT: &str = "GIT";
/// Ahead of the command.
const SETTINGS: &[&str] = &[
    "--no-pager",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
    "-c",
    "core.quotePath=false",
    "-c",
    "submodule.recurse=false",
    "-c",
    "status.submoduleSummary=false",
    "-c",
    "log.showSignature=false",
];

/// Right behind the command. With `dirty`, Git takes a repository inside the
/// project for its present commit. Otherwise it starts a status in there, with
/// the settings of that repository. What changed inside is asked separately,
/// in the repository itself.
fn manners(command: &str) -> &'static [&'static str] {
    match command {
        "status" => &["--ignore-submodules=dirty"],
        "diff" | "diff-files" | "diff-index" | "diff-tree" | "log" | "show" => &[
            "--ignore-submodules=dirty",
            // Otherwise a setting can ask for the changes in there.
            "--submodule=short",
            "--no-ext-diff",
            "--no-textconv",
        ],
        _ => &[],
    }
}

/// Whether Git may read files on the disk to compare them.
fn compares(command: &str) -> bool {
    matches!(command, "status" | "diff" | "diff-files" | "diff-index")
}

/// A caller can be stricter, never more generous.
fn generous(arg: &str) -> bool {
    matches!(
        arg,
        "--ext-diff" | "--textconv" | "--ignore-submodules=none" | "--ignore-submodules=untracked"
    ) || arg.starts_with("--submodule")
}

/// The place of the command behind the general options.
fn command(args: &[&str]) -> Option<usize> {
    let mut at = 0;
    loop {
        match *args.get(at)? {
            "-c" | "-C" => at += 2,
            option if option.starts_with('-') => at += 1,
            _ => return Some(at),
        }
    }
}

pub(crate) fn complete(args: &[&str]) -> Vec<String> {
    let at = command(args).unwrap_or(args.len());
    let (general, rest) = args.split_at(at);
    let mut all: Vec<_> = [SETTINGS, general].concat();
    if let Some((command, rest)) = rest.split_first() {
        let paths = rest.iter().position(|arg| *arg == "--");
        let (options, paths) = rest.split_at(paths.unwrap_or(rest.len()));
        let manners = manners(command);
        all.push(command);
        all.extend(manners);
        all.extend(
            options
                .iter()
                .filter(|arg| manners.is_empty() || !generous(arg)),
        );
        all.extend(paths);
    }
    all.into_iter().map(str::to_owned).collect()
}

/// The same for a command that only reads. Files that a filter program of the
/// project manages, such as those of Git LFS, are compared without it. One that
/// Git has to read then counts as changed: rather one name too many than a
/// program nobody asked for.
pub(crate) async fn reading(project: &Path, args: &[&str]) -> Result<Vec<String>> {
    let looks = command(args).is_some_and(|at| compares(args[at]));
    let mut all = if looks {
        unfiltered(project).await?
    } else {
        Vec::new()
    };
    all.extend(complete(args));
    Ok(all)
}

async fn unfiltered(project: &Path) -> Result<Vec<String>> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let list = complete(&["config", "--name-only", "--list", "-z"]);
    let (keys, truncated) = tools::git_output(project, &list, LIMIT).await?;
    if truncated {
        return Err(GIT);
    }
    let mut drivers = BTreeSet::new();
    for key in keys.split(|byte| *byte == 0) {
        if !key.to_ascii_lowercase().starts_with(b"filter.") {
            continue;
        }
        let key = std::str::from_utf8(key).map_err(|_| GIT)?;
        let (driver, _) = key.rsplit_once('.').ok_or(GIT)?;
        // An option ends the name at the first of these.
        if driver.contains('=') {
            return Err(GIT);
        }
        drivers.insert(driver);
    }
    let settings = |driver| {
        ["clean=", "smudge=", "process=", "required=false"]
            .into_iter()
            .flat_map(move |setting| ["-c".to_owned(), format!("{driver}.{setting}")])
    };
    Ok(drivers.into_iter().flat_map(settings).collect())
}

#[cfg(test)]
pub(crate) mod tests;
