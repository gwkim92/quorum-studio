//! A host observation can justify another bounded repair, never a PASS.
//! Retain only the last comparison, separate from the writer's feedback.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const INSPECTION_LIMIT: u64 = 3;

pub(super) enum Decision {
    Continue(Value),
    Recovered(Value),
    Unchanged(Value, usize),
    Stalled,
    Inconclusive,
}

pub(super) fn can_attempt(run: &Value, count: u64) -> bool {
    count < INSPECTION_LIMIT
        || count < coordinator::MAX_STEPS as u64 && run["lastRepairFeedback"]["count"] == count
}

/// The automatic rounds are over. A click by the user opens exactly one
/// more at this place, and only measured progress can extend it.
pub(in crate::studio) fn repair_again(
    run: &mut Value,
    index: usize,
    report: Value,
    writers: &[String],
) -> Result<()> {
    let fields = run.as_object_mut().ok_or("INVALID_PLAN")?;
    for key in ["repairStalled", "lastRepairFeedback"] {
        fields.shift_remove(key);
    }
    run["repairCount"] = json!(INSPECTION_LIMIT - 1);
    if repair(run, index, report, writers)?.is_some() {
        return Err("STALE_RUN");
    }
    run["steps"][index]["title"] = json!("검토에서 찾은 문제 다시 수정");
    Ok(())
}

// Preserve only a recovery witness for a different, already checked ID
// across a targeted correction. The verdict gate independently verifies
// its checkout, run, current grants and the fresh command result.
pub(super) fn bind_recovery(
    run: &Value,
    index: usize,
    verdict: &mut workflow::ReviewOutcome,
    proofs: &workflow::ProofView,
) {
    use workflow::ReviewOutcome::*;
    if run["repairCount"] != INSPECTION_LIMIT || !run["lastRepairFeedback"].is_string() {
        return;
    }
    match verdict {
        Fix(report) | Partial(report) if bootstrap(run, index, report, proofs) => {
            report["recoveredPriorSuite"] = json!(true);
        }
        Correct(detail)
            if matches!(
                detail["issue"].as_str(),
                Some("recheck" | "insufficient_evidence")
            ) && digest(&detail["revision"]).is_some() =>
        {
            if let Some(writer) = recent(run, INSPECTION_LIMIT).next() {
                let recovered = writer["reviewFeedback"]["pendingVerification"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|s| {
                        detail["checkIds"]
                            .as_array()
                            .is_some_and(|ids| !ids.contains(&s["check"]))
                            && proofs.recovered_suite(s)
                    })
                    .map(witness)
                    .collect::<Vec<_>>();
                if !recovered.is_empty() {
                    detail["recoveredSuites"] = json!(recovered);
                }
            }
        }
        _ => {}
    }
}

fn witness(suite: &Value) -> String {
    format!("{:x}", Sha256::digest(suite.to_string()))
}

// Old runs have a feedback fingerprint but no comparable case snapshot.
// Bootstrap exactly once at the boundary, and only on a fresh review of
// the same completed repair. Subsequent decisions require case recovery.
fn bootstrap(run: &Value, index: usize, report: &Value, proofs: &workflow::ProofView) -> bool {
    if run["repairCount"] != INSPECTION_LIMIT
        || run["classic"] != true
        || run["retry"] != true
        || run["status"] != "running"
        || run["repaired"] != true
        || !run["lastRepairFeedback"].is_string()
        || report["verdict"] != "FIX"
        || !snapshot(&report["observedProgress"])
            .is_some_and(|s| s.values().any(|v| !v.failed.is_empty()))
    {
        return false;
    }
    let step = &run["steps"][index];
    let Some(writer) = recent(run, INSPECTION_LIMIT).next() else {
        return false;
    };
    let prior = &writer["reviewFeedback"];
    if step["role"] != "review"
        || step["write"] != false
        || step["status"] != "running"
        || writer["write"] != true
        || writer["status"] != "done"
        || !step["dependsOn"]
            .as_array()
            .is_some_and(|ids| ids.contains(&writer["stepId"]))
        || prior["verdict"] != "FIX"
        || run["lastRepairFeedback"] != fingerprint(prior)
    {
        return false;
    }
    let command = |report: &Value, id: &Value, status: &str| {
        report["checks"].as_array().is_some_and(|checks| {
            checks.iter().any(|check| {
                check["id"] == *id && check["status"] == status && check["basis"] == "command"
            })
        })
    };
    let correction = &step["reviewCorrection"];
    let carried = |suite: &Value| {
        run["id"].is_string()
            && correction["runId"] == run["id"]
            && matches!(
                correction["issue"].as_str(),
                Some("recheck" | "insufficient_evidence")
            )
            && digest(&correction["revision"]).is_some()
            && command(&correction["report"], &suite["check"], "passed")
            && correction["checkIds"]
                .as_array()
                .is_some_and(|ids| !ids.contains(&suite["check"]))
            && correction["recoveredSuites"]
                .as_array()
                .is_some_and(|keys| keys.contains(&json!(witness(suite))))
    };
    prior["pendingVerification"].as_array().is_some_and(|old| {
        old.iter().any(|suite| {
            let id = &suite["check"];
            command(prior, id, "failed")
                && command(report, id, "passed")
                && (proofs.recovered_suite(suite) || carried(suite))
        })
    })
}

