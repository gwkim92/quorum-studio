//! Reports that do not fit what the host has measured. A reviewer can blame the
//! run for a test that was open before its first edit, or pass over one that
//! the run broke. It is asked once. Then the measurement of the host counts, but
//! only against words about nothing else than those tests.
use super::changes::Edits;
use super::declared::quoted;
use super::receipts::ProofView;
use super::tally::list;
use super::verdict::{Basis, Check, Review};
use serde_json::Value;
use std::collections::BTreeSet;

mod blame;
use blame::Known;

const COUNTED: &str = "호스트가 실행한 결과에는 작업 전에도 실패하던 테스트만 남아 있습니다.";

pub(super) struct Claim {
    check: String,
    receipt: String,
    tests: String,
}

/// A pass that cites a check which was broken all along rests on reading, like
/// the one of a reviewer that cites nothing.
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

/// Checks that the report leaves open although the host has a result for them
/// with nothing but old failures. Whoever read the code and calls something else
/// a failure has found a defect.
pub(super) fn about_old_failures(report: &Review, run: &Value, proofs: &ProofView) -> Vec<Claim> {
    let known = Known::of(run, proofs);
    let old = |check: &Check| {
        let known = known.as_ref();
        check.status == "failed" && known.is_some_and(|known| known.explains(&check.evidence))
    };
    let open = report.checks.iter().filter(|check| {
        check.status != "passed"
            && (check.basis != Some(Basis::Inspection) || old(check))
            && !proofs.saw_failure(&check.id)
    });
    open.filter_map(|check| {
        let (receipt, compared) = proofs.excused(&check.id)?;
        let tests = compared.old_failures.iter().chain(&compared.old_skips);
        Some(Claim {
            check: check.id.clone(),
            receipt: receipt.to_owned(),
            tests: list(tests, 5),
        })
    })
    .collect()
}

impl Claim {
    pub(super) fn blames(&self, check: &str) -> bool {
        self.check == check
    }

    pub(super) fn question(&self) -> String {
        let Self { check, tests, .. } = self;
        format!(
            "검사 {check}: 호스트가 실행한 결과에는 작업 전에도 실패하거나 건너뛰던 테스트만 남아 있습니다({tests}). 이번 요청이 고쳐야 할 문제라면 요청한 결과와 무엇이 다른지 findings에 적고 FIX로 보고하세요. 아니면 status를 passed로 바꾸고 그 결과의 verification.id를 verificationId에 넣으세요."
        )
    }
}

/// The findings about nothing but tests that failed before the run.
pub(super) fn old_findings(report: &Review, run: &Value, proofs: &ProofView) -> Vec<usize> {
    let Some(known) = Known::of(run, proofs) else {
        return Vec::new();
    };
    let findings = report.findings.iter().enumerate();
    let old = findings.filter(|(_, finding)| known.explains(&finding.evidence));
    old.map(|(at, _)| at).collect()
}

pub(super) const OLD_FINDINGS: &str = "findings에는 작업 전에도 실패하던 테스트를 적은 항목이 있습니다. 이번 요청이 고쳐야 할 문제라면 요청한 결과와 무엇이 다른지 적으세요. 아니면 그 항목을 빼고 나머지 결과대로 판정하세요.";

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

/// What became of a report whose reviewer was asked and still blames the run
/// for tests from before it.
#[derive(Default)]
pub(super) struct Overruled {
    /// Its words, for the user.
    pub(super) said: Vec<String>,
    /// It names nothing that anybody could repair, but its message says more
    /// than that. The result stays open.
    pub(super) stuck: bool,
}

/// Take back the failures and findings that name nothing but tests from before
/// the run. A check that the reviewer calls unfinished stays open.
pub(super) fn overrule(
    report: &mut Review,
    claims: &[Claim],
    run: &Value,
    proofs: &ProofView,
) -> Overruled {
    let known = Known::of(run, proofs);
    let old = |text: &str| known.as_ref().is_some_and(|known| known.explains(text));
    let claimed = |check: &Check| claims.iter().find(|claim| claim.check == check.id);
    let failed = report
        .checks
        .iter()
        .filter(|check| check.status == "failed");
    let failed: Vec<_> = failed.collect();
    let only_old = report.verdict != "PASS"
        && !(failed.is_empty() && report.findings.is_empty())
        && report.findings.iter().all(|finding| old(&finding.evidence))
        && failed
            .iter()
            .all(|check| claimed(check).is_some() && old(&check.evidence));
    let clear = known.is_some_and(|known| known.adds_nothing(&report.message));
    if only_old && clear {
        let mut said = Vec::new();
        for check in &mut report.checks {
            if let Some(claim) = claimed(check).filter(|_| check.status == "failed") {
                check.status = "passed".into();
                check.basis = Some(Basis::Command);
                check.verification_id.clone_from(&claim.receipt);
                said.push(std::mem::replace(&mut check.evidence, COUNTED.into()));
            }
        }
        let findings = std::mem::take(&mut report.findings).into_iter();
        said.extend(findings.map(|finding| finding.evidence));
        if report.checks.iter().all(|check| check.status == "passed") {
            report.verdict = "PASS".into();
        }
        return Overruled { said, stuck: false };
    }
    // It was asked about the tests, and its words are about more.
    let blamed = |check: &&mut Check| check.status == "failed" && claimed(check).is_some();
    for check in report.checks.iter_mut().filter(blamed) {
        check.basis = Some(Basis::Inspection);
        check.recheck_command.clear();
        check.verification_id.clear();
    }
    Overruled {
        said: Vec::new(),
        stuck: only_old,
    }
}
