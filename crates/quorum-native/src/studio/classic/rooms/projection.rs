//! Build the volatile part of a room response without retaining grants,
//! pending replies or task state in the shared transcript.
use super::*;
use crate::studio::classic::devtools;

pub(super) fn current_view(s: &Studio, id: &str, r: &Value, history: &MessageInfo) -> Value {
    let mut out = fields(
        r,
        "id name createdAt updatedAt notes ghAccount enabledAgents preferredModels preferredEfforts agentRoles autoReview autoSessionMemory smartRouting outputFiles contexts plan brief compactedMemory acknowledgedFailureRunId models handoffs decisionChain limitedAgents rejoinedAgents",
    );
    out["workspace"] = json!(workspace(s, r));
    out["demo"] = json!(r["demo"] == true);
    out["coordinator"] = json!(coordinator(r));
    capabilities(s, id, r, &mut out);
    agents_and_run(s, id, r, history, &mut out);
    run_history(r, &mut out);
    out["tasks"] = tasks(s, id, r);
    out["automations"] = projects::automations(r);
    out["artifacts"] = devtools::artifacts(r);
    let mail = media::summary(&s.data, r);
    if !mail["version"].is_null() {
        out["mailVersion"] = mail["version"].clone();
    }
    let log = journal(s, r);
    if !log.is_empty() {
        out["projectJournal"] = Value::Array(log);
    }
    live_replies(s, id, r, &mut out);
    out
}

fn capabilities(s: &Studio, id: &str, r: &Value, out: &mut Value) {
    let scoped = local_workspace(s, r);
    let local = s.edits && scoped;
    let available =
        scoped && !s.active.contains_key(id) && !s.fault && s.recovery.available_permits() > 0;
    out["nativeEditable"] = json!(s.edits && available);
    out["nativeBrowserAvailable"] = json!(cfg!(target_os = "macos") && s.edits && available);
    out["nativePreflightAvailable"] = json!(scoped);
    out["nativeResumeAvailable"] = json!(available);
    out["autoResumeOnLimit"] = json!(scoped && auto_resume(r, &s.project));
    if r["limitRecovery"].is_object() && visible(&r["limitRecovery"]) {
        out["limitRecovery"] = fields(
            &r["limitRecovery"],
            "runId resetAt dispatchedAt recoveredAgents",
        );
    }
    for key in LOCAL_PERMISSIONS {
        out[key] = json!(local && access(r, &s.project, key));
    }
    out["parallelWorktrees"] = json!(local && parallel(r));
    out["verifyCommand"] = json!(if local { verification(r) } else { "" });
    if local {
        // Use one filesystem snapshot within this response. No directory or
        // permission decision is reused by a later request or tool invocation.
        let (explicit, siblings) = crate::tools::home()
            .ok()
            .map(|h| {
                (
                    explicit_related_workspaces(r, &s.project, &h),
                    discover_sibling_repos_under(&s.project, &h),
                )
            })
            .unwrap_or_default();
        let allow_siblings = allows_siblings(r, &s.project);
        let mut effective = explicit.clone();
        if allow_siblings {
            include_siblings(&mut effective, &siblings);
        }
        let detected: Vec<Value> = siblings
            .into_iter()
            .filter_map(|p| {
                let path = p.to_str()?.to_owned();
                let name = p.file_name()?.to_str()?.to_owned();
                Some(json!({"name": name, "path": path}))
            })
            .collect();
        out["relatedWorkspaces"] = json!(explicit);
        out["allowSiblingRepos"] = json!(allow_siblings);
        out["effectiveRelatedWorkspaces"] = json!(
            effective
                .iter()
                .filter_map(|p| p.to_str())
                .collect::<Vec<_>>()
        );
        out["detectedSiblingRepos"] = json!(detected);
    } else {
        out["relatedWorkspaces"] = json!([]);
        out["allowSiblingRepos"] = json!(false);
        out["effectiveRelatedWorkspaces"] = json!([]);
        out["detectedSiblingRepos"] = json!([]);
    }
}

fn agents_and_run(s: &Studio, id: &str, r: &Value, history: &MessageInfo, out: &mut Value) {
    if let Some(enabled) = r["nativeSmartRouting"].as_bool() {
        out["smartRouting"] = json!(enabled);
    }
    out["sessions"] = json!({});
    for agent in AGENTS {
        if r["sessions"][agent].is_string()
            || r["nativeSessions"][agent]["id"].is_string()
            || workflow::has_work_session(r, agent)
            || r["accountSessions"][agent]
                .as_object()
                .is_some_and(|m| !m.is_empty())
        {
            out["sessions"][agent] = json!(true);
        }
    }
    out["run"] = run(r);
    s.tool_access.project(r, &mut out["run"]);
    out["mcpAllowed"] = s.tool_access.allowed(r);
    out["messages"] = json!([]);
    if out["nativeEditable"] == true && out["fullAccess"] == true && out["computerUse"] != true {
        if let Some(draft) = workflow::direct_work_draft(r, &history.last_user) {
            if workflow::direct_work_available(s, id) {
                out["directWorkDraft"] = draft;
            }
        }
    }
    for (agent, m) in history.outputs() {
        let model = m["model"].clone();
        let context = m["context"].clone();
        if model["id"].is_string() {
            if !out["models"].is_object() {
                out["models"] = json!({});
            }
            out["models"][agent] = model;
        }
        if context["limit"].is_number() && r["nativeSessions"][agent]["id"].is_string() {
            if !out["contexts"].is_object() {
                out["contexts"] = json!({});
            }
            out["contexts"][agent] = context;
        }
    }
}

