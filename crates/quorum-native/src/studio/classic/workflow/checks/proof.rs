//! What an ended review or project check proved, in the words of the result the
//! user reads. It explains the stored verdict. It never grants anything, and
//! texts of agents in it are data.
use super::before;
use super::changes::{Edits, only_documents};
use super::report::described;
use super::table::{Facts, Outcome, Row, decide};
use super::tally::{HIDDEN, Tally, list};
use super::verdict::{Check, UNRECORDED};
use super::*;
use crate::source;
use crate::terminal::{misses_unnamed, names_program};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[cfg(test)]
mod tests;

// The project's own check, wherever it is named as open.
const PROJECT_CHECK: &str = "project-check";
// What the reviews have left open. No other review speaks for it.
const LEFT_OPEN: &str = "left-open";
const TAKEN_OUT: &str = "검토자가 작업 전부터 실패한 테스트 때문이라고 본 항목: ";
const WITHDRAWN: &str = "검토자가 다시 확인하고 철회한 지적: ";
// Nobody was asked about it, so the defect can be gone as well.
const EARLIER: &str = "이전 검토에만 나온 지적: ";
const NO_TESTS_ALONE: &str = "자동으로 시작한 작업이라 테스트를 실행하지 않았습니다. 이 세션에서 직접 요청하면 테스트를 실행할 수 있습니다.";
const CHANGED: &str = "이번 작업에서 검사에 쓰이는 파일이 바뀌었습니다";
const RED: &str = "redChecks";
const DOUBTS: usize = 64;
const OPEN: usize = 8;
const NOTES: usize = 5;
const LABEL: usize = 160;
// A command in a sentence that has to fit into a label
const SAID: usize = 120;
const EVIDENCE: usize = 240;
const DETAIL: usize = 200;

/// One bounded line without the values of keys and passwords, or nothing if no
/// other words are left.
fn line(text: &str, max: usize) -> Option<String> {
    let plain = source::hide_values(text).replace(char::is_control, " ");
    let flat = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = flat.replace(source::HIDDEN, "");
    if !words.contains(char::is_alphanumeric) {
        return None;
    }
    if flat.chars().count() <= max {
        return Some(flat);
    }
    let cut: String = flat.chars().take(max - 1).collect();
    Some(cut + "…")
}

/// Without one of its words a command is another one.
fn whole(command: &str) -> String {
    let shown = line(command, LABEL).filter(|shown| !shown.contains(source::HIDDEN));
    shown.unwrap_or_default()
}

fn shown(command: &str) -> String {
    let command = whole(command);
    if command.is_empty() {
        HIDDEN.into()
    } else {
        command
    }
}

fn words(list: &[Value]) -> BTreeSet<String> {
    let words = list.iter().filter_map(Value::as_str);
    words.map(str::to_owned).collect()
}

fn item(id: &str, kind: &str, label: &str, evidence: &str, command: &str) -> Value {
    json!({
        "id":id, "kind":kind,
        "label":line(label, LABEL).unwrap_or_else(|| HIDDEN.into()),
        "evidence":line(evidence, EVIDENCE).unwrap_or_default(),
        "command":whole(command),
    })
}

// The first sentence names the defect, the whole text explains it.
fn defect(text: &str, index: usize) -> Value {
    let end = text
        .char_indices()
        .find(|(i, c)| {
            let rest = &text[i + c.len_utf8()..];
            *c == '\n' || ".!?".contains(*c) && rest.starts_with([' ', '\n'])
        })
        .map_or(text.len(), |(i, c)| i + c.len_utf8());
    let rest = if end < text.len() { text } else { "" };
    let id = format!("finding{}", index + 1);
    item(&id, "defect", &text[..end], rest, "")
}

/// Name a check by what the user asked for, or else by the step that did it.
fn named(run: &Value, id: &str, evidence: &str, command: &str) -> Value {
    let criterion = rows(&run["requirements"])
        .iter()
        .find(|r| r["id"] == id && r["legacy"] != true)
        .and_then(|r| r["criterion"].as_str());
    if let Some(label) = criterion {
        return item(id, "requirement", label, evidence, command);
    }
    let label = rows(&run["steps"])
        .iter()
        .find(|s| s["stepId"] == id && s["role"] == "work")
        .and_then(|s| s["title"].as_str())
        .filter(|title| !title.trim().is_empty());
    item(
        id,
        "check",
        label.unwrap_or("요청한 결과"),
        evidence,
        command,
    )
}

/// Defects first, then what the user asked for. One defect often fails several
/// checks with the same words, and steps that the host named itself only say
/// something on their own.
fn distinct(mut open: Vec<Value>) -> Vec<Value> {
    let rank = |v: &Value| match v["kind"].as_str() {
        Some("defect") => 0,
        Some("requirement") => 1,
        _ => 2,
    };
    open.sort_by_key(rank);
    let mut kept: Vec<Value> = Vec::new();
    for item in open {
        let said = &item["evidence"];
        let repeated = kept.iter().any(|v| {
            let same = *said != "" && (v["evidence"] == *said || v["label"] == *said);
            let project = item["id"] == PROJECT_CHECK && v["id"] == PROJECT_CHECK;
            v["command"] == item["command"] && (same || project)
        });
        let internal = item["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("repair"));
        let redundant = internal && !kept.is_empty();
        if !repeated && !redundant {
            kept.push(item);
        }
    }
    kept.truncate(OPEN);
    kept
}

/// Whether an open item says the same. The sentence about a check that nobody
/// measured can stand in front of the names of its tests, and an item that one
/// report took back can be open for another one.
fn repeats(note: &str, open: &[Value]) -> bool {
    // Three items share one line, so the words of each can end early.
    let mut kinds = [TAKEN_OUT, WITHDRAWN, EARLIER].into_iter();
    let item = kinds.find_map(|kind| note.strip_prefix(kind));
    let item = item.and_then(|said| line(said.trim_start().lines().next()?, 60));
    let item = item.as_deref().map(|said| said.trim_end_matches('…'));
    let part = item.or(Some(note).filter(|note| *note == before::UNMEASURED));
    let same = |said: &str| said == note || part.is_some_and(|part| said.contains(part));
    let mut said = open.iter().flat_map(|v| [&v["label"], &v["evidence"]]);
    said.any(|said| said.as_str().is_some_and(same))
}

fn tests(command: &str, tally: &Tally) -> Value {
    let source = if tally.by_agent { "agent" } else { "host" };
    let mut tests = json!({"command":whole(command),"passed":tally.passed.unwrap_or(0),
        "failed":tally.failed.unwrap_or(0),"skipped":tally.skipped.unwrap_or(0),"source":source});
    if tally.compared.outcome == Outcome::Old {
        tests["failedBefore"] = tests["failed"].clone();
        // The card says so beside the count.
        if tally.compared.in_copy {
            tests["inCopy"] = json!(true);
        }
    }
    tests
}

/// Without counts only the commands tell what was checked.
fn passes<'a>(commands: impl Iterator<Item = &'a str>) -> Option<String> {
    let commands: BTreeSet<_> = commands
        .map(whole)
        .filter(|text| !text.is_empty())
        .collect();
    (!commands.is_empty()).then(|| format!("{} 통과", list(&commands, 3)))
}

