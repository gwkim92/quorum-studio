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

    /// The files in a folder by name, without what `apart` names. A repository
    /// in there has a history of its own and stays out too. None as in `walk`.
    pub(super) fn inside(
        project: &Path,
        folder: &str,
        budget: &mut usize,
        apart: impl Fn(&str) -> bool,
    ) -> Option<Vec<(String, Self)>> {
        let repository = |path: &str| Self::read(project, &format!("{path}/.git")).is_some();
        let mut found = Vec::new();
        if !repository(folder) {
            walk(project, folder, budget, |path, stat| match stat {
                Some(stat) if stat.folder() => !apart(&format!("{path}/")) && !repository(path),
                Some(stat) => {
                    if !apart(path) {
                        found.push((path.to_owned(), stat));
                    }
                    false
                }
                None => false,
            })?;
        }
        Some(found)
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

    /// Everything in a folder, or None as in `walk`.
    pub(super) fn folder(project: &Path, path: &str, budget: &mut usize) -> Option<Self> {
        let mut hash = Sha256::new();
        walk(project, path, budget, |path, stat| {
            hash.update(path);
            hash.update([0]);
            stat.is_some_and(|stat| {
                stat.update(&mut hash);
                stat.folder()
            })
        })?;
        Some(Self::Folder(hash.finalize().into()))
    }

    pub(super) fn comparable(&self) -> bool {
        match self {
            Self::File(stat) => stat.regular(),
            Self::Folder(_) => true,
        }
    }
}

/// Goes through a folder except for Git's own data. `each` says whether to go
/// into a folder in there. None when `budget` entries are not enough or a part
/// cannot be opened. Then nobody can tell whether something changed.
fn walk(
    project: &Path,
    folder: &str,
    budget: &mut usize,
    mut each: impl FnMut(&str, Option<Stat>) -> bool,
) -> Option<()> {
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        let (dir, names) = entries(project, &folder)?;
        for name in names {
            *budget = budget.checked_sub(1)?;
            let stat = fstatat(&dir, name.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW);
            let path = match folder.as_str() {
                "" => name,
                folder => format!("{folder}/{name}"),
            };
            if each(&path, stat.ok().map(Stat::from)) {
                folders.push(path);
            }
        }
    }
    Some(())
}

/// An empty name is the project itself.
fn entries(project: &Path, folder: &str) -> Option<(Dir, Vec<String>)> {
    let mut dir = if folder.is_empty() {
        Dir::open(project, directory_flags(), Mode::empty())
    } else {
        let (parent, name) = parent_no_links(project, folder).ok()?;
        Dir::openat(&parent, name, directory_flags(), Mode::empty())
    }
    .ok()?;
    let mut names = dir
        .iter()
        .map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .collect::<Option<Vec<_>>>()?;
    names.retain(|name| !matches!(name.as_str(), "." | ".." | ".git"));
    names.sort();
    Some((dir, names))
}
