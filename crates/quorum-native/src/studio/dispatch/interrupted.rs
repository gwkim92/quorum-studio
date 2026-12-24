//! Checkpoint only public answer text. Keep unfinished replies out of the
//! workflow's success path (votes, verdicts, media and session reuse).
use super::*;

pub(super) fn checkpoint(room: &mut Value, index: usize, text: &str) {
    if !room["nativeTurnPartials"].is_object() {
        room["nativeTurnPartials"] = json!({});
    }
    room["nativeTurnPartials"][index.to_string()] =
        json!({"batch":room["nativeRun"]["batch"],"text":text});
}

pub(super) fn discard(room: &mut Value, index: usize) {
    if let Some(entries) = room["nativeTurnPartials"].as_object_mut() {
        entries.shift_remove(&index.to_string());
        if entries.is_empty() {
            room.as_object_mut()
                .unwrap()
                .shift_remove("nativeTurnPartials");
        }
    }
    if let Some(step) = room
        .pointer_mut(&format!("/nativeRun/steps/{index}"))
        .and_then(Value::as_object_mut)
    {
        step.shift_remove("unfinished");
    }
}

pub(super) fn save(room: &mut Value, index: usize, reason: &str) -> Result<()> {
    let saved = room["nativeTurnPartials"][index.to_string()].take();
    discard(room, index);
    let n = &room["nativeRun"];
    let st = &n["steps"][index];
    if saved["batch"] != n["batch"]
        || n["remote"] == true
        || st["status"] == "done"
        || workflow::internal_step(n, st)
        || (reason != "STOPPED" && workflow::draft_step(n, st))
    {
        return Ok(());
    }
    let Some(text) = saved["text"]
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= 480000)
    else {
        return Ok(());
    };
    let Some(agent @ ("anti" | "claude" | "codex")) = st["agent"].as_str() else {
        return Ok(());
    };
    let stopped = matches!(reason, "STOPPED" | "INTERRUPTED");
    let (kind, cause, hint) = workflow::explain(room, n, st, reason);
    let mut msg = message(agent, &format!("{text}\n\n{hint}"));
    msg["error"] = json!(!stopped);
    msg["interrupted"] = json!(stopped);
    msg["failure"] = json!({"kind":kind,"retryable":true,"code":reason,"cause":cause});
    msg["runId"] = n["id"].clone();
    msg["stepId"] = st["stepId"].clone();
    if n["remote"] != true {
        msg["trace"] = st["trace"].clone();
    }
    let private = n["mode"] == "discuss" && n["target"].is_string() && n["fromRoom"] != true;
    let task = st["taskId"].as_str().map(str::to_owned);
    workflow::unfinished::keep(&mut room["nativeRun"]["steps"][index], text);
    if let Some(tid) = task {
        if let Some(t) = room["tasks"]
            .as_array_mut()
            .and_then(|rows| rows.iter_mut().find(|t| t["id"] == tid))
        {
            msg["taskId"] = json!(tid);
            msg["taskTitle"] = t["title"].clone();
            msg["taskStatus"] = json!(if stopped { "stopped" } else { "error" });
            if t["messages"].is_null() {
                t["messages"] = json!([]);
            }
            t["messages"]
                .as_array_mut()
                .ok_or("INVALID_STORE")?
                .push(msg.clone());
        }
    }
    if private {
        return Ok(());
    }
    room["messages"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .push(msg);
    Ok(())
}

// A step without an error of its own ended for the reason of its run.
fn reason(n: &Value, step: &Value) -> String {
    let own = step["error"]
        .as_str()
        .filter(|_| step["status"] == "failed");
    let run = || {
        let code = n["error"].as_str();
        code.filter(|code| n["status"] == "failed" || *code == "STOPPED")
    };
    own.or_else(run).unwrap_or("INTERRUPTED").to_owned()
}

