//! The files of one working copy as a Git tree. Neither the files nor the
//! real index are touched. The shared file rule decides what comes along, and
//! everything that stays out keeps its name and the reason.
use super::*;
use crate::{
    file_rule::{self, Reason},
    refusal,
    undo::{Earlier, Exchange},
};
use std::collections::BTreeSet;

const MAX_FILES: usize = 5_000;
const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_TOTAL: u64 = 256 * 1024 * 1024;

/// Decides what happens beyond the limits. New files of the user stay out of
/// a copy, while the result of a run is taken completely or not at all.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Owner {
    User,
    Run,
}

pub(super) struct Capture {
    pub(super) tree: String,
    /// How many files differ from the commit it was compared with.
    pub(super) changed: usize,
    left_out: Vec<(String, Reason)>,
    folder: tempfile::TempDir,
}

struct Entry {
    name: String,
    /// The throwaway index has exactly what the commit has, so this is also
    /// what the history knows.
    tracked: bool,
}

impl Capture {
    pub(super) async fn take(path: &Path, base: &str, owner: Owner) -> Result<Self> {
        once_more(|| Self::read(path, base, owner)).await
    }

    async fn read(path: &Path, base: &str, owner: Owner) -> Result<Self> {
        let folder = tempfile::tempdir().map_err(|e| {
            eprintln!("quorum-native isolation: tempdir failed: {e}");
            FAILED
        })?;
        let mut taken = Self {
            tree: String::new(),
            changed: 0,
            left_out: Vec::new(),
            folder,
        };
        let index = taken.index();
        let git = Git {
            cwd: path,
            index: Some(&index),
        };
        let nested = seed_index(git, &index, base).await?;
        let entries = differing(git).await?;
        taken.changed = entries.len();
        let entries = taken.select(path, entries, owner)?;
        taken.name_nested(path, nested, owner);
        taken.stage(git, &entries).await?;
        taken.tree = git.run(&["write-tree"]).await?;
        object(&taken.tree)?;
        plain_files(git, base, &taken.tree).await?;
        Ok(taken)
    }

    fn index(&self) -> PathBuf {
        self.folder.path().join("index")
    }

    fn select(&mut self, root: &Path, mut entries: Vec<Entry>, owner: Owner) -> Result<Vec<Entry>> {
        // A limit must never cost a change to a file the project already has.
        entries.sort_by_key(|entry| !entry.tracked);
        let (mut taken, mut total) = (Vec::new(), 0);
        for entry in entries {
            if let Some(link) = linked(root, &entry) {
                // Git says nothing about the files behind it.
                self.left_out.push((link.to_owned(), Reason::Special));
                continue;
            }
            let size = match examine(root, &entry) {
                Ok(size) if taken.len() < MAX_FILES && total + size <= MAX_TOTAL => size,
                Ok(_) | Err(Reason::Limit) if owner == Owner::Run || entry.tracked => {
                    let row = Reason::Limit.row(&entry.name);
                    return Err(refusal::files(UNSAFE, vec![row]));
                }
                other => {
                    let reason = other.err().unwrap_or(Reason::Limit);
                    self.left_out.push((entry.name, reason));
                    continue;
                }
            };
            total += size;
            taken.push(entry);
        }
        let mut seen = BTreeSet::new();
        self.left_out.retain(|(name, _)| seen.insert(name.clone()));
        Ok(taken)
    }

    /// A copy never contains the files of a repository inside the project. It
    /// has an empty folder there, and Git says nothing about files that an
    /// agent puts into it.
    fn name_nested(&mut self, root: &Path, nested: Vec<String>, owner: Owner) {
        for name in nested {
            let known = self.left_out.iter().any(|(other, _)| *other == name);
            if !known && (owner == Owner::User || filled(&root.join(&name))) {
                self.left_out.push((name, Reason::Repository));
            }
        }
    }

