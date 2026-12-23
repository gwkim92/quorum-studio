//! What a writing step started from and what it left behind. Only bytes
//! count: a commit, a staged file or another branch in between never hides
//! which files the step changed.
use super::*;
use crate::file_rule::{self, Reason};
use std::path::PathBuf;

const MAX_FILES: usize = 20_000;
const MAX_CHANGES: usize = 250;
const MAX_NAMES: usize = 50;
const LIMIT: &str = "UNDO_LIMIT";

async fn git(project: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let (data, truncated) = git_bytes(project, args, 8 * 1024 * 1024).await?;
    if truncated {
        return Err(LIMIT);
    }
    Ok(data)
}

/// The commit, branch and index at one moment. `key` also proves later that
/// nothing in Git moved since then.
struct Position {
    key: String,
    head: String,
    reflog: Option<(PathBuf, u64)>,
}

impl Position {
    async fn read(project: &Path) -> Result<Self> {
        let (head, branch) = match git(project, &["rev-parse", "--verify", "HEAD"]).await {
            Ok(head) => (
                head,
                git(project, &["rev-parse", "--abbrev-ref", "HEAD"]).await?,
            ),
            // A new repository has a branch but no commit yet.
            Err(_) => (
                Vec::new(),
                git(project, &["symbolic-ref", "--short", "HEAD"]).await?,
            ),
        };
        let index = git(project, &["ls-files", "--stage", "-z", "--", "."]).await?;
        let key = Sha256::new()
            .chain_update(&head)
            .chain_update(branch)
            .chain_update(index)
            .finalize();
        let log = git(
            project,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "logs/HEAD",
            ],
        )
        .await?;
        let log = PathBuf::from(String::from_utf8_lossy(&log).trim_end());
        Ok(Self {
            key: format!("{key:x}"),
            head: String::from_utf8_lossy(&head).trim_end().to_owned(),
            reflog: log.metadata().ok().map(|meta| (log, meta.len())),
        })
    }
}

/// The digest and the commit an undo compares with.
pub(super) async fn position(project: &Path) -> Result<(String, String)> {
    let now = Position::read(project).await?;
    Ok((now.key, now.head))
}

#[derive(PartialEq)]
struct Stat {
    regular: bool,
    place: (i32, u64, u16),
    size: i64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stat {
    // Metadata only. Never follow a link or open a file that stays out.
    fn read(project: &Path, path: &str) -> Option<Self> {
        let (dir, name) = parent_no_links(project, path).ok()?;
        let st = fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).ok()?;
        Some(Self {
            regular: SFlag::from_bits_truncate(st.st_mode) == SFlag::S_IFREG && st.st_nlink == 1,
            place: (st.st_dev, st.st_ino, st.st_mode),
            size: st.st_size,
            modified: (st.st_mtime, st.st_mtime_nsec),
            changed: (st.st_ctime, st.st_ctime_nsec),
        })
    }
}

#[derive(PartialEq)]
struct Skipped {
    reason: Reason,
    stat: Option<Stat>,
}

pub struct Snapshot {
    position: Position,
    files: BTreeMap<String, Option<Image>>,
    skipped: BTreeMap<String, Skipped>,
    /// Ignored entries. A secret among them keeps its metadata, because an
    /// overwritten `.env` is a loss that Git will not show.
    ignored: BTreeMap<String, Option<Stat>>,
    /// Files that differ from the commit, including new ones.
    edited: BTreeSet<String>,
}

impl Snapshot {
    /// Whether every file that stays out can still be compared by metadata.
    pub(crate) fn complete(&self) -> bool {
        self.skipped.len() <= MAX_FILES
            && self
                .skipped
                .values()
                .all(|file| file.stat.as_ref().is_some_and(|stat| stat.regular))
    }

    fn unchanged(&self, after: &Self) -> bool {
        self.complete()
            && self.position.key == after.position.key
            && self.skipped == after.skipped
            && self.files == after.files
            && self.ignored == after.ignored
    }

    fn covers(&self, name: &str) -> bool {
        Path::new(name)
            .ancestors()
            .filter_map(Path::to_str)
            .any(|path| self.ignored.contains_key(path))
    }
}

