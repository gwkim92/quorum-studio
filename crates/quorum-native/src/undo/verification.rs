//! Bind a verification result to one checkout. Only the aggregate digest
//! leaves this module. Never refresh the index or write an undo checkpoint.
use super::*;
use crate::{
    source,
    studio::classic::{devtools, project_read},
};

const LIMIT: usize = 20_000;
const TOO_LARGE: &str = "UNDO_LIMIT";
const HEAD: &[&str] = &[
    "rev-parse",
    "--revs-only",
    "HEAD",
    "--symbolic-full-name",
    "HEAD",
];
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

pub(crate) async fn verification_stamp(project: &Path) -> Result<String> {
    let root = project.to_owned();
    let repository = project_read(move || {
        if root.canonicalize().as_deref().ok() != Some(root.as_path()) {
            return Err(CONFLICT);
        }
        match root.join(".git").symlink_metadata() {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(IO),
        }
    })
    .await?;
    let mut hash = Sha256::new();
    hash.update(project.as_os_str().as_encoded_bytes());
    hash.update([0, u8::from(repository)]);
    let index = if repository {
        // A failed Git check must never fall back to a plain directory walk.
        devtools::check_verification_repo(project).await?;
        let (head, files) = tokio::try_join!(listing(project, HEAD), listing(project, FILES))?;
        hash.update(Sha256::digest(head));
        Some(files)
    } else {
        None
    };
    let root = project.to_owned();
    let (root, mut paths, mut hash) = project_read(move || {
        let mut paths = BTreeSet::new();
        if let Some(index) = index {
            hash.update(Sha256::digest(&index));
            changed_paths(&root, &index, &mut paths, &mut hash)?;
        } else {
            let root_dir = Dir::open(&root, directory_flags(), Mode::empty()).map_err(|_| IO)?;
            let mut remaining = LIMIT;
            walk(root_dir, "", 0, &mut remaining, &mut paths)?;
        }
        Ok((root, paths, hash))
    })
    .await?;

    // The filesystem guard limits each blocking read, not an entire tree.
    // Keep one ordered hash and one byte budget across bounded read batches.
    let mut remaining = MAX_TOTAL;
    let mut skipped = BTreeSet::new();
    while !paths.is_empty() {
        let checkout = root.clone();
        (paths, skipped, remaining, hash) = project_read(move || {
            digest_batch(
                &checkout,
                &mut paths,
                &mut skipped,
                &mut remaining,
                &mut hash,
            )?;
            Ok((paths, skipped, remaining, hash))
        })
        .await?;
    }
    project_read(move || {
        hash.update(skipped_stats(&root, &skipped).ok_or(CONFLICT)?);
        Ok(format!("{:x}", hash.finalize()))
    })
    .await
}

async fn listing(project: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let args = [devtools::VERIFY_GIT_OPTIONS, args].concat();
    let (data, truncated) = git_bytes(project, &args, 8 * 1024 * 1024).await?;
    if truncated {
        return Err(TOO_LARGE);
    }
    Ok(data)
}

// Metadata only: never follow a link or open an excluded file.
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

// The index already covers clean blobs and records deletions. Git emits a
// deleted path as both R and C, even when its parent no longer exists.
fn changed_paths(
    root: &Path,
    index: &[u8],
    paths: &mut BTreeSet<String>,
    hash: &mut Sha256,
) -> Result<()> {
    let mut deleted = BTreeSet::new();
    let mut hidden_links = 0;
    for raw in index.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let row = std::str::from_utf8(raw).map_err(|_| CONFLICT)?;
        let (status, entry) = row.split_at_checked(2).ok_or(CONFLICT)?;
        let path = match (status, entry) {
            ("? ", path) => path,
            ("H ", entry) if entry.starts_with("100644 ") || entry.starts_with("100755 ") => {
                continue;
            }
            ("H ", entry) if entry.starts_with("120000 ") => {
                let name = entry.split_once('\t').ok_or(CONFLICT)?.1;
                hash.update(link_stamp(root, name)?);
                continue;
            }
            ("R " | "C ", entry) if entry.starts_with("120000 ") => return Err(CONFLICT),
            ("R ", entry) => {
                deleted.insert(entry.split_once('\t').ok_or(CONFLICT)?.1);
                continue;
            }
            ("C ", entry) => entry.split_once('\t').ok_or(CONFLICT)?.1,
            // Unmerged, assume-unchanged and sparse entries can hide edits.
            _ => return Err(CONFLICT),
        };
        if paths.len() + hidden_links >= LIMIT {
            return Err(TOO_LARGE);
        }
        if status == "? " && stamp_hidden_link(root, path, hash)? {
            hidden_links += 1;
        } else {
            paths.insert(path.to_owned());
        }
    }
    paths.retain(|path| !deleted.contains(path.as_str()));
    Ok(())
}

