//! The source index is never updated by a dirty-checkout patch. Keep only
//! reviewed Git identities in the private project store, outside room imports.
//! A path in a transcript or another room never grants access to a local file.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

pub(super) const CHANGED: &str = "WORKTREE_APPROVED_CHANGED";

#[derive(Clone, Deserialize, Serialize, Eq, PartialEq)]
pub(super) struct Blob {
    oid: String,
    // Present only when Git's checkout conversion changes the reviewed bytes.
    #[serde(
        default,
        rename = "worktreeOid",
        skip_serializing_if = "Option::is_none"
    )]
    worktree_oid: Option<String>,
    mode: String,
}

pub(super) type Files = BTreeMap<String, Blob>;

#[derive(Deserialize, Serialize)]
struct Ledger {
    version: u8,
    project: PathBuf,
    branch: String,
    room: String,
    files: Files,
    // A write-ahead receipt binds reverse-patch recovery to this exact review.
    #[serde(default)]
    attempt: String,
    #[serde(skip)]
    path: PathBuf,
}

fn validate(files: &Files) -> Result<()> {
    if files.len() > 512
        || files.keys().map(String::len).sum::<usize>() > 100_000
        || files.iter().any(|(name, blob)| {
            !safe(name)
                || object(&blob.oid).is_err()
                || blob
                    .worktree_oid
                    .as_deref()
                    .is_some_and(|oid| object(oid).is_err())
                || !matches!(blob.mode.as_str(), "100644" | "100755")
        })
    {
        return Err(CHANGED);
    }
    Ok(())
}

impl Ledger {
    fn place(directory: &Path, root: &Path, branch: &str, room: &str) -> Result<PathBuf> {
        let key = format!("{}\0{branch}\0{room}", root.to_str().ok_or(UNSAFE)?);
        Ok(directory.join(format!("{:x}.json", Sha256::digest(key.as_bytes()))))
    }

    fn open(root: &Path, data: &Path, branch: &str, room: &str) -> Result<Self> {
        if room.is_empty() || room.contains('\0') {
            return Err(UNSAFE);
        }
        let directory = data.canonicalize().map_err(|_| FAILED)?.join("approved");
        let path = Self::place(&directory, root, branch, room)?;
        let mut result = Ledger {
            version: 1,
            project: root.to_owned(),
            branch: branch.to_owned(),
            room: room.to_owned(),
            files: Files::new(),
            attempt: String::new(),
            path,
        };
        match directory.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(result),
            Ok(m) if m.is_dir() && m.mode() & 0o077 == 0 => (),
            _ => return Err(UNSAFE),
        }
        match result.path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(result),
            Ok(m) if m.is_file() && m.nlink() == 1 && m.mode() & 0o077 == 0 => (),
            _ => return Err(UNSAFE),
        }
        let text = quorum_files::read_bounded(&result.path, 512 * 1024).map_err(|_| CHANGED)?;
        let saved: Self = serde_json::from_str(&text).map_err(|_| CHANGED)?;
        if saved.version != 1
            || saved.project != root
            || saved.branch != branch
            || saved.room != room
        {
            return Err(CHANGED);
        }
        validate(&saved.files)?;
        result.files = saved.files;
        result.attempt = saved.attempt;
        Ok(result)
    }

    fn save(&self) -> Result<()> {
        let dir = self.path.parent().ok_or(UNSAFE)?;
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(dir) {
            if e.kind() != ErrorKind::AlreadyExists {
                return Err(FAILED);
            }
        }
        let meta = dir.symlink_metadata().map_err(|_| FAILED)?;
        if !meta.is_dir() || meta.mode() & 0o077 != 0 {
            return Err(UNSAFE);
        }
        let text = serde_json::to_string(self).map_err(|_| FAILED)?;
        quorum_files::write(&self.path, &text).map_err(|_| FAILED)
    }
}

