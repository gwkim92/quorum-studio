//! Checkpoint ordinary project files without staging, stashing or resetting.
//! Only the bytes of changed files are retained, outside the project.
mod verification;
use crate::{Result, tools::git_bytes};
use base64::{Engine, engine::general_purpose::STANDARD};
use nix::{
    dir::Dir,
    errno::Errno,
    fcntl::{AtFlags, OFlag, openat, renameat},
    sys::stat::{Mode, SFlag, fstatat},
    unistd::{UnlinkatFlags::NoRemoveDir, fsync, linkat, unlinkat},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path},
};
use uuid::Uuid;
#[cfg(test)]
pub(crate) use verification::inner;
pub(crate) use verification::{
    History, SourceState, Unreadable, Unsaved, current_text, up_to_inner, verification_stamp,
};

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

#[derive(PartialEq)]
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

fn eligible(path: &str) -> bool {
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
fn parent<'a>(project: &Path, path: &'a str) -> Result<(Dir, &'a str)> {
    if !eligible(path) {
        return Err(CONFLICT);
    }
    parent_no_links(project, path)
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
    let (dir, name) = parent(project, path)?;
    let image = read(&dir, name)?.ok_or(IO)?;
    Ok(format!("{:x}", Sha256::digest(image.bytes)))
}

