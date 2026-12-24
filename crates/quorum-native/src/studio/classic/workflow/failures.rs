//! Replay, rollback and recovery use the stored terminal state. Classify its
//! cause at the API boundary, including records written by earlier hosts.
use super::{Value, failure_details, json, rows};

pub(in crate::studio::classic) fn blocked(run: &Value) -> bool {
    run["status"] == "blocked"
        || matches!(run["status"].as_str(), Some("failed" | "error"))
            && matches!(
                run["error"].as_str(),
                Some("TASK_BLOCKED" | "PROJECT_PREREQUISITES")
            )
}

pub(super) fn review_stop(run: &Value) -> Option<&str> {
    if run["error"] != "REVIEW_BLOCKED" {
        return None;
    }
    rows(&run["steps"])
        .iter()
        .filter(|s| s["role"] == "review" && s["status"] == "failed")
        .find_map(|s| {
            s["reviewStop"]
                .as_str()
                .filter(|v| review_hint(v).is_some())
        })
}

fn review_hint(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "review_only" => {
            "수정이 필요한 항목이 있지만 이번 검토에서는 자동으로 수정할 수 없습니다. 변경할 범위를 지정해 수정을 요청하세요."
        }
        "plan_limit" => {
            "이번 계획의 단계 수가 한도에 도달했습니다. 남은 결함을 지정해 후속 수정을 요청하세요."
        }
        "progress" => {
            "이전 수정으로 실패한 검사가 줄었는지 확인하지 못했습니다. 같은 조건에서 실패한 검사를 다시 확인하세요."
        }
        "writer" => {
            "수정할 에이전트를 찾지 못했습니다. 기존 작업을 맡은 에이전트의 연결 상태를 확인하세요."
        }
        "stalled" => {
            "수정 후에도 같은 문제가 남아 자동 수정을 멈췄습니다. 실패한 검사의 원인을 확인한 뒤 다른 방법으로 수정을 요청하세요."
        }
        "invalid_report" => {
            "검토 보고서에서 필수 항목과 결과를 대조할 수 없습니다. 누락되거나 서로 다른 항목을 확인하고 검토를 다시 시도하세요."
        }
        "evidence" => {
            "재검증 후에도 검사 결과를 확인하지 못했습니다. 실행 기록과 검토 보고서의 근거를 대조하세요."
        }
        "browser" => {
            "필수 화면 확인을 마치지 못했습니다. 검사할 페이지와 브라우저 연결을 확인한 뒤 검토를 다시 시도하세요."
        }
        "source_unreadable" => {
            "프로젝트의 일부를 읽지 못해 검토를 마치지 못했습니다. 결과에 표시된 항목을 확인하고, 클라우드에만 있는 파일은 내려받은 뒤 다시 검토하세요."
        }
        "pending" => {
            "완료를 확인하지 못한 검사가 있습니다. 실행 기록에서 미완료 항목과 필요한 조건을 확인하세요."
        }
        "blocked" => {
            "검토가 보류됐습니다. 직전 보고서에서 남은 조건을 확인한 뒤 검토를 다시 시도하세요."
        }
        _ => return None,
    })
}

/// The work exists and only its review did not pass. Say so before anything
/// about checks and reports.
pub(super) fn review_result(code: &str, cause: &str) -> Option<&'static str> {
    Some(match cause {
        // Also when the user takes the permission back during the review.
        "permission_tests" if matches!(code, "REVIEW_BLOCKED" | "PERMISSION_REQUIRED") => {
            "작업은 마쳤지만 테스트 실행이 허용되지 않아 결과를 확인하지 못했습니다. 테스트를 허용하면 검토만 이어서 합니다."
        }
        _ if code != "REVIEW_BLOCKED" => return None,
        "tests_unavailable" => {
            "작업은 마쳤지만 테스트를 실행할 수 없어 결과를 확인하지 못했습니다. 바뀐 내용을 직접 확인하세요."
        }
        "defect" => {
            "검토에서 고칠 점을 찾았고 자동 수정으로 해결하지 못했습니다. 지적된 부분을 고친 뒤 다시 검토하세요."
        }
        "check_failed" => "통과하지 못한 검사가 있습니다. 실패한 검사를 고친 뒤 다시 확인하세요.",
        _ => return None,
    })
}

/// Only the way of a finished result into the project was cut off. Nobody has
/// to go on with the work.
pub(super) fn landing_result(code: &str) -> Option<&'static str> {
    (code == "INTERRUPTED").then_some(
        "작업은 마쳤지만 앱이 다시 시작되면서 결과를 프로젝트에 반영하지 못했습니다. 다시 반영하세요.",
    )
}

