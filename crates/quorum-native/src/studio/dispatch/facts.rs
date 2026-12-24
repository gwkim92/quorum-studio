//! What a run really left in the project, as the host sees it and never as
//! an agent tells it: its files with line counts, and the commits that were
//! made while it was running.
use super::*;
use crate::{
    file_rule::{self, Known},
    tools::git_bytes,
};
use copies::beyond::Names;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::Duration,
};
use tokio::time::timeout;
use workflow::commit;

const WAIT: Duration = Duration::from_secs(4);
const COMMITS: usize = 20;
const FILES: usize = 250;
const LISTED: usize = 12;
const START: usize = 500;
const LEFT: usize = 1000;
const OUTPUT: u64 = 1024 * 1024;
// Past this many changed lines the text counts as rewritten.
const EDITS: usize = 1000;

#[derive(Default)]
struct Status {
    paths: Vec<String>,
    // What happened to each of them.
    kinds: Vec<&'static str>,
    // Names that no agent and no screen gets.
    protected: Vec<String>,
    // The project is only a folder of its repository. The screen cannot
    // commit there.
    nested: bool,
}

async fn status(root: &Path) -> Option<Status> {
    status_within(root, OUTPUT).await
}

/// A new folder counts by its files, or as one if they are too many. Git does
/// not enter a repository inside the project: that one has settings of its
/// own, and they can name programs.
async fn status_within(root: &Path, limit: u64) -> Option<Status> {
    let args = ["rev-parse", "--show-prefix"];
    let (above, _) = git_bytes(root, &args, OUTPUT).await.ok()?;
    let above = above.trim_ascii_end();
    let list = async |untracked| {
        let args = ["status", "--porcelain=v1", untracked, "--no-renames"];
        let args = [&args[..], &["--ignore-submodules=dirty", "-z", "--", "."]].concat();
        let (raw, truncated) = git_bytes(root, &args, limit).await.ok()?;
        (!truncated).then_some(raw)
    };
    let raw = match list("--untracked-files=all").await {
        Some(raw) => raw,
        None => list("--untracked-files=normal").await?,
    };
    let changed: Vec<_> = raw
        .split(|b| *b == 0)
        .filter_map(|row| Some((kind(row), row.get(3..)?)))
        .map(|(kind, path)| {
            // Git names them from the top of the repository.
            let path = String::from_utf8_lossy(path.strip_prefix(above).unwrap_or(path));
            (kind, path.trim_end_matches('/').to_owned())
        })
        .collect();
    let names: Vec<_> = changed.iter().map(|(_, path)| path.as_str()).collect();
    let known = history(root, "HEAD", &names).await;
    let (paths, protected): (Vec<_>, Vec<_>) = changed
        .into_iter()
        .partition(|(_, path)| file_rule::readable(path, known.has(path)));
    let (kinds, paths) = paths.into_iter().unzip();
    Some(Status {
        paths,
        kinds,
        protected: protected.into_iter().map(|(_, path)| path).collect(),
        nested: !above.is_empty(),
    })
}

/// Without an answer of Git no file counts as one that everybody has already.
async fn history(root: &Path, commit: &str, paths: &[&str]) -> Known {
    let paths = paths.iter().copied();
    Known::read(root, commit, paths).await.unwrap_or_default()
}

fn kind(row: &[u8]) -> &'static str {
    match row {
        [b'?' | b'A', ..] => "A",
        [_, b'D', ..] | [b'D', b' ', ..] => "D",
        _ => "M",
    }
}

impl Status {
    /// The ones of these files that are in no commit yet.
    fn of(&self, files: &BTreeMap<String, File>) -> Vec<String> {
        let own = self.paths.iter().filter(|path| files.contains_key(*path));
        own.take(LEFT).cloned().collect()
    }
}

/// Tell the coordinator what a commit would contain. It has no Git tool, and
/// without a repository there is nothing to say.
pub(super) async fn survey(shared: &Shared, id: &str, root: &Path, run: &Value) -> Result<()> {
    if run["classic"] != true || run["mayEdit"] != true {
        return Ok(());
    }
    let Ok(Some(status)) = timeout(WAIT, status(root)).await else {
        return Ok(());
    };
    if status.nested {
        return Ok(());
    }
    let listed = &status.paths[..status.paths.len().min(LISTED)];
    update(shared, id, |room| {
        room["nativeRun"]["uncommitted"] = json!({"count":status.paths.len(),"files":listed});
        Ok(())
    })
}

/// An empty string is a repository without a commit yet.
async fn head(root: &Path) -> String {
    let args = ["rev-parse", "--verify", "--quiet", "HEAD"];
    match git_bytes(root, &args, 128).await {
        Ok((raw, _)) => String::from_utf8_lossy(&raw).trim().to_owned(),
        Err(_) => String::new(),
    }
}

/// Remember what this attempt starts from. The files that were already
/// changed belong to the whole request and are counted once.
pub(super) async fn begin(shared: &Shared, id: &str, root: &Path, run: &Value) -> Result<()> {
    if run["classic"] != true || run["write"] != true {
        return Ok(());
    }
    let Some(status) = status(root).await else {
        return Ok(());
    };
    let head = head(root).await;
    // This count also knows the files of a repository inside the project.
    let all = crate::undo::unsaved(root).await.ok();
    update(shared, id, |room| {
        let run = &mut room["nativeRun"];
        if !run["preexisting"].is_number() {
            let own = status.paths.len() + status.protected.len();
            run["preexisting"] = json!(all.unwrap_or(own));
            run["startProtected"] = json!(status.protected.len());
            let known = Some(status.paths).filter(|paths| paths.len() <= START);
            run["startFiles"] = json!(known);
        }
        run["startHead"] = json!(head);
        Ok(())
    })
}

