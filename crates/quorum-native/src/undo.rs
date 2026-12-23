//! Checkpoint ordinary project files without staging, stashing or resetting.
//! Only the bytes of changed files are retained, outside the project.
mod keep;
mod lines;
mod listing;
mod marks;
mod restore;
mod shell;
mod snapshot;
#[cfg(test)]
mod tests;
mod touched;
mod verification;
use crate::{Result, tools::git_bytes};
use base64::{Engine, engine::general_purpose::STANDARD};
pub(crate) use keep::Keeper;
pub(crate) use lines::Lines;
pub(crate) use listing::{compare, unfiltered, unsaved};
use nix::{
    dir::Dir,
    errno::Errno,
    fcntl::{AtFlags, OFlag, openat, renameat},
    sys::stat::{Mode, SFlag, fstatat, mkdirat},
    unistd::{UnlinkatFlags::NoRemoveDir, fsync, linkat, unlinkat},
};
pub(crate) use restore::{Restore, apply, moved, plan, preview, review_files, verify_parent};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
pub use snapshot::{Snapshot, finish, snapshot};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path},
};
pub(crate) use touched::Touched;
use uuid::Uuid;
pub(crate) use verification::verification_stamp;

const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_TOTAL: usize = 96 * 1024 * 1024;
const CHANGED_LIMIT: usize = 32 * 1024 * 1024;
pub(crate) const REVIEW_HISTORY: usize = 24;

// Keep the normal undo window, plus older edits from the current request so a
// reviewer can follow an entire plan across retries. A new batch ages them out.
pub(crate) fn remember(history: &mut Vec<Value>, record: Value) -> Vec<Uuid> {
    history.insert(0, record);
    let current = &history[0];
    let depth = history
        .iter()
        .take(REVIEW_HISTORY)
        .take_while(|r| {
            current["batch"].as_str().is_some_and(|id| !id.is_empty())
                && r["batch"] == current["batch"]
                && r["worktree"] == current["worktree"]
        })
        .count();
    let keep = depth.max(8).min(history.len());
    let mut expired: Vec<_> = history
        .drain(keep..)
        .filter_map(|r| Uuid::parse_str(r["id"].as_str()?).ok())
        .collect();
    expired.retain(|id| {
        !history
            .iter()
            .any(|r| r["id"].as_str().and_then(|s| Uuid::parse_str(s).ok()) == Some(*id))
    });
    expired
}

#[test]
fn long_plans_keep_the_same_request_until_the_next_edit() {
    let mut history = Vec::new();
    let entry = |batch, run| json!({"batch":batch,"runId":run,"id":Uuid::new_v4().to_string()});
    for i in 0..REVIEW_HISTORY {
        assert!(remember(&mut history, entry("plan", i)).is_empty());
    }
    assert_eq!(history.last().unwrap()["runId"], 0);
    assert_eq!(remember(&mut history, entry("plan", 24)).len(), 1);
    assert_eq!(history.len(), REVIEW_HISTORY);
    assert_eq!(
        remember(&mut history, entry("next", 1)).len(),
        REVIEW_HISTORY - 7
    );
    assert_eq!(history.len(), 8);
}
const CONFLICT: &str = "UNDO_CONFLICT";
const IO: &str = "UNDO_IO";

#[derive(Clone, PartialEq)]
struct Image {
    mode: u32,
    bytes: Vec<u8>,
}
impl Image {
    fn encode(image: Option<&Self>) -> Value {
        image.map_or(
            Value::Null,
            |i| json!({"mode":i.mode,"data":STANDARD.encode(&i.bytes)}),
        )
    }
    fn decode(value: &Value) -> Result<Option<Self>> {
        if value.is_null() {
            return Ok(None);
        }
        let mode = value["mode"].as_u64().filter(|n| *n <= 0o777).ok_or(IO)? as u32;
        let bytes = STANDARD
            .decode(value["data"].as_str().ok_or(IO)?)
            .map_err(|_| IO)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(IO);
        }
        Ok(Some(Self { mode, bytes }))
    }
}

fn change_kind(before: Option<&Image>, after: Option<&Image>) -> &'static str {
    match (before, after) {
        (None, _) => "add",
        (_, None) => "delete",
        _ => "modify",
    }
}

