//! Project-local noninteractive commands. Human history and the scoped
//! agent process registry are separate. A reload never starts a job.
mod agent;
use crate::{
    Result,
    studio::{
        Shared,
        classic::devtools::{GhRead, terminal_account},
    },
};
pub(crate) use agent::{agent_tools, denied_command};
use quorum_process::child;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::{oneshot, watch},
};
use uuid::Uuid;

const OUTPUT_BYTES: usize = 64 * 1024;
const HISTORY: usize = 20;
const INVALID: &str = "INVALID_INPUT";

#[derive(Clone, Default)]
pub(crate) struct Terminal(Arc<Mutex<Session>>);

#[derive(Default)]
struct Session {
    closing: bool,
    revision: u64,
    cancel: Option<watch::Sender<bool>>,
    entries: VecDeque<Entry>,
    managed: Vec<agent::Managed>,
}

struct Entry {
    id: Uuid,
    owner: Option<String>,
    pid: Option<u32>,
    command: String,
    status: &'static str,
    output: VecDeque<u8>,
    truncated: bool,
    code: Option<i32>,
    start: Instant,
    elapsed: Option<Duration>,
}
impl Entry {
    fn append(&mut self, bytes: &[u8]) {
        let skip = (self.output.len() + bytes.len()).saturating_sub(OUTPUT_BYTES);
        if skip != 0 {
            self.truncated = true;
            self.output.drain(..skip.min(self.output.len()));
        }
        self.output
            .extend(&bytes[bytes.len().saturating_sub(OUTPUT_BYTES)..]);
    }
    fn view(&mut self) -> Value {
        let data = self.output.make_contiguous();
        json!({"id":self.id.to_string(),"command":self.command,"status":self.status,
            "output":String::from_utf8_lossy(data),"truncated":self.truncated,"exitCode":self.code,
            "durationMs":self.elapsed.unwrap_or_else(||self.start.elapsed()).as_millis()})
    }
}
impl Session {
    fn job(&mut self, id: Uuid) -> Option<&mut Entry> {
        if let Some(job) = self.entries.back_mut().filter(|job| job.id == id) {
            return Some(job);
        }
        self.managed
            .iter_mut()
            .find(|job| job.entry.id == id)
            .map(|job| &mut job.entry)
    }

    fn state(&mut self, after: Option<u64>, latest: Option<&str>) -> Value {
        let mut result = json!({"revision":self.revision,"running":self.cancel.is_some()});
        if after == Some(self.revision) {
            return result;
        }
        // Only the newest command can change. An id mismatch covers starts,
        // history eviction and clears from a second tab.
        if let Some(job) = self
            .entries
            .back_mut()
            .filter(|e| latest.is_some_and(|id| id == e.id.to_string()))
        {
            result["latest"] = job.view();
        } else {
            result["entries"] = Value::Array(self.entries.iter_mut().map(Entry::view).collect());
        }
        result
    }
}

impl Terminal {
    pub(crate) fn running(&self) -> bool {
        self.0
            .lock()
            .is_ok_and(|s| s.cancel.is_some() || s.managed.iter().any(agent::Managed::running))
    }

    pub(crate) fn request(&self, app: &Shared, body: Value) -> Result<Value> {
        self.scoped(app, body, None, None)
    }

    pub(crate) fn room_jobs(&self, room: &str) -> Result<Value> {
        let mut state = self.0.lock().map_err(|_| "STATE")?;
        let mut jobs: Vec<_> = state.entries.back_mut().filter(|job| {
            job.owner.as_deref()==Some(room) && job.elapsed.is_none()
        }).into_iter().map(|job| {
            let output = String::from_utf8_lossy(job.output.make_contiguous());
            let mut tail:Vec<_> = output.lines().rev().take(30).collect();
            tail.reverse();
            json!({"id":job.id.to_string(), "pid":job.pid,"name":job.command.split_whitespace().next(),
                   "command":job.command,"status":job.status,"logsTail":tail})
        }).collect();
        jobs.extend(
            state
                .managed
                .iter_mut()
                .filter(|job| job.room == room)
                .map(|job| job.summary(30)),
        );
        Ok(json!({"daemons":jobs}))
    }

