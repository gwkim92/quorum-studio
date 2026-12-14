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
    ] {
        let mut r = room();
        turn(&mut r, "마저 부탁합니다");
        decision(&mut r, 0, &bad.to_string(), None).unwrap();
        assert!(r["nativeRun"]["decisionRetry"].is_string());
        assert_eq!(
            decision(&mut r, 0, &bad.to_string(), None),
            Err("INVALID_RESPONSE")
        );
        assert_eq!(r["nativeRun"]["write"], false);
        assert_eq!(rows(&r["tasks"]).len(), 1);
        assert_eq!(rows(&r["messages"]).len(), 1);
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
    steer_decision(&mut r, 2, r#"{"message":"report","write":false}"#, None).unwrap();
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
    let item = json!({"agent":"codex","stepId":"change","phase":"implement","title":"수정","instruction":"문서 변경","dependsOn":[],"computerUse":false});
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
            r["plan"] = json!({"id":"p","workspace":"/project","request":"문서 수정","status":"pending","tasks":[{"agent":"codex","id":"a","stepId":"edit","title":"문서 수정","instruction":"문서 수정","write":true,"dependsOn":[]}]});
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
    r["plan"] = json!({"id":"pending","workspace":"/project","transfer":{},"status":"pending"});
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
    for (status, reason, kind, stopped) in [
        ("stopped", "STOPPED", "stopped", true),
        ("stopped", "INTERRUPTED", "stopped", true),
        ("stopped", "SAVE_FAILED", "unknown", false),
        ("failed", "TIMEOUT", "timeout", false),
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
        assert_eq!(row["failure"], json!({"kind":kind,"retryable":true}));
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
        assert!(quality_repair(&mut n, 1 + i).unwrap());
        assert_eq!(
            n["steps"][1 + i]["agent"],
            if i == 0 { "codex" } else { "claude" }
        );
        n["steps"][1 + i]["status"] = json!("done");
    }
    assert!(!quality_repair(&mut n, 3).unwrap());
    n["steps"][3]["status"] = json!("done");
    n["steeringQueue"] = json!(["문서를 수정해줘"]);
    assert!(follow_steering(&mut n).unwrap());
    assert_eq!(n["steps"][4]["write"], false);
    assert_eq!(n["steps"][4]["role"], "steer");
    n["steps"][4]["status"] = json!("running");
    let mut r = json!({"nativeRun":n,"messages":[]});
    steer_decision(&mut r, 4, r#"{"write":true,"message":"문서 변경"}"#, None).unwrap();
    let n = &mut r["nativeRun"];
    assert_eq!(n["steps"][4]["write"], true);
    assert_eq!(n["steps"][5]["role"], "review");
    n["steps"][4]["status"] = json!("done");
    n["steps"][5]["status"] = json!("done");
    n["steeringQueue"] = json!(["고치지 말고 검토만 해줘"]);
    assert!(follow_steering(n).unwrap());
    assert_eq!(n["steps"][6]["write"], false);
    n["steps"][6]["status"] = json!("running");
    steer_decision(&mut r, 6, r#"{"write":false,"message":"검토 결과"}"#, None).unwrap();
    assert_eq!(r["messages"][1]["text"], "검토 결과");
    let n = &mut r["nativeRun"];
    assert_eq!(n["steps"][6]["status"], "done");
    assert!(!follow_steering(n).unwrap());
    assert_eq!(n["steerClosed"], true);
    assert_eq!(
        verification_verdict("버튼 2개가 잘립니다.\nSHIP_VERDICT FIX", true),
        Some(false)
    );
    assert_eq!(
        verification_verdict("테스트 실패\nVERIFY_VERDICT PASS", true),
        None
    );
    assert_eq!(
        verification_verdict("신규 검사 42건 통과\nREVIEW_VERDICT PASS", true),
        Some(true)
    );
}

#[test]
fn explicit_scope_notes_do_not_hide_failed_or_missing_required_evidence() {
    for report in [
        "수정 후 253건 통과. 미검증 항목 없음\n[검토 범위 밖] 배포 후 기동은 미실행",
        "Checked 16 cases, 0 unverified\n- [out of scope] Production restart not run",
    ] {
        assert_eq!(
            verification_verdict(&format!("{report}\nVERIFY_VERDICT PASS"), true),
            Some(true)
        );
        assert_eq!(verification_verdict(report, true), None);
        assert_eq!(
            verification_verdict(&format!("{report}\nVERIFY_VERDICT BLOCKED"), true),
            Some(false)
        );
    }
    for report in [
        "검사 42건 통과\n## 미검증\n세션 복원",
        "검사 42건 통과\n필수 검사 미실행\n[검토 범위 밖] 기동",
        "[검토 범위 밖] 배포 확인은 미실행",
        "검사 42건 통과\n[검토 범위 밖] 테스트 실패",
        "16 tests passed\n[out of scope] build failed",
        "16 tests passed, 10 unverified",
        "16 tests passed\n[out of scope] future release\nnot verified",
    ] {
        assert_eq!(
            verification_verdict(&format!("{report}\nVERIFY_VERDICT PASS"), true),
            None
        );
    }
}

#[test]
fn a_review_can_describe_policy_strings_without_reporting_a_failure() {
    let report = "원본 로그 253건 통과. Git을 다시 실행하지 않고 마감합니다.\n\
        별도 범위는 미검증 판정에서만 제외합니다.\n\
        미검증·실패를 숨기는 경우와 \"10 unverified\" 같은 경우가 통과로 처리되지 않음을 확인합니다.\n\
        \"테스트 실패\" 같은 문구를 인용했습니다. `exit 1`은 `exit 10`에도 걸립니다.";
    let check = |text: &str| verification_verdict(&format!("{text}\nVERIFY_VERDICT PASS"), true);
    assert_eq!(check(report), Some(true));
    for conflict in [
        "테스트 실패",
        "필수 검사를 다시 실행하지 않고 종료",
        "미검증 판정입니다",
        "\"10 unverified\" 같은 경우가 발생했습니다",
        "미검증·실패를 숨기는 경우가 있습니다. 통과하지 않습니다.",
        "배포를 다시 실행하지 않고 종료",
        "CI 결과는 `exit 10`입니다",
        "원본 출력에 \"테스트 실패\"가 있습니다",
        "출력에 있는 \"테스트 실패\"가 실제 빌드 결과와 일치합니다.",
        "실제 빌드에서 `exit 1`이 로그와 일치합니다.",
        "결과는 \"테스트 실패\"라는 문구입니다.",
        "CI에서 `exit 1`에도 걸립니다.",
        "실제 결과가 `exit 1`은 `exit 10`과 일치합니다.",
        "테스트가 종료됨. exit 2",
        "[검토 범위 밖] tests failed",
        "테스트를 실행하지 못했습니다",
    ] {
        assert_eq!(check(&format!("{report}\n{conflict}")), None, "{conflict}");
    }
    assert_eq!(verification_verdict(report, true), None);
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