// Only Git's untracked entries under hidden directories can be generated
// links. Keep ordinary files on the existing skipped-metadata path.
fn stamp_hidden_link(root: &Path, path: &str, hash: &mut Sha256) -> Result<bool> {
    let Some((parent, _)) = path.rsplit_once('/') else {
        return Ok(false);
    };
    if !parent.split('/').any(|p| p.starts_with('.')) || source::allowed(path) {
        return Ok(false);
    }
    let (dir, name) = parent_no_links(root, path)?;
    let st = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|_| CONFLICT)?;
    if SFlag::from_bits_truncate(st.st_mode) != SFlag::S_IFLNK {
        return Ok(false);
    }
    if st.st_nlink != 1 || path.split('/').any(|p| p.eq_ignore_ascii_case(".git")) {
        return Err(CONFLICT);
    }
    let target = nix::fcntl::readlinkat(&dir, name).map_err(|_| CONFLICT)?;
    let destination = Path::new(&target);
    let relative = if destination.is_absolute() {
        destination
            .strip_prefix(root)
            .map_err(|_| CONFLICT)?
            .to_owned()
    } else {
        Path::new(parent).join(destination)
    };
    check_generated_target(root, &relative)?;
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
    hash.update(Sha256::digest(target.as_encoded_bytes()));
    Ok(true)
}

fn check_generated_target(root: &Path, relative: &Path) -> Result<()> {
    // Validate the entire suffix before allowing any missing component.
    if !relative.components().all(|part| {
        matches!(part, Component::Normal(name) if !name.as_encoded_bytes().eq_ignore_ascii_case(b".git"))
    }) {
        return Err(CONFLICT);
    }
    let name = relative.file_name().ok_or(CONFLICT)?;
    let mut dir = Dir::open(root, directory_flags(), Mode::empty()).map_err(|_| CONFLICT)?;
    for part in relative.parent().ok_or(CONFLICT)? {
        match Dir::openat(&dir, part, directory_flags(), Mode::empty()) {
            Ok(next) => dir = next,
            Err(Errno::ENOENT) => return Ok(()),
            Err(_) => return Err(CONFLICT),
        }
    }
    match fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(stat) => check_link_entry(&stat),
        Err(Errno::ENOENT) => Ok(()),
        Err(_) => Err(CONFLICT),
    }
}

// Read the link itself, never its referent. Permit leading ../ within the
// checkout, but never collapse a/../ since a might itself be a link.
fn link_stamp(root: &Path, path: &str) -> Result<[u8; 32]> {
    let (dir, name) = parent_no_links(root, path)?;
    let link = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|_| CONFLICT)?;
    if link.st_nlink != 1 {
        return Err(CONFLICT);
    }
    let target = nix::fcntl::readlinkat(&dir, name).map_err(|_| CONFLICT)?;
    let mut resolved = Path::new(path).parent().ok_or(CONFLICT)?.to_owned();
    let mut leading = true;
    for part in Path::new(&target).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if leading && resolved.pop() => {}
            Component::Normal(name) if !name.as_encoded_bytes().eq_ignore_ascii_case(b".git") => {
                leading = false;
                resolved.push(name);
            }
            _ => return Err(CONFLICT),
        }
    }
    let (dir, name) = parent_no_links(root, resolved.to_str().ok_or(CONFLICT)?)?;
    let stat = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|_| CONFLICT)?;
    check_link_entry(&stat)?;
    Ok(Sha256::digest(target.as_encoded_bytes()).into())
}