/// Collect the facts of a run that is about to end. They only explain the
/// result: a repository that cannot be read never changes it, and one that
/// is slow keeps it waiting for a few seconds at most.
pub(crate) async fn record(shared: &Shared, id: &str) {
    let ended = shared.lock().ok().and_then(|s| {
        let room = stored_room(&s, id).ok()?;
        let run = &room["nativeRun"];
        let matters = run["write"] == true || run["commitAsked"] == true;
        (run["classic"] == true && matters).then(|| Ended::of(&s, room, run))
    });
    let Some(ended) = ended else {
        return;
    };
    let Some(look) = ended.look(WAIT).await else {
        return;
    };
    let _ = update(shared, id, |room| {
        if room["nativeRun"]["id"] == ended.run["id"] {
            let _ = look.keep(&mut room["nativeRun"]);
        }
        Ok(())
    });
}

/// An ended run with what the host needs to look at its files.
pub(crate) struct Ended {
    main: PathBuf,
    store: PathBuf,
    run: Value,
    changes: Vec<Value>,
    // An agent of this run could make a commit, or says that it did.
    commits: bool,
}

/// What a result card shows, and the state of the files it is about.
pub(crate) struct Look {
    facts: Value,
    // Of a private copy. In the project the checkpoints list the changes.
    changes: Option<Value>,
    known: Result<()>,
}

impl Look {
    /// An error says why nobody can tell later whether the files are still
    /// the same. The list on the card is right all the same.
    pub(crate) fn keep(self, run: &mut Value) -> Result<()> {
        run["facts"] = self.facts;
        if let Some(changes) = self.changes {
            run["mergedChanges"] = changes;
        }
        self.known
    }
}

/// A slow repository or a failing Git may be fine again soon. A private copy
/// stays like this until somebody changes it.
pub(crate) const UNREADABLE: [&str; 3] = ["WORKTREE_UNSAFE", CHANGED, MISSING];
pub(crate) const MISSING: &str = "WORKTREE_MISSING";
const CHANGED: &str = "WORKTREE_CHANGED";

/// How the files of a run compare with the ones its card was about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Files {
    Same,
    Changed,
    Unknown,
}

struct Found {
    files: BTreeMap<String, File>,
    // A number is all that the screen gets of these.
    hidden: usize,
    protected: Vec<String>,
    commits: Vec<Value>,
    uncommitted: Option<usize>,
    // The files of the run that are in no commit yet.
    left: Vec<String>,
    nested: bool,
}

impl Found {
    fn shown(&self) -> Value {
        // One file under two names is one row.
        let old: BTreeSet<_> = self.files.values().filter_map(File::from).collect();
        let files = self.files.iter();
        let files: Vec<_> = files.filter(|(path, _)| !old.contains(path)).collect();
        // Only a part of a long list is kept, but its numbers are complete.
        let total = |count: fn((usize, usize)) -> usize| {
            let lines = files.iter().filter_map(|(_, file)| file.lines);
            lines.map(count).reduce(|a, b| a + b)
        };
        let mut facts = json!({"files":rows(&files),"count":files.len(),
            "added":total(|(added, _)| added),"removed":total(|(_, removed)| removed),
            "hidden":self.hidden,"commits":self.commits,"uncommitted":self.uncommitted,
            "left":self.left});
        if self.nested {
            facts["nested"] = json!(true);
        }
        facts
    }
}

async fn within<T>(wait: Duration, result: impl Future<Output = Result<T>>) -> Result<T> {
    timeout(wait, result).await.unwrap_or(Err(shown::UNKNOWN))
}

impl Ended {
    pub(crate) fn of(s: &Studio, room: &Value, run: &Value) -> Self {
        let changes = room["nativeCheckpoints"].as_array().into_iter().flatten();
        Self {
            main: s.project.clone(),
            store: s.file.clone(),
            run: run.clone(),
            changes: changes
                .filter(|c| run["batch"].is_string() && c["batch"] == run["batch"])
                .cloned()
                .collect(),
            commits: commit::permitted(run) || commit::reported(room, run),
        }
    }

    pub(crate) fn run(&self) -> &Value {
        &self.run
    }

    /// The state of the private copy that its card was about.
    pub(crate) fn tree(&self) -> Option<&str> {
        self.run["facts"]["state"]["tree"]
            .as_str()
            .or(self.run["worktree"]["reviewTree"].as_str())
    }

    fn root(&self) -> &Path {
        self.run["selectedWorktree"]
            .as_str()
            .map_or(&self.main, Path::new)
    }

    /// The result is still in its private copy only.
    fn apart(&self) -> bool {
        self.run["isolated"] == true && !self.run["merge"]["head"].is_string()
    }

    async fn seal(&self) -> Result<String> {
        let data = self.store.parent().ok_or("DATA_DIR")?;
        isolation::seal(&self.main, data, &self.run["worktree"]).await
    }

