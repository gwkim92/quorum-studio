use super::*;

#[test]
fn parallel_failures_keep_their_own_reasons_and_completed_results() {
    let mut r = json!({
        "id":"r","messages":[{"author":"anti","runId":"run","stepId":"done","text":"kept"}],
        "tasks":[{"id":"a","messages":[]},{"id":"b","messages":[]},{"id":"later","messages":[]}],
        "nativeRun":{"classic":true,"mode":"team","id":"run","status":"failed","error":"QUOTA_LIMIT",
            "steps":[
                {"agent":"anti","stepId":"done","status":"done","usage":{"tokens":42}},
                {"agent":"codex","taskId":"a","stepId":"first","status":"failed","error":"TIMEOUT"},
                {"agent":"claude","taskId":"b","stepId":"second","status":"failed","error":"QUOTA_LIMIT"},
                {"agent":"anti","taskId":"later","stepId":"review","status":"waiting"}
            ]}
    });
    sync(&mut r).unwrap();
    sync(&mut r).unwrap();
    let messages = rows(&r["messages"]);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0]["text"], "kept");
    assert_eq!(r["nativeRun"]["steps"][0]["usage"]["tokens"], 42);
    assert_eq!(r["nativeRun"]["error"], "QUOTA_LIMIT");
    for (index, step, kind) in [(0, "first", "timeout"), (1, "second", "quota")] {
        let row = &messages[index + 1];
        assert_eq!(row["stepId"], step);
        assert_eq!(row["failure"]["kind"], kind);
        assert_eq!(r["tasks"][index]["messages"], json!([row]));
    }
    assert_eq!(r["tasks"][2]["status"], "blocked");
    assert_eq!(r["tasks"][2]["messages"], json!([]));
}

#[test]
fn partial_output_covers_only_its_step_and_current_assignee() {
    let mut r = json!({
        "id":"r","messages":[],"tasks":[{"id":"task","status":"done","messages":[
            {"author":"anti","runId":"run","stepId":"b","taskId":"task","error":true,"text":"handoff"},
            {"author":"claude","runId":"run","stepId":"a","taskId":"task","error":true,"text":"partial"}
        ]}],
        "nativeRun":{"classic":true,"mode":"discuss","target":"task","id":"run",
            "status":"failed","error":"TIMEOUT","steps":[
                {"agent":"claude","taskId":"task","stepId":"a","status":"failed"},
                {"agent":"claude","taskId":"task","stepId":"b","status":"failed","handoffFrom":"anti"}
            ]}
    });
    sync(&mut r).unwrap();
    sync(&mut r).unwrap();
    assert_eq!(r["messages"], json!([]));
    assert_eq!(r["tasks"][0]["status"], "done");
    let messages = rows(&r["tasks"][0]["messages"]);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[1]["text"], "partial");
    assert_eq!(messages[2]["author"], "claude");
    assert_eq!(messages[2]["stepId"], "b");
    assert_eq!(messages[2]["failure"]["kind"], "timeout");
}

#[test]
fn message_retry_retires_sibling_buttons_only_for_the_same_run() {
    let mut r = json!({"messages":[
        {"runId":"older","failure":{"retryable":true}},
        {"runId":"run","failure":{"kind":"timeout","retryable":true}},
        {"runId":"run","failure":{"kind":"quota","retryable":true}},
        {"runId":"run","taskId":"a","failure":{"retryable":true}}
    ],"tasks":[{"id":"a","messages":[
        {"runId":"older","failure":{"retryable":true}},
        {"runId":"run","taskId":"a","failure":{"retryable":true}}
    ]}]});
    retire_retries(&mut r, &json!("run"), None).unwrap();
    assert_eq!(r["messages"][0]["failure"]["retryable"], true);
    for msg in &rows(&r["messages"])[1..] {
        assert_eq!(msg["failure"]["retryable"], false);
    }
    assert_eq!(r["messages"][2]["failure"]["kind"], "quota");
    assert_eq!(r["tasks"][0]["messages"][0]["failure"]["retryable"], true);
    assert_eq!(r["tasks"][0]["messages"][1]["failure"]["retryable"], false);
}

#[test]
fn successful_handoff_retires_only_its_own_retry_notices() {
    let mut r = json!({"messages":[
        {"runId":"old","failure":{"retryable":true}},
        {"runId":"run","author":"anti","error":true,"text":"partial","failure":{"kind":"quota","retryable":true}}
    ],"tasks":[{"id":"t","messages":[]}],"nativeRun":{"classic":true,"id":"run","status":"done","mode":"team",
        "steps":[{"taskId":"t","status":"done","agent":"claude","handoffFrom":"anti"}]}});
    r["tasks"][0]["messages"] = r["messages"].clone();
    sync(&mut r).unwrap();
    assert_eq!(r["tasks"][0]["status"], "done");
    for messages in [&r["messages"], &r["tasks"][0]["messages"]] {
        assert_eq!(messages[0]["failure"]["retryable"], true);
        assert_eq!(messages[1]["failure"]["retryable"], false);
        assert_eq!(messages[1]["text"], "partial");
    }
}