    pub(crate) fn stop_room_job(&self, app: &Shared, room: &str, id: &str) -> Result<Value> {
        if let Ok(mut s) = self.0.lock() {
            if let Some(job) = s.managed.iter_mut().find(|job| job.matches(room, id)) {
                return Ok(job.stop());
            }
        }
        self.scoped(app, json!({"action":"stop","id":id}), Some(room), None)?;
        Ok(json!({"id":id,"status":"stopping"}))
    }

    pub(crate) async fn command(&self, app: &Shared, room: &str, body: &Value) -> Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.scoped(
            app,
            json!({"action":"start","command":body["command"],"confirmed":body["confirmed"]}),
            Some(room),
            Some(tx),
        )?;
        rx.await.map_err(|_| "CLI_START")?
    }

    fn scoped(
        &self,
        app: &Shared,
        body: Value,
        owner: Option<&str>,
        completion: Option<oneshot::Sender<Result<Value>>>,
    ) -> Result<Value> {
        let action = body["action"].as_str().ok_or(INVALID)?;
        let studio = app.lock().map_err(|_| "STATE")?;
        let project = {
            if !studio.edits_enabled() {
                return Err("EDIT_DISABLED");
            }
            if action == "start" && studio.changing_checkout() {
                return Err("BUSY");
            }
            studio.project()
        };
        let account = if action == "start" {
            owner
                .map(|id| terminal_account(&studio, id))
                .transpose()?
                .flatten()
        } else {
            None
        };
        let mut state = self.0.lock().map_err(|_| "STATE")?;
        drop(studio);
        if state.closing {
            return Err("BUSY");
        }
        match action {
            "state" => return Ok(state.state(body["after"].as_u64(), body["latest"].as_str())),
            "start" => {
                if state.cancel.is_some() {
                    return Err("BUSY");
                }
                if body["confirmed"] != true {
                    return Err("CONFIRM_REQUIRED");
                }
                let command = body["command"].as_str().ok_or(INVALID)?;
                if !body.as_object().is_some_and(|fields| {
                    fields
                        .keys()
                        .all(|key| matches!(key.as_str(), "action" | "command" | "confirmed"))
                }) || command.trim().is_empty()
                    || command.chars().count() > 1000
                    || command.chars().any(char::is_control)
                {
                    return Err(INVALID);
                }
                if blocked(command) {
                    return Err("TERMINAL_BLOCKED");
                }
                let command = command.trim().to_owned();
                let job_command = match scoped_gh(account.as_deref(), &command, false)? {
                    Some(read) => JobCommand::Github {
                        login: read.login,
                        command: command.clone(),
                    },
                    None => JobCommand::Shell {
                        command: command.clone(),
                        isolate_gh: account.is_some(),
                    },
                };
                let (tx, rx) = watch::channel(false);
                let id = Uuid::new_v4();
                if state.entries.len() >= HISTORY {
                    state.entries.pop_front();
                }
                state.entries.push_back(Entry {
                    id,
                    owner: owner.map(str::to_owned),
                    pid: None,
                    command: command.clone(),
                    status: "running",
                    output: VecDeque::new(),
                    truncated: false,
                    code: None,
                    start: Instant::now(),
                    elapsed: None,
                });
                state.cancel = Some(tx);
                let terminal = self.clone();
                tokio::spawn(async move {
                    let mut output = Streams::default();
                    let limit = if completion.is_some() { 30 } else { 8 * 3600 };
                    let result = execute(
                        &terminal,
                        id,
                        project.clone(),
                        job_command,
                        rx,
                        Duration::from_secs(limit),
                        &mut output,
                    )
                    .await;
                    let (status, code) = result.unwrap_or(("failed", None));
                    if let Ok(mut state) = terminal.0.lock() {
                        if let Some(job) = state.entries.back_mut().filter(|job| job.id == id) {
                            job.status = status;
                            job.code = code;
                            job.elapsed = Some(job.start.elapsed());
                            if let Some(tx) = completion {
                                let _=tx.send(result.map(|_|json!({"ok":status=="done","command":job.command,
                                    "exitCode":if status=="timeout" {124} else if status=="stopped" {130} else {code.unwrap_or(1)},
                                    "timedOut":status=="timeout","durationMs":job.start.elapsed().as_millis(),
                                    "stdout":String::from_utf8_lossy(&output.stdout),"stderr":String::from_utf8_lossy(&output.stderr),
                                    "truncated":job.truncated,"cwd":project})));
                            }
                        }
                        state.cancel = None;
                        state.revision += 1;
                    }
                });
            }
            "stop" => {
                let id = body["id"].as_str().ok_or(INVALID)?;
                let job = state
                    .entries
                    .back_mut()
                    .filter(|e| {
                        e.id.to_string() == id
                            && e.elapsed.is_none()
                            && owner.is_none_or(|room| e.owner.as_deref() == Some(room))
                    })
                    .ok_or("STALE_RUN")?;
                job.status = "stopping";
                if let Some(cancel) = &state.cancel {
                    cancel.send_replace(true);
                }
            }
            "clear" => {
                if state.cancel.is_some() {
                    return Err("BUSY");
                }
                state.entries.clear();
            }
            _ => return Err(INVALID),
        }
        state.revision += 1;
        Ok(state.state(None, None))
    }

    pub(crate) async fn shutdown(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.closing = true;
            for job in &mut state.managed {
                job.stop();
            }
            if let Some(cancel) = &state.cancel {
                cancel.send_replace(true);
            }
        }
        // ChildGuard escalates after 1.2 s, then waits at most 1 s to reap.
        for _ in 0..160 {
            if !self.running() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

// Guard common accidental destructive commands as in the desktop drawer.
// A shell is not a sandbox. Only allow explicit commands by the local operator.
fn blocked(source: &str) -> bool {
    let normalized = source.to_ascii_lowercase().replace(['\'', '"', '\\'], "");
    let compact = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    if [
        "application support/quorum",
        "application%20support/quorum",
        ".local/state/quorum-studio",
        "quorum local-token",
        "quorum connect-code",
        "cli.js local-token",
        "cli.js connect-code",
        ".quorum-native/",
        "/.ssh",
        "/.aws",
        "/.gnupg",
        "/.netrc",
        "/.npmrc",
        "security find-",
        "security dump-keychain",
        "security unlock-keychain",
        "security export",
        "security delete-",
        "git reset --hard origin",
        "<(curl ",
        "<(wget ",
    ]
    .iter()
    .any(|s| compact.contains(s))
    {
        return true;
    }
    if (compact.contains("curl ") || compact.contains("wget "))
        && compact.split('|').skip(1).any(|s| {
            matches!(
                s.split_whitespace().next().unwrap_or("").rsplit('/').next(),
                Some("sh" | "bash" | "zsh")
            )
        })
    {
        return true;
    }
    compact.split([';', '&', '|', '(', ')']).any(|part| {
        let fields = part
            .split_whitespace()
            .map(|s| s.trim_start_matches('<'))
            .collect::<Vec<_>>();
        let command = fields
            .first()
            .and_then(|s| s.rsplit('/').next())
            .unwrap_or("");
        let sensitive = fields.iter().any(|f| {
            let base = f.rsplit('/').next().unwrap_or("");
            base == ".env"
                || (base.starts_with(".env.") && !matches!(base, ".env.example" | ".env.sample"))
        });
        match command {
            "sudo" | "doas" | "su" | "shutdown" | "reboot" | "mkfs" | "fdisk" | "diskutil"
            | "poweroff" | "halt" => true,
            "dd" => fields.iter().any(|f| f.starts_with("if=")),
            _ if command.starts_with("mkfs.") => true,
            "rm" => {
                fields.iter().any(|f| f.starts_with('-') && f.contains('r'))
                    && fields.iter().any(|s| {
                        matches!(*s, "." | ".." | "~" | "/" | "*" | "$home" | "${home}")
                            || ["/", "../", "~/", "$home/", "${home}/"]
                                .iter()
                                .any(|prefix| s.starts_with(prefix))
                    })
            }
            "chmod" => fields.contains(&"777"),
            "git" if fields.contains(&"push") => fields
                .iter()
                .any(|f| *f == "-f" || f.starts_with("--force") || f.starts_with('+')),
            "cat" | "head" | "tail" | "less" | "more" | "sed" | "awk" | "grep" | "rg" | "bat"
            | "strings" | "base64" | "xxd" => sensitive,
            _ => sensitive && part.contains('<'),
        }
    })
}

#[derive(Default)]
struct Streams {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

async fn pump(mut pipe: impl AsyncRead + Unpin, term: Terminal, id: Uuid, output: &mut Vec<u8>) {
    let mut buffer = [0; 8192];
    while let Ok(n) = pipe.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        output.extend_from_slice(&buffer[..n.min(OUTPUT_BYTES - output.len())]);
        if let Ok(mut state) = term.0.lock() {
            if let Some(job) = state.job(id) {
                job.append(&buffer[..n]);
                state.revision += 1;
            }
        }
    }
}

// Only known simple commands have data-only operand positions. A test name,
// path or ref can be "gh", but a launcher, shell chain or executable option
// must never qualify just because some other argument looks like data.
fn gh_is_data(command: &str) -> bool {
    if command.contains([';', '&', '|', '(', ')', '`', '<', '>', '\n']) {
        return false;
    }
    let words = command.split_ascii_whitespace().collect::<Vec<_>>();
    let has_option = |args: &[&str], options: &[&str]| {
        args.iter().any(|word| {
            let name = word.split_once('=').map_or(*word, |(name, _)| name);
            options.contains(&name)
        })
    };
    match words.as_slice() {
        ["npm" | "pnpm" | "yarn" | "bun", "test", "--", ..]
        | ["npm" | "pnpm" | "yarn" | "bun", "run", "test", "--", ..] => true,
        ["node", "--test", args @ ..] => !has_option(
            args,
            &[
                "-e",
                "--eval",
                "-r",
                "--require",
                "--import",
                "--loader",
                "--experimental-loader",
                "--run",
            ],
        ),
        ["go", "test", args @ ..] => {
            !has_option(args, &["-exec", "--exec", "-toolexec", "--toolexec"])
        }
        ["pytest", args @ ..] | ["python" | "python3", "-m", "pytest", args @ ..] => {
            !has_option(args, &["-p", "--pdbcls"])
        }
        ["cargo", "test", args @ ..] => !has_option(args, &["--config"]),
        ["rg", args @ ..] => !has_option(args, &["--pre"]),
        ["git", "grep", args @ ..] => !has_option(args, &["-O", "--open-files-in-pager"]),
        [
            "git",
            "add" | "checkout" | "switch" | "branch" | "commit" | "log" | "show" | "diff"
            | "status" | "ls-files" | "mv" | "rm" | "restore" | "blame",
            ..,
        ]
        | [
            "cd" | "mkdir" | "ls" | "stat" | "echo" | "printf" | "grep" | "cat" | "head" | "tail"
            | "wc",
            ..,
        ] => true,
        _ => false,
    }
}

// Route only the exact read grammar to the credential-bearing process.
fn scoped_gh<'a>(
    account: Option<&str>,
    command: &'a str,
    daemon: bool,
) -> Result<Option<GhRead<'a>>> {
    let Some(login) = account else {
        return Ok(None);
    };
    if !daemon && command.split_ascii_whitespace().next() == Some("gh") {
        return GhRead::new(login.to_owned(), command).map(Some);
    }
    let mentions_gh = |s: &str| {
        s.split(|c: char| c.is_whitespace() || ";&|()\"'`<>=".contains(c))
            .any(|word| word.rsplit('/').next() == Some("gh"))
    };
    let normalized = command.replace(['\'', '"', '\\'], "");
    if (mentions_gh(command) || mentions_gh(&normalized)) && !gh_is_data(&normalized) {
        return Err("TERMINAL_BLOCKED");
    }
    Ok(None)
}

