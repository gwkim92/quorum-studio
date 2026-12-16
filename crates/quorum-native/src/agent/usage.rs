//! Display metadata from the provider envelopes only. Never inspect model text,
//! tool arguments, or transcripts for token counts. Context occupancy is a
//! snapshot, distinct from cumulative tokens for the entire CLI invocation.
use serde_json::{Value, json};

const MAX_COUNT: u64 = (1 << 53) - 1;

fn count(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n <= MAX_COUNT)
}

fn sum(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    let n = left?.checked_add(right?)?;
    (n <= MAX_COUNT).then_some(n)
}

fn model_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| super::valid_model(id))
}

// A backup can contain untrusted extra fields. Construct an allow-listed
// projection both at the provider boundary and when reading existing messages.
pub(crate) fn project_usage(raw: &Value) -> Option<Value> {
    let mut out = serde_json::Map::new();
    if let Some(model) = model_id(&raw["model"]) {
        out.insert("model".into(), json!(model));
    }
    for key in ["input", "output", "total", "contextUsed", "contextWindow"] {
        if let Some(n) = count(&raw[key]).filter(|n| key != "contextWindow" || *n > 0) {
            out.insert(key.into(), json!(n));
        }
    }
    if let Some(cost) = raw["costUsd"]
        .as_f64()
        .filter(|c| c.is_finite() && *c >= 0.0)
    {
        out.insert("costUsd".into(), json!(cost));
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

#[derive(Default)]
pub(super) struct Usage {
    model: Option<String>,
    input: Option<u64>,
    output: Option<u64>,
    total: Option<u64>,
    context_used: Option<u64>,
    context_window: Option<u64>,
    cost_usd: Option<f64>,
}

impl Usage {
    pub(super) fn finish(self) -> Option<Value> {
        project_usage(&json!({
            "model":self.model, "input":self.input, "output":self.output,
            "total":self.total, "costUsd":self.cost_usd, "contextUsed":self.context_used, "contextWindow":self.context_window
        }))
    }

    pub(super) fn model(&mut self, value: &Value) {
        if let Some(id) = model_id(value) {
            if self.model.as_deref().is_some_and(|previous| previous != id) {
                self.context_window = None;
                self.context_used = None;
            }
            self.model = Some(id.to_owned());
        }
    }

    // Codex starts an ephemeral thread per invocation. 'total' already
    // includes earlier tool turns. Never add successive snapshots together.
    pub(super) fn codex(&mut self, method: Option<&str>, params: &Value) {
        match method {
            Some("model/rerouted") => self.model(&params["toModel"]),
            Some("thread/tokenUsage/updated") => {
                let usage = &params["tokenUsage"];
                self.context_window = count(&usage["modelContextWindow"]);
                self.context_used = count(&usage["last"]["totalTokens"]);
                self.input = count(&usage["total"]["inputTokens"]);
                self.output = count(&usage["total"]["outputTokens"]);
                self.total =
                    count(&usage["total"]["totalTokens"]).or_else(|| sum(self.input, self.output));
            }
            _ => {}
        }
    }

    pub(super) fn acp_model(&mut self, row: &Value) {
        let option = row["configOptions"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|v| v["id"] == "model" || v["category"] == "model")
            })
            .and_then(|v| v.get("currentValue"))
            .filter(|v| !v.is_null());
        self.model(option.unwrap_or(&row["models"]["currentModelId"]));
    }

    pub(super) fn acp(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str() {
            Some("config_option_update") => self.acp_model(update),
            Some("usage_update") => {
                self.context_window = count(&update["size"]);
                self.context_used = count(&update["used"]);
            }
            _ => {}
        }
    }

    pub(super) fn claude(&mut self, row: &Value) {
        if !row["parent_tool_use_id"].is_null() && row["parent_tool_use_id"] != "" {
            return;
        }
        match row["type"].as_str() {
            Some("system") if row["subtype"] == "init" && self.model.is_none() => {
                self.model(&row["model"]);
            }
            Some("assistant") => {
                let msg = &row["message"];
                self.model(&msg["model"]);
                self.context_used = claude_input(&msg["usage"]);
            }
            Some("result") => {
                self.cost_usd = row["total_cost_usd"].as_f64();
                let usage = &row["usage"];
                self.input = claude_input(usage);
                self.output = count(&usage["output_tokens"]);
                self.total = sum(self.input, self.output);
                let Some(models) = row["modelUsage"].as_object() else {
                    return;
                };
                if self.model.is_none() && models.len() == 1 {
                    if let Some(id) = models.keys().next() {
                        self.model(&json!(id));
                    }
                }
                if let Some(id) = &self.model {
                    let stats = models
                        .get(id)
                        .or_else(|| models.values().find(|v| v["canonicalModel"] == *id));
                    self.context_window = stats.and_then(|v| count(&v["contextWindow"]));
                }
            }
            _ => {}
        }
    }
}

