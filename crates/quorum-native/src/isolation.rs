//! A detached checkout per edit, started from the project as the user sees it:
//! with unsaved changes and new files. A review seals the exact tree using a
//! throwaway index. The reviewed result is merged into the project's files, or
//! committed when the user asked for commits. The caller serializes
//! publication and persists success before cleanup.
mod arrival;
mod capture;
pub(crate) mod dependencies;
mod landing;
mod parallel;
mod registered;
mod removal;
use crate::{Result, file_rule, git_call, refusal, tools, undo::Earlier};
pub(crate) use arrival::{Landing, unwind};
use capture::{Capture, Owner};
pub use landing::merge;
pub(crate) use landing::{preview, refresh};
pub(crate) use parallel::{changes, clean_fork, combine, fork, separate};
use quorum_process::child;
pub(crate) use registered::{available, registered, sibling_merge};
pub use removal::cleanup;
pub(crate) use removal::{cleanup_again, discard, forget, staying};
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};
use uuid::Uuid;

const UNAVAILABLE: &str = "WORKTREE_UNAVAILABLE";
/// The user has to finish a merge or rebase first.
const DIRTY: &str = "WORKTREE_DIRTY";
/// The project kept changing while a result was being published.
const CHANGED: &str = "WORKTREE_CHANGED";
/// The folder is gone, or it is not the copy that the record describes.
const MISSING: &str = "WORKTREE_MISSING";
const UNSAFE: &str = "WORKTREE_UNSAFE";
const FAILED: &str = "WORKTREE_FAILED";
const CONFLICT: &str = "WORKTREE_CONFLICT";
const REVIEW: &str = "WORKTREE_REVIEW_CHANGED";
/// The folder still holds something that exists nowhere else.
const UNIQUE: &str = "WORKTREE_UNIQUE";
/// Unsaved changes in files that a merge of another branch would replace.
const OVERLAP: &str = "WORKTREE_OVERLAP";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);
const WORKTREE_TIMEOUT: Duration = Duration::from_secs(180);
const RETRY_PAUSE: Duration = Duration::from_millis(250);
const TRANSIENT: Duration = Duration::from_secs(30);
const LOCK_WAIT: Duration = Duration::from_secs(2);

// On a busy machine a single Git call can fail for a reason that is gone a
// moment later. A slow failure is not one of those. Only for steps that can
// be repeated from the start without leaving a trace of the first attempt.
async fn once_more<T, F>(step: impl Fn() -> F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    repeated(FAILED, step).await
}

async fn repeated<T, F>(failure: &'static str, step: impl Fn() -> F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    let started = Instant::now();
    match step().await {
        Err(code) if code == failure && started.elapsed() < TRANSIENT => {
            tokio::time::sleep(RETRY_PAUSE).await;
            step().await
        }
        result => result,
    }
}

