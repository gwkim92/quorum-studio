//! Several files of a project that change together, or not at all.
//!
//! Every new version is complete on the disk before the first file of the
//! project is touched. From then on files only change their names: the version
//! that was there moves aside and stays until the change is on record. A note
//! beside the rooms says what was going on. So neither a crash nor a full disk
//! leaves half a result, and nobody loses a line that was not saved elsewhere.
use super::*;
use crate::file_rule::Reason;
use nix::{
    fcntl::readlinkat,
    unistd::{UnlinkatFlags::RemoveDir, symlinkat},
};
use std::{fs, path::PathBuf, sync::Mutex};

/// The names of a note before and after the change is on record.
const OPEN: &str = "exchange-";
const DONE: &str = "exchanged-";
const NOTE_LIMIT: u64 = 16 * 1024 * 1024;
const OLD: &str = "old";
const NEW: &str = "new";

/// The exchanges of this process. Their notes are no leftovers.
static ALIVE: Mutex<BTreeSet<Uuid>> = Mutex::new(BTreeSet::new());

fn alive<T>(work: impl FnOnce(&mut BTreeSet<Uuid>) -> T) -> T {
    work(&mut ALIVE.lock().unwrap_or_else(|held| held.into_inner()))
}

/// Why it did not happen. After the last two something is left, and the note
/// stays for a clean-up.
#[derive(Debug, PartialEq)]
pub(crate) enum Trouble {
    /// Somebody else changed these files in the meantime.
    Changed(Vec<String>),
    /// The disk or a folder did not take the files.
    Write,
    /// Somebody else wrote these files while others were being exchanged. They
    /// keep that, and all others are as before.
    Edited(Vec<String>),
    /// These files hold neither what was there before nor what was planned.
    /// Their earlier versions are safe.
    Stuck(Vec<String>),
}

type Done<T = ()> = std::result::Result<T, Trouble>;

/// One version of a file without its content.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Seal {
    File { mode: u32, sha256: String },
    Link(String),
}

impl Seal {
    pub(super) fn of(image: &Image) -> Self {
        Self::File {
            mode: image.mode,
            sha256: format!("{:x}", Sha256::digest(&image.bytes)),
        }
    }

    fn encode(seal: Option<&Self>) -> Value {
        match seal {
            None => Value::Null,
            Some(Self::File { mode, sha256 }) => json!({"mode":mode,"sha256":sha256}),
            Some(Self::Link(to)) => json!({"link":to}),
        }
    }

    fn decode(value: &Value) -> Result<Option<Self>> {
        if value.is_null() {
            return Ok(None);
        }
        if let Some(to) = value["link"].as_str() {
            return Ok(Some(Self::Link(to.to_owned())));
        }
        Ok(Some(Self::File {
            mode: value["mode"].as_u64().ok_or(IO)? as u32,
            sha256: value["sha256"].as_str().ok_or(IO)?.to_owned(),
        }))
    }
}

/// What is in this place now. Neither a folder nor a pipe can be exchanged.
fn look(root: &Path, path: &str) -> Result<Option<Seal>> {
    match existing_parent(root, path)? {
        Some((dir, name)) => look_in(&dir, name),
        None => Ok(None),
    }
}

fn look_in(dir: &Dir, name: &str) -> Result<Option<Seal>> {
    let stat = match fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Err(Errno::ENOENT) => return Ok(None),
        stat => stat.map_err(|_| CONFLICT)?,
    };
    let kind = SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT;
    if kind == SFlag::S_IFLNK {
        let to = readlinkat(dir, name).map_err(|_| CONFLICT)?;
        return Ok(Some(Seal::Link(to.into_string().map_err(|_| CONFLICT)?)));
    }
    if kind != SFlag::S_IFREG {
        return Err(CONFLICT);
    }
    let flags = OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
    let mut file = File::from(openat(dir, name, flags, Mode::empty()).map_err(|_| CONFLICT)?);
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(|_| CONFLICT)?;
    Ok(Some(Seal::File {
        mode: u32::from(stat.st_mode) & 0o777,
        sha256: format!("{:x}", hash.finalize()),
    }))
}

