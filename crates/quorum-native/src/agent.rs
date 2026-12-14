//! A bounded, single-turn provider transport. Requests from a CLI never
//! authorize tools on the host, and no model can change the permission grant.
mod activity;
mod usage;
use crate::Result;
use quorum_process::child;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::watch,
    time::timeout,
};
pub(crate) use usage::project_usage;

// Match the command families offered by the existing Claude Code toggle.
// The provider applies these permissions. Nothing here runs a command.
const TEST_COMMANDS: &[&str] = &[
    "npm test",
    "npm run test",
    "npm run lint",
    "npm run build",
    "npm run typecheck",
    "npm run check",
    "pnpm test",
    "pnpm run test",
    "pnpm run build",
    "pnpm run lint",
    "yarn test",
    "yarn build",
    "yarn lint",
    "npx tsc",
    "npx vitest",
    "npx jest",
    "node --test",
    "node --check",
    "pytest",
    "go test",
    "cargo test",
];

pub fn program(agent: &str) -> Result<&'static str> {
    match agent {
        "codex" => Ok("codex"),
        "claude" => Ok("claude"),
        "anti" => Ok("agy"),
        _ => Err("UNKNOWN_AGENT"),
    }
}
fn args(agent: &str, write: bool, options: &Options) -> Vec<&'static str> {
    let full = write && options.full_access;
    let tests = write && (options.test_shell || full);
    match agent {
        "codex" => vec![
            "app-server",
            "--listen",
            "stdio://",
            "--disable",
            "apps",
            "--disable",
            "plugins",
            "--disable",
            "hooks",
        ],
        "anti" => vec![
            "acp",
            "--sandbox",
            "--disable-telemetry",
            "--process-per-session",
        ],
        _ => vec![
            "--print",
            "--verbose",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
            "--tools",
            if tests {
                "Read,Glob,Grep,Edit,Write,Bash"
            } else if write {
                "Read,Glob,Grep,Edit,Write"
            } else {
                "Read,Glob,Grep"
            },
            "--permission-mode",
            if full {
                "bypassPermissions"
            } else if write {
                "acceptEdits"
            } else {
                "dontAsk"
            },
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
        ],
    }
}

fn turn_timeout(value: Option<&str>) -> Duration {
    let ms = value
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|n| (1..=2_147_483_647).contains(n))
        .unwrap_or(7_200_000);
    Duration::from_millis(ms)
}

// ACP can change the entire option list after a model switch. Older peers
// without a list still get a chance to apply the user's preference.
fn acp_offers_effort(config: &Value, effort: &str) -> bool {
    let Some(options) = config["configOptions"].as_array() else {
        return true;
    };
    options.iter().any(|option| {
        option["id"] == "thought_level"
            && option["options"].as_array().is_none_or(|values| {
                values.iter().any(|v| {
                    v["value"] == effort
                        || v["options"]
                            .as_array()
                            .is_some_and(|group| group.iter().any(|item| item["value"] == effort))
                })
            })
    })
}

// A refusal is a reply to one ACP tool call. Do not terminate the turn or
// accept a persistent choice, even if the CLI omits a one-shot refusal.
fn acp_denial(row: &Value) -> Value {
    let options = row["params"]["options"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let reject = options
        .iter()
        .find(|option| option["kind"] == "reject_once")
        .and_then(|option| option["optionId"].as_str())
        .filter(|id| {
            !id.is_empty() && options.iter().filter(|o| o["optionId"] == *id).count() == 1
        });
    let outcome = match reject {
        Some(id) => json!({"outcome":"selected","optionId":id}),
        None => json!({"outcome":"cancelled"}),
    };
    json!({"id":row["id"],"result":{"outcome":outcome}})
}

// Some ACP versions deliver transport failures as a single warning line
// followed by end_turn. Do not classify a quoted diagnostic in a report.
pub(crate) const ACP_NOT_FOUND: &str = "⚠ NOT_FOUND (code 404): Requested entity was not found.";
fn acp_failure(text: &str) -> Option<&'static str> {
    let warning = text.trim().strip_prefix('⚠')?.trim_start();
    if warning.starts_with("Individual quota reached.") {
        return Some("QUOTA_LIMIT");
    }
    if warning.contains(['\r', '\n']) {
        return None;
    }
    let (name, rest) = warning.split_once(" (code ")?;
    let (code, _) = rest.split_once("):")?;
    if name.is_empty() || !name.bytes().all(|c| c.is_ascii_uppercase() || c == b'_') {
        return None;
    }
    match code.parse::<u16>().ok()? {
        429 => Some("QUOTA_LIMIT"),
        400..=599 => Some("PROVIDER_ERROR"),
        _ => None,
    }
}

