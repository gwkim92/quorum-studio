//! One result for every ended run: what was reached, what is still open and
//! why. The stored run keeps the status its scheduler wrote, because retries,
//! merges and schedules read it. Only this projection tells missing proof
//! apart from a failure.
use super::checks::room_for;
use super::{
    Value, checks_possible, commit, enabled, failures, json, only_documents, permits_tests,
    request_message, reviewer, rooms, rows, steering, verification_status, vote,
};
use crate::studio::dispatch::copies::beyond;
use crate::{
    refusal, source,
    studio::{classic::integrations, dispatch::facts::MISSING, kept},
};
use std::{cmp::Reverse, collections::HashSet, path::Path};

mod solved;
pub(in crate::studio::classic) use solved::solved;
mod standing;
pub(super) use standing::{announced, standing};

const OPEN: usize = 8;
const NOTES: usize = 5;
const FILES: usize = 50;
const LABEL: usize = 160;
const EVIDENCE: usize = 240;
const DETAIL: usize = 200;

#[derive(Default)]
pub(super) struct Verdict {
    pub state: &'static str,
    pub cause: Option<&'static str>,
    detail: Option<String>,
    open: Vec<Value>,
    notes: Vec<String>,
    checks: Value,
    /// The review passed, and only a result of the tests is missing.
    pub reviewed: bool,
    /// Nor is anything else left that the user has to do.
    pub quiet: bool,
}

impl Verdict {
    fn new(state: &'static str, cause: Option<&'static str>) -> Self {
        Self {
            state,
            cause,
            ..Self::default()
        }
    }
}

// Stands for a key or a password in every language.
const MASK: &str = "•••";

/// Text written by an agent or a tool is data. Show one bounded line of it,
/// without the values of keys and passwords.
pub(super) fn line(text: &str, max: usize) -> Option<String> {
    let clean: String = source::hide_values(text)
        .replace(source::HIDDEN, MASK)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let masked = flat.contains(MASK) && !flat.contains(char::is_alphanumeric);
    if flat.is_empty() || masked {
        return None;
    }
    if flat.chars().count() <= max {
        return Some(flat);
    }
    let mut cut: String = flat.chars().take(max - 1).collect();
    cut.push('…');
    Some(cut)
}

/// A command with a mask is not the one that runs, nor is the sentence that
/// stands for a hidden text.
fn whole_command(command: &str) -> Option<String> {
    line(command, LABEL).filter(|shown| !shown.contains(MASK) && shown != source::UNCHECKED)
}

/// Why a step or a run stopped, in the shared vocabulary of the screen.
pub(crate) fn cause(code: &str) -> &'static str {
    match code {
        "QUOTA_LIMIT" => "quota",
        "LOGIN_REQUIRED" => "login",
        "OVERLOADED" => "overloaded",
        "OFFLINE" => "offline",
        "CONTEXT_FULL" => "context_full",
        "MODEL_UNAVAILABLE" => "model_missing",
        "CLAUDE_CANNOT_ASK" => "claude_unasked",
        "CODEX_CANNOT_ASK" => "codex_unasked",
        "CLI_MISSING"
        | "CLI_START"
        | "CLI_EXIT"
        | "DISCONNECTED"
        | "PROFILE_MISSING"
        | "SESSION_UNAVAILABLE" => "cli",
        "TIMEOUT" | "SILENT_STALL" => "timeout",
        "PERMISSION_REQUIRED" | "PROJECT_ACCESS" | "RETRY_GRANT" | "EDIT_DISABLED" => {
            "permission_full"
        }
        "PROJECT_PREREQUISITES" => "project",
        "VERIFY_FAILED" => "check_failed",
        "WORKTREE_CONFLICT" => "merge_conflict",
        "WORKTREE_CHANGED" | "WORKTREE_DIRTY" | "WORKTREE_APPROVED_CHANGED" => "merge_changed",
        "WORKTREE_REVIEW_CHANGED" => "source_changed",
        "INTERRUPTED" => "interrupted",
        "STOPPED" => "stopped_user",
        _ => "unknown",
    }
}

/// The cause a message shows. A held or unreviewed step is explained by the
/// run as a whole, every other step by its own code.
pub(super) fn step_cause(room: &Value, n: &Value, code: &str) -> &'static str {
    if matches!(
        code,
        "TASK_BLOCKED"
            | "REVIEW_BLOCKED"
            | "PERMISSION_REQUIRED"
            | "VERIFY_FAILED"
            | "VERIFY_INCOMPLETE"
    ) {
        if let Some(cause) = verdict(room, n).and_then(|v| v.cause) {
            return cause;
        }
    }
    cause(code)
}

fn code(n: &Value) -> &str {
    n["error"]
        .as_str()
        .or(n["accepted"]["code"].as_str())
        .unwrap_or_default()
}

fn writer(step: &Value) -> bool {
    step["role"] == "work" && step["write"] == true
}

fn edits(n: &Value) -> bool {
    n["write"] == true && rows(&n["steps"]).iter().any(writer)
}

