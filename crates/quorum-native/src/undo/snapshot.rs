//! What a writing step started from and what it left behind. Only bytes
//! count: a commit, a staged file or another branch in between never hides
//! which files the step changed.
use super::{
    listing::{Listing, Named, git, names},
    marks::{Mark, Stat},
    *,
};
use crate::{
    file_rule::{self, Known, Reason},
    projects::folder_key,
};
use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_FILES: usize = 20_000;
const MAX_CHANGES: usize = 250;
const MAX_NAMES: usize = 50;
// Entries of folders that are only looked at from outside.
const MAX_OUTSIDE: usize = 100_000;

/// The commit, branch and index at one moment. `key` also proves later that
/// nothing in Git moved since then.
struct Position {
    key: String,
    head: String,
    reflog: Option<(PathBuf, u64)>,
}

impl Position {
    async fn read(project: &Path) -> Result<Self> {
        let (head, branch) = match git(project, &["rev-parse", "--verify", "HEAD"]).await {
            Ok(head) => (
                head,
                git(project, &["rev-parse", "--abbrev-ref", "HEAD"]).await?,
            ),
            // A new repository has a branch but no commit yet.
            Err(_) => (
                Vec::new(),
                git(project, &["symbolic-ref", "--short", "HEAD"]).await?,
            ),
        };
        let index = git(project, &["ls-files", "--stage", "-z", "--", "."]).await?;
        let key = Sha256::new()
            .chain_update(&head)
            .chain_update(branch)
            .chain_update(index)
            .finalize();
        let log = git(
            project,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "logs/HEAD",
            ],
        )
        .await?;
        let log = PathBuf::from(String::from_utf8_lossy(&log).trim_end());
        Ok(Self {
            key: format!("{key:x}"),
            head: String::from_utf8_lossy(&head).trim_end().to_owned(),
            reflog: log.metadata().ok().map(|meta| (log, meta.len())),
        })
    }
}

/// The digest and the commit an undo compares with.
pub(super) async fn position(project: &Path) -> Result<(String, String)> {
    let now = Position::read(project).await?;
    Ok((now.key, now.head))
}

#[derive(PartialEq)]
struct Skipped {
    reason: Reason,
    mark: Option<Mark>,
}

pub struct Snapshot {
    position: Position,
    begun: (i64, i64),
    files: BTreeMap<String, Option<Image>>,
    skipped: BTreeMap<String, Skipped>,
    /// Ignored entries. A secret among them keeps its metadata, because an
    /// overwritten `.env` is a loss that Git will not show.
    ignored: BTreeMap<String, Option<Stat>>,
    /// Every other ignored file that no program writes again. Commands change
    /// such files too, and so may the user's own programs. That is why they do
    /// not count for `unchanged`.
    aside: BTreeMap<String, Stat>,
    /// Ignored folders with too many of these.
    unseen: BTreeSet<String>,
    /// Files that differ from the commit, including new ones.
    edited: BTreeSet<String>,
    /// Files that the commit has, as far as the file rule asks for that.
    known: BTreeSet<String>,
    copies: BTreeSet<String>,
}

impl Snapshot {
    /// Whether every file that stays out can still be compared by metadata.
    pub(crate) fn complete(&self) -> bool {
        self.skipped.len() <= MAX_FILES
            && self
                .skipped
                .values()
                .all(|file| file.mark.as_ref().is_some_and(Mark::comparable))
    }

    fn unchanged(&self, after: &Self) -> bool {
        self.complete()
            && self.position.key == after.position.key
            && self.skipped == after.skipped
            && self.files == after.files
            && self.ignored == after.ignored
    }

    /// Remembers an ignored file, or every file of an ignored folder that is
    /// not `remade`.
    fn look_at(
        &mut self,
        project: &Path,
        name: &str,
        remade: impl Fn(&str) -> bool,
        budget: &mut usize,
    ) {
        let Some(folder) = name.strip_suffix('/') else {
            let stat = Stat::read(project, name);
            self.aside.extend(stat.map(|stat| (name.to_owned(), stat)));
            return;
        };
        // The project itself can be in a folder that Git ignores.
        let inner = if folder == "." { "" } else { folder };
        match Stat::inside(project, inner, budget, remade) {
            Some(files) => self.aside.extend(files),
            None => {
                self.unseen.insert(folder.to_owned());
            }
        }
    }

    fn covers(&self, name: &str) -> bool {
        above(name).any(|path| self.ignored.contains_key(path))
    }