// Match the browser's UTF-16 budget without leaving an unpaired surrogate.
fn append_answer(answer: &mut String, remaining: &mut usize, text: &str) {
    let mut end = 0;
    for ch in text.chars() {
        if ch.len_utf16() > *remaining {
            *remaining = 0;
            break;
        }
        *remaining -= ch.len_utf16();
        end += ch.len_utf8();
    }
    answer.push_str(&text[..end]);
}

pub struct Answer {
    pub text: String,
    pub usage: Option<Value>,
    pub session: Option<String>,
}

struct Link {
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    remaining: u64,
    acp: bool,
    session: Option<String>,
    selected: Vec<String>,
    servers: Value,
    images: Vec<Value>,
    options: Options,
}
impl Link {
    fn close_retry_window(&self) {
        if let Some(watch) = &self.options.watchdog {
            watch.close_retry_window();
        }
    }
    // This permission merely lets the CLI contact its private relay. The
    // relay authorizes the actual tool name from tools/call, even if it
    // differs from the provider's proposed title or metadata.
    fn relay_permission(&self, row: &Value) -> Option<Value> {
        let session = self.session.as_deref()?;
        let params = &row["params"];
        let id = &row["id"];
        match row["method"].as_str()? {
            "mcpServer/elicitation/request"
                if !self.acp
                    && params["threadId"] == session
                    && matches!(
                        params["mode"].as_str(),
                        Some("form" | "openai/form" | "openaiForm")
                    )
                    && params["_meta"]["codex_approval_kind"] == "mcp_tool_call"
                    && params["requestedSchema"]["properties"]
                        .as_object()
                        .is_some_and(|o| o.is_empty())
                    && self
                        .selected
                        .iter()
                        .any(|name| params["serverName"] == *name) =>
            {
                Some(json!({"id":id,"result":{"action":"accept","content":{},"_meta":null}}))
            }
            "session/request_permission"
                if self.acp
                    && params["sessionId"] == session
                    && params["toolCall"]["kind"] == "other" =>
            {
                let call = params["toolCall"]["title"]
                    .as_str()?
                    .strip_prefix("Run mcp_")?;
                let allowed = self.selected.iter().any(|name| {
                    [name.clone(), name.replace('-', "_")].iter().any(|s| {
                        call.strip_prefix(&format!("{s}_")).is_some_and(|n| {
                            !n.is_empty()
                                && n.bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
                        })
                    })
                });
                let option = params["options"]
                    .as_array()?
                    .iter()
                    .find(|o| o["kind"] == "allow_once")?["optionId"]
                    .as_str()?;
                allowed.then(||json!({"id":id,"result":{"outcome":{"outcome":"selected","optionId":option}}}))
            }
            _ => None,
        }
    }
    async fn command_permission(&self, row: &Value) -> Option<Value> {
        let gate = self.options.gate.as_ref()?;
        let session = self.session.as_deref()?;
        let p = &row["params"];
        let id = &row["id"];
        let raw = if self.acp
            && row["method"] == "session/request_permission"
            && p["sessionId"] == session
            && p["toolCall"]["kind"] == "execute"
        {
            &p["toolCall"]["rawInput"]
        } else if !self.acp
            && row["method"] == "item/commandExecution/requestApproval"
            && p["threadId"] == session
            && [
                "additionalPermissions",
                "networkApprovalContext",
                "proposedNetworkPolicyAmendments",
                "proposedExecpolicyAmendment",
            ]
            .iter()
            .all(|key| p[*key].is_null())
        {
            p
        } else {
            return None;
        };
        let once = if self.acp {
            Some(
                p["options"]
                    .as_array()?
                    .iter()
                    .find(|o| o["kind"] == "allow_once")?["optionId"]
                    .as_str()?,
            )
        } else {
            None
        };
        let cmd = activity::command(raw)?;
        if !gate.permits_command(raw) || crate::terminal::denied_command(cmd) {
            return None;
        }
        let allowed = gate.ask("명령 실행", cmd, true).await.ok()?;
        Some(match (once, allowed) {
            (Some(option), true) => {
                json!({"id":id,"result":{"outcome":{"outcome":"selected","optionId":option}}})
            }
            (Some(_), false) => acp_denial(row),
            (None, _) => {
                json!({"id":id,"result":{"decision":if allowed {"accept"} else {"decline"}}})
            }
        })
    }

