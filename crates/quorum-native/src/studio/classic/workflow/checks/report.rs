//! Read the report of a reviewer. The host knows the scope and the required
//! checks, so a slip in the form never costs the review: the host fills in what
//! it knows, keeps every defect that has a text and says exactly what is left.
use super::claims;
use super::proof::Doubt;
use super::receipts::ProofView;
use super::verdict::{Basis, Check, Finding, Review, ReviewSpec, has_marker};
use super::*;
use crate::source::hide_values;
use serde::Deserialize;
use serde_json::Map;

#[cfg(test)]
mod tests;

const NOT_REPORTED: &str = "검토 보고에 이 항목이 없습니다.";
const COMMAND: usize = 300;
const FOLDER: usize = 10000;

#[derive(Deserialize)]
struct Loose {
    message: Option<Value>,
    verdict: Option<Value>,
    checks: Option<Vec<LooseCheck>>,
    findings: Option<Vec<LooseFinding>>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LooseCheck {
    id: Option<Value>,
    status: Option<Value>,
    basis: Option<Value>,
    evidence: Option<Value>,
    failed_before: Option<Value>,
    only_failed_before: Option<Value>,
    verification_id: Option<Value>,
    recheck_command: Option<Value>,
    recheck_cwd: Option<Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LooseFinding {
    Text(String),
    Fields(Map<String, Value>),
}

fn word(value: &Option<Value>) -> &str {
    value.as_ref().and_then(Value::as_str).unwrap_or_default()
}

fn usable(text: &str) -> bool {
    !text.trim().is_empty() && !has_marker(text)
}

/// The words of a defect without lines that only state a verdict.
pub(super) fn described(text: &str) -> Option<String> {
    let text = if has_marker(text) {
        let lines = text.lines().filter(|line| !has_marker(line));
        lines.collect::<Vec<_>>().join("\n")
    } else {
        text.to_owned()
    };
    (!text.trim().is_empty()).then_some(text)
}

/// The names in a list, or nothing if it holds anything else.
fn tests(value: Option<&Value>) -> Vec<String> {
    let list = value.and_then(|list| serde_json::from_value(list.clone()).ok());
    list.unwrap_or_default()
}

fn status(value: &Option<Value>) -> Option<&'static str> {
    let name = word(value).trim().to_ascii_lowercase();
    match name.replace([' ', '-'], "_").as_str() {
        "passed" | "pass" => Some("passed"),
        "failed" | "fail" => Some("failed"),
        "not_run" | "skipped" => Some("not_run"),
        _ => None,
    }
}

// A command is only useful in the form the host can run again.
fn plain(value: &Option<Value>, max: usize) -> String {
    let text = word(value);
    if text.len() > max || text.chars().any(char::is_control) {
        return String::new();
    }
    text.to_owned()
}

impl LooseCheck {
    fn read(&self, id: &str, status: &str) -> Check {
        Check {
            id: id.to_owned(),
            status: status.to_owned(),
            basis: match word(&self.basis).trim() {
                "inspection" => Some(Basis::Inspection),
                "command" => Some(Basis::Command),
                _ => None,
            },
            recheck_command: plain(&self.recheck_command, COMMAND),
            recheck_cwd: plain(&self.recheck_cwd, FOLDER),
            evidence: hide_values(word(&self.evidence)),
            failed_before: tests(self.failed_before.as_ref()),
            only_failed_before: self.only_failed_before == Some(json!(true)),
            verification_id: word(&self.verification_id).to_owned(),
        }
    }
}

impl LooseFinding {
    /// All that was written about the defect, in whichever field.
    fn text(&self) -> String {
        let fields = match self {
            Self::Text(text) => return text.clone(),
            Self::Fields(fields) => fields,
        };
        let main = fields.get("evidence").and_then(Value::as_str);
        let rest = fields
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "scope" | "evidence"))
            .filter_map(|(key, value)| match value {
                Value::String(text) => Some(text.clone()),
                Value::Number(n) => Some(format!("{key} {n}")),
                _ => None,
            });
        main.map(str::to_owned)
            .into_iter()
            .chain(rest)
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Whether a report says PASS. Only then it matters that every result is fresh.
pub(crate) fn claims_pass(text: &str) -> bool {
    reply::extract_review_json(text)
        .and_then(|raw| serde_json::from_str::<Loose>(raw).ok())
        .is_some_and(|loose| word(&loose.verdict).trim().eq_ignore_ascii_case("PASS"))
}

/// Folders of the checks that the report asks to run again.
pub(super) fn declared(text: &str) -> impl Iterator<Item = String> {
    reply::extract_review_json(text)
        .and_then(|raw| serde_json::from_str::<Loose>(raw).ok())
        .and_then(|loose| loose.checks)
        .into_iter()
        .flatten()
        .map(|check| check.read("", status(&check.status).unwrap_or("not_run")))
        .filter(Check::left_out)
        .map(|check| check.recheck_cwd)
}

pub(super) struct Reading {
    pub(super) report: Review,
    /// What the reviewer has to correct before this report can count as a pass.
    pub(super) problems: Vec<String>,
    /// What it leaves open in its own words.
    pub(super) doubts: Vec<Doubt>,
    /// Open items with an ID that is none of the required ones.
    pub(super) strays: Vec<Check>,
}

// How much a row says against the change. The worse of two rows counts.
fn weight(status: &str) -> u8 {
    match status {
        "failed" => 2,
        "not_run" => 1,
        _ => 0,
    }
}

impl ReviewSpec {
    /// Nothing when the text is not one JSON object with every field at most once.
    pub(super) fn read(&self, text: &str, proofs: &ProofView) -> Option<Reading> {
        let raw = reply::extract_review_json(text)?;
        let loose: Loose = serde_json::from_str(raw).ok()?;
        let mut problems = Vec::new();
        let mut findings: Vec<_> = loose
            .findings
            .iter()
            .flatten()
            .filter_map(|finding| described(&hide_values(&finding.text())))
            .collect();
        let mut doubts = Vec::new();
        let (checks, strays) = self.rows(&loose, proofs, &mut findings, &mut problems, &mut doubts);
        let mut message = hide_values(word(&loose.message));
        let mut verdict = word(&loose.verdict).trim().to_ascii_uppercase();
        if !matches!(verdict.as_str(), "PASS" | "FIX" | "BLOCKED") {
            problems.push("verdict는 PASS, FIX, BLOCKED 중 하나여야 합니다.".into());
            verdict = "BLOCKED".into();
        }
        if has_marker(&message) {
            // A second verdict in the text can say something else.
            problems.push("message에 판정 표식이 있습니다. 요약만 적으세요.".into());
            verdict = "BLOCKED".into();
        }
        if message.trim().is_empty() {
            message = "검토 요약이 없습니다.".into();
        }
        if !loose.other.is_empty() {
            let names: Vec<_> = loose.other.keys().map(String::as_str).take(5).collect();
            problems.push(format!(
                "정해지지 않은 필드는 읽지 않습니다: {}. 결함은 findings에, 설명은 message에 적으세요.",
                names.join(", ")
            ));
        }
        let findings = findings
            .into_iter()
            .map(|evidence| Finding {
                scope: self.scope.clone(),
                evidence,
            })
            .collect();
        Some(Reading {
            report: Review {
                message,
                verdict,
                checks,
                findings,
            },
            problems,
            doubts,
            strays,
        })
    }

