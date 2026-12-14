//! Keep an installed Mac awake only during a turn and for the short gap
//! between turns. No system settings are changed or persisted.
use serde_json::{Value, json};
use std::{
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};
use tokio::process::{Child, Command};
static HOLDING: AtomicBool = AtomicBool::new(false);
#[derive(Default)]
pub(crate) struct Awake {
    child: Option<Child>,
    last: Option<Instant>,
}
pub(crate) fn status(runs: usize) -> Value {
    json!({"supported":cfg!(target_os="macos"),"holding":HOLDING.load(Relaxed),"activeRuns":runs})
}
impl Awake {
    pub fn update(&mut self, active: bool) {
        if !cfg!(target_os = "macos") {
            return;
        }
        if self
            .child
            .as_mut()
            .is_some_and(|child| !matches!(child.try_wait(), Ok(None)))
        {
            self.child = None;
        }
        if active {
            self.last = Some(Instant::now());
            if self.child.is_none() {
                self.child = Command::new("/usr/bin/caffeinate")
                    .args(["-i", "-w", &std::process::id().to_string()])
                    .kill_on_drop(true)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok();
            }
        } else if self
            .last
            .is_some_and(|last| last.elapsed() >= Duration::from_secs(60))
        {
            self.child = None;
            self.last = None;
        }
        HOLDING.store(self.child.is_some(), Relaxed);
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        if self.child.is_some() {
            HOLDING.store(false, Relaxed);
        }
    }
}
