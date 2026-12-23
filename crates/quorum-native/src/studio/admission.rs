//! Who may change the files of a folder, and when. Reading never waits. An
//! edit keeps its turn until it ends, everything else needs one only for a
//! moment: the start of a private copy, its result, an undo or a commit.
//! Whoever has to wait is told for whom.
use super::*;
use crate::refusal;
use std::time::Duration;

/// Sessions that can be at work at the same time. Waiting ones do not count.
const SESSIONS: usize = 4;
/// A handover within this time is not worth a word on the screen.
const QUIET: Duration = Duration::from_millis(500);
/// How long a click waits for something that only takes a moment.
const PATIENCE: Duration = Duration::from_secs(3);

#[derive(Clone)]
struct Entry {
    number: u64,
    room: String,
    brief: bool,
}

#[derive(Default)]
struct Line {
    holder: Option<Entry>,
    waiting: Vec<Entry>,
}

#[derive(Default)]
struct Board {
    lines: HashMap<PathBuf, Line>,
    issued: u64,
}

/// The folders of one project and the sessions in line for them.
#[derive(Clone)]
pub(crate) struct Folders {
    board: Arc<Mutex<Board>>,
    news: Arc<watch::Sender<()>>,
}

impl Default for Folders {
    fn default() -> Self {
        Self {
            board: Arc::default(),
            news: Arc::new(watch::channel(()).0),
        }
    }
}

impl Folders {
    fn board(&self) -> std::sync::MutexGuard<'_, Board> {
        self.board
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whatever takes only a moment goes before the edits that wait.
    pub(super) fn line_up(&self, folder: &Path, room: &str, brief: bool) -> Place {
        let mut board = self.board();
        board.issued += 1;
        let number = board.issued;
        let line = board.lines.entry(folder.to_owned()).or_default();
        let at = if brief {
            line.waiting.partition_point(|entry| entry.brief)
        } else {
            line.waiting.len()
        };
        let entry = Entry {
            number,
            room: room.to_owned(),
            brief,
        };
        line.waiting.insert(at, entry);
        Place {
            folders: self.clone(),
            folder: folder.to_owned(),
            number,
        }
    }

    /// The session that edits this folder right now.
    pub(super) fn editor(&self, folder: &Path) -> Option<String> {
        let board = self.board();
        let holder = board.lines.get(folder)?.holder.as_ref()?;
        (!holder.brief).then(|| holder.room.clone())
    }

    fn holder(&self, folder: &Path) -> Option<Entry> {
        self.board().lines.get(folder)?.holder.clone()
    }

    pub(super) fn waits(&self, room: &str) -> bool {
        let board = self.board();
        let mut waiting = board.lines.values().flat_map(|line| &line.waiting);
        waiting.any(|entry| entry.room == room)
    }

    fn awaited(&self, room: &str) -> Option<String> {
        let board = self.board();
        let mut lines = board.lines.values();
        let line = lines.find(|line| line.waiting.iter().any(|entry| entry.room == room))?;
        line.holder.as_ref().map(|holder| holder.room.clone())
    }

    pub(super) fn idle(&self) -> bool {
        self.board().lines.is_empty()
    }

    /// The turn of a session is over, although its task still ends.
    fn leave(&self, room: &str) {
        let mut board = self.board();
        board.lines.retain(|_, line| {
            line.holder.take_if(|holder| holder.room == room);
            line.holder.is_some() || !line.waiting.is_empty()
        });
        drop(board);
        self.news.send_replace(());
    }

    /// Whether files are being put in place that must not be left half-way.
    pub(super) fn settling(&self) -> bool {
        let board = self.board();
        let mut holders = board.lines.values().filter_map(|line| line.holder.as_ref());
        holders.any(|holder| holder.brief)
    }
}

/// A place in line for a folder. Dropping it leaves the line or ends the turn.
pub(crate) struct Place {
    folders: Folders,
    folder: PathBuf,
    number: u64,
}

impl Place {
    /// Whether the folder is ours. The first in line gets it once it is free.
    pub(super) fn take(&self) -> bool {
        let mut board = self.folders.board();
        let Some(line) = board.lines.get_mut(&self.folder) else {
            return false;
        };
        match &line.holder {
            Some(holder) => holder.number == self.number,
            None => {
                let first = line
                    .waiting
                    .first()
                    .is_some_and(|e| e.number == self.number);
                if first {
                    line.holder = Some(line.waiting.remove(0));
                }
                first
            }
        }
    }

    async fn granted(&self) {
        let mut news = self.folders.news.subscribe();
        while !self.take() {
            // The sender lives as long as this place.
            let _ = news.changed().await;
        }
    }