    async fn send(&mut self, mut row: Value) -> Result<()> {
        if self.acp {
            row["jsonrpc"] = json!("2.0");
        }
        let mut bytes = row.to_string().into_bytes();
        bytes.push(b'\n');
        self.stdin
            .as_mut()
            .ok_or("DISCONNECTED")?
            .write_all(&bytes)
            .await
            .map_err(|_| "DISCONNECTED")
    }
    async fn read(&mut self, effort_request: Option<u32>) -> Result<Value> {
        loop {
            let mut line = Vec::new();
            let n = (&mut self.stdout)
                .take(self.remaining + 1)
                .read_until(b'\n', &mut line)
                .await
                .map_err(|_| "DISCONNECTED")?;
            if n == 0 {
                return Err("DISCONNECTED");
            }
            self.remaining = self.remaining.checked_sub(n as u64).ok_or("OUTPUT_LIMIT")?;
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let row: Value = serde_json::from_slice(&line).map_err(|_| "INVALID_RESPONSE")?;
            if row.get("method").is_some() && !row["id"].is_null() {
                if let Some(watch) = &self.options.watchdog {
                    watch.tool_started();
                }
                if let Some(reply) = self.relay_permission(&row) {
                    self.send(reply).await?;
                    continue;
                }
                if let Some(reply) = self.command_permission(&row).await {
                    self.send(reply).await?;
                    continue;
                }
                if self.acp
                    && row["method"] == "session/request_permission"
                    && self
                        .session
                        .as_ref()
                        .is_some_and(|id| row["params"]["sessionId"] == *id)
                {
                    self.send(acp_denial(&row)).await?;
                    continue;
                }
                let id = &row["id"];
                let reply = match row["method"].as_str() {
                    Some("session/request_permission") => {
                        json!({"id":id,"result":{"outcome":{"outcome":"cancelled"}}})
                    }
                    Some(
                        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval",
                    ) => json!({"id":id,"result":{"decision":"decline"}}),
                    Some("mcpServer/elicitation/request") => {
                        json!({"id":id,"result":{"action":"decline","content":null,"_meta":null}})
                    }
                    _ => json!({"id":id,"error":{"code":-32601,"message":"Unsupported request"}}),
                };
                self.send(reply).await?;
                return Err("PERMISSION_REQUIRED");
            }
            if !row["error"].is_null() || row["is_error"] == true {
                // Only an explicit refusal of this optional ACP setting is
                // recoverable. Model, permission, quota and turn errors stay fatal.
                if effort_request.is_some_and(|id| row["id"] == id)
                    && matches!(row["error"]["code"].as_i64(), Some(-32601 | -32602))
                {
                    return Ok(json!({"id":row["id"],"result":null}));
                }
                if row["error"]["code"] == 429
                    || row["error"]["code"] == "usage_limit_reached"
                    || row["error"] == "rate_limit"
                    || matches!(
                        row["error"]["type"].as_str(),
                        Some("rate_limit_error" | "usage_limit_reached")
                    )
                {
                    return Err("QUOTA_LIMIT");
                }
                return Err("PROVIDER_ERROR");
            }
            return Ok(row);
        }
    }
    async fn rpc(&mut self, id: u32, method: &str, params: Value) -> Result<Value> {
        // No prompt has been delivered during initialization. A silent CLI
        // can be stopped here without replaying a tool or a partial result.
        timeout(Duration::from_secs(240), self.handshake(id, method, params))
            .await
            .map_err(|_| "TIMEOUT")?
    }
    async fn handshake(&mut self, id: u32, method: &str, params: Value) -> Result<Value> {
        let effort_request = (self.acp
            && method == "session/set_config_option"
            && params["configId"] == "thought_level")
            .then_some(id);
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let row = self.read(effort_request).await?;
            if row["id"] == id {
                return Ok(row["result"].clone());
            }
        }
    }
    async fn turn(
        &mut self,
        agent: &str,
        cwd: &Path,
        write: bool,
        prompt: &str,
        mut stream: impl FnMut(&str),
    ) -> Result<Answer> {
        let mut usage = usage::Usage::default();
        const ACP_PROMPT: u32 = 3;
        const ACP_SUMMARY: u32 = 7;
        let mut acp_request = ACP_PROMPT;
        let mut acp_read = false;
        let mut session = match agent {
            "claude" => {
                self.close_retry_window();
                self.stdin
                    .as_mut()
                    .ok_or("DISCONNECTED")?
                    .write_all(prompt.as_bytes())
                    .await
                    .map_err(|_| "DISCONNECTED")?;
                drop(self.stdin.take());
                None
            }
            "anti" => {
                let capabilities = self
                    .rpc(
                        1,
                        "initialize",
                        json!({"protocolVersion":1,"clientCapabilities":{}}),
                    )
                    .await?;
                let mut params = json!({"cwd":cwd,"mcpServers":self.servers});
                let method = if let Some(session) = &self.options.resume {
                    params["sessionId"] = json!(session);
                    let caps = &capabilities["agentCapabilities"];
                    if !caps["sessionCapabilities"]["resume"].is_null() {
                        "session/resume"
                    } else if caps["loadSession"] == true {
                        "session/load"
                    } else {
                        return Err("SESSION_UNAVAILABLE");
                    }
                } else {
                    "session/new"
                };
                let init = self.rpc(2, method, params).await?;
                let id = if let Some(id) = &self.options.resume {
                    id.clone()
                } else {
                    identifier(&init["sessionId"])?
                };
                usage.acp_model(&init);
                let selected = if let Some(model) = &self.options.model {
                    let config = self
                        .rpc(
                            4,
                            "session/set_config_option",
                            json!({"sessionId":id,"configId":"model","value":model}),
                        )
                        .await?;
                    usage.acp_model(&config);
                    Some(config)
                } else {
                    None
                };
                let config = selected.as_ref().unwrap_or(&init);
                if let Some(value) = self
                    .options
                    .effort
                    .as_deref()
                    .filter(|effort| acp_offers_effort(config, effort))
                {
                    let updated = self
                        .rpc(
                            5,
                            "session/set_config_option",
                            json!({"sessionId":id,"configId":"thought_level","value":value}),
                        )
                        .await?;
                    usage.acp_model(&updated);
                }
                if !write
                    && init["modes"]["availableModes"]
                        .as_array()
                        .is_some_and(|modes| modes.iter().any(|m| m["id"] == "plan"))
                    && init["modes"]["currentModeId"] != "plan"
                {
                    self.rpc(
                        6,
                        "session/set_mode",
                        json!({"sessionId":id,"modeId":"plan"}),
                    )
                    .await?;
                }
                self.close_retry_window();
                self.send(json!({"id":acp_request,"method":"session/prompt","params":{"sessionId":id,"prompt":[{"type":"text","text":prompt}]}})).await?;
                Some(id)
            }
            _ => {
                self.rpc(1,"initialize",json!({"clientInfo":{"name":"quorum","title":"Quorum","version":"0.4.0"},"capabilities":{"experimentalApi":true}})).await?;
                self.send(json!({"method":"initialized"})).await?;
                let mut params = json!({"cwd":cwd,"approvalPolicy":"never","sandbox":if write && self.options.full_access {"danger-full-access"}else if write{"workspace-write"}else{"read-only"}});
                if write
                    && !self.options.full_access
                    && self.options.gate.as_ref().is_some_and(|g| g.interactive())
                {
                    params["approvalPolicy"] = json!("on-request");
                }
                if let Some(model) = &self.options.model {
                    params["model"] = json!(model);
                }
                let method = if let Some(id) = &self.options.resume {
                    params["threadId"] = json!(id);
                    params["excludeTurns"] = json!(true);
                    "thread/resume"
                } else {
                    params["ephemeral"] = json!(!self.options.persist);
                    "thread/start"
                };
                let init = self.rpc(2, method, params).await?;
                let id = identifier(&init["thread"]["id"])?;
                usage.model(&init["model"]);
                let mut input = vec![json!({"type":"text","text":prompt})];
                input.append(&mut self.images);
                let mut turn = json!({"threadId":id,"cwd":cwd,"input":input});
                if let Some(schema) = &self.options.output_schema {
                    turn["outputSchema"] = schema.clone();
                }
                if let Some(effort) = &self.options.effort {
                    turn["effort"] = json!(effort);
                }
                if let Some(model) = &self.options.model {
                    turn["model"] = json!(model);
                }
                self.close_retry_window();
                self.send(json!({"id":3,"method":"turn/start","params":turn}))
                    .await?;
                Some(id)
            }
        };
        self.session = session.clone();
        if let Some(watch) = &self.options.watchdog {
            watch.prompt_sent();
        }
        let mut answer = String::new();
        let mut remaining = 120_000;
        loop {
            let row = self.read(None).await?;
            if let Some(watch) = &self.options.watchdog {
                watch.observe(agent, session.as_deref(), &row);
            }
            if let Some(gate) = &self.options.gate {
                activity::observe(gate, agent, session.as_deref(), &row);
            }
            let p = &row["params"];
            let method = row["method"].as_str();
            match agent {
                "claude" => {
                    if let Some(id) = row["session_id"].as_str().filter(|id| valid_id(id)) {
                        session = Some(id.to_owned());
                    }
                    usage.claude(&row)
                }
                "anti"
                    if method == Some("session/update")
                        && p["sessionId"].as_str() == session.as_deref() =>
                {
                    let update = &p["update"];
                    acp_read |= matches!(
                        update["sessionUpdate"].as_str(),
                        Some("tool_call" | "tool_call_update")
                    ) && matches!(update["kind"].as_str(), Some("read" | "search"));
                    usage.acp(&p["update"])
                }
                "codex" if p["threadId"].as_str() == session.as_deref() => usage.codex(method, p),
                _ => {}
            }
            let mut done = false;
            let mut replace = false;
            let structured;
            let part = match agent {
                "claude" if row["type"] == "result" => {
                    done = true;
                    if self.options.output_schema.is_some() && !row["structured_output"].is_null() {
                        replace = true;
                        structured = row["structured_output"].to_string();
                        Some(structured.as_str())
                    } else if answer.is_empty() {
                        row["result"].as_str()
                    } else {
                        None
                    }
                }
                "claude"
                    if row["type"] == "stream_event"
                        && row["event"]["delta"]["type"] == "text_delta" =>
                {
                    row["event"]["delta"]["text"].as_str()
                }
                "anti" if row["id"] == acp_request => {
                    if row["result"]["stopReason"] != "end_turn" {
                        return Err("INCOMPLETE");
                    }
                    // Recover available evidence in this session only. Never
                    // repeat the original request, attachments or writes.
                    if !write
                        && acp_request == ACP_PROMPT
                        && (answer.trim().is_empty()
                            || (acp_read && answer.trim() == ACP_NOT_FOUND))
                    {
                        acp_request = ACP_SUMMARY;
                        answer.clear();
                        remaining = 120_000;
                        self.send(json!({
                            "id":acp_request, "method":"session/prompt",
                            "params":{"sessionId":session,"prompt":[{
                                "type":"text",
                                "text":"도구를 더 사용하지 말고 지금까지 확인한 근거와 결론을 한국어로 답하세요. 확인하지 못한 부분은 구분하세요."
                            }]}
                        })).await?;
                        continue;
                    }
                    if let Some(error) = acp_failure(&answer) {
                        return Err(error);
                    }
                    done = true;
                    None
                }
                "anti"
                    if method == Some("session/update")
                        && p["sessionId"].as_str() == session.as_deref()
                        && p["update"]["sessionUpdate"] == "agent_message_chunk" =>
                {
                    p["update"]["content"]["text"].as_str()
                }
                "codex" if p["threadId"].as_str() == session.as_deref() => match method {
                    Some("item/agentMessage/delta") => p["delta"].as_str(),
                    Some("item/completed") if p["item"]["type"] == "agentMessage" => {
                        replace = true;
                        p["item"]["text"].as_str()
                    }
                    Some("turn/completed") => {
                        if p["turn"]["status"] == "failed"
                            && p["turn"]["error"]["codexErrorInfo"] == "usageLimitExceeded"
                        {
                            return Err("QUOTA_LIMIT");
                        }
                        if p["turn"]["status"] != "completed" {
                            return Err("INCOMPLETE");
                        }
                        done = true;
                        None
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(text) = part {
                if replace {
                    answer.clear();
                    remaining = 120_000;
                }
                if remaining > 0 {
                    append_answer(&mut answer, &mut remaining, text);
                    // Hold a possible warning until its status is known, so a
                    // split diagnostic is not checkpointed as a partial answer.
                    if agent != "anti"
                        || (!answer.trim().is_empty() && !answer.trim_start().starts_with('⚠'))
                    {
                        stream(&answer);
                    }
                }
            }
            if done {
                return if answer.trim().is_empty() {
                    Err("EMPTY_RESPONSE")
                } else {
                    Ok(Answer {
                        text: answer,
                        usage: usage.finish(),
                        session: session.filter(|id| self.options.persist && valid_id(id)),
                    })
                };
            }
        }
    }
}
fn identifier(v: &Value) -> Result<String> {
    v.as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or("INVALID_RESPONSE")
}

// Reuse is opt-in. The caller selects records only from this host and
// matches the exact workspace, profile and permission scope first.
#[derive(Default)]
pub struct Options {
    pub full_access: bool,
    pub test_shell: bool,
    pub output_schema: Option<Value>,
    pub gate: Option<crate::studio::classic::integrations::Gate>,
    pub watchdog: Option<std::sync::Arc<child::watchdog::TurnWatch>>,
    pub persist: bool,
    pub resume: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}
fn valid_id(id: &str) -> bool {
    id.len() <= 160
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
impl Options {
    fn configure(&self, agent: &str, flags: &mut Vec<String>) -> Result<()> {
        if self
            .resume
            .as_deref()
            .is_some_and(|id| !self.persist || !valid_id(id))
            || self.model.as_deref().is_some_and(|model| {
                model.len() > 160
                    || !model
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphanumeric)
                    || !model.bytes().all(|b| {
                        b.is_ascii_alphanumeric()
                            || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'[' | b']')
                    })
            })
            || self.effort.as_deref().is_some_and(|v| !valid_id(v))
        {
            return Err("INVALID_INPUT");
        }
        if agent == "claude" {
            if let Some(schema) = &self.output_schema {
                flags.extend(["--json-schema".into(), schema.to_string()]);
            }
            for (flag, value) in [
                ("--model", &self.model),
                ("--effort", &self.effort),
                ("--resume", &self.resume),
            ] {
                if let Some(v) = value {
                    flags.extend([flag.to_owned(), v.clone()]);
                }
            }
        }
        Ok(())
    }
}

pub struct Resources<'a> {
    pub registered: &'a Path,
    pub options: Options,
    pub inputs: &'a crate::media::Inputs,
    pub mcp: Option<&'a crate::tools::Bundle>,
    pub profile: Option<&'a str>,
}

