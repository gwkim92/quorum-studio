//! Going back to recorded bytes, or forward again. A file is written only
//! while it still holds exactly what the record says. Where Git stands does
//! not matter: a commit in between does not change what a file was.
use super::*;
use crate::refusal;

/// One file over all recorded steps of a run.
pub(crate) struct Restore {
    pub(crate) path: String,
    /// The recorded changes this covers: record, then change.
    pub(crate) cells: Vec<(usize, usize)>,
    /// The history had the file whenever a version of it was recorded.
    known: bool,
    before: Option<Image>,
    after: Option<Image>,
    redo: bool,
    /// Somebody else edited the file between two steps.
    gap: bool,
    /// Rows for other spellings of this name, with both versions. The usual
    /// macOS volume has one file for all of them.
    twins: Vec<(String, [Option<Seal>; 2])>,
}

impl Restore {
    /// Replace the present content of one file, whoever wrote it.
    pub(crate) fn of_current(
        project: &Path,
        path: &str,
        target: Option<(u32, Vec<u8>)>,
    ) -> Result<Self> {
        Ok(Self {
            path: path.to_owned(),
            cells: Vec::new(),
            known: false,
            before: target.map(|(mode, bytes)| Image { mode, bytes }),
            after: image_at(project, path, MAX_FILE)?,
            redo: false,
            gap: false,
            twins: Vec::new(),
        })
    }

    /// Whether the content may be shown or go anywhere else. Putting a file
    /// back in its own place is always possible.
    pub(crate) fn readable(&self) -> bool {
        crate::file_rule::readable(&self.path, self.known)
    }

    pub(crate) fn kind(&self) -> &'static str {
        change_kind(self.before.as_ref(), self.after.as_ref())
    }

    /// A file that the run made, and that can be run.
    pub(crate) fn new_program(&self) -> bool {
        let program = |image: &Image| image.mode & 0o100 != 0;
        self.before.is_none() && self.after.as_ref().is_some_and(program)
    }

    /// What a file had that is gone after the run.
    pub(crate) fn gone(&self) -> Option<Side<'_>> {
        let before = self.before.as_ref().filter(|_| self.after.is_none())?;
        Some((&self.path, &before.bytes))
    }

    /// What a file has that is new after the run.
    pub(crate) fn made(&self) -> Option<Side<'_>> {
        let after = self.after.as_ref().filter(|_| self.before.is_none())?;
        Some((&self.path, &after.bytes))
    }

    /// The steps cancelled each other out.
    pub(crate) fn unchanged(&self) -> bool {
        self.before == self.after
    }

    /// Something wrote this file after the recorded change.
    pub(crate) fn changed_since(&self, project: &Path) -> bool {
        self.state(project).is_err()
    }

    /// The file is still what the run made of it, down to the last byte.
    pub(crate) fn left(&self, project: &Path) -> bool {
        !self.unchanged() && self.now(project).as_ref() == Ok(&self.after)
    }

    /// There is nothing left to write: an undo that was cut off, a checkout in
    /// the terminal or an editor did it already.
    pub(crate) fn done(&self, project: &Path) -> bool {
        self.state(project) == Ok(false)
    }

    /// Whether the file still has to be written. An undo that was cut off may
    /// have done it already, and so may the user.
    fn state(&self, project: &Path) -> Result<bool> {
        let (expected, target) = self.sides();
        let now = self.now(project)?;
        if now == *target {
            Ok(false)
        } else if now == *expected && !self.gap {
            Ok(true)
        } else {
            Err(CONFLICT)
        }
    }

    /// What is under this name, as far as the recorded change is about it.
    fn now(&self, project: &Path) -> Result<Option<Image>> {
        let (expected, target) = self.sides();
        let now = match image_at(project, &self.path, MAX_FILE) {
            // It makes way for the file once nothing is left in it.
            Err(_) if expected.is_none() && project.join(&self.path).is_dir() => None,
            now => now?,
        };
        // A name that came or went is free while the file has the other one.
        let elsewhere = |found: &Image| {
            let mine = expected.as_ref() == Some(found) || expected.is_some() && target.is_some();
            !mine && !self.twins.is_empty() && {
                let found = Some(Seal::of(found));
                let mut twins = self.twins.iter();
                twins.any(|(path, versions)| {
                    versions.contains(&found) && one_file(project, &self.path, path)
                })
            }
        };
        Ok(now.filter(|found| !elsewhere(found)))
    }

    /// What the run changed, as `git diff` would show it. None for binary
    /// content. `old` is the file under the name it had before, or itself.
    pub(crate) fn diff_from(&self, old: &Self) -> Option<String> {
        fn text(image: &Option<Image>) -> Option<Option<&str>> {
            let Some(image) = image else {
                return Some(None);
            };
            let text = std::str::from_utf8(&image.bytes).ok()?;
            (!text.contains('\0')).then_some(Some(text))
        }
        let lines = lines::unified(&self.path, text(&old.before)?, text(&self.after)?);
        // Git knows only whether a file can be run.
        let modes = [&old.before, &self.after].map(|image| {
            let run = image.as_ref()?.mode & 0o100 != 0;
            Some(if run { "100755" } else { "100644" })
        });
        Some(match modes {
            [Some(old), Some(new)] if old != new => {
                format!("old mode {old}\nnew mode {new}\n{lines}")
            }
            _ => lines,
        })
    }

    /// Added and removed lines. None for binary content.
    pub(crate) fn lines(&self, counter: &mut Lines) -> Option<(usize, usize)> {
        self.lines_from(self, counter)
    }

    pub(crate) fn lines_from(&self, old: &Self, counter: &mut Lines) -> Option<(usize, usize)> {
        counter.count(old.before.as_ref(), self.after.as_ref())
    }

    fn sides(&self) -> (&Option<Image>, &Option<Image>) {
        if self.redo {
            (&self.before, &self.after)
        } else {
            (&self.after, &self.before)
        }
    }
}