    /// Everything of which this snapshot can tell whether it changed.
    fn known(&self) -> impl Iterator<Item = &String> {
        let skipped = self.skipped.iter().filter(|(_, file)| file.mark.is_some());
        let ignored = self.ignored.iter().filter(|(_, stat)| stat.is_some());
        self.files
            .keys()
            .chain(skipped.map(|(name, _)| name))
            .chain(ignored.map(|(name, _)| name))
            .chain(self.aside.keys())
    }

    /// Why a file is not part of the snapshot.
    fn absence(&self, name: &str) -> Reason {
        let repository = |path| {
            self.copies.contains(path)
                || self
                    .skipped
                    .get(path)
                    .is_some_and(|folder| folder.reason == Reason::Repository)
        };
        if above(name).any(repository) {
            return Reason::Repository;
        }
        file_rule::reason(name, false).unwrap_or(Reason::Ignored)
    }
}

/// The path itself and the folders it is in.
fn above(name: &str) -> impl Iterator<Item = &str> {
    Path::new(name).ancestors().filter_map(Path::to_str)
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
    let begun = SystemTime::now();
    let position = Position::read(project).await?;
    let listing = Listing::read(project).await?;
    // Only a commit during the step asks for this. Without an answer every file
    // counts as edited: rather one name too many than no way back.
    let edited = if position.head.is_empty() {
        Some(Vec::new())
    } else {
        edited(project).await.ok()
    };
    let project = project.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut taken = read_all(&project, position, listing);
        taken.begun = clock(begun);
        match edited {
            Some(edited) => taken.edited.extend(names(&edited).map(String::from)),
            None => {
                let all = taken.files.keys().chain(taken.skipped.keys());
                taken.edited.extend(all.cloned());
            }
        }
        taken
    })
    .await
    .map_err(|_| IO)
}

async fn edited(project: &Path) -> Result<Vec<u8>> {
    let args = [
        "diff",
        "--name-only",
        "-z",
        "--no-renames",
        "--ignore-submodules=all",
        "HEAD",
        "--",
        ".",
    ];
    git(project, &args).await
}

// Some file systems keep the time of a change a few milliseconds behind.
fn clock(time: SystemTime) -> (i64, i64) {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let since = since.saturating_sub(Duration::from_millis(10));
    (since.as_secs() as i64, since.subsec_nanos().into())
}

fn read_all(project: &Path, position: Position, listing: Listing) -> Snapshot {
    let mut listed = listing.files;
    // A limit must cost other repositories first, then generated files.
    listed.sort_by_cached_key(|file| (file.nested, priority(&file.path)));
    let mut taken = Snapshot {
        begun: (0, 0),
        files: BTreeMap::new(),
        skipped: BTreeMap::new(),
        ignored: BTreeMap::new(),
        aside: BTreeMap::new(),
        unseen: BTreeSet::new(),
        // A commit of the project says nothing about these.
        edited: listed
            .iter()
            .filter(|file| file.nested || !file.tracked || position.head.is_empty())
            .map(|file| file.path.clone())
            .collect(),
        known: listed
            .iter()
            .filter(|file| file.known)
            .map(|file| file.path.clone())
            .collect(),
        copies: listing.copies,
        position,
    };
    // Git can mind upper and lower case where the volume does not. A new
    // spelling is then a second name of one file, and the index has the old one.
    let new: BTreeMap<_, _> = listed
        .iter()
        .filter(|file| !file.tracked)
        .map(|file| (file.path.to_lowercase(), file.path.clone()))
        .collect();
    let renamed = |file: &Named| {
        let other = new.get(&file.path.to_lowercase());
        file.tracked && other.is_some_and(|other| one_file(project, other, &file.path))
    };
    let mut remaining = MAX_TOTAL;
    for file in listed {
        let reason = match file_rule::reason(&file.path, file.known) {
            Some(
                kind @ (Reason::Secret
                | Reason::Packages
                | Reason::System
                | Reason::Repository
                | Reason::Foreign),
            ) => kind,
            _ if taken.files.len() >= MAX_FILES || remaining == 0 => Reason::Limit,
            _ if renamed(&file) => {
                taken.files.insert(file.path, None);
                continue;
            }
            _ => match image_at(project, &file.path, remaining as u64) {
                Ok(image) => {
                    remaining -= image.as_ref().map_or(0, |i| i.bytes.len());
                    taken.files.insert(file.path, image);
                    continue;
                }
                Err(_) => unreadable(project, &file.path),
            },
        };
        let mark = (taken.skipped.len() < MAX_FILES)
            .then(|| Mark::file(project, &file.path))
            .flatten();
        taken.skipped.insert(file.path, Skipped { reason, mark });
    }
    let mut outside = MAX_OUTSIDE;
    for folder in listing.closed {
        let mark = Mark::folder(project, &folder, &mut outside);
        let reason = Reason::Repository;
        taken.skipped.insert(folder, Skipped { reason, mark });
    }
    for (name, start) in listing.ignored {
        let stat = (!name.ends_with('/') && !file_rule::readable(&name, false))
            .then(|| Stat::read(project, &name))
            .flatten();
        let remade = |path: &str| file_rule::remade(&path[start..]);
        if stat.is_none() && !remade(&name) {
            taken.look_at(project, &name, remade, &mut outside);
        }
        let name = name.trim_end_matches('/').to_owned();
        taken.ignored.insert(name, stat);
    }
    taken
}

