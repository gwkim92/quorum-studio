//! What the files behind a result held when its card appeared, to tell at the
//! click whether they are still the same. Only digests are kept. A protected
//! file is never opened: its size and time have to do.
use super::*;
use crate::{source, tools::git_bytes, undo};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, DirEntry, Metadata},
    io::ErrorKind,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::PathBuf,
};

/// Nobody can say whether the files are still the same.
pub(super) const UNKNOWN: &str = "FILES_UNKNOWN";
// With more files than this the folder counts as a whole.
const FILES: usize = 2_000;
const ENTRIES: usize = 200_000;
const IGNORED: u64 = 4 * 1024 * 1024;
// Written by tools all the time, also while nobody edits. These names count
// only where no repository says what is ignored: it may well keep a `dist`.
const GENERATED: [&str; 14] = [
    ".cache",
    ".next",
    ".venv",
    "Library",
    "Logs",
    "Temp",
    "__pycache__",
    "build",
    "coverage",
    "dist",
    "node_modules",
    "obj",
    "target",
    "tmp",
];

/// The state of the named files. Without names it is the one of the whole
/// folder, because an edit that left no record can be anywhere.
pub(super) async fn state(
    root: &Path,
    files: Option<Vec<String>>,
    protected: Vec<String>,
) -> Result<Value> {
    let Some(files) = files.filter(|files| files.len() <= FILES) else {
        return Ok(json!({"all":folder(root).await?}));
    };
    let root = root.to_owned();
    let marks = classic::project_read(move || {
        if !root.is_dir() {
            return Err(UNKNOWN);
        }
        let mut marks = serde_json::Map::new();
        for path in files {
            let mark = mark(&root, &path)?;
            marks.insert(path, json!(mark));
        }
        Ok(json!({"files":marks,"protected":together(&root, &protected)?}))
    });
    marks.await.map_err(|_| UNKNOWN)
}

/// None is a file that does not exist. One that cannot be read as a plain
/// file, such as a link or a very large one, counts like a protected one.
fn mark(root: &Path, path: &str) -> Result<Option<String>> {
    let meta = match root.join(path).symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Err(_) => return Err(UNKNOWN),
    };
    let content = source::allowed(path)
        .then(|| undo::file_sha256(root, path).ok())
        .flatten();
    Ok(Some(match content {
        Some(hash) => format!("{:o} {hash}", meta.mode()),
        None => outside(&meta),
    }))
}

fn outside(meta: &Metadata) -> String {
    let (mode, size) = (meta.mode(), meta.len());
    format!("{mode:o} {size} {}.{}", meta.mtime(), meta.mtime_nsec())
}

