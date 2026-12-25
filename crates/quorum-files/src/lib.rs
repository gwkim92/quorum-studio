//! Snapshot I/O stays relative to the opened directory, including the
//! temporary file, rename, and directory sync. Only opaque error codes escape.
#![forbid(unsafe_code)]
use nix::dir::Dir;
use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, openat, renameat};
use nix::sys::stat::{Mode, SFlag, fstatat};
use nix::sys::statvfs::fstatvfs;
use nix::unistd::{UnlinkatFlags::NoRemoveDir, fsync, linkat, unlinkat};
use std::ffi::OsStr;
use std::fs::{DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;
const RESERVE: u128 = 16 * 1024 * 1024;

fn code(error: Errno) -> &'static str {
    match error {
        Errno::ENOENT => "ENOENT",
        Errno::ENOSPC => "ENOSPC",
        Errno::EDQUOT => "EDQUOT",
        Errno::ENOTDIR | Errno::ELOOP | Errno::EISDIR => "UNSAFE",
        Errno::EEXIST => "NOT_EMPTY",
        _ => "IO",
    }
}

fn io_code(error: io::Error) -> &'static str {
    if error.kind() == io::ErrorKind::InvalidData {
        return "INVALID_UTF8";
    }
    error
        .raw_os_error()
        .map_or("IO", |n| code(Errno::from_raw(n)))
}

fn directory(path: &Path) -> Result<Dir> {
    let flags = OFlag::O_DIRECTORY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_RDONLY;
    Dir::open(path, flags, Mode::empty()).map_err(code)
}

fn parent(path: &Path) -> Result<(Dir, &OsStr)> {
    let name = path.file_name().ok_or("UNSAFE")?;
    let root = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok((directory(root)?, name))
}

fn regular(dir: &Dir, name: &OsStr) -> Result<u64> {
    let info = fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(code)?;
    if SFlag::from_bits_truncate(info.st_mode) != SFlag::S_IFREG {
        return Err("UNSAFE");
    }
    u64::try_from(info.st_size).map_err(|_| "IO")
}

pub fn read(path: &Path) -> Result<String> {
    read_bounded(path, u64::MAX)
}

pub fn read_bounded(path: &Path, limit: u64) -> Result<String> {
    String::from_utf8(read_bytes(path, limit)?).map_err(|_| "INVALID_UTF8")
}

/// The same for a text whose encoding nobody knows. Other bytes are replaced.
pub fn read_lossy(path: &Path, limit: u64) -> Result<String> {
    read_bytes(path, limit).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

pub fn read_bytes(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let (dir, name) = parent(path)?;
    if regular(&dir, name)? > limit {
        return Err("TOO_LARGE");
    }
    let flags = OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC | OFlag::O_RDONLY;
    let file = File::from(openat(&dir, name, flags, Mode::empty()).map_err(code)?);
    if !file.metadata().map_err(io_code)?.is_file() {
        return Err("UNSAFE");
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_code)?;
    if bytes.len() as u64 > limit {
        return Err("TOO_LARGE");
    }
    Ok(bytes)
}

fn exclusive(dir: &Dir, name: &str) -> Result<File> {
    let flags = OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_WRONLY | OFlag::O_CLOEXEC;
    openat(dir, name, flags, Mode::S_IRUSR | Mode::S_IWUSR)
        .map(File::from)
        .map_err(code)
}

fn publish(dir: &Dir, name: &OsStr, text: &[u8], replace: bool) -> Result<()> {
    publish_with(dir, name, text.len() as u64, replace, |file| {
        file.write_all(text).map_err(io_code)
    })
}

fn publish_with(
    dir: &Dir,
    name: &OsStr,
    size: u64,
    replace: bool,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<()> {
    let space = fstatvfs(dir).map_err(code)?;
    let free = u128::from(space.blocks_available()) * u128::from(space.fragment_size());
    if free < u128::from(size) + RESERVE {
        return Err("ENOSPC");
    }

    let part = format!(".rooms-{}.part", Uuid::new_v4());
    let mut file = exclusive(dir, &part)?;
    let committed = (|| {
        write(&mut file)?;
        file.sync_all().map_err(io_code)?;
        if replace {
            renameat(dir, part.as_str(), dir, name).map_err(code)
        } else {
            // Restore must not replace a file created after checking emptiness.
            linkat(dir, part.as_str(), dir, name, AtFlags::empty()).map_err(code)
        }
    })();
    if committed.is_err() || !replace {
        let removed = unlinkat(dir, part.as_str(), NoRemoveDir).map_err(code);
        committed?;
        removed?;
    }
    fsync(dir).map_err(code)
}

pub fn create_bytes(path: &Path, data: &[u8]) -> Result<()> {
    let (dir, name) = parent(path)?;
    publish(&dir, name, data, false)
}

/// Publish exactly `size` bytes without replacing an existing file. A short
/// or growing source leaves no final file or unbounded temporary allocation.
pub fn create_from_reader(path: &Path, size: u64, mut reader: impl Read) -> Result<()> {
    let (dir, name) = parent(path)?;
    publish_with(&dir, name, size, false, |out| {
        let copied = io::copy(&mut reader.by_ref().take(size), out).map_err(io_code)?;
        if copied != size || reader.read(&mut [0]).map_err(io_code)? != 0 {
            return Err("CHANGED");
        }
        Ok(())
    })
}

/// Open every component relative to the preceding directory. Never follow
/// project links or traverse above the approved root when collecting results.
pub fn open_media(root: &Path, relative: &Path, limit: u64) -> Result<File> {
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;
    let mut dir = directory(root)?;
    let mut parts = relative.components().peekable();
    let flags = OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_NONBLOCK;
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err("UNSAFE");
        };
        if name.as_encoded_bytes().starts_with(b".") {
            return Err("UNSAFE");
        }
        if parts.peek().is_some() {
            dir = Dir::from_fd(
                openat(&dir, name, flags | OFlag::O_DIRECTORY, Mode::empty()).map_err(code)?,
            )
            .map_err(code)?;
            continue;
        }
        if regular(&dir, name)? > limit {
            return Err("TOO_LARGE");
        }
        let file = File::from(openat(&dir, name, flags, Mode::empty()).map_err(code)?);
        let info = file.metadata().map_err(io_code)?;
        if !info.is_file() || info.nlink() != 1 {
            return Err("UNSAFE");
        }
        if info.len() > limit {
            return Err("TOO_LARGE");
        }
        return Ok(file);
    }
    Err("UNSAFE")
}