    async fn stage(&self, git: Git<'_>, entries: &[Entry]) -> Result<()> {
        // An explicit add -A can fail on a tracked file whose folder is
        // ignored by now, so known and new files are added separately.
        for (flag, tracked) in [("-u", true), ("-A", false)] {
            let names: Vec<_> = entries
                .iter()
                .filter(|entry| entry.tracked == tracked)
                .map(|entry| entry.name.as_str())
                .collect();
            if names.is_empty() {
                continue;
            }
            let list = self.folder.path().join("names");
            fs::write(&list, names.join("\0")).map_err(|_| FAILED)?;
            let list = format!("--pathspec-from-file={}", list.to_str().ok_or(FAILED)?);
            git.run(&[
                "-c",
                "core.safecrlf=false",
                "add",
                flag,
                &list,
                "--pathspec-file-nul",
            ])
            .await?;
        }
        Ok(())
    }

    /// These files count as what `folder` has of them. A name that is missing
    /// there did not exist.
    pub(super) async fn without(&mut self, path: &Path, earlier: &Earlier) -> Result<()> {
        let Some(folder) = earlier
            .folder
            .as_ref()
            .filter(|_| !earlier.names.is_empty())
        else {
            return Ok(());
        };
        let folder = folder.path();
        let index = self.index();
        let git = Git {
            cwd: path,
            index: Some(&index),
        };
        let place = format!("--work-tree={}", folder.to_str().ok_or(FAILED)?);
        let admin = git.run(&["rev-parse", "--absolute-git-dir"]).await?;
        let admin = format!("--git-dir={admin}");
        let list = self.folder.path().join("earlier");
        fs::write(&list, earlier.names.join("\0")).map_err(|_| FAILED)?;
        let list = format!("--pathspec-from-file={}", list.to_str().ok_or(FAILED)?);
        let beside = Git {
            cwd: folder,
            index: Some(&index),
        };
        let add = ["-c", "core.safecrlf=false", "add", "-A", "-f", &list];
        let add = [&[&*admin, &*place][..], &add, &["--pathspec-file-nul"]].concat();
        beside.run(&add).await?;
        self.tree = git.run(&["write-tree"]).await?;
        object(&self.tree)?;
        let head = git.oid("HEAD^{tree}").await?;
        self.changed = delta(git, &head, &self.tree).await?.len();
        self.left_out
            .retain(|(name, _)| !earlier.names.contains(name));
        Ok(())
    }

    /// The files of an exchange that are no longer what was captured. Asked
    /// after it has seen them: later changes it notices itself.
    pub(super) async fn changed_since(
        &self,
        path: &Path,
        exchange: &Exchange,
    ) -> Result<Vec<String>> {
        let index = self.index();
        let git = Git {
            cwd: path,
            index: Some(&index),
        };
        let list = ["diff-files", "--name-only", "-z", "--ignore-submodules=all"];
        let listed = once_more(|| async {
            // Fails for files that stayed out of the capture. They are changed.
            git.exec(&["update-index", "-q", "--refresh"], None).await?;
            git.run(&list).await
        });
        let listed = listed.await?;
        let changed: BTreeSet<_> = listed.split_terminator('\0').collect();
        let ours = exchange.replaced().filter(|name| changed.contains(name));
        Ok(ours.map(str::to_owned).collect())
    }