struct Swap {
    path: String,
    old: Option<Seal>,
    new: Option<Seal>,
}

/// Where a file stands between its two versions.
#[derive(Clone, Copy, PartialEq)]
enum Stand {
    /// Nothing was put in its place.
    Before,
    /// The new version is there, or the file is gone as planned.
    After,
    /// Somebody changed it since then.
    Changed,
}

/// What did not go back to what it was.
#[derive(Default)]
struct Left {
    paths: Vec<String>,
    /// Not because somebody else wrote it.
    stuck: bool,
}

impl Left {
    fn add(&mut self, path: &str, why: &Trouble) {
        self.paths.push(path.to_owned());
        self.stuck |= matches!(why, Trouble::Write | Trouble::Stuck(_));
    }

    fn trouble(self) -> Option<Trouble> {
        match (self.paths.is_empty(), self.stuck) {
            (true, _) => None,
            (_, true) => Some(Trouble::Stuck(self.paths)),
            (_, false) => Some(Trouble::Edited(self.paths)),
        }
    }
}

/// Between two of these the process can end. The tests try every one.
#[cfg(not(test))]
fn step() {}
/// Somebody else can write right before the turn of a file. The tests do.
#[cfg(not(test))]
fn turning(_: &Path, _: &str) {}
#[cfg(test)]
pub(crate) use tests::interfere;
#[cfg(test)]
use tests::{step, turning};

pub(crate) struct Exchange {
    id: Uuid,
    root: PathBuf,
    /// The root is the project, which can have another path after a restart.
    own: bool,
    note: PathBuf,
    /// In the order of writing.
    swaps: Vec<Swap>,
    /// Folders that this exchange creates.
    folders: BTreeSet<String>,
    /// Folders of which it only changes the spelling, the outer ones first:
    /// their names now and afterwards.
    spellings: Vec<(String, String)>,
    /// Empty folders where Git has another repository: name and whether it
    /// is there afterwards.
    places: Vec<(String, bool)>,
    /// Remove folders that lost their last file.
    tidy: bool,
    about: Value,
    keeper: Keeper,
    /// Files of the project can differ from what they were.
    open: bool,
}

impl Drop for Exchange {
    fn drop(&mut self) {
        if !self.open {
            let _ = fs::remove_dir_all(self.root.join(self.place()));
            let _ = fs::remove_file(&self.note);
        }
        alive(|ids| ids.remove(&self.id));
    }
}

impl Exchange {
    /// `data` is the folder of the rooms.
    pub(crate) fn begin(root: &Path, data: &Path, own: bool) -> Done<Self> {
        let id = Uuid::new_v4();
        alive(|ids| ids.insert(id));
        let exchange = Self {
            id,
            root: root.to_owned(),
            own,
            note: data.join(format!("{OPEN}{id}.json")),
            swaps: Vec::new(),
            folders: BTreeSet::new(),
            spellings: Vec::new(),
            places: Vec::new(),
            tidy: false,
            about: Value::Null,
            keeper: Keeper::new(&data.join(OPEN)),
            open: false,
        };
        // The note comes first: no folder is left in a project unexplained.
        quorum_files::create(&exchange.note, &exchange.text(false)).map_err(|_| Trouble::Write)?;
        exchange.furnish().map_err(|_| Trouble::Write)?;
        Ok(exchange)
    }

    fn furnish(&self) -> Result<()> {
        let place = self.place();
        let dir = Dir::open(&self.root, directory_flags(), Mode::empty()).map_err(|_| IO)?;
        mkdirat(&dir, place.as_str(), Mode::S_IRWXU).map_err(|_| IO)?;
        self.fill(&format!("{place}/.gitignore"), 0o600, b"*\n")?;
        for side in [OLD, NEW] {
            create_folders(&self.root, &self.side(side, "file"))?;
        }
        Ok(())
    }

