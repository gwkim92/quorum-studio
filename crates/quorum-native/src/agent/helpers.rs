//! The threads that a Codex turn starts for sub-agents. Their requests arrive
//! on the connection of the turn.
use super::Link;
use serde_json::Value;

/// The threads that Codex has started for sub-agents, as this row tells, and
/// the thread that they work for.
fn started(row: &Value) -> (&Value, Vec<&Value>) {
    let params = &row["params"];
    if row["method"] == "thread/started" {
        let thread = &params["thread"];
        return (&thread["parentThreadId"], vec![&thread["id"]]);
    }
    let item = &params["item"];
    let named = match item["type"].as_str() {
        Some("collabAgentToolCall") => &item["receiverThreadIds"],
        Some("subAgentActivity") => return (&params["threadId"], vec![&item["agentThreadId"]]),
        _ => &Value::Null,
    };
    let named = named.as_array().into_iter().flatten().collect();
    (&params["threadId"], named)
}

impl Link {
    /// Whether a request comes from this turn or from one of its sub-agents.
    pub(super) fn is_own_thread(&self, id: &Value) -> bool {
        let id = id.as_str();
        id.is_some()
            && (self.session.as_deref() == id || self.helpers.iter().any(|own| Some(&**own) == id))
    }

    pub(super) fn note_helpers(&mut self, row: &Value) {
        let (parent, named) = started(row);
        if self.acp || named.is_empty() || !self.is_own_thread(parent) {
            return;
        }
        let new = named.into_iter().filter(|id| !self.is_own_thread(id));
        let new: Vec<String> = new.filter_map(Value::as_str).map(str::to_owned).collect();
        self.helpers.extend(new);
    }
}
