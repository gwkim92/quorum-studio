//! One result of the project's own check, for the files that it ran on.
use super::*;
use crate::terminal::{Checked, Terminal};
use workflow::{Before, Ground, Handover, Moved, Obstacle, Offer, Unrun};

pub(super) const SECONDS: u64 = 300;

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

/// The check that will judge this run, as far as the user allows it.
pub(super) async fn own_check(
    shared: &Shared,
    id: &str,
    run: &Value,
    project: &Path,
) -> Option<String> {
    if let Some(command) = run["verifyCommand"].as_str() {
        let allowed = gate::allow(shared, id, run, command).is_ok();
        return allowed.then(|| command.to_owned());
    }
    let allowed = {
        let s = shared.lock().ok()?;
        let room = s.data["rooms"]
            .as_array()?
            .iter()
            .find(|room| room["id"] == id)?;
        let reviewer = json!({"role":"review","write":false});
        workflow::review_shell_access(room, &reviewer, &s.project())
    };
    match allowed {
        true => workflow::project_test(project).await,
        false => None,
    }
}

/// The check did not end within this limit. Trying again would end the same
/// way.
pub(super) fn remember_slow(shared: &Shared, id: &str, command: &str, seconds: u64) -> Result<()> {
    update(shared, id, |room| {
        workflow::remember(room, command, "", seconds * 1000, None);
        Ok(())
    })
}

/// Nobody can say which version of a file the check has seen that was saved
/// while it ran. It runs once more, and if that goes on, its result only speaks
/// for the files as they were before. A note among the files that moved earlier
/// may move on: the check passes with each version of it.
pub(super) async fn measure(
    run: &Value,
    command: &str,
    project: &Path,
    rx: &watch::Receiver<bool>,
    earlier: &Files,
) -> Result<Measured> {
    let first = once(run, command, project, rx, earlier).await?;
    if !first.passed() || first.settled {
        return Ok(first);
    }
    once(run, command, project, rx, &first.moved).await
}

async fn once(
    run: &Value,
    command: &str,
    project: &Path,
    rx: &watch::Receiver<bool>,
    earlier: &Files,
) -> Result<Measured> {
    let read = async || SourceState::read(project).await.map(Arc::new).ok();
    let before = read().await;
    let checked = Terminal::project_check(project, command, true, SECONDS, rx.clone()).await?;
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
