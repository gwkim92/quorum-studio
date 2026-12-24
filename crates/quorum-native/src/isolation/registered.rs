//! A team may explicitly select a sibling Git checkout. Registration, not a
//! project file or a path copied from history, is the authority. Detached
//! scratch copies remain private to the run that owns them.
use super::*;

const GRANT: &str = "WORKTREE_GRANT";

fn eligible<'a>(record: &'a str, project: &Path, data: &Path) -> Option<&'a str> {
    let mut fields = record.split('\0');
    let path = fields.next()?.strip_prefix("worktree ")?;
    let target = Path::new(path);
    if !target.is_absolute()
        || path.chars().any(char::is_control)
        || target.starts_with(project)
        || project.starts_with(target)
        || target.starts_with(data)
        || data.starts_with(target)
        || !fields.clone().any(|v| v.starts_with("branch refs/heads/"))
        || fields.any(|v| v.starts_with("locked") || v.starts_with("prunable"))
    {
        return None;
    }
    Some(path)
}

pub(crate) fn available(raw: &str, project: &Path, data: &Path) -> Vec<String> {
    raw.split("\0\0")
        .filter_map(|record| eligible(record, project, data))
        .filter(|path| Path::new(path).canonicalize().ok().as_deref() == Some(Path::new(path)))
        .map(str::to_owned)
        .collect()
}

pub(crate) async fn registered(project: &Path, data: &Path, requested: &str) -> Result<PathBuf> {
    let root = project.canonicalize().map_err(|_| GRANT)?;
    let private = data.canonicalize().map_err(|_| GRANT)?;
    let source = Git::new(&root);
    let raw = source
        .run(&["worktree", "list", "--porcelain", "-z"])
        .await?;
    if !raw
        .split("\0\0")
        .any(|record| eligible(record, &root, &private) == Some(requested))
    {
        return Err(GRANT);
    }
    let path = PathBuf::from(requested);
    if path.canonicalize().ok().as_deref() != Some(path.as_path()) {
        return Err(GRANT);
    }
    let common = PathBuf::from(
        source
            .run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .await?,
    );
    let marker = path.join(".git");
    let meta = marker.symlink_metadata().map_err(|_| GRANT)?;
    if meta.is_file() {
        let text = quorum_files::read_bounded(&marker, 8192).map_err(|_| GRANT)?;
        let admin = Path::new(text.trim_end().strip_prefix("gitdir: ").ok_or(GRANT)?);
        if admin.parent() != Some(common.join("worktrees").as_path())
            || admin.canonicalize().ok().as_deref() != Some(admin)
            || Path::new(
                quorum_files::read_bounded(&admin.join("gitdir"), 8192)
                    .map_err(|_| GRANT)?
                    .trim_end(),
            ) != marker
        {
            return Err(GRANT);
        }
    } else if !meta.is_dir() || marker != common {
        return Err(GRANT);
    }
    let git = Git::new(&path);
    if Path::new(
        &git.run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .await?,
    ) != common
        || Path::new(&git.run(&["rev-parse", "--show-toplevel"]).await?) != path
        || !git
            .run(&["symbolic-ref", "--quiet", "HEAD"])
            .await?
            .starts_with("refs/heads/")
    {
        return Err(GRANT);
    }
    git.settings().await?;
    git.idle().await?;
    Ok(path)
}

/// The combined tree of two branches, or the files they disagree about.
async fn joined(
    git: Git<'_>,
    head: &str,
    other: &str,
) -> Result<std::result::Result<String, Vec<String>>> {
    let (status, result) = git
        .exec(
            &[
                "merge-tree",
                "--write-tree",
                "--no-messages",
                "--name-only",
                "-z",
                object(head)?,
                object(other)?,
            ],
            None,
        )
        .await?;
    let mut rows = result.split('\0');
    let tree = rows.next().unwrap_or_default();
    match status {
        0 => Ok(Ok(object(tree)?.to_owned())),
        1 => {
            let paths = rows.take_while(|s| !s.is_empty()).take(100);
            Ok(Err(paths.map(str::to_owned).collect()))
        }
        _ => Err(FAILED),
    }
}

/// Unsaved changes only stand in the way of a merge that touches these files.
async fn overlapping(git: Git<'_>, changes: Vec<Change>) -> Result<bool> {
    let merged: std::collections::BTreeSet<_> =
        changes.into_iter().map(|change| change.path).collect();
    let unsaved = git.status("all", false).await?;
    Ok(unsaved
        .split_terminator('\0')
        .filter_map(|row| row.get(3..))
        .any(|name| merged.contains(name)))
}

/// `confirmed` has the files that the user agreed to bring into the branch.
/// Without it nothing is written.
pub(crate) async fn sibling_merge(
    project: &Path,
    data: &Path,
    path: &Path,
    confirmed: Option<&Value>,
) -> Result<Value> {
    let project = project.canonicalize().map_err(|_| UNAVAILABLE)?;
    let root = Git::new(&project);
    let git = Git::new(path);
    let (branch, head) = root.source().await?;
    let (name, other) = git.source().await?;
    let changed = !git.status("all", false).await?.is_empty();
    let ahead: usize = root
        .run(&["rev-list", "--count", &format!("{head}..{other}")])
        .await?
        .parse()
        .map_err(|_| FAILED)?;
    // Whoever made these commits, the user has not seen such a file yet.
    let mut waiting = Vec::new();
    let (conflict, dirty) = match joined(root, &head, &other).await? {
        _ if ahead == 0 => (vec![], false),
        Ok(tree) => {
            let changes = delta(root, &head, &tree).await?;
            waiting = undecided(&changes, confirmed.unwrap_or(&Value::Null));
            (vec![], overlapping(root, changes).await?)
        }
        Err(paths) => (paths, false),
    };
    let allowed = !dirty && !changed && ahead > 0 && conflict.is_empty();
    if confirmed.is_none() {
        return Ok(
            json!({"worktreeBranch":name,"mainBranch":branch,"dirtyMain":dirty,
            "dirtyWorktree":changed,"aheadCount":ahead,"canMerge":allowed,"conflicts":conflict,
            "undecided":waiting}),
        );
    }
    if !allowed {
        return Err(if dirty || changed { OVERLAP } else { CONFLICT });
    }
    if !waiting.is_empty() {
        return Err(refusal::files("COMMIT_CONFIRM", waiting));
    }
    let title = "Merge selected Quorum worktree";
    let next = landing::integrate(root, &head, &other, title).await?;
    if git.source().await? != (name.clone(), other) {
        return Err(CHANGED);
    }
    if head != next {
        let step = arrival::Advance {
            branch: branch.clone(),
            from: head,
            to: next.clone(),
        };
        let about = json!({"kind":"branch"});
        match landing::advance(root, data, step, about).await? {
            // The commit itself is the record.
            Some(landing) => landing.keep().await,
            None => return Err(OVERLAP),
        };
    }
    Ok(
        json!({"merged":true,"head":next,"branch":name,"into":branch,"aheadCount":ahead,"cleaned":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sibling_selection_rejects_locked_nested_and_private_records() {
        let check = |r| eligible(r, Path::new("/project"), Path::new("/private"));
        assert_eq!(
            check("worktree /other\0branch refs/heads/fix"),
            Some("/other")
        );
        for r in [
            "worktree /other\0detached",
            "worktree /other\0branch refs/heads/fix\0locked by another session",
            "worktree /project/sub\0branch refs/heads/fix",
            "worktree /private/wt\0branch refs/heads/fix",
            "worktree /other\0branch refs/heads/fix\0prunable stale",
        ] {
            assert_eq!(check(r), None);
        }
    }
}
