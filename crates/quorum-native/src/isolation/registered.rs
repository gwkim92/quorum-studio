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
    Ok(path)
}

pub(super) async fn conflicts(git: Git<'_>, head: &str, other: &str) -> Result<Vec<String>> {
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
    match status {
        0 => Ok(vec![]),
        1 => {
            let mut paths: Vec<_> = result
                .split('\0')
                .skip(1)
                .take_while(|s| !s.is_empty())
                .filter(|s| safe(s))
                .take(100)
                .map(str::to_owned)
                .collect();
            if paths.is_empty() {
                paths.push("WORKTREE_CONFLICT".into());
            }
            Ok(paths)
        }
        _ => Err(FAILED),
    }
}

pub(crate) async fn preview(project: &Path, data: &Path, record: &Value) -> Result<Value> {
    let path = resume(project, data, record).await?;
    let source = Git::new(project);
    let head = source.oid("HEAD").await?;
    let branch = source.run(&["symbolic-ref", "--short", "HEAD"]).await?;
    let base = object(string(record, "base")?)?;
    let tree = tree(&path, base).await?;
    let draft = candidate(source, record, &tree).await?;
    let pending = draft != base && !source.ancestor(&draft, &head).await?;
    let dirty = !source.status(false).await?.is_empty() && record["sourceHead"].is_null();
    let changed = record["reviewTree"] != tree;
    let conflict = if pending && head != base && record["sourceHead"].is_null() {
        conflicts(source, &head, &draft).await?
    } else {
        vec![]
    };
    Ok(
        json!({"worktreeBranch":format!("detached {}",string(record,"id")?),"mainBranch":branch,
        "dirtyMain":dirty,"dirtyWorktree":changed,"aheadCount":usize::from(pending),
        "canMerge":pending && !dirty && !changed && branch == record["branch"] && conflict.is_empty(),
        "conflicts":conflict}),
    )
}

pub(crate) async fn sibling_merge(project: &Path, path: &Path, publish: bool) -> Result<Value> {
    let project = project.canonicalize().map_err(|_| UNAVAILABLE)?;
    let root = Git::new(&project);
    let git = Git::new(path);
    root.settings().await?;
    git.settings().await?;
    let head = root.oid("HEAD").await?;
    let other = git.oid("HEAD").await?;
    let branch = root.run(&["symbolic-ref", "--short", "HEAD"]).await?;
    let name = git.run(&["symbolic-ref", "--short", "HEAD"]).await?;
    let dirty = !root.status(false).await?.is_empty();
    let changed = !git.status(false).await?.is_empty();
    let ahead: usize = root
        .run(&["rev-list", "--count", &format!("{head}..{other}")])
        .await?
        .parse()
        .map_err(|_| FAILED)?;
    let conflict = if ahead > 0 {
        conflicts(root, &head, &other).await?
    } else {
        vec![]
    };
    let allowed = !dirty && !changed && ahead > 0 && conflict.is_empty();
    if !publish {
        return Ok(
            json!({"worktreeBranch":name,"mainBranch":branch,"dirtyMain":dirty,
            "dirtyWorktree":changed,"aheadCount":ahead,"canMerge":allowed,"conflicts":conflict}),
        );
    }
    if !allowed {
        return Err(if dirty || changed { DIRTY } else { CONFLICT });
    }
    let next = integrate(root, &head, &other, "Merge selected Quorum worktree").await?;
    if git.source().await? != (name.clone(), other) {
        return Err(CHANGED);
    }
    publish_head(&project, root, branch.clone(), head, &next).await?;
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