pub fn media(root: &Path, relative: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = open_media(root, relative, limit)?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_code)?;
    if bytes.len() as u64 > limit {
        return Err("TOO_LARGE");
    }
    Ok(bytes)
}

pub fn create(path: &Path, text: &str) -> Result<()> {
    let (dir, name) = parent(path)?;
    publish(&dir, name, text.as_bytes(), false)
}

pub fn write(path: &Path, text: &str) -> Result<()> {
    let (dir, name) = parent(path)?;
    match regular(&dir, name) {
        Ok(_) | Err("ENOENT") => publish(&dir, name, text.as_bytes(), true),
        Err(error) => Err(error),
    }
}

pub fn preserve(dir: &Path) -> Result<()> {
    let dir = directory(dir)?;
    regular(&dir, OsStr::new("rooms.json"))?;
    let name = format!("rooms.corrupt-{}.json", Uuid::new_v4());
    linkat(&dir, "rooms.json", &dir, name.as_str(), AtFlags::empty()).map_err(code)?;
    fsync(&dir).map_err(code)
}

fn check_empty(dir: &mut Dir, locked: bool) -> Result<()> {
    for entry in dir.iter() {
        let entry = entry.map_err(code)?;
        match entry.file_name().to_bytes() {
            b"." | b".." => continue,
            b"server.lock" if locked => continue,
            _ => return Err("NOT_EMPTY"),
        }
    }
    Ok(())
}

pub fn restore(dir: &Path, text: &str) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(io_code)?;
    let mut dir = directory(dir)?;
    check_empty(&mut dir, false)?;
    let mut lock = exclusive(&dir, "server.lock")?;
    let result = (|| {
        write!(lock, "{}:{}", std::process::id(), Uuid::new_v4()).map_err(io_code)?;
        check_empty(&mut dir, true)?;
        publish(&dir, OsStr::new("rooms.json"), text.as_bytes(), false)
    })();
    unlinkat(&dir, "server.lock", NoRemoveDir).map_err(code)?;
    fsync(&dir).map_err(code)?;
    result
}

pub fn is_backup_name(name: &str) -> bool {
    const FORMAT: &[u8] = b"####-##-##T##-##-##-###Z-";
    let Some(body) = name
        .strip_prefix("rooms-")
        .and_then(|s| s.strip_suffix(".json"))
    else {
        return false;
    };
    let bytes = body.as_bytes();
    bytes.len() == FORMAT.len() + 36
        && bytes.iter().zip(FORMAT).all(|(&c, &pattern)| {
            if pattern == b'#' {
                c.is_ascii_digit()
            } else {
                c == pattern
            }
        })
        && bytes[FORMAT.len()..]
            .iter()
            .all(|c| matches!(c, b'a'..=b'f' | b'0'..=b'9' | b'-'))
}

