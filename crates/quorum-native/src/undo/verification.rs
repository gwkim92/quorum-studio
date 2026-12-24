//! What one checkout contained at one moment. Two states are equal exactly when
//! every file has the same content, whatever Git commands ran in between. Only
//! digests are kept. Never refresh the index or write an undo checkpoint.
use super::*;
use crate::{
    source,
    studio::classic::{devtools, project_read},
};
use std::path::{Component, PathBuf};
mod apart;
mod history;
#[cfg(test)]
pub(crate) mod inner;
pub(crate) use history::{History, Unsaved, current_text};

// Changed files of a repository, or all entries of a folder without Git.
const LIMIT: usize = 20_000;
// Repositories inside the project. Listing one takes a few Git calls.
const NESTED: usize = 128;
const LISTING: u64 = 64 * 1024 * 1024;
const ARGUMENTS: usize = 128 * 1024;
const TOO_LARGE: &str = "UNDO_LIMIT";
const UNSAFE: &str = "WORKTREE_UNSAFE";
const FILES: &[&str] = &[
    "ls-files",
    "-z",
    "-v",
    "--stage",
    "--cached",
    "--modified",
    "--deleted",
    "--others",
    "--exclude-standard",
    "--",
    ".",
];

/// One name for the current content of a checkout.
pub(crate) async fn verification_stamp(project: &Path) -> Result<String> {
    match SourceState::read(project).await {
        Ok(state) => Ok(state.revision),
        Err(error) => Err(error.reason),
    }
}

/// The entry that kept the host from describing a checkout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unreadable {
    pub(crate) reason: &'static str,
    /// Relative to the project.
    pub(crate) path: String,
}

fn unreadable(path: &str, reason: &'static str) -> Unreadable {
    Unreadable {
        reason,
        path: match path.trim_end_matches('/') {
            "" => ".",
            path => path,
        }
        .to_owned(),
    }
}

type Read<T> = std::result::Result<T, Unreadable>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    // The Git blob name. Outside a repository the SHA-256 of the bytes.
    File { executable: bool, id: String },
    // The text of a link. Where it leads is never read and may be elsewhere.
    Link { id: [u8; 32], outside: bool },
    // Secrets, large files and hard links are described without reading them.
    Metadata([u8; 32]),
}

impl Entry {
    fn update(&self, hash: &mut Sha256) {
        match self {
            Self::File { executable, id } => {
                hash.update([1, u8::from(*executable)]);
                hash.update(id);
            }
            Self::Link { id, .. } => {
                hash.update([2]);
                hash.update(id);
            }
            Self::Metadata(digest) => {
                hash.update([3]);
                hash.update(digest);
            }
        }
        hash.update([0]);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SourceState {
    root: PathBuf,
    revision: String,
    entries: BTreeMap<String, Entry>,
    left_out: Vec<String>,
}

fn digest<'a>(root: &Path, entries: impl Iterator<Item = (&'a String, &'a Entry)>) -> String {
    let mut hash = Sha256::new();
    hash.update(root.as_os_str().as_encoded_bytes());
    hash.update([0]);
    for (path, entry) in entries {
        hash.update(path);
        hash.update([0]);
        entry.update(&mut hash);
    }
    format!("{:x}", hash.finalize())
}

// The machine had no time for a call. That passes.
fn busy(reason: &str) -> bool {
    matches!(
        reason,
        "TIMEOUT" | "PROJECT_ACCESS" | "CLI_START" | "CLEANUP"
    )
}

impl SourceState {
    pub(crate) async fn read(project: &Path) -> Read<Self> {
        match Self::read_once(project, false).await {
            Err(error) if busy(error.reason) || error.reason == "GIT" => {
                Self::read_once(project, true).await
            }
            state => state,
        }
    }

    async fn read_once(project: &Path, again: bool) -> Read<Self> {
        let root = project.to_owned();
        project_read(move || {
            (root.canonicalize().as_deref().ok() == Some(root.as_path()))
                .then_some(())
                .ok_or(CONFLICT)
        })
        .await
        .map_err(|e| unreadable("", e))?;
        let mut scan = Scan {
            root: project.to_owned(),
            repository: None,
            entries: BTreeMap::new(),
            left_out: Vec::new(),
            bytes: MAX_TOTAL as u64,
            again,
        };
        let mut folders = scan.folder("").await?;
        let mut inside = 0;
        while let Some(path) = folders.pop() {
            inside += 1;
            if inside > NESTED {
                return Err(unreadable(&path, TOO_LARGE));
            }
            folders.extend(scan.folder(&path).await?);
        }
        Ok(Self {
            revision: digest(project, scan.entries.iter()),
            root: project.to_owned(),
            entries: scan.entries,
            left_out: scan.left_out,
        })
    }

    pub(crate) fn revision(&self) -> &str {
        &self.revision
    }

    /// One name for the content of the files that count.
    pub(crate) fn revision_of(&self, counts: impl Fn(&str) -> bool) -> String {
        let selected = self.entries.iter().filter(|(path, _)| counts(path));
        digest(&self.root, selected)
    }

    pub(crate) fn contains(&self, path: &str) -> bool {
        self.entries.contains_key(path)
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Folders of a project without Git that hold generated files by their
    /// name. Changes in them do not show.
    pub(crate) fn left_out(&self) -> &[String] {
        &self.left_out
    }

    /// Links to something that is not in the project. Changes there do not show.
    pub(crate) fn outside(&self) -> impl Iterator<Item = &str> {
        let links = self.entries.iter();
        let links = links.filter(|(_, entry)| matches!(entry, Entry::Link { outside: true, .. }));
        links.map(|(path, _)| path.as_str())
    }

    /// The paths whose content differs between both moments, in order.
    pub(crate) fn changed_since(&self, before: &Self) -> Vec<String> {
        let names: BTreeSet<_> = before.entries.keys().chain(self.entries.keys()).collect();
        names
            .into_iter()
            .filter(|path| before.entries.get(*path) != self.entries.get(*path))
            .cloned()
            .collect()
    }
}

struct Scan {
    root: PathBuf,
    // The repository of the project. Its other worktrees are separate copies.
    repository: Option<PathBuf>,
    entries: BTreeMap<String, Entry>,
    left_out: Vec<String>,
    bytes: u64,
    // The machine was busy the first time.
    again: bool,
}

// Paths are relative to the folder that was listed.
#[derive(Default)]
struct Listing {
    clean: Vec<(String, Entry)>,
    open: BTreeSet<String>,
    // Where a repository of its own stands or belongs.
    folders: BTreeSet<String>,
    left_out: Vec<String>,
    // None when Git does not list the folder.
    git: Option<Checkout>,
}

impl Scan {
    /// Describe one repository or plain folder. Returns the repositories
    /// inside it, relative to the project.
    async fn folder(&mut self, path: &str) -> Read<Vec<String>> {
        let dir = self.root.join(path);
        let nested = !path.is_empty();
        let (place, main) = (dir.clone(), self.repository.clone());
        let kind = project_read(move || kind(&place, main.as_deref()))
            .await
            .map_err(|e| unreadable(path, e))?;
        let listing = match kind {
            Kind::Copy => return Ok(Vec::new()),
            Kind::Plain => plain_files(&dir, !nested).await,
            Kind::Repository => match repository_files(&dir).await {
                // Its state keeps Git from listing it. Then all files count,
                // also ignored and generated ones. A commit alone would hide
                // edits. After such a switch they all look changed, so a busy
                // machine gets a second chance first.
                Err(e) if nested && self.again || !busy(e.reason) => {
                    let files = plain_files(&dir, false).await;
                    // Of the project itself the first reason tells more.
                    files.map_err(|path| if nested { path } else { e })
                }
                listing => listing,
            },
        }
        .map_err(|e| unreadable(&join(path, &e.path), e.reason))?;
        if !nested {
            self.repository = listing.git.as_ref().map(|git| git.repository.clone());
            self.left_out.clone_from(&listing.left_out);
        }
        self.describe(path, &dir, listing).await
    }