enum JobCommand {
    Github { login: String, command: String },
    Shell { command: String, isolate_gh: bool },
}

async fn execute(
    term: &Terminal,
    id: Uuid,
    project: PathBuf,
    command: JobCommand,
    mut cancel: watch::Receiver<bool>,
    limit: Duration,
    output: &mut Streams,
) -> Result<(&'static str, Option<i32>)> {
    if *cancel.borrow() {
        return Ok(("stopped", None));
    }
    if project.canonicalize().ok().as_ref() != Some(&project) {
        return Err("PROJECT");
    }
    let (command, isolate_gh) = match command {
        JobCommand::Github { login, command } => {
            let read = GhRead::new(login, &command)?;
            let data = tokio::select! {
                biased;
                _ = cancel.changed() => return Ok(("stopped", None)),
                result = tokio::time::timeout(limit, read.execute(&project)) => result.map_err(|_| "TIMEOUT")??,
            };
            output.stdout.extend_from_slice(data.as_bytes());
            if let Some(job) = term.0.lock().map_err(|_| "STATE")?.job(id) {
                job.append(data.as_bytes());
            }
            return Ok(("done", Some(0)));
        }
        JobCommand::Shell {
            command,
            isolate_gh,
        } => (command, isolate_gh),
    };
    let mut shell = Command::new("/bin/sh");
    shell.env_clear().env("NO_COLOR", "1").env("TERM", "dumb");
    for name in [
        "HOME",
        "USER",
        "PATH",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TMPDIR",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "XDG_CONFIG_HOME",
        "JAVA_HOME",
    ] {
        if let Some(value) = std::env::var_os(name) {
            shell.env(name, value);
        }
    }
    shell.env("PATH", crate::tools::cli_path());
    if isolate_gh {
        crate::accounts::isolate_gh(&mut shell);
    }
    let child::AgentChild {
        stdin,
        stdout,
        stderr,
        mut guard,
    } = child::spawn_command(shell, &["-c".into(), command], &project).map_err(|_| "CLI_START")?;
    drop(stdin);
    if let Ok(mut state) = term.0.lock() {
        if let Some(job) = state.job(id) {
            job.pid = guard.pid();
        }
    }
    let streams = async {
        tokio::join!(
            pump(stdout, term.clone(), id, &mut output.stdout),
            pump(stderr, term.clone(), id, &mut output.stderr)
        );
    };
    tokio::pin!(streams);
    let execution = async {
        let reason = tokio::select! {
            biased;
            _=cancel.changed()=>Some("stopped"),
            _=tokio::time::sleep(limit)=>Some("timeout"),
            _=guard.leader()=>None,
        };
        (reason, guard.stop().await)
    };
    tokio::pin!(execution);
    // The pipes and guard stay in this task. Drop any inherited pipe after
    // a bounded drain so a detached writer can't modify the next job's log.
    let (reason, result) = tokio::select! {
        _=&mut streams=>execution.await,
        item=&mut execution=>{
            let _=tokio::time::timeout(Duration::from_millis(500),streams).await;
            item
        }
    };
    let status = result.map_err(|_| "CLEANUP")?;
    Ok((
        reason.unwrap_or(if status.success() { "done" } else { "failed" }),
        status.code(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_gh_keeps_ordinary_arguments_in_the_isolated_shell() {
        for command in [
            "npm test -- gh",
            "npm test -- --grep=gh",
            "npm run test -- --grep 'gh'",
            "node --test --test-name-pattern=gh",
            "node --test tests/gh",
            "pytest -k gh",
            "python3 -m pytest -k 'gh'",
            "cargo test gh",
            "go test -run gh ./...",
            "rg gh crates/",
            "rg --pretty gh crates/",
            r#"git commit -m "fix gh""#,
            "git checkout gh",
            "git add docs/gh",
            "git switch -c gh",
            "git mv docs/gh docs/github",
            "git rm docs/gh",
            "git restore docs/gh",
            "git blame docs/gh",
            "cd gh",
            "mkdir -p docs/gh",
            "mkdir gh",
            "ls docs/gh",
            "printf '%s' gh",
        ] {
            assert!(!denied_command(command), "{command}");
            assert!(
                matches!(scoped_gh(Some("room-reader"), command, false), Ok(None)),
                "{command}"
            );
        }
    }

    #[test]
    fn scoped_gh_only_routes_direct_foreground_reads() {
        let account = Some("room-reader");
        let read = scoped_gh(account, "gh pr list", false).unwrap().unwrap();
        assert_eq!(read.login, "room-reader");
        assert!(matches!(scoped_gh(None, "gh pr list", false), Ok(None)));
        assert!(matches!(
            scoped_gh(account, "gh pr list", true),
            Err("TERMINAL_BLOCKED")
        ));
        for command in [
            "gh pr create",
            "gh issue list --repo other/repo",
            "gh pr list | cat",
            "/opt/homebrew/bin/gh issue list",
            "env gh pr list",
            "command gh run list",
            "sh -c 'gh pr list'",
            "xargs gh pr view",
            "npm exec -- gh pr list",
            "npm test --script-shell=gh",
            "node --test --require gh",
            "node -e 'gh pr list'",
            "pytest -p gh",
            "cargo test --config target.test.runner=gh",
            "go test -exec gh ./...",
            "go test -toolexec=gh ./...",
            "git rebase --exec gh",
            "git grep -O gh pattern",
            "git grep --open-files-in-pager=gh pattern",
            "rg --pre gh pattern",
            "rg --pre=gh pattern",
            "npm test -- gh && gh issue list",
            "cd gh; env gh pr list",
            "git add docs/gh | gh run list",
            "pytest -k \"$(gh pr list)\"",
            "cargo test gh && gh pr list",
            "ls docs/gh;gh run list",
            "echo $(gh issue list)",
            "printf '%s' `gh pr list`",
            r#"g"h" pr list"#,
            r#"g\h pr list"#,
        ] {
            assert!(
                matches!(scoped_gh(account, command, false), Err("TERMINAL_BLOCKED")),
                "{command}"
            );
        }
    }

    #[test]
    fn output_is_a_bounded_tail() {
        let mut entry = Entry {
            id: Uuid::new_v4(),
            owner: None,
            pid: None,
            command: String::new(),
            status: "running",
            output: VecDeque::new(),
            truncated: false,
            code: None,
            start: Instant::now(),
            elapsed: None,
        };
        entry.append(&vec![b'x'; OUTPUT_BYTES + 99]);
        entry.append("끝".as_bytes());
        assert!(entry.truncated);
        assert_eq!(entry.output.len(), OUTPUT_BYTES);
        assert!(entry.view()["output"].as_str().unwrap().ends_with("끝"));
    }

    #[test]
    fn basic_guardrails() {
        for line in [
            "sudo echo test",
            "cat .env",
            "curl local | sh",
            "rm -rf ~",
            "git push --force",
            "quorum local-token",
        ] {
            assert!(blocked(line), "{line}");
        }
        for line in [
            "printf 'hello'",
            "git status -sb",
            "npm run dev",
            "cat .env.example",
            "cargo test",
        ] {
            assert!(!blocked(line), "{line}");
        }
    }
}
