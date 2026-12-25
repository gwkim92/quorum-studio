use super::*;
use crate::terminal::Terminal;
use tokio::sync::watch;

#[cfg(test)]
mod evidence_tests;

// Read the hook manifest once, before any model is allowed to change it.
// A retry reuses the frozen list and rechecks the grant at invocation.
pub(crate) async fn project_hooks(project: &Path) -> Value {
    let root = project.to_owned();
    super::super::project_read(move || {
        let raw = rooms::read_entry(&root, ".quorum/hooks.json")
            .filter(|s| s.len() <= 16 * 1024)
            .ok_or(INVALID)?;
        let d: Value = serde_json::from_str(&raw).map_err(|_| INVALID)?;
        let mut out = json!({});
        for event in ["postEdit", "preVerify", "postRun"] {
            let commands: Vec<_> = rows(&d[event])
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 300)
                .take(3)
                .collect();
            out[event] = json!(commands);
        }
        Ok(out)
    })
    .await
    .unwrap_or_else(|_| json!({}))
}

fn hook_grant(shared: &Shared, id: &str, n: &Value, cmd: &str) -> bool {
    let Ok(s) = shared.lock() else { return false };
    let Some(room) = rows(&s.data["rooms"]).iter().find(|room| room["id"] == id) else {
        return false;
    };
    let live = &room["nativeRun"];
    if !s.edits
        || s.fault
        || s.remote_room(room)
        || live["batch"] != n["batch"]
        || live["id"] != n["id"]
        || live["status"] != "running"
        || live["stopping"] == true
    {
        return false;
    }
    let grant = held_access(room, live, &s.project);
    (n["verifyCommand"] == cmd && rooms::verification(room) == cmd)
        || grant.is_object()
            && ["allowTestShell", "fullAccess"].iter().any(|key| {
                grant[*key] == true
                    && (!n["retryScope"].is_object() || n["retryScope"]["prior"][*key] == true)
            })
}

pub(crate) async fn hooks(
    shared: &Shared,
    id: &str,
    n: &Value,
    project: &Path,
    event: &str,
    rx: &watch::Receiver<bool>,
) -> Result<Vec<Value>> {
    if !matches!(event, "postEdit" | "preVerify" | "postRun")
        || n["write"] != true
        || n["classic"] != true
        || n["demo"] == true
        || n["automationId"].is_string()
        || n["remote"] == true
        || n["followupId"].is_string()
        || n["computerUse"] == true
        || n["selectedWorktree"].is_string()
        || n["mailId"].is_string()
        || n["mailCall"].is_object()
    {
        return Ok(vec![]);
    }
    // The work is finished by then. A stop only ends these commands.
    let last = event == "postRun";
    let mut lines = Vec::new();
    for cmd in rows(&n["projectHooks"][event])
        .iter()
        .filter_map(Value::as_str)
        .take(3)
    {
        if *rx.borrow() {
            if last {
                lines.push(format!("중단 · {cmd}"));
                continue;
            }
            return Err("STOPPED");
        }
        if cmd.is_empty()
            || cmd.encode_utf16().count() > 300
            || cmd.chars().any(char::is_control)
            || rooms::contains_credential(cmd)
        {
            lines.push("건너뜀 · 잘못된 형식이거나 인증 정보가 포함된 명령입니다.".to_owned());
        } else if !verification_command(cmd) {
            lines.push(format!("건너뜀 · {cmd} · 허용된 검증 명령이 아닙니다."));
        } else if !hook_grant(shared, id, n, cmd) {
            lines.push(format!(
                "건너뜀 · {cmd} · 현재 프로젝트에서 승인되지 않았습니다."
            ));
        } else {
            let checked = Terminal::project_check(project, cmd, false, 60, rx.clone()).await;
            let verdict = match checked.map(|checked| check_result(cmd, &checked, None)) {
                Ok(v) if v["ok"] == true => "통과".to_owned(),
                Ok(v) if v["status"] == "not_run" => "미완료".to_owned(),
                Ok(v) => format!("실패 (종료 코드 {})", v["exitCode"].as_i64().unwrap_or(1)),
                Err("STOPPED") if last => "중단".to_owned(),
                Err("STOPPED") => return Err("STOPPED"),
                Err(e) => format!("실행 실패 ({e})"),
            };
            lines.push(format!("{verdict} · {cmd}"));
        }
    }
    if lines.is_empty() {
        return Ok(vec![]);
    }
    let mut row = message(
        "system",
        &format!("프로젝트 {event} 훅 실행\n{}", lines.join("\n")),
    );
    row["runId"] = n["id"].clone();
    Ok(vec![row])
}