    /// Whether this file, or the folder it was in, stayed out.
    pub(super) fn lacks(&self, path: &str) -> bool {
        self.left_out.iter().any(|(name, _)| {
            let rest = path.strip_prefix(name.trim_end_matches('/'));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }

    pub(super) fn left_out(&self) -> Vec<Value> {
        self.left_out
            .iter()
            .map(|(name, reason)| reason.row(name))
            .collect()
    }
}

// Starting from the checkout's own index keeps Git's stat cache, so that large
// repositories do not hash every tracked file again. An index whose flags
// could hide local changes is not used. Returns the nested repositories that
// the commit refers to.
async fn seed_index(git: Git<'_>, index: &Path, base: &str) -> Result<Vec<String>> {
    let nested = |listed: &str| {
        listed
            .split_terminator('\0')
            .filter(|row| row.starts_with("H 160000 "))
            .filter_map(|row| Some(row.split_once('\t')?.1.to_owned()))
            .collect()
    };
    let list = ["ls-files", "-v", "--stage", "-z"];
    let own = Git::new(git.cwd)
        .run(&["rev-parse", "--path-format=absolute", "--git-path", "index"])
        .await?;
    let own = Path::new(&own);
    if own.symlink_metadata().is_ok_and(|meta| meta.is_file()) && fs::copy(own, index).is_ok() {
        if git.run(&["read-tree", "--reset", base]).await.is_ok()
            && let Ok(listed) = git.run(&list).await
            && listed
                .split_terminator('\0')
                .all(|row| row.starts_with("H "))
        {
            return Ok(nested(&listed));
        }
        let _ = fs::remove_file(index);
    }
    git.run(&["read-tree", base]).await?;
    Ok(nested(&git.run(&list).await?))
}

async fn differing(git: Git<'_>) -> Result<Vec<Entry>> {
    let listed = match git.status("all", false).await {
        // More new files than fit into one listing. Name their folders.
        Err(UNSAFE) => git.status("normal", false).await?,
        listed => listed?,
    };
    let mut entries = Vec::new();
    for row in listed.split_terminator('\0') {
        let (state, name) = (row.get(..3), row.get(3..).ok_or(UNSAFE)?);
        // The first letter compares with commits an agent made on its own.
        if state.is_some_and(|state| !state[1..].starts_with(' ')) {
            entries.push(Entry {
                name: name.to_owned(),
                tracked: state != Some("?? "),
            });
        }
    }
    Ok(entries)
}

/// The link that took the place of a folder this file was in.
fn linked<'a>(root: &Path, entry: &'a Entry) -> Option<&'a str> {
    let folders = entry
        .name
        .match_indices('/')
        .map(|(at, _)| &entry.name[..at]);
    let link = |meta: fs::Metadata| meta.is_symlink();
    let mut folders = folders.filter(|_| entry.tracked);
    folders.find(|folder| root.join(folder).symlink_metadata().is_ok_and(link))
}

/// The size of a file that comes along, or why it stays where it is.
fn examine(root: &Path, entry: &Entry) -> std::result::Result<u64, Reason> {
    let name = entry.name.trim_end_matches('/');
    if let Some(reason @ (Reason::Secret | Reason::Packages | Reason::System | Reason::Foreign)) =
        file_rule::reason(name, entry.tracked)
    {
        return Err(reason);
    }
    let path = root.join(name);
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {
            if path.join(".git").symlink_metadata().is_ok() {
                Err(Reason::Repository)
            } else if entry.tracked {
                // The file made way for a folder of the same name.
                Ok(0)
            } else {
                Err(Reason::Limit)
            }
        }
        Ok(meta) if !meta.is_file() || meta.nlink() != 1 => Err(Reason::Special),
        Ok(meta) if meta.len() > MAX_FILE => Err(Reason::Large),
        Ok(meta) => Ok(meta.len()),
        Err(e) if missing(&e) => Ok(0),
        Err(_) => Err(Reason::Special),
    }
}

/// Also true for a folder that cannot be opened.
fn filled(folder: &Path) -> bool {
    match fs::read_dir(folder) {
        Ok(mut entries) => entries.next().is_some(),
        Err(e) => !missing(&e),
    }
}

/// Nothing has this name, not even a link that leads nowhere.
pub(super) fn absent(path: &Path) -> bool {
    path.symlink_metadata().is_err_and(|e| missing(&e))
}

fn missing(error: &std::io::Error) -> bool {
    // The second one: its folder made way for a file.
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

// A file can turn into a link between the look at it and its capture.
async fn plain_files(git: Git<'_>, base: &str, tree: &str) -> Result<()> {
    for change in delta(git, base, tree).await? {
        if !matches!(change.mode.as_str(), "100644" | "100755" | "000000") {
            return Err(refusal::files(
                UNSAFE,
                vec![Reason::Special.row(&change.path)],
            ));
        }
    }
    Ok(())
}