    /// Look at the files as they are now. Each part has its own limit: a slow
    /// repository may cost the state, but not the list.
    pub(crate) async fn look(&self, wait: Duration) -> Option<Look> {
        if self.run["write"] != true {
            let left = timeout(wait, uncommitted(&self.main)).await.ok()?;
            return Some(Look {
                facts: json!({"uncommitted":left}),
                changes: None,
                known: Ok(()),
            });
        }
        if self.apart() {
            let sealed = within(wait, self.seal()).await;
            return self.look_apart(wait, sealed).await;
        }
        let found = timeout(wait, self.find(None)).await.ok()?;
        let mut facts = found.shown();
        if let Some(reason) = self.unlisted() {
            facts["unlisted"] = json!(reason);
        }
        let state = within(wait, self.state(found)).await;
        facts["state"] = json!(state.as_ref().ok());
        Some(Look {
            facts,
            changes: None,
            known: state.map(drop),
        })
    }

    async fn look_apart(&self, wait: Duration, sealed: Result<String>) -> Option<Look> {
        let tree = sealed.as_ref().ok();
        let found = self.find(tree.map(String::as_str));
        let mut facts = timeout(wait, found).await.ok()?.shown();
        let mut changes = None;
        if let Some(tree) = tree {
            let mut record = self.run["worktree"].clone();
            record["reviewTree"] = json!(tree);
            changes = within(wait, isolation::changes(&self.main, &record))
                .await
                .ok();
            facts["state"] = json!({"tree":tree});
        }
        if let Some(code) = sealed.as_ref().err().and_then(|code| self.unusable(code)) {
            facts["unreadable"] = json!(code);
        }
        Some(Look {
            facts,
            changes,
            known: sealed.map(drop),
        })
    }