pub fn list(dir: &Path) -> Result<Vec<(String, u64)>> {
    let mut dir = match directory(dir) {
        Err("ENOENT") => return Ok(Vec::new()),
        other => other?,
    };
    let mut names = Vec::new();
    for entry in dir.iter() {
        let entry = entry.map_err(code)?;
        if let Ok(name) = entry.file_name().to_str() {
            if is_backup_name(name) {
                names.push(name.to_owned());
            }
        }
    }
    let mut files = Vec::new();
    for name in names {
        match regular(&dir, name.as_ref()) {
            Ok(size) => files.push((name, size)),
            Err("UNSAFE" | "ENOENT") => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(files)
}

pub fn remove(dir: &Path, name: &str) -> Result<()> {
    if !is_backup_name(name) {
        return Err("UNSAFE");
    }
    let dir = directory(dir)?;
    regular(&dir, name.as_ref())?;
    unlinkat(&dir, name, NoRemoveDir).map_err(code)?;
    fsync(&dir).map_err(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::tempdir;

    fn backup_name() -> String {
        format!("rooms-2026-12-14T12-33-44-123Z-{}.json", Uuid::new_v4())
    }

    #[test]
    fn streamed_copies_enforce_exact_size_permissions_and_no_overwrite() {
        let root = tempdir().unwrap();
        let path = root.path().join("copy");
        for size in [2, 4] {
            assert_eq!(
                create_from_reader(&path, size, b"abc".as_slice()),
                Err("CHANGED")
            );
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        }
        create_from_reader(&path, 3, b"abc".as_slice()).unwrap();
        assert_eq!(
            create_from_reader(&path, 3, b"xyz".as_slice()),
            Err("NOT_EMPTY")
        );
        assert_eq!(fs::read(&path).unwrap(), b"abc");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            open_media(root.path(), Path::new("copy"), 2).unwrap_err(),
            "TOO_LARGE"
        );
        symlink(&path, root.path().join("link")).unwrap();
        assert_eq!(
            open_media(root.path(), Path::new("link"), 3).unwrap_err(),
            "UNSAFE"
        );
        fs::hard_link(&path, root.path().join("hard")).unwrap();
        assert_eq!(
            open_media(root.path(), Path::new("hard"), 3).unwrap_err(),
            "UNSAFE"
        );
    }

    #[test]
    fn atomic_replacement_preserves_the_old_inode_and_private_permissions() {
        let root = tempdir().unwrap();
        let path = root.path().join("rooms.json");
        assert_eq!(read(&path), Err("ENOENT"));
        write(&path, "old").unwrap();
        preserve(root.path()).unwrap();
        write(&path, "복구된 세션").unwrap();
        assert_eq!(read(&path).unwrap(), "복구된 세션");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let other: Vec<_> = fs::read_dir(root.path())
            .unwrap()
            .map(|f| f.unwrap().path())
            .filter(|p| p != &path)
            .collect();
        assert_eq!(other.len(), 1);
        assert!(
            other[0]
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("rooms.corrupt-")
        );
        assert_eq!(read(&other[0]).unwrap(), "old");
    }

    #[test]
    fn only_regular_quorum_backups_are_listed_and_pruned() {
        let root = tempdir().unwrap();
        let dir = root.path();
        assert_eq!(list(&dir.join("missing")).unwrap(), vec![]);
        let name = backup_name();
        write(&dir.join(&name), "한").unwrap();
        write(&dir.join("keep.json"), "keep").unwrap();
        let alias = backup_name();
        symlink("keep.json", dir.join(&alias)).unwrap();
        fs::create_dir(dir.join(backup_name())).unwrap();
        assert_eq!(list(dir).unwrap(), vec![(name.clone(), 3)]);
        assert_eq!(remove(dir, &alias), Err("UNSAFE"));
        assert_eq!(remove(dir, "keep.json"), Err("UNSAFE"));
        assert_eq!(remove(dir, &format!("../{name}")), Err("UNSAFE"));
        remove(dir, &name).unwrap();
        assert!(list(dir).unwrap().is_empty());
        assert_eq!(read(&dir.join("keep.json")).unwrap(), "keep");
    }

    #[test]
    fn unsafe_entries_and_invalid_text_are_not_read_as_session_data() {
        let root = tempdir().unwrap();
        let path = root.path().join("rooms.json");
        fs::write(&path, [0xff]).unwrap();
        assert_eq!(read(&path), Err("INVALID_UTF8"));
        let link = root.path().join("alias");
        symlink(&path, &link).unwrap();
        assert_eq!(read(&link), Err("UNSAFE"));
        assert_eq!(write(&link, "overwrite"), Err("UNSAFE"));
        assert_eq!(fs::read(path).unwrap(), [0xff]);
        let other = root.path().join("backups");
        symlink(root.path(), &other).unwrap();
        assert!(list(&other).is_err());
        assert!(write(&other.join(backup_name()), "unexpected").is_err());
        assert_eq!(
            write(&root.path().join("backups"), "unexpected"),
            Err("UNSAFE")
        );
    }

    #[test]
    fn restore_honors_existing_locks_and_never_overwrites() {
        let root = tempdir().unwrap();
        let target = root.path().join("new");
        restore(&target, "first").unwrap();
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
        assert_eq!(restore(&target, "second"), Err("NOT_EMPTY"));
        let opened = directory(&target).unwrap();
        assert_eq!(
            publish(&opened, OsStr::new("rooms.json"), b"late", false),
            Err("NOT_EMPTY")
        );
        assert_eq!(read(&target.join("rooms.json")).unwrap(), "first");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1);

        let locked = root.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("server.lock"), "other").unwrap();
        assert_eq!(restore(&locked, "data"), Err("NOT_EMPTY"));
        assert_eq!(read(&locked.join("server.lock")).unwrap(), "other");
        assert!(!locked.join("rooms.json").exists());
    }
}
