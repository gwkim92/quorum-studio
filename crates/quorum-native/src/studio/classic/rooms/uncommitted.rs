//! How many files a session left that no commit has yet. The list never waits
//! for the answer: it comes from a look in the background, and nobody looks
//! while no page is connected. What is not certain has no number.
use super::*;
use crate::{
    projects::Project,
    studio::{Shared, classic},
    undo,
};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Weak},
    time::{Duration, Instant},
};
use tokio::sync::watch::Receiver;

/// Git reads the whole project for its answer, so nobody asks it more often.
const ASK: Duration = Duration::from_secs(30);
/// An editor or a terminal does not tell the app what it did.
const GLANCE: Duration = Duration::from_secs(5);
/// However often a running session saves.
const REST: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(in crate::studio) struct Uncommitted {
    watched: bool,
    counts: HashMap<String, usize>,
    look: Look,
}

impl Uncommitted {
    pub(super) fn count(&self, r: &Value) -> Option<usize> {
        self.counts.get(r["id"].as_str()?).copied()
    }
}

/// Look after this project as long as a page shows its list.
pub(super) fn watch(s: &mut Studio, project: &Arc<Project>) {
    if s.uncommitted.watched || nobody() {
        return;
    }
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        s.uncommitted.watched = true;
        runtime.spawn(follow(Arc::downgrade(project)));
    }
}

fn nobody() -> bool {
    classic::events::stats()["connections"] == 0
}

async fn follow(project: Weak<Project>) {
    while let Some(open) = project.upgrade() {
        let Some(mut news) = look(&open.app, nobody()).await else {
            return;
        };
        drop(open);
        tokio::time::sleep(REST).await;
        let _ = tokio::time::timeout(GLANCE, news.changed()).await;
    }
}

async fn look(app: &Shared, over: bool) -> Option<Receiver<()>> {
    let (mut look, news) = {
        let mut s = app.lock().ok()?;
        if over {
            s.uncommitted.watched = false;
            return None;
        }
        let look = std::mem::take(&mut s.uncommitted.look);
        (look, s.updates.commits.subscribe())
    };
    let counts = look.refresh(app, Instant::now()).await.unwrap_or_default();
    let mut s = app.lock().ok()?;
    s.uncommitted.look = look;
    if s.uncommitted.counts != counts {
        s.uncommitted.counts = counts;
        s.updates.commits.send_replace(());
    }
    Some(news)
}

/// What the ended runs of one session changed: record and path.
#[derive(Clone, PartialEq)]
struct Session {
    id: String,
    changes: Vec<(String, String)>,
}

/// Another content, another time or another file in its place has another one.
type Stamp = Option<(u64, u64, i64, i64, i64)>;

/// What is known from before, so that a look only reads what is new.
#[derive(Default)]
struct Look {
    revision: Option<u64>,
    sessions: Vec<Session>,
    /// The last question to Git, what it was about and the answer.
    asked: Option<Instant>,
    about: (Stamp, Vec<Session>),
    unsaved: BTreeSet<String>,
    found: HashMap<String, Found>,
}

/// The files of one session at the last look, and how many are still its own.
struct Found {
    session: Session,
    files: Vec<(Stamp, String)>,
    count: usize,
}