pub async fn execute(
    agent: &str,
    cwd: &Path,
    write: bool,
    prompt: &str,
    resources: Resources<'_>,
    mut stop: watch::Receiver<bool>,
    stream: impl FnMut(&str),
) -> Result<Answer> {
    if *stop.borrow() {
        return Err("STOPPED");
    }
    let Resources {
        registered,
        options,
        inputs,
        mcp,
        profile,
    } = resources;
    let mut cmd = command(agent)?;
    crate::profiles::apply(agent, profile, &mut cmd)?;
    use crate::studio::classic::integrations::unity;
    let project = unity::Project::detect(registered, cwd);
    if let Some(server) = mcp {
        if !write && server.has_direct_grant() {
            return Err("PERMISSION_REQUIRED");
        }
        server.validate_target(project)?;
    }
    cmd.env_remove(unity::KEY);
    if let Some(project) = project {
        cmd.env(unity::KEY, project.path());
    }
    let mut flags = args(agent, write, &options)
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    options.configure(agent, &mut flags)?;
    if agent == "claude" && write && (options.test_shell || options.full_access) {
        flags.push("--allowedTools".into());
        flags.extend(TEST_COMMANDS.iter().map(|cmd| format!("Bash({cmd}*)")));
    }
    // Classic runs use private turn-scoped relays. The original native
    // single-server grant still passes the reviewed, credential-free config
    // directly. Credential-bearing configurations require mediation.
    let protected = match (mcp, options.gate.as_ref()) {
        (Some(bundle), Some(gate)) => Some(crate::studio::classic::integrations::mediate(
            gate, bundle, cwd, project,
        )?),
        (Some(bundle), None)
            if bundle.0.iter().any(|p| {
                !p.parameters.is_empty() || matches!(p.endpoint, crate::custom::Endpoint::Sse(_))
            }) =>
        {
            return Err("PERMISSION_REQUIRED");
        }
        _ => None,
    };
    let mcp = protected.as_ref().map(|(bundle, _)| bundle).or(mcp);
    let servers = mcp
        .map(|p| p.configure(agent, &mut flags, project))
        .unwrap_or_else(|| json!([]));
    if let Some(dir) = &inputs.dir {
        if agent != "codex" {
            flags.extend([
                "--add-dir".into(),
                dir.path().to_string_lossy().into_owned(),
            ]);
        }
    }
    let child::AgentChild {
        stdin,
        stdout,
        mut stderr,
        mut guard,
    } = child::spawn_command(cmd, &flags, cwd).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "CLI_MISSING"
        } else {
            "CLI_START"
        }
    })?;
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    });
    let mut link = Link {
        stdin: Some(stdin),
        stdout: BufReader::new(stdout),
        remaining: 16 * 1024 * 1024,
        acp: agent == "anti",
        session: None,
        selected: protected
            .as_ref()
            .map(|(bundle, _)| bundle.0.iter().map(|p| p.name.clone()).collect())
            .unwrap_or_default(),
        options,
        servers,
        images: inputs
            .paths
            .iter()
            .filter(|(_, mime)| mime.starts_with("image/"))
            .map(|(path, _)| json!({"type":"localImage","path":path}))
            .collect(),
    };
    let watchdog = link.options.watchdog.clone();
    let run = async {
        let answer = link.turn(agent, cwd, write, prompt, stream).await?;
        if agent == "claude" && !guard.leader().await.map_err(|_| "CLI_EXIT")?.success() {
            return Err("CLI_EXIT");
        }
        Ok(answer)
    };
    let configured = std::env::var("QUORUM_TURN_TIMEOUT")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HABLYU_TURN_TIMEOUT").ok());
    let result = tokio::select! {
        biased;
        _=stop.changed()=>Err("STOPPED"),
        result=timeout(turn_timeout(configured.as_deref()),run)=>result.unwrap_or(Err("TIMEOUT")),
        _=async {
            if let Some(watch) = watchdog {
                watch.silent_interruption().await
            } else {
                std::future::pending::<()>().await
            }
        }=>Err("SILENT_STALL"),
    };
    drop(link);
    guard.stop().await.map_err(|_| "CLEANUP")?;
    result
}

