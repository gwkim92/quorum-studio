//! A host observation can justify another bounded repair, never a PASS.
//! Retain only the last comparison, separate from the writer's feedback.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const INSPECTION_LIMIT: u64 = 3;

pub(super) enum Decision {
    Continue(Value),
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

// The inventory commits to every observed case. With the exact same set,
// a failure that is neither failing nor skipped must now have passed.
fn recovered(before: &Snapshot<'_>, after: &Snapshot<'_>) -> Option<bool> {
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
        regressed |= !new.skipped.is_subset(&old.skipped);
        if new.failed.len() < old.failed.len() {
            regressed |= old.revision == new.revision;
            progress = true;
        }
    }
    Some(progress && !regressed)
}

fn compare(run: &Value, review: &Value, count: u64, after: Option<&Snapshot<'_>>) -> Option<bool> {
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
    if count > 0 {
        match compare(run, review, count, after.as_ref()) {
            Some(false) => return Stalled,
            None if count >= INSPECTION_LIMIT => return Inconclusive,
            _ => {}
        }
    }
    if after.is_some_and(|rows| rows.values().any(|row| !row.failed.is_empty())) {
        Continue(
            json!({"count":count+1,"review":review["stepId"],"repair":next,"observations":observed}),
        )
    } else {
        let hash = fingerprint(report);
        if count > 0 && run["lastRepairFeedback"] == hash {
            return Stalled;
        }
        Continue(json!(hash))
    }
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
        assert_eq!(check(&json!([partial])), Some(true));
        assert_eq!(check(&json!([passed])), None);
        assert_ne!(check(&json!([partial, row("c", "2", &["c"])])), Some(true));
    }
}
