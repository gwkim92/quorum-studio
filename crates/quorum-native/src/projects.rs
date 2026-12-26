//! Project paths are granted by launch arguments or the native folder chooser.
//! No browser API takes a path. Every request resolves its immutable project
//! scope before handling the body, so a tab switch can never move a write.
pub(crate) mod command;
pub(crate) mod folder;
#[cfg(target_os = "macos")]
mod fresh;
pub(crate) mod offers;
mod registry;
use crate::{
    Result,
    remote::Remote,
    studio::{Shared, Studio},
    terminal::Terminal,
};
use registry::Closed;
pub(crate) use registry::route;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};
use uuid::Uuid;

pub struct Selection {
    pub root: PathBuf,
    pub data: PathBuf,
    pub edits: bool,
    pub import: Option<PathBuf>,
}
pub fn folder_key(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}
pub struct Project {
    pub app: Shared,
    pub terminal: Terminal,
    pub remote: Remote,
    id: String,
    root: PathBuf,
    data: PathBuf,
}
impl Project {
    fn entry(app: Shared, id: String, root: PathBuf, data: PathBuf) -> Result<Arc<Self>> {
        let terminal = app.lock().map_err(|_| "STATE")?.terminal.clone();
        Ok(Arc::new(Self {
            app,
            terminal,
            remote: Default::default(),
            id,
            root,
            data,
        }))
    }
}
/// One notification domain per host. Only revision hints cross project
/// boundaries; an authenticated reader always resolves its own room again.
#[derive(Default)]
pub(crate) struct Updates {
    pub(crate) commits: tokio::sync::watch::Sender<()>,
    streams: AtomicU64,
}

impl Updates {
    pub(crate) fn stream_changed(&self) {
        self.streams.fetch_add(1, Ordering::Release);
    }
    pub(crate) fn stream_revision(&self) -> u64 {
        self.streams.load(Ordering::Acquire)
    }
}

