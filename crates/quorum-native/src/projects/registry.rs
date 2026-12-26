//! The registered projects as their owner sees them. One that cannot be used
//! stays in the list with its reason and a way to put it right.
use super::{Project, Projects, Selection, folder, folder_key, offers, overlaps};
use crate::{
    Result,
    installed::grants::{self, Grant},
    refusal, storage,
    studio::{self, Studio, classic::project_read},
};
use folder::Problem;
use nix::fcntl::{Flock, FlockArg};
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
};

/// How the page calls the sessions that have no project.
const GENERAL: &str = "일반 세션";

/// A registered project whose records cannot be opened. They stay untouched.
pub(super) struct Closed {
    root: PathBuf,
    edits: bool,
    problem: Problem,
}

/// An empty project for the time in which none can be opened.
pub(super) struct StandIn {
    pub(super) entry: Arc<Project>,
    /// The lock of an open project tells others that the app is running.
    _lock: Flock<fs::File>,
}

struct Row {
    id: String,
    name: String,
    root: PathBuf,
    edits: bool,
    rooms: usize,
    /// The app's own folder. Nobody chose it, so its name tells nothing.
    general: bool,
    /// The last usable project and the app's own folder have to stay.
    removable: bool,
    mark: Option<String>,
    problem: Option<Problem>,
    moved_to: Option<PathBuf>,
}

impl Row {
    /// Records that cannot be opened need help first, whatever the folder.
    fn look(mut self) -> Self {
        if self.problem.is_none() {
            self.problem = folder::check(&self.root).err();
        }
        if matches!(self.problem, Some(Problem::Moved | Problem::Changed)) {
            let mark = self.mark.as_deref();
            self.moved_to = mark.and_then(|mark| folder::whereabouts(&self.root, mark));
        }
        self
    }

    fn project(&self) -> Value {
        let mut actions = self
            .problem
            .map_or(&["remove"][..], Problem::actions)
            .to_vec();
        actions.retain(|name| *name != "remove" || self.removable);
        let mut row = json!({"id":self.id,"name":self.name,"path":self.root,"edits":self.edits,
            "rooms":self.rooms,"actions":actions,
            "status":if self.problem.is_some() { "missing" } else { "ready" }});
        if self.general {
            row["name"] = json!(GENERAL);
            row["general"] = json!(true);
        }
        if let Some(problem) = self.problem {
            row["reason"] = json!(problem.key());
            row["text"] = json!(problem.text());
        }
        if let Some(path) = &self.moved_to {
            row["movedTo"] = json!(path);
        }
        row
    }
}

pub(super) fn general_root(dir: &Path) -> Result<PathBuf> {
    Ok(dir.parent().ok_or("HOST_DIR")?.join("general"))
}

/// The folder behind conversations without a project belongs to the app.
pub(super) fn general(dir: &Path) -> Result<PathBuf> {
    let root = general_root(dir)?;
    if !root.try_exists().map_err(|_| "DATA_DIR")? {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .map_err(|_| "DATA_DIR")?;
    }
    if root.canonicalize().map_err(|_| "PROJECT_MISSING")? != root {
        return Err("PROJECT_OVERLAP");
    }
    Ok(root)
}

pub(super) async fn typed(workspace: &Value) -> Result<PathBuf> {
    let input = workspace
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 2500 && !v.chars().any(char::is_control))
        .ok_or("INVALID_INPUT")?;
    let target = match input.strip_prefix("~/") {
        Some(path) => crate::tools::home()?.join(path),
        None => PathBuf::from(input),
    };
    if !target.is_absolute() {
        return Err("PROJECT_MISSING");
    }
    project_read(move || target.canonicalize().map_err(|_| "PROJECT_MISSING"))
        .await
        .map_err(|_| "PROJECT_MISSING")
}

/// Only the owner at this Mac can hand a folder to the agents.
#[cfg(target_os = "macos")]
pub(super) async fn consent(root: &Path, typed: bool) -> Result<bool> {
    if !typed {
        return crate::desktop::edit_permission().await;
    }
    if crate::installed::active_port() == Some(0) {
        return Err("PROJECT_CONSENT");
    }
    crate::desktop::typed_permission(root).await
}
#[cfg(not(target_os = "macos"))]
pub(super) async fn consent(_: &Path, _: bool) -> Result<bool> {
    Err("PROJECT_CONSENT")
}

/// Both halves of a relocation, or none of it.
fn carry(
    dir: &Path,
    from: &Path,
    to: &Path,
    before: bool,
    adopt: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if let Err(code) = studio::carry_over(dir, from, to).and_then(|()| adopt()) {
        let _ = studio::carry_over(dir, to, from);
        grants::cancel_move(dir, to, before)?;
        return Err(code);
    }
    // Without this last note the next start repeats a move that is complete.
    let _ = grants::end_move(dir, to);
    Ok(())
}

