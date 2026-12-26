//! Where a project may stand by now, if its folder is gone and the system
//! does not know it under another name. A tool can make a worktree for one
//! task and remove it later, while the repository itself stands elsewhere.
//! Only the open list of projects asks for this: a look into a folder can
//! bring up a system dialog. Nothing here connects a project.
use super::{Projects, folder, overlaps, registry::general_root};
use crate::{
    Result,
    installed::grants,
    studio::classic::{devtools, project_read},
    tools,
};
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};

const SHOWN: usize = 3;
/// A common name can belong to hundreds of folders.
const NAMED: usize = 200;
const COMPARED: usize = 12;
const WAIT: Duration = Duration::from_secs(3);

/// What the records of a project say about its repository.
#[derive(Default)]
pub(crate) struct Evidence {
    pub commits: Vec<Commit>,
    /// The common folder of the repository, if the project was a worktree.
    pub repository: Option<PathBuf>,
}

/// A commit that a session of the project noted down. A short name could
/// fit another commit elsewhere, so it only counts with its subject.
pub(crate) struct Commit {
    id: String,
    subject: Option<String>,
}

impl Commit {
    pub fn read(id: &Value, subject: &Value) -> Option<Self> {
        let id = id.as_str()?;
        let subject = subject.as_str().map(|text| text.trim().to_owned());
        let full = matches!(id.len(), 40 | 64);
        let named = (7..40).contains(&id.len()) && subject.is_some();
        ((full || named) && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Self {
            id: id.to_ascii_lowercase(),
            subject: subject.filter(|_| !full),
        })
    }

    #[cfg(test)]
    pub fn id(&self) -> &str {
        &self.id
    }

    fn is(&self, id: &str, subject: &str) -> bool {
        match &self.subject {
            Some(known) => id.starts_with(&self.id) && known == subject.trim(),
            None => id == self.id,
        }
    }
}

#[derive(Default)]
struct Place {
    path: PathBuf,
    same: bool,
    /// The folder of the repository itself, not another worktree of it.
    main: bool,
    /// The repository that the project remembers, not another clone.
    remembered: bool,
    branch: Option<String>,
    /// The last commit, to compare and to show.
    time: i64,
    at: Option<String>,
}

impl Place {
    fn view(&self, home: &Path) -> Value {
        let shown = match self.path.strip_prefix(home) {
            Ok(rest) => Path::new("~").join(rest),
            Err(_) => self.path.clone(),
        };
        json!({"path":self.path,"shown":shown,"same":self.same,"branch":self.branch,"at":self.at})
    }
}

/// At most three folders, the surest first.
pub(super) async fn find(projects: &Projects, dir: &Path, id: &str) -> Result<Value> {
    let entry = projects.resolve(Some(id))?;
    let root = entry.root.clone();
    let (mark, evidence) = {
        let s = entry.app.lock().map_err(|_| "STATE")?;
        (s.folder_mark(), s.evidence())
    };
    let gone = {
        let root = root.clone();
        project_read(move || {
            let moved = || mark.and_then(|mark| folder::whereabouts(&root, &mark));
            Ok(folder::check(&root) == Err(folder::Problem::Moved) && moved().is_none())
        })
        .await?
    };
    if !gone {
        return Ok(json!({"folders":[]}));
    }
    let mut paths: Vec<_> = evidence
        .repository
        .as_deref()
        .and_then(main_folder)
        .into_iter()
        .collect();
    paths.extend(named(&root).await);
    let paths = {
        let dir = dir.to_owned();
        project_read(move || usable(&dir, &root, paths)).await?
    };
    let places = surest(compared(paths, evidence).await);
    let home = tools::home()?;
    let home = home.canonicalize().unwrap_or(home);
    Ok(json!({"folders":places.iter().map(|place| place.view(&home)).collect::<Vec<_>>()}))
}

fn surest(mut places: Vec<Place>) -> Vec<Place> {
    places.sort_by_key(|p| Reverse((p.same, p.main, p.remembered, p.time)));
    places.truncate(SHOWN);
    places
}

fn main_folder(repository: &Path) -> Option<PathBuf> {
    (repository.file_name()? == ".git").then(|| repository.parent().map(Path::to_owned))?
}

/// The folders with the name of this one that Spotlight knows. Without an
/// index, or without the program, there are none.
async fn named(root: &Path) -> Vec<PathBuf> {
    let (Some(name), Ok(program)) = (
        root.file_name().and_then(|name| name.to_str()),
        tools::locate("mdfind"),
    ) else {
        return Vec::new();
    };
    let child = Command::new(program)
        .env_clear()
        .arg("-0")
        .arg(question(name))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let Ok(mut child) = child else {
        return Vec::new();
    };
    let mut found = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = timeout(WAIT, stdout.take(512 * 1024).read_to_end(&mut found)).await;
    }
    let _ = child.kill().await;
    // The last name may be cut off.
    let whole = found.iter().rposition(|byte| *byte == 0).unwrap_or(0);
    let paths: Vec<_> = found[..whole]
        .split(|byte| *byte == 0)
        .filter_map(|path| std::str::from_utf8(path).ok())
        .map(PathBuf::from)
        .filter(|path| !passed_over(path))
        .take(NAMED)
        .collect();
    let name = name.to_owned();
    let twins = move || Ok(paths.into_iter().filter(|path| twin(path, &name)).collect());
    project_read(twins).await.unwrap_or_default()
}