// The result that says most, and then the largest one.
fn main_result<'a>(
    results: impl Iterator<Item = (&'a str, &'a Tally)>,
) -> Option<(&'a str, &'a Tally)> {
    results
        .filter(|(_, tally)| tally.total() > 0)
        .max_by_key(|(_, tally)| (tally.compared.outcome, tally.total()))
}

// It takes a command to confirm this check.
fn takes_command(check: &Value) -> bool {
    check["basis"] == "command"
        || check["recheckCommand"].is_string()
        || check["status"] == "passed"
}

/// A check of the project beside its result in this run.
struct OwnCheck {
    command: String,
    outcome: Outcome,
    /// Why the result does not count.
    reason: String,
}

/// What keeps the result open although the reviewer has no objection.
struct Due {
    id: &'static str,
    cause: &'static str,
    command: String,
    /// In the list of the open points, below a title for the cause.
    said: String,
    /// The same in full sentences, for the whole result.
    told: String,
}

impl Due {
    fn item(&self) -> Value {
        let label = match self.id {
            PROJECT_CHECK => "프로젝트 검사",
            _ => "검토 항목",
        };
        item(self.id, "check", label, &self.said, &self.command)
    }
}

/// A follow-up or a schedule started this run, and nobody was there to let it run
/// tests. No repetition changes that.
pub(in super::super) fn started_by_itself(run: &Value) -> bool {
    run["followupId"].is_string() || run["automationId"].is_string()
}

/// The command of the settings and the tests that the project names.
fn own_checks(run: &Value, proofs: &ProofView) -> Vec<OwnCheck> {
    let chosen = run["verifyCommand"].as_str().into_iter();
    let named = proofs.lost().tests.iter().map(String::as_str);
    let mut checks: Vec<OwnCheck> = Vec::new();
    for command in chosen.chain(named) {
        if !checks
            .iter()
            .any(|one| declared::same(&one.command, command))
        {
            checks.push(own_check(run, proofs, command));
        }
    }
    for check in &mut checks {
        check.reason = once(proofs, &check.reason).to_owned();
    }
    // It ran as a step of another check that passed.
    let good = |command: &String| {
        let mut passed = checks
            .iter()
            .filter(|check| check.outcome == Outcome::Passed);
        passed.any(|check| check.command == *command)
    };
    let inside = proofs.lost().inside.iter().filter(|[outer, _]| good(outer));
    let ran: Vec<_> = inside.map(|[_, inner]| inner).collect();
    checks.retain(|check| check.outcome != Outcome::Unusable || !ran.contains(&&check.command));
    // Nobody knows what a good result means if the project was not read.
    checks.retain(|check| !proofs.lost().blind() || check.outcome == Outcome::New);
    checks
}

/// A card says once that a program is missing, with its name if any result has
/// one.
fn once<'a>(proofs: &ProofView, text: &'a str) -> &'a str {
    let mut missed = proofs
        .results()
        .filter_map(|(_, tally)| tally.missed.as_deref());
    match misses_unnamed(text) && missed.any(names_program) {
        true => "",
        false => text,
    }
}

fn own_check(run: &Value, proofs: &ProofView, command: &str) -> OwnCheck {
    let stored = &run["verification"];
    let gate = stored["runId"] == run["id"] && stored["command"] == command;
    let gate = gate.then(|| serde_json::from_value(stored["outcome"].clone()).ok());
    let results: Vec<_> = proofs.results_of(command).collect();
    let outcomes = results.iter().map(|tally| tally.compared.outcome);
    let outcome = outcomes.chain(gate.flatten()).max().unwrap_or_default();
    let known = proofs.unrun().filter(|unrun| unrun.command == command);
    let known = known.and_then(|unrun| Some(unrun.hindrance.as_ref()?.reason.clone()));
    let said = stored["detail"].as_str().filter(|_| gate.is_some());
    let results = results.iter();
    let mut results = results.filter(|tally| tally.compared.outcome == outcome);
    let reason = results.find_map(|tally| tally.told());
    let alone = outcome == Outcome::Unusable && started_by_itself(run);
    let reason = reason.or(known).or(said.map(str::to_owned));
    OwnCheck {
        command: command.to_owned(),
        outcome,
        reason: reason
            .or(alone.then(|| NO_TESTS_ALONE.into()))
            .unwrap_or_default(),
    }
}

/// A run gets the ID of its next attempt. The attempt goes on with the same
/// change, so the red commands stay open in it, unless somebody took the change
/// back. A good test counts beside an item with an unknown ID from then on.
pub(crate) fn renew(run: &mut Value, id: Value) {
    let back = run["error"] == "RESTORED";
    let earlier = std::mem::replace(&mut run["id"], id.clone());
    let red = run.get_mut(RED).filter(|_| !back);
    if let Some(red) = red.filter(|red| red["runId"] == earlier) {
        red["runId"] = id;
        let reported = red["reported"].as_array_mut().into_iter().flatten();
        for doubt in reported.filter_map(Value::as_object_mut) {
            doubt.shift_remove("stray");
        }
    }
}

/// What the reviews of this run have left open, if the host wrote that down.
fn kept<T: DeserializeOwned + Default>(run: &Value, key: &str) -> T {
    let kept = Some(&run[RED]).filter(|kept| kept["runId"] == run["id"]);
    let kept = kept.and_then(|kept| serde_json::from_value(kept[key].clone()).ok());
    kept.unwrap_or_default()
}

/// An item that a report of this run left open, or a defect that it found. That
/// one has no ID and no command, and it only stays in mind for the notes.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Doubt {
    id: String,
    /// The first line of its evidence.
    said: String,
    command: String,
    cwd: String,
    /// A digest of the whole command, for the text of a long one is cut and one
    /// with a password has none.
    #[serde(default)]
    call: String,
    /// None of the required checks has its ID.
    #[serde(default)]
    stray: bool,
    /// How many steps are known to have changed files. After another one it is
    /// another change.
    #[serde(default)]
    edits: usize,
    /// The same for the steps that left no list, as in a private copy. Then the
    /// files tell whether it is another change.
    #[serde(default)]
    unknown: usize,
    #[serde(default)]
    revision: Option<String>,
}

impl Doubt {
    pub(super) fn of(check: &Check, proofs: &ProofView) -> Self {
        let (command, cwd) = (&check.recheck_command, &check.recheck_cwd);
        let said = described(&check.evidence).unwrap_or_default();
        let named = line(command, SAID).filter(|named| !named.contains(source::HIDDEN));
        let said = match check.status == "passed" {
            // Its sentence says that all is well.
            true => match named {
                // An earlier review may have seen it pass on the same files.
                Some(command) => format!(
                    "검토자가 {command} 검사를 통과로 보고했지만 근거는 다른 검사의 결과입니다"
                ),
                None => "검토자가 통과로 보고한 검사의 근거가 다른 검사의 결과입니다".into(),
            },
            false => said,
        };
        Self {
            id: check.id.clone(),
            command: whole(command),
            cwd: proofs.folder(cwd).unwrap_or(cwd).to_owned(),
            call: declared::call(command).unwrap_or_default(),
            ..Self::found(&said)
        }
    }

