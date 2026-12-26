//! The place of a project's records follows from the path of its folder. When
//! the folder moves, its conversations move along and stay the same.
use super::*;
use crate::{
    projects::{
        folder, folder_key,
        offers::{Commit, Evidence},
    },
    refusal,
};

const RECORDS: &str = "native-rooms.json";

/// Room fields that name the project folder or a private copy next to the
/// records. Messages and CLI sessions keep the path they were made with.
const LOCATED: [&str; 5] = [
    "nativeRun",
    "nativeOpenRun",
    "nativeCheckpoints",
    "savedTrees",
    "nativeKeptRuns",
];
/// Permissions given for exactly this folder.
const GRANTS: [&str; 4] = [
    "nativeClassicAccess",
    "nativeClassicHostGrant",
    "nativeClassicResume",
    "nativeClassicRelated",
];
const PATHS: [&str; 4] = ["workspace", "path", "worktree", "selectedWorktree"];
/// The folders where this project was before. A backup of that time names it
/// by one of them.
const FORMER: &str = "nativeFormerFolders";
/// The common folder of the repository, for a project that is a worktree. It
/// is only true for the folder that is named next to it.
const REPOSITORY: &str = "nativeRepository";
/// One commit is enough to recognize a repository.
const COMMITS: usize = 200;

struct Move {
    from: PathBuf,
    to: PathBuf,
}

impl Move {
    fn apply(&self, path: &str) -> Option<String> {
        let rest = Path::new(path).strip_prefix(&self.from).ok()?;
        let next = if rest.as_os_str().is_empty() {
            self.to.clone()
        } else {
            self.to.join(rest)
        };
        next.to_str().map(str::to_owned)
    }
}

fn repoint(value: &mut Value, moves: &[Move]) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(path) if PATHS.contains(&key.as_str()) => {
                        if let Some(next) = moves.iter().find_map(|m| m.apply(path)) {
                            *path = next;
                        }
                    }
                    _ => repoint(value, moves),
                }
            }
        }
        Value::Array(rows) => rows.iter_mut().for_each(|row| repoint(row, moves)),
        _ => {}
    }
}

/// Rewrites the records of a project for its new place. A permission given
/// for the old folder only follows if the new one is that same folder.
fn rewrite(data: &mut Value, project: Move, store: Move) -> Result<()> {
    let same = data["nativeFolder"].is_string()
        && data["nativeFolder"].as_str() == folder::identity(&project.to).as_deref();
    let from = project.from.to_str().ok_or("PROJECT")?.to_owned();
    let to = project.to.to_str().ok_or("PROJECT")?.to_owned();
    data["nativeProject"] = json!(to);
    let mut former = data[FORMER].as_array().cloned().unwrap_or_default();
    former.retain(|path| *path != from && *path != to);
    former.push(json!(from));
    data[FORMER] = Value::Array(former);
    if let Some(projects) = data.get_mut("projects").and_then(Value::as_object_mut) {
        if let Some(saved) = projects.shift_remove(&from) {
            projects.insert(to.clone(), saved);
        }
    }
    // Private copies always move with the store.
    let moves = [store, project];
    let moves = if same { &moves[..] } else { &moves[..1] };
    if let Some(left) = data.get_mut(kept::LEFT) {
        repoint(left, moves);
    }
    for room in data["rooms"].as_array_mut().ok_or("INVALID_STORE")? {
        for key in LOCATED.iter().chain(if same { &GRANTS[..] } else { &[] }) {
            if let Some(value) = room.get_mut(*key) {
                repoint(value, moves);
            }
        }
        if room["workspace"] == from {
            if let [store, project] = moves {
                let old = [&*store.from, &*project.from];
                automation::rebind(room, old, [&store.to, &project.to])?;
            } else {
                room["workspace"] = json!(to);
            }
        }
    }
    Ok(())
}

fn exists(path: &Path) -> Result<bool> {
    path.try_exists().map_err(|_| "DATA_DIR")
}