fn check_link_entry(stat: &nix::sys::stat::FileStat) -> Result<()> {
    let kind = SFlag::from_bits_truncate(stat.st_mode);
    if kind != SFlag::S_IFDIR && !(kind == SFlag::S_IFREG && stat.st_nlink == 1) {
        return Err(CONFLICT);
    }
    Ok(())
}

fn digest_batch(
    root: &Path,
    paths: &mut BTreeSet<String>,
    skipped: &mut BTreeSet<String>,
    remaining: &mut usize,
    hash: &mut Sha256,
) -> Result<()> {
    let initial = *remaining;
    for _ in 0..1024 {
        let Some(path) = paths.pop_first() else { break };
        if *remaining == 0 || !readable(&path) {
            skipped.insert(path);
            continue;
        }
        let (dir, name) = parent_no_links(root, &path)?;
        let stat = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|_| CONFLICT)?;
        if stat.st_nlink != 1 || SFlag::from_bits_truncate(stat.st_mode) != SFlag::S_IFREG {
            return Err(CONFLICT);
        }
        if stat.st_size as u64 > MAX_FILE.min(*remaining as u64) {
            skipped.insert(path);
            continue;
        }
        let image = read_limited(&dir, name, *remaining as u64)?.ok_or(CONFLICT)?;
        *remaining -= image.bytes.len();
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update(image.mode.to_le_bytes());
        hash.update(Sha256::digest(image.bytes));
        if initial - *remaining >= MAX_FILE as usize {
            break;
        }
    }
    Ok(())
}

fn readable(path: &str) -> bool {
    source::allowed(path)
        && !path.split('/').any(|part| {
            let name = part.to_ascii_lowercase();
            [
                "secret",
                "credential",
                "password",
                "private_key",
                "private-key",
                ".tfstate",
                ".tfvars",
                ".tfplan",
            ]
            .iter()
            .any(|s| name.contains(s))
                || [".kdbx", ".sqlite", ".db"]
                    .iter()
                    .any(|s| name.ends_with(s))
        })
}

