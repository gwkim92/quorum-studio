//! Verification evidence is captured against live grants, then published
//! atomically with the corresponding agent output.
use super::*;
use std::{collections::BTreeSet, time::Instant};

// Persist the host decision separately from provider output. The wire error
// remains REVIEW_BLOCKED, so existing retry and recovery routes still apply.
pub(super) fn advance_live(
    run: &mut Value,
    index: usize,
    outcome: workflow::ReviewOutcome,
    enabled: &[String],
) -> Result<bool> {
    if let workflow::ReviewOutcome::Ask(question) = outcome {
        workflow::ask_reviewer(run, index, question);
        return Ok(true);
    }
    let Some(reason) = advance_review(run, index, outcome, enabled)? else {
        return Ok(true);
    };
    let stats = &run["steps"][index]["reviewStats"];
    let reason = if stats["changedFiles"].is_array() {
        "source_changed"
    } else if matches!(reason, "pending" | "evidence" | "blocked")
        && stats["sourceReadError"] == true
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
                classic::devtools::agent_grant(&s, self.id, self.index, self.project)?;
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

    fn checks<'a>(&'a self, reports: &'a local::Reports) -> local::Checks<'a> {
        local::Checks {
            app: self.shared,
            room: self.id,
            run_id: self.run["id"].as_str().unwrap_or_default(),
            index: self.index,
            project: self.project,
            proofs: &reports.proofs,
        }
    }

    fn reviewer_edited(&self) -> Result<bool> {
        let run = run_record(self.shared, self.id)?;
        let trace = run["steps"][self.index]["trace"].as_array();
        Ok(trace.is_some_and(|rows| rows.iter().any(|row| row["kind"] == "editing")))
    }

    // Files whose change takes away the ground of this review: those of the run
    // itself, and any other file if the reviewer edited or a result depended on
    // the change.
    fn changed_files(
        &self,
        moved: workflow::Moved,
        proofs: &workflow::ProofView,
    ) -> Result<Option<BTreeSet<String>>> {
        if !moved.own.is_empty() {
            return Ok(Some(moved.own));
        }
        let suspicious =
            proofs.unsettled() || !moved.elsewhere.is_empty() && self.reviewer_edited()?;
        Ok(suspicious.then_some(moved.elsewhere))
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
        let own = workflow::OwnFiles::of(run);
        let moved = source.moved(&own, self.project).await.unwrap_or_default();
        if moved.only_elsewhere() {
            self.checks(reports).refresh().await;
        }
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
        let mut judgement = workflow::judge(result, run, index, &proofs);
        let verdict = &mut judgement.outcome;
        repair_progress::bind_recovery(run, index, verdict, &proofs);
        if step["browserRequired"] == true
            && browser_proof["status"] != "observed"
            && matches!(verdict, workflow::ReviewOutcome::Pass)
        {
            *verdict = workflow::ReviewOutcome::Blocked;
        }
        let moved = source.moved(&own, self.project).await.unwrap_or_default();
        let changed = self.changed_files(moved, &proofs)?;
        if changed.is_some() {
            *verdict = workflow::ReviewOutcome::Blocked;
        }
        if matches!(verdict, workflow::ReviewOutcome::Ask(_)) {
            reports.proofs.hold(run, step);
        }
        let mut review_stats = proofs.statistics(run, step, &judgement);
        if let Some(files) = changed {
            review_stats["changedFiles"] = files.into_iter().take(8).collect();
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

#[cfg(test)]
mod tests {
    use super::*;

    // A review of a run that changed cart.js. The reviewer may not run tests.
    async fn review_while(change: impl FnOnce(&Shared, &Path)) -> (Value, Option<&'static str>) {
        let (_tmp, app, project, mut run) = local::fixture();
        std::fs::write(project.join("cart.js"), "one").unwrap();
        std::fs::write(project.join("README.md"), "one").unwrap();
        run["requiresEdit"] = json!(true);
        run["steps"] = json!([
            {"role":"work","write":true,"agent":"codex","stepId":"work","status":"done",
                "changed":[{"path":"cart.js","status":"M"}]},
            {"role":"review","write":false,"agent":"claude","stepId":"review","status":"running",
                "dependsOn":["work"]}
        ]);
        app.lock().unwrap().data["rooms"][0]["nativeRun"] = run.clone();
        let step = &run["steps"][1];
        let source = workflow::SourceWatch::start(&run, step, &project).await;
        change(&app, &project);
        let rx = watch::channel(false).1;
        let attempt = Attempt {
            shared: &app,
            id: "one",
            project: &project,
            index: 1,
            rx: &rx,
            run: &run,
            step,
            agent: "claude",
            phase: "review",
            text: "",
            resumed: None,
            write: false,
            browser: false,
            remote: false,
            planning: false,
            review: true,
        };
        let report = json!({"message":"확인했습니다.","verdict":"PASS","checks":[
            {"id":"work","status":"passed","basis":"inspection","evidence":"cart.js:1"}]});
        let evidence = attempt
            .verify(&Default::default(), None, &source, &report.to_string())
            .await
            .unwrap();
        let verdict = evidence.verdict();
        let mut live = run.clone();
        live["steps"][1]["reviewStats"] = evidence.review_stats;
        advance_live(&mut live, 1, evidence.judgement.outcome, &[]).unwrap();
        (live["steps"][1].clone(), verdict)
    }

    #[tokio::test]
    async fn only_changes_that_concern_the_run_end_its_review() {
        let (step, verdict) = review_while(|_, project| {
            std::fs::write(project.join("README.md"), "two").unwrap();
        })
        .await;
        assert_eq!(verdict, Some("PASS"));
        assert!(step["reviewStats"]["changedFiles"].is_null());

        let (step, verdict) = review_while(|_, project| {
            std::fs::write(project.join("cart.js"), "two").unwrap();
        })
        .await;
        assert_ne!(verdict, Some("PASS"));
        assert_eq!(step["reviewStop"], "source_changed");
        assert_eq!(step["reviewStats"]["changedFiles"], json!(["cart.js"]));
    }

    #[tokio::test]
    async fn a_reviewer_that_edits_any_file_is_caught() {
        let (step, verdict) = review_while(|app, project| {
            std::fs::write(project.join("README.md"), "two").unwrap();
            app.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][1]["trace"] =
                json!([{"kind":"editing","label":"파일 수정","detail":"README.md"}]);
        })
        .await;
        assert_ne!(verdict, Some("PASS"));
        assert_eq!(step["reviewStop"], "source_changed");
        assert_eq!(step["reviewStats"]["changedFiles"], json!(["README.md"]));
    }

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