// The names of protected files do not leave the project either.
fn together(root: &Path, paths: &[String]) -> Result<Option<String>> {
    if paths.is_empty() {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    for path in paths {
        let mark = mark(root, path)?.unwrap_or_default();
        hash.update(format!("{path}\0{mark}\0"));
    }
    Ok(Some(format!("{:x}", hash.finalize())))
}

// A folder can be too large or too unusual to read all of it.
async fn folder(root: &Path) -> Result<String> {
    if let Ok(stamp) = undo::verification_stamp(root).await {
        return Ok(stamp);
    }
    let ignored = ignored(root).await;
    let root = root.to_owned();
    let outline = classic::project_read(move || outline(root, ignored));
    outline.await.map_err(|_| UNKNOWN)
}

fn repository(folder: &Path) -> bool {
    folder.join(".git").symlink_metadata().is_ok()
}

/// None without a repository. If it cannot be asked, nothing is ignored.
async fn ignored(root: &Path) -> Option<HashSet<PathBuf>> {
    if !root.ancestors().any(repository) {
        return None;
    }
    let args = [
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ];
    let list = git_bytes(root, &args, IGNORED).await;
    let list = list.ok().filter(|(_, cut)| !cut).unwrap_or_default().0;
    let names = list.split(|b| *b == 0).filter(|name| !name.is_empty());
    Some(names.map(|n| root.join(OsStr::from_bytes(n))).collect())
}

fn outline(root: PathBuf, ignored: Option<HashSet<PathBuf>>) -> Result<String> {
    let mut hash = Sha256::new();
    let mut left = ENTRIES;
    let mut folders = vec![(root.clone(), ignored.is_none())];
    let ignored = ignored.unwrap_or_default();
    while let Some((folder, by_name)) = folders.pop() {
        let by_name = by_name && !repository(&folder);
        hash.update(folder.as_os_str().as_encoded_bytes());
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            // An agent runs as the same user, so it could not open this either.
            Err(_) if folder != root => {
                hash.update("\0closed");
                continue;
            }
            Err(_) => return Err(UNKNOWN),
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        left = left.checked_sub(entries.len()).ok_or(UNKNOWN)?;
        entries.sort_by_key(DirEntry::file_name);
        for entry in entries {
            let (name, path) = (entry.file_name(), entry.path());
            let generated = by_name && GENERATED.iter().any(|known| name == *known);
            if generated || name == ".git" || ignored.contains(&path) {
                continue;
            }
            let meta = entry.metadata().ok();
            if meta.as_ref().is_some_and(Metadata::is_dir) {
                folders.push((path, by_name));
                continue;
            }
            hash.update([0]);
            hash.update(name.as_encoded_bytes());
            hash.update([0]);
            hash.update(meta.as_ref().map(outside).unwrap_or_default());
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    async fn read(root: &Path, files: Option<&[&str]>, protected: &[&str]) -> Value {
        let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
        state(root, files.map(owned), owned(protected))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn an_edit_a_new_mode_and_a_missing_file_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let names: &[&str] = &["src/a.js", "gone.js"];
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/a.js"), "one").unwrap();
        let first = read(root, Some(names), &[]).await;
        assert!(first["files"]["gone.js"].is_null());
        // The same text written again is no other file.
        fs::write(root.join("src/a.js"), "one").unwrap();
        fs::write(root.join("unrelated.js"), "x").unwrap();
        assert_eq!(read(root, Some(names), &[]).await, first);
        fs::write(root.join("src/a.js"), "two").unwrap();
        let second = read(root, Some(names), &[]).await;
        assert_ne!(second, first);
        let runs = fs::Permissions::from_mode(0o755);
        fs::set_permissions(root.join("src/a.js"), runs).unwrap();
        let third = read(root, Some(names), &[]).await;
        assert_ne!(third, second);
        fs::write(root.join("gone.js"), "").unwrap();
        assert_ne!(read(root, Some(names), &[]).await, third);
        fs::remove_dir_all(root.join("src")).unwrap();
        assert!(read(root, Some(names), &[]).await["files"]["src/a.js"].is_null());
    }

    #[tokio::test]
    async fn a_protected_file_is_compared_without_its_name_or_content() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(".env"), "TOKEN=1").unwrap();
        let first = read(root, Some(&[]), &[".env"]).await;
        assert!(!first.to_string().contains("env"));
        fs::write(root.join(".env"), "TOKEN=12").unwrap();
        assert_ne!(read(root, Some(&[]), &[".env"]).await, first);
        assert!(read(root, Some(&[]), &[]).await["protected"].is_null());
    }

    #[tokio::test]
    async fn a_folder_without_records_is_compared_as_a_whole() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("a.txt"), "one").unwrap();
        let first = read(&root, None, &[]).await;
        assert_eq!(read(&root, None, &[]).await, first);
        fs::write(root.join("b.txt"), "new").unwrap();
        assert_ne!(read(&root, None, &[]).await, first);
        // A link to another place keeps the whole folder from being read.
        std::os::unix::fs::symlink("/usr", root.join("link")).unwrap();
        assert!(undo::verification_stamp(&root).await.is_err());
        let first = read(&root, None, &[]).await;
        for path in ["node_modules/dep/index.js", "Library/cache"] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        assert_eq!(read(&root, None, &[]).await, first);
        fs::write(root.join("a.txt"), "longer").unwrap();
        assert_ne!(read(&root, None, &[]).await, first);
        // Too many names to keep each of them.
        let many: Vec<_> = (0..=FILES).map(|i| i.to_string()).collect();
        let names: Vec<_> = many.iter().map(String::as_str).collect();
        assert!(read(&root, Some(&names), &[]).await["all"].is_string());
    }

    #[tokio::test]
    async fn only_what_a_repository_ignores_is_left_out_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let now = async || outline(root.clone(), ignored(&root).await).unwrap();
        for path in ["dist/a.js", "vendor/dist/a.js", "log/a.txt", "a.log"] {
            write(path, "one");
        }
        let plain = now().await;
        write("dist/a.js", "longer");
        assert_eq!(now().await, plain);
        // A repository inside the folder may keep what looks generated.
        fs::create_dir(root.join("vendor/.git")).unwrap();
        let nested = now().await;
        write("vendor/dist/a.js", "longer");
        assert_ne!(now().await, nested);

        let mut git = std::process::Command::new("git");
        let done = git.current_dir(&root).args(["init", "-q"]).output();
        assert!(done.unwrap().status.success());
        write(".gitignore", "log/\n*.log\n");
        let own = now().await;
        write("log/a.txt", "longer");
        write("a.log", "longer");
        assert_eq!(now().await, own);
        write("dist/a.js", "much longer");
        assert_ne!(now().await, own);
    }

    #[tokio::test]
    async fn what_cannot_be_read_never_counts_as_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let closed = root.join("closed");
        fs::create_dir(&closed).unwrap();
        fs::write(closed.join("a.txt"), "one").unwrap();
        let now = || outline(root.clone(), None);
        let open = now().unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let after = now().unwrap();
        let files = Some(vec!["closed/a.txt".to_owned()]);
        let named = state(&root, files, Vec::new()).await;
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();
        assert_ne!(after, open);
        assert_eq!(named, Err(UNKNOWN));
        assert_eq!(now().unwrap(), open);
        // Such as a drive that is not connected.
        let away = root.join("away");
        for files in [None, Some(vec!["a.txt".to_owned()])] {
            assert_eq!(state(&away, files, Vec::new()).await, Err(UNKNOWN));
        }
    }
}
