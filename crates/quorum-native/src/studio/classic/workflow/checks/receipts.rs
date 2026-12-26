//! Receipt IDs belong to one review invocation and to the answer to a question
//! about its report. Obligations and fingerprints may cross into a correction,
//! never capabilities or raw test output.
mod cache;
pub(crate) use cache::ReviewCache;
mod coverage;
mod handover;
mod progress;
use super::before::{Before, Compared};
use super::declared::{Expected, Lost, call, runs, same_call, sealed};
use super::table::Outcome;
use super::tally::Tally;
use super::verdict::Check;
use super::*;
use crate::{
    source::hide_values,
    terminal::{checksum_digest, review_checksum},
    undo::{SourceState, verification_stamp},
};
pub(crate) use handover::{Handover, Offer, Ran, Unrun};
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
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
    ground: Ground,
    before: Option<Before>,
    expected: Expected,
    isolated: bool,
}

/// What a result is bound to. All files that count decide whether it still
/// holds, the whole checkout whether it can stand in for another execution.
#[derive(Clone)]
pub(crate) struct Stamp {
    revision: String,
    all: String,
    state: Option<Arc<SourceState>>,
}

impl Stamp {
    /// Everything that was checked counts, for example one file.
    pub(crate) fn exact(revision: String) -> Self {
        Self {
            all: revision.clone(),
            revision,
            state: None,
        }
    }

