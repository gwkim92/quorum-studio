//! Publish method names and bounded labels only. Shell arguments, provider
//! payloads, file contents and chain-of-thought never enter the activity log.
use crate::studio::classic::integrations::Gate;
use serde_json::Value;

fn classify(name: &str) -> (&'static str, &'static str) {
    match name {
        "read" | "Read" | "imageView" => ("reading", "파일 확인"),
        "write" | "fileChange" | "edit" | "delete" | "move" | "Write" | "Edit" | "MultiEdit"
        | "NotebookEdit" => ("editing", "파일 수정"),
        "execute" | "Bash" | "commandExecution" => ("executing", "명령 실행"),
        "webSearch" | "WebSearch" | "WebFetch" | "Grep" | "Glob" | "search" | "fetch" => {
            ("searching", "검색")
        }
        "plan" | "TodoWrite" => ("planning", "계획 정리"),
        "Agent" | "Task" | "delegate" | "collabAgentToolCall" | "subAgentActivity" => {
            ("delegate", "하위 에이전트 작업")
        }
        _ => ("tool", "도구 사용"),
    }
}

pub(super) fn observe(gate: &Gate, agent: &str, session: Option<&str>, row: &Value) {
    let p = &row["params"];
    let tool = |name: &str| {
        let (kind, label) = classify(name);
        gate.trace(kind, label, "");
    };
    match agent {
        "claude" if row["type"] == "assistant" && row["parent_tool_use_id"].is_null() => {
            for block in row["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| b["type"] == "tool_use")
            {
                tool(block["name"].as_str().unwrap_or_default())
            }
        }
        "anti" if row["method"] == "session/update" && p["sessionId"].as_str() == session => {
            let u = &p["update"];
            match u["sessionUpdate"].as_str() {
                Some("tool_call") => tool(u["kind"].as_str().unwrap_or_default()),
                Some("plan") => tool("plan"),
                Some("tool_call_update") if u["status"] == "failed" => {
                    gate.trace("failed", "도구 실행 실패", "")
                }
                _ => {}
            }
        }
        "codex" if p["threadId"].as_str() == session => {
            let item = &p["item"];
            if row["method"] == "item/started" {
                if let Some(
                    name @ ("fileChange"
                    | "imageView"
                    | "commandExecution"
                    | "mcpToolCall"
                    | "webSearch"
                    | "collabAgentToolCall"
                    | "subAgentActivity"
                    | "plan"),
                ) = item["type"].as_str()
                {
                    tool(name)
                }
            } else if row["method"] == "item/completed" && item["status"] == "failed" {
                gate.trace("failed", "도구 실행 실패", "");
            }
        }
        _ => {}
    }
}

pub(super) fn command(raw: &Value) -> Option<&str> {
    let mut result = None;
    for key in ["command", "Command", "commandLine", "CommandLine"] {
        if let Some(value) = raw.get(key) {
            let value = value.as_str()?;
            if value.trim().is_empty() || result.is_some_and(|other| other != value) {
                return None;
            }
            result = Some(value);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn command_must_be_unambiguous_and_complete() {
        assert_eq!(
            command(&json!({"CommandLine":"npm test"})),
            Some("npm test")
        );
        for item in [
            json!({"title":"npm test"}),
            json!({"command":"a","Command":"b"}),
            json!({"command":"a","Command":null}),
        ] {
            assert_eq!(command(&item), None);
        }
    }
}
