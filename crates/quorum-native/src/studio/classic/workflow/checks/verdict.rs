//! Bind review claims to this step's host-owned requirements. An agent
//! observation never satisfies the separate project command gate.
use super::receipts::ProofView;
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

impl Review {
    // An evidence correction cannot re-run other failed commands. Use the
    // frozen report for those failures, even if the reviewer paraphrased
    // them. Only a live, unchanged checkout and the same explicit FIX may
    // do this. Never fill in statuses or promote a BLOCKED report.
    fn retain_failed_commands(&mut self, prior: Review, proofs: &ProofView) {
        if self.verdict != "FIX" || prior.verdict != "FIX" {
            return;
        }
        let mut retained = false;
        for old in prior.checks {
            if old.status != "failed"
                || old.basis != Some(Basis::Command)
                || !proofs.failed(&old.id)
            {
                continue;
            }
            if let Some(now) = self
                .checks
                .iter_mut()
                .find(|c| c.id == old.id && c.status == old.status && c.basis == old.basis)
            {
                *now = old;
                retained = true;
            }
        }
        if retained {
            for finding in prior.findings {
                if !self
                    .findings
                    .iter()
                    .any(|f| f.scope == finding.scope && f.evidence == finding.evidence)
                {
                    self.findings.push(finding);
                }
            }
        }
    }
}

// A file or design inspection is the reviewer's own assessment. An executed
// check is a claim about a host event and needs a matching live receipt.
#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Basis {
    Inspection,
    Command,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    pub(super) id: String,
    pub(super) status: String,
    // Older structured reviews did not label inspections. They can never
    // satisfy an outstanding command or substitute for the project gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    basis: Option<Basis>,
    #[serde(
        default,
        rename = "recheckCommand",
        skip_serializing_if = "String::is_empty"
    )]
    pub(super) recheck_command: String,
    #[serde(
        default,
        rename = "recheckCwd",
        skip_serializing_if = "String::is_empty"
    )]
    pub(super) recheck_cwd: String,
    evidence: String,
    #[serde(default, rename = "verificationId", skip_serializing)]
    verification_id: String,
}

