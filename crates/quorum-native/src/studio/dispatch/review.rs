//! Verification evidence is captured against live grants, then published
//! atomically with the corresponding agent output.
use super::*;
use crate::undo::SourceState;
use drift::{Drift, Observed};
use std::{collections::BTreeSet, time::Instant};
use workflow::{ReviewCache, ReviewOutcome, ReviewProofs};
pub(super) mod before;
pub(super) mod briefing;
mod drift;
pub(super) mod gate;
mod measure;
#[cfg(test)]
mod tests;

type Files = BTreeSet<String>;

pub(super) fn review_cache(shared: &Shared, id: &str) -> Result<ReviewCache> {
    let s = shared.lock().map_err(|_| "STATE")?;
    Ok(s.review_caches.get(id).cloned().unwrap_or_default())
}

fn shown(files: Files) -> Value {
    files.into_iter().take(8).collect()
}

// Persist the host decision separately from provider output. The wire error
// remains REVIEW_BLOCKED, so existing retry and recovery routes still apply.
pub(super) fn advance_live(
    run: &mut Value,
    index: usize,
    outcome: workflow::ReviewOutcome,
    enabled: &[String],
) -> Result<bool> {
    match outcome {
        ReviewOutcome::Ask(question) => {
            workflow::ask_reviewer(run, index, question);
            return Ok(true);
        }
        ReviewOutcome::Again(files) => {
            workflow::restart_review(run, index, &files);
            return Ok(true);
        }
        _ => {}
    }
    let Some(reason) = advance_review(run, index, outcome, enabled)? else {
        return Ok(true);
    };
    let stats = &run["steps"][index]["reviewStats"];
    let reason = if stats["changedFiles"].is_array() {
        "source_changed"
    } else if stats["unreadable"].is_string()
        || stats["sourceReadError"] == true && matches!(reason, "pending" | "evidence" | "blocked")
    {
        "source_unreadable"
    } else {
        reason
    };
    run["steps"][index]["reviewStop"] = json!(reason);
    Ok(false)
}

pub(super) struct Evidence {
    judgement: workflow::Judgement,
    proofs: workflow::ProofView,
    browser_proof: Value,
    review_stats: Value,
    samples: Vec<Value>,
}

fn consistent_replay(observed: &Value, restricted: &Value) -> bool {
    observed.as_array().is_some_and(|checks| {
        checks.iter().any(|original| {
            ["scope", "inventory", "failed", "skipped", "skippedSet"]
                .iter()
                .all(|k| original[*k] == restricted[*k])
        })
    })
}

