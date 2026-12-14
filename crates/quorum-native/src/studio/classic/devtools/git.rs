//! Derive all path choices from the granted checkout. A single exact, literal
//! path is required for a diff or restore, never a directory or a pathspec.
use super::{Result, Value, code, json};
use crate::{tools, undo};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) const GIT: &str = "GIT";
const LIMIT: u64 = 4 * 1024 * 1024;

pub(super) const OPTIONS: &[&str] = &[
    "--literal-pathspecs",
    "--no-optional-locks",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
    "-c",
    "core.quotePath=false",
    "-c",
    "submodule.recurse=false",
    "-c",
    "gc.auto=0",
    "-c",
    "maintenance.auto=false",
    "-c",
    "protocol.allow=never",
    "-c",
    "commit.gpgSign=false",
];

async fn bytes(root: &Path, args: &[&str], limit: u64) -> Result<(Vec<u8>, bool)> {
    tools::git_bytes(root, &[OPTIONS, args].concat(), limit).await
}

pub(super) async fn git(root: &Path, args: &[&str]) -> Result<String> {
    let (data, truncated) = bytes(root, args, LIMIT).await?;
    if truncated {
        return Err("TOO_LARGE");
    }
    String::from_utf8(data)
        .map(|s| s.strip_suffix('\n').unwrap_or(&s).to_owned())
        .map_err(|_| GIT)
}

pub(super) async fn check(root: &Path) -> Result<()> {
    let checkout = root.to_owned();
    super::super::project_read(move || {
        if checkout.canonicalize().ok().as_ref() != Some(&checkout) {
            return Err("PROJECT");
        }
        check_registration(&checkout)
    })
    .await?;
    let top = git(root, &["rev-parse", "--show-toplevel"]).await?;
    if Path::new(&top) != root {
        return Err("GIT_ROOT_REQUIRED");
    }
    let keys = git(root, &["config", "--name-only", "--list", "-z"]).await?;
    for key in keys.split_terminator('\0') {
        let key = key.to_ascii_lowercase();
        if key.starts_with("filter.")
            || key.ends_with(".driver")
            || key.ends_with(".mergeoptions")
            || key.starts_with("url.")
            || matches!(
                key.as_str(),
                "core.worktree"
                    | "core.sparsecheckout"
                    | "extensions.partialclone"
                    | "core.alternaterefscommand"
                    | "core.attributesfile"
                    | "core.sshcommand"
                    | "core.gitproxy"
            )
        {
            return Err("WORKTREE_UNSAFE");
        }
    }
    Ok(())
}

// A forged .git link or gitfile could redirect a restore or commit to the
// index and refs of an unrelated repository. Require both worktree links.
pub(super) fn check_registration(root: &Path) -> Result<()> {
    let marker = root.join(".git");
    let meta = marker.symlink_metadata().map_err(|_| "GIT_ROOT_REQUIRED")?;
    if meta.is_dir() {
        return Ok(());
    }
    if !meta.is_file() {
        return Err("WORKTREE_UNSAFE");
    }
    let raw = quorum_files::read_bounded(&marker, 8192).map_err(|_| "WORKTREE_UNSAFE")?;
    let dir = raw
        .trim_end()
        .strip_prefix("gitdir: ")
        .ok_or("WORKTREE_UNSAFE")?;
    let dir = Path::new(dir);
    if !dir.is_absolute()
        || dir.canonicalize().ok().as_deref() != Some(dir)
        || dir.parent().and_then(Path::file_name) != Some(std::ffi::OsStr::new("worktrees"))
    {
        return Err("WORKTREE_UNSAFE");
    }
    let backlink =
        quorum_files::read_bounded(&dir.join("gitdir"), 8192).map_err(|_| "WORKTREE_UNSAFE")?;
    if Path::new(backlink.trim_end()) != marker {
        return Err("WORKTREE_UNSAFE");
    }
    Ok(())
}

pub(super) async fn raw_status(root: &Path) -> Result<String> {
    git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--ignore-submodules=all",
            "--",
            ".",
        ],
    )
    .await
}