    /// The folder, unless a session edits it.
    pub(super) async fn soon(&self) -> bool {
        let mut news = self.folders.news.subscribe();
        let patience = tokio::time::sleep(PATIENCE);
        tokio::pin!(patience);
        loop {
            if self.take() {
                return true;
            }
            if self.folders.editor(&self.folder).is_some() {
                return false;
            }
            tokio::select! {
                _ = &mut patience => return false,
                _ = news.changed() => {}
            }
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut board = self.folders.board();
        if let Some(line) = board.lines.get_mut(&self.folder) {
            line.holder.take_if(|holder| holder.number == self.number);
            line.waiting.retain(|entry| entry.number != self.number);
            if line.holder.is_none() && line.waiting.is_empty() {
                board.lines.remove(&self.folder);
            }
        }
        drop(board);
        self.folders.news.send_replace(());
    }
}

/// Why something cannot start now.
pub(crate) enum Obstacle {
    /// This session itself is at work.
    Own,
    /// Another session is at work, whatever it does.
    Working,
    /// Another session edits the files.
    Editing,
    /// Another session is about to finish with the files.
    Settling,
    Sessions,
    Terminal,
}

impl Obstacle {
    fn sentence(&self, name: &str) -> String {
        match self {
            Self::Own => "이 세션의 작업이 아직 끝나지 않았습니다. 끝난 뒤 다시 시도하세요.".into(),
            Self::Working => {
                format!("‘{name}’ 세션이 작업하고 있습니다. 끝난 뒤 다시 시도하세요.")
            }
            Self::Editing => format!(
                "‘{name}’ 세션이 프로젝트 파일을 수정하고 있습니다. 끝난 뒤 다시 시도하세요."
            ),
            Self::Settling => format!(
                "‘{name}’ 세션의 변경을 프로젝트에 적용하고 있습니다. 잠시 후 다시 시도하세요."
            ),
            Self::Sessions => format!(
                "세션은 동시에 {SESSIONS}개까지 실행할 수 있습니다. ‘{name}’ 세션을 비롯해 실행 중인 세션이 끝난 뒤 다시 시도하세요."
            ),
            Self::Terminal => {
                "터미널에서 명령을 실행하고 있습니다. 명령을 중지하거나 끝난 뒤 다시 시도하세요."
                    .into()
            }
        }
    }
}

fn shortened(name: &str) -> String {
    const SHOWN: usize = 40;
    match name.char_indices().nth(SHOWN) {
        None => name.to_owned(),
        Some((end, _)) => format!("{}…", &name[..end]),
    }
}

impl Studio {
    fn named(&self, room: &str) -> Value {
        let mut rooms = self.data["rooms"].as_array().into_iter().flatten();
        let name = rooms.find(|r| r["id"] == room).map(|r| r["name"].clone());
        json!({"id":room,"name":name})
    }

    /// Refuse with the session that is in the way, for the reply and its text.
    pub(crate) fn busy(&self, obstacle: Obstacle, room: &str) -> &'static str {
        const BUSY: &str = "BUSY";
        let other = self.named(room);
        let name = shortened(other["name"].as_str().unwrap_or_default());
        refusal::explain(BUSY, obstacle.sentence(&name));
        if matches!(obstacle, Obstacle::Terminal) {
            return BUSY;
        }
        refusal::with(BUSY, "blockedBy", other)
    }