fn claude_input(usage: &Value) -> Option<u64> {
    let mut input = count(&usage["input_tokens"])?;
    for name in ["cache_read_input_tokens", "cache_creation_input_tokens"] {
        if let Some(value) = usage.get(name) {
            input = sum(Some(input), count(value))?;
        }
    }
    Some(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_top_level_result_contributes_reported_cost() {
        let mut usage = Usage::default();
        usage.claude(&json!({"type":"result","total_cost_usd":0.125}));
        usage.claude(&json!({"type":"result","parent_tool_use_id":"tool","total_cost_usd":9}));
        assert_eq!(usage.finish().unwrap()["costUsd"], 0.125);
        assert!(project_usage(&json!({"costUsd":-1})).is_none());
        assert!(project_usage(&json!({"costUsd":"0.50"})).is_none());
    }

    #[test]
    fn only_safe_display_fields_survive() {
        assert_eq!(
            project_usage(&json!({"model":"org:model-v1@2026","input":0,
            "output":-1,"total":1.5,"contextWindow":0,"contextUsed":MAX_COUNT+1,
            "secret":"hidden","session_id":"private","usage":{}})),
            Some(json!({"model":"org:model-v1@2026","input":0}))
        );
        for bad in [
            "",
            "file:///private",
            "foo\nbar",
            "/private",
            "a/../test",
            "<script>",
        ] {
            assert_eq!(project_usage(&json!({"model":bad})), None);
        }
        assert_eq!(project_usage(&Value::Null), None);
    }

    #[test]
    fn claude_ignores_nested_assistants_and_uses_latest_input_only_for_context() {
        let mut t = Usage::default();
        t.claude(&json!({"type":"system","subtype":"init","model":"initial"}));
        t.claude(&json!({"type":"assistant","message":{"model":"actual","usage":{"input_tokens":10,"cache_read_input_tokens":5,"cache_creation_input_tokens":6}}}));
        t.claude(&json!({"type":"assistant","parent_tool_use_id":"child","message":{"model":"other","usage":{"input_tokens":1111}}}));
        t.claude(&json!({"type":"result","modelUsage":{"alias":{"canonicalModel":"actual","contextWindow":1000},"unused":{"contextWindow":750}},"usage":{"input_tokens":100,"cache_read_input_tokens":30,"output_tokens":12}}));
        assert_eq!(
            t.finish(),
            Some(
                json!({"model":"actual","contextUsed":21,"contextWindow":1000,"input":130,"output":12,"total":142})
            )
        );
        assert_eq!(
            claude_input(&json!({"input_tokens":MAX_COUNT,"cache_read_input_tokens":1})),
            None
        );
    }

    #[test]
    fn codex_replaces_counters_and_honors_rerouting() {
        let mut t = Usage::default();
        t.model(&json!("start"));
        t.codex(Some("thread/tokenUsage/updated"),&json!({"tokenUsage":{"total":{"inputTokens":22},"last":{"totalTokens":20},"modelContextWindow":99}}));
        t.codex(Some("model/rerouted"), &json!({"toModel":"final"}));
        t.codex(Some("thread/tokenUsage/updated"),&json!({"tokenUsage":{"total":{"inputTokens":130,"outputTokens":5,"totalTokens":135},"last":{"totalTokens":52},"modelContextWindow":512}}));
        assert_eq!(
            t.finish(),
            Some(
                json!({"model":"final","contextWindow":512,"contextUsed":52,"input":130,"output":5,"total":135})
            )
        );
    }

    #[test]
    fn acp_window_is_not_a_cumulative_token_count() {
        let mut t = Usage::default();
        t.acp_model(&json!({"models":{"currentModelId":"initial"}}));
        t.acp(&json!({"sessionUpdate":"config_option_update","configOptions":[{"category":"model","currentValue":"updated"}]}));
        t.acp(&json!({"sessionUpdate":"usage_update","used":12,"size":1000}));
        assert_eq!(
            t.finish(),
            Some(json!({"model":"updated","contextUsed":12,"contextWindow":1000}))
        );
    }
}