pub(super) fn unreadable(project: &Path, name: &str) -> Reason {
    match Stat::read(project, name) {
        Some(stat) if stat.regular() && stat.size > MAX_FILE => Reason::Large,
        Some(stat) if stat.regular() => Reason::Limit,
        _ => Reason::Special,
    }
}

/// Commits made during the step and the files they wrote. Pulled and checked
/// out revisions are not the step's own work.
#[derive(Default)]
struct History {
    commits: Vec<Value>,
    paths: BTreeSet<String>,
}

impl History {
    async fn between(project: &Path, before: &Position, after: &Position) -> Self {
        if before.head == after.head {
            return Self::default();
        }
        let start = before.reflog.as_ref().map_or(0, |(_, len)| *len);
        let Some((path, _)) = &after.reflog else {
            return Self::default();
        };
        let mut made = Vec::new();
        for (sha, subject) in recorded(path, start) {
            if made.iter().all(|(known, _)| *known != sha)
                && reachable(project, &sha, &after.head).await
            {
                made.push((sha, subject));
            }
        }
        made.reverse();
        made.truncate(20);
        let mut found = Self::default();
        for (sha, subject) in made {
            if let Ok(list) = git(
                project,
                &[
                    "diff-tree",
                    "--root",
                    "--no-commit-id",
                    "--name-only",
                    "--no-renames",
                    "-r",
                    "-z",
                    &sha,
                ],
            )
            .await
            {
                found.paths.extend(names(&list).map(String::from));
            }
            found.commits.push(json!({"sha":sha,"subject":subject}));
        }
        found
    }
}

// An amended or reset commit is still in the log, but no longer in the branch.
async fn reachable(project: &Path, sha: &str, head: &str) -> bool {
    let shared = git(project, &["merge-base", sha, head]).await;
    shared.is_ok_and(|shared| shared.trim_ascii() == sha.as_bytes())
}

fn recorded(path: &Path, start: u64) -> Vec<(String, String)> {
    use std::io::{Seek, SeekFrom};
    let mut text = String::new();
    let read = File::open(path).and_then(|mut file| {
        file.seek(SeekFrom::Start(start))?;
        file.take(1024 * 1024).read_to_string(&mut text)
    });
    if read.is_err() {
        return Vec::new();
    }
    text.lines()
        .filter_map(|line| {
            let (fields, action) = line.split_once('\t')?;
            let sha = fields.split(' ').nth(1)?;
            let (kind, subject) = action.split_once(": ")?;
            let made = ["commit", "cherry-pick", "revert"]
                .iter()
                .any(|name| kind.starts_with(name));
            made.then(|| (sha.to_owned(), subject.chars().take(200).collect()))
        })
        .collect()
}

/// Returns the record of the step and whether it left everything untouched.
/// The folder can have another place by now than the one the tools named.
pub async fn finish(
    before: Result<Snapshot>,
    named: &Path,
    project: &Path,
    store: &Path,
    touched: &Touched,
) -> Result<(Record, bool)> {
    let before = before?;
    let after = snapshot(project).await?;
    let history = History::between(project, &before.position, &after.position).await;
    let (project, store) = (project.to_owned(), store.to_owned());
    let known = before.known().chain(after.known());
    let touched = touched.paths(named).spelled_by_git(&project, known).await;
    let data = data_folder(named, &store);
    let ended = tokio::task::spawn_blocking(move || {
        let step = Step {
            project: &project,
            before: &before,
            after: &after,
            history: &history,
            touched: &touched,
            data: data.as_deref(),
        };
        let mut record = step.record();
        // Long enough for a scanner or a sync client to let go of the folder.
        for pause in [0, 100, 400] {
            std::thread::sleep(Duration::from_millis(pause));
            if record.save(&store).is_ok() {
                record.versions = None;
                break;
            }
        }
        (record, before.unchanged(&after))
    });
    ended.await.map_err(|_| IO)
}