fn walk(
    mut dir: Dir,
    prefix: &str,
    depth: usize,
    remaining: &mut usize,
    paths: &mut BTreeSet<String>,
) -> Result<()> {
    if depth > 64 {
        return Err(TOO_LARGE);
    }
    let mut names = Vec::new();
    for entry in dir.iter() {
        let entry = entry.map_err(|_| IO)?;
        let name = entry.file_name().to_str().map_err(|_| CONFLICT)?;
        if matches!(name, "." | "..") {
            continue;
        }
        if name == ".git" || prefix.len() + name.len() > 4096 {
            return Err(CONFLICT);
        }
        *remaining = remaining.checked_sub(1).ok_or(TOO_LARGE)?;
        names.push(name.to_owned());
    }
    for name in names {
        let stat = fstatat(&dir, name.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|_| IO)?;
        let path = format!("{prefix}{name}");
        match SFlag::from_bits_truncate(stat.st_mode) {
            SFlag::S_IFREG => {
                paths.insert(path);
            }
            SFlag::S_IFDIR => {
                if matches!(
                    name.as_str(),
                    "node_modules"
                        | "target"
                        | "dist"
                        | "build"
                        | "tmp"
                        | "coverage"
                        | "__pycache__"
                        | ".venv"
                        | ".next"
                        | ".cache"
                ) {
                    continue;
                }
                let child = Dir::openat(&dir, name.as_str(), directory_flags(), Mode::empty())
                    .map_err(|_| CONFLICT)?;
                walk(child, &format!("{path}/"), depth + 1, remaining, paths)?;
            }
            _ => return Err(CONFLICT),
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

    #[tokio::test]
    async fn binds_head_index_modified_deleted_and_untracked_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let root = root.as_path();
        run(root, &["init", "-q"]);
        let empty = verification_stamp(root).await.unwrap();
        fs::create_dir(root.join("src")).unwrap();
        let file = root.join("src/main.rs");
        fs::write(&file, "0123").unwrap();
        fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
        run(root, &["add", "."]);
        let staged = verification_stamp(root).await.unwrap();
        assert_ne!(empty, staged);
        run(root, &["commit", "-qm", "first"]);
        let clean = verification_stamp(root).await.unwrap();
        assert_ne!(staged, clean);
        run(root, &["commit", "--allow-empty", "-qm", "next"]);
        let next = verification_stamp(root).await.unwrap();
        assert_ne!(clean, next);
        fs::create_dir(root.join("ignored")).unwrap();
        fs::write(root.join("ignored/log"), "build").unwrap();
        assert_eq!(next, verification_stamp(root).await.unwrap());

        fs::write(&file, "abcd").unwrap();
        let dirty = verification_stamp(root).await.unwrap();
        assert_ne!(next, dirty);
        assert_eq!(dirty, verification_stamp(root).await.unwrap());
        fs::write(&file, "abce").unwrap();
        let edited = verification_stamp(root).await.unwrap();
        assert_ne!(dirty, edited);
        run(root, &["add", "src/main.rs"]);
        let staged = verification_stamp(root).await.unwrap();
        assert_ne!(edited, staged);
        fs::remove_dir_all(root.join("src")).unwrap();
        let deleted = verification_stamp(root).await.unwrap();
        assert_ne!(staged, deleted);
        fs::write(root.join("other"), "same").unwrap();
        let added = verification_stamp(root).await.unwrap();
        assert_ne!(deleted, added);
        fs::write(root.join("other"), "size").unwrap();
        assert_ne!(added, verification_stamp(root).await.unwrap());
    }

    #[tokio::test]
    async fn plain_project_excludes_build_outputs_and_binds_root_and_sensitive_metadata() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let root = a.path().canonicalize().unwrap();
        let other = b.path().canonicalize().unwrap();
        let stamp = verification_stamp(&root).await.unwrap();
        assert_ne!(stamp, verification_stamp(&other).await.unwrap());
        for dir in ["node_modules", "tmp", "target"] {
            fs::create_dir(root.join(dir)).unwrap();
            fs::write(root.join(dir).join("output"), "build").unwrap();
        }
        assert_eq!(stamp, verification_stamp(&root).await.unwrap());
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/file"), "content").unwrap();
        let edit = verification_stamp(&root).await.unwrap();
        assert_ne!(stamp, edit);
        fs::write(root.join(".env"), "test").unwrap();
        let hidden = verification_stamp(&root).await.unwrap();
        assert_ne!(edit, hidden);
        assert_eq!(hidden, verification_stamp(&root).await.unwrap());
        fs::write(root.join(".env"), "changed").unwrap();
        assert_ne!(hidden, verification_stamp(&root).await.unwrap());
        symlink(&other, root.join("link")).unwrap();
        assert!(verification_stamp(&root).await.is_err());
    }

    #[tokio::test]
    async fn large_files_and_credentials_only_contribute_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for name in [
            ".env",
            "credentials.json",
            "secret.key",
            "dev.tfvars",
            "terraform.tfstate",
        ] {
            assert!(!readable(name));
        }
        let large = fs::File::create(root.join("large.dat")).unwrap();
        large.set_len(MAX_FILE + 1).unwrap();
        let original = verification_stamp(&root).await.unwrap();
        large.set_len(MAX_FILE + 2).unwrap();
        assert_ne!(original, verification_stamp(&root).await.unwrap());
        fs::hard_link(root.join("large.dat"), root.join("linked")).unwrap();
        assert!(verification_stamp(&root).await.is_err());
    }

    #[tokio::test]
    async fn only_clean_tracked_links_to_in_project_entries_are_supported() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        run(&root, &["init", "-q"]);
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("one"), "text").unwrap();
        fs::write(root.join("two"), "text").unwrap();
        let link = root.join("src/link");
        symlink("../one", &link).unwrap();
        assert!(verification_stamp(&root).await.is_err());
        run(&root, &["add", "."]);
        let clean = verification_stamp(&root).await.unwrap();
        assert_eq!(clean, verification_stamp(&root).await.unwrap());
        fs::remove_file(&link).unwrap();
        symlink("../two", &link).unwrap();
        assert!(verification_stamp(&root).await.is_err());
        run(&root, &["add", "src/link"]);
        assert_ne!(clean, verification_stamp(&root).await.unwrap());
        for unsafe_target in ["../src/link", "../missing", "../.git", "../../", "/"] {
            fs::remove_file(&link).unwrap();
            symlink(unsafe_target, &link).unwrap();
            run(&root, &["add", "src/link"]);
            assert!(verification_stamp(&root).await.is_err());
        }
    }

    #[tokio::test]
    async fn untracked_hidden_links_bind_the_link_without_reading_its_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        run(&root, &["init", "-q"]);
        fs::write(root.join(".gitignore"), "output/\n").unwrap();
        fs::create_dir(root.join("output")).unwrap();
        let target = root.join("output/item");
        fs::write(&target, "first").unwrap();
        let cache = root.join(".generated/cache");
        fs::create_dir_all(&cache).unwrap();
        let link = cache.join("current");
        symlink(&target, &link).unwrap();
        symlink(root.join("output/missing/subdir"), cache.join("pending")).unwrap();
        symlink("local", cache.join("relative")).unwrap();
        let initial = verification_stamp(&root).await.unwrap();
        fs::write(&target, "second").unwrap();
        assert_eq!(initial, verification_stamp(&root).await.unwrap());

        // Even replacement by a different link with the same text is visible.
        symlink(&target, cache.join("new")).unwrap();
        fs::rename(cache.join("new"), &link).unwrap();
        let replaced = verification_stamp(&root).await.unwrap();
        assert_ne!(initial, replaced);
        fs::remove_file(&link).unwrap();
        symlink(root.join("output"), &link).unwrap();
        assert_ne!(replaced, verification_stamp(&root).await.unwrap());
        run(&root, &["add", ".generated/cache/current"]);
        assert!(verification_stamp(&root).await.is_err());
    }

    #[tokio::test]
    async fn hidden_links_refuse_traversal_unsafe_ancestors_and_tracked_file_replacements() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        run(&root, &["init", "-q"]);
        fs::create_dir(root.join(".generated")).unwrap();
        fs::write(root.join(".gitignore"), "output/\n").unwrap();
        fs::create_dir(root.join("output")).unwrap();
        let outside = root.parent().unwrap();
        symlink(outside, root.join("output/indirect")).unwrap();
        let link = root.join(".generated/link");
        for target in [
            outside.to_owned(),
            "../output".into(),
            root.join("missing/../output"),
            root.join("missing/.Git/config"),
            root.join("output/indirect"),
            root.join("output/indirect/missing"),
            link.clone(),
        ] {
            symlink(&target, &link).unwrap();
            assert!(verification_stamp(&root).await.is_err(), "{target:?}");
            fs::remove_file(&link).unwrap();
        }
        fs::write(&link, "tracked").unwrap();
        run(&root, &["add", ".generated/link"]);
        fs::remove_file(&link).unwrap();
        symlink(root.join("output"), &link).unwrap();
        assert!(verification_stamp(&root).await.is_err());
    }

    #[tokio::test]
    async fn refuses_unsafe_git_instead_of_falling_back_to_directory_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let root = root.as_path();
        run(root, &["init", "-q"]);
        fs::write(root.join("file"), "text").unwrap();
        run(root, &["add", "file"]);
        run(root, &["update-index", "--assume-unchanged", "file"]);
        assert!(verification_stamp(root).await.is_err());
        run(root, &["update-index", "--no-assume-unchanged", "file"]);
        fs::write(root.join(".gitattributes"), "file filter=unsafe\n").unwrap();
        run(root, &["config", "filter.unsafe.clean", "touch ran-filter"]);
        fs::write(root.join("file"), "edit").unwrap();
        assert!(verification_stamp(root).await.is_err());
        assert!(!root.join("ran-filter").exists());
    }
}