fn all_done(n: &Value) -> bool {
    let steps = rows(&n["steps"]);
    !steps.is_empty() && steps.iter().all(|s| s["status"] == "done")
}

// Everything that was asked for exists; only its review has not passed. A
// note that got no answer after that takes nothing away.
fn work_finished(n: &Value) -> bool {
    let (reviews, rest): (Vec<_>, Vec<_>) = rows(&n["steps"])
        .iter()
        .partition(|s| s["role"] == "review");
    !reviews.is_empty()
        && rest.iter().any(|s| s["role"] == "work")
        && rest
            .iter()
            .all(|s| s["status"] == "done" || s["role"] == "steer" && steering::review_ended(n))
}

fn reverted(room: &Value, n: &Value) -> bool {
    if n["error"] == "RESTORED" {
        return true;
    }
    let mut changes = rows(&room["nativeCheckpoints"])
        .iter()
        .filter(|c| n["batch"].is_string() && c["batch"] == n["batch"])
        .flat_map(|c| rows(&c["changes"]))
        .peekable();
    changes.peek().is_some() && changes.all(|f| f["undone"] == true)
}

/// The result of an ended run, or nothing while it is still running.
pub(super) fn verdict(room: &Value, n: &Value) -> Option<Verdict> {
    let status = n["status"].as_str()?;
    if !matches!(status, "done" | "failed" | "stopped" | "blocked" | "error") {
        return None;
    }
    Some(if reverted(room, n) {
        Verdict::new("reverted", None)
    } else if n["accepted"].is_object() && status == "done" {
        accepted(room, n)
    } else {
        match status {
            "done" => finished(room, n),
            "stopped" if stopped_before_landing(n) => unmerged(n),
            "stopped" => match n["error"].as_str() {
                Some(code @ ("INTERRUPTED" | "SAVE_FAILED")) => {
                    failure("interrupted", &Value::Null, code)
                }
                _ => Verdict::new("stopped", Some("stopped_user")),
            },
            _ => unfinished(room, n),
        }
    })
}

// The user took the result as it is. Keep saying what nobody confirmed.
fn accepted(room: &Value, n: &Value) -> Verdict {
    let passed = n["accepted"]["code"].is_null();
    let mut verdict = Verdict {
        state: "accepted",
        cause: None,
        detail: None,
        ..if passed { proven(n) } else { unproven(room, n) }
    };
    if !verdict.open.is_empty() {
        let note = "확인하지 못한 항목을 남기고 완료로 처리했습니다.";
        verdict.notes.insert(0, note.into());
    }
    verdict
}

fn finished(room: &Value, n: &Value) -> Verdict {
    if n["awaitingReply"] == true || !edits(n) {
        return Verdict::new("answered", None);
    }
    let mut verdict = proven(n);
    let (state, cause, detail) = if verdict.state != "done" {
        verdict.reviewed = n["proof"]["reviewed"] == true && !commit::unfounded(room, n);
        verdict.quiet = verdict.reviewed && commit::left(room, n).is_none();
        return verdict;
    } else if let Some(detail) = commit::left(room, n) {
        ("blocked", "user_action", detail)
    } else if commit::unfounded(room, n) {
        (
            "unverified",
            "unknown",
            "이 실행은 파일을 바꾸지 않았습니다.",
        )
    } else {
        return verdict;
    };
    Verdict {
        state,
        cause: Some(cause),
        detail: Some(detail.into()),
        ..verdict
    }
}

fn proven(n: &Value) -> Verdict {
    proof(n).unwrap_or_else(|| Verdict {
        checks: check_counts(n),
        notes: passed_check(n).into_iter().collect(),
        ..Verdict::new("done", None)
    })
}

fn unfinished(room: &Value, n: &Value) -> Verdict {
    let code = code(n);
    if only_landing_left(n) && code != "REVIEW_BLOCKED" {
        return unmerged(n);
    }
    if failures::blocked(n) {
        return held(room, n);
    }
    if work_finished(n) {
        return unproven(room, n);
    }
    let step = rows(&n["steps"])
        .iter()
        .find(|s| s["status"] == "failed")
        .unwrap_or(&Value::Null);
    let mut verdict = failure("failed", step, code);
    if let Some(text) = standing(n) {
        verdict.detail = line(&text, DETAIL);
    }
    verdict
}

// A code without its own cause still owes the user an explanation, and one
// that is about a permission has to say which.
fn failure(state: &'static str, step: &Value, code: &str) -> Verdict {
    let cause = cause(code);
    let vague = cause == "unknown" || cause == "permission_full" && code != "PERMISSION_REQUIRED";
    let hint = || vague.then(|| failures::details(code, step).1);
    Verdict {
        detail: step["errorDetail"]
            .as_str()
            .or_else(hint)
            .and_then(|s| line(s, DETAIL)),
        ..Verdict::new(state, Some(cause))
    }
}

// The steps are done, or the user took the private copy as it was.
fn only_landing_left(n: &Value) -> bool {
    n["isolated"] == true && (all_done(n) || n["accepted"].is_object())
}