impl Look {
    async fn refresh(&mut self, app: &Shared, now: Instant) -> Result<HashMap<String, usize>> {
        let (root, store) = {
            let s = app.lock().map_err(|_| "STATE")?;
            if self.revision != Some(s.revision) {
                self.revision = Some(s.revision);
                self.sessions = sessions(&s);
            }
            (s.project.clone(), s.file.clone())
        };
        if self.sessions.is_empty() {
            return Ok(HashMap::new());
        }
        let folder = root.clone();
        let head = classic::project_read(move || head(&folder)).await?;
        if head != self.about.0 {
            // What Git said was about another commit.
            self.unsaved.clear();
        }
        // Everything else about a file shows in the file itself.
        let new = |session| !self.about.1.contains(session);
        let due = self.asked.is_none_or(|at| now.duration_since(at) >= ASK);
        if due && (head != self.about.0 || self.sessions.iter().any(new)) {
            self.asked = Some(now);
            self.about = (head, self.sessions.clone());
            let answer = classic::devtools::unsaved_paths(&root).await;
            self.unsaved = answer.unwrap_or_default();
        }
        let mut paths: Vec<BTreeSet<_>> = Vec::new();
        for session in &self.sessions {
            let changed = session.changes.iter().map(|(_, path)| path.clone());
            paths.push(changed.filter(|path| self.unsaved.contains(path)).collect());
        }
        let folder = root.clone();
        let read = move |path: String| (stamp(&folder.join(&path)), path);
        let read = move |paths: BTreeSet<_>| paths.into_iter().map(&read).collect::<Vec<_>>();
        let files = move || Ok(paths.into_iter().map(read).collect::<Vec<_>>());
        let files = classic::project_read(files).await?;
        let mut found = HashMap::new();
        for (session, files) in self.sessions.iter().zip(files) {
            if files.is_empty() {
                continue;
            }
            let known = self.found.remove(&session.id);
            let known = known.filter(|old| old.session == *session && old.files == files);
            let count = match known {
                Some(old) => old.count,
                None => left(app, &session.id, &files, &root, &store).await?,
            };
            let session = session.clone();
            let one = Found {
                session,
                files,
                count,
            };
            found.insert(one.session.id.clone(), one);
        }
        self.found = found;
        let counts = self.found.iter().map(|(id, one)| (id.clone(), one.count));
        Ok(counts.filter(|(_, count)| *count > 0).collect())
    }
}

/// How many of these files are still what the session left in them.
async fn left(
    app: &Shared,
    id: &str,
    files: &[(Stamp, String)],
    root: &Path,
    store: &Path,
) -> Result<usize> {
    let wanted: BTreeSet<_> = files.iter().map(|(_, path)| path.clone()).collect();
    let records: Vec<_> = {
        let s = app.lock().map_err(|_| "STATE")?;
        let about = |record: &&Value| changed(record).any(|path| wanted.contains(path));
        own(room(&s, id)?).filter(about).cloned().collect()
    };
    // Without its record, nobody knows what a run left.
    let files = undo::plan(store, &records, false).await.unwrap_or_default();
    let root = root.to_owned();
    classic::project_read(move || {
        let same = |file: &&undo::Restore| wanted.contains(&file.path) && file.left(&root);
        Ok(files.iter().filter(same).count())
    })
    .await
}

fn sessions(s: &Studio) -> Vec<Session> {
    let of = |r: &Value| {
        let status = r["nativeRun"]["status"].as_str();
        if matches!(status, Some("running" | "stopping")) {
            return None;
        }
        let changes = own(r).flat_map(|record| {
            let id = record["id"].as_str().unwrap_or_default();
            changed(record).map(move |path| (id.to_owned(), path.to_owned()))
        });
        let changes: Vec<_> = changes.collect();
        let id = r["id"].as_str().filter(|_| !changes.is_empty())?.to_owned();
        Some(Session { id, changes })
    };
    rows(&s.data["rooms"]).iter().filter_map(of).collect()
}

/// The records about the project itself, not about another folder.
fn own(r: &Value) -> impl Iterator<Item = &Value> {
    let records = rows(&r["nativeCheckpoints"]).iter();
    records.filter(|record| record["worktree"].is_null())
}

/// What was not taken back, except for files that nobody commits: a tool makes
/// them again, or they hold a password.
fn changed(record: &Value) -> impl Iterator<Item = &str> {
    let kept = |change: &&Value| {
        change["undone"] != true
            && !matches!(
                change["reason"].as_str(),
                Some("output" | "packages" | "system" | "secret")
            )
    };
    let changes = rows(&record["changes"]).iter().filter(kept);
    changes.filter_map(|change| change["path"].as_str())
}

/// Git notes every commit and every other branch here, so a look at this file
/// tells whether an answer still holds.
fn head(root: &Path) -> Result<Stamp> {
    let mut dir = root.join(".git");
    if dir.is_file() {
        let link = quorum_files::read_bounded(&dir, 8192)?;
        dir = root.join(link.trim_end().strip_prefix("gitdir: ").ok_or("GIT")?);
    }
    stamp(&dir.join("logs/HEAD")).ok_or("GIT").map(Some)
}

fn stamp(path: &Path) -> Stamp {
    let m = path.symlink_metadata().ok()?;
    Some((m.ino(), m.len(), m.mtime(), m.mtime_nsec(), m.ctime()))
}

#[cfg(test)]
mod tests;
