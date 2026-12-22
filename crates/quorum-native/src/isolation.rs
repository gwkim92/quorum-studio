//! A detached checkout per edit. A review seals the exact tree using a
//! throwaway index. Publish by fast-forward on a clean source or by applying
//! a checked patch to an existing working copy without staging local edits.
//! The caller serializes publication and persists success before cleanup.
mod approved;
pub(crate) mod dependencies;
mod parallel;
mod registered;
use crate::{Result, tools};
pub(crate) use approved::move_approved;
pub(crate) use parallel::{changes, clean_fork, combine, fork, prepare_shared};
use quorum_process::child;
pub(crate) use registered::{available, preview, registered, sibling_merge};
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
const DIRTY: &str = "WORKTREE_DIRTY";
const CHANGED: &str = "WORKTREE_CHANGED";
const MISSING: &str = "WORKTREE_MISSING";
const UNSAFE: &str = "WORKTREE_UNSAFE";
const FAILED: &str = "WORKTREE_FAILED";
const CONFLICT: &str = "WORKTREE_CONFLICT";
const REVIEW: &str = "WORKTREE_REVIEW_CHANGED";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);
const WORKTREE_TIMEOUT: Duration = Duration::from_secs(180);
const RETRY_PAUSE: Duration = Duration::from_millis(250);
const TRANSIENT: Duration = Duration::from_secs(30);

// On a busy machine a single Git call can fail for a reason that is gone a
// moment later. A slow failure is not one of those. Only for steps that can
// be repeated from the start without leaving a trace of the first attempt.
async fn once_more<T, F>(step: impl Fn() -> F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    let started = Instant::now();
    match step().await {
        Err(FAILED) if started.elapsed() < TRANSIENT => {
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
                "--no-pager",
                "--no-optional-locks",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.untrackedCache=false",
                "-c",
                "core.splitIndex=false",
                "-c",
                "submodule.recurse=false",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
                "-c",
                "merge.autoStash=false",
                "-c",
                "core.quotePath=false",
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
        let args: Vec<_> = args.iter().map(|a| a.to_string()).collect();
        let child::AgentChild {
            stdin,
            stdout,
            mut stderr,
            mut guard,
        } = match child::spawn_command(cmd, &args, self.cwd) {
            Ok(c) => c,
            Err(e) => {
                eprintln!(
                    "quorum-native isolation: spawn git {} failed: {e}",
                    args.iter()
                        .take(4)
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                );
                return Err(FAILED);
            }
        };
        drop(stdin);
        let mut out = vec![];
        let mut err_buf = vec![];
        let mut source = stdout.take(LIMIT + 1);
        let mut sink = tokio::io::sink();
        let cmd_name = args
            .iter()
            .take(4)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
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
    async fn status(self, ignored: bool) -> Result<String> {
        self.status_mode(ignored, true).await
    }
    async fn status_mode(self, ignored: bool, untracked: bool) -> Result<String> {
        self.run(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            if untracked {
                "--untracked-files=all"
            } else {
                "--untracked-files=no"
            },
            "--ignore-submodules=none",
            if ignored {
                "--ignored=traditional"
            } else {
                "--ignored=no"
            },
        ])
        .await
    }
    async fn settings(self) -> Result<()> {
        let keys = self.run(&["config", "--name-only", "--list", "-z"]).await?;
        for key in keys.split_terminator('\0') {
            let key = key.to_ascii_lowercase();
            // Hooks are disabled above. Filters, merge drivers and branch
            // options may also run programs or override the selected policy.
            if key.starts_with("filter.")
                || key.ends_with(".driver")
                || key.ends_with(".mergeoptions")
                || matches!(
                    key.as_str(),
                    "core.worktree"
                        | "core.sparsecheckout"
                        | "extensions.partialclone"
                        | "core.alternaterefscommand"
                        | "core.attributesfile"
                )
            {
                return Err(UNSAFE);
            }
        }
        let admin = PathBuf::from(self.run(&["rev-parse", "--absolute-git-dir"]).await?);
        for name in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "BISECT_START",
            "index.lock",
            "HEAD.lock",
            "ORIG_HEAD.lock",
        ] {
            if admin.join(name).try_exists().map_err(|_| FAILED)? {
                return Err(DIRTY);
            }
        }
        Ok(())
    }
    async fn source(self) -> Result<(String, String)> {
        self.checkout(true).await
    }
    async fn checkout(self, clean: bool) -> Result<(String, String)> {
        let root = self
            .run(&["rev-parse", "--show-toplevel"])
            .await
            .map_err(|_| UNAVAILABLE)?;
        if Path::new(&root) != self.cwd {
            return Err(UNAVAILABLE);
        }
        let branch = self
            .run(&["symbolic-ref", "--quiet", "HEAD"])
            .await
            .map_err(|_| UNAVAILABLE)?;
        let branch = branch.strip_prefix("refs/heads/").ok_or(UNAVAILABLE)?;
        let head = self.oid("HEAD^{commit}").await.map_err(|_| UNAVAILABLE)?;
        self.settings().await?;
        // Fast-forward updates files before the ref transaction. Do not
        // begin if another process already has the branch locked.
        let common = self
            .run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .await?;
        let lock = Path::new(&common).join(format!("refs/heads/{branch}.lock"));
        if !matches!(lock.symlink_metadata(),Err(e) if e.kind()==ErrorKind::NotFound) {
            return Err(DIRTY);
        }
        // A status check alone hides changes to assume-unchanged files.
        let tracked = self.run(&["ls-files", "-v", "-z"]).await?;
        if tracked.split_terminator('\0').any(|s| !s.starts_with("H ")) {
            return Err(DIRTY);
        }
        if clean && !self.status(false).await?.is_empty() {
            return Err(DIRTY);
        }
        Ok((branch.to_owned(), head))
    }
}