pub(crate) fn read_text(project: &Path, path: &str, limit: u64) -> Result<String> {
    let (dir, name) = parent(project, path)?;
    let bytes = read_limited(&dir, name, limit)?.ok_or(IO)?.bytes;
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
fn replace(dir: &Dir, name: &str, expected: Option<Image>, target: Option<Image>) -> Result<()> {
    if read(dir, name)? != expected {
        return Err(CONFLICT);
    }
    let backup = format!(".quorum-old-{}", Uuid::new_v4());
    let part = format!(".quorum-new-{}", Uuid::new_v4());
    let remove = |path: &str| unlinkat(dir, path, NoRemoveDir).map_err(|_| IO);
    let install = |path: &str| linkat(dir, path, dir, name, AtFlags::empty()).map_err(|_| CONFLICT);
    if let Some(ref image) = target {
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
            if read(dir, &backup)? != expected {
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

async fn git(project: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let (data, truncated) = git_bytes(project, args, 8 * 1024 * 1024).await?;
    if truncated {
        return Err("UNDO_LIMIT");
    }
    Ok(data)
}
async fn identity(project: &Path) -> Result<String> {
    let head = git(project, &["rev-parse", "--verify", "HEAD"]).await?;
    let branch = git(project, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    let index = git(project, &["ls-files", "--stage", "-z", "--", "."]).await?;
    Ok(format!(
        "{:x}",
        Sha256::new()
            .chain_update(head)
            .chain_update(branch)
            .chain_update(index)
            .finalize()
    ))
}
pub struct Snapshot {
    key: String,
    files: BTreeMap<String, Option<Image>>,
    skipped: BTreeSet<String>,
    skipped_stats: Option<[u8; 32]>,
    ignored: BTreeSet<String>,
}
impl Snapshot {
    pub(crate) fn complete(&self) -> bool {
        self.skipped_stats.is_some()
    }
}

// Hidden and oversized files must never enter a checkpoint. For deciding
// whether a silent step can be resumed, compare metadata only in memory.
// Never follow a link, open a skipped file, or persist its name or digest.
fn skipped_stats(project: &Path, paths: &BTreeSet<String>) -> Option<[u8; 32]> {
    if paths.len() > 20_000 {
        return None;
    }
    let mut hash = Sha256::new();
    for path in paths {
        let (dir, name) = parent_no_links(project, path).ok()?;
        let st = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).ok()?;
        if SFlag::from_bits_truncate(st.st_mode) != SFlag::S_IFREG || st.st_nlink != 1 {
            return None;
        }
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update(st.st_dev.to_le_bytes());
        hash.update(st.st_ino.to_le_bytes());
        hash.update(st.st_mode.to_le_bytes());
        hash.update(st.st_size.to_le_bytes());
        hash.update(st.st_mtime.to_le_bytes());
        hash.update(st.st_mtime_nsec.to_le_bytes());
        hash.update(st.st_ctime.to_le_bytes());
        hash.update(st.st_ctime_nsec.to_le_bytes());
    }
    Some(hash.finalize().into())
}
fn priority(name: &str) -> u8 {
    let ext = Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" | "toml" | "js" | "ts" | "tsx" | "jsx" | "mjs" | "css" | "html" | "json" | "yaml"
        | "yml" | "cs" | "asmdef" | "swift" | "py" | "c" | "cpp" | "h" | "kt" | "java" | "go"
        | "md" | "sh" | "shader" | "hlsl" | "gd" => 0,
        "fbx" | "blend" | "glb" | "png" | "jpg" | "wav" | "mp3" | "mp4" | "webm" | "pdf"
        | "zip" => 2,
        _ => 1,
    }
}

pub async fn snapshot(project: &Path) -> Result<Snapshot> {
    let key = identity(project).await?;
    let names = git(
        project,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ],
    )
    .await?;
    let excluded = git(
        project,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
            "--",
            ".",
        ],
    )
    .await?;
    let mut ignored = BTreeSet::new();
    for item in excluded.split(|c| *c == 0).filter(|p| !p.is_empty()) {
        ignored.insert(
            std::str::from_utf8(item)
                .map_err(|_| "UNDO_PATH")?
                .trim_end_matches('/')
                .to_owned(),
        );
    }
    let project = project.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut remaining = MAX_TOTAL;
        let mut files = BTreeMap::new();
        let mut skipped = BTreeSet::new();
        let mut paths = Vec::new();
        for raw in names.split(|b| *b == 0).filter(|b| !b.is_empty()) {
            let name = std::str::from_utf8(raw).map_err(|_| "UNDO_PATH")?;
            if paths.len() >= 100_000 {
                return Err("UNDO_LIMIT");
            }
            paths.push(name);
        }
        paths.sort_by_cached_key(|name| priority(name));
        for (index, name) in paths.into_iter().enumerate() {
            if index >= 20000 || remaining == 0 || !eligible(name) {
                skipped.insert(name.to_owned());
                continue;
            }
            match parent(&project, name)
                .and_then(|(dir, file)| read_limited(&dir, file, remaining as u64))
            {
                Ok(image) => {
                    remaining -= image.as_ref().map_or(0, |i| i.bytes.len());
                    files.insert(name.to_owned(), image);
                }
                Err(_) => {
                    skipped.insert(name.to_owned());
                }
            }
        }
        Ok(Snapshot {
            key,
            files,
            skipped_stats: skipped_stats(&project, &skipped),
            skipped,
            ignored,
        })
    })
    .await
    .map_err(|_| IO)?
}

pub async fn finish(
    before: Result<Snapshot>,
    project: &Path,
    store: &Path,
) -> Result<(Value, bool)> {
    let before = before?;
    let after = snapshot(project).await?;
    if before.key != after.key {
        return Err("UNDO_GIT_CHANGED");
    }
    let store = store.to_owned();
    tokio::task::spawn_blocking(move || {
        let names: BTreeSet<_> = before.files.keys().chain(after.files.keys()).collect();
        let mut changes = Vec::new();
        let mut rows = Vec::new();
        let mut total = 0;
        for name in names {
            let ignored = Path::new(name)
                .ancestors()
                .filter_map(Path::to_str)
                .any(|path| before.ignored.contains(path) || after.ignored.contains(path));
            if ignored || before.skipped.contains(name) || after.skipped.contains(name) {
                continue;
            }
            let a = before.files.get(name).and_then(Option::as_ref);
            let b = after.files.get(name).and_then(Option::as_ref);
            if a == b {
                continue;
            }
            total += a.map_or(0, |i| i.bytes.len()) + b.map_or(0, |i| i.bytes.len());
            if total > CHANGED_LIMIT || changes.len() >= 250 {
                return Err("UNDO_LIMIT");
            }
            let kind = if a.is_none() {
                "add"
            } else if b.is_none() {
                "delete"
            } else {
                "modify"
            };
            changes.push(json!({"path":name,"kind":kind,"undone":false,"before":a.map(|i|i.bytes.len()),"after":b.map(|i|i.bytes.len())}));
            rows.push(json!({"path":name,"before":Image::encode(a),"after":Image::encode(b)}));
        }
        let id = Uuid::new_v4().to_string();
        let text = json!({"key":before.key,"rows":rows}).to_string();
        let hash = format!("{:x}", Sha256::digest(&text));
        if !changes.is_empty() {
            quorum_files::create(&store.with_file_name(format!("undo-{id}.json")), &text)?;
        }
        let unchanged = changes.is_empty()
            && before.complete()
            && before.skipped_stats == after.skipped_stats
            && before.files == after.files
            && before.ignored == after.ignored;
        Ok((
            json!({"id":id,"hash":hash,"changes":changes,"skipped":before.skipped.union(&after.skipped).count()}),
            unchanged,
        ))
    })
    .await
    .map_err(|_| IO)?
}