#[derive(Clone, Copy)]
struct Git<'a> {
    cwd: &'a Path,
    index: Option<&'a Path>,
}
impl<'a> Git<'a> {
    fn new(cwd: &'a Path) -> Self {
        Self { cwd, index: None }
    }
    async fn exec(self, args: &[&str], stamp: Option<u64>) -> Result<(i32, String)> {
        self.exec_timeout(args, stamp, DEFAULT_TIMEOUT).await
    }
    async fn exec_timeout(
        self,
        args: &[&str],
        stamp: Option<u64>,
        limit: Duration,
    ) -> Result<(i32, String)> {
        const LIMIT: u64 = 16 * 1024 * 1024;
        let mut cmd = Command::new(tools::locate("git").map_err(|_| UNAVAILABLE)?);
        cmd.env_clear()
            .envs([
                ("PATH", "/usr/bin:/bin"),
                ("LANG", "C"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("GIT_TERMINAL_PROMPT", "0"),
                ("GIT_ALLOW_PROTOCOL", ""),
                ("GIT_NO_REPLACE_OBJECTS", "1"),
                ("GIT_NO_LAZY_FETCH", "1"),
                ("GIT_ATTR_NOSYSTEM", "1"),
                ("GIT_AUTHOR_NAME", "Quorum Native"),
                ("GIT_COMMITTER_NAME", "Quorum Native"),
                ("GIT_AUTHOR_EMAIL", "quorum@localhost"),
                ("GIT_COMMITTER_EMAIL", "quorum@localhost"),
            ])
            .args([
                "--no-optional-locks",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.splitIndex=false",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
                "-c",
                "merge.autoStash=false",
            ]);
        // check-ignore rejects literal pathspec magic even for a fixed path.
        if args.first() != Some(&"check-ignore") {
            cmd.arg("--literal-pathspecs");
        }
        if let Some(index) = self.index {
            cmd.env("GIT_INDEX_FILE", index);
        }
        if let Some(stamp) = stamp {
            let date = format!("@{stamp} +0000");
            cmd.env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date);
        }
        let cmd_name = args[..args.len().min(4)].join(" ");
        let child::AgentChild {
            stdin,
            stdout,
            mut stderr,
            mut guard,
        } = match child::spawn_command(cmd, &git_call::complete(args), self.cwd) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("quorum-native isolation: spawn git {cmd_name} failed: {e}");
                return Err(FAILED);
            }
        };
        drop(stdin);
        let mut out = vec![];
        let mut err_buf = vec![];
        let mut source = stdout.take(LIMIT + 1);
        let mut sink = tokio::io::sink();
        let result = timeout(limit, async {
            tokio::try_join!(guard.leader(), source.read_to_end(&mut out), async {
                (&mut stderr).take(4096).read_to_end(&mut err_buf).await?;
                tokio::io::copy(&mut stderr, &mut sink).await
            })
        })
        .await;
        if let Err(e) = guard.stop().await {
            eprintln!("quorum-native isolation: git {cmd_name} stop failed: {e}");
            return Err(FAILED);
        }
        let (status, count, _) = match result {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                eprintln!(
                    "quorum-native isolation: git {cmd_name} io failed: {e}; stderr={}",
                    String::from_utf8_lossy(&err_buf)
                );
                return Err(FAILED);
            }
            Err(_) => {
                eprintln!(
                    "quorum-native isolation: git {cmd_name} timed out after {limit:?}; stderr={}",
                    String::from_utf8_lossy(&err_buf)
                );
                return Err(FAILED);
            }
        };
        if count as u64 > LIMIT {
            return Err(UNSAFE);
        }
        let text = String::from_utf8(out).map_err(|_| UNSAFE)?;
        let code = match status.code() {
            Some(c) => c,
            None => {
                eprintln!(
                    "quorum-native isolation: git {cmd_name} terminated by signal; stderr={}",
                    String::from_utf8_lossy(&err_buf)
                );
                return Err(FAILED);
            }
        };
        if code != 0 {
            let err_text = String::from_utf8_lossy(&err_buf);
            if !err_text.trim().is_empty() {
                eprintln!(
                    "quorum-native isolation: git {cmd_name} exited {code}: {}",
                    err_text.trim()
                );
            }
        }
        Ok((code, text))
    }
    async fn run(self, args: &[&str]) -> Result<String> {
        self.run_timeout(args, DEFAULT_TIMEOUT).await
    }
    async fn run_timeout(self, args: &[&str], limit: Duration) -> Result<String> {
        match self.exec_timeout(args, None, limit).await? {
            (0, text) => Ok(text.strip_suffix('\n').unwrap_or(&text).to_owned()),
            (code, _) => {
                let cmd_name = args.iter().copied().take(4).collect::<Vec<_>>().join(" ");
                eprintln!("quorum-native isolation: git run {cmd_name} failed with code {code}");
                Err(FAILED)
            }
        }
    }
    async fn oid(self, name: &str) -> Result<String> {
        once_more(|| self.id(name)).await
    }
    async fn id(self, name: &str) -> Result<String> {
        let result = self.run(&["rev-parse", "--verify", name]).await?;
        object(&result)?;
        Ok(result)
    }
    async fn ancestor(self, a: &str, b: &str) -> Result<bool> {
        match self
            .exec(&["merge-base", "--is-ancestor", a, b], None)
            .await?
            .0
        {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(FAILED),
        }
    }
    async fn status(self, untracked: &str, ignored: bool) -> Result<String> {
        self.run(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            &format!("--untracked-files={untracked}"),
            // Names the ignored folder itself, not a parent that holds only it.
            if ignored {
                "--ignored=matching"
            } else {
                "--ignored=no"
            },
        ])
        .await
    }
    async fn settings(self) -> Result<()> {
        let question = ["config", "--name-only", "--list", "-z"];
        let keys = once_more(|| self.run(&question)).await?;
        for key in keys.split_terminator('\0') {
            let name = key.to_ascii_lowercase();
            // Hooks are disabled above. Filters, merge drivers and branch
            // options may also run programs or override the selected policy.
            if name.starts_with("filter.")
                || name.ends_with(".driver")
                || name.ends_with(".mergeoptions")
                || matches!(
                    name.as_str(),
                    "core.worktree"
                        | "core.sparsecheckout"
                        | "extensions.partialclone"
                        | "core.alternaterefscommand"
                        | "core.attributesfile"
                )
            {
                return Err(refusal::with(UNSAFE, "setting", json!(key)));
            }
        }
        Ok(())
    }
    // Another Git command holds its lock for a moment. An unfinished merge or
    // rebase belongs to the user and has to be finished first.
    async fn idle(self) -> Result<()> {
        let question = ["rev-parse", "--absolute-git-dir"];
        let admin = PathBuf::from(once_more(|| self.run(&question)).await?);
        let present = |names: &[&'static str]| -> Result<Option<&'static str>> {
            for name in names {
                if admin.join(name).try_exists().map_err(|_| FAILED)? {
                    return Ok(Some(name));
                }
            }
            Ok(None)
        };
        if present(&[
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "BISECT_START",
        ])?
        .is_some()
        {
            return Err(DIRTY);
        }
        let started = Instant::now();
        while let Some(lock) = present(&["index.lock", "HEAD.lock", "ORIG_HEAD.lock"])? {
            if started.elapsed() > LOCK_WAIT {
                return Err(locked(&admin.join(lock)));
            }
            tokio::time::sleep(RETRY_PAUSE).await;
        }
        Ok(())
    }
    /// The branch, unless a single commit is checked out, and the commit. No
    /// answer means that the project has no usable repository, so a failure
    /// that is gone a moment later must not count.
    async fn source(self) -> Result<(Option<String>, String)> {
        repeated(UNAVAILABLE, || self.position()).await
    }
    /// None while a single commit is checked out.
    async fn branch(self) -> Result<Option<String>> {
        let question = ["symbolic-ref", "--quiet", "HEAD"];
        match self.exec(&question, None).await? {
            (0, name) => Ok(name
                .trim_end()
                .strip_prefix("refs/heads/")
                .map(str::to_owned)),
            (1, _) => Ok(None),
            _ => Err(FAILED),
        }
    }
    async fn position(self) -> Result<(Option<String>, String)> {
        let root = self
            .run(&["rev-parse", "--show-toplevel"])
            .await
            .map_err(|_| UNAVAILABLE)?;
        if Path::new(&root) != self.cwd {
            return Err(UNAVAILABLE);
        }
        let branch = self.branch().await.map_err(|_| UNAVAILABLE)?;
        let head = self.id("HEAD^{commit}").await.map_err(|_| UNAVAILABLE)?;
        self.settings().await?;
        self.idle().await?;
        Ok((branch, head))
    }
    /// A status check alone hides changes to such files.
    async fn flagged(self) -> Result<bool> {
        let tracked = self.run(&["ls-files", "-v", "-z"]).await?;
        Ok(tracked.split_terminator('\0').any(|s| !s.starts_with("H ")))
    }
}