/// The folder of this app, if it is in the project. Every run writes there.
fn data_folder(project: &Path, store: &Path) -> Option<String> {
    let own = store.parent()?;
    let shared = own.ends_with(Path::new("projects").join(folder_key(project)));
    let data = if shared { own.ancestors().nth(2)? } else { own };
    let data = data.canonicalize().ok()?;
    let inner = data.strip_prefix(project).ok()?.to_str()?;
    (!inner.is_empty()).then(|| format!("{inner}/"))
}

struct Step<'a> {
    project: &'a Path,
    before: &'a Snapshot,
    after: &'a Snapshot,
    history: &'a History,
    touched: &'a touched::Paths,
    data: Option<&'a str>,
}

impl Step<'_> {
    // Git brought this file along: it matched its commit at both ends.
    fn delivered(&self, name: &str) -> bool {
        self.before.position.head != self.after.position.head
            && !self.before.edited.contains(name)
            && !self.after.edited.contains(name)
            && !self.history.paths.contains(name)
            && !self.touched.contains(name)
    }

    fn changed(&self) -> Vec<Change<'_>> {
        let (before, after) = (self.before, self.after);
        let names: BTreeSet<_> = before.files.keys().chain(after.files.keys()).collect();
        names
            .into_iter()
            .filter(|name| {
                !before.skipped.contains_key(*name)
                    && !after.skipped.contains_key(*name)
                    && !before.covers(name)
                    && !after.covers(name)
            })
            .filter_map(|name| {
                let old = before.files.get(name).and_then(Option::as_ref);
                let new = after.files.get(name).and_then(Option::as_ref);
                (old != new && !self.delivered(name)).then_some(Change { name, old, new })
            })
            .collect()
    }

    /// Files the step changed without leaving a copy to go back to.
    fn unrecorded(&self) -> Vec<LeftOut> {
        let (before, after) = (self.before, self.after);
        let mut found = Vec::new();
        for (name, old) in &before.skipped {
            let changed = match &old.mark {
                Some(Mark::File(_)) => old.mark != Mark::file(self.project, name),
                Some(folder) => {
                    let new = after.skipped.get(name).and_then(|new| new.mark.as_ref());
                    new != Some(folder)
                }
                // Nobody can tell whether something in this folder changed.
                None => old.reason == Reason::Repository,
            };
            if changed && !self.delivered(name) {
                let mut file = LeftOut::new(name, old.reason);
                if old.mark.is_none() {
                    file.trace = self.guess(name);
                }
                found.push(file);
            }
        }
        for (name, new) in &after.skipped {
            let same = before.skipped.contains_key(name)
                || self.delivered(name)
                || before.files.get(name).is_some_and(|old| {
                    image_at(self.project, name, MAX_FILE).is_ok_and(|now| now == *old)
                });
            if !same {
                found.push(LeftOut::new(name, new.reason));
            }
        }
        for (name, stat) in before.ignored.iter().chain(&after.ignored) {
            let known = before.ignored.get(name).and_then(Option::as_ref);
            if stat.is_some()
                && known != Stat::read(self.project, name).as_ref()
                && !found.iter().any(|other| other.name == *name)
            {
                found.push(LeftOut::new(name, Reason::Secret));
            }
        }
        let named: BTreeSet<_> = found.iter().map(|file| file.name.clone()).collect();
        let more = self.ignored().into_iter().chain(self.reported());
        found.extend(more.filter(|file| !named.contains(&file.name)));
        found
    }

    /// About a folder that nobody can compare. If all of it is gone, that is a
    /// change. The project itself can be such a folder.
    fn guess(&self, folder: &str) -> Trace {
        if folder == "." || Stat::read(self.project, folder).is_some() {
            Unsure
        } else {
            Changed
        }
    }

    /// Ignored files that are not as they were, and folders of which nobody can
    /// tell. Git shows none of them, whoever changed them.
    fn ignored(&self) -> Vec<LeftOut> {
        let (before, after) = (self.before, self.after);
        let names: BTreeSet<_> = before.aside.keys().chain(after.aside.keys()).collect();
        let changed = names.into_iter().filter(|name| {
            match (before.aside.get(*name), after.aside.get(*name)) {
                (Some(old), Some(new)) => old != new,
                // It is gone, or Git shows it by now.
                (Some(old), None) => Stat::read(self.project, name).as_ref() != Some(old),
                // It is new, or Git has not ignored it before.
                (None, new) => new.is_some_and(|new| new.changed >= before.begun),
            }
        });
        let closed = before.unseen.union(&after.unseen);
        changed
            .map(|name| (name, Aside))
            .chain(closed.map(|name| (name, self.guess(name))))
            .filter(|(name, _)| {
                let own = |data| format!("{name}/").starts_with(data);
                !self.data.is_some_and(own)
            })
            .map(|(name, trace)| LeftOut {
                trace,
                ..LeftOut::new(name, after.absence(name))
            })
            .collect()
    }

    /// Files that the agent's tools wrote where the project's Git does not
    /// look, such as ignored ones. Build results can be made again.
    fn reported(&self) -> Vec<LeftOut> {
        let (before, after) = (self.before, self.after);
        let known: BTreeSet<_> = before
            .known()
            .chain(after.known())
            .map(|name| name.to_lowercase())
            .collect();
        self.touched
            .named()
            .filter(|(path, _)| !known.contains(*path))
            .filter(|(_, name)| match Stat::read(self.project, name) {
                Some(stat) => !stat.folder() && stat.changed >= before.begun,
                None => before.ignored.contains_key(*name),
            })
            .map(|(_, name)| LeftOut {
                trace: Aside,
                ..LeftOut::new(name, after.absence(name))
            })
            .filter(|file| !file.reason.made_again())
            .collect()
    }

    fn record(&self) -> Record {
        let mut sheet = Sheet {
            left_out: self.unrecorded(),
            ..Sheet::default()
        };
        let mut changed = self.changed();
        // A limit must cost generated files first, never the agent's own edits.
        changed.sort_by_key(|c| (!self.touched.contains(c.name), priority(c.name)));
        for change in changed {
            let mut row = json!({});
            if self.touched.known() {
                row["touched"] = json!(self.touched.contains(change.name));
            }
            if self.history.paths.contains(change.name) {
                row["committed"] = json!(true);
            }
            // A version was only read where the history had the file.
            let mut ends = [self.before, self.after].into_iter();
            let known = ends.any(|end| end.known.contains(change.name));
            sheet.add(change, known, row);
        }
        let mut record = sheet.record(&self.after.position);
        record.row["attributed"] = json!(self.touched.known());
        if !self.history.commits.is_empty() {
            record.row["commits"] = json!(self.history.commits);
        }
        record
    }
}