/// Stop or the end of the app came when only the way into the project was
/// left. Its result still waits in the copy.
pub(super) fn stopped_before_landing(n: &Value) -> bool {
    n["status"] == "stopped" && only_landing_left(n) && kept::unfinished(n) && !gone(n)
}

// The reviewed result is kept in its own copy until the project takes it.
fn unmerged(n: &Value) -> Verdict {
    let code = code(n);
    let state = if code == MISSING {
        "failed"
    } else {
        "merge_pending"
    };
    let verdict = failure(state, &Value::Null, code);
    let said = if matches!(code, "STOPPED" | "INTERRUPTED") {
        // The cause alone sounds as if the work were not finished.
        "작업은 마쳤지만 결과를 아직 프로젝트에 반영하지 않았습니다.".into()
    } else {
        // Which files are in the way, if the refusal named them.
        let known = verdict.detail.as_deref().unwrap_or_default();
        refusal::recorded(known, code, &n["refused"])
    };
    Verdict {
        detail: line(&said, DETAIL),
        ..verdict
    }
}

fn held(room: &Value, n: &Value) -> Verdict {
    let step = failures::blocked_step(n).unwrap_or(&Value::Null);
    // Nothing is missing here. The second sentence says what going on does.
    if let Some(text) = integrations::unanswered(step) {
        return Verdict {
            detail: text.split_once(". ").map(|(_, next)| next.to_owned()),
            ..Verdict::new("blocked", Some("unanswered"))
        };
    }
    let said = report(room, n, step)["text"]
        .as_str()
        .and_then(|s| line(s, DETAIL));
    let cause = if n["error"] == "PROJECT_PREREQUISITES" {
        "project"
    } else {
        match (step["blockedReason"].as_str(), step["blockedNeed"].as_str()) {
            (_, Some("testShell")) => "permission_tests",
            (_, Some("fullAccess" | "computerUse")) | (Some("permission"), _) => "permission_full",
            (Some("external"), need) if need != Some("userAction") || said.is_none() => "external",
            _ => "user_action",
        }
    };
    let hint = || line(failures::details(code(n), step).1, DETAIL);
    Verdict {
        detail: said.or_else(|| (cause == "user_action").then(hint).flatten()),
        ..Verdict::new("blocked", Some(cause))
    }
}

pub(super) fn review_step(n: &Value) -> &Value {
    let reviews = || rows(&n["steps"]).iter().filter(|s| s["role"] == "review");
    reviews()
        .find(|s| s["status"] == "failed")
        .or_else(|| reviews().find(|s| s["status"] != "done"))
        .or_else(|| reviews().next_back())
        .unwrap_or(&Value::Null)
}

pub(super) fn report<'a>(room: &'a Value, n: &'a Value, step: &'a Value) -> &'a Value {
    rows(&room["messages"])
        .iter()
        .rev()
        .find(|m| {
            step["stepId"].is_string()
                && m["nativeStep"] == step["stepId"]
                && m["error"] != true
                && request_message(n, m)
        })
        .unwrap_or(&Value::Null)
}

/// The checks of a report. The word of a reviewer that a check passed does
/// not count where the host itself saw the command fail.
pub(super) fn checks(step: &Value, report: &Value) -> Vec<Value> {
    let mut checks = rows(&report["nativeChecks"]).to_vec();
    let admitted = checks.iter().filter(|c| c["status"] == "failed").count() as u64;
    if step["reviewStats"]["failed"].as_u64().unwrap_or_default() <= admitted {
        return checks;
    }
    for check in checks.iter_mut().filter(|c| c["status"] == "passed") {
        let unmet = rows(&step["pendingVerification"])
            .iter()
            .find(|p| p["check"] == check["id"]);
        if let Some(unmet) = unmet {
            check["status"] = json!("failed");
            check["basis"] = json!("command");
            check["evidence"] = json!("명령을 실행했지만 실패했습니다.");
            check["recheckCommand"] = unmet["command"].clone();
        }
    }
    checks
}

fn item(id: &str, kind: &str, label: &str, evidence: &str, command: &str) -> Value {
    json!({
        "id":id, "kind":kind,
        "label":line(label, LABEL).unwrap_or_else(|| "내용을 표시할 수 없는 항목".into()),
        "evidence":line(evidence, EVIDENCE).unwrap_or_default(),
        "command":whole_command(command).unwrap_or_default(),
    })
}

fn title(step: &Value) -> &str {
    ["title", "note", "instruction"]
        .iter()
        .filter_map(|key| step[*key].as_str())
        .find(|s| !s.trim().is_empty())
        .unwrap_or("요청한 작업")
}

// A criterion says what had to be true. A plan stored without criteria only
// has the title of the step that did the work.
fn criterion(n: &Value, check: &Value) -> Value {
    let id = check["id"].as_str().unwrap_or("review");
    let evidence = check["evidence"].as_str().unwrap_or_default();
    let command = check["recheckCommand"].as_str().unwrap_or_default();
    if let Some(required) = rows(&n["requirements"])
        .iter()
        .find(|r| r["id"] == id && r["legacy"] != true)
    {
        let label = required["criterion"].as_str().unwrap_or("요청한 결과");
        return item(id, "requirement", label, evidence, command);
    }
    let label = rows(&n["steps"])
        .iter()
        .find(|s| s["stepId"] == id && s["role"] == "work")
        .map_or("요청한 결과", title);
    item(id, "check", label, evidence, command)
}