fn priority(name: &str) -> u8 {
    let ext = Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" | "toml" | "js" | "ts" | "tsx" | "jsx" | "mjs" | "css" | "html" | "json" | "yaml"
        | "yml" | "cs" | "asmdef" | "swift" | "py" | "c" | "cpp" | "h" | "kt" | "java" | "go"
        | "md" | "sh" | "shader" | "hlsl" | "gd" => 0,
        "fbx" | "blend" | "glb" | "png" | "jpg" | "wav" | "mp3" | "mp4" | "webm" | "pdf"
        | "zip" => 2,
        _ => 1,
    }
}

pub async fn snapshot(project: &Path) -> Result<Snapshot> {
    let position = Position::read(project).await?;
    let listed = git(
        project,
        &[
            "ls-files",
            "-t",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ],
    )
    .await?;
    let ignored = git(
        project,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
            "--",
            ".",
        ],
    )
    .await?;
    let edited = if position.head.is_empty() {
        Vec::new()
    } else {
        git(
            project,
            &[
                "diff",
                "--name-only",
                "-z",
                "--no-ext-diff",
                "--no-renames",
                "--ignore-submodules=all",
                "HEAD",
                "--",
                ".",
            ],
        )
        .await?
    };
    let project = project.to_owned();
    tokio::task::spawn_blocking(move || read_all(&project, position, &listed, &ignored, &edited))
        .await
        .map_err(|_| IO)?
}

fn names(list: &[u8]) -> impl Iterator<Item = std::borrow::Cow<'_, str>> {
    list.split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(String::from_utf8_lossy)
}

fn read_all(
    project: &Path,
    position: Position,
    listed: &[u8],
    ignored: &[u8],
    edited: &[u8],
) -> Result<Snapshot> {
    let mut edited: BTreeSet<_> = names(edited).map(String::from).collect();
    let mut paths = Vec::new();
    for row in names(listed) {
        if paths.len() >= 100_000 {
            return Err(LIMIT);
        }
        let (tag, name) = row.split_once(' ').ok_or(IO)?;
        let reason = file_rule::reason(name, tag != "?");
        if tag == "?" || position.head.is_empty() {
            edited.insert(name.to_owned());
        }
        paths.push((name.to_owned(), reason));
    }
    paths.sort_by_cached_key(|(name, _)| priority(name));

    let mut remaining = MAX_TOTAL;
    let mut files = BTreeMap::new();
    let mut skipped = BTreeMap::new();
    for (name, reason) in paths {
        let reason = match reason {
            Some(
                kind @ (Reason::Secret
                | Reason::Packages
                | Reason::System
                | Reason::Repository
                | Reason::Foreign),
            ) => kind,
            _ if files.len() >= MAX_FILES || remaining == 0 => Reason::Limit,
            _ => match image_at(project, &name, remaining as u64) {
                Ok(image) => {
                    remaining -= image.as_ref().map_or(0, |i| i.bytes.len());
                    files.insert(name, image);
                    continue;
                }
                Err(_) => unreadable(project, &name),
            },
        };
        let stat = (skipped.len() < MAX_FILES)
            .then(|| Stat::read(project, &name))
            .flatten();
        skipped.insert(name, Skipped { reason, stat });
    }
    let ignored = names(ignored)
        .map(|name| {
            let stat = (!name.ends_with('/') && !file_rule::readable(&name, false))
                .then(|| Stat::read(project, &name))
                .flatten();
            (name.trim_end_matches('/').to_owned(), stat)
        })
        .collect();
    Ok(Snapshot {
        position,
        files,
        skipped,
        ignored,
        edited,
    })
}

fn unreadable(project: &Path, name: &str) -> Reason {
    match Stat::read(project, name) {
        Some(stat) if stat.regular && stat.size as u64 > MAX_FILE => Reason::Large,
        Some(stat) if stat.regular => Reason::Limit,
        _ => Reason::Special,
    }
}

/// Commits made during the step and the files they wrote. Pulled and checked
/// out revisions are not the step's own work.
#[derive(Default)]
struct History {
    commits: Vec<Value>,
    paths: BTreeSet<String>,
}

