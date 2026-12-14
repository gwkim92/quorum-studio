//! Snapshot I/O stays relative to the opened directory, including the
//! temporary file, rename, and directory sync. Only opaque error codes escape.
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

pub(crate) fn read(path: &Path) -> Result<String> {
    let (dir, name) = parent(path)?;
    regular(&dir, name)?;
    let flags = OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC | OFlag::O_RDONLY;
    let mut file = File::from(openat(&dir, name, flags, Mode::empty()).map_err(code)?);
    if !file.metadata().map_err(io_code)?.is_file() {
        return Err("UNSAFE");
    }
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(io_code)?;
    Ok(text)
}

fn exclusive(dir: &Dir, name: &str) -> Result<File> {
    let flags = OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_WRONLY | OFlag::O_CLOEXEC;
    openat(dir, name, flags, Mode::S_IRUSR | Mode::S_IWUSR)
        .map(File::from)
        .map_err(code)
}

fn publish(dir: &Dir, name: &OsStr, text: &str, replace: bool) -> Result<()> {
    let space = fstatvfs(dir).map_err(code)?;
    let free = u128::from(space.blocks_available()) * u128::from(space.fragment_size());
    if free < text.len() as u128 + RESERVE {
        return Err("ENOSPC");
    }

    let part = format!(".rooms-{}.part", Uuid::new_v4());
    let mut file = exclusive(dir, &part)?;
    let committed = (|| {
        file.write_all(text.as_bytes()).map_err(io_code)?;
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

pub(crate) fn write(path: &Path, text: &str) -> Result<()> {
    let (dir, name) = parent(path)?;
    match regular(&dir, name) {
        Ok(_) | Err("ENOENT") => publish(&dir, name, text, true),
        Err(error) => Err(error),
    }
}

pub(crate) fn preserve(dir: &Path) -> Result<()> {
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

pub(crate) fn restore(dir: &Path, text: &str) -> Result<()> {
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
        publish(&dir, OsStr::new("rooms.json"), text, false)
    })();
    unlinkat(&dir, "server.lock", NoRemoveDir).map_err(code)?;
    fsync(&dir).map_err(code)?;
    result
}

pub(crate) fn is_backup_name(name: &str) -> bool {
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

pub(crate) fn list(dir: &Path) -> Result<Vec<(String, u64)>> {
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

pub(crate) fn remove(dir: &Path, name: &str) -> Result<()> {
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
            publish(&opened, OsStr::new("rooms.json"), "late", false),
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
