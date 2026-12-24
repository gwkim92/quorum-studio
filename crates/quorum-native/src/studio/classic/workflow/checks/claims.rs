//! Reports that do not fit what the host has measured. A reviewer can blame the
//! run for a test that was open before its first edit, or pass over one that
//! the run broke. It is asked once. Then the measurement of the host counts. A
//! finding always stays.
use super::changes::{Edits, governs_checks};
use super::declared::quoted;
use super::receipts::ProofView;
use super::tally::list;
use super::verdict::{Basis, Check, Review};
use serde_json::Value;

// Words of a reviewer that clears a file instead of blaming it.
const OLDER: &[&str] = &[
    "작업 전부터",
    "작업 전에도",
    "변경 전부터",
    "변경 전에도",
    "수정 전부터",
    "수정 전에도",
    "원래부터",
    "이전부터",
    "기존부터",
    "failed before",
    "failing before",
    "already failed",
    "already failing",
    "already broken",
    "pre-existing",
];
const UNRELATED: &[&str] = &[
    "무관",
    "상관없",
    "상관 없",
    "상관이 없",
    "관련 없",
    "관련이 없",
    "관계없",
    "관계 없",
    "관계가 없",
    "unrelated to ",
    "not related to ",
    "not caused by",
];
// "무관하지 않습니다" and a change that the request does not ask for still blame
// it.
const BLAMING: &[&str] = &[
    "때문",
    "지 않",
    "지는 않",
    "요청",
    "because",
    "request",
    "not unrelated",
    "but now",
    "now fail",
];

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

/// Only a failure that the host can explain is overruled, not a check that the
/// reviewer calls unfinished. Returns the words of the reviewer. If they are
/// about something else, or if it still wants a change after it was asked, it
/// has found a defect.
pub(super) fn overrule(
    report: &mut Review,
    claims: &[Claim],
    run: &Value,
    proofs: &ProofView,
) -> Vec<String> {
    let mut said = Vec::new();
    let insists = report.verdict == "FIX" && report.findings.is_empty();
    for claim in claims {
        let failed = |check: &&mut Check| check.id == claim.check && check.status == "failed";
        let Some(check) = report.checks.iter_mut().find(failed) else {
            continue;
        };
        if insists || names_another_place(&check.evidence, run, proofs) {
            check.basis = Some(Basis::Inspection);
            check.recheck_command.clear();
            check.verification_id.clear();
        } else {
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

/// Whether a text is about a line of code or a file of the run, and not only
/// about the tests. Lines of a library, as in the output of a test, do not
/// count, and neither does a file that the text calls unrelated.
fn names_another_place(text: &str, run: &Value, proofs: &ProofView) -> bool {
    let edited = Edits::of(run).files;
    let edited: Vec<_> = edited.keys().filter(|path| !governs_checks(path)).collect();
    let named = |sentence: &str| {
        let mut names = edited.iter().filter_map(|path| path.rsplit('/').next());
        // For example src/cart.js:3
        let mut words = sentence.split(|c: char| !c.is_alphanumeric() && !"_-./@:".contains(c));
        names.any(|name| sentence.contains(name))
            || words.any(|word| {
                let place = place(word);
                place.is_some_and(|path| !governs_checks(path) && proofs.has_file(path))
            })
    };
    sentences(text).any(|sentence| !clears(sentence) && named(sentence))
}

// A dot inside the name of a file ends nothing.
fn sentences(text: &str) -> impl Iterator<Item = &str> {
    let ends = [". ", "! ", "? ", "; "];
    text.lines().flat_map(move |mut line| {
        let mut all = Vec::new();
        while let Some(at) = ends.iter().filter_map(|end| line.find(end)).min() {
            let (sentence, rest) = line.split_at(at + 2);
            all.push(sentence);
            line = rest;
        }
        all.push(line);
        all
    })
}

fn clears(sentence: &str) -> bool {
    let sentence = sentence.to_lowercase();
    let says = |list: &[&str]| list.iter().any(|word| sentence.contains(word));
    (says(OLDER) || says(UNRELATED)) && !says(BLAMING)
}

/// The path in src/cart.js:3 or src/cart.js:3:12.
fn place(word: &str) -> Option<&str> {
    let mut path = word.trim_end_matches(['.', ':']);
    let mut lines = 0;
    while let Some((rest, line)) = path.rsplit_once(':') {
        if line.is_empty() || !line.starts_with(|c: char| c.is_ascii_digit()) {
            break;
        }
        path = rest;
        lines += 1;
    }
    let (_, kind) = path.rsplit_once('.')?;
    (lines > 0 && kind.starts_with(|c: char| c.is_ascii_alphabetic())).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_text_about_the_tests_names_no_other_place() {
        let project = tempfile::tempdir().unwrap();
        for file in [
            "src/cart.js",
            "src/fee.js",
            "test/cart.test.js",
            "lib/배송비.rs",
        ] {
            let file = project.path().join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let mut proofs = ProofView::default();
        let place = project.path().canonicalize().unwrap();
        assert!(proofs.look_at(&place).await.is_some());
        let edits =
            json!([{"path":"src/cart.js","status":"M"},{"path":"src/cart.test.js","status":"M"}]);
        let run = json!({"write":true,"recordsEdits":true,
            "steps":[{"role":"work","write":true,"editedFiles":edits}]});
        for (text, other) in [
            ("오래된 실패 테스트가 실패합니다.", false),
            ("npm test: 1개 실패 (cart.test.js:12)", false),
            ("test/fee.js:3:12에서 실패했습니다.", false),
            ("12:30에 1.5초 걸렸습니다: 3", false),
            ("cart.js의 합계가 틀립니다.", true),
            ("위치: src/fee.js:3에서 할인합니다.", true),
            ("위치: fee.js:3에서 할인합니다.", true),
            ("배송비.rs:3:12", true),
            // Lines of a library in the output of a test
            (
                "npm test 1건 실패 (node:internal/assert/utils.js:281)",
                false,
            ),
            ("at node_modules/chai/lib/chai.js:12:3", false),
            ("panicked at library/core/src/option.rs:12:3", false),
            ("src/gone.js:3", false),
            // The reviewer says that the run has nothing to do with it.
            (
                "오래된 실패 테스트가 실패합니다. src/cart.js 변경과는 무관하며 작업 전부터 실패했습니다.",
                false,
            ),
            (
                "The test fails, but it failed before and is unrelated to the change in cart.js.",
                false,
            ),
            ("cart.js 변경과 무관하지 않습니다.", true),
            ("요청과 무관한 변경이 cart.js에 있습니다.", true),
            ("작업 전부터 통과하던 합계가 cart.js 때문에 틀립니다.", true),
            ("cart.js breaks an unrelated total.", true),
            (
                "The old test failed before. cart.js returns a wrong total.",
                true,
            ),
        ] {
            let named = names_another_place(text, &run, &proofs);
            assert_eq!(named, other, "{text}");
        }
        // Without a list of files every line counts.
        let blind = ProofView::default();
        assert!(names_another_place("src/gone.js:3", &run, &blind));
    }
}