    pub(super) fn found(said: &str) -> Self {
        let said = said.trim_start().lines().next();
        Self {
            said: said.and_then(|said| line(said, LABEL)).unwrap_or_default(),
            ..Self::default()
        }
    }

    pub(super) fn stray(check: &Check, proofs: &ProofView) -> Self {
        Self {
            stray: true,
            ..Self::of(check, proofs)
        }
    }

    fn is_same(&self, old: &Self) -> bool {
        let item =
            |doubt: &Self| [&doubt.id, &doubt.command, &doubt.call, &doubt.cwd].map(String::clone);
        item(self) == item(old) && (!self.id.is_empty() || self.said == old.said)
    }

    /// Whether it waits for this very call. One from an earlier version has only
    /// the text.
    fn waits_for(&self, command: &str, cwd: &str) -> bool {
        self.cwd == cwd
            && match self.call.as_str() {
                "" => declared::same_call(command, &self.command),
                call => declared::call(command).is_some_and(|ran| ran == call),
            }
    }
}

/// What the run keeps of its reports under this key as long as nobody changes a
/// file, and these new ones.
fn since_edit(run: &Value, proofs: &ProofView, key: &str, new: &[Doubt]) -> Vec<Doubt> {
    let steps = rows(&run["steps"]).iter();
    let steps = steps.filter(|step| step["write"] == true && step["status"] != "waiting");
    let edited: Vec<_> = steps.map(|step| step["editedFiles"].as_array()).collect();
    let unknown = edited.iter().filter(|files| files.is_none()).count();
    let edited = edited.into_iter().flatten();
    let edits = edited.filter(|files| !files.is_empty()).count();
    let revision = proofs.revision().map(str::to_owned);
    let mut doubts: Vec<Doubt> = kept(run, key);
    doubts.retain(|doubt| {
        let both = doubt.revision.is_some() && revision.is_some();
        let moved = both && doubt.revision != revision && unknown > doubt.unknown;
        doubt.edits == edits && !moved
    });
    for new in new {
        if doubts.len() < DOUBTS && !doubts.iter().any(|old| new.is_same(old)) {
            doubts.push(Doubt {
                edits,
                unknown,
                revision: revision.clone(),
                ..new.clone()
            });
        }
    }
    doubts
}

/// What the reports about this change left open. Only a full pass of the command
/// that the item named settles it, and never an old failure or a look at the code.
fn doubts(run: &Value, proofs: &ProofView, judgement: &Judgement) -> Vec<Doubt> {
    let mut doubts = since_edit(run, proofs, "reported", &judgement.doubts);
    let open = |id: &str| {
        let mut checks = rows(&judgement.report["checks"]).iter();
        checks.any(|check| check["id"] == id && check["status"] != "passed")
    };
    let green = |doubt: &Doubt| proofs.green(|command, cwd| doubt.waits_for(command, cwd));
    doubts.retain(|doubt| open(&doubt.id) || !green(doubt));
    doubts
}

/// The defects that the reports about this change named. The user can change a
/// file as well, and then nobody took them back.
fn findings(run: &Value, proofs: &ProofView, judgement: &Judgement) -> Vec<Doubt> {
    let found = rows(&judgement.report["findings"]).iter();
    let found = found.filter_map(|finding| finding["evidence"].as_str());
    let found: Vec<_> = found.map(Doubt::found).collect();
    let mut findings = since_edit(run, proofs, "findings", &found);
    let now = proofs.revision();
    let other = |then: &str| now.is_some_and(|now| now != then);
    findings.retain(|finding| !finding.revision.as_deref().is_some_and(other));
    findings
}

/// Commands that the run keeps by their text. A long one is cut there and one
/// with a password misses it, so the name of such a call stands beside it.
#[derive(Default)]
struct Commands {
    /// With the reason why there is no result that counts.
    texts: BTreeMap<String, String>,
    calls: BTreeMap<String, String>,
}

impl Commands {
    /// An earlier version kept the values as well.
    fn kept(run: &Value, texts: BTreeMap<String, String>, calls: &str) -> Self {
        let mut commands = Self {
            calls: kept(run, calls),
            ..Self::default()
        };
        for (command, reason) in texts {
            commands.add(source::hide_values(&command), &command, reason);
        }
        commands
    }

    fn add(&mut self, text: String, command: &str, reason: String) {
        if !text.split_whitespace().eq(command.split_whitespace()) {
            let call = declared::call(command);
            self.calls.extend(call.map(|call| (call, text.clone())));
        }
        self.texts.entry(text).or_insert(reason);
    }

    /// Drop those that have ended. One text can stand for several calls.
    fn end(&mut self, text: impl Fn(&str) -> bool, call: impl Fn(&str) -> bool) {
        let named: BTreeSet<_> = self.calls.values().cloned().collect();
        self.calls.retain(|name, _| !call(name));
        let left: BTreeSet<_> = self.calls.values().collect();
        let open = |one: &String| !text(one) && (left.contains(one) || !named.contains(one));
        self.texts.retain(|one, _| open(one));
        self.calls.retain(|_, one| self.texts.contains_key(one));
    }
}

/// The commands without any result. The card only names them.
fn unstarted(run: &Value, proofs: &ProofView) -> Commands {
    let left: BTreeSet<String> = kept(run, "unstarted");
    let left = left.into_iter().map(|command| (command, String::new()));
    let mut left = Commands::kept(run, left.collect(), "unstartedCalls");
    for command in proofs.unstarted() {
        left.add(source::hide_values(command), command, String::new());
    }
    left.end(|text| proofs.ran(text), |call| proofs.ran_call(call));
    left
}

/// The commands whose last result in this run was red and that nobody can
/// compare, each with the reason. The next review does not have to run them
/// again, so the run keeps them. One that did not start only counts if the
/// report rests on it, and it is no answer to an earlier result.
fn red(run: &Value, proofs: &ProofView, cited: &BTreeSet<String>) -> Commands {
    let mut red = Commands::kept(run, kept(run, "checks"), "calls");
    for (command, tally) in proofs.results_here() {
        let absent = tally.compared.absent();
        if !absent {
            let call = declared::call(command);
            red.end(|text| text == command, |name| call.as_deref() == Some(name));
        }
        if tally.compared.red() || absent && cited.contains(command) {
            let told = tally.told().unwrap_or_default();
            red.add(source::hide_values(command), command, told);
        }
    }
    red
}

