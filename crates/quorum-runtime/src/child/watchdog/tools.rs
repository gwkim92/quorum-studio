//! What a turn has started and not ended yet. A long test prints nothing for
//! minutes, and that is not the silence of a provider.
use serde_json::Value;
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    time::Duration,
};

/// The longest call of the host's own tools takes 25 minutes.
pub(super) const IN_FRONT: Duration = Duration::from_secs(30 * 60);
/// A model can wait for a command that it left running without printing a
/// row. Each such wait ends within five minutes.
pub(super) const BEHIND: Duration = Duration::from_secs(5 * 60);

/// Calls by a hash of their identifier, so that nothing of the payload stays.
/// The value tells whether the model has spoken since the call began.
#[derive(Default)]
pub(super) struct Tools(HashMap<u64, bool>);

impl Tools {
    /// How much longer than usual the turn may be silent.
    pub(super) fn patience(&self) -> Duration {
        if self.0.is_empty() {
            Duration::ZERO
        } else if self.0.values().all(|behind| *behind) {
            BEHIND
        } else {
            IN_FRONT
        }
    }

    pub(super) fn note(&mut self, agent: &str, row: &Value) {
        match agent {
            "codex" => self.codex(row),
            "claude" => self.claude(row),
            _ => self.acp(&row["params"]["update"]),
        }
    }

    fn codex(&mut self, row: &Value) {
        let item = &row["params"]["item"];
        match (row["method"].as_str(), item["type"].as_str()) {
            (Some("item/completed"), _) => self.end(&item["id"]),
            (Some("item/started"), Some("agentMessage" | "reasoning")) => self.model_speaks(),
            (Some("item/started"), kind)
                if item["status"] == "inProgress" || kind == Some("sleep") =>
            {
                self.start(&item["id"])
            }
            _ => {}
        }
    }

    // The rows that close a message still follow the call. Only the next
    // message shows that the model goes on.
    fn claude(&mut self, row: &Value) {
        let parent = &row["parent_tool_use_id"];
        if parent.is_null() && row["event"]["type"] == "message_start" {
            self.model_speaks();
        }
        // An agent that this call started speaks for itself.
        if let Some(behind) = key(parent).and_then(|key| self.0.get_mut(&key)) {
            *behind = true;
        }
        for block in row["message"]["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("tool_use") => self.start(&block["id"]),
                Some("tool_result") => self.end(&block["tool_use_id"]),
                _ => {}
            }
        }
    }

    fn acp(&mut self, update: &Value) {
        let id = &update["toolCallId"];
        match (update["sessionUpdate"].as_str(), update["status"].as_str()) {
            (
                Some("tool_call" | "tool_call_update"),
                Some("completed" | "failed" | "cancelled"),
            ) => self.end(id),
            (Some("tool_call"), _) => self.start(id),
            (Some("agent_message_chunk" | "agent_thought_chunk"), _) => self.model_speaks(),
            _ => {}
        }
    }

    fn start(&mut self, id: &Value) {
        if let Some(key) = key(id) {
            self.0.insert(key, false);
        }
    }

    fn end(&mut self, id: &Value) {
        if let Some(key) = key(id) {
            self.0.remove(&key);
        }
    }

    fn model_speaks(&mut self) {
        for behind in self.0.values_mut() {
            *behind = true;
        }
    }
}