/// The reviewed results of a project follow it to its new path. Every later
/// use compares them with the files that are really there.
pub(crate) fn move_approved(data: &Path, from: &Path, to: &Path) -> Result<()> {
    let directory = data.join("approved");
    for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
        let saved = quorum_files::read_bounded(&entry.path(), 512 * 1024)
            .ok()
            .and_then(|text| serde_json::from_str::<Ledger>(&text).ok())
            .filter(|ledger| ledger.project == from);
        let Some(mut ledger) = saved else { continue };
        ledger.project = to.to_owned();
        ledger.path = Ledger::place(&directory, to, &ledger.branch, &ledger.room)?;
        ledger.save()?;
        fs::remove_file(entry.path()).map_err(|_| FAILED)?;
    }
    Ok(())
}

// check-ignore rejects literal pathspec magic; a relative prefix makes a
// leading colon an ordinary filename. Ignore the user's index because the
// scratch index starts from HEAD, even for locally staged additions.
async fn ignored(git: Git<'_>, names: &[&str]) -> Result<HashSet<String>> {
    if names.is_empty() {
        return Ok(HashSet::new());
    }
    let paths: Vec<_> = names.iter().map(|name| format!("./{name}")).collect();
    let mut args = vec!["check-ignore", "--no-index", "--"];
    args.extend(paths.iter().map(String::as_str));
    let (status, output) = git.exec(&args, None).await?;
    match status {
        1 => Ok(HashSet::new()),
        0 if !output.is_empty() => output
            .lines()
            .map(|row| {
                // safe() excludes controls and core.quotePath=false keeps UTF-8.
                let decoded: String;
                let path = if row.starts_with('"') {
                    decoded = serde_json::from_str(row).map_err(|_| CHANGED)?;
                    decoded.as_str()
                } else {
                    row
                };
                Ok(path.strip_prefix("./").ok_or(CHANGED)?.to_owned())
            })
            .collect(),
        _ => Err(CHANGED),
    }
}

fn hashes(output: &str, count: usize) -> Result<impl Iterator<Item = &str>> {
    if output.lines().count() != count {
        return Err(CHANGED);
    }
    Ok(output.lines())
}

// Git applies checkout conversions when writing a patch. Predict the exact
// working bytes before changing the source and retain both identities. Git's
// settings check already forbids configured external filters. Also reject
// attributes with unsupported or non-reversible conversions on these paths.
async fn project_blobs(git: Git<'_>, review: &str, before: &Files, next: &mut Files) -> Result<()> {
    let mut names = Vec::new();
    for (name, blob) in next.iter_mut() {
        if let Some(old) = before
            .get(name)
            .filter(|old| old.oid == blob.oid && old.mode == blob.mode)
        {
            blob.worktree_oid.clone_from(&old.worktree_oid);
        } else {
            names.push(name.clone());
        }
    }
    if names.is_empty() {
        return Ok(());
    }
    let mut attrs = vec![
        "check-attr",
        "-z",
        "filter",
        "ident",
        "working-tree-encoding",
        "--",
    ];
    attrs.extend(names.iter().map(String::as_str));
    let attrs = git.run(&attrs).await?;
    let mut values = attrs.split_terminator('\0').skip(2).step_by(3);
    if values.clone().count() != names.len() * 3
        || values.any(|value| !matches!(value, "unspecified" | "unset"))
    {
        return Err(UNSAFE);
    }
    let temp = tempfile::tempdir().map_err(|_| FAILED)?;
    let index = temp.path().join("index");
    let scratch = Git {
        cwd: git.cwd,
        index: Some(&index),
    };
    scratch.run(&["read-tree", object(review)?]).await?;
    let out = temp.path().join("files");
    let prefix = format!("--prefix={}/", out.to_str().ok_or(UNSAFE)?);
    let mut checkout = vec!["checkout-index", &prefix, "--"];
    checkout.extend(names.iter().map(String::as_str));
    scratch.run(&checkout).await?;
    let mut total = 0;
    let mut paths = Vec::new();
    for name in &names {
        let file = quorum_files::open_media(&out, Path::new(name), 32 * 1024 * 1024)
            .map_err(|_| UNSAFE)?;
        total += file.metadata().map_err(|_| FAILED)?.len();
        if total > 128 * 1024 * 1024 {
            return Err(UNSAFE);
        }
        paths.push(out.join(name).to_str().ok_or(UNSAFE)?.to_owned());
    }
    let mut args = vec!["hash-object", "--no-filters", "--"];
    args.extend(paths.iter().map(String::as_str));
    let raw = git.run(&args).await?;
    for (name, desc) in names.iter().zip(hashes(&raw, names.len())?) {
        let value = next.get_mut(name).ok_or(CHANGED)?;
        if desc != value.oid {
            value.worktree_oid = Some(object(desc)?.to_owned());
        }
    }
    Ok(())
}