/// The row of the table for this run. None if there is nothing to decide: the
/// run was not meant to edit, or its plan goes on.
fn row(
    run: &Value,
    proofs: &ProofView,
    checks: &[OwnCheck],
    [red, open, stray]: [bool; 3],
) -> Option<Row> {
    let lost = proofs.lost();
    let edits = Edits::of(run);
    let edited = run["requiresEdit"] == true || edits.partial || !edits.files.is_empty();
    (lost.looked && edited).then(|| {
        decide(&Facts {
            documents: only_documents(run),
            missing: !lost.missing.is_empty(),
            changed: !lost.changed.is_empty(),
            unread: !lost.unread.is_empty(),
            red,
            open,
            stray,
            checks: checks.iter().map(|check| check.outcome).collect(),
        })
    })
}

/// Whether this run is done without a test: it changed only documents, or its
/// project has none.
pub(super) fn needs_no_test(run: &Value, proofs: &ProofView) -> bool {
    let red = !red(run, proofs, &BTreeSet::new()).texts.is_empty();
    let row = row(run, proofs, &own_checks(run, proofs), [red, false, false]);
    matches!(row, Some(Row::Documents | Row::NoCheck))
}

struct Review<'a> {
    room: &'a Value,
    run: &'a Value,
    index: usize,
    step: &'a Value,
    judgement: &'a Judgement,
    proofs: &'a ProofView,
    red: Commands,
    unstarted: Commands,
    doubts: Vec<Doubt>,
    findings: Vec<Doubt>,
}