impl Projects {
    /// Opens every registered project from its records. One that cannot be
    /// opened never keeps the others from starting.
    pub(crate) async fn open_all(dir: &Path, mut grants: Vec<Grant>) -> Result<Self> {
        let projects = Self::installed();
        for grant in &mut grants {
            if let Some(from) = grant.from.take() {
                match carry(dir, &from, &grant.root, grant.edits, || Ok(())) {
                    Ok(()) => reconnect(dir, &grant.root).await,
                    Err(_) => grant.root = from,
                }
            }
        }
        for (i, grant) in grants.iter().enumerate() {
            if overlaps(dir, &grant.root)
                || grants[..i].iter().any(|g| overlaps(&g.root, &grant.root))
            {
                return Err("PROJECT_OVERLAP");
            }
        }
        if grants
            .iter()
            .any(|g| Ok(&g.root) == general_root(dir).as_ref())
        {
            let _ = general(dir);
        }
        let selections: Vec<_> = grants
            .iter()
            .map(|grant| Selection {
                root: grant.root.clone(),
                data: dir.join("projects").join(folder_key(&grant.root)),
                edits: grant.edits,
                import: None,
            })
            .collect();
        let group = storage::register_host(dir, &selections)?;
        // Requests that name no project go to the first one.
        grants.sort_by_key(|grant| folder::check(&grant.root).is_err());
        for grant in &grants {
            projects.restore(dir, &grant.root, grant.edits)?;
        }
        if projects.entries()?.is_empty() {
            projects.stand_in(dir, group)?;
        }
        studio::classic::rooms::recover_moves(&projects)?;
        projects.settle().await;
        Ok(projects)
    }

    fn restore(&self, dir: &Path, root: &Path, edits: bool) -> Result<()> {
        let id = folder_key(root);
        let store = dir.join("projects").join(&id);
        storage::enroll(dir, root)?;
        match Studio::open_registered(&store, root, edits) {
            Ok(app) => self.publish(Project::entry(app, id, root.to_owned(), store)?),
            Err(code) => {
                storage::set_aside(dir, root)?;
                self.closed.lock().map_err(|_| "STATE")?.push(Closed {
                    root: root.to_owned(),
                    edits,
                    problem: Problem::records(code),
                });
                Ok(())
            }
        }
    }

    /// There is always a place for conversations without a project. If its own
    /// records are among those that cannot be opened, the list of projects
    /// still has to be within reach: an empty project answers in their place,
    /// and nothing is ever saved in it.
    fn stand_in(&self, dir: &Path, group: storage::Shared) -> Result<()> {
        let root = general_root(dir)?;
        if self.problem(&root)?.is_none() {
            match general(dir).and_then(|root| self.connect(dir, &root, false)) {
                Err(_) if !self.closed.lock().map_err(|_| "STATE")?.is_empty() => (),
                done => return done,
            }
        }
        let place = dir.join("projects");
        let lock = Flock::lock(
            fs::File::open(&place).map_err(|_| "DATA_DIR")?,
            FlockArg::LockExclusiveNonblock,
        );
        let store = place.join("none");
        let app = Studio::stand_in(&store, &root, group);
        let _ = self.stand_in.set(StandIn {
            entry: Project::entry(app, folder_key(&root), root, store)?,
            _lock: lock.map_err(|_| "IN_USE")?,
        });
        Ok(())
    }

    /// Why a registered project is not open.
    fn problem(&self, root: &Path) -> Result<Option<Problem>> {
        let closed = self.closed.lock().map_err(|_| "STATE")?;
        let found = closed.iter().find(|closed| closed.root == root);
        Ok(found.map(|closed| closed.problem))
    }

