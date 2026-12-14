//! Offline projection of the provider event streams handled in `lib/provider-wire.js`.
#![forbid(unsafe_code)]

use serde::Serialize;
use serde_json::Value;

const MAX_OUTPUT: usize = 120_000;
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct Replay {
    /// Includes events ignored by the provider or thread filter, like replayJsonl.
    pub events: usize,
    pub model: Option<String>,
    pub context: Option<Context>,
    pub text: String,
    /// Claude may return a machine-readable decision separately from the live preview.
    #[serde(rename = "finalResult", skip_serializing_if = "Option::is_none")]
    pub final_result: Option<Value>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    pub limit: u64,
    pub scope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u64>,
}

/// Replay one recorded turn. A Codex thread is selected explicitly or by its
/// first thread ID. Error messages never include source text or provider errors.
pub fn replay(provider: &str, input: &str, thread_id: Option<&str>) -> Result<Replay, String> {
    if !matches!(provider, "anti" | "claude" | "codex") {
        return Err("unknown provider".into());
    }
    let mut turn = Turn::default();
    let mut claude = Claude::default();
    let mut thread = thread_id.filter(|id| !id.is_empty()).map(str::to_owned);
    let mut matched_thread = false;
    for (index, raw) in input.lines().enumerate() {
        let line = raw.trim().trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        let invalid = || format!("invalid JSONL event on line {}", index + 1);
        let event: Value = serde_json::from_str(line).map_err(|_| invalid())?;
        let key = if provider == "claude" {
            "type"
        } else {
            "method"
        };
        let kind = event[key]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or_else(invalid)?;
        turn.output.events += 1;
        match provider {
            "claude" => claude.observe(&mut turn, event),
            "codex" => {
                let params = &event["params"];
                let Some(id) = params["threadId"].as_str().filter(|id| !id.is_empty()) else {
                    continue;
                };
                if thread.get_or_insert_with(|| id.to_owned()) == id {
                    matched_thread = true;
                    turn.codex(kind, params)?;
                }
            }
            "anti" if kind == "session/update" => turn.anti(&event["params"]["update"]),
            _ => {}
        }
    }
    if turn.output.events == 0 {
        return Err("empty JSONL recording".into());
    }
    match provider {
        "claude" => claude.finish(&mut turn)?,
        "codex" if !matched_thread => return Err("Codex thread not found in recording".into()),
        "codex" => turn.output.text = visible_text(&turn.output.text),
        _ => {}
    }
    Ok(turn.output)
}

#[derive(Default)]
struct Turn {
    output: Replay,
    units: usize,
}

impl Turn {
    // JS caps streamed text in UTF-16 code units. Never split a surrogate pair
    // or append a later chunk after the limit fell inside a character.
    fn append(&mut self, text: &str) {
        for ch in text.chars() {
            if self.units + ch.len_utf16() > MAX_OUTPUT {
                self.units = MAX_OUTPUT;
                break;
            }
            self.units += ch.len_utf16();
            self.output.text.push(ch);
        }
    }

    fn report_model(&mut self, value: &Value) -> bool {
        let Some(id) = value.as_str() else {
            return false;
        };
        if id.len() > 120
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._:/@+".contains(&c))
        {
            return false;
        }
        self.output.model = Some(id.to_owned());
        true
    }

    fn context(
        &mut self,
        limit: &Value,
        scope: &'static str,
        used: Option<u64>,
        max_output: Option<u64>,
    ) {
        if let Some(limit) = count(limit).filter(|n| *n > 0) {
            self.output.context = Some(Context {
                limit,
                scope,
                used,
                max_output: max_output.filter(|n| *n > 0),
            });
        }
    }

    fn codex(&mut self, kind: &str, params: &Value) -> Result<(), String> {
        let item = &params["item"];
        match kind {
            "model/rerouted" => {
                self.report_model(&params["toModel"]);
            }
            "thread/tokenUsage/updated" => {
                let usage = &params["tokenUsage"];
                self.context(
                    &usage["modelContextWindow"],
                    "last",
                    count(&usage["last"]["totalTokens"]),
                    None,
                );
            }
            "item/agentMessage/delta" => {
                if let Some(delta) = params["delta"].as_str() {
                    self.append(delta);
                }
            }
            "item/completed" if item["type"] == "agentMessage" => {
                if let Some(text) = item["text"].as_str().filter(|t| !t.is_empty()) {
                    self.output.text.clear();
                    self.units = 0;
                    self.append(text);
                }
            }
            "turn/completed"
                if matches!(
                    params["turn"]["status"].as_str(),
                    Some("failed" | "interrupted" | "cancelled")
                ) =>
            {
                return Err("Codex turn did not complete".into());
            }
            _ => {}
        }
        Ok(())
    }