impl Review<'_> {
    // What somebody should have seen on the screen and nobody has.
    fn unseen(&self) -> impl Iterator<Item = &Value> {
        let looks = rows(&self.step["browserProof"]["checks"]).iter();
        looks.filter(|look| look["status"] != "observed")
    }

    // Without a look at the screen a pass is only a claim. The host knows why no
    // page was open, and a reviewer that had one knows why it saw nothing.
    fn unless_seen(&self, check: &Value) -> Option<Value> {
        let look = self.unseen().find(|look| look["id"] == check["id"])?;
        let evidence = match check["status"].as_str() {
            Some("failed") => return None,
            Some("not_run") if look["opened"] == true => check["evidence"].clone(),
            _ => json!(screen::unseen(self.room, self.run, self.index, look)),
        };
        let id = &check["id"];
        Some(json!({"id":id,"status":"not_run","basis":"inspection","evidence":evidence}))
    }

    // Failures, and checks that nobody has confirmed.
    fn checks(&self) -> (Vec<Value>, Vec<Value>) {
        let unproven = &self.judgement.unproven;
        let mut failed = Vec::new();
        let mut missing = Vec::new();
        for check in rows(&self.judgement.report["checks"]) {
            let id = check["id"].as_str().unwrap_or_default();
            let mut check = self.unless_seen(check).unwrap_or_else(|| check.clone());
            let broken = check["status"] != "failed" && self.proofs.failed(id);
            if check["status"] == "passed" {
                let evidence = if broken {
                    "통과했다는 보고와 달리 Quorum이 실행한 검사는 실패했습니다."
                } else if unproven.iter().any(|claimed| claimed == id) || self.proofs.missing(id) {
                    UNRECORDED
                } else {
                    continue;
                };
                check["evidence"] = json!(evidence);
            }
            if broken {
                check["status"] = json!("failed");
                check["basis"] = json!("command");
            }
            // The names of the host say more than the words of a reviewer.
            if let Some(reason) = self.proofs.open_results(id).find_map(Tally::reason) {
                let said = check["evidence"].as_str().unwrap_or_default();
                check["evidence"] = match check["status"] == "failed" && !said.is_empty() {
                    true => json!(format!("{reason} · {said}")),
                    false => json!(reason),
                };
            }
            if check["status"] == "failed" {
                failed.push(check);
            } else {
                let unnamed = check["recheckCommand"].is_null() && takes_command(&check);
                if let Some(command) = self.proofs.open_command(id).filter(|_| unnamed) {
                    check["recheckCommand"] = json!(command);
                }
                missing.push(check);
            }
        }
        (failed, missing)
    }

    // Why nobody could confirm these checks, which take a command.
    fn no_command(&self, missing: &[Value]) -> &'static str {
        let active = self.proofs.active;
        // The project has no tests, but the reviewer knows another command.
        let named = |check: &Value| {
            let command = check["recheckCommand"].as_str().unwrap_or_default();
            !command.is_empty() && !project::starts_tests(command)
        };
        let unrun = self.proofs.unrun();
        let unrun = unrun.filter(|unrun| !unrun.command.is_empty() || !missing.iter().any(named));
        let hindrance = unrun.and_then(|unrun| unrun.hindrance.as_ref());
        let untried = hindrance.is_none_or(|hindrance| hindrance.untried);
        if !active && untried && test_permission(self.room, self.run) == Some(false) {
            return "permission_tests";
        }
        let any = |says: fn(&Tally) -> bool| self.proofs.results().any(|(_, tally)| says(tally));
        let doubtful = |t: &Tally| t.left_out() || t.compared.outcome == Outcome::Unclear;
        if any(|tally| tally.timed_out) {
            "timeout"
        } else if self.proofs.failing() || any(doubtful) {
            "check_failed"
        } else if let Some(hindrance) = hindrance {
            hindrance.cause
        } else if !active || any(|tally| !tally.executed) {
            "tests_unavailable"
        } else {
            "report_incomplete"
        }
    }

    // Nobody may say that a project has no tests while a file is unread.
    fn unread(&self) -> Option<String> {
        let unread = &self.proofs.lost().unread;
        (!unread.is_empty()).then(|| {
            let names = list(unread, 3);
            format!("읽지 못한 항목이 있어 어떤 테스트가 있는지 모두 알 수 없습니다: {names}")
        })
    }

    /// What this row leaves open, in the words for the user.
    fn due(&self, row: Option<Row>, checks: &[OwnCheck]) -> Vec<Due> {
        let first = |outcome| checks.iter().find(|check| check.outcome == outcome);
        let due = |cause, command: &str, said: &str, told: String| Due {
            id: PROJECT_CHECK,
            cause,
            command: command.to_owned(),
            said: said.to_owned(),
            told,
        };
        match row {
            Some(Row::Missing) => {
                let missing = self.proofs.lost().missing.iter();
                let missing = missing.map(|command| {
                    let told = format!("작업 전에 있던 프로젝트 검사({command})를 더는 찾을 수 없어 결과를 확인하지 못했습니다. 의도한 변경인지 확인해 주세요.");
                    let said = "작업 전에 있던 이 검사를 더는 찾을 수 없습니다. 의도한 변경인지 확인해 주세요.";
                    due("tests_unavailable", command, said, told)
                });
                missing.collect()
            }
            Some(Row::NoResult) => {
                // Beside a good check it is the red one that leaves the run open.
                let good = checks.iter().any(|check| check.outcome >= Outcome::Passed);
                let own = first(Outcome::Unusable).filter(|_| !good);
                let own = own.map(|check| (&check.command, &check.reason));
                match own.or_else(|| self.red.texts.iter().next()) {
                    Some((command, reason)) => {
                        let (cause, told) = self.no_result(command, reason);
                        vec![due(cause, command, reason, told)]
                    }
                    None => {
                        let told = self.unread().unwrap_or_default();
                        vec![due("tests_unread", "", &told.clone(), told)]
                    }
                }
            }
            Some(row @ (Row::Broken | Row::Unclear)) => {
                let new = row == Row::Broken;
                let check = first(if new { Outcome::New } else { Outcome::Unclear });
                let due = check.map(|check| {
                    let OwnCheck {
                        command, reason, ..
                    } = check;
                    let said = match reason.as_str() {
                        "" => "검사가 통과하지 못했습니다.",
                        reason => reason,
                    };
                    due("check_failed", command, said, said.to_owned())
                });
                due.into_iter().collect()
            }
            Some(Row::Changed) => {
                let good = checks
                    .iter()
                    .filter(|check| matches!(check.outcome, Outcome::Passed | Outcome::Old));
                let Some(check) = good.max_by_key(|check| check.outcome) else {
                    return Vec::new();
                };
                let results = self.proofs.results_of(&check.command);
                let tally = results.max_by_key(|tally| (tally.compared.outcome, tally.total()));
                let count = |n: Option<u64>| n.filter(|n| *n > 0);
                let passed = tally.and_then(|tally| count(tally.passed));
                let old = tally.and_then(|tally| count(tally.failed));
                let place = tally.map_or("", |tally| tally.compared.place());
                let good = match (passed, old) {
                    (Some(passed), Some(old)) => format!(
                        "테스트 {passed}개가 통과했고, {place}작업 전부터 실패한 테스트 {old}개만 남았습니다."
                    ),
                    (Some(passed), None) => format!("테스트 {passed}개가 통과했습니다."),
                    (None, Some(old)) => {
                        format!("{place}작업 전부터 실패한 테스트 {old}개만 남았습니다.")
                    }
                    (None, None) => format!("{}가 통과했습니다.", check.command),
                };
                let files = list(&self.proofs.lost().changed, 3);
                let told = format!("{good} {CHANGED}: {files}");
                // The line with the counts stands below it, see `prove`.
                let counted = main_result(self.proofs.results());
                let said = match counted.is_some_and(|(ran, _)| ran == check.command) {
                    true => format!("{CHANGED}: {files}"),
                    false => told.clone(),
                };
                vec![due("check_changed", &check.command, &said, told)]
            }
            // A review that did not pass names its own items.
            Some(Row::LeftOpen) if self.passes() => {
                vec![self.left_open(first(Outcome::Old).is_some())]
            }
            _ => Vec::new(),
        }
    }

    fn passes(&self) -> bool {
        matches!(self.judgement.outcome, ReviewOutcome::Pass)
    }

    /// The items that pass now although nothing has settled them. Without an old
    /// failure that is only one with an unknown ID.
    fn left_open(&self, old: bool) -> Due {
        let doubts = || self.doubts.iter().filter(|doubt| old || doubt.stray);
        let mut left: Vec<String> = Vec::new();
        for doubt in doubts() {
            let label = &named(self.run, &doubt.id, "", "")["label"];
            let words = match doubt.said.as_str() {
                "" => label.as_str().unwrap_or_default(),
                said => said,
            };
            if !left.iter().any(|said| said == words) {
                left.push(words.to_owned());
            }
        }
        let more = match left.len() {
            0..=3 => String::new(),
            all => format!(" 외 {}개", all - 3),
        };
        left.truncate(3);
        // The sentence around them has to fit, too.
        let most = LABEL.min((EVIDENCE - 60) / left.len().max(1));
        let left: Vec<_> = left.iter().filter_map(|said| line(said, most)).collect();
        let told = format!(
            "검토에서 확인하지 못한 항목이 있습니다: {}{more}",
            left.join(" · ")
        );
        let mut commands = doubts().map(|doubt| &doubt.command);
        let command = commands
            .next()
            .filter(|first| commands.all(|one| one == *first));
        Due {
            id: LEFT_OPEN,
            // Without an old failure no check has failed here.
            cause: match old {
                true => "check_failed",
                false => "report_incomplete",
            },
            command: command.cloned().unwrap_or_default(),
            said: told.clone(),
            told,
        }
    }

    // Why this check has no result, and what the user can do about it.
    fn no_result(&self, command: &str, reason: &str) -> (&'static str, String) {
        let cause = match self.no_command(&[]) {
            "check_failed" | "report_incomplete" => "tests_unavailable",
            cause => cause,
        };
        let mut told = format!("프로젝트 테스트({command}) 결과를 확인하지 못했습니다.");
        if !reason.is_empty() {
            let end = if reason.ends_with('.') { "" } else { "." };
            told.push_str(&format!(" {reason}{end}"));
        }
        if cause == "permission_tests" {
            // A private copy goes into the project when its review passes.
            told.push_str(if self.run["isolated"] == true && self.passes() {
                " 테스트·빌드 실행을 허용하면 다음 작업부터 확인합니다."
            } else {
                " 테스트·빌드 실행을 허용하면 확인할 수 있습니다."
            });
        }
        (cause, told)
    }

    /// What the user should know about the checks beside the state of the run.
    fn about_checks(&self, row: Option<Row>, checks: &[OwnCheck], due: &[Due]) -> Vec<String> {
        if row == Some(Row::Documents) {
            return Vec::new();
        }
        let told = |command: &&String| due.iter().any(|due| due.command == **command);
        let of = |outcome| {
            let commands = checks.iter().filter(move |check| check.outcome == outcome);
            let commands = commands.map(|check| &check.command);
            commands
                .filter(|command| !told(command))
                .collect::<Vec<_>>()
        };
        let results = || self.proofs.results().map(|(_, tally)| tally);
        // Somebody who says that it ran a command did not only read, and nobody
        // has confirmed what waits for a test.
        let claimed = |check: &Value| check["evidence"] == UNRECORDED;
        let (_, missing) = self.checks();
        let mut reported = rows(&self.judgement.report["checks"]).iter();
        let ran = results().any(|tally| tally.compared.outcome >= Outcome::Passed)
            || reported.any(|check| check["status"] == "not_run")
            || missing.iter().any(claimed);
        let read = if ran {
            ""
        } else {
            " 코드를 읽고 확인한 결과입니다."
        };
        let mut notes = Vec::new();
        let (empty, mut open) = (of(Outcome::Empty), of(Outcome::Unusable));
        let none = |ran: &str| row == Some(Row::NoCheck) && project::starts_tests(ran);
        let own =
            |ran: &str| none(ran) || checks.iter().any(|one| declared::runs(ran, &one.command));
        // An open item has its command beside it.
        let item = |ran: &str| missing.iter().any(|check| check["recheckCommand"] == *ran);
        let others = [&self.red, &self.unstarted].into_iter();
        let others: BTreeSet<_> = others.flat_map(|commands| commands.texts.keys()).collect();
        let others = others.into_iter().filter(|ran| !told(ran) && !own(ran));
        open.extend(others.filter(|ran| !item(ran)));
        if row == Some(Row::NoCheck) && empty.is_empty() {
            notes.push(format!("프로젝트 폴더에서 테스트 명령을 찾지 못했습니다.{read} 테스트 명령은 세션 설정에서 정할 수 있습니다."));
        } else if row.is_some() && !empty.is_empty() {
            notes.push(format!(
                "{}에서 실행된 테스트가 없습니다.{read}",
                list(empty, 3)
            ));
        }
        if row.is_some() && !open.is_empty() {
            notes.push(format!(
                "결과를 확인하지 못한 프로젝트 검사: {}",
                list(open, 3)
            ));
        }
        let mut note = |text: String| {
            if row.is_some() && !due.iter().any(|due| due.told.contains(&text)) {
                notes.push(text);
            }
        };
        self.unread().map(&mut note);
        let changed = &self.proofs.lost().changed;
        if !changed.is_empty() {
            note(format!("{CHANGED}: {}", list(changed, 3)));
        }
        notes.extend(before::notes(results().map(|tally| &tally.compared)));
        let told = |text: &String| due.iter().any(|due| due.told.contains(text));
        let missed = results().filter_map(|tally| tally.missed.clone());
        let missed = missed.filter(|text| !told(text));
        notes.extend(missed.collect::<BTreeSet<_>>());
        notes
    }

    /// The commands for which the reviewer waited in vain in a run that is done.
    fn untested(&self) -> impl Iterator<Item = &str> {
        let checks = rows(&self.judgement.report["checks"]).iter();
        let left = checks.filter(|check| check["status"] == "not_run");
        left.filter(|_| self.passes())
            .filter_map(|check| check["recheckCommand"].as_str())
    }

    /// The table needs no test here, so one that did not run holds nothing up.
    fn not_run(&self, row: Option<Row>) -> Option<String> {
        let left: BTreeSet<_> = self.untested().map(shown).collect();
        let why = match row {
            Some(Row::Documents) => "문서만 바뀐 작업",
            _ if test_permission(self.room, self.run) == Some(false) => {
                "테스트·빌드 실행이 허용되지 않음"
            }
            _ => "프로젝트에 정해진 테스트 명령이 없음",
        };
        (!left.is_empty()).then(|| format!("실행하지 않음: {} ({why})", list(&left, 3)))
    }

    fn cause(
        &self,
        (row, due): (Option<Row>, &[Due]),
        (defects, failed): (bool, bool),
        missing: &[Value],
    ) -> (&'static str, &'static str) {
        let stats = &self.step["reviewStats"];
        if stats["changedFiles"].is_array() {
            ("unverified", "source_changed")
        } else if defects {
            ("failed", "defect")
        } else if failed {
            ("failed", "check_failed")
        } else if stats["unreadable"].is_string() {
            ("unverified", "user_action")
        } else if self.judgement.report.is_null() {
            ("unverified", "report_incomplete")
        } else if let (Some(row), Some(due)) = (row, due.first()) {
            (row.status(), due.cause)
        } else if missing.iter().any(takes_command) {
            ("unverified", self.no_command(missing))
        } else if self.step["browserRequired"] == true
            && self.step["browserProof"]["status"] != "observed"
        {
            ("unverified", "browser_check")
        } else {
            ("unverified", "report_incomplete")
        }
    }

    fn detail(&self, cause: &str, due: &[Due], open: &[Value]) -> Option<String> {
        let stats = &self.step["reviewStats"];
        let due = due.iter().find(|due| due.cause == cause);
        let text = match cause {
            "source_changed" => {
                let files = words(rows(&stats["changedFiles"]));
                if files.is_empty() {
                    return None;
                }
                format!("검토하는 동안 바뀐 파일: {}", list(&files, 3))
            }
            "user_action" => format!(
                "읽을 수 없는 항목이 있어 검사 결과를 확인하지 못했습니다: {}",
                stats["unreadable"].as_str()?
            ),
            _ if due.is_some() => due?.told.clone(),
            "tests_unavailable" | "timeout" => {
                let Unrun { command, hindrance } = self.proofs.unrun()?;
                let reason = &hindrance.as_ref()?.reason;
                match command.as_str() {
                    "" => self.unread().unwrap_or(reason.clone()),
                    _ => format!("프로젝트 검사({command}) 결과가 없습니다. {reason}"),
                }
            }
            "browser_check" => {
                let look = self.unseen().next()?;
                screen::unseen(self.room, self.run, self.index, look).to_owned()
            }
            // The words of the reviewer can say that all is well.
            "report_incomplete" if open.is_empty() => {
                match self.judgement.report["verdict"] == "PASS" {
                    true => "통과했다는 보고가 실행 기록과 맞지 않습니다.",
                    false => "검토자가 통과로 판정하지 않았지만 남은 항목을 적지 않았습니다.",
                }
                .to_owned()
            }
            _ => return None,
        };
        line(&text, DETAIL)
    }

    /// The notes about defects that the reviewer took back, and about those that
    /// are gone from this report although no file is known to have changed. As long
    /// as it names a defect, that can be the same one in other words.
    fn withdrawn(&self) -> Vec<String> {
        let Judgement {
            report, withdrawn, ..
        } = self.judgement;
        let first = |said: &String| Doubt::found(said).said;
        let told: BTreeSet<_> = withdrawn.iter().map(first).collect();
        let mut checks = rows(&report["checks"]).iter();
        let defects = !rows(&report["findings"]).is_empty()
            || checks.any(|check| check["status"] == "failed");
        let gone = self.findings.iter().map(|finding| &finding.said);
        let gone = gone.filter(|said| !report.is_null() && !defects && !told.contains(*said));
        let withdrawn = withdrawn.iter().map(|said| format!("{WITHDRAWN}{said}"));
        let gone = gone.map(|said| format!("{EARLIER}{said}"));
        withdrawn.chain(gone).collect()
    }

    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        let mut note = |text: &str, names: &BTreeSet<String>| {
            if !names.is_empty() {
                notes.push(format!("{text}: {}", list(names, 3)));
            }
        };
        if let Some(files) = again::files(self.run, self.step) {
            let text = "검토하는 동안 파일이 바뀌어 처음부터 다시 검토했습니다";
            note(text, &words(files));
        }
        let repeated = self.proofs.repeated_for();
        note("파일이 바뀌어 검사를 한 번 더 실행했습니다", repeated);
        note(
            "코덱이 검사를 실행한 뒤에 파일이 바뀌어 그 결과를 쓰지 않았습니다",
            self.proofs.expired_for(),
        );
        note(
            "검사할 때마다 새로 쓰는 파일이라서 변경을 비교하지 않았습니다",
            Ground::of(self.run).written(),
        );
        note(
            "Git이 없는 프로젝트라서 생성 폴더의 변경은 비교하지 않았습니다",
            &words(rows(&self.step["reviewStats"]["leftOut"])),
        );
        note(
            "프로젝트 밖으로 연결된 항목은 비교하지 않았습니다",
            &words(rows(&self.step["reviewStats"]["outside"])),
        );
        if self.step["reviewStats"]["editsNotFound"] == true {
            let text = "검토자가 파일 수정 도구를 썼지만 바뀐 파일을 찾지 못했습니다. Git이 무시하는 파일과 프로젝트 밖은 비교하지 않습니다";
            notes.push(text.into());
        }
        let withdrawn = self.withdrawn().into_iter();
        let overruled = self.judgement.overruled.iter();
        let overruled = overruled.map(|said| format!("{TAKEN_OUT}{said}"));
        notes.extend(withdrawn.chain(overruled).collect::<BTreeSet<_>>());
        notes
    }

    fn prove(&self) -> Value {
        let own = own_checks(self.run, self.proofs);
        let stray = self.doubts.iter().any(|doubt| doubt.stray);
        let left = [!self.red.texts.is_empty(), !self.doubts.is_empty(), stray];
        let row = row(self.run, self.proofs, &own, left);
        let due = self.due(row, &own);
        let checks = main_result(self.proofs.results()).map(|(cmd, tally)| tests(cmd, tally));
        let checks = checks.filter(|_| row != Some(Row::Documents));
        let mut notes = self.about_checks(row, &own, &due);
        notes.extend(self.not_run(row));
        notes.extend(self.notes());
        let fails = |check: &OwnCheck| {
            check.outcome == Outcome::New && !before::measured(self.run, &check.command)
        };
        let unknown = !matches!(row, None | Some(Row::Documents)) && own.iter().any(fails);
        notes.splice(0..0, unknown.then(|| before::UNMEASURED.into()));
        if self.passes() {
            if checks.is_none() && row != Some(Row::Documents) {
                let silent = self.proofs.silent_passes();
                let counts = |command: &&str| !due.iter().any(|due| due.command == *command);
                notes.splice(0..0, passes(silent.filter(counts)));
            }
            let first = due.first();
            let detail = first.and_then(|due| line(&due.told, DETAIL));
            let open: Vec<_> = due.iter().map(Due::item).collect();
            notes.retain(|note| !repeats(note, &open));
            return json!({"status":row.map_or("verified", Row::status),
                "cause":first.map(|due| due.cause),"detail":detail,"open":open,
                "notes":notes,"checks":checks,
                "reviewed":matches!(row, Some(Row::NoResult | Row::Changed | Row::LeftOpen))});
        }
        let (failed, mut missing) = self.checks();
        // The host has a result, so nobody may say that there is no record.
        let seen = due.first();
        let seen = seen.filter(|_| matches!(row, Some(Row::Broken | Row::Unclear)));
        for check in missing.iter_mut().filter(|c| c["evidence"] == UNRECORDED) {
            if let Some(Due { said, command, .. }) = seen {
                // One failure has one sentence, whoever is told about it.
                let of = |check: &&Value| {
                    let id = check["id"].as_str().unwrap_or_default();
                    self.proofs.failed_command(id) == Some(command)
                };
                let same = failed
                    .iter()
                    .find(of)
                    .map(|check| check["evidence"].clone());
                check["evidence"] = same.unwrap_or_else(|| json!(said));
                check["recheckCommand"] = json!(command);
            }
        }
        let checks = checks.filter(|_| !self.step["reviewStats"]["changedFiles"].is_array());
        let findings = rows(&self.judgement.report["findings"]);
        let wrong = |c: &Value| c["basis"] != "command";
        let defects = !findings.is_empty() || failed.iter().any(wrong);
        let (status, cause) = self.cause((row, &due), (defects, !failed.is_empty()), &missing);
        let mut open: Vec<_> = findings
            .iter()
            .enumerate()
            .map(|(i, f)| defect(f["evidence"].as_str().unwrap_or_default(), i))
            .collect();
        // What the user has to allow or to run, if the reviewer did not say it.
        let unrun = self.proofs.unrun().map(|unrun| unrun.command.as_str());
        let unrun = unrun.filter(|_| cause != "report_incomplete");
        open.extend(failed.iter().chain(&missing).map(|check| {
            let text = |key: &str| check[key].as_str().unwrap_or_default();
            let command = match text("recheckCommand") {
                "" if check["status"] == "failed" => self.proofs.failed_command(text("id")),
                "" if takes_command(check) => unrun,
                command => Some(command),
            };
            let command = command.unwrap_or_default();
            let evidence = once(self.proofs, text("evidence"));
            named(self.run, text("id"), evidence, command)
        }));
        if self.judgement.report.is_null() {
            let ids = review_ids(self.run, self.step);
            open.extend(ids.into_iter().map(|id| named(self.run, id, "", "")));
        }
        // The failed checks of the review already name a new failure.
        if row != Some(Row::Broken) || failed.is_empty() {
            open.extend(due.iter().map(Due::item));
        }
        let open = distinct(open);
        notes.retain(|note| !repeats(note, &open));
        // It calls the work right, and only a result of the tests is open.
        let passed = self.judgement.report["verdict"] == "PASS"
            && status == "unverified"
            && !matches!(
                cause,
                "source_changed" | "user_action" | "browser_check" | "report_incomplete"
            );
        json!({"status":status,"cause":cause,"detail":self.detail(cause, &due, &open),
            "open":open,"notes":notes,"checks":checks,"claimed":passed})
    }
}

