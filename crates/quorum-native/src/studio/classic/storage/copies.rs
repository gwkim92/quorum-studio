//! The private copies of all projects: what each one is for, how much room it
//! takes, and a way to remove it. A copy that no session knows any more is
//! listed as well.
use super::Call;
use crate::{
    Result, isolation,
    projects::Projects,
    refusal,
    studio::{
        Shared, Studio,
        admission::Obstacle,
        classic::{
            devtools::copies::{Discard, clear_out},
            project_read,
        },
        kept::{self, Holding, State},
    },
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use uuid::Uuid;

/// The window shows the list at once. A size may be the least that it is.
const MEASURE: Duration = Duration::from_secs(2);
const FOLDER: &str = "worktrees";

/// The copies of one project.
struct Shelf {
    app: Shared,
    project: PathBuf,
    store: PathBuf,
    edits: bool,
    holdings: Vec<Holding>,
}

impl Shelf {
    fn of(app: &Shared, s: &Studio) -> Self {
        Self {
            app: app.clone(),
            project: s.project.clone(),
            store: s.file.clone(),
            edits: s.edits,
            holdings: kept::holdings(&s.data),
        }
    }

    fn folder(&self) -> PathBuf {
        self.store.with_file_name(FOLDER)
    }

    /// One row for each result, and one for each folder without a record.
    fn rows(&self) -> Vec<(Value, Vec<PathBuf>)> {
        let folder = self.folder();
        let mut found = names(&folder);
        let mut rows = Vec::new();
        for held in &self.holdings {
            let ids = held.trees.iter().filter_map(|tree| tree["id"].as_str());
            let here: Vec<_> = ids.filter(|id| found.remove(*id)).collect();
            if !here.is_empty() {
                rows.push(self.row(held.state, held.unique(), &held.about, &here));
            }
        }
        for id in &found {
            rows.push(self.row(State::Left, true, &Value::Null, &[id]));
        }
        rows
    }

    fn row(
        &self,
        state: State,
        unique: bool,
        about: &Value,
        ids: &[&str],
    ) -> (Value, Vec<PathBuf>) {
        let folder = self.folder();
        let paths: Vec<_> = ids.iter().map(|id| folder.join(id)).collect();
        let (state, text) = match state {
            State::Working => ("working", "지금 작업에 쓰고 있습니다."),
            State::Waiting => ("waiting", "아직 프로젝트에 반영하지 않은 결과입니다."),
            State::Merged if unique => (
                "merged",
                "프로젝트에 반영했습니다. 사본에만 있는 파일이 남아 있습니다.",
            ),
            State::Merged => (
                "merged",
                "프로젝트에 반영했습니다. 남은 사본은 자동으로 정리합니다.",
            ),
            State::Left => ("left", "작업을 이어갈 세션이 없는 사본입니다."),
        };
        let actions: &[_] = if self.edits && state != "working" {
            &["remove"]
        } else {
            &[]
        };
        let mut row = json!({"id":ids[0],"project":self.project,"path":paths[0],
            "folders":paths.len(),"state":state,"text":text,"actions":actions});
        for key in ["roomId", "room", "runId", "request", "at"] {
            row[key] = about[key].clone();
        }
        (row, paths)
    }
}

/// Only names that the app itself gives to a copy.
fn names(folder: &Path) -> BTreeSet<String> {
    let real = |meta: std::io::Result<fs::Metadata>| meta.is_ok_and(|meta| meta.is_dir());
    if !real(folder.symlink_metadata()) {
        return BTreeSet::new();
    }
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| real(entry.path().symlink_metadata()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| ours(name))
        .collect()
}

fn ours(name: &str) -> bool {
    Uuid::parse_str(name).map(|id| id.to_string()).as_deref() == Ok(name)
}

/// What a folder takes on the disk, or a part of it when the time is up.
fn measure(folder: &Path, until: Instant) -> (u64, bool) {
    let mut bytes = 0;
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if let Ok(meta) = entry.path().symlink_metadata() {
                bytes += meta.blocks() * 512;
                if meta.is_dir() {
                    open.push(entry.path());
                }
            }
        }
        if Instant::now() > until {
            return (bytes, !open.is_empty());
        }
    }
    (bytes, false)
}

fn measured(rows: Vec<(Value, Vec<PathBuf>)>, within: Duration) -> Vec<Value> {
    let end = Instant::now() + within;
    let mut folders: usize = rows.iter().map(|(_, paths)| paths.len()).sum();
    let mut out: Vec<Value> = rows
        .into_iter()
        .map(|(mut row, paths)| {
            let (mut bytes, mut partial) = (0, false);
            for path in paths {
                // A large copy must not use up the time of all others.
                let left = end.saturating_duration_since(Instant::now());
                let share = left / u32::try_from(folders).unwrap_or(u32::MAX).max(1);
                let (size, more) = measure(&path, Instant::now() + share);
                (bytes, partial) = (bytes + size, partial || more);
                folders -= 1;
            }
            row["bytes"] = json!(bytes);
            row["partial"] = json!(partial);
            row
        })
        .collect();
    out.sort_by_key(|row| std::cmp::Reverse(row["bytes"].as_u64()));
    out
}

