//! An authorized repair may add regression tests. Never transfer a pass
//! between revisions. An older fingerprint is only an obligation to rerun.
use super::*;

impl Coverage {
    pub(in super::super) fn for_review(run: &Value, step: &Value, pending: &[Suite]) -> Self {
        let mut coverage = Self::default();
        if run["repaired"] != true || pending.is_empty() {
            return coverage;
        }
        // Carried rows have lost their revision by design. Walk the
        // completed repair chain to find their original typed observations.
        // Never import an old receipt or infer a dependency from an ID prefix.
        let mut visit = rows(&step["dependsOn"]).to_vec();
        let mut seen = HashSet::new();
        while let Some(id) = visit.pop() {
            let Some(key) = id.as_str() else { continue };
            if !seen.insert(key.to_owned()) {
                continue;
            }
            let mut candidates = rows(&run["steps"]).iter().filter(|s| s["stepId"] == id);
            let Some(work) = candidates.next() else {
                continue;
            };
            if candidates.next().is_some()
                || work["role"] != "work"
                || work["status"] != "done"
                || work["write"] != true
            {
                continue;
            }
            let Some(prior) = Suite::pending(&work["reviewFeedback"]["pendingVerification"], true)
            else {
                continue;
            };
            for old in prior {
                if !old.revision.is_empty()
                    && pending
                        .iter()
                        .any(|p| p.same_command(&old) && p.names == old.names)
                    && !coverage.repaired.contains(&old)
                {
                    coverage.repaired.push(old);
                }
            }
            visit.extend_from_slice(rows(&work["dependsOn"]));
        }
        coverage
    }

    pub(in super::super) fn after_repair(&self, suite: &Suite) -> bool {
        self.repaired
            .iter()
            .any(|p| p.same_command(suite) && p.names == suite.names)
    }

    fn changed<'a>(&'a self, sample: &'a Sample) -> impl Iterator<Item = &'a Suite> {
        self.repaired.iter().filter(move |old| {
            old.same_command(&sample.suite)
                && !old.revision.is_empty()
                && !sample.suite.revision.is_empty()
                && old.revision != sample.suite.revision
        })
    }

    // Legacy reviews kept a single hash over the sorted TAP names. Require
    // the exact old digest on a subset of this freshly observed run. Bound
    // the work spent reconstructing a legacy proof and fail closed on doubt.
    pub(super) fn bind_prior_sets(&self, sample: &mut Sample, report: &Value) {
        if report["format"] != "tap" {
            return;
        }
        let expected: HashSet<_> = self
            .changed(sample)
            .map(|p| p.names.as_str())
            .filter(|s| {
                s.len() == 64 && *s != sample.labels && s.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .collect();
        if expected.is_empty() {
            return;
        }
        let mut names: Vec<_> = rows(&report["passed"])
            .iter()
            .chain(rows(&report["skipped"]))
            .filter_map(Value::as_str)
            .collect();
        names.sort_unstable();
        let mut budget = 8usize * 1024 * 1024;
        let cost = json!(["tap", names]).to_string().len();
        let mut found = Vec::new();
        let n = names.len();
        for size in 1..n {
            let mut omit: Vec<_> = (0..size).collect();
            loop {
                if budget < cost {
                    break;
                }
                budget -= cost;
                let mut excluded = omit.iter().copied().peekable();
                let subset: Vec<_> = names
                    .iter()
                    .enumerate()
                    .filter_map(|(i, name)| excluded.next_if_eq(&i).is_none().then_some(name))
                    .collect();
                let hash = format!("{:x}", Sha256::digest(json!(["tap", subset]).to_string()));
                if expected.contains(hash.as_str()) && !found.contains(&hash) {
                    found.push(hash);
                }
                if found.len() == expected.len() {
                    break;
                }
                let Some(at) = (0..size).rfind(|&i| omit[i] < n - size + i) else {
                    break;
                };
                let first = omit[at] + 1;
                for (i, value) in omit[at..].iter_mut().enumerate() {
                    *value = first + i;
                }
            }
            if budget < cost || found.len() == expected.len() {
                break;
            }
        }
        sample.prior_sets = found;
    }

    // Historical totals have no identities. For a changed suite require
    // the whole observed size profile, translated by the same positive
    // number of additions. Every new size must be represented by a distinct
    // environment on this checkout, with all skips independently resolved.
    pub(super) fn expanded_total(&self, pending: &Suite, sample: &Sample) -> bool {
        if !pending.revision.is_empty() || !pending.same_command(&sample.suite) {
            return false;
        }
        let count = |p: &Suite| p.names.strip_prefix("total:")?.parse::<usize>().ok();
        let Some(old) = count(pending) else {
            return false;
        };
        let Some(delta) = (sample.passed.len() + sample.skipped.len()).checked_sub(old) else {
            return false;
        };
        if delta == 0 || old == 0 {
            return false;
        }
        let Some(prior) = self.changed(sample).find(|p| p.names == pending.names) else {
            return false;
        };
        self.changed(sample)
            .filter(|p| p.revision == prior.revision)
            .filter_map(count)
            .all(|size| {
                self.samples.iter().any(|run| {
                    run.same_target(sample)
                        && run.suite.same_command(&sample.suite)
                        && Some(run.passed.len() + run.skipped.len()) == size.checked_add(delta)
                        && run.skipped.iter().all(|id| {
                            self.samples.iter().any(|other| {
                                other.same_target(run)
                                    && other.id != run.id
                                    && other.passed.contains(id)
                            })
                        })
                })
            })
    }
}