// Reading a validated name from status alone is insufficient. Check every
// ancestor, link count, file mode and exact bytes before accepting the blob.
async fn excluded(git: Git<'_>, files: &Files, state: &str) -> Result<Vec<String>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let candidates: HashSet<_> = state
        .split_terminator('\0')
        .filter_map(|row| {
            row.strip_prefix("?? ")
                .or_else(|| row.strip_prefix("A  "))
                .or_else(|| row.strip_prefix("AM "))
        })
        .filter(|name| files.contains_key(*name))
        .collect();
    let mut args = vec!["hash-object", "--no-filters", "--"];
    let mut omitted = Vec::new();
    let mut size = 0;
    for (name, blob) in files {
        let meta = candidates
            .contains(name.as_str())
            .then(|| quorum_files::open_media(git.cwd, Path::new(name), 32 * 1024 * 1024).ok())
            .flatten()
            .and_then(|file| file.metadata().ok());
        if let Some(meta) = meta.filter(|m| (m.mode() & 0o100 != 0) == (blob.mode == "100755")) {
            size += meta.len();
            if size > 128 * 1024 * 1024 {
                return Err(UNSAFE);
            }
            args.push(name);
        } else {
            omitted.push(name.clone());
        }
    }
    if args.len() > 3 {
        let ignored = ignored(git, &args[3..]).await?;
        let raw = git.run(&args).await.map_err(|_| CHANGED)?;
        for (&name, hash) in args[3..].iter().zip(hashes(&raw, args.len() - 3)?) {
            let blob = &files[name];
            if ignored.contains(name) || blob.worktree_oid.as_deref().unwrap_or(&blob.oid) != hash {
                omitted.push(name.to_owned());
            }
        }
    }
    omitted.sort();
    Ok(omitted)
}

pub(super) async fn baseline(
    git: Git<'_>,
    data: &Path,
    branch: &str,
    head: &str,
    room: &str,
    state: &str,
) -> Result<(Files, Vec<String>)> {
    let mut ledger = Ledger::open(git.cwd, data, branch, room)?;
    if !ledger.files.is_empty() {
        // Once committed, a file belongs to the normal tracked snapshot.
        // Absence from status alone may instead mean deletion or a new ignore rule.
        let mut args = vec!["ls-tree", "-r", "-z", "--name-only", head, "--"];
        args.extend(ledger.files.keys().map(String::as_str));
        let tracked = git.run(&args).await?;
        let before = ledger.files.len();
        for name in tracked.split_terminator('\0') {
            ledger.files.remove(name);
        }
        if before != ledger.files.len() {
            ledger.save()?;
        }
    }
    let omitted = excluded(git, &ledger.files, state).await?;
    for name in &omitted {
        ledger.files.remove(name);
    }
    // Compare the staged snapshot against canonical Git blob identities.
    for blob in ledger.files.values_mut() {
        blob.worktree_oid = None;
    }
    Ok((ledger.files, omitted))
}

// Diff against the real source HEAD, not the previous snapshot. This carries
// forward unchanged additions and retires deletions over arbitrarily many runs.
pub(super) async fn additions(git: Git<'_>, head: &str, tree: &str) -> Result<Files> {
    let raw = git
        .run(&[
            "diff",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--diff-filter=A",
            "-z",
            object(head)?,
            object(tree)?,
            "--",
        ])
        .await?;
    let mut rows = raw.split_terminator('\0');
    let mut files = Files::new();
    while let Some(meta) = rows.next() {
        let mut fields = meta.split(' ');
        let mode = fields.nth(1).ok_or(UNSAFE)?.to_owned();
        let oid = fields.nth(1).ok_or(UNSAFE)?.to_owned();
        let path = rows.next().ok_or(UNSAFE)?;
        files.insert(
            path.to_owned(),
            Blob {
                oid,
                mode,
                worktree_oid: None,
            },
        );
    }
    validate(&files)?;
    Ok(files)
}