/// What the record says about the history. Older ones do not say anything, so
/// a file that could hold a login counts as one that does.
fn known(change: &Value) -> bool {
    change["known"] == true
}

/// Combine recorded steps, newest first, into one write per file.
pub(crate) async fn plan(store: &Path, records: &[Value], redo: bool) -> Result<Vec<Restore>> {
    let (store, records) = (store.to_owned(), records.to_vec());
    tokio::task::spawn_blocking(move || combine(&store, &records, redo))
        .await
        .map_err(|_| IO)?
}

fn combine(store: &Path, records: &[Value], redo: bool) -> Result<Vec<Restore>> {
    let mut plan: BTreeMap<String, Restore> = BTreeMap::new();
    for (i, record) in records.iter().enumerate() {
        let changes = record["changes"].as_array().ok_or(IO)?;
        let cells: Vec<_> = (0..changes.len())
            .filter(|&j| changes[j]["undone"] == redo)
            .collect();
        if cells.is_empty() {
            continue;
        }
        let data = load(store, record)?;
        for j in cells {
            let row = &data["rows"][j];
            let path = row["path"].as_str().ok_or(IO)?;
            let after = Image::decode(&row["after"])?;
            let entry = plan.entry(path.to_owned()).or_insert_with(|| Restore {
                path: path.to_owned(),
                cells: Vec::new(),
                known: true,
                before: after.clone(),
                after: after.clone(),
                redo,
                gap: false,
                twins: Vec::new(),
            });
            entry.known &= known(&changes[j]);
            entry.gap |= entry.before != after;
            entry.before = Image::decode(&row["before"])?;
            entry.cells.push((i, j));
        }
    }
    let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in plan.keys() {
        let spellings = names.entry(path.to_lowercase()).or_default();
        spellings.push(path.clone());
    }
    for spellings in names.into_values().filter(|names| names.len() > 1) {
        let seal = |image: &Option<Image>| image.as_ref().map(Seal::of);
        let twins: Vec<_> = spellings
            .iter()
            .map(|path| &plan[path])
            .map(|file| (file.path.clone(), [seal(&file.before), seal(&file.after)]))
            .collect();
        for path in &spellings {
            if let Some(file) = plan.get_mut(path) {
                let others = twins.iter().filter(|(other, _)| other != path);
                file.twins = others.cloned().collect();
            }
        }
    }
    Ok(plan.into_values().collect())
}

