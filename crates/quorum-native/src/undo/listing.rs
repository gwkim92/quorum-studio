//! The files of a project by name, including those in repositories inside it.
//! The project's own Git names such a repository, but nothing in it.
use super::*;
use crate::{
    file_rule::{self, Reason},
    studio::classic::devtools,
};
use std::{borrow::Cow, path::PathBuf};

const MAX_PATHS: usize = 100_000;
// Listing a repository takes a few Git calls.
const MAX_REPOSITORIES: usize = 128;
const LIMIT: &str = "UNDO_LIMIT";
const FILES: &[&str] = &[
    "ls-files",
    "-t",
    "--stage",
    "-z",
    "--cached",
    "--others",
    "--exclude-standard",
    "--",
    ".",
];
const IGNORED: &[&str] = &[
    "ls-files",
    "--others",
    "--ignored",
    "--exclude-standard",
    "--directory",
    "-z",
    "--",
    ".",
];

pub(super) async fn git(folder: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let (data, truncated) = git_bytes(folder, args, 8 * 1024 * 1024).await?;
    if truncated {
        return Err(LIMIT);
    }
    Ok(data)
}

/// Options that keep Git from starting the filter programs of a project, such
/// as Git LFS. Compared without its program, a file that Git has to read
/// counts as changed: rather one name too many than a program nobody asked for.
pub(crate) async fn unfiltered(project: &Path) -> Result<Vec<String>> {
    let settings = git(project, &["config", "--name-only", "--list", "-z"]).await?;
    let mut drivers = BTreeSet::new();
    for key in settings.split(|byte| *byte == 0) {
        if !key.to_ascii_lowercase().starts_with(b"filter.") {
            continue;
        }
        let key = std::str::from_utf8(key).map_err(|_| IO)?;
        let (driver, _) = key.rsplit_once('.').ok_or(IO)?;
        // An option ends the name at the first of these.
        if driver.contains('=') {
            return Err(IO);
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

/// Like `git`, for commands that look into the files on the disk.
pub(crate) async fn compare(project: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let options = unfiltered(project).await?;
    let options = options.iter().map(String::as_str);
    git(
        project,
        &options.chain(args.iter().copied()).collect::<Vec<_>>(),
    )
    .await
}

/// How many files and new folders differ from the last commit.
pub(crate) async fn unsaved(project: &Path) -> Result<usize> {
    let args = [
        "status",
        "--porcelain=v1",
        "--no-renames",
        "--ignore-submodules=dirty",
        "-z",
        "--",
        ".",
    ];
    Ok(names(&compare(project, &args).await?).count())
}

pub(super) fn names(list: &[u8]) -> impl Iterator<Item = Cow<'_, str>> {
    list.split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(String::from_utf8_lossy)
}

pub(super) struct Named {
    pub(super) path: String,
    pub(super) tracked: bool,
    /// Belongs to a repository inside the project.
    pub(super) nested: bool,
}

#[derive(Default)]
pub(super) struct Listing {
    pub(super) files: Vec<Named>,
    /// Folders end with a slash.
    pub(super) ignored: Vec<String>,
    /// Repositories that Git does not list, or only by rules from elsewhere.
    pub(super) closed: Vec<String>,
    /// Other worktrees of the project. Whoever works there has separate files.
    pub(super) copies: BTreeSet<String>,
}

impl Listing {
    pub(super) async fn read(project: &Path) -> Result<Self> {
        let mut found = Self::default();
        let mut folders = found.add(project, "").await?;
        if folders.is_empty() {
            return Ok(found);
        }
        let own = repository(project).await?;
        let mut asked = 0;
        while let Some(folder) = folders.pop() {
            let dir = project.join(&folder);
            if devtools::worktree_repository(&dir).as_ref() == Some(&own) {
                found.copies.insert(folder);
                continue;
            }
            asked += 1;
            let inside = if asked <= MAX_REPOSITORIES && devtools::own_repository(&dir).await {
                found.add(project, &folder).await
            } else {
                Err(LIMIT)
            };
            match inside {
                Ok(deeper) => folders.extend(deeper),
                Err(_) => found.closed.push(folder),
            }
        }
        Ok(found)
    }

    /// Adds one repository completely or not at all, and returns the ones
    /// inside it.
    async fn add(&mut self, project: &Path, folder: &str) -> Result<Vec<String>> {
        let dir = project.join(folder);
        let (listed, ignored) = tokio::try_join!(git(&dir, FILES), git(&dir, IGNORED))?;
        let within = |name: &str| match folder {
            "" => name.to_owned(),
            folder => format!("{folder}/{name}"),
        };
        let (mut files, mut repositories) = (Vec::new(), Vec::new());
        for row in names(&listed) {
            if self.files.len() + files.len() >= MAX_PATHS {
                return Err(LIMIT);
            }
            let (tag, name) = row.split_once(' ').ok_or(IO)?;
            let tracked = tag != "?";
            let mut path = within(name);
            if tracked {
                let (entry, name) = name.split_once('\t').ok_or(IO)?;
                path = within(name);
                if entry.starts_with("160000 ") {
                    path.push('/');
                }
            }
            if file_rule::reason(&path, tracked) == Some(Reason::Repository) {
                path.pop();
                repositories.push(path);
            } else {
                files.push(Named {
                    path,
                    tracked,
                    nested: !folder.is_empty(),
                });
            }
        }
        self.files.append(&mut files);
        self.ignored
            .extend(names(&ignored).map(|name| within(&name)));
        Ok(repositories)
    }
}

/// The directory that all worktrees of a repository share.
async fn repository(dir: &Path) -> Result<PathBuf> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let path = git(dir, &args).await?;
    let path = String::from_utf8(path).map_err(|_| IO)?;
    Path::new(path.trim_end_matches('\n'))
        .canonicalize()
        .map_err(|_| IO)
}