    /// No open project has this folder.
    pub(crate) fn absence(&self, root: &Path) -> &'static str {
        match self.problem(root) {
            Ok(Some(problem)) => refusal::explain("PROJECT_CLOSED", problem.text().to_owned()),
            _ => "PROJECT_MISSING",
        }
    }

    fn rows(&self, dir: &Path) -> Result<Vec<Row>> {
        let own = general_root(dir)?;
        let open = self.entries()?;
        let mut rows = Vec::new();
        for entry in &open {
            let s = entry.app.lock().map_err(|_| "STATE")?;
            let known = s.listing();
            rows.push(Row {
                id: entry.id.clone(),
                name: known["name"].as_str().unwrap_or_default().to_owned(),
                root: entry.root.clone(),
                edits: s.edits_enabled(),
                rooms: known["rooms"].as_array().map_or(0, Vec::len),
                general: entry.root == own,
                removable: open.len() > 1 && entry.root != own,
                mark: s.folder_mark(),
                problem: None,
                moved_to: None,
            });
        }
        let closed = self.closed.lock().map_err(|_| "STATE")?;
        for project in closed.iter() {
            let name = project.root.file_name().unwrap_or_default();
            rows.push(Row {
                id: folder_key(&project.root),
                name: name.to_string_lossy().into_owned(),
                root: project.root.clone(),
                edits: project.edits,
                rooms: storage::known_rooms(dir, &project.root),
                general: project.root == own,
                removable: open.len() + closed.len() > 1 && project.root != own,
                mark: None,
                problem: Some(project.problem),
                moved_to: None,
            });
        }
        Ok(rows)
    }

    /// A folder that was away is looked for again, so it only has to return.
    pub(crate) async fn recheck(&self) -> Result<()> {
        for entry in self.entries()? {
            if entry.app.lock().map_err(|_| "STATE")?.folder_missing() {
                let root = entry.root.clone();
                let found = project_read(move || Ok(folder::check(&root).err())).await;
                if let Ok(problem) = found {
                    entry.app.lock().map_err(|_| "STATE")?.note_folder(problem);
                }
            }
        }
        Ok(())
    }

    pub(super) async fn list(&self, dir: &Path) -> Result<Value> {
        let rows = self.rows(dir)?;
        let rows: Vec<Row> =
            project_read(move || Ok(rows.into_iter().map(Row::look).collect())).await?;
        for entry in self.entries()? {
            if let Some(row) = rows.iter().find(|row| row.id == entry.id) {
                let mut s = entry.app.lock().map_err(|_| "STATE")?;
                s.note_folder(row.problem);
            }
        }
        Ok(json!({"projects":rows.iter().map(Row::project).collect::<Vec<_>>()}))
    }

    fn closed_index(&self, id: &str) -> Result<Option<usize>> {
        let closed = self.closed.lock().map_err(|_| "STATE")?;
        Ok(closed.iter().position(|c| folder_key(&c.root) == id))
    }

    /// Nothing may run in a project while its place in the list changes, and
    /// no room may be halfway between it and another project.
    fn quiet(&self, id: &str) -> Result<Arc<Project>> {
        let entry = self.resolve(Some(id))?;
        if entry.terminal.running() || entry.remote.active()? {
            return Err("BUSY");
        }
        for other in self.entries()? {
            let s = other.app.lock().map_err(|_| "STATE")?;
            let source = s.moving_room();
            if source.is_some() && (other.id == id || source == entry.root.to_str()) {
                return Err("BUSY");
            }
        }
        Ok(entry)
    }

    fn relocate(&self, dir: &Path, id: &str, root: &Path, edits: Option<bool>) -> Result<()> {
        let entry = self.quiet(id)?;
        if entry.root == root {
            return Ok(());
        }
        if crate::tools::home()?.starts_with(root) {
            return Err("PROJECT_OVERLAP");
        }
        let mut s = entry.app.lock().map_err(|_| "STATE")?;
        s.flush()?;
        let before = s.edits_enabled();
        let edits = edits.unwrap_or(before);
        let store = dir.join("projects").join(folder_key(root));
        grants::begin_move(dir, &entry.root, root, edits)?;
        carry(dir, &entry.root, root, before, || {
            s.adopt(root, &store, edits)
        })?;
        drop(s);
        let moved = Project::entry(entry.app.clone(), folder_key(root), root.to_owned(), store)?;
        for slot in self.list.lock().map_err(|_| "STATE")?.iter_mut() {
            if slot.id == id {
                *slot = moved.clone();
            }
        }
        self.updates.commits.send_replace(());
        Ok(())
    }

    pub(super) fn remove(&self, dir: &Path, id: &str) -> Result<()> {
        if let Some(index) = self.closed_index(id)? {
            let open = self.entries()?.len();
            let mut closed = self.closed.lock().map_err(|_| "STATE")?;
            if closed[index].root == general_root(dir)? {
                return Err("PROJECT_GENERAL");
            }
            if open + closed.len() == 1 {
                return Err("PROJECT_LAST");
            }
            grants::remove(dir, &closed[index].root)?;
            let gone = closed.remove(index);
            return storage::forget(dir, &gone.root);
        }
        let entry = self.quiet(id)?;
        if self.entries()?.len() == 1 {
            return Err("PROJECT_LAST");
        }
        if entry.root == general_root(dir)? {
            return Err("PROJECT_GENERAL");
        }
        let mut s = entry.app.lock().map_err(|_| "STATE")?;
        s.flush()?;
        grants::remove(dir, &entry.root)?;
        s.close();
        drop(s);
        self.list
            .lock()
            .map_err(|_| "STATE")?
            .retain(|other| other.id != id);
        storage::forget(dir, &entry.root)?;
        self.updates.commits.send_replace(());
        Ok(())
    }

    fn reopen(&self, dir: &Path, id: &str) -> Result<()> {
        let index = self.closed_index(id)?.ok_or("PROJECT_MISSING")?;
        let closed = self.closed.lock().map_err(|_| "STATE")?.remove(index);
        // The records may be gone with their folder. The common file or a
        // backup can still have them, and they need a place to return to.
        let store = dir.join("projects").join(id);
        let gone = matches!(store.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound);
        if gone {
            let _ = fs::DirBuilder::new().mode(0o700).create(&store);
        }
        let done = self.restore(dir, &closed.root, closed.edits);
        if gone {
            // Only an empty folder goes again.
            let _ = fs::remove_dir(&store);
        }
        done
    }

    fn mark(&self, id: &str) -> Result<Option<String>> {
        let entry = self.resolve(Some(id))?;
        let s = entry.app.lock().map_err(|_| "STATE")?;
        Ok(s.folder_mark())
    }

    /// The project whose missing folder turned up here under another name.
    #[cfg(target_os = "macos")]
    pub(super) fn turned_up(&self, root: &Path) -> Result<Option<String>> {
        let Some(mark) = folder::identity(root) else {
            return Ok(None);
        };
        for entry in self.entries()? {
            let known = entry.app.lock().map_err(|_| "STATE")?.folder_mark();
            if known.as_ref() == Some(&mark) && folder::check(&entry.root).is_err() {
                return Ok(Some(entry.id.clone()));
            }
        }
        Ok(None)
    }
}