pub(super) fn declared_roots(text: &str) -> impl Iterator<Item = String> {
    reply::extract_review_json(text)
        .and_then(|raw| serde_json::from_str::<Review>(raw).ok())
        .into_iter()
        .flat_map(|r| r.checks)
        .filter(|c| {
            c.status == "not_run"
                && crate::terminal::review_check(&c.recheck_command)
                && !crate::terminal::requests_inventory(&c.recheck_command)
        })
        .map(|c| c.recheck_cwd)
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
    for id in requirements::review_ids(run, step) {
        if !ids.contains(&id) {
            ids.push(id);
        }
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
            "basis":{"type":"string","enum":["inspection","command"]},
            "evidence":string, "verificationId":string,"recheckCommand":string,"recheckCwd":string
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
message에는 요약을 적고 checks 배열에는 requiredCheckIds의 각 ID에 해당하는 객체를 한 개씩 넣으세요. 각 항목에는 id, status, basis, evidence, verificationId, recheckCommand, recheckCwd가 필요합니다. not_run이면 recheckCommand에는 테스트 목록을 조회하는 명령을 제외하고 실제로 실행할 검증 명령만 넣으세요. 연결 저장소의 검사라면 recheckCwd에 해당 루트의 절대 경로를 넣고 주 프로젝트라면 빈 문자열을 넣으세요. 명령 안에 경로나 설명을 덧붙이지 마세요. 명령으로 확인할 수 없거나 이미 통과했으면 빈 문자열입니다. 이 필드만으로 명령이 실행되지 않습니다. 빌드·정적 검사·파일 해시도 재검증할 때는 quorum_run_command에 checkId를 지정하세요. quorum_run_command로 테스트를 실행했다면 해당 ID의 마지막 완전한 통과 결과(verification.complete=true 또는 verification.coverage.complete=true)에 있는 verification.id를 verificationId에 그대로 넣으세요. 그 외에는 빈 문자열입니다. 이전 호출의 ID를 재사용하지 마세요. 건너뛴 항목은 실제 통과를 확인할 때까지 not_run입니다. 별도로 통과한 검사는 passed로 기록하고 이전 시도의 경과는 message에 적으세요.
각 항목에 basis도 넣으세요. 직접 파일·설계·산출물을 검토했다면 inspection입니다. 필수 명령이나 테스트를 검증한다면 command이고, 통과에는 이번 checkId로 발급된 verification.complete=true 또는 verification.coverage.complete=true인 결과의 verificationId가 필요합니다. 실행할 수 없는 검사를 inspection으로 대신하지 마세요. 이번에 실행한 필수 검사 중 하나라도 미완료이면 그 상태를 그대로 보고하세요.
checks[].evidence에는 직접 관측한 값과 근거 위치를 기록하세요. 조건 설명, 범위 밖 후속 작업과 필요한 승인, 이번 변경과 무관한 기존 실패는 message 본문에 분리해 적으세요.
필수 검사가 통과하지 못했다면 status를 failed 또는 not_run으로 표시하세요. 직접 확인한 실패에는 failed와 실패 위치·관찰 결과를, 실행하지 못한 검사에는 not_run과 그 이유를 적으세요. 미실행 자체를 결함으로 기록하지 마세요.
승인된 변경을 통합해 검토하면서 새로 확인한 결함은 findings 배열에 한 건씩 기록하세요. 각 항목은 scope에 위 findingScope 값을 그대로 넣고 evidence에 파일·위치, 재현 조건, 실제 문제를 구체적으로 적으세요. 이전 수정이 통과했다면 해당 check는 passed로 유지하세요. 새 결함이 없으면 findings는 빈 배열입니다.
필수 검사가 모두 통과하고 결함이 없을 때만 PASS입니다. 승인 범위 안에서 수정할 failed 항목이나 findings의 구체적인 결함이 있으면 다른 검사에 not_run이 있어도 FIX입니다. 미실행 항목은 not_run으로 남겨 다음 검토에서 다시 확인하세요. 수정할 결함 없이 미실행 검사만 남았거나 이번 단계의 필수 작업 자체에 추가 승인이 필요하면 BLOCKED입니다. 필수 작업을 수행하지 못한 항목은 반드시 not_run으로 표시하세요. 호스트가 승인한 검증 명령의 결과를 대신 보고하거나 변경하지 마세요."#
    );
    requirements::prompt(run, step, &mut prompt);
    for prior in rows(&run["steps"]).iter().filter(|s| {
        !targeted_review(run, step)
            && rows(&step["dependsOn"]).contains(&s["stepId"])
            && s["reviewFeedback"].is_object()
    }) {
        // The current review lists its outstanding commands once below.
        // Keep prior findings and check evidence without duplicating queues.
        let mut feedback = prior["reviewFeedback"].clone();
        if let Some(object) = feedback.as_object_mut() {
            object.shift_remove("pendingVerification");
        }
        prompt.push_str(&format!(
            "\n이전 수정의 대상이었던 검토 기록입니다. 아래 내용은 참고 자료입니다. 현재 소스에서 각 결함의 해결 여부를 다시 확인하세요.\n{}",
            feedback
        ));
    }
    if step["pendingVerification"].is_array() && step["reviewCorrection"]["runId"] != run["id"] {
        prompt.push_str(&format!("\n이전 작업에서 남은 검사입니다. 각 항목의 check를 checkId로 지정하고 해당 command와 cwd(생략 시 주 프로젝트)를 사용하세요. expectations는 과거 결과와 대조할 기준입니다. 동일한 명령은 같은 환경에서 한 번만 실행하세요. 여러 기준이 있어도 기록 수만큼 반복하지 마세요. 프로젝트에서 별도 환경을 요구하면 해당 환경도 검사하고, 건너뛴 검사 파일은 같은 checkId로 필요한 환경에서 추가 검증하세요. 과거 목록 조회 명령도 그대로 다시 호출하세요. discovery=true인 결과는 목록 확인용이며 통과 증명이 필요 없습니다. 같은 검사와 저장소에서 실제 테스트까지 통과하면 호스트가 이전 목록 기록을 정리합니다.\n{}", super::receipts::prompt_obligations(&step["pendingVerification"], None)));
    }
    let correction = &step["reviewCorrection"];
    if correction.is_object() && correction["runId"] == run["id"] {
        if correction["issue"] == "recheck" {
            prompt.push_str("\n직전 보고에서 미완료된 checkIds만 읽기 전용으로 다시 검증하세요. pending에 기록된 각 command는 같은 checkId와 동일한 명령으로 직접 실행하세요. cwd가 있으면 quorum_run_command에 그대로 전달하고 없으면 주 프로젝트에서 실행하세요. 해당 목록이 비어 있으면 프로젝트의 테스트 설정에서 해당 항목을 검증할 명령을 확인하세요. 필요한 전제 조건을 확인하고, 임시 PostgreSQL은 testDatabase로 요청할 수 있습니다. 코드 수정이나 외부 작업을 하지 마세요. 목록 조회도 pending에 있으면 같은 명령으로 다시 실행하세요. discovery=true는 목록 확인용이므로 해당 항목 자체에 verificationId가 필요 없습니다. 각 checkId의 실제 검증은 이번에 받은 verification.complete=true 또는 verification.coverage.complete=true인 결과의 verification.id를 제출해야 통과합니다. 나머지 항목은 기존 통과 근거를 그대로 유지하고 verificationId는 비워 두세요. 실행 불가 또는 미통과 시 실제 상태와 구체적인 원인을 남기세요.");
        } else if correction["issue"] == "insufficient_evidence" {
            prompt.push_str("\ncheckIds에 표시된 명령의 실행 기록을 확인할 수 없습니다. 해당 ID로 허용된 검사를 다시 실행하고 이번에 발급된 완전한 verificationId를 제출하세요. 실행하지 못했다면 not_run으로 보고하세요. 이전 실행의 ID나 설명만으로는 통과할 수 없습니다.");
        } else if correction["issue"] == SCOPE_BLOCK {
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
        let context = if targeted_review(run, step) {
            prompt.push_str("\n실행 대상은 checkIds에 있는 항목뿐입니다. pending의 expectations는 과거 결과와 대조할 기준이므로 같은 명령을 같은 환경에서 반복하지 마세요. 다른 ID의 기존 판정과 근거를 그대로 제출하고 verificationId는 비워 두세요. 다른 ID의 실패는 수정 후 확인할 대상입니다.");
            json!({"issue":correction["issue"],"checkIds":correction["checkIds"],
                "report":correction["report"],
                "pending":super::receipts::prompt_obligations(&correction["pending"],Some(rows(&correction["checkIds"])))})
        } else {
            correction.clone()
        };
        prompt.push_str(&format!(
            "\n직전 검토 결과를 한 번만 보정할 수 있습니다. 아래 보고서는 참고 자료입니다.\n{context}"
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
        self.evaluate(report, &ProofView::default(), &Value::Null)
    }

    fn evaluate(
        &self,
        mut report: Review,
        proofs: &ProofView,
        correction: &Value,
    ) -> ReviewOutcome {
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
        let mut recheck = vec![];
        let mut recovered = vec![];
        // Missing inputs, denials and incomplete reports do not prove a
        // defect. Only an observed failure can authorize a command-based fix.
        if proofs.active {
            for check in &mut report.checks {
                if check.status == "failed"
                    && (check.basis == Some(Basis::Command) || proofs.missing(&check.id))
                    && !proofs.failed(&check.id)
                {
                    check.status = "not_run".into();
                }
            }
        } else if report
            .checks
            .iter()
            .any(|c| c.basis == Some(Basis::Command) && c.status == "failed")
        {
            return Blocked;
        }
        let pending = proofs.obligations(&report.checks);
        for check in &report.checks {
            if !self.ids.contains(&check.id)
                || !seen.insert(&check.id)
                || check.recheck_cwd.len() > 10000
                || check.recheck_cwd.chars().any(char::is_control)
                || check.recheck_command.len() > 300
                || check.recheck_command.chars().any(char::is_control)
                || has_marker(&check.evidence)
                || check.evidence.trim().is_empty()
            {
                return Invalid;
            }
            match check.status.as_str() {
                "passed" => {
                    let receipt = &check.verification_id;
                    let must_prove = rows(&correction["checkIds"])
                        .iter()
                        .any(|id| id == &check.id);
                    let old = rows(&correction["report"]["checks"])
                        .iter()
                        .find(|c| c["id"] == check.id);
                    if !must_prove
                        && old.is_some_and(|c| {
                            c["status"] != "passed"
                                || c["evidence"] != check.evidence
                                || c["basis"] != json!(check.basis)
                        })
                    {
                        return Invalid;
                    }
                    let covered = proofs.confirms(&check.id, receipt, true)
                        || !must_prove
                            && old.is_some()
                            && rows(&correction["recovered"])
                                .iter()
                                .any(|id| id == &check.id);
                    if covered {
                        recovered.push(&check.id);
                    }
                    if proofs.missing(&check.id) {
                        recheck.push(&check.id);
                    }
                    // Never infer whether a command ran from a sentence.
                    // Host failures are tracked even when no ID is cited.
                    let command_claim = (check.basis == Some(Basis::Command)
                        || !check.recheck_command.is_empty())
                        && old.is_none();
                    if (!receipt.is_empty() || must_prove || command_claim)
                        && !proofs.confirms(&check.id, receipt, false)
                    {
                        bad_evidence.push(&check.id);
                    }
                }
                "failed" => failed = true,
                "not_run" => {
                    incomplete = true;
                    recheck.push(&check.id);
                }
                _ => return Invalid,
            }
        }
        let defects = failed || !report.findings.is_empty();
        let key = proofs.recheck_key(&report.checks, &pending);
        if key.is_some()
            && !recheck.is_empty()
            && recheck
                .iter()
                .all(|id| rows(&pending).iter().any(|s| s["check"] == **id))
            && bad_evidence.iter().all(|id| recheck.contains(id))
            && !defects
            && matches!(report.verdict.as_str(), "BLOCKED" | "FIX" | "PASS")
        {
            return Correct(json!({"issue":"recheck","checkIds":recheck,"report":report,
                "pending":pending,"revision":key,"recovered":recovered}));
        }
        if !recheck.is_empty() && report.verdict == "FIX" && defects && proofs.active {
            let remaining = rows(&pending).to_vec();
            if !remaining.is_empty() && bad_evidence.iter().all(|id| recheck.contains(id)) {
                let missing: Vec<_> = recheck.into_iter().cloned().collect();
                for item in &mut report.checks {
                    if missing.contains(&item.id) {
                        item.status = "not_run".to_owned();
                    }
                }
                let mut partial = json!(report);
                partial["pendingVerification"] = json!(remaining);
                return Partial(partial);
            }
        }
        if !recheck.is_empty() && report.verdict == "PASS" {
            return Invalid;
        }
        let issue = match report.verdict.as_str() {
            "PASS" if defects || incomplete => return Invalid,
            "FIX" if incomplete && !defects => "has_not_run",
            "FIX" if !defects => "missing_defect",
            "PASS" | "FIX" if !bad_evidence.is_empty() => "insufficient_evidence",
            "PASS" => return Pass,
            "FIX" => {
                let mut result = json!(report);
                if !rows(&pending).is_empty() {
                    result["pendingVerification"] = pending;
                }
                return if incomplete {
                    Partial(result)
                } else {
                    Fix(result)
                };
            }
            "BLOCKED" if incomplete && defects => "mixed_block",
            "BLOCKED" if self.read_only && !incomplete && !defects => SCOPE_BLOCK,
            "BLOCKED" => return Blocked,
            _ => return Invalid,
        };
        Correct(json!({"issue":issue,"checkIds":bad_evidence,"report":report,"pending":pending}))
    }
}

#[cfg(test)]
pub(crate) fn review_outcome(text: &str, run: &Value, index: usize) -> ReviewOutcome {
    verified_outcome(text, run, index, &ProofView::default())
}

pub(crate) fn verified_outcome(
    text: &str,
    run: &Value,
    index: usize,
    proofs: &ProofView,
) -> ReviewOutcome {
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
                    || verification_status(result) != Some("passed"))
        {
            return ReviewOutcome::Blocked;
        }
    }
    // Deserialize directly to reject duplicate and unknown fields.
    let Some(mut report) =
        reply::extract_review_json(text).and_then(|raw| serde_json::from_str(raw).ok())
    else {
        return ReviewOutcome::Invalid;
    };
    if !proofs.active && !rows(&step["pendingVerification"]).is_empty() {
        return ReviewOutcome::Blocked;
    }
    let spec = ReviewSpec::new(run, step);
    let correction = &step["reviewCorrection"];
    if correction["issue"] == "recheck" && correction["runId"] == run["id"] {
        // No cached pass can discharge a previous omission. Rebuild the
        // obligations from the original report and the host's pending suites.
        let previous = &correction["report"];
        let required = &correction["checkIds"];
        let Ok(prior) = serde_json::from_value::<Review>(previous.clone()) else {
            return ReviewOutcome::Blocked;
        };
        let key = proofs.recheck_key(&prior.checks, &correction["pending"]);
        if !run["id"].is_string()
            || key.is_none()
            || correction["revision"].as_str() != key
            || rows(required).is_empty()
            || !rows(&previous["findings"]).is_empty()
            || matches!(spec.classify(prior), ReviewOutcome::Invalid)
            || rows(&previous["checks"]).iter().any(|check| {
                let missing = check["status"] == "not_run"
                    || rows(&correction["pending"])
                        .iter()
                        .any(|p| p["check"] == check["id"]);
                check["status"] == "failed" || missing != rows(required).contains(&check["id"])
            })
        {
            return ReviewOutcome::Blocked;
        }
        // A recheck can expose a real regression. Only the requested
        // command's fresh failure can move an omitted check into repair.
        // An unrelated finding or a denial is not such a failure.
        let mut outcome = spec.evaluate(report, proofs, correction);
        return match &mut outcome {
            ReviewOutcome::Pass => outcome,
            ReviewOutcome::Fix(detail) | ReviewOutcome::Partial(detail)
                if rows(&detail["findings"]).is_empty()
                    && rows(&detail["checks"]).iter().all(|check| {
                        if check["status"] == "failed" {
                            check["basis"] == "command"
                                && rows(required).contains(&check["id"])
                                && check["id"]
                                    .as_str()
                                    .is_some_and(|id| proofs.failed_recheck(id, correction))
                        } else {
                            check["status"] == "passed" || rows(required).contains(&check["id"])
                        }
                    }) =>
            {
                detail["observedProgress"] = proofs.corrected_progress(correction);
                outcome
            }
            _ => ReviewOutcome::Blocked,
        };
    }
    // A fresh receipt is still required after an invalid one. Dropping the
    // ID or relabelling the check as an inspection cannot clear that debt.
    let retry = correction["runId"] == run["id"] && correction["issue"] == "insufficient_evidence";
    if retry && proofs.active {
        let Ok(prior) = serde_json::from_value::<Review>(correction["report"].clone()) else {
            return ReviewOutcome::Blocked;
        };
        let key = proofs.recheck_key(&prior.checks, &correction["pending"]);
        if key.is_none() || key != correction["revision"].as_str() {
            return ReviewOutcome::Blocked;
        }
        report.retain_failed_commands(prior, proofs);
    }
    let mut outcome = spec.evaluate(
        report,
        proofs,
        if retry { correction } else { &Value::Null },
    );
    if let ReviewOutcome::Correct(detail) = &mut outcome {
        proofs.save_bindings(detail);
    }
    // A correction may add evidence, never erase a defect or turn an
    // unexecuted check into authorization to write. Match checks by host ID.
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
            // A targeted command retry cannot inspect a new defect. In
            // particular a denied command plus a new finding is no reason
            // to let a formerly clean review initiate a write.
            if retry
                && rows(&updated["findings"])
                    .iter()
                    .any(|finding| !rows(&previous["findings"]).contains(finding))
            {
                return ReviewOutcome::Blocked;
            }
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
                if retry
                    && old["status"] == "passed"
                    && check["status"] == "failed"
                    && check["basis"] == "command"
                    && rows(&correction["checkIds"]).contains(&check["id"])
                    && check["id"]
                        .as_str()
                        .is_some_and(|id| proofs.failed_recheck(id, correction))
                {
                    continue;
                }
                if old["status"] == "failed" && old["evidence"] != check["evidence"]
                    || old["status"] != check["status"]
                        && !(old["status"] == "passed" && check["status"] == "not_run")
                {
                    return ReviewOutcome::Invalid;
                }
            }
        }
    }

    if let ReviewOutcome::Fix(detail) | ReviewOutcome::Partial(detail) = &mut outcome {
        let snapshot = if retry {
            proofs.corrected_progress(correction)
        } else {
            proofs.observed_progress()
        };
        if !rows(&snapshot).is_empty() {
            detail["observedProgress"] = snapshot;
        }
    }
    outcome
}

#[cfg(test)]
pub(crate) fn review_decision(text: &str, run: &Value, index: usize) -> Option<&'static str> {
    review_outcome(text, run, index).verdict()
}