/// A Git program that ended in the middle leaves its lock behind. Nothing but
/// the user can tell that from one that still works.
fn locked(lock: &Path) -> &'static str {
    let inside: PathBuf = lock.iter().skip_while(|part| *part != ".git").collect();
    let shown = if inside.as_os_str().is_empty() {
        lock
    } else {
        &inside
    };
    let text = format!(
        "다른 Git 작업이 저장소를 쓰고 있습니다. 작업이 끝나면 다시 시도하세요. 실행 중인 Git 작업이 없다면 프로젝트에 남은 잠금 파일을 지운 뒤 다시 시도하세요. 잠금 파일: {}",
        shown.display()
    );
    refusal::explain(DIRTY, text)
}

struct Change {
    status: char,
    /// The mode of the earlier version, all zero for a new file.
    was: String,
    /// The mode of the new version, all zero for a deleted file.
    mode: String,
    path: String,
}

impl Change {
    /// The earlier side does not have the file.
    fn added(&self) -> bool {
        self.status == 'A'
    }
}

/// The files that no commit takes without a word of the user: a new hidden file
/// that nobody can place, and what can hold a password. `confirmed` has the
/// names that the user agreed to.
fn undecided(changes: &[Change], confirmed: &Value) -> Vec<Value> {
    let confirmed = confirmed.as_array();
    let left = changes.iter().filter(|change| change.status != 'D');
    left.filter(|change| {
        let known = !change.added();
        let asks =
            !file_rule::readable(&change.path, known) || file_rule::unfamiliar(&change.path, known);
        asks && !confirmed.is_some_and(|names| names.iter().any(|name| *name == change.path))
    })
    .map(|change| {
        let mut row = json!({"path":change.path});
        file_rule::describe(&mut row, &change.path, !change.added());
        row
    })
    .collect()
}