fn defect(finding: &Value, index: usize) -> Value {
    let text = finding["evidence"].as_str().unwrap_or_default();
    // The first sentence names the defect; the whole text explains it.
    let end = text
        .char_indices()
        .find(|(i, c)| {
            *c == '\n' || matches!(c, '.' | '!' | '?') && text[i + 1..].starts_with([' ', '\n'])
        })
        .map_or(text.len(), |(i, c)| i + c.len_utf8());
    let rest = if end < text.len() { text } else { "" };
    item(
        &format!("finding{}", index + 1),
        "defect",
        &text[..end],
        rest,
        "",
    )
}

/// The work exists, but its review did not pass. Say what is wrong if there
/// is evidence for it, otherwise what could not be confirmed and why.
fn unproven(room: &Value, n: &Value) -> Verdict {
    if code(n) == "WORKTREE_REVIEW_CHANGED" {
        // Whatever was found out before is about other files.
        return Verdict {
            open: owed(n, review_step(n)),
            ..failure("unverified", &Value::Null, code(n))
        };
    }
    if let Some(verdict) = proof(n) {
        return verdict;
    }
    let mut verdict = if failing_project_check(n) {
        project_check(n)
    } else {
        reviewed(room, n)
    };
    if verdict.checks.is_null() {
        verdict.checks = check_counts(n);
    }
    verdict.open.truncate(OPEN);
    verdict
}

/// The host saw a command of this review run.
fn executed(step: &Value) -> bool {
    ["executed", "reused"]
        .iter()
        .any(|key| step["reviewStats"][*key].as_u64().unwrap_or_default() > 0)
}

// The writer could not run the tests, and nobody did it afterwards either. A
// change of documents needs none.
fn untested(n: &Value) -> bool {
    let steps = rows(&n["steps"]);
    steps.iter().any(|s| s["untested"] == true)
        && !only_documents(n)
        && !steps.iter().any(executed)
        && verification_status(&n["verification"]) != Some("passed")
}

fn reviewed(room: &Value, n: &Value) -> Verdict {
    let step = review_step(n);
    let code = step["error"].as_str().unwrap_or_else(|| code(n));
    if code == "VERIFY_INCOMPLETE" {
        return project_check(n);
    }
    let report = report(room, n, step);
    // A report from before a provider error says nothing about later edits.
    if code != "REVIEW_BLOCKED" {
        let mut verdict = failure("unverified", step, code);
        // The permission that a review can lose is the one to run tests.
        if code == "PERMISSION_REQUIRED" && test_tool(room, n) == Some(false) {
            verdict.cause = Some("permission_tests");
        }
        verdict.open = owed(n, step);
        // The card shows a reason of its own only if it lists nothing.
        let text = standing(n).and_then(|text| line(&text, DETAIL));
        if verdict.open.is_empty() {
            verdict.detail = text.or(verdict.detail);
        } else {
            verdict.notes.extend(text);
        }
        return verdict;
    }
    let ran = executed(step);
    // The host asked for evidence of this claim twice and did not get it.
    let unsupported = |c: &Value| {
        step["reviewStop"] == "evidence"
            && rows(&step["reviewCorrection"]["checkIds"]).contains(&c["id"])
    };
    // Without an execution, "failed" on a command only means it never ran.
    let (mut wrong, mut failing, mut missing) = (Vec::new(), Vec::new(), Vec::new());
    let checks = checks(step, report);
    for check in &checks {
        match check["status"].as_str() {
            Some("failed") if check["basis"] != "command" => wrong.push(check),
            _ if unsupported(check) => missing.push(check),
            Some("failed") if ran => failing.push(check),
            Some("passed") => {}
            _ => missing.push(check),
        }
    }
    let findings = rows(&report["nativeFindings"]);
    let mut open: Vec<_> = findings
        .iter()
        .enumerate()
        .map(|(i, f)| defect(f, i))
        .collect();
    let broken = |cause| Verdict::new("needs_fix", Some(cause));
    let mut verdict = if !findings.is_empty() || !wrong.is_empty() {
        broken("defect")
    } else if !failing.is_empty() {
        broken("check_failed")
    } else {
        missing_proof(room, n, step, &missing, ran)
    };
    open.extend(
        wrong
            .into_iter()
            .chain(failing)
            .chain(missing)
            .map(|c| criterion(n, c)),
    );
    if open.is_empty() {
        open = owed(n, step);
    }
    verdict.open = distinct(open);
    verdict
}