    /// What is wrong with the private copy itself. Its project can also be
    /// away for a while, and then nothing is known about the copy.
    fn unusable(&self, code: &'static str) -> Option<&'static str> {
        let folder = Path::new(self.run["worktree"]["path"].as_str()?);
        match code {
            MISSING if !folder.exists() => Some(MISSING),
            MISSING => self.main.is_dir().then_some(CHANGED),
            _ => UNREADABLE.contains(&code).then_some(code),
        }
    }

    async fn state(&self, found: Found) -> Result<Value> {
        let files = self.recorded().then(|| found.files.into_keys().collect());
        let mut state = shown::state(self.root(), files, found.protected).await?;
        let lost = self.lost().await?;
        if lost.is_string() {
            state["lost"] = lost;
        }
        Ok(state)
    }

    /// The files that have no version to go back to, as far as they have names.
    /// They are compared like the ones that nobody may read. Where Git does not
    /// look, a program of the user may write again and again.
    async fn lost(&self) -> Result<Value> {
        let lost = Names::lost(&self.run, &[]);
        let rows = lost.rows().iter().filter(|row| row["aside"] != true);
        let names = rows.filter_map(|row| row["path"].as_str());
        let names = names.map(str::to_owned).collect();
        let mut state = shown::state(self.root(), Some(Vec::new()), names).await?;
        Ok(state["protected"].take())
    }

    pub(crate) async fn compare(&self) -> Result<Files> {
        let same = if self.apart() {
            let Some(tree) = self.tree() else {
                return Ok(Files::Unknown);
            };
            self.seal().await? == tree
        } else {
            let mut seen = self.run["facts"]["state"].clone();
            let files = seen.get_mut("files").and_then(Value::as_object_mut);
            let files: Option<Vec<_>> = files.map(|files| {
                files.retain(|path, _| !self.undone(path));
                files.keys().cloned().collect()
            });
            if files.is_none() && !seen["all"].is_string() {
                return Ok(Files::Unknown);
            }
            let protected = if !seen["protected"].is_string() {
                Vec::new()
            } else if self.run["isolated"] == true {
                self.find(None).await.protected
            } else {
                status(self.root()).await.ok_or(shown::UNKNOWN)?.protected
            };
            let mut now = shown::state(self.root(), files, protected).await?;
            // An older card does not say anything about these.
            if seen["lost"].is_string() {
                now["lost"] = self.lost().await?;
            }
            now == seen
        };
        Ok(if same { Files::Same } else { Files::Changed })
    }

    /// Every edit in the project left a list of its files. Those of a private
    /// copy are known from its tree.
    fn recorded(&self) -> bool {
        let listed = |step: &Value| {
            step["changed"] == true && matches!(step["undo"].as_str(), Some("ready" | "partial"))
        };
        let mut steps = self.run["steps"].as_array().into_iter().flatten();
        // A long list has no names at its end, and a repository that Git cannot
        // read has only one for all of its files.
        let lost = Names::lost(&self.run, &[]);
        let mut rows = lost.rows().iter();
        let named =
            lost.count() == lost.rows().len() && rows.all(|row| row["reason"] != "repository");
        self.run["isolated"] == true
            || named
                && steps
                    .all(|step| step["write"] != true || step["changed"] == false || listed(step))
    }

    /// Why an edit in the project left no list of its files. A folder without
    /// Git never has one.
    fn unlisted(&self) -> Option<&str> {
        self.run["startHead"].as_str()?;
        let mut steps = self.run["steps"].as_array().into_iter().flatten();
        steps.find_map(|step| {
            let edited = step["write"] == true && step["changed"] != false;
            let undo = step["undo"].as_str().filter(|_| edited)?;
            (!matches!(undo, "ready" | "partial")).then_some(undo)
        })
    }

    fn undone(&self, path: &str) -> bool {
        let changes = self.changes.iter().filter_map(|c| c["changes"].as_array());
        changes
            .flatten()
            .any(|f| f["path"] == path && f["undone"] == true)
    }

    /// `sealed` is the present state of a private copy. Without it, the one
    /// of its last review is what there is to see.
    async fn find(&self, sealed: Option<&str>) -> Found {
        if self.run["isolated"] == true {
            let review = self.run["worktree"]["reviewTree"].as_str();
            self.in_copy(sealed.or(review)).await
        } else {
            self.in_place().await
        }
    }

    async fn in_place(&self) -> Found {
        let (run, root) = (&self.run, self.root());
        let (store, changes) = (self.store.clone(), self.changes.clone());
        let own = tokio::task::spawn_blocking(move || own_files(&store, &changes)).await;
        let mut files = own.unwrap_or_default();
        let now = status(root).await;
        if let (Some(now), Some(_)) = (&now, self.unlisted()) {
            files.extend(self.appeared(now, &files));
        }
        let new = if self.commits {
            let new = commits(root, run, None).await;
            if !new.is_empty() {
                // A commit moves HEAD, and the step has no checkpoint for it.
                let start = run["startHead"].as_str().unwrap_or_default();
                let own = std::mem::take(&mut files);
                files = numstat(root, base(start), "HEAD").await;
                files.extend(own);
            }
            new
        } else {
            // The user made it. It belongs to this run if it holds the work
            // of the run.
            commits(root, run, Some(&files)).await
        };
        let uncommitted = now.as_ref().map(|s| s.paths.len());
        let left = now.as_ref().map_or_else(Vec::new, |s| s.of(&files));
        let Status {
            mut protected,
            nested,
            ..
        } = now.unwrap_or_default();
        let before = run["startProtected"].as_u64().unwrap_or_default() as usize;
        let fresh = protected.len().saturating_sub(before);
        // The names of the files without a version to go back to. Git can show
        // one of them as well, and a commit puts it into the list.
        let lost = Names::lost(run, &[]);
        let named = |path: &&String| lost.rows().iter().any(|row| row["path"] == **path);
        let shown = |row: &&Value| row["path"].as_str().is_some_and(|p| files.contains_key(p));
        let hidden = lost.count() - lost.rows().iter().filter(shown).count()
            + fresh.saturating_sub(protected.iter().filter(named).count());
        // The others were like this before the run.
        if fresh == 0 {
            protected.clear();
        }
        Found {
            files,
            hidden,
            protected,
            commits: merged(&run["facts"]["commits"], new),
            uncommitted,
            left,
            nested,
        }
    }

    /// The files that changed since the run began, whoever did it. This is
    /// all there is to see if an edit could not be recorded.
    fn appeared(&self, now: &Status, known: &BTreeMap<String, File>) -> Vec<(String, File)> {
        let Some(before) = self.run["startFiles"].as_array() else {
            return Vec::new();
        };
        now.paths
            .iter()
            .zip(&now.kinds)
            .filter(|(path, _)| !known.contains_key(*path) && !before.iter().any(|f| f == *path))
            .map(|(path, status)| (path.clone(), File::new(status)))
            .collect()
    }

    async fn in_copy(&self, tree: Option<&str>) -> Found {
        let run = &self.run;
        let files = match (run["worktree"]["base"].as_str(), tree) {
            (Some(base), Some(tree)) => numstat(&self.main, base, tree).await,
            _ => BTreeMap::new(),
        };
        let base = run["worktree"]["base"].as_str().unwrap_or_default();
        let names: Vec<_> = files.keys().map(String::as_str).collect();
        let known = history(&self.main, base, &names).await;
        let (mut files, protected): (BTreeMap<_, _>, BTreeMap<_, _>) = files
            .into_iter()
            .partition(|(path, _)| file_rule::readable(path, known.has(path)));
        // What nobody shows is not named as the old name of another file.
        for file in files.values_mut() {
            if file.from().is_some_and(|from| protected.contains_key(from)) {
                *file = File::new("A");
            }
        }
        let mut new = Vec::new();
        let mut now = None;
        if run["merge"]["changed"] == true {
            // A patch leaves the branch where it was.
            if run["merge"]["patched"] == true {
                now = status(&self.main).await;
            } else if let Some(head) = run["merge"]["head"].as_str() {
                new = log(&self.main, &["--max-count=1", head], &[]).await;
            }
        }
        Found {
            hidden: protected.len(),
            protected: protected.into_keys().collect(),
            commits: merged(&run["facts"]["commits"], new),
            uncommitted: now.as_ref().map(|s| s.paths.len()),
            left: now.map_or_else(Vec::new, |s| s.of(&files)),
            files,
            nested: false,
        }
    }
}

async fn uncommitted(root: &Path) -> Option<usize> {
    status(root).await.map(|s| s.paths.len())
}

// Git's name for "nothing", used to compare with the first commit.
fn base(head: &str) -> &str {
    if head.is_empty() {
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    } else {
        head
    }
}

/// The commits since the run began, or those of them that hold these files.
async fn commits(root: &Path, run: &Value, of: Option<&BTreeMap<String, File>>) -> Vec<Value> {
    let Some(start) = run["startHead"].as_str() else {
        return Vec::new();
    };
    if of.is_some_and(BTreeMap::is_empty) {
        return Vec::new();
    }
    let now = head(root).await;
    if now.is_empty() || now == start {
        return Vec::new();
    }
    let range = if start.is_empty() {
        "HEAD".to_owned()
    } else {
        format!("{start}..HEAD")
    };
    // A pull or another branch can bring in older work of other people.
    let since = format!("--since={}", run["startedAt"].as_str().unwrap_or_default());
    let max = format!("--max-count={COMMITS}");
    let of = of.into_iter().flat_map(BTreeMap::keys).take(FILES);
    let of: Vec<_> = of.map(String::as_str).collect();
    log(root, &[&max, &since, &range], &of).await
}

async fn log(root: &Path, select: &[&str], of: &[&str]) -> Vec<Value> {
    let mut args = vec!["--literal-pathspecs", "log", "--no-show-signature"];
    args.push("--format=%h%x00%s%x00");
    args.extend_from_slice(select);
    args.push("--");
    args.extend_from_slice(of);
    let Ok((raw, _)) = git_bytes(root, &args, 64 * 1024).await else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&raw);
    let fields: Vec<_> = text.split('\0').map(str::trim).collect();
    fields
        .chunks_exact(2)
        .map(|row| json!({"sha":row[0],"subject":row[1]}))
        .collect()
}