pub(in crate::studio) fn recover_partials(room: &mut Value) -> Result<()> {
    if !room["nativeTurnPartials"].is_object() {
        return Ok(());
    }
    let count = room["nativeRun"]["steps"].as_array().map_or(0, Vec::len);
    for index in 0..count {
        if room["nativeTurnPartials"][index.to_string()].is_object() {
            let n = &room["nativeRun"];
            let reason = reason(n, &n["steps"][index]);
            save(room, index, &reason)?;
        }
    }
    room.as_object_mut()
        .ok_or("INVALID_STORE")?
        .shift_remove("nativeTurnPartials");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room() -> Value {
        json!({"messages":[],"tasks":[{"id":"t","title":"검토","messages":[]}],
        "nativeRun":{"batch":"b","id":"run","mode":"execute","steps":[
            {"agent":"codex","stepId":"work","taskId":"t","status":"running"},
            {"agent":"anti","stepId":"review","status":"running"}
        ]}})
    }

    #[test]
    fn crash_recovers_latest_cumulative_reply_once_without_finishing_the_task() {
        let mut r = room();
        checkpoint(&mut r, 0, "일부");
        checkpoint(&mut r, 0, "일부 응답");
        checkpoint(&mut r, 1, "complete");
        discard(&mut r, 1);
        r["nativeRun"]["classic"] = json!(true);
        r["nativeRun"]["status"] = json!("stopped");
        r["nativeRun"]["error"] = json!("INTERRUPTED");
        r["nativeRun"]["steps"][0]["status"] = json!("stopped");
        r["nativeRun"]["steps"][1]["status"] = json!("done");
        recover_partials(&mut r).unwrap();
        recover_partials(&mut r).unwrap();
        workflow::sync(&mut r).unwrap();
        assert_eq!(r["nativeRun"]["steps"][0]["unfinished"], "일부 응답");
        assert!(r["nativeRun"]["steps"][1].get("unfinished").is_none());
        let msg = &r["messages"][0];
        assert!(msg["text"].as_str().unwrap().starts_with("일부 응답\n\n"));
        assert_eq!(msg["interrupted"], true);
        assert_eq!(msg["failure"]["kind"], "stopped");
        assert_eq!(msg["taskStatus"], "stopped");
        assert_eq!(r["tasks"][0]["messages"][0], *msg);
        assert_eq!(r["messages"].as_array().unwrap().len(), 1);
        assert!(r.get("nativeTurnPartials").is_none());
    }

    #[test]
    fn restart_keeps_a_failed_peers_checkpoint_distinct_from_the_interrupted_peer() {
        let mut r = room();
        r["nativeRun"]["classic"] = json!(true);
        r["nativeRun"]["status"] = json!("running");
        r["nativeRun"]["steps"][0]["status"] = json!("failed");
        r["nativeRun"]["steps"][0]["error"] = json!("TIMEOUT");
        checkpoint(&mut r, 0, "timed out");
        checkpoint(&mut r, 1, "unfinished");
        for _ in 0..2 {
            settle_interrupted(&mut r, "INTERRUPTED", Path::new("."), Path::new("store")).unwrap();
        }
        assert_eq!(r["nativeRun"]["status"], "stopped");
        assert_eq!(r["tasks"][0]["status"], "error");
        assert_eq!(r["messages"].as_array().unwrap().len(), 2);
        assert_eq!(r["messages"][0]["failure"]["kind"], "timeout");
        assert_eq!(r["messages"][0]["error"], true);
        assert_eq!(r["messages"][1]["failure"]["kind"], "stopped");
        assert_eq!(r["messages"][1]["interrupted"], true);
    }

    #[test]
    fn a_step_that_failed_with_its_run_names_the_reason_of_the_run() {
        for (error, status, code) in [
            ("PERMISSION_REQUIRED", "failed", "PERMISSION_REQUIRED"),
            ("STOPPED", "stopped", "STOPPED"),
            ("RESTORED", "stopped", "INTERRUPTED"),
        ] {
            let mut r = room();
            r["nativeRun"]["classic"] = json!(true);
            r["nativeRun"]["status"] = json!(status);
            r["nativeRun"]["error"] = json!(error);
            r["nativeRun"]["steps"][0]["status"] = json!(status);
            checkpoint(&mut r, 0, "일부 응답");
            recover_partials(&mut r).unwrap();
            let msg = &r["messages"][0];
            assert_eq!(msg["failure"]["code"], code);
            assert_eq!(msg["interrupted"], status == "stopped", "{error}");
        }
    }

    #[test]
    fn timeout_preserves_private_reply_only_in_its_task() {
        let mut r = room();
        r["nativeRun"]["mode"] = json!("discuss");
        r["nativeRun"]["target"] = json!("t");
        checkpoint(&mut r, 0, "private");
        save(&mut r, 0, "TIMEOUT").unwrap();
        r["nativeRun"]["classic"] = json!(true);
        r["nativeRun"]["status"] = json!("failed");
        r["nativeRun"]["error"] = json!("TIMEOUT");
        r["nativeRun"]["steps"][0]["status"] = json!("failed");
        workflow::sync(&mut r).unwrap();
        assert_eq!(r["messages"], json!([]));
        assert_eq!(r["tasks"][0]["messages"].as_array().unwrap().len(), 1);
        let msg = &r["tasks"][0]["messages"][0];
        assert!(msg["text"].as_str().unwrap().starts_with("private\n\n"));
        assert_eq!(msg["error"], true);
        assert_eq!(msg["failure"]["kind"], "timeout");
        assert_eq!(msg["taskStatus"], "error");
    }

    #[test]
    fn stopping_keeps_what_was_shown_of_a_decision_and_a_rejection_does_not() {
        for (reason, kept) in [("STOPPED", 1), ("INVALID_RESPONSE", 0)] {
            let mut r = room();
            r["nativeRun"]["steps"][0] =
                json!({"agent":"codex","stepId":"decide","role":"decide","status":"running"});
            checkpoint(&mut r, 0, "할인 순서가");
            save(&mut r, 0, reason).unwrap();
            assert_eq!(r["messages"].as_array().unwrap().len(), kept, "{reason}");
            assert!(r.get("nativeTurnPartials").is_none());
        }
    }

    #[test]
    fn recovery_never_exposes_protocol_data_or_unrelated_turns() {
        for patch in [
            json!({"batch":"another"}),
            json!({"remote":true}),
            json!({"automatic":true,"steps":[{"agent":"codex","role":"plan"}]}),
            json!({"steps":[{"agent":"codex","role":"decide"}]}),
            json!({"mode":"consensus","steps":[{"agent":"codex","stepId":"vote-1"}]}),
            json!({"steps":[{"agent":"codex","status":"done"}]}),
        ] {
            let mut r = room();
            checkpoint(&mut r, 0, "hidden");
            r["nativeRun"]
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            recover_partials(&mut r).unwrap();
            assert!(!r.to_string().contains("hidden"));
        }
    }

    #[test]
    fn a_report_whose_run_failed_afterwards_never_speaks_of_a_restart() {
        for (status, error, kind) in [
            ("failed", "PERMISSION_REQUIRED", "permission"),
            ("stopped", "STOPPED", "stopped"),
        ] {
            let mut r = room();
            checkpoint(&mut r, 0, "모든 검사를 통과했습니다.");
            let run = r["nativeRun"].as_object_mut().unwrap();
            run.insert("classic".into(), json!(true));
            run.insert("status".into(), json!(status));
            run.insert("error".into(), json!(error));
            r["nativeRun"]["steps"][0]["status"] = json!(status);
            recover_partials(&mut r).unwrap();
            let msg = &r["messages"][0];
            assert_eq!(msg["failure"]["kind"], kind);
            assert_eq!(msg["error"], status == "failed");
            let (_, hint) = workflow::failure_details(error);
            assert_eq!(msg["text"], format!("모든 검사를 통과했습니다.\n\n{hint}"));
        }
    }
}