async fn delta(git: Git<'_>, from: &str, to: &str) -> Result<Vec<Change>> {
    let (from, to) = (object(from)?, object(to)?);
    let question = ["diff-tree", "-r", "--raw", "--no-renames", "-z", from, to];
    let listed = once_more(|| git.run(&question)).await?;
    let mut rows = listed.split_terminator('\0');
    let mut changes = Vec::new();
    while let (Some(entry), Some(path)) = (rows.next(), rows.next()) {
        let mut fields = entry.trim_start_matches(':').split(' ');
        let (was, mode, status) = (fields.next(), fields.next(), fields.nth(2));
        changes.push(Change {
            status: status.and_then(|s| s.chars().next()).ok_or(FAILED)?,
            was: was.ok_or(FAILED)?.to_owned(),
            mode: mode.ok_or(FAILED)?.to_owned(),
            path: path.to_owned(),
        });
    }
    Ok(changes)
}

fn object(s: &str) -> Result<&str> {
    if matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(s)
    } else {
        Err(MISSING)
    }
}
fn directory(data: &Path, id: &str, create: bool) -> Result<PathBuf> {
    if Uuid::parse_str(id).map(|v| v.to_string()).as_deref() != Ok(id) {
        return Err(MISSING);
    }
    let parent = data
        .canonicalize()
        .map_err(|e| {
            eprintln!("quorum-native isolation: data.canonicalize failed: {e}");
            FAILED
        })?
        .join("worktrees");
    if create {
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&parent) {
            if e.kind() != ErrorKind::AlreadyExists {
                eprintln!("quorum-native isolation: create worktrees dir failed: {e}");
                return Err(FAILED);
            }
        }
    }
    let m = parent.symlink_metadata().map_err(|_| MISSING)?;
    if !m.is_dir() || m.mode() & 0o077 != 0 {
        return Err(UNSAFE);
    }
    Ok(parent.join(id))
}
fn string<'a>(record: &'a Value, key: &str) -> Result<&'a str> {
    record[key].as_str().ok_or(MISSING)
}

/// What a private copy starts from: the project's files as they are now. Taken
/// before another room begins to edit, it stays free of half-finished work.
pub(crate) async fn snapshot(project: &Path) -> Result<Value> {
    snapshot_without(project, &Earlier::default()).await
}

/// The same, but some files count as what they were before a run that was cut
/// off in the middle of them.
pub(crate) async fn snapshot_without(project: &Path, unfinished: &Earlier) -> Result<Value> {
    once_more(|| current_files(project, unfinished)).await
}

async fn current_files(project: &Path, unfinished: &Earlier) -> Result<Value> {
    let root = project.canonicalize().map_err(|_| UNAVAILABLE)?;
    let git = Git::new(&root);
    let (branch, head) = git.source().await?;
    let mut now = Capture::take(&root, &head, Owner::User).await?;
    now.without(&root, unfinished).await?;
    let mut start = json!({"branch":branch,"base":head,"preexisting":now.changed});
    if now.tree != git.oid("HEAD^{tree}").await? {
        // Never on a branch and never staged: only the copies refer to it.
        let title = "Quorum working copy snapshot";
        let base = git
            .run(&["commit-tree", &now.tree, "-p", &head, "-m", title])
            .await?;
        start["base"] = json!(object(&base)?);
        start["sourceHead"] = json!(head);
    }
    let left_out = now.left_out();
    if !left_out.is_empty() {
        start["leftOut"] = json!(left_out);
    }
    Ok(start)
}

