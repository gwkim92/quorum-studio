//! One result of the project's own check, for the files that it ran on.
use super::*;
use crate::terminal::{Checked, Terminal, in_copy};
use std::time::{Duration, Instant};
use workflow::{Before, Compared, Ground, Handover, Hindrance, Moved, Offer, Origin, Ran, Unrun};

// The first edit waits for this long at most.
pub(super) const BEFORE_THE_EDIT: u64 = 60;
const MINUTE: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 60_000 });

pub(super) struct Measured {
    /// As it is stored with the run.
    pub(super) result: Value,
    checked: Checked,
    // Nothing if the checkout could not be read before and after the check.
    ran: Option<Ran>,
}

impl Measured {
    pub(super) fn passed(&self) -> bool {
        self.result["ok"] == true
    }

    pub(super) fn settled(&self) -> bool {
        self.ran.as_ref().is_none_or(|ran| ran.settled)
    }

    pub(super) fn state(&self) -> Option<&SourceState> {
        self.ran.as_ref().map(|ran| ran.state.as_ref())
    }

    /// How the output of a failure ends, for the agent that repairs it.
    pub(super) fn ending(&self) -> Option<String> {
        let output = &self.checked.output;
        (self.result["status"] == "failed" && !output.is_empty()).then(|| output.clone())
    }

    /// Keep it for the reviewers of this run. Returns the stored result.
    pub(super) fn hand_over(self, cache: &ReviewCache, run: &Value) -> Value {
        let command = self.result["command"].as_str().unwrap_or_default();
        let command = command.to_owned();
        let offer = match self.ran {
            Some(ran) => {
                let given = Handover::of_host(command, self.checked, ran);
                Offer::Measured(Arc::new(given))
            }
            None => Offer::Unrun(Unrun {
                command,
                hindrance: Some(Hindrance::unknown()),
            }),
        };
        cache.keep_offer(run, offer);
        self.result
    }
}

/// The check that judges a run, and the time that the user gives it.
pub(super) struct OwnCheck<'a> {
    shared: &'a Shared,
    id: &'a str,
    run: &'a Value,
    project: &'a Path,
    rx: &'a watch::Receiver<bool>,
    pub(super) command: String,
    seconds: u64,
}

impl<'a> OwnCheck<'a> {
    pub(super) fn new(
        shared: &'a Shared,
        id: &'a str,
        run: &'a Value,
        project: &'a Path,
        rx: &'a watch::Receiver<bool>,
        command: &str,
    ) -> Result<Self> {
        Ok(Self {
            shared,
            id,
            run,
            project,
            rx,
            command: command.to_owned(),
            seconds: workflow::check_seconds(shared, id)?,
        })
    }

    /// The check of the user or else the one of the project. None if the user
    /// does not allow it.
    pub(super) async fn allowed(
        shared: &'a Shared,
        id: &'a str,
        run: &'a Value,
        project: &'a Path,
        rx: &'a watch::Receiver<bool>,
    ) -> Option<Self> {
        if let Some(command) = run["verifyCommand"].as_str() {
            gate::allow(shared, id, run, command).ok()?;
            return Self::new(shared, id, run, project, rx, command).ok();
        }
        let reviewer = json!({"role":"review","write":false});
        let allowed = in_room(shared, id, |s, room| {
            workflow::review_shell_access(room, &reviewer, &s.project())
        });
        if allowed != Ok(true) {
            return None;
        }
        let command = workflow::current_test(run, project).await?;
        Self::new(shared, id, run, project, rx, &command).ok()
    }

    pub(super) fn within(self, seconds: u64) -> Self {
        Self {
            seconds: self.seconds.min(seconds),
            ..self
        }
    }

    /// It did not end within this time in this run. Trying again would end the
    /// same way.
    pub(super) fn known_slow(&self) -> Result<bool> {
        let run = run_record(self.shared, self.id)?;
        let slow = &run["slowCheck"];
        Ok(slow["command"] == self.command && slow["seconds"].as_u64() >= Some(self.seconds))
    }

    pub(super) fn hindrance(&self, code: &str) -> Option<Hindrance> {
        let mut hindrance = Hindrance::of(&self.command, code, self.seconds)?;
        if self.in_copy() {
            hindrance.reason = in_copy(&hindrance.reason);
        }
        Some(hindrance)
    }

    fn in_copy(&self) -> bool {
        self.run["isolated"] == true
    }

    pub(super) fn remember_slow(&self) -> Result<()> {
        update(self.shared, self.id, |room| {
            let slow = json!({"command":self.command,"seconds":self.seconds});
            room["nativeRun"]["slowCheck"] = slow;
            Ok(())
        })
    }

    /// The screen says from now on that this check runs.
    pub(super) fn begins(&self, stage: &str) -> Result<()> {
        update(self.shared, self.id, |room| {
            let run = &mut room["nativeRun"];
            run["stage"] = json!(stage);
            run["check"] = json!({"command":self.command,"startedAt":now(),
                "limit":self.seconds.div_ceil(60)});
            Ok(())
        })
    }