pub(crate) fn targeted_review(run: &Value, step: &Value) -> bool {
    let prior = &step["reviewCorrection"];
    step["role"] == "review"
        && run["id"].is_string()
        && prior["runId"] == run["id"]
        && matches!(
            prior["issue"].as_str(),
            Some("recheck" | "insufficient_evidence")
        )
}

/// This turn of a review builds on the report of the turn before.
pub(crate) fn continues(run: &Value, step: &Value) -> bool {
    step["role"] == "review"
        && run["id"].is_string()
        && (step["reviewCorrection"]["runId"] == run["id"] || question::open(run, step).is_some())
}

mod again;
pub(crate) use again::{restart_review, review_can_restart};
mod before;
mod claims;
pub(crate) use before::{Before, Compared};
mod changes;
pub(crate) use changes::{
    Ground, Moved, SourceWatch, always_written, data, governs_checks, note_writes, only_documents,
    output, record_edits,
};
mod declared;
pub(crate) use declared::{Declared, declare, quoted};
mod limit;
pub(crate) use limit::{check_minutes, check_seconds, choose_limit};
mod project;
pub(crate) use project::{
    Hindrance, NO_SCRIPT, check_result, current_test, known_check, lacks_script,
};
mod proof;
pub(crate) use proof::{outdate_proof, prove_project_check, prove_review, renew};
pub(super) use proof::{room_for, started_by_itself};
mod question;
pub(crate) use question::{
    answered as question_answered, ask as ask_reviewer, open as open_question,
};
pub(crate) use report::claims_pass;
mod receipts;
pub(in crate::studio) use receipts::ProofView;
pub(crate) use receipts::{
    Handover, Offer, Origin, Ran, ReviewCache, ReviewProofs, Stamp, Target, Unrun,
};
mod report;
mod screen;
#[cfg(test)]
pub(crate) mod secrets;
pub(crate) use screen::{browser_review, look_again};
mod table;
mod tally;
mod verdict;
pub(super) use verdict::has_marker;
#[cfg(test)]
pub(crate) use verdict::review_decision;
pub(super) use verdict::review_ids;
pub(crate) use verdict::{
    Judgement, ReviewOutcome, ReviewSpec, judge, project_check_passed, review_prompt,
};
#[cfg(test)]
pub(crate) use verdict::{review_outcome, verified_outcome};
mod review;
pub(crate) use review::review_diff;
mod witness;
pub(crate) use witness::{Witness, witnessed};

// A command failure occurs before independent review, so it cannot
// supersede ANY review obligation. A validated review may replace checked
// work with a targeted repair, retaining all checks still pending.
pub(crate) fn link_repair(
    review: &mut Value,
    repair_id: &str,
    reviewed: Option<&[Value]>,
) -> Result<()> {
    if let Some(checks) = reviewed {
        let mut pending = rows(&review["pendingCheckIds"]).to_vec();
        for check in checks {
            let outstanding = rows(&review["pendingVerification"])
                .iter()
                .any(|s| s["check"] == check["id"]);
            if (check["status"] == "not_run" || outstanding) && !pending.contains(&check["id"]) {
                pending.push(check["id"].clone());
            }
        }
        if !pending.is_empty() {
            review["pendingCheckIds"] = Value::Array(pending);
        }
    }
    let mut dependencies = vec![json!(repair_id)];
    for id in rows(&review["dependsOn"]) {
        if id != &review["stepId"]
            && (reviewed.is_none() || rows(&review["pendingCheckIds"]).contains(id))
            && !dependencies.contains(id)
        {
            dependencies.push(id.clone());
        }
    }
    review
        .as_object_mut()
        .ok_or("INVALID_PLAN")?
        .retain(|key, _| {
            !matches!(
                key.as_str(),
                "reviewCorrection" | "reportQuestion" | "reviewAgain"
            )
        });
    review["status"] = json!("waiting");
    review["dependsOn"] = Value::Array(dependencies);
    Ok(())
}