    /// Refuse because of whoever has the folder.
    pub(crate) fn held(&self, folder: &Path) -> &'static str {
        match self.folders.holder(folder) {
            Some(holder) if holder.brief => self.busy(Obstacle::Settling, &holder.room),
            Some(holder) => self.busy(Obstacle::Editing, &holder.room),
            None => "BUSY",
        }
    }

    /// An undo works with the records of the whole project. That is a moment.
    pub(super) fn undisturbed(&self) -> Result<()> {
        if self.recovery.available_permits() == 0 {
            return Err(self.held(&self.project));
        }
        Ok(())
    }

    /// Another session that changes this project or is about to.
    pub(super) fn editor(&self, id: &str) -> Option<&Value> {
        self.data["rooms"].as_array()?.iter().find(|room| {
            let run = &room["nativeRun"];
            room["id"]
                .as_str()
                .is_some_and(|other| other != id && self.active.contains_key(other))
                && run["write"] == true
                && run["selectedWorktree"].is_null()
                && run["withoutWorkspace"] != true
        })
    }

    /// Whether this session can start at all. An edit that cannot begin yet
    /// waits for its folder later on, where everybody sees it.
    pub(super) fn admit(&self, id: &str, write: bool, mcp: Option<&str>) -> Result<()> {
        if self.active.contains_key(id) {
            return Err(self.busy(Obstacle::Own, id));
        }
        self.undisturbed()?;
        let working = |room: &&Value| {
            room["id"]
                .as_str()
                .is_some_and(|other| self.active.contains_key(other) && !self.folders.waits(other))
        };
        let rooms = self.data["rooms"].as_array().into_iter().flatten();
        let working: Vec<_> = rooms.filter(working).collect();
        if working.len() >= SESSIONS {
            let oldest = working
                .iter()
                .min_by_key(|room| room["nativeRun"]["startedAt"].as_str().unwrap_or_default());
            let oldest = oldest.and_then(|room| room["id"].as_str());
            return Err(self.busy(Obstacle::Sessions, oldest.unwrap_or_default()));
        }
        if write && !self.edits {
            return Err("EDIT_DISABLED");
        }
        if let Some(name) = mcp {
            if !write {
                return Err("EDIT_DISABLED");
            }
            self.resolve_mcp(id, name, &self.project)?;
        }
        Ok(())
    }

    /// The session and its folder take new work from now on.
    pub(super) fn release(&mut self, id: &str) {
        self.review_caches.remove(id);
        self.folders.leave(id);
        if self.active.remove(id).is_some() {
            // The screens learn that the session is available again.
            self.changed();
        }
    }

    /// For whom this session waits right now.
    pub(super) fn waiting_for(&self, room: &Value) -> Option<Value> {
        let id = room["id"].as_str()?;
        let stage = room["nativeRun"]["stage"].as_str()?;
        if !matches!(stage, "queued" | "mergeWait") || !self.active.contains_key(id) {
            return None;
        }
        Some(self.named(&self.folders.awaited(id)?))
    }
}

/// Wait for the folder. The screens name whom the session waits for as soon
/// as it takes more than a moment.
async fn turn(
    shared: &Shared,
    id: &str,
    folder: &Path,
    brief: bool,
    stage: &str,
    rx: &mut watch::Receiver<bool>,
) -> Result<(Place, bool)> {
    let place = {
        let s = shared.lock().map_err(|_| "STATE")?;
        s.folders.line_up(folder, id, brief)
    };
    tokio::select! {
        biased;
        _ = rx.changed() => return Err("STOPPED"),
        quick = tokio::time::timeout(QUIET, place.granted()) => {
            if quick.is_ok() {
                return Ok((place, false));
            }
        }
    }
    {
        let mut s = shared.lock().map_err(|_| "STATE")?;
        let mut room = s.draft_room(id)?;
        room["nativeRun"]["stage"] = json!(stage);
        s.commit_room(id, room)?;
    }
    tokio::select! {
        biased;
        _ = rx.changed() => Err("STOPPED"),
        () = place.granted() => Ok((place, true)),
    }
}

/// The turn of a session that edits the folder itself. If it had to wait, it
/// starts with what the user allows by then.
pub(super) async fn edit(
    shared: &Shared,
    id: &str,
    folder: &Path,
    rx: &mut watch::Receiver<bool>,
) -> Result<Place> {
    let (place, waited) = turn(shared, id, folder, false, "queued", rx).await?;
    if waited {
        let main = shared.lock().map_err(|_| "STATE")?.project();
        moved::folder_ready(shared, &main).await?;
        let mut s = shared.lock().map_err(|_| "STATE")?;
        let mut room = s.draft_room(id)?;
        classic::workflow::recheck_access(&s, &mut room)?;
        let admission = classic::projects::admission(&s.data, id, &s.project, true)?;
        classic::projects::pin(&mut room["nativeRun"], admission);
        s.commit_room(id, room)?;
    }
    Ok(place)
}

/// The other session that edits this folder while a step of ours reads it.
pub(super) fn beside(shared: &Shared, id: &str, folder: &Path) -> Result<Option<Value>> {
    let s = shared.lock().map_err(|_| "STATE")?;
    let other = s.folders.editor(folder).filter(|other| other != id);
    Ok(other.map(|other| s.named(&other)))
}

