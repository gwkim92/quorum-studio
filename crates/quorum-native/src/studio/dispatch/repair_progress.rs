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
}

impl Sample<'_> {
    fn resolved(&self) -> bool {
        self.failed.is_empty() && self.skipped.is_empty()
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
        };
        if !item.failed.is_disjoint(&item.skipped)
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
        unchanged &= new.failed == old.failed && new.skipped == old.skipped;
        failures += new.failed.len();
        regressed |= !new.skipped.is_subset(&old.skipped);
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
    let observed = report
        .as_object_mut()
        .and_then(|fields| fields.shift_remove("observedProgress"))
        .unwrap_or_default();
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
            None if count >= INSPECTION_LIMIT => return Inconclusive,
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
    recent(run, count)
        .find(|s| s["repairHandoff"]["reviewStepId"] == run["lastRepairFeedback"]["review"])
        .map(|s| &s["repairHandoff"]["to"])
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
                Some(old) if !old.skipped.contains(case) => "new",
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
