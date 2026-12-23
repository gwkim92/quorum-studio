//! Repositories inside the project that hold work of their own. The project's
//! Git knows only one commit of each, so a commit of the project would leave
//! that work behind without a word.
use super::{
    Result,
    git::{bytes, git, listed},
};
use std::path::Path;

const MAX_REPOSITORIES: usize = 128;
// About 700,000 files. A longer index is not searched to its end.
const MAX_INDEX: u64 = 64 * 1024 * 1024;

struct Link {
    path: String,
    commit: String,
}

/// Every one that differs from the commit the project refers to, or about
/// which Git gives no trustworthy answer.
pub(super) async fn changed(root: &Path) -> Result<Vec<String>> {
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

async fn links(root: &Path, folder: &str) -> Result<Vec<Link>> {
    let args = ["ls-files", "--stage", "-z", "--", "."];
    let (index, _) = bytes(&root.join(folder), &args, MAX_INDEX).await?;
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
    let settings = ["config", "--name-only", "--list", "-z"];
    let settings = git(&dir, &settings).await.ok()?.to_ascii_lowercase();
    // Comparing files would start the programs behind these settings.
    if settings.split('\0').any(|key| key.starts_with("filter.")) {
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

        // The program behind such a setting is never started, so nobody can
        // tell whether the files changed.
        let mark = base.join("started");
        let program = format!("touch '{}'; cat", mark.display());
        run(&common, &["config", "filter.x.clean", &program]);
        fs::write(common.join(".gitattributes"), "* filter=x\n").unwrap();
        assert_eq!(changed(&root).await.unwrap(), ["libs/common"]);
        assert!(!mark.exists());
    }
}
