//! Receipt IDs belong to one review invocation. Obligations and fingerprints
//! may cross into a correction, never capabilities or raw test output.
use super::*;
use crate::terminal::{checksum_digest, review_checksum};
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default, Clone)]
pub(crate) struct ReviewProofs {
    pub(crate) ids: Vec<String>,
    state: Arc<Mutex<ProofView>>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    check: String,
    command: String,
    revision: String,
    names: String,
}

#[derive(Clone)]
struct Receipt {
    id: String,
    suite: Suite,
    recovered: bool,
    discharged: bool,
}

#[derive(Clone, Default)]
pub(crate) struct ProofView {
    pub(super) active: bool,
    pending: Vec<Suite>,
    receipts: Vec<Receipt>,
    failures: Vec<Suite>,
    invalid: bool,
    revision: Option<String>,
    pub(super) files: BTreeMap<String, String>,
}

impl ProofView {
    fn bind_file(&mut self, command: &str, digest: &str) {
        if let Some(expected) = self.files.get(command) {
            self.invalid |= expected != digest;
        } else if self.files.len() >= 64 {
            self.invalid = true;
        } else {
            self.files.insert(command.to_owned(), digest.to_owned());
        }
    }

    fn current(&self, suite: &Suite) -> bool {
        let expected = if review_checksum(&suite.command).is_some() {
            self.files.get(&suite.command)
        } else {
            self.revision.as_ref()
        };
        expected == Some(&suite.revision)
    }

    // Declarations are obligations, never instructions to the shell. The
    // provider must request the actual check again under the live grant.
    pub(super) fn obligations(&self, checks: &[super::verdict::Check]) -> Value {
        let mut pending = self.pending.clone();
        for check in checks {
            if check.status == "not_run"
                && !pending.iter().any(|s| s.check == check.id)
                && crate::terminal::review_check(&check.recheck_command)
            {
                pending.push(Suite {
                    check: check.id.clone(),
                    command: check
                        .recheck_command
                        .split_ascii_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                    // An unexecuted checksum has no file digest yet. The
                    // correction separately pins the checkout for other checks.
                    revision: if review_checksum(check.recheck_command.trim()).is_some() {
                        String::new()
                    } else {
                        self.revision.clone().unwrap_or_default()
                    },
                    names: String::new(),
                });
            }
        }
        json!(pending)
    }

    pub(super) fn missing(&self, check: &str) -> bool {
        self.invalid || self.pending.iter().any(|s| s.check == check)
    }

    pub(super) fn failed(&self, check: &str) -> bool {
        !self.invalid
            && self
                .failures
                .iter()
                .any(|s| s.check == check && self.current(s))
    }

    pub(super) fn confirms(&self, check: &str, id: &str, recovered: bool) -> bool {
        let bound = self
            .receipts
            .iter()
            .any(|r| r.suite.check == check && r.discharged);
        !self.missing(check)
            && self.receipts.iter().any(|r| {
                (!bound || r.discharged)
                    && r.id == id
                    && r.suite.check == check
                    && self.current(&r.suite)
                    && (!recovered || r.recovered)
            })
    }

    pub(super) fn recheck_key(
        &self,
        checks: &[super::verdict::Check],
        pending: &Value,
    ) -> Option<&str> {
        if !self.active || self.invalid {
            return None;
        }
        // No checkout can be reused without a stamp. A fresh set of file
        // reads needs no such reuse when every item is still outstanding.
        let files_only = !rows(pending).is_empty()
            && rows(pending)
                .iter()
                .all(|s| s["command"].as_str().and_then(review_checksum).is_some())
            && checks
                .iter()
                .all(|c| c.status == "not_run" && rows(pending).iter().any(|s| s["check"] == c.id));
        self.revision
            .as_deref()
            .or(files_only.then_some("fresh-file-checks"))
    }
}