fn object(s: &str) -> Result<&str> {
    if matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(s)
    } else {
        Err(CHANGED)
    }
}
fn directory(data: &Path, id: &str, create: bool) -> Result<PathBuf> {
    if Uuid::parse_str(id).map(|v| v.to_string()).as_deref() != Ok(id) {
        return Err(CHANGED);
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
    record[key].as_str().ok_or(CHANGED)
}

pub async fn prepare(project: &Path, data: &Path, batch: &str) -> Result<Value> {
    once_more(|| clean_copy(project, data, batch)).await
}
async fn clean_copy(project: &Path, data: &Path, batch: &str) -> Result<Value> {
    let root = project.canonicalize().map_err(|_| UNAVAILABLE)?;
    let git = Git::new(&root);
    let (branch, base) = git.source().await?;
    create(&root, data, batch, &branch, &base).await
}
async fn create(root: &Path, data: &Path, batch: &str, branch: &str, base: &str) -> Result<Value> {
    create_with_timeout(root, data, batch, branch, base, WORKTREE_TIMEOUT).await
}
async fn create_with_timeout(
    root: &Path,
    data: &Path,
    batch: &str,
    branch: &str,
    base: &str,
    limit: Duration,
) -> Result<Value> {
    let git = Git::new(root);
    let path = directory(data, batch, true)?;
    if path.starts_with(root) {
        return Err(UNSAFE);
    }
    if !absent(&path) {
        discard_unrecorded(git, &path).await?;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| FAILED)?
        .as_secs();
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
    Ok(json!({"id":batch,"path":path,"branch":branch,"base":base,"stamp":stamp}))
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
    let mut record = create_with_timeout(
        project,
        data,
        id,
        string(parent, "branch")?,
        object(string(parent, "base")?)?,
        Duration::from_secs(10),
    )
    .await?;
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
    if !git
        .run(&["ls-files", "-v", "-z"])
        .await?
        .split_terminator('\0')
        .all(|s| s.starts_with("H "))
        || !git.status(true).await?.is_empty()
    {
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
async fn verified_copy(project: &Path, data: &Path, record: &Value) -> Result<PathBuf> {
    let id = string(record, "id")?;
    let path = directory(data, id, false)?;
    let base = object(string(record, "base")?)?;
    if path != Path::new(string(record, "path")?)
        || path.canonicalize().map_err(|_| MISSING)? != path
    {
        return Err(CHANGED);
    }
    let root = project.canonicalize().map_err(|_| MISSING)?;
    let source = Git::new(&root);
    let common = source
        .run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .await?;
    let admin = Path::new(&common).join("worktrees").join(id);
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
            != gitfile.to_str().ok_or(CHANGED)?
    {
        return Err(CHANGED);
    }
    let git = Git::new(&path);
    if git.run(&["rev-parse", "--abbrev-ref", "HEAD"]).await? != "HEAD"
        || git.oid("HEAD").await? != base
        || git
            .run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .await?
            != common
    {
        return Err(CHANGED);
    }
    git.settings().await?;
    Ok(path)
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

async fn seed_index(git: Git<'_>, index: &Path, source: Option<&str>, base: &str) -> Result<()> {
    // Seeding from the checkout's existing index keeps Git's stat cache so large
    // repositories do not re-hash every tracked file. Reject copies whose
    // assume-unchanged/skip-worktree flags could hide local modifications.
    if let Some(src) = source {
        if Path::new(src).symlink_metadata().is_ok_and(|m| m.is_file())
            && fs::copy(src, index).is_ok()
        {
            if git.run(&["read-tree", "--reset", base]).await.is_ok()
                && git
                    .run(&["ls-files", "-v", "-z"])
                    .await
                    .is_ok_and(|tracked| {
                        tracked.split_terminator('\0').all(|s| s.starts_with("H "))
                    })
            {
                return Ok(());
            }
            let _ = fs::remove_file(index);
        }
    }
    git.run(&["read-tree", base]).await?;
    Ok(())
}

// Building a second index from the base avoids staging anything in either
// real checkout, including when the agent has already staged some files.
async fn tree(path: &Path, base: &str) -> Result<String> {
    tree_mode(path, base, None).await
}
async fn tree_mode(path: &Path, base: &str, approved: Option<&approved::Files>) -> Result<String> {
    let temp = tempfile::tempdir().map_err(|e| {
        eprintln!("quorum-native isolation: tempdir failed: {e}");
        FAILED
    })?;
    let index = temp.path().join("index");
    let source_index = Git::new(path)
        .run(&["rev-parse", "--path-format=absolute", "--git-path", "index"])
        .await
        .ok();
    let git = Git {
        cwd: path,
        index: Some(&index),
    };
    seed_index(git, &index, source_index.as_deref(), base).await?;
    let changes = git.status_mode(false, approved.is_none()).await?;
    // The temporary index is based on the snapshot, not the user's staging
    // area. An explicit add -A can fail on a tracked path if its parent is
    // now ignored. Update only tracked entries and keep new paths subject
    // to the ordinary ignore checks, including reviewed additions.
    let mut tracked = Vec::new();
    let mut additions = Vec::new();
    let mut total = 0u64;
    let names = changes
        .split_terminator('\0')
        .map(|row| (row.get(3..), row.starts_with("?? ")));
    let extra = approved
        .into_iter()
        .flat_map(|files| files.keys().map(|name| (Some(name.as_str()), true)));
    for (name, new) in names.chain(extra) {
        let name = name.filter(|s| safe(s)).ok_or(UNSAFE)?;
        if tracked.len() + additions.len() >= 512 || changes.len() > 100_000 {
            return Err(UNSAFE);
        }
        match path.join(name).symlink_metadata() {
            Ok(meta) if meta.is_file() && meta.nlink() == 1 && meta.len() <= 32 * 1024 * 1024 => {
                total += meta.len();
                if total > 128 * 1024 * 1024 {
                    return Err(UNSAFE);
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            _ => return Err(UNSAFE),
        }
        if new {
            additions.push(name);
        } else {
            tracked.push(name);
        }
    }
    for (flag, paths) in [("-u", tracked), ("-A", additions)] {
        if !paths.is_empty() {
            git.run(&[&["add", flag, "--"][..], &paths].concat())
                .await?;
        }
    }
    let staged = git
        .run(&[
            "diff",
            "--cached",
            "--raw",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "-z",
            base,
        ])
        .await?;
    let mut rows = staged.split_terminator('\0');
    while let Some(meta) = rows.next() {
        let modes = meta.strip_prefix(':').ok_or(UNSAFE)?.split(' ').take(2);
        if !modes
            .into_iter()
            .all(|m| matches!(m, "100644" | "100755" | "000000"))
            || !rows.next().is_some_and(safe)
        {
            return Err(UNSAFE);
        }
    }
    let id = git.run(&["write-tree"]).await?;
    object(&id)?;
    Ok(id)
}

pub async fn seal(project: &Path, data: &Path, record: &Value) -> Result<String> {
    let path = resume(project, data, record).await?;
    let base = string(record, "base")?;
    once_more(|| tree(&path, base)).await
}

// A run's fixed identity, timestamp, tree and base produce the same detached
// commit after a crash. An ancestry check recognizes an already applied merge
// even if another session has since advanced the source.
async fn candidate(git: Git<'_>, record: &Value, review: &str) -> Result<String> {
    let base = object(string(record, "base")?)?;
    if git.oid(&format!("{base}^{{tree}}")).await? == review {
        return Ok(base.to_owned());
    }
    let stamp = record["stamp"].as_u64().ok_or(CHANGED)?;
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

pub async fn merge(project: &Path, data: &Path, record: &Value) -> Result<Value> {
    let path = resume(project, data, record).await?;
    let base = object(string(record, "base")?)?;
    let review = object(string(record, "reviewTree").map_err(|_| REVIEW)?).map_err(|_| REVIEW)?;
    if tree(&path, base).await.map_err(|_| REVIEW)? != review {
        return Err(REVIEW);
    }
    let root = project.canonicalize().map_err(|_| CHANGED)?;
    let git = Git::new(&root);
    if record["sourceHead"].is_string() {
        return parallel::patch_source(&root, data, record, base, review).await;
    }
    let (branch, head) = git.source().await?;
    if branch != string(record, "branch")? || !git.ancestor(base, &head).await? {
        return Err(CHANGED);
    }
    let draft = candidate(git, record, review).await?;
    if git.ancestor(&draft, &head).await? {
        return Ok(json!({"head":head,"changed":draft!=base,"retained":true}));
    }
    let title = format!("Merge Quorum Native edit {}", string(record, "id")?);
    let next = integrate(git, &head, &draft, &title).await?;
    publish_head(&root, git, branch, head, &next).await?;
    Ok(json!({"head":next,"changed":true,"retained":true}))
}

async fn integrate(git: Git<'_>, head: &str, draft: &str, title: &str) -> Result<String> {
    if git.ancestor(head, draft).await? {
        return Ok(draft.to_owned());
    }
    if git.ancestor(draft, head).await? {
        return Ok(head.to_owned());
    }
    let (status, merged) = git
        .exec(
            &["merge-tree", "--write-tree", "--no-messages", head, draft],
            None,
        )
        .await?;
    if status == 1 {
        return Err(CONFLICT);
    }
    if status != 0 {
        return Err(FAILED);
    }
    let merged = object(merged.trim_end())?;
    let commit = git
        .run(&["commit-tree", merged, "-p", head, "-p", draft, "-m", title])
        .await?;
    Ok(object(&commit)?.to_owned())
}

async fn publish_head(
    root: &Path,
    git: Git<'_>,
    branch: String,
    head: String,
    next: &str,
) -> Result<()> {
    // An ignored file is absent from normal status. Reject overwriting one,
    // including a new path whose ancestor is a symlink, before invoking Git.
    let additions = git
        .run(&[
            "diff",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--diff-filter=A",
            "--name-only",
            "-z",
            &head,
            next,
        ])
        .await?;
    for added in additions.split_terminator('\0') {
        ensure_absent(root, added)?;
    }
    if git.source().await? != (branch, head) {
        return Err(CHANGED);
    }
    // Never perform a three-way merge in the user's checkout. Git itself
    // refuses non-fast-forward publication and dirty/ignored collisions.
    git.run(&[
        "merge",
        "--ff-only",
        "--no-overwrite-ignore",
        "--no-autostash",
        "--no-edit",
        next,
    ])
    .await?;
    if git.oid("HEAD").await? != next {
        return Err(CHANGED);
    }
    Ok(())
}

fn ensure_absent(root: &Path, added: &str) -> Result<()> {
    let mut dest = root.to_path_buf();
    for part in added.split('/') {
        dest.push(part);
        match dest.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Ok(m) if m.is_dir() && dest != root.join(added) => {}
            _ => return Err(DIRTY),
        }
    }
    Err(DIRTY)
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

// Run only after success has been saved. Do not use force or prune. A dirty
// index, late edits and ignored artifacts are all reasons to retain the copy.
pub async fn cleanup(project: &Path, data: &Path, record: &Value) -> Result<()> {
    let path = resume(project, data, record).await?;
    let base = object(string(record, "base")?)?;
    let review = object(string(record, "reviewTree")?)?;
    let source = Git::new(project);
    let git = Git::new(&path);
    let head = source.oid("HEAD").await?;
    let draft = candidate(source, record, review).await?;
    if (record["integrated"] == true && record["parent"].is_string())
        || record["sourceHead"].is_string()
    {
        parallel::applied(project, base, review).await?;
    } else if !source.ancestor(&draft, &head).await? {
        return Err(CHANGED);
    }
    if tree(&path, base).await? != review {
        return Err(CHANGED);
    }
    if git
        .status(true)
        .await?
        .split_terminator('\0')
        .any(|s| s.starts_with("!! "))
    {
        return Err(DIRTY);
    }
    let current = git.run(&["write-tree"]).await?;
    if current != review && current != git.oid("HEAD^{tree}").await? {
        return Err(DIRTY);
    }
    if draft != base {
        // Only align the detached HEAD and its index. No worktree files
        // are rewritten. A concurrent modification stays visible to Git.
        if current != review {
            git.run(&["read-tree", review]).await?;
        }
        git.run(&["update-ref", "--no-deref", "HEAD", &draft, base])
            .await?;
    }
    if !git.status(true).await?.is_empty() {
        return Err(DIRTY);
    }
    source
        .run_timeout(
            &["worktree", "remove", "--", path.to_str().ok_or(UNSAFE)?],
            WORKTREE_TIMEOUT,
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