/// Every step can be repeated, so an interrupted move ends at the next start.
pub(crate) fn carry_over(dir: &Path, from: &Path, to: &Path) -> Result<()> {
    let stores = dir.join("projects");
    let place = |root: &Path| stores.join(folder_key(root));
    let store = Move {
        from: place(from),
        to: place(to),
    };
    if exists(&store.from)? {
        if exists(&store.to)? {
            // Records of a project that was removed from the list. They keep
            // their files under a name that no project claims.
            let aside = format!(
                "{}-{}",
                folder_key(to),
                OffsetDateTime::now_utc().unix_timestamp()
            );
            fs::rename(&store.to, stores.join(aside)).map_err(|_| "DATA_DIR")?;
        }
        fs::rename(&store.from, &store.to).map_err(|_| "DATA_DIR")?;
    }
    let file = store.to.join(RECORDS);
    let mut data = crate::load(&file)?;
    if data["nativeProject"].as_str() == from.to_str() {
        let project = Move {
            from: from.to_owned(),
            to: to.to_owned(),
        };
        rewrite(&mut data, project, store)?;
        quorum_files::write(&file, &crate::encode(&data, false)?)?;
    }
    Ok(())
}

/// Without its folder a run would only report a missing CLI. Whoever looks
/// at the project notes for everybody whether the folder is there.
pub(super) async fn folder_ready(shared: &Shared, project: &Path) -> Result<()> {
    let root = project.to_owned();
    let (problem, answer) =
        classic::project_read(move || Ok((folder::check(&root).err(), folder::require(&root))))
            .await?;
    shared.lock().map_err(|_| "STATE")?.note_folder(problem);
    answer
}

/// A folder can be renamed or unplugged while a run works in it. Whatever
/// fails next, such as a program that cannot start there, is only a result.
pub(super) async fn cause(
    shared: &Shared,
    id: &str,
    code: &'static str,
    details: refusal::Details,
) -> (&'static str, refusal::Details) {
    // These say what the user did, or what an agent needs.
    let own = matches!(
        code,
        "STOPPED"
            | "SAVE_FAILED"
            | "LOGIN_REQUIRED"
            | "QUOTA_LIMIT"
            | "PERMISSION_REQUIRED"
            | "PROJECT_FOLDER"
            | "PROJECT_ACCESS"
    );
    let project = shared.lock().ok().and_then(|s| {
        let room = s.draft_room(id).ok()?;
        (room["nativeRun"]["withoutWorkspace"] != true).then(|| s.project())
    });
    if let Some(project) = project.filter(|_| !own)
        && let Err(missing @ ("PROJECT_FOLDER" | "PROJECT_ACCESS")) =
            folder_ready(shared, &project).await
    {
        return (missing, Vec::new());
    }
    (code, details)
}

/// Where the project folder is by now, as far as the system can tell.
pub(super) async fn place(shared: &Shared, folder: &Path) -> PathBuf {
    let mark = shared.lock().ok().and_then(|s| {
        let own = s.project() == folder;
        own.then(|| s.folder_mark()).flatten()
    });
    let root = folder.to_owned();
    let found = classic::project_read(move || {
        let gone = matches!(folder::check(&root), Err(folder::Problem::Moved));
        let mark = mark.filter(|_| gone);
        Ok(mark.and_then(|mark| folder::whereabouts(&root, &mark)))
    });
    found.await.ok().flatten().unwrap_or(folder.to_owned())
}

fn rows(list: &Value) -> impl Iterator<Item = &Value> {
    list.as_array().into_iter().flatten()
}

/// The commits of the project that a session noted down: where a run started,
/// what its copy came from, and what was committed in it.
fn noted(room: &Value) -> Vec<Commit> {
    let mut found = Vec::new();
    let mut whole = |id: &Value| found.extend(Commit::read(id, &Value::Null));
    let runs = ["nativeRun", "nativeOpenRun"].map(|key| &room[key]);
    let runs: Vec<_> = runs
        .into_iter()
        .chain(rows(&room["nativeKeptRuns"]))
        .collect();
    for run in &runs {
        whole(&run["startHead"]);
        whole(&run["worktree"]["sourceHead"]);
        whole(&run["worktree"]["base"]);
        whole(&run["merge"]["head"]);
        whole(&run["fingerprint"]["head"]);
    }
    rows(&room["savedTrees"]).for_each(|tree| whole(&tree["base"]));
    rows(&room["decisionChain"]).for_each(|vote| whole(&vote["gitHead"]));
    let made = runs.iter().map(|run| &run["facts"]["commits"]);
    let made = made.chain(rows(&room["history"]).map(|run| &run["outcome"]["commits"]));
    found.extend(
        made.flat_map(rows)
            .filter_map(|c| Commit::read(&c["sha"], &c["subject"])),
    );
    found
}

