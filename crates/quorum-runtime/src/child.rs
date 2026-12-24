//! Own one CLI and its private Unix process group. The bridge supplies the
//! provider's environment and keeps exclusive control of the three pipes.

pub mod family;
pub mod reaper;
pub mod watchdog;

use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::time::{Instant, sleep_until, timeout_at};

const TERM_GRACE: Duration = Duration::from_millis(1200);
const REAP_LIMIT: Duration = Duration::from_secs(1);
const GROUP_POLL: Duration = Duration::from_millis(20);

// macOS keeps a new pipe from other children only in a second step. A child
// that starts in between holds it open, so one starts after the other.
static START: Mutex<()> = Mutex::new(());

pub struct AgentChild {
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: ChildStderr,
    pub guard: ChildGuard,
}

/// What a signal to the owned group met.
#[derive(Clone, Copy, PartialEq)]
enum Group {
    Gone,
    /// Every remaining member has exited and waits for its parent to collect it.
    Dead,
    Alive,
}

pub struct ChildGuard {
    child: Child,
    group: Option<Pid>,
    // Survives cancellation of wait/stop by an outer select!.
    kill_at: Option<Instant>,
}

pub fn spawn(program: &Path, args: &[String], cwd: &Path) -> io::Result<AgentChild> {
    spawn_command(Command::new(program), args, cwd)
}

pub fn spawn_command(mut command: Command, args: &[String], cwd: &Path) -> io::Result<AgentChild> {
    let alone = START.lock().unwrap_or_else(PoisonError::into_inner);
    let child = command
        .args(args)
        .current_dir(cwd)
        .process_group(0)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    drop(alone);
    // Never accept a group ID from the request or signal the bridge's group.
    let pid = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .filter(|id| *id > 1)
        .ok_or_else(|| io::Error::other("invalid CLI process ID"))?;
    let mut guard = ChildGuard {
        child,
        group: Some(Pid::from_raw(pid)),
        kill_at: None,
    };
    reaper::track(pid);
    let missing = || io::Error::other("missing CLI pipe");
    Ok(AgentChild {
        stdin: guard.child.stdin.take().ok_or_else(missing)?,
        stdout: guard.child.stdout.take().ok_or_else(missing)?,
        stderr: guard.child.stderr.take().ok_or_else(missing)?,
        guard,
    })
}

impl ChildGuard {
    /// Display only. Cancellation always targets the owned group.
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    fn disarm(&mut self) {
        if let Some(group) = self.group.take() {
            reaper::untrack(group.as_raw());
        }
    }

    // Once a group disappears its numeric ID could be reused. Disarm on
    // ESRCH instead of scheduling an unconditional delayed kill.
    fn signal(&mut self, signal: Option<Signal>) -> io::Result<Group> {
        let Some(group) = self.group else {
            return Ok(Group::Gone);
        };
        match killpg(group, signal) {
            Ok(()) => Ok(Group::Alive),
            Err(Errno::ESRCH) => {
                self.disarm();
                Ok(Group::Gone)
            }
            // macOS refuses a group in which every process has exited. While
            // our own child is not reaped that is an open question for the
            // caller. Afterwards only dead helpers are left, and on a busy
            // machine launchd can need tens of milliseconds to collect them.
            Err(Errno::EPERM) if self.child.id().is_none() => Ok(Group::Dead),
            Err(err) => Err(err.into()),
        }
    }

    // A short-lived tool can leave final output in inherited pipes.
    // Allow a bounded drain before terminating its remaining helpers.
    pub async fn leader(&mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        if self.kill_at.is_none() {
            self.child.wait().await?;
        }
        // A child may exit before its helpers, leaving stdout or stderr open.
        // Tokio caches the reaped status, including for a second wait().
        self.stop().await
    }

    pub async fn stop(&mut self) -> io::Result<ExitStatus> {
        let deadline = match self.kill_at {
            Some(deadline) => deadline,
            None => {
                let deadline = Instant::now() + TERM_GRACE;
                // Our own child may be the dead member that macOS refuses to
                // signal. Reap it and ask again, never ignore a live group.
                if let Err(err) = self.signal(Some(Signal::SIGTERM)) {
                    if err.kind() != io::ErrorKind::PermissionDenied
                        || !matches!(timeout_at(deadline, self.child.wait()).await, Ok(Ok(_)))
                    {
                        return Err(err);
                    }
                    self.signal(Some(Signal::SIGTERM))?;
                }
                *self.kill_at.insert(deadline)
            }
        };
        if self.group.is_some() {
            if let Ok(result) = timeout_at(deadline, self.child.wait()).await {
                let status = result?;
                // The leader exited. Give its helpers the rest of the same
                // grace period, returning immediately when the group is gone.
                while self.signal(None)? != Group::Gone {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    sleep_until(deadline.min(now + GROUP_POLL)).await;
                }
                if self.group.is_none() {
                    return Ok(status);
                }
            }
            // The command itself has finished, so this is no failure of it.
            if self.signal(Some(Signal::SIGKILL))? == Group::Dead {
                eprintln!("quorum process: finished helpers were not collected in time");
            }
            self.disarm();
        }
        timeout_at(deadline + REAP_LIMIT, self.child.wait())
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "CLI reap timed out"))?
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        // Abnormal shutdown cannot await a timer. Tokio's kill_on_drop also
        // handles the direct child if the process group is unavailable.
        let _ = self.signal(Some(Signal::SIGKILL));
        self.disarm();
        let _ = self.child.try_wait();
    }
}

#[cfg(test)]
mod tests;