fn summary(raw: &str) -> Value {
    let mut files = Vec::new();
    let mut staged = Vec::new();
    let mut unstaged = Vec::new();
    let mut untracked = Vec::new();
    let mut skipped = 0;
    let mut truncated = false;
    for row in raw.split_terminator('\0') {
        if files.len() == 10_000 {
            truncated = true;
            break;
        }
        let Some(path) = row.get(3..).filter(|p| code::allowed(p)) else {
            skipped += 1;
            continue;
        };
        let Some(xy) = row.get(..2) else { continue };
        let other = xy == "??";
        let in_index = !other && !xy.starts_with(' ');
        let in_tree = !other && !xy.ends_with(' ');
        if other {
            untracked.push(path);
        }
        if in_index {
            staged.push(path);
        }
        if in_tree {
            unstaged.push(path);
        }
        files.push(
            json!({"path":path,"status":xy.trim(),"after":xy,"before":"",
            "staged":in_index,"unstaged":in_tree,"untracked":other}),
        );
    }
    json!({"files":files,"staged":staged,"unstaged":unstaged,"untracked":untracked,
        "dirtyCount":files.len(),"changedCount":files.len(),"hasChanges":!files.is_empty(),
        "stagedCount":staged.len(),"unstagedCount":unstaged.len(),"untrackedCount":untracked.len(),
        "skippedSensitive":skipped,"truncated":truncated})
}

fn worktrees(raw: &str, root: &Path, allowed: &[String]) -> Vec<Value> {
    raw.split("\0\0")
        .filter_map(|record| {
            let fields = record.split('\0').collect::<Vec<_>>();
            let get = |prefix: &str| fields.iter().find_map(|s| s.strip_prefix(prefix));
            let path = get("worktree ")?;
            if Path::new(path) != root && !allowed.iter().any(|v| v == path) {
                return None;
            }
            let branch = get("branch refs/heads/").unwrap_or(if fields.contains(&"detached") {
                "detached"
            } else {
                ""
            });
            let head = get("HEAD ")
                .unwrap_or_default()
                .chars()
                .take(12)
                .collect::<String>();
            Some(json!({"path":path,"head":head,"main":Path::new(path)==root,"branch":branch}))
        })
        .collect()
}

async fn digest(root: &Path, raw: &str) -> Result<Value> {
    let head = git(root, &["rev-parse", "--verify", "HEAD"])
        .await
        .unwrap_or_default();
    let base = if head.is_empty() { "--cached" } else { "HEAD" };
    let (diff, _) = bytes(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--ignore-submodules=all",
            base,
            "--",
            ".",
        ],
        120_000,
    )
    .await?;
    let safe = raw
        .split_terminator('\0')
        .filter(|row| row.get(3..).is_some_and(code::allowed))
        .collect::<Vec<_>>()
        .join("\n");
    let hash = Sha256::new()
        .chain_update(safe)
        .chain_update("\n---\n")
        .chain_update(diff)
        .finalize();
    Ok(json!({"isGit":true,"head":head,"diffHash":&format!("{hash:x}")[..16]}))
}

pub(crate) async fn fingerprint(root: &Path) -> Result<Value> {
    match check(root).await {
        Ok(()) => digest(root, &raw_status(root).await?).await,
        Err("GIT" | "CLI_MISSING" | "GIT_ROOT_REQUIRED") => {
            Ok(json!({"isGit":false,"head":"","diffHash":""}))
        }
        Err(e) => Err(e),
    }
}

fn draft(files: &[Value], branch: &str) -> Value {
    let paths = files
        .iter()
        .filter_map(|f| f["path"].as_str())
        .collect::<Vec<_>>();
    let message = match paths.as_slice() {
        [] if branch.is_empty() || branch == "HEAD" => String::new(),
        [] => format!("Changes on {branch}"),
        [only] => format!("Update {only}"),
        _ => {
            let names = paths
                .iter()
                .take(3)
                .filter_map(|p| p.rsplit('/').next())
                .collect::<Vec<_>>()
                .join(", ");
            let rest = if paths.len() > 3 {
                format!(" (+{} more)", paths.len() - 3)
            } else {
                String::new()
            };
            format!("Update {names}{rest}")
        }
    };
    let body = if paths.is_empty() {
        String::new()
    } else {
        format!(
            "Changed files:\n- {}",
            paths[..paths.len().min(15)].join("\n- ")
        )
    };
    json!({"title":message,"message":message,"body":body})
}