impl ReviewProofs {
    pub(crate) fn new(run: &Value, step: &Value) -> Self {
        let ids: Vec<_> = review_ids(run, step)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut view = ProofView {
            active: true,
            ..Default::default()
        };
        let prior = &step["reviewCorrection"];
        if run["id"].is_string() && prior["runId"] == run["id"] && !prior["fileDigests"].is_null() {
            match serde_json::from_value::<BTreeMap<String, String>>(prior["fileDigests"].clone()) {
                Ok(files)
                    if files.len() <= 64
                        && files.iter().all(|(cmd, sha)| {
                            crate::terminal::review_check(cmd)
                                && review_checksum(cmd).is_some()
                                && sha.len() == 64
                                && sha.bytes().all(|b| b.is_ascii_hexdigit())
                        }) =>
                {
                    view.files = files
                }
                _ => view.invalid = true,
            }
        }
        let correcting =
            run["id"].is_string() && prior["runId"] == run["id"] && prior["pending"].is_array();
        let pending = if correcting {
            &prior["pending"]
        } else {
            &step["pendingVerification"]
        };
        if !pending.is_null() {
            match serde_json::from_value::<Vec<Suite>>(pending.clone()) {
                Ok(pending)
                    if pending.len() <= 64 && pending.iter().all(|s| ids.contains(&s.check)) =>
                {
                    view.pending = pending;
                    if !correcting {
                        // A repair changes the expected revision, never the required cases.
                        for suite in &mut view.pending {
                            suite.revision.clear();
                        }
                    }
                }
                _ => view.invalid = true,
            }
        }
        Self {
            ids,
            state: Arc::new(Mutex::new(view)),
        }
    }

    pub(crate) fn target(&self, args: &Value, project: &Path) -> Result<Option<String>> {
        let command = args["command"].as_str().unwrap_or_default();
        if self.ids.is_empty()
            || args["cwd"]
                .as_str()
                .is_some_and(|cwd| project.join(cwd.trim()) != project)
            || !(crate::terminal::review_test(command)
                || args.get("checkId").is_some() && crate::terminal::review_check(command))
        {
            return Ok(None);
        }
        match args.get("checkId") {
            None if self.ids.len() == 1 => Ok(Some(self.ids[0].clone())),
            Some(Value::String(id)) if self.ids.contains(id) => Ok(Some(id.clone())),
            _ => Err("INVALID_INPUT"),
        }
    }

    // An observation without a check ID never clears any obligation, but
    // the review must still fail if its source changes before the verdict.
    pub(crate) fn observe_file(&self, command: &str, digest: &str) -> Result<()> {
        let mut view = self.state.lock().map_err(|_| "STATE")?;
        if view.active && review_checksum(command).is_some() {
            view.bind_file(command, digest);
        }
        Ok(())
    }

    pub(crate) fn unexecuted(&self, check: String, args: &Value) -> Result<()> {
        // target() only admits known primary-project verification commands.
        // Never serialize a tool error, arguments or database credentials.
        let mut result = json!({"command":args["command"],"ok":false});
        self.record(
            check,
            None,
            None,
            &mut result,
            json!({"format":"incomplete"}),
        )
    }