fn run_history(r: &Value, out: &mut Value) {
    if out["plan"]["status"] == "pending" && !pending_plan(r) {
        out["plan"] = Value::Null;
    }
    out["handoffs"] = Value::Array(
        rows(&out["handoffs"])
            .iter()
            .filter(|h| h["workflowId"].is_string())
            .map(|h| {
                let mut record = h.clone();
                for key in ["completed", "blocked", "remaining"] {
                    if !record[key].is_array() {
                        record[key] = json!([]);
                    }
                }
                record
            })
            .collect(),
    );
    let mut history: Vec<_> = rows(&r["history"])
        .iter()
        .filter(|h| visible(h) && h["id"].is_string())
        .map(archived_run)
        .collect();
    // The native store archives the latest run on the next submission. Make
    // the same terminal record searchable and selectable immediately.
    let current = &out["run"];
    if current["id"].is_string()
        && matches!(
            current["status"].as_str(),
            Some("done" | "partial" | "error" | "blocked" | "stopped")
        )
        && !history.iter().any(|h| h["id"] == current["id"])
    {
        history.push(current.clone());
    }
    devtools::filter_checkpoints(r, &mut history);
    out["history"] = Value::Array(history);
}

fn tasks(s: &Studio, id: &str, r: &Value) -> Value {
    Value::Array(rows(&r["tasks"]).iter().filter(|t| visible(t)).map(|t| {
        let mut task = fields(t, "id title agent status phase description instruction request result summary worktree createdAt updatedAt startedAt endedAt resolvedAt runId taskId agentPlan attempts recoveries workflowId workflowTitle workflowIndex workflowTotal stepId dependsOn waitingFor dependencyIds context model usage blockedReason blockedNeed error failure commandGate pendingIntegration recoveredByHandoff computerUse readOnly canRetry changes checkpoint review");
        task["messages"] = messages(id,r,t);
        if workflow::can_retry_host(s, r, t) { task["canRetryHost"] = json!(true); }
        if task["agent"] == "agy" { task["agent"]=json!("anti"); }
        if matches!(task["status"].as_str(),Some("running" | "queued"))
            && !(s.active.contains_key(id) && rows(&r["nativeRun"]["steps"]).iter().any(|step| step["taskId"]==task["id"]))
        {
            task["status"]=json!("stopped");
        }
        if let Some(m) = latest_task_output(&task,task["agent"].as_str().unwrap_or_default()) {
            let model = m["model"].clone();
            let context = m["context"].clone();
            if model["id"].is_string() {task["model"] = model;}
            if context["limit"].is_number() && t["nativeSession"]["id"].is_string() {
                task["context"] = context;
            }
        }
        task["session"] = json!(t["session"].is_string() || t["nativeSession"]["id"].is_string() || t["accountSessions"].as_object().is_some_and(|m| !m.is_empty()));
        task
    }).collect())
}

fn live_replies(s: &Studio, id: &str, r: &Value, out: &mut Value) {
    if let Some(live) = s.active.get(id) {
        for (&index, text) in &live.streams {
            let step = &r["nativeRun"]["steps"][index];
            let mut pending = json!({"id":format!("{id}-{index}-stream"), "text":text, "pending":true,
                "author":step["agent"].as_str().unwrap_or("system"),"runId":out["run"]["id"],"at":out["run"]["startedAt"]});
            pending["trace"] = step["trace"].clone();
            workflow::mark_discussion(&r["nativeRun"], step, &mut pending);
            if pending["opinion"] == true || pending["coordinator"] == true {
                pending["lineageId"] = r["nativeRun"]["batch"].clone();
            }
            if step["computerUse"] == true
                || (out["run"]["computerUse"] == true && step["write"] == true)
            {
                pending["computerUse"] = json!(true);
            }
            if let Some(agent) = step["agent"].as_str() {
                if out["run"]["progress"][agent].is_object() {
                    out["run"]["progress"][agent]["messageId"] = pending["id"].clone();
                }
            }
            if let Some(task) = out["tasks"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|t| t["id"] == step["taskId"])
            {
                pending["taskId"] = task["id"].clone();
                task["messages"]
                    .as_array_mut()
                    .unwrap()
                    .push(pending.clone());
            }
            if !r["nativeRun"]["target"].is_string() || r["nativeRun"]["fromRoom"] == true {
                out["messages"].as_array_mut().unwrap().push(pending);
            }
        }
    }
}
