//! Reports that do not fit what the host has measured. A reviewer can blame the
//! run for a test that was open before its first edit, or pass over one that
//! the run broke. It is asked once. Then the measurement of the host counts. A
//! finding always stays.
use super::receipts::ProofView;
use super::tally::list;
use super::verdict::{Basis, Check, Review};
use serde_json::Value;

const COUNTED: &str = "호스트가 실행한 결과에는 작업 전에도 실패하던 테스트만 남아 있습니다.";

pub(super) struct Claim {
    check: String,
    receipt: String,
    tests: String,
}

/// Checks that the report leaves open although the host has a result for them
/// with nothing but old failures.
pub(super) fn about_old_failures(report: &Review, proofs: &ProofView) -> Vec<Claim> {
    let open = report.checks.iter().filter(|check| {
        check.status != "passed"
            && check.basis != Some(Basis::Inspection)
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
    pub(super) fn question(&self) -> String {
        let Self { check, tests, .. } = self;
        format!(
            "검사 {check}: 호스트가 실행한 결과에는 작업 전에도 실패하거나 건너뛰던 테스트만 남아 있습니다({tests}). 이번 요청이 고쳐야 할 문제라면 findings에 적고 FIX로 보고하세요. 아니면 status를 passed로 바꾸고 그 결과의 verification.id를 verificationId에 넣으세요."
        )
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
            .map(|(command, receipt)| format!("{command} → {receipt}"))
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

/// Only a failure that the host can explain is overruled, not a check that the
/// reviewer calls unfinished. Returns the words of the reviewer.
pub(super) fn overrule(report: &mut Review, claims: &[Claim]) -> Vec<String> {
    let mut said = Vec::new();
    for claim in claims {
        let failed = |check: &&mut Check| check.id == claim.check && check.status == "failed";
        if let Some(check) = report.checks.iter_mut().find(failed) {
            check.status = "passed".into();
            check.basis = Some(Basis::Command);
            check.verification_id.clone_from(&claim.receipt);
            said.push(std::mem::replace(&mut check.evidence, COUNTED.into()));
        }
    }
    let passed = report.checks.iter().all(|check| check.status == "passed");
    if !said.is_empty() && passed && report.findings.is_empty() {
        report.verdict = "PASS".into();
    }
    said
}