    fn fill(&self, path: &str, mode: u32, bytes: &[u8]) -> Result<()> {
        create_folders(&self.root, path)?;
        let (dir, name) = parent_no_links(&self.root, path)?;
        let flags = OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_WRONLY | OFlag::O_CLOEXEC;
        let private = Mode::S_IRUSR | Mode::S_IWUSR;
        let mut file = File::from(openat(&dir, name, flags, private).map_err(|_| IO)?);
        file.write_all(bytes)
            .and_then(|()| file.set_permissions(fs::Permissions::from_mode(mode)))
            .map_err(|_| IO)
    }

    fn place(&self) -> String {
        format!("{}{}", crate::file_rule::OWN, self.id)
    }

    fn side(&self, side: &str, path: &str) -> String {
        format!("{}/{side}/{path}", self.place())
    }

    fn text(&self, ready: bool) -> String {
        let files: Vec<_> = self
            .swaps
            .iter()
            .map(|swap| {
                json!({"path":swap.path,"old":Seal::encode(swap.old.as_ref()),
                    "new":Seal::encode(swap.new.as_ref())})
            })
            .collect();
        json!({"version":1,"root":self.root,"project":self.own,"ready":ready,"files":files,
            "folders":self.folders,"spellings":self.spellings,"places":self.places,
            "recovery":self.keeper.label(),"about":self.about})
        .to_string()
    }

    /// The folder that takes the new versions, each under its own path.
    pub(crate) fn stock(&self) -> PathBuf {
        self.root.join(self.place()).join(NEW)
    }

    /// Where versions go that no undo record holds.
    pub(crate) fn recovery(&self) -> String {
        self.keeper.label()
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        self.swaps.iter().map(|swap| swap.path.as_str())
    }

    /// The files that had a version of their own before.
    pub(crate) fn replaced(&self) -> impl Iterator<Item = &str> {
        let swaps = self.swaps.iter().filter(|swap| swap.old.is_some());
        swaps.map(|swap| swap.path.as_str())
    }

    pub(crate) fn about(&self) -> &Value {
        &self.about
    }

    /// The file changes to what is in stock for it, or goes away. `there` says
    /// whether it exists. If not, its place has to be free when its turn comes.
    pub(crate) fn add(&mut self, path: &str, there: bool, stays: bool) -> Done {
        let changed = || Trouble::Changed(vec![path.to_owned()]);
        let old = if there {
            let old = look(&self.root, path).map_err(|_| changed())?;
            Some(old.ok_or_else(changed)?)
        } else {
            None
        };
        let new = if stays {
            let new = look(&self.root, &self.side(NEW, path)).map_err(|_| Trouble::Write)?;
            Some(new.ok_or(Trouble::Write)?)
        } else {
            None
        };
        self.swaps.push(Swap {
            path: path.to_owned(),
            old,
            new,
        });
        Ok(())
    }

    /// Exchange one known version of a file for another one.
    pub(super) fn swap(&mut self, path: &str, old: Option<&Image>, new: Option<&Image>) -> Done {
        if let Some(image) = new {
            self.fill(&self.side(NEW, path), image.mode, &image.bytes)
                .map_err(|_| Trouble::Write)?;
        }
        self.add(path, old.is_some(), new.is_some())?;
        let found = self.swaps.last().and_then(|swap| swap.old.as_ref());
        if found == old.map(Seal::of).as_ref() {
            Ok(())
        } else {
            Err(Trouble::Changed(vec![path.to_owned()]))
        }
    }

    /// Git keeps an empty folder where it has another repository.
    pub(crate) fn add_place(&mut self, path: &str, stays: bool) {
        self.places.push((path.to_owned(), stays));
    }

    pub(crate) fn like_git(&mut self) {
        self.tidy = true;
    }

    /// Keep the permissions that the user gave a file. Only whether it is a
    /// program comes from the new version.
    pub(crate) fn keep_modes(&mut self) -> Done {
        for at in 0..self.swaps.len() {
            let Swap { path, old, new } = &self.swaps[at];
            let (Some(Seal::File { mode: old, .. }), Some(Seal::File { mode: new, .. })) =
                (old, new)
            else {
                continue;
            };
            let program = |mode: &u32| mode & 0o100 != 0;
            let mode = match (program(old), program(new)) {
                (false, true) => old | ((old & 0o444) >> 2),
                (true, false) => old & !0o111,
                _ => *old,
            };
            let staged = self.root.join(self.side(NEW, path));
            fs::set_permissions(staged, fs::Permissions::from_mode(mode))
                .map_err(|_| Trouble::Write)?;
            if let Some(Seal::File { mode: new, .. }) = &mut self.swaps[at].new {
                *new = mode;
            }
        }
        Ok(())
    }

