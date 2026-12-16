//! A detached checkout per edit. A review seals the exact tree using a
//! throwaway index. Publish by fast-forward on a clean source or by applying
//! a checked patch to an existing working copy without staging local edits.
//! The caller serializes publication and persists success before cleanup.
mod approved;
pub(crate) mod dependencies;
mod parallel;
mod registered;
use crate::{Result, tools};
pub(crate) use parallel::{changes, clean_fork, combine, fork, prepare_shared};
use quorum_process::child;
pub(crate) use registered::{available, preview, registered, sibling_merge};
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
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
    if path.starts_with(root)
        || !matches!(path.symlink_metadata(),Err(e) if e.kind()==ErrorKind::NotFound)
    {
        return Err(UNSAFE);
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| FAILED)?
        .as_secs();
    git.run_timeout(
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
    .await?;
    Ok(json!({"id":batch,"path":path,"branch":branch,"base":base,"stamp":stamp}))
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
    tree(&path, string(record, "base")?).await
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
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Repo {
        _temp: tempfile::TempDir,
        root: PathBuf,
        data: PathBuf,
    }
    impl Repo {
        async fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("test repo");
            let data = tmp.path().join("private");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&data).unwrap();
            let git = Git::new(&root);
            git.run(&["init", "--quiet", "--initial-branch=main"])
                .await
                .unwrap();
            fs::write(root.join(".gitignore"), "ignored\n").unwrap();
            fs::write(root.join("shared"), "original\n").unwrap();
            git.run(&["add", "."]).await.unwrap();
            git.run(&["commit", "-qm", "start"]).await.unwrap();
            Self {
                _temp: tmp,
                root,
                data,
            }
        }
        async fn start(&self) -> (Value, PathBuf) {
            let record = prepare(&self.root, &self.data, &Uuid::new_v4().to_string())
                .await
                .unwrap();
            let path = resume(&self.root, &self.data, &record).await.unwrap();
            (record, path)
        }
        async fn shared(&self, room: &str) -> (Value, PathBuf) {
            let record = prepare_shared(&self.root, &self.data, &Uuid::new_v4().to_string(), room)
                .await
                .unwrap();
            let path = resume(&self.root, &self.data, &record).await.unwrap();
            (record, path)
        }
        async fn add_files(&self, names: &[&str]) {
            fs::write(self.root.join("private.txt"), "local user data").unwrap();
            let (mut record, path) = self.shared("owner").await;
            for name in names {
                let file = path.join(name);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, "approved\n").unwrap();
            }
            self.review(&mut record).await;
            assert_eq!(self.publish(&record).await.unwrap()["patched"], true);
            assert_eq!(self.publish(&record).await.unwrap()["patched"], true);
            cleanup(&self.root, &self.data, &record).await.unwrap();
        }
        async fn review(&self, r: &mut Value) {
            r["reviewTree"] = json!(seal(&self.root, &self.data, r).await.unwrap());
        }
        async fn publish(&self, r: &Value) -> Result<Value> {
            merge(&self.root, &self.data, r).await
        }
    }

    #[tokio::test]
    async fn baseline_uses_the_original_snapshot_and_retains_ignored_or_dirty_output() {
        let repo = Repo::new().await;
        fs::write(repo.root.join("shared"), "before").unwrap();
        let (parent, live) = repo.shared("owner").await;
        fs::write(live.join("shared"), "after").unwrap();
        let key = Uuid::new_v4().to_string();
        let record = baseline(&repo.root, &repo.data, &parent, &key)
            .await
            .unwrap();
        let path = resume(&repo.root, &repo.data, &record).await.unwrap();
        assert_eq!(fs::read_to_string(path.join("shared")).unwrap(), "before");
        assert_eq!(
            clean_baseline(&repo.root, &repo.data, &parent).await,
            Err(UNSAFE)
        );
        fs::write(path.join("ignored"), "unrelated").unwrap();
        assert_eq!(
            clean_baseline(&repo.root, &repo.data, &record).await,
            Err(DIRTY)
        );
        assert_eq!(
            fs::read_to_string(path.join("ignored")).unwrap(),
            "unrelated"
        );
        fs::remove_file(path.join("ignored")).unwrap();
        fs::write(path.join("shared"), "late edit").unwrap();
        assert_eq!(
            clean_baseline(&repo.root, &repo.data, &record).await,
            Err(DIRTY)
        );
        assert_eq!(
            fs::read_to_string(path.join("shared")).unwrap(),
            "late edit"
        );
        assert_eq!(fs::read_to_string(live.join("shared")).unwrap(), "after");
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "before"
        );
    }

    #[tokio::test]
    async fn isolated_verification_installs_locked_workspaces_without_running_lifecycle_scripts() {
        let repo = Repo::new().await;
        let git = Git::new(&repo.root);
        fs::write(repo.root.join(".gitignore"), "node_modules/\n").unwrap();
        fs::create_dir_all(repo.root.join("packages/core")).unwrap();
        let package = json!({"name":"local-fixture","version":"1.0.0","workspaces":["packages/*"],
          "scripts":{"postinstall":"exit 17"}});
        let core = json!({"name":"workspace-core","version":"1.0.0"});
        let lock = json!({"name":"local-fixture","version":"1.0.0","lockfileVersion":3,"requires":true,
            "packages":{"":package,"node_modules/workspace-core":{"link":true,"resolved":"packages/core"},"packages/core":core}});
        for (name, doc) in [
            ("package.json", package),
            ("package-lock.json", lock),
            ("packages/core/package.json", core),
        ] {
            fs::write(repo.root.join(name), doc.to_string()).unwrap();
        }
        git.run(&["add", "."]).await.unwrap();
        git.run(&["commit", "-qm", "fixture"]).await.unwrap();
        let (_record, path) = repo.start().await;
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let modules = path.join("node_modules");
        let lease = dependencies::prepare(&path, &rx).await.unwrap().unwrap();
        assert_eq!(
            modules.join("workspace-core").canonicalize().unwrap(),
            path.join("packages/core").canonicalize().unwrap()
        );
        assert!(!repo.root.join("node_modules").exists());
        assert!(dependencies::prepare(&path, &rx).await.unwrap().is_none());
        lease.release().await;
        assert!(!modules.exists());
        let lease = dependencies::prepare(&path, &rx).await.unwrap().unwrap();
        fs::write(modules.join("keep"), "user file").unwrap();
        lease.release().await;
        assert_eq!(
            fs::read_to_string(modules.join("keep")).unwrap(),
            "user file"
        );
        fs::rename(&modules, path.join("saved-modules")).unwrap();
        fs::write(path.join("package.json"), "{}").unwrap();
        assert!(dependencies::prepare(&path, &rx).await.is_err());
        assert!(!modules.exists());
        symlink(&repo.root, &modules).unwrap();
        assert!(dependencies::prepare(&path, &rx).await.is_err());
    }
    #[tokio::test]
    async fn disjoint_changes_merge_on_current_head_and_retry_does_not_replay() {
        let repo = Repo::new().await;
        let hook = repo.root.join(".git/hooks/post-checkout");
        fs::write(
            &hook,
            format!("#!/bin/sh\ntouch '{}/ran'\n", repo.root.display()),
        )
        .unwrap();
        fs::set_permissions(hook, fs::Permissions::from_mode(0o700)).unwrap();
        let (mut a, p) = repo.start().await;
        let (mut b, q) = repo.start().await;
        fs::write(p.join("한글 file"), "new").unwrap();
        fs::write(q.join("shared"), "edited").unwrap();
        repo.review(&mut a).await;
        repo.review(&mut b).await;
        assert!(
            Git::new(&p)
                .run(&["diff", "--cached", "--name-only"])
                .await
                .unwrap()
                .is_empty()
        );
        let first = repo.publish(&a).await.unwrap();
        let second = repo.publish(&b).await.unwrap();
        assert_ne!(first["head"], second["head"]);
        assert_eq!(first["changed"], true);
        let replay = repo.publish(&a).await.unwrap();
        assert_eq!(replay["head"], second["head"]);
        assert_eq!(
            fs::read_to_string(repo.root.join("한글 file")).unwrap(),
            "new"
        );
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "edited"
        );
        assert!(!repo.root.join("ran").exists());
        assert!(Git::new(&repo.root).status(false).await.unwrap().is_empty());
        cleanup(&repo.root, &repo.data, &a).await.unwrap();
        cleanup(&repo.root, &repo.data, &b).await.unwrap();
        assert!(!p.exists() && !q.exists());
    }

    #[tokio::test]
    async fn conflict_does_not_touch_source_index_or_discard_worktree() {
        let repo = Repo::new().await;
        let (mut a, p) = repo.start().await;
        let (mut b, q) = repo.start().await;
        fs::write(p.join("shared"), "first").unwrap();
        fs::write(q.join("shared"), "second").unwrap();
        repo.review(&mut a).await;
        repo.review(&mut b).await;
        repo.publish(&a).await.unwrap();
        let info = preview(&repo.root, &repo.data, &b).await.unwrap();
        assert_eq!(info["canMerge"], false);
        assert_eq!(info["conflicts"], json!(["shared"]));
        assert_eq!(repo.publish(&b).await, Err(CONFLICT));
        assert!(Git::new(&repo.root).status(false).await.unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "first"
        );
        assert_eq!(fs::read_to_string(q.join("shared")).unwrap(), "second");
        assert!(!repo.root.join(".git/MERGE_HEAD").exists());
        assert!(cleanup(&repo.root, &repo.data, &b).await.is_err());
        assert!(q.is_dir());
    }

    #[tokio::test]
    async fn late_edit_and_changed_branch_block_publication() {
        let repo = Repo::new().await;
        let (mut r, p) = repo.start().await;
        fs::write(p.join("shared"), "before").unwrap();
        assert_eq!(repo.publish(&r).await, Err(REVIEW));
        repo.review(&mut r).await;
        fs::write(p.join("shared"), "later").unwrap();
        assert_eq!(repo.publish(&r).await, Err(REVIEW));
        repo.review(&mut r).await;
        Git::new(&repo.root)
            .run(&["switch", "-c", "other"])
            .await
            .unwrap();
        assert_eq!(repo.publish(&r).await, Err(CHANGED));
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "original\n"
        );
        r["path"] = json!(repo.root);
        assert_eq!(resume(&repo.root, &repo.data, &r).await, Err(CHANGED));
    }

    #[tokio::test]
    async fn dirty_source_ignored_artifacts_and_unsafe_files_are_preserved() {
        let repo = Repo::new().await;
        let (mut r, p) = repo.start().await;
        fs::write(p.join(".env"), "example").unwrap();
        assert_eq!(seal(&repo.root, &repo.data, &r).await, Err(UNSAFE));
        fs::remove_file(p.join(".env")).unwrap();
        symlink("shared", p.join("link")).unwrap();
        assert_eq!(seal(&repo.root, &repo.data, &r).await, Err(UNSAFE));
        fs::remove_file(p.join("link")).unwrap();
        fs::write(p.join("ignored"), "keep").unwrap();
        fs::remove_file(p.join("shared")).unwrap();
        repo.review(&mut r).await;
        fs::write(repo.root.join("untracked"), "user").unwrap();
        assert_eq!(repo.publish(&r).await, Err(DIRTY));
        assert_eq!(
            prepare(&repo.root, &repo.data, &Uuid::new_v4().to_string()).await,
            Err(DIRTY)
        );
        fs::remove_file(repo.root.join("untracked")).unwrap();
        repo.publish(&r).await.unwrap();
        assert!(!repo.root.join("shared").exists());
        assert_eq!(cleanup(&repo.root, &repo.data, &r).await, Err(DIRTY));
        assert_eq!(fs::read_to_string(p.join("ignored")).unwrap(), "keep");
    }

    #[tokio::test]
    async fn ignored_collisions_and_untrusted_filters_fail_closed() {
        let repo = Repo::new().await;
        let (mut r, p) = repo.start().await;
        fs::write(p.join("new"), "agent").unwrap();
        repo.review(&mut r).await;
        fs::write(repo.root.join(".git/info/exclude"), "new\n").unwrap();
        fs::write(repo.root.join("new"), "user").unwrap();
        // The checkout's new file now also matches the changed ignore rules.
        assert_eq!(repo.publish(&r).await, Err(REVIEW));
        assert_eq!(fs::read_to_string(repo.root.join("new")).unwrap(), "user");
        Git::new(&repo.root)
            .run(&["config", "filter.example.clean", "touch ran"])
            .await
            .unwrap();
        assert_eq!(seal(&repo.root, &repo.data, &r).await, Err(UNSAFE));
        assert!(!p.join("ran").exists());
    }

    #[tokio::test]
    async fn branch_locks_and_source_only_ignore_rules_guard_local_files() {
        let repo = Repo::new().await;
        let (mut r, p) = repo.start().await;
        fs::write(p.join("new"), "edit").unwrap();
        repo.review(&mut r).await;
        let lock = repo.root.join(".git/refs/heads/main.lock");
        fs::write(&lock, "").unwrap();
        assert_eq!(repo.publish(&r).await, Err(DIRTY));
        assert!(!repo.root.join("new").exists());
        fs::remove_file(lock).unwrap();
        let source = Git::new(&repo.root);
        fs::write(repo.root.join(".gitignore"), "ignored\nnew\n").unwrap();
        source.run(&["add", ".gitignore"]).await.unwrap();
        source
            .run(&["commit", "-qm", "new local exclusion"])
            .await
            .unwrap();
        fs::write(repo.root.join("new"), "local ignored").unwrap();
        assert_eq!(repo.publish(&r).await, Err(DIRTY));
        assert_eq!(
            fs::read_to_string(repo.root.join("new")).unwrap(),
            "local ignored"
        );
        assert_eq!(fs::read_to_string(p.join("new")).unwrap(), "edit");
    }

    #[tokio::test]
    async fn unchanged_review_makes_no_commit_and_preserves_late_extra_files() {
        let repo = Repo::new().await;
        let (mut r, p) = repo.start().await;
        repo.review(&mut r).await;
        let result = repo.publish(&r).await.unwrap();
        assert_eq!(result["changed"], false);
        assert_eq!(result["head"], r["base"]);
        fs::write(p.join("extra"), "manual change").unwrap();
        assert_eq!(cleanup(&repo.root, &repo.data, &r).await, Err(CHANGED));
        assert_eq!(
            fs::read_to_string(p.join("extra")).unwrap(),
            "manual change"
        );
    }
    #[tokio::test]
    async fn wave_combines_two_tasks_before_review_then_cleans_each_copy() {
        let repo = Repo::new().await;
        let (mut parent, path) = repo.start().await;
        fs::write(path.join("prior"), "earlier wave").unwrap();
        let (left, right) = tokio::join!(
            fork(&repo.root, &repo.data, &parent),
            fork(&repo.root, &repo.data, &parent)
        );
        let mut children = [left.unwrap(), right.unwrap()];
        let p = resume(&repo.root, &repo.data, &children[0]).await.unwrap();
        let q = resume(&repo.root, &repo.data, &children[1]).await.unwrap();
        assert_ne!(p, q);
        assert_eq!(fs::read_to_string(q.join("prior")).unwrap(), "earlier wave");
        fs::write(p.join("left"), "left\n").unwrap();
        fs::write(q.join("right"), "right\n").unwrap();
        combine(&repo.root, &repo.data, &parent, &mut children)
            .await
            .unwrap();
        combine(&repo.root, &repo.data, &parent, &mut children)
            .await
            .unwrap();
        assert!(path.join("left").is_file() && path.join("right").is_file());
        assert!(!repo.root.join("left").exists());
        repo.review(&mut parent).await;
        assert_eq!(
            changes(&repo.root, &parent).await.unwrap()["files"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        repo.publish(&parent).await.unwrap();
        for child in &children {
            clean_fork(&repo.root, &repo.data, child).await.unwrap();
        }
        assert!(!p.exists() && !q.exists());
        cleanup(&repo.root, &repo.data, &parent).await.unwrap();
    }
    #[tokio::test]
    async fn conflict_preserves_both_forks_and_never_partially_updates_review() {
        let repo = Repo::new().await;
        let (parent, path) = repo.start().await;
        let mut children = [
            fork(&repo.root, &repo.data, &parent).await.unwrap(),
            fork(&repo.root, &repo.data, &parent).await.unwrap(),
        ];
        let mut paths = Vec::new();
        for (n, child) in children.iter().enumerate() {
            let dir = resume(&repo.root, &repo.data, child).await.unwrap();
            fs::write(dir.join("shared"), n.to_string()).unwrap();
            paths.push(dir);
        }
        assert_eq!(
            combine(&repo.root, &repo.data, &parent, &mut children).await,
            Err(CONFLICT)
        );
        assert_eq!(
            fs::read_to_string(path.join("shared")).unwrap(),
            "original\n"
        );
        assert_eq!(fs::read_to_string(paths[0].join("shared")).unwrap(), "0");
        assert_eq!(fs::read_to_string(paths[1].join("shared")).unwrap(), "1");
    }
    #[tokio::test]
    async fn snapshot_and_review_keep_tracked_edits_under_an_ignored_parent() {
        let repo = Repo::new().await;
        let source = Git::new(&repo.root);
        let dir = repo.root.join("outputs");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("tracked file"), "original").unwrap();
        fs::write(dir.join("deleted"), "old").unwrap();
        source.run(&["add", "--", "outputs"]).await.unwrap();
        fs::write(repo.root.join(".gitignore"), "outputs/\n").unwrap();
        source.run(&["add", "--", ".gitignore"]).await.unwrap();
        source
            .run(&["commit", "-qm", "ignore new output only"])
            .await
            .unwrap();
        let head = source.oid("HEAD").await.unwrap();
        fs::write(repo.root.join("shared"), "already staged").unwrap();
        source.run(&["add", "shared"]).await.unwrap();
        let index = source.run(&["write-tree"]).await.unwrap();
        fs::write(dir.join("tracked file"), "local").unwrap();
        fs::remove_file(dir.join("deleted")).unwrap();
        fs::write(dir.join("local"), "private").unwrap();
        fs::write(repo.root.join("personal"), "not approved").unwrap();

        let (mut record, path) = repo.shared("owner").await;
        assert_eq!(
            fs::read_to_string(path.join("outputs/tracked file")).unwrap(),
            "local"
        );
        assert!(!path.join("outputs/deleted").exists());
        assert!(!path.join("outputs/local").exists());
        assert!(!path.join("personal").exists());
        fs::write(path.join("outputs/tracked file"), "reviewed").unwrap();
        fs::write(path.join("outputs/untracked"), "cache").unwrap();
        fs::write(path.join("new file"), "addition").unwrap();
        repo.review(&mut record).await;
        assert_eq!(repo.publish(&record).await.unwrap()["patched"], true);
        assert_eq!(source.oid("HEAD").await.unwrap(), head);
        assert_eq!(source.run(&["write-tree"]).await.unwrap(), index);
        assert_eq!(
            fs::read_to_string(dir.join("tracked file")).unwrap(),
            "reviewed"
        );
        assert_eq!(fs::read_to_string(dir.join("local")).unwrap(), "private");
        assert!(!dir.join("deleted").exists());
        assert!(!dir.join("untracked").exists());
        assert_eq!(
            fs::read_to_string(repo.root.join("new file")).unwrap(),
            "addition"
        );
    }

    #[tokio::test]
    async fn dirty_snapshot_preserves_existing_index_and_untracked_data() {
        let repo = Repo::new().await;
        let source = Git::new(&repo.root);
        let head = source.oid("HEAD").await.unwrap();
        fs::write(repo.root.join("shared"), "staged\n").unwrap();
        source.run(&["add", "shared"]).await.unwrap();
        let index = source.run(&["write-tree"]).await.unwrap();
        fs::write(repo.root.join("shared"), "my unstaged edit\n").unwrap();
        fs::write(repo.root.join("local"), "private").unwrap();
        let mut record =
            prepare_shared(&repo.root, &repo.data, &Uuid::new_v4().to_string(), "room")
                .await
                .unwrap();
        let path = resume(&repo.root, &repo.data, &record).await.unwrap();
        assert_eq!(
            fs::read_to_string(path.join("shared")).unwrap(),
            "my unstaged edit\n"
        );
        assert!(!path.join("local").exists());
        fs::write(path.join("shared"), "my unstaged edit\nagent edit\n").unwrap();
        repo.review(&mut record).await;
        assert_eq!(repo.publish(&record).await.unwrap()["patched"], true);
        assert_eq!(repo.publish(&record).await.unwrap()["head"], head);
        assert_eq!(source.run(&["write-tree"]).await.unwrap(), index);
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "my unstaged edit\nagent edit\n"
        );
        assert_eq!(
            fs::read_to_string(repo.root.join("local")).unwrap(),
            "private"
        );
        cleanup(&repo.root, &repo.data, &record).await.unwrap();
    }
    #[tokio::test]
    async fn approved_additions_follow_only_their_room_across_dirty_reviews() {
        let repo = Repo::new().await;
        let git = Git::new(&repo.root);
        let head = git.oid("HEAD").await.unwrap();
        let index = git.run(&["write-tree"]).await.unwrap();
        fs::write(repo.root.join(".env"), "private").unwrap();
        symlink("shared", repo.root.join("link")).unwrap();
        let name = "src/한글 file";
        repo.add_files(&[name, "untouched"]).await;

        let (mut other, path) = repo.shared("other").await;
        assert!(!path.join(name).exists());
        // An identical add must not acquire ownership via reverse patch detection.
        fs::write(path.join("untouched"), "approved\n").unwrap();
        repo.review(&mut other).await;
        assert_eq!(repo.publish(&other).await, Err(approved::CHANGED));

        let (mut second, path) = repo.shared("owner").await;
        for unrelated in ["private.txt", ".env", "link"] {
            assert!(!path.join(unrelated).exists());
        }
        assert_eq!(fs::read_to_string(path.join(name)).unwrap(), "approved\n");
        assert_eq!(Git::new(&path).status(false).await.unwrap(), "");
        fs::write(path.join(name), "edited\n").unwrap();
        fs::write(path.join("next"), "more\n").unwrap();
        repo.review(&mut second).await;
        let delta = changes(&repo.root, &second).await.unwrap();
        assert_eq!(delta["files"].as_array().unwrap().len(), 2);
        assert!(
            delta["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["path"] == name && v["after"] == " M")
        );
        repo.publish(&second).await.unwrap();
        cleanup(&repo.root, &repo.data, &second).await.unwrap();

        let (mut third, path) = repo.shared("owner").await;
        assert_eq!(fs::read_to_string(path.join(name)).unwrap(), "edited\n");
        assert_eq!(fs::read_to_string(path.join("next")).unwrap(), "more\n");
        assert!(path.join("untouched").is_file());
        fs::remove_file(path.join(name)).unwrap();
        repo.review(&mut third).await;
        repo.publish(&third).await.unwrap();
        repo.publish(&third).await.unwrap();
        cleanup(&repo.root, &repo.data, &third).await.unwrap();
        let (fourth, path) = repo.shared("owner").await;
        assert!(fourth["excludedApproved"].is_null());
        assert!(!path.join(name).exists());
        assert!(path.join("untouched").is_file() && path.join("next").is_file());
        assert_eq!(git.oid("HEAD").await.unwrap(), head);
        assert_eq!(git.run(&["write-tree"]).await.unwrap(), index);
    }

    #[tokio::test]
    async fn approved_files_changed_or_linked_by_user_are_excluded_and_protected() {
        let repo = Repo::new().await;
        let omitted = [
            "dir/child",
            "edited",
            "gone",
            "hard",
            "hidden",
            "link",
            "mode",
        ];
        repo.add_files(&[omitted.as_slice(), &["ok"]].concat())
            .await;
        fs::rename(repo.root.join("dir"), repo.data.join("moved")).unwrap();
        symlink(repo.data.join("moved"), repo.root.join("dir")).unwrap();
        fs::write(repo.root.join("edited"), "private text").unwrap();
        fs::remove_file(repo.root.join("gone")).unwrap();
        fs::hard_link(repo.root.join("hard"), repo.root.join("copy")).unwrap();
        fs::write(repo.root.join(".git/info/exclude"), "hidden\n").unwrap();
        fs::remove_file(repo.root.join("link")).unwrap();
        symlink("ok", repo.root.join("link")).unwrap();
        fs::set_permissions(repo.root.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
        let (mut next, path) = repo.shared("owner").await;
        assert_eq!(next["excludedApproved"], json!(omitted));
        assert!(path.join("ok").is_file());
        for name in omitted {
            assert!(!path.join(name).exists());
        }
        fs::write(path.join("another"), "unrelated").unwrap();
        repo.review(&mut next).await;
        repo.publish(&next).await.unwrap();
        let (mut later, path) = repo.shared("owner").await;
        assert_eq!(later["excludedApproved"], json!(omitted));
        assert!(path.join("another").is_file());
        fs::write(path.join("gone"), "resurrected").unwrap();
        fs::write(path.join("shared"), "should not be published").unwrap();
        repo.review(&mut later).await;
        assert_eq!(repo.publish(&later).await, Err(approved::CHANGED));
        assert!(!repo.root.join("gone").exists());
        assert_eq!(
            fs::read_to_string(repo.root.join("edited")).unwrap(),
            "private text"
        );
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "original\n"
        );
    }

    #[tokio::test]
    async fn approved_late_source_edits_block_the_entire_patch_and_deletion_is_not_a_clean_checkout()
     {
        let repo = Repo::new().await;
        repo.add_files(&["feature"]).await;
        let (mut record, path) = repo.shared("owner").await;
        fs::write(path.join("shared"), "agent").unwrap();
        repo.review(&mut record).await;
        fs::write(repo.root.join("feature"), "user").unwrap();
        assert_eq!(repo.publish(&record).await, Err(approved::CHANGED));
        fs::remove_file(repo.root.join("feature")).unwrap();
        fs::remove_file(repo.root.join("private.txt")).unwrap();
        assert_eq!(repo.publish(&record).await, Err(approved::CHANGED));
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "original\n"
        );
        let (mut next, path) = repo.shared("owner").await;
        assert_eq!(next["excludedApproved"], json!(["feature"]));
        fs::write(path.join("feature"), "new").unwrap();
        repo.review(&mut next).await;
        assert_eq!(repo.publish(&next).await, Err(approved::CHANGED));
        assert!(!repo.root.join("feature").exists());
    }

    #[tokio::test]
    async fn failed_patch_preflight_cannot_approve_identical_files_on_retry() {
        let repo = Repo::new().await;
        fs::write(repo.root.join("private.txt"), "local").unwrap();
        let (mut record, path) = repo.shared("owner").await;
        fs::write(path.join("feature"), "new\n").unwrap();
        fs::write(path.join("shared"), "agent\n").unwrap();
        repo.review(&mut record).await;
        fs::write(repo.root.join("shared"), "conflicting\n").unwrap();
        assert_eq!(repo.publish(&record).await, Err(CONFLICT));
        assert!(!repo.root.join("feature").exists());
        fs::write(repo.root.join("feature"), "new\n").unwrap();
        fs::write(repo.root.join("shared"), "agent\n").unwrap();
        assert_eq!(repo.publish(&record).await, Err(approved::CHANGED));
        let (_, next) = repo.shared("owner").await;
        assert!(!next.join("feature").exists());
    }

    #[tokio::test]
    async fn approved_ledger_rejects_foreign_owners_and_sensitive_paths() {
        let repo = Repo::new().await;
        repo.add_files(&["feature"]).await;
        let path = fs::read_dir(repo.data.join("approved"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let original: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for field in [
            "project",
            "branch",
            "room",
            ".env",
            "../outside",
            "src/token.json",
        ] {
            let mut invalid = original.clone();
            if matches!(field, "project" | "branch" | "room") {
                invalid[field] = json!("foreign");
            } else {
                invalid["files"][field] = original["files"]["feature"].clone();
            }
            quorum_files::write(&path, &invalid.to_string()).unwrap();
            assert_eq!(
                prepare_shared(&repo.root, &repo.data, &Uuid::new_v4().to_string(), "owner").await,
                Err(approved::CHANGED)
            );
        }
    }

    #[tokio::test]
    async fn approved_literal_pathspec_names_and_ignored_staged_files() {
        let repo = Repo::new().await;
        let git = Git::new(&repo.root);
        repo.add_files(&[":!ignored", ":(literal)foo", "staged", "other"])
            .await;
        git.run(&["add", "--", "staged"]).await.unwrap();
        let staged = git.run(&["write-tree"]).await.unwrap();
        fs::write(repo.root.join(".git/info/exclude"), "staged\n").unwrap();
        let (mut record, path) = repo.shared("owner").await;
        assert_eq!(record["excludedApproved"], json!(["staged"]));
        assert!(!path.join("staged").exists());
        for name in [":!ignored", ":(literal)foo", "other"] {
            assert!(path.join(name).is_file());
        }
        fs::write(path.join(":!ignored"), "edited\n").unwrap();
        repo.review(&mut record).await;
        repo.publish(&record).await.unwrap();
        assert_eq!(git.run(&["write-tree"]).await.unwrap(), staged);
        assert_eq!(
            fs::read_to_string(repo.root.join("staged")).unwrap(),
            "approved\n"
        );
    }

    #[tokio::test]
    async fn approved_line_endings_preserve_canonical_and_working_bytes() {
        for autocrlf in [false, true] {
            let repo = Repo::new().await;
            if autocrlf {
                Git::new(&repo.root)
                    .run(&["config", "core.autocrlf", "true"])
                    .await
                    .unwrap();
            } else {
                fs::write(
                    repo.root.join(".git/info/attributes"),
                    "*.txt text eol=crlf\n",
                )
                .unwrap();
            }
            repo.add_files(&["feature.txt"]).await;
            assert_eq!(
                fs::read(repo.root.join("feature.txt")).unwrap(),
                b"approved\r\n"
            );
            let (mut record, path) = repo.shared("owner").await;
            assert!(record["excludedApproved"].is_null());
            assert_eq!(fs::read(path.join("feature.txt")).unwrap(), b"approved\r\n");
            fs::write(path.join("feature.txt"), "second\r\n").unwrap();
            repo.review(&mut record).await;
            repo.publish(&record).await.unwrap();
            assert_eq!(
                fs::read(repo.root.join("feature.txt")).unwrap(),
                b"second\r\n"
            );
            fs::write(repo.root.join("feature.txt"), "second\n").unwrap();
            let (record, _) = repo.shared("owner").await;
            assert_eq!(record["excludedApproved"], json!(["feature.txt"]));
        }
    }

    #[tokio::test]
    async fn unsupported_checkout_conversion_fails_before_any_source_write() {
        let repo = Repo::new().await;
        fs::write(repo.root.join("local"), "private").unwrap();
        fs::write(repo.root.join(".git/info/attributes"), "*.txt ident\n").unwrap();
        let (mut record, path) = repo.shared("owner").await;
        fs::write(path.join("new.txt"), "$Id$\n").unwrap();
        fs::write(path.join("shared"), "agent").unwrap();
        repo.review(&mut record).await;
        assert_eq!(repo.publish(&record).await, Err(UNSAFE));
        assert!(!repo.root.join("new.txt").exists());
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "original\n"
        );
    }

    #[tokio::test]
    async fn approved_staged_addition_preserves_index_until_the_user_commits() {
        let repo = Repo::new().await;
        repo.add_files(&["feature"]).await;
        let git = Git::new(&repo.root);
        git.run(&["add", "--", "feature"]).await.unwrap();
        let staged = git.run(&["write-tree"]).await.unwrap();
        let (mut record, path) = repo.shared("owner").await;
        assert_eq!(
            fs::read_to_string(path.join("feature")).unwrap(),
            "approved\n"
        );
        fs::write(path.join("feature"), "next\n").unwrap();
        repo.review(&mut record).await;
        repo.publish(&record).await.unwrap();
        assert_eq!(git.run(&["write-tree"]).await.unwrap(), staged);
        let (record, path) = repo.shared("owner").await;
        assert!(record["excludedApproved"].is_null());
        assert_eq!(fs::read_to_string(path.join("feature")).unwrap(), "next\n");
        git.run(&["commit", "-qm", "user commit"]).await.unwrap();
        fs::write(repo.root.join("feature"), "tracked user change\n").unwrap();
        let (record, path) = repo.shared("owner").await;
        assert!(record["excludedApproved"].is_null());
        assert_eq!(
            fs::read_to_string(path.join("feature")).unwrap(),
            "tracked user change\n"
        );
    }

    #[tokio::test]
    async fn selected_registered_branch_has_preview_and_never_removes_existing_copy() {
        let repo = Repo::new().await;
        let sibling = repo
            .root
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap()
            .join("other");
        let path = sibling.to_str().unwrap();
        Git::new(&repo.root)
            .run(&["worktree", "add", "-b", "topic", "--", path])
            .await
            .unwrap();
        assert_eq!(
            registered(&repo.root, &repo.data, path).await.unwrap(),
            sibling
        );
        assert!(
            registered(&repo.root, &repo.data, repo.data.to_str().unwrap())
                .await
                .is_err()
        );
        let git = Git::new(&sibling);
        fs::write(sibling.join("feature"), "new").unwrap();
        assert_eq!(
            sibling_merge(&repo.root, &sibling, false).await.unwrap()["dirtyWorktree"],
            true
        );
        git.run(&["add", "feature"]).await.unwrap();
        git.run(&["commit", "-qm", "feature"]).await.unwrap();
        let alias = repo.data.join("project-alias");
        symlink(&repo.root, &alias).unwrap();
        let preview = sibling_merge(&alias, &sibling, false).await.unwrap();
        assert_eq!(preview["aheadCount"], 1);
        assert_eq!(preview["canMerge"], true);
        assert_eq!(
            sibling_merge(&alias, &sibling, true).await.unwrap()["cleaned"],
            false
        );
        assert!(sibling.is_dir() && repo.root.join("feature").exists());
    }
    #[tokio::test]
    async fn dirty_snapshot_ignores_large_untracked_tree_and_preserves_index() {
        let repo = Repo::new().await;
        let source = Git::new(&repo.root);
        let head = source.oid("HEAD").await.unwrap();
        let dir = repo.root.join("untracked_bulk_directory_with_long_name");
        fs::create_dir(&dir).unwrap();
        for i in 0..1_500 {
            let name = format!("large_untracked_asset_filename_entry_padding_{i:04}.dat");
            fs::write(dir.join(name), "").unwrap();
        }
        assert!(source.status(false).await.unwrap().len() > 100_000);
        fs::write(repo.root.join("shared"), "staged\n").unwrap();
        source.run(&["add", "shared"]).await.unwrap();
        let index = source.run(&["write-tree"]).await.unwrap();
        fs::write(repo.root.join("shared"), "local edit\n").unwrap();

        let mut record =
            prepare_shared(&repo.root, &repo.data, &Uuid::new_v4().to_string(), "room")
                .await
                .unwrap();
        let path = resume(&repo.root, &repo.data, &record).await.unwrap();
        assert_eq!(
            fs::read_to_string(path.join("shared")).unwrap(),
            "local edit\n"
        );
        assert!(
            !path
                .join("untracked_bulk_directory_with_long_name")
                .exists()
        );

        fs::write(path.join("shared"), "local edit\nagent edit\n").unwrap();
        repo.review(&mut record).await;
        assert_eq!(repo.publish(&record).await.unwrap()["patched"], true);
        assert_eq!(repo.publish(&record).await.unwrap()["head"], head);
        assert_eq!(source.run(&["write-tree"]).await.unwrap(), index);
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "local edit\nagent edit\n"
        );
        cleanup(&repo.root, &repo.data, &record).await.unwrap();
    }
    #[tokio::test]
    async fn seal_detects_edits_even_when_assume_unchanged_is_set_in_worktree() {
        let repo = Repo::new().await;
        let (mut r, p) = repo.start().await;
        let wt_git = Git::new(&p);
        wt_git
            .run(&["update-index", "--assume-unchanged", "shared"])
            .await
            .unwrap();
        fs::write(p.join("shared"), "sneaky edit\n").unwrap();
        repo.review(&mut r).await;
        repo.publish(&r).await.unwrap();
        assert_eq!(
            fs::read_to_string(repo.root.join("shared")).unwrap(),
            "sneaky edit\n"
        );
    }
}