// One defect usually fails several checks with the same words. Show it once,
// named by the defect or by the request and not by a step of the plan.
fn distinct(mut open: Vec<Value>) -> Vec<Value> {
    let rank = |v: &Value| match v["kind"].as_str() {
        Some("defect") => 0,
        Some("requirement") => 1,
        _ => 2,
    };
    open.sort_by_key(rank);
    let mut said: Vec<Value> = Vec::new();
    for item in open {
        let repeated = said.iter().any(|v| {
            v["command"] == item["command"]
                && (v["evidence"] == item["evidence"] && item["evidence"] != ""
                    || rank(v) == 0 && v["label"] == item["evidence"])
        });
        let internal = item["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("repair"));
        // The host named this step itself. It says something only on its own.
        if !repeated && (!internal || said.is_empty()) {
            said.push(item);
        }
    }
    said
}

// No usable report: everything the review had to confirm is still open.
fn owed(n: &Value, step: &Value) -> Vec<Value> {
    let ids = super::checks::review_ids(n, step).into_iter();
    let mut open = distinct(ids.map(|id| criterion(n, &json!({"id":id}))).collect());
    open.truncate(OPEN);
    open
}

fn missing_proof(room: &Value, n: &Value, step: &Value, missing: &[&Value], ran: bool) -> Verdict {
    let command = missing.iter().any(|c| {
        c["basis"] == "command" || c["recheckCommand"].as_str().is_some_and(|s| !s.is_empty())
    });
    let cause = match step["reviewStop"].as_str() {
        Some("browser") => "browser_check",
        Some("source_unreadable") => "user_action",
        Some("invalid_report") => "report_incomplete",
        _ if command && test_tool(room, n) == Some(false) => "permission_tests",
        _ if command && !ran => "tests_unavailable",
        _ => "report_incomplete",
    };
    let closed = rows(&n["steps"]).iter().any(|s| s["closedByUser"] == true);
    Verdict {
        detail: if cause == "user_action" {
            line(failures::details("REVIEW_BLOCKED", step).1, DETAIL)
        } else {
            (closed && step["status"] == "waiting")
                .then(|| "직접 완료로 닫은 작업이 있어 아직 검토하지 않았습니다.".into())
        },
        ..Verdict::new("unverified", Some(cause))
    }
}

/// Whether the reviewer of this run could run any test. None means that no
/// permission could have changed that, for example in a scheduled run.
pub(super) fn test_tool(room: &Value, n: &Value) -> Option<bool> {
    if !checks_possible(room, n) {
        return None;
    }
    if n["write"] == true {
        return Some(permits_tests(&n["nativeAccess"]));
    }
    let project = std::path::Path::new(room["workspace"].as_str().unwrap_or_default());
    Some(
        ["allowTestShell", "fullAccess"]
            .iter()
            .any(|key| rooms::access(room, project, key)),
    )
}

fn failing_project_check(n: &Value) -> bool {
    verification_status(&n["verification"]) == Some("failed") || n["quality"]["ok"] == false
}

// The host ran this check itself, so its result needs no second opinion.
fn project_check(n: &Value) -> Verdict {
    let check = &n["verification"];
    let command = check["command"].as_str().unwrap_or_default();
    let mut open = Vec::new();
    let mut verdict = match verification_status(check) {
        Some("failed") => Verdict::new("needs_fix", Some("check_failed")),
        Some("not_run") => Verdict::new("unverified", Some(incomplete_check(check))),
        _ if n["quality"]["ok"] == false => Verdict::new("needs_fix", Some("check_failed")),
        _ => Verdict::new("unverified", Some("report_incomplete")),
    };
    if verification_status(check).is_some_and(|s| s != "passed") {
        open.push(item(
            "project-check",
            "check",
            "프로젝트 검사",
            &check_summary(check),
            command,
        ));
    }
    for file in rows(&n["quality"]["files"]) {
        if let (Some(path), Some(error)) = (file["path"].as_str(), file["error"].as_str()) {
            open.push(item(path, "check", path, error, ""));
        }
    }
    verdict.open = open;
    verdict
}

fn incomplete_check(check: &Value) -> &'static str {
    if check["timedOut"] == true {
        "timeout"
    } else if check["tests"]["skipped"].as_u64().unwrap_or_default() > 0 {
        "check_failed"
    } else {
        "tests_unavailable"
    }
}

fn check_summary(check: &Value) -> String {
    let mut parts = Vec::new();
    for (key, word) in [
        ("passed", "통과"),
        ("failed", "실패"),
        ("skipped", "건너뜀"),
    ] {
        if let Some(count) = check["tests"][key].as_u64() {
            parts.push(format!("{word} {count}"));
        }
    }
    if let Some(exit) = check["exitCode"].as_i64() {
        parts.push(format!("종료 코드 {exit}"));
    }
    parts.join(" · ")
}

fn check_counts(n: &Value) -> Value {
    let check = &n["verification"];
    let count = |key: &str| check["tests"][key].as_u64().unwrap_or_default();
    if !check["tests"].is_object() || verification_status(check).is_none() {
        return Value::Null;
    }
    json!({"command":check["command"].as_str().unwrap_or_default(),"passed":count("passed"),
        "failed":count("failed"),"skipped":count("skipped"),"source":"host"})
}

