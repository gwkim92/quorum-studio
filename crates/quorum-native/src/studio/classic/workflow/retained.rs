//! Host-owned resumptions of unfinished isolated runs. Neither the coordinator
//! nor the previous invocation can supply a new grant, review result or receipt.
use super::*;

fn retained_edit(room: &Value, run: &Value, project: &Path) -> bool {
    local_write(room, run, project)
        && run["isolated"] == true
        && run["requiresEdit"] == true
        && matches!(run["status"].as_str(), Some("failed" | "stopped"))
        && matches!(run["mode"].as_str(), Some("work" | "team"))
        && run["computerUse"] != true
        && run["transfer"] != true
        && run["mcp"].is_null()
        && run["id"].is_string()
        && run["batch"].is_string()
        && run["worktree"]["id"] == run["batch"]
        && run["worktree"]["path"].is_string()
}

// Host-added final reviews have no task record. Offer their own graph ID
// only when it identifies the sole remaining step of this local checkout.
fn host_review(room: &Value, run: &Value, project: &Path) -> Option<Value> {
    let steps = rows(&run["steps"]);
    let (review, earlier) = steps.split_last()?;
    let id = review["stepId"].as_str()?;
    if !retained_edit(room, run, project)
        || review["role"] != "review"
        || review["write"] != false
        || review["computerUse"] == true
        || review["approvalStep"] == true
        || !review["taskId"].is_null()
        || !matches!(review["status"].as_str(), Some("failed" | "stopped"))
        || !rows(&run["pool"]).contains(&review["agent"])
        || !enabled(room).iter().any(|p| review["agent"] == p.as_str())
        || rows(&room["tasks"]).iter().any(|t| t["id"] == id)
        || earlier.iter().any(|s| s["status"] != "done")
        || !earlier
            .iter()
            .any(|s| s["role"] == "work" && s["write"] == true)
        || coordinator::ready(steps).ok()?.as_slice() != [earlier.len()]
    {
        return None;
    }
    Some(
        json!({"id":id,"stepId":id,"hostReview":true,"runId":run["id"],"batch":run["batch"],
        "agent":review["agent"],"status":review["status"],"title":bounded(&review["title"],120),
        "phase":"verify","canEdit":false}),
    )
}

pub(super) fn offer(room: &Value, n: &mut Value, pending_wt: &Value, project: &Path) {
    let targeted = n["target"].is_string();
    let may_edit = n["mayEdit"] == true;
    let enabled_pool = enabled(room);
    let wt_parallel_ok = pending_wt["parallelWorktrees"] != true || rooms::parallel(room);
    let mut pending_tasks: Vec<_> = rows(&pending_wt["steps"])
        .iter()
        .filter(|st| {
            st["status"] != "done"
                && st["taskId"].is_string()
                && (!targeted || st["taskId"] == n["target"])
                && enabled_pool.iter().any(|p| st["agent"] == p.as_str())
        })
        .filter_map(|st| {
            let tid = &st["taskId"];
            let t = rows(&room["tasks"]).iter().find(|t| t["id"] == *tid)?;
            let mut item = json!({
                "id": tid,
                "stepId": st["stepId"],
                "agent": st["agent"],
                "status": t["status"],
                "title": bounded(&t["title"], 120),
                "phase": t["phase"],
                "canEdit": may_edit
                    && wt_parallel_ok
                    && t["phase"] != "verify"
                    && check_deps(room, t).is_ok(),
            });
            if t["blockedReason"].is_string() {
                item["blockedReason"] = t["blockedReason"].clone();
            }
            if t["blockedNeed"].is_string() {
                item["blockedNeed"] = t["blockedNeed"].clone();
            }
            Some(item)
        })
        .collect();
    if pending_tasks.is_empty() && !targeted && may_edit && wt_parallel_ok {
        pending_tasks.extend(host_review(room, pending_wt, project));
    }
    let remaining_steps = rows(&pending_wt["steps"])
        .iter()
        .filter(|st| st["status"] != "done")
        .count();
    let pending_review_only = !pending_tasks.is_empty()
        && rows(&pending_wt["steps"])
            .iter()
            .filter(|st| st["status"] != "done")
            .all(|st| st["role"] == "review");
    n["pendingWorktreeRun"] = pending_wt.clone();
    n["pendingWorktreeReviewOnly"] = json!(pending_review_only);
    n["resumable"] = json!(pending_tasks);
    n["pendingWorktree"] = json!({
        "batch": pending_wt["batch"],
        "error": pending_wt["error"],
        "remainingSteps": remaining_steps,
        "tasks": pending_tasks,
    });
}

