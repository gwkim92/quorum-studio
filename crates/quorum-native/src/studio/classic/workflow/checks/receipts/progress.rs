//! Host observations for comparing reviews. They never grant a receipt.
//! Hash the entire inventory so dropping or replacing a passing case also
//! invalidates a comparison. Keep failures exact and large skip sets comparable
//! only for equality, without treating any skipped case as a pass.
use super::*;
use std::collections::BTreeSet;

const MAX_SCOPES: usize = 64;
const MAX_FAILURES: usize = 256;
// A separate budget keeps the representation stable when other scopes change.
const MAX_INLINE_SKIPS: usize = 256 / MAX_SCOPES;

// An initial review and a correction may each fit separately. Never
// publish a partial or over-budget union as a comparable observation.
fn bounded_observations<'a>(items: impl Iterator<Item = &'a Value>) -> Value {
    let mut out = Vec::new();
    let mut failures = 0;
    for row in items {
        failures += rows(&row["failed"]).len();
        if out.len() == MAX_SCOPES || failures > MAX_FAILURES {
            return json!([]);
        }
        out.push(row.clone());
    }
    Value::Array(out)
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s))
}

impl ProofView {
    // Also used to compare older, uncompressed host observations. Callers
    // provide unique, sorted, fixed-width case digests.
    pub(crate) fn skipped_set<'a>(ids: impl Iterator<Item = &'a str>) -> String {
        let mut set = Sha256::new();
        set.update(b"quorum:skipped:v1\0");
        for id in ids {
            set.update(id);
        }
        format!("{:x}", set.finalize())
    }
}

#[derive(Clone)]
struct Observation {
    suite: Suite,
    environment: Option<String>,
    located: bool,
    scope: String,
    inventory: String,
    failed: Vec<String>,
    skipped: Vec<String>,
    skipped_set: Option<String>,
}

impl Observation {
    fn capture(suite: &Suite, report: &Value, success: bool) -> Option<Self> {
        let format = report["format"].as_str()?;
        let located = report.get("cases").is_some();
        match (format, located) {
            ("tap", _) | ("node-events", true) | ("libtest" | "go", false) => {}
            _ => return None,
        }
        if !digest(&suite.revision) || suite.check.is_empty() || suite.command.is_empty() {
            return None;
        }
        let environment = match report.get("environment") {
            None => None,
            Some(value) => Some(value.as_str().filter(|s| digest(s))?.to_owned()),
        };
        let mut inventory = BTreeSet::new();
        let mut collect = |key: &str| -> Option<Vec<String>> {
            let names = report[key].as_array()?;
            if names.len() > 4096 - inventory.len() {
                return None;
            }
            let ids = if located {
                let cases = report["cases"][key].as_array()?;
                if cases.len() != names.len() {
                    return None;
                }
                cases
            } else {
                names
            };
            let mut output = Vec::new();
            for (name, id) in names.iter().zip(ids) {
                let label = name.as_str()?;
                let value = id.as_str()?;
                if located && !digest(value)
                    || label.len() > 1024
                    || label.is_empty()
                    || label.trim() != label
                    || label.chars().any(char::is_control)
                {
                    return None;
                }
                let id = hash(value);
                if !inventory.insert(id.clone()) {
                    return None;
                }
                if key != "passed" {
                    output.push(id);
                }
            }
            output.sort_unstable();
            Some(output)
        };
        collect("passed")?;
        let failed = collect("failed")?;
        let skipped = collect("skipped")?;
        if inventory.is_empty() || success != failed.is_empty() {
            return None;
        }
        let (skipped, skipped_set) = if skipped.len() > MAX_INLINE_SKIPS {
            let set = ProofView::skipped_set(skipped.iter().map(String::as_str));
            (Vec::new(), Some(set))
        } else {
            (skipped, None)
        };
        // The room keeps a digest of this, so no value of the command goes in.
        let scope = json!([
            suite.check,
            suite.cwd,
            suite.name(),
            environment,
            format,
            located
        ]);
        Some(Self {
            suite: suite.clone(),
            environment,
            located,
            scope: hash(&scope.to_string()),
            inventory: hash(&inventory.into_iter().collect::<String>()),
            failed,
            skipped,
            skipped_set,
        })
    }

