//! What one checkout contained at one moment. Two states are equal exactly when
//! every file has the same content, whatever Git commands ran in between. Only
//! digests are kept. Never refresh the index or write an undo checkpoint.
use super::*;
use crate::{
    source,
    studio::classic::{devtools, project_read},
};
use std::path::PathBuf;

// Changed files of a repository, or all entries of a folder without Git.
const LIMIT: usize = 20_000;
// Repositories inside the project whose files are listed one by one.
const NESTED: usize = 32;
const LISTING: u64 = 64 * 1024 * 1024;
const ARGUMENTS: usize = 128 * 1024;
const TOO_LARGE: &str = "UNDO_LIMIT";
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
    Link([u8; 32]),
    // Secrets, large files and hard links are described without reading them.
    Metadata([u8; 32]),
    // A repository inside the project whose files cannot be listed.
    Commit(String),
}

impl Entry {
    fn update(&self, hash: &mut Sha256) {
        match self {
            Self::File { executable, id } => {
                hash.update([1, u8::from(*executable)]);
                hash.update(id);
            }
            Self::Link(digest) => {
                hash.update([2]);
                hash.update(digest);
            }
            Self::Metadata(digest) => {
                hash.update([3]);
                hash.update(digest);
            }
            Self::Commit(id) => {
                hash.update([4]);
                hash.update(id);
            }
        }
        hash.update([0]);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SourceState {
    revision: String,
    entries: BTreeMap<String, Entry>,
}

impl SourceState {
    pub(crate) async fn read(project: &Path) -> Read<Self> {
        let root = project.to_owned();
        let main = project_read(move || {
            if root.canonicalize().as_deref().ok() != Some(root.as_path()) {
                return Err(CONFLICT);
            }
            shared_repository(&root)
        })
        .await
        .map_err(|e| unreadable("", e))?;
        let mut scan = Scan {
            root: project.to_owned(),
            main,
            entries: BTreeMap::new(),
            bytes: MAX_TOTAL as u64,
        };
        let mut folders = scan.folder("", true).await?;
        let mut listed = 0;
        while let Some(path) = folders.pop() {
            listed += 1;
            folders.extend(scan.folder(&path, listed <= NESTED).await?);
        }
        let mut hash = Sha256::new();
        hash.update(project.as_os_str().as_encoded_bytes());
        hash.update([0]);
        for (path, entry) in &scan.entries {
            hash.update(path);
            hash.update([0]);
            entry.update(&mut hash);
        }
        Ok(Self {
            revision: format!("{:x}", hash.finalize()),
            entries: scan.entries,
        })
    }

    pub(crate) fn revision(&self) -> &str {
        &self.revision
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
    main: Option<PathBuf>,
    entries: BTreeMap<String, Entry>,
    bytes: u64,
}

// Paths are relative to the folder that was listed.
#[derive(Default)]
struct Listing {
    clean: Vec<(String, Entry)>,
    open: BTreeSet<String>,
    folders: Vec<String>,
    // Options that keep this repository from starting programs. None when Git
    // does not manage the folder.
    git: Option<Vec<String>>,
}

impl Scan {
    /// Describe one repository or plain folder. Returns the repositories
    /// inside it, relative to the project.
    async fn folder(&mut self, path: &str, list: bool) -> Read<Vec<String>> {
        let dir = self.root.join(path);
        let nested = !path.is_empty();
        let place = dir.clone();
        let repository = project_read(move || shared_repository(&place))
            .await
            .map_err(|e| unreadable(path, e))?;
        if nested && repository.is_some() && repository == self.main {
            return Ok(Vec::new());
        }
        let listing = match repository {
            None => plain_files(&dir).await,
            Some(_) if list => repository_files(&dir).await,
            Some(_) => Err(unreadable("", TOO_LARGE)),
        };
        match listing {
            Ok(listing) => self.describe(path, &dir, listing).await,
            Err(_) if nested && repository.is_some() => {
                let commit = commit(&dir).await.map_err(|e| unreadable(path, e))?;
                self.entries.insert(path.to_owned(), Entry::Commit(commit));
                Ok(Vec::new())
            }
            Err(e) => Err(unreadable(&join(path, &e.path), e.reason)),
        }
    }

    async fn describe(&mut self, path: &str, dir: &Path, listing: Listing) -> Read<Vec<String>> {
        let fail = |e| unreadable(path, e);
        for (name, entry) in listing.clean {
            self.entries.insert(join(path, &name), entry);
        }
        let mut open = listing.open;
        while !open.is_empty() {
            let (place, mut budget, plain) = (dir.to_owned(), self.bytes, listing.git.is_none());
            let (rest, entries, files, left) = project_read(move || {
                let mut entries = Vec::new();
                let mut files = Vec::new();
                let limit = budget.saturating_sub(MAX_FILE);
                for _ in 0..1024 {
                    let Some(name) = open.pop_first() else { break };
                    match look(&place, &name, &mut budget) {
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
                Some(options) => blobs(dir, options, files).await.map_err(fail)?,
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

// The directory that all worktrees of a repository share, or None when this
// folder is not the top of a checkout.
fn shared_repository(dir: &Path) -> Result<Option<PathBuf>> {
    let marker = dir.join(".git");
    let meta = match marker.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(IO),
    };
    if !meta.is_file() {
        return Ok(Some(marker));
    }
    let text = quorum_files::read_bounded(&marker, 8192).map_err(|_| CONFLICT)?;
    let target = dir.join(text.trim_end().strip_prefix("gitdir: ").ok_or(CONFLICT)?);
    let shared = match target.parent() {
        Some(list) if list.file_name() == Some(std::ffi::OsStr::new("worktrees")) => {
            list.parent().ok_or(CONFLICT)?
        }
        _ => target.as_path(),
    };
    Ok(Some(
        shared.canonicalize().unwrap_or_else(|_| shared.to_owned()),
    ))
}

async fn git_text(dir: &Path, options: &[String], args: &[&str]) -> Result<String> {
    let mut all: Vec<&str> = devtools::VERIFY_GIT_OPTIONS.to_vec();
    all.extend(options.iter().map(String::as_str));
    all.extend(args);
    let (out, truncated) = git_bytes(dir, &all, LISTING).await?;
    if truncated {
        return Err(TOO_LARGE);
    }
    String::from_utf8(out).map_err(|_| CONFLICT)
}

async fn commit(dir: &Path) -> Result<String> {
    let id = git_text(dir, &[], &["rev-parse", "--verify", "HEAD"]).await?;
    Ok(id.trim_end().to_owned())
}

// A failed check must never fall back to walking the folder. That would count
// ignored files as part of the source.
async fn repository_files(dir: &Path) -> Read<Listing> {
    let fail = |e| unreadable(".git", e);
    let options = quiet_options(dir).await.map_err(fail)?;
    let raw = git_text(dir, &options, FILES).await.map_err(fail)?;
    let mut listing = parse(&raw).ok_or_else(|| fail(CONFLICT))?;
    if listing.open.len() > LIMIT {
        return Err(unreadable(&largest_folder(&listing.open), TOO_LARGE));
    }
    listing.git = Some(options);
    Ok(listing)
}

fn largest_folder(files: &BTreeSet<String>) -> String {
    let mut folders = BTreeMap::<&str, usize>::new();
    for (folder, _) in files.iter().filter_map(|path| path.split_once('/')) {
        *folders.entry(folder).or_default() += 1;
    }
    let largest = folders.into_iter().max_by_key(|(_, count)| *count);
    largest.map_or_else(String::new, |(folder, _)| folder.to_owned())
}

// Filters are programs that Git starts to compare or hash a file. Empty
// commands switch them off for this call only.
async fn quiet_options(dir: &Path) -> Result<Vec<String>> {
    let program = crate::tools::locate("git")?;
    if program.canonicalize().map_or(true, |p| p.starts_with(dir)) {
        return Err("PERMISSION_REQUIRED");
    }
    let (top, keys) = tokio::try_join!(
        git_text(dir, &[], &["rev-parse", "--show-toplevel"]),
        git_text(dir, &[], &["config", "--name-only", "--list", "-z"])
    )?;
    if Path::new(top.trim_end_matches('\n')) != dir {
        return Err(CONFLICT);
    }
    let filters: BTreeSet<_> = keys
        .split_terminator('\0')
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
            return Err(CONFLICT);
        }
        for (key, value) in [("clean", ""), ("process", ""), ("required", "false")] {
            options.extend(["-c".to_owned(), format!("{filter}.{key}={value}")]);
        }
    }
    Ok(options)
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
                Some(folder) => listing.folders.push(folder.to_owned()),
                None => drop(listing.open.insert(row.to_owned())),
            }
        } else {
            let (info, path) = row.split_once('\t')?;
            let mut fields = info.split(' ');
            let (mode, id) = (fields.next()?, fields.next()?);
            match (status, mode) {
                ("R ", _) => drop(missing.insert(path)),
                (_, "160000") if status == "H " => listing.folders.push(path.to_owned()),
                (_, "160000") => {}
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
    listing
        .folders
        .retain(|path| !missing.contains(path.as_str()));
    Some(listing)
}

enum Look {
    // Gone since the listing, or a socket or pipe without content.
    Nothing,
    Entry(Entry),
    File { executable: bool },
}

fn look(root: &Path, path: &str, budget: &mut u64) -> Look {
    let Ok((dir, name)) = parent_no_links(root, path) else {
        return Look::Nothing;
    };
    let Ok(stat) = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW) else {
        return Look::Nothing;
    };
    match SFlag::from_bits_truncate(stat.st_mode) {
        SFlag::S_IFLNK => match nix::fcntl::readlinkat(&dir, name) {
            Ok(target) => {
                let digest = Sha256::digest(target.as_encoded_bytes());
                Look::Entry(Entry::Link(digest.into()))
            }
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

async fn plain_files(dir: &Path) -> Read<Listing> {
    let place = dir.to_owned();
    project_read(move || {
        let mut listing = Listing::default();
        let mut remaining = LIMIT;
        let result = Dir::open(&place, directory_flags(), Mode::empty())
            .map_err(|_| unreadable("", IO))
            .and_then(|root| walk(root, "", 0, &mut remaining, &mut listing));
        Ok(result.map(|()| listing))
    })
    .await
    .map_err(|e| unreadable("", e))?
}

// Common places for generated files, which a folder without Git cannot name.
const GENERATED: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "tmp",
    "coverage",
    "__pycache__",
    ".venv",
    ".next",
    ".cache",
];

fn walk(
    mut dir: Dir,
    prefix: &str,
    depth: usize,
    remaining: &mut usize,
    listing: &mut Listing,
) -> Read<()> {
    let fail = |reason| unreadable(prefix, reason);
    if depth > 64 {
        return Err(fail(TOO_LARGE));
    }
    let mut names = Vec::new();
    for entry in dir.iter() {
        let entry = entry.map_err(|_| fail(IO))?;
        let name = entry.file_name().to_str().map_err(|_| fail(CONFLICT))?;
        if matches!(name, "." | "..") {
            continue;
        }
        if name == ".git" && depth > 0 {
            listing
                .folders
                .push(prefix.trim_end_matches('/').to_owned());
            return Ok(());
        }
        *remaining = remaining.checked_sub(1).ok_or_else(|| fail(TOO_LARGE))?;
        names.push(name.to_owned());
    }
    for name in names {
        let Ok(stat) = fstatat(&dir, name.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW) else {
            continue;
        };
        let path = format!("{prefix}{name}");
        if SFlag::from_bits_truncate(stat.st_mode) != SFlag::S_IFDIR {
            listing.open.insert(path);
        } else if !GENERATED.contains(&name.as_str()) {
            match Dir::openat(&dir, name.as_str(), directory_flags(), Mode::empty()) {
                Ok(child) => {
                    walk(child, &format!("{path}/"), depth + 1, remaining, listing)?;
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

    fn run(root: &Path, args: &[&str]) {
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
    fn shop() -> (tempfile::TempDir, PathBuf) {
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
        let layouts: [(&str, fn(&Path)); 9] = [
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

    #[tokio::test]
    async fn edits_inside_a_nested_repository_are_named() {
        let (_tmp, root) = shop();
        run(&root, &["submodule", "add", "-q", "../lib", "libs/common"]);
        run(&root, &["clone", "-q", "../lib", "vendor"]);
        save(&root);
        let before = state(&root).await;
        for (file, text) in [("libs/common/src/cart.js", "a"), ("vendor/new.js", "b")] {
            fs::write(root.join(file), text).unwrap();
        }
        let edited = state(&root).await;
        assert_eq!(
            edited.changed_since(&before),
            ["libs/common/src/cart.js", "vendor/new.js"]
        );
        // Committing there keeps every file as it was.
        save(&root.join("vendor"));
        assert_eq!(state(&root).await.revision(), edited.revision());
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
        fs::create_dir(root.join(".git")).unwrap();
        let error = SourceState::read(&root).await.unwrap_err();
        assert_eq!(error.path, ".git");
        fs::remove_dir(root.join(".git")).unwrap();

        // A closed folder is unusual, but nothing in the project can use it.
        let closed = root.join("data");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0)).unwrap();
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
        run(&root, &["config", "filter.a=b.clean", "touch ran-filter"]);
        assert_eq!(SourceState::read(&root).await.unwrap_err().path, ".git");
        assert!(!root.join("ran-filter").exists());
    }
}
