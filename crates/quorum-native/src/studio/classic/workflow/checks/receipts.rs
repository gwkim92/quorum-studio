//! Receipt IDs belong to one review invocation. Obligations and fingerprints
//! may cross into a correction, never capabilities or raw test output.
mod cache;
pub(crate) use cache::ReviewCache;
mod coverage;
mod progress;
use super::*;
use crate::terminal::{checksum_digest, review_checksum};
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Default, Clone)]
pub(crate) struct ReviewProofs {
    pub(crate) cache: ReviewCache,
    pub(crate) ids: Vec<String>,
    state: Arc<Mutex<ProofView>>,
    // Frozen separately from the mutable proof state. Satisfying the last
    // obligation must never turn a correction back into an open review.
    correction: Option<Vec<Suite>>,
    track_cases: bool,
    pub(crate) linked_roots: Vec<PathBuf>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    check: String,
    // Empty is always the current primary checkout, including after a repair.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    cwd: String,
    command: String,
    revision: String,
    names: String,
}

impl Suite {
    // New reviews cannot reuse a prior pass. Collapse identical obligations
    // only after removing the old checkout stamp. Corrections on the same
    // attempt keep their original stamps.
    fn pending(raw: &Value, correcting: bool) -> Option<Vec<Self>> {
        if raw.as_array()?.len() > 64 {
            return None;
        }
        let mut pending = Vec::new();
        for row in rows(raw) {
            let mut item: Self = serde_json::from_value(row.clone()).ok()?;
            if !correcting {
                item.revision.clear();
            }
            if !pending.contains(&item) {
                pending.push(item);
            }
        }
        Some(pending)
    }

    // Older Node runs recorded synthetic TAP file names as case names when
    // every entry point failed to load. Only consider the exact explicit
    // file list, never a filter, glob, aggregate total, or real case digest.
    fn loader_files(&self) -> Option<Vec<&str>> {
        if !self.revision.is_empty() || self.names.len() != 64 {
            return None;
        }
        let mut files: Vec<_> = self
            .command
            .strip_prefix("node --test ")?
            .split_ascii_whitespace()
            .collect();
        if files.is_empty()
            || files.len() > 64
            || files.iter().any(|f| {
                ![".js", ".mjs", ".cjs"]
                    .iter()
                    .any(|suffix| f.ends_with(suffix))
                    || f.split('/').any(|part| {
                        part.is_empty()
                            || part.starts_with(['.', '-'])
                            || !part
                                .chars()
                                .all(|c| c.is_alphanumeric() || "_-.@".contains(c))
                    })
            })
        {
            return None;
        }
        files.sort_unstable();
        let labels = format!("{:x}", Sha256::digest(json!(["tap", files]).to_string()));
        (self.names == labels).then_some(files)
    }

    fn same_command(&self, other: &Self) -> bool {
        self.check == other.check && self.cwd == other.cwd && self.command == other.command
    }
}

// Historical signatures are constraints on a result, not independent
// invocations. Keep the full list for reconciliation and group only the
// execution plan shown to the reviewer.
pub(super) fn prompt_obligations(raw: &Value, selected: Option<&[Value]>) -> Value {
    let Some(items) = Suite::pending(raw, false) else {
        return json!([]);
    };
    let mut commands = Vec::<Value>::new();
    for item in items {
        if selected.is_some_and(|ids| !ids.iter().any(|id| id == &item.check)) {
            continue;
        }
        if let Some(row) = commands.iter_mut().find(|row| {
            row["check"] == item.check
                && row["command"] == item.command
                && row["cwd"].as_str().unwrap_or_default() == item.cwd
        }) {
            row["expectations"]
                .as_array_mut()
                .unwrap()
                .push(json!(item.names));
        } else {
            let mut row =
                json!({"check":item.check,"command":item.command,"expectations":[item.names]});
            if !item.cwd.is_empty() {
                row["cwd"] = json!(item.cwd);
            }
            commands.push(row);
        }
    }
    json!(commands)
}

#[derive(Clone)]
pub(crate) struct Target {
    check: String,
    cwd: String,
    request: Option<[u8; 32]>,
}

impl Target {
    pub(crate) fn root<'a>(&'a self, primary: &'a Path) -> &'a Path {
        if self.cwd.is_empty() {
            primary
        } else {
            Path::new(&self.cwd)
        }
    }
}

