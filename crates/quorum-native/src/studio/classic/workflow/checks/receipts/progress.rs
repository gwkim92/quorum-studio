//! Host observations for comparing reviews. They never grant a receipt.
//! Hash the entire inventory so dropping or replacing a passing case also
//! invalidates a comparison. Persist individual IDs only for unresolved cases.
use super::*;
use std::collections::BTreeSet;

const MAX_SCOPES: usize = 64;
const MAX_UNRESOLVED: usize = 256;

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s))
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
        let scope = json!([
            suite.check,
            suite.cwd,
            suite.command,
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
        })
    }

    fn unresolved(&self) -> usize {
        self.failed.len() + self.skipped.len()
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
            .any(|s| s.suite == *suite && s.unresolved() == 0)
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
            || self
                .latest
                .iter()
                .map(Observation::unresolved)
                .sum::<usize>()
                + next.unresolved()
                > MAX_UNRESOLVED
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
        if sample.scope != key || sample.unresolved() > MAX_UNRESOLVED {
            return None;
        }
        Some(
            json!({"scope":key,"revision":suite.revision,"inventory":sample.inventory,
            "failed":sample.failed,"skipped":sample.skipped}),
        )
    }

    pub(super) fn snapshot(&self, view: &ProofView) -> Value {
        if !view.active || view.invalid || self.overflow {
            return json!([]);
        }
        Value::Array(
            self.latest
                .iter()
                .filter(|s| view.current(&s.suite))
                .map(|s| {
                    json!({
                        "scope":s.scope, "revision":s.suite.revision, "inventory":s.inventory,
                        "failed":s.failed, "skipped":s.skipped
                    })
                })
                .collect(),
        )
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