    /// Everything is there. `about` is for whoever finds the note after a
    /// crash.
    pub(crate) fn ready(&mut self, about: Value) -> Done {
        // A folder can make way for a file of its name, and a new spelling is
        // the same file on the usual macOS volume.
        self.swaps
            .sort_by(|a, b| (a.new.is_some(), &a.path).cmp(&(b.new.is_some(), &b.path)));
        self.folders = self
            .swaps
            .iter()
            .filter(|swap| swap.new.is_some())
            .flat_map(|swap| parents(&swap.path))
            .filter(|folder| {
                let path = self.root.join(folder);
                !path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
            })
            .map(str::to_owned)
            .collect();
        self.spellings = self.respelled();
        for swap in &self.swaps {
            if let Some(Seal::File { .. }) = swap.new {
                let staged = File::open(self.root.join(self.side(NEW, &swap.path)));
                staged
                    .map_err(|_| Trouble::Write)
                    .and_then(|file| fsync(&file).map_err(|_| Trouble::Write))?;
            }
        }
        self.about = about;
        // Written through to the disk, and the new versions with it.
        quorum_files::write(&self.note, &self.text(true)).map_err(|_| Trouble::Write)
    }

    /// The usual macOS volume keeps the spelling of a folder when its files
    /// come back under another one.
    fn respelled(&self) -> Vec<(String, String)> {
        let (gone, new): (Vec<_>, Vec<_>) = self.swaps.iter().partition(|swap| swap.new.is_none());
        let gone: BTreeMap<_, _> = gone
            .iter()
            .map(|swap| (swap.path.to_lowercase(), swap.path.as_str()))
            .collect();
        let pairs = new
            .iter()
            .filter_map(|swap| Some((*gone.get(&swap.path.to_lowercase())?, &*swap.path)));
        let folders: BTreeSet<_> = pairs
            .flat_map(|(old, new)| parents(old).zip(parents(new)))
            .filter(|(old, new)| old != new)
            .collect();
        // The name that the folder has now, which Git does not always know.
        let named = |(old, new): (&str, &str)| {
            let (mut dir, name) = existing_parent(&self.root, old).ok()??;
            let mut names = dir.iter().flatten().filter_map(|entry| {
                let name = entry.file_name().to_str().ok()?;
                Some(name.to_owned())
            });
            let found = names.find(|found| found.to_lowercase() == name.to_lowercase())?;
            let outer = old.strip_suffix(name)?;
            Some((format!("{outer}{found}"), new.to_owned()))
        };
        folders
            .into_iter()
            .filter(|(old, new)| one_file(&self.root, old, new))
            .filter_map(named)
            .collect()
    }

    fn respell(&self, forward: bool) {
        for (old, new) in &self.spellings {
            let (from, to) = if forward { (old, new) } else { (new, old) };
            let last = from.rsplit('/').next().unwrap_or(from);
            // On other volumes these are two folders.
            if let Ok(Some((dir, name))) = existing_parent(&self.root, to)
                && one_file(&self.root, from, to)
            {
                step();
                let _ = renameat(&dir, last, &dir, name);
            }
        }
    }

    /// Where the swaps begin that put something in place. The others come
    /// first.
    fn coming(&self) -> usize {
        self.swaps.partition_point(|swap| swap.new.is_none())
    }

    /// Every new version takes its place, or none does.
    pub(crate) fn go(&mut self) -> Done {
        self.open = true;
        for at in 0..self.swaps.len() {
            if at == self.coming() {
                self.respell(true);
            }
            if let Err(trouble) = self.turn(&self.swaps[at], true) {
                let mut left = self.back(at);
                let own = matches!(trouble, Trouble::Edited(_) | Trouble::Stuck(_));
                // The one that stopped all others belongs to the reason.
                if own || !left.paths.is_empty() && trouble != Trouble::Write {
                    left.add(&self.swaps[at].path, &trouble);
                }
                self.open = !left.paths.is_empty();
                return Err(left.trouble().unwrap_or(trouble));
            }
        }
        for (path, stays) in &self.places {
            self.set_place(path, *stays);
        }
        self.sync();
        Ok(())
    }

