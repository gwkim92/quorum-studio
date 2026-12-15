//! Evidence belongs to one review invocation. Only unresolved obligations
//! cross into the next turn, never a reusable capability or raw test output.
use super::*;
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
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
    invalid: bool,
    revision: Option<String>,
}

impl ProofView {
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
                    revision: self.revision.clone().unwrap_or_default(),
                    names: String::new(),
                });
            }
        }
        json!(pending)
    }

    pub(super) fn missing(&self, check: &str) -> bool {
        self.invalid || self.pending.iter().any(|s| s.check == check)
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
                    && Some(&r.suite.revision) == self.revision.as_ref()
                    && (!recovered || r.recovered)
            })
    }

    pub(super) fn revision(&self) -> Option<&str> {
        self.revision.as_deref()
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
        let rechecking = prior["runId"] == run["id"] && prior["issue"] == "recheck";
        let pending = if rechecking {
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
                    if !rechecking {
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

    pub(crate) fn record(
        &self,
        check: String,
        before: Option<String>,
        after: Option<String>,
        result: &mut Value,
        report: Value,
    ) -> Result<()> {
        // Unknown output formats remain ordinary observations. They can't
        // discharge a skipped test, even if the command returned zero.
        if !report.is_object() {
            return Ok(());
        }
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
        let suite = Suite {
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
        let complete = stable
            && result["ok"] == true
            && result["exitCode"] == 0
            && (!passed.is_empty()
                || report["format"] == "command" && result["truncated"] == false)
            && skipped.is_empty()
            && failed.is_empty();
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
        if view.receipts.len() + view.pending.len() >= 64 {
            view.invalid = true;
        } else if complete {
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
        } else if report["format"] == "incomplete" {
            "INCOMPLETE_REPORT"
        } else if !skipped.is_empty() {
            "SKIPPED_TESTS"
        } else if !complete {
            "CHECK_FAILED"
        } else {
            ""
        };
        result["verification"] = json!({"id":id,"reason":reason,"passed":passed.len(),"skipped":skipped.len(),
            "failed":failed.len(),"complete":complete,"recovered":recovered});
        Ok(())
    }

    pub(crate) async fn finish(&self, project: &Path) -> Result<ProofView> {
        let mut view = self.state.lock().map_err(|_| "STATE")?.clone();
        if view.active {
            view.revision = crate::undo::verification_stamp(project).await.ok();
            if view
                .receipts
                .iter()
                .any(|r| Some(&r.suite.revision) != view.revision.as_ref())
            {
                view.invalid = true;
            }
        }
        Ok(view)
    }
}