    async fn describe(&mut self, path: &str, dir: &Path, listing: Listing) -> Read<Vec<String>> {
        let fail = |e| unreadable(path, e);
        for (name, entry) in listing.clean {
            self.entries.insert(join(path, &name), entry);
        }
        let mut open = listing.open;
        while !open.is_empty() {
            let (place, mut budget, plain) = (dir.to_owned(), self.bytes, listing.git.is_none());
            let project = self.root.clone();
            let (rest, entries, files, left) = project_read(move || {
                let mut entries = Vec::new();
                let mut files = Vec::new();
                let limit = budget.saturating_sub(MAX_FILE);
                for _ in 0..1024 {
                    let Some(name) = open.pop_first() else { break };
                    match look(&project, &place, &name, &mut budget) {
                        Look::Nothing => {}
                        Look::Entry(entry) => entries.push((name, entry)),
                        Look::File { executable } if plain => {
                            let entry = read_file(&place, &name, executable);
                            entries.push((name, entry));
                        }
                        Look::File { executable } => files.push((name, executable)),
                    }
                    if plain && budget < limit {
                        break;
                    }
                }
                Ok((open, entries, files, budget))
            })
            .await
            .map_err(fail)?;
            (open, self.bytes) = (rest, left);
            let named = match &listing.git {
                Some(git) => blobs(dir, &git.options, files).await.map_err(fail)?,
                None => Vec::new(),
            };
            for (name, entry) in entries.into_iter().chain(named) {
                self.entries.insert(join(path, &name), entry);
            }
        }
        Ok(listing
            .folders
            .iter()
            .map(|name| join(path, name))
            .collect())
    }
}

fn join(folder: &str, name: &str) -> String {
    match (folder, name) {
        ("", name) => name.to_owned(),
        (folder, ".") => folder.to_owned(),
        (folder, name) => format!("{folder}/{name}"),
    }
}

enum Kind {
    Plain,
    Repository,
    // Another worktree of the project. Whoever works there has separate files.
    Copy,
}

fn kind(dir: &Path, main: Option<&Path>) -> Result<Kind> {
    match dir.join(".git").symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kind::Plain),
        Err(_) => Err(IO),
        Ok(_) if main.is_some() && devtools::worktree_repository(dir).as_deref() == main => {
            Ok(Kind::Copy)
        }
        Ok(_) => Ok(Kind::Repository),
    }
}

// Edits must show even where a repository asks Git to trust less of the file
// attributes.
const STRICT: &[&str] = &["-c", "core.trustctime=true", "-c", "core.checkStat=default"];

async fn git_out(
    dir: &Path,
    options: &[String],
    args: &[&str],
    limit: u64,
) -> Result<(Vec<u8>, bool)> {
    let mut all = [devtools::VERIFY_GIT_OPTIONS, STRICT].concat();
    all.extend(options.iter().map(String::as_str));
    all.extend(up_to_inner(args));
    git_bytes(dir, &all, limit).await
}

/// Git looks into a repository inside of the project with the settings of that
/// one, and these can name programs. So a comparison ends at its commit.
pub(crate) fn up_to_inner<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let options: &[&str] = match args.first() {
        Some(&"diff") => &["--ignore-submodules=dirty", "--submodule=short"],
        Some(&"status") => &["--ignore-submodules=dirty"],
        _ => &[],
    };
    let (action, rest) = args.split_at(args.len().min(1));
    [action, options, rest].concat()
}

async fn git_text(dir: &Path, options: &[String], args: &[&str]) -> Result<String> {
    let (out, truncated) = git_out(dir, options, args, LISTING).await?;
    if truncated {
        return Err(TOO_LARGE);
    }
    String::from_utf8(out).map_err(|_| CONFLICT)
}

async fn repository_files(dir: &Path) -> Read<Listing> {
    let fail = |e| unreadable(".git", e);
    let git = checkout(dir).await?;
    let raw = git_text(dir, &git.options, FILES).await.map_err(fail)?;
    let listing = parse(&raw).ok_or_else(|| fail(CONFLICT))?;
    let place = dir.to_owned();
    let mut listing = project_read(move || Ok(only_folders(&place, listing)))
        .await
        .map_err(fail)?;
    if listing.open.len() > LIMIT {
        return Err(unreadable(&largest_folder(&listing.open), TOO_LARGE));
    }
    listing.git = Some(git);
    Ok(listing)
}

// The index names an inner repository where it belongs. Anything else that
// stands there counts as what it is.
fn only_folders(root: &Path, mut listing: Listing) -> Listing {
    let is_folder = |path: &String| {
        parent_no_links(root, path)
            .is_ok_and(|(dir, name)| openat(&dir, name, directory_flags(), Mode::empty()).is_ok())
    };
    let (folders, others): (BTreeSet<_>, _) = listing.folders.into_iter().partition(is_folder);
    listing.open.retain(|path| !folders.contains(path));
    listing.open.extend::<BTreeSet<_>>(others);
    listing.folders = folders;
    listing
}

fn largest_folder(files: &BTreeSet<String>) -> String {
    let mut folders = BTreeMap::<&str, usize>::new();
    for (folder, _) in files.iter().filter_map(|path| path.split_once('/')) {
        *folders.entry(folder).or_default() += 1;
    }
    let largest = folders.into_iter().max_by_key(|(_, count)| *count);
    largest.map_or_else(String::new, |(folder, _)| folder.to_owned())
}

/// A repository that Git may list without starting a program or a connection.
struct Checkout {
    // The directory that all worktrees of the repository share.
    repository: PathBuf,
    // Keep Git from following a setting of it.
    options: Vec<String>,
    // Its commits are the ones of this folder.
    own: bool,
    // Stands in for the directory of the repository.
    _apart: Option<tempfile::TempDir>,
}