impl Studio {
    /// Writes everything that only this process knows, while nothing runs.
    pub(crate) fn flush(&mut self) -> Result<()> {
        if !self.idle() {
            return Err("BUSY");
        }
        self.retry_persistence()?;
        self.commit(self.data.clone())
    }

    /// Continues with the records in their new place under the same lock.
    pub(crate) fn adopt(&mut self, project: &Path, store: &Path, edits: bool) -> Result<()> {
        let file = store.join(RECORDS);
        let data = crate::load(&file)?;
        self.storage.relocate(project, &file, &data)?;
        self.data = data;
        self.project = project.to_owned();
        self.file = file;
        self.edits = edits;
        self.folder = None;
        self.transcripts = Default::default();
        self.review_caches.clear();
        self.project_watches.clear();
        self.changed();
        Ok(())
    }

    pub(crate) fn note_folder(&mut self, problem: Option<folder::Problem>) {
        if self.folder != problem {
            self.folder = problem;
            self.changed();
        }
    }

    pub(crate) fn folder_missing(&self) -> bool {
        self.folder.is_some()
    }

    pub(crate) fn folder_problem(&self) -> Option<folder::Problem> {
        self.folder
    }

    /// A worktree can be removed while its repository stays.
    pub(crate) fn note_repository(&mut self, project: &Path, common: Option<PathBuf>) {
        if self.fault || self.project != project || self.repository() == common {
            return;
        }
        let mut next = self.data.clone();
        match common {
            Some(common) => next[REPOSITORY] = json!({"project":project,"common":common}),
            None => {
                next.as_object_mut()
                    .map(|data| data.shift_remove(REPOSITORY));
            }
        }
        // Without it the project only has less to be recognized by.
        let _ = self.commit(next);
    }

    fn repository(&self) -> Option<PathBuf> {
        let saved = &self.data[REPOSITORY];
        let common = saved["common"].as_str().map(PathBuf::from);
        common.filter(|_| saved["project"].as_str() == self.project.to_str())
    }

    /// By what another folder can prove that it holds the same project.
    pub(crate) fn evidence(&self) -> Evidence {
        let mut commits: Vec<_> = rows(&self.data["rooms"]).flat_map(noted).collect();
        commits.truncate(COMMITS);
        Evidence {
            commits,
            repository: self.repository(),
        }
    }

    /// A removed project keeps its files. Nothing may write them any more,
    /// and the same folder can be added again right away.
    pub(crate) fn close(&mut self) {
        self.stop_all();
        self.lock = None;
    }

    pub(crate) fn moving_room(&self) -> Option<&str> {
        self.data["nativePendingRoomMove"]["from"].as_str()
    }

    /// Every folder that this project had, the present one first.
    pub(super) fn folders_so_far(&self) -> Vec<PathBuf> {
        let former = self.data[FORMER].as_array().into_iter().flatten().rev();
        let former = former.filter_map(|path| path.as_str().map(PathBuf::from));
        std::iter::once(self.project.clone())
            .chain(former)
            .collect()
    }