fn checkpoint(store: &Path, record: &Value, index: usize, redo: bool) -> Result<Value> {
    let id = Uuid::parse_str(record["id"].as_str().ok_or(IO)?).map_err(|_| IO)?;
    let path = store.with_file_name(format!("undo-{id}.json"));
    let text = quorum_files::read_bounded(&path, 48 * 1024 * 1024)?;
    if record["hash"] != format!("{:x}", Sha256::digest(&text)) {
        return Err(IO);
    }
    let data: Value = serde_json::from_str(&text).map_err(|_| IO)?;
    let row = &data["rows"][index];
    if row["path"] != record["changes"][index]["path"] || record["changes"][index]["undone"] != redo
    {
        return Err(CONFLICT);
    }
    Ok(data)
}
fn describe(image: Option<Image>) -> Value {
    let Some(image) = image else {
        return Value::Null;
    };
    let text = std::str::from_utf8(&image.bytes)
        .ok()
        .filter(|s| !s.contains('\0'))
        .map(|s| s.chars().take(12000).collect::<String>());
    json!({"mode":format!("{:03o}",image.mode),"bytes":image.bytes.len(),"truncated":text.as_ref().is_some_and(|t|t.len()<image.bytes.len()),"text":text})
}
pub fn preview(store: &Path, record: &Value, index: usize, redo: bool) -> Result<Value> {
    let data = checkpoint(store, record, index, redo)?;
    let row = &data["rows"][index];
    Ok(
        json!({"before":describe(Image::decode(&row["before"])?),"after":describe(Image::decode(&row["after"])?) }),
    )
}

// Use exactly this step's verified before/after bytes. Reading the live tree
// against HEAD would also attribute pre-existing user changes to the writer.
pub(crate) fn review_files(
    store: &Path,
    record: &Value,
    indices: &[usize],
) -> Result<Vec<(String, String, String)>> {
    let Some(&first) = indices.first() else {
        return Ok(vec![]);
    };
    let data = checkpoint(store, record, first, false)?;
    if data["rows"].as_array().ok_or(IO)?.len() != record["changes"].as_array().ok_or(IO)?.len() {
        return Err(CONFLICT);
    }
    fn text(image: &Value, remaining: &mut usize) -> Option<String> {
        if image.is_null() {
            return Some(String::new());
        }
        let allowed = (*remaining).min(512 * 1024);
        if image["data"].as_str()?.len() > allowed.div_ceil(3) * 4 {
            return None;
        }
        let bytes = Image::decode(image).ok()??.bytes;
        *remaining = remaining.checked_sub(bytes.len())?;
        if bytes.len() > allowed || bytes.contains(&0) {
            return None;
        }
        String::from_utf8(bytes).ok()
    }
    // Reuse a single authenticated checkpoint for both the four inline
    // excerpts and dependency analysis. Preserve the original decoded-byte
    // bound across both images, even for a checkpoint full of small edits.
    let mut remaining = 4 * 2 * 512 * 1024;
    let mut result = Vec::new();
    for &index in indices.iter().take(250) {
        let change = &record["changes"][index];
        let row = &data["rows"][index];
        let name = row["path"].as_str().ok_or(IO)?;
        if change["undone"] != false || change["path"] != name || !crate::source::allowed(name) {
            return Err(CONFLICT);
        }
        if let (Some(before), Some(after)) = (
            text(&row["before"], &mut remaining),
            text(&row["after"], &mut remaining),
        ) {
            result.push((name.to_owned(), before, after));
        }
    }
    Ok(result)
}