/// The disk decides whether two spellings are one name.
fn twin(path: &Path, name: &str) -> bool {
    path.parent().is_some_and(|parent| {
        let mark = folder::identity(path);
        mark.is_some() && mark == folder::identity(&parent.join(name))
    })
}

fn question(name: &str) -> String {
    let mut text = String::new();
    for letter in name.chars() {
        if matches!(letter, '\\' | '"' | '\'' | '*' | '?') {
            text.push('\\');
        }
        text.push(letter);
    }
    format!("kMDItemFSName == \"{text}\" && kMDItemContentTypeTree == \"public.folder\"")
}

/// Nobody keeps a project there.
fn passed_over(path: &Path) -> bool {
    folder::discarded(path)
        || path
            .components()
            .any(|part| part.as_os_str() == "node_modules")
}

/// Real folders that the project could be connected to, each only once.
fn usable(dir: &Path, root: &Path, paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    let general = general_root(dir)?;
    let mut seen = Vec::new();
    let mut paths = grants::accepted(dir, root, paths)?;
    paths.retain(|path| {
        let text = path.to_str().unwrap_or_default();
        let mark = folder::identity(path);
        let fits = !text.is_empty()
            && text.len() <= 2500
            && !text.chars().any(char::is_control)
            && !passed_over(path)
            && !overlaps(&general, path)
            && folder::check(path).is_ok()
            && mark.is_some()
            && !seen.contains(&mark);
        seen.push(mark);
        fits
    });
    // A repository says more than any other folder of that name.
    paths.sort_by_key(|path| path.join(".git").symlink_metadata().is_err());
    paths.truncate(COMPARED);
    Ok(paths)
}

async fn compared(paths: Vec<PathBuf>, evidence: Evidence) -> Vec<Place> {
    let evidence = Arc::new(evidence);
    let end = Instant::now() + WAIT;
    let mut looks = JoinSet::new();
    for (index, path) in paths.into_iter().enumerate() {
        let evidence = evidence.clone();
        looks.spawn(async move {
            // A folder that does not answer in time has only its name.
            let place = timeout_at(end, look(&path, &evidence)).await;
            let place = place.ok().flatten().unwrap_or_default();
            (index, Place { path, ..place })
        });
    }
    let mut places = Vec::new();
    while let Some(place) = looks.join_next().await {
        places.extend(place.ok());
    }
    places.sort_by_key(|(index, _)| *index);
    places.into_iter().map(|(_, place)| place).collect()
}

async fn look(path: &Path, evidence: &Evidence) -> Option<Place> {
    if !devtools::own_repository(path).await {
        return None;
    }
    let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let (common, known, branch, last) = tokio::join!(
        answer(path, &common),
        knows(path, &evidence.commits),
        answer(path, &["symbolic-ref", "--quiet", "--short", "HEAD"]),
        answer(path, &["log", "-1", "--format=%ct %cI", "HEAD", "--"]),
    );
    let repository = evidence.repository.as_deref();
    let remembered = repository.is_some() && common.as_deref().map(Path::new) == repository;
    let last = last.as_deref().and_then(|text| text.split_once(' '));
    Some(Place {
        same: known || remembered,
        main: path.join(".git").is_dir(),
        remembered,
        branch,
        time: last
            .and_then(|(time, _)| time.parse().ok())
            .unwrap_or_default(),
        at: last.map(|(_, at)| at.to_owned()),
        ..Place::default()
    })
}

async fn answer(path: &Path, args: &[&str]) -> Option<String> {
    let (text, _) = tools::git_bytes(path, args, 64 * 1024).await.ok()?;
    let text = String::from_utf8(text).ok()?.trim_end().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Whether the repository has one of these commits.
async fn knows(path: &Path, commits: &[Commit]) -> bool {
    if commits.is_empty() {
        return false;
    }
    let names: Vec<_> = commits
        .iter()
        .map(|c| format!("{}^{{commit}}", c.id))
        .collect();
    let mut args = vec![
        "log",
        "--no-walk=unsorted",
        "--ignore-missing",
        "--format=%H%x00%s%x00",
    ];
    args.extend(names.iter().map(String::as_str));
    args.push("--");
    let text = answer(path, &args).await.unwrap_or_default();
    let fields: Vec<_> = text.split('\0').collect();
    fields.chunks_exact(2).any(|row| {
        let id = row[0].trim_start();
        commits.iter().any(|commit| commit.is(id, row[1]))
    })
}

#[cfg(test)]
mod tests;