// Re-evaluate the offered ID under the commit lock. The proposal is not a grant.
pub(super) fn validate_host_review(room: &Value, n: &Value, project: &Path) -> Result<bool> {
    let taskless = n["pendingWorktree"]["tasks"][0]["hostReview"] == true;
    if taskless && (n["appendWorktreeSteps"].is_array() || n["resumeWorktreeTaskId"].is_string()) {
        let offered = &n["pendingWorktree"]["tasks"][0];
        if n["target"].is_string()
            || n["mayEdit"] != true
            || !rows(&n["resumable"]).contains(offered)
            || host_review(room, &n["pendingWorktreeRun"], project).as_ref() != Some(offered)
            || n["resumeWorktreeTaskId"].is_string()
                && (n["write"] == true || n["resumeWorktreeTaskId"] != offered["id"])
        {
            return Err("STALE_RUN");
        }
    }
    Ok(taskless)
}

// A retained review owes the same checks on a fresh invocation. Keep
// pendingVerification and pendingCheckIds, never the previous verdict.
pub(super) fn reset_step(step: &mut Value) -> Result<()> {
    let review = step["role"] == "review";
    let fields = step.as_object_mut().ok_or("INVALID_STORE")?;
    for key in [
        "blockedNeed",
        "blockedReason",
        "error",
        "waitingFor",
        "resultStatus",
        "untested",
        "incomplete",
        "asked",
        "trace",
        "health",
    ] {
        fields.shift_remove(key);
    }
    if review {
        for key in [
            "reviewCorrection",
            "requirementChecks",
            "requirementReviewRun",
            "reviewAccepted",
            "reviewStats",
            "reviewStop",
            "browserProof",
        ] {
            fields.shift_remove(key);
        }
    }
    step["status"] = json!("waiting");
    Ok(())
}

// The checkout and completed steps belong to the old batch. A new invocation
// always pins a fresh project admission and starts with its own run identity.
pub(super) fn publish(
    s: &Studio,
    room: &mut Value,
    id: &str,
    n: &Value,
    mut resumed: Value,
    old_id: Value,
    notice_text: &str,
) -> Result<()> {
    let notice_text = outcome::announced(&resumed, "resume", notice_text);
    renew(&mut resumed, n["id"].clone());
    resumed["startedAt"] = n["startedAt"].clone();
    resumed["status"] = json!("running");
    resumed["stage"] = json!("queued");
    resumed["error"] = Value::Null;
    resumed["endedAt"] = Value::Null;
    resumed["stopping"] = json!(false);
    resumed["retry"] = json!(true);
    resumed["deciding"] = json!(false);
    steering::reopen(&mut resumed)?;
    steering::take_over(&mut resumed, n)?;
    earlier_files::take_over(&mut resumed, n);
    commit::inherit(&mut resumed, n);
    bind_settings(room, &mut resumed, &s.project, false, false)?;
    let admission = projects::admission(&s.data, id, &s.project, true)?;
    if admission["brief"]["revision"] != n["projectRevision"] {
        return Err("STALE_RUN");
    }
    projects::pin(&mut resumed, admission);
    let mut notice = message("system", notice_text);
    notice["runId"] = resumed["id"].clone();
    notice["retryOf"] = old_id;
    array(&mut room["messages"])?.push(notice);
    room["nativeRun"] = resumed;
    earlier_files::settle(room, &s.media_root());
    sync(room)
}
