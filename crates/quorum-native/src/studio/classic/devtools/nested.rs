//! Repositories inside the project that hold work of their own. The project's
//! Git knows only one commit of each, so a commit of the project would leave
//! that work behind without a word.
use super::{
    Result,
    git::{bytes, git, listed, too_large},
};
use std::path::Path;

const MAX_REPOSITORIES: usize = 128;
// About 700,000 files. Nobody can tell what a longer index refers to.
const MAX_INDEX: u64 = if cfg!(test) { 6_000 } else { 64 * 1024 * 1024 };

struct Link {
    path: String,
    commit: String,
}

/// Every one that differs from the commit the project refers to, or about
/// which Git gives no trustworthy answer.
pub(crate) async fn changed(root: &Path) -> Result<Vec<String>> {
    let mut open = links(root, "").await?;
    let (mut changed, mut asked) = (Vec::new(), 0);
    while let Some(link) = open.pop() {
        asked += 1;
        let inside = if asked <= MAX_REPOSITORIES {
            clean(root, &link).await
        } else {
            None
        };
        match inside {
            Some(deeper) => open.extend(deeper),
            None => changed.push(link.path),
        }
    }
    changed.sort();
    changed.dedup();
    Ok(changed)
}

/// The same as lines below a `git status` or a `git diff` of the project, which
/// say nothing about the files in there.
pub(crate) async fn text(root: &Path, diff: bool) -> Vec<u8> {
    let Ok(folders) = changed(root).await else {
        return "\n안에 있는 다른 Git 저장소는 확인하지 못했습니다.\n".into();
    };
    let line = |folder: String| match diff {
        true => format!(
            "\n{folder}/ 안에 있는 다른 Git 저장소가 바뀌었습니다. 내용은 그 저장소에서 확인하세요.\n"
        ),
        false => format!(" M {folder}/\n"),
    };
    folders.into_iter().map(line).collect::<String>().into()
}

async fn links(root: &Path, folder: &str) -> Result<Vec<Link>> {
    let args = ["ls-files", "--stage", "-z", "--", "."];
    let (index, truncated) = bytes(&root.join(folder), &args, MAX_INDEX).await?;
    if truncated {
        return Err(too_large());
    }
    let link = |row: &[u8]| {
        let row = String::from_utf8_lossy(row.strip_prefix(b"160000 ")?);
        let (commit, path) = row.split_once('\t')?;
        Some(Link {
            path: match folder {
                "" => path.to_owned(),
                folder => format!("{folder}/{path}"),
            },
            commit: commit.split(' ').next()?.to_owned(),
        })
    };
    Ok(index.split(|byte| *byte == 0).filter_map(link).collect())
}

/// The repositories inside one without changes. None for any other.
async fn clean(root: &Path, link: &Link) -> Option<Vec<Link>> {
    let dir = root.join(&link.path);
    if vacant(&dir).await {
        return Some(Vec::new());
    }
    if !super::own_repository(&dir).await {
        return None;
    }
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let (head, changes) = tokio::try_join!(head, listed(&dir)).ok()?;
    if head != link.commit || !changes.is_empty() {
        return None;
    }
    links(root, &link.path).await.ok()
}

