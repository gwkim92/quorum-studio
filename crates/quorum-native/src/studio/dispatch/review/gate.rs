//! The project's own check beside a review. Its result counts only for the files
//! it ran on. If somebody else saves a file, it runs again, and a result that
//! then differs says nothing about this run.
use super::*;
use workflow::{Ground, Moved, ReviewCache, ReviewProofs};

struct Measured {
    result: Value,
    // The checkout that the result belongs to.
    state: Option<Arc<SourceState>>,
    // Nobody saved a file while the check ran.
    settled: bool,
    moved: Files,
}

/// The user can withdraw or replace the project check at any time.
pub(in super::super) fn allow(shared: &Shared, id: &str, run: &Value, command: &str) -> Result<()> {
    let s = shared.lock().map_err(|_| "STATE")?;
    let room = s.data["rooms"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"] == id))
        .ok_or("ROOM_NOT_FOUND")?;
    if !s.edits
        || s.remote_room(room)
        || run["automationId"].is_string()
        || run["followupId"].is_string()
        || classic::rooms::verification(room) != command
    {
        return Err("RETRY_GRANT");
    }
    Ok(())
}

/// Run the project check before a review. Returns nothing if its earlier pass
/// still describes the whole checkout.
pub(in super::super) async fn check(
    shared: &Shared,
    id: &str,
    run: &Value,
    index: usize,
    project: &Path,
    rx: &watch::Receiver<bool>,
) -> Result<Option<Value>> {
    let step = &run["steps"][index];
    let passed_before = workflow::project_check_passed(run, step);
    if passed_before && run["verification"]["revision"].is_string() {
        let now = undo::verification_stamp(project).await.ok();
        if now.is_some_and(|now| run["verification"]["revision"] == now) {
            return Ok(None);
        }
    }
    clear_review_cache(shared, id)?;
    stage(shared, id, "verification")?;
    let cache = review_cache(shared, id)?;
    let before = cache.checked(run, step);
    let mut measured = measure(run, project, rx, &Files::new()).await?;
    if passed_before && workflow::verification_status(&measured.result) != Some("passed") {
        let files = before.zip(measured.state).map(|(before, now)| {
            let files = now.changed_since(&before);
            files.into_iter().collect()
        });
        stop(shared, id, index, files.unwrap_or_default())?;
        return Err("REVIEW_BLOCKED");
    }
    cache.keep_checked(run, step, measured.state);
    measured.result["runId"] = run["id"].clone();
    measured.result["stepId"] = step["stepId"].clone();
    Ok(Some(measured.result))
}

// Nobody can say which version of a file the check has seen that was saved
// while it ran. It runs once more, and if that goes on, its result only speaks
// for the files as they were before. A note among the files that moved earlier
// may move on: the check passes with each version of it.
async fn measure(
    run: &Value,
    project: &Path,
    rx: &watch::Receiver<bool>,
    earlier: &Files,
) -> Result<Measured> {
    let first = measure_once(run, project, rx, earlier).await?;
    if first.result["ok"] != true || first.settled {
        return Ok(first);
    }
    measure_once(run, project, rx, &first.moved).await
}

async fn measure_once(
    run: &Value,
    project: &Path,
    rx: &watch::Receiver<bool>,
    earlier: &Files,
) -> Result<Measured> {
    let command = field(run, "verifyCommand", 300)?;
    let read = async || SourceState::read(project).await.map(Arc::new).ok();
    let before = read().await;
    let mut result = workflow::verify_project(project, command, rx.clone()).await?;
    let after = read().await;
    let moved = before.as_ref().zip(after.as_ref());
    let moved = moved.map(|(before, after)| Moved::between(&Ground::of(run), before, after));
    let mut moved: Moved = moved.unwrap_or_default();
    let all = moved.all();
    moved.incidental.retain(|path| !earlier.contains(path));
    let settled = moved.saved().is_empty();
    let state = if settled { after } else { before };
    result["revision"] = json!(state.as_ref().map(|state| state.revision()));
    Ok(Measured {
        result,
        state,
        settled,
        moved: all,
    })
}

// The check passed before others changed a file. Nobody gets to repair what
// they are working on.
fn stop(shared: &Shared, id: &str, index: usize, files: Files) -> Result<()> {
    update(shared, id, |room| {
        let step = &mut room["nativeRun"]["steps"][index];
        step["reviewStop"] = json!("source_changed");
        step["reviewStats"]["changedFiles"] = shown(files);
        let nothing = workflow::Judgement {
            outcome: workflow::ReviewOutcome::Blocked,
            report: Value::Null,
            withdrawn: Vec::new(),
        };
        workflow::prove_review(room, index, &nothing, &Default::default());
        Ok(())
    })
}

impl Attempt<'_> {
    /// The files that moved since the project check of this review passed. None
    /// if its result still counts, or if there is none.
    pub(super) fn unchecked(
        &self,
        cache: &ReviewCache,
        proofs: &ReviewProofs,
        now: &SourceState,
    ) -> Option<Files> {
        if !workflow::project_check_passed(self.run, self.step) {
            return None;
        }
        let Some(state) = cache.checked(self.run, self.step) else {
            return Some(Files::new());
        };
        Some(proofs.changes(&state, now).all()).filter(|files| !files.is_empty())
    }

    /// Run the project check again because these files moved.
    pub(super) async fn repeat_project_check(
        &self,
        cache: &ReviewCache,
        proofs: &ReviewProofs,
        files: &Files,
    ) -> Result<()> {
        let command = field(self.run, "verifyCommand", 300)?;
        // Without the permission the earlier result stays outdated.
        if allow(self.shared, self.id, self.run, command).is_err() {
            return Ok(());
        }
        proofs.note_repeat(files);
        stage(self.shared, self.id, "verification")?;
        let measured = measure(self.run, self.project, self.rx, files).await;
        stage(self.shared, self.id, "review")?;
        let measured = match measured {
            Err("STOPPED") => return Err("STOPPED"),
            Ok(measured) if measured.result["ok"] == true => measured,
            _ => {
                proofs.note_unsettled();
                return Ok(());
            }
        };
        proofs.note_noise(&measured.moved);
        cache.keep_checked(self.run, self.step, measured.state);
        update(self.shared, self.id, |room| {
            let stored = &mut room["nativeRun"]["verification"];
            let mut result = measured.result;
            for key in ["runId", "stepId"] {
                result[key] = stored[key].clone();
            }
            *stored = result;
            Ok(())
        })
    }
}