    fn complete(&self) -> bool {
        self.failed.is_empty() && self.skipped.is_empty() && self.skipped_set.is_none()
    }

    fn row(&self) -> Value {
        let mut row = json!({
            "scope":self.scope, "revision":self.suite.revision, "inventory":self.inventory,
            "failed":self.failed, "skipped":self.skipped
        });
        if let Some(digest) = &self.skipped_set {
            row["skippedSet"] = json!(digest);
        }
        row
    }
}

#[derive(Clone, Default)]
pub(super) struct Progress {
    latest: Vec<Observation>,
    overflow: bool,
}

impl Progress {
    pub(super) fn has_complete(&self, suite: &Suite) -> bool {
        self.latest
            .iter()
            .any(|s| s.suite == *suite && s.complete())
    }

    pub(super) fn observe(&mut self, suite: &Suite, report: &Value, executed: bool, success: bool) {
        if self.overflow {
            return;
        }
        let next = executed
            .then(|| Observation::capture(suite, report, success))
            .flatten();
        // A failed launch or unusable report can lack even the environment.
        // Do not keep earlier evidence for this command in that case.
        self.latest.retain(|old| {
            !old.suite.same_command(suite)
                || next.as_ref().is_some_and(|new| {
                    old.suite.revision == suite.revision && old.environment != new.environment
                })
        });
        let Some(next) = next else { return };
        if self.latest.len() >= MAX_SCOPES
            || self.latest.iter().map(|s| s.failed.len()).sum::<usize>() + next.failed.len()
                > MAX_FAILURES
        {
            self.overflow = true;
            self.latest.clear();
            return;
        }
        self.latest.push(next);
        self.latest.sort_unstable_by(|a, b| a.scope.cmp(&b.scope));
    }

    pub(super) fn requests(&self, view: &ProofView, prior: &Value) -> Vec<(String, String, bool)> {
        if !view.active || view.invalid || self.overflow {
            return Vec::new();
        }
        self.latest
            .iter()
            .filter(|s| {
                view.current(&s.suite)
                    && !s.failed.is_empty()
                    && s.suite.cwd.is_empty()
                    && s.environment.is_none()
                    && crate::terminal::review_test(&s.suite.command)
                    && !rows(prior).iter().any(|p| p["scope"] == s.scope)
            })
            .take(2)
            .map(|s| (s.scope.clone(), s.suite.command.clone(), s.located))
            .collect()
    }

    pub(super) fn baseline(&self, key: &str, report: &Value, base: &str) -> Option<Value> {
        let now = self.latest.iter().find(|s| s.scope == key)?;
        let mut suite = now.suite.clone();
        suite.revision = hash(base);
        let sample = Observation::capture(&suite, report, report["failed"].as_array()?.is_empty())?;
        if sample.scope != key || sample.failed.len() > MAX_FAILURES {
            return None;
        }
        Some(sample.row())
    }

    pub(super) fn snapshot(&self, view: &ProofView) -> Value {
        self.excluding(view, &[])
    }

    pub(super) fn indexed(&self, view: &ProofView) -> Value {
        if !view.active || view.invalid || self.overflow {
            return json!([]);
        }
        let current = self.latest.iter().filter(|s| view.current(&s.suite));
        current
            .filter_map(|s| {
                let mut row = s.row();
                let last = view.executions.get(&view.slot(&s.suite))?;
                row["revision"] = json!(last.after.as_ref()?.all);
                Some(row)
            })
            .collect()
    }

    pub(super) fn excluding(&self, view: &ProofView, excluded: &[Value]) -> Value {
        if !view.active || view.invalid || self.overflow {
            return json!([]);
        }
        Value::Array(
            self.latest
                .iter()
                .filter(|s| {
                    view.current(&s.suite) && !excluded.iter().any(|id| id == &s.suite.check)
                })
                .map(|s| {
                    let mut row = s.row();
                    // It says nothing about a repair of this run.
                    let last = view.executions.get(&view.slot(&s.suite));
                    if last.is_some_and(|last| last.tally.compared.outcome == Outcome::Old) {
                        row["old"] = json!(true);
                    }
                    row
                })
                .collect(),
        )
    }

