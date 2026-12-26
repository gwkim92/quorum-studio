//! Interpret protocol replies first. Regular output, session ownership and
//! review decisions share a single room transaction.
use super::*;
use std::time::{Duration, Instant};

pub(super) struct Completion<'a> {
    pub answer: agent::Answer,
    pub reports: local::Reports,
    pub browser_review: Option<crate::browser::Review>,
    pub source: workflow::SourceWatch,
    pub root: &'a Path,
    pub impact: Value,
    pub session_binding: Option<workflow::Binding>,
    pub resolution: Option<conflict::Resolution>,
    pub started: Instant,
    pub elapsed: Duration,
}

/// A plan as the host is going to use it.
struct Plan {
    text: String,
    decision: coordinator::Decision,
    /// What its author has to change first.
    faults: Vec<String>,
    /// The request itself as one step, because a second plan had faults too.
    plain: bool,
}

impl Attempt<'_> {
    fn read_plan(&self, text: String) -> Result<Plan> {
        let agents = pool(self.run)?;
        let decide = |text: &str| coordinator::decide(text, &agents, self.plan_writes());
        let mut plan = Plan {
            decision: decide(&text)?,
            text,
            faults: Vec::new(),
            plain: false,
        };
        if self.run["classic"] == true {
            let parsed = !plan.decision.fallback;
            plan.faults = workflow::slips::plan_faults(&plan.text, &agents, parsed);
        }
        if !plan.faults.is_empty() && workflow::slips::sent_back(self.run) {
            let text = workflow::slips::plain_plan(self.run, &plan.text, &agents)?;
            plan = Plan {
                decision: decide(&text)?,
                text,
                faults: Vec::new(),
                plain: true,
            };
        }
        Ok(plan)
    }

    fn finish_plan(&self, result: &str, usage: Option<Value>, elapsed: Duration) -> Result<()> {
        let Self {
            run, index, step, ..
        } = *self;
        let classic = run["classic"] == true;
        let text = if classic {
            workflow::slips::plan(run, result)
        } else {
            result.to_owned()
        };
        if classic && workflow::plan_question(&text) {
            return update(self.shared, self.id, |room| {
                workflow::ask_plan(room, index, &text, usage)
            });
        }
        let Plan {
            text,
            mut decision,
            faults,
            plain,
        } = self.read_plan(text)?;
        if let Some(message) = workflow::slips::plan_message(run, result).filter(|_| classic) {
            decision.summary = message;
        }
        update(self.shared, self.id, |room| {
            if !faults.is_empty() {
                routing::observe(room, index, false, elapsed, usage.as_ref());
                return workflow::slips::refuse_plan(room, index, &faults, &text);
            }
            if !decision.fallback
                && missing_implementation(&room["nativeRun"], index, &decision.steps)
            {
                routing::observe(room, index, false, elapsed, usage.as_ref());
                return reconcile_plan(room, index, &text, usage);
            }
            if !decision.fallback
                && !workflow::requirements::admit_plan(
                    &mut room["nativeRun"],
                    index,
                    &text,
                    &mut decision.steps,
                )?
            {
                routing::observe(room, index, false, elapsed, usage.as_ref());
                return Ok(());
            }
            routing::assign(room, &mut decision.steps);
            routing::observe(room, index, !decision.fallback, elapsed, usage.as_ref());
            if plain {
                room["nativeRun"]["plainStep"] = json!(true);
            }
            let mut msg = message(self.agent, &decision.summary);
            if run["classic"] == true {
                msg["runId"] = run["id"].clone();
                msg["coordinator"] = json!(true);
            }
            if !self.remote {
                msg["trace"] = room["nativeRun"]["steps"][index]["trace"].clone();
            }
            msg["nativeBatch"] = run["batch"].clone();
            msg["nativeStep"] = step["stepId"].clone();
            if let Some(stats) = usage {
                msg["nativeUsage"] = stats.clone();
                room["nativeRun"]["steps"][index]["usage"] = stats;
            }
            room["messages"]
                .as_array_mut()
                .ok_or("INVALID_STORE")?
                .push(msg);
            let run = &mut room["nativeRun"];
            run["steps"][index]["status"] = json!("done");
            run["fallback"] = json!(decision.fallback);
            workflow::planned(room, decision.steps)
        })
    }

    fn output_message(&self, root: &Path, result: &str) -> Value {
        let Self { run, step, .. } = *self;
        let collect_media =
            !self.remote && run["demo"] != true && !workflow::protocol_step(run, step);
        let (files, missing) = if collect_media {
            media::collect(root, self.project, result)
        } else {
            (Vec::new(), false)
        };
        let mut output = message(self.agent, result);
        output["nativeStep"] = step["stepId"].clone();
        output["nativeMedia"] = json!(files);
        output["mediaMissing"] = json!(missing);

        if collect_media && run["classic"] == true {
            classic::media::archive(
                root,
                self.project,
                self.id,
                run["id"].as_str().unwrap_or_default(),
                &mut output,
            );
        }
        if self.remote {
            output["remoteResult"] = json!(true);
        }

        output
    }

    pub(super) async fn finish_output(
        &self,
        completion: Completion<'_>,
        peer_repair: Option<&mut Option<workflow::ReviewOutcome>>,
    ) -> Result<()> {
        let Self {
            run,
            index,
            step,
            id,
            ..
        } = *self;
        let Completion {
            answer,
            reports,
            browser_review,
            source,
            root,
            impact,
            session_binding,
            resolution,
            started,
            elapsed,
        } = completion;
        let agent::Answer {
            text: result,
            usage,
            session,
        } = answer;
        let result = reports.finish(result, |brief| {
            update(self.shared, id, |room| {
                if room["nativeRun"]["id"] != run["id"]
                    || room["nativeRun"]["steps"][index]["status"] != "running"
                {
                    return Err("STALE_RUN");
                }
                local::apply_brief(room, brief)
            })
        })?;
        // An empty answer to a note is a slip like any other.
        if result.trim().is_empty() && self.phase != "steer" {
            return Err("INVALID_RESPONSE");
        }
        let result = self.with_clear_result(result).await?;
        let direct = self
            .allow_answer()
            .then(|| coordinator::direct_answer(&result))
            .flatten();
        if self.planning && direct.is_none() {
            return self.finish_plan(&result, usage, elapsed);
        }
        if run["classic"] == true && self.phase == "steer" {
            return update_with(self.shared, id, |s, room| {
                let may_edit = workflow::editing::may_join(s, room);
                workflow::steer_decision(room, index, &result, usage, may_edit)
            });
        }
        if run["classic"] == true && self.phase == "decide" {
            let mut s = self.shared.lock().map_err(|_| "STATE")?;
            return workflow::commit_decision(&mut s, id, index, &result, usage);
        }
        let result = direct.as_deref().unwrap_or(&result);

        let mut output = self.output_message(root, result);
        let evidence = if self.review {
            Some(
                self.verify(&reports, browser_review.as_ref(), &source, result)
                    .await?,
            )
        } else {
            None
        };
        if let Some(evidence) = &evidence {
            // One that nobody could read stays in the words of the reviewer.
            let hidden = || output["text"].as_str().map(crate::source::hide_values);
            let report = evidence.report().or_else(hidden);
            output["text"] = json!(report);
        }
        let outcome = evidence.as_ref().and_then(review::Evidence::verdict);
        if let Some(decision) = outcome {
            output["nativeReview"] = json!(decision == "PASS");
        }
        update_with(self.shared, id, |s, room| {
            routing::observe(
                room,
                index,
                !self.review || outcome.is_some(),
                elapsed,
                usage.as_ref(),
            );

            let reviewed = evidence
                .map(|evidence| evidence.record(room, self, impact, started, usage.as_ref()))
                .transpose()?;
            if let Some(stats) = usage {
                output["nativeUsage"] = stats.clone();
                room["nativeRun"]["steps"][index]["usage"] = stats;
            }
            if let (None, Some(binding), Some(id)) = (self.resumed, session_binding, session) {
                binding.save(room, step, id)?;
            }
            interrupted::discard(room, index);
            if !self.remote {
                output["trace"] = room["nativeRun"]["steps"][index]["trace"].clone();
            }
            if direct.is_some() {
                let answer = &mut room["nativeRun"]["steps"][index];
                answer["role"] = json!("work");
                answer["stepId"] = json!("answer");
                answer["title"] = json!("답변");
                output["nativeStep"] = json!("answer");
            }
            workflow::record_output(room, index, output)?;
            if let Some(resolution) = resolution {
                resolution.record(room, index, result)?;
            }
            if let Some(reason) = workflow::result_error(room, index) {
                return Ok(Err(reason));
            }

            if let Some((report, proofs)) = reviewed.filter(|_| outcome != Some("PASS")) {
                if let Some(slot) = peer_repair.filter(|_| outcome == Some("FIX")) {
                    // Save unfinished checks with the output even if another job
                    // is stopped. Only the in-memory verdict can authorize a fix.
                    proofs.preserve_unfinished(&mut room["nativeRun"]["steps"][index]);
                    *slot = Some(report);
                    return Ok(Ok(()));
                }
                let editors = workflow::editing::editors(s, room);
                let report = workflow::approval::within_reach(s, id, index, self.project, report);
                if review::advance_live(&mut room["nativeRun"], index, report, &editors)? {
                    workflow::sync(room)?;
                    return Ok(Ok(()));
                }
                let run = &mut room["nativeRun"];
                proofs.preserve_unfinished(&mut run["steps"][index]);
                if !workflow::steering_due(run, &[index]) {
                    return Ok(Err("REVIEW_BLOCKED"));
                }
                if editors.is_empty() {
                    // The answer to a note cannot change what was reviewed.
                    run["steps"][index]["status"] = json!("failed");
                    run["steps"][index]["error"] = json!("REVIEW_BLOCKED");
                } else {
                    // What the user added meanwhile changes the work once
                    // more. This review then has to start again in any case.
                    workflow::follow_steering(run)?;
                }
                workflow::sync(room)?;
                return Ok(Ok(()));
            }
            let run = &mut room["nativeRun"];
            let role = run["steps"][index]["role"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            run["steps"][index]["status"] = json!("done");
            classic::recovery::mark_step_succeeded(room, self.agent, &role);
            workflow::sync(room)?;
            Ok(Ok(()))
        })?
    }
}