    fn anti(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str() {
            Some("config_option_update") => {
                let model = update["configOptions"]
                    .as_array()
                    .and_then(|opts| {
                        opts.iter()
                            .find(|o| o["id"] == "model" || o["category"] == "model")
                    })
                    .and_then(|o| o.get("currentValue"))
                    .filter(|v| !v.is_null())
                    .unwrap_or(&update["models"]["currentModelId"]);
                self.report_model(model);
            }
            Some("usage_update") => {
                self.context(&update["size"], "window", count(&update["used"]), None)
            }
            Some("agent_message_chunk") if update["content"]["type"] == "text" => {
                if let Some(text) = update["content"]["text"].as_str() {
                    self.append(text);
                }
            }
            _ => {}
        }
    }
}

fn count(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    (n >= 0.0 && n <= MAX_SAFE_INTEGER as f64 && n.fract() == 0.0).then_some(n as u64)
}

fn visible_text(raw: &str) -> String {
    raw.split('\n')
        .map(|line| {
            if line.starts_with("::browser-complete{") && line.trim_end().ends_with('}') {
                ""
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

#[derive(Default)]
struct Claude {
    reported: bool,
    input: Option<u64>,
    answer: Option<Value>,
}

impl Claude {
    fn observe(&mut self, turn: &mut Turn, event: Value) {
        let child = event["parent_tool_use_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty());
        match event["type"].as_str() {
            Some("system") if event["subtype"] == "init" && !self.reported => {
                turn.report_model(&event["model"]);
            }
            Some("assistant") if !child => {
                let message = &event["message"];
                self.reported |= turn.report_model(&message["model"]);
                let usage = &message["usage"];
                if let Some(input) = count(&usage["input_tokens"]) {
                    let total = input
                        + count(&usage["cache_creation_input_tokens"]).unwrap_or(0)
                        + count(&usage["cache_read_input_tokens"]).unwrap_or(0);
                    self.input = (total <= MAX_SAFE_INTEGER).then_some(total);
                }
            }
            Some("stream_event") if !child && event["event"]["type"] == "content_block_delta" => {
                let delta = &event["event"]["delta"];
                if delta["type"] == "text_delta" {
                    if let Some(text) = delta["text"].as_str() {
                        turn.append(text);
                    }
                }
            }
            Some("result") => self.answer = Some(event),
            _ => {}
        }
    }

    fn finish(self, turn: &mut Turn) -> Result<(), String> {
        let mut answer = self.answer.ok_or("missing Claude result")?;
        if answer["is_error"] == true {
            return Err("Claude turn failed".into());
        }
        let model = turn.output.model.as_deref();
        if let Some(usage) = answer["modelUsage"].as_object().and_then(|map| {
            model.and_then(|id| map.get(id)).or_else(|| {
                map.values()
                    .find(|item| item["canonicalModel"].as_str() == model)
            })
        }) {
            turn.context(
                &usage["contextWindow"],
                "input",
                self.input,
                count(&usage["maxOutputTokens"]),
            );
        }
        let result = answer["result"].as_str().filter(|s| !s.is_empty());
        if turn.output.text.is_empty() {
            if let Some(text) = result {
                turn.append(text);
            }
        }
        turn.output.final_result = Some(if answer["structured_output"].is_null() {
            Value::String(result.unwrap_or(&turn.output.text).to_owned())
        } else {
            answer["structured_output"].take()
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn token_counts_use_javascript_safe_integer_bounds() {
        assert_eq!(count(&json!(0.0)), Some(0));
        assert_eq!(count(&json!(MAX_SAFE_INTEGER)), Some(MAX_SAFE_INTEGER));
        for value in [
            json!(MAX_SAFE_INTEGER + 1),
            json!(4.5),
            json!(-1),
            json!("1"),
            Value::Null,
        ] {
            assert_eq!(count(&value), None);
        }
    }

    #[test]
    fn codex_control_lines_are_distinct_from_ordinary_message_text() {
        let raw = "  summary\n::browser-complete{}\nnext\n::browser-complete{} trailing ";
        assert_eq!(
            visible_text(raw),
            "summary\n\nnext\n::browser-complete{} trailing"
        );
    }
}