    /// The same files count, but the result speaks for an earlier checkout.
    pub(crate) fn measured_on(self, earlier: &Self) -> Self {
        Self {
            all: earlier.all.clone(),
            state: earlier.state.clone(),
            ..self
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    check: String,
    // Empty is always the current primary checkout, including after a repair.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    cwd: String,
    #[serde(serialize_with = "super::verdict::without_values")]
    command: String,
    // The store keeps no value of a password in a command. This tells such a
    // command from the same one with another value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call: Option<String>,
    revision: String,
    names: String,
}

impl Suite {
    /// One from the store. An earlier version kept the whole command.
    fn stored(row: &Value) -> Option<Self> {
        let mut suite: Self = serde_json::from_value(row.clone()).ok()?;
        suite.call = suite.call.or_else(|| sealed(&suite.command));
        Some(suite)
    }

    // New reviews cannot reuse a prior pass. Collapse identical obligations
    // only after removing the old checkout stamp. Corrections on the same
    // attempt keep their original stamps.
    fn pending(raw: &Value, correcting: bool) -> Option<Vec<Self>> {
        if raw.as_array()?.len() > 64 {
            return None;
        }
        let mut pending = Vec::new();
        for row in rows(raw) {
            let mut item = Self::stored(row)?;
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
        self.check == other.check && self.same_run(other)
    }

    fn same_run(&self, other: &Self) -> bool {
        self.cwd == other.cwd && self.name() == other.name()
    }

    /// Two commands with a value can have one text in the store. So the text is
    /// no name of them.
    fn name(&self) -> &str {
        self.call.as_deref().unwrap_or(&self.command)
    }

    fn calls(&self, command: &str) -> bool {
        self.name() == sealed(command).as_deref().unwrap_or(command)
    }

    /// Whether it could be this command. Nobody knows the value of one that was
    /// stored before the last restart.
    fn may_call(&self, command: &str) -> bool {
        self.calls(command) || self.call.is_some() && self.command == hide_values(command)
    }

    fn place(&self) -> [String; 2] {
        [self.cwd.clone(), self.command.clone()]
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

/// Who ran a check. See `handover` for everybody but the reviewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Origin {
    #[default]
    Reviewer,
    Host,
    /// An agent in its own shell, which the host cannot do again.
    Agent,
}

#[derive(Clone)]
pub(crate) struct Target {
    check: String,
    cwd: String,
    request: Option<[u8; 32]>,
    args: Value,
    // A repeated check keeps the ID that the reviewer already has.
    receipt: Option<String>,
    origin: Origin,
}

impl Target {
    pub(crate) fn root<'a>(&'a self, primary: &'a Path) -> &'a Path {
        if self.cwd.is_empty() {
            primary
        } else {
            Path::new(&self.cwd)
        }
    }

    pub(crate) fn args(&self) -> &Value {
        &self.args
    }

    pub(crate) fn command(&self) -> Option<&str> {
        self.args["command"].as_str()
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

// The last execution of a command: the checkout it left, how to repeat it and
// what it reported.
#[derive(Clone)]
struct Execution {
    id: String,
    after: Option<Stamp>,
    args: Value,
    failed: bool,
    tally: Tally,
}

impl Execution {
    fn left(&self, all: &str) -> bool {
        self.after.as_ref().is_some_and(|after| after.all == all)
    }

    fn left_same_files(&self, now: &Stamp) -> bool {
        let after = self.after.as_ref();
        after.is_some_and(|after| after.revision == now.revision)
    }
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
    // How the report calls the folders of this review, and their own names.
    folders: BTreeMap<String, String>,
    primary: Workspace,
    linked: BTreeMap<String, Workspace>,
    executions: BTreeMap<[String; 3], Execution>,
    // The last result of every command in its folder.
    latest: BTreeMap<[String; 2], Tally>,
    // Files that moved while or after a check ran, so it ran once more.
    repeated: BTreeSet<String>,
    // Notes, logs and the like that may move on. A check has passed again after
    // they moved, so they have no influence on it.
    noise: BTreeSet<String>,
    // Existing files that a command of the reviewer changed.
    edited: BTreeSet<String>,
    // The checkout around such a command could not be read.
    blind: bool,
    unsettled: bool,
    // Files that somebody saved after an agent had run a check.
    expired: BTreeSet<String>,
    // A correction asks for one result per check. Otherwise one result proves
    // every check that needs the same command.
    targeted: bool,
    unrun: Option<Unrun>,
    // Checks that the project had before the run and does not have any more.
    lost: Lost,
    // The command that the reviewer may run in its own shell, and the ID that
    // its result will have.
    reserved: Option<[String; 2]>,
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

    async fn refresh(&mut self, root: &Path, current: Option<String>) -> Result<bool> {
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

/// Whether the end of one command says something about another one. What failed
/// before the run excuses only the very same call.
fn speaks_for(outcome: Outcome, ran: &str, command: &str) -> bool {
    match outcome {
        Outcome::Old => same_call(ran, command),
        _ => runs(ran, command),
    }
}

impl ProofView {
    // Where the last execution of a command is kept.
    fn slot(&self, suite: &Suite) -> [String; 3] {
        let check = if self.targeted { &suite.check } else { "" };
        [check, &suite.cwd, &suite.command].map(str::to_owned)
    }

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
    pub(crate) fn statistics(&self, run: &Value, step: &Value, judgement: &Judgement) -> Value {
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
            let outcome = match &judgement.outcome {
                ReviewOutcome::Pass => (!judgement.untested(id)).then_some(true),
                _ if judgement.unproven.iter().any(|claimed| claimed == id) => None,
                ReviewOutcome::Fix(d) | ReviewOutcome::Partial(d) => find(&d["checks"]),
                _ => find(&judgement.report["checks"]),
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

    /// The same observations, named by the whole checkout they were made on.
    /// A later run of the room compares its starting point with them.
    pub(crate) fn indexed_progress(&self) -> Value {
        self.progress.indexed(self)
    }

    /// Files that moved while or after a check ran, so it ran once more.
    pub(crate) fn repeated_for(&self) -> &BTreeSet<String> {
        &self.repeated
    }

    /// A command failed, and nothing has passed since.
    pub(crate) fn failing(&self) -> bool {
        self.executions.values().any(|last| last.failed)
    }

    /// The host has a result with failures from before the run, and every other
    /// one is a full pass.
    pub(super) fn only_old_failures(&self) -> bool {
        let is = |outcome| move |(_, tally): (&str, &Tally)| tally.compared.outcome == outcome;
        let good = |(command, tally)| {
            is(Outcome::Old)((command, tally))
                || is(Outcome::Passed)((command, tally)) && !tally.left_out()
        };
        !self.invalid
            && !self.failing()
            && self.results().any(is(Outcome::Old))
            && self.results().all(good)
    }

    /// The tests that failed before the run and still do, if the host has seen
    /// no other failure.
    pub(super) fn old_failures(&self) -> BTreeSet<&str> {
        let results = self.results().filter(|_| self.only_old_failures());
        let tests = results.flat_map(|(_, tally)| &tally.compared.old_failures);
        tests.map(String::as_str).collect()
    }

    /// The results of a check of the project, wherever it stands in the command.
    pub(super) fn results_of<'a>(&'a self, check: &'a str) -> impl Iterator<Item = &'a Tally> {
        let own = self.results_here().filter(move |(ran, _)| runs(ran, check));
        own.map(|(_, tally)| tally)
    }

    /// The last result of every command that ran in the project itself.
    pub(super) fn results_here(&self) -> impl Iterator<Item = (&str, &Tally)> {
        let here = self.latest.iter().filter(|([cwd, _], _)| cwd.is_empty());
        here.map(|([_, command], tally)| (command.as_str(), tally))
    }

    /// The other commands that did not start in a private copy. One of them needs
    /// no word if its check ran by the other name of Python.
    pub(super) fn unstarted(&self) -> BTreeSet<&String> {
        let here = self.latest.iter().filter(|([cwd, _], _)| cwd.is_empty());
        let absent = here.filter(|(_, tally)| tally.compared.absent());
        let absent = absent.map(|([_, command], _)| command);
        absent.filter(|command| !self.ran(command)).collect()
    }

    /// Whether this command came to an end in the project itself.
    pub(super) fn ran(&self, command: &str) -> bool {
        let plain = |command: &str| command.replacen("python3", "python", 1);
        let mut ended = self.results_here().filter(|(_, tally)| tally.executed);
        ended.any(|(ran, tally)| speaks_for(tally.compared.outcome, &plain(ran), &plain(command)))
    }

    /// The same for the name of a call.
    pub(super) fn ran_call(&self, name: &str) -> bool {
        let mut ended = self.results_here().filter(|(_, tally)| tally.executed);
        ended.any(|(ran, _)| call(ran).is_some_and(|call| call == name))
    }

    /// A command in the project itself that this item still waits for.
    pub(super) fn open_command(&self, check: &str) -> Option<&str> {
        let mut pending = self.pending.iter().filter(|suite| suite.cwd.is_empty());
        let open = pending.find(|suite| suite.check == check)?;
        Some(&open.command)
    }

    /// The commands that these checks of a report rest on, by their results or by
    /// their names.
    pub(super) fn cited(&self, checks: &[Check]) -> BTreeSet<String> {
        let result = |command: &str, id: &str| {
            let mut last = self.executions.iter();
            last.any(|([_, cwd, ran], last)| cwd.is_empty() && ran == command && last.id == id)
        };
        let rests = |command: &&str, check: &Check| {
            let named = check.recheck_cwd.is_empty() && runs(command, &check.recheck_command);
            named || result(command, &check.verification_id)
        };
        let ran = self.results_here().map(|(command, _)| command);
        let cited = ran.filter(|command| checks.iter().any(|check| rests(command, check)));
        cited.map(str::to_owned).collect()
    }

    /// The files among these that the reviewer changed through a command.
    pub(crate) fn edited(&self, code: &BTreeSet<String>) -> BTreeSet<String> {
        if self.blind {
            return code.clone();
        }
        code.intersection(&self.edited).cloned().collect()
    }

    /// The result of a check changed together with a file.
    pub(crate) fn unsettled(&self) -> bool {
        self.unsettled
    }

    /// Files that somebody saved after an agent had run a check, so that its
    /// result does not count.
    pub(super) fn expired_for(&self) -> &BTreeSet<String> {
        &self.expired
    }

    // A correction needs results of its own. But some files still move by
    // themselves, and the project's own checks ended as they did. What did not
    // start is no result.
    fn take_over(&mut self, earlier: Self) {
        let checks = &earlier.lost.tests;
        let absent = earlier.unstarted();
        let own = earlier.latest.iter().filter(|([cwd, ran], _)| {
            cwd.is_empty() && (absent.contains(ran) || checks.iter().any(|test| runs(ran, test)))
        });
        self.latest = own
            .map(|(place, tally)| (place.clone(), tally.clone()))
            .collect();
        self.noise = earlier.noise;
        self.unrun = earlier.unrun;
        self.lost = earlier.lost;
    }

    /// The tests of the project, if the host did not run them.
    pub(super) fn unrun(&self) -> Option<&Unrun> {
        self.unrun.as_ref()
    }

    pub(super) fn lost(&self) -> &Lost {
        &self.lost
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

    /// The folder that a report means. Nothing if the host runs no check there.
    pub(super) fn folder(&self, name: &str) -> Option<&str> {
        match name {
            "" => Some(""),
            _ => self.folders.get(name).map(String::as_str),
        }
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
            // Nobody can run tests that the project does not have.
            let none = self.unrun().is_some_and(|unrun| unrun.command.is_empty());
            let none = none && check.recheck_cwd.is_empty();
            if none && project::starts_tests(&check.recheck_command) {
                continue;
            }
            if check.left_out() {
                // A declared path must have been resolved by the host. Never
                // silently run an unknown workspace's check in the primary.
                let Some(workspace) = self.workspace(&check.recheck_cwd) else {
                    continue;
                };
                let suite = Suite {
                    check: check.id.clone(),
                    cwd: check.recheck_cwd.clone(),
                    call: sealed(&check.recheck_command),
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
        self.failed_command(check).is_some()
    }

    /// The last command of this check that the host saw fail.
    pub(super) fn failed_command(&self, check: &str) -> Option<&str> {
        let mut failures = self.failures.iter().rev().filter(|_| !self.invalid);
        let failure = failures.find(|suite| suite.check == check && self.current(suite))?;
        Some(&failure.command)
    }

    /// The host saw a command fail that can speak for this check.
    pub(super) fn saw_failure(&self, check: &str) -> bool {
        self.failed(check)
            || !self.targeted && !self.invalid && self.failures.iter().any(|s| self.current(s))
    }

    // Older repairs did not retain per-case progress. A newly completed,
    // named suite on a different revision can establish a recovery for
    // that same check. A count, a cached pass or a missing row cannot.
    pub(crate) fn recovered_suite(&self, prior: &Value) -> bool {
        let Some(old) = Suite::stored(prior) else {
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
        let plan: Vec<_> = plan.iter().filter_map(Suite::stored).collect();
        self.active
            && !self.invalid
            && self.failures.iter().any(|suite| {
                if suite.check != check || !self.current(suite) {
                    return false;
                }
                let reserved = |old: &Suite| old.cwd == suite.cwd && old.may_call(&suite.command);
                if unpinned {
                    self.pending.contains(suite)
                        && crate::terminal::review_check(&suite.command)
                        && !crate::terminal::requests_inventory(&suite.command)
                        && !plan.iter().any(reserved)
                } else {
                    plan.iter().any(|old| old.same_command(suite))
                }
            })
    }

    pub(crate) fn confirms(&self, check: &str, id: &str, recovered: bool) -> bool {
        let bound = self
            .receipts
            .iter()
            .any(|r| r.suite.check == check && r.discharged);
        !self.missing(check)
            && self.receipts.iter().any(|r| {
                (!bound || r.discharged)
                    && r.id == id
                    && (r.suite.check == check || !bound && !self.targeted)
                    && self.current(&r.suite)
                    && (!recovered || r.recovered)
            })
    }

    /// The complete results on the current files that count for this check: the
    /// last ID of each command.
    pub(super) fn passes(&self, check: &str) -> BTreeMap<&str, &str> {
        let counting = self.receipts.iter();
        let counting = counting.filter(|r| self.confirms(check, &r.id, false));
        counting
            .map(|r| (r.suite.command.as_str(), r.id.as_str()))
            .collect()
    }

    /// What the last execution behind this complete result has shown.
    fn outcome(&self, receipt: &Receipt) -> Outcome {
        let last = self.executions.get(&self.slot(&receipt.suite));
        last.map_or(Outcome::Passed, |last| last.tally.compared.outcome)
    }

    fn answered_by(&self, receipt: &Receipt, command: &str, cwd: &str) -> bool {
        let Suite {
            command: ran,
            cwd: place,
            ..
        } = &receipt.suite;
        place == cwd && speaks_for(self.outcome(receipt), ran, command)
    }

    /// One name for the files that this review is about, if they were read.
    pub(super) fn revision(&self) -> Option<&str> {
        self.primary.revision.as_deref()
    }

    /// Whether this very call, as a command in its folder, has passed on the
    /// current files.
    pub(super) fn green(&self, call: impl Fn(&str, &str) -> bool) -> bool {
        let own = |r: &&Receipt| call(&r.suite.command, &r.suite.cwd);
        let mut own = self.receipts.iter().filter(own);
        !self.invalid && own.any(|r| self.current(&r.suite) && self.outcome(r) == Outcome::Passed)
    }

    /// Whether this check cites a result with old failures although it names
    /// another command than the one that ran.
    pub(super) fn cites_another(&self, check: &Check) -> bool {
        let (named, cwd) = (&check.recheck_command, &check.recheck_cwd);
        let cwd = self.folder(cwd).unwrap_or(cwd);
        let mut cited = self
            .receipts
            .iter()
            .filter(|r| r.id == check.verification_id);
        !named.is_empty()
            && cited.any(|r| self.outcome(r) == Outcome::Old && !self.answered_by(r, named, cwd))
    }

    /// The last of them for the whole command that this check names.
    pub(super) fn record(&self, check: &Check) -> Option<&str> {
        let same = |r: &&Receipt| self.answered_by(r, &check.recheck_command, &check.recheck_cwd);
        let mut known = self.receipts.iter().rev().filter(same);
        let known = known.find(|r| self.confirms(&check.id, &r.id, false));
        known.map(|r| r.id.as_str())
    }

    /// A complete result on the current files exists for this check.
    pub(super) fn proven(&self, check: &str) -> bool {
        self.receipts
            .iter()
            .any(|r| self.confirms(check, &r.id, false))
    }

    /// A complete result for this check in which only tests failed that had
    /// failed before the first edit. `speaks` chooses among the commands.
    fn excused_by(
        &self,
        check: &str,
        speaks: impl Fn(&Suite) -> bool,
    ) -> Option<(&str, &Compared)> {
        let receipts = self.receipts.iter().rev();
        receipts.filter(|r| speaks(&r.suite)).find_map(|receipt| {
            let compared = &self
                .executions
                .get(&self.slot(&receipt.suite))?
                .tally
                .compared;
            (compared.outcome == Outcome::Old && self.confirms(check, &receipt.id, false))
                .then_some((receipt.id.as_str(), compared))
        })
    }

    pub(super) fn excused(&self, check: &str) -> Option<(&str, &Compared)> {
        self.excused_by(check, |_| true)
    }

    /// The one that answers this item of a report: it names this very call. An
    /// item without a command has no answer, because nobody knows what it needs.
    pub(super) fn answers(&self, check: &Check) -> Option<(&str, &Compared)> {
        let (named, cwd) = (&check.recheck_command, &check.recheck_cwd);
        let cwd = self.folder(cwd).unwrap_or(cwd);
        self.excused_by(&check.id, |suite| {
            suite.cwd == cwd && same_call(&suite.command, named)
        })
    }

    /// Whether nobody can compare or use this result of the project's own check.
    /// The state of the run already says so. A copy that lacks something does
    /// the same to every other check.
    pub(super) fn useless(&self, id: &str) -> bool {
        self.executions.iter().any(|([_, cwd, command], last)| {
            let seen = &last.tally.compared;
            last.id == id && (seen.lacking || self.own(cwd, command) && seen.says_nothing())
        })
    }

    fn own(&self, cwd: &str, command: &str) -> bool {
        let mut tests = self.lost.tests.iter();
        cwd.is_empty() && tests.any(|test| super::declared::runs(command, test))
    }

    /// The last result of every command that ran.
    pub(super) fn results(&self) -> impl Iterator<Item = (&str, &Tally)> {
        let latest = self.latest.iter();
        latest.map(|([_, command], tally)| (command.as_str(), tally))
    }

    /// The commands that passed without a word about tests, a type check for
    /// example.
    pub(super) fn silent_passes(&self) -> impl Iterator<Item = &str> {
        let suites = self.receipts.iter().map(|receipt| &receipt.suite);
        let silent = suites.filter(|suite| {
            let last = self.executions.get(&self.slot(suite));
            last.is_some_and(|last| last.tally.total() == 0)
        });
        silent.map(|suite| suite.command.as_str())
    }

    /// The results that keep this check open.
    pub(super) fn open_results(&self, check: &str) -> impl Iterator<Item = &Tally> {
        self.pending
            .iter()
            .filter(move |suite| suite.check == check)
            .filter_map(|suite| self.executions.get(&self.slot(suite)))
            .map(|last| &last.tally)
    }

    /// Why the last result of this check is no pass, as far as the host has
    /// compared it with the time before the run.
    pub(super) fn settled(&self, check: &str) -> Option<String> {
        if self.invalid {
            return None;
        }
        let results = self.open_results(check).map(|tally| &tally.compared);
        let mut new = results.filter(|result| result.outcome == Outcome::New);
        new.find_map(Compared::reason)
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

#[cfg(test)]
impl ReviewProofs {
    /// The results so far, as if the project now had this revision.
    pub(super) fn view_at(&self, revision: &str) -> ProofView {
        let mut view = self.state.lock().unwrap().clone();
        view.primary.revision = Some(revision.into());
        view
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
        view.targeted = correction.is_some();
        let before = Before::of(run);
        let located = before.as_ref().is_some_and(Before::located);
        Self {
            cache: Default::default(),
            ids,
            correction,
            track_cases: located || run["automatic"] == true && run["requiresEdit"] == true,
            state: Arc::new(Mutex::new(view)),
            linked_roots: Vec::new(),
            ground: Ground::of(run),
            before,
            expected: Expected::of(run),
            isolated: run["isolated"] == true,
        }
    }

    /// The result beside the one from before the first edit. Another folder
    /// makes it a different check.
    fn compare(&self, suite: &Suite, origin: Origin, result: &Value, report: &Value) -> Compared {
        let here = suite.cwd.is_empty();
        let before = self.before.as_ref().filter(|_| here);
        let exit = result["exitCode"].as_i64();
        let missed = result["environment"].as_str();
        let mut compared = Compared::of(before, origin, &suite.command, exit, report)
            .without_program(before, report, missed)
            .within(here && self.isolated);
        compared.spares_skips |= here && self.expected.is_check(&suite.command);
        compared
    }

    /// The same results, also for a reviewer without a tool of the host.
    pub(crate) fn grounded(&self, run: &Value) -> Self {
        Self {
            ground: Ground::of(run),
            ..self.clone()
        }
    }

    /// Continue the review of an earlier turn: with all of its results if it
    /// only answers a question about its report, otherwise without any proof.
    pub(crate) fn resume(&mut self, run: &Value, step: &Value) {
        let Some(earlier) = self.cache.continued(run, step) else {
            return;
        };
        if question::open(run, step).is_some() {
            self.state = Arc::new(Mutex::new(earlier.view));
        } else if let Ok(mut view) = self.state.lock() {
            view.take_over(earlier.view);
        }
    }

    /// Edits in a linked repository are not recorded, so all of it counts.
    pub(crate) fn stamp(&self, target: &Target, state: &Arc<SourceState>) -> Stamp {
        if !target.cwd.is_empty() {
            return Stamp::exact(state.revision().to_owned());
        }
        Stamp {
            revision: self.ground.revision(state),
            all: state.revision().to_owned(),
            state: Some(state.clone()),
        }
    }

    /// What moved in the project between both moments, apart from files without
    /// influence. Each of them has had its repetition.
    pub(crate) fn changes(&self, before: &SourceState, now: &SourceState) -> Moved {
        let mut moved = Moved::between(&self.ground, before, now);
        if let Ok(view) = self.state.lock() {
            let written = self.ground.written();
            let explained = |path: &String| view.noise.contains(path) || written.contains(path);
            moved.incidental.retain(|path| !explained(path));
        }
        moved
    }

    /// Passed checks that ran before a file moved, one for each command, with
    /// the names of these files.
    pub(crate) fn outdated(&self, now: &SourceState) -> Vec<(Target, BTreeSet<String>)> {
        let Ok(view) = self.state.lock().map(|view| view.clone()) else {
            return Vec::new();
        };
        let mut commands = BTreeSet::new();
        let mut list = Vec::new();
        for receipt in view.receipts.iter().filter(|r| r.suite.cwd.is_empty()) {
            let Some(last) = view.executions.get(&view.slot(&receipt.suite)) else {
                continue;
            };
            let Some(state) = last.after.as_ref().and_then(|after| after.state.as_ref()) else {
                continue;
            };
            let moved = self.changes(state, now);
            let (origin, files) = match last.tally.by_agent {
                true => (Origin::Agent, moved.saved()),
                false => (Origin::Reviewer, moved.all()),
            };
            if !files.is_empty() && commands.insert(&receipt.suite.command) {
                let target = Target {
                    check: receipt.suite.check.clone(),
                    cwd: String::new(),
                    request: None,
                    args: last.args.clone(),
                    receipt: Some(receipt.id.clone()),
                    origin,
                };
                list.push((target, files));
            }
        }
        list
    }

    /// Forget what an agent ran before somebody saved a file. The host cannot
    /// repeat it.
    pub(crate) fn expire(&self, now: &SourceState) {
        let outdated = self.outdated(now);
        let Ok(mut view) = self.state.lock() else {
            return;
        };
        for (target, files) in outdated {
            let known = |r: &Receipt| target.receipt.as_ref() == Some(&r.id);
            let found = view.receipts.iter().position(known);
            let Some(at) = found.filter(|_| target.origin == Origin::Agent) else {
                continue;
            };
            let suite = view.receipts.remove(at).suite;
            let slot = view.slot(&suite);
            view.executions.remove(&slot);
            view.latest.remove(&suite.place());
            view.expired.extend(files);
        }
    }

    /// A check runs once more because of these files.
    pub(crate) fn note_repeat(&self, files: &BTreeSet<String>) {
        let files: Vec<_> = files.difference(self.ground.written()).cloned().collect();
        if let Ok(mut view) = self.state.lock() {
            view.repeated.extend(files.iter().cloned());
            view.noise.extend(files);
        }
    }

    /// Programs write some of these files again whenever they run.
    pub(crate) fn note_noise(&self, files: &BTreeSet<String>) {
        if let Ok(mut view) = self.state.lock() {
            let noise = files.iter().filter(|path| changes::output(path));
            view.noise.extend(noise.cloned());
        }
    }

    /// What moved while the host ran a command for the reviewer. None if the
    /// checkout around it could not be read.
    pub(crate) fn note_command(&self, moved: Option<&Moved>) {
        if let Ok(mut view) = self.state.lock() {
            match moved {
                Some(moved) => view.edited.extend(moved.code.iter().cloned()),
                None => view.blind = true,
            }
        }
        if let Some(moved) = moved {
            self.note_noise(&moved.incidental);
        }
    }

    pub(crate) fn note_unsettled(&self) {
        if let Ok(mut view) = self.state.lock() {
            view.unsettled = true;
        }
    }

    // Use the same case identities from the first automatic edit review
    // through its repairs. Never replace an explicitly selected reporter.
    pub(crate) fn needs_cases(&self, target: &Target) -> bool {
        let command = target.command().unwrap_or_default();
        if !crate::terminal::review_test(command) || crate::terminal::requests_inventory(command) {
            return false;
        }
        let mut words = command.split_ascii_whitespace();
        let runner = words.next();
        if runner == Some("go") {
            return self.before.is_some();
        }
        matches!(runner, Some("node" | "npm" | "pnpm" | "yarn"))
            && !words.any(|s| s.replace('_', "-").starts_with("--test-reporter"))
            && self.state.lock().is_ok_and(|view| {
                self.track_cases
                    || view.pending.iter().any(|p| {
                        p.check == target.check
                            && p.cwd == target.cwd
                            && (p.names.starts_with("cases:")
                                || p.names.starts_with("total:")
                                || p.calls(command) && p.loader_files().is_some()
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

    /// Nothing for the project itself, else the path of a linked repository.
    fn folder(&self, project: &Path, name: &str) -> Option<String> {
        let path = project.join(name.trim());
        if path == project {
            return Some(String::new());
        }
        let root = self.linked_roots.iter().find(|root| **root == path)?;
        root.to_str().map(str::to_owned)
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
        let cwd = match self.folder(project, args["cwd"].as_str().unwrap_or(".")) {
            Some(cwd) => cwd,
            None if test || self.targeted() => return Err("PERMISSION_REQUIRED"),
            None => return Ok(None),
        };
        if self.ids.is_empty() {
            return Ok(None);
        }
        let check = match args.get("checkId") {
            // One result proves every check that needs this command.
            None if self.ids.len() == 1 || !self.targeted() => self.ids[0].clone(),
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
                .any(|s| s.check == check && s.cwd == cwd && s.calls(&cmd));
            // A missing receipt can lack a recorded command. Never let that
            // ID be used to relabel a deferred suite. Supplemental case
            // coverage becomes available only after an observed skip.
            let reserved = plan
                .iter()
                .any(|s| s.check != check && s.cwd == cwd && s.may_call(&cmd));
            let pinned = plan.iter().any(|s| s.check == check);
            if view.invalid
                || !exact
                    && (reserved
                        || pinned && !(test && view.coverage.needs_supplement(&check, &cwd)))
            {
                return Err("PERMISSION_REQUIRED");
            }
        }
        Ok(Some(Target {
            check,
            cwd,
            request: self.request(args),
            args: args.clone(),
            receipt: None,
            origin: Origin::Reviewer,
        }))
    }

    // What makes two calls the same. A disposable DB has its own setup and
    // lifecycle. Include the host reporting mode even when the requester did
    // not specify a reporter.
    fn request(&self, args: &Value) -> Option<[u8; 32]> {
        let command = args["command"].as_str().unwrap_or_default().trim();
        if !crate::terminal::review_test(command)
            || args.get("testDatabase").is_some()
            || crate::terminal::requests_inventory(command)
        {
            return None;
        }
        let mut asked = args.clone();
        if let Some(fields) = asked.as_object_mut() {
            fields.shift_remove("checkId");
        }
        Some(Sha256::digest(json!([asked, self.track_cases]).to_string()).into())
    }

    pub(crate) fn reused(
        &self,
        target: &Target,
        stamp: Option<&Stamp>,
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
                && (!view.targeted || r.suite.check == target.check)
                && r.suite.cwd == target.cwd
                && r.suite.revision == stamp.revision
                && view
                    .executions
                    .get(&view.slot(&r.suite))
                    .is_some_and(|last| last.left(&stamp.all)))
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

    pub(crate) fn unexecuted(&self, target: Target, code: &str) -> Result<()> {
        // target() only admits known verification commands at approved roots.
        // Never serialize a tool error, arguments or database credentials.
        let mut result =
            json!({"command":target.command(),"ok":false,"timedOut":code == "TIMEOUT"});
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
        before: Option<Stamp>,
        after: Option<Stamp>,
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
            call: sealed(&command),
            command,
            revision: before
                .as_ref()
                .map(|s| s.revision.clone())
                .unwrap_or_default(),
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
        let copy = self.isolated && suite.cwd.is_empty();
        if let Some(missed) = result["environment"].as_str().filter(|_| copy) {
            result["environment"] = json!(crate::terminal::in_copy(missed));
        }
        let id = target.receipt.unwrap_or_else(uuid);
        let stable = before
            .as_ref()
            .zip(after.as_ref())
            .is_some_and(|(before, after)| before.revision == after.revision);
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
        let ended = stable
            && !unavailable
            && result["timedOut"] != true
            && result["aborted"] != true
            && result["exitCode"].is_i64();
        let executed = ended && !unavailable_check(result);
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
        let compared = if ended {
            self.compare(&suite, target.origin, result, &report)
        } else {
            Compared::default()
        };
        let outcome = compared.outcome;
        let old = outcome == Outcome::Old;
        let spared = compared.spares_skips && skipped.is_some_and(|n| n > 0);
        let red = executed && (result["exitCode"] != 0 || failed.is_some_and(|n| n > 0));
        if red && crate::terminal::review_test(&suite.command) {
            view.coverage.invalidate_failures(&suite, &report);
        }
        let success =
            executed && result["ok"] == true && result["exitCode"] == 0 && failed == Some(0);
        view.progress.observe(&suite, &report, executed, success);
        // These skipped tests need no other execution.
        let samples = success && !spared;
        let observed = view
            .coverage
            .observe(&id, &suite, &report, &labels, samples);
        let complete = executed && supported && (old || success) && (spared || skipped == Some(0));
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
        let shared = !view.targeted;
        let same = |prior: &Suite| prior.same_run(&suite) && (shared || prior.check == suite.check);
        let matches = |prior: &Suite| {
            same(prior)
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
        // A failure that is gone after somebody saved a file says nothing about
        // this run. Whoever changed that file may have changed the test.
        let slot = view.slot(&suite);
        let own = view.own(&suite.cwd, &suite.command);
        let tally = Tally {
            compared: compared.clone(),
            missed: result["environment"].as_str().map(str::to_owned),
            by_agent: target.origin == Origin::Agent,
            ..Tally::of(&report, executed, result["timedOut"] == true)
        };
        let flipped = view.executions.get(&slot).is_some_and(|last| {
            last.failed && !before.as_ref().is_some_and(|now| last.left_same_files(now))
        });
        view.unsettled |= complete && flipped;
        let all = after.as_ref().map(|after| after.all.clone());
        view.latest.insert(suite.place(), tally.clone());
        view.executions.insert(
            slot,
            Execution {
                id: id.clone(),
                after,
                args: target.args,
                failed: red && outcome == Outcome::New,
                tally,
            },
        );
        // Another check may already cite an earlier pass of this command. Keep
        // it as long as the command still passes.
        view.receipts
            .retain(|r| !r.suite.same_command(&suite) && (complete || !same(&r.suite)));
        view.failures
            .retain(|s| !s.same_command(&suite) && (!complete || !same(s)));
        if red
            && outcome == Outcome::New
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
            .observe(&suite, all, target.request, passed.filter(|_| reusable));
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
            existing.command = suite.command;
        } else if matches!(outcome, Outcome::Unclear | Outcome::Old)
            || target.origin != Origin::Reviewer && outcome != Outcome::New
            || compared.lacking
            || own && ended && compared.says_nothing()
        {
            // No other run of this command could say more.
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
        } else if complete {
            ""
        } else if skipped.is_some_and(|n| n > 0) && !red {
            "SKIPPED_TESTS"
        } else if red && outcome != Outcome::New {
            "NOT_COMPARABLE"
        } else {
            "CHECK_FAILED"
        };
        result["verification"] = json!({"id":id,"reason":reason,"passed":passed,"skipped":skipped,
            "failed":failed,"complete":complete,"recovered":recovered});
        if let Some(told) = compared.explained() {
            result["verification"]["beforeTheRun"] = told;
        }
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
        if complete && !old && named && result["truncated"] != true {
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
        // The project was busy when the review began.
        let unread = |view: &ProofView| !view.lost.unread.is_empty();
        if self.state.lock().is_ok_and(|view| unread(&view)) {
            self.miss(project).await;
        }
        let mut view = self.state.lock().map_err(|_| "STATE")?.clone();
        view.folders = super::report::declared(text)
            .filter_map(|name| Some((name.clone(), self.folder(project, &name)?)))
            .collect();
        if view.active || !view.receipts.is_empty() {
            // Claims and saved obligations are never file capabilities. Intersect
            // with the grants at both ends of the review before any file I/O.
            let declared = view.folders.values().filter(|_| view.active);
            let roots = view
                .pending
                .iter()
                .chain(view.receipts.iter().map(|r| &r.suite))
                .chain(&view.failures)
                .map(|s| s.cwd.clone())
                .chain(declared.cloned())
                .collect::<Vec<_>>();
            for cwd in roots.into_iter().filter(|s| !s.is_empty()) {
                view.linked.entry(cwd).or_default();
            }
            view.invalid |= view.linked.len() > 64
                || !view.still_allowed(&self.linked_roots)
                || !view.still_allowed(live);
            if !view.invalid {
                let now = SourceState::read(project).await.ok();
                let now = now.map(|state| self.ground.revision(&state));
                view.invalid |= !view.primary.refresh(project, now).await?;
                for (cwd, workspace) in &mut view.linked {
                    let root = Path::new(cwd);
                    let now = verification_stamp(root).await.ok();
                    view.invalid |= !workspace.refresh(root, now).await?;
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
