//! Reconnect an unsent request, retry a silent workflow step with the same
//! assignee, or hand off a definitively failed team task.
use super::*;

// Called only through the pre-delivery watchdog path. An ACP worker can
// stall while opening a fresh session, before receiving the first prompt.
pub(super) fn acp_startup(run: &Value, step: &Value, reason: &str) -> bool {
    reason == "TIMEOUT"
        && run["retry"] == true
        && step["agent"] == "anti"
        && step["taskId"].is_string()
        && step["reconnected"] != true
        && (step["role"] == "review" && step["write"] != true
            || step["role"] == "work" && step["write"] == true && step["freshSession"] == true)
}

fn candidate<'a>(room: &'a Value, index: usize, reason: &str) -> Option<&'a str> {
    let run = &room["nativeRun"];
    let step = &run["steps"][index];
    let agent = step["agent"].as_str()?;
    if run["classic"] != true
        || run["status"] != "running"
        || step["status"] != "running"
        || run["stopping"] == true
        || run["remote"] == true
        || run["demo"] == true
        || run["isolated"] == true
        || run["computerUse"] == true
        || run["transfer"] == true
        || run["parallelWorktrees"] == true
        || !run["attachments"].as_array().is_some_and(Vec::is_empty)
        || [
            "automationId",
            "followupId",
            "mailId",
            "mailCall",
            "selectedWorktree",
            "worktree",
            "mcp",
            "quotaRetryOf",
        ]
        .iter()
        .any(|key| !run[*key].is_null())
        || (reason != "SILENT_STALL" && !run["verifyCommand"].is_null())
        || step["handoffFrom"].is_string()
        || step["silentRecovery"] == true
        // Waiting for the provider is not work of the agent.
        || step["trace"]
            .as_array()
            .is_some_and(|a| a.iter().any(|row| row["kind"] != "waiting"))
        || room["nativeTurnPartials"][index.to_string()]["batch"] == run["batch"]
    {
        return None;
    }
    if run["retry"] == true || !run["nativeAccess"].is_null() {
        // No handoff and no replay of a request sent to a provider.
        return acp_startup(run, step, reason).then_some(agent);
    }
    if reason == "SILENT_STALL" {
        let clean = run["workflowId"].is_string()
            && run["workflowId"] == run["batch"]
            && matches!(run["mode"].as_str(), Some("work" | "team" | "plan"))
            && run["write"] == true
            && step["role"] == "work"
            && step["write"] == true
            && step["reconnected"] != true
            && step["partialText"].is_null()
            && step["result"].is_null()
            && step["taskId"].is_string()
            && run["steeringCount"].as_u64().unwrap_or(0) == 0
            && step["scope"] == "workspace"
            && run["pushRequested"] != true
            && room["tasks"].as_array().is_some_and(|tasks| {
                tasks.iter().any(|t| {
                    t["id"] == step["taskId"]
                        && t["workflowId"] == run["batch"]
                        && t["status"] == "running"
                        && t["agent"] == agent
                        && t["nativeSession"].is_null()
                })
            });
        return clean.then_some(agent);
    }
    if matches!(reason, "QUOTA_INTERRUPTED" | "PROVIDER_REJECTED")
        && (run["mode"] != "team" || !step["taskId"].is_string() || step["role"] != "work")
    {
        return None;
    }
    if step["reconnected"] != true && matches!(reason, "DISCONNECTED" | "TIMEOUT" | "CLI_START") {
        return Some(agent);
    }
    // Never substitute a named recipient, a reviewed plan assignment, an
    // existing private session or a consensus voter. The admitted pool is
    // already scoped to the active identities originally selected by the host.
    if run["automatic"] != true
        || run["named"] == true
        || run["target"].is_string()
        || run["planId"].is_string()
        || run["mode"] == "consensus"
        || !matches!(
            run["mode"].as_str(),
            Some("work" | "team" | "discuss" | "plan")
        )
        || !matches!(
            reason,
            "CLI_MISSING"
                | "CLI_START"
                | "QUOTA_LIMIT"
                | "DISCONNECTED"
                | "TIMEOUT"
                | "QUOTA_INTERRUPTED"
                | "PROVIDER_REJECTED"
        )
        || !(step["taskId"].is_string()
            || matches!(step["role"].as_str(), Some("plan" | "decide" | "review")))
    {
        return None;
    }
    let steps = run["steps"].as_array()?;
    run["pool"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter(|p| {
            *p != agent
                && matches!(*p, "codex" | "claude")
                && run["allowances"][*p].as_f64() != Some(0.0)
                && !steps
                    .iter()
                    .any(|st| st["agent"] == *p && st["status"] == "running")
                && room["enabledAgents"]
                    .as_array()
                    .is_none_or(|a| a.iter().any(|v| v.as_str() == Some(*p)))
        })
        .min_by_key(|p| {
            steps.iter().any(|st| {
                st["agent"] == *p && (st["role"] == "review") != (step["role"] == "review")
            })
        })
}

