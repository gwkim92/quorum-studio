//! Reports that do not fit what the host has measured. A reviewer can blame the
//! run for a test that failed before its first edit, or pass over one that the
//! run broke. It is asked once. What it calls an old failure counts as one only
//! by the names of the tests at a check that ran as a command, and by its word
//! that nothing else is wrong there. Nobody reads its sentences for that.
use super::declared::quoted;
use super::receipts::ProofView;
use super::tally::list;
use super::verdict::{Basis, Check, Review, UNRECORDED};
use crate::terminal::review_test;
use serde_json::Value;

/// The items about which this run has asked whether they failed only as before.
pub(super) const ASKED: &str = "askedOldFailures";

const COUNTED: &str = "호스트가 실행한 결과에는 작업 전에도 실패하던 테스트만 남아 있습니다.";

pub(super) struct Claim {
    check: String,
    tests: String,
}

/// A pass that cites a result which says nothing rests on reading, like the one
/// of a reviewer that cites nothing.
pub(super) fn set_aside(report: &mut Review, proofs: &ProofView) {
    let cited = |check: &&mut Check| proofs.useless(&check.verification_id);
    for check in report.checks.iter_mut().filter(cited) {
        if check.status == "passed" {
            check.basis = Some(Basis::Inspection);
            check.recheck_command.clear();
            check.verification_id.clear();
        }
    }
}

/// The result behind a failed command that the reviewer itself puts down to
/// tests from before the run, and to nothing else. The host knows each of these
/// tests by its name and has seen no other failure. A type check runs no tests
/// that could be old.
fn old_failure<'a>(check: &Check, proofs: &'a ProofView) -> Option<&'a str> {
    let (names, named) = (&check.failed_before, &check.recheck_command);
    let known = proofs.old_failures();
    let old = check.status == "failed"
        && check.basis == Some(Basis::Command)
        && check.only_failed_before
        && !names.is_empty()
        && names.iter().all(|name| known.contains(name.trim()))
        && (named.is_empty() || review_test(named) || proofs.answers(check).is_some());
    let (receipt, _) = proofs.excused(&check.id).filter(|_| old)?;
    Some(receipt)
}

/// Whether this item of a report stays open beside an old failure until its own
/// command passes: nobody has confirmed it, or its result is about another one.
pub(super) fn leaves_open(check: &Check, proofs: &ProofView) -> bool {
    match check.status.as_str() {
        "passed" => proofs.cites_another(check),
        _ => old_failure(check, proofs).is_none(),
    }
}

/// Take out the failed commands that are only old failures. A FIX with nothing
/// else in it is none. Returns the words beside the names, for the user.
pub(super) fn take_out_old_failures(report: &mut Review, proofs: &ProofView) -> Vec<String> {
    let mut said = Vec::new();
    for check in &mut report.checks {
        if let Some(receipt) = old_failure(check, proofs) {
            check.verification_id = receipt.to_owned();
            check.status = "passed".into();
            said.push(std::mem::replace(&mut check.evidence, COUNTED.into()));
        }
    }
    if !said.is_empty() && report.verdict == "FIX" && !report.defects() {
        let passed = report.checks.iter().all(|check| check.status == "passed");
        report.verdict = if passed { "PASS" } else { "BLOCKED" }.into();
    }
    said
}

/// Whether nothing but tests that did not run keeps this report from a pass. It
/// is asked about the report as it came, before the host rewrites a row. A claim
/// without a record is more than that, and so is a test that somebody refused or
/// that nobody named.
pub(super) fn only_lacks_tests(report: &Review, proofs: &ProofView) -> bool {
    let lacks = |check: &Check| {
        check.status == "not_run"
            && review_test(&check.recheck_command)
            && check.evidence != UNRECORDED
            && !proofs.saw_failure(&check.id)
    };
    let settled = |check: &Check| {
        !proofs.missing(&check.id)
            && (lacks(check)
                || check.status == "passed" && !check.only_claimed(proofs, &Value::Null))
    };
    report.verdict != "FIX"
        && report.findings.is_empty()
        && report.checks.iter().any(lacks)
        && report.checks.iter().all(settled)
}

/// Checks that the report leaves open although the host has a result for them
/// with nothing but old failures. Whoever read the code and calls something else
/// a failure has found a defect.
pub(super) fn about_old_failures(report: &Review, proofs: &ProofView) -> Vec<Claim> {
    let open = report.checks.iter().filter(|check| {
        check.status != "passed"
            && check.basis != Some(Basis::Inspection)
            && !proofs.saw_failure(&check.id)
    });
    open.filter_map(|check| {
        let (_, compared) = proofs.answers(check)?;
        Some(Claim {
            check: check.id.clone(),
            tests: list(&compared.old_failures, 5),
        })
    })
    .collect()
}