pub(super) fn empty() -> Value {
    let mut view = summary("");
    view.as_object_mut().unwrap().extend(
        json!({"isGit":false,"branch":"","worktrees":[],
        "head":"","diffHash":"","defaultBranch":"","hasRemote":false,"aheadCount":0,
        "ghAvailable":false,"draft":draft(&[],"")})
        .as_object()
        .unwrap()
        .clone(),
    );
    view
}

pub(super) async fn status(root: &Path, workflow: bool, data: Option<&Path>) -> Result<Value> {
    match check(root).await {
        Ok(()) => (),
        Err("GIT" | "CLI_MISSING" | "GIT_ROOT_REQUIRED") => return Ok(empty()),
        Err(e) => return Err(e),
    }
    let (raw, branch) = tokio::try_join!(raw_status(root), async {
        Ok::<_, &'static str>(
            git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
                .await
                .unwrap_or_else(|_| "HEAD".into()),
        )
    })?;
    let mut result = summary(&raw);
    result["isGit"] = json!(true);
    result["branch"] = json!(branch);
    if workflow {
        let (remotes, default_ref, upstream) = tokio::join!(
            git(root, &["remote"]),
            git(root, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
            git(root, &["rev-parse", "--abbrev-ref", "@{u}"])
        );
        let default = default_ref
            .as_deref()
            .ok()
            .and_then(|r| r.strip_prefix("refs/remotes/origin/"))
            .unwrap_or("main");
        let compare = upstream.as_deref().unwrap_or(default);
        result["defaultBranch"] = json!(default);
        result["hasRemote"] = json!(remotes?.lines().any(|r| r == "origin"));
        result["ghAvailable"] = json!(tools::locate("gh").is_ok());
        let ahead = if branch != "HEAD" && compare != branch && valid_ref(compare) {
            git(
                root,
                &[
                    "rev-list",
                    "--count",
                    "--end-of-options",
                    &format!("{compare}..HEAD"),
                    "--",
                ],
            )
            .await
            .ok()
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or_default()
        } else {
            0
        };
        result["aheadCount"] = json!(ahead);
        result["draft"] = draft(result["files"].as_array().ok_or(GIT)?, &branch);
        if result["hasChanges"] == false && branch != default && valid_ref(default) {
            if let Ok(log) = git(
                root,
                &[
                    "log",
                    "--oneline",
                    "--no-show-signature",
                    "-n",
                    "10",
                    "--end-of-options",
                    &format!("{default}..HEAD"),
                    "--",
                ],
            )
            .await
            {
                if !log.is_empty() {
                    result["draft"]["body"] = json!(format!(
                        "Commits:\n- {}",
                        log.lines().collect::<Vec<_>>().join("\n- ")
                    ));
                }
            }
        }
    } else {
        let (trees, fp) = tokio::try_join!(
            git(root, &["worktree", "list", "--porcelain", "-z"]),
            digest(root, &raw)
        )?;
        result["head"] = fp["head"].clone();
        result["diffHash"] = fp["diffHash"].clone();
        let allowed = data
            .map(|dir| crate::isolation::available(&trees, root, dir))
            .unwrap_or_default();
        result["worktrees"] = json!(worktrees(&trees, root, &allowed));
        result["files"].as_array_mut().ok_or(GIT)?.truncate(40);
    }
    Ok(result)
}

pub(super) fn valid_ref(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 240
        && !branch.starts_with(['-', '/'])
        && !branch.contains("..")
        && !branch.contains("//")
        && !branch.ends_with(['.', '/'])
        && branch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
        && branch
            .split('/')
            .all(|p| !p.starts_with('.') && !p.ends_with(".lock"))
}

pub(super) fn no_diff(path: &str, kind: &str) -> Value {
    json!({"path":path,"kind":kind,"content":"","truncated":false})
}

