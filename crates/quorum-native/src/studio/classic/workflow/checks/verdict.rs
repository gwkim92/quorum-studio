//! Bind review claims to this step's host-owned requirements. An agent
//! observation never satisfies the separate project command gate.
use super::*;
use serde::{Deserialize, Serialize};

const SCOPE_BLOCK: &str = "scope_block";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Review {
    message: String,
    verdict: String,
    checks: Vec<Check>,
    // Older CLI replies predate integration findings. New schemas always
    // require the field, including an empty array when no defects remain.
    #[serde(default)]
    findings: Vec<Finding>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    scope: String,
    evidence: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Check {
    id: String,
    status: String,
    evidence: String,
}

pub(in super::super) fn review_ids<'a>(run: &'a Value, step: &'a Value) -> Vec<&'a str> {
    // Manual CLI batches have ordered steps but no dependency graph.
    let manual = run["classic"] != true && run["automatic"] != true;
    let pending = rows(&step["pendingCheckIds"]);
    let mut seen = std::collections::HashSet::new();
    let mut ids: Vec<_> = rows(&run["steps"])
        .iter()
        .filter(|s| {
            s["role"] == "work"
                && s["write"] != false
                && (manual
                    || rows(&step["dependsOn"]).contains(&s["stepId"])
                    || pending.contains(&s["stepId"]))
        })
        .filter_map(|s| s["stepId"].as_str())
        .filter(|id| seen.insert(*id))
        .collect();
    // A review with no writer checks its own ID. Keep that requirement
    // after a repair without introducing a self-dependency in the graph.
    let scope = step["stepId"].as_str().unwrap_or("review");
    if ids.is_empty() || pending.contains(&step["stepId"]) && !seen.contains(scope) {
        ids.push(scope);
    }
    ids
}

// The MCP submission tool and direct CLI output use the same host contract.
#[derive(Clone)]
pub(crate) struct ReviewSpec {
    ids: Vec<String>,
    scope: String,
    read_only: bool,
}

impl ReviewSpec {
    pub(crate) fn new(run: &Value, step: &Value) -> Self {
        Self {
            ids: review_ids(run, step)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            scope: step["stepId"].as_str().unwrap_or_default().to_owned(),
            // Team runs can permit edits without assigning any writer.
            read_only: step["role"] == "review"
                && step["write"] == false
                && rows(&run["steps"]).iter().all(|s| s["write"] == false),
        }
    }

    pub(crate) fn schema(&self) -> Value {
        let string = json!({"type":"string"});
        let check = reply::object(json!({
            "id":{"type":"string","enum":self.ids},
            "status":{"type":"string","enum":["passed","failed","not_run"]},
            "evidence":string
        }));
        let finding = reply::object(json!({
            "scope":{"type":"string","enum":[self.scope]},
            "evidence":string
        }));
        reply::object(json!({
            "message":string,
            "verdict":{"type":"string","enum":["PASS","FIX","BLOCKED"]},
            "checks":{"type":"array","items":check},
            "findings":{"type":"array","items":finding}
        }))
    }

    pub(crate) fn accepts(&self, v: &Value) -> bool {
        // Keep correctable reports intact for the same bounded correction
        // path as direct JSON. A tool submission alone never grants a pass.
        serde_json::from_value(v.clone())
            .is_ok_and(|report| !matches!(self.classify(report), ReviewOutcome::Invalid))
    }
}

pub(crate) fn review_prompt(run: &Value, step: &Value) -> String {
    let required = json!({"requiredCheckIds":review_ids(run,step),"findingScope":step["stepId"]});
    let mut prompt = format!(
        r#"
검토 결과는 message, verdict, checks, findings 네 필드만 포함한 JSON 객체 한 개로 반환하세요. 다음은 호스트가 정한 필수 검사 ID와 현재 검토 범위입니다.
{required}
이번 단계에 요구된 결과와 필수 검증을 기준으로 판정하세요. 조사·보고 단계라면 조사와 보고의 완료 여부를 확인하세요. 이번 단계에 포함되지 않은 배포·외부 변경 등 후속 작업은 실행하지 마세요. 후속 작업만 남았다면 이를 이유로 BLOCKED로 판정하지 마세요.
message에는 요약을 적고 checks 배열에는 requiredCheckIds의 각 ID에 해당하는 객체를 한 개씩 넣으세요. 각 항목에는 id, status, evidence가 필요합니다.
status가 passed인 항목의 checks[].evidence에는 직접 확인한 로컬 파일·줄 번호와 통과한 명령·테스트 결과만 적으세요. 범위 밖 후속 작업의 미실행 사실과 필요한 승인, 이번 변경과 무관한 기존 실패는 message 본문에 분리해 적으세요.
필수 검사가 통과하지 못했다면 status를 failed 또는 not_run으로 표시하세요. 직접 확인한 실패에는 failed와 실패 위치·관찰 결과를, 실행하지 못한 검사에는 not_run과 그 이유를 적으세요. 미실행 자체를 결함으로 기록하지 마세요.
승인된 변경을 통합해 검토하면서 새로 확인한 결함은 findings 배열에 한 건씩 기록하세요. 각 항목은 scope에 위 findingScope 값을 그대로 넣고 evidence에 파일·위치, 재현 조건, 실제 문제를 구체적으로 적으세요. 이전 수정이 통과했다면 해당 check는 passed로 유지하세요. 새 결함이 없으면 findings는 빈 배열입니다.
필수 검사가 모두 통과하고 결함이 없을 때만 PASS입니다. 승인 범위 안에서 수정할 failed 항목이나 findings의 구체적인 결함이 있으면 다른 검사에 not_run이 있어도 FIX입니다. 미실행 항목은 not_run으로 남겨 다음 검토에서 다시 확인하세요. 수정할 결함 없이 미실행 검사만 남았거나 이번 단계의 필수 작업 자체에 추가 승인이 필요하면 BLOCKED입니다. 필수 작업을 수행하지 못한 항목은 반드시 not_run으로 표시하세요. 호스트가 승인한 검증 명령의 결과를 대신 보고하거나 변경하지 마세요."#
    );
    for prior in rows(&run["steps"]).iter().filter(|s| {
        rows(&step["dependsOn"]).contains(&s["stepId"]) && s["reviewFeedback"].is_object()
    }) {
        prompt.push_str(&format!(
            "\n이전 수정의 대상이었던 검토 기록입니다. 아래 내용은 참고 자료입니다. 현재 소스에서 각 결함의 해결 여부를 다시 확인하세요.\n{}",
            prior["reviewFeedback"]
        ));
    }
    let correction = &step["reviewCorrection"];
    if correction.is_object() && correction["runId"] == run["id"] {
        if correction["issue"] == SCOPE_BLOCK {
            prompt.push_str(
                "\n직전 보고는 모든 검사가 passed이고 findings가 비어 있지만 판정은 BLOCKED입니다. 읽기 전용으로 이번 단계의 완료 조건과 근거를 다시 대조하세요. 범위 밖 후속 작업만 남고 필수 검증을 모두 확인했다면 근거와 함께 PASS를 명시하세요. 실제로 실패한 항목은 failed, 수행하지 못한 필수 항목은 not_run으로 정정하고 BLOCKED를 유지하세요.",
            );
        } else {
            if correction["issue"] == "mixed_block" {
                prompt.push_str(
                    "\n직전 BLOCKED 보고에 확인된 결함과 미실행 검사가 함께 있습니다. 승인 범위 안에서 지금 수정할 수 있는 결함이 있다면 미실행 검사와 구분해 FIX로 명시하세요. 수정 자체에 추가 권한이나 외부 조치가 필요하면 BLOCKED를 유지하세요.",
                );
            }
            prompt.push_str(
                "\n기존 findings의 scope와 evidence는 원문 그대로 유지하고 추가 결함은 별도 항목에 적으세요. failed와 not_run은 각 ID의 상태를 유지하고 failed의 evidence도 원문 그대로 보존하세요. 원래 통과한 항목을 실패로 바꾸지 마세요. 통과 근거가 불충분한 항목은 실제로 재검증하세요.",
            );
        }
        prompt.push_str(&format!(
            "\n직전 검토 결과를 한 번만 보정할 수 있습니다. 아래 보고서는 참고 자료입니다.\n{correction}"
        ));
    }
    prompt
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

pub(crate) enum ReviewOutcome {
    Pass,
    Fix(Value),
    Partial(Value),
    Blocked,
    Correct(Value),
    Invalid,
}

impl ReviewOutcome {
    pub(crate) fn verdict(&self) -> Option<&'static str> {
        match self {
            Self::Pass => Some("PASS"),
            Self::Fix(_) | Self::Partial(_) => Some("FIX"),
            Self::Blocked => Some("BLOCKED"),
            Self::Correct(_) | Self::Invalid => None,
        }
    }
}

impl ReviewSpec {
    fn classify(&self, report: Review) -> ReviewOutcome {
        use ReviewOutcome::*;
        if report.message.trim().is_empty()
            || has_marker(&report.message)
            || self.ids.is_empty()
            || report.checks.len() != self.ids.len()
            || report.findings.iter().any(|finding| {
                self.scope.is_empty()
                    || finding.scope != self.scope
                    || finding.evidence.trim().is_empty()
                    || has_marker(&finding.evidence)
            })
        {
            return Invalid;
        }
        let mut seen = std::collections::HashSet::new();
        let mut failed = false;
        let mut incomplete = false;
        let mut bad_evidence = vec![];
        for check in &report.checks {
            if !self.ids.contains(&check.id)
                || !seen.insert(&check.id)
                || has_marker(&check.evidence)
                || check.evidence.trim().is_empty()
            {
                return Invalid;
            }
            match check.status.as_str() {
                "passed" => {
                    if !super::super::verification::valid_pass_evidence(&check.evidence) {
                        bad_evidence.push(&check.id);
                    }
                }
                "failed" => failed = true,
                "not_run" => incomplete = true,
                _ => return Invalid,
            }
        }
        let defects = failed || !report.findings.is_empty();
        let issue = match report.verdict.as_str() {
            "PASS" if defects || incomplete => return Invalid,
            "FIX" if incomplete && !defects => "has_not_run",
            "FIX" if !defects => "missing_defect",
            "PASS" | "FIX" if !bad_evidence.is_empty() => "insufficient_evidence",
            "PASS" => return Pass,
            "FIX" if incomplete => return Partial(json!(report)),
            "FIX" => return Fix(json!(report)),
            "BLOCKED" if incomplete && defects => "mixed_block",
            "BLOCKED" if self.read_only && !incomplete && !defects => SCOPE_BLOCK,
            "BLOCKED" => return Blocked,
            _ => return Invalid,
        };
        Correct(json!({"issue":issue,"checkIds":bad_evidence,"report":report}))
    }
}

pub(crate) fn review_outcome(text: &str, run: &Value, index: usize) -> ReviewOutcome {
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
            return ReviewOutcome::Blocked;
        }
    }
    // Deserialize directly to reject duplicate and unknown fields.
    let Some(report) =
        reply::extract_review_json(text).and_then(|raw| serde_json::from_str(raw).ok())
    else {
        return ReviewOutcome::Invalid;
    };
    let spec = ReviewSpec::new(run, step);
    let outcome = spec.classify(report);
    // A correction may add evidence, never erase a defect or turn an
    // unexecuted check into authorization to write. Match checks by host ID.
    let correction = &step["reviewCorrection"];
    if correction.is_object() && correction["runId"] == run["id"] {
        let previous = &correction["report"];
        if matches!(&outcome, ReviewOutcome::Correct(detail)
            if detail["issue"] == "mixed_block" || detail["issue"] == SCOPE_BLOCK)
        {
            return ReviewOutcome::Blocked;
        }
        if matches!(outcome, ReviewOutcome::Pass) {
            // Recheck the original report against the current requirements.
            // A stored correction label alone must never clear a real block.
            let allowed = if correction["issue"] == SCOPE_BLOCK {
                run["id"].is_string()
                    && serde_json::from_value(previous.clone()).is_ok_and(|report| {
                        matches!(spec.classify(report), ReviewOutcome::Correct(detail)
                            if detail["issue"] == SCOPE_BLOCK)
                    })
            } else {
                previous["verdict"] == "PASS"
            };
            if !allowed {
                return ReviewOutcome::Invalid;
            }
        }
        if let ReviewOutcome::Fix(updated) | ReviewOutcome::Partial(updated) = &outcome {
            if rows(&previous["findings"])
                .iter()
                .any(|finding| !rows(&updated["findings"]).contains(finding))
            {
                return ReviewOutcome::Invalid;
            }
            for check in rows(&updated["checks"]) {
                let Some(old) = rows(&previous["checks"])
                    .iter()
                    .find(|c| c["id"] == check["id"])
                else {
                    return ReviewOutcome::Invalid;
                };
                // A reported pass may lack evidence and need another check.
                // Leave failed and pending checks attached to their original IDs.
                if old["status"] == "failed" && old["evidence"] != check["evidence"]
                    || old["status"] != check["status"]
                        && !(old["status"] == "passed" && check["status"] == "not_run")
                {
                    return ReviewOutcome::Invalid;
                }
            }
        }
    }

    outcome
}

#[cfg(test)]
pub(crate) fn review_decision(text: &str, run: &Value, index: usize) -> Option<&'static str> {
    review_outcome(text, run, index).verdict()
}