/// Store the result of the review at this step. The statistics and the browser
/// proof of the same review are already there.
pub(crate) fn prove_review(
    room: &mut Value,
    index: usize,
    judgement: &Judgement,
    proofs: &ProofView,
) {
    let run = &room["nativeRun"];
    let review = Review {
        room,
        run,
        index,
        step: &run["steps"][index],
        judgement,
        proofs,
        red: red(run, proofs, &judgement.cited),
        unstarted: unstarted(run, proofs),
        doubts: doubts(run, proofs, judgement),
        findings: findings(run, proofs, judgement),
    };
    let proof = review.prove();
    // The next review may only read. Then nobody else names what is open here.
    let (_, missing) = review.checks();
    let here = missing.iter().filter(|check| check["recheckCwd"].is_null());
    let open = here.filter_map(|check| check["recheckCommand"].as_str());
    let mut left = review.unstarted;
    let done = matches!(judgement.outcome, ReviewOutcome::Pass);
    for command in open.filter(|command| !done && !proofs.ran(command)) {
        let text = whole(command);
        if !text.is_empty() {
            left.add(text, command, String::new());
        }
    }
    let empty = [&review.red, &left]
        .iter()
        .all(|kept| kept.texts.is_empty())
        && [&review.doubts, &review.findings]
            .iter()
            .all(|kept| kept.is_empty());
    let red = json!({"runId":run["id"],"checks":review.red.texts,"calls":review.red.calls,
        "unstarted":left.texts.keys().collect::<Vec<_>>(),"unstartedCalls":left.calls,
        "reported":review.doubts,"findings":review.findings});
    let red = Some(red).filter(|_| !empty || run[RED].is_object());
    let run = &mut room["nativeRun"];
    if let Some(red) = red {
        run[RED] = red;
    }
    run["steps"][index]["proof"] = proof;
    combine(run);
}