pub(super) fn can_interrupt(room: &Value, index: usize) -> bool {
    candidate(room, index, "SILENT_STALL").is_some()
}

pub(super) fn claim(
    shared: &Shared,
    id: &str,
    original: &Value,
    index: usize,
    reason: &str,
    partial: Option<&str>,
) -> Result<bool> {
    let mut s = shared.lock().map_err(|_| "STATE")?;
    let mut next = s.data.clone();
    let room = find(&mut next, id)?;
    if s.fault
        || s.remote_room(room)
        || room["nativeRun"]["id"] != original["id"]
        || room["nativeRun"]["steps"][index]["agent"] != original["steps"][index]["agent"]
        || room["nativeRun"]["steeringCount"] != original["steeringCount"]
    {
        return Ok(false);
    }
    // Preserve the failed provider's public text under its original identity.
    // Commit it only if the existing handoff rules also permit a replacement.
    if let Some(text) = partial {
        if original["steps"][index]["agent"] != "anti"
            || room["nativeRun"]["batch"] != original["batch"]
        {
            return Ok(false);
        }
        let error = match reason {
            "QUOTA_INTERRUPTED" => "QUOTA_LIMIT",
            "PROVIDER_REJECTED" => "PROVIDER_ERROR",
            _ => return Ok(false),
        };
        interrupted::checkpoint(room, index, text);
        interrupted::save(room, index, error)?;
    }
    let Some(agent) = candidate(room, index, reason).map(str::to_owned) else {
        return Ok(false);
    };
    let n = &mut room["nativeRun"];
    let st = &mut n["steps"][index];
    let prior = field(st, "agent", 12)?.to_owned();
    let task_id = st["taskId"].clone();
    let note = if prior == agent {
        st["reconnected"] = json!(true);
        if reason == "SILENT_STALL" {
            st["silentRecovery"] = json!(true);
            let task = room["tasks"]
                .as_array_mut()
                .and_then(|tasks| tasks.iter_mut().find(|task| task["id"] == task_id))
                .ok_or("TASK_NOT_FOUND")?;
            let count = task["recoveries"].as_u64().unwrap_or_default();
            task["recoveries"] = json!(count.saturating_add(1));
            format!("{prior}의 응답이 없어 같은 단계에서 한 번 다시 연결합니다.")
        } else {
            format!("{prior} 연결이 끊겨 요청을 보내기 전에 한 번 다시 연결합니다.")
        }
    } else {
        if matches!(reason, "QUOTA_INTERRUPTED" | "PROVIDER_REJECTED") {
            st["continueHandoff"] = json!(true);
        }
        st["handoffFrom"] = json!(prior);
        st["agent"] = json!(agent);
        if matches!(st["role"].as_str(), Some("decide" | "plan")) {
            n["coordinator"] = json!(agent);
        }
        if task_id.is_string() {
            let task = room["tasks"]
                .as_array_mut()
                .and_then(|t| t.iter_mut().find(|v| v["id"] == task_id))
                .ok_or("TASK_NOT_FOUND")?;
            if task["status"] != "running"
                || task["agent"] != prior
                || task["nativeSession"].is_object()
            {
                return Ok(false);
            }
            task["agent"] = json!(agent);
            task["handoffFromAgent"] = json!(prior);
        }
        if matches!(reason, "QUOTA_INTERRUPTED" | "PROVIDER_REJECTED") {
            format!(
                "{prior}의 응답이 중단되어 변경 사항이 없는 현재 단계만 {agent}에게 인계합니다."
            )
        } else {
            let cause = if reason == "QUOTA_LIMIT" {
                "사용 한도"
            } else {
                "연결 실패"
            };
            format!("{prior}의 {cause}로 아직 전송하지 않은 단계를 {agent}에게 인계합니다.")
        }
    };
    let mut msg = message("system", &note);
    msg["runId"] = original["id"].clone();
    msg["stepId"] = original["steps"][index]["stepId"].clone();
    room["messages"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .push(msg);
    s.commit(next)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acp_start_timeout_on_retry_can_only_reconnect_the_same_step_once() {
        let room = json!({"nativeRun":{"status":"running","mode":"work","classic":true,
            "retry":true,"batch":"b","attachments":[],"nativeAccess":{"allowTestShell":true},
            "steps":[{"agent":"anti","role":"work","write":true,"status":"running","taskId":"t","freshSession":true}]}});
        assert_eq!(candidate(&room, 0, "TIMEOUT"), Some("anti"));
        for reason in [
            "DISCONNECTED",
            "QUOTA_LIMIT",
            "SILENT_STALL",
            "PROVIDER_ERROR",
        ] {
            assert_eq!(candidate(&room, 0, reason), None);
        }
        for (key, value) in [
            ("reconnected", json!(true)),
            ("trace", json!([{}])),
            ("agent", json!("codex")),
            ("freshSession", json!(false)),
        ] {
            let mut copy = room.clone();
            copy["nativeRun"]["steps"][0][key] = value;
            assert_eq!(candidate(&copy, 0, "TIMEOUT"), None, "{key}");
        }
        let mut review = room;
        review["nativeRun"]["steps"][0] =
            json!({"agent":"anti","role":"review","status":"running","taskId":"r"});
        assert_eq!(candidate(&review, 0, "TIMEOUT"), Some("anti"));
        review["nativeRun"]["mcp"] = json!("external");
        assert_eq!(candidate(&review, 0, "TIMEOUT"), None);
    }

    #[test]
    fn only_an_untouched_local_workflow_step_can_resume_after_silence() {
        let room = json!({"tasks":[{"id":"t","agent":"codex","status":"running","workflowId":"b"}],
            "nativeRun":{"batch":"b","workflowId":"b","status":"running","mode":"team","classic":true,
                "write":true,"text":"검색 수정","attachments":[],"verifyCommand":"cargo test",
                "steps":[{"agent":"codex","role":"work","scope":"workspace","write":true,"status":"running","taskId":"t"}]}});
        assert_eq!(candidate(&room, 0, "SILENT_STALL"), Some("codex"));
        for (k, v) in [
            ("pushRequested", json!(true)),
            ("steeringCount", json!(1)),
            ("mode", json!("ship")),
            ("workflowId", json!("prior")),
            ("computerUse", json!(true)),
        ] {
            let mut r = room.clone();
            r["nativeRun"][k] = v;
            assert!(!can_interrupt(&r, 0), "{k}");
        }
        for (k, v) in [
            ("reconnected", json!(true)),
            ("trace", json!([{}])),
            ("partialText", json!("part")),
            ("role", json!("review")),
            ("taskId", json!("other")),
            ("scope", json!("external")),
            ("scope", Value::Null),
        ] {
            let mut r = room.clone();
            r["nativeRun"]["steps"][0][k] = v;
            assert!(!can_interrupt(&r, 0), "{k}");
        }
    }
    #[tokio::test]
    async fn anti_partial_is_saved_only_with_an_eligible_handoff() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let app = Studio::open(data.path(), project.path(), true, None).unwrap();
        let run = json!({"id":"run","batch":"b","status":"running","mode":"team","classic":true,"automatic":true,
            "attachments":[],"pool":["codex","anti"],"steps":[{"agent":"anti","role":"work","status":"running","taskId":"t"}]});
        let mut room = json!({"id":"r","name":"test","messages":[],"nativeRun":run,"tasks":[{"id":"t","agent":"anti","status":"running","messages":[]}]});
        interrupted::checkpoint(&mut room, 0, "partial");
        room["nativeRun"]["named"] = json!(true);
        app.lock().unwrap().data["rooms"] = json!([room]);
        assert!(!claim(&app, "r", &run, 0, "PROVIDER_REJECTED", Some("partial")).unwrap());
        {
            let mut s = app.lock().unwrap();
            let room = &mut s.data["rooms"][0];
            assert_eq!(room["messages"], json!([]));
            assert_eq!(room["nativeTurnPartials"]["0"]["text"], "partial");
            room["nativeRun"]["named"] = json!(false);
        }
        assert!(claim(&app, "r", &run, 0, "PROVIDER_REJECTED", Some("partial")).unwrap());
        let s = app.lock().unwrap();
        let room = &s.data["rooms"][0];
        assert_eq!(room["messages"][0]["author"], "anti");
        assert_eq!(room["messages"][0]["error"], true);
        assert_eq!(room["nativeRun"]["steps"][0]["agent"], "codex");
        assert!(room["nativeTurnPartials"].is_null());
    }

    #[test]
    fn one_reconnect_then_one_admitted_replacement_without_widening_scope() {
        let mut room = json!({"enabledAgents":["codex","claude","anti"],"nativeRun":{
            "batch":"b","status":"running","mode":"team","classic":true,"automatic":true,"attachments":[],
            "pool":["codex","anti","claude"],"steps":[{"agent":"codex","role":"work","status":"running","taskId":"t"}]}});
        assert_eq!(candidate(&room, 0, "DISCONNECTED"), Some("codex"));
        assert_eq!(candidate(&room, 0, "QUOTA_LIMIT"), Some("claude"));
        assert_eq!(candidate(&room, 0, "QUOTA_INTERRUPTED"), Some("claude"));
        let mut named = room.clone();
        named["nativeRun"]["named"] = json!(true);
        assert_eq!(candidate(&named, 0, "PROVIDER_REJECTED"), None);
        named["nativeRun"]["named"] = json!(false);
        named["nativeRun"]["steps"][0]["trace"] = json!([{"kind":"waiting"}]);
        assert_eq!(candidate(&named, 0, "QUOTA_INTERRUPTED"), Some("claude"));
        named["nativeRun"]["steps"][0]["trace"] = json!([{"kind":"waiting"},{"kind":"executing"}]);
        assert_eq!(candidate(&named, 0, "QUOTA_INTERRUPTED"), None);
        room["nativeRun"]["steps"][0]["reconnected"] = json!(true);
        assert_eq!(candidate(&room, 0, "DISCONNECTED"), Some("claude"));
        for key in [
            "named",
            "remote",
            "retry",
            "isolated",
            "nativeAccess",
            "mcp",
            "automationId",
            "computerUse",
        ] {
            let mut changed = room.clone();
            changed["nativeRun"][key] = json!(true);
            assert_eq!(candidate(&changed, 0, "DISCONNECTED"), None, "{key}");
        }
        assert_eq!(candidate(&room, 0, "STOPPED"), None);
        room["nativeRun"]["allowances"] = json!({"claude":0});
        assert_eq!(candidate(&room, 0, "DISCONNECTED"), None);
        room["nativeRun"]["allowances"] = json!({});
        room["nativeRun"]["steps"][0]["handoffFrom"] = json!("codex");
        assert_eq!(candidate(&room, 0, "DISCONNECTED"), None);
    }
}