fn passed_check(n: &Value) -> Option<String> {
    let check = &n["verification"];
    if !check["tests"].is_null() || verification_status(check) != Some("passed") {
        return None;
    }
    whole_command(check["command"].as_str()?).map(|command| format!("{command} 통과"))
}

const CAUSES: [&str; 29] = [
    "permission_tests",
    "permission_full",
    "unanswered",
    "tests_unavailable",
    "tests_unread",
    "report_incomplete",
    "source_changed",
    "defect",
    "check_failed",
    "check_changed",
    "browser_check",
    "quota",
    "login",
    "overloaded",
    "offline",
    "context_full",
    "model_missing",
    "claude_unasked",
    "codex_unasked",
    "cli",
    "timeout",
    "merge_conflict",
    "merge_changed",
    "user_action",
    "external",
    "project",
    "interrupted",
    "stopped_user",
    "unknown",
];

// Written by the review or the project check that ended last.
fn proof(n: &Value) -> Option<Verdict> {
    let proof = &n["proof"];
    let state = match proof["status"].as_str()? {
        "verified" => "done",
        "unverified" => "unverified",
        "failed" => "needs_fix",
        _ => return None,
    };
    // A later review step that could not start leaves the older result.
    if state == "done" && n["status"] != "done" {
        return None;
    }
    let cause = CAUSES
        .into_iter()
        .find(|name| proof["cause"] == *name)
        .or((state != "done").then_some("unknown"));
    let open = rows(&proof["open"])
        .iter()
        .take(OPEN)
        .map(|v| {
            let text = |key: &str| v[key].as_str().unwrap_or_default();
            let kind = match text("kind") {
                kind @ ("defect" | "requirement") => kind,
                _ => "check",
            };
            item(
                text("id"),
                kind,
                text("label"),
                text("evidence"),
                text("command"),
            )
        })
        .collect();
    Some(Verdict {
        state,
        cause: cause.filter(|_| state != "done"),
        detail: proof["detail"].as_str().and_then(|s| line(s, DETAIL)),
        open,
        notes: rows(&proof["notes"])
            .iter()
            .filter_map(|v| line(v.as_str()?, room_for(v.as_str()?)))
            .collect(),
        checks: proof["checks"]
            .as_object()
            .map_or(Value::Null, |_| proof["checks"].clone()),
        ..Verdict::default()
    })
}

/// The files that the user took back from a run and its earlier attempts.
#[derive(Default)]
pub(super) struct Undone<'a>(HashSet<&'a str>);

impl Undone<'_> {
    pub(super) fn has(&self, path: &Value) -> bool {
        path.as_str().is_some_and(|path| self.0.contains(path))
    }
}

pub(super) fn undone<'a>(room: &'a Value, batch: &Value) -> Undone<'a> {
    let changes = rows(&room["nativeCheckpoints"])
        .iter()
        .filter(|c| batch.is_string() && c["batch"] == *batch)
        .flat_map(|c| rows(&c["changes"]));
    let (back, there): (Vec<_>, Vec<_>) = changes.partition(|f| f["undone"] == true);
    let path = |f: &&'a Value| f["path"].as_str();
    let mut back: HashSet<_> = back.iter().filter_map(path).collect();
    // A later attempt has changed these once more.
    for again in there.iter().filter_map(path) {
        back.remove(again);
    }
    Undone(back)
}

/// Leave out of a list of changes what was taken back since. Without a rest
/// there is no list. Returns how many files that were.
pub(super) fn drop_undone(back: &Undone, out: &mut Value) -> usize {
    let list = out.pointer_mut("/changes/files");
    let Some(files) = list.and_then(Value::as_array_mut) else {
        return 0;
    };
    let all = files.len();
    files.retain(|f| !back.has(&f["path"]));
    let (left, gone) = (files.len(), all - files.len());
    if let Some(run) = out.as_object_mut().filter(|_| left == 0 && gone > 0) {
        run.shift_remove("changes");
    }
    gone
}

/// Nobody can go on with this result any more, so the host takes its advice
/// to do so back. The words of an agent stay as they are.
pub(super) fn settle_advice(room: &Value, entry: &mut Value) {
    const GOING_ON: [&str; 4] = ["이어서 진행", "다시 반영", "다시 검토", "검토를 다시"];
    if entry["outcome"]["cause"] == "unanswered" {
        // The cause says it all. Only the way of going on stood below it.
        let next = entry["outcome"]["detail"].as_str();
        entry["outcome"]["detail"] = json!(next.and_then(integrations::ask_anew));
        return;
    }
    standing::settle(&mut entry["outcome"]);
    // Only the full record knows why the review stopped.
    let mut records = rows(&room["history"]).iter();
    let record = records.find(|record| record["id"] == entry["id"]);
    let code = entry["outcome"]["code"].as_str().unwrap_or_default();
    let hint = failures::details(code, record.unwrap_or(entry)).1;
    let (reason, advice) = hint
        .rsplit_once(". ")
        .map_or(("", hint), |(reason, advice)| (reason, advice));
    if !GOING_ON.iter().any(|words| advice.contains(words)) {
        return;
    }
    let rest = entry["outcome"]["detail"]
        .as_str()
        .and_then(|detail| detail.strip_prefix(hint));
    if let Some(rest) = rest {
        let end = if reason.is_empty() { "" } else { "." };
        entry["outcome"]["detail"] = json!(line(&format!("{reason}{end}{rest}"), DETAIL));
    }
}

