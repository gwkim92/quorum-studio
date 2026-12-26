//! Whether there is a newer Claude Code. Its models come from the installed
//! program, so an old one misses new models and nothing says why.
use crate::install::{self, Native};
use quorum_process::child::{self, AgentChild};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

/// The address that the official installer asks. Its answer is the number.
const LATEST: &str = "https://downloads.claude.ai/claude-code-releases/latest";
const LIMIT: u64 = 64;
const PATIENCE: Duration = Duration::from_secs(4);
const KNOWN: Duration = Duration::from_secs(6 * 60 * 60);
const UNKNOWN: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub(crate) struct Newest(Mutex<State>);
#[derive(Default)]
struct State {
    asked: Option<Instant>,
    version: Option<String>,
    /// What the screen shows, and so all that an update may install.
    offered: Option<String>,
}

/// A test never reaches the network. A debug build has only the program that
/// a test puts in place of curl.
fn curl() -> Option<PathBuf> {
    if cfg!(test) {
        None
    } else if cfg!(debug_assertions) {
        std::env::var_os("QUORUM_TEST_CURL").map(PathBuf::from)
    } else {
        Some("/usr/bin/curl".into())
    }
}

impl Newest {
    /// Asks only for a page that wants the details, and only about a program
    /// that can be updated in this way.
    pub(super) async fn learn(&self, details: bool, native: bool) {
        if let Some(curl) = curl() {
            self.ask(details && native, &curl, Instant::now()).await;
        }
    }

    async fn ask(&self, wanted: bool, curl: &Path, now: Instant) {
        let fresh = |state: &State| {
            let keep = if state.version.is_some() {
                KNOWN
            } else {
                UNKNOWN
            };
            state
                .asked
                .is_some_and(|at| now.saturating_duration_since(at) < keep)
        };
        if !wanted || self.0.lock().map_or(true, |state| fresh(&state)) {
            return;
        }
        let version = latest(curl, PATIENCE).await;
        if let Ok(mut state) = self.0.lock() {
            state.asked = Some(now);
            state.version = version;
        }
    }

    /// The newer version for a row of the connections, if there is one.
    pub(super) fn offer(&self, native: bool, installed: &Value) -> Option<String> {
        let installed = installed.as_str().unwrap_or("");
        let mut state = self.0.lock().ok()?;
        state.offered = state
            .version
            .clone()
            .filter(|version| native && install::newer(version, installed));
        state.offered.clone()
    }

    pub(crate) fn offered(&self) -> Option<String> {
        self.0.lock().ok()?.offered.clone()
    }
}

/// No redirect is followed and nothing about the user is sent. Anything but
/// three numbers means that the newest version is not known.
async fn latest(curl: &Path, patience: Duration) -> Option<String> {
    let dir = tempfile::tempdir().ok()?;
    let mut cmd = Command::new(curl);
    cmd.env_clear();
    let args = [
        "-q",
        "-fsS",
        "--proto",
        "=https",
        "--max-time",
        "4",
        "--max-filesize",
        "64",
        LATEST,
    ]
    .map(str::to_owned);
    let AgentChild {
        stdin,
        stdout,
        stderr,
        mut guard,
    } = child::spawn_command(cmd, &args, dir.path()).ok()?;
    drop((stdin, stderr));
    let mut answer = String::new();
    let result = timeout(patience, async {
        stdout.take(LIMIT + 1).read_to_string(&mut answer).await?;
        guard.leader().await
    })
    .await;
    guard.stop().await.ok()?;
    let answer = answer.strip_suffix('\n').unwrap_or(&answer);
    (matches!(result, Ok(Ok(status)) if status.success())
        && answer.len() as u64 <= LIMIT
        && install::numbers(answer).is_some())
    .then(|| answer.to_owned())
}

/// Whether the program that Quorum starts is one that updates itself.
pub(super) fn native() -> bool {
    Native::find().is_some()
}

#[cfg(test)]
mod tests;