// Retain the old duplicate guard for inspections and pre-upgrade runs.
// A different sentence never extends the inspection budget.
fn fingerprint(report: &Value) -> String {
    let defects: BTreeSet<_> = report["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|check| check["status"] == "failed")
        .chain(report["findings"].as_array().into_iter().flatten())
        .filter_map(|item| item["evidence"].as_str())
        .map(|e| e.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    format!("{:x}", Sha256::digest(json!(defects).to_string()))
}

struct Sample<'a> {
    revision: &'a str,
    inventory: &'a str,
    failed: BTreeSet<&'a str>,
    skipped: BTreeSet<&'a str>,
    skipped_set: Option<&'a str>,
}

impl Sample<'_> {
    fn resolved(&self) -> bool {
        self.failed.is_empty() && self.skipped.is_empty() && self.skipped_set.is_none()
    }

    // A compacted set proves equality only. A different set might include
    // a formerly failing case, even if its total became smaller.
    fn skips_covered_by(&self, prior: &Self) -> bool {
        match (self.skipped_set, prior.skipped_set) {
            (Some(new), Some(old)) => new == old,
            (Some(new), None) if !prior.skipped.is_empty() => {
                new == workflow::ProofView::skipped_set(prior.skipped.iter().copied())
            }
            (None, Some(old)) if !self.skipped.is_empty() => {
                old == workflow::ProofView::skipped_set(self.skipped.iter().copied())
            }
            (None, _) if self.skipped.is_empty() => true,
            (None, None) => self.skipped.is_subset(&prior.skipped),
            _ => false,
        }
    }
}

type Snapshot<'a> = BTreeMap<&'a str, Sample<'a>>;

fn digest(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn cases(value: &Value) -> Option<BTreeSet<&str>> {
    let items = value.as_array()?;
    let ids = items.iter().map(digest).collect::<Option<BTreeSet<_>>>()?;
    (ids.len() == items.len()).then_some(ids)
}

fn snapshot(raw: &Value) -> Option<Snapshot<'_>> {
    let mut entries = Snapshot::new();
    for row in raw.as_array()? {
        let item = Sample {
            revision: digest(&row["revision"])?,
            inventory: digest(&row["inventory"])?,
            failed: cases(&row["failed"])?,
            skipped: cases(&row["skipped"])?,
            skipped_set: match row.get("skippedSet") {
                Some(value) => Some(digest(value)?),
                None => None,
            },
        };
        if item.skipped_set.is_some() && !item.skipped.is_empty()
            || !item.failed.is_disjoint(&item.skipped)
            || entries.insert(digest(&row["scope"])?, item).is_some()
        {
            return None;
        }
    }
    (!entries.is_empty()).then_some(entries)
}

#[derive(Debug, PartialEq)]
enum Comparison {
    Recovered,
    Unchanged(usize),
    Stalled,
}

