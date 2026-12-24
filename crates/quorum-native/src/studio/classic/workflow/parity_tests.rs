use super::*;

fn room() -> Value {
    json!({"id":"r","coordinator":"codex","workspace":"/project","messages":[],"history":[],"tasks":[{"id":"task","agent":"claude","title":"수정","messages":[],"status":"done"}]})
}

#[test]
fn retry_reopens_only_a_confirmed_acp_failure_and_uses_the_completed_peer() {
    let mut r = room();
    let mut n = json!({"classic":true,"id":"old","batch":"b","status":"done",
    "mode":"discuss","action":"consult","write":false,"steps":[
        {"stepId":"consult-claude","agent":"claude","write":false,"status":"done"},
        {"stepId":"consult-anti","agent":"anti","write":false,"status":"done","usage":{"model":"old"}},
        {"stepId":"conclude","agent":"codex","write":false,"status":"done","dependsOn":["consult-claude","consult-anti"]}
    ]});
    r["messages"] = json!([
        {"id":"1","runId":"first","nativeBatch":"b","nativeStep":"consult-claude","stepId":"consult-claude","author":"claude","opinion":true,"text":"retained-peer"},
        {"id":"2","runId":"old","nativeBatch":"b","nativeStep":"consult-anti","stepId":"consult-anti","author":"anti","opinion":true,"text":agent::ACP_NOT_FOUND},
        {"id":"3","runId":"old","nativeBatch":"b","stepId":"conclude","author":"codex","text":"obsolete-result"}
    ]);
    let id = json!("2");
    for (key, value) in [
        ("status", json!("running")),
        ("write", json!(true)),
        ("mcp", json!("named")),
        ("automationId", json!("timer")),
        ("id", json!("another")),
        ("batch", json!("other")),
    ] {
        let mut other = n.clone();
        other[key] = value;
        assert_eq!(
            reopen_acp_consultation(&mut r, &mut other, &id),
            Err("STALE_RUN")
        );
    }
    let mut valid = r.clone();
    valid["messages"][1]["text"] = json!("real opinion");
    assert_eq!(
        reopen_acp_consultation(&mut valid, &mut n, &id),
        Err("STALE_RUN")
    );
    for (key, value) in [
        ("nativeStep", json!("other")),
        ("interrupted", json!(true)),
        ("private", json!(true)),
        ("pending", json!(true)),
    ] {
        let mut invalid = r.clone();
        invalid["messages"][1][key] = value;
        assert_eq!(
            reopen_acp_consultation(&mut invalid, &mut n, &id),
            Err("STALE_RUN")
        );
    }
    reopen_acp_consultation(&mut r, &mut n, &id).unwrap();
    assert_eq!(n["steps"][0]["status"], "done");
    assert_eq!(n["steps"][1]["status"], "waiting");
    assert!(n["steps"][1]["usage"].is_null());
    assert_eq!(n["steps"][2]["status"], "waiting");
    assert_eq!(r["messages"][1]["error"], true);
    assert_eq!(r["messages"][2]["text"], "obsolete-result");
    n["id"] = json!("retry");
    n["retry"] = json!(true);
    n["steps"][1]["status"] = json!("done");
    r["nativeRun"] = n.clone();
    for (key, val) in [
        ("nativeBatch", json!("x")),
        ("private", json!(true)),
        ("interrupted", json!(true)),
        ("hidden", json!(true)),
        ("error", json!(true)),
        ("author", json!("other")),
    ] {
        let mut stray = r["messages"][0].clone();
        stray[key] = val;
        stray["text"] = json!("unrelated");
        array(&mut r["messages"]).unwrap().push(stray);
    }
    array(&mut r["messages"]).unwrap().push(json!({"runId":"retry","nativeBatch":"b","nativeStep":"consult-anti","stepId":"consult-anti","author":"anti","opinion":true,"text":"fresh-peer"}));
    let prompt_for = |index: usize| {
        let step = &n["steps"][index];
        context(&r, step, crate::studio::context(&r, step))
    };
    let prompt = prompt_for(2);
    for expected in ["retained-peer", "fresh-peer"] {
        assert_eq!(prompt.matches(expected).count(), 1);
    }
    for excluded in ["unrelated", "NOT_FOUND", "obsolete-result"] {
        assert!(!prompt.contains(excluded));
    }
    assert!(!prompt_for(1).contains("retained-peer"));
}