    /// One execution. The screen shows how long it has been running.
    pub(super) async fn execute(&self) -> Result<Checked> {
        let stop = self.rx.clone();
        let check = Terminal::project_check(self.project, &self.command, true, self.seconds, stop);
        let started = Instant::now();
        let mut checked = with_clock(check, MINUTE, |minutes| {
            if minutes < self.seconds.div_ceil(60) {
                let _ = update(self.shared, self.id, |room| {
                    room["nativeRun"]["check"]["minutes"] = json!(minutes);
                    Ok(())
                });
            }
        })
        .await?;
        if started.elapsed() < Duration::from_secs(BEFORE_THE_EDIT) {
            let mut s = self.shared.lock().map_err(|_| "STATE")?;
            s.slow_checks.retain(|(slow, _)| *slow != self.command);
        }
        if self.in_copy() {
            checked.missed = checked.missed.as_deref().map(in_copy);
        }
        // A script that is not there has not failed.
        if checked.exit != Some(0) && workflow::lacks_script(self.project, &self.command).await {
            return Err(workflow::NO_SCRIPT);
        }
        Ok(checked)
    }

    /// Nobody can say which version of a file the check has seen that was saved
    /// while it ran. It runs once more, and if that goes on, its result only
    /// speaks for the files as they were before. A note among the files that
    /// moved earlier may move on: the check passes with each version of it.
    pub(super) async fn measure(&self, earlier: &Files) -> Result<Measured> {
        let first = self.once(earlier).await?;
        let Some(ran) = first.ran.as_ref().filter(|ran| !ran.settled) else {
            return Ok(first);
        };
        let mut again = self.once(&ran.moved).await?;
        // A failure is not over because somebody changed its test.
        let changed = ran.moved.iter().any(|path| workflow::governs_checks(path));
        if changed && again.passed() && !first.passed() {
            return Ok(first);
        }
        if let Some(last) = &mut again.ran {
            let saved = ran.moved.iter().filter(|path| !workflow::output(path));
            last.repeated_for = saved.cloned().collect();
        }
        Ok(again)
    }

    async fn once(&self, earlier: &Files) -> Result<Measured> {
        let Self {
            run,
            project,
            command,
            ..
        } = self;
        let read = async || SourceState::read(project).await.map(Arc::new).ok();
        let before = read().await;
        let checked = self.execute().await?;
        let ran = match before.zip(read().await) {
            Some((before, left)) => Some(self.ran(before, left, earlier)?),
            None => None,
        };
        let state = ran.as_ref().map(|ran| ran.state.as_ref());
        let before = Before::of(run);
        let (exit, report) = (checked.exit, &checked.report);
        let compared = Compared::of(before.as_ref(), Origin::Host, command, exit, report)
            .without_program(before.as_ref(), report, checked.missed.as_deref())
            .within(self.in_copy());
        let mut result = workflow::check_result(command, &checked, Some(&compared));
        result["revision"] = json!(state.map(SourceState::revision));
        Ok(Measured {
            result,
            checked,
            ran,
        })
    }

    fn ran(
        &self,
        before: Arc<SourceState>,
        left: Arc<SourceState>,
        earlier: &Files,
    ) -> Result<Ran> {
        let all = left.changed_since(&before).into_iter().collect();
        let ground = self.note_writes(&all)?;
        let mut moved = Moved::between(&ground, &before, &left);
        let explained = |path: &String| earlier.contains(path) || ground.written().contains(path);
        moved.incidental.retain(|path| !explained(path));
        let settled = moved.saved().is_empty();
        Ok(Ran {
            state: if settled { left.clone() } else { before },
            left,
            settled,
            moved: all,
            repeated_for: Files::new(),
        })
    }

    /// Remember what moved while the check ran. Returns which files count now.
    pub(super) fn note_writes(&self, moved: &Files) -> Result<Ground> {
        update(self.shared, self.id, |room| {
            let run = &mut room["nativeRun"];
            workflow::note_writes(run, moved);
            Ok(Ground::of(run))
        })
    }
}

fn in_room<T>(shared: &Shared, id: &str, read: impl FnOnce(&Studio, &Value) -> T) -> Result<T> {
    let s = shared.lock().map_err(|_| "STATE")?;
    let rooms = s.data["rooms"].as_array().ok_or("INVALID_STORE")?;
    let room = rooms
        .iter()
        .find(|room| room["id"] == id)
        .ok_or("ROOM_NOT_FOUND")?;
    Ok(read(&s, room))
}

/// Wait for something and tell after each period how many have passed.
async fn with_clock<T>(
    work: impl Future<Output = T>,
    period: Duration,
    mut tell: impl FnMut(u64),
) -> T {
    let mut work = std::pin::pin!(work);
    let mut passed = 0;
    loop {
        tokio::select! {
            done = &mut work => return done,
            _ = tokio::time::sleep(period) => {
                passed += 1;
                tell(passed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_minute_of_waiting_is_told() {
        let (tell, mut told) = watch::channel(0);
        let work = async { *told.wait_for(|minutes| *minutes == 2).await.unwrap() };
        let period = Duration::from_millis(5);
        let done = with_clock(work, period, |minutes| tell.send(minutes).unwrap());
        assert_eq!(done.await, 2);
    }
}