/// The files that an earlier run changed and that are still there.
pub(in crate::studio::classic) fn changed<'a>(
    room: &'a Value,
    entry: &'a Value,
) -> impl DoubleEndedIterator<Item = &'a str> {
    let back = undone(room, &entry["lineageId"]);
    let files = rows(&entry["changes"]["files"]).iter();
    files
        .filter(move |f| !back.has(&f["path"]))
        .filter_map(|f| f["path"].as_str())
}

/// The same for the result of an earlier run, as it was put away.
pub(super) fn settle_files(room: &Value, entry: &mut Value) {
    let back = undone(room, &entry["lineageId"]);
    let gone = drop_undone(&back, entry);
    let files = entry.pointer_mut("/outcome/files");
    let Some(files) = files.filter(|files| gone > 0 && files.is_object()) else {
        return;
    };
    let (out, list): (Vec<Value>, Vec<Value>) = rows(&files["list"])
        .iter()
        .cloned()
        .partition(|f| back.has(&f["path"]));
    // A file that got another name went back under both of them.
    let renamed = out.iter().filter(|f| f["renamedFrom"].is_string()).count();
    let gone = gone.saturating_sub(renamed);
    let count = files["count"].as_u64().unwrap_or_default() as usize;
    let count = list.len().max(count.saturating_sub(gone));
    if count == 0 && files["hidden"].as_u64().unwrap_or_default() == 0 {
        *files = Value::Null;
        return;
    }
    for key in ["added", "removed"] {
        // The list is short, so it may lack the numbers of a file.
        let each: Option<Vec<_>> = out.iter().map(|f| f[key].as_u64()).collect();
        let less = each.filter(|each| each.len() == gone);
        let left = files[key].as_u64().zip(less);
        files[key] = json!(left.map(|(all, less)| all.saturating_sub(less.iter().sum())));
    }
    files["count"] = json!(count);
    files["list"] = json!(list);
}

// The facts count lines and know committed files. The projected changes leave
// out what was taken back since, and are all there is for older records.
fn files(n: &Value, back: &Undone, out: &Value) -> Value {
    let facts = &n["facts"];
    let hidden = facts["hidden"].as_u64().unwrap_or_default();
    let (gone, mut list): (Vec<Value>, Vec<Value>) = rows(&facts["files"])
        .iter()
        .cloned()
        .partition(|f| back.has(&f["path"]));
    for file in rows(&out["changes"]["files"]) {
        let named = |f: &Value| f["path"] == file["path"] || f["renamedFrom"] == file["path"];
        if !list.iter().any(named) {
            let status = match file["after"].as_str().unwrap_or_default() {
                "??" => "A",
                " D" => "D",
                _ => "M",
            };
            list.push(json!({"path":file["path"],"status":status}));
        }
    }
    let hidden = hidden + beyond::uncounted(n);
    if list.is_empty() && hidden == 0 {
        return Value::Null;
    }
    // The facts counted every file and list only a part of a long list. No
    // number is known about a file that only the changes name.
    let known = facts["count"].as_u64().unwrap_or_default() as usize;
    let unlisted = known.saturating_sub(rows(&facts["files"]).len());
    let renamed = gone.iter().filter(|f| f["renamedFrom"].is_string()).count();
    let further = unlisted.min(back.0.len().saturating_sub(gone.len() + renamed));
    let sum = |files: &[Value], key: &str| {
        let known = files.iter().filter_map(|f| f[key].as_u64());
        known.reduce(|a, b| a + b)
    };
    let total = |key: &str| match facts[key].as_u64() {
        _ if further > 0 => None,
        Some(all) => Some(all.saturating_sub(sum(&gone, key).unwrap_or_default())),
        None => sum(&list, key),
    };
    let count = known.saturating_sub(gone.len() + further);
    let count = list.len().max(count);
    let (added, removed) = (total("added"), total("removed"));
    list.truncate(FILES);
    json!({"count":count,"added":added,"removed":removed,"hidden":hidden,"list":list})
}

/// An edit that could not be recorded has no undo, and its list also shows
/// what the user changed in the meantime.
fn unlisted(n: &Value) -> Option<String> {
    let why = match n["facts"]["unlisted"].as_str()? {
        "UNDO_GIT_CHANGED" => "작업 중에 Git 상태가 바뀌어",
        "UNDO_LIMIT" => "바뀐 파일이 많아",
        _ => "바꾸기 전 내용을 저장하지 못해",
    };
    Some(if rows(&n["facts"]["files"]).is_empty() {
        format!("{why} 이 실행이 바꾼 파일을 확인하지 못했습니다.")
    } else {
        format!("{why} 되돌릴 수 없습니다. 직접 바꾼 파일이 목록에 섞여 있을 수 있습니다.")
    })
}