fn merged(earlier: &Value, mut new: Vec<Value>) -> Vec<Value> {
    for old in earlier.as_array().into_iter().flatten() {
        if !new.iter().any(|c| c["sha"] == old["sha"]) {
            new.push(old.clone());
        }
    }
    new.truncate(COMMITS);
    new
}

struct File {
    status: &'static str,
    lines: Option<(usize, usize)>,
    /// The name it had before, and whether that is all that is different.
    /// The file under the old name stays in the list of its own.
    from: Option<(String, bool)>,
}

impl File {
    fn new(status: &'static str) -> Self {
        Self {
            status,
            lines: None,
            from: None,
        }
    }

    fn from(&self) -> Option<&String> {
        self.from.as_ref().map(|(path, _)| path)
    }
}

fn rows(files: &[(&String, &File)]) -> Vec<Value> {
    files
        .iter()
        .take(FILES)
        .map(|(path, file)| {
            let mut row = json!({"path":path,"status":file.status});
            if let Some((from, same)) = &file.from {
                row["renamedFrom"] = json!(from);
                row["same"] = json!(same);
            }
            if let Some((added, removed)) = file.lines {
                row["added"] = json!(added);
                row["removed"] = json!(removed);
            }
            row
        })
        .collect()
}

async fn numstat(root: &Path, base: &str, tree: &str) -> BTreeMap<String, File> {
    let read = async |format: &str| {
        let args = [
            "diff",
            "--relative",
            // The same share as in undo::renames.
            "--find-renames=60%",
            "--no-ext-diff",
            "--no-textconv",
            "--submodule=short",
            format,
            "-z",
            base,
            tree,
            "--",
        ];
        let (raw, truncated) = git_bytes(root, &args, OUTPUT).await.ok()?;
        (!truncated).then(|| String::from_utf8_lossy(&raw).into_owned())
    };
    let (Some(names), Some(counts)) = (read("--name-status").await, read("--numstat").await) else {
        return BTreeMap::new();
    };
    let mut files = BTreeMap::new();
    let mut fields = names.split_terminator('\0');
    while let (Some(kind), Some(path)) = (fields.next(), fields.next()) {
        if let Some(score) = kind.strip_prefix('R') {
            let Some(new) = fields.next() else { break };
            let mut file = File::new("R");
            file.from = Some((path.to_owned(), score == "100"));
            files.insert(path.to_owned(), File::new("D"));
            files.insert(new.to_owned(), file);
            continue;
        }
        let status = match kind {
            "A" => "A",
            "D" => "D",
            _ => "M",
        };
        files.insert(path.to_owned(), File::new(status));
    }
    let mut counts = counts.split_terminator('\0');
    while let Some(row) = counts.next() {
        let mut parts = row.splitn(3, '\t');
        let mut count = || parts.next().and_then(|n| n.parse().ok());
        let (added, removed) = (count(), count());
        let path = match parts.next() {
            // Both names of a renamed file follow on their own.
            Some("") => counts.nth(1),
            path => path,
        };
        if let Some(file) = path.and_then(|path| files.get_mut(path)) {
            file.lines = added.zip(removed);
        }
    }
    files
}

// Compare the first stored text of a file with the last one, so that several
// steps and attempts add up to what the user sees.
fn own_files(store: &Path, checkpoints: &[Value]) -> BTreeMap<String, File> {
    let mut texts: BTreeMap<String, (Option<String>, String)> = BTreeMap::new();
    let mut files = BTreeMap::new();
    // Newest first in the room, so walk back to the oldest text.
    for record in checkpoints {
        let changes = record["changes"].as_array().map_or(&[][..], Vec::as_slice);
        let mut open = Vec::new();
        for (index, change) in changes.iter().enumerate() {
            let Some(path) = change["path"].as_str() else {
                continue;
            };
            // The record says whether the history had the file. An older one
            // does not, and only a name leaves here.
            let known = change["known"] != false;
            if change["undone"] == true || !file_rule::readable(path, known) {
                continue;
            }
            open.push(index);
            let status = match change["kind"].as_str() {
                Some("add") => "A",
                Some("delete") => "D",
                _ => "M",
            };
            files
                .entry(path.to_owned())
                .and_modify(|f: &mut File| f.status = joined(status, f.status))
                .or_insert(File::new(status));
        }
        for (path, before, after) in undo::review_files(store, record, &open).unwrap_or_default() {
            texts
                .entry(path)
                .and_modify(|(first, _)| *first = Some(before.clone()))
                .or_insert((Some(before), after));
        }
    }
    for (path, (before, after)) in &texts {
        if let (Some(file), Some(before)) = (files.get_mut(path), before) {
            file.lines = Some(line_counts(before, after));
        }
    }
    let (mut gone, mut new) = (Vec::new(), Vec::new());
    for (path, (before, after)) in &texts {
        match (files.get(path).map(|file| file.status), before) {
            (Some("D"), Some(before)) => gone.push((path.as_str(), before.as_bytes())),
            (Some("A"), _) => new.push((path.as_str(), after.as_bytes())),
            _ => {}
        }
    }
    for (i, j, same) in undo::renames(&gone, &new) {
        let (old, new) = (gone[i].0, new[j].0);
        if let (Some(file), Some((Some(before), _))) = (files.get_mut(new), texts.get(old)) {
            file.status = "R";
            file.from = Some((old.to_owned(), same));
            file.lines = Some(line_counts(before, &texts[new].1));
        }
    }
    files
}