async fn checkout(dir: &Path) -> Read<Checkout> {
    let fail = |e| unreadable(".git", e);
    let program = crate::tools::locate("git").map_err(fail)?;
    if program.canonicalize().map_or(true, |p| p.starts_with(dir)) {
        return Err(fail("PERMISSION_REQUIRED"));
    }
    match with_settings(dir).await {
        Err(error) if !busy(error.reason) => match apart::checkout(dir).await {
            Err(reason) if !busy(reason) => Err(error),
            found => found.map_err(fail),
        },
        found => found,
    }
}

async fn with_settings(dir: &Path) -> Read<Checkout> {
    let fail = |e| unreadable(".git", e);
    let place = [
        "rev-parse",
        "--path-format=absolute",
        "--show-toplevel",
        "--git-common-dir",
    ];
    let (place, keys) = tokio::try_join!(
        git_text(dir, &[], &place),
        git_text(
            dir,
            &[],
            &["config", "--show-scope", "--name-only", "--list", "-z"]
        )
    )
    .map_err(fail)?;
    let (top, repository) = place.trim_end().split_once('\n').ok_or(fail(CONFLICT))?;
    let mut rows = keys.split_terminator('\0');
    // The options of this very call are listed as well, under "command".
    let keys: Vec<_> = std::iter::from_fn(|| Some((rows.next()?, rows.next()?)))
        .filter(|(scope, _)| *scope != "command")
        .map(|(_, key)| key)
        .collect();
    if Path::new(top) != dir || !linked_here(dir, &keys) {
        return Err(fail(CONFLICT));
    }
    if let Some(key) = keys.iter().find(|key| refused(key)) {
        return Err(unreadable(&format!(".git/config: {key}"), UNSAFE));
    }
    Ok(Checkout {
        repository: repository.into(),
        options: without_filters(&keys).ok_or(fail(UNSAFE))?,
        own: true,
        _apart: None,
    })
}

// A .git file can name any repository. It belongs here when that repository
// names this folder in return: a worktree by its registration, a submodule by
// its work tree, which Git reported as the top level.
fn linked_here(dir: &Path, keys: &[&str]) -> bool {
    match dir.join(".git").symlink_metadata() {
        Ok(meta) if meta.is_dir() => true,
        Ok(meta) if meta.is_file() => {
            keys.contains(&"core.worktree") || devtools::worktree_repository(dir).is_some()
        }
        _ => false,
    }
}

// Settings that let Git reach for another place, or start a program.
fn refused(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let last = key.rsplit('.').next().unwrap_or_default();
    match key.split('.').next() {
        Some("url") => true,
        Some("remote") => matches!(last, "promisor" | "partialclonefilter"),
        Some("protocol") => last == "allow",
        _ => {
            matches!(last, "driver" | "mergeoptions")
                || matches!(
                    key.as_str(),
                    "core.sparsecheckout"
                        | "extensions.partialclone"
                        | "core.alternaterefscommand"
                        | "core.attributesfile"
                        | "core.sshcommand"
                        | "core.gitproxy"
                )
        }
    }
}

// Filters are programs that Git starts to compare or hash a file. Large file
// storage needs them in ordinary projects, so they are switched off instead.
fn without_filters(keys: &[&str]) -> Option<Vec<String>> {
    let filters: BTreeSet<_> = keys
        .iter()
        .filter(|key| {
            key.get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("filter."))
        })
        .filter_map(|key| key.rsplit_once('.'))
        .map(|(filter, _)| filter)
        .collect();
    let mut options = Vec::new();
    for filter in filters {
        // Git splits the option at the first equals sign.
        if filter.contains('=') {
            return None;
        }
        for (key, value) in [("clean", ""), ("process", ""), ("required", "false")] {
            options.extend(["-c".to_owned(), format!("{filter}.{key}={value}")]);
        }
    }
    Some(options)
}

// The index already names the content of clean files. Git lists a changed path
// again under C, a missing one under R, and marks the ones it no longer
// compares by itself with other letters.
fn parse(raw: &str) -> Option<Listing> {
    let mut listing = Listing::default();
    let mut missing = BTreeSet::new();
    for row in raw.split_terminator('\0') {
        let (status, row) = row.split_at_checked(2)?;
        if status == "? " {
            match row.strip_suffix('/') {
                Some(folder) => drop(listing.folders.insert(folder.to_owned())),
                None => drop(listing.open.insert(row.to_owned())),
            }
        } else {
            let (info, path) = row.split_once('\t')?;
            let mut fields = info.split(' ');
            let (mode, id) = (fields.next()?, fields.next()?);
            match (status, mode) {
                // Neither a flag nor a conflict tells what is inside.
                (_, "160000") => drop(listing.folders.insert(path.to_owned())),
                ("R ", _) => drop(missing.insert(path)),
                ("H ", "100644" | "100755") => listing.clean.push((
                    path.to_owned(),
                    Entry::File {
                        executable: mode == "100755",
                        id: id.to_owned(),
                    },
                )),
                _ => drop(listing.open.insert(path.to_owned())),
            }
        }
    }
    listing
        .clean
        .retain(|(path, _)| !missing.contains(path.as_str()) && !listing.open.contains(path));
    listing.open.retain(|path| !missing.contains(path.as_str()));
    Some(listing)
}

enum Look {
    // Gone since the listing, or a socket or pipe without content.
    Nothing,
    Entry(Entry),
    File { executable: bool },
}

/// Whether a link at this place leads out of the project, by its text alone.
fn leaves(project: &Path, link: &Path, target: &Path) -> bool {
    let mut place = link.parent().unwrap_or(link).to_owned();
    for part in target.components() {
        match part {
            Component::ParentDir => drop(place.pop()),
            Component::CurDir => {}
            part => place.push(part),
        }
    }
    !place.starts_with(project)
}

fn look(project: &Path, root: &Path, path: &str, budget: &mut u64) -> Look {
    let Ok((dir, name)) = parent_no_links(root, path) else {
        return Look::Nothing;
    };
    let Ok(stat) = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW) else {
        return Look::Nothing;
    };
    match SFlag::from_bits_truncate(stat.st_mode) {
        SFlag::S_IFLNK => match nix::fcntl::readlinkat(&dir, name) {
            Ok(target) => Look::Entry(Entry::Link {
                id: Sha256::digest(target.as_encoded_bytes()).into(),
                outside: leaves(project, &root.join(path), Path::new(&target)),
            }),
            Err(_) => Look::Nothing,
        },
        SFlag::S_IFREG => {
            let size = stat.st_size as u64;
            let flags = OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
            if source::secret(path)
                || stat.st_nlink != 1
                || size > MAX_FILE.min(*budget)
                || openat(&dir, name, flags, Mode::empty()).is_err()
            {
                return Look::Entry(Entry::Metadata(metadata(&stat)));
            }
            *budget -= size;
            Look::File {
                executable: stat.st_mode & 0o100 != 0,
            }
        }
        // A folder is only listed itself when it cannot be opened.
        SFlag::S_IFDIR => Look::Entry(Entry::Metadata(metadata(&stat))),
        _ => Look::Nothing,
    }
}