pub(super) async fn list(projects: &Projects) -> Result<Vec<Value>> {
    let mut shelves = Vec::new();
    for entry in projects.entries()? {
        let s = entry.app.lock().map_err(|_| "STATE")?;
        shelves.push(Shelf::of(&entry.app, &s));
    }
    project_read(move || {
        let rows = shelves.iter().flat_map(Shelf::rows).collect();
        Ok(measured(rows, MEASURE))
    })
    .await
}

/// Remove one result with all of its folders. What exists only there is kept
/// in the recovery folder first.
pub(super) async fn remove(c: &Call<'_>) -> Result<Value> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::const_new(());
    if c.body["confirmed"] != true {
        return Err("CONFIRM_REQUIRED");
    }
    let id = c.body["id"].as_str().filter(|id| ours(id));
    let id = id.ok_or("INVALID_INPUT")?;
    let turn = ONE_AT_A_TIME.try_lock().map_err(|_| "BUSY")?;
    let removal = Removal::find(c.projects, id)?;
    refusal::detached(async move {
        let _turn = turn;
        removal.run().await
    })
    .await
}

enum Removal {
    /// Its session still waits for the result.
    Result(Discard),
    Rest(Shelf, Vec<Value>),
}

impl Removal {
    fn find(projects: &Projects, id: &str) -> Result<Self> {
        for entry in projects.entries()? {
            let s = entry.app.lock().map_err(|_| "STATE")?;
            let shelf = Shelf::of(&entry.app, &s);
            if names(&shelf.folder()).contains(id) {
                return Self::of(shelf, &s, id);
            }
        }
        Err("WORKTREE_MISSING")
    }

    fn of(mut shelf: Shelf, s: &Studio, id: &str) -> Result<Self> {
        if !shelf.edits {
            return Err("EDIT_DISABLED");
        }
        if s.fault {
            return Err("SAVE_FAILED");
        }
        let at = shelf.holdings.iter().position(|held| held.holds(id));
        let Some(held) = at.map(|at| shelf.holdings.swap_remove(at)) else {
            // A copy has no record while it is being made.
            if let Some(room) = s.active.keys().next() {
                return Err(s.busy(Obstacle::Working, room));
            }
            let tree = json!({"id":id,"path":shelf.folder().join(id)});
            return Ok(Self::Rest(shelf, vec![tree]));
        };
        let about = |key| held.about[key].as_str().ok_or("INVALID_STORE");
        Ok(match held.state {
            State::Working => return Err(s.busy(Obstacle::Working, about("roomId")?)),
            State::Waiting => Self::Result(Discard {
                run: kept::waiting(&s.draft_room(about("roomId")?)?, about("runId")?)?.clone(),
                room: about("roomId")?.to_owned(),
                app: shelf.app,
                project: shelf.project,
                store: shelf.store,
            }),
            State::Merged | State::Left => Self::Rest(shelf, held.trees),
        })
    }

    async fn run(self) -> Result<Value> {
        let (shelf, mut trees) = match self {
            Self::Result(work) => return work.run().await,
            Self::Rest(shelf, trees) => (shelf, trees),
        };
        let data = shelf.store.parent().ok_or("INVALID_STORE")?;
        for tree in trees.iter_mut().filter(|tree| tree["base"].is_null()) {
            let id = tree["id"].as_str().unwrap_or_default();
            if let Ok(known) = isolation::identify(&shelf.project, data, id).await {
                *tree = known;
            }
        }
        let cleared = clear_out(&shelf.project, &shelf.store, &trees).await?;
        let mut s = shelf.app.lock().map_err(|_| "STATE")?;
        let mut next = s.data.clone();
        kept::release_everywhere(&mut next, &cleared.gone);
        s.commit(next)?;
        Ok(cleared.answer())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_shared_out_fairly_and_say_when_they_are_a_part() {
        let data = tempfile::tempdir().unwrap();
        let folder = data.path().join(FOLDER);
        assert!(names(&folder).is_empty());
        let copies = [Uuid::new_v4(), Uuid::new_v4()].map(|id| folder.join(id.to_string()));
        fs::create_dir_all(copies[0].join("deep/er")).unwrap();
        fs::create_dir_all(&copies[1]).unwrap();
        fs::create_dir(folder.join("notes of the user")).unwrap();
        fs::write(copies[0].join("deep/er/file"), vec![1; 100_000]).unwrap();
        fs::write(copies[1].join("file"), vec![1; 300_000]).unwrap();
        std::os::unix::fs::symlink("/", copies[1].join("link")).unwrap();
        assert_eq!(names(&folder).len(), 2);

        let rows = || {
            let paths = copies.iter().cloned();
            paths
                .map(|path| (json!({"path":path}), vec![path]))
                .collect()
        };
        let full = measured(rows(), Duration::from_secs(20));
        assert_eq!(full[0]["path"], json!(copies[1]));
        assert!(full.iter().all(|row| row["partial"] == false));
        assert!((300_000..600_000).contains(&full[0]["bytes"].as_u64().unwrap()));
        assert!((100_000..200_000).contains(&full[1]["bytes"].as_u64().unwrap()));

        let hurried = measured(rows(), Duration::ZERO);
        let deep = hurried.iter().find(|row| row["path"] == json!(copies[0]));
        assert_eq!(deep.unwrap()["partial"], true);
    }
}