/// Nobody has fetched it yet. That is how a project starts out.
async fn vacant(dir: &Path) -> bool {
    let dir = dir.to_owned();
    let look = move || {
        Ok(match dir.read_dir() {
            Ok(mut entries) => entries.next().is_none(),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        })
    };
    super::super::project_read(look).await.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refusal;
    use std::{fs, process::Command};

    fn run(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
            .status;
        assert!(status.success(), "{args:?}");
    }

    fn repository(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("lib.js"), "lib\n").unwrap();
        run(dir, &["init", "-q", "-b", "main"]);
        save(dir);
    }

    fn save(dir: &Path) {
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-qm", "save"]);
    }

    #[tokio::test]
    async fn work_inside_another_repository_is_named() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("shop");
        for name in ["shop", "deep", "common"] {
            repository(&base.join(name));
        }
        run(&base.join("common"), &["submodule", "add", "-q", "../deep"]);
        save(&base.join("common"));
        run(
            &root,
            &["submodule", "add", "-q", "../common", "libs/common"],
        );
        run(&root, &["submodule", "add", "-q", "../deep", "libs/empty"]);
        run(
            &root,
            &["submodule", "update", "--init", "--recursive", "-q"],
        );
        save(&root);
        run(&root, &["submodule", "deinit", "-f", "-q", "libs/empty"]);
        assert!(changed(&root).await.unwrap().is_empty());

        let (common, deep) = (root.join("libs/common"), root.join("libs/common/deep"));
        fs::write(deep.join("lib.js"), "changed\n").unwrap();
        assert_eq!(changed(&root).await.unwrap(), ["libs/common/deep"]);
        save(&deep);
        assert_eq!(changed(&root).await.unwrap(), ["libs/common/deep"]);
        save(&common);
        // Saved in there, but the project still refers to the earlier commit.
        assert_eq!(changed(&root).await.unwrap(), ["libs/common"]);
        save(&root);
        assert!(changed(&root).await.unwrap().is_empty());

        // The program behind such a setting is never started. Compared without
        // it, only a file that really differs counts.
        let mark = base.join("started");
        let program = format!("touch '{}'; cat", mark.display());
        run(&common, &["config", "filter.x.clean", &program]);
        assert!(changed(&root).await.unwrap().is_empty());
        fs::write(common.join(".gitattributes"), "* filter=x\n").unwrap();
        assert_eq!(changed(&root).await.unwrap(), ["libs/common"]);
        save(&common);
        save(&root);
        let _ = fs::remove_file(&mark);
        assert!(changed(&root).await.unwrap().is_empty());
        // The same size: Git has to read the file to tell.
        fs::write(common.join("lib.js"), "LIB\n").unwrap();
        assert_eq!(changed(&root).await.unwrap(), ["libs/common"]);
        assert!(!mark.exists());
    }

    fn link(place: &Path, target: &Path) {
        let _ = fs::remove_dir_all(place.join(".git"));
        fs::write(
            place.join(".git"),
            format!("gitdir: {}\n", target.display()),
        )
        .unwrap();
    }

    // Such a repository may track what looks like a build result.
    #[tokio::test]
    async fn an_edit_is_named_in_every_repository_that_git_cannot_list() {
        type Arrange = fn(&Path, &Path);
        let layouts: [(&str, Arrange); 5] = [
            ("damaged", |_, place| {
                fs::remove_file(place.join(".git/HEAD")).unwrap();
            }),
            ("without its data", |_, place| {
                fs::remove_dir_all(place.join(".git")).unwrap();
            }),
            ("a link to nowhere", |_, place| {
                link(place, Path::new("/nowhere"));
            }),
            ("a link to the project itself", |root, place| {
                link(place, &root.join(".git"));
            }),
            ("the registration of another worktree", |root, place| {
                run(root, &["worktree", "add", "-q", "../other", "-b", "other"]);
                link(place, &root.join(".git/worktrees/other"));
            }),
        ];
        for (layout, arrange) in layouts {
            for known in [true, false] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().canonicalize().unwrap().join("shop");
                let place = root.join("vendor");
                repository(&root);
                repository(&place);
                fs::create_dir(place.join("dist")).unwrap();
                fs::write(place.join("dist/file.js"), "built\n").unwrap();
                save(&place);
                if known {
                    save(&root);
                    assert_eq!(super::super::git::raw_status(&root).await.unwrap(), "");
                }
                arrange(&root, &place);
                fs::write(place.join("dist/file.js"), "changed\n").unwrap();
                let named = super::super::git::raw_status(&root).await.unwrap();
                assert!(named.contains(" vendor/"), "{layout} {known}: {named}");
            }
        }
    }

    #[tokio::test]
    async fn a_list_that_is_too_long_never_counts_as_searched() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let (root, common) = (base.join("shop"), base.join("common"));
        repository(&root);
        repository(&common);
        run(
            &root,
            &["submodule", "add", "-q", "../common", "libs/common"],
        );
        save(&root);
        for n in 0..MAX_INDEX / 50 {
            fs::write(root.join(format!("libs/common/{n}.js")), "").unwrap();
        }
        save(&root.join("libs/common"));
        save(&root);
        // Whatever its own list does not show could be another repository.
        assert_eq!(changed(&root).await.unwrap(), ["libs/common"]);
        for n in 0..MAX_INDEX / 50 {
            fs::write(root.join(format!("{n}.js")), "").unwrap();
        }
        save(&root);
        let (code, noted) = refusal::scope(changed(&root)).await.unwrap_err();
        assert_eq!((code, noted[0].0), ("TOO_LARGE", refusal::EXPLANATION));
    }

    #[tokio::test]
    async fn a_missing_object_starts_no_download_and_is_named() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let (root, common) = (base.join("shop"), base.join("common"));
        repository(&root);
        repository(&common);
        run(
            &root,
            &["submodule", "add", "-q", "../common", "libs/common"],
        );
        save(&root);
        let folder = root.join("libs/common");
        assert!(changed(&root).await.unwrap().is_empty());
        let mark = base.join("started");
        let program = format!("touch '{}'; false", mark.display());
        for (key, value) in [
            ("extensions.partialClone", "origin"),
            ("remote.origin.promisor", "true"),
            ("remote.origin.url", "ssh://example.invalid/x"),
            ("core.sshCommand", &program),
            ("remote.origin.uploadpack", &program),
        ] {
            run(&folder, &["config", key, value]);
        }
        let objects = root.join(".git/modules/libs/common/objects");
        fs::rename(&objects, base.join("objects")).unwrap();
        fs::create_dir(&objects).unwrap();
        assert_eq!(changed(&root).await.unwrap(), ["libs/common"]);
        assert!(!mark.exists());
    }
}
