//! Going back to recorded bytes, or forward again. A file is written only
//! while it still holds exactly what the record says. Where Git stands does
//! not matter: a commit in between does not change what a file was.
use super::*;
use crate::refusal;
use std::sync::Arc;

/// One file over all recorded steps of a run.
pub(crate) struct Restore {
    pub(crate) path: String,
    /// The recorded changes this covers: record, then change.
    pub(crate) cells: Vec<(usize, usize)>,
    before: Option<Image>,
    after: Option<Image>,
    redo: bool,
    /// Somebody else edited the file between two steps.
    gap: bool,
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
            before: target.map(|(mode, bytes)| Image { mode, bytes }),
            after: image_at(project, path, MAX_FILE)?,
            redo: false,
            gap: false,
        })
    }

    pub(crate) fn kind(&self) -> &'static str {
        change_kind(self.before.as_ref(), self.after.as_ref())
    }

    /// The steps cancelled each other out.
    pub(crate) fn unchanged(&self) -> bool {
        self.before == self.after
    }

    /// Something wrote this file after the recorded change.
    pub(crate) fn changed_since(&self, project: &Path) -> bool {
        let (expected, _) = self.sides();
        self.gap || image_at(project, &self.path, MAX_FILE).as_ref().ok() != Some(expected)
    }

    /// What the run changed, as `git diff` would show it. None for binary
    /// content.
    pub(crate) fn diff(&self) -> Option<String> {
        fn text(image: &Option<Image>) -> Option<Option<&str>> {
            let Some(image) = image else {
                return Some(None);
            };
            let text = std::str::from_utf8(&image.bytes).ok()?;
            (!text.contains('\0')).then_some(Some(text))
        }
        Some(lines::unified(
            &self.path,
            text(&self.before)?,
            text(&self.after)?,
        ))
    }

    /// Added and removed lines. None for binary content.
    pub(crate) fn lines(&self, counter: &mut Lines) -> Option<(usize, usize)> {
        counter.count(self.before.as_ref(), self.after.as_ref())
    }

    fn sides(&self) -> (&Option<Image>, &Option<Image>) {
        if self.redo {
            (&self.before, &self.after)
        } else {
            (&self.after, &self.before)
        }
    }

    fn run(&self, project: &Path) -> Result<()> {
        let (expected, target) = self.sides();
        if target.is_some() {
            create_folders(project, &self.path)?;
        }
        if expected == target {
            return Ok(());
        }
        let (dir, name) = parent(project, &self.path)?;
        replace(&dir, name, expected.as_ref(), target.as_ref())
    }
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
                before: after.clone(),
                after: after.clone(),
                redo,
                gap: false,
            });
            entry.gap |= entry.before != after;
            entry.before = Image::decode(&row["before"])?;
            entry.cells.push((i, j));
        }
    }
    Ok(plan.into_values().collect())
}

/// Write every file or none, and keep a copy of what is replaced first.
/// The plan comes back turned around, ready to take the restore back.
pub(crate) async fn apply(
    project: &Path,
    plan: Vec<Restore>,
    keep: Option<Arc<Keeper>>,
) -> Result<Vec<Restore>> {
    let project = project.to_owned();
    tokio::task::spawn_blocking(move || write(&project, plan, keep.as_deref()))
        .await
        .map_err(|_| "UNDO_PARTIAL")?
        .map_err(|(code, paths)| {
            let rows = paths.iter().map(|path| json!({"path":path})).collect();
            refusal::files(code, rows)
        })
}

type Refused = (&'static str, Vec<String>);

fn write(
    project: &Path,
    mut plan: Vec<Restore>,
    keep: Option<&Keeper>,
) -> std::result::Result<Vec<Restore>, Refused> {
    let changed: Vec<_> = plan
        .iter()
        .filter(|file| file.changed_since(project))
        .map(|file| file.path.clone())
        .collect();
    if !changed.is_empty() {
        return Err((CONFLICT, changed));
    }
    if let Some(keeper) = keep {
        for file in &plan {
            if let (Some(image), _) = file.sides() {
                let named = |code| (code, vec![file.path.clone()]);
                keeper.save(&file.path, image).map_err(named)?;
            }
        }
        keeper.expire();
    }
    for at in 0..plan.len() {
        let result = plan[at].run(project);
        plan[at].redo ^= true;
        if let Err(code) = result {
            let failed = plan[at].path.clone();
            for file in plan[..at].iter().rev() {
                let left = |_| ("UNDO_PARTIAL", vec![file.path.clone()]);
                file.run(project).map_err(left)?;
            }
            return Err((code, vec![failed]));
        }
    }
    Ok(plan)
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
fn create_folders(project: &Path, path: &str) -> Result<()> {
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
    if record["changes"][index]["undone"] != redo {
        return Err(CONFLICT);
    }
    let data = load(store, record)?;
    let row = &data["rows"][index];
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
        let row = &data["rows"][index];
        let name = row["path"].as_str().ok_or(IO)?;
        if record["changes"][index]["undone"] != false || !crate::file_rule::readable(name, true) {
            return Err(CONFLICT);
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
    for row in data["rows"].as_array().ok_or(IO)? {
        let path = row["path"].as_str().ok_or(IO)?;
        let (dir, name) = parent(project, path)?;
        if read(&dir, name)? != Image::decode(&row["after"])? {
            return Err(CONFLICT);
        }
    }
    Ok(())
}