impl History {
    async fn between(project: &Path, before: &Position, after: &Position) -> Self {
        if before.head == after.head {
            return Self::default();
        }
        let start = before.reflog.as_ref().map_or(0, |(_, len)| *len);
        let Some((path, _)) = &after.reflog else {
            return Self::default();
        };
        let mut made = Vec::new();
        for (sha, subject) in recorded(path, start) {
            if made.iter().all(|(known, _)| *known != sha)
                && reachable(project, &sha, &after.head).await
            {
                made.push((sha, subject));
            }
        }
        made.reverse();
        made.truncate(20);
        let mut found = Self::default();
        for (sha, subject) in made {
            if let Ok(list) = git(
                project,
                &[
                    "diff-tree",
                    "--root",
                    "--no-commit-id",
                    "--name-only",
                    "--no-renames",
                    "-r",
                    "-z",
                    &sha,
                ],
            )
            .await
            {
                found.paths.extend(names(&list).map(String::from));
            }
            found.commits.push(json!({"sha":sha,"subject":subject}));
        }
        found
    }
}

// An amended or reset commit is still in the log, but no longer in the branch.
async fn reachable(project: &Path, sha: &str, head: &str) -> bool {
    git(project, &["merge-base", "--is-ancestor", sha, head])
        .await
        .is_ok()
}

fn recorded(path: &Path, start: u64) -> Vec<(String, String)> {
    use std::io::{Seek, SeekFrom};
    let mut text = String::new();
    let read = File::open(path).and_then(|mut file| {
        file.seek(SeekFrom::Start(start))?;
        file.take(1024 * 1024).read_to_string(&mut text)
    });
    if read.is_err() {
        return Vec::new();
    }
    text.lines()
        .filter_map(|line| {
            let (fields, action) = line.split_once('\t')?;
            let sha = fields.split(' ').nth(1)?;
            let (kind, subject) = action.split_once(": ")?;
            let made = ["commit", "cherry-pick", "revert"]
                .iter()
                .any(|name| kind.starts_with(name));
            made.then(|| (sha.to_owned(), subject.chars().take(200).collect()))
        })
        .collect()
}

/// Returns the record of the step and whether it left everything untouched.
pub async fn finish(
    before: Result<Snapshot>,
    project: &Path,
    store: &Path,
    touched: &Touched,
) -> Result<(Value, bool)> {
    let before = before?;
    let after = snapshot(project).await?;
    let history = History::between(project, &before.position, &after.position).await;
    let (project, store) = (project.to_owned(), store.to_owned());
    let touched = touched.paths(&project);
    tokio::task::spawn_blocking(move || {
        let step = Step {
            project: &project,
            before: &before,
            after: &after,
            history: &history,
            touched: &touched,
        };
        let unchanged = before.unchanged(&after);
        Ok((step.record(&store)?, unchanged))
    })
    .await
    .map_err(|_| IO)?
}

struct Step<'a> {
    project: &'a Path,
    before: &'a Snapshot,
    after: &'a Snapshot,
    history: &'a History,
    touched: &'a touched::Paths,
}

