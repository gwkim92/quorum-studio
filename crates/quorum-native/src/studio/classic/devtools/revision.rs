//! A classic rollback can include a single subsequent local commit when
//! the user confirms its full object ID. Never check out a tree or delete
//! untracked paths. The existing checkpoint code still owns file restoration.
use super::{
    Result, Value,
    git::{self, git},
    json, rows,
};
use std::{collections::BTreeSet, path::Path};

const DRIFT: &str = "UNDO_GIT_CHANGED";
const PARTIAL: &str = "UNDO_PARTIAL";
fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
pub(super) struct Move {
    branch: String,
    head: String,
    parent: String,
}

impl Move {
    pub(super) async fn prepare(
        root: &Path,
        store: &Path,
        records: &[Value],
        expected: &str,
    ) -> Result<Self> {
        let [record] = records else {
            return Err(DRIFT);
        };
        if !oid(expected) || !record["worktree"].is_null() {
            return Err(DRIFT);
        }
        git::check(root).await?;
        let branch = git(root, &["symbolic-ref", "--short", "HEAD"]).await?;
        if !git::valid_ref(&branch) || matches!(branch.as_str(), "main" | "master" | "HEAD") {
            return Err(DRIFT);
        }
        let line = git(root, &["rev-list", "--parents", "-n", "1", "HEAD"]).await?;
        let (head, parent) = line.split_once(' ').ok_or(DRIFT)?;
        if head != expected || !oid(parent) || parent.len() != head.len() {
            return Err(DRIFT);
        }
        // Do not unpublish a shared commit, detach a tag, or disturb any
        // other branch or in-progress Git operation.
        let full = format!("refs/heads/{branch}");
        if git(
            root,
            &["for-each-ref", "--contains", head, "--format=%(refname)"],
        )
        .await?
            != full
            || !git(
                root,
                &["status", "--porcelain=v1", "--untracked-files=normal"],
            )
            .await?
            .is_empty()
        {
            return Err(DRIFT);
        }
        let dir = git(root, &["rev-parse", "--absolute-git-dir"]).await?;
        for file in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "REBASE_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "BISECT_LOG",
            "index.lock",
        ] {
            if Path::new(&dir).join(file).try_exists().unwrap_or(true) {
                return Err(DRIFT);
            }
        }
        let names = git(
            root,
            &[
                "diff-tree",
                "--no-commit-id",
                "--name-only",
                "--no-renames",
                "-r",
                "-z",
                parent,
                head,
            ],
        )
        .await?;
        let paths: BTreeSet<_> = rows(&record["changes"])
            .iter()
            .filter(|v| v["undone"] == false)
            .filter_map(|v| v["path"].as_str())
            .collect();
        if paths.is_empty()
            || paths.len() != rows(&record["changes"]).len()
            || names.split_terminator('\0').collect::<BTreeSet<_>>() != paths
        {
            return Err(DRIFT);
        }
        // Reconstruct the clean stage-zero index of the parent. The stored
        // digest also binds the branch and HEAD. A formerly staged change,
        // different checkout or unrelated commit must never move a ref.
        let tree = git(root, &["ls-tree", "-r", "-z", parent]).await?;
        let mut index = String::new();
        for row in tree.split_terminator('\0') {
            let (fields, path) = row.split_once('\t').ok_or(DRIFT)?;
            let (mode, id) = fields.split_once(" blob ").ok_or(DRIFT)?;
            if !oid(id) || !matches!(mode, "100644" | "100755") {
                return Err(DRIFT);
            }
            index.push_str(&format!("{mode} {id} 0\t{path}\0"));
        }
        crate::undo::verify_parent(root, store, record, &format!("{parent}\n{branch}\n{index}"))?;
        Ok(Self {
            branch: full,
            head: head.into(),
            parent: parent.into(),
        })
    }

    /// For whoever finds the restored files after a crash.
    pub(super) fn note(&self) -> Value {
        json!({"branch":self.branch,"from":self.head,"to":self.parent})
    }

    pub(super) async fn transition(&self, root: &Path, undo: bool) -> Result<()> {
        let (from, to) = if undo {
            (&self.head, &self.parent)
        } else {
            (&self.parent, &self.head)
        };
        if git(root, &["symbolic-ref", "HEAD"]).await? != self.branch
            || git(root, &["rev-parse", "HEAD"]).await? != *from
            || !git(
                root,
                &["diff", "--cached", "--no-ext-diff", "--name-only", from],
            )
            .await?
            .is_empty()
        {
            return Err(DRIFT);
        }
        // Change only the clean index. A two-tree merge checks index
        // conflicts, and update-ref compares the old object under Git's lock.
        git(root, &["read-tree", "-i", "-m", from, to]).await?;
        if git(
            root,
            &[
                "update-ref",
                "-m",
                "Quorum checkpoint",
                &self.branch,
                to,
                from,
            ],
        )
        .await
        .is_err()
        {
            git(root, &["read-tree", "-i", "-m", to, from])
                .await
                .map_err(|_| PARTIAL)?;
            return Err(DRIFT);
        }
        Ok(())
    }
}