impl Attempt<'_> {
    fn linked_roots(&self, reports: &local::Reports) -> Result<Vec<PathBuf>> {
        if reports.proofs.linked_roots.is_empty() {
            return Ok(Vec::new());
        }
        let s = self.shared.lock().map_err(|_| "STATE")?;
        classic::devtools::linked_test_roots(&s, self.id, self.index, self.project)
    }

    fn check_review_access(
        &self,
        reports: &local::Reports,
        proofs: &workflow::ProofView,
        require_grant: bool,
    ) -> Result<()> {
        if !proofs.still_allowed(&self.linked_roots(reports)?) {
            return Err("PERMISSION_REQUIRED");
        }
        if require_grant {
            let s = self.shared.lock().map_err(|_| "STATE")?;
            let (access, stop) =
                workflow::approval::review_grant(&s, self.id, self.index, self.project)?;
            if !matches!(access, classic::devtools::CommandScope::ReadOnlyVerify) || *stop.borrow()
            {
                return Err("STALE_RUN");
            }
        }

        Ok(())
    }

    async fn sample_baseline(
        &self,
        reports: &local::Reports,
        proofs: &workflow::ProofView,
        observed: &Value,
    ) -> Result<Vec<Value>> {
        let Self { run, index, .. } = *self;
        let mut samples = Vec::new();
        // The host has already measured the checks of this run before its edits.
        let measured = run["testsBefore"].is_object();
        if measured || run["isolated"] != true || run["automatic"] != true {
            return Ok(samples);
        }
        let prior = run["baselineAttempts"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let requests = proofs
            .baseline_requests(&run["baselineTests"])
            .into_iter()
            .filter(|(key, _, _)| !prior.iter().any(|v| v == key))
            .take(2usize.saturating_sub(prior.len()))
            .collect::<Vec<_>>();

        if requests.is_empty() {
            return Ok(samples);
        }
        let requests = update(self.shared, self.id, |room| {
            let live = &mut room["nativeRun"];
            if live["id"] != run["id"] || live["steps"][index]["status"] != "running" {
                return Err("STALE_RUN");
            }
            Ok(baseline::reserve(live, requests))
        })?;
        for (key, report, replay) in baseline::sample(
            self.shared,
            self.id,
            index,
            self.project,
            run,
            &requests,
            self.rx.clone(),
        )
        .await
        {
            let Some(base) = run["worktree"]["base"].as_str() else {
                continue;
            };
            let Some(sample) = proofs.baseline(&key, &report, base) else {
                continue;
            };
            let failing = sample["failed"].as_array().is_some_and(|f| !f.is_empty());
            if !failing
                || replay
                    .as_ref()
                    .and_then(|rerun| proofs.baseline(&key, rerun, base))
                    .is_some_and(|restricted| consistent_replay(observed, &restricted))
            {
                samples.push(sample);
            }
        }
        if *self.rx.borrow() {
            return Err("STOPPED");
        }

        self.check_review_access(reports, proofs, true)?;
        Ok(samples)
    }

    /// The checkout before this attempt. Until a writer has ended, nobody knows
    /// what it changed.
    pub(super) async fn watch_source(&self) -> Result<workflow::SourceWatch> {
        let earlier = review_cache(self.shared, self.id)?.continued(self.run, self.step);
        let earlier = earlier.map(|turn| turn.state);
        let source = workflow::SourceWatch::start(self.run, self.step, self.project, earlier).await;
        if self.write {
            update(self.shared, self.id, |room| {
                source.begin(&mut room["nativeRun"], self.index);
                Ok(())
            })?;
        }
        Ok(source)
    }

    fn checks<'a>(&'a self, proofs: &'a ReviewProofs) -> local::Checks<'a> {
        local::Checks {
            app: self.shared,
            room: self.id,
            run_id: self.run["id"].as_str().unwrap_or_default(),
            index: self.index,
            project: self.project,
            proofs,
        }
    }

    // The trace can only convict. A reviewer may also write in other ways.
    fn reviewer_edited(&self) -> Result<bool> {
        let run = run_record(self.shared, self.id)?;
        let trace = run["steps"][self.index]["trace"].as_array();
        Ok(trace.is_some_and(|rows| rows.iter().any(|row| row["kind"] == "editing")))
    }

    // The files that moved since a check passed, if there are any.
    fn outdated(
        &self,
        cache: &ReviewCache,
        proofs: &ReviewProofs,
        now: &SourceState,
    ) -> Option<Files> {
        let tests = proofs.outdated(now).into_iter().map(|(_, files)| files);
        let project = self.unchecked(cache, proofs, now);
        tests.chain(project).reduce(|all, files| &all | &files)
    }

    // A result from before a file moved says nothing about the project as it is
    // now. Others may go on working, so there is a second round.
    async fn measure_again(&self, cache: &ReviewCache, proofs: &ReviewProofs) -> Result<()> {
        for _ in 0..2 {
            let Ok(now) = SourceState::read(self.project).await else {
                break;
            };
            if self.outdated(cache, proofs, &now).is_none() {
                break;
            }
            if let Some(files) = self.unchecked(cache, proofs, &now) {
                let repeated = self.repeat_project_check(cache, proofs, &now, &files);
                if !repeated.await? {
                    break;
                }
            }
            self.checks(proofs).refresh(&now).await;
        }
        Ok(())
    }

    // Compare the checkout with the one that the review began with, and let the
    // result fall if it no longer has a ground. Returns the statistics of that.
    async fn settle(
        &self,
        source: &workflow::SourceWatch,
        (cache, results): (&ReviewCache, &ReviewProofs),
        proofs: &workflow::ProofView,
        browser: &Value,
        outcome: &mut ReviewOutcome,
    ) -> Result<Value> {
        let Self { run, step, .. } = *self;
        let mut stats = json!({});
        let stands = drift::stands(outcome, proofs, workflow::continues(run, step));
        let unseen = matches!(outcome, ReviewOutcome::Pass)
            && step["browserRequired"] == true
            && browser["status"] != "observed";
        let ground = workflow::Ground::of(run);
        let seen = source.look(&ground, self.project).await;
        if let Err(entry) = &seen {
            stats["unreadable"] = json!(entry.path);
        }
        let Ok(Some((moved, now))) = seen else {
            if unseen || seen.is_err() && !stands {
                *outcome = ReviewOutcome::Blocked;
            }
            return Ok(stats);
        };
        if !now.left_out().is_empty() {
            stats["leftOut"] = now.left_out().iter().take(8).cloned().collect();
        }
        let outside: Vec<_> = now.outside().take(8).collect();
        if !outside.is_empty() {
            stats["outside"] = json!(outside);
        }
        let editing = self.reviewer_edited()?;
        if editing && moved.all().is_empty() {
            stats["editsNotFound"] = json!(true);
        }
        let passes = matches!(outcome, ReviewOutcome::Pass);
        let late = passes.then(|| self.outdated(cache, results, &now));
        let drift = Observed {
            run,
            moved: &moved,
            proofs,
            editing,
            late: late.flatten(),
        }
        .drift();
        let restart = workflow::review_can_restart(run, step);
        // What the check always writes would move during the next review, too.
        let record = run_record(self.shared, self.id)?;
        let helps = !workflow::always_written(&record, &moved.others);
        match drift {
            Drift::Elsewhere(files) if !stands && restart && helps => {
                *outcome = ReviewOutcome::Again(files);
            }
            Drift::Caught(files) => {
                stats["changedFiles"] = shown(files);
                *outcome = ReviewOutcome::Blocked;
            }
            Drift::Elsewhere(files) | Drift::Late(files) if !stands => {
                stats["changedFiles"] = shown(files);
                *outcome = ReviewOutcome::Blocked;
            }
            // The page may look different since the last file moved.
            _ if unseen && restart && browser["reason"] == crate::browser::STALE_SCREEN => {
                *outcome = ReviewOutcome::Again(moved.all());
            }
            _ if unseen => *outcome = ReviewOutcome::Blocked,
            _ => {}
        }
        if let ReviewOutcome::Ask(detail) | ReviewOutcome::Correct(detail) = outcome {
            detail["checkout"] = json!(now.revision());
            cache.hold(run, step, now, proofs.clone());
        }
        Ok(stats)
    }

    pub(super) async fn verify(
        &self,
        reports: &local::Reports,
        browser_review: Option<&crate::browser::Review>,
        source: &workflow::SourceWatch,
        result: &str,
    ) -> Result<Evidence> {
        let Self {
            run, step, index, ..
        } = *self;
        let cache = review_cache(self.shared, self.id)?;
        let results = reports.proofs.grounded(run);
        if workflow::claims_pass(result) {
            self.measure_again(&cache, &results).await?;
        }
        let proofs = results
            .finish_review(self.project, result, &self.linked_roots(reports)?)
            .await?;

        self.check_review_access(reports, &proofs, reports.proofs.runs_commands())?;
        let browser_proof = if let Some(browser) = browser_review {
            browser.finish().await?
        } else {
            crate::browser::unavailable(run, step)
        };
        let mut judgement = workflow::judge(result, run, index, &proofs);
        let verdict = &mut judgement.outcome;
        repair_progress::bind_recovery(run, index, verdict, &proofs);
        let kept = (&cache, &results);
        let source_stats = self
            .settle(source, kept, &proofs, &browser_proof, verdict)
            .await?;
        let mut review_stats = proofs.statistics(run, step, &judgement);
        for (key, value) in source_stats.as_object().into_iter().flatten() {
            review_stats[key] = value.clone();
        }
        let observed = proofs.observed_progress();

        let samples = self.sample_baseline(reports, &proofs, &observed).await?;
        let verdict = &mut judgement.outcome;
        let current = match verdict {
            workflow::ReviewOutcome::Fix(detail) | workflow::ReviewOutcome::Partial(detail)
                if detail["observedProgress"].is_array() =>
            {
                &detail["observedProgress"]
            }
            _ => &observed,
        };

        // Most reviews reuse the baseline unchanged. Only materialize a
        // combined list when this review contributed new observations.
        let combined;
        let comparisons = if samples.is_empty() {
            &run["baselineTests"]
        } else {
            let mut rows = run["baselineTests"].as_array().cloned().unwrap_or_default();
            rows.extend(samples.iter().cloned());
            combined = Value::Array(rows);
            &combined
        };
        let counts = repair_progress::classify_failures(comparisons, current);
        if !counts.is_null() {
            if let workflow::ReviewOutcome::Fix(detail) | workflow::ReviewOutcome::Partial(detail) =
                verdict
            {
                detail["baselineComparison"] = counts.clone();
            }
            review_stats["baseline"] = counts;
        }

        Ok(Evidence {
            judgement,
            proofs,
            browser_proof,
            review_stats,
            samples,
        })
    }
}

