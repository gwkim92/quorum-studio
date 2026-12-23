//! One result of the project's own check, for the files that it ran on.
use super::*;
use crate::terminal::{Checked, Terminal};
use std::time::Duration;
use workflow::{Before, Ground, Handover, Moved, Obstacle, Offer, Recalled, Unrun};

pub(super) struct Measured {
    /// As it is stored with the run.
    pub(super) result: Value,
    checked: Checked,
    // The checkout that the result belongs to.
    pub(super) state: Option<Arc<SourceState>>,
    // Nobody saved a file while the check ran.
    settled: bool,
    moved: Files,
}

impl Measured {
    pub(super) fn passed(&self) -> bool {
        self.result["ok"] == true
    }

    /// The next run then knows what was open before it, without a check of its
    /// own.
    pub(super) fn remember(&self, shared: &Shared, id: &str) -> Result<()> {
        let Some(state) = self.state.as_ref().filter(|_| self.settled) else {
            return Ok(());
        };
        let command = self.result["command"].as_str().unwrap_or_default();
        let Checked {
            exit, ms, report, ..
        } = &self.checked;
        let result = Before::measured(command, workflow::rules(state), *exit, report);
        update(shared, id, |room| {
            workflow::remember(room, command, state.revision(), *ms, Some(result));
            Ok(())
        })
    }

    /// Keep it for the reviewers of this run. Returns the stored result.
    pub(super) fn hand_over(self, cache: &ReviewCache, run: &Value) -> Value {
        let command = self.result["command"].as_str().unwrap_or_default();
        let command = command.to_owned();
        let offer = match self.state {
            Some(state) => Offer::Measured(Arc::new(Handover {
                command,
                checked: self.checked,
                state,
                moved: self.moved,
            })),
            None => Offer::Unrun(Unrun {
                command,
                obstacle: Some(Obstacle::unknown()),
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
        let command = workflow::project_test(project).await?;
        Self::new(shared, id, run, project, rx, &command).ok()
    }

    pub(super) fn within(self, seconds: u64) -> Self {
        Self {
            seconds: self.seconds.min(seconds),
            ..self
        }
    }

    /// What is known about these files, or about the time that it takes.
    pub(super) fn recall(&self, now: &SourceState) -> Result<Recalled> {
        let limit = self.seconds * 1000;
        in_room(self.shared, self.id, |_, room| {
            workflow::recall(room, &self.command, now.revision(), limit)
        })
    }

    pub(super) fn obstacle(&self, code: &str) -> Option<Obstacle> {
        Obstacle::of(&self.command, code, self.seconds)
    }

    /// It did not end in time. Trying again would end the same way.
    pub(super) fn remember_slow(&self) -> Result<()> {
        update(self.shared, self.id, |room| {
            workflow::remember(room, &self.command, "", self.seconds * 1000, None);
            Ok(())
        })
    }

    /// One execution. The screen shows how long it has been running.
    pub(super) async fn execute(&self) -> Result<Checked> {
        let stop = self.rx.clone();
        let check = Terminal::project_check(self.project, &self.command, true, self.seconds, stop);
        with_clock(check, Duration::from_secs(60), |minutes| {
            let limit = self.seconds.div_ceil(60);
            if minutes >= limit {
                return;
            }
            let text = format!(
                "검사 중 · {} · {minutes}분 경과 (최대 {limit}분)",
                self.command
            );
            let _ = stage(self.shared, self.id, &text);
        })
        .await
    }

    /// Nobody can say which version of a file the check has seen that was saved
    /// while it ran. It runs once more, and if that goes on, its result only
    /// speaks for the files as they were before. A note among the files that
    /// moved earlier may move on: the check passes with each version of it.
    pub(super) async fn measure(&self, earlier: &Files) -> Result<Measured> {
        let first = self.once(earlier).await?;
        if !first.passed() || first.settled {
            return Ok(first);
        }
        self.once(&first.moved).await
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
        let after = read().await;
        let moved = before.as_ref().zip(after.as_ref());
        let moved = moved.map(|(before, after)| Moved::between(&Ground::of(run), before, after));
        let mut moved: Moved = moved.unwrap_or_default();
        let all = moved.all();
        moved.incidental.retain(|path| !earlier.contains(path));
        let settled = moved.saved().is_empty();
        let state = if settled { after } else { before };
        let compared = Before::of(run).map(|record| {
            let rules = state.as_deref().map(workflow::rules).unwrap_or_default();
            record.compare(command, &rules, checked.exit, &checked.report)
        });
        let mut result = workflow::check_result(command, &checked, compared.as_ref());
        result["revision"] = json!(state.as_ref().map(|state| state.revision()));
        Ok(Measured {
            result,
            checked,
            state,
            settled,
            moved: all,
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