/// The wanted files of a plan. What the volume keeps in one file goes along
/// under both spellings of its name. So does a name that is free already.
pub(crate) fn pick(
    mut plan: Vec<Restore>,
    project: &Path,
    wanted: impl Fn(&Restore) -> bool,
) -> Vec<Restore> {
    let picked: BTreeSet<_> = plan
        .iter()
        .filter(|file| wanted(file))
        .flat_map(|file| {
            let twins = file.twins.iter().filter(|_| !file.unchanged());
            let twins = twins.filter_map(|(path, _)| plan.iter().find(|row| row.path == *path));
            let along = twins.filter(|twin| {
                one_file(project, &file.path, &twin.path) || twin.state(project) == Ok(false)
            });
            along.chain([file]).map(|file| file.path.clone())
        })
        .collect();
    plan.retain(|file| picked.contains(&file.path));
    plan
}

/// What files were before a run that did not finish them.
#[derive(Default)]
pub(crate) struct Earlier {
    /// Each under its own path, as far as it existed.
    pub(crate) folder: Option<tempfile::TempDir>,
    pub(crate) names: Vec<String>,
}

/// The files that still hold exactly what these steps left in them. A file
/// that somebody changed since then is that person's work now.
pub(crate) async fn earlier(project: &Path, store: &Path, records: &[Value]) -> Result<Earlier> {
    let files = plan(store, records, false).await?;
    let project = project.to_owned();
    tokio::task::spawn_blocking(move || {
        let folder = tempfile::tempdir().map_err(|_| IO)?;
        let mut names = Vec::new();
        for file in files {
            if file.readable() && !file.unchanged() && file.state(&project) == Ok(true) {
                if let Some(image) = &file.before {
                    let path = folder.path().join(&file.path);
                    std::fs::create_dir_all(path.parent().ok_or(IO)?).map_err(|_| IO)?;
                    quorum_files::create_bytes(&path, &image.bytes)?;
                    let mode = std::fs::Permissions::from_mode(image.mode);
                    std::fs::set_permissions(&path, mode).map_err(|_| IO)?;
                }
                names.push(file.path);
            }
        }
        Ok(Earlier {
            folder: Some(folder),
            names,
        })
    })
    .await
    .map_err(|_| IO)?
}

/// Files that went back or forward. The caller saves that, or takes it back.
pub(crate) struct Applied {
    pub(crate) files: Vec<Restore>,
    exchange: Option<Exchange>,
}

impl Applied {
    /// Where the replaced versions go, relative to the data folder.
    pub(crate) fn recovery(&self) -> Option<String> {
        let exchange = self.exchange.as_ref()?;
        let first = exchange.replaced().next();
        first.map(|_| exchange.recovery())
    }

    pub(crate) fn sign(&self, room: &mut Value) {
        if let Some(exchange) = &self.exchange {
            exchange.sign(room);
        }
    }

    /// It is on record.
    pub(crate) async fn close(self) {
        if let Some(exchange) = self.exchange {
            let work = move || exchange.close(|_| false);
            let _ = tokio::task::spawn_blocking(work).await;
        }
    }

    pub(crate) async fn take_back(self) -> Result<()> {
        let Some(exchange) = self.exchange else {
            return Ok(());
        };
        tokio::task::spawn_blocking(move || exchange.take_back())
            .await
            .map_err(|_| PARTIAL)?
            .map_err(refused)
    }
}

fn refused(trouble: Trouble) -> &'static str {
    let (code, paths) = match trouble {
        Trouble::Changed(paths) | Trouble::Edited(paths) => (CONFLICT, paths),
        Trouble::Write => ("UNDO_WRITE", Vec::new()),
        Trouble::Stuck(paths) => (PARTIAL, paths),
    };
    let rows = paths.iter().map(|path| json!({"path":path})).collect();
    refusal::files(code, rows)
}

/// Write every file or none. `data` is the folder of the rooms, and `about`
/// tells whoever finds the files after a crash what was going on.
pub(crate) async fn apply(
    root: &Path,
    data: &Path,
    own: bool,
    files: Vec<Restore>,
    about: Value,
) -> Result<Applied> {
    let (root, data) = (root.to_owned(), data.to_owned());
    tokio::task::spawn_blocking(move || {
        let exchange = write(&root, &data, own, &files, about)?;
        Ok(Applied { files, exchange })
    })
    .await
    .map_err(|_| PARTIAL)?
    .map_err(refused)
}

