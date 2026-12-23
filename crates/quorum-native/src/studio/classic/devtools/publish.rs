//! User-initiated Git actions. Keep process diagnostics, credentials and
//! repository configuration out of the room, including on failed pushes.
mod agent;
pub(crate) use agent::{publish_topic, push_topic, verify_topic};

use super::{
    Call, Result, Value, code,
    git::{self, GIT, git, valid_ref},
    json, save,
};
use crate::{accounts, source, tools};
use quorum_process::child;
use std::{collections::BTreeMap, path::Path, time::Duration};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub(super) async fn exec(
    root: &Path,
    cmd: Command,
    args: &[&str],
    error: &'static str,
) -> Result<String> {
    let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let child::AgentChild {
        stdin,
        stdout,
        mut stderr,
        mut guard,
    } = child::spawn_command(cmd, &args, root).map_err(|_| error)?;
    drop(stdin);
    let mut data = Vec::new();
    let mut out = stdout.take(1_000_001);
    let mut sink = tokio::io::sink();
    let result = timeout(Duration::from_secs(30), async {
        tokio::try_join!(
            guard.leader(),
            out.read_to_end(&mut data),
            tokio::io::copy(&mut stderr, &mut sink)
        )
    })
    .await;
    guard.stop().await.map_err(|_| "CLEANUP")?;
    if !matches!(result,Ok(Ok((status,_,_))) if status.success()) || data.len() > 1_000_000 {
        return Err(error);
    }
    String::from_utf8(data)
        .map(|s| s.trim().to_owned())
        .map_err(|_| error)
}

fn apply_gh_config(cmd: &mut Command) {
    if let Some(dir) = std::env::var_os("GH_CONFIG_DIR") {
        cmd.env("GH_CONFIG_DIR", dir);
    }
}

pub(super) fn command(name: &str) -> Result<Command> {
    let mut cmd = Command::new(tools::locate(name)?);
    cmd.env_clear()
        .env("HOME", tools::home()?)
        .env("PATH", tools::cli_path())
        .env("LANG", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    if name == "gh" {
        apply_gh_config(&mut cmd);
    }
    Ok(cmd)
}

fn write_git() -> Result<Command> {
    let mut cmd = command("git")?;
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .args(git::OPTIONS);
    Ok(cmd)
}

fn selection<'a>(raw: &'a str, body: &Value) -> Result<Vec<&'a str>> {
    let mut dirty = BTreeMap::new();
    for row in raw.split_terminator('\0') {
        let Some(path) = row.get(3..).filter(|s| code::allowed(s)) else {
            continue;
        };
        if !matches!(
            &row[..2],
            " M" | "M " | "MM" | " D" | "D " | "A " | "AM" | "??"
        ) {
            return Err("GIT_UNMERGED");
        }
        dirty.insert(path, &row[..2]);
    }
    let mut paths = Vec::new();
    if let Some(files) = body.get("files") {
        let files = files.as_array().ok_or("INVALID_INPUT")?;
        if files.len() > 512 {
            return Err("TOO_LARGE");
        }
        for raw in files {
            let path = raw.as_str().ok_or("INVALID_INPUT")?;
            let (&key, _) = dirty.get_key_value(path).ok_or("STALE_RUN")?;
            if !paths.contains(&key) {
                paths.push(key);
            }
        }
    } else {
        paths.extend(dirty.keys().copied());
    }
    if paths.is_empty() {
        return Err("NO_CHANGES");
    }
    if paths.len() > 512 || paths.iter().map(|s| s.len() + 1).sum::<usize>() > 90_000 {
        return Err("TOO_LARGE");
    }
    Ok(paths)
}

async fn identity(root: &Path, key: &str) -> Result<String> {
    let mut cmd = command("git")?;
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    let value = exec(root, cmd, &["config", "--get", key], "GIT_IDENTITY").await?;
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err("GIT_IDENTITY");
    }
    Ok(value)
}