pub(super) fn details(error: &str, item: &Value) -> (&'static str, &'static str) {
    if error == "REVIEW_BLOCKED" {
        if let Some(hint) = item["reviewStop"].as_str().and_then(review_hint) {
            return ("blocked", hint);
        }
    }
    if error != "TASK_BLOCKED" {
        return failure_details(error);
    }
    match (item["blockedReason"].as_str(), item["blockedNeed"].as_str()) {
        (_, Some("fullAccess")) => (
            "permission",
            "이 작업에 필요한 실행 권한과 대상 앱을 확인한 뒤 이어서 진행하세요.",
        ),
        (_, Some("testShell")) => (
            "permission",
            "검사 명령을 실행할 권한이 필요합니다. 필요한 명령을 확인한 뒤 이어서 진행하세요.",
        ),
        (_, Some("computerUse")) => (
            "permission",
            "화면 조작이 필요합니다. 사용할 앱과 허용 범위를 확인한 뒤 다시 요청하세요.",
        ),
        (Some("permission"), _) => match super::super::integrations::unanswered(item) {
            Some(hint) => ("permission", hint),
            None => failure_details("PERMISSION_REQUIRED"),
        },
        (Some("conflict"), _) => (
            "conflict",
            "현재 조건으로는 작업을 마칠 수 없습니다. 위 보고에서 충돌한 조건과 다음 조치를 확인하세요.",
        ),
        (Some("external"), _) | (_, Some("userAction")) => (
            "external",
            "외부 조건을 기다리고 있습니다. 직전 작업 보고에서 필요한 조치를 확인한 뒤 이어서 진행하세요.",
        ),
        (Some("tool"), _) => (
            "blocked",
            "도구 실행이 막혔습니다. 설치와 연결 상태를 확인한 뒤 이어서 진행하세요.",
        ),
        _ => failure_details(error),
    }
}

// A scheduler record may have multiple steps for one provider. Report the
// blocking step and never let the idle verifier replace its reason.
pub(super) fn blocked_step(run: &Value) -> Option<&Value> {
    if !blocked(run) {
        return None;
    }
    let steps = rows(&run["steps"]);
    steps
        .iter()
        .find(|step| {
            step["resultStatus"] == "blocked"
                || step["status"] == "failed" && step["blockedReason"].is_string()
        })
        .or_else(|| steps.iter().find(|step| step["status"] != "done"))
}

pub(in crate::studio::classic) fn project_failure(out: &mut Value) {
    if !matches!(out["status"].as_str(), Some("error" | "blocked" | "failed")) {
        return;
    }
    if blocked(out) {
        out["status"] = json!("blocked");
        if out["error"] == "PROJECT_PREREQUISITES" {
            out["blockedReason"] = json!("project");
            out["blockedNeed"] = json!("userAction");
        } else if !out["blockedReason"].is_string() {
            if let Some(task) = rows(&out["taskResults"])
                .iter()
                .find(|task| task["status"] == "blocked" && task["blockedReason"] != "dependency")
            {
                let (reason, need) = (task["blockedReason"].clone(), task["blockedNeed"].clone());
                out["blockedReason"] = reason;
                out["blockedNeed"] = need;
            }
        }
    }
    if let Some(code) = out["error"].as_str() {
        let (kind, hint) = details(code, out);
        out["failure"] = json!({"kind":kind,"hint":hint});
    }
}

// Reclassify only machine-generated legacy notices; never read a user's
// words as a status, rewrite message text or make a stale retry actionable.
pub(in crate::studio::classic) fn message_kind(msg: &Value) -> Option<&str> {
    let kind = msg["failure"]["kind"].as_str()?;
    if kind == "approval" && msg["error"] == true {
        let text = msg["text"].as_str().unwrap_or_default().trim_end();
        for code in [
            "TASK_BLOCKED",
            "INVALID_PLAN",
            "PROJECT_ACCESS",
            "PERMISSION_REQUIRED",
        ] {
            if text.ends_with(&format!("({code})")) {
                return Some(details(code, msg).0);
            }
        }
    }
    Some(kind)
}

#[cfg(test)]
mod tests {
    use super::super::{run, sync};
    use super::*;

