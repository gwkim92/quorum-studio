//! User-initiated Git actions. Keep process diagnostics, credentials and
//! repository configuration out of the room, including on failed pushes.
mod agent;
mod intent;
pub(crate) use agent::{publish_topic, push_topic, verify_topic};
pub(crate) use intent::settle;

use super::{
    Call, Place, Result, Value, changes,
    git::{self, GIT, git, valid_ref},
    json, save, save_room,
};
use crate::{
    accounts, git_call, refusal,
    studio::{Shared, kept},
    tools,
};
use intent::Intent;
use quorum_process::child;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub(super) async fn exec(
    root: &Path,
    cmd: Command,
    args: &[&str],
    error: &'static str,
) -> Result<String> {
    let args = if Path::new(cmd.as_std().get_program()).ends_with("git") {
        git_call::complete(args)
    } else {
        args.iter().map(|s| s.to_string()).collect()
    };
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

async fn identity(root: &Path, key: &str) -> Result<String> {
    let mut cmd = command("git")?;
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    let value = exec(root, cmd, &["config", "--get", key], "GIT_IDENTITY").await?;
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err("GIT_IDENTITY");
    }
    Ok(value)
}

/// Without the developer tools of macOS its own Git only opens a window that
/// offers to install them. Asking where they are opens none.
#[cfg(target_os = "macos")]
async fn usable() -> bool {
    let Ok(git) = tools::locate("git") else {
        return false;
    };
    let mut ask = Command::new("/usr/bin/xcode-select");
    ask.env_clear();
    let tools = exec(Path::new("/"), ask, &["-p"], GIT).await;
    works(&git, tools.ok().as_deref())
}

#[cfg(target_os = "macos")]
fn works(git: &Path, tools: Option<&str>) -> bool {
    let real = |dir| tools::executable(&Path::new(dir).join("usr/bin/git"));
    git != Path::new("/usr/bin/git") || tools.is_some_and(real)
}

/// A new folder becomes a repository with an empty first commit. Undoing,
/// working copies and the list of changes start from one. Only the folder
/// itself is written.
#[cfg(target_os = "macos")]
pub(crate) async fn begin(root: &Path) -> Result<()> {
    if !usable().await {
        return Err(GIT);
    }
    let init = "-c init.defaultBranch=main init --quiet --template=";
    let init: Vec<_> = init.split(' ').collect();
    exec(root, write_git()?, &init, GIT).await?;
    // Asked in here, because the settings can depend on the place.
    let known = tokio::try_join!(identity(root, "user.name"), identity(root, "user.email"));
    let (name, email) = known.unwrap_or_else(|_| ("Quorum".into(), "quorum@localhost".into()));
    let mut cmd = write_git()?;
    cmd.env("GIT_AUTHOR_NAME", &name)
        .env("GIT_COMMITTER_NAME", &name)
        .env("GIT_AUTHOR_EMAIL", &email)
        .env("GIT_COMMITTER_EMAIL", &email);
    let first = [
        "commit",
        "--allow-empty",
        "--no-gpg-sign",
        "-m",
        "Initial commit",
    ];
    exec(root, cmd, &first, "GIT_COMMIT").await?;
    Ok(())
}

/// A commit without a branch would be lost with the next switch.
async fn current_branch(root: &Path) -> Result<String> {
    let name = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).await;
    name.map_err(|code| match code {
        git::GIT => refusal::explain(
            code,
            "선택된 브랜치가 없어 커밋하지 않았습니다. 브랜치를 만들거나 선택한 뒤 다시 커밋하세요.".into(),
        ),
        code => code,
    })
}