impl Claim {
    pub(super) fn item(&self) -> &str {
        &self.check
    }

    /// Whether this run has already asked about it. A repair is a new item about
    /// the same work.
    pub(super) fn asked_before(&self, run: &Value) -> bool {
        let asked = Some(&run[ASKED]).filter(|asked| asked["runId"] == run["id"]);
        let asked = asked.and_then(|asked| asked["items"].as_array());
        asked.is_some_and(|items| {
            let known = |item: &Value| *item == self.check;
            items.iter().any(known) || !items.is_empty() && self.check.starts_with("repair")
        })
    }

    pub(super) fn blames(&self, check: &str) -> bool {
        self.check == check
    }

    pub(super) fn question(&self) -> String {
        let Self { check, tests } = self;
        format!(
            "검사 {check}: 호스트가 실행한 결과에는 작업 전에도 실패하던 테스트만 남아 있습니다({tests}). 이번 요청이 고쳐야 할 문제라면 요청한 결과와 무엇이 다른지 findings에 적고 FIX로 보고하세요. 아니면 status를 passed로 바꾸고 그 결과의 verification.id를 verificationId에 넣으세요."
        )
    }
}

/// Whoever was asked and still calls such a check failed has found a defect. If
/// it only repeats that the command failed, it names nothing to repair, and the
/// check stays open.
pub(super) fn insist(report: &mut Review, claims: &[Claim]) {
    let blamed = |check: &&mut Check| {
        check.status == "failed" && claims.iter().any(|claim| claim.blames(&check.id))
    };
    let says = |check: &Check| {
        check.status != "failed"
            || check.basis == Some(Basis::Command)
                && check.failed_before.is_empty()
                && claims.iter().any(|claim| claim.blames(&check.id))
    };
    if report.findings.is_empty() && report.checks.iter().all(says) {
        let mut open = false;
        for check in report.checks.iter_mut().filter(blamed) {
            check.status = "not_run".into();
            open = true;
        }
        if open && report.verdict == "FIX" {
            report.verdict = "BLOCKED".into();
        }
        return;
    }
    for check in report.checks.iter_mut().filter(blamed) {
        check.basis = Some(Basis::Inspection);
        check.recheck_command.clear();
        check.verification_id.clear();
    }
}

/// Questions about checks that the report does not call failed although their
/// result is no pass and would not be one the next time.
pub(super) fn about_open_results(report: &Review, proofs: &ProofView) -> Vec<String> {
    let open = report
        .checks
        .iter()
        .filter(|check| check.status != "failed");
    open.filter_map(|Check { id, .. }| {
        let reason = proofs.settled(id)?;
        Some(format!(
            "검사 {id}: 실행한 결과가 통과가 아닙니다({reason}). 이번 변경 때문이라면 원인과 위치를 findings에 적고 FIX로 보고하세요. 아니면 status를 not_run으로 두고 그렇게 판단한 이유를 evidence에 적으세요."
        ))
    })
    .collect()
}

/// The host has the result of the very command that a claim names.
pub(super) fn take_records(report: &mut Review, proofs: &ProofView) {
    let claimed = report.checks.iter_mut();
    for check in claimed.filter(|check| check.only_claimed(proofs, &Value::Null)) {
        if let Some(id) = proofs.record(check) {
            check.verification_id = id.to_owned();
        }
    }
}

/// The checks that a result is said to have proven, without its ID or with a
/// wrong one, each with a question. The host names the results that count, so
/// that nobody has to run the same command again.
pub(super) fn about_unnamed_results(report: &Review, proofs: &ProofView) -> Vec<(String, String)> {
    let claimed = report.checks.iter();
    let claimed = claimed.filter(|check| check.only_claimed(proofs, &Value::Null));
    claimed.filter_map(|Check { id, .. }| {
        let known: Vec<_> = proofs
            .passes(id)
            .into_iter()
            .map(|(command, receipt)| format!("{} → {receipt}", quoted(command)))
            .collect();
        (!known.is_empty()).then(|| {
            let known = known.join(", ");
            let question = format!(
                "검사 {id}: 명령으로 통과를 확인했다고 했지만 verificationId가 없거나 맞지 않습니다. 호스트에 있는 통과 결과로 확인했다면 그 ID를 넣으세요({known}). 확인하지 못했다면 status를 not_run으로 바꾸세요. basis만 바꾸면 확인한 것으로 보지 않습니다."
            );
            (id.clone(), question)
        })
    })
    .collect()
}
