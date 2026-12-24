//! A copy of everything a restore is about to replace. It lives next to the
//! rooms, outside the project, so neither Git nor the agents see it.
use super::*;
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const FOLDER: &str = "recovery";
const SETS: usize = 30;
const TOTAL: u64 = 1024 * 1024 * 1024;

/// One restore. Nothing is created until there is something to keep.
pub(crate) struct Keeper {
    root: PathBuf,
    name: String,
}

impl Keeper {
    pub(crate) fn new(store: &Path) -> Self {
        let time = OffsetDateTime::now_utc().format(&Rfc3339);
        let time: String = time
            .unwrap_or_default()
            .chars()
            .take(19)
            .map(|c| if c == ':' { '-' } else { c })
            .collect();
        let id = Uuid::new_v4().simple().to_string();
        Self {
            root: store.with_file_name(FOLDER),
            name: format!("{time}-{}", &id[..8]),
        }
    }

    /// The place of the copies relative to the data folder.
    pub(crate) fn label(&self) -> String {
        format!("{FOLDER}/{}", self.name)
    }

    /// How much room the copies take.
    pub(crate) fn bytes(&self) -> u64 {
        size(&self.root.join(&self.name))
    }

    /// A private folder for what is moved here. The caller removes it again
    /// when nothing came in.
    pub(crate) fn folder(&self) -> Result<PathBuf> {
        let folder = self.root.join(&self.name);
        private_folder(&folder)?;
        Ok(folder)
    }

    /// The same set again after a restart. `note` lies beside the rooms.
    pub(super) fn again(note: &Path, label: &str) -> Option<Self> {
        let name = label.strip_prefix(FOLDER)?.strip_prefix('/')?;
        let known = !name.contains('/') && ours(Path::new(name));
        known.then(|| Self {
            root: note.with_file_name(FOLDER),
            name: name.to_owned(),
        })
    }

    /// Move a file here. It goes away from its place only once it is complete
    /// in here.
    pub(super) fn take(&self, from: &Path, path: &str) -> Result<()> {
        let target = self.root.join(&self.name).join(path);
        private_folder(target.parent().ok_or(IO)?)?;
        let meta = from.symlink_metadata().map_err(|_| IO)?;
        if fs::rename(from, &target).is_err() {
            // On another volume.
            if meta.is_symlink() {
                let to = fs::read_link(from).map_err(|_| IO)?;
                std::os::unix::fs::symlink(to, &target).map_err(|_| IO)?;
            } else {
                let source = File::open(from).map_err(|_| IO)?;
                quorum_files::create_from_reader(&target, meta.len(), source)?;
            }
            fs::remove_file(from).map_err(|_| IO)?;
        }
        if meta.is_file() {
            let private = fs::Permissions::from_mode(0o600);
            fs::set_permissions(&target, private).map_err(|_| IO)?;
        }
        Ok(())
    }

    /// Drop the oldest sets. The newest one always stays, and a set that is
    /// too large itself takes no other one with it.
    pub(crate) fn expire(&self) {
        self.expire_above(TOTAL);
    }

    fn expire_above(&self, limit: u64) {
        let mut sets: Vec<_> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| ours(path))
            .collect();
        sets.sort();
        let mut total = 0;
        for (age, set) in sets.iter().rev().enumerate() {
            let size = size(set);
            if age == 0 || age < SETS && total + size <= limit {
                total += size;
                continue;
            }
            let _ = if set.is_dir() {
                fs::remove_dir_all(set)
            } else {
                fs::remove_file(set)
            };
        }
    }
}

/// A name made by `new`. Anything else in the folder is not ours to remove.
fn ours(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    let parts = name.and_then(|name| name.split_at_checked(19));
    parts.is_some_and(|(time, rest)| {
        let id = rest.strip_prefix('-').and_then(|rest| rest.get(..8));
        time.as_bytes()[10] == b'T'
            && id.is_some_and(|id| id.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

fn private_folder(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|_| IO)
}

fn size(path: &Path) -> u64 {
    let Ok(meta) = path.symlink_metadata() else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| size(&entry.path()))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_private_and_the_oldest_sets_expire() {
        let data = tempfile::tempdir().unwrap();
        let store = data.path().join("rooms.json");
        let mine = data.path().join("mine");
        fs::write(&mine, "mine").unwrap();
        fs::set_permissions(&mine, fs::Permissions::from_mode(0o755)).unwrap();
        let keeper = Keeper::new(&store);
        keeper.take(&mine, "src/한글.js").unwrap();
        let copy = data.path().join(keeper.label()).join("src/한글.js");
        assert!(!mine.exists());
        assert!(Keeper::again(&store, &keeper.label()).is_some());
        assert!(Keeper::again(&store, "recovery/../rooms").is_none());
        assert_eq!(fs::read(&copy).unwrap(), b"mine");
        assert_eq!(copy.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            copy.parent().unwrap().metadata().unwrap().mode() & 0o777,
            0o700
        );

        let root = data.path().join(FOLDER);
        fs::create_dir(root.join("notes of the user")).unwrap();
        for n in 0..SETS + 5 {
            fs::create_dir(root.join(format!("2020-01-01T00-00-{n:02}-0123abcd"))).unwrap();
        }
        keeper.expire();
        assert_eq!(fs::read_dir(&root).unwrap().count(), SETS + 1);
        assert!(copy.exists() && root.join("notes of the user").exists());
        assert!(!root.join("2020-01-01T00-00-00-0123abcd").exists());
    }

    #[test]
    fn a_large_set_goes_before_the_small_ones_around_it() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join(FOLDER);
        let set = |day: u8, bytes: usize| {
            let folder = root.join(format!("2020-01-0{day}T00-00-00-0123abcd"));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("file"), vec![0; bytes]).unwrap();
            folder
        };
        let sets = [set(1, 10), set(2, 90), set(3, 20), set(4, 30)];
        Keeper::new(&data.path().join("rooms.json")).expire_above(100);
        assert_eq!(
            sets.map(|folder| folder.exists()),
            [true, false, true, true]
        );
    }
}