#[derive(Clone)]
struct Receipt {
    id: String,
    suite: Suite,
    // Same execution's name-only fingerprint, for older checkpoints.
    // Never reconstruct this from a previously issued receipt or a count.
    labels: Option<String>,
    recovered: bool,
    discharged: bool,
    // Scoped to one invocation. No stdout, secrets, or prior-run IDs.
    completed: Option<([u8; 32], Value)>,
}

#[derive(Clone, Default)]
pub(crate) struct ProofView {
    pub(super) active: bool,
    pending: Vec<Suite>,
    receipts: Vec<Receipt>,
    failures: Vec<Suite>,
    inventories: Vec<Suite>,
    coverage: coverage::Coverage,
    progress: progress::Progress,
    executed: usize,
    reused: usize,
    read_retry_reserved: bool,
    unreadable: Option<Suite>,
    invalid: bool,
    // The reviewed project. A report may name it by a dot or by its path.
    home: PathBuf,
    primary: Workspace,
    linked: BTreeMap<String, Workspace>,
}

/// The folder of a check as a command of the review would resolve it.
fn folder<'a>(project: &Path, cwd: &'a str) -> &'a str {
    if project.join(cwd.trim()) == project {
        ""
    } else {
        cwd
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Workspace {
    revision: Option<String>,
    files: BTreeMap<String, String>,
}

impl Workspace {
    fn valid(&self) -> bool {
        let digest = |sha: &String| sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit());
        self.revision.as_ref().is_none_or(digest)
            && self.files.len() <= 64
            && self.files.iter().all(|(cmd, sha)| {
                crate::terminal::review_check(cmd) && review_checksum(cmd).is_some() && digest(sha)
            })
    }

    async fn refresh(&mut self, root: &Path) -> Result<bool> {
        let current = crate::undo::verification_stamp(root).await.ok();
        if self.revision.is_some() && current != self.revision {
            return Ok(false);
        }
        self.revision = current;
        for (command, expected) in &self.files {
            let path = review_checksum(command).ok_or("STATE")?;
            if checksum_digest(root, root, path).await.as_ref() != Ok(expected) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl ProofView {
    // A correction can uncover additional skipped suites. Even when its
    // retry budget is exhausted, keep the observed obligations for resume.
    // Never persist live receipt IDs or use these rows to grant access.
    pub(crate) fn preserve_unfinished(&self, step: &mut Value) {
        if self.active && !self.invalid && !self.pending.is_empty() {
            step["pendingVerification"] = json!(self.pending);
        }
    }

    // Count the required checks, not individual commands. A full corrected
    // report includes earlier passes and any now-discharged obligations.
    pub(crate) fn statistics(&self, run: &Value, step: &Value, verdict: &ReviewOutcome) -> Value {
        let ids = review_ids(run, step);
        let mut passed = 0;
        let mut failed = 0;
        for id in &ids {
            let find = |checks: &Value| {
                rows(checks).iter().find(|c| c["id"] == *id).and_then(|c| {
                    match c["status"].as_str() {
                        Some("passed") => Some(true),
                        Some("failed") => Some(false),
                        _ => None,
                    }
                })
            };
            let outcome = match verdict {
                ReviewOutcome::Pass => Some(true),
                ReviewOutcome::Fix(d) | ReviewOutcome::Partial(d) => find(&d["checks"]),
                ReviewOutcome::Correct(d) if !rows(&d["checkIds"]).iter().any(|v| v == id) => {
                    find(&d["report"]["checks"])
                }
                _ => None,
            };
            if self.failed(id) || outcome == Some(false) {
                failed += 1;
            } else if outcome == Some(true) && !self.missing(id) {
                passed += 1;
            }
        }
        let mut stats = json!({"executed":self.executed,"reused":self.reused,"passed":passed,"failed":failed,
            "pending":ids.len()-passed-failed});
        if self.read_retry_reserved {
            stats["readRetryReserved"] = json!(true);
        }
        if self.unreadable.is_some() {
            stats["sourceReadError"] = json!(true);
        }
        stats
    }

    pub(crate) fn baseline_requests(&self, prior: &Value) -> Vec<(String, String, bool)> {
        self.progress.requests(self, prior)
    }

    pub(crate) fn baseline(&self, scope: &str, report: &Value, base: &str) -> Option<Value> {
        self.progress.baseline(scope, report, base)
    }

    pub(crate) fn observed_progress(&self) -> Value {
        self.progress.snapshot(self)
    }

    pub(super) fn corrected_progress(&self, correction: &Value) -> Value {
        self.progress
            .corrected(self, &correction["observedProgress"])
    }

    pub(super) fn save_bindings(&self, detail: &mut Value) {
        if self.active && !self.invalid && detail["issue"] == "insufficient_evidence" {
            // Preserve only independently observed failures, never live
            // receipt IDs. Revalidate the tree and linked grants on return.
            detail["revision"] = json!(self.primary.revision);
            // A malformed citation should not open the entire command set
            // to substitution. Pin the last eligible command for that ID.
            let mut pending = detail["pending"].take();
            for id in rows(&detail["checkIds"]).iter().filter_map(Value::as_str) {
                if rows(&pending).iter().any(|p| p["check"] == id) {
                    continue;
                }
                if let Some(r) =
                    self.receipts.iter().rev().find(|r| {
                        id == r.suite.check && self.confirms(&r.suite.check, &r.id, false)
                    })
                {
                    if let Some(items) = pending.as_array_mut() {
                        items.push(json!(r.suite));
                    }
                }
            }
            detail["pending"] = pending;
            let failed: Vec<_> = self
                .failures
                .iter()
                .filter(|s| {
                    self.current(s)
                        && rows(&detail["report"]["checks"])
                            .iter()
                            .any(|c| c["id"] == s.check && c["status"] == "failed")
                })
                .collect();
            if !failed.is_empty() {
                detail["failures"] = json!(failed);
            }
        }
        if matches!(
            detail["issue"].as_str(),
            Some("recheck" | "insufficient_evidence")
        ) && detail["revision"].is_string()
        {
            let frozen = self.progress.excluding(self, rows(&detail["checkIds"]));
            if !rows(&frozen).is_empty() {
                detail["observedProgress"] = frozen;
            }
        }
        if !self.primary.files.is_empty() {
            detail["fileDigests"] = json!(self.primary.files);
        }
        if !self.linked.is_empty() {
            detail["workspaceDigests"] = json!(self.linked);
        }
    }

    pub(crate) fn still_allowed(&self, live: &[PathBuf]) -> bool {
        self.linked
            .keys()
            .all(|cwd| live.iter().any(|root| root.to_str() == Some(cwd)))
    }

    fn workspace(&self, cwd: &str) -> Option<&Workspace> {
        if cwd.is_empty() {
            Some(&self.primary)
        } else {
            self.linked.get(cwd)
        }
    }

    fn bind_file(&mut self, cwd: &str, command: &str, digest: &str) {
        let files = if cwd.is_empty() {
            &mut self.primary.files
        } else {
            &mut self.linked.entry(cwd.to_owned()).or_default().files
        };
        if let Some(expected) = files.get(command) {
            self.invalid |= expected != digest;
        } else if files.len() >= 64 {
            self.invalid = true;
        } else {
            files.insert(command.to_owned(), digest.to_owned());
        }
    }

    fn current(&self, suite: &Suite) -> bool {
        let Some(workspace) = self.workspace(&suite.cwd) else {
            return false;
        };
        let expected = if review_checksum(&suite.command).is_some() {
            workspace.files.get(&suite.command)
        } else {
            workspace.revision.as_ref()
        };
        expected == Some(&suite.revision)
    }

    // Declarations are obligations, never instructions to the shell. The
    // provider must request the actual check again under the live grant.
    pub(super) fn obligations(&self, checks: &[super::verdict::Check]) -> Value {
        let mut pending = self.pending.clone();
        for check in checks {
            if check.status == "not_run"
                && crate::terminal::review_check(&check.recheck_command)
                && !crate::terminal::requests_inventory(&check.recheck_command)
            {
                // A declared path must have been resolved by the host. Never
                // silently run an unknown workspace's check in the primary.
                let cwd = folder(&self.home, &check.recheck_cwd);
                let Some(workspace) = self.workspace(cwd) else {
                    continue;
                };
                let suite = Suite {
                    check: check.id.clone(),
                    cwd: cwd.to_owned(),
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
                        workspace.revision.clone().unwrap_or_default()
                    },
                    names: String::new(),
                };
                if !pending.iter().any(|s| s.same_command(&suite)) {
                    pending.push(suite);
                }
            }
        }
        json!(pending)
    }

    // Older hosts recorded successful listing queries as unexecuted tests.
    // Require both the original query and a real passing suite on this revision.
    // Discovery never discharges named cases, counts or observed failures.
    fn reconcile_inventories(&mut self) {
        for listing in &self.inventories {
            if self.failures.iter().any(|f| f.same_command(listing)) {
                continue;
            }
            let verified = self.receipts.iter().any(|r| {
                r.suite.check == listing.check
                    && r.suite.cwd == listing.cwd
                    && r.suite.revision == listing.revision
                    && !r.suite.names.is_empty()
            });
            if verified {
                self.pending.retain(|p| {
                    !p.same_command(listing)
                        || !p.names.is_empty()
                        || (!p.revision.is_empty() && p.revision != listing.revision)
                });
            }
        }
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

    // Older repairs did not retain per-case progress. A newly completed,
    // named suite on a different revision can establish a recovery for
    // that same check. A count, a cached pass or a missing row cannot.
    pub(crate) fn recovered_suite(&self, prior: &Value) -> bool {
        let Ok(old) = serde_json::from_value::<Suite>(prior.clone()) else {
            return false;
        };
        self.active
            && !self.missing(&old.check)
            && !self.failed(&old.check)
            && !old.names.is_empty()
            && !old.names.starts_with("total:")
            && old.revision.len() == 64
            && old.revision.bytes().all(|b| b.is_ascii_hexdigit())
            && self.receipts.iter().any(|r| {
                r.suite.same_command(&old)
                    && r.suite.revision != old.revision
                    && self.current(&r.suite)
                    && self.progress.has_complete(&r.suite)
                    && (r.suite.names == old.names || r.labels.as_deref() == Some(&old.names))
            })
    }

    pub(super) fn failed_recheck(&self, check: &str, correction: &Value) -> bool {
        let Some(plan) = correction["pending"].as_array() else {
            return false;
        };
        // An omitted receipt may have no command to pin. Only that correction
        // can use a newly observed failure, never another check's reserved suite.
        let unpinned = correction["issue"] == "insufficient_evidence"
            && !plan.iter().any(|row| row["check"] == check);
        self.active
            && !self.invalid
            && self.failures.iter().any(|suite| {
                if suite.check != check || !self.current(suite) {
                    return false;
                }
                let matches = |row: &Value| {
                    row["command"] == suite.command
                        && row["cwd"].as_str().unwrap_or_default() == suite.cwd
                };
                if unpinned {
                    self.pending.contains(suite)
                        && crate::terminal::review_check(&suite.command)
                        && !crate::terminal::requests_inventory(&suite.command)
                        && !plan.iter().any(matches)
                } else {
                    plan.iter().any(|row| row["check"] == check && matches(row))
                }
            })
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
        let fresh = !rows(pending).is_empty()
            && checks
                .iter()
                .all(|c| c.status == "not_run" && rows(pending).iter().any(|s| s["check"] == c.id));
        let mut linked = false;
        let independent = rows(pending).iter().all(|suite| {
            let cwd = suite["cwd"].as_str().unwrap_or_default();
            if suite["command"]
                .as_str()
                .and_then(review_checksum)
                .is_some()
            {
                return self.workspace(cwd).is_some();
            }
            linked = true;
            !cwd.is_empty() && self.workspace(cwd).is_some_and(|w| w.revision.is_some())
        });
        // An unstampable primary cannot carry prior passes. A fresh linked
        // recheck is pinned by its own workspaceDigests instead.
        self.primary
            .revision
            .as_deref()
            .or((fresh && independent).then_some(if linked {
                "fresh-linked-checks"
            } else {
                "fresh-file-checks"
            }))
    }
}

impl ReviewProofs {
    fn can_record_failure(
        &self,
        suite: &Suite,
        report: &Value,
        result: &Value,
        failed: Option<u64>,
    ) -> bool {
        // A command introduced by the correction has no prior execution to
        // compare with. A test runner exiting before it reported any failing
        // case cannot turn the missing evidence into a new write request.
        let unpinned = self
            .correction
            .as_ref()
            .is_some_and(|plan| !plan.iter().any(|old| old.check == suite.check));
        if !unpinned {
            return true;
        }
        if crate::terminal::review_test(&suite.command) {
            matches!(
                report["format"].as_str(),
                Some("tap" | "go" | "node-events" | "libtest" | "summary")
            ) && failed.is_some_and(|n| n > 0)
        } else {
            report["format"] == "command" && result["truncated"] == false
        }
    }

    pub(crate) fn new(run: &Value, step: &Value) -> Self {
        let mut ids: Vec<_> = review_ids(run, step)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut view = ProofView {
            active: true,
            ..Default::default()
        };
        let prior = &step["reviewCorrection"];
        if run["id"].is_string() && prior["runId"] == run["id"] {
            view.read_retry_reserved = step["reviewStats"]["readRetryReserved"] == true;
            if !prior["fileDigests"].is_null() {
                match serde_json::from_value(prior["fileDigests"].clone()) {
                    Ok(files) => view.primary.files = files,
                    Err(_) => view.invalid = true,
                }
            }
            if !prior["workspaceDigests"].is_null() {
                match serde_json::from_value::<BTreeMap<String, Workspace>>(
                    prior["workspaceDigests"].clone(),
                ) {
                    Ok(linked) if linked.len() <= 64 => view.linked = linked,
                    _ => view.invalid = true,
                }
            }
            view.invalid |= !view.primary.valid() || view.linked.values().any(|w| !w.valid());
        }
        let correcting =
            run["id"].is_string() && prior["runId"] == run["id"] && prior["pending"].is_array();
        let pending = if correcting {
            &prior["pending"]
        } else {
            &step["pendingVerification"]
        };
        if !pending.is_null() {
            match Suite::pending(pending, correcting) {
                Some(items) if items.iter().all(|s| ids.contains(&s.check)) => {
                    view.coverage = coverage::Coverage::for_review(run, step, &items);
                    view.pending = items;
                }
                _ => view.invalid = true,
            }
        }
        let correction = targeted_review(run, step).then(|| {
            let requested = rows(&prior["checkIds"]);
            ids.retain(|id| requested.iter().any(|key| key == id));
            view.invalid |= ids.is_empty() || ids.len() != requested.len() || !correcting;
            if prior["issue"] == "insufficient_evidence" && !prior["failures"].is_null() {
                match Suite::pending(&prior["failures"], true) {
                    Some(items)
                        if items.iter().all(|s| {
                            !ids.contains(&s.check)
                                && view.pending.contains(s)
                                && !s.revision.is_empty()
                        }) =>
                    {
                        view.failures = items
                    }
                    _ => view.invalid = true,
                }
            }
            view.pending.clone()
        });
        Self {
            cache: Default::default(),
            ids,
            correction,
            track_cases: run["automatic"] == true && run["requiresEdit"] == true,
            state: Arc::new(Mutex::new(view)),
            linked_roots: Vec::new(),
        }
    }

    // Use the same case identities from the first automatic edit review
    // through its repairs. Never replace an explicitly selected reporter.
    pub(crate) fn needs_cases(&self, target: &Target, command: &str) -> bool {
        let mut words = command.split_ascii_whitespace();
        matches!(words.next(), Some("node" | "npm" | "pnpm" | "yarn"))
            && crate::terminal::review_test(command)
            && !crate::terminal::requests_inventory(command)
            && !words.any(|s| s.replace('_', "-").starts_with("--test-reporter"))
            && self.state.lock().is_ok_and(|view| {
                self.track_cases
                    || view.pending.iter().any(|p| {
                        p.check == target.check
                            && p.cwd == target.cwd
                            && (p.names.starts_with("cases:")
                                || p.names.starts_with("total:")
                                || p.command == command && p.loader_files().is_some()
                                || view.coverage.after_repair(p))
                    })
            })
    }

    // One budget shared by all concurrent tool calls and the automatic
    // report correction. A manual retry always starts a new run.
    pub(crate) fn reserve_read_retry(&self) -> Result<bool> {
        let mut view = self.state.lock().map_err(|_| "STATE")?;
        if !view.active || view.invalid || view.read_retry_reserved {
            return Ok(false);
        }
        view.read_retry_reserved = true;
        Ok(true)
    }

    pub(crate) fn targeted(&self) -> bool {
        self.correction.is_some()
    }

    pub(crate) fn target(&self, args: &Value, project: &Path) -> Result<Option<Target>> {
        let command = args["command"].as_str().unwrap_or_default().trim();
        let test = crate::terminal::review_test(command);
        if self.targeted() {
            // The terminal still applies its normal allowlist to Git reads.
            if command.starts_with("git ") {
                return Ok(None);
            }
            if self.ids.is_empty() || !crate::terminal::review_check(command) {
                return Err("PERMISSION_REQUIRED");
            }
        } else if !(test || args.get("checkId").is_some() && crate::terminal::review_check(command))
        {
            return Ok(None);
        }
        let path = project.join(args["cwd"].as_str().unwrap_or(".").trim());
        let cwd = if path == project {
            String::new()
        } else if let Some(root) = self.linked_roots.iter().find(|root| **root == path) {
            root.to_str().ok_or("PERMISSION_REQUIRED")?.to_owned()
        } else if test || self.targeted() {
            return Err("PERMISSION_REQUIRED");
        } else {
            return Ok(None);
        };
        if self.ids.is_empty() {
            return Ok(None);
        }
        let check = match args.get("checkId") {
            None if self.ids.len() == 1 => self.ids[0].clone(),
            Some(Value::String(id)) if self.ids.contains(id) => id.clone(),
            _ => return Err("INVALID_INPUT"),
        };
        if let Some(plan) = &self.correction {
            let view = self.state.lock().map_err(|_| "STATE")?;
            let cmd = command
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let exact = plan
                .iter()
                .any(|s| s.check == check && s.cwd == cwd && s.command == cmd);
            // A missing receipt can lack a recorded command. Never let that
            // ID be used to relabel a deferred suite. Supplemental case
            // coverage becomes available only after an observed skip.
            let reserved = plan
                .iter()
                .any(|s| s.check != check && s.cwd == cwd && s.command == cmd);
            let pinned = plan.iter().any(|s| s.check == check);
            if view.invalid
                || !exact
                    && (reserved
                        || pinned && !(test && view.coverage.needs_supplement(&check, &cwd)))
            {
                return Err("PERMISSION_REQUIRED");
            }
        }
        // A disposable DB has its own setup and lifecycle. Include the host
        // reporting mode even when the requester did not specify a reporter.
        let request = (test
            && args.get("testDatabase").is_none()
            && !crate::terminal::requests_inventory(command))
        .then(|| Sha256::digest(json!([args, self.track_cases]).to_string()).into());
        Ok(Some(Target {
            check,
            cwd,
            request,
        }))
    }

    pub(crate) fn reused(
        &self,
        target: &Target,
        stamp: Option<&str>,
        primary: &Path,
    ) -> Option<Value> {
        let request = target.request?;
        let stamp = stamp?;
        let mut view = self.state.lock().ok()?;
        if view.missing(&target.check) {
            return None;
        }
        let result = view.receipts.iter().rev().find_map(|r| {
            let (key, verification) = r.completed.as_ref()?;
            (*key == request
                && r.suite.check == target.check
                && r.suite.cwd == target.cwd
                && r.suite.revision == stamp)
                .then(|| {
                    json!({
                        "command":r.suite.command, "cwd":target.root(primary), "reused":true,
                        "ok":true,"exitCode":0,"verification":verification
                    })
                })
        });
        // Corrections must produce their own evidence. The same invocation
        // may still refer to an already completed command above.
        let result = result.or_else(|| {
            if self.targeted() {
                None
            } else {
                self.cache.restore(&mut view, target, stamp, primary)
            }
        });
        if result.is_some() {
            view.reused += 1;
        }
        result
    }

    // An observation without a check ID never clears any obligation, but
    // the review must still fail if its source changes before the verdict.
    pub(crate) fn observe_file(&self, cwd: &str, command: &str, digest: &str) -> Result<()> {
        let mut view = self.state.lock().map_err(|_| "STATE")?;
        if view.active && review_checksum(command).is_some() {
            view.bind_file(cwd, command, digest);
        }
        Ok(())
    }

    pub(crate) fn unexecuted(&self, target: Target, args: &Value) -> Result<()> {
        // target() only admits known verification commands at approved roots.
        // Never serialize a tool error, arguments or database credentials.
        let mut result = json!({"command":args["command"],"ok":false});
        self.record(
            target,
            None,
            None,
            &mut result,
            json!({"format":"incomplete"}),
        )
    }

    pub(crate) fn record(
        &self,
        target: Target,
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
        // A named report is stronger than a totals-only observation. A rerun
        // may gain identities (e.g. TAP instead of an aggregate reporter) but
        // never discard previously known names or change the observed count.
        let named_total = named.then(|| format!("total:{}", names.len()));
        let labels = if named {
            format!(
                "{:x}",
                Sha256::digest(json!([report["format"], names]).to_string())
            )
        } else {
            String::new()
        };
        let mut suite = Suite {
            check: target.check,
            cwd: target.cwd,
            command,
            revision: before.clone().unwrap_or_default(),
            names: coverage::fingerprint(&report).unwrap_or_else(|| labels.clone()),
        };
        let unavailable = result["sourceReadError"] == true;
        if unavailable {
            // A loader failure generates a file name instead of test case
            // identities. Preserve earlier obligations and require a fresh,
            // non-opaque successful run of the very same command.
            suite.names.clear();
            view.unreadable = Some(suite.clone());
        } else if view
            .unreadable
            .as_ref()
            .is_some_and(|s| s.same_command(&suite))
        {
            view.unreadable = None;
        }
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
            Some("tap" | "libtest" | "go" | "summary" | "node-events") => {
                passed.is_some_and(|n| n > 0)
            }
            Some("command") => result["truncated"] == false,
            Some("opaque") => {
                result["truncated"] == false
                    && result["readRetry"] != true
                    && !view.pending.iter().any(|s| s.check == suite.check)
            }
            _ => false,
        };
        let executed = stable
            && !unavailable
            && result["timedOut"] != true
            && result["aborted"] != true
            && result["exitCode"].is_i64()
            && !unavailable_check(result);
        view.inventories.retain(|prior| !prior.same_command(&suite));
        if report["format"] == "inventory"
            && executed
            && result["ok"] == true
            && result["exitCode"] == 0
        {
            // Old hosts persisted listings as opaque pending tests. Record the
            // new observation but issue no receipt and never displace a failure.
            if view.pending.iter().any(|s| s.same_command(&suite)) && view.inventories.len() < 64 {
                view.inventories.push(suite);
            }
            result["discovery"] = json!(true);
            return Ok(());
        }
        let failed_execution =
            executed && (result["exitCode"] != 0 || failed.is_some_and(|n| n > 0));
        if failed_execution && crate::terminal::review_test(&suite.command) {
            view.coverage.invalidate_failures(&suite, &report);
        }
        let success =
            executed && result["ok"] == true && result["exitCode"] == 0 && failed == Some(0);
        view.progress.observe(&suite, &report, executed, success);
        let observed = view
            .coverage
            .observe(&id, &suite, &report, &labels, success);
        let complete = executed
            && result["ok"] == true
            && result["exitCode"] == 0
            && supported
            && skipped == Some(0)
            && failed == Some(0);
        view.executed += usize::from(executed);
        // Only a fresh, complete, case-bound run can retire the paired
        // "not run" and file-name obligations. Other signatures still apply.
        let loader_recheck = complete
            && matches!(report["format"].as_str(), Some("tap" | "node-events"))
            && result["truncated"] == false
            && report["cases"]["passed"]
                .as_array()
                .is_some_and(|cases| !cases.is_empty() && Some(cases.len() as u64) == passed)
            && view
                .pending
                .iter()
                .any(|s| s.same_command(&suite) && s.names.is_empty() && s.revision.is_empty());
        let matches = |prior: &Suite| {
            prior.same_command(&suite)
                && (prior.revision.is_empty() || prior.revision == suite.revision)
                && (prior.names.is_empty()
                    || prior.names == suite.names
                    || prior.names == labels
                    || named_total.as_ref() == Some(&prior.names)
                    || loader_recheck
                        && prior.loader_files().is_some_and(|files| {
                            files.iter().all(|file| {
                                let digest = format!("{:x}", Sha256::digest(file.as_bytes()));
                                rows(&report["passedFileIds"])
                                    .iter()
                                    .any(|id| id == &digest)
                            })
                        }))
        };
        // A newer execution supersedes earlier receipts for this same
        // command. Never reuse a success after a later failure.
        let check = suite.check.clone();
        let prior = view.receipts.iter().find(|r| r.suite == suite);
        let discharged =
            complete && (view.pending.iter().any(matches) || prior.is_some_and(|r| r.discharged));
        let recovered = complete
            && (prior.is_some_and(|r| r.recovered)
                || view
                    .pending
                    .iter()
                    .any(|s| matches(s) && !s.names.is_empty()));
        view.receipts.retain(|r| !r.suite.same_command(&suite));
        view.failures.retain(|s| !s.same_command(&suite));
        if failed_execution
            && view.failures.len() < 64
            && self.can_record_failure(&suite, &report, result, failed)
        {
            view.failures.push(suite.clone());
        }
        let reusable = complete
            && named
            && !view.invalid
            && !discharged
            && result["truncated"] != true
            && suite.cwd.is_empty()
            && report.get("environment").is_none()
            && matches!(
                report["format"].as_str(),
                Some("node-events" | "tap" | "go" | "libtest")
            )
            && view.progress.has_complete(&suite);
        self.cache
            .observe(&suite, target.request, passed.filter(|_| reusable));
        if complete {
            if review_checksum(&suite.command).is_some() {
                view.bind_file(&suite.cwd, &suite.command, &suite.revision);
            }
            view.pending.retain(|s| !matches(s));
            if view.receipts.len() + view.pending.len() >= 64 {
                view.invalid = true;
            } else {
                view.receipts.push(Receipt {
                    id: id.clone(),
                    suite,
                    labels: named.then_some(labels),
                    recovered,
                    discharged,
                    completed: None,
                });
            }
        } else if let Some(existing) = view.pending.iter_mut().find(|s| {
            s.same_command(&suite)
                && s.names == suite.names
                && (s.revision.is_empty() || s.revision == suite.revision)
        }) {
            // Replace an inherited obligation with this observation rather
            // than queuing the exact same test again on every repair.
            existing.revision = suite.revision;
        } else if view.receipts.len() + view.pending.len() >= 64 {
            view.invalid = true;
        } else {
            view.pending.push(suite);
        }
        let reason = if unavailable {
            "SOURCE_UNREADABLE"
        } else if !stable {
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
        if observed {
            if report["caseFiles"].is_array() {
                result["verification"]["skippedFiles"] = report["caseFiles"].clone();
            }
            let mut pending = view.pending.clone();
            let mut receipts = view.receipts.clone();
            view.coverage.reconcile(&mut pending, &mut receipts);
            let remaining = pending.iter().filter(|s| s.check == check).count();
            let covered = !view.invalid
                && remaining == 0
                && receipts.iter().any(|r| r.id == id && r.recovered);
            result["verification"]["coverage"] = json!({"complete":covered,"remaining":remaining});
        }
        if complete && named && result["truncated"] != true {
            if let Some(receipt) = view.receipts.last_mut().filter(|r| r.id == id) {
                receipt.completed = target
                    .request
                    .map(|key| (key, result["verification"].clone()));
            }
        }
        Ok(())
    }

    pub(crate) async fn finish_review(
        &self,
        project: &Path,
        text: &str,
        live: &[PathBuf],
    ) -> Result<ProofView> {
        let mut view = self.state.lock().map_err(|_| "STATE")?.clone();
        if view.active {
            // Claims and saved obligations are never file capabilities. Intersect
            // with the grants at both ends of the review before any file I/O.
            let roots = view
                .pending
                .iter()
                .chain(view.receipts.iter().map(|r| &r.suite))
                .chain(&view.failures)
                .map(|s| s.cwd.clone())
                .chain(super::verdict::declared_roots(text));
            for cwd in roots.filter(|s| !folder(project, s).is_empty()) {
                view.linked.entry(cwd).or_default();
            }
            view.home = project.to_owned();
            view.invalid |= view.linked.len() > 64
                || !view.still_allowed(&self.linked_roots)
                || !view.still_allowed(live);
            if !view.invalid {
                view.invalid |= !view.primary.refresh(project).await?;
                for (cwd, workspace) in &mut view.linked {
                    view.invalid |= !workspace.refresh(Path::new(cwd)).await?;
                }
                // Recompute using only the latest observations, so later
                // failures invalidate even previously complete combinations.
                view.coverage
                    .reconcile(&mut view.pending, &mut view.receipts);
                view.invalid |= view.receipts.iter().any(|r| !view.current(&r.suite));
                if !view.invalid {
                    view.reconcile_inventories();
                }
            }
        }
        Ok(view)
    }
}
