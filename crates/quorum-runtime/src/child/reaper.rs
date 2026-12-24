//! Sidecar process-group reaper for abnormal parent termination (e.g. SIGKILL).
//! Holds only a pipe to the parent; on EOF it signals still-active child groups.

use std::collections::HashSet;
use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::{Pid, getpgid, getpgrp, getppid};

use super::{GROUP_POLL, TERM_GRACE};

const MAX_LINE: usize = 64;
const MAX_GROUPS: usize = 256;
const STOP_WAIT: Duration = Duration::from_millis(2500);

struct Helper {
    stdin: ChildStdin,
    child: Child,
}

static REAPER: Mutex<Option<Helper>> = Mutex::new(None);

/// Keeps the child-reaper helper alive while the host server is running.
pub struct ReaperGuard;

impl Drop for ReaperGuard {
    fn drop(&mut self) {
        let helper = REAPER.lock().ok().and_then(|mut slot| slot.take());
        if let Some(helper) = helper {
            shutdown_helper(helper);
        }
    }
}

fn shutdown_helper(helper: Helper) {
    let Helper { stdin, mut child } = helper;
    drop(stdin);
    let deadline = Instant::now() + STOP_WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) if Instant::now() >= deadline => break,
            Ok(None) => thread::sleep(Duration::from_millis(10)),
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Start the supervised reaper subprocess and return a guard that stops it cleanly on drop.
pub fn start(exe: &Path, arg: &str) -> Option<ReaperGuard> {
    let child = Command::new(exe)
        .arg(arg)
        .current_dir("/")
        .env_clear()
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut child = child;
    let Some(stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let prev = {
        let Ok(mut slot) = REAPER.lock() else {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };
        slot.replace(Helper { stdin, child })
    };
    if let Some(prev) = prev {
        shutdown_helper(prev);
    }
    Some(ReaperGuard)
}

fn notify(prefix: char, pgid: i32) {
    if pgid <= 1 {
        return;
    }
    let failed = {
        let Ok(mut slot) = REAPER.lock() else {
            return;
        };
        let Some(helper) = slot.as_mut() else {
            return;
        };
        if writeln!(helper.stdin, "{prefix}{pgid}").is_err() || helper.stdin.flush().is_err() {
            slot.take()
        } else {
            None
        }
    };
    if let Some(mut helper) = failed {
        let _ = helper.child.try_wait();
    }
}

pub(super) fn track(pgid: i32) {
    notify('+', pgid);
}

pub(super) fn untrack(pgid: i32) {
    notify('-', pgid);
}

fn forbidden_groups() -> [i32; 4] {
    let own_pid = std::process::id() as i32;
    let own_pgid = getpgrp().as_raw();
    let ppid = getppid();
    let parent_pid = ppid.as_raw();
    let parent_pgid = getpgid(Some(ppid)).map(Pid::as_raw).unwrap_or(0);
    [own_pid, own_pgid, parent_pid, parent_pgid]
}

/// Entrypoint for the `watch-children` helper subprocess.
pub fn run_stdio() -> io::Result<()> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "interactive stdin is not allowed",
        ));
    }
    let forbidden = forbidden_groups();
    run_reader(BufReader::new(stdin.lock()), &forbidden)
}

fn next_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<bool> {
    line.clear();
    let mut overflow = false;
    loop {
        let chunk = match input.fill_buf() {
            Ok([]) => {
                if overflow {
                    line.clear();
                }
                return Ok(!line.is_empty());
            }
            Ok(buf) => buf,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            if !overflow && line.len() + pos <= MAX_LINE {
                line.extend_from_slice(&chunk[..pos]);
            } else {
                line.clear();
            }
            input.consume(pos + 1);
            return Ok(true);
        }
        let len = chunk.len();
        if !overflow && line.len() + len <= MAX_LINE {
            line.extend_from_slice(chunk);
        } else {
            overflow = true;
        }
        input.consume(len);
    }
}

pub(crate) fn run_reader<R: BufRead>(mut input: R, forbidden: &[i32]) -> io::Result<()> {
    let mut active = HashSet::new();
    let mut raw = Vec::with_capacity(MAX_LINE);
    while next_line(&mut input, &mut raw).unwrap_or(false) {
        let Ok(text) = std::str::from_utf8(&raw) else {
            continue;
        };
        let line = text.trim_end_matches('\r');
        let (add, digits) = if let Some(rest) = line.strip_prefix('+') {
            (true, rest)
        } else if let Some(rest) = line.strip_prefix('-') {
            (false, rest)
        } else {
            continue;
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(pgid) = digits.parse::<i32>() else {
            continue;
        };
        if pgid <= 1 || forbidden.contains(&pgid) {
            continue;
        }
        if add {
            if active.len() < MAX_GROUPS {
                active.insert(pgid);
            }
        } else {
            active.remove(&pgid);
        }
    }
    reap_groups(&mut active);
    Ok(())
}

// Only a missing group is finished. macOS also refuses a group whose members
// are all dead for the moment, and a refused group must still get its SIGKILL.
pub(super) fn remains(pgid: i32, signal: Option<Signal>) -> bool {
    killpg(Pid::from_raw(pgid), signal) != Err(Errno::ESRCH)
}

fn reap_groups(active: &mut HashSet<i32>) {
    if active.is_empty() {
        return;
    }
    active.retain(|&pgid| remains(pgid, Some(Signal::SIGTERM)));
    if active.is_empty() {
        return;
    }
    let deadline = Instant::now() + TERM_GRACE;
    loop {
        active.retain(|&pgid| remains(pgid, None));
        if active.is_empty() || Instant::now() >= deadline {
            break;
        }
        thread::sleep(GROUP_POLL.min(deadline.saturating_duration_since(Instant::now())));
    }
    for pgid in active.drain() {
        let _ = killpg(Pid::from_raw(pgid), Some(Signal::SIGKILL));
    }
}
