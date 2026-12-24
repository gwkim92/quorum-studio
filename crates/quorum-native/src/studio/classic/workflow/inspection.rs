//! A coordinator may reserve editing access before deciding on an entirely
//! read-only audit. Findings are reports, not post-edit acceptance decisions.
use super::*;

pub(super) fn only_reads(n: &Value) -> bool {
    n["classic"] == true
        && n["automatic"] == true
        && n["mode"] == "work"
        && matches!(n["action"].as_str(), Some("work" | "approve"))
        && n["isolated"] != true
        && n["computerUse"] != true
        && n["worktree"].is_null()
        && n["selectedWorktree"].is_null()
        && n["automationId"].is_null()
        && !rows(&n["steps"]).is_empty()
        && rows(&n["steps"])
            .iter()
            .all(|s| s["role"] == "review" && s["write"] == false && s["approvalStep"] == true)
}

pub(super) fn narrow_access(n: &mut Value) {
    if only_reads(n) {
        n["write"] = json!(false);
        n["requiresEdit"] = json!(false);
        for key in ["nativeAccess", "verifyCommand", "projectHooks", "mcp"] {
            n[key] = Value::Null;
        }
    }
}

// Older hosts stopped before synthesis when reviewers reported defects.
// Reuse only final responses from the same batch and attempt. Never rewrite
// their verdicts, and never use this path for a plan containing a writer.
pub(super) fn reuse_reports(room: &Value, n: &mut Value, task: &Value) -> bool {
    if !only_reads(n)
        || n["status"] != "failed"
        || n["error"] != "REVIEW_BLOCKED"
        || n["requiresEdit"] != true
        || !n["id"].is_string()
        || !n["batch"].is_string()
        || task["status"] != "blocked"
        || task["blockedReason"] != "dependency"
    {
        return false;
    }
    let Some((last, prior)) = rows(&n["steps"]).split_last() else {
        return false;
    };
    if prior.is_empty()
        || last["status"] != "waiting"
        || last["taskId"] != task["id"]
        || rows(&last["dependsOn"]).len() != prior.len()
        || !prior.iter().all(|s| {
            s["stepId"].is_string()
                && s["taskId"].is_string()
                && rows(&last["dependsOn"]).contains(&s["stepId"])
                && matches!(s["status"].as_str(), Some("failed" | "done"))
                && (s["error"].is_null() || s["error"] == "REVIEW_BLOCKED")
                && s["resultStatus"].is_null()
                && rows(&room["messages"]).iter().any(|m| {
                    m["runId"] == n["id"]
                        && m["nativeBatch"] == n["batch"]
                        && m["nativeStep"] == s["stepId"]
                        && m["taskId"] == s["taskId"]
                        && m["author"] == s["agent"]
                        && m["nativeReview"].is_boolean()
                        && reply::received(m)
                        && m["failure"].is_null()
                        && [
                            "error",
                            "interrupted",
                            "pending",
                            "private",
                            "hidden",
                            "internal",
                            "relayed",
                        ]
                        .iter()
                        .all(|k| m[*k] != true)
                })
        })
    {
        return false;
    }
    let count = prior.len();
    for i in 0..count {
        n["steps"][i]["status"] = json!("done");
        if let Some(step) = n["steps"][i].as_object_mut() {
            step.shift_remove("error");
        }
    }
    true
}