#[derive(Default)]
pub struct Projects {
    pub(crate) updates: Arc<Updates>,
    list: Mutex<Vec<Arc<Project>>>,
    closed: Mutex<Vec<Closed>>,
    /// Answers the requests that name no project while none can be opened.
    stand_in: OnceLock<registry::StandIn>,
    /// One change of the list at a time, including its dialogs.
    changing: tokio::sync::Mutex<()>,
    desktop: bool,
    persistent: bool,
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

// Resolve the nearest existing ancestor before creating a data directory.
// This catches symlinks into any of the open projects as well.
fn destination(dir: &Path) -> Result<PathBuf> {
    let mut tail = Vec::new();
    let mut base = dir.to_path_buf();
    while !base.try_exists().map_err(|_| "DATA_DIR")? {
        tail.push(base.file_name().ok_or("DATA_DIR")?.to_owned());
        base = base.parent().ok_or("DATA_DIR")?.to_owned();
    }
    let mut path = base.canonicalize().map_err(|_| "DATA_DIR")?;
    path.extend(tail.into_iter().rev());
    Ok(path)
}
impl Projects {
    pub fn new(desktop: bool) -> Self {
        Self {
            desktop,
            ..Self::default()
        }
    }
    pub fn installed() -> Self {
        Self {
            desktop: cfg!(target_os = "macos"),
            persistent: true,
            ..Self::default()
        }
    }
    pub fn activity(&self) -> Result<(usize, usize)> {
        let mut active = 0;
        let mut terminals = 0;
        for p in self.entries()? {
            active += p.app.lock().map_err(|_| "STATE")?.running_count();
            terminals += usize::from(p.terminal.running());
        }
        Ok((active, terminals))
    }
    pub fn from_args(
        data: &Path,
        roots: Vec<PathBuf>,
        edits: bool,
        import: Option<PathBuf>,
    ) -> Result<Self> {
        let projects = Self::new(false);
        let data = std::env::current_dir().map_err(|_| "DATA_DIR")?.join(data);
        let roots: Vec<_> = roots
            .into_iter()
            .map(|p| p.canonicalize().map_err(|_| "PROJECT"))
            .collect::<Result<_>>()?;
        let base = destination(&data)?;
        for (i, root) in roots.iter().enumerate() {
            if !root.is_dir() {
                return Err("PROJECT");
            }
            if overlaps(&base, root) || roots[..i].iter().any(|other| overlaps(other, root)) {
                return Err("PROJECT_OVERLAP");
            }
        }
        for (i, root) in roots.into_iter().enumerate() {
            let dir = if i == 0 {
                data.clone()
            } else {
                let group = base.join("workspaces");
                if group.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
                    return Err("DATA_DIR");
                }
                group.join(folder_key(&root))
            };
            projects.add(Selection {
                root,
                data: dir,
                edits,
                import: if i == 0 { import.clone() } else { None },
            })?;
        }
        Ok(projects)
    }
    pub fn entries(&self) -> Result<Vec<Arc<Project>>> {
        Ok(self.list.lock().map_err(|_| "STATE")?.clone())
    }
    pub fn resolve(&self, id: Option<&str>) -> Result<Arc<Project>> {
        let list = self.list.lock().map_err(|_| "STATE")?;
        match id {
            None => list
                .first()
                .or(self.stand_in.get().map(|other| &other.entry)),
            Some(id) => list.iter().find(|entry| entry.id == id),
        }
        .cloned()
        .ok_or("PROJECT_MISSING")
    }
    fn publish(&self, entry: Arc<Project>) -> Result<()> {
        entry.app.lock().map_err(|_| "STATE")?.updates = self.updates.clone();
        self.list.lock().map_err(|_| "STATE")?.push(entry);
        self.updates.commits.send_replace(());
        Ok(())
    }
    pub fn add(&self, selection: Selection) -> Result<String> {
        let root = selection.root.canonicalize().map_err(|_| "PROJECT")?;
        let data = destination(&selection.data)?;
        let open = self.entries()?;
        if let Some(entry) = open.iter().find(|entry| entry.root == root) {
            return Ok(entry.id.clone());
        }
        if !root.is_dir()
            || overlaps(&data, &root)
            || open.iter().any(|x| {
                overlaps(&root, &x.root) || overlaps(&x.data, &root) || overlaps(&x.root, &data)
            })
        {
            return Err("PROJECT_OVERLAP");
        }
        let app = Studio::open(
            &selection.data,
            &root,
            selection.edits,
            selection.import.as_deref(),
        )?;
        let id = if self.persistent {
            folder_key(&root)
        } else {
            Uuid::new_v4().simple().to_string()
        };
        self.publish(Project::entry(app, id.clone(), root, data)?)?;
        Ok(id)
    }
    /// Files that were changing when the app ended last time.
    pub(crate) async fn settle(&self) {
        for entry in self.entries().unwrap_or_default() {
            crate::studio::unfinished::settle(&entry.app).await;
            tokio::spawn(async move {
                crate::studio::catch_up(&entry.app).await;
                crate::studio::kept::tidy(&entry.app).await;
            });
        }
    }
    /// Never publish a project before both its store and grant are durable.
    pub(crate) fn connect(&self, dir: &Path, root: &Path, edits: bool) -> Result<()> {
        let new = Projects::installed();
        new.add(Selection {
            root: root.to_owned(),
            data: dir.join("projects").join(folder_key(root)),
            edits,
            import: None,
        })?;
        let entry = new.resolve(None)?;
        crate::installed::grants::add(dir, root, edits)?;
        entry.app.lock().map_err(|_| "STATE")?.attach_host(dir)?;
        self.publish(entry)
    }
    pub fn index(&self, selected: &Project) -> Result<Value> {
        let mut rows = Vec::new();
        for entry in self.entries()? {
            let mut row = entry.app.lock().map_err(|_| "STATE")?.listing();
            row["active"] = json!(selected.id == entry.id);
            row["id"] = json!(entry.id);
            row["terminalRunning"] = json!(entry.terminal.running());
            rows.push(row);
        }
        Ok(json!({"canAdd":self.desktop,"projects":rows}))
    }
    pub fn idle(&self) -> bool {
        self.entries().is_ok_and(|v| {
            v.iter()
                .all(|p| !p.terminal.running() && p.app.lock().is_ok_and(|s| s.idle()))
        })
    }
    #[cfg(target_os = "macos")]
    pub async fn choose_installed(self: &Arc<Self>, dir: &Path, body: &Value) -> Result<Value> {
        if !self.persistent {
            return Err("INVALID_INPUT");
        }
        if let Some(answer) = fresh::route(self, dir, body).await {
            return answer;
        }
        let _permit = self.changing.try_lock().map_err(|_| "BUSY")?;
        let typed = body["action"] == "register";
        let general = typed && body["workspace"] == "";
        let root = if general {
            let dir = dir.to_owned();
            tokio::task::spawn_blocking(move || registry::general(&dir))
                .await
                .map_err(|_| "STATE")??
        } else if typed {
            registry::typed(&body["workspace"]).await?
        } else if body == &json!({"action":"choose"}) {
            crate::desktop::choose_root().await?
        } else {
            return Err("INVALID_INPUT");
        };
        let open = self.entries()?;
        if open.iter().any(|p| p.root == root) {
            return Ok(if general {
                json!({"workspace":""})
            } else {
                json!({"workspace":root})
            });
        }
        if let Some(id) = self.turned_up(&root)? {
            registry::follow(self, dir, &id, &root, None).await?;
            return Ok(json!({"workspace":root}));
        }
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME")?);
        let data = dir.join("projects").join(folder_key(&root));
        if home.starts_with(&root)
            || overlaps(dir, &root)
            || !root.is_dir()
            || open.iter().any(|p| overlaps(&p.root, &root))
            || destination(&data)? != data
        {
            return Err("PROJECT_OVERLAP");
        }
        let edits = if general {
            if std::fs::read_dir(&root)
                .map_err(|_| "DATA_DIR")?
                .next()
                .is_some()
            {
                return Err("PROJECT_OVERLAP");
            }
            false
        } else {
            registry::consent(&root, typed).await?
        };
        let store = self.clone();
        let dir = dir.to_path_buf();
        tokio::task::spawn_blocking(move || {
            store.connect(&dir, &root, edits)?;
            Ok(if general {
                json!({"workspace":""})
            } else {
                json!({"workspace":root})
            })
        })
        .await
        .map_err(|_| "DATA_DIR")?
    }
    #[cfg(target_os = "macos")]
    pub async fn choose(self: &Arc<Self>, body: Value) -> Result<Value> {
        if !self.desktop || body != json!({"action":"choose"}) {
            return Err("INVALID_INPUT");
        }
        let _permit = self.changing.try_lock().map_err(|_| "BUSY")?;
        let root = crate::desktop::choose_root().await?;
        let open = self.entries()?;
        // Re-selecting an open folder must not prompt for a new grant that
        // would disagree with the access already held by the running studio.
        if let Some(entry) = open.iter().find(|p| p.root == root) {
            return Ok(json!({"id":entry.id}));
        }
        if open
            .iter()
            .any(|p| overlaps(&p.root, &root) || overlaps(&p.data, &root))
        {
            return Err("PROJECT_OVERLAP");
        }
        let selection = crate::desktop::select(root).await?;
        let store = self.clone();
        let id = tokio::task::spawn_blocking(move || store.add(selection))
            .await
            .map_err(|_| "DATA_DIR")??;
        Ok(json!({"id":id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn terminal_only_activity_marks_projects_busy_until_stopped() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("workspace");
        std::fs::create_dir(&project).unwrap();
        let projects = Projects::from_args(&root.join("state"), vec![project], true, None).unwrap();
        let entry = projects.resolve(None).unwrap();
        assert!(projects.idle());
        assert_eq!(projects.activity(), Ok((0, 0)));

        let started = entry
            .terminal
            .request(
                &entry.app,
                json!({"action":"start","confirmed":true,"command":"/bin/sleep 10"}),
            )
            .unwrap();
        let id = started["entries"][0]["id"].as_str().unwrap().to_owned();
        assert!(!projects.idle());
        assert_eq!(projects.activity(), Ok((0, 1)));

        entry
            .terminal
            .request(&entry.app, json!({"action":"stop","id":id}))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(4), async {
            while entry.terminal.running() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert!(projects.idle());
        assert_eq!(projects.activity(), Ok((0, 0)));
    }
}