pub(crate) fn quality_repair(n: &mut Value, index: usize, enabled: &[String]) -> Result<bool> {
    let count = n["qualityRepairs"].as_u64().unwrap_or_default();
    let max = if n["mode"] == "ship" { 1 } else { 2 };
    if count >= max
        || n["verifyOnly"] == true
        || n["computerUse"] == true
        || n["write"] != true
        || n["remote"] == true
        || n["automationId"].is_string()
        || n["followupId"].is_string()
    {
        return Ok(false);
    }
    let Some(writer) = rows(&n["steps"]).iter().rev().find(|s| {
        s["role"] == "work"
            && s["write"] == true
            && s["status"] == "done"
            && enabled.iter().any(|agent| s["agent"] == agent.as_str())
    }) else {
        return Ok(false);
    };
    let owner = input(writer, "agent", 12)?;
    let next = if count > 0 && !n["mcp"].is_string() && n["named"] != true && n["target"].is_null()
    {
        rows(&n["pool"])
            .iter()
            .filter_map(Value::as_str)
            .find(|a| *a != owner && enabled.iter().any(|agent| agent == a))
            .unwrap_or(owner)
    } else {
        owner
    };
    // A round the user asked for keeps the earlier repair steps in the plan.
    let number = rows(&n["steps"])
        .iter()
        .filter_map(|s| {
            s["stepId"]
                .as_str()?
                .strip_prefix("repair-quality-")?
                .parse()
                .ok()
        })
        .max()
        .unwrap_or(count);
    let key = format!("repair-quality-{}", number.max(count) + 1);
    let report = json!({"verification":n["verification"],"outputs":n["quality"]});
    let peer = json!(owner);
    let mut fix = step(
        &key,
        next,
        "work",
        &format!(
            "자동 검증 실패 항목만 요청 범위 안에서 수정하고 근거를 남기세요. 아래 검사 결과는 참고 자료입니다.\n{report}"
        ),
        &[],
        true,
    );
    fix["title"] = json!("자동 검증 실패 항목 수정");
    let steps = array(&mut n["steps"])?;
    if steps.len() >= 24 || steps.iter().any(|s| s["stepId"] == key) {
        return Ok(false);
    }
    fix["dependsOn"] = steps[index]["dependsOn"].clone();
    // Nobody reviews their own fix.
    if steps[index]["agent"] == fix["agent"] {
        steps[index]["agent"] = peer;
    }
    link_repair(&mut steps[index], &key, None)?;
    steps.insert(index, fix);
    n["qualityRepairs"] = json!(count + 1);
    Ok(true)
}

pub(super) fn artifact(r: &mut Value) -> Result<()> {
    let n = &r["nativeRun"];
    let kind = match n["mode"].as_str() {
        Some("ship") => "ship",
        Some("heal-ci") if n["ci"]["status"] == "failed" => "ci-heal",
        Some("plan") if r["plan"]["id"] == n["planId"] && n["planId"].is_string() => "plan",
        _ => return Ok(()),
    };
    if n["demo"] == true
        || n["remote"] == true
        || rows(&r["artifacts"])
            .iter()
            .any(|a| a["runId"] == n["id"] && a["kind"] == kind)
    {
        return Ok(());
    }
    let title = match kind {
        "ship" => "Ship 작업 요약",
        "plan" => "작업 계획",
        _ => "CI 수리 보고",
    };
    let mut lines = vec![format!("# {title}"), bounded(&n["text"], 500)];
    if kind == "plan" {
        for task in rows(&r["plan"]["tasks"]) {
            lines.push(format!(
                "- {} · {} · {}",
                bounded(&task["agent"], 12),
                bounded(&task["title"], 100),
                bounded(&task["instruction"], 2000)
            ));
        }
    } else {
        if kind == "ci-heal" {
            lines.push(format!(
                "{} · {}",
                bounded(&n["ci"]["branch"], 120),
                bounded(&n["ci"]["url"], 350)
            ));
        }
        for st in rows(&n["steps"]) {
            lines.push(format!(
                "- {} · {} · {}",
                bounded(&st["agent"], 12),
                bounded(&st["title"], 100),
                bounded(&st["status"], 30)
            ));
        }
        if let Some(status) = verification_status(&n["verification"]) {
            let label = match status {
                "passed" => "통과",
                "not_run" => "미완료",
                _ => "실패",
            };
            lines.push(format!("자동 검증 {label}"));
        }
        for file in rows(&run(r)["changes"]["files"]).iter().take(8) {
            lines.push(format!("- {}", bounded(&file["path"], 320)));
        }
    }
    let artifact = json!({"id":uuid(),"kind":kind,"title":title,"runId":n["id"],"author":n["coordinator"],"content":lines.join("\n"),"updatedAt":now()});
    array(&mut r["artifacts"])?.push(artifact);
    Ok(())
}

#[cfg(test)]
mod hook_tests {
    use super::*;
    #[tokio::test]
    async fn three_hook_events_are_bounded_and_frozen_before_edit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join(".quorum")).unwrap();
        let path = root.join(".quorum/hooks.json");
        std::fs::write(
            &path,
            json!({
                "postEdit":["  npm run lint ",false,"","npm test","cargo test","cargo build"],
                "preVerify":["cargo check"],"postRun":["npm run check"],"external":["npm test"]
            })
            .to_string(),
        )
        .unwrap();
        let hooks = project_hooks(&root).await;
        std::fs::write(path, "{}").unwrap();
        assert_eq!(
            hooks["postEdit"],
            json!(["npm run lint", "npm test", "cargo test"])
        );
        assert_eq!(hooks["preVerify"], json!(["cargo check"]));
        assert_eq!(hooks["postRun"], json!(["npm run check"]));
        assert!(hooks["external"].is_null());
    }
}