/// `turn` keeps others out of the project until the commit is made or taken
/// back, even if nobody waits for the answer any more.
pub(super) async fn commit(c: &Call<'_>, root: PathBuf, turn: Place) -> Result<Value> {
    let message = c.body["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 500 && !s.contains('\0'))
        .ok_or("INVALID_INPUT")?
        .to_owned();
    git::check(&root).await?;
    let (status, branch, name, email) = tokio::try_join!(
        git::raw_status(&root),
        current_branch(&root),
        identity(&root, "user.name"),
        identity(&root, "user.email")
    )?;
    // The page may name the branch that it showed.
    if c.body["branch"]
        .as_str()
        .is_some_and(|shown| shown != branch)
    {
        let text = format!(
            "그사이 브랜치가 바뀌어 커밋하지 않았습니다. 지금 브랜치는 {branch}입니다. 이 브랜치가 맞으면 다시 커밋하세요."
        );
        return Err(refusal::explain("BRANCH_CHANGED", text));
    }
    let (taken, left_out) = changes::selection(git::inspected(&root, &status).await?, c.body)?;
    for entry in &taken {
        if root.join(entry.path).symlink_metadata().is_err() != entry.deleted() {
            return Err(refusal::file("STALE_RUN", entry.path));
        }
    }
    let new = taken.iter().filter(|entry| entry.untracked());
    let work = Commit {
        app: c.entry.app.clone(),
        room: c.room.to_owned(),
        root,
        branch,
        message,
        name,
        email,
        new: new.map(|entry| entry.path.to_owned()).collect(),
        paths: taken.iter().map(|entry| entry.path.to_owned()).collect(),
        left_out,
    };
    refusal::detached(async move {
        let _turn = turn;
        work.run().await
    })
    .await
}

/// One validated request, independent of the connection that asked for it.
struct Commit {
    app: Shared,
    room: String,
    root: PathBuf,
    branch: String,
    message: String,
    name: String,
    email: String,
    /// The files that Git does not track yet.
    new: Vec<String>,
    paths: Vec<String>,
    left_out: Vec<Value>,
}

impl Commit {
    async fn run(self) -> Result<Value> {
        let root = &self.root;
        let data = {
            let s = self.app.lock().map_err(|_| "STATE")?;
            s.file.parent().ok_or("INVALID_STORE")?.to_owned()
        };
        let mut cmd = write_git()?;
        cmd.env("GIT_AUTHOR_NAME", &self.name)
            .env("GIT_COMMITTER_NAME", &self.name)
            .env("GIT_AUTHOR_EMAIL", &self.email)
            .env("GIT_COMMITTER_EMAIL", &self.email);
        let mut args = vec![
            "commit",
            "--only",
            "--no-gpg-sign",
            "-m",
            &self.message,
            "--",
        ];
        args.extend(self.paths.iter().map(String::as_str));
        let intent = match Intent::announce(root, &data, self.new.clone()).await {
            Ok(intent) => intent,
            Err(code) => return Err(held(root, code).await),
        };
        let made = match exec(root, cmd, &args, "GIT_COMMIT").await {
            Err(code) => Err(held(root, code).await),
            made => made,
        };
        intent.close().await;
        made?;
        let sha = git(root, &["rev-parse", "--short", "HEAD"]).await?;
        let (branch, message) = (&self.branch, &self.message);
        let subject = subject(message);
        let text = entry(&sha, message, branch, &self.paths, &self.left_out);
        let out = json!({"committed":true,"sha":sha,"branch":branch,"message":message,
            "filesCommitted":self.paths,"leftOut":self.left_out});
        let paths: Vec<_> = self.paths.iter().map(String::as_str).collect();
        save_room(&self.app, &self.room, out, Some(&text), |room| {
            kept::committed(room, &self.paths);
            super::super::workflow::commit::made(room, &sha, subject, &paths);
            Ok(())
        })
    }
}

/// Git takes one writer at a time. That is the usual reason of a failure, and
/// the only one that goes away by itself.
async fn held(root: &Path, code: &'static str) -> &'static str {
    let lock = git(root, &["rev-parse", "--git-path", "index.lock"]).await;
    let lock = lock.map(|lock| root.join(lock)).ok();
    if let Some(lock) = lock.filter(|lock| lock.symlink_metadata().is_ok()) {
        let text = format!(
            "다른 Git 작업이 이 저장소를 쓰고 있어 커밋하지 못했습니다. 그 작업이 끝난 뒤 다시 커밋하세요. 실행 중인 Git 작업이 없으면 남아 있는 잠금 파일을 지우고 다시 커밋하세요. 잠금 파일: {}",
            lock.display()
        );
        return refusal::explain(code, text);
    }
    code
}

/// The first line is the name of a commit, here and in every list of Git.
fn subject(message: &str) -> &str {
    message.lines().next().unwrap_or_default().trim_end()
}

/// What the conversation keeps. The page shows the first line and folds the
/// rest, so the first line has to say everything that is needed there.
fn entry(sha: &str, message: &str, branch: &str, paths: &[String], left_out: &[Value]) -> String {
    const LISTED: usize = 20;
    let subject = subject(message);
    let mut lines = vec![format!("커밋 {sha} · {subject}")];
    let body = message.lines().skip(1).map(str::trim_end);
    lines.extend(body.filter(|line| !line.is_empty()).map(str::to_owned));
    lines.push(format!("브랜치 {branch} · 파일 {}개", paths.len()));
    lines.extend(paths.iter().take(LISTED).cloned());
    if paths.len() > LISTED {
        lines.push(format!("그 밖의 파일 {}개", paths.len() - LISTED));
    }
    if !left_out.is_empty() {
        lines.push(format!("넣지 않은 파일: {}", refusal::names(left_out)));
    }
    lines.join("\n")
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
    use super::{super::lab_tests::Lab, *};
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

    #[tokio::test]
    async fn a_commit_that_another_git_holds_up_says_so() {
        let lab = Lab::new(&[("a.txt", "one\n")]).await;
        let reason = || async {
            let failed = async { Err::<(), _>(held(&lab.project, "GIT_COMMIT").await) };
            let (code, details) = refusal::scope(failed).await.unwrap_err();
            assert_eq!(code, "GIT_COMMIT");
            json!(details).to_string()
        };
        assert_eq!(reason().await, "[]");
        std::fs::write(lab.project.join(".git/index.lock"), "").unwrap();
        let told = reason().await;
        assert!(told.contains("다른 Git 작업이 이 저장소를"));
        let lock = lab.project.join(".git/index.lock");
        assert!(told.contains(lock.to_str().unwrap()), "{told}");
    }

    #[tokio::test]
    async fn a_commit_goes_only_to_the_branch_that_the_page_named() {
        let lab = Lab::new(&[("a.txt", "one\n")]).await;
        lab.run(
            json!({"id":"a","batch":"a","classic":true,"mode":"discuss","status":"done",
            "steps":[]}),
        );
        let run = async |args: &[&str]| git(&lab.project, args).await.unwrap();
        run(&["config", "user.name", "t"]).await;
        run(&["config", "user.email", "t@localhost"]).await;
        lab.write(&[("a.txt", "two\n")]);
        let view = git::status(&lab.project, true, None).await.unwrap();
        assert_eq!(
            (&view["branch"], &view["checksBranch"]),
            (&json!("main"), &json!(true))
        );
        run(&["checkout", "-q", "-b", "feature"]).await;
        let mut body = json!({"message":"Save","files":["a.txt"],"branch":"main"});
        let refused = lab.post("git-commit", body.clone());
        let (code, details) = refusal::scope(refused).await.unwrap_err();
        assert_eq!((code, crate::errors::status(code)), ("BRANCH_CHANGED", 409));
        assert!(refusal::sentence("", &details).contains("feature"));
        assert_eq!(run(&["log", "-1", "--format=%s"]).await, "all");
        body["branch"] = json!("feature");
        lab.post("git-commit", body).await.unwrap();
        assert_eq!(run(&["log", "-1", "--format=%s"]).await, "Save");
        // An older page names no branch.
        lab.write(&[("a.txt", "three\n")]);
        let body = json!({"message":"Again","files":["a.txt"]});
        lab.post("git-commit", body).await.unwrap();
        assert_eq!(run(&["log", "-1", "--format=%s"]).await, "Again");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn git_of_macos_is_left_alone_without_its_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let tools = tmp.path().to_str().unwrap();
        let shim = Path::new("/usr/bin/git");
        assert!(!works(shim, None));
        assert!(!works(shim, Some(tools)));
        std::fs::create_dir_all(tmp.path().join("usr/bin")).unwrap();
        std::os::unix::fs::symlink("/bin/ls", tmp.path().join("usr/bin/git")).unwrap();
        assert!(works(shim, Some(tools)));
        assert!(works(Path::new("/opt/homebrew/bin/git"), None));
    }

    #[test]
    fn a_commit_is_one_line_with_its_details_below() {
        let paths = |count| (0..count).map(|at| format!("f{at}.js")).collect::<Vec<_>>();
        let message = "할인 계산 순서 수정\r\n\r\n할인 조합 테스트 추가";
        assert_eq!(subject(message), "할인 계산 순서 수정");
        assert_eq!(
            entry("a1b2c3d", message, "feature/coupon", &paths(2), &[]),
            "커밋 a1b2c3d · 할인 계산 순서 수정\n할인 조합 테스트 추가\n브랜치 feature/coupon · 파일 2개\nf0.js\nf1.js"
        );
        let left_out = [json!({"path":".env"})];
        let long = entry("a1b2c3d", "정리", "main", &paths(22), &left_out);
        let lines: Vec<_> = long.lines().collect();
        assert_eq!(
            lines[..2],
            ["커밋 a1b2c3d · 정리", "브랜치 main · 파일 22개"]
        );
        assert_eq!(
            lines[21..],
            ["f19.js", "그 밖의 파일 2개", "넣지 않은 파일: .env"]
        );
    }
}