// The inventory commits to every observed case. With the exact same set,
// a failure that is neither failing nor skipped must now have passed.
fn recovered(before: &Snapshot<'_>, after: &Snapshot<'_>) -> Option<Comparison> {
    // A completed suite need not run again. Every unresolved one must
    // remain comparable, and a new unresolved scope precludes extension.
    if after
        .iter()
        .any(|(key, sample)| !before.contains_key(key) && !sample.resolved())
    {
        return None;
    }
    let mut progress = false;
    let mut regressed = false;
    let mut unchanged = true;
    let mut failures = 0;
    for (key, old) in before {
        if old.resolved() && !after.contains_key(key) {
            continue;
        }
        let new = after.get(key)?;
        // New tests or newly discovered failures can still warrant a repair
        // within the ordinary budget, but cannot establish net recovery.
        if new.inventory != old.inventory || !new.failed.is_subset(&old.failed) {
            return None;
        }
        let covered = new.skips_covered_by(old);
        unchanged &= new.failed == old.failed && covered && old.skips_covered_by(new);
        failures += new.failed.len();
        regressed |= !covered;
        if new.failed.len() < old.failed.len() {
            regressed |= old.revision == new.revision;
            progress = true;
        }
    }
    Some(if progress && !regressed {
        Comparison::Recovered
    } else if unchanged && failures > 0 {
        Comparison::Unchanged(failures)
    } else {
        Comparison::Stalled
    })
}

fn compare(
    run: &Value,
    review: &Value,
    count: u64,
    after: Option<&Snapshot<'_>>,
) -> Option<Comparison> {
    // A retry may have a new invocation ID. Require the same review
    // and its completed repair dependency, not merely the same budget.
    let previous = &run["lastRepairFeedback"];
    let prior = previous["repair"].as_str()?;
    if previous["count"] != count
        || previous["review"] != review["stepId"]
        || !review["dependsOn"].as_array()?.iter().any(|id| id == prior)
        || !run["steps"].as_array()?.iter().any(|s| {
            s["stepId"] == prior
                && s["role"] == "work"
                && s["write"] == true
                && s["status"] == "done"
        })
    {
        return None;
    }
    recovered(&snapshot(&previous["observations"])?, after?)
}

pub(super) fn assess(
    run: &Value,
    index: usize,
    count: u64,
    next: &str,
    report: &mut Value,
) -> Decision {
    use Decision::*;
    let bootstrap = report
        .as_object_mut()
        .and_then(|fields| fields.shift_remove("recoveredPriorSuite"))
        .is_some_and(|v| v == true);
    let mut observed = report
        .as_object_mut()
        .and_then(|fields| fields.shift_remove("observedProgress"))
        .unwrap_or_default();
    // What failed before the run is nothing that a repair has to solve.
    for row in observed.as_array_mut().into_iter().flatten() {
        if row["old"] == true {
            row["failed"] = json!([]);
        }
    }
    let after = snapshot(&observed);
    let review = &run["steps"][index];
    let feedback =
        || json!({"count":count+1,"review":review["stepId"],"repair":next,"observations":observed});
    let has_failures = after
        .as_ref()
        .is_some_and(|rows| rows.values().any(|row| !row.failed.is_empty()));
    if count > 0 {
        match compare(run, review, count, after.as_ref()) {
            Some(Comparison::Stalled) => return Stalled,
            Some(Comparison::Unchanged(failures)) => return Unchanged(feedback(), failures),
            Some(Comparison::Recovered) if has_failures => return Recovered(feedback()),
            None if count >= INSPECTION_LIMIT => {
                return if count == INSPECTION_LIMIT
                    && bootstrap
                    && has_failures
                    && run["lastRepairFeedback"].is_string()
                {
                    Recovered(feedback())
                } else {
                    Inconclusive
                };
            }
            _ => {}
        }
    }
    if has_failures {
        Continue(feedback())
    } else {
        let hash = fingerprint(report);
        if count > 0 && run["lastRepairFeedback"] == hash {
            return Stalled;
        }
        Continue(json!(hash))
    }
}