pub fn command(agent: &str) -> Result<Command> {
    let mut cmd = Command::new(crate::tools::locate(program(agent)?)?);
    cmd.env("PATH", crate::tools::cli_path());
    for (name, _) in std::env::vars_os() {
        let k = name.to_string_lossy();
        if k.starts_with("QUORUM_") || k.starts_with("HABLYU_") {
            cmd.env_remove(name);
        }
    }
    Ok(cmd)
}

#[cfg(test)]
mod transport_tests {
    use super::*;
    #[test]
    fn acp_denial_cancels_ambiguous_or_persistent_options() {
        for options in [
            json!([{"kind":"reject_once","optionId":"x"},{"kind":"allow_once","optionId":"x"}]),
            json!([{"kind":"reject_always","optionId":"x"}]),
            json!([{"kind":"reject_once","optionId":""}]),
            Value::Null,
        ] {
            let row = json!({"id":7,"params":{"options":options}});
            assert_eq!(
                acp_denial(&row),
                json!({"id":7,"result":{"outcome":{"outcome":"cancelled"}}})
            );
        }
    }
    #[test]
    fn bounded_utf16_stream_and_timeout() {
        let mut answer = String::new();
        let mut n = 4;
        for text in ["가", "😀", "😎", "끝"] {
            append_answer(&mut answer, &mut n, text);
        }
        assert_eq!(answer, "가😀");
        assert_eq!(n, 0);
        for value in [None, Some("0"), Some("nan"), Some("2147483648")] {
            assert_eq!(turn_timeout(value), Duration::from_secs(7200));
        }
        assert_eq!(turn_timeout(Some("1500")), Duration::from_millis(1500));
    }
    #[test]
    fn read_only_never_enables_an_approved_shell() {
        let permit = Options {
            full_access: true,
            test_shell: true,
            ..Default::default()
        };
        assert_eq!(
            args("claude", false, &permit),
            args("claude", false, &Options::default())
        );
        let flags = args("claude", true, &permit);
        assert!(flags.contains(&"bypassPermissions"));
        assert!(flags.iter().any(|s| s.ends_with(",Bash")));
    }
}