pub(super) async fn commit(c: &Call<'_>, root: &Path) -> Result<Value> {
    let message = c.body["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 500 && !s.contains('\0'))
        .ok_or("INVALID_INPUT")?;
    git::check(root).await?;
    let (status, branch, name, email) = tokio::try_join!(
        git::raw_status(root),
        git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]),
        identity(root, "user.name"),
        identity(root, "user.email")
    )?;
    let paths = selection(&status, c.body)?;
    let mut new = Vec::new();
    for row in status.split_terminator('\0') {
        let Some(path) = row.get(3..).filter(|p| paths.contains(p)) else {
            continue;
        };
        if row.starts_with("?? ") {
            new.push(path);
        }
        if row.starts_with(" D ") || row.starts_with("D  ") {
            if !matches!(root.join(path).symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                return Err("WORKTREE_UNSAFE");
            }
        } else if code::size(root, path).is_none() {
            return Err("WORKTREE_UNSAFE");
        }
    }
    if !new.is_empty() {
        // Intent-to-add makes new paths eligible for --only without staging
        // the contents of new files or disturbing any existing staged hunk.
        let mut add = vec!["add", "--intent-to-add", "--"];
        add.extend(new);
        exec(root, write_git()?, &add, GIT).await?;
    }
    let mut cmd = write_git()?;
    cmd.env("GIT_AUTHOR_NAME", &name)
        .env("GIT_COMMITTER_NAME", &name)
        .env("GIT_AUTHOR_EMAIL", &email)
        .env("GIT_COMMITTER_EMAIL", &email);
    let mut args = vec!["commit", "--only", "--no-gpg-sign", "-m", message, "--"];
    args.extend_from_slice(&paths);
    exec(root, cmd, &args, "GIT_COMMIT").await?;
    let sha = git(root, &["rev-parse", "--short", "HEAD"]).await?;
    let text = format!("Git 커밋 완료 ({sha} · {branch}) {message}");
    save(
        c,
        json!({"committed":true,"sha":sha,"branch":branch,"message":message,"filesCommitted":paths}),
        Some(&text),
        |room| {
            super::super::workflow::commit::made(room, &sha, message, &paths);
            super::super::workflow::commit::stays(room, &sha, &branch, &paths);
            Ok(())
        },
    )
}

pub(super) async fn restore(root: &Path, body: &Value) -> Result<Value> {
    let path = body["path"]
        .as_str()
        .filter(|s| code::allowed(s))
        .ok_or("SOURCE_UNAVAILABLE")?;
    git::check(root).await?;
    let entry = git(root, &["ls-files", "--stage", "-z", "--", path]).await?;
    let record = entry
        .as_bytes()
        .strip_suffix(&[0])
        .and_then(source::regular);
    if record != Some(path) {
        return Err("SOURCE_UNAVAILABLE");
    }
    let head = git(root, &["ls-tree", "-z", "HEAD", "--", path]).await?;
    if !(head.starts_with("100644 blob ") || head.starts_with("100755 blob "))
        || head
            .split_once('\t')
            .map(|(_, name)| name.strip_suffix('\0'))
            != Some(Some(path))
    {
        return Err("SOURCE_UNAVAILABLE");
    }
    if code::size(root, path).is_none()
        && !matches!(root.join(path).symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return Err("SOURCE_UNAVAILABLE");
    }
    exec(
        root,
        write_git()?,
        &[
            "restore",
            "--source=HEAD",
            "--staged",
            "--worktree",
            "--",
            path,
        ],
        GIT,
    )
    .await?;
    Ok(json!({"restored":true,"path":path}))
}

pub(super) fn github_repo(origin: &str) -> Option<&str> {
    let path = origin
        .strip_prefix("https://github.com/")
        .or_else(|| origin.strip_prefix("git@github.com:"))
        .or_else(|| origin.strip_prefix("ssh://git@github.com/"))?;
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    if ![owner, repo].iter().all(|s| {
        !s.is_empty()
            && s.len() <= 100
            && !s.starts_with(['.', '-'])
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    }) {
        return None;
    }
    Some(path)
}