    fn set_place(&self, path: &str, stays: bool) {
        if stays {
            let _ = create_folders(&self.root, &format!("{path}/file"));
        } else if let Ok(Some((dir, name))) = existing_parent(&self.root, path) {
            let _ = unlinkat(&dir, name, RemoveDir);
        }
    }

    /// Move what is there to one side and put the version of the other side
    /// in its place. The file moves before it is compared, so that nobody can
    /// write to it in between.
    fn turn(&self, swap: &Swap, forward: bool) -> Done {
        turning(&self.root, &swap.path);
        let ((from, to), (present, next)) = if forward {
            ((NEW, OLD), (&swap.old, &swap.new))
        } else {
            ((OLD, NEW), (&swap.new, &swap.old))
        };
        let changed = || Trouble::Changed(vec![swap.path.clone()]);
        let stuck = |error| match error {
            Errno::EEXIST => Trouble::Edited(vec![swap.path.clone()]),
            _ => Trouble::Stuck(vec![swap.path.clone()]),
        };
        if next.is_some() {
            create_folders(&self.root, &swap.path).map_err(|code| match code {
                CONFLICT => changed(),
                _ => Trouble::Write,
            })?;
        }
        let Some((dir, name)) = existing_parent(&self.root, &swap.path).map_err(|_| changed())?
        else {
            return if present.is_none() {
                Ok(())
            } else {
                Err(changed())
            };
        };
        let mut aside = None;
        if present.is_some() {
            let path = self.side(to, &swap.path);
            create_folders(&self.root, &path).map_err(|_| Trouble::Write)?;
            let (keep, _) = parent_no_links(&self.root, &path).map_err(|_| Trouble::Write)?;
            step();
            renameat(&dir, name, &keep, name).map_err(|error| match error {
                Errno::ENOENT => changed(),
                _ => Trouble::Write,
            })?;
            if !look_in(&keep, name).is_ok_and(|found| found == *present) {
                bring(&keep, &dir, name).map_err(stuck)?;
                return Err(changed());
            }
            aside = Some(keep);
        }
        if next.is_some() {
            let path = self.side(from, &swap.path);
            make_way(&dir, name);
            let placed = parent_no_links(&self.root, &path)
                .map_err(|_| Errno::EIO)
                .and_then(|(stock, _)| bring(&stock, &dir, name));
            if let Err(error) = placed {
                if let Some(keep) = aside {
                    bring(&keep, &dir, name).map_err(stuck)?;
                }
                return Err(match error {
                    Errno::EEXIST => changed(),
                    _ => Trouble::Write,
                });
            }
        } else if forward && self.tidy {
            self.prune(&swap.path);
        }
        Ok(())
    }

    /// Like Git, leave no folder behind that lost its last file.
    fn prune(&self, path: &str) {
        for folder in parents(path) {
            let Ok(Some((dir, name))) = existing_parent(&self.root, folder) else {
                return;
            };
            step();
            if unlinkat(&dir, name, RemoveDir).is_err() {
                return;
            }
        }
    }

    /// Finish the last step before a crash and tell where the file stands.
    fn stand(&self, swap: &Swap) -> Stand {
        // For a moment the file had both names.
        if self.twice(NEW, swap) {
            self.discard(NEW, swap);
            return Stand::After;
        }
        if self.twice(OLD, swap) {
            self.discard(OLD, swap);
            return Stand::Before;
        }
        let here = match look(&self.root, &swap.path) {
            // The folder that took its name goes away again.
            Err(_) if self.folders.contains(&swap.path) => Ok(None),
            here => here,
        };
        let planned = here.as_ref() == Ok(&swap.new);
        // On the usual macOS volume a new spelling finds the old file as well.
        let aside = swap.old.is_some() && self.kept(OLD, swap);
        let waiting = swap.new.is_some() && self.kept(NEW, swap);
        match (aside, waiting) {
            // Cut off between the two moves: nothing is in the place.
            (true, true) if here == Ok(None) && self.put_back(swap) => Stand::Before,
            (true, true) => Stand::Changed,
            (false, true) => Stand::Before,
            (false, false) if swap.new.is_none() => Stand::Before,
            _ if planned => Stand::After,
            _ => Stand::Changed,
        }
    }