/// What the room keeps of a change. The versions of the files belong into a
/// file beside the rooms. While nothing can be written, they wait here.
pub(crate) struct Record {
    pub(crate) row: Value,
    versions: Option<String>,
}

impl Record {
    pub(crate) fn complete(&self) -> bool {
        self.versions.is_none()
    }

    /// Can be repeated until the room is saved as well.
    pub(crate) fn save(&self, store: &Path) -> Result<()> {
        let Some(versions) = &self.versions else {
            return Ok(());
        };
        let id = self.row["id"].as_str().ok_or(IO)?;
        quorum_files::write(&store.with_file_name(format!("undo-{id}.json")), versions)
    }
}

/// What can be said about a file without a stored version.
#[derive(Clone, Copy, PartialEq)]
enum Trace {
    Changed,
    /// It changed where Git does not look. A program of the user may write it
    /// again at any time.
    Aside,
    /// A folder that may well be as it was.
    Unsure,
}
use Trace::{Aside, Changed, Unsure};

/// A file that a record only names.
struct LeftOut {
    name: String,
    reason: Reason,
    trace: Trace,
}

impl LeftOut {
    fn new(name: &str, reason: Reason) -> Self {
        Self {
            name: name.to_owned(),
            reason,
            trace: Changed,
        }
    }

    /// Not worth a word of its own: a program makes it again, or nobody knows
    /// of a change.
    fn minor(&self) -> bool {
        self.trace == Unsure || self.reason.made_again()
    }

    fn row(&self) -> Value {
        let mut row = self.reason.row(&self.name);
        match self.trace {
            Changed => {}
            Aside => row["aside"] = json!(true),
            Unsure => row["unsure"] = json!(true),
        }
        row
    }
}