async fn reconnect(dir: &Path, root: &Path) {
    let store = dir.join("projects").join(folder_key(root));
    crate::isolation::reconnect(root, &store).await;
}

/// The same folder under a new name keeps its permission. Any other folder
/// needs the consent of the owner.
pub(super) async fn point_to(
    projects: &Projects,
    dir: &Path,
    id: &str,
    root: &Path,
    consent: impl Future<Output = Result<bool>>,
) -> Result<()> {
    let mark = projects.mark(id)?;
    let edits = if mark.is_some() && mark == folder::identity(root) {
        None
    } else {
        Some(consent.await?)
    };
    follow(projects, dir, id, root, edits).await
}

/// The conversations go with their folder. Its permission stays as it is
/// unless a new one is given.
pub(super) async fn follow(
    projects: &Projects,
    dir: &Path,
    id: &str,
    root: &Path,
    edits: Option<bool>,
) -> Result<()> {
    studio::blocking(|| projects.relocate(dir, id, root, edits))?;
    reconnect(dir, root).await;
    projects.settle().await;
    Ok(())
}

#[cfg(target_os = "macos")]
async fn chosen() -> Result<PathBuf> {
    crate::desktop::choose_root().await
}
#[cfg(not(target_os = "macos"))]
async fn chosen() -> Result<PathBuf> {
    Err("INVALID_INPUT")
}

/// The project list of the installed host. Every answer is the fresh list.
pub(crate) async fn route(
    projects: &Arc<Projects>,
    dir: &Path,
    method: &str,
    path: &str,
    body: &Value,
) -> Option<Result<Value>> {
    let action = path.strip_prefix("/api/projects/")?;
    Some(match (method, action) {
        ("GET", "list") => projects.list(dir).await,
        ("POST", "offers") => match body["id"].as_str() {
            Some(id) => offers::find(projects, dir, id).await,
            None => Err("INVALID_INPUT"),
        },
        #[cfg(target_os = "macos")]
        ("POST", "choose") => projects.choose_installed(dir, body).await,
        ("POST", "relocate" | "remove" | "reopen") => change(projects, dir, action, body).await,
        _ => return None,
    })
}

async fn change(projects: &Projects, dir: &Path, action: &str, body: &Value) -> Result<Value> {
    let _permit = projects.changing.try_lock().map_err(|_| "BUSY")?;
    let id = body["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("INVALID_INPUT")?;
    match action {
        "relocate" => {
            let named = body.get("workspace").is_some();
            let root = if named {
                typed(&body["workspace"]).await?
            } else {
                chosen().await?
            };
            point_to(projects, dir, id, &root, consent(&root, named)).await?;
        }
        "remove" if body["confirmed"] != true => return Err("CONFIRM_REQUIRED"),
        "remove" => studio::blocking(|| projects.remove(dir, id))?,
        _ => studio::blocking(|| projects.reopen(dir, id))?,
    }
    projects.list(dir).await
}
