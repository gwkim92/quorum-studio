//! Git for a repository whose settings could start a program or reach for
//! another place. It gets a directory of its own that leads to the files, the
//! commits and the ignored names of the repository, but to none of its
//! settings.
use super::*;
use std::{fs, os::unix::fs::symlink};

// They only tell how files are stored and compared, each with a plain value.
const STORAGE: &str = r"^core\.(autocrlf|eol|filemode|ignorecase|precomposeunicode|symlinks)$|^extensions\.objectformat$";
const SHA1: &str = "[core]\n\trepositoryformatversion = 0\n";
const SHA256: &str =
    "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tobjectformat = sha256\n";

pub(super) async fn checkout(dir: &Path) -> Result<Checkout> {
    let place = dir.to_owned();
    let (repository, own, apart) = project_read(move || {
        let found = Found::at(&place).ok_or(CONFLICT)?;
        let apart = found.stand_in().map_err(|_| IO)?;
        Ok((found.shared, found.own, apart))
    })
    .await?;
    let settings = format!("--file={}", repository.join("config").display());
    let settings = ["config", &settings, "-z", "--get-regexp", STORAGE];
    // Git reports it as a failure when nothing is set.
    let settings = git_text(apart.path(), &[], &settings).await;
    let mut options = vec![
        format!("--git-dir={}", apart.path().display()),
        format!("--work-tree={}", dir.display()),
    ];
    for row in settings.unwrap_or_default().split_terminator('\0') {
        match row.split_once('\n') {
            // It counts nowhere but in the file.
            Some(("extensions.objectformat", "sha256")) => {
                fs::write(apart.path().join("config"), SHA256).map_err(|_| IO)?;
            }
            Some((key, value)) if value.bytes().all(|c| c.is_ascii_alphanumeric()) => {
                options.extend(["-c".to_owned(), format!("{key}={value}")]);
            }
            _ => {}
        }
    }
    Ok(Checkout {
        repository,
        options,
        own,
        _apart: Some(apart),
    })
}

struct Found {
    // Keeps the list of the files in this folder.
    index: PathBuf,
    // Keeps the commits. Only a worktree has two places.
    shared: PathBuf,
    // Nobody knows whose commits a link names that is not answered.
    own: bool,
}

impl Found {
    fn at(dir: &Path) -> Option<Self> {
        let git = dir.join(".git");
        let meta = git.symlink_metadata().ok()?;
        let shared = devtools::worktree_repository(dir);
        let index = if meta.is_file() {
            let link = quorum_files::read_bounded(&git, 8192).ok()?;
            dir.join(link.trim_end().strip_prefix("gitdir: ")?)
        } else {
            git
        };
        let index = index.canonicalize().ok()?;
        Some(Self {
            own: meta.is_dir() || shared.is_some(),
            shared: shared.unwrap_or_else(|| index.clone()),
            index,
        })
    }

    fn stand_in(&self) -> std::io::Result<tempfile::TempDir> {
        let apart = tempfile::Builder::new().prefix("quorum-git-").tempdir()?;
        let place = apart.path();
        fs::write(place.join("config"), SHA1)?;
        fs::write(place.join("HEAD"), self.head())?;
        for folder in ["objects", "refs", "info"] {
            fs::create_dir(place.join(folder))?;
        }
        for entry in fs::read_dir(&self.index)? {
            let name = entry?.file_name();
            // A large list can have two parts.
            if name == "index" || name.to_string_lossy().starts_with("sharedindex.") {
                symlink(self.index.join(&name), place.join(name))?;
            }
        }
        let shared = [
            "objects",
            "refs",
            "packed-refs",
            "info/exclude",
            "info/attributes",
        ];
        for name in shared.iter().filter(|_| self.own) {
            let real = self.shared.join(name);
            if real.is_dir() {
                fs::remove_dir(place.join(name))?;
            }
            if real.exists() {
                symlink(real, place.join(name))?;
            }
        }
        Ok(apart)
    }

    // Git would take a link for the name of a branch, so this one is copied.
    fn head(&self) -> String {
        let head = quorum_files::read_bounded(&self.index.join("HEAD"), 8192);
        let is_commit = |text: &str| {
            matches!(text.len(), 40 | 64) && text.bytes().all(|c| c.is_ascii_hexdigit())
        };
        head.ok()
            .filter(|text| self.own && (text.starts_with("ref: refs/") || is_commit(text.trim())))
            .unwrap_or_else(|| "ref: refs/heads/none\n".to_owned())
    }
}