pub(super) struct Publication {
    ledger: Ledger,
    next: Files,
    proposed: Files,
    pub(super) replay: bool,
}

impl Publication {
    pub(super) async fn check(
        git: Git<'_>,
        data: &Path,
        room: &str,
        record: &Value,
    ) -> Result<Self> {
        let mut ledger = Ledger::open(git.cwd, data, string(record, "branch")?, room)?;
        let head = string(record, "sourceHead")?;
        let review = string(record, "reviewTree")?;
        let mut next = additions(git, head, review).await?;
        let mut before = additions(git, head, string(record, "base")?).await?;
        for (name, blob) in &mut before {
            if let Some(saved) = ledger.files.get(name).filter(|old| old.oid == blob.oid) {
                blob.worktree_oid.clone_from(&saved.worktree_oid);
            }
        }
        project_blobs(git, review, &before, &mut next).await?;
        let attempt = format!("{}:{review}", string(record, "id")?);
        let mut withheld = Files::new();
        for item in record["excludedApproved"].as_array().into_iter().flatten() {
            let name = item.as_str().ok_or(CHANGED)?;
            let path = Path::new(name);
            if next
                .keys()
                .any(|p| Path::new(p).starts_with(path) || path.starts_with(p))
            {
                return Err(CHANGED);
            }
            withheld.insert(
                name.to_owned(),
                ledger.files.get(name).ok_or(CHANGED)?.clone(),
            );
        }
        let mut proposed = next.clone();
        proposed.extend(withheld.clone());
        validate(&proposed)?;
        let mut prior = before.clone();
        prior.extend(withheld);
        let mut replay = false;
        if !before.is_empty() || !next.is_empty() || prior != ledger.files {
            let state = git.status(false).await?;
            // Never let a reverse-applicable patch adopt an existing local
            // file, even if the user happened to write identical content.
            let collision = state
                .split_terminator('\0')
                .filter_map(|row| row.get(3..))
                .any(|p| next.contains_key(p) && !before.contains_key(p));
            let original = prior == ledger.files
                && !collision
                && excluded(git, &before, &state).await?.is_empty()
                && next
                    .keys()
                    .filter(|p| !before.contains_key(*p))
                    .all(|p| ensure_absent(git.cwd, p).is_ok());
            if !original {
                if ledger.attempt != attempt || !excluded(git, &next, &state).await?.is_empty() {
                    return Err(CHANGED);
                }
                for path in before.keys().filter(|p| !next.contains_key(*p)) {
                    ensure_absent(git.cwd, path).map_err(|_| CHANGED)?;
                }
                replay = true;
            } else if before != next {
                let names: Vec<_> = next.keys().map(String::as_str).collect();
                if !ignored(git, &names).await?.is_empty() {
                    return Err(CHANGED);
                }
                ledger.attempt = attempt;
            }
        }
        Ok(Self {
            ledger,
            next,
            proposed,
            replay,
        })
    }

    pub(super) fn changes(&self) -> bool {
        self.proposed != self.ledger.files
    }

    // Only a patch that passed Git's preflight is eligible for crash recovery.
    pub(super) fn begin(&self) -> Result<()> {
        if self.changes() {
            self.ledger.save()?;
        }
        Ok(())
    }

    pub(super) async fn finish(mut self, git: Git<'_>) -> Result<()> {
        if self.changes() {
            if !excluded(git, &self.next, &git.status(false).await?)
                .await?
                .is_empty()
            {
                return Err(CHANGED);
            }
            self.ledger.files = self.proposed;
            self.ledger.save()?;
        }
        Ok(())
    }
}