impl Evidence {
    pub(super) fn verdict(&self) -> Option<&'static str> {
        self.judgement.outcome.verdict()
    }

    /// The report as the host read it, or nothing when nobody could.
    pub(super) fn report(&self) -> Option<String> {
        let report = &self.judgement.report;
        (!report.is_null()).then(|| report.to_string())
    }

    pub(super) fn record(
        self,
        room: &mut Value,
        attempt: &Attempt<'_>,
        impact: Value,
        started: Instant,
        usage: Option<&Value>,
    ) -> Result<(workflow::ReviewOutcome, workflow::ProofView)> {
        let Self {
            judgement,
            proofs,
            browser_proof,
            review_stats,
            samples,
        } = self;
        let Attempt { run, index, .. } = *attempt;
        if let Value::Array(mut latest) = proofs.indexed_progress() {
            if run["isolated"] != true && !latest.is_empty() {
                for old in room["nativeTestIndex"].as_array().into_iter().flatten() {
                    if latest.len() >= 64 {
                        break;
                    }
                    if latest.iter().any(|v| v["revision"] == old["revision"])
                        && !latest.iter().any(|v| v["scope"] == old["scope"])
                    {
                        latest.push(old.clone());
                    }
                }
                room["nativeTestIndex"] = Value::Array(latest);
            }
        }
        let live = &mut room["nativeRun"];
        if !samples.is_empty() {
            if !live["baselineTests"].is_array() {
                live["baselineTests"] = json!([]);
            }
            live["baselineTests"]
                .as_array_mut()
                .ok_or("INVALID_PLAN")?
                .extend(samples);
        }
        let verdict = judgement.outcome.verdict();
        live["steps"][index]["reviewAccepted"] = json!(verdict == Some("PASS"));
        if !impact.is_null() {
            live["steps"][index]["impact"] = impact;
        }
        if !browser_proof.is_null() {
            live["steps"][index]["browserProof"] = browser_proof;
        }
        workflow::metrics::record(live, index, started.elapsed(), usage, &review_stats);
        if matches!(judgement.outcome, workflow::ReviewOutcome::Ask(_)) {
            // The results stay in memory. If the host ends before the answer,
            // the open checks are still known.
            proofs.preserve_unfinished(&mut live["steps"][index]);
        } else {
            workflow::question_answered(live, index);
        }
        workflow::prove_review(room, index, &judgement, &proofs);

        Ok((judgement.outcome, proofs))
    }
}
