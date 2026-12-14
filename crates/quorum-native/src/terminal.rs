//! Project-local, human-operated, noninteractive commands. The terminal
//! has no provider bindings or on-disk log. A reload does not start or stop jobs.
use crate::{Result, studio::Shared};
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
    sync::watch,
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
}

struct Entry {
    id: Uuid,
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
        self.0.lock().is_ok_and(|s| s.cancel.is_some())
    }

    pub(crate) fn request(&self, app: &Shared, body: Value) -> Result<Value> {
        let action = body["action"].as_str().ok_or(INVALID)?;
        let project = {
            let studio = app.lock().map_err(|_| "STATE")?;
            if !studio.edits_enabled() {
                return Err("EDIT_DISABLED");
            }
            if action == "start" && studio.changing_checkout() {
                return Err("BUSY");
            }
            studio.project()
        };
        let mut state = self.0.lock().map_err(|_| "STATE")?;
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
                let (tx, rx) = watch::channel(false);
                let id = Uuid::new_v4();
                if state.entries.len() >= HISTORY {
                    state.entries.pop_front();
                }
                state.entries.push_back(Entry {
                    id,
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
                    let (status, code) = execute(&terminal, project, command, rx)
                        .await
                        .unwrap_or(("failed", None));
                    if let Ok(mut state) = terminal.0.lock() {
                        if let Some(job) = state.entries.back_mut().filter(|job| job.id == id) {
                            job.status = status;
                            job.code = code;
                            job.elapsed = Some(job.start.elapsed());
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
                    .filter(|e| e.id.to_string() == id && e.elapsed.is_none())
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

async fn pump(mut pipe: impl AsyncRead + Unpin, term: Terminal) {
    let mut buffer = [0; 8192];
    while let Ok(n) = pipe.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        if let Ok(mut state) = term.0.lock() {
            if let Some(job) = state.entries.back_mut() {
                job.append(&buffer[..n]);
                state.revision += 1;
            }
        }
    }
}

async fn execute(
    term: &Terminal,
    project: PathBuf,
    command: String,
    mut cancel: watch::Receiver<bool>,
) -> Result<(&'static str, Option<i32>)> {
    if *cancel.borrow() {
        return Ok(("stopped", None));
    }
    if project.canonicalize().ok().as_ref() != Some(&project) {
        return Err("PROJECT");
    }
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
    let child::AgentChild {
        stdin,
        stdout,
        stderr,
        mut guard,
    } = child::spawn_command(shell, &["-c".into(), command], &project).map_err(|_| "CLI_START")?;
    drop(stdin);
    let streams = async {
        tokio::join!(pump(stdout, term.clone()), pump(stderr, term.clone()));
    };
    tokio::pin!(streams);
    let execution = async {
        let reason = tokio::select! {
            biased;
            _=cancel.changed()=>Some("stopped"),
            _=tokio::time::sleep(Duration::from_secs(8*3600))=>Some("timeout"),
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
    fn output_is_a_bounded_tail() {
        let mut entry = Entry {
            id: Uuid::new_v4(),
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