fn key(id: &Value) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    id.as_str()?.hash(&mut hasher);
    Some(hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn after(agent: &str, rows: &[Value]) -> Duration {
        let mut tools = Tools::default();
        for row in rows {
            tools.note(agent, row);
        }
        tools.patience()
    }

    fn item(method: &str, kind: &str, id: &str) -> Value {
        let status = match (kind, method) {
            ("agentMessage" | "reasoning" | "webSearch" | "sleep", _) => Value::Null,
            (_, "item/started") => json!("inProgress"),
            _ => json!("completed"),
        };
        json!({"method":method,"params":{"item":{"type":kind,"id":id,"status":status}}})
    }

    #[test]
    fn a_codex_command_counts_until_it_ends_and_less_once_the_model_goes_on() {
        let start = item("item/started", "commandExecution", "c1");
        let end = item("item/completed", "commandExecution", "c1");
        let speaks = item("item/started", "agentMessage", "m");
        assert_eq!(after("codex", std::slice::from_ref(&start)), IN_FRONT);
        assert_eq!(
            after("codex", &[start.clone(), end.clone()]),
            Duration::ZERO
        );
        assert_eq!(after("codex", &[start.clone(), speaks.clone()]), BEHIND);
        let second = item("item/started", "mcpToolCall", "c2");
        assert_eq!(
            after("codex", &[start.clone(), speaks.clone(), second.clone()]),
            IN_FRONT
        );
        assert_eq!(after("codex", &[start, second, end]), IN_FRONT);
        assert_eq!(after("codex", &[speaks]), Duration::ZERO);
        assert_eq!(
            after("codex", &[item("item/started", "sleep", "s")]),
            IN_FRONT
        );
        // The provider itself searches the web.
        let search = item("item/started", "webSearch", "w");
        assert_eq!(after("codex", &[search]), Duration::ZERO);
    }

    fn claude(kind: &str, block: Value, parent: Value) -> Value {
        json!({"type":kind,"parent_tool_use_id":parent,"message":{"content":[block]}})
    }

    #[test]
    fn the_rows_that_close_a_claude_message_do_not_end_its_calls() {
        let call = |id: &str| claude("assistant", json!({"type":"tool_use","id":id}), Value::Null);
        let result = |id: &str| {
            claude(
                "user",
                json!({"type":"tool_result","tool_use_id":id}),
                Value::Null,
            )
        };
        let event = |kind: &str| json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":kind}});
        let mut rows = vec![
            event("message_start"),
            call("a"),
            event("content_block_stop"),
            call("b"),
            event("content_block_stop"),
            event("message_delta"),
            event("message_stop"),
        ];
        assert_eq!(after("claude", &rows), IN_FRONT);
        rows.push(result("a"));
        assert_eq!(after("claude", &rows), IN_FRONT);
        rows.push(event("message_start"));
        assert_eq!(after("claude", &rows), BEHIND);
        rows.push(result("b"));
        assert_eq!(after("claude", &rows), Duration::ZERO);
    }

    #[test]
    fn a_sub_agent_is_awaited_like_the_model_and_its_command_like_a_command() {
        let task = claude(
            "assistant",
            json!({"type":"tool_use","id":"task"}),
            Value::Null,
        );
        let says = claude("assistant", json!({"type":"text"}), json!("task"));
        let runs = claude(
            "assistant",
            json!({"type":"tool_use","id":"test"}),
            json!("task"),
        );
        assert_eq!(after("claude", &[task.clone(), says.clone()]), BEHIND);
        assert_eq!(after("claude", &[task, says, runs]), IN_FRONT);
    }

    #[test]
    fn an_antigravity_call_ends_with_its_last_update() {
        let update = |kind: &str, status: Value| json!({"params":{"update":{"sessionUpdate":kind,"toolCallId":"t","status":status}}});
        let call = update("tool_call", json!("pending"));
        let working = update("tool_call_update", json!("in_progress"));
        assert_eq!(after("anti", &[call.clone(), working.clone()]), IN_FRONT);
        for status in ["completed", "failed"] {
            let end = update("tool_call_update", json!(status));
            let late = update("tool_call_update", Value::Null);
            assert_eq!(
                after("anti", &[call.clone(), end, late]),
                Duration::ZERO,
                "{status}"
            );
        }
        let speaks = json!({"params":{"update":{"sessionUpdate":"agent_message_chunk"}}});
        assert_eq!(after("anti", &[call, speaks, working]), BEHIND);
    }
}