/// The turn for the reviewed result of a private copy. Sessions that only
/// read do not delay it.
pub(super) async fn publishing(
    shared: &Shared,
    id: &str,
    folder: &Path,
    rx: &mut watch::Receiver<bool>,
) -> Result<Place> {
    let (place, _) = turn(shared, id, folder, true, "mergeWait", rx).await?;
    Ok(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Shared) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let app = Studio::open(&dir.path().join("data"), &project, true, None).unwrap();
        let rooms: Vec<_> = (0..6)
            .map(|n| {
                json!({"id":format!("r{n}"),"name":format!("세션 {n}"),"messages":[],"tasks":[],
                    "nativeRun":{"id":format!("run{n}"),"status":"running","stage":"work",
                        "startedAt":format!("2026-01-01T00:00:0{}Z",9-n)}})
            })
            .collect();
        app.lock().unwrap().data["rooms"] = json!(rooms);
        (dir, app)
    }

    fn work(s: &mut Studio, id: &str) {
        s.active
            .insert(id.into(), Live::new(watch::channel(false).0));
    }

    #[test]
    fn whatever_takes_a_moment_goes_before_edits_and_nobody_is_forgotten() {
        let folders = Folders::default();
        let folder = Path::new("/project");
        let first = folders.line_up(folder, "a", false);
        assert!(first.take() && first.take());
        let second = folders.line_up(folder, "b", false);
        let merge = folders.line_up(folder, "c", true);
        let undo = folders.line_up(folder, "d", true);
        let elsewhere = folders.line_up(Path::new("/other"), "e", false);
        assert!(elsewhere.take());
        assert_eq!(folders.editor(folder).as_deref(), Some("a"));
        for (place, room) in [(&second, "b"), (&merge, "c"), (&undo, "d")] {
            assert!(!place.take());
            assert_eq!(folders.awaited(room).as_deref(), Some("a"));
        }
        assert!(!folders.settling());
        drop(first);
        assert!(!second.take() && !undo.take() && merge.take());
        assert!(folders.settling() && folders.editor(folder).is_none());
        drop(undo);
        drop(merge);
        assert!(second.take());
        drop(second);
        assert!(!folders.idle());
        drop(elsewhere);
        assert!(folders.idle());
    }

    #[tokio::test]
    async fn a_click_waits_for_a_merge_but_not_for_an_edit() {
        let folders = Folders::default();
        let folder = Path::new("/project");
        let edit = folders.line_up(folder, "a", false);
        assert!(edit.take());
        assert!(!folders.line_up(folder, "b", true).soon().await);
        drop(edit);
        let merge = folders.line_up(folder, "a", true);
        assert!(merge.take());
        let undo = folders.line_up(folder, "b", true);
        let (done, ()) = tokio::join!(undo.soon(), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(merge);
        });
        assert!(done);
    }

    #[tokio::test]
    async fn a_refusal_names_the_session_in_the_way() {
        let (_dir, app) = fixture();
        let (code, details) = refusal::scope(async {
            let mut s = app.lock().unwrap();
            for id in ["r0", "r1", "r2", "r3"] {
                assert_eq!(s.admit("r5", true, None), Ok(()));
                work(&mut s, id);
            }
            s.admit("r5", false, None)
        })
        .await
        .unwrap_err();
        assert_eq!(code, "BUSY");
        let other = json!({"id":"r3","name":"세션 3"});
        assert!(details.contains(&("blockedBy", other)));
        assert!(refusal::sentence("", &details).contains("‘세션 3’"));
    }

    #[tokio::test]
    async fn a_waiting_edit_is_shown_does_not_count_and_starts_in_order() {
        let (dir, app) = fixture();
        let folder = dir.path().join("project");
        let (stop, mut rx) = watch::channel(false);
        let editing = {
            let mut s = app.lock().unwrap();
            for id in ["r0", "r1", "r2", "r3"] {
                work(&mut s, id);
            }
            let place = s.folders.line_up(&folder, "r0", false);
            assert!(place.take());
            place
        };
        let waiting = {
            let (app, folder) = (app.clone(), folder.clone());
            tokio::spawn(async move { publishing(&app, "r1", &folder, &mut rx).await })
        };
        let seen = |id: &str| {
            let s = app.lock().unwrap();
            let room = s.draft_room(id).unwrap();
            s.waiting_for(&room)
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            while seen("r1").is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(seen("r1"), Some(json!({"id":"r0","name":"세션 0"})));
        assert_eq!(seen("r0"), None);
        assert_eq!(app.lock().unwrap().admit("r5", false, None), Ok(()));
        drop(editing);
        let place = waiting.await.unwrap().unwrap();
        assert_eq!(seen("r1"), None);

        let (app2, folder2) = (app.clone(), folder.clone());
        let mut rx = stop.subscribe();
        let stopped =
            tokio::spawn(async move { publishing(&app2, "r2", &folder2, &mut rx).await.err() });
        tokio::time::sleep(Duration::from_millis(20)).await;
        stop.send(true).unwrap();
        assert_eq!(stopped.await.unwrap(), Some("STOPPED"));
        drop(place);
        assert!(app.lock().unwrap().folders.idle());
    }
}