    /// Whether the file in its place is the very one that waits on this side.
    /// Another file with the same content does not count, for example one that
    /// only has a new spelling of its name.
    fn twice(&self, side: &str, swap: &Swap) -> bool {
        let there = self.side(side, &swap.path);
        let version = if side == NEW { &swap.new } else { &swap.old };
        one_file(&self.root, &swap.path, &there)
            // A link has no second name. It is made again.
            || matches!(version, Some(Seal::Link(_)))
                && place_of(&self.root, &there).is_some()
                && look(&self.root, &swap.path).as_ref() == Ok(version)
    }

    fn discard(&self, side: &str, swap: &Swap) {
        if let Ok(Some((dir, name))) = existing_parent(&self.root, &self.side(side, &swap.path)) {
            let _ = unlinkat(&dir, name, NoRemoveDir);
        }
    }

    fn put_back(&self, swap: &Swap) -> bool {
        let aside = self.side(OLD, &swap.path);
        let kept = parent_no_links(&self.root, &aside).ok();
        let place = parent_no_links(&self.root, &swap.path).ok();
        kept.zip(place)
            .is_some_and(|((keep, _), (dir, name))| bring(&keep, &dir, name).is_ok())
    }

    fn kept(&self, side: &str, swap: &Swap) -> bool {
        self.root
            .join(self.side(side, &swap.path))
            .symlink_metadata()
            .is_ok()
    }

    /// Bring the first files back to what they were, the last one first.
    fn back(&self, count: usize) -> Left {
        let mut left = Left::default();
        let places = |there: bool| {
            let changed = self.places.iter().filter(|(_, stays)| *stays != there);
            changed.for_each(|(path, _)| self.set_place(path, there));
        };
        places(false);
        let coming = self.coming();
        for (at, swap) in self.swaps[..count].iter().enumerate().rev() {
            if at + 1 == coming {
                self.respell(false);
            }
            let done = match self.stand(swap) {
                Stand::Before => Ok(()),
                Stand::After => self.turn(swap, false),
                Stand::Changed => Err(Trouble::Changed(Vec::new())),
            };
            if let Err(trouble) = done {
                left.add(&swap.path, &trouble);
            }
        }
        places(true);
        for folder in self.folders.iter().rev() {
            self.set_place(folder, false);
        }
        left.paths.reverse();
        self.sync();
        left
    }

    fn sync(&self) {
        let folders: BTreeSet<_> = self
            .swaps
            .iter()
            .map(|swap| swap.path.rsplit_once('/').map_or("", |(folder, _)| folder))
            .collect();
        for folder in folders {
            let _ = File::open(self.root.join(folder)).is_ok_and(|dir| fsync(&dir).is_ok());
        }
    }

    /// Nothing could be recorded, so nothing happened.
    pub(crate) fn take_back(mut self) -> Done {
        let left = self.back(self.swaps.len()).trouble();
        self.open = left.is_some();
        left.map_or(Ok(()), Err)
    }

    /// The room that keeps the change also names the exchange. So a start of
    /// the app after a crash knows whether the change was saved.
    pub(crate) fn sign(&self, room: &mut Value) {
        room["nativeExchange"] = json!(self.id.to_string());
    }