    pub(crate) fn record(
        &self,
        check: String,
        before: Option<String>,
        after: Option<String>,
        result: &mut Value,
        report: Value,
    ) -> Result<()> {
        let mut view = self.state.lock().map_err(|_| "STATE")?;
        let command = result["command"]
            .as_str()
            .unwrap_or_default()
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let passed = rows(&report["passed"]);
        let skipped = rows(&report["skipped"]);
        let failed = rows(&report["failed"]);
        let mut names: Vec<_> = passed
            .iter()
            .chain(skipped)
            .chain(failed)
            .filter_map(Value::as_str)
            .collect();
        names.sort_unstable();
        let named = !names.is_empty();
        let mut suite = Suite {
            check,
            command,
            revision: before.clone().unwrap_or_default(),
            names: if named {
                format!(
                    "{:x}",
                    Sha256::digest(json!([report["format"], names]).to_string())
                )
            } else {
                String::new()
            },
        };
        let id = uuid();
        let stable = before.is_some() && before == after;
        let counts = &report["counts"];
        let summary = report["format"] == "summary";
        let count = |key: &str, entries: &[Value]| {
            if summary {
                counts[key].as_u64()
            } else {
                Some(entries.len() as u64)
            }
        };
        let passed = count("passed", passed);
        let failed = count("failed", failed);
        let skipped = count("skipped", skipped);
        // A totals-only reporter cannot establish case identity. Keep its
        // observed size so a smaller rerun cannot clear an earlier skip.
        if summary {
            let total = passed
                .zip(skipped)
                .zip(failed)
                .and_then(|((p, s), f)| p.checked_add(s)?.checked_add(f));
            if let Some(n) = total.filter(|n| *n > 0) {
                suite.names = format!("total:{n}");
            }
        }
        let opaque = report["format"] == "opaque";
        // A successful opaque command can establish only its own exit status.
        // It cannot stand in for a previously missing or skipped test suite.
        let supported = match report["format"].as_str() {
            Some("tap" | "libtest" | "go" | "summary") => passed.is_some_and(|n| n > 0),
            Some("command") => result["truncated"] == false,
            Some("opaque") => {
                result["truncated"] == false && !view.pending.iter().any(|s| s.check == suite.check)
            }
            _ => false,
        };
        let executed = stable
            && result["timedOut"] != true
            && result["aborted"] != true
            && result["exitCode"].is_i64()
            && !unavailable_check(result);
        let complete = executed
            && result["ok"] == true
            && result["exitCode"] == 0
            && supported
            && skipped == Some(0)
            && failed == Some(0);
        let matches = |prior: &Suite| {
            prior.check == suite.check
                && prior.command == suite.command
                && (prior.revision.is_empty() || prior.revision == suite.revision)
                && (prior.names.is_empty() || prior.names == suite.names)
        };
        // A newer execution supersedes earlier receipts for this same
        // command. Never reuse a success after a later failure.
        let prior = view.receipts.iter().find(|r| r.suite == suite);
        let discharged =
            complete && (view.pending.iter().any(matches) || prior.is_some_and(|r| r.discharged));
        let recovered = complete
            && (prior.is_some_and(|r| r.recovered)
                || view
                    .pending
                    .iter()
                    .any(|s| matches(s) && !s.names.is_empty()));
        view.receipts
            .retain(|r| r.suite.check != suite.check || r.suite.command != suite.command);
        view.failures
            .retain(|s| s.check != suite.check || s.command != suite.command);
        if executed
            && view.failures.len() < 64
            && (result["exitCode"] != 0 || failed.is_some_and(|n| n > 0))
        {
            view.failures.push(suite.clone());
        }
        if view.receipts.len() + view.pending.len() >= 64 {
            view.invalid = true;
        } else if complete {
            if review_checksum(&suite.command).is_some() {
                view.bind_file(&suite.command, &suite.revision);
            }
            view.pending.retain(|s| !matches(s));
            view.receipts.push(Receipt {
                id: id.clone(),
                suite,
                recovered,
                discharged,
            });
        } else if !view.pending.contains(&suite) {
            view.pending.push(suite);
        }
        let reason = if !stable {
            "SOURCE_NOT_STABLE"
        } else if !executed || report["format"] == "incomplete" || opaque && !supported {
            "INCOMPLETE_REPORT"
        } else if skipped.is_some_and(|n| n > 0) {
            "SKIPPED_TESTS"
        } else if !complete {
            "CHECK_FAILED"
        } else {
            ""
        };
        result["verification"] = json!({"id":id,"reason":reason,"passed":passed,"skipped":skipped,
            "failed":failed,"complete":complete,"recovered":recovered});
        Ok(())
    }

    pub(crate) async fn finish(&self, project: &Path) -> Result<ProofView> {
        let mut view = self.state.lock().map_err(|_| "STATE")?.clone();
        if view.active {
            view.revision = crate::undo::verification_stamp(project).await.ok();
            view.invalid |= view.receipts.iter().any(|r| !view.current(&r.suite));
            // The reviewer may omit an ID or keep a passed check through a
            // correction. Reopen every observed file before accepting either.
            for (command, expected) in &view.files {
                let path = review_checksum(command).ok_or("STATE")?;
                if checksum_digest(project, project, path).await.as_ref() != Ok(expected) {
                    view.invalid = true;
                    break;
                }
            }
        }
        Ok(view)
    }
}