#[cfg(test)]
pub(crate) async fn prepare(project: &Path, data: &Path, id: &str) -> Result<Value> {
    let start = snapshot(project).await?;
    copy(project, data, id, &start).await
}

pub(crate) async fn copy(project: &Path, data: &Path, id: &str, start: &Value) -> Result<Value> {
    let root = project.canonicalize().map_err(|_| UNAVAILABLE)?;
    once_more(|| create(&root, data, id, start, WORKTREE_TIMEOUT)).await
}

async fn create(
    root: &Path,
    data: &Path,
    id: &str,
    start: &Value,
    limit: Duration,
) -> Result<Value> {
    let git = Git::new(root);
    let base = object(string(start, "base")?)?;
    let path = directory(data, id, true)?;
    if path.starts_with(root) {
        return Err(UNSAFE);
    }
    discard_unrecorded(git, &path).await?;
    let stamp = seconds()?;
    let added = git
        .run_timeout(
            &[
                "-c",
                "checkout.workers=4",
                "worktree",
                "add",
                "--detach",
                "--",
                path.to_str().ok_or(UNSAFE)?,
                base,
            ],
            limit,
        )
        .await;
    if let Err(reason) = added {
        let _ = discard_unrecorded(git, &path).await;
        return Err(reason);
    }
    let mut record = start.clone();
    record["id"] = json!(id);
    record["path"] = json!(path);
    record["stamp"] = json!(stamp);
    Ok(record)
}

fn seconds() -> Result<u64> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    Ok(since.map_err(|_| FAILED)?.as_secs())
}

fn absent(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound)
}

// Nobody can have worked in a copy before its record is saved: its creation
// was interrupted, or the save failed. Even so Git refuses here to remove a
// finished checkout that holds anything besides the files it wrote itself.
async fn discard_unrecorded(git: Git<'_>, path: &Path) -> Result<()> {
    let target = path.to_str().ok_or(UNSAFE)?;
    let listed = git.run(&["worktree", "list", "--porcelain", "-z"]).await?;
    let known = listed.split("\0\0").find(|entry| {
        entry
            .split('\0')
            .next()
            .and_then(|field| field.strip_prefix("worktree "))
            == Some(target)
    });
    if let Some(entry) = known {
        let mut args = vec!["worktree", "remove"];
        // Git holds this lock until it has written the complete checkout.
        if entry
            .split('\0')
            .any(|field| field == "locked initializing")
        {
            args.extend(["--force", "--force"]);
        }
        args.extend(["--", target]);
        git.run_timeout(&args, WORKTREE_TIMEOUT)
            .await
            .map_err(|_| UNSAFE)?;
    } else {
        // Cut off early enough, Git leaves an entry that it does not even
        // list. Because of it the next copy would be registered under
        // another name.
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let entries = Path::new(&git.run(&common).await?).join("worktrees");
        let entry = entries.join(path.file_name().ok_or(UNSAFE)?);
        if entry.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            fs::remove_dir_all(entry).map_err(|_| FAILED)?;
        }
    }
    if !absent(path) {
        // Git cannot vouch for a folder that it no longer knows. Free the
        // name and keep the files as an unowned copy.
        fs::rename(path, path.with_file_name(Uuid::new_v4().to_string())).map_err(|_| FAILED)?;
    }
    Ok(())
}

// The parent may itself have started on a private snapshot of the working
// copy. Never compare to today's HEAD or fork the already edited tree.
pub(crate) async fn baseline(
    project: &Path,
    data: &Path,
    parent: &Value,
    id: &str,
) -> Result<Value> {
    resume(project, data, parent).await?;
    Git::new(project).settings().await?;
    let start = json!({"branch":parent["branch"],"base":parent["base"]});
    let mut record = create(project, data, id, &start, Duration::from_secs(10)).await?;
    record["baselineOf"] = parent["id"].clone();
    Ok(record)
}