    /// Whether the change is on record: in this room, or for good.
    pub(crate) fn signed(&self, room: Option<&Value>) -> bool {
        let name = self.note.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| name.starts_with(DONE))
            || room.is_some_and(|room| room["nativeExchange"] == self.id.to_string())
    }

    /// The change is on record. Earlier versions that the record does not hold
    /// move to the recovery folder.
    pub(crate) fn close(mut self, recorded: impl Fn(&str) -> bool) {
        // From here on no start of the app takes the change back.
        let done = self.note.with_file_name(format!("{DONE}{}.json", self.id));
        step();
        if fs::rename(&self.note, &done).is_ok() {
            self.note = done;
        }
        // Without room for the earlier versions they wait where they are.
        self.open = self.keep(recorded).is_err();
    }

    fn keep(&self, recorded: impl Fn(&str) -> bool) -> Result<()> {
        let mut moved = false;
        let replaced = self.swaps.iter().filter(|swap| swap.old.is_some());
        for swap in replaced.filter(|swap| self.kept(OLD, swap)) {
            let path = self.side(OLD, &swap.path);
            // An editor may have written into the file after it was moved.
            if recorded(&swap.path) && look(&self.root, &path).as_ref() == Ok(&swap.old) {
                continue;
            }
            step();
            self.keeper.take(&self.root.join(&path), &swap.path)?;
            moved = true;
        }
        if moved {
            self.keeper.expire();
        }
        Ok(())
    }

    /// The notes of exchanges that nobody in this process works on.
    pub(crate) fn leftovers(data: &Path) -> Vec<PathBuf> {
        let entries = fs::read_dir(data).into_iter().flatten().flatten();
        let mut notes: Vec<_> = entries
            .map(|entry| entry.path())
            .filter(|path| note_id(path).is_some_and(|id| !alive(|ids| ids.contains(&id))))
            .collect();
        notes.sort();
        notes
    }

    /// Go on from a note. None when nothing is left to do, or when the folder
    /// cannot be reached right now.
    pub(crate) fn reopen(note: &Path, project: &Path) -> Option<Self> {
        let id = note_id(note)?;
        if !alive(|ids| ids.insert(id)) {
            return None;
        }
        let found = Self::read(id, note, project);
        if found.is_none() {
            alive(|ids| ids.remove(&id));
        }
        found.filter(|exchange| exchange.open)
    }

    fn read(id: Uuid, note: &Path, project: &Path) -> Option<Self> {
        let text = quorum_files::read_bounded(note, NOTE_LIMIT).ok()?;
        let data: Value = serde_json::from_str(&text).ok()?;
        if data["version"] != 1 {
            return None;
        }
        let own = data["project"] == true;
        let root = if own {
            project.to_owned()
        } else {
            PathBuf::from(data["root"].as_str()?)
        };
        if !root.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            if !own {
                // A private copy or another checkout that no longer exists.
                let _ = fs::remove_file(note);
            }
            return None;
        }
        Some(Self {
            id,
            root,
            own,
            note: note.to_owned(),
            swaps: listed(&data["files"], |row| {
                Some(Swap {
                    path: row["path"].as_str()?.to_owned(),
                    old: Seal::decode(&row["old"]).ok()?,
                    new: Seal::decode(&row["new"]).ok()?,
                })
            })?,
            folders: listed(&data["folders"], |row| Some(row.as_str()?.to_owned()))?,
            // An older note has none.
            spellings: listed(&data["spellings"], |row| {
                Some((row[0].as_str()?.to_owned(), row[1].as_str()?.to_owned()))
            })
            .unwrap_or_default(),
            places: listed(&data["places"], |row| {
                Some((row[0].as_str()?.to_owned(), row[1].as_bool()?))
            })?,
            tidy: false,
            about: data["about"].clone(),
            keeper: Keeper::again(note, data["recovery"].as_str()?)?,
            // Before that nothing in the folder had moved.
            open: data["ready"] == true,
        })
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Back to what was there, as far as nobody changed it since. The rest
    /// keeps its content, and its earlier version goes to the recovery folder.
    pub(crate) fn undo(self) -> Vec<String> {
        let left = self.back(self.swaps.len());
        self.close(|_| false);
        left.paths
    }

    /// Leave every file as it is. Returns the ones that were exchanged.
    pub(crate) fn leave(self) -> Vec<String> {
        let changed = |swap: &&Swap| self.stand(swap) != Stand::Before;
        let paths = self.swaps.iter().filter(changed);
        let paths = paths.map(|swap| swap.path.clone()).collect();
        self.close(|_| false);
        paths
    }

    /// Both versions of every file, as far as an undo record can hold them,
    /// one after the other. Asked before the first file moves.
    pub(super) fn versions<K: Ord>(
        &self,
        order: impl Fn(&str) -> K,
    ) -> impl Iterator<Item = (&str, Done<Versions>)> {
        let mut swaps: Vec<_> = self.swaps.iter().collect();
        swaps.sort_by_key(|swap| order(&swap.path));
        let read = |swap: &Swap| self.versions_of(swap);
        swaps
            .into_iter()
            .map(move |swap| (swap.path.as_str(), read(swap)))
    }

    fn versions_of(&self, swap: &Swap) -> Done<Versions> {
        let read = |path: &str, seal: &Option<Seal>| match seal {
            None => Ok(None),
            Some(Seal::Link(_)) => Err(Reason::Special),
            Some(Seal::File { .. }) => image_at(&self.root, path, MAX_FILE)
                .map_err(|_| snapshot::unreadable(&self.root, path)),
        };
        let old = read(&swap.path, &swap.old);
        let new = read(&self.side(NEW, &swap.path), &swap.new);
        match (old, new) {
            (Ok(old), Ok(new)) if old.as_ref().map(Seal::of) == swap.old => Ok(Ok((old, new))),
            (Ok(_), Ok(_)) => Err(Trouble::Changed(vec![swap.path.clone()])),
            (Err(reason), _) | (_, Err(reason)) => Ok(Err(reason)),
        }
    }
}