fn joined(older: &'static str, newer: &'static str) -> &'static str {
    match (older, newer) {
        ("A", "M") => "A",
        ("D", "A") => "M",
        (_, newer) => newer,
    }
}

/// Added and removed lines, as a diff of both texts would count them.
fn line_counts(before: &str, after: &str) -> (usize, usize) {
    let old: Vec<_> = before.split_inclusive('\n').collect();
    let new: Vec<_> = after.split_inclusive('\n').collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[start..], &new[start..]);
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (&old[..old.len() - end], &new[..new.len() - end]);
    match distance(old, new) {
        Some(d) => (
            (d + new.len() - old.len()) / 2,
            (d + old.len() - new.len()) / 2,
        ),
        None => (new.len(), old.len()),
    }
}

// The length of the shortest edit script (Myers).
fn distance(old: &[&str], new: &[&str]) -> Option<usize> {
    let (n, m) = (old.len() as isize, new.len() as isize);
    let max = EDITS.min(old.len() + new.len()) as isize;
    let middle = max + 1;
    let mut furthest = vec![0isize; (2 * middle + 1) as usize];
    for d in 0..=max {
        for k in (-d..=d).step_by(2) {
            let at = (k + middle) as usize;
            let down = k == -d || k != d && furthest[at - 1] < furthest[at + 1];
            let mut x = if down {
                furthest[at + 1]
            } else {
                furthest[at - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            furthest[at] = x;
            if x >= n && y >= m {
                return Some(d as usize);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository() -> (tempfile::TempDir, impl Fn(&[&str])) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let git = move |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
            let mut git = std::process::Command::new("git");
            let done = git.current_dir(&root).args(who).args(args).output();
            assert!(done.unwrap().status.success(), "{args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.path().join("a.txt"), "one\ntwo\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "first"]);
        (dir, git)
    }

    fn ended(root: &Path, run: Value) -> Ended {
        Ended {
            main: root.to_owned(),
            store: root.join("store.json"),
            commits: commit::permitted(&run),
            run,
            changes: Vec::new(),
        }
    }

    async fn facts(root: &Path, run: &Value) -> Value {
        let mut facts = ended(root, run.clone()).look(WAIT).await.unwrap().facts;
        facts.as_object_mut().unwrap().shift_remove("state");
        facts
    }

    #[tokio::test]
    async fn a_repository_inside_the_project_starts_nothing() {
        let (dir, git) = repository();
        let root = dir.path();
        let (file, mark) = (root.join("inner/f.txt"), root.join(".git/started"));
        git(&["init", "-q", "inner"]);
        std::fs::write(root.join("inner/.gitattributes"), "*.txt filter=x\n").unwrap();
        std::fs::write(&file, "one\n").unwrap();
        git(&["-C", "inner", "add", "."]);
        git(&["-C", "inner", "commit", "-qm", "inner"]);
        git(&["add", "inner"]);
        git(&["commit", "-qm", "second"]);
        let program = format!("touch '{}'; cat", mark.display());
        git(&["-C", "inner", "config", "filter.x.clean", &program]);
        // Git reads a file of the same size only if its time is another one.
        std::fs::write(&file, "two\n").unwrap();
        let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        let file = std::fs::File::options().write(true).open(file).unwrap();
        file.set_modified(hour_ago).unwrap();
        git(&["status"]);
        assert!(mark.exists(), "the program is there");
        std::fs::remove_file(&mark).unwrap();
        assert!(status(root).await.unwrap().paths.is_empty());
        assert!(!mark.exists());
        // A commit in there still shows as one change of the project.
        git(&["-C", "inner", "commit", "-qam", "next"]);
        std::fs::remove_file(&mark).unwrap();
        assert_eq!(status(root).await.unwrap().paths, ["inner"]);
        git(&["config", "diff.submodule", "diff"]);
        git(&["add", "inner"]);
        git(&["commit", "-qm", "third"]);
        let _ = std::fs::remove_file(&mark);
        let files = numstat(root, "HEAD~1", "HEAD").await;
        assert_eq!(files.keys().collect::<Vec<_>>(), ["inner"]);
        assert!(!mark.exists());
    }

    #[tokio::test]
    async fn the_repository_says_which_commits_a_run_made_and_what_is_left() {
        let (dir, git) = repository();
        let root = dir.path();
        std::fs::write(root.join("a.txt"), "one\nthree\nfour\n").unwrap();
        std::fs::write(root.join(".env"), "SECRET=1\n").unwrap();
        let mut run = json!({"write":true,"startHead":head(root).await,"startProtected":0,
            "startedAt":"2020-01-01T00:00:00Z","nativeAccess":{"fullAccess":true},
            "steps":[{"role":"work","write":true}]});
        let first = facts(root, &run).await;
        assert_eq!(first["commits"], json!([]));
        assert_eq!(
            (&first["uncommitted"], &first["hidden"]),
            (&json!(1), &json!(1))
        );
        git(&["commit", "-qam", "second"]);
        let second = facts(root, &run).await;
        assert_eq!(second["commits"][0]["subject"], "second");
        assert_eq!(second["uncommitted"], 0);
        let file = json!([{"path":"a.txt","status":"M","added":2,"removed":1}]);
        assert_eq!(second["files"], file);
        // An answer has no files of its own, only something to commit.
        std::fs::write(root.join("b.txt"), "new\n").unwrap();
        run["write"] = json!(false);
        assert_eq!(facts(root, &run).await, json!({"uncommitted":1}));
        let outside = tempfile::tempdir().unwrap();
        assert!(facts(outside.path(), &run).await["uncommitted"].is_null());
    }

    #[tokio::test]
    async fn a_new_folder_counts_by_its_files() {
        let (dir, _git) = repository();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        for file in ["src/a.js", "src/b.js", "src/.env"] {
            std::fs::write(root.join(file), "new\n").unwrap();
        }
        let run = json!({"write":true,"startHead":head(root).await,"startProtected":0});
        let facts = facts(root, &run).await;
        assert_eq!(
            (&facts["uncommitted"], &facts["hidden"]),
            (&json!(2), &json!(1))
        );
        // Such as installed packages that nobody told Git to ignore.
        assert_eq!(status_within(root, 20).await.unwrap().paths, ["src"]);
        assert!(status_within(root, 5).await.is_none());
    }

    #[tokio::test]
    async fn a_name_that_can_hold_a_login_is_listed_only_if_the_history_has_it() {
        let (dir, git) = repository();
        let root = dir.path().join("app");
        std::fs::create_dir(&root).unwrap();
        let write = |file: &str, text: &str| std::fs::write(root.join(file), text).unwrap();
        write(".npmrc", "engine-strict=true\n");
        git(&["add", "."]);
        git(&["commit", "-qm", "second"]);
        write(".npmrc", "engine-strict=false\n");
        write("prod.tfvars", "password=1\n");
        let run = json!({"write":true,"startHead":head(&root).await,"startProtected":0});
        let now = status(&root).await.unwrap();
        assert_eq!(now.paths, [".npmrc"]);
        assert_eq!(now.protected, ["prod.tfvars"]);
        // Staged is not committed yet.
        git(&["add", "."]);
        let facts = facts(&root, &run).await;
        assert_eq!(
            (&facts["uncommitted"], &facts["hidden"]),
            (&json!(1), &json!(1))
        );

        // The same in a private copy, where its first commit is the history.
        let copy = |base: String| {
            let run = json!({"write":true,"isolated":true,"steps":[],
                "worktree":{"base":base,"reviewTree":"HEAD"}});
            ended(&root, run)
        };
        let base = head(&root).await;
        git(&["commit", "-qm", "third"]);
        let found = copy(base).find(None).await;
        assert_eq!(found.files.keys().collect::<Vec<_>>(), [".npmrc"]);
        assert_eq!(found.protected, ["prod.tfvars"]);

        // Another name for a hidden file does not tell where it came from.
        write(".env", "one\ntwo\nthree\n");
        git(&["add", "-f", "."]);
        git(&["commit", "-qm", "fourth"]);
        let base = head(&root).await;
        git(&["mv", "app/.env", "app/settings.txt"]);
        git(&["commit", "-qm", "fifth"]);
        let found = copy(base).find(None).await;
        assert_eq!(
            found.shown()["files"],
            json!([{"path":"settings.txt","status":"A"}])
        );
        assert_eq!(found.protected, [".env"]);
    }

    #[tokio::test]
    async fn a_file_with_another_name_is_one_file() {
        let (dir, git) = repository();
        let root = dir.path();
        let write = |file: &str, text: &str| std::fs::write(root.join(file), text).unwrap();
        write("same.txt", "one\ntwo\nthree\n");
        write("near.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n");
        git(&["add", "."]);
        git(&["commit", "-qm", "second"]);
        let run = json!({"write":true,"startHead":head(root).await,"startedAt":"2020-01-01T00:00:00Z",
            "nativeAccess":{"fullAccess":true},"steps":[{"role":"work","write":true}]});
        git(&["mv", "same.txt", "same-2.txt"]);
        git(&["mv", "near.txt", "near-2.txt"]);
        write("near-2.txt", "1\n2\n3\n4\nfive\n6\n7\n8\n9\n");
        git(&["commit", "-qam", "third"]);
        let facts = facts(root, &run).await;
        assert_eq!(
            facts["files"],
            json!([
                {"path":"near-2.txt","status":"R","renamedFrom":"near.txt","same":false,"added":1,"removed":1},
                {"path":"same-2.txt","status":"R","renamedFrom":"same.txt","same":true,"added":0,"removed":0}])
        );
        assert_eq!((&facts["count"], &facts["added"]), (&json!(2), &json!(1)));
    }

    #[tokio::test]
    async fn a_project_in_a_folder_of_its_repository_lists_its_own_files() {
        let (dir, git) = repository();
        // The folders above it say nothing about the files of the project.
        let root = dir.path().join(".work/app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("b.txt"), "one\n").unwrap();
        std::fs::write(dir.path().join("a.txt"), "other\n").unwrap();
        let run = json!({"write":true,"startHead":head(&root).await,
            "startedAt":"2020-01-01T00:00:00Z","nativeAccess":{"fullAccess":true},
            "steps":[{"role":"work","write":true}]});
        git(&["add", "."]);
        git(&["commit", "-qm", "both"]);
        let own = json!([{"path":"b.txt","status":"A","added":1,"removed":0}]);
        assert_eq!(facts(&root, &run).await["files"], own);
        for file in ["c.txt", ".env"] {
            std::fs::write(root.join(file), "new\n").unwrap();
        }
        let now = status(&root).await.unwrap();
        assert_eq!(
            (now.paths, now.protected),
            (vec!["c.txt".into()], vec![".env".into()])
        );
        let facts = facts(&root, &run).await;
        assert_eq!(
            (&facts["uncommitted"], &facts["nested"]),
            (&json!(1), &json!(true))
        );
    }

    fn names(facts: &Value) -> Vec<&str> {
        let files = facts["files"].as_array().unwrap().iter();
        files.map(|f| f["path"].as_str().unwrap()).collect()
    }

    #[tokio::test]
    async fn totals_cover_the_files_that_the_list_leaves_out() {
        let (dir, git) = repository();
        let root = dir.path();
        let run = json!({"write":true,"startHead":head(root).await,"startedAt":"2020-01-01T00:00:00Z",
            "nativeAccess":{"fullAccess":true},"steps":[{"role":"work","write":true}]});
        for i in 0..FILES + 10 {
            std::fs::write(root.join(format!("f{i}.txt")), "new\n").unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-qm", "many"]);
        let facts = facts(root, &run).await;
        assert_eq!(names(&facts).len(), FILES);
        let totals = json!([facts["count"], facts["added"], facts["removed"]]);
        assert_eq!(totals, json!([FILES + 10, FILES + 10, 0]));
    }

    #[tokio::test]
    async fn what_the_user_does_in_git_meanwhile_is_not_the_work_of_the_run() {
        let (dir, git) = repository();
        let root = dir.path();
        std::fs::write(root.join("old.txt"), "before the run\n").unwrap();
        let mut run = json!({"write":true,"startHead":head(root).await,"startFiles":["old.txt"],
            "startedAt":"2020-01-01T00:00:00Z","nativeAccess":{"fullAccess":false},
            "steps":[{"role":"work","write":true,"status":"done","undo":"UNDO_GIT_CHANGED"}]});
        // A commit during the edit, so that no step has a record of it.
        std::fs::write(root.join("a.txt"), "of the run\n").unwrap();
        std::fs::write(root.join("README.md"), "mine\n").unwrap();
        git(&["add", "README.md"]);
        git(&["commit", "-qm", "mine"]);
        let now = facts(root, &run).await;
        assert_eq!(now["commits"], json!([]));
        assert_eq!(names(&now), ["a.txt"]);
        assert_eq!(
            (&now["added"], &now["unlisted"]),
            (&Value::Null, &json!("UNDO_GIT_CHANGED"))
        );
        assert_eq!(now["left"], json!(["a.txt"]));
        // One that holds the work of the run belongs to it, whoever made it.
        git(&["commit", "-qam", "both"]);
        run["steps"][0]["undo"] = json!("ready");
        let mut recorded = ended(root, run.clone());
        recorded.changes =
            vec![json!({"changes":[{"path":"a.txt","kind":"modify","undone":false}]})];
        let now = recorded.look(WAIT).await.unwrap().facts;
        let subjects = |facts: &Value| {
            let commits = facts["commits"].as_array().unwrap().clone();
            commits
                .iter()
                .map(|c| c["subject"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(subjects(&now), ["both"]);
        assert_eq!((names(&now), &now["left"]), (vec!["a.txt"], &json!([])));
        // Neither the right to commit nor a report of one is a coincidence.
        recorded.commits = true;
        let all = recorded.look(WAIT).await.unwrap().facts;
        assert_eq!(subjects(&all), ["both", "mine"]);
        run["nativeAccess"] = json!({"fullAccess":true});
        let now = facts(root, &run).await;
        assert_eq!(subjects(&now), ["both", "mine"]);
        assert_eq!(names(&now), ["README.md", "a.txt"]);
    }

    #[test]
    fn line_counts_match_a_diff_and_stay_bounded() {
        let count = line_counts;
        assert_eq!(count("a\nb\nc\n", "a\nb\nc\n"), (0, 0));
        assert_eq!(count("", "a\nb\n"), (2, 0));
        assert_eq!(count("a\nb\n", ""), (0, 2));
        assert_eq!(count("a\nb\nc\n", "a\nx\nc\n"), (1, 1));
        assert_eq!(count("a\nb\nc\nd\n", "b\nc\nd\ne\nf\n"), (2, 1));
        // The last line lost its line break, so it is a different line.
        assert_eq!(count("a\nb\n", "a\nb"), (1, 1));
        let long = |c: &str| {
            (0..EDITS + 5)
                .map(|i| format!("{c}{i}\n"))
                .collect::<String>()
        };
        assert_eq!(count(&long("a"), &long("b")), (EDITS + 5, EDITS + 5));
    }

    #[test]
    fn a_status_covers_all_steps_that_touched_the_file() {
        assert_eq!(joined("A", "M"), "A");
        assert_eq!(joined("M", "D"), "D");
        assert_eq!(joined("D", "A"), "M");
    }

    #[test]
    fn earlier_attempts_keep_their_commits_once() {
        let old = json!([{"sha":"a","subject":"one"},{"sha":"b","subject":"two"}]);
        let all = merged(
            &old,
            vec![
                json!({"sha":"b","subject":"two"}),
                json!({"sha":"c","subject":"three"}),
            ],
        );
        let shas: Vec<_> = all.iter().map(|c| c["sha"].as_str().unwrap()).collect();
        assert_eq!(shas, ["b", "c", "a"]);
    }
}