// Reject hidden changes and ignored output both before executing a test
// and before removing its checkout.
pub(crate) async fn pristine_baseline(
    project: &Path,
    data: &Path,
    record: &Value,
) -> Result<PathBuf> {
    if !record["baselineOf"].is_string() || record["baselineOf"] == record["id"] {
        return Err(UNSAFE);
    }
    let path = resume(project, data, record).await?;
    let git = Git::new(&path);
    if git.flagged().await? || !git.status("all", true).await?.is_empty() {
        return Err(DIRTY);
    }
    Ok(path)
}

// A comparison is never integrated, staged or reset.
pub(crate) async fn clean_baseline(project: &Path, data: &Path, record: &Value) -> Result<()> {
    let path = pristine_baseline(project, data, record).await?;
    Git::new(project).settings().await?;
    Git::new(project)
        .run_timeout(
            &["worktree", "remove", "--", path.to_str().ok_or(UNSAFE)?],
            Duration::from_secs(10),
        )
        .await?;
    Ok(())
}

pub async fn resume(project: &Path, data: &Path, record: &Value) -> Result<PathBuf> {
    once_more(|| verified_copy(project, data, record)).await
}
/// The folder of a copy, if the record names exactly its place.
fn place(data: &Path, record: &Value) -> Result<PathBuf> {
    let path = directory(data, string(record, "id")?, false)?;
    if path != Path::new(string(record, "path")?)
        || path.canonicalize().map_err(|_| MISSING)? != path
    {
        return Err(MISSING);
    }
    Ok(path)
}
async fn verified_copy(project: &Path, data: &Path, record: &Value) -> Result<PathBuf> {
    let path = place(data, record)?;
    let base = object(string(record, "base")?)?;
    let git = recognized(project, &path).await?;
    git.idle().await?;
    let head = git.oid("HEAD").await?;
    if head != base {
        settle_base(git, record, &head, base).await?;
    }
    Ok(path)
}

/// The record of a copy that no session remembers. Git still knows the commit
/// that it started from.
pub(crate) async fn identify(project: &Path, data: &Path, id: &str) -> Result<Value> {
    let path = directory(data, id, false)?;
    let git = recognized(project, &path).await?;
    let past = git.run(&["log", "--walk-reflogs", "--format=%H", "HEAD"]);
    let base = match past.await?.lines().last() {
        Some(first) => object(first)?.to_owned(),
        None => git.oid("HEAD").await?,
    };
    Ok(json!({"id":id,"path":path,"base":base}))
}

/// Git in a folder that is a private copy of exactly this project.
async fn recognized<'a>(project: &Path, path: &'a Path) -> Result<Git<'a>> {
    let root = project.canonicalize().map_err(|_| MISSING)?;
    let source = Git::new(&root);
    let common = source
        .run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .await?;
    let name = path.file_name().ok_or(MISSING)?;
    let admin = Path::new(&common).join("worktrees").join(name);
    let gitfile = path.join(".git");
    // Verify the bidirectional registration before running any command in a
    // resumed checkout. Never trust a path supplied by imported JSON.
    if !gitfile.symlink_metadata().is_ok_and(|m| m.is_file())
        || admin.canonicalize().map_err(|_| MISSING)? != admin
        || quorum_files::read_bounded(&gitfile, 8192)
            .map_err(|_| MISSING)?
            .trim_end()
            != format!("gitdir: {}", admin.display())
        || quorum_files::read_bounded(&admin.join("gitdir"), 8192)
            .map_err(|_| MISSING)?
            .trim_end()
            != gitfile.to_str().ok_or(MISSING)?
    {
        return Err(MISSING);
    }
    let git = Git::new(path);
    if git
        .run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .await?
        != common
    {
        return Err(MISSING);
    }
    git.settings().await?;
    Ok(git)
}

// The files were brought up to date first; what is missing is Git's position.
// An agent that committed inside its copy stands on a later commit instead.
// The result is compared with the base either way.
async fn settle_base(git: Git<'_>, record: &Value, head: &str, base: &str) -> Result<()> {
    if record["movedFrom"] == head {
        git.run(&["read-tree", "--reset", base]).await?;
        git.run(&["update-ref", "--no-deref", "HEAD", base, head])
            .await?;
    } else if !git.ancestor(base, head).await? && !only_commits(git, base, head).await? {
        let text = "작업 사본의 커밋이 시작할 때와 달라졌습니다. 그대로 반영하면 프로젝트의 마지막 커밋에 있던 내용이 사라질 수 있어 결과를 가져오지 않았습니다. 변경 내용을 확인한 뒤 새로 요청하세요.";
        return Err(refusal::explain(CHANGED, text.to_owned()));
    }
    Ok(())
}