pub(super) async fn diff(root: &Path, path: &str) -> Result<Value> {
    if !code::allowed(path) {
        return Ok(no_diff(path, "denied"));
    }
    check(root).await?;
    let status = git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--ignore-submodules=all",
            "--",
            path,
        ],
    )
    .await?;
    let mut rows = status.split_terminator('\0');
    let Some(row) = rows.next() else {
        return Ok(no_diff(path, "empty"));
    };
    if row.get(3..) != Some(path) || rows.next().is_some() {
        return Ok(no_diff(path, "unavailable"));
    }
    if code::size(root, path).is_none()
        && !matches!(root.join(path).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(no_diff(path, "denied"));
    }
    let (kind, raw, truncated) = if row.starts_with("?? ") {
        let Some(size) = code::size(root, path) else {
            return Ok(no_diff(path, "unavailable"));
        };
        if size > 512 * 1024 {
            return Ok(no_diff(path, "unavailable"));
        }
        let Ok(source) = undo::read_text(root, path, 512 * 1024) else {
            return Ok(no_diff(path, "binary"));
        };
        let lines = source.lines().collect::<Vec<_>>();
        let raw = format!(
            "--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n+{}",
            lines.len(),
            lines.join("\n+")
        );
        ("new", raw, false)
    } else {
        let head = if git(root, &["rev-parse", "--verify", "HEAD"]).await.is_ok() {
            "HEAD"
        } else {
            "--cached"
        };
        let (data, truncated) = bytes(
            root,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
                "--ignore-submodules=all",
                head,
                "--",
                path,
            ],
            80_000,
        )
        .await?;
        let raw = String::from_utf8_lossy(&data).into_owned();
        if raw
            .lines()
            .any(|s| s.starts_with("Binary files ") && s.ends_with(" differ"))
        {
            return Ok(no_diff(path, "binary"));
        }
        if raw.is_empty() {
            return Ok(no_diff(path, "empty"));
        }
        ("diff", raw, truncated)
    };
    let content = raw.chars().take(80_000).collect::<String>();
    Ok(
        json!({"path":path,"kind":kind,"content":content,"truncated":truncated||content.len()<raw.len()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_git_marker_cannot_grant_an_unrelated_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let other = root.join("unrelated");
        std::fs::create_dir(&other).unwrap();
        let marker = root.join(".git");
        std::fs::write(&marker, format!("gitdir: {}", other.display())).unwrap();
        assert_eq!(check_registration(&root), Err("WORKTREE_UNSAFE"));
        let linked = root.join("linked");
        std::fs::create_dir(&linked).unwrap();
        std::os::unix::fs::symlink(&other, linked.join(".git")).unwrap();
        assert_eq!(check_registration(&linked), Err("WORKTREE_UNSAFE"));
    }
    #[test]
    fn staged_unstaged_and_untracked_counts_are_independent() {
        let result = summary("MM src/test.rs\0 M a b\0?? c\0?? .env\0A  secret.key\0");
        assert_eq!(result["stagedCount"], 1);
        assert_eq!(result["unstagedCount"], 2);
        assert_eq!(result["untrackedCount"], 1);
        assert_eq!(result["skippedSensitive"], 2);
        assert_eq!(result["files"][1]["path"], "a b");
        assert_eq!(
            draft(result["files"].as_array().unwrap(), "main")["title"],
            "Update test.rs, a b, c"
        );
    }
    #[test]
    fn ref_names_and_worktrees_cannot_expand_the_grant() {
        assert!(valid_ref("fiture/my-branch"));
        for val in [
            "-f",
            "+HEAD",
            "refs/../a",
            "main:danger",
            "a.lock",
            "foo//bar",
            "a\nb",
        ] {
            assert!(!valid_ref(val));
        }
        let raw = "worktree /main\0branch refs/heads/main\0\0worktree /other\0detached\0\0";
        assert_eq!(worktrees(raw, Path::new("/main"), &[]).len(), 1);
        assert_eq!(
            worktrees(raw, Path::new("/main"), &["/other".into()])[1]["branch"],
            "detached"
        );
    }
}