fn turn(r: &mut Value, text: &str) -> Value {
    let body = json!({"text":text,"mode":"auto"});
    let project = Path::new("/project");
    let mut n = prepare(r, &body, true, project).unwrap();
    automatic_turn::arm(r, &mut n, &body, true, project).unwrap();
    n["id"] = json!(uuid());
    n["status"] = json!("running");
    let mut m = message("user", text);
    m["runId"] = n["id"].clone();
    array(&mut r["messages"]).unwrap().push(m);
    r["nativeRun"] = n.clone();
    n
}
#[test]
fn wording_never_selects_an_action_or_grants_a_writer() {
    let mut base = room();
    base["nativeClassicAccess"] =
        json!({"roomId":"r","workspace":"/project","fullAccess":true,"allowTestShell":true});
    base["nativeRun"] = json!({"id":"reply","classic":true,"mode":"discuss","requestedMode":"auto",
        "status":"done","autoReason":"default","autoFallback":"invalid","projectRevision":3,"write":false});
    base["messages"] = json!([
        {"author":"user","runId":"original","text":"그래 해결해"},
        {"author":"user","runId":"original","text":"hidden-instruction","hidden":true},
        {"author":"codex","runId":"original","text":"읽기 전용입니다."},
        {"author":"user","runId":"reply","text":"진행"},
        {"author":"codex","runId":"reply","text":"이번 단계는 읽기 전용입니다."}
    ]);
    for text in [
        "진행",
        "계속해",
        "ㄱㄱ",
        "이대로 마저 부탁해",
        "Explica primero",
        "아까 얘기한 방식이면 좋겠어",
        "이걸 어떻게 해결해?",
        "‘수정하지 마’ 문구를 지워 줄래?",
        "수정하지 말고 확인만 해줘",
        "왜 쓰기 금지야?",
        "계획만",
        "그래 해결해",
    ] {
        let mut r = base.clone();
        let n = turn(&mut r, text);
        assert_eq!(n["deciding"], true, "{text}");
        assert_eq!(n["write"], false);
        assert_eq!(n["requiresEdit"], false);
        assert_eq!(n["steps"][0]["role"], "decide");
        assert_eq!(n["steps"][0]["write"], false);
        assert!(n["nativeAccess"].is_null());
        assert!(n["action"].is_null());
        assert_eq!(
            offered(&n),
            vec![
                "answer",
                "ask",
                "resume",
                "consult",
                "consensus",
                "plan",
                "work",
                "team"
            ]
        );
        let st = &n["steps"][0];
        let history = context(&r, st, crate::studio::context(&r, st));
        assert!(history.contains("그래 해결해"));
        assert!(!history.contains("hidden-instruction"));
        assert!(delivery::confirmation(&n).is_some());
        decision(&mut r, 0, r#"{"action":"decline","github":"none"}"#, None).unwrap();
        assert!(delivery::confirmation(&r["nativeRun"]).is_none());
        assert!(!offered(&r["nativeRun"]).contains(&"direct"));
        assert_eq!(r["nativeRun"]["write"], false);
        assert!(r["nativeRun"]["action"].is_null());
        decision(
            &mut r,
            0,
            r#"{"action":"answer","write":false,"message":"answer"}"#,
            None,
        )
        .unwrap();
        assert_eq!(r["nativeRun"]["write"], false);
        assert_eq!(r["nativeRun"]["action"], "answer");
    }
}

#[test]
fn a_task_decision_cannot_switch_sessions_or_publish_a_private_reply() {
    let project = Path::new("/project");
    let mut r = room();
    let body = json!({"text":"같은 방식으로","mode":"auto","taskId":"task"});
    let mut n = prepare(&r, &body, true, project).unwrap();
    automatic_turn::arm(&r, &mut n, &body, true, project).unwrap();
    assert_eq!(offered(&n), vec!["answer", "ask", "resume"]);
    n["id"] = json!("new");
    r["nativeRun"] = n;
    decision(
        &mut r,
        0,
        r#"{"action":"resume","taskId":"unknown","write":true}"#,
        None,
    )
    .unwrap();
    assert_eq!(r["nativeRun"]["deciding"], true);
    decision(
        &mut r,
        0,
        r#"{"action":"answer","message":"private","write":false}"#,
        None,
    )
    .unwrap();
    assert_eq!(r["tasks"][0]["messages"][0]["text"], "private");
    assert!(rows(&r["messages"]).is_empty());
}

#[test]
fn action_and_write_intent_must_agree_and_invalid_responses_never_create_tasks() {
    for bad in [
        json!({"action":"work","write":false,"tasks":[{"agent":"codex","phase":"implement","title":"x","instruction":"x"}]}),
        json!({"action":"team","write":false}),
        json!({"action":"answer","write":true,"message":"x"}),
        json!({"action":"work","write":true,"tasks":[{"agent":"codex","title":"x","instruction":"x"}]}),
        json!({"action":"work","write":true,"tasks":[{"agent":"codex","title":"x","instruction":"x","phase":"implement","scope":"external"}]}),
        json!({"action":"plan","write":false,"tasks":[]}),
    ] {
        let mut r = room();
        turn(&mut r, "마저 부탁합니다");
        decision(&mut r, 0, &bad.to_string(), None).unwrap();
        assert!(r["nativeRun"]["decisionRetry"].is_string());
        decision(&mut r, 0, &bad.to_string(), None).unwrap();
        let run = &r["nativeRun"];
        assert!(
            matches!(run["action"].as_str(), Some("ask" | "answer")),
            "{bad}"
        );
        assert!(!rows(&run["steps"]).iter().any(|st| st["write"] == true));
        assert_eq!(run["write"], false);
        assert_eq!(rows(&r["tasks"]).len(), 1);
        assert!(!rows(&r["messages"]).iter().any(|m| m["text"] == "x"));
    }
}

#[test]
fn explicit_write_limits_apply_before_commands_and_auto_decisions() {
    for text in ["/ship", "/heal-ci"] {
        assert_eq!(
            prepare(
                &room(),
                &json!({"mode":"auto","text":text,"write":false}),
                true,
                Path::new("/project")
            ),
            Err("EDIT_DISABLED")
        );
    }
    assert_eq!(
        prepare(
            &room(),
            &json!({"mode":"auto","text":"anything","write":"true"}),
            true,
            Path::new("/project")
        ),
        Err(INVALID)
    );
}

#[test]
fn isolated_question_ends_before_checkout_and_late_steering_keeps_review() {
    let mut r = room();
    r["nativeRun"] = json!({"classic":true,"id":"a","mode":"team","isolated":true,"write":true,"requiresEdit":true,
        "steps":[{"stepId":"plan","agent":"codex","role":"plan","status":"running","write":false}]});
    ask_plan(
        &mut r,
        0,
        r#"{"message":"clarify","questions":["which?"]}"#,
        None,
    )
    .unwrap();
    assert_eq!(r["nativeRun"]["awaitingReply"], true);
    assert_eq!(r["nativeRun"]["isolated"], false);
    assert_eq!(r["nativeRun"]["write"], false);
    r["nativeRun"] = json!({"classic":true,"id":"b","coordinator":"codex","mode":"work","isolated":true,"write":true,
        "steeringQueue":["상태는?"],"steps":[
        {"stepId":"edit","role":"work","agent":"codex","write":true,"status":"done","dependsOn":[]},
        {"stepId":"review","role":"review","agent":"claude","write":false,"status":"done","dependsOn":["edit"]}]});
    assert!(follow_steering(&mut r["nativeRun"]).unwrap());
    r["nativeRun"]["steps"][2]["status"] = json!("running");
    steer_decision(
        &mut r,
        2,
        r#"{"message":"report","write":false}"#,
        None,
        true,
    )
    .unwrap();
    let steps = rows(&r["nativeRun"]["steps"]);
    assert_eq!(steps[3]["role"], "review");
    assert_eq!(steps[3]["agent"], "claude");
    assert_eq!(coordinator::ready(steps).unwrap(), vec![3]);
}

fn ensure_strict(v: &Value) {
    if v["type"] == "object" {
        assert_eq!(v["additionalProperties"], false);
        let properties = v["properties"].as_object().unwrap();
        assert_eq!(properties.len(), rows(&v["required"]).len());
        for (key, schema) in properties {
            assert!(rows(&v["required"]).contains(&json!(key)));
            ensure_strict(schema);
        }
    }
    if v["type"] == "array" {
        ensure_strict(&v["items"]);
    }
}

#[test]
fn all_nine_coordinator_actions_validate_before_scheduling() {
    let item = json!({"agent":"codex","stepId":"change","scope":"workspace","phase":"implement","title":"수정","instruction":"문서 변경","dependsOn":[],"computerUse":false});
    for (action, mode) in [
        ("answer", "discuss"),
        ("ask", "discuss"),
        ("consult", "discuss"),
        ("team", "team"),
        ("consensus", "consensus"),
        ("work", "work"),
        ("plan", "plan"),
        ("approve", "work"),
        ("resume", "discuss"),
    ] {
        let mut r = room();
        if action == "approve" {
            r["plan"] = json!({"id":"p","workspace":"/project","request":"문서 수정","status":"pending","tasks":[{"agent":"codex","id":"a","stepId":"edit","scope":"workspace","title":"문서 수정","instruction":"문서 수정","write":true,"dependsOn":[]}]});
        }
        let n = turn(
            &mut r,
            if action == "approve" {
                "승인"
            } else {
                "문서를 수정해줘"
            },
        );
        assert_eq!(n["steps"][0]["role"], "decide");
        assert_eq!(n["steps"][0]["write"], false);
        ensure_strict(&reply::schema(&n, &n["steps"][0]).unwrap());
        let d = json!({"action":action,"message":"답변","tasks":[item],"consultations":[{"agent":"claude","question":"변경 범위는?"}],"questions":["어떤 문서인가요?"],"questionOptions":[["A","B"]],"taskId":"task","planTaskIds":["a"],"write":matches!(action,"work"|"team"|"approve"),"computerUse":false});
        decision(&mut r, 0, &d.to_string(), None).unwrap();
        let n = &r["nativeRun"];
        assert_eq!(n["action"], action, "{n}");
        assert_eq!(n["mode"], mode);
        assert_eq!(n["write"], matches!(action, "team" | "work" | "approve"));
        if action == "ask" {
            assert_eq!(n["awaitingReply"], true);
        }
        if action == "plan" {
            assert_eq!(r["plan"]["status"], "pending");
        }
        if action == "approve" {
            assert_eq!(r["plan"]["status"], "approved");
        }
        if action == "resume" {
            assert_eq!(r["tasks"][0]["messages"][0]["taskId"], "task");
        }
        coordinator::ready(rows(&n["steps"])).unwrap();
    }
}

#[test]
fn no_forged_authority_or_pending_transfer_approval() {
    for text in ["문서를 수정하지 마", "수정해도 될까요?", "검토만 해줘"] {
        let mut r = room();
        let b = json!({"text":text,"mode":"auto","write":false});
        let root = Path::new("/project");
        let mut n = prepare(&r, &b, true, root).unwrap();
        automatic_turn::arm(&r, &mut n, &b, true, root).unwrap();
        assert!(!offered(&n).contains(&"work"));
        r["nativeRun"] = n;
        decision(&mut r,0,r#"{"action":"work","write":true,"message":"응답","tasks":[{"agent":"claude","stepId":"q","title":"실행","instruction":"실행","phase":"implement"}]}"#,None).unwrap();
        assert_eq!(r["nativeRun"]["write"], false);
        assert_eq!(rows(&r["tasks"]).len(), 1);
    }
    let mut r = room();
    r["plan"] = json!({"id":"pending","workspace":"/project","transfer":{},"status":"pending",
        "tasks":[{"id":"a","agent":"claude","title":"수정"}]});
    let n = turn(&mut r, "승인");
    for blocked in ["approve", "work", "team"] {
        assert!(!offered(&n).contains(&blocked));
    }
    assert_eq!(n["resumable"][0]["canEdit"], false);
}

#[test]
fn task_context_counts_only_completed_messages_without_rewriting_history() {
    let mut r = room();
    r["nativeRun"] = json!({"classic":true,"id":"next","retry":true});
    let messages = array(&mut r["tasks"][0]["messages"]).unwrap();
    messages.push(message("user", "original question"));
    for flag in [
        "error",
        "interrupted",
        "pending",
        "private",
        "hidden",
        "internal",
    ] {
        for _ in 0..2 {
            let mut row = message("claude", "excluded response");
            row[flag] = json!(true);
            messages.push(row);
        }
    }
    messages.push(message("mail", "excluded mail"));
    messages.push(message("claude", "completed response"));
    let stored = r["tasks"][0]["messages"].clone();

    let prompt = context(&r, &json!({"taskId":"task"}), String::new());
    assert!(prompt.contains("original question"));
    assert!(prompt.contains("completed response"));
    assert!(!prompt.contains("excluded"));
    assert_eq!(r["tasks"][0]["messages"], stored);
}

#[test]
fn quota_checkpoint_is_bound_to_the_original_step_and_first_automatic_retry() {
    let step = json!({"stepId":"answer","agent":"claude","quotaInterrupted":true});
    let hint = failure_details("QUOTA_LIMIT").1;
    let r = json!({
        "nativeRun":{"id":"next","classic":true,"retry":true,"quotaContinuation":0,
            "quotaRetryOf":"old","steps":[step]},
        "limitRecovery":{"runId":"old"},
        "messages":[
            {"author":"claude","runId":"old","stepId":"answer","error":true,
                "failure":{"kind":"quota"},"text":format!("fragment\n\n{hint}")},
            {"author":"system","runId":"next","retryOf":"old"}
        ]
    });
    assert_eq!(quota_excerpt(&r, &step), Some("fragment"));
    for (key, value) in [
        ("runId", json!("other")),
        ("author", json!("anti")),
        ("stepId", json!("other")),
        ("taskId", json!("other")),
        ("private", json!(true)),
        ("pending", json!(true)),
        ("failure", json!({"kind":"timeout"})),
    ] {
        let mut changed = r.clone();
        changed["messages"][0][key] = value;
        assert_eq!(quota_excerpt(&changed, &step), None, "{key}");
    }
    let mut later = r;
    later["nativeRun"]["id"] = json!("manual-retry");
    assert_eq!(quota_excerpt(&later, &step), None);
}

#[test]
fn terminal_notices_without_partial_output_distinguish_stops_from_failures() {
    for (status, reason, kind, cause, stopped) in [
        ("stopped", "STOPPED", "stopped", "stopped_user", true),
        ("stopped", "INTERRUPTED", "stopped", "interrupted", true),
        ("stopped", "SAVE_FAILED", "unknown", "unknown", false),
        ("failed", "TIMEOUT", "timeout", "timeout", false),
    ] {
        let mut r = room();
        r["nativeRun"] = json!({"classic":true,"id":"attempt","status":status,"error":reason,
            "mode":"work","steps":[{"agent":"claude","taskId":"task","status":status}]});
        sync(&mut r).unwrap();
        sync(&mut r).unwrap();

        assert_eq!(rows(&r["messages"]).len(), 1);
        assert_eq!(r["tasks"][0]["messages"], r["messages"]);
        let row = &r["messages"][0];
        assert_eq!(row["interrupted"], stopped, "{reason}");
        assert_eq!(row["error"], !stopped, "{reason}");
        assert_eq!(
            row["failure"],
            json!({"kind":kind,"code":reason,"cause":cause,"retryable":true})
        );
        // The code belongs in the details, never in the sentence.
        assert!(!row["text"].as_str().unwrap().contains(reason));
        assert_eq!(row["runId"], "attempt");
        assert_eq!(row["taskId"], "task");
        assert!(!completed_exchange(row));
    }
}

#[test]
fn retry_keeps_only_completed_peer_answers_across_attempts() {
    let mut r = room();
    turn(&mut r, "검토해줘");
    decision(&mut r, 0, r#"{"action":"consult","consultations":[{"agent":"claude","question":"A?"},{"agent":"anti","question":"B?"}]}"#, None).unwrap();
    let batch = r["nativeRun"]["batch"].clone();
    let first = r["nativeRun"]["id"].clone();
    record_output(&mut r, 0, message("claude", "first answer")).unwrap();
    r["nativeRun"]["steps"][0]["status"] = json!("done");
    for flag in [
        "error",
        "interrupted",
        "pending",
        "private",
        "hidden",
        "internal",
    ] {
        let mut row = json!({"author":"anti","runId":first,"nativeBatch":batch,
            "stepId":"consult-anti","opinion":true,"text":"invalid answer"});
        row[flag] = json!(true);
        array(&mut r["messages"]).unwrap().push(row);
    }
    array(&mut r["messages"]).unwrap().extend([
        json!({"author":"claude","runId":"other","nativeBatch":"other","opinion":true,"text":"unrelated"}),
        json!({"author":"anti","runId":"other","opinion":true,"text":"unknown lineage"}),
    ]);
    r["nativeRun"]["retry"] = json!(true);
    r["nativeRun"]["id"] = json!("second");
    record_output(&mut r, 1, message("anti", "second answer")).unwrap();
    r["nativeRun"]["steps"][1]["status"] = json!("done");
    r["nativeRun"]["id"] = json!("third");
    let exchanges = context(&r, &r["nativeRun"]["steps"][2], String::new());
    assert!(
        exchanges.contains("first answer") && exchanges.contains("second answer"),
        "{exchanges}"
    );
    assert!(
        exchanges.find("first answer") < exchanges.find("second answer")
            && !exchanges.contains("invalid answer")
            && !exchanges.contains("unrelated")
            && !exchanges.contains("unknown lineage")
    );
    record_output(&mut r, 2, message("codex", "conclusion")).unwrap();
    let last = rows(&r["messages"]).last().unwrap();
    assert_eq!(last["reviewedBy"], json!(["claude", "anti"]));
    assert_eq!(last["runId"], "third");
    assert_eq!(last["nativeBatch"], batch);
    assert_eq!(run(&r)["lineageId"], batch);
    let next = turn(&mut r, "검토해줘");
    assert_ne!(next["batch"], batch);
    assert!(!context(&r, &next["steps"][0], String::new()).contains("answer"));
}

#[test]
fn tags_preserve_choices_and_peer_context_and_blocked_capability() {
    let mut r = room();
    turn(&mut r, "일정을 정하자");
    decision(
        &mut r,
        0,
        r#"자문하겠습니다.
HABLYU_DECISION {"action":"consult","consultations":[{"agent":"claude","question":"일정은?"}]}"#,
        None,
    )
    .unwrap();
    let mut answer = message("claude", "화요일에 가능합니다.");
    answer["nativeStep"] = json!("consult-claude");
    record_output(&mut r, 0, answer).unwrap();
    r["nativeRun"]["steps"][0]["status"] = json!("done");
    r["nativeRun"]["retry"] = json!(true);
    r["nativeRun"]["id"] = json!(uuid());
    let conclude = message(
        "codex",
        r#"일정을 선택하세요.
HABLYU_QUESTIONS [{"question":"어느 요일인가요?","options":["화","화","수","목","금"]}]"#,
    );
    record_output(&mut r, 1, conclude).unwrap();
    let last = rows(&r["messages"]).last().unwrap();
    assert_eq!(last["questionOptions"], json!([["화", "수", "목"]]));
    assert_eq!(last["reviewedBy"], json!(["claude"]));
    let next = turn(&mut r, "화요일");
    let carried = context(&r, &next["steps"][0], String::new());
    assert!(carried.contains("화요일에 가능합니다."));
    assert!(carried.contains("어느 요일인가요?"));
    let n = prepare(
        &r,
        &json!({"mode":"work","taskId":"task","text":"내용 수정"}),
        true,
        Path::new("/project"),
    )
    .unwrap();
    r["nativeRun"] = n;
    let held = message(
        "claude",
        "테스트 권한이 필요합니다.\nHABLYU_RESULT blocked permission testShell",
    );
    record_output(&mut r, 0, held).unwrap();
    assert_eq!(result_error(&r, 0), Some("TASK_BLOCKED"));
    r["nativeRun"]["status"] = json!("failed");
    r["nativeRun"]["steps"][0]["status"] = json!("failed");
    r["nativeRun"]["error"] = json!("TASK_BLOCKED");
    sync(&mut r).unwrap();
    let t = &r["tasks"][0];
    assert_eq!(t["status"], "blocked");
    assert_eq!(t["blockedNeed"], "testShell");
    let mut n = r["nativeRun"].clone();
    assert_eq!(
        renew_task_access(&r, &mut n, t, Path::new("/project"), false),
        Err("RETRY_GRANT")
    );
    r["nativeClassicAccess"] =
        json!({"workspace":"/project","roomId":"r","fullAccess":true,"allowTestShell":true});
    renew_task_access(&r, &mut n, &r["tasks"][0], Path::new("/project"), false).unwrap();
    r["nativeRun"] = n;
    let mut st = r["nativeRun"]["steps"][0].clone();
    assert_eq!(
        step_access(&r, &st, Path::new("/project"), true),
        (false, true)
    );
    st["taskId"] = json!("different");
    assert_eq!(
        step_access(&r, &st, Path::new("/project"), true),
        (false, false)
    );
}

#[test]
fn steering_and_repairs_are_bounded_and_recheck_edits() {
    let mut n = json!({"coordinator":"codex","mode":"work","pool":["codex","claude"],"write":true,"steps":[
        {"stepId":"work","agent":"codex","write":true,"role":"work","status":"done","dependsOn":[]},
        {"stepId":"review","agent":"claude","write":false,"role":"review","status":"running","dependsOn":["work"]}]});
    for i in 0..2 {
        assert!(quality_repair(&mut n, 1 + i, &enabled(&json!({}))).unwrap());
        assert_eq!(
            n["steps"][1 + i]["agent"],
            if i == 0 { "codex" } else { "claude" }
        );
        n["steps"][1 + i]["status"] = json!("done");
    }
    assert!(!quality_repair(&mut n, 3, &enabled(&json!({}))).unwrap());
    n["steps"][3]["status"] = json!("done");
    n["steeringQueue"] = json!(["문서를 수정해줘"]);
    assert!(follow_steering(&mut n).unwrap());
    assert_eq!(n["steps"][4]["write"], false);
    assert_eq!(n["steps"][4]["role"], "steer");
    n["steps"][4]["status"] = json!("running");
    let mut r = json!({"nativeRun":n,"messages":[]});
    steer_decision(
        &mut r,
        4,
        r#"{"write":true,"message":"문서 변경"}"#,
        None,
        true,
    )
    .unwrap();
    let n = &mut r["nativeRun"];
    assert_eq!(n["steps"][4]["write"], true);
    assert_eq!(n["steps"][5]["role"], "review");
    n["steps"][4]["status"] = json!("done");
    n["steps"][5]["status"] = json!("done");
    n["steeringQueue"] = json!(["고치지 말고 검토만 해줘"]);
    assert!(follow_steering(n).unwrap());
    assert_eq!(n["steps"][6]["write"], false);
    n["steps"][6]["status"] = json!("running");
    steer_decision(
        &mut r,
        6,
        r#"{"write":false,"message":"검토 결과"}"#,
        None,
        true,
    )
    .unwrap();
    assert_eq!(r["messages"][1]["text"], "검토 결과");
    let n = &mut r["nativeRun"];
    assert_eq!(n["steps"][6]["status"], "done");
    assert!(!follow_steering(n).unwrap());
    assert_eq!(n["steerClosed"], true);
}

#[test]
fn node_plans_keep_the_verify_phase_and_ignore_no_missing_dependency() {
    let task = json!({"stepId":"edit","agent":"codex","title":"수정","instruction":"문서를 수정하세요","phase":"implement","computerUse":false,"dependsOn":[]});
    let check = json!({"stepId":"test","agent":"claude","title":"검증","instruction":"변경을 확인하세요","phase":"verify","computerUse":false,"dependsOn":["edit"]});
    let agents = vec!["codex".into(), "claude".into()];
    for text in [json!({"message":"수정하고 검증합니다.","tasks":[task,check],"questions":[],"questionOptions":[]}).to_string(),format!("계획입니다.\nHABLYU_TASKS {}",json!([task,check]))]{
        let d=coordinator::decide(&text,&agents,true).unwrap();
        assert!(!d.fallback);
        assert_eq!(d.steps[0]["write"],true);
        assert_eq!(d.steps[1]["role"],"review");
        assert_eq!(d.steps[1]["write"],false);
        assert_eq!(d.steps[1]["dependsOn"],json!(["edit"]));
    }
}

#[test]
fn approved_read_only_checks_keep_their_own_dependencies() {
    let mut r = room();
    let tasks = json!([
        {"id":"a","stepId":"inspect","phase":"implement","agent":"codex","title":"조사","instruction":"현재 상태 확인","write":false},
        {"id":"b","stepId":"logic","phase":"verify","agent":"claude","title":"논리","instruction":"논리 검증","dependsOn":["inspect"]},
        {"id":"c","stepId":"docs","phase":"verify","agent":"anti","title":"문서","instruction":"문서 검증","dependsOn":[]}
    ]);
    r["plan"] =
        json!({"id":"p","workspace":"/project","request":"검증","status":"pending","tasks":tasks});
    let mut steps = selected(&r, &json!({"planId":"p","tasks":tasks})).unwrap();
    verification_dependencies(&mut steps).unwrap();
    assert_eq!(coordinator::ready(&steps).unwrap(), vec![0]);
    assert_eq!(steps[1]["dependsOn"], json!(["inspect"]));
    assert_eq!(steps[2]["dependsOn"], json!(["inspect"]));
    steps[0]["status"] = json!("done");
    assert_eq!(coordinator::ready(&steps).unwrap(), vec![1, 2]);
    steps[2]["dependsOn"] = json!(["logic"]);
    verification_dependencies(&mut steps).unwrap();
    assert_eq!(coordinator::ready(&steps).unwrap(), vec![1]);
    steps[2]["dependsOn"] = json!([]);
    steps[0]["write"] = json!(true);
    verification_dependencies(&mut steps).unwrap();
    assert_eq!(steps[2]["dependsOn"], json!(["inspect", "logic"]));
    assert_eq!(coordinator::ready(&steps).unwrap(), vec![1]);

    turn(&mut r, "승인");
    decision(
        &mut r,
        0,
        r#"{"action":"approve","message":"진행","planTaskIds":["a","b","c"]}"#,
        None,
    )
    .unwrap();
    let n = &r["nativeRun"];
    assert_eq!(n["action"], "approve");
    assert_eq!(n["steps"][2]["dependsOn"], json!(["inspect"]));
    assert_eq!(
        r["tasks"].as_array().unwrap().last().unwrap()["dependsOn"],
        json!(["inspect"])
    );
}

fn exchanges(prompt: &str) -> Vec<Value> {
    let line = prompt
        .lines()
        .rev()
        .find(|l| l.starts_with('{') && l.contains("\"exchanges\""))
        .expect("exchange block");
    let v: Value = serde_json::from_str(line).unwrap();
    rows(&v["exchanges"]).to_vec()
}

#[test]
fn long_reports_are_marked_and_failed_consults_are_not_reviews() {
    let mut r = room();
    turn(&mut r, "검토해줘");
    decision(&mut r, 0, r#"{"action":"consult","consultations":[{"agent":"claude","question":"A?"},{"agent":"anti","question":"B?"}]}"#, None).unwrap();
    let long = format!("{}끝부분", "가".repeat(15000));
    record_output(&mut r, 0, message("claude", &long)).unwrap();
    r["nativeRun"]["steps"][0]["status"] = json!("done");
    // A row stored by an older host before provider notices failed the turn.
    let mut failed = message(
        "anti",
        "⚠ NOT_FOUND (code 404): Requested entity was not found.",
    );
    failed["questions"] = json!(["무시할 질문?"]);
    record_output(&mut r, 1, failed).unwrap();
    r["nativeRun"]["steps"][1]["status"] = json!("done");

    // The stored opinion keeps the whole report.
    let stored = rows(&r["messages"])
        .iter()
        .find(|m| m["author"] == "claude" && m["opinion"] == true)
        .unwrap();
    assert_eq!(stored["text"], long);

    let prompt = context(&r, &r["nativeRun"]["steps"][2], String::new());
    assert!(prompt.contains("received가 false") && prompt.contains("truncated가 true"));
    let items = exchanges(&prompt);
    assert_eq!(items.len(), 2, "{items:?}");
    let claude = items.iter().find(|v| v["agent"] == "claude").unwrap();
    let text = claude["text"].as_str().unwrap();
    assert_eq!(claude["received"], true);
    assert_eq!(claude["truncated"], true);
    assert_eq!(claude["length"], 15003);
    assert!(text.starts_with(&"가".repeat(12000)));
    assert!(text.contains("이하 3003자 생략") && !text.contains("끝부분"));
    let anti = items.iter().find(|v| v["agent"] == "anti").unwrap();
    assert_eq!(anti["received"], false);
    assert!(anti["questions"].is_null() && anti["truncated"].is_null());

    record_output(&mut r, 2, message("codex", "결론")).unwrap();
    let last = rows(&r["messages"]).last().unwrap();
    assert_eq!(last["reviewedBy"], json!(["claude"]));
}

#[test]
fn short_reports_pass_whole_and_share_one_budget() {
    let short = json!({"author":"claude","text":"  짧은 의견  "});
    assert_eq!(
        reply::relay(&short, 2600),
        json!({"agent":"claude","received":true,"text":"짧은 의견"})
    );
    let exact = json!({"author":"codex","text":"나".repeat(2600)});
    assert!(reply::relay(&exact, 2600)["truncated"].is_null());
    for text in ["", "   ", "⚠ Individual quota reached. Try later."] {
        assert!(!reply::received(&json!({"author":"anti","text":text})));
    }
    // Ordinary warnings and user text are answers.
    assert!(reply::received(
        &json!({"author":"anti","text":"⚠ 주의: 테스트가 없습니다."})
    ));
    assert!(reply::received(
        &json!({"author":"user","text":"⚠ NOT_FOUND (code 404): 그대로 전달"})
    ));
}

#[test]
fn team_answer_reruns_a_peer_whose_prior_opinion_failed() {
    let mut r = room();
    r["nativeRun"] = json!({"classic":true,"mode":"team","status":"done","awaitingReply":true,
        "id":"prior","batch":"b","text":"팀 작업","pool":["codex","claude","anti"],"coordinator":"codex"});
    let long = "다".repeat(13000);
    array(&mut r["messages"]).unwrap().extend([
        json!({"author":"claude","runId":"prior","nativeBatch":"b","opinion":true,"stepId":"consult-claude","text":long}),
        json!({"author":"anti","runId":"prior","nativeBatch":"b","opinion":true,"stepId":"consult-anti",
            "text":"⚠ NOT_FOUND (code 404): Requested entity was not found."}),
    ]);
    let mut n = prepare(
        &r,
        &json!({"text":"그대로 진행","mode":"team"}),
        true,
        Path::new("/project"),
    )
    .unwrap();
    let prior = rows(&n["priorOpinions"]).to_vec();
    assert_eq!(prior.len(), 1, "{prior:?}");
    assert_eq!(prior[0]["agent"], "claude");
    assert_eq!(prior[0]["truncated"], true);
    assert_eq!(prior[0]["length"], 13000);
    let pool: Vec<String> = ["codex", "claude", "anti"].map(String::from).to_vec();
    schedule(&mut n, &pool).unwrap();
    let ids: Vec<_> = rows(&n["steps"])
        .iter()
        .filter_map(|s| s["stepId"].as_str())
        .collect();
    assert_eq!(ids, ["consult-anti", "plan"]);
    n["id"] = json!("next");
    r["nativeRun"] = n;
    record_output(&mut r, 0, message("anti", "new-evidence")).unwrap();
    r["nativeRun"]["steps"][0]["status"] = json!("done");
    let renewed = reply::prior_opinions(&r);
    assert_eq!(rows(&renewed).len(), 2);
    assert_eq!(renewed[0], prior[0]);
    assert_eq!(renewed[1]["text"], "new-evidence");
}

#[test]
fn named_discussion_retry_relays_completed_peers_once_to_the_answer() {
    let mut r = room();
    let mut n = prepare(
        &r,
        &json!({"text":"@코덱 @클로 확인","mode":"discuss"}),
        true,
        Path::new("/project"),
    )
    .unwrap();
    n["id"] = json!("first");
    r["nativeRun"] = n;
    record_output(&mut r, 1, message("claude", "completed-evidence")).unwrap();
    r["nativeRun"]["steps"][1]["status"] = json!("done");
    r["nativeRun"]["id"] = json!("second");
    r["nativeRun"]["retry"] = json!(true);
    let prompt = |room: &Value, index: usize| {
        let step = &room["nativeRun"]["steps"][index];
        context(room, step, crate::studio::context(room, step))
    };
    assert!(!prompt(&r, 0).contains("completed-evidence"));
    record_output(&mut r, 0, message("codex", "new-evidence")).unwrap();
    r["nativeRun"]["steps"][0]["status"] = json!("done");
    let answer = prompt(&r, 2);
    for evidence in ["completed-evidence", "new-evidence"] {
        assert_eq!(answer.matches(evidence).count(), 1, "{answer}");
    }
}

#[test]
fn automatic_approval_requires_explicit_ids_for_the_same_plan() {
    let mut initial = room();
    initial["tasks"] = json!([]);
    initial["plan"] = json!({"id":"p","workspace":"/project","request":"문서 수정","status":"pending","tasks":[
        {"agent":"codex","id":"a","stepId":"first","title":"1번","instruction":"수정 A","write":true,"scope":"workspace"},
        {"agent":"codex","id":"b","stepId":"second","title":"2번","instruction":"수정 B","write":true,"scope":"workspace"}
    ]});
    turn(&mut initial, "두 번째만 진행해 줘.");
    let approve = json!({"action":"approve","write":true,"message":"두 번째만 진행합니다."});
    for ids in [
        None,
        Some(json!([])),
        Some(json!(null)),
        Some(json!(["a", "a"])),
        Some(json!(["unknown"])),
    ] {
        let mut r = initial.clone();
        let mut d = approve.clone();
        if let Some(ids) = ids {
            d["planTaskIds"] = ids;
        }
        let _ = decision(&mut r, 0, &d.to_string(), None);
        assert_eq!(r["plan"]["status"], "pending", "{d}");
        assert_eq!(r["nativeRun"]["write"], false);
        assert!(rows(&r["tasks"]).is_empty());
    }
    let mut d = approve;
    d["planTaskIds"] = json!(["b"]);
    let mut changed = initial.clone();
    changed["plan"]["tasks"][1]["instruction"] = json!("대체 지시");
    let _ = decision(&mut changed, 0, &d.to_string(), None);
    assert_eq!(changed["plan"]["status"], "pending");
    assert!(rows(&changed["tasks"]).is_empty());
    for ids in [json!(["b"]), json!(["a", "b"])] {
        let mut r = initial.clone();
        d["planTaskIds"] = ids.clone();
        decision(&mut r, 0, &d.to_string(), None).unwrap();
        assert_eq!(r["plan"]["status"], "approved");
        let picked = rows(&r["plan"]["approvedTasks"]);
        assert_eq!(picked.len(), rows(&ids).len());
        assert_eq!(picked.last().unwrap()["instruction"], "수정 B");
    }
}

#[test]
fn automatic_scope_depends_on_task_effect_not_language() {
    for (request, instruction, scope, accepted) in [
        (
            "배포해도 되는지 확인만 해줘",
            "운영 서버에 배포한다.",
            "external",
            false,
        ),
        (
            "Deploy now",
            "Perform an external action",
            "external",
            false,
        ),
        (
            "오타만 수정해",
            "Deploy button label typo correction only",
            "workspace",
            true,
        ),
        (
            "문구 확인",
            "릴리스 문서를 검토하고 수정하세요",
            "workspace",
            true,
        ),
        ("변경 계획", "모호한 작업", "", false),
    ] {
        let mut r = room();
        turn(&mut r, request);
        let mut t = json!({"agent":"codex","stepId":"edit","title":"작업","phase":"implement","instruction":instruction,"dependsOn":[],"computerUse":false});
        if !scope.is_empty() {
            t["scope"] = json!(scope);
        }
        let d = json!({"action":"plan","message":"계획","write":false,"tasks":[t]});
        let _ = decision(&mut r, 0, &d.to_string(), None);
        assert_eq!(r["plan"]["status"] == "pending", accepted, "{d}");
        assert_ne!(r["nativeRun"]["write"], true);
    }
}

#[test]
fn visible_selection_only_narrows_an_auto_approval() {
    let mut base = room();
    base["tasks"] = json!([]);
    base["plan"] = json!({"id":"p","workspace":"/project","request":"수정","status":"pending","tasks":[
        {"id":"a","agent":"codex","stepId":"first","title":"A","instruction":"first","scope":"workspace","write":true},
        {"id":"b","agent":"claude","stepId":"second","title":"B","instruction":"second","scope":"workspace","write":true}
    ]});
    for (selection, ids, expected) in [
        (json!({"planId":"p","taskIds":["b"]}), json!(["b"]), true),
        (
            json!({"planId":"p","taskIds":["b"]}),
            json!(["a", "b"]),
            false,
        ),
        (json!({"planId":"p","taskIds":[]}), json!(["b"]), false),
        (json!({"planId":"old","taskIds":["b"]}), json!(["b"]), false),
        (
            json!({"planId":"p","taskIds":["b","b"]}),
            json!(["b"]),
            false,
        ),
        (
            json!({"planId":"p","taskIds":["a","other"]}),
            json!(["a"]),
            false,
        ),
        (Value::Null, json!(["a"]), false),
    ] {
        let mut r = base.clone();
        let mut n = turn(&mut r, "진행");
        let body = json!({"text":"진행","mode":"auto","planSelection":selection});
        automatic_turn::arm(&base, &mut n, &body, true, Path::new("/project")).unwrap();
        r["nativeRun"] = n;
        let d = json!({"action":"approve","message":"실행","write":true,"planTaskIds":ids});
        let _ = decision(&mut r, 0, &d.to_string(), None);
        assert_eq!(r["plan"]["status"] == "approved", expected, "{selection}");
        assert_eq!(rows(&r["tasks"]).len(), usize::from(expected));
    }
}

#[test]
fn stale_selection_never_opens_a_fresh_writer_or_resumes_work() {
    for status in ["dismissed", "approved", "missing"] {
        let mut r = room();
        if status != "missing" {
            r["plan"] =
                json!({"id":"stale","status":status,"workspace":"/project","tasks":[{"id":"b"}]});
        }
        let body = json!({"text":"선택한 작업만 진행","mode":"auto","planSelection":{"planId":"stale","taskIds":["b"]}});
        let mut n = prepare(&r, &body, true, Path::new("/project")).unwrap();
        automatic_turn::arm(&r, &mut n, &body, true, Path::new("/project")).unwrap();
        assert_eq!(n["mayEdit"], false);
        for action in ["work", "team", "approve"] {
            assert!(!offered(&n).contains(&action));
        }
        assert!(rows(&n["resumable"]).iter().all(|t| t["canEdit"] == false));
    }
}

#[tokio::test]
async fn auto_mention_with_auto_review_preserves_cross_reviewer_profile_and_prunes_unused() {
    let data = tempfile::tempdir().unwrap();
    let project_dir = tempfile::tempdir().unwrap();
    let app = Studio::open(data.path(), project_dir.path(), true, None).unwrap();
    let project = app.lock().unwrap().project();
    let setup = |action_json: &str| {
        let mut s = app.lock().unwrap();
        let mut r = json!({
            "id": "r",
            "name": "방",
            "coordinator": "codex",
            "workspace": project,
            "autoReview": true,
            "enabledAgents": ["codex", "claude"],
            "messages": [],
            "history": [],
            "tasks": []
        });
        let body = json!({"text": "@codex 수정해줘", "mode": "auto"});
        let mut n = prepare(&r, &body, true, &project).unwrap();
        automatic_turn::arm(&r, &mut n, &body, true, &project).unwrap();
        assert_eq!(n["deciding"], true);
        assert_eq!(n["pool"], json!(["codex"]));
        n["id"] = json!("run-1");
        n["status"] = json!("running");
        n["profiles"] = json!({"codex": "prof-codex", "claude": "prof-claude"});
        r["nativeRun"] = n;
        s.data["rooms"] = json!([r]);
        let rev =
            projects::admission(&s.data, "r", &project, true).unwrap()["brief"]["revision"].clone();
        s.data["rooms"][0]["nativeRun"]["projectRevision"] = rev;
        automatic_turn::commit_decision(&mut s, "r", 0, action_json, None).unwrap();
        s.data["rooms"][0]["nativeRun"].clone()
    };

    let work_decision = json!({
        "action": "work",
        "write": true,
        "message": "수정합니다.",
        "tasks": [{
            "agent": "codex",
            "stepId": "edit",
            "title": "수정",
            "instruction": "파일 수정",
            "phase": "implement",
            "scope": "workspace",
            "dependsOn": [],
            "computerUse": false
        }]
    })
    .to_string();
    let promoted = setup(&work_decision);
    assert_eq!(promoted["write"], true);
    let review_step = rows(&promoted["steps"]).last().unwrap();
    assert_eq!(review_step["role"], "review");
    assert_eq!(review_step["agent"], "claude");
    assert_eq!(promoted["pool"], json!(["codex", "claude"]));
    assert_eq!(promoted["profiles"]["codex"], "prof-codex");
    assert_eq!(promoted["profiles"]["claude"], "prof-claude");

    let answer_decision = json!({
        "action": "answer",
        "write": false,
        "message": "설명만 드립니다."
    })
    .to_string();
    let answered = setup(&answer_decision);
    assert_eq!(answered["write"], false);
    assert_eq!(answered["pool"], json!(["codex"]));
    assert_eq!(answered["profiles"]["codex"], "prof-codex");
    assert!(answered["profiles"].get("claude").is_none());
}

#[test]
fn coordinator_hints_surface_solo_streak_discussion_gap_and_limited_agents() {
    let mut r = room();
    r["enabledAgents"] = json!(["codex", "claude"]);
    r["history"] = json!([
        {"id":"h1","mode":"work","action":"work","status":"done","taskIds":["t1"],"agents":{"codex":"완료"}},
        {"id":"h2","mode":"work","action":"work","status":"done","taskIds":["t2"],"agents":{"codex":"완료"}}
    ]);
    r["nativeRun"] = json!({"id":"h3","mode":"work","action":"work","status":"done","taskIds":["t3"],"agents":{"codex":"완료"}});
    let body = json!({"text":"새 기능을 추가해 줘","mode":"auto"});
    let mut n = prepare(&r, &body, true, Path::new("/project")).unwrap();
    automatic_turn::arm(&r, &mut n, &body, true, Path::new("/project")).unwrap();
    assert_eq!(n["recentSolo"], json!({"agent":"codex","count":3}));
    assert_eq!(n["discussionGap"], json!({"count":3,"missing":true}));
    let mut prompt_before_limit = String::new();
    automatic_turn::prompt(&n, &mut prompt_before_limit);
    assert!(
        prompt_before_limit.contains("주의(협업 균형)"),
        "{prompt_before_limit}"
    );
    assert!(
        prompt_before_limit.contains("주의(사전 논의 부족)"),
        "{prompt_before_limit}"
    );

    n["allowances"] = json!({"claude":0,"codex":80});
    let mut prompt_text = String::new();
    automatic_turn::prompt(&n, &mut prompt_text);
    assert!(!prompt_text.contains("주의(협업 균형)"));
    assert!(
        prompt_text.contains("주의(사전 논의 부족)"),
        "{prompt_text}"
    );
    assert!(
        prompt_text.contains("주의(사용 한도 도달)"),
        "{prompt_text}"
    );
    assert!(
        prompt_text.contains("\"limitedAgents\":[\"claude\"]"),
        "{prompt_text}"
    );

    // No hints when there is recent team discussion, multiple participants, and healthy allowances
    let mut calm = room();
    calm["enabledAgents"] = json!(["codex", "claude"]);
    calm["history"] = json!([
        {"id":"h1","mode":"team","action":"team","status":"done","taskIds":["t1","t2"],"agents":{"codex":"완료","claude":"완료"}}
    ]);
    let mut n2 = prepare(&calm, &body, true, Path::new("/project")).unwrap();
    automatic_turn::arm(&calm, &mut n2, &body, true, Path::new("/project")).unwrap();
    assert!(n2["recentSolo"].is_null());
    assert!(n2["discussionGap"].is_null());
    let mut calm_prompt = String::new();
    automatic_turn::prompt(&n2, &mut calm_prompt);
    assert!(!calm_prompt.contains("주의(협업 균형)"));
    assert!(!calm_prompt.contains("주의(사전 논의 부족)"));
    assert!(!calm_prompt.contains("주의(사용 한도 도달)"));
}

/// An unfinished copy adds a way to go on with it and takes none away.
const BESIDE_PENDING_COPY: [&str; 8] = [
    "answer",
    "ask",
    "resume",
    "consult",
    "consensus",
    "plan",
    "work",
    "team",
];

#[test]
fn pending_worktree_can_answer_or_auto_resume_or_continue_without_blocking() {
    let data = tempfile::tempdir().unwrap();
    let proj_dir = tempfile::tempdir().unwrap();
    let app = Studio::open(data.path(), proj_dir.path(), true, None).unwrap();
    let project = app.lock().unwrap().project();

    let pending_room = || {
        json!({
            "id": "r",
            "name": "아르고스",
            "coordinator": "codex",
            "workspace": project,
            "parallelWorktrees": true,
            "nativeClassicParallel": true,
            "nativeClassicAccess": {
                "workspace": project,
                "roomId": "r",
                "allowTestShell": true,
                "fullAccess": false
            },
            "enabledAgents": ["codex", "claude"],
            "messages": [],
            "history": [],
            "tasks": [
                {"id":"t1","stepId":"t1","workflowId":"batch-wt","title":"1단계","agent":"codex","status":"done","phase":"implement","messages":[]},
                {"id":"t2","stepId":"t2","workflowId":"batch-wt","title":"2단계","agent":"claude","status":"blocked","blockedReason":"tool","blockedNeed":"testShell","phase":"implement","dependsOn":["t1"],"messages":[]},
                {"id":"t3","stepId":"t3","workflowId":"batch-wt","title":"3단계","agent":"claude","status":"queued","phase":"verify","dependsOn":["t2"],"messages":[]}
            ],
            "nativeRun": {
                "id": "run-old",
                "batch": "batch-wt",
                "classic": true,
                "mode": "work",
                "status": "failed",
                "error": "TASK_BLOCKED",
                "write": true,
                "requiresEdit": true,
                "isolated": true,
                "parallelWorktrees": true,
                "worktree": {"id":"batch-wt","path":data.path().join("worktrees").join("batch-wt")},
                "pool": ["codex", "claude"],
                "coordinator": "codex",
                "nativeAccess": null,
                "profiles": {"codex":"default","claude":"default"},
                "steps": [
                    {"stepId":"t1","taskId":"t1","agent":"codex","role":"work","write":true,"status":"done","instruction":"1단계 구현"},
                    {"stepId":"t2","taskId":"t2","agent":"claude","role":"work","write":true,"status":"failed","blockedReason":"tool","blockedNeed":"testShell","instruction":"2단계 구현"},
                    {"stepId":"t3","taskId":"t3","agent":"claude","role":"review","write":false,"status":"waiting","instruction":"3단계 검토"}
                ]
            }
        })
    };

    // 1. Auto chat arms pending worktree: offers answer/ask/resume; read-only answer restores pending worktree cleanly.
    {
        let mut s = app.lock().unwrap();
        let mut r = pending_room();
        let body = json!({"text": "지금 어디까지 진행됐어?", "mode": "auto"});
        let mut n = prepare(&r, &body, true, &project).unwrap();
        automatic_turn::arm(&r, &mut n, &body, true, &project).unwrap();
        assert_eq!(automatic_turn::offered(&n), BESIDE_PENDING_COPY);
        assert!(n["pendingWorktree"]["remainingSteps"] == 2);
        assert_eq!(n["resumable"].as_array().unwrap().len(), 2);
        assert_eq!(n["resumable"][0]["id"], "t2");
        assert_eq!(n["resumable"][0]["canEdit"], true);
        assert_eq!(n["resumable"][1]["id"], "t3");
        assert_eq!(n["resumable"][1]["canEdit"], false);
        let mut prompt = String::new();
        automatic_turn::prompt(&n, &mut prompt);
        assert!(prompt.contains("미완료 격리 작업 사본 보존 중"));

        n["id"] = json!("run-qa");
        n["startedAt"] = json!("2026-12-15T00:00:00Z");
        n["status"] = json!("running");
        n["profiles"] = json!({"codex":"default","claude":"default"});
        r["nativeRun"] = n;
        s.data["rooms"] = json!([r]);
        let answer_json =
            json!({"action":"answer","write":false,"message":"1단계까지 완료됐습니다."})
                .to_string();
        automatic_turn::commit_decision(&mut s, "r", 0, &answer_json, None).unwrap();
        let mut saved_room = s.data["rooms"][0].clone();
        restore_pending_worktree(&mut saved_room).unwrap();
        assert_eq!(saved_room["nativeRun"]["id"], "run-old");
        assert_eq!(saved_room["nativeRun"]["batch"], "batch-wt");
        assert!(saved_room["nativeRun"]["pendingWorktreeRun"].is_null());
        assert_eq!(
            saved_room["history"].as_array().unwrap().last().unwrap()["id"],
            "run-qa"
        );
    }

    // 2. Auto chat "resume" with write=false is rejected; write=true resumes same batch/worktree and renews allowTestShell.
    {
        let mut s = app.lock().unwrap();
        let mut r = pending_room();
        let body = json!({"text": "테스트까지 돌려서 t2 이어서 진행해", "mode": "auto"});
        let mut n = prepare(&r, &body, true, &project).unwrap();
        automatic_turn::arm(&r, &mut n, &body, true, &project).unwrap();
        n["id"] = json!("run-resume");
        n["startedAt"] = json!("2026-12-15T00:01:00Z");
        n["status"] = json!("running");
        n["profiles"] = json!({"codex":"default","claude":"default"});
        r["nativeRun"] = n;
        s.data["rooms"] = json!([r]);
        let rev =
            projects::admission(&s.data, "r", &project, true).unwrap()["brief"]["revision"].clone();
        s.data["rooms"][0]["nativeRun"]["projectRevision"] = rev;

        let readonly_resume =
            json!({"action":"resume","write":false,"taskId":"t2","message":"재개"}).to_string();
        automatic_turn::commit_decision(&mut s, "r", 0, &readonly_resume, None).unwrap();
        assert_eq!(s.data["rooms"][0]["nativeRun"]["decisionRetry"], INVALID);
        assert_eq!(s.data["rooms"][0]["nativeRun"]["deciding"], true);

        let resume_json = json!({"action":"resume","write":true,"taskId":"t2","message":"2단계부터 다시 실행합니다."}).to_string();
        automatic_turn::commit_decision(&mut s, "r", 0, &resume_json, None).unwrap();
        let resumed = &s.data["rooms"][0]["nativeRun"];
        assert_eq!(resumed["id"], "run-resume");
        assert_eq!(resumed["batch"], "batch-wt");
        assert_eq!(resumed["isolated"], true);
        assert_eq!(resumed["retry"], true);
        assert_eq!(resumed["deciding"], false);
        assert_eq!(resumed["nativeAccess"]["allowTestShell"], true);
        assert_eq!(resumed["nativeAccess"]["fullAccess"], false);
        assert_eq!(resumed["retryScope"]["key"], "allowTestShell");
        assert_eq!(resumed["retryScope"]["taskId"], "t2");
        assert_eq!(resumed["steps"][0]["status"], "done");
        assert_eq!(resumed["steps"][1]["status"], "waiting");
        assert!(resumed["steps"][1]["blockedReason"].is_null());
        assert!(
            resumed["steps"][1]["instruction"]
                .as_str()
                .unwrap()
                .contains("테스트까지 돌려서 t2 이어서 진행해")
        );
        assert_eq!(resumed["steps"][2]["status"], "waiting");
        assert!(
            s.data["rooms"][0]["history"]
                .as_array()
                .unwrap()
                .iter()
                .any(|h| h["id"] == "run-old")
        );
    }

    // 3. Direct /continue on a pending isolated worktree task appends follow-up and prepares task retry without WORKTREE_PENDING.
    {
        let mut r = pending_room();
        let body = json!({"taskId":"t2","text":"단위 테스트까지 통과시켜서 완료해"});
        let tid = prepare_pending_continue(&mut r, &body).unwrap();
        assert_eq!(tid, Some(json!("t2")));
        assert!(
            r["nativeRun"]["steps"][1]["instruction"]
                .as_str()
                .unwrap()
                .contains("단위 테스트까지 통과시켜서 완료해")
        );
        assert_eq!(
            r["tasks"][1]["messages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["text"],
            "단위 테스트까지 통과시켜서 완료해"
        );
    }
}

#[test]
fn agent_roles_persist_across_subsets_quota_limits_and_recovery() {
    let data = tempfile::tempdir().unwrap();
    let proj = tempfile::tempdir().unwrap();
    let app = Studio::open(data.path(), proj.path(), true, None).unwrap();
    let project = app.lock().unwrap().project();

    let mut r = json!({
        "id": "r-roles",
        "name": "역할 테스트",
        "coordinator": "codex",
        "workspace": project,
        "enabledAgents": ["codex", "claude"],
        "agentRoles": {
            "codex": "백엔드 구현",
            "claude": "아키텍처 · 독립 검토",
            "anti": "UI 확인"
        },
        "messages": [],
        "history": [],
        "tasks": []
    });

    // 1. Subset room (2 enabled agents): auto arm filters agentRoles prompt to enabled pool,
    // notes active participant scope, and injects role into worker turns while preserving anti role.
    let body = json!({"text": "구조를 확인해줘", "mode": "auto"});
    let mut n = prepare(&r, &body, false, &project).unwrap();
    automatic_turn::arm(&r, &mut n, &body, false, &project).unwrap();
    let mut decide_prompt = String::new();
    automatic_turn::prompt(&n, &mut decide_prompt);
    assert!(
        decide_prompt.contains("세션 역할 분담: 코덱: 백엔드 구현, 클로: 아키텍처 · 독립 검토")
    );
    assert!(!decide_prompt.contains("UI 확인"));
    assert!(decide_prompt.contains("현재 이 요청의 가용 참여자는 코덱·클로입니다"));

    let mut worker_prompt = String::new();
    prompt(
        &n,
        &json!({"agent":"codex","role":"work","stepId":"t1"}),
        &mut worker_prompt,
    );
    assert!(worker_prompt.contains("이 세션에서 당신에게 부여된 역할: 백엔드 구현"));
    assert!(worker_prompt.contains("클로: 아키텍처 · 독립 검토"));
    assert!(!worker_prompt.contains("UI 확인"));

    // 2. When claude hits usage limit while codex remains healthy, prompt asks healthy agent to cover
    // claude's role and review skips the limited agent when another healthy agent exists.
    n["allowances"] = json!({"codex": 1.0, "claude": 0.0});
    let mut limited_prompt = String::new();
    automatic_turn::prompt(&n, &mut limited_prompt);
    assert!(
        limited_prompt.contains("클로(역할: 아키텍처 · 독립 검토)은(는) 계정 사용 한도에 도달")
    );
    assert!(limited_prompt.contains("임시 대행"));

    assert_eq!(
        select_reviewer(&["codex".into(), "claude".into()], &["codex"], &["claude"]),
        Some("codex".into())
    );
    assert_eq!(
        select_reviewer(
            &["codex".into(), "claude".into(), "anti".into()],
            &["codex"],
            &["claude"]
        ),
        Some("anti".into())
    );

    // 3. When quota recovers (limitRecovery.recoveredAgents), coordinator prompt restores the role.
    r["limitRecovery"] = json!({"recoveredAgents": ["claude"]});
    let mut n_rec = prepare(&r, &body, false, &project).unwrap();
    n_rec["allowances"] = json!({"codex": 1.0, "claude": 1.0});
    automatic_turn::arm(&r, &mut n_rec, &body, false, &project).unwrap();
    let mut recovered_prompt = String::new();
    automatic_turn::prompt(&n_rec, &mut recovered_prompt);
    assert!(recovered_prompt.contains("참여자 복귀"));
    assert!(recovered_prompt.contains("클로(역할: 아키텍처 · 독립 검토)"));
}

#[test]
fn parallel_wave_and_cross_review_prompts_and_selection_avoid_self_review() {
    let mut r = room();
    r["enabledAgents"] = json!(["codex", "claude", "anti"]);
    r["parallelWorktrees"] = json!(true);
    let body = json!({"text": "모듈별로 병렬 개선하고 검토해줘", "mode": "auto"});
    let mut n = prepare(&r, &body, false, Path::new("/project")).unwrap();
    automatic_turn::arm(&r, &mut n, &body, false, Path::new("/project")).unwrap();

    let mut decide_prompt = String::new();
    automatic_turn::prompt(&n, &mut decide_prompt);
    assert!(decide_prompt.contains("병렬 실행(Wave)"));
    assert!(decide_prompt.contains("교차 검증(Verify)"));

    let mut plan_prompt = String::new();
    prompt(
        &n,
        &json!({"agent":"codex","role":"plan","stepId":"plan"}),
        &mut plan_prompt,
    );
    assert!(plan_prompt.contains("서로 다른 모듈·파일을 다루는 독립적인 단계"));
    assert!(plan_prompt.contains("verify(검토) 단계는 가능한 한 구현자가 아닌 동료"));

    // 1. Strict non-writer wins even when other healthy agents have multiple write steps.
    assert_eq!(
        select_reviewer(
            &["codex".into(), "claude".into(), "anti".into()],
            &["codex", "claude"],
            &[],
        ),
        Some("anti".into())
    );
    // 2. When all healthy candidates wrote, pick the one with fewest write steps (avoiding last writer on ties).
    assert_eq!(
        select_reviewer(
            &["codex".into(), "claude".into(), "anti".into()],
            &["codex", "claude", "codex", "anti"],
            &[],
        ),
        Some("claude".into())
    );

    // 3. ensure_independent_reviewer reassigns a trailing self-reviewing verify step to a non-writer.
    let mut steps = vec![
        json!({"stepId":"t1","agent":"codex","role":"work","write":true}),
        json!({"stepId":"t2","agent":"claude","role":"work","write":true}),
        json!({"stepId":"t3","agent":"claude","role":"review","write":false}),
    ];
    ensure_independent_reviewer(
        &mut steps,
        &["codex".into(), "claude".into(), "anti".into()],
        &[],
    );
    assert_eq!(steps[2]["agent"], "anti");

    // 4. review prompt lists implementers and warns if reviewer also authored edits.
    let mut review_run = json!({
        "classic": true,
        "requiresEdit": true,
        "pool": ["codex", "claude"],
        "steps": [
            {"stepId":"t1","agent":"codex","role":"work","write":true,"title":"백엔드"},
            {"stepId":"t2","agent":"claude","role":"work","write":true,"title":"프론트"},
            {"stepId":"t3","agent":"claude","role":"review","write":false,"title":"최종 검토"}
        ]
    });
    let mut rev_prompt = String::new();
    prompt(&review_run, &review_run["steps"][2], &mut rev_prompt);
    assert!(rev_prompt.contains("구현 단계 담당자: t1(코덱: 백엔드), t2(클로: 프론트)"));
    assert!(rev_prompt.contains("당신이 직접 작성한 단계가 포함되어 있습니다"));
    review_run["steps"][2]["agent"] = json!("anti");
    let mut independent_rev = String::new();
    prompt(&review_run, &review_run["steps"][2], &mut independent_rev);
    assert!(independent_rev.contains("구현 단계 담당자:"));
    assert!(!independent_rev.contains("당신이 직접 작성한 단계가 포함되어 있습니다"));
}

#[tokio::test]
async fn pending_worktree_review_blocked_allows_verify_resume_and_followup_work_in_same_worktree() {
    let data = tempfile::tempdir().unwrap();
    let project_dir = tempfile::tempdir().unwrap();
    let app = Studio::open(data.path(), project_dir.path(), true, None).unwrap();
    let project = app.lock().unwrap().project();
    let wt = data.path().join("worktrees").join("batch-wt");
    std::fs::create_dir_all(&wt).unwrap();
    let base_access =
        json!({"workspace":project,"fullAccess":false,"allowTestShell":false,"isolated":true});
    let room_fixture = || {
        let native_run = json!({
            "id": "run-old",
            "batch": "batch-wt",
            "workflowId": "batch-wt",
            "classic": true,
            "automatic": true,
            "mode": "work",
            "text": "원래 요청",
            "pool": ["codex", "claude"],
            "coordinator": "codex",
            "write": true,
            "requiresEdit": true,
            "isolated": true,
            "parallelWorktrees": true,
            "autoReview": true,
            "status": "failed",
            "error": "REVIEW_BLOCKED",
            "worktree": {"id":"batch-wt","path":wt,"base":"main"},
            "nativeAccess": base_access,
            "profiles": {"codex":"default","claude":"default"},
            "steps": [
                {"stepId":"t1","taskId":"t1","agent":"codex","role":"work","write":true,"status":"done","dependsOn":[],"instruction":"1단계 구현"},
                {"stepId":"t2","taskId":"t2","agent":"claude","role":"review","write":false,"status":"failed","dependsOn":["t1"],"instruction":"최종 검토"}
            ]
        });
        json!({
            "id": "r",
            "name": "방",
            "coordinator": "codex",
            "workspace": project,
            "enabledAgents": ["codex", "claude", "anti"],
            "allowTestShell": true,
            "fullAccess": false,
            "parallelWorktrees": true,
            "nativeClassicParallel": true,
            "autoReview": true,
            "nativeClassicAccess": {"workspace":project,"allowTestShell":true,"fullAccess":false},
            "messages": [],
            "history": [],
            "tasks": [
                {"id":"t1","stepId":"t1","workflowId":"batch-wt","agent":"codex","phase":"implement","status":"done","title":"1단계","messages":[]},
                {"id":"t2","stepId":"t2","workflowId":"batch-wt","agent":"claude","phase":"verify","status":"unverified","dependsOn":["t1"],"title":"최종 검토","messages":[]}
            ],
            "nativeRun": native_run
        })
    };

    // 1. Review-only pending worktree offers both resume(write=false) and followup work(write=true).
    {
        let mut s = app.lock().unwrap();
        let mut r = room_fixture();
        r["nativeRun"]["steps"][1]["reviewStats"] = json!({"failed":1});
        r["nativeRun"]["steps"][1]["pendingCheckIds"] = json!(["t1"]);
        let body = json!({"text": "검증만 다시 돌려줘", "mode": "auto"});
        let mut n = prepare(&r, &body, true, &project).unwrap();
        automatic_turn::arm(&r, &mut n, &body, true, &project).unwrap();
        assert_eq!(n["pendingWorktreeReviewOnly"], true);
        assert_eq!(automatic_turn::offered(&n), BESIDE_PENDING_COPY);
        let mut prompt = String::new();
        automatic_turn::prompt(&n, &mut prompt);
        assert!(prompt.contains("검토 보류된 격리 작업 사본 보존 중"));

        n["id"] = json!("run-verify-resume");
        n["startedAt"] = json!("2026-12-15T00:00:00Z");
        n["status"] = json!("running");
        n["profiles"] = json!({"codex":"default","claude":"default"});
        r["nativeRun"] = n;
        s.data["rooms"] = json!([r]);
        let rev =
            projects::admission(&s.data, "r", &project, true).unwrap()["brief"]["revision"].clone();
        s.data["rooms"][0]["nativeRun"]["projectRevision"] = rev;

        // Resuming verify step with write=true is rejected; write=false succeeds and refreshes nativeAccess.
        let bad_write =
            json!({"action":"resume","write":true,"taskId":"t2","message":"실패"}).to_string();
        automatic_turn::commit_decision(&mut s, "r", 0, &bad_write, None).unwrap();
        assert_eq!(s.data["rooms"][0]["nativeRun"]["decisionRetry"], INVALID);

        let verify_resume =
            json!({"action":"resume","write":false,"taskId":"t2","message":"검증만 재실행"})
                .to_string();
        automatic_turn::commit_decision(&mut s, "r", 0, &verify_resume, None).unwrap();
        let resumed = &s.data["rooms"][0]["nativeRun"];
        assert_eq!(resumed["verifyOnly"], true);
        assert_eq!(resumed["batch"], "batch-wt");
        assert_eq!(resumed["steps"][0]["status"], "done");
        assert_eq!(resumed["steps"][1]["status"], "waiting");
        assert!(resumed["steps"][1]["reviewStats"].is_null());
        assert_eq!(resumed["steps"][1]["pendingCheckIds"], json!(["t1"]));
        assert_eq!(resumed["nativeAccess"]["allowTestShell"], true);
        assert!(resumed["retryScope"].is_null());
    }

    // 2. Followup work appends new implement step inside the same batch/worktree, deduplicating stepId and resetting review.
    // The chat does not promise it while the project may still be in the way.
    for (error, said) in [
        (
            "REVIEW_BLOCKED",
            "이전 구현 결과를 유지하고 검토 지적 수정 및 재검증을 이어서 실행합니다.",
        ),
        (
            "WORKTREE_CONFLICT",
            "프로젝트와 겹치는 부분이 없으면 남은 작업을 이어서 진행합니다.",
        ),
    ] {
        let mut s = app.lock().unwrap();
        let mut r = room_fixture();
        r["nativeRun"]["error"] = json!(error);
        let body = json!({"text": "결함을 수정하고 다시 검증해줘", "mode": "auto"});
        let mut n = prepare(&r, &body, true, &project).unwrap();
        automatic_turn::arm(&r, &mut n, &body, true, &project).unwrap();
        n["id"] = json!("run-followup");
        n["startedAt"] = json!("2026-12-15T00:01:00Z");
        n["status"] = json!("running");
        n["profiles"] = json!({"codex":"default","claude":"default","anti":"default"});
        r["nativeRun"] = n;
        s.data["rooms"] = json!([r]);
        let rev =
            projects::admission(&s.data, "r", &project, true).unwrap()["brief"]["revision"].clone();
        s.data["rooms"][0]["nativeRun"]["projectRevision"] = rev;

        let work_json = json!({
            "action": "work",
            "write": true,
            "message": "지적된 결함을 수정한 뒤 재검증합니다.",
            "tasks": [{
                "agent": "anti",
                "stepId": "t1",
                "title": "결함 수정",
                "instruction": "설정 연결 누락 수정",
                "phase": "implement",
                "scope": "workspace",
                "dependsOn": [],
                "computerUse": false
            }]
        })
        .to_string();
        automatic_turn::commit_decision(&mut s, "r", 0, &work_json, None).unwrap();
        let resumed = &s.data["rooms"][0]["nativeRun"];
        assert_eq!(resumed["id"], "run-followup");
        assert_eq!(resumed["verifyOnly"], false);
        assert_eq!(resumed["batch"], "batch-wt");
        assert_eq!(resumed["isolated"], true);
        assert_eq!(resumed["retry"], true);
        assert_eq!(resumed["steps"].as_array().unwrap().len(), 3);
        assert_eq!(resumed["steps"][0]["stepId"], "t1");
        assert_eq!(resumed["steps"][0]["status"], "done");
        assert_eq!(resumed["steps"][1]["stepId"], "fix-t1");
        assert_eq!(resumed["steps"][1]["agent"], "anti");
        assert_eq!(resumed["steps"][1]["write"], true);
        assert_eq!(resumed["steps"][1]["status"], "waiting");
        assert_eq!(resumed["steps"][2]["stepId"], "t2");
        assert_eq!(resumed["steps"][2]["role"], "review");
        assert_eq!(resumed["steps"][2]["status"], "waiting");
        assert_eq!(resumed["steps"][2]["dependsOn"], json!(["t1", "fix-t1"]));
        assert_eq!(resumed["nativeAccess"]["allowTestShell"], true);
        assert!(resumed["appendWorktreeSteps"].is_null());
        let messages = s.data["rooms"][0]["messages"].as_array().unwrap();
        assert_eq!(messages.last().unwrap()["text"], said);
    }

    // Unrelated work leaves the reviewed copy alone. Its result waits on the
    // list of the room, and nothing of it is part of the new run.
    {
        let mut s = app.lock().unwrap();
        let mut r = room_fixture();
        let body = json!({"text": "다른 화면을 새로 만들어줘", "mode": "auto"});
        let mut n = prepare(&r, &body, true, &project).unwrap();
        automatic_turn::arm(&r, &mut n, &body, true, &project).unwrap();
        n["id"] = json!("run-new");
        n["batch"] = json!("batch-new");
        n["status"] = json!("running");
        n["profiles"] = json!({"codex":"default","claude":"default","anti":"default"});
        r["nativeRun"] = n;
        s.data["rooms"] = json!([r]);
        let rev =
            projects::admission(&s.data, "r", &project, true).unwrap()["brief"]["revision"].clone();
        s.data["rooms"][0]["nativeRun"]["projectRevision"] = rev;
        let work =
            json!({"action":"work","write":true,"taskId":"new","message":"새 화면을 만듭니다.",
            "tasks":[{"agent":"codex","stepId":"n1","title":"새 화면","instruction":"화면 추가",
                "phase":"implement","scope":"workspace","dependsOn":[],"computerUse":false}]})
            .to_string();
        automatic_turn::commit_decision(&mut s, "r", 0, &work, None).unwrap();
        let mut room = s.data["rooms"][0].clone();
        let current = &room["nativeRun"];
        assert_eq!(current["id"], "run-new");
        assert_eq!(current["batch"], "batch-new");
        assert!(current["worktree"].is_null() && current["appendWorktreeSteps"].is_null());
        assert_eq!(room["savedTrees"][0]["runId"], "run-old");
        assert_eq!(room["savedTrees"][0]["request"], "원래 요청");
        assert_eq!(room["history"][0]["id"], "run-old");
        restore_pending_worktree(&mut room).unwrap();
        assert_eq!(room["nativeRun"]["id"], "run-new");
    }

    // A blocked peer must neither stall the new writer nor disappear
    // from the final gate. A completed peer keeps its original result.
    {
        let mut s = app.lock().unwrap();
        let mut r = room_fixture();
        let steps = array(&mut r["nativeRun"]["steps"]).unwrap();
        steps[0]["projectRevision"] = json!(0);
        steps.insert(
            1,
            json!({"stepId":"passed","agent":"claude","role":"review",
            "write":false,"status":"done","dependsOn":["t1"],"reviewAccepted":true,"projectRevision":0}),
        );
        steps.insert(2, json!({"stepId":"peer","taskId":"peer","agent":"anti","role":"review",
            "write":false,"approvalStep":true,"status":"failed","error":"REVIEW_BLOCKED",
            "dependsOn":["t1"],"pendingVerification":[{"check":"t1","command":"npm test"}],
            "reviewCorrection":{"runId":"run-old"},"reviewAccepted":false,
            "reviewStats":{"failed":1},"reviewStop":"blocked","browserProof":{"status":"observed"}}));
        steps[3]["status"] = json!("waiting");
        steps[3]["dependsOn"] = json!(["t1", "passed", "peer"]);
        let original = steps.clone();
        array(&mut r["tasks"])
            .unwrap()
            .push(json!({"id":"peer","stepId":"peer",
            "workflowId":"batch-wt","agent":"anti","phase":"verify","status":"unverified",
            "title":"Peer","messages":[]}));
        let body = json!({"text":"Repair the reviewed issue","mode":"auto"});
        let mut n = prepare(&r, &body, true, &project).unwrap();
        automatic_turn::arm(&r, &mut n, &body, true, &project).unwrap();
        n["id"] = json!("new");
        n["status"] = json!("running");
        n["profiles"] = json!({"codex":"default","claude":"default","anti":"default"});
        r["nativeRun"] = n;
        s.data["rooms"] = json!([r]);
        let rev =
            projects::admission(&s.data, "r", &project, true).unwrap()["brief"]["revision"].clone();
        s.data["rooms"][0]["nativeRun"]["projectRevision"] = rev;
        let proposal = json!({"action":"work","write":true,"tasks":[{
            "stepId":"fix","agent":"codex","phase":"implement","scope":"workspace",
            "title":"Fix","instruction":"Repair the reviewed issue","dependsOn":[]
        }]})
        .to_string();
        s.data["rooms"][0]["enabledAgents"] = json!(["codex", "claude"]);
        assert_eq!(
            automatic_turn::commit_decision(&mut s, "r", 0, &proposal, None),
            Err("INVALID_AGENTS")
        );
        s.data["rooms"][0]["enabledAgents"] = json!(["codex", "claude", "anti"]);
        let prior = &mut s.data["rooms"][0]["nativeRun"]["pendingWorktreeRun"];
        prior["steps"][2]["dependsOn"] = json!(["t2"]);
        assert_eq!(
            automatic_turn::commit_decision(&mut s, "r", 0, &proposal, None),
            Err("INVALID_PLAN")
        );
        assert_eq!(rows(&s.data["rooms"][0]["tasks"]).len(), 3);
        s.data["rooms"][0]["nativeRun"]["pendingWorktreeRun"]["steps"] = json!(original);
        automatic_turn::commit_decision(&mut s, "r", 0, &proposal, None).unwrap();
        let mut resumed = rows(&s.data["rooms"][0]["nativeRun"]["steps"]).to_vec();
        assert_eq!(resumed[..2], original[..2]);
        assert_eq!(resumed[2]["stepId"], "fix");
        assert_eq!(coordinator::ready(&resumed).unwrap().first(), Some(&2));
        let peer = &resumed[3];
        assert_eq!(peer["stepId"], "peer");
        assert_eq!(peer["status"], "waiting");
        assert_eq!(peer["dependsOn"], original[2]["dependsOn"]);
        assert_eq!(
            peer["pendingVerification"],
            original[2]["pendingVerification"]
        );
        for key in [
            "error",
            "reviewCorrection",
            "reviewAccepted",
            "reviewStats",
            "reviewStop",
            "browserProof",
        ] {
            assert!(peer[key].is_null(), "{key}");
        }
        resumed[2]["status"] = json!("done");
        assert_eq!(coordinator::ready(&resumed).unwrap(), vec![3]);
        resumed[3]["status"] = json!("done");
        assert_eq!(coordinator::ready(&resumed).unwrap(), vec![4]);
    }
}

#[test]
fn pending_worktree_host_review_uses_its_step_id_without_creating_a_task() {
    let data = tempfile::tempdir().unwrap();
    let project_dir = tempfile::tempdir().unwrap();
    let app = Studio::open(data.path(), project_dir.path(), true, None).unwrap();
    let mut s = app.lock().unwrap();
    let project = s.project();
    let r = json!({
        "id":"r","name":"r","workspace":project,"coordinator":"codex","enabledAgents":["codex","claude"],
        "messages":[{"runId":"old","text":"Review failed","failure":{"retryable":true}},
                    {"runId":"other","text":"Earlier request","failure":{"retryable":true}}],
        "tasks":[{"id":"task","stepId":"edit","workflowId":"b","agent":"codex","phase":"implement","status":"done","messages":[]}],
        "nativeRun":{"id":"old","batch":"b","classic":true,"automatic":true,"mode":"work","text":"Original",
            "write":true,"requiresEdit":true,"isolated":true,"worktree":{"id":"b","path":data.path().join("b")},
            "pool":["codex","claude"],"coordinator":"codex","status":"failed","error":"REVIEW_BLOCKED",
            "steps":[{"stepId":"edit","role":"work","agent":"codex","write":true,"taskId":"task","status":"done","dependsOn":[]},
                     {"stepId":"final-review","role":"review","agent":"claude","write":false,"status":"failed",
                      "error":"REVIEW_BLOCKED","dependsOn":["edit"],"pendingCheckIds":["edit"]}]}
    });
    let arm = |r: &Value, edits: bool| {
        let body = json!({"text":"Continue with the review","mode":"auto"});
        let mut n = prepare(r, &body, edits, &project).unwrap();
        automatic_turn::arm(r, &mut n, &body, edits, &project).unwrap();
        n
    };
    assert_eq!(
        automatic_turn::offered(&arm(&r, false)),
        vec!["answer", "ask", "consult", "consensus", "plan"]
    );
    for (pointer, value) in [
        ("/nativeRun/steps/1/write", json!(true)),
        ("/nativeRun/steps/1/stepId", json!("edit")),
        ("/nativeRun/steps/0/status", json!("waiting")),
        ("/nativeRun/worktree/id", json!("other")),
        ("/tasks/0/id", json!("final-review")),
        ("/enabledAgents", json!(["codex"])),
    ] {
        let mut invalid = r.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        let n = arm(&invalid, true);
        assert!(
            !rows(&n["resumable"])
                .iter()
                .any(|t| t["hostReview"] == true),
            "{pointer}"
        );
        // An edit is new work then. It never goes into this copy.
        assert_eq!(n["pendingWorktreeReviewOnly"], false, "{pointer}");
    }
    let recheck = json!({"action":"resume","taskId":"final-review","write":false}).to_string();
    let fix = json!({"action":"work","write":true,"tasks":[{
        "stepId":"fix","agent":"codex","phase":"implement","scope":"workspace",
        "title":"Fix","instruction":"Repair the reviewed issue","dependsOn":[]
    }]})
    .to_string();
    for (proposal, verify_only) in [(&recheck, true), (&fix, false)] {
        let mut n = arm(&r, true);
        assert_eq!(automatic_turn::offered(&n), BESIDE_PENDING_COPY);
        assert_eq!(n["resumable"][0]["id"], "final-review");
        assert_eq!(n["resumable"][0]["canEdit"], false);
        n["status"] = json!("running");
        n["id"] = json!("new");
        s.data["rooms"] = json!([r]);
        n["projectRevision"] =
            projects::admission(&s.data, "r", &project, true).unwrap()["brief"]["revision"].clone();
        s.data["rooms"][0]["nativeRun"] = n.clone();
        s.data["rooms"][0]["nativeRun"]["pendingWorktreeRun"]["steps"][1]["write"] = json!(true);
        assert_eq!(
            automatic_turn::commit_decision(&mut s, "r", 0, proposal, None),
            Err("STALE_RUN")
        );
        s.data["rooms"][0]["nativeRun"] = n;
        let illegal = json!({"action":"resume","taskId":"final-review","write":true}).to_string();
        automatic_turn::commit_decision(&mut s, "r", 0, &illegal, None).unwrap();
        assert_eq!(s.data["rooms"][0]["nativeRun"]["decisionRetry"], INVALID);
        automatic_turn::commit_decision(&mut s, "r", 0, proposal, None).unwrap();
        let room = &s.data["rooms"][0];
        let run = &room["nativeRun"];
        assert_eq!(run["verifyOnly"], verify_only);
        assert_eq!(run["worktree"], r["nativeRun"]["worktree"]);
        assert_eq!(run["steps"][0]["status"], "done");
        assert_eq!(rows(&room["tasks"]).len(), if verify_only { 1 } else { 2 });
        let review = rows(&run["steps"]).last().unwrap();
        assert_eq!(review["stepId"], "final-review");
        assert_eq!(review["status"], "waiting");
        assert!(review["taskId"].is_null());
        assert_eq!(review["pendingCheckIds"], json!(["edit"]));
        assert_eq!(room["messages"][0]["failure"]["retryable"], false);
        assert_eq!(room["messages"][1]["failure"]["retryable"], true);
        if verify_only {
            assert_eq!(rows(&run["steps"]).len(), 2);
            assert_eq!(review["instruction"], "Continue with the review");
        } else {
            assert_eq!(run["steps"][1]["stepId"], "fix");
            assert_eq!(review["dependsOn"], json!(["edit", "fix"]));
        }
    }
}

#[test]
fn coordinator_failover_unavailable_cli_and_single_healthy_peer_lifecycle() {
    let data = tempfile::tempdir().unwrap();
    let proj = tempfile::tempdir().unwrap();
    let app = Studio::open(data.path(), proj.path(), true, None).unwrap();
    let project = app.lock().unwrap().project();
    let accounts = crate::accounts::Accounts::default();
    let active_profiles = crate::profiles::account_list().unwrap();
    {
        let mut cache = accounts.snapshots.blocking_lock();
        cache.insert(
            ("codex", true),
            (
                std::time::Instant::now(),
                active_profiles["codex"].clone(),
                json!({
                    "loggedIn": true,
                    "installed": true,
                    "account": {"email": "codex@example.org"},
                    "quota": [{"windowId": "week", "scope": "", "remaining": 0}]
                }),
            ),
        );
        cache.insert(
            ("claude", true),
            (
                std::time::Instant::now(),
                active_profiles["claude"].clone(),
                json!({
                    "loggedIn": true,
                    "installed": true,
                    "account": {"email": "claude@example.org"},
                    "quota": [{"windowId": "week", "scope": "", "remaining": 80}]
                }),
            ),
        );
        cache.insert(
            ("anti", true),
            (
                std::time::Instant::now(),
                active_profiles["anti"].clone(),
                json!({"loggedIn": false, "installed": false}),
            ),
        );
    }

    let mut r = json!({
        "id": "r-lifecycle",
        "name": "생애주기 테스트",
        "coordinator": "codex",
        "workspace": project,
        "enabledAgents": ["codex", "claude", "anti"],
        "agentRoles": {"codex": "백엔드", "claude": "검토", "anti": "UI"},
        "autoResumeOnLimit": false,
        "messages": [],
        "history": [],
        "tasks": []
    });

    // 1. Even with autoResumeOnLimit=false, prepare_runtime filters unavailable anti, binds allowances
    // before arm(), marks codex limited, and fails decide over to healthy claude.
    let body = json!({"text": "버그를 고쳐줘", "mode": "auto"});
    let mut n = prepare(&r, &body, false, &project).unwrap();
    super::super::recovery::prepare_runtime(&mut r, &mut n, &accounts);
    assert_eq!(n["pool"], json!(["codex", "claude"]));
    assert_eq!(n["unavailableAgents"], json!(["anti"]));
    assert!(r["limitedAgents"]["codex"].is_object());

    automatic_turn::arm(&r, &mut n, &body, false, &project).unwrap();
    assert_eq!(n["steps"][0]["agent"], json!("claude"));
    assert_eq!(n["temporaryCoordinator"], json!("claude"));
    let mut decide_prompt = String::new();
    automatic_turn::prompt(&n, &mut decide_prompt);
    assert!(decide_prompt.contains("임시 진행자 대행"));
    // Room's persisted coordinator and anti role remain untouched.
    assert_eq!(r["coordinator"], json!("codex"));
    assert_eq!(r["agentRoles"]["anti"], json!("UI"));

    // Review selection with only claude healthy picks claude rather than limited codex.
    assert_eq!(
        select_reviewer(&["codex".into(), "claude".into()], &["claude"], &["codex"]),
        Some("claude".into())
    );

    // 2. When codex quota recovers > 0, prepare_runtime clears limitedAgents, marks rejoinedAgents,
    // and coordinator automatically returns to codex.
    {
        let mut cache = accounts.snapshots.blocking_lock();
        cache.insert(
            ("codex", true),
            (
                std::time::Instant::now(),
                active_profiles["codex"].clone(),
                json!({
                    "loggedIn": true,
                    "installed": true,
                    "account": {"email": "codex@example.org"},
                    "quota": [{"windowId": "week", "scope": "", "remaining": 50}]
                }),
            ),
        );
    }
    let mut n_rec = prepare(&r, &body, false, &project).unwrap();
    super::super::recovery::prepare_runtime(&mut r, &mut n_rec, &accounts);
    automatic_turn::arm(&r, &mut n_rec, &body, false, &project).unwrap();
    assert!(r["limitedAgents"]["codex"].is_null());
    assert!(r["rejoinedAgents"]["codex"].is_object());
    assert!(n_rec["temporaryCoordinator"].is_null());
    assert_eq!(n_rec["steps"][0]["agent"], json!("codex"));
}

#[test]
fn chat_temporary_roles_and_explicit_participants_scope_cross_review_without_mutating_room_roles() {
    let data = tempfile::tempdir().unwrap();
    let proj = tempfile::tempdir().unwrap();
    let app = Studio::open(data.path(), proj.path(), true, None).unwrap();
    let project = app.lock().unwrap().project();
    let mut s = app.lock().unwrap();

    let make_room = || {
        json!({
            "id": "r-temp",
            "name": "임시 역할 테스트",
            "coordinator": "codex",
            "workspace": project,
            "enabledAgents": ["codex", "claude", "anti"],
            "agentRoles": {"codex": "백엔드", "claude": "아키텍처", "anti": "프론트엔드"},
            "autoReview": true,
            "messages": [],
            "history": [],
            "tasks": []
        })
    };

    // 1. Natural-language consensus with explicit participants=["codex","anti"] and temporaryRoles
    //    excludes claude, keeps room.agentRoles intact, and injects temporary roles into prompts.
    let mut r1 = make_room();
    let body1 =
        json!({"text": "코덱스와 안티에게 임시 역할 부여해서 교차 리뷰 진행해", "mode": "auto"});
    let mut n1 = prepare(&r1, &body1, true, &project).unwrap();
    automatic_turn::arm(&r1, &mut n1, &body1, true, &project).unwrap();
    n1["id"] = json!("run-temp-consensus");
    n1["status"] = json!("running");
    n1["profiles"] = json!({"codex": "p-codex", "claude": "p-claude", "anti": "p-anti"});
    r1["nativeRun"] = n1;
    s.data["rooms"] = json!([r1]);
    let rev = projects::admission(&s.data, "r-temp", &project, true).unwrap()["brief"]["revision"]
        .clone();
    s.data["rooms"][0]["nativeRun"]["projectRevision"] = rev.clone();

    let consensus_decision = json!({
        "action": "consensus",
        "preset": "review",
        "write": false,
        "message": "코덱스와 안티만 임시 역할로 교차 리뷰를 진행합니다.",
        "participants": ["codex", "anti"],
        "temporaryRoles": [
            {"agent": "codex", "role": "보안 코드 감사"},
            {"agent": "anti", "role": "UI 회귀 감사"}
        ]
    })
    .to_string();
    automatic_turn::commit_decision(&mut s, "r-temp", 0, &consensus_decision, None).unwrap();

    let committed1 = s.data["rooms"][0]["nativeRun"].clone();
    assert_eq!(committed1["mode"], json!("consensus"));
    assert_eq!(committed1["pool"], json!(["codex", "anti"]));
    let step_agents: Vec<&str> = rows(&committed1["steps"])
        .iter()
        .filter_map(|st| st["agent"].as_str())
        .collect();
    assert!(!step_agents.contains(&"claude"));
    assert!(step_agents.contains(&"codex") && step_agents.contains(&"anti"));
    // Persisted room roles must stay unchanged.
    assert_eq!(
        s.data["rooms"][0]["agentRoles"],
        json!({"codex": "백엔드", "claude": "아키텍처", "anti": "프론트엔드"})
    );
    let codex_step = rows(&committed1["steps"])
        .iter()
        .find(|st| st["agent"] == "codex" && st["role"] != "decide")
        .unwrap();
    let mut codex_prompt = String::new();
    prompt(&committed1, codex_step, &mut codex_prompt);
    assert!(codex_prompt.contains("보안 코드 감사 (임시)"));
    assert!(!codex_prompt.contains("아키텍처"));

    // 2. Explicit participants=["codex","anti"] in work mode restricts auto cross-review to anti (not claude).
    let mut r2 = make_room();
    let body2 = json!({"text": "코덱스가 고치고 안티가 교차 리뷰해줘", "mode": "auto"});
    let mut n2 = prepare(&r2, &body2, true, &project).unwrap();
    automatic_turn::arm(&r2, &mut n2, &body2, true, &project).unwrap();
    n2["id"] = json!("run-temp-work");
    n2["status"] = json!("running");
    n2["projectRevision"] = rev.clone();
    n2["profiles"] = json!({"codex": "p-codex", "claude": "p-claude", "anti": "p-anti"});
    r2["nativeRun"] = n2;
    s.data["rooms"] = json!([r2]);

    let work_decision = json!({
        "action": "work",
        "write": true,
        "message": "코덱스 수정 후 안티가 교차 검토합니다.",
        "participants": ["codex", "anti"],
        "temporaryRoles": [
            {"agent": "codex", "role": "핫픽스 수정"},
            {"agent": "anti", "role": "변경분 교차 검토"}
        ],
        "tasks": [{
            "agent": "codex",
            "stepId": "fix",
            "title": "버그 수정",
            "instruction": "모듈 수정",
            "phase": "implement",
            "scope": "workspace",
            "dependsOn": [],
            "computerUse": false
        }]
    })
    .to_string();
    automatic_turn::commit_decision(&mut s, "r-temp", 0, &work_decision, None).unwrap();
    let committed2 = s.data["rooms"][0]["nativeRun"].clone();
    assert_eq!(committed2["pool"], json!(["codex", "anti"]));
    let last_step = rows(&committed2["steps"]).last().unwrap();
    assert_eq!(last_step["role"], json!("review"));
    assert_eq!(last_step["agent"], json!("anti"));

    // 3. Reject single-agent consensus or temporaryRoles for an excluded participant.
    for bad in [
        json!({
            "action": "consensus",
            "preset": "review",
            "write": false,
            "message": "단독 교차 리뷰",
            "participants": ["codex"],
            "temporaryRoles": []
        }),
        json!({
            "action": "consensus",
            "preset": "review",
            "write": false,
            "message": "제외 참여자 역할",
            "participants": ["codex", "anti"],
            "temporaryRoles": [
                {"agent": "codex", "role": "구현"},
                {"agent": "anti", "role": "검증"},
                {"agent": "claude", "role": "몰래 끼기"}
            ]
        }),
    ] {
        let mut r_bad = make_room();
        let mut n_bad = prepare(&r_bad, &body1, true, &project).unwrap();
        automatic_turn::arm(&r_bad, &mut n_bad, &body1, true, &project).unwrap();
        n_bad["id"] = json!("run-bad");
        n_bad["status"] = json!("running");
        n_bad["projectRevision"] = rev.clone();
        r_bad["nativeRun"] = n_bad;
        s.data["rooms"] = json!([r_bad]);
        automatic_turn::commit_decision(&mut s, "r-temp", 0, &bad.to_string(), None).unwrap();
        let retried = &s.data["rooms"][0]["nativeRun"];
        assert_eq!(retried["decisionRetry"], json!("INVALID_INPUT"));
        assert_eq!(retried["deciding"], true);
        assert!(retried["temporaryRoles"].is_null());
        assert_ne!(retried["mode"], json!("consensus"));
        automatic_turn::commit_decision(&mut s, "r-temp", 0, &bad.to_string(), None).unwrap();
        let answering = &s.data["rooms"][0]["nativeRun"];
        assert_eq!(answering["mode"], json!("discuss"));
        assert!(answering["temporaryRoles"].is_null());
        assert_eq!(rows(&answering["steps"]).len(), 1);
    }
}
