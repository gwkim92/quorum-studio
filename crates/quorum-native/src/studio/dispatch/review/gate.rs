//! The project's own check beside a review. Its result counts only for the files
//! it ran on. If somebody else saves a file, it runs again, and a result that
//! then differs says nothing about this run.
use super::measure::OwnCheck;
use super::*;
use workflow::{Offer, ReviewCache, ReviewProofs};

/// The user can withdraw or replace the project check at any time.
pub(in super::super) fn allow(shared: &Shared, id: &str, run: &Value, command: &str) -> Result<()> {
    let s = shared.lock().map_err(|_| "STATE")?;
    let room = s.data["rooms"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"] == id))
        .ok_or("ROOM_NOT_FOUND")?;
    // The permission is still there. Sharing began meanwhile.
    if s.remote_room(room) {
        return Err("ROOM_SHARED");
    }
    if !s.edits
        || run["automationId"].is_string()
        || run["followupId"].is_string()
        || classic::rooms::verification(room) != command
    {
        return Err("RETRY_GRANT");
    }
    Ok(())
}

/// Run the project check before a review. Returns its result, and how the output
/// of a failure ends, or nothing if its earlier pass still describes the whole
/// checkout.
pub(in super::super) async fn check(
    shared: &Shared,
    id: &str,
    run: &Value,
    index: usize,
    project: &Path,
    rx: &watch::Receiver<bool>,
) -> Result<Option<(Value, Option<String>)>> {
    let step = &run["steps"][index];
    let command = field(run, "verifyCommand", 300)?;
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
    let own = OwnCheck::new(shared, id, run, project, rx, command)?;
    let mut ending = None;
    let mut result = match own.measure(&Files::new()).await {
        Err(code) => {
            if code == "TIMEOUT" {
                own.remember_slow()?;
            }
            own.hindrance(code).ok_or(code)?.stored(command)
        }
        Ok(measured) => {
            if passed_before && workflow::verification_status(&measured.result) != Some("passed") {
                let files = match (cache.offer(run), measured.state()) {
                    (Some(Offer::Measured(given)), Some(now)) => {
                        now.changed_since(&given.ran.state)
                    }
                    _ => Default::default(),
                };
                stop(shared, id, index, files.into_iter().collect())?;
                return Err("REVIEW_BLOCKED");
            }
            ending = measured.ending();
            measured.hand_over(&cache, run)
        }
    };
    result["runId"] = run["id"].clone();
    result["stepId"] = step["stepId"].clone();
    Ok(Some((result, ending)))
}

/// What the chat says about a result.
pub(in super::super) fn row(run: &Value, result: &Value) -> Value {
    let state = match result["status"].as_str() {
        Some("passed") => "통과",
        Some("not_run") => "미완료",
        _ => "실패",
    };
    let mut parts = vec![
        format!("자동 검증 {state}"),
        result["command"].as_str().unwrap_or_default().to_owned(),
    ];
    let notes = result["notes"].as_array().into_iter().flatten();
    let told = std::iter::once(&result["detail"]).chain(notes);
    parts.extend(told.filter_map(Value::as_str).map(str::to_owned));
    if let (2, "실패", Some(code)) = (parts.len(), state, result["exitCode"].as_i64()) {
        parts.push(format!("종료 코드 {code}"));
    }
    let mut row = message("system", &parts.join(" · "));
    row["runId"] = run["id"].clone();
    row["commandGate"] = json!(true);
    row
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
            unproven: Vec::new(),
            withdrawn: Vec::new(),
            overruled: Vec::new(),
            cited: Default::default(),
            doubts: Vec::new(),
            green: Default::default(),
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
        let Some(Offer::Measured(given)) = cache.offer(self.run) else {
            return Some(Files::new());
        };
        let files = proofs.changes(&given.ran.state, now).all();
        (!files.is_empty()).then_some(files)
    }

    // Nobody saved a file since the check ran, and it writes these itself.
    fn repeats_itself(
        &self,
        cache: &ReviewCache,
        now: &SourceState,
        files: &Files,
    ) -> Result<bool> {
        let run = run_record(self.shared, self.id)?;
        Ok(match cache.offer(&run) {
            Some(Offer::Measured(given)) => {
                given.ran.left.revision() == now.revision() && workflow::always_written(&run, files)
            }
            _ => false,
        })
    }

    /// Run the project check again because these files moved. Returns whether
    /// it counts for the files as they are now.
    pub(super) async fn repeat_project_check(
        &self,
        cache: &ReviewCache,
        proofs: &ReviewProofs,
        now: &SourceState,
        files: &Files,
    ) -> Result<bool> {
        if self.repeats_itself(cache, now, files)? {
            return Ok(false);
        }
        let Self {
            shared, id, run, ..
        } = *self;
        let command = field(run, "verifyCommand", 300)?;
        // Without the permission the earlier result stays outdated.
        if allow(shared, id, run, command).is_err() {
            return Ok(false);
        }
        proofs.note_repeat(files);
        stage(shared, id, "verification")?;
        let own = OwnCheck::new(shared, id, run, self.project, self.rx, command)?;
        let measured = own.measure(files).await;
        stage(shared, id, "review")?;
        let measured = match measured {
            Err("STOPPED") => return Err("STOPPED"),
            Ok(measured) if measured.passed() => measured,
            _ => {
                proofs.note_unsettled();
                return Ok(false);
            }
        };
        let settled = measured.settled();
        let mut result = measured.hand_over(cache, run);
        if let Some(Offer::Measured(given)) = cache.offer(run) {
            proofs.note_noise(&given.ran.moved);
            if settled {
                proofs.adopt(&given)?;
            }
        }
        update(shared, id, |room| {
            let stored = &mut room["nativeRun"]["verification"];
            for key in ["runId", "stepId"] {
                result[key] = stored[key].take();
            }
            *stored = result;
            Ok(())
        })?;
        Ok(settled)
    }
}