/// Whether every step from the base to here was a commit, for example one that
/// was amended. That leaves the files alone. After a reset or a checkout they
/// can lack what the base had, and the result would take it back.
async fn only_commits(git: Git<'_>, base: &str, head: &str) -> Result<bool> {
    let past = [
        "log",
        "--walk-reflogs",
        "--no-show-signature",
        "--format=%H %gs",
        "HEAD",
    ];
    let past = once_more(|| git.run(&past)).await?;
    let steps = past
        .lines()
        .map(|row| row.split_once(' ').unwrap_or((row, "")));
    // The newest one comes first, and it has to be where the copy stands.
    let (mut now, mut moved) = (head, true);
    for (id, how) in steps {
        if id != now && moved {
            return Ok(false);
        }
        if id == base {
            return Ok(true);
        }
        now = id;
        let commit = ["commit: ", "commit (amend): ", "commit (merge): "];
        moved = !commit.iter().any(|kind| how.starts_with(kind));
    }
    Ok(false)
}

pub(crate) fn safe(path: &str) -> bool {
    path.split('/').all(|part| {
        let s = part.to_ascii_lowercase();
        !s.is_empty()
            && !s.starts_with('.')
            && !s.chars().any(char::is_control)
            && !matches!(
                s.as_str(),
                "node_modules"
                    | "venv"
                    | "id_rsa"
                    | "id_ecdsa"
                    | "id_ed25519"
                    | "credentials"
                    | "credentials.json"
                    | "secrets.json"
                    | "auth.json"
                    | "token.json"
            )
            && ![
                ".pem",
                ".key",
                ".p12",
                ".pfx",
                ".keystore",
                ".mobileprovision",
                ".env",
                ".jks",
            ]
            .iter()
            .any(|suffix| s.ends_with(suffix))
    })
}

/// The exact files a review is about, and what stays out of the result.
pub(crate) struct Sealed {
    pub(crate) tree: String,
    pub(crate) left_out: Vec<Value>,
}

pub async fn seal(project: &Path, data: &Path, record: &Value) -> Result<String> {
    Ok(sealed(project, data, record).await?.tree)
}

pub(crate) async fn sealed(project: &Path, data: &Path, record: &Value) -> Result<Sealed> {
    let path = resume(project, data, record).await?;
    let base = object(string(record, "base")?)?;
    let taken = Capture::take(&path, base, Owner::Run).await?;
    let mut left_out = taken.left_out();
    for row in &mut left_out {
        // Nobody finds it in the copy, because the run has deleted it there.
        if capture::absent(&path.join(string(row, "path")?)) {
            row["gone"] = json!(true);
        }
    }
    Ok(Sealed {
        left_out,
        tree: taken.tree,
    })
}

// A run's fixed identity, timestamp, tree and base produce the same detached
// commit after a crash. An ancestry check recognizes an already applied merge
// even if another session has since advanced the source.
async fn candidate(git: Git<'_>, record: &Value, review: &str) -> Result<String> {
    let base = object(string(record, "base")?)?;
    if git.oid(&format!("{base}^{{tree}}")).await? == review {
        return Ok(base.to_owned());
    }
    let stamp = record["stamp"].as_u64().ok_or(MISSING)?;
    let title = format!("Quorum Native edit {}", string(record, "id")?);
    let (code, draft) = git
        .exec(
            &["commit-tree", review, "-p", base, "-m", &title],
            Some(stamp),
        )
        .await?;
    if code != 0 {
        return Err(FAILED);
    }
    Ok(object(draft.trim_end())?.to_owned())
}

/// The project and its private copies have new paths. Git finds both again;
/// without its help the copies stay on disk as ordinary folders.
pub(crate) async fn reconnect(project: &Path, data: &Path) {
    let copies: Vec<_> = fs::read_dir(data.join("worktrees"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.path().to_str().map(str::to_owned))
        .collect();
    if !copies.is_empty() {
        let mut args = vec!["worktree", "repair", "--"];
        args.extend(copies.iter().map(String::as_str));
        let _ = Git::new(project).run(&args).await;
    }
}

#[cfg(test)]
mod tests;