// A newly authorized follow-up keeps the old dependency graph but resets
// repairCount. A retry of the same request must retain its handoff limit.
fn recent(run: &Value, count: u64) -> impl Iterator<Item = &Value> {
    run["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|s| s["role"] == "work" && repair_number(s).is_some())
        .take(count as usize)
}

pub(super) fn assigned(run: &Value, count: u64) -> Option<&Value> {
    let review = run["lastRepairFeedback"]["review"].as_str()?;
    recent(run, count)
        .find(|s| s["repairHandoff"]["reviewStepId"] == review)
        .and_then(|s| s["repairHandoff"].get("to").filter(|to| to.is_string()))
}

// Only the host's admitted local writer pool can supply a replacement.
// A selected plan, a direct assignment and a task-specific permission
// cannot be transferred to another provider by a review.
pub(super) fn handoff(
    run: &Value,
    count: u64,
    report: &Value,
    enabled: &[String],
    failures: usize,
) -> Option<Value> {
    if run["classic"] != true
        || run["status"] != "running"
        || !matches!(run["mode"].as_str(), Some("work" | "team"))
        || !(run["action"].is_null() || matches!(run["action"].as_str(), Some("work" | "team")))
        || [
            "named",
            "directWork",
            "remote",
            "demo",
            "transfer",
            "withoutWorkspace",
            "stopping",
            "awaitingReply",
        ]
        .iter()
        .any(|key| run[*key] == true)
        || [
            "target",
            "planId",
            "mcp",
            "automationId",
            "followupId",
            "mailId",
            "mailCall",
            "selectedWorktree",
            "hostRetry",
            "retryScope",
            "directAuthority",
            "quotaRetryOf",
        ]
        .iter()
        .any(|key| !run[*key].is_null())
        || !run["attachments"].as_array().is_some_and(Vec::is_empty)
        || recent(run, count).any(|s| !s["repairHandoff"].is_null())
    {
        return None;
    }
    let steps = run["steps"].as_array()?;
    let pool = run["pool"].as_array()?;
    let previous = &run["lastRepairFeedback"];
    let prior = recent(run, count).next()?;
    let active =
        |agent: &Value| pool.contains(agent) && enabled.iter().any(|a| agent == a.as_str());
    let reviewer = steps.iter().find(|s| s["stepId"] == previous["review"])?;
    if prior["stepId"] != previous["repair"]
        || !active(&prior["agent"])
        || !active(&reviewer["agent"])
        || reviewer["role"] != "review"
        || reviewer["write"] != false
        || reviewer["status"] != "running"
        || report["verdict"] != "FIX"
    {
        return None;
    }
    let failed = |c: &Value| c["status"] == "failed" && c["basis"] == "command";
    let prior_checks = prior["reviewFeedback"]["checks"].as_array()?;
    let ids: Vec<_> = report["checks"]
        .as_array()?
        .iter()
        .filter(|c| failed(c) && prior_checks.iter().any(|p| failed(p) && p["id"] == c["id"]))
        .filter_map(|c| c["id"].as_str())
        .collect();
    if ids.is_empty() {
        return None;
    }
    let to = pool
        .iter()
        .filter_map(Value::as_str)
        .filter(|&agent| {
            enabled.iter().any(|a| a == agent)
                && run["allowances"][agent].as_f64() != Some(0.0)
                && !run["runtimeLimited"].as_array().is_some_and(|a| {
                    run["allowances"][agent].as_f64().is_none() && a.iter().any(|id| id == agent)
                })
                && !recent(run, count).any(|s| s["agent"] == agent)
                && !steps.iter().any(|s| {
                    s["agent"] == agent && (s["role"] == "review" || s["status"] == "running")
                })
        })
        .min_by_key(|&agent| {
            steps
                .iter()
                .any(|s| s["agent"] == agent && s["write"] == true)
        })?;
    Some(
        json!({"reason":"unchanged_failures","from":prior["agent"],"to":to,
        "priorStepId":prior["stepId"],"reviewStepId":reviewer["stepId"],
        "failedCount":failures,"checkIds":ids}),
    )
}

// A baseline is diagnostic only. In particular, "existing" cannot turn a
// failed required check green. Never use evidence text as a case identity.
pub(super) fn classify_failures(before: &Value, after: &Value) -> Value {
    let Some(observed) = snapshot(after) else {
        return Value::Null;
    };
    let prior = snapshot(before).unwrap_or_default();
    let mut result = json!({"existing":0,"new":0,"unknown":0});
    for (scope, current) in observed {
        let same = prior
            .get(scope)
            .filter(|old| old.inventory == current.inventory);
        for case in current.failed {
            let key = match same {
                Some(old) if old.failed.contains(case) => "existing",
                Some(old) if old.skipped_set.is_none() && !old.skipped.contains(case) => "new",
                _ => "unknown",
            };
            result[key] = json!(result[key].as_u64().unwrap_or(0) + 1);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_skips_compare_across_storage_formats() {
        let skipped = ["a", "b", "c", "d", "e"].map(|v| v.repeat(64));
        let prior = json!([{"scope":"1".repeat(64),"inventory":"2".repeat(64),
            "revision":"3".repeat(64),"failed":["4".repeat(64),"5".repeat(64)],"skipped":skipped}]);
        let mut after = prior.clone();
        after[0]["revision"] = json!("6".repeat(64));
        after[0]["skipped"] = json!([]);
        after[0]["skippedSet"] = json!(workflow::ProofView::skipped_set(
            skipped.iter().map(String::as_str)
        ));
        let compare = |new: &Value| recovered(&snapshot(&prior).unwrap(), &snapshot(new).unwrap());
        assert_eq!(compare(&after), Some(Comparison::Unchanged(2)));
        after[0]["failed"] = json!(["4".repeat(64)]);
        assert_eq!(compare(&after), Some(Comparison::Recovered));
        after[0]["skippedSet"] = json!("7".repeat(64));
        assert_eq!(compare(&after), Some(Comparison::Stalled));
    }

    /// The host files its check under another ID after each repair. What failed
    /// before the run measures no repair, so the same defect ends the repairs
    /// as it does beside green tests.
    #[test]
    fn an_old_failure_extends_no_repair_of_the_same_defect() {
        let review = json!({"stepId":"review","role":"review","dependsOn":["repair1"]});
        let writer = json!({"stepId":"repair1","role":"work","write":true,"status":"done"});
        let mut run = json!({"steps":[writer,review]});
        let next = |run: &Value, count, scope: &str, defect: &str| {
            let row = json!({"scope":scope.repeat(64),"revision":"a".repeat(64),
                "inventory":"b".repeat(64),"failed":["c".repeat(64)],"skipped":[],"old":true});
            let mut report = json!({"verdict":"FIX","checks":[],"observedProgress":[row],
                "findings":[{"scope":"review","evidence":defect}]});
            assess(run, 1, count, "repair2", &mut report)
        };
        let Decision::Continue(feedback) = next(&run, 0, "1", "cart.js:1") else {
            panic!("the first repair");
        };
        run["lastRepairFeedback"] = feedback;
        assert!(matches!(next(&run, 1, "2", "cart.js:1"), Decision::Stalled));
        let other = next(&run, 1, "2", "cart.js:9");
        assert!(matches!(other, Decision::Continue(_)));
    }

    #[test]
    fn skipped_groups_cannot_hide_regressions_or_establish_a_baseline_pass() {
        let before = json!([{"scope":"1".repeat(64),"revision":"a".repeat(64),
            "inventory":"2".repeat(64), "failed":["3".repeat(64),"4".repeat(64)],
            "skipped":[], "skippedSet":"5".repeat(64)}]);
        let old = snapshot(&before).unwrap();
        let mut after = before.clone();
        after[0]["revision"] = json!("b".repeat(64));
        after[0]["failed"] = json!(["3".repeat(64)]);
        assert_eq!(
            recovered(&old, &snapshot(&after).unwrap()),
            Some(Comparison::Recovered)
        );
        after[0]["skippedSet"] = json!("6".repeat(64));
        assert_eq!(
            recovered(&old, &snapshot(&after).unwrap()),
            Some(Comparison::Stalled)
        );
        after[0]["failed"] = json!(["3".repeat(64), "7".repeat(64)]);
        assert_eq!(
            classify_failures(&before, &after),
            json!({"existing":1,"new":0,"unknown":1})
        );
        after[0]["skipped"] = json!(["8".repeat(64)]);
        assert!(snapshot(&after).is_none());
        after[0]["skipped"] = json!([]);
        after[0]["skippedSet"] = json!("invalid");
        assert!(snapshot(&after).is_none());
    }

    #[tokio::test]
    async fn retained_repairs_require_a_fresh_recovery_and_a_remaining_measured_failure() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let revision = crate::undo::verification_stamp(&root).await.unwrap();
        let original = json!({"verdict":"FIX","checks":[
            {"id":"a","basis":"command","status":"failed","evidence":"first failure"}],
            "pendingVerification":[{"check":"a","command":"npm test","revision":"c".repeat(64),
                "names":format!("{:x}",Sha256::digest(json!(["tap",["one"]]).to_string()))}]});
        let run = json!({"id":"current","classic":true,"retry":true,"repaired":true,"repairCount":3,
            "automatic":true,"requiresEdit":true,"write":true,"status":"running",
            "lastRepairFeedback":fingerprint(&original),"steps":[
                {"stepId":"a","agent":"codex","write":true,"role":"work","status":"done"},
                {"stepId":"repair1","write":true,"role":"work","status":"done"},
                {"stepId":"repair2","write":true,"role":"work","status":"done"},
                {"stepId":"repair3","agent":"codex","write":true,"role":"work","status":"done",
                    "reviewFeedback":original,"dependsOn":["a","repair2"]},
                {"stepId":"verify","role":"review","write":false,"status":"running",
                    "pendingVerification":original["pendingVerification"],"dependsOn":["a","repair3"],
                    // It was asked for the ID of its second result and has none.
                    "reportQuestion":{"runId":"current","answered":true}}]});
        let stamp = workflow::Stamp::exact(revision.clone());
        let proofs = workflow::ReviewProofs::new(&run, &run["steps"][4]);
        let mut pass = json!({"command":"npm test","ok":true,"exitCode":0,"truncated":false});
        let mut fail =
            json!({"command":"npm run test:all","ok":false,"exitCode":1,"truncated":false});
        let target = |id: &str, cmd: &str| {
            proofs
                .target(&json!({"command":cmd,"checkId":id}), &root)
                .unwrap()
                .unwrap()
        };
        proofs
            .record(
                target("a", "npm test"),
                Some(stamp.clone()),
                Some(stamp.clone()),
                &mut pass,
                json!({"format":"tap","passed":["one"],"failed":[],"skipped":[]}),
            )
            .unwrap();
        // The same prior recovery must survive an unrelated missing proof.
        // The correction can execute only the second command.
        let first = json!({"message":"review","verdict":"PASS","checks":[
            {"id":"a","status":"passed","basis":"command","evidence":"verified","verificationId":pass["verification"]["id"]},
            {"id":"repair3","status":"passed","basis":"command","evidence":"missing proof"}]}).to_string();
        let initial = proofs.finish_review(&root, &first, &[]).await.unwrap();
        let mut decision = workflow::verified_outcome(&first, &run, 4, &initial);
        bind_recovery(&run, 4, &mut decision, &initial);
        let mut correcting = run.clone();
        assert!(review::advance_live(&mut correcting, 4, decision, &["codex".into()]).unwrap());
        correcting["steps"][4]["status"] = json!("running");
        let second = workflow::ReviewProofs::new(&correcting, &correcting["steps"][4]);
        assert_eq!(second.ids, ["repair3"]);
        second
            .record(
                second
                    .target(
                        &json!({"command":"npm run test:all","checkId":"repair3"}),
                        &root,
                    )
                    .unwrap()
                    .unwrap(),
                Some(stamp.clone()),
                Some(stamp.clone()),
                &mut fail.clone(),
                json!({"format":"tap","passed":["two"],"failed":["three"],"skipped":[]}),
            )
            .unwrap();
        let fixed = json!({"message":"review","verdict":"FIX","checks":[
            {"id":"a","status":"passed","basis":"command","evidence":"verified"},
            {"id":"repair3","status":"failed","basis":"command","evidence":"three failed"}]})
        .to_string();
        let fresh = second.finish_review(&root, &fixed, &[]).await.unwrap();
        let mut changed = correcting.clone();
        changed["steps"][4]["reviewCorrection"]["revision"] = json!("e".repeat(64));
        assert!(matches!(
            workflow::verified_outcome(&fixed, &changed, 4, &fresh),
            workflow::ReviewOutcome::Blocked
        ));
        let mut decision = workflow::verified_outcome(&fixed, &correcting, 4, &fresh);
        bind_recovery(&correcting, 4, &mut decision, &fresh);
        let workflow::ReviewOutcome::Fix(ref corrected) = decision else {
            panic!("expected a fresh failure with the other scope preserved")
        };
        let scopes = snapshot(&corrected["observedProgress"]).unwrap();
        assert_eq!(scopes.len(), 2);
        assert_eq!(scopes.values().filter(|row| row.resolved()).count(), 1);
        assert!(review::advance_live(&mut correcting, 4, decision, &["codex".into()]).unwrap());
        assert_eq!(correcting["repairCount"], 4);

        proofs
            .record(
                target("repair3", "npm run test:all"),
                Some(stamp.clone()),
                Some(stamp.clone()),
                &mut fail,
                json!({"format":"tap","passed":["two"],"failed":["three"],"skipped":[]}),
            )
            .unwrap();
        let text = json!({"message":"review","verdict":"FIX","checks":[
            {"id":"a","status":"passed","basis":"command","evidence":"verified","verificationId":pass["verification"]["id"]},
            {"id":"repair3","status":"failed","basis":"command","evidence":"three failed"}]}).to_string();
        let view = proofs.finish_review(&root, &text, &[]).await.unwrap();
        let workflow::ReviewOutcome::Fix(report) =
            workflow::verified_outcome(&text, &run, 4, &view)
        else {
            panic!("expected fresh failure")
        };
        assert!(bootstrap(&run, 4, &report, &view));
        for (key, value) in [
            ("/retry", json!(false)),
            ("/repairCount", json!(4)),
            ("/lastRepairFeedback", json!("other")),
            ("/steps/3/status", json!("waiting")),
            ("/steps/4/dependsOn", json!(["a"])),
            (
                "/steps/3/reviewFeedback/pendingVerification/0/names",
                json!("total:1"),
            ),
            (
                "/steps/3/reviewFeedback/pendingVerification/0/names",
                json!("f".repeat(64)),
            ),
            (
                "/steps/3/reviewFeedback/pendingVerification/0/revision",
                json!(revision),
            ),
            (
                "/steps/3/reviewFeedback/pendingVerification/0/command",
                json!("npm run lint"),
            ),
        ] {
            let mut invalid = run.clone();
            *invalid.pointer_mut(key).unwrap() = value;
            assert!(!bootstrap(&invalid, 4, &report, &view), "{key}");
        }
        let mut unmeasured = report.clone();
        unmeasured["observedProgress"] = json!([]);
        assert!(!bootstrap(&run, 4, &unmeasured, &view));
        let mut resumed = run.clone();
        assert_eq!(
            repair(&mut resumed, 4, report.clone(), &["codex".into()]).unwrap(),
            Some("progress")
        );
        let mut live = workflow::ReviewOutcome::Fix(report.clone());
        bind_recovery(&resumed, 4, &mut live, &view);
        assert!(review::advance_live(&mut resumed, 4, live, &["codex".into()]).unwrap());
        assert_eq!(resumed["repairCount"], 4);
        assert_eq!(resumed["lastRepairFeedback"]["repair"], "repair4");
        assert!(
            resumed["steps"][4]["reviewFeedback"]
                .get("recoveredPriorSuite")
                .is_none()
        );
        assert_eq!(
            resumed["steps"][5]["pendingVerification"][0]["check"],
            "repair3"
        );
    }
    #[test]
    fn completed_commands_can_drop_out_but_missing_failures_do_not_count_as_progress() {
        let row = |name: &str, rev: &str, failures: &[&str]| {
            json!({
            "scope":name.repeat(64), "revision":rev.repeat(64),"inventory":"e".repeat(64),
            "failed":failures.iter().map(|s|s.repeat(64)).collect::<Vec<_>>(),"skipped":[]})
        };
        let passed = row("a", "1", &[]);
        let failed = row("b", "1", &["c", "d"]);
        let partial = row("b", "2", &["d"]);
        let before = json!([passed, failed]);
        let check =
            |after: &Value| recovered(&snapshot(&before).unwrap(), &snapshot(after).unwrap());
        assert_eq!(check(&json!([partial])), Some(Comparison::Recovered));
        assert_eq!(check(&json!([passed])), None);
        assert_eq!(check(&json!([partial, row("c", "2", &["c"])])), None);
    }
}

#[cfg(test)]
mod baseline_tests {
    use super::*;
    #[test]
    fn only_identical_tests_with_comparable_observations_can_be_classified() {
        let sample = |rev: &str, inventory: &str, failed: Vec<String>, skip: Vec<String>| {
            json!([{
                "scope":"a".repeat(64),"revision":rev.repeat(64),"inventory":inventory.repeat(64),
                "failed":failed,"skipped":skip
            }])
        };
        let old = sample("1", "2", vec!["3".repeat(64)], vec!["4".repeat(64)]);
        let mut now = sample(
            "2",
            "2",
            vec!["3".repeat(64), "4".repeat(64), "5".repeat(64)],
            vec![],
        );
        assert_eq!(
            classify_failures(&old, &now),
            json!({"existing":1,"new":1,"unknown":1})
        );
        assert_eq!(classify_failures(&Value::Null, &now)["unknown"], 3);
        now[0]["inventory"] = json!("6".repeat(64));
        assert_eq!(classify_failures(&old, &now)["unknown"], 3);
    }
}