/// The changes of one record in the making.
#[derive(Default)]
struct Sheet {
    total: usize,
    /// What the room keeps of a change, and its bytes for the file beside it.
    kept: Vec<(Value, Value)>,
    left_out: Vec<LeftOut>,
    lines: Lines,
}

impl Sheet {
    /// `known`: the history has the file. The answer stays with the change,
    /// because later the history can be another one.
    fn add(&mut self, change: Change<'_>, known: bool, more: Value) {
        if !file_rule::readable(change.name, known) {
            let file = LeftOut::new(change.name, Reason::Secret);
            return self.left_out.push(file);
        }
        if self.kept.len() >= MAX_CHANGES || self.total + change.size() > CHANGED_LIMIT {
            let file = LeftOut::new(change.name, Reason::Limit);
            return self.left_out.push(file);
        }
        self.total += change.size();
        let size = |image: Option<&Image>| image.map(|i| i.bytes.len());
        let mut row = json!({"path":change.name,"kind":change_kind(change.old, change.new),"undone":false,
            "before":size(change.old),"after":size(change.new)});
        if let Some((added, removed)) = self.lines.count(change.old, change.new) {
            row["added"] = json!(added);
            row["removed"] = json!(removed);
        }
        if let (Some(row), Value::Object(more)) = (row.as_object_mut(), more) {
            row.extend(more);
        }
        if file_rule::depends(change.name) {
            row["known"] = json!(known);
        }
        file_rule::describe(&mut row, change.name, known);
        let bytes = json!({"path":change.name,"before":Image::encode(change.old),
            "after":Image::encode(change.new)});
        self.kept.push((row, bytes));
    }

    fn record(mut self, position: &Position) -> Record {
        self.kept
            .sort_by(|(a, _), (b, _)| a["path"].as_str().cmp(&b["path"].as_str()));
        let (changes, rows): (Vec<_>, Vec<_>) = self.kept.into_iter().unzip();
        let id = Uuid::new_v4().to_string();
        let text = json!({"key":position.key,"rows":rows}).to_string();
        let hash = format!("{:x}", Sha256::digest(&text));
        let versions = (!changes.is_empty()).then_some(text);
        let mut left_out = self.left_out;
        let mut row = json!({"id":id,"hash":hash,"changes":changes,
            "skipped":left_out.len(),"attributed":true,"head":position.head});
        if !left_out.is_empty() {
            // `lost` is how many of the names, the first ones, are losses.
            left_out.sort_by_cached_key(|file| (file.minor(), file.reason, file.name.clone()));
            row["lost"] = json!(left_out.iter().filter(|file| !file.minor()).count());
            let mut rows: Vec<_> = left_out.iter().map(LeftOut::row).collect();
            row["groups"] = file_rule::groups(&rows);
            rows.truncate(MAX_NAMES);
            row["unrecorded"] = json!(rows);
        }
        Record { row, versions }
    }
}

/// What an exchange is about to change, for its undo record. `record` adds
/// where Git stands once the change is made.
#[derive(Default)]
pub(crate) struct Draft(Sheet);

impl Draft {
    pub(crate) fn of(exchange: &Exchange, known: &Known) -> std::result::Result<Self, Trouble> {
        let mut sheet = Sheet::default();
        for (name, versions) in exchange.versions(priority) {
            match versions? {
                Ok((old, new)) => {
                    let (old, new) = (old.as_ref(), new.as_ref());
                    let change = Change { name, old, new };
                    sheet.add(change, known.has(name), json!({"touched":true}));
                }
                Err(reason) => sheet.left_out.push(LeftOut::new(name, reason)),
            }
        }
        Ok(Self(sheet))
    }

    /// Whether the record can bring this file back.
    pub(crate) fn holds(&self, path: &str) -> bool {
        self.0.kept.iter().any(|(row, _)| row["path"] == path)
    }

    pub(crate) async fn record(self, project: &Path, store: &Path) -> Result<Value> {
        let record = self.0.record(&Position::read(project).await?);
        record.save(store)?;
        Ok(record.row)
    }
}

struct Change<'a> {
    name: &'a str,
    old: Option<&'a Image>,
    new: Option<&'a Image>,
}

impl Change<'_> {
    fn size(&self) -> usize {
        self.old.map_or(0, |i| i.bytes.len()) + self.new.map_or(0, |i| i.bytes.len())
    }
}