/// What the last look found wrong with a private copy. A folder that was
/// gone then can be back.
pub(super) fn unreadable(n: &Value) -> Option<&str> {
    let code = n["facts"]["unreadable"].as_str()?;
    let back = || Path::new(n["worktree"]["path"].as_str().unwrap_or_default()).exists();
    (code != MISSING || !back()).then_some(code)
}

/// Nothing can go on in a private copy that is not there any more.
pub(super) fn gone(n: &Value) -> bool {
    unreadable(n) == Some(MISSING)
}

/// Why the host cannot take a private copy as it is.
fn untaken(n: &Value, state: &str) -> Option<&'static str> {
    let code = unreadable(n)?;
    match state {
        "unverified" | "needs_fix" => {}
        "blocked" | "failed" | "interrupted" | "stopped" if code == MISSING => {}
        _ => return None,
    }
    Some(match code {
        MISSING => {
            "작업 사본을 찾을 수 없어 더 진행할 수 없습니다. 지웠다면 ‘작업 결과 버리기’를 누른 뒤 새로 요청하세요."
        }
        "WORKTREE_CHANGED" => {
            "작업 사본의 Git 상태가 바뀌어 이대로 완료할 수 없습니다. 되돌린 뒤 다시 검토하세요."
        }
        _ => {
            "작업 사본에 합칠 수 없는 파일이 있어 이대로 완료할 수 없습니다. 링크와 보호된 파일을 확인한 뒤 다시 검토하세요."
        }
    })
}

fn commits(n: &Value) -> Vec<Value> {
    rows(&n["facts"]["commits"])
        .iter()
        .filter_map(|c| {
            let sha = c["sha"].as_str()?;
            let subject = line(c["subject"].as_str().unwrap_or_default(), LABEL);
            Some(json!({"sha":sha,"subject":subject.unwrap_or_default()}))
        })
        .collect()
}

/// Add the result to a projected run. Missing proof does not undo finished
/// work, so only that case and an accepted result read as done.
pub(super) fn attach(room: &Value, n: &Value, back: &Undone, out: &mut Value) {
    let Some(mut verdict) = verdict(room, n) else {
        return;
    };
    match verdict.state {
        "unverified" | "accepted" => {
            out["status"] = json!("done");
            if let Some(fields) = out.as_object_mut() {
                fields.shift_remove("error");
                fields.shift_remove("failure");
            }
        }
        "needs_fix" | "merge_pending" => out["status"] = json!("blocked"),
        _ => {}
    }
    if verdict.state == "done" {
        if reviewer::alone(n) && enabled(room).len() > 1 {
            let note = "작업한 에이전트가 직접 검토했습니다.";
            verdict.notes.insert(0, note.into());
        }
        if untested(n) {
            verdict
                .notes
                .insert(0, "테스트는 실행하지 못했습니다.".into());
        }
    }
    if let Some(note) = unlisted(n) {
        verdict.notes.insert(0, note);
    }
    verdict.notes.splice(0..0, beyond::notes(n));
    if let Some(note) = commit::note(room, n, verdict.state) {
        verdict.notes.insert(0, note.into());
    }
    if let Some(note) = untaken(n, verdict.state) {
        verdict.notes.insert(0, note.into());
    }
    if n["facts"]["changed"] == true {
        let note = "결과가 나온 뒤에 파일이 바뀌었습니다.";
        verdict.notes.insert(0, note.into());
    }
    if let Some(note) = vote::note(n).filter(|_| verdict.state == "answered") {
        verdict.notes.insert(0, note);
    }
    if n["plainStep"] == true {
        let note = if n["write"] == true {
            "작업을 나누지 못해 요청 전체를 한 번에 진행했습니다."
        } else {
            "진행 방법을 정하지 못해 파일을 바꾸지 않고 답변만 했습니다."
        };
        verdict.notes.push(note.into());
    }
    let (left, refused) = steering::left(n);
    if left > 0 {
        let what = if refused {
            "반영하지 않은"
        } else {
            "전달하지 못한"
        };
        verdict
            .notes
            .insert(0, format!("{what} 추가 지시 {left}건"));
    }
    verdict.notes.sort_by_key(|note| Reverse(room_for(note)));
    verdict.notes.truncate(NOTES);
    let files = files(n, back, out);
    out["outcome"] = json!({
        "version":1, "state":verdict.state, "cause":verdict.cause,
        "code":n["error"].as_str(), "detail":verdict.detail, "open":verdict.open,
        "notes":verdict.notes, "checks":verdict.checks, "files":files,
        "commits":commits(n),
        "resetAt":n["quotaResetAt"].as_str().filter(|_| verdict.cause == Some("quota")),
        "actions":[],
    });
    for (key, applies) in [("reviewed", verdict.reviewed), ("quiet", verdict.quiet)] {
        if applies {
            out["outcome"][key] = json!(true);
        }
    }
}

#[cfg(test)]
mod tests;
