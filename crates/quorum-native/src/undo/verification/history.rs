//! Single files compared with a commit. Git starts no program for it and asks
//! no other place.
use super::*;

// Of one file. A reviewer gets less than that.
const HUNKS: u64 = 256 * 1024;

/// What nobody had committed at one moment, and the commit below it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Unsaved {
    pub(crate) head: Option<String>,
    pub(crate) files: BTreeSet<String>,
}

pub(crate) struct History {
    dir: PathBuf,
    git: Checkout,
}

impl History {
    /// Fails for a folder that is no repository of its own.
    pub(crate) async fn open(project: &Path) -> Result<Self> {
        let git = checkout(project).await.map_err(|entry| entry.reason)?;
        let dir = project.to_owned();
        git.own.then_some(Self { dir, git }).ok_or(CONFLICT)
    }

    async fn ask(&self, args: &[&str]) -> Result<String> {
        git_text(&self.dir, &self.git.options, args).await
    }

    pub(crate) async fn unsaved(&self) -> Result<Unsaved> {
        let head = self
            .ask(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .await;
        let status = self
            .ask(&[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--no-renames",
                "--",
                ".",
            ])
            .await?;
        Ok(Unsaved {
            head: head.ok().map(|id| id.trim_end().to_owned()),
            files: status
                .split_terminator('\0')
                .filter_map(|row| row.get(3..).map(str::to_owned))
                .collect(),
        })
    }

    /// The files that differ between two commits or trees.
    pub(crate) async fn between(&self, from: &str, to: &str) -> Result<BTreeSet<String>> {
        let (from, to) = (object(from)?, object(to)?);
        let names = self
            .ask(&["diff", "--name-only", "-z", "--no-renames", from, to, "--"])
            .await?;
        Ok(names.split_terminator('\0').map(str::to_owned).collect())
    }

    /// The changed parts of one file, or nothing if it is the same. The text is
    /// empty when there are no lines to show. Without a second tree the file
    /// counts as it is now. Fails for a file that this repository does not have.
    pub(crate) async fn hunks(
        &self,
        from: &str,
        to: Option<&str>,
        path: &str,
    ) -> Result<Option<String>> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-color",
            "--unified=3",
            object(from)?,
        ];
        if let Some(to) = to {
            args.push(object(to)?);
        }
        args.extend(["--", path]);
        let (out, _) = git_out(&self.dir, &self.git.options, &args, HUNKS).await?;
        let text = String::from_utf8_lossy(&out);
        if text.is_empty() {
            // Git is just as silent about a file that it does not have, such as
            // one of a repository inside of the project.
            let known = format!("{from}:{path}");
            return self.ask(&["cat-file", "-e", &known]).await.map(|_| None);
        }
        let start = text.find("\n@@").map_or(text.len(), |at| at + 1);
        Ok(Some(text[start..].to_owned()))
    }
}

fn object(id: &str) -> Result<&str> {
    let valid = !id.is_empty() && id.bytes().all(|c| c.is_ascii_hexdigit());
    valid.then_some(id).ok_or(CONFLICT)
}

/// The text of one file as it is now. Nothing for a link, a large or a binary
/// one.
pub(crate) async fn current_text(project: &Path, path: &str) -> Option<String> {
    let (root, path) = (project.to_owned(), path.to_owned());
    project_read(move || {
        let (dir, name) = parent_no_links(&root, &path)?;
        let bytes = read_limited(&dir, name, HUNKS)?.ok_or(IO)?.bytes;
        let text = String::from_utf8(bytes).map_err(|_| IO)?;
        (!text.contains('\0')).then_some(text).ok_or(IO)
    })
    .await
    .ok()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{run, shop};
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn a_file_is_compared_with_the_commit_a_run_began_on() {
        let (_tmp, root) = shop();
        let history = History::open(&root).await.unwrap();
        fs::write(root.join("draft.js"), "a\nb\n").unwrap();
        fs::write(root.join("own notes.md"), "mine").unwrap();
        run(&root, &["add", "draft.js"]);
        let start = history.unsaved().await.unwrap();
        assert_eq!(
            start.files.iter().collect::<Vec<_>>(),
            ["draft.js", "own notes.md"]
        );
        let head = start.head.unwrap();
        assert_eq!(
            history.hunks(&head, None, "src/cart.js").await.unwrap(),
            None
        );
        fs::write(root.join("src/cart.js"), "shop\nnew line\n").unwrap();
        // Neither a commit nor a setting of the repository changes the answer.
        run(&root, &["commit", "-qam", "save"]);
        run(&root, &["config", "diff.external", "false"]);
        run(&root, &["config", "color.ui", "always"]);
        let hunks = history.hunks(&head, None, "src/cart.js").await.unwrap();
        assert_eq!(
            hunks.unwrap(),
            "@@ -1 +1,2 @@\n-shop\n\\ No newline at end of file\n+shop\n+new line\n"
        );
        let now = history.unsaved().await.unwrap().head.unwrap();
        assert_eq!(
            history.between(&head, &now).await.unwrap(),
            BTreeSet::from(["draft.js".to_owned(), "src/cart.js".to_owned()])
        );
        for id in ["", "HEAD", "--output=x"] {
            assert_eq!(history.hunks(id, None, "src/cart.js").await, Err(CONFLICT));
        }
        fs::write(root.join("src/cart.js"), b"\0\x01").unwrap();
        let binary = history.hunks(&head, None, "src/cart.js").await.unwrap();
        assert_eq!(binary.unwrap(), "");
        assert_eq!(current_text(&root, "src/cart.js").await, None);
        assert_eq!(
            current_text(&root, "own notes.md").await.as_deref(),
            Some("mine")
        );
    }

    #[tokio::test]
    async fn an_inner_repository_starts_no_program() {
        let project = super::super::inner::Inner::new();
        let history = History::open(&project.root).await.unwrap();
        let commit = async || history.unsaved().await.unwrap().head.unwrap();
        let first = commit().await;
        project.edit(200);
        project.save();
        let second = commit().await;
        for (number, form) in ["short", "log", "diff"].into_iter().enumerate() {
            project.git(&["config", "diff.submodule", form]);
            project.edit(300 + number as u16);
            assert!(history.unsaved().await.unwrap().files.is_empty());
            let names = history.between(&first, &second).await.unwrap();
            assert_eq!(names, BTreeSet::from(["sub".to_owned()]));
            let moved = history.hunks(&first, Some(&second), "sub").await.unwrap();
            assert!(moved.unwrap().contains("\n+Subproject commit "), "{form}");
            // Edits inside of it have to be read there.
            for path in ["sub", "sub/part.txt"] {
                assert!(history.hunks(&second, None, path).await.is_err());
            }
            assert_eq!(project.started(), [""; 0], "{form}");
        }
    }

    #[tokio::test]
    async fn a_folder_without_git_has_no_history() {
        let (_tmp, root) = shop();
        assert!(History::open(&root.join("src")).await.is_err());
        fs::remove_dir_all(root.join(".git")).unwrap();
        assert!(History::open(&root).await.is_err());
    }
}