/// What was there and what comes, or why no record can hold them.
pub(super) type Versions = std::result::Result<(Option<Image>, Option<Image>), Reason>;

fn note_id(path: &Path) -> Option<Uuid> {
    let name = path.file_name()?.to_str()?.strip_suffix(".json")?;
    let id = name
        .strip_prefix(OPEN)
        .or_else(|| name.strip_prefix(DONE))?;
    Uuid::parse_str(id).ok()
}

fn listed<T, C: FromIterator<T>>(rows: &Value, read: impl Fn(&Value) -> Option<T>) -> Option<C> {
    rows.as_array()?.iter().map(read).collect()
}

/// The folders of a path, the innermost first.
fn parents(path: &str) -> impl Iterator<Item = &str> {
    fn next(path: &str) -> Option<&str> {
        path.rsplit_once('/').map(|(folder, _)| folder)
    }
    std::iter::successors(next(path), |path| next(path))
}

/// A folder makes way for a file of its name once nothing is left in it.
fn make_way(dir: &Dir, name: &str) {
    let Ok(fd) = openat(dir, name, directory_flags(), Mode::empty()) else {
        return;
    };
    let Ok(mut folder) = Dir::from_fd(fd) else {
        return;
    };
    let entries: Vec<_> = folder.iter().flatten().collect();
    for entry in entries {
        if let Ok(inside) = entry.file_name().to_str()
            && !matches!(inside, "." | "..")
        {
            make_way(&folder, inside);
        }
    }
    let _ = unlinkat(dir, name, RemoveDir);
}

/// Move a file into a free place. Unlike a rename, this never replaces what
/// somebody else has put there in the meantime.
fn bring(from: &Dir, to: &Dir, name: &str) -> nix::Result<()> {
    step();
    let link = SFlag::S_IFLNK.bits();
    let kind = fstatat(from, name, AtFlags::AT_SYMLINK_NOFOLLOW)?.st_mode & SFlag::S_IFMT.bits();
    let placed = if kind == link {
        symlinkat(readlinkat(from, name)?.as_os_str(), to, name)
    } else {
        linkat(from, name, to, name, AtFlags::empty())
    };
    match placed {
        Ok(()) => {
            step();
            unlinkat(from, name, NoRemoveDir)
        }
        // Some volumes know no second name for a file.
        Err(Errno::EPERM | Errno::EOPNOTSUPP | Errno::ENOTSUP | Errno::EMLINK) => {
            match fstatat(to, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
                Err(Errno::ENOENT) => renameat(from, name, to, name),
                Ok(_) => Err(Errno::EEXIST),
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
