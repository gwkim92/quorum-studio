//! Publish method names and bounded labels only. Shell arguments, provider
//! payloads, file contents and chain-of-thought never enter the activity log.
//! The project's own check is the one command that is known by its name.
use crate::studio::classic::{integrations::Gate, workflow::Witness};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

pub(super) fn observe(
    gate: &Gate,
    witness: Option<&Witness>,
    agent: &str,
    session: Option<&str>,
    row: &Value,
) {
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
            if let Some(witness) = witness.filter(|_| item["type"] == "commandExecution") {
                watch_command(gate, witness, &row["method"], item);
            }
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

// The witness needs the whole line to tell the project's own check from every
// other command. It forgets the line at once.
fn watch_command(gate: &Gate, witness: &Witness, method: &Value, item: &Value) -> Option<()> {
    let id = item["id"].as_str()?;
    if method == "item/started" {
        let clock = item["startedAtMs"].as_u64().map(Duration::from_millis);
        let start = clock.map_or_else(SystemTime::now, |since| UNIX_EPOCH + since);
        witness.started(id, item["command"].as_str()?, item["cwd"].as_str()?, start);
    } else if method == "item/completed" {
        let output = item["aggregatedOutput"].as_str().unwrap_or_default();
        witness.ended(id, item["exitCode"].as_i64()?, output, gate);
    }
    Some(())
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
    use crate::studio::local::{change_room, fixture};
    use serde_json::json;

    // As the installed Codex 0.14x reports it.
    fn row(method: &str, thread: &str, line: &str, end: Value) -> Value {
        let mut item = json!({"type":"commandExecution","id":line,"command":line,
            "cwd":"","source":"unifiedExecStartup","status":"inProgress","aggregatedOutput":null,
            "exitCode":null,"durationMs":null,"startedAtMs":null});
        for (key, value) in end.as_object().unwrap() {
            item[key] = value.clone();
        }
        json!({"method":method,"params":{"item":item,"threadId":thread,"turnId":"turn"}})
    }

    #[tokio::test]
    async fn the_projects_own_check_is_the_only_command_with_a_name() {
        let (_tmp, app, project, run) = fixture();
        let scripts = json!({"scripts":{"test":"node --test"}}).to_string();
        std::fs::write(project.join("package.json"), scripts).unwrap();
        tokio::time::sleep(Duration::from_millis(550)).await;
        let gate = Gate::open(&app, "one", 0, &project, true).unwrap().unwrap();
        let output = "✔ 합계 (0.5ms)\nℹ tests 1\nℹ suites 0\nℹ pass 1\nℹ fail 0\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\n";
        let test = "/bin/zsh -lc 'npm test'";
        let secret = "/bin/zsh -lc 'deploy --key abc123'";
        for (thread, line, seen) in [
            ("main", test, true),
            // Another agent that Codex started itself.
            ("helper", test, false),
            ("main", secret, false),
        ] {
            let witness = Witness::new(&run, &project, None);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            let start = json!({"cwd":project,"startedAtMs":now.as_millis() as u64});
            let end = json!({"cwd":project,"status":"completed","exitCode":0,
                "aggregatedOutput":output});
            let watch = |row: &Value| observe(&gate, Some(&witness), "codex", Some("main"), row);
            watch(&row("item/started", thread, line, start));
            watch(&row("item/completed", thread, line, end));
            assert_eq!(witness.finish().await.is_some(), seen, "{thread} {line}");
        }
        let mut trace = Value::Null;
        change_room(&app, |room| {
            trace = room["nativeRun"]["steps"][0]["trace"].take();
        });
        assert_eq!(trace.as_array().map(Vec::len), Some(3), "{trace}");
        assert_eq!(trace[0]["label"], "명령 실행");
        assert_eq!(trace[1]["detail"], "npm test · 통과 1 · 실패 0 · 건너뜀 0");
        assert!(!trace.to_string().contains("deploy"), "{trace}");
    }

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
