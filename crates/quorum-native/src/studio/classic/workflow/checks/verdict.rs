//! Bind review claims to this step's host-owned requirements. An agent
//! observation never satisfies the separate project command gate.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    message: String,
    verdict: String,
    checks: Vec<Check>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    id: String,
    status: String,
    evidence: String,
}

pub(crate) fn review_ids<'a>(run: &'a Value, step: &'a Value) -> Vec<&'a str> {
    // Manual CLI batches have ordered steps but no dependency graph.
    let manual = run["classic"] != true && run["automatic"] != true;
    let mut ids: Vec<_> = rows(&run["steps"])
        .iter()
        .filter(|s| {
            s["role"] == "work"
                && s["write"] != false
                && (manual || rows(&step["dependsOn"]).contains(&s["stepId"]))
        })
        .filter_map(|s| s["stepId"].as_str())
        .collect();
    if ids.is_empty() {
        ids.push(step["stepId"].as_str().unwrap_or("review"));
    }
    ids
}

pub(crate) fn review_prompt(run: &Value, step: &Value) -> String {
    let required = json!({"requiredCheckIds":review_ids(run,step)});
    format!(
        r#"
검토 결과는 message, verdict, checks 세 필드만 포함한 JSON 객체 한 개로 반환하세요. 다음은 호스트가 정한 필수 검사 ID 목록입니다.
{required}
message에는 요약을 적고 checks 배열에는 각 ID에 해당하는 객체를 한 개씩 넣으세요. 각 항목에는 id, status, evidence가 필요합니다.
status가 passed인 항목의 checks[].evidence에는 직접 확인한 로컬 파일·줄 번호와 통과한 명령·테스트 결과만 적으세요. 운영 서버·실제 DB·배포 등 로컬 범위 밖 미확인 사항이나 기존 HEAD 무관 실패 같은 참고 설명은 checks[].evidence에 섞지 말고 message 본문에 분리해 적으세요.
필수 로컬 검증이 실제로 실패했거나 실행하지 못했다면 passed 대신 status를 failed 또는 not_run으로 표시하세요. verdict는 전체 통과 시 PASS, 구체적인 결함 수정이 필요하면 FIX, 필수 확인이 빠졌거나 진행할 수 없으면 BLOCKED입니다. 호스트가 승인한 검증 명령의 결과를 대신 보고하거나 변경하지 마세요."#
    )
}

pub(in super::super) fn has_marker(text: &str) -> bool {
    authored::direct_input(text).lines().any(|line| {
        let tag = line
            .trim()
            .trim_matches(['`', '*', '_'])
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(['`', '*', '_']);
        matches!(
            tag.to_ascii_uppercase().as_str(),
            "HABLYU_RESULT" | "VERIFY_VERDICT" | "REVIEW_VERDICT" | "SHIP_VERDICT"
        )
    })
}

fn structured(report: Review, ids: &[&str]) -> Option<&'static str> {
    if report.message.trim().is_empty()
        || has_marker(&report.message)
        || ids.is_empty()
        || report.checks.len() != ids.len()
    {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut failed = false;
    let mut incomplete = false;
    for check in &report.checks {
        if !ids.contains(&check.id.as_str())
            || !seen.insert(&check.id)
            || has_marker(&check.evidence)
            || check.evidence.trim().is_empty()
        {
            return None;
        }
        match check.status.as_str() {
            "passed" => {
                if !super::super::verification::valid_pass_evidence(&check.evidence) {
                    return None;
                }
            }
            "failed" => failed = true,
            "not_run" => incomplete = true,
            _ => return None,
        }
    }
    match report.verdict.as_str() {
        "PASS" if !failed && !incomplete => Some("PASS"),
        "FIX" if failed && !incomplete => Some("FIX"),
        "BLOCKED" => Some("BLOCKED"),
        _ => None,
    }
}

pub(crate) fn review_decision(text: &str, run: &Value, index: usize) -> Option<&'static str> {
    let step = &run["steps"][index];
    // The final post-edit review owns the host gate. Require a successful
    // exit from this run and step, even on replay or a recovered turn.
    if run["classic"] == true && index + 1 == rows(&run["steps"]).len() {
        let result = &run["verification"];
        if run["quality"]["ok"] == false
            || run["verifyCommand"].is_string()
                && (!run["id"].is_string()
                    || !step["stepId"].is_string()
                    || result["runId"] != run["id"]
                    || result["stepId"] != step["stepId"]
                    || result["command"] != run["verifyCommand"]
                    || result["ok"] != true
                    || result["exitCode"] != 0)
        {
            return Some("BLOCKED");
        }
    }
    // Deserialize the wire type directly. Missing, duplicate, mixed or
    // unknown fields must not fall back to a guess based on the prose.
    let json_text = reply::extract_review_json(text)?;
    let report: Review = serde_json::from_str(json_text).ok()?;
    structured(report, &review_ids(run, step))
}

pub(crate) fn review_evidence_issue(text: &str, run: &Value, index: usize) -> Option<Vec<String>> {
    if review_decision(text, run, index).is_some() {
        return None;
    }
    let json_text = reply::extract_review_json(text)?;
    let report: Review = serde_json::from_str(json_text).ok()?;
    let ids = review_ids(run, &run["steps"][index]);
    if report.verdict != "PASS"
        || report.message.trim().is_empty()
        || has_marker(&report.message)
        || ids.is_empty()
        || report.checks.len() != ids.len()
    {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut bad = Vec::new();
    for check in &report.checks {
        if !ids.contains(&check.id.as_str())
            || !seen.insert(&check.id)
            || has_marker(&check.evidence)
            || check.evidence.trim().is_empty()
            || check.status != "passed"
        {
            return None;
        }
        if !super::super::verification::valid_pass_evidence(&check.evidence) {
            bad.push(check.id.clone());
        }
    }
    (!bad.is_empty()).then_some(bad)
}
