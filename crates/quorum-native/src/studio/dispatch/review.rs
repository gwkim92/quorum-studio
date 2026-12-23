//! Verification evidence is captured against live grants, then published
//! atomically with the corresponding agent output.
use super::*;
use std::time::Instant;

// Persist the host decision separately from provider output. The wire error
// remains REVIEW_BLOCKED, so existing retry and recovery routes still apply.
pub(super) fn advance_live(
    run: &mut Value,
    index: usize,
    outcome: workflow::ReviewOutcome,
    enabled: &[String],
) -> Result<bool> {
    let Some(reason) = advance_review(run, index, outcome, enabled)? else {
        return Ok(true);
    };
    let reason = if matches!(reason, "pending" | "evidence" | "blocked")
        && run["steps"][index]["reviewStats"]["sourceReadError"] == true
    {
        "source_unreadable"
    } else {
        reason
    };
    run["steps"][index]["reviewStop"] = json!(reason);
    Ok(false)
}

pub(super) struct Evidence {
    verdict: workflow::ReviewOutcome,
    proofs: workflow::ProofView,
    browser_proof: Value,
    review_stats: Value,
    observed: Value,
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
        if run["isolated"] != true || run["automatic"] != true {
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

    pub(super) async fn verify(
        &self,
        reports: &local::Reports,
        browser_review: Option<&crate::browser::Review>,
        result: &str,
    ) -> Result<Evidence> {
        let Self {
            run, step, index, ..
        } = *self;
        let proofs = reports
            .proofs
            .finish_review(self.project, result, &self.linked_roots(reports)?)
            .await?;

        self.check_review_access(reports, &proofs, !reports.proofs.ids.is_empty())?;
        let browser_proof = if let Some(browser) = browser_review {
            browser.finish().await?
        } else {
            crate::browser::unavailable(run, step)
        };
        let mut verdict = workflow::verified_outcome(result, run, index, &proofs);
        repair_progress::bind_recovery(run, index, &mut verdict, &proofs);
        if step["browserRequired"] == true
            && browser_proof["status"] != "observed"
            && matches!(verdict, workflow::ReviewOutcome::Pass)
        {
            verdict = workflow::ReviewOutcome::Blocked;
        }
        let mut review_stats = proofs.statistics(run, step, &verdict);
        let observed = proofs.observed_progress();

        let samples = self.sample_baseline(reports, &proofs, &observed).await?;
        let current = match &verdict {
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
                &mut verdict
            {
                detail["baselineComparison"] = counts.clone();
            }
            review_stats["baseline"] = counts;
        }

        Ok(Evidence {
            verdict,
            proofs,
            browser_proof,
            review_stats,
            observed,
            samples,
        })
    }
}

impl Evidence {
    pub(super) fn verdict(&self) -> Option<&'static str> {
        self.verdict.verdict()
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
            verdict,
            proofs,
            browser_proof,
            review_stats,
            observed,
            samples,
        } = self;
        let Attempt { run, index, .. } = *attempt;
        if let Value::Array(mut latest) = observed {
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
        live["steps"][index]["reviewAccepted"] = json!(verdict.verdict() == Some("PASS"));
        if !impact.is_null() {
            live["steps"][index]["impact"] = impact;
        }
        if !browser_proof.is_null() {
            live["steps"][index]["browserProof"] = browser_proof;
        }
        workflow::metrics::record(live, index, started.elapsed(), usage, &review_stats);

        Ok((verdict, proofs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failing_baseline_needs_matching_restricted_replay() {
        let sample = json!({"scope":"suite","inventory":"cases","failed":["a"],"skipped":[],"revision":"old"});
        let observed = json!([sample]);
        let mut replay = sample;
        replay["revision"] = json!("new");
        assert!(consistent_replay(&observed, &replay));
        for key in ["scope", "inventory", "failed", "skipped"] {
            let mut mismatch = replay.clone();
            mismatch[key] = Value::Null;
            assert!(!consistent_replay(&observed, &mismatch));
        }
    }
}