fn metadata(stat: &nix::sys::stat::FileStat) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(stat.st_dev.to_le_bytes());
    hash.update(stat.st_ino.to_le_bytes());
    hash.update(stat.st_mode.to_le_bytes());
    hash.update(stat.st_size.to_le_bytes());
    hash.update(stat.st_mtime.to_le_bytes());
    hash.update(stat.st_mtime_nsec.to_le_bytes());
    hash.update(stat.st_ctime.to_le_bytes());
    hash.update(stat.st_ctime_nsec.to_le_bytes());
    hash.finalize().into()
}

fn read_file(root: &Path, path: &str, executable: bool) -> Entry {
    let image = parent_no_links(root, path)
        .and_then(|(dir, name)| read_limited(&dir, name, MAX_FILE))
        .ok()
        .flatten();
    Entry::File {
        executable,
        // A file that changes while it is read differs from any other state.
        id: image.map_or_else(
            || Uuid::new_v4().to_string(),
            |image| format!("{:x}", Sha256::digest(image.bytes)),
        ),
    }
}

// Git names changed files the same way it names committed ones, so saving a
// commit does not look like a change.
async fn blobs(
    dir: &Path,
    options: &[String],
    files: Vec<(String, bool)>,
) -> Result<Vec<(String, Entry)>> {
    let mut found = Vec::new();
    let mut queue = vec![files];
    while let Some(mut batch) = queue.pop() {
        let mut size = 0;
        let fits = batch
            .iter()
            .take_while(|(name, _)| {
                size += name.len() + 1;
                size <= ARGUMENTS
            })
            .count();
        if fits < batch.len() {
            queue.push(batch.split_off(fits.max(1)));
        }
        if batch.is_empty() {
            continue;
        }
        let mut args = vec!["hash-object", "--"];
        args.extend(batch.iter().map(|(name, _)| name.as_str()));
        match git_text(dir, options, &args).await {
            Ok(names) if names.lines().count() == batch.len() => {
                let entry = |id: &str, executable| Entry::File {
                    executable,
                    id: id.to_owned(),
                };
                found.extend(
                    names
                        .lines()
                        .zip(batch)
                        .map(|(id, (name, executable))| (name, entry(id, executable))),
                );
            }
            // One vanished file fails the whole call. Narrow it down.
            _ if batch.len() > 1 => {
                let half = batch.len() / 2;
                queue.push(batch.split_off(half));
                queue.push(batch);
            }
            _ => {
                let (name, executable) = batch.remove(0);
                let place = dir.to_owned();
                let path = name.clone();
                let entry = project_read(move || Ok(read_file(&place, &path, executable))).await?;
                found.push((name, entry));
            }
        }
    }
    Ok(found)
}

async fn plain_files(dir: &Path, skip_generated: bool) -> Read<Listing> {
    let place = dir.to_owned();
    project_read(move || {
        let mut listing = Listing::default();
        let mut remaining = LIMIT;
        let result = Dir::open(&place, directory_flags(), Mode::empty())
            .map_err(|_| unreadable("", IO))
            .and_then(|root| walk(root, "", skip_generated, &mut remaining, &mut listing));
        Ok(result.map(|()| listing))
    })
    .await
    .map_err(|e| unreadable("", e))?
}

// Folders that tools fill all the time. A project without Git cannot name them.
const GENERATED: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "tmp",
    "coverage",
    "__pycache__",
    ".cache",
    ".dart_tool",
    ".godot",
    ".gradle",
    ".mypy_cache",
    ".next",
    ".nuxt",
    ".parcel-cache",
    ".pytest_cache",
    ".ruff_cache",
    ".svelte-kit",
    ".tox",
    ".turbo",
    ".venv",
];
// An ordinary name is one of them only beside an entry that its tool needs.
const GENERATED_BESIDE: &[(&str, &[&str])] = &[
    (
        "ProjectSettings",
        &["Library", "Logs", "Temp", "UserSettings", "obj"],
    ),
    (
        ".uproject",
        &["Binaries", "DerivedDataCache", "Intermediate", "Saved"],
    ),
    (".csproj", &["bin", "obj"]),
];

fn generated(name: &str, beside: &[String]) -> bool {
    GENERATED.contains(&name)
        || GENERATED_BESIDE.iter().any(|(needed, folders)| {
            folders.contains(&name) && beside.iter().any(|entry| entry.ends_with(needed))
        })
}