    // Called only after validating the correction's run and source stamps.
    // The prior rows cover other checks, never a command being retried.
    pub(super) fn corrected(&self, view: &ProofView, prior: &Value) -> Value {
        let current = self.snapshot(view);
        if self.overflow || !view.active || view.invalid || rows(prior).is_empty() {
            return current;
        }
        let mut by_scope = BTreeMap::new();
        for item in rows(prior).iter().chain(rows(&current)) {
            let Some(key) = item["scope"].as_str() else {
                return json!([]);
            };
            by_scope.insert(key, item);
        }
        bounded_observations(by_scope.into_values())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suite() -> Suite {
        Suite {
            check: "private-check".into(),
            cwd: String::new(),
            command: "npm test".into(),
            call: None,
            revision: "a".repeat(64),
            names: String::new(),
        }
    }

    fn view() -> ProofView {
        let mut view = ProofView {
            active: true,
            ..Default::default()
        };
        view.primary.revision = Some(suite().revision);
        view
    }

    fn report() -> Value {
        json!({"format":"tap","passed":["private label"],"failed":["b","c"],"skipped":["d"],
               "cases":{"passed":["1".repeat(64)],"failed":["2".repeat(64),"3".repeat(64)],
                        "skipped":["4".repeat(64)]}})
    }

    fn skipped_report(count: usize) -> Value {
        let skipped = (0..count).map(|n| format!("skip{n}")).collect::<Vec<_>>();
        json!({"format":"libtest","passed":["ok"],"failed":[],"skipped":skipped})
    }

    /// The room keeps this name, and a short password could be guessed from it.
    #[test]
    fn the_name_of_a_scope_tells_no_value_of_its_command() {
        let scope = |command: &str| {
            let mut suite = suite();
            suite.command = command.into();
            suite.call = sealed(command);
            let mut progress = Progress::default();
            progress.observe(&suite, &report(), true, false);
            progress.snapshot(&view())[0]["scope"].clone()
        };
        let plain = |command: &str| {
            json!(hash(
                &json!(["private-check", "", command, null, "tap", true]).to_string()
            ))
        };
        assert_eq!(scope("npm test"), plain("npm test"));
        let secret = "npm test -- --password=hunter2";
        assert_ne!(scope(secret), plain(secret));
        assert_eq!(scope(secret), scope(secret));
        assert_ne!(scope(secret), scope("npm test -- --password=hunter3"));
    }

    #[test]
    fn large_skip_sets_preserve_failures_across_environments_and_baselines() {
        let mut progress = Progress::default();
        let mut run = skipped_report(155);
        run["failed"] = json!(["failure"]);
        for env in ["a", "b"] {
            run["environment"] = json!(env.repeat(64));
            progress.observe(&suite(), &run, true, false);
            run["skipped"].as_array_mut().unwrap().reverse();
        }
        let snapshot = progress.snapshot(&view());
        assert_eq!(rows(&snapshot).len(), 2);
        assert_ne!(snapshot[0]["scope"], snapshot[1]["scope"]);
        assert_eq!(snapshot[0]["skippedSet"], snapshot[1]["skippedSet"]);
        for row in rows(&snapshot) {
            assert_eq!(row["failed"], json!([hash("failure")]));
            assert_eq!(row["skipped"], json!([]));
            assert!(digest(row["skippedSet"].as_str().unwrap()));
        }

        let mut single = Progress::default();
        run.as_object_mut().unwrap().shift_remove("environment");
        single.observe(&suite(), &run, true, false);
        let mut expected = single.snapshot(&view())[0].clone();
        expected["revision"] = json!(hash("base"));
        let key = expected["scope"].as_str().unwrap();
        assert_eq!(single.baseline(key, &run, "base").unwrap(), expected);
    }

    #[test]
    fn correction_respects_the_combined_budget_and_replaces_only_selected_observations() {
        let mut current = Progress::default();
        let mut second = suite();
        second.check = "second".into();
        let mut old = Progress::default();
        old.observe(&suite(), &report(), true, false);
        old.observe(&second, &report(), true, false);
        let prior = old.excluding(&view(), &[json!("second")]);
        assert_eq!(rows(&prior).len(), 1);
        let mut changed = skipped_report(155);
        current.observe(&second, &changed, true, true);
        let combined = current.corrected(&view(), &prior);
        assert_eq!(rows(&combined).len(), 2);
        assert!(rows(&combined).contains(&prior[0]));
        assert!(rows(&combined).contains(&current.snapshot(&view())[0]));

        changed["failed"] = json!(
            (0..MAX_FAILURES)
                .map(|n| format!("f{n}"))
                .collect::<Vec<_>>()
        );
        current.observe(&second, &changed, true, false);
        assert_eq!(rows(&current.snapshot(&view())).len(), 1);
        assert_eq!(current.corrected(&view(), &prior), json!([]));
        let scopes = (0..MAX_SCOPES)
            .map(|n| json!({"scope":hash(&n.to_string()),"failed":[]}))
            .collect();
        assert_eq!(current.corrected(&view(), &Value::Array(scopes)), json!([]));
    }

    #[test]
    fn compaction_preserves_skip_identity_and_never_makes_a_run_complete() {
        let mut progress = Progress::default();
        let mut run = skipped_report(MAX_INLINE_SKIPS);
        progress.observe(&suite(), &run, true, true);
        let small = progress.snapshot(&view());
        assert_eq!(rows(&small[0]["skipped"]).len(), MAX_INLINE_SKIPS);
        assert!(small[0].get("skippedSet").is_none());

        run["skipped"].as_array_mut().unwrap().push(json!("extra"));
        progress.observe(&suite(), &run, true, true);
        assert!(!progress.has_complete(&suite()));
        let first = progress.snapshot(&view());
        run["passed"][0] = json!("extra");
        run["skipped"][MAX_INLINE_SKIPS] = json!("ok");
        progress.observe(&suite(), &run, true, true);
        let changed = progress.snapshot(&view());
        assert_eq!(first[0]["inventory"], changed[0]["inventory"]);
        assert_ne!(first[0]["skippedSet"], changed[0]["skippedSet"]);
        assert!(!progress.has_complete(&suite()));

        // Even the final skipped ID must be validated before compaction.
        run["skipped"][MAX_INLINE_SKIPS] = json!("extra");
        progress.observe(&suite(), &run, true, true);
        assert_eq!(progress.snapshot(&view()), json!([]));
    }

    #[test]
    fn skips_never_consume_the_failure_budget_or_mask_failure_overflow() {
        let mut progress = Progress::default();
        let mut run = skipped_report(155);
        run["failed"] = json!(
            (0..MAX_FAILURES)
                .map(|n| format!("fail{n}"))
                .collect::<Vec<_>>()
        );
        progress.observe(&suite(), &run, true, false);
        let snapshot = progress.snapshot(&view());
        assert_eq!(rows(&snapshot[0]["failed"]).len(), MAX_FAILURES);
        let key = snapshot[0]["scope"].as_str().unwrap();
        run["failed"]
            .as_array_mut()
            .unwrap()
            .push(json!("overflow"));
        assert!(progress.baseline(key, &run, "base").is_none());
        progress.observe(&suite(), &run, true, false);
        progress.observe(&suite(), &report(), true, false);
        assert_eq!(progress.snapshot(&view()), json!([]));
    }

    #[test]
    fn progress_tracks_the_whole_inventory_independently_of_order_and_outcome() {
        let mut progress = Progress::default();
        let mut run = report();
        progress.observe(&suite(), &run, true, false);
        let first = progress.snapshot(&view());
        assert_eq!(rows(&first).len(), 1);
        assert_eq!(rows(&first[0]["failed"]).len(), 2);
        assert_eq!(rows(&first[0]["skipped"]).len(), 1);
        assert!(first[0].get("passed").is_none());
        assert!(!first.to_string().contains("private"));
        for key in ["failed", "skipped"] {
            assert!(
                rows(&first[0][key])
                    .iter()
                    .all(|v| digest(v.as_str().unwrap()))
            );
        }
        run["failed"].as_array_mut().unwrap().reverse();
        run["cases"]["failed"].as_array_mut().unwrap().reverse();
        progress.observe(&suite(), &run, true, false);
        assert_eq!(first, progress.snapshot(&view()));

        let mut next = suite();
        next.revision = "b".repeat(64);
        let mut current = view();
        current.primary.revision = Some(next.revision.clone());
        run["passed"] = json!(["private label", "b", "c"]);
        run["cases"]["passed"] = json!(["1".repeat(64), "2".repeat(64), "3".repeat(64)]);
        run["failed"] = json!([]);
        run["cases"]["failed"] = json!([]);
        progress.observe(&next, &run, true, true);
        assert_eq!(progress.snapshot(&view()), json!([]));
        let newer = progress.snapshot(&current);
        assert_eq!(newer[0]["scope"], first[0]["scope"]);
        assert_eq!(newer[0]["inventory"], first[0]["inventory"]);
        assert_eq!(newer[0]["revision"], next.revision);
        assert_eq!(newer[0]["failed"], json!([]));
        run["cases"]["passed"][0] = json!("5".repeat(64));
        progress.observe(&next, &run, true, true);
        assert_ne!(
            progress.snapshot(&current)[0]["inventory"],
            first[0]["inventory"]
        );
    }

    #[test]
    fn named_suites_keep_distinct_command_checkout_check_and_environment_scopes() {
        let mut current = view();
        current
            .linked
            .insert("/private".into(), current.primary.clone());
        for format in ["libtest", "go", "tap"] {
            let mut progress = Progress::default();
            let mut run = json!({"format":format,"passed":["private"],"failed":[],"skipped":[]});
            for suite in [
                suite(),
                Suite {
                    check: "another".into(),
                    ..suite()
                },
                Suite {
                    cwd: "/private".into(),
                    ..suite()
                },
                Suite {
                    command: "npm run test:other".into(),
                    ..suite()
                },
            ] {
                progress.observe(&suite, &run, true, true);
            }
            run["environment"] = json!("e".repeat(64));
            progress.observe(&suite(), &run, true, true);
            let snapshot = progress.snapshot(&current);
            assert_eq!(rows(&snapshot).len(), 5);
            assert!(rows(&snapshot).windows(2).all(
                |pair| pair[0]["scope"].as_str().unwrap() < pair[1]["scope"].as_str().unwrap()
            ));
            assert!(!snapshot.to_string().contains("private"));
            assert!(!snapshot.to_string().contains(&"e".repeat(64)));
        }
    }

    #[test]
    fn ambiguous_incomplete_or_failed_reruns_cannot_keep_a_prior_pass() {
        let pass = json!({"format":"libtest","passed":["a"],"failed":[],"skipped":[]});
        let mut duplicate = report();
        duplicate["cases"]["failed"][0] = duplicate["cases"]["passed"][0].clone();
        let mut mismatch = report();
        mismatch["cases"]["failed"] = json!([]);
        let mut malformed = report();
        malformed["passed"][0] = Value::Null;
        let mut invalid_environment = pass.clone();
        invalid_environment["environment"] = json!("secret");
        for (run, executed, success) in [
            (duplicate, true, false),
            (mismatch, true, false),
            (malformed, true, false),
            (invalid_environment, true, true),
            (
                json!({"format":"go","passed":["a"],"failed":["a"],"skipped":[]}),
                true,
                false,
            ),
            (
                json!({"format":"node-events","passed":["a"],"failed":[],"skipped":[]}),
                true,
                true,
            ),
            (
                json!({"format":"summary","counts":{"passed":1,"failed":0,"skipped":0}}),
                true,
                true,
            ),
            (json!({"format":"incomplete"}), false, false),
            (pass.clone(), false, true),
            (pass.clone(), true, false),
            (report(), true, true),
        ] {
            let mut progress = Progress::default();
            progress.observe(&suite(), &pass, true, true);
            progress.observe(&suite(), &run, executed, success);
            assert_eq!(progress.snapshot(&view()), json!([]));
        }
    }

    #[test]
    fn invalid_views_or_oversized_snapshots_never_publish_partial_evidence() {
        let mut progress = Progress::default();
        progress.observe(&suite(), &report(), true, false);
        let mut current = view();
        current.invalid = true;
        assert_eq!(progress.snapshot(&current), json!([]));
        let many = (0..256).map(|n| format!("test{n}")).collect::<Vec<_>>();
        let run = json!({"format":"libtest","passed":[],"failed":many,"skipped":[]});
        progress.observe(
            &Suite {
                check: "other".into(),
                ..suite()
            },
            &run,
            true,
            false,
        );
        assert_eq!(progress.snapshot(&view()), json!([]));
    }
}