impl Step<'_> {
    // Git brought this file along: it matched its commit at both ends.
    fn delivered(&self, name: &str) -> bool {
        self.before.position.head != self.after.position.head
            && !self.before.edited.contains(name)
            && !self.after.edited.contains(name)
            && !self.history.paths.contains(name)
            && !self.touched.contains(name)
    }

    fn changed(&self) -> Vec<Change<'_>> {
        let (before, after) = (self.before, self.after);
        let names: BTreeSet<_> = before.files.keys().chain(after.files.keys()).collect();
        names
            .into_iter()
            .filter(|name| {
                !before.skipped.contains_key(*name)
                    && !after.skipped.contains_key(*name)
                    && !before.covers(name)
                    && !after.covers(name)
            })
            .filter_map(|name| {
                let old = before.files.get(name).and_then(Option::as_ref);
                let new = after.files.get(name).and_then(Option::as_ref);
                (old != new && !self.delivered(name)).then_some(Change { name, old, new })
            })
            .collect()
    }

    /// Files the step changed without leaving a copy to go back to.
    fn unrecorded(&self) -> Vec<(String, Reason)> {
        let (before, after) = (self.before, self.after);
        let mut found = Vec::new();
        for (name, old) in &before.skipped {
            // Without metadata from the start there is nothing to compare.
            if old.stat.is_some()
                && old.stat != Stat::read(self.project, name)
                && !self.delivered(name)
            {
                found.push((name.clone(), old.reason));
            }
        }
        for (name, new) in &after.skipped {
            let same = before.skipped.contains_key(name)
                || self.delivered(name)
                || before.files.get(name).is_some_and(|old| {
                    image_at(self.project, name, MAX_FILE).is_ok_and(|now| now == *old)
                });
            if !same {
                found.push((name.clone(), new.reason));
            }
        }
        for (name, stat) in before.ignored.iter().chain(&after.ignored) {
            let known = before.ignored.get(name).and_then(Option::as_ref);
            if stat.is_some()
                && known != Stat::read(self.project, name).as_ref()
                && !found.iter().any(|(other, _)| other == name)
            {
                found.push((name.clone(), Reason::Secret));
            }
        }
        found
    }

    fn record(&self, store: &Path) -> Result<Value> {
        let mut left_out = self.unrecorded();
        let mut changed = self.changed();
        // A limit must cost generated files first, never the agent's own edits.
        changed.sort_by_key(|c| (!self.touched.contains(c.name), priority(c.name)));
        let mut total = 0;
        let mut kept = Vec::new();
        for change in changed {
            if kept.len() >= MAX_CHANGES || total + change.size() > CHANGED_LIMIT {
                left_out.push((change.name.to_owned(), Reason::Limit));
            } else {
                total += change.size();
                kept.push(change);
            }
        }
        kept.sort_by_key(|change| change.name);

        let mut lines = Lines::default();
        let changes: Vec<_> = kept.iter().map(|c| self.describe(c, &mut lines)).collect();
        let rows: Vec<_> = kept
            .iter()
            .map(|c| json!({"path":c.name,"before":Image::encode(c.old),"after":Image::encode(c.new)}))
            .collect();
        let id = Uuid::new_v4().to_string();
        let text = json!({"key":self.after.position.key,"rows":rows}).to_string();
        let hash = format!("{:x}", Sha256::digest(&text));
        if !changes.is_empty() {
            quorum_files::create(&store.with_file_name(format!("undo-{id}.json")), &text)?;
        }
        let mut record = json!({"id":id,"hash":hash,"changes":changes,
            "skipped":left_out.len(),"attributed":self.touched.known(),
            "head":self.after.position.head});
        if !left_out.is_empty() {
            left_out.sort_by(|(a, x), (b, y)| (x, a).cmp(&(y, b)));
            let mut rows: Vec<_> = left_out.iter().map(|(name, why)| why.row(name)).collect();
            record["groups"] = file_rule::groups(&rows);
            rows.truncate(MAX_NAMES);
            record["unrecorded"] = json!(rows);
        }
        if !self.history.commits.is_empty() {
            record["commits"] = json!(self.history.commits);
        }
        Ok(record)
    }

    fn describe(&self, change: &Change<'_>, lines: &mut Lines) -> Value {
        let size = |image: Option<&Image>| image.map(|i| i.bytes.len());
        let mut row = json!({"path":change.name,"kind":change_kind(change.old, change.new),"undone":false,
            "before":size(change.old),"after":size(change.new)});
        if let Some((added, removed)) = lines.count(change.old, change.new) {
            row["added"] = json!(added);
            row["removed"] = json!(removed);
        }
        if self.touched.known() {
            row["touched"] = json!(self.touched.contains(change.name));
        }
        if self.history.paths.contains(change.name) {
            row["committed"] = json!(true);
        }
        if let Some(reason) = file_rule::reason(change.name, true) {
            reason.mark(&mut row);
        }
        row
    }
}

struct Change<'a> {
    name: &'a str,
    old: Option<&'a Image>,
    new: Option<&'a Image>,
}

impl Change<'_> {
    fn size(&self) -> usize {
        self.old.map_or(0, |i| i.bytes.len()) + self.new.map_or(0, |i| i.bytes.len())
    }
}