fn walk(
    mut dir: Dir,
    prefix: &str,
    skip_generated: bool,
    remaining: &mut usize,
    listing: &mut Listing,
) -> Read<()> {
    let fail = |reason| unreadable(prefix, reason);
    if prefix.matches('/').count() > 64 {
        return Err(fail(TOO_LARGE));
    }
    let mut names = Vec::new();
    for entry in dir.iter() {
        let entry = entry.map_err(|_| fail(IO))?;
        let name = entry.file_name().to_str().map_err(|_| fail(CONFLICT))?;
        if matches!(name, "." | "..") || name == ".git" && prefix.is_empty() {
            continue;
        }
        if name == ".git" {
            let folder = prefix.trim_end_matches('/').to_owned();
            listing.folders.insert(folder);
            return Ok(());
        }
        *remaining = remaining.checked_sub(1).ok_or_else(|| fail(TOO_LARGE))?;
        names.push(name.to_owned());
    }
    for name in &names {
        let Ok(stat) = fstatat(&dir, name.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW) else {
            continue;
        };
        let path = format!("{prefix}{name}");
        if SFlag::from_bits_truncate(stat.st_mode) != SFlag::S_IFDIR {
            listing.open.insert(path);
        } else if skip_generated && generated(name, &names) {
            listing.left_out.push(path);
        } else {
            match Dir::openat(&dir, name.as_str(), directory_flags(), Mode::empty()) {
                Ok(child) => {
                    let inside = format!("{path}/");
                    walk(child, &inside, skip_generated, remaining, listing)?;
                }
                Err(_) => drop(listing.open.insert(path)),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    type Arrange = fn(&Path);

    pub(super) fn run(root: &Path, args: &[&str]) {
        let result = std::process::Command::new(crate::tools::locate("git").unwrap())
            .current_dir(root)
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "protocol.file.allow=always",
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    fn save(root: &Path) {
        run(root, &["add", "-A"]);
        run(root, &["commit", "-qm", "save"]);
    }

    // A project with one source file, next to a second repository to nest.
    pub(super) fn shop() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        for name in ["shop", "lib"] {
            let root = base.join(name);
            fs::create_dir_all(root.join("src")).unwrap();
            fs::write(root.join("src/cart.js"), name).unwrap();
            run(&root, &["init", "-q"]);
            save(&root);
        }
        (tmp, base.join("shop"))
    }

    async fn state(root: &Path) -> SourceState {
        SourceState::read(root).await.unwrap()
    }

    // The state is steady, and an edit of the source file is the only change.
    async fn notices_edits(root: &Path, layout: &str) {
        let before = state(root).await;
        assert_eq!(
            state(root).await.revision(),
            before.revision(),
            "{layout} is steady"
        );
        fs::write(root.join("src/cart.js"), layout).unwrap();
        let after = state(root).await;
        assert_ne!(after.revision(), before.revision(), "{layout}");
        assert_eq!(after.changed_since(&before), ["src/cart.js"], "{layout}");
    }

    #[tokio::test]
    async fn describes_every_ordinary_project_layout() {
        let layouts: [(&str, Arrange); 9] = [
            ("plain repository", |_| {}),
            ("untracked repository inside", |root| {
                run(root, &["clone", "-q", "../lib", "vendor-clone"]);
            }),
            ("worktree of the project inside", |root| {
                run(
                    root,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        ".claude/worktrees/one",
                        "-b",
                        "one",
                    ],
                );
            }),
            ("submodule", |root| {
                run(root, &["submodule", "add", "-q", "../lib", "libs/common"]);
                save(root);
            }),
            ("untracked link", |root| {
                symlink("src/cart.js", root.join("current.js")).unwrap();
            }),
            ("node_modules as a link", |root| {
                fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
                symlink("../lib", root.join("node_modules")).unwrap();
            }),
            ("committed link that leaves the project", |root| {
                symlink("../../lib/src", root.join("src/assets")).unwrap();
                save(root);
            }),
            ("folder without Git and a link", |root| {
                fs::remove_dir_all(root.join(".git")).unwrap();
                symlink("../lib", root.join("shared")).unwrap();
            }),
            ("folder without Git and a repository inside", |root| {
                fs::remove_dir_all(root.join(".git")).unwrap();
                run(root, &["clone", "-q", "../lib", "packages/lib"]);
            }),
        ];
        for (layout, arrange) in layouts {
            let (_tmp, root) = shop();
            arrange(&root);
            notices_edits(&root, layout).await;
        }
    }

    // Two branches want different commits of the inner repository.
    fn conflict_about(root: &Path, name: &str) {
        let inner = root.join(name);
        for branch in ["one", "two"] {
            fs::write(inner.join(branch), branch).unwrap();
            save(&inner);
            run(root, &["checkout", "-q", "-b", branch]);
            save(root);
            run(root, &["checkout", "-q", "--detach", "HEAD~1"]);
            run(&inner, &["checkout", "-q", "--detach", "HEAD~1"]);
        }
        run(root, &["checkout", "-q", "one"]);
        let merge = std::process::Command::new(crate::tools::locate("git").unwrap())
            .current_dir(root)
            .args(["merge", "-q", "two"])
            .output()
            .unwrap();
        assert!(!merge.status.success());
    }

    // Git marks the entry of an inner repository like the one of a file.
    #[tokio::test]
    async fn edits_inside_a_nested_repository_are_named() {
        let layouts: [(&str, Arrange); 4] = [
            ("submodule", |_| {}),
            ("skip-worktree", |root| {
                run(root, &["update-index", "--skip-worktree", "libs/common"]);
            }),
            ("assume-unchanged", |root| {
                run(root, &["update-index", "--assume-unchanged", "libs/common"]);
            }),
            ("conflict", |root| conflict_about(root, "libs/common")),
        ];
        for (layout, arrange) in layouts {
            let (_tmp, root) = shop();
            run(&root, &["submodule", "add", "-q", "../lib", "libs/common"]);
            save(&root);
            arrange(&root);
            run(&root, &["clone", "-q", "../lib", "vendor"]);
            let before = state(&root).await;
            for (file, text) in [("libs/common/src/cart.js", "a"), ("vendor/new.js", "b")] {
                fs::write(root.join(file), text).unwrap();
            }
            let edited = state(&root).await;
            assert_eq!(
                edited.changed_since(&before),
                ["libs/common/src/cart.js", "vendor/new.js"],
                "{layout}"
            );
            // Committing there keeps every file as it was.
            for inner in ["vendor", "libs/common"] {
                save(&root.join(inner));
            }
            assert_eq!(state(&root).await.revision(), edited.revision(), "{layout}");
        }
    }

    // The index still names the inner repository, whatever stands there.
    #[tokio::test]
    async fn something_else_in_the_place_of_a_nested_repository_is_described() {
        for flag in [None, Some("--skip-worktree")] {
            let (_tmp, root) = shop();
            run(&root, &["submodule", "add", "-q", "../lib", "libs/common"]);
            save(&root);
            if let Some(flag) = flag {
                run(&root, &["update-index", flag, "libs/common"]);
            }
            let place = root.join("libs/common");
            let whole = state(&root).await;
            fs::remove_dir_all(&place).unwrap();
            let gone = state(&root).await;
            assert_eq!(gone.changed_since(&whole), ["libs/common/src/cart.js"]);
            fs::create_dir(&place).unwrap();
            assert_eq!(state(&root).await.revision(), gone.revision());
            fs::remove_dir(&place).unwrap();

            fs::write(&place, "a file").unwrap();
            let file = state(&root).await;
            assert_eq!(file.changed_since(&gone), ["libs/common"], "{flag:?}");
            fs::remove_file(&place).unwrap();

            // A link is only its own text, wherever it leads.
            symlink("../../lib", &place).unwrap();
            let link = state(&root).await;
            assert_eq!(link.changed_since(&file), ["libs/common"], "{flag:?}");
            fs::write(root.join("../lib/src/cart.js"), "elsewhere").unwrap();
            assert_eq!(state(&root).await.revision(), link.revision());
        }
    }

    #[tokio::test]
    async fn edits_show_without_the_programs_of_an_inner_repository() {
        let project = inner::Inner::new();
        let before = state(&project.root).await;
        project.edit(200);
        let edited = state(&project.root).await;
        assert_eq!(
            edited.changed_since(&before),
            ["sub/deep/part.txt", "sub/part.txt"]
        );
        assert_eq!(project.started(), [""; 0]);
    }

    #[tokio::test]
    async fn other_worktrees_of_the_project_are_not_part_of_it() {
        let (_tmp, root) = shop();
        let before = state(&root).await;
        let copy = root.join(".claude/worktrees/one");
        run(
            &root,
            &["worktree", "add", "-q", copy.to_str().unwrap(), "-b", "one"],
        );
        assert_eq!(state(&root).await.revision(), before.revision());
        fs::write(copy.join("src/cart.js"), "someone else").unwrap();
        save(&copy);
        assert_eq!(state(&root).await.revision(), before.revision());
    }

    #[tokio::test]
    async fn only_content_counts_not_what_git_did_with_it() {
        let (_tmp, root) = shop();
        fs::write(root.join("src/cart.js"), "edited").unwrap();
        fs::write(root.join("new.js"), "new").unwrap();
        symlink("new.js", root.join("link.js")).unwrap();
        let edited = state(&root).await;
        run(&root, &["add", "-A"]);
        assert_eq!(state(&root).await.revision(), edited.revision(), "staged");
        save(&root);
        assert_eq!(state(&root).await.revision(), edited.revision(), "saved");
        run(&root, &["commit", "--allow-empty", "-qm", "note"]);
        run(&root, &["checkout", "-qb", "topic"]);
        assert_eq!(state(&root).await.revision(), edited.revision(), "branch");
        run(&root, &["reset", "-q", "HEAD~2"]);
        assert_eq!(state(&root).await.revision(), edited.revision(), "reset");

        fs::remove_file(root.join("src/cart.js")).unwrap();
        fs::remove_file(root.join("link.js")).unwrap();
        symlink("src", root.join("link.js")).unwrap();
        assert_eq!(
            state(&root).await.changed_since(&edited),
            ["link.js", "src/cart.js"]
        );
        // Ignored output is no source.
        fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
        let ignoring = state(&root).await;
        fs::create_dir(root.join("ignored")).unwrap();
        fs::write(root.join("ignored/log"), "build").unwrap();
        assert_eq!(state(&root).await.revision(), ignoring.revision());
    }

    #[tokio::test]
    async fn flags_that_hide_edits_from_git_do_not_hide_them_here() {
        let (_tmp, root) = shop();
        for (flag, undo) in [
            ("--assume-unchanged", "--no-assume-unchanged"),
            ("--skip-worktree", "--no-skip-worktree"),
        ] {
            run(&root, &["update-index", flag, "src/cart.js"]);
            notices_edits(&root, flag).await;
            run(&root, &["update-index", undo, "src/cart.js"]);
        }
    }

    #[tokio::test]
    async fn an_unfinished_merge_can_be_described() {
        let (_tmp, root) = shop();
        for (branch, text) in [("one", "1"), ("two", "2")] {
            run(&root, &["checkout", "-qB", branch, "HEAD"]);
            fs::write(root.join(branch), text).unwrap();
            fs::write(root.join("src/cart.js"), text).unwrap();
            save(&root);
            run(&root, &["checkout", "-q", "HEAD~1"]);
        }
        run(&root, &["checkout", "-q", "one"]);
        let merge = std::process::Command::new(crate::tools::locate("git").unwrap())
            .current_dir(&root)
            .args(["merge", "-q", "two"])
            .output()
            .unwrap();
        assert!(!merge.status.success());
        notices_edits(&root, "conflict").await;
    }

    #[tokio::test]
    async fn plain_folders_leave_out_generated_files_and_never_read_secrets() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let root = a.path().canonicalize().unwrap();
        let other = b.path().canonicalize().unwrap();
        let empty = state(&root).await;
        assert_ne!(empty.revision(), state(&other).await.revision());
        for dir in ["node_modules", "tmp", "target"] {
            fs::create_dir(root.join(dir)).unwrap();
            fs::write(root.join(dir).join("output"), "build").unwrap();
        }
        assert_eq!(empty.revision(), state(&root).await.revision());
        let mut left_out = state(&root).await.left_out().to_vec();
        left_out.sort();
        assert_eq!(left_out, ["node_modules", "target", "tmp"]);
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/file"), "content").unwrap();
        fs::write(root.join(".env"), "test").unwrap();
        let hidden = state(&root).await;
        assert_eq!(hidden.changed_since(&empty), [".env", "src/file"]);
        assert!(matches!(hidden.entries[".env"], Entry::Metadata(_)));
        assert!(matches!(hidden.entries["src/file"], Entry::File { .. }));
        assert_eq!(hidden.revision(), state(&root).await.revision());
        fs::write(root.join(".env"), "changed").unwrap();
        assert_eq!(state(&root).await.changed_since(&hidden), [".env"]);
    }

    #[tokio::test]
    async fn an_ordinary_name_is_generated_only_beside_what_its_tool_needs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let write = |path: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        };
        for path in ["game/ProjectSettings/x.asset", "app/shop.csproj"] {
            write(path);
        }
        let quiet = state(&root).await;
        for path in ["game/Library/db", "game/Temp/lock", "app/obj/shop.dll"] {
            write(path);
        }
        assert_eq!(state(&root).await.changed_since(&quiet), [] as [&str; 0]);
        for path in ["Library/book.php", "app/Library/book.cs"] {
            write(path);
        }
        assert_eq!(
            state(&root).await.changed_since(&quiet),
            ["Library/book.php", "app/Library/book.cs"]
        );
    }

    #[tokio::test]
    async fn large_and_hard_linked_files_only_contribute_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let large = fs::File::create(root.join("large.dat")).unwrap();
        large.set_len(MAX_FILE + 1).unwrap();
        fs::write(root.join("one"), "text").unwrap();
        fs::hard_link(root.join("one"), root.join("two")).unwrap();
        let original = state(&root).await;
        for path in ["large.dat", "one", "two"] {
            assert!(matches!(original.entries[path], Entry::Metadata(_)));
        }
        large.set_len(MAX_FILE + 2).unwrap();
        assert_eq!(state(&root).await.changed_since(&original), ["large.dat"]);
    }

    #[tokio::test]
    async fn names_what_cannot_be_read() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        // A closed folder is unusual, but nothing in the project can use it.
        let closed = root.join("data");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let before = state(&root).await;
        assert_eq!(before.revision(), state(&root).await.revision());
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();

        fs::create_dir(root.join("logs")).unwrap();
        for i in 0..=LIMIT {
            fs::write(root.join("logs").join(i.to_string()), "").unwrap();
        }
        let error = SourceState::read(&root).await.unwrap_err();
        assert_eq!((error.path.as_str(), error.reason), ("logs", TOO_LARGE));
        run(&root, &["init", "-q"]);
        let error = SourceState::read(&root).await.unwrap_err();
        assert_eq!((error.path.as_str(), error.reason), ("logs", TOO_LARGE));
        run(&root, &["config", "core.sshcommand", "touch ran-remote"]);
        let error = SourceState::read(&root).await.unwrap_err();
        assert_eq!((error.path.as_str(), error.reason), ("logs", TOO_LARGE));
        // Ignored files count only where nobody can tell which ones they are.
        fs::write(root.join(".gitignore"), "logs\n").unwrap();
        assert!(!state(&root).await.contains("logs/1"));
        fs::write(root.join(".git/index"), "damaged").unwrap();
        let error = SourceState::read(&root).await.unwrap_err();
        assert_eq!(error.path, ".git");
    }

    #[tokio::test]
    async fn never_starts_a_program_from_the_project() {
        let (_tmp, root) = shop();
        fs::write(root.join(".gitattributes"), "*.js filter=unsafe\n").unwrap();
        run(&root, &["config", "filter.unsafe.required", "true"]);
        for kind in ["clean", "process"] {
            let key = format!("filter.unsafe.{kind}");
            run(&root, &["config", &key, "touch ran-filter"]);
            notices_edits(&root, kind).await;
        }
        assert!(!root.join("ran-filter").exists());
        // Nobody can switch this one off by its name.
        run(&root, &["config", "filter.a=b.clean", "touch ran-filter"]);
        fs::write(root.join(".gitattributes"), "*.js filter=a=b\n").unwrap();
        notices_edits(&root, "equals sign").await;
        assert!(!root.join("ran-filter").exists());
    }

    // Settings that reach for another place, or name a program for it.
    const REACHING: [(&str, &str); 10] = [
        ("extensions.partialclone", "origin"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.partialclonefilter", "blob:none"),
        ("protocol.ext.allow", "always"),
        ("url.ext::touch ran-remote.insteadof", "https://"),
        ("core.sshcommand", "touch ran-remote"),
        ("core.gitproxy", "touch ran-remote"),
        ("core.alternaterefscommand", "touch ran-remote"),
        ("core.attributesfile", "../attributes"),
        ("merge.ours.driver", "touch ran-remote"),
    ];

    // Git never sees the setting. Everything else stays as it was.
    #[tokio::test]
    async fn a_setting_that_reaches_for_another_place_is_not_followed() {
        for (key, value) in REACHING {
            let (_tmp, root) = shop();
            fs::write(root.join(".gitignore"), "logs\n").unwrap();
            fs::write(root.join("logs"), "one").unwrap();
            run(&root, &["add", "-f", "logs"]);
            save(&root);
            let before = state(&root).await;
            run(&root, &["config", key, value]);
            assert!(with_settings(&root).await.is_err(), "{key}");
            fs::create_dir(root.join("docs")).unwrap();
            fs::write(root.join("docs/logs"), "ignored").unwrap();
            assert_eq!(state(&root).await.revision(), before.revision(), "{key}");
            fs::write(root.join("logs"), "two").unwrap();
            fs::write(root.join("src/new.js"), "new").unwrap();
            let after = state(&root).await;
            assert_eq!(after.changed_since(&before), ["logs", "src/new.js"]);
            notices_edits(&root, key).await;
            assert!(!root.join("ran-remote").exists(), "{key}");

            let history = History::open(&root).await.unwrap();
            let start = history.unsaved().await.unwrap();
            assert_eq!(
                start.files.iter().collect::<Vec<_>>(),
                ["logs", "src/cart.js", "src/new.js"],
                "{key}"
            );
            let head = start.head.unwrap();
            let hunks = history.hunks(&head, None, "src/cart.js").await.unwrap();
            assert!(hunks.unwrap().starts_with("@@ -1 +1 @@\n-shop\n"));
            assert!(!root.join("ran-remote").exists(), "{key}");
        }
    }

    #[tokio::test]
    async fn describes_a_project_that_git_may_not_open_as_it_is() {
        const SSH: &[&str] = &["config", "core.sshcommand", "touch ran-remote"];
        let layouts: [(&str, Arrange); 11] = [
            ("work tree elsewhere", |root| {
                run(root, &["config", "core.worktree", "../../lib"]);
            }),
            ("extension of a later version", |root| {
                run(root, &["config", "core.repositoryformatversion", "1"]);
                run(root, &["config", "extensions.later", "true"]);
            }),
            ("sparse checkout", |root| {
                run(root, &["sparse-checkout", "set", "src"]);
            }),
            ("sparse list", |root| {
                run(root, &["sparse-checkout", "set", "--sparse-index", "src"]);
            }),
            ("list in two parts", |root| {
                run(root, &["update-index", "--split-index"]);
                run(root, SSH);
            }),
            ("directory elsewhere", |root| {
                run(root, &["init", "-q", "--separate-git-dir", "../away"]);
            }),
            (".git as a link", |root| {
                fs::rename(root.join(".git"), root.join("../moved")).unwrap();
                symlink("../moved", root.join(".git")).unwrap();
            }),
            ("empty .git folder", |root| {
                fs::remove_dir_all(root.join(".git")).unwrap();
                fs::create_dir(root.join(".git")).unwrap();
            }),
            ("no commit yet", |root| {
                fs::remove_dir_all(root.join(".git")).unwrap();
                run(root, &["init", "-q"]);
                run(root, SSH);
            }),
            ("other names", |root| {
                fs::remove_dir_all(root.join(".git")).unwrap();
                run(root, &["init", "-q", "--object-format=sha256"]);
                save(root);
                run(root, SSH);
            }),
            ("damaged list", |root| {
                fs::write(root.join(".git/index"), "damaged").unwrap();
            }),
        ];
        for (layout, arrange) in layouts {
            let (_tmp, root) = shop();
            for folder in ["docs", "logs"] {
                fs::create_dir(root.join(folder)).unwrap();
                fs::write(root.join(folder).join("one.md"), "one").unwrap();
            }
            fs::write(root.join(".gitignore"), "logs\n").unwrap();
            save(&root);
            arrange(&root);
            notices_edits(&root, layout).await;
            let before = state(&root).await;
            fs::write(root.join("new.js"), "new").unwrap();
            fs::write(root.join("logs/one.md"), "two").unwrap();
            let edited: &[&str] = match layout {
                "damaged list" => &["logs/one.md", "new.js"],
                _ => &["new.js"],
            };
            let after = state(&root).await;
            assert_eq!(after.changed_since(&before), edited, "{layout}");
            assert_eq!(
                before.contains("docs/one.md"),
                !layout.starts_with("sparse")
            );
            assert!(!root.join("ran-remote").exists(), "{layout}");
        }

        // A worktree has the settings of its repository.
        let (_tmp, root) = shop();
        run(&root, &["worktree", "add", "-q", "../copy", "-b", "copy"]);
        run(&root, SSH);
        let copy = root.join("../copy").canonicalize().unwrap();
        notices_edits(&copy, "worktree").await;
        let start = History::open(&copy).await.unwrap().unsaved().await;
        assert_eq!(
            start.unwrap().files,
            BTreeSet::from(["src/cart.js".to_owned()])
        );
        run(&root, &["worktree", "add", "-q", "inner", "-b", "inner"]);
        let before = state(&root).await;
        fs::write(root.join("inner/src/cart.js"), "someone else").unwrap();
        assert_eq!(state(&root).await.revision(), before.revision());
        assert!(!root.join("ran-remote").exists());
    }

    #[tokio::test]
    async fn a_missing_object_starts_no_download() {
        let (_tmp, root) = shop();
        let blob = root.join(".git/objects");
        let (name, _) = git_bytes(&root, &["rev-parse", "HEAD:src/cart.js"], 100)
            .await
            .unwrap();
        let name = String::from_utf8(name).unwrap();
        for (key, value) in [
            ("extensions.partialclone", "origin"),
            ("remote.origin.promisor", "true"),
            ("remote.origin.url", "ext::touch ran-remote"),
            ("protocol.ext.allow", "always"),
        ] {
            run(&root, &["config", key, value]);
        }
        fs::remove_file(blob.join(&name[..2]).join(name[2..].trim_end())).unwrap();
        fs::write(root.join("src/cart.js"), "edited").unwrap();
        assert!(
            git_bytes(&root, &["diff", "HEAD", "--", "."], 4096)
                .await
                .is_err()
        );
        assert!(!root.join("ran-remote").exists());
    }

    // Git may not list these. Their files count all the same.
    #[tokio::test]
    async fn edits_show_in_a_nested_repository_that_git_may_not_list() {
        let arrangements: [(&str, Arrange); 5] = [
            ("empty .git folder", |inner| {
                fs::remove_dir_all(inner.join(".git")).unwrap();
                fs::create_dir(inner.join(".git")).unwrap();
            }),
            ("remote settings", |inner| {
                run(inner, &["config", "extensions.partialclone", "origin"]);
                run(inner, &["config", "remote.origin.promisor", "true"]);
                let url = "ext::touch ran-remote";
                run(inner, &["config", "remote.origin.url", url]);
            }),
            ("work tree elsewhere", |inner| {
                run(inner, &["config", "core.worktree", "../../../lib"]);
            }),
            (".git as a link", |inner| {
                fs::rename(inner.join(".git"), inner.join("../moved")).unwrap();
                symlink("../moved", inner.join(".git")).unwrap();
            }),
            ("damaged index", |inner| {
                fs::write(inner.join(".git/index"), "damaged").unwrap();
            }),
        ];
        for (layout, arrange) in arrangements {
            let (_tmp, root) = shop();
            run(&root, &["clone", "-q", "../lib", "vendor"]);
            let inner = root.join("vendor");
            for folder in ["dist", "node_modules/tool"] {
                fs::create_dir_all(inner.join(folder)).unwrap();
                fs::write(inner.join(folder).join("file.js"), "built").unwrap();
            }
            save(&inner);
            arrange(&inner);
            let before = state(&root).await;
            assert_eq!(
                state(&root).await.revision(),
                before.revision(),
                "{layout} is steady"
            );
            let edited = [
                "vendor/dist/file.js",
                "vendor/new.js",
                "vendor/node_modules/tool/file.js",
                "vendor/src/cart.js",
            ];
            for file in edited {
                fs::write(root.join(file), layout).unwrap();
            }
            let after = state(&root).await;
            assert_eq!(after.changed_since(&before), edited, "{layout}");
            assert!(after.left_out().is_empty(), "{layout}");
            assert!(!inner.join("ran-remote").exists(), "{layout}");
        }
    }

    #[tokio::test]
    async fn a_nested_repository_that_answers_late_did_not_change() {
        let (_tmp, root) = shop();
        run(&root, &["clone", "-q", "../lib", "vendor"]);
        let before = state(&root).await;
        // Git waits for the end of this pipe until its time is over.
        let index = root.join("vendor/.git/index");
        let away = root.join("vendor/.git/away");
        fs::rename(&index, &away).unwrap();
        nix::unistd::mkfifo(&index, Mode::from_bits_truncate(0o600)).unwrap();
        let (busy, ready) = tokio::join!(SourceState::read(&root), async {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            fs::rename(&away, &index)
        });
        ready.unwrap();
        assert_eq!(busy.unwrap().changed_since(&before), [""; 0]);
    }

    #[tokio::test]
    async fn a_generated_folder_above_the_limit_is_named() {
        let (_tmp, root) = shop();
        run(&root, &["clone", "-q", "../lib", "vendor"]);
        let inner = root.join("vendor");
        run(&inner, &["config", "core.sshcommand", "touch ran-remote"]);
        fs::create_dir(inner.join("dist")).unwrap();
        for i in 0..=LIMIT {
            fs::write(inner.join("dist").join(i.to_string()), "").unwrap();
        }
        let error = SourceState::read(&root).await.unwrap_err();
        assert_eq!(
            (error.path.as_str(), error.reason),
            ("vendor/dist", TOO_LARGE)
        );
    }

    #[tokio::test]
    async fn a_forged_worktree_link_hides_nothing() {
        let (_tmp, root) = shop();
        run(&root, &["worktree", "add", "-q", "../copy", "-b", "copy"]);
        let inner = root.join("vendor");
        fs::create_dir(&inner).unwrap();
        fs::copy(root.join("../copy/.git"), inner.join(".git")).unwrap();
        fs::write(inner.join("tool.js"), "one").unwrap();
        fs::create_dir(inner.join("dist")).unwrap();
        fs::write(inner.join("dist/tool.js"), "one").unwrap();
        let before = state(&root).await;
        fs::write(inner.join("tool.js"), "two").unwrap();
        fs::write(inner.join("dist/tool.js"), "two").unwrap();
        assert_eq!(
            state(&root).await.changed_since(&before),
            ["vendor/dist/tool.js", "vendor/tool.js"]
        );
        // A link to the repository itself is no registration either.
        let link = format!("gitdir: {}\n", root.join(".git").display());
        fs::write(inner.join(".git"), link).unwrap();
        let before = state(&root).await;
        fs::write(inner.join("tool.js"), "three").unwrap();
        assert_eq!(
            state(&root).await.changed_since(&before),
            ["vendor/tool.js"]
        );
        // The project itself needs a genuine link too.
        let copy = root.join("../copy").canonicalize().unwrap();
        assert!(SourceState::read(&copy).await.is_ok());
        let (_other_tmp, other) = shop();
        fs::remove_dir_all(other.join(".git")).unwrap();
        fs::copy(copy.join(".git"), other.join(".git")).unwrap();
        fs::write(root.join(".git/info/exclude"), "*\n").unwrap();
        notices_edits(&other, "forged link").await;
        let before = state(&other).await;
        fs::write(other.join("new.js"), "new").unwrap();
        assert_eq!(state(&other).await.changed_since(&before), ["new.js"]);
        // Nobody compares it with the commits of somebody else.
        assert!(History::open(&other).await.is_err());
    }

    #[tokio::test]
    async fn more_nested_repositories_than_the_limit_are_named() {
        let (_tmp, root) = shop();
        for i in 0..=NESTED {
            let path = format!("fixtures/{i}");
            run(&root, &["init", "-q", "--template=", &path]);
            fs::write(root.join(path).join("file"), "").unwrap();
        }
        let error = SourceState::read(&root).await.unwrap_err();
        assert_eq!(error.reason, TOO_LARGE);
        assert!(error.path.starts_with("fixtures/"), "{}", error.path);
    }

    #[tokio::test]
    async fn an_edit_with_a_restored_time_still_shows() {
        let (_tmp, root) = shop();
        run(&root, &["config", "core.trustctime", "false"]);
        run(&root, &["config", "core.checkStat", "minimal"]);
        let file = root.join("src/cart.js");
        let time = fs::metadata(&file).unwrap().modified().unwrap();
        run(&root, &["status", "--short"]);
        let before = state(&root).await;
        fs::write(&file, "SHOP").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(time)
            .unwrap();
        assert_eq!(state(&root).await.changed_since(&before), ["src/cart.js"]);
    }
}