/// Store the result of the project's own check, which ends a run when it fails.
pub(crate) fn prove_project_check(run: &mut Value) {
    combine(run);
}

/// Starting steps take the ground from earlier results: an edit from all of
/// them and from the project check, a repeated review from its own.
pub(crate) fn outdate_proof(run: &mut Value, starting: &[usize]) {
    let edits = starting.iter().any(|&i| run["steps"][i]["write"] == true);
    let forget = |value: &mut Value| {
        value
            .as_object_mut()
            .map(|fields| fields.shift_remove("proof"));
    };
    for (i, step) in run["steps"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if edits || starting.contains(&i) {
            forget(step);
        }
    }
    forget(run);
    if !edits {
        combine(run);
    } else if let Some(check) = run["verification"].as_object_mut() {
        check.shift_remove("stepId");
    }
}

// The host ran this check itself, so its result needs no second opinion.
fn project_check(run: &Value) -> Option<Value> {
    let check = &run["verification"];
    let status = verification_status(check).filter(|_| check["runId"] == run["id"])?;
    let command = check["command"].as_str().unwrap_or_default();
    let outcome = serde_json::from_value(check["outcome"].clone()).ok();
    let mut tally = Tally::stored(&check["tests"]);
    tally.compared.outcome = outcome.unwrap_or_default();
    tally.compared.in_copy = run["isolated"] == true;
    let (state, cause) = match status {
        "passed" => ("verified", None),
        "failed" => ("failed", Some("check_failed")),
        _ if outcome == Some(Outcome::Unclear) => ("unverified", Some("check_failed")),
        _ if check["timedOut"] == true => ("unverified", Some("timeout")),
        _ if check["exitCode"].is_null() => ("unverified", Some("tests_unavailable")),
        _ if tally.skipped.unwrap_or(0) > 0 => ("unverified", Some("check_failed")),
        _ => ("unverified", Some("tests_unavailable")),
    };
    let summary = tally.summary();
    let evidence = check["detail"].as_str().unwrap_or(&summary);
    let open = cause.map(|_| item(PROJECT_CHECK, "check", "프로젝트 검사", evidence, command));
    let checks = (tally.total() > 0).then(|| tests(command, &tally));
    let silent = (cause.is_none() && checks.is_none()).then_some(command);
    let passed = passes(silent.into_iter()).map(Value::from);
    let told = rows(&check["notes"]).iter();
    let told = told.filter(|note| Some(evidence) != note.as_str() || cause.is_none());
    let notes: Vec<_> = passed.iter().chain(told).collect();
    Some(
        json!({"status":state,"cause":cause,"detail":null,"open":open.as_slice(),
        "notes":notes,"checks":checks}),
    )
}