pub(super) async fn pull_request(c: &Call<'_>, root: &Path, account: &str) -> Result<Value> {
    let title = c.body["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 160 && !s.chars().any(char::is_control))
        .ok_or("INVALID_INPUT")?;
    let mut body = c
        .body
        .get("body")
        .map_or(Some(""), Value::as_str)
        .ok_or("INVALID_INPUT")?;
    if body.chars().count() > 8000 || body.contains('\0') {
        return Err("INVALID_INPUT");
    }
    if body.is_empty() {
        body = " ";
    }
    let base = c
        .body
        .get("base")
        .map_or(Some(""), Value::as_str)
        .ok_or("INVALID_INPUT")?;
    // The shared PR form omits draft. Only an explicit true requests a draft.
    let draft = c.body["draft"] == true;
    let push = c
        .body
        .get("push")
        .map_or(Some(true), Value::as_bool)
        .ok_or("INVALID_INPUT")?;
    if !base.is_empty() && !valid_ref(base) {
        return Err("INVALID_INPUT");
    }
    git::check(root).await?;
    let (branch, origin, push_origin) = tokio::try_join!(
        git(root, &["symbolic-ref", "--short", "--quiet", "HEAD"]),
        git(root, &["remote", "get-url", "--all", "origin"]),
        git(root, &["remote", "get-url", "--push", "--all", "origin"])
    )?;
    let repo = github_repo(&origin).ok_or("GH_REMOTE")?;
    if push && github_repo(&push_origin) != Some(repo)
        || !valid_ref(&branch)
        || matches!(branch.as_str(), "HEAD" | "main" | "master")
        || base == branch
    {
        return Err("GH_BRANCH");
    }
    let mut gh = command("gh")?;
    accounts::bind_gh(&mut gh, account).await?;
    if push {
        let keys = git(root, &["config", "--name-only", "--list", "-z"]).await?;
        if keys.split_terminator('\0').any(|k| {
            let k = k.to_ascii_lowercase();
            k.starts_with("http.")
                || k.starts_with("credential.")
                || k.starts_with("push.")
                || k.starts_with("remote.origin.")
                    && !matches!(
                        k.as_str(),
                        "remote.origin.url" | "remote.origin.fetch" | "remote.origin.pushurl"
                    )
        }) {
            return Err("GH_REMOTE");
        }
        let mut cmd = write_git()?;
        // A selected gh identity must cover the Git write too. Rewrite only
        // the verified GitHub SSH target for this process, keeping the named
        // remote and its upstream tracking intact. No global account switch.
        if !account.is_empty() {
            accounts::bind_gh(&mut cmd, account).await?;
            cmd.args([
                "-c",
                "url.https://github.com/.insteadOf=git@github.com:",
                "-c",
                "url.https://github.com/.insteadOf=ssh://git@github.com/",
                "-c",
                "http.followRedirects=false",
            ]);
        } else {
            // Git's gh credential helper must use the same login as gh pr create.
            apply_gh_config(&mut cmd);
            if let Some(socket) = std::env::var_os("SSH_AUTH_SOCK") {
                cmd.env("SSH_AUTH_SOCK", socket);
            }
        }
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        exec(
            root,
            cmd,
            &[
                "-c",
                "protocol.https.allow=always",
                "-c",
                if account.is_empty() {
                    "protocol.ssh.allow=always"
                } else {
                    "protocol.ssh.allow=never"
                },
                "-c",
                "credential.https://github.com.helper=!gh auth git-credential",
                "push",
                "--no-force",
                "--no-follow-tags",
                "--recurse-submodules=no",
                "-u",
                "origin",
                &refspec,
            ],
            "GH_PUSH",
        )
        .await?;
    }
    let mut args = vec![
        "pr", "create", "--repo", repo, "--head", &branch, "--title", title, "--body", body,
    ];
    if draft {
        args.push("--draft");
    }
    if !base.is_empty() {
        args.extend(["--base", base]);
    }
    let response = exec(
        root,
        gh,
        &args,
        if push {
            "GH_CREATE_AFTER_PUSH"
        } else {
            "GH_CREATE"
        },
    )
    .await?;
    let prefix = format!("https://github.com/{repo}/pull/");
    let url = response
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| {
            line.strip_prefix(&prefix)
                .is_some_and(|id| id.parse::<u64>().is_ok_and(|id| id > 0))
        })
        .ok_or("GH_URL")?;
    let text = format!("GitHub PR 생성됨 ({branch}) {url}");
    save(
        c,
        json!({"url":url,"branch":branch,"title":title,"draft":draft,"pushed":push,"base":base}),
        Some(&text),
        |_| Ok(()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_is_exact_and_protects_staged_secrets() {
        let raw = "M  .env\0 M a/b\0?? c\0MM d\0";
        assert_eq!(selection(raw, &json!({})).unwrap(), ["a/b", "c", "d"]);
        assert_eq!(selection(raw, &json!({"files":["d","d"]})).unwrap(), ["d"]);
        for v in [
            json!([]),
            json!([".env"]),
            json!(["a"]),
            json!(["*"]),
            json!("c"),
        ] {
            assert!(selection(raw, &json!({"files":v})).is_err());
        }
    }
    #[test]
    fn publication_accepts_single_github_origin_only() {
        assert_eq!(github_repo("git@github.com:a/b.git"), Some("a/b"));
        assert_eq!(github_repo("https://github.com/a/b"), Some("a/b"));
        for url in [
            "https://a@github.com/a/b",
            "https://github.com/a/b?auth=x",
            "git@example.com:a/b",
            "https://github.com/a/b\nother",
            "https://github.com/a/..",
        ] {
            assert_eq!(github_repo(url), None);
        }
    }
}