    #[test]
    fn blocked_work_remains_resumable_and_waiting_verifier_does_not_hide_it() {
        let mut room = json!({
            "id":"room","messages":[],
            "tasks":[{"id":"a","status":"running","messages":[]},{"id":"b","status":"queued","messages":[]}],
            "nativeRun":{"id":"new","classic":true,"mode":"work","stage":"work","status":"failed","error":"TASK_BLOCKED",
                "steps":[
                    {"agent":"codex","stepId":"execute","taskId":"a","status":"failed","resultStatus":"blocked","blockedReason":"external","blockedNeed":"userAction"},
                    {"agent":"codex","stepId":"review","taskId":"b","status":"waiting"}
                ]}
        });
        sync(&mut room).unwrap();
        let projected = run(&room);
        assert_eq!(projected["status"], "blocked");
        assert_eq!(projected["progress"]["codex"]["kind"], "blocked");
        assert_eq!(projected["blockedReason"], "external");
        assert_eq!(projected["blockedNeed"], "userAction");
        assert_eq!(projected["failure"]["kind"], "external");
        assert_eq!(room["messages"][0]["failure"]["kind"], "external");
        assert_eq!(room["messages"][0]["failure"]["retryable"], true);
        assert_eq!(room["tasks"][0]["status"], "blocked");
        assert_eq!(room["tasks"][1]["blockedReason"], "dependency");
        assert_eq!(room["nativeRun"]["steps"][1]["status"], "waiting");
        assert_eq!(room["nativeRun"]["status"], "failed");
    }

    #[test]
    fn prerequisites_hold_only_the_next_step_and_preserve_completed_steps() {
        let mut room = json!({
            "id":"room","messages":[],
            "tasks":[{"id":"a","status":"done"},{"id":"b","status":"queued"},{"id":"c","status":"queued"}],
            "nativeRun":{"id":"new","classic":true,"mode":"work","stage":"preparing","status":"failed","error":"PROJECT_PREREQUISITES",
                "steps":[
                    {"agent":"codex","stepId":"first","taskId":"a","status":"done"},
                    {"agent":"claude","stepId":"second","taskId":"b","status":"waiting"},
                    {"agent":"anti","stepId":"review","taskId":"c","status":"waiting"}
                ]}
        });
        sync(&mut room).unwrap();
        let projected = run(&room);
        assert_eq!(projected["status"], "blocked");
        assert_eq!(projected["progress"]["claude"]["kind"], "blocked");
        assert_eq!(projected["progress"]["anti"]["kind"], "queued");
        assert_eq!(projected["failure"]["kind"], "project");
        assert_eq!(room["tasks"][0]["status"], "done");
        assert_eq!(room["tasks"][1]["status"], "blocked");
        assert_eq!(room["tasks"][1]["blockedReason"], "project");
        assert_eq!(room["tasks"][1]["runId"], "new");
        assert_eq!(room["tasks"][2]["blockedReason"], "dependency");
        assert_eq!(room["messages"][0]["taskId"], "b");
        assert_eq!(room["messages"][0]["failure"]["retryable"], true);
    }

    #[test]
    fn preflight_before_assignment_emits_one_message_retry_with_no_task() {
        let mut room = json!({
            "id":"room","messages":[],"tasks":[],
            "nativeRun":{"id":"new","classic":true,"mode":"work","stage":"preparing","status":"failed","error":"PROJECT_PREREQUISITES",
                "steps":[{"agent":"codex","stepId":"plan","status":"waiting"}]}
        });
        sync(&mut room).unwrap();
        sync(&mut room).unwrap();
        assert_eq!(rows(&room["messages"]).len(), 1);
        assert!(room["messages"][0]["taskId"].is_null());
        assert_eq!(room["messages"][0]["failure"]["kind"], "project");
        assert_eq!(room["messages"][0]["failure"]["retryable"], true);
    }

    #[test]
    fn legacy_approval_labels_are_corrected_without_changing_retries() {
        for (code, kind) in [
            ("INVALID_PLAN", "plan"),
            ("TASK_BLOCKED", "external"),
            ("PROJECT_ACCESS", "permission"),
            ("PERMISSION_REQUIRED", "permission"),
            ("OTHER", "approval"),
        ] {
            let mut message = json!({"error":true,"failure":{"kind":"approval","retryable":false},
                "text":format!("notice ({code})"),"blockedReason":"external","blockedNeed":"userAction"});
            assert_eq!(message_kind(&message), Some(kind));
            message["error"] = json!(false);
            assert_eq!(message_kind(&message), Some("approval"));
        }
        let mut archived = json!({"id":"old","status":"error","error":"TASK_BLOCKED","taskResults":[
            {"status":"blocked","blockedReason":"dependency"},{"status":"blocked","blockedReason":"tool","blockedNeed":"testShell"}
        ]});
        project_failure(&mut archived);
        assert_eq!(archived["status"], "blocked");
        assert_eq!(archived["failure"]["kind"], "permission");
        assert_eq!(archived["blockedNeed"], "testShell");
    }
}