// Several reviews can judge one run. The worst result counts, everything that
// is still open stays listed.
fn combine(run: &mut Value) {
    let rank = |v: &Value| match v["status"].as_str() {
        Some("failed") => 2,
        Some("unverified") => 1,
        _ => 0,
    };
    let mut parts: Vec<_> = rows(&run["steps"])
        .iter()
        .filter(|s| s["role"] == "review" && s["proof"].is_object())
        .map(|s| s["proof"].clone())
        .collect();
    let tested: Vec<_> = parts
        .iter()
        .filter(|part| part["status"] == "verified")
        .map(|part| part["checks"]["command"].clone())
        .collect();
    for part in &mut parts {
        // One reviewer can test what another one only read. Each command needs a
        // pass of its own.
        let open = rows(&part["open"]);
        let proven =
            |check: &&Value| check["id"] == PROJECT_CHECK && tested.contains(&check["command"]);
        let left: Vec<_> = open
            .iter()
            .filter(|check| !proven(check))
            .cloned()
            .collect();
        if left.is_empty() && !open.is_empty() {
            *part = json!({"status":"verified","cause":null,"detail":null,"open":[],
                "notes":part["notes"],"checks":null});
        } else if left.len() < open.len() {
            if left[0] != open[0] {
                part["detail"] = left[0]["evidence"].clone();
            }
            part["open"] = json!(left);
        }
    }
    // The command that the user chose decides about documents, too.
    parts.extend(project_check(run));
    let Some(worst) = parts.iter().max_by_key(|part| rank(part)) else {
        return;
    };
    let mut proof = worst.clone();
    if proof["detail"].is_null() {
        // Another one can say more about the same cause.
        let mut same = parts.iter().filter(|p| p["cause"] == worst["cause"]);
        let told = same.find(|p| p["detail"].is_string());
        proof["detail"] = told.map_or(Value::Null, |p| p["detail"].clone());
    }
    let open = parts.iter().flat_map(|p| rows(&p["open"]).to_vec());
    let open = distinct(open.collect());
    proof["open"] = json!(open);
    let mut left = parts.iter().filter(|part| part["status"] != "verified");
    proof["reviewed"] =
        json!(worst["status"] == "unverified" && left.all(|part| part["reviewed"] == true));
    let mut notes: Vec<Value> = Vec::new();
    for note in parts.iter().flat_map(|p| rows(&p["notes"])) {
        let note = note.as_str().filter(|note| !repeats(note, &open));
        if let Some(text) = note.and_then(|s| line(s, LABEL)) {
            if !notes.contains(&json!(text)) {
                notes.push(json!(text));
            }
        }
    }
    notes.truncate(NOTES);
    proof["notes"] = json!(notes);
    // A result from before somebody changed a file would mislead.
    if proof["checks"].is_null() && proof["cause"] != "source_changed" {
        let known = parts.iter().map(|p| &p["checks"]).find(|v| v.is_object());
        proof["checks"] = known.cloned().unwrap_or_default();
    }
    run["proof"] = proof;
}

/// Whether the reviewer of this run may run tests. None means that no
/// permission could change that, for example in a scheduled run.
fn test_permission(room: &Value, run: &Value) -> Option<bool> {
    let possible = run["classic"] == true
        && run["demo"] != true
        && room["demo"] != true
        && run["remote"] != true
        && run["computerUse"] != true
        && run["transfer"] != true
        && !run["automationId"].is_string()
        && !run["followupId"].is_string()
        && !run["mailId"].is_string()
        && !run["mailCall"].is_object()
        && !run["selectedWorktree"].is_string()
        && room["followup"]["status"] != "started";
    if !possible {
        return None;
    }
    let project = Path::new(room["workspace"].as_str().unwrap_or_default());
    Some(["allowTestShell", "fullAccess"].iter().any(|key| {
        if run["write"] == true {
            run["nativeAccess"][*key] == true
        } else {
            rooms::access(room, project, key)
        }
    }))
}