// Source text for panels and checks. This stays narrower than the shared file
// rule: a check must not start to trust a script in a hidden folder.
fn plain(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| {
            let s = part.to_ascii_lowercase();
            !s.is_empty()
                && !s.starts_with('.')
                && !s.chars().any(char::is_control)
                && !matches!(
                    s.as_str(),
                    "id_rsa" | "id_ed25519" | "credentials" | "credentials.json" | "secrets.json"
                )
                && ![
                    ".pem",
                    ".key",
                    ".p12",
                    ".pfx",
                    ".mobileprovision",
                    ".keystore",
                ]
                .iter()
                .any(|ext| s.ends_with(ext))
        })
}
fn plain_parent<'a>(project: &Path, path: &'a str) -> Result<(Dir, &'a str)> {
    if !plain(path) {
        return Err(CONFLICT);
    }
    parent_no_links(project, path)
}
fn parent<'a>(project: &Path, path: &'a str) -> Result<(Dir, &'a str)> {
    if !crate::file_rule::inside(path) {
        return Err(CONFLICT);
    }
    parent_no_links(project, path)
}
/// None when a folder on the way does not exist, for example because the step
/// removed it together with its files.
fn existing_parent<'a>(project: &Path, path: &'a str) -> Result<Option<(Dir, &'a str)>> {
    if !crate::file_rule::inside(path) {
        return Err(CONFLICT);
    }
    let mut dir = Dir::open(project, directory_flags(), Mode::empty()).map_err(|_| CONFLICT)?;
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    for folder in folders.split('/').filter(|part| !part.is_empty()) {
        dir = match openat(&dir, folder, directory_flags(), Mode::empty()) {
            Ok(fd) => Dir::from_fd(fd).map_err(|_| CONFLICT)?,
            Err(Errno::ENOENT) => return Ok(None),
            Err(_) => return Err(CONFLICT),
        };
    }
    Ok(Some((dir, name)))
}
fn image_at(project: &Path, path: &str, limit: u64) -> Result<Option<Image>> {
    match existing_parent(project, path)? {
        Some((dir, name)) => read_limited(&dir, name, limit),
        None => Ok(None),
    }
}
fn directory_flags() -> OFlag {
    OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_DIRECTORY | OFlag::O_RDONLY
}
fn parent_no_links<'a>(project: &Path, path: &'a str) -> Result<(Dir, &'a str)> {
    let flags = directory_flags();
    let mut dir = Dir::open(project, flags, Mode::empty()).map_err(|_| CONFLICT)?;
    let mut iter = Path::new(path).components().peekable();
    while let Some(Component::Normal(name)) = iter.next() {
        if iter.peek().is_none() {
            return Ok((dir, name.to_str().ok_or(CONFLICT)?));
        }
        dir = Dir::from_fd(openat(&dir, name, flags, Mode::empty()).map_err(|_| CONFLICT)?)
            .map_err(|_| CONFLICT)?;
    }
    Err(CONFLICT)
}
/// Hash the same bounded, single-link snapshot used by checkpoints. The
/// caller receives no file contents, including for untracked build outputs.
pub(crate) fn file_sha256(project: &Path, path: &str) -> Result<String> {
    let (dir, name) = plain_parent(project, path)?;
    let image = read(&dir, name)?.ok_or(IO)?;
    Ok(format!("{:x}", Sha256::digest(image.bytes)))
}

pub(crate) fn read_text(project: &Path, path: &str, limit: u64) -> Result<String> {
    let (dir, name) = plain_parent(project, path)?;
    text(read_limited(&dir, name, limit)?)
}

/// The text of a changed file for the change list. The caller applies the
/// shared file rule first.
pub(crate) fn changed_text(project: &Path, path: &str, limit: u64) -> Result<String> {
    let (dir, name) = parent(project, path)?;
    text(read_limited(&dir, name, limit)?)
}

fn text(image: Option<Image>) -> Result<String> {
    let bytes = image.ok_or(IO)?.bytes;
    if bytes.contains(&0) {
        return Err(IO);
    }
    String::from_utf8(bytes).map_err(|_| IO)
}

fn read(dir: &Dir, name: &str) -> Result<Option<Image>> {
    read_limited(dir, name, MAX_FILE)
}
fn read_limited(dir: &Dir, name: &str, limit: u64) -> Result<Option<Image>> {
    let stat = match fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Err(Errno::ENOENT) => return Ok(None),
        Ok(stat) => stat,
        _ => return Err(CONFLICT),
    };
    if SFlag::from_bits_truncate(stat.st_mode) != SFlag::S_IFREG {
        return Err(CONFLICT);
    }
    let flags = OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
    let f = File::from(openat(dir, name, flags, Mode::empty()).map_err(|_| CONFLICT)?);
    let meta = f.metadata().map_err(|_| IO)?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.len() > MAX_FILE.min(limit)
        || meta.mode() & 0o7000 != 0
    {
        return Err(CONFLICT);
    }
    let mut bytes = Vec::new();
    f.take(MAX_FILE.min(limit) + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| IO)?;
    if bytes.len() as u64 != meta.len() {
        return Err(CONFLICT);
    }
    Ok(Some(Image {
        mode: meta.mode() & 0o777,
        bytes,
    }))
}

// Move aside and verify the actual inode before publishing. A concurrent
// creator wins: linkat never replaces it, and the displaced copy is retained.
fn replace(dir: &Dir, name: &str, expected: Option<&Image>, target: Option<&Image>) -> Result<()> {
    if read(dir, name)?.as_ref() != expected {
        return Err(CONFLICT);
    }
    let backup = format!(".quorum-old-{}", Uuid::new_v4());
    let part = format!(".quorum-new-{}", Uuid::new_v4());
    let remove = |path: &str| unlinkat(dir, path, NoRemoveDir).map_err(|_| IO);
    let install = |path: &str| linkat(dir, path, dir, name, AtFlags::empty()).map_err(|_| CONFLICT);
    if let Some(image) = target {
        let flags = OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_WRONLY | OFlag::O_CLOEXEC;
        let mut f = File::from(
            openat(dir, part.as_str(), flags, Mode::from_bits_truncate(0o600)).map_err(|_| IO)?,
        );
        if f.write_all(&image.bytes)
            .and_then(|_| f.set_permissions(std::fs::Permissions::from_mode(image.mode)))
            .and_then(|_| f.sync_all())
            .is_err()
        {
            let _ = remove(&part);
            return Err(IO);
        }
    }
    let mut displaced = false;
    let result = (|| {
        if expected.is_some() {
            renameat(dir, name, dir, backup.as_str()).map_err(|_| CONFLICT)?;
            displaced = true;
            if read(dir, &backup)?.as_ref() != expected {
                return Err(CONFLICT);
            }
        }
        if target.is_some() {
            install(&part)?;
        }
        Ok(())
    })();
    if target.is_some() {
        remove(&part)?;
    }
    if displaced {
        if result.is_err() {
            install(&backup).map_err(|_| "UNDO_RACE")?;
        }
        remove(&backup)?;
    }
    fsync(dir).map_err(|_| IO)?;
    result
}