fn write(
    root: &Path,
    data: &Path,
    own: bool,
    files: &[Restore],
    about: Value,
) -> std::result::Result<Option<Exchange>, Trouble> {
    let (mut due, mut changed) = (Vec::new(), Vec::new());
    for file in files {
        match file.state(root) {
            Ok(true) => due.push(file),
            Ok(false) => {}
            Err(_) => changed.push(file.path.clone()),
        }
    }
    if !changed.is_empty() {
        return Err(Trouble::Changed(changed));
    }
    if due.is_empty() {
        return Ok(None);
    }
    let mut exchange = Exchange::begin(root, data, own)?;
    for file in due {
        let (old, new) = file.sides();
        exchange.swap(&file.path, old.as_ref(), new.as_ref())?;
    }
    exchange.ready(about)?;
    exchange.go()?;
    Ok(Some(exchange))
}

/// The commit that is checked out now. Null when Git does not tell.
pub(crate) async fn head(project: &Path) -> Value {
    let position = snapshot::position(project).await;
    position.map_or(Value::Null, |(_, head)| json!(head))
}

/// Whether the branch moved since this step ended.
pub(crate) async fn moved(project: &Path, store: &Path, record: &Value) -> Result<bool> {
    let (key, head) = snapshot::position(project).await?;
    match record["head"].as_str() {
        Some(then) => Ok(then != head),
        // An older record knows commit, branch and index only together.
        None => Ok(load(store, record)?["key"] != key),
    }
}

/// An agent may have removed a folder together with its files.
pub(super) fn create_folders(project: &Path, path: &str) -> Result<()> {
    if !crate::file_rule::inside(path) {
        return Err(CONFLICT);
    }
    let open = |dir: &Dir, name: &str| openat(dir, name, directory_flags(), Mode::empty());
    let mut dir = Dir::open(project, directory_flags(), Mode::empty()).map_err(|_| CONFLICT)?;
    let folders = path.rsplit_once('/').map_or("", |(folders, _)| folders);
    for name in folders.split('/').filter(|name| !name.is_empty()) {
        let next = match open(&dir, name) {
            Err(Errno::ENOENT) => {
                mkdirat(&dir, name, Mode::from_bits_truncate(0o755)).map_err(|_| IO)?;
                open(&dir, name)
            }
            other => other,
        };
        dir = Dir::from_fd(next.map_err(|_| CONFLICT)?).map_err(|_| CONFLICT)?;
    }
    Ok(())
}

/// The bytes of one record, checked against the digest in the room.
fn load(store: &Path, record: &Value) -> Result<Value> {
    let id = Uuid::parse_str(record["id"].as_str().ok_or(IO)?).map_err(|_| IO)?;
    let path = store.with_file_name(format!("undo-{id}.json"));
    let text = quorum_files::read_bounded(&path, 48 * 1024 * 1024)?;
    if record["hash"] != format!("{:x}", Sha256::digest(&text)) {
        return Err(IO);
    }
    let data: Value = serde_json::from_str(&text).map_err(|_| IO)?;
    let rows = data["rows"].as_array().ok_or(IO)?;
    let changes = record["changes"].as_array().ok_or(IO)?;
    let same =
        |(row, change): (&Value, &Value)| row["path"].is_string() && row["path"] == change["path"];
    if rows.len() != changes.len() || !rows.iter().zip(changes).all(same) {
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

pub(crate) fn preview(store: &Path, record: &Value, index: usize, redo: bool) -> Result<Value> {
    let change = &record["changes"][index];
    if change["undone"] != redo {
        return Err(CONFLICT);
    }
    let data = load(store, record)?;
    let row = &data["rows"][index];
    let path = row["path"].as_str().ok_or(IO)?;
    if !crate::file_rule::readable(path, known(change)) {
        return Err(refusal::file("SOURCE_UNAVAILABLE", path));
    }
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
    if indices.is_empty() {
        return Ok(vec![]);
    }
    let data = load(store, record)?;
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
        let (row, change) = (&data["rows"][index], &record["changes"][index]);
        let name = row["path"].as_str().ok_or(IO)?;
        if change["undone"] != false {
            return Err(CONFLICT);
        }
        if !crate::file_rule::readable(name, known(change)) {
            continue;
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
    let data = load(store, record)?;
    if data["key"] != format!("{:x}", Sha256::digest(identity.as_bytes())) {
        return Err("UNDO_GIT_CHANGED");
    }
    let files = combine(store, std::slice::from_ref(record), false)?;
    if files
        .iter()
        .all(|file| file.now(project).as_ref() == Ok(&file.after))
    {
        Ok(())
    } else {
        Err(CONFLICT)
    }
}