pub(crate) fn verify_parent(
    project: &Path,
    store: &Path,
    record: &Value,
    identity: &str,
) -> Result<()> {
    let data = checkpoint(store, record, 0, false)?;
    if data["key"] != format!("{:x}", Sha256::digest(identity.as_bytes())) {
        return Err("UNDO_GIT_CHANGED");
    }
    let rows = data["rows"].as_array().ok_or(IO)?;
    if rows.len() != record["changes"].as_array().ok_or(IO)?.len() {
        return Err(CONFLICT);
    }
    for (index, row) in rows.iter().enumerate() {
        let path = row["path"].as_str().ok_or(IO)?;
        if record["changes"][index]["path"] != path {
            return Err(CONFLICT);
        }
        let (dir, name) = parent(project, path)?;
        if read(&dir, name)? != Image::decode(&row["after"])? {
            return Err(CONFLICT);
        }
    }
    Ok(())
}

pub async fn apply(
    project: &Path,
    store: &Path,
    record: &Value,
    index: usize,
    redo: bool,
) -> Result<()> {
    let data = checkpoint(store, record, index, redo)?;
    let row = &data["rows"][index];
    if data["key"] != identity(project).await? {
        return Err("UNDO_GIT_CHANGED");
    }
    let (dir, name) = parent(project, row["path"].as_str().ok_or(IO)?)?;
    let mut before = Image::decode(&row["before"])?;
    let mut after = Image::decode(&row["after"])?;
    if redo {
        std::mem::swap(&mut before, &mut after);
    }
    replace(&dir, name, after, before)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshots_budget_source_first_and_skip_sensitive_or_unsafe_paths() {
        assert!(priority("Assets/Scene.cs") < priority("Assets/scene.FBX"));
        for name in [
            "../outside",
            "/tmp/file",
            "sub/.env",
            "secret.key",
            "sub/.git/config",
            "secret.PEM",
        ] {
            assert!(!eligible(name));
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("sample"), b"data").unwrap();
        let (parent, name) = parent(dir.path(), "sample").unwrap();
        assert!(read_limited(&parent, name, 3).is_err());
        assert!(read_limited(&parent, name, 4).is_ok());
    }

    #[test]
    fn hidden_files_can_block_resumption_without_reading_or_restoring_them() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".gitignore");
        let paths = BTreeSet::from([".gitignore".to_string()]);
        std::fs::write(&file, "target/").unwrap();
        let original = skipped_stats(dir.path(), &paths).unwrap();
        assert_eq!(Some(original), skipped_stats(dir.path(), &paths));
        assert!(parent(dir.path(), ".gitignore").is_err());
        std::fs::write(&file, "new-target/").unwrap();
        assert_ne!(original, skipped_stats(dir.path(), &paths).unwrap());
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink("other", &file).unwrap();
        assert!(skipped_stats(dir.path(), &paths).is_none());
        assert!(skipped_stats(dir.path(), &BTreeSet::from(["../other".into()])).is_none());
    }

    #[test]
    fn rollback_checks_binary_bytes_and_permissions() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("file");
        std::fs::write(&path, [0, 1, 255]).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (dir, name) = parent(root.path(), "file").unwrap();
        let image = read(&dir, name).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(replace(&dir, name, image, None), Err(CONFLICT));
        let current = read(&dir, name).unwrap();
        replace(
            &dir,
            name,
            current,
            Some(Image {
                mode: 0o755,
                bytes: vec![0, 30, 255],
            }),
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [0, 30, 255]);
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o755);
    }
}
