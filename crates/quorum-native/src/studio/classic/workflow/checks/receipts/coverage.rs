//! Per-invocation evidence from the host Node reporter. A partial suite is a
//! list of obligations, not a pass. Combine only successful executions from
//! the same check, canonical checkout and revision. No raw test names, proof
//! IDs, environment values or case sets survive across reviewer invocations.
mod repair;
use super::*;
use std::collections::HashSet;

// A weaker legacy observation can be upgraded to case evidence. Once
// location identities are known, names alone can no longer replace them.
pub(super) fn fingerprint(report: &Value) -> Option<String> {
    let cases = report.get("cases")?;
    let mut ids = Vec::new();
    for field in ["passed", "skipped", "failed"] {
        let values = cases[field].as_array()?;
        if values.len() != rows(&report[field]).len() {
            return None;
        }
        for value in values {
            ids.push(
                value
                    .as_str()
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))?,
            );
        }
    }
    if !(1..=4096).contains(&ids.len()) {
        return None;
    }
    ids.sort_unstable();
    Some(format!("cases:{:x}", Sha256::digest(ids.concat())))
}

#[derive(Clone)]
struct Sample {
    id: String,
    labels: String,
    prior_sets: Vec<String>,
    suite: Suite,
    environment: String,
    passed: Vec<String>,
    skipped: Vec<String>,
}

impl Sample {
    fn capture(id: &str, suite: &Suite, report: &Value, labels: &str) -> Option<Self> {
        if !matches!(report["format"].as_str(), Some("tap" | "node-events")) {
            return None;
        }
        let digest = |v: &Value| {
            v.as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned)
        };
        let cases = |key: &str| {
            let ids = report["cases"][key].as_array()?;
            if ids.len() != rows(&report[key]).len() {
                return None;
            }
            ids.iter().map(digest).collect::<Option<Vec<_>>>()
        };
        let mut passed = cases("passed")?;
        let skipped = cases("skipped")?;
        if !cases("failed")?.is_empty() || !(1..=4096).contains(&(passed.len() + skipped.len())) {
            return None;
        }
        // Retain duplicate IDs for the original suite size. Removing failed
        // cases with retain() below preserves the order used by covers().
        passed.sort_unstable();
        let environment = match report.get("environment") {
            None => String::new(),
            Some(value) => digest(value)?,
        };
        Some(Self {
            id: id.to_owned(),
            labels: labels.to_owned(),
            prior_sets: Vec::new(),
            suite: suite.clone(),
            environment,
            passed,
            skipped,
        })
    }

    fn matches(&self, pending: &Suite) -> bool {
        pending.same_command(&self.suite)
            && (pending.revision.is_empty() || pending.revision == self.suite.revision)
            && (pending.names.is_empty()
                || pending.names == self.suite.names
                || pending.names == self.labels
                || pending.revision.is_empty() && self.prior_sets.contains(&pending.names)
                || pending.names == format!("total:{}", self.passed.len() + self.skipped.len()))
    }

    fn same_target(&self, other: &Self) -> bool {
        self.suite.check == other.suite.check
            && self.suite.cwd == other.suite.cwd
            && self.suite.revision == other.suite.revision
    }

    fn covers(&self, sample: &Self, case: &str) -> bool {
        self.same_target(sample)
            && self
                .passed
                .binary_search_by(|id| id.as_str().cmp(case))
                .is_ok()
    }
}

#[derive(Default, Clone)]
pub(super) struct Coverage {
    samples: Vec<Arc<Sample>>,
    repaired: Vec<Suite>,
}

impl Coverage {
    pub(super) fn needs_supplement(&self, check: &str, cwd: &str) -> bool {
        self.samples.iter().any(|s| {
            s.suite.check == check
                && s.suite.cwd == cwd
                && s.skipped
                    .iter()
                    .any(|case| !self.samples.iter().any(|other| other.covers(s, case)))
        })
    }

    // A more recent failure supersedes the same case even if an earlier
    // green run used a different command. Keep the original cardinality and
    // require a new pass before the old sample can contribute again.
    pub(super) fn invalidate_failures(&mut self, suite: &Suite, report: &Value) {
        let failed: HashSet<_> = rows(&report["cases"]["failed"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let identified = !failed.is_empty() && fingerprint(report).is_some();
        self.samples.retain_mut(|sample| {
            if sample.suite.check != suite.check || sample.suite.cwd != suite.cwd {
                return true;
            }
            if !identified {
                return false;
            }
            let sample = Arc::make_mut(sample);
            sample.passed.retain(|id| {
                if failed.contains(id.as_str()) {
                    sample.skipped.push(id.clone());
                    false
                } else {
                    true
                }
            });
            true
        });
    }

    pub(super) fn observe(
        &mut self,
        id: &str,
        suite: &Suite,
        report: &Value,
        labels: &str,
        success: bool,
    ) -> bool {
        let sample = success
            .then(|| Sample::capture(id, suite, report, labels))
            .flatten();
        // A failing, stale or unidentifiable rerun cannot leave earlier
        // evidence for this command available for use in a different suite.
        self.samples.retain(|old| {
            !old.suite.same_command(suite)
                || sample
                    .as_ref()
                    .is_some_and(|new| new.same_target(old) && old.environment != new.environment)
        });
        let Some(mut new) = sample else { return false };
        if self.samples.len() >= 64
            || self
                .samples
                .iter()
                .map(|s| s.passed.len() + s.skipped.len())
                .sum::<usize>()
                + new.passed.len()
                + new.skipped.len()
                > 65536
        {
            return false;
        }
        self.bind_prior_sets(&mut new, report);
        self.samples.push(Arc::new(new));
        true
    }

    // A zero-exit skip may be covered independently. An observed failure,
    // timeout, truncated report or unknown case never contributes evidence.
    pub(super) fn reconcile(&self, pending: &mut Vec<Suite>, receipts: &mut Vec<Receipt>) {
        for (index, sample) in self.samples.iter().enumerate() {
            let matches = |p: &Suite| sample.matches(p) || self.expanded_total(p, sample);
            if !pending.iter().any(matches) {
                continue;
            }
            // Every skip needs a pass from another sample. Attribute the
            // receipt to the newest contributing execution, including this one.
            let last = sample.skipped.iter().try_fold(index, |latest, case| {
                self.samples
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(i, other)| *i != index && other.covers(sample, case))
                    .map(|(i, _)| latest.max(i))
            });
            let Some(last) = last else {
                continue;
            };
            pending.retain(|p| !matches(p));
            let latest = &self.samples[last];
            if let Some(r) = receipts.iter_mut().find(|r| r.id == latest.id) {
                r.discharged = true;
                r.recovered = true;
            } else {
                receipts.push(Receipt {
                    id: latest.id.clone(),
                    suite: latest.suite.clone(),
                    labels: None,
                    discharged: true,
                    completed: None,
                    recovered: true,
                });
            }
        }
    }
}
