use quorum_wire::replay;
use serde_json::{json, to_value};

#[test]
fn recorded_claude_turn_counts_cached_input() {
    let data = include_str!("../../../test/fixtures/replay/claude-turn.jsonl");
    let result = replay("claude", data, None).unwrap();
    assert_eq!(
        to_value(result).unwrap(),
        json!({
            "events":6, "model":"claude-sonnet-4-6", "text":"테스트 검증을 마쳤습니다.",
            "finalResult":{"action":"answer","message":"테스트 검증을 마쳤습니다."},
            "context":{"limit":200000, "scope":"input", "used":2000, "maxOutput":64000}
        })
    );
}

#[test]
fn recorded_codex_turn_strips_the_browser_marker() {
    let data = include_str!("../../../test/fixtures/replay/codex-turn.jsonl");
    let result = replay("codex", data, Some("codex-thread-1")).unwrap();
    assert_eq!(result, replay("codex", data, None).unwrap());
    assert_eq!(
        to_value(result).unwrap(),
        json!({
            "events":7, "model":"gpt-6.2-sol", "text":"모든 테스트가 통과했습니다.",
            "context":{"limit":256000, "scope":"last", "used":4200}
        })
    );
}

#[test]
fn recorded_antigravity_turn_joins_only_agent_text() {
    let data = include_str!("../../../test/fixtures/replay/anti-turn.jsonl");
    let result = replay("anti", data, None).unwrap();
    assert_eq!(
        to_value(result).unwrap(),
        json!({
            "events":7, "model":"gemini-2.5-pro", "text":"안티가 수정을 완료했습니다.",
            "context":{"limit":1000000, "scope":"window", "used":15000}
        })
    );
}

#[test]
fn codex_filters_threads_and_replaces_partial_text_on_completion() {
    let data = r#"
        {"method":"item/agentMessage/delta","params":{"threadId":"a","delta":"partial"}}
        {"method":"model/rerouted","params":{"threadId":"b","toModel":"other"}}
        {"method":"item/completed","params":{"threadId":"a","item":{"type":"agentMessage","text":" final ::browser-complete{}\n::browser-complete{} \n"}}}
        {"method":"item/agentMessage/delta","params":{"threadId":"b","delta":"second"}}
        {"method":"turn/completed","params":{"threadId":"b","turn":{"status":"failed"}}}
    "#;
    let result = replay("codex", data, Some("a")).unwrap();
    assert_eq!(
        to_value(result).unwrap(),
        json!({
            "events":5, "model":null, "context":null, "text":"final ::browser-complete{}"
        })
    );
    assert!(replay("codex", data, Some("b")).is_err());
}

#[test]
fn claude_prefers_reported_model_and_primary_stream() {
    let data = r#"
        {"type":"assistant","message":{"model":"provider:custom/v1","usage":{"input_tokens":4}}}
        {"type":"system","subtype":"init","model":"selected"}
        {"type":"assistant","parent_tool_use_id":"child","message":{"model":"other","usage":{"input_tokens":8}}}
        {"type":"stream_event","parent_tool_use_id":"child","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"child"}}}
        {"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"primary"}}}
        {"type":"result","result":"fallback","modelUsage":{"alias":{"canonicalModel":"provider:custom/v1","contextWindow":32000}}}
    "#;
    let result = replay("claude", data, None).unwrap();
    assert_eq!(result.model.as_deref(), Some("provider:custom/v1"));
    assert_eq!(result.text, "primary");
    assert_eq!(result.final_result, Some(json!("fallback")));
    assert_eq!(result.context.unwrap().used, Some(4));
}

#[test]
fn claude_falls_back_to_result_without_streaming() {
    let data = "\u{feff}{\"type\":\"result\",\"result\":\"ok\"}\r\n\r\n";
    let result = replay("claude", data, None).unwrap();
    assert_eq!(result.events, 1);
    assert_eq!(result.text, "ok");
    assert_eq!(result.context, None);
}

#[test]
fn optional_metadata_is_validated_and_unknown_updates_are_ignored() {
    let data = r#"
        {"method":"session/update","params":{"update":{"sessionUpdate":"config_option_update","models":{"currentModelId":"future/v2"}}}}
        {"method":"session/update","params":{"update":{"sessionUpdate":"config_option_update","configOptions":[{"category":"model","currentValue":"invalid id"}]}}}
        {"method":"session/update","params":{"update":{"sessionUpdate":"usage_update","size":16000,"used":-2}}}
        {"method":"session/update","params":{"update":{"sessionUpdate":"usage_update","size":9007199254740992,"used":1}}}
        {"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"image","text":"ignored"}}}}
        {"method":"new/method","params":{}}
    "#;
    let result = replay("anti", data, None).unwrap();
    assert_eq!(
        to_value(result).unwrap(),
        json!({
            "events":6, "model":"future/v2", "text":"",
            "context":{"limit":16000, "scope":"window"}
        })
    );
}

#[test]
fn output_limit_does_not_split_a_surrogate_pair_or_skip_past_it() {
    let prefix = "🦀".repeat(59_999) + "한";
    let delta = |text: &str| {
        json!({
            "method":"item/agentMessage/delta", "params":{"threadId":"thread","delta":text}
        })
        .to_string()
    };
    let data = [delta(&prefix), delta("🦀"), delta("x")].join("\n");
    assert_eq!(replay("codex", &data, None).unwrap().text, prefix);
}

#[test]
fn invalid_recordings_and_failed_turns_do_not_echo_content() {
    for (provider, data) in [
        ("secret", "{}"),
        ("anti", "\r\n"),
        ("anti", r#"{"method":"secret""#),
        ("codex", r#"["secret"]"#),
        ("claude", r#"{"type":"assistant","message":"secret"}"#),
        (
            "claude",
            r#"{"type":"result","is_error":true,"result":"secret"}"#,
        ),
    ] {
        let error = replay(provider, data, None).unwrap_err();
        assert!(!error.contains("secret"));
    }
}