    /// Recognizes the project folder under another name.
    pub(crate) fn folder_mark(&self) -> Option<String> {
        self.data["nativeFolder"].as_str().map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records(root: &Path, dir: &Path) -> Value {
        let store = dir.join("projects").join(folder_key(root));
        json!({"version":1,"nativeProject":root,"nativeFolder":folder::identity(root),
            "nativeCopies":[{"path":store.join("worktrees/c")}],
            "projects":{(root.to_str().unwrap()):{"name":"mine"}},
            "rooms":[{"id":"r","name":"room","workspace":root,
                "tasks":[],"messages":[{"id":"m","text":root}],"nativeSessions":{"codex":{"workspace":root}},
                "nativeClassicAccess":{"workspace":root,"roomId":"r"},
                "savedTrees":[{"path":store.join("worktrees/a"),"base":root}],
                "nativeRun":{"worktree":{"path":store.join("worktrees/b")},"workspace":root},
                "nativeOpenRun":{"nativeAccess":{"workspace":root}}}]})
    }

    #[test]
    fn records_follow_the_folder_but_permissions_only_follow_the_same_one() {
        for same in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path().canonicalize().unwrap();
            let (dir, old, new) = (base.join("host"), base.join("old"), base.join("new"));
            let store = |root: &Path| dir.join("projects").join(folder_key(root));
            fs::create_dir_all(store(&old)).unwrap();
            fs::create_dir(&old).unwrap();
            let text = crate::encode(records(&old, &dir), false).unwrap();
            quorum_files::write(&store(&old).join(RECORDS), &text).unwrap();
            // An earlier project left records under the new name.
            fs::create_dir_all(store(&new)).unwrap();
            quorum_files::write(&store(&new).join(RECORDS), "earlier").unwrap();
            fs::rename(&old, &new).unwrap();
            if !same {
                fs::remove_dir(&new).unwrap();
                fs::create_dir(base.join("other")).unwrap();
                fs::rename(base.join("other"), &new).unwrap();
            }
            carry_over(&dir, &old, &new).unwrap();
            let data = crate::load(&store(&new).join(RECORDS)).unwrap();
            let room = &data["rooms"][0];
            assert_eq!(data["nativeProject"], json!(new));
            assert_eq!(data[FORMER], json!([old]));
            assert_eq!(
                data["projects"],
                json!({(new.to_str().unwrap()):{"name":"mine"}})
            );
            assert_eq!(room["workspace"], json!(new));
            assert_eq!(room["messages"][0]["text"], json!(old));
            assert_eq!(room["nativeSessions"]["codex"]["workspace"], json!(old));
            let bound = if same { &new } else { &old };
            assert_eq!(room["nativeClassicAccess"]["workspace"], json!(bound));
            assert_eq!(room["nativeRun"]["workspace"], json!(bound));
            assert_eq!(
                room["nativeOpenRun"]["nativeAccess"]["workspace"],
                json!(bound)
            );
            assert_eq!(
                room["savedTrees"][0]["path"],
                json!(store(&new).join("worktrees/a"))
            );
            assert_eq!(room["savedTrees"][0]["base"], json!(old));
            assert_eq!(
                data["nativeCopies"][0]["path"],
                json!(store(&new).join("worktrees/c"))
            );
            assert_eq!(
                room["nativeRun"]["worktree"]["path"],
                json!(store(&new).join("worktrees/b"))
            );
            assert!(!store(&old).exists());
            let kept = fs::read_dir(dir.join("projects")).unwrap().flatten();
            assert!(kept.into_iter().any(|entry| {
                fs::read_to_string(entry.path().join(RECORDS)).is_ok_and(|text| text == "earlier")
            }));
            // Repeating a finished move changes nothing.
            let before = fs::read(store(&new).join(RECORDS)).unwrap();
            carry_over(&dir, &old, &new).unwrap();
            assert_eq!(fs::read(store(&new).join(RECORDS)).unwrap(), before);
        }
    }

    #[test]
    fn a_project_is_recognized_by_the_commits_that_its_sessions_noted_down() {
        let id = |n: u8| format!("{n:040x}");
        let short = |n: u8| json!([{"sha":format!("{n:07x}"),"subject":"Fix"}]);
        let room = json!({
            "nativeRun":{"startHead":id(1),"facts":{"commits":short(2)}},
            "nativeOpenRun":{"worktree":{"base":id(3),"sourceHead":id(4)},"startHead":""},
            "nativeKeptRuns":[{"merge":{"head":id(5)}},{"fingerprint":{"head":id(6)}}],
            "savedTrees":[{"base":id(7)},{"base":"a"}],
            "decisionChain":[{"gitHead":id(8)}],
            "history":[{"outcome":{"commits":short(9)}},{"outcome":{}}],
            // Not a commit of the project.
            "projectRevision":3,"previousSessions":{"nativeRun":{"startHead":id(10)}}
        });
        let mut found: Vec<_> = noted(&room).iter().map(|c| c.id().to_owned()).collect();
        found.sort_by_key(|id| u8::from_str_radix(id, 16).unwrap());
        let mut all: Vec<_> = (1..10).map(id).collect();
        for n in [2, 9] {
            all[n - 1] = format!("{n:07x}");
        }
        assert_eq!(found, all);
        assert!(noted(&json!({})).is_empty());
    }
}
