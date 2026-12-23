//! What a file or folder looks like from outside. Nothing is opened, so this
//! also describes what stays out of an undo record.
use super::*;
use nix::sys::stat::FileStat;

#[derive(PartialEq)]
pub(super) struct Stat {
    kind: SFlag,
    links: u64,
    place: (i32, u64, u16),
    pub(super) size: u64,
    modified: (i64, i64),
    pub(super) changed: (i64, i64),
}

impl From<FileStat> for Stat {
    fn from(st: FileStat) -> Self {
        Self {
            kind: SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT,
            links: st.st_nlink.into(),
            place: (st.st_dev, st.st_ino, st.st_mode),
            size: st.st_size as u64,
            modified: (st.st_mtime, st.st_mtime_nsec),
            changed: (st.st_ctime, st.st_ctime_nsec),
        }
    }
}

impl Stat {
    /// Never follows a link.
    pub(super) fn read(project: &Path, path: &str) -> Option<Self> {
        let (dir, name) = parent_no_links(project, path).ok()?;
        let st = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).ok()?;
        Some(st.into())
    }

    /// An ordinary file with a single name.
    pub(super) fn regular(&self) -> bool {
        self.kind == SFlag::S_IFREG && self.links == 1
    }

    pub(super) fn folder(&self) -> bool {
        self.kind == SFlag::S_IFDIR
    }

    fn update(&self, hash: &mut Sha256) {
        let (dev, ino, mode) = self.place;
        hash.update(dev.to_le_bytes());
        hash.update(ino.to_le_bytes());
        hash.update(mode.to_le_bytes());
        // The times of a folder also change with files that come and go.
        if !self.folder() {
            hash.update(self.size.to_le_bytes());
            for (seconds, nanos) in [self.modified, self.changed] {
                hash.update(seconds.to_le_bytes());
                hash.update(nanos.to_le_bytes());
            }
        }
    }
}

/// What can be compared about something that stays out.
#[derive(PartialEq)]
pub(super) enum Mark {
    File(Stat),
    Folder([u8; 32]),
}

impl Mark {
    pub(super) fn file(project: &Path, path: &str) -> Option<Self> {
        Stat::read(project, path).map(Self::File)
    }

    /// Everything in a folder except for Git's own data. None when `budget`
    /// entries are not enough. Then nobody can tell whether it changed.
    pub(super) fn folder(project: &Path, path: &str, budget: &mut usize) -> Option<Self> {
        let mut hash = Sha256::new();
        let mut folders = vec![path.to_owned()];
        while let Some(folder) = folders.pop() {
            let Some((dir, names)) = entries(project, &folder) else {
                continue;
            };
            for name in names {
                *budget = budget.checked_sub(1)?;
                let path = format!("{folder}/{name}");
                hash.update(&path);
                hash.update([0]);
                let Ok(st) = fstatat(&dir, name.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW) else {
                    continue;
                };
                let stat = Stat::from(st);
                stat.update(&mut hash);
                if stat.folder() {
                    folders.push(path);
                }
            }
        }
        Some(Self::Folder(hash.finalize().into()))
    }

    pub(super) fn comparable(&self) -> bool {
        match self {
            Self::File(stat) => stat.regular(),
            Self::Folder(_) => true,
        }
    }
}

fn entries(project: &Path, folder: &str) -> Option<(Dir, Vec<String>)> {
    let (parent, name) = parent_no_links(project, folder).ok()?;
    let mut dir = Dir::openat(&parent, name, directory_flags(), Mode::empty()).ok()?;
    let mut names: Vec<_> = dir
        .iter()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !matches!(name.as_str(), "." | ".." | ".git"))
        .collect();
    names.sort();
    Some((dir, names))
}