    // Exactly one row for each required check, in the order of the report, and
    // the open ones that belong to none of them.
    fn rows(
        &self,
        loose: &Loose,
        proofs: &ProofView,
        findings: &mut Vec<String>,
        problems: &mut Vec<String>,
        doubts: &mut Vec<Doubt>,
    ) -> (Vec<Check>, Vec<Check>) {
        // The host knows these folders, and any other text can hold a value.
        let read = |raw: &LooseCheck, id: &str, status: &str| {
            let mut row = raw.read(id, status);
            if proofs.folder(&row.recheck_cwd).is_none() {
                row.recheck_cwd = hide_values(&row.recheck_cwd);
            }
            row
        };
        let (mut rows, mut strays): (Vec<Check>, Vec<Check>) = Default::default();
        let mut unknown = Vec::new();
        for raw in loose.checks.iter().flatten() {
            let id = word(&raw.id).trim();
            let status = status(&raw.status);
            if !self.ids.iter().any(|known| known == id) {
                let id = bounded(&json!(hide_values(id)), 60);
                if let Some(status @ ("failed" | "not_run")) = status {
                    let mut row = read(raw, &id, status);
                    settle(&mut row, proofs, problems);
                    doubts.push(Doubt::stray(&row, proofs));
                    match row.status.as_str() {
                        "failed" => findings.push(row.evidence),
                        _ => strays.push(row),
                    }
                }
                if status == Some("not_run") {
                    problems.push(format!(
                        "검사 {id}: 필수 검사 목록에 없는 ID인데 status가 not_run입니다. 필수 검사에 필요한 확인이면 그 검사의 status를 not_run으로 바꾸고 이유와 명령을 옮겨 적으세요. 필요하지 않으면 이 항목을 빼고 message에 적으세요."
                    ));
                }
                unknown.push(id);
                continue;
            }
            if status.is_none() {
                problems.push(format!(
                    "검사 {id}의 status는 passed, failed, not_run 중 하나여야 합니다."
                ));
            }
            let row = read(raw, id, status.unwrap_or("not_run"));
            if status.is_some() && claims::leaves_open(&row, proofs) {
                doubts.push(Doubt::of(&row, proofs));
            }
            let Some(kept) = rows.iter_mut().find(|r| r.id == id) else {
                rows.push(row);
                continue;
            };
            let spare = if weight(&row.status) > weight(&kept.status) {
                std::mem::replace(kept, row)
            } else {
                row
            };
            if spare.status == "failed" && spare.evidence != kept.evidence {
                findings.extend(described(&spare.evidence));
            }
        }
        for row in &mut rows {
            settle(row, proofs, problems);
            locate(row, proofs, problems);
        }
        let missing: Vec<_> = self
            .ids
            .iter()
            .filter(|id| !rows.iter().any(|row| row.id == **id))
            .cloned()
            .collect();
        if !missing.is_empty() {
            let mut problem = format!(
                "checks에 필수 검사 ID가 빠졌습니다: {}.",
                missing.join(", ")
            );
            if !unknown.is_empty() {
                problem.push_str(&format!(" 목록에 없는 ID: {}.", unknown.join(", ")));
            }
            problems.push(problem);
        }
        rows.extend(
            missing
                .into_iter()
                .map(|id| Check::not_run(id, NOT_REPORTED)),
        );
        (rows, strays)
    }
}

// The host runs a check again only in a folder that belongs to the review.
fn locate(row: &mut Check, proofs: &ProofView, problems: &mut Vec<String>) {
    if let Some(folder) = proofs.folder(&row.recheck_cwd) {
        row.recheck_cwd = folder.to_owned();
    } else if proofs.active && row.left_out() {
        problems.push(format!(
            "검사 {}: recheckCwd의 폴더({})에서는 검사를 실행할 수 없습니다. 주 프로젝트나 연결 저장소의 루트에서 실행할 명령을 적고, 주 프로젝트라면 recheckCwd를 비우세요.",
            row.id,
            bounded(&json!(row.recheck_cwd), 60)
        ));
    }
}

// A claim needs a reason that a person can follow. A result of the host is one.
fn settle(row: &mut Check, proofs: &ProofView, problems: &mut Vec<String>) {
    if row.status == "failed" {
        row.evidence = described(&row.evidence).unwrap_or_default();
    }
    if usable(&row.evidence) {
        return;
    }
    let empty = row.evidence.trim().is_empty();
    row.evidence = match row.status.as_str() {
        "not_run" => "이유를 적지 않았습니다.",
        "passed" if empty && proofs.confirms(&row.id, &row.verification_id, false) => {
            "호스트가 실행한 검사로 확인했습니다."
        }
        "failed" if empty && proofs.failed(&row.id) => "호스트가 실행한 검사가 실패했습니다.",
        _ => {
            problems.push(if empty {
                format!(
                    "검사 {}의 evidence가 비어 있습니다. 직접 확인한 값과 위치를 적으세요.",
                    row.id
                )
            } else {
                format!(
                    "검사 {}의 evidence에 판정 표식이 있습니다. 확인한 내용만 적으세요.",
                    row.id
                )
            });
            row.status = "not_run".into();
            "근거를 적지 않았습니다."
        }
    }
    .into();
}
