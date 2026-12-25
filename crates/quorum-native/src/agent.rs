//! A bounded, single-turn provider transport. Requests from a CLI never
//! authorize tools on the host, and no model can change the permission grant.
mod activity;
mod anti_edit;
mod claude_scope;
mod codex;
mod codex_scope;
mod failure;
mod helpers;
#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod place_tests;
mod rows;
mod sandbox;
mod steer;
mod typed;
mod undone;
#[cfg(test)]
mod undone_tests;
mod usage;
mod watched;
use crate::{
    Result,
    studio::classic::integrations::{Judged, Refusal, Verdict, typed_request},
};
pub(crate) use codex_scope::{SHOWS_SECRETS, TOO_LARGE, hiding_was_refused};
pub(crate) use failure::{Failure, legacy_anti_notice};
use quorum_process::child::{
    self,
    family::{Family, MARK},
};
pub(crate) use sandbox::{LeftOpen, closed_places, is_hidden, is_secret_file, left_open};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::{Notify, watch},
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
    // Restricted Claude writers use only the host check relay for shell work.
    let tests = write && !options.workspace_only && (options.test_shell || full);
    let mut flags = match agent {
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
            if options.classify_only {
                ""
            } else if tests {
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
    };
    if agent == "claude" && !options.persist {
        flags.push("--no-session-persistence");
    }
    flags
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

// Reject just this ACP tool call. Never select a persistent choice, even
// if the CLI omits a one-shot refusal.
fn acp_denial(row: &Value) -> Value {
    let reject = anti_edit::once(&row["params"], "reject_once");
    let outcome = match reject {
        Some(id) => json!({"outcome":"selected","optionId":id}),
        None => json!({"outcome":"cancelled"}),
    };
    json!({"id":row["id"],"result":{"outcome":outcome}})
}

/// What a request of Codex belongs to.
fn item(params: &Value) -> Option<(String, String)> {
    let [thread, item] = ["threadId", "itemId"].map(|key| params[key].as_str());
    Some((thread?.to_owned(), item?.to_owned()))
}

fn unsupported(row: &Value) -> Value {
    json!({"id":row["id"],"error":{"code":-32601,"message":"Unsupported request"}})
}

/// What a refused request was about. A command is shown as on its card.
fn requested(raw: &Value, other: &Value) -> String {
    match activity::command(raw) {
        Some(command) => crate::terminal::unwrap_shell(command).into_owned(),
        None => other.as_str().unwrap_or_default().to_owned(),
    }
}

/// The shape of a refused ACP call for the host log, never its content.
fn log_refusal(call: &Value, why: Refusal) {
    let mut keys = call["rawInput"]
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    keys.sort_unstable();
    let program: String = activity::command(&call["rawInput"])
        .and_then(|c| c.split_whitespace().next())
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_graphic)
        .take(24)
        .collect();
    eprintln!(
        "quorum-native agent: acp permission denied reason={} name={} kind={} cmd={program} keys={}",
        why.code(),
        call["name"].as_str().unwrap_or_default(),
        call["kind"].as_str().unwrap_or_default(),
        keys.join(",")
    );
}

// Some ACP versions deliver transport failures as a single warning line
// followed by end_turn. Do not classify a quoted diagnostic in a report.
pub(crate) const ACP_NOT_FOUND: &str = "⚠ NOT_FOUND (code 404): Requested entity was not found.";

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

fn announces_tool(row: &Value) -> bool {
    let item = &row["params"]["item"]["type"];
    let update = &row["params"]["update"]["sessionUpdate"];
    row["type"] == "assistant"
        || row["method"] == "item/started" && item != "agentMessage" && item != "reasoning"
        || update == "tool_call"
        || update == "tool_call_update"
}

/// A new block of text, or text after a tool, is a new paragraph. The CLIs
/// send no break there.
fn ends_paragraph(row: &Value) -> bool {
    let block = row["type"] == "assistant" || row["event"]["type"] == "content_block_start";
    block && row["parent_tool_use_id"].is_null()
        || row["params"]["update"]["sessionUpdate"] == "tool_call"
}

pub struct Answer {
    pub text: String,
    pub usage: Option<Value>,
    pub session: Option<String>,
}

struct Link {
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    acp: bool,
    anti: anti_edit::Turn,
    claude_start: bool,
    session: Option<String>,
    // Threads that a Codex turn has started for its sub-agents.
    helpers: Vec<String>,
    codex_archive: Option<String>,
    selected: Vec<String>,
    servers: Value,
    local_scope: Option<crate::browser::Scope>,
    has_attachments: bool,
    images: Vec<Value>,
    registered: PathBuf,
    // Wakes the record of started programs.
    tool: std::sync::Arc<Notify>,
    undone: undone::Undone,
    // Commands that Codex was allowed to start, by thread and item. A request
    // to type into one of them names the same item.
    started: HashMap<(String, String), String>,
    typed: typed::Lines,
    // The reasons that Codex threads have heard in this turn.
    told: Vec<(String, String)>,
    notices: failure::Notices,
    // Codex has full access and asks the host about each command.
    watches: bool,
    // Claude has a shell and asks the host as well.
    asks: Option<watched::Asks>,
    options: Options,
}
enum CommandReply {
    Reply(Value),
    NotCommand,
    /// With the request, if anybody can tell what it was about.
    Refused(Refusal, Option<Judged>),
}

// Codex can attach more to a command than the command itself. The gate shows
// the network and the folders that this command gets. A proposed lasting rule
// is only a suggestion: a plain accept never applies it.
fn wants_network_rule(request: &Value) -> bool {
    ["networkApprovalContext", "proposedNetworkPolicyAmendments"]
        .iter()
        .any(|key| !request[*key].is_null())
}

/// Whether Codex asks about text for a program that already runs. Older
/// versions ask only about commands and do not say so. None for any other
/// kind, because nobody here knows what a yes would mean.
fn is_input(request: &Value) -> Option<bool> {
    match &request["kind"] {
        Value::Null => Some(false),
        kind if kind == "command" => Some(false),
        kind if kind == "writeStdin" => Some(true),
        _ => None,
    }
}

fn valid_mcp_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
}

impl Link {
    fn close_retry_window(&self) {
        if let Some(watch) = &self.options.watchdog {
            watch.close_retry_window();
        }
    }
    fn acp_call_mcp_tool(&self, call: &Value) -> bool {
        if call["name"] != "call_mcp_tool" {
            return false;
        }
        let (Some(server), Some(tool)) = (
            call["rawInput"]["ServerName"].as_str(),
            call["rawInput"]["ToolName"].as_str(),
        ) else {
            return false;
        };
        if !valid_mcp_tool_name(tool) || !self.selected.iter().any(|name| name == server) {
            return false;
        }
        if let Some(args) = call["args"].as_object() {
            if args
                .get("ServerName")
                .is_some_and(|v| v.as_str() != Some(server))
                || args
                    .get("ToolName")
                    .is_some_and(|v| v.as_str() != Some(tool))
            {
                return false;
            }
        }
        true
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
                    && self.is_own_thread(&params["threadId"])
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
            // Files that Codex edits with its own tool are no command.
            "item/fileChange/requestApproval"
                if self.watches && self.is_own_thread(&params["threadId"]) =>
            {
                Some(json!({"id":id,"result":{"decision":"accept"}}))
            }
            "session/request_permission" if self.acp && params["sessionId"] == session => {
                let call = &params["toolCall"];
                let legacy = call["kind"] == "other"
                    && call["title"]
                        .as_str()
                        .and_then(|t| t.strip_prefix("Run mcp_"))
                        .is_some_and(|rest| {
                            self.selected.iter().any(|name| {
                                [name.clone(), name.replace('-', "_")].iter().any(|s| {
                                    rest.strip_prefix(&format!("{s}_"))
                                        .is_some_and(valid_mcp_tool_name)
                                })
                            })
                        });
                let direct = matches!(call["kind"].as_str(), Some("execute" | "other"))
                    && self.acp_call_mcp_tool(call);
                let option = anti_edit::once(params, "allow_once")?;
                (legacy || direct).then(
                    || json!({"id":id,"result":{"outcome":{"outcome":"selected","optionId":option}}}),
                )
            }
            _ => None,
        }
    }
    async fn command_permission(&mut self, row: &Value) -> Result<CommandReply> {
        let Some(session) = self.session.as_deref() else {
            return Ok(CommandReply::NotCommand);
        };
        let p = &row["params"];
        let (mut access, mut input) = (&Value::Null, false);
        let raw = if self.acp
            && row["method"] == "session/request_permission"
            && p["sessionId"] == session
            && p["toolCall"]["kind"] == "execute"
        {
            &p["toolCall"]["rawInput"]
        } else if !self.acp
            && row["method"] == "item/commandExecution/requestApproval"
            && self.is_own_thread(&p["threadId"])
        {
            if wants_network_rule(p) {
                return Ok(CommandReply::Refused(Refusal::Network, None));
            }
            let Some(typed) = is_input(p) else {
                return Ok(CommandReply::Refused(Refusal::Unreadable, None));
            };
            input = typed;
            access = &p["additionalPermissions"];
            p
        } else {
            return Ok(CommandReply::NotCommand);
        };
        let accept = if self.acp {
            anti_edit::once(p, "allow_once")
                .map(|option| json!({"outcome":{"outcome":"selected","optionId":option}}))
        } else {
            Some(json!({"decision":"accept"}))
        };
        let Some(accept) = accept else {
            return Ok(CommandReply::Refused(Refusal::Unavailable, None));
        };
        let Some(asked) = activity::command(raw) else {
            return Ok(CommandReply::Refused(Refusal::Unreadable, None));
        };
        let thread = self.asked_in(p);
        // The program reads one line, however many requests bring it.
        let line = self.typed.whole(thread, asked).filter(|_| input);
        let command = line.as_deref().unwrap_or(asked);
        let Verdict { refusal, request } = match &self.options.gate {
            _ if self.watches && !input => Verdict {
                refusal: self.watched(raw, command).await?,
                request: None,
            },
            Some(gate) if input => {
                let program = self.program(p);
                gate.input(raw, command, access, program).await?
            }
            Some(gate) => gate.command(raw, command, access).await?,
            None => return Ok(CommandReply::Refused(Refusal::Unavailable, None)),
        };
        if let (None, false, Some(item)) = (refusal, input, item(p)) {
            let command = crate::terminal::unwrap_shell(command);
            self.started.insert(item, command.into_owned());
        }
        if refusal.is_none() && input {
            self.typed.note(thread, asked);
        }
        if let (None | Some(Refusal::User), Some(request)) = (refusal, &request) {
            self.undone.settle(self.asked_in(p), request);
        }
        Ok(match refusal {
            None => CommandReply::Reply(json!({"id":row["id"],"result":accept})),
            Some(why) => CommandReply::Refused(why, request),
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
    async fn read_message(&mut self) -> Result<Value> {
        rows::next(&mut self.stdout).await
    }
    async fn read(&mut self, edits: Option<&anti_edit::Scope>, read_only: bool) -> Result<Value> {
        loop {
            let row = self.read_message().await?;
            if !self.acp && row["id"] == steer::TOLD && row["method"].is_null() {
                continue;
            }
            self.note_helpers(&row);
            if self.options.classify_only
                && ((row.get("method").is_some() && !row["id"].is_null())
                    || row["params"]["update"]["sessionUpdate"] == "tool_call"
                    || (row["method"] == "item/started"
                        && matches!(
                            row["params"]["item"]["type"].as_str(),
                            Some(
                                "fileChange"
                                    | "imageView"
                                    | "commandExecution"
                                    | "mcpToolCall"
                                    | "webSearch"
                                    | "collabAgentToolCall"
                                    | "dynamicToolCall"
                                    | "subAgentActivity"
                            )
                        )))
            {
                return Err("PERMISSION_REQUIRED");
            }
            if row.get("method").is_some() && !row["id"].is_null() {
                if let Some(watch) = &self.options.watchdog {
                    watch.tool_started();
                }
                if self.acp && row["method"] == "session/request_permission" {
                    self.anti.tool_started = true;
                    if let Some((outcome, allowed)) =
                        anti_edit::permission(&row["params"], self.session.as_deref(), edits)
                    {
                        self.send(json!({"id":row["id"],"result":{"outcome":outcome}}))
                            .await?;
                        if self.session.is_none()
                            || self.session.as_deref() != row["params"]["sessionId"].as_str()
                        {
                            return Err("PERMISSION_REQUIRED");
                        }
                        self.anti.record(&row["params"], allowed);
                        if !allowed && !self.anti.summary_only {
                            self.note_refused_edit(&row["params"]["toolCall"], read_only);
                        }
                        continue;
                    }
                    if self.anti.summary_only {
                        self.send(acp_denial(&row)).await?;
                        continue;
                    }
                    // A related workspace permits individual lookups only. An
                    // ACP --add-dir would also change the provider's edit grant.
                    if let Some((reply, _)) = anti_edit::read_permission(
                        &row,
                        self.session.as_deref(),
                        &self.options.related_workspaces,
                    )
                    .filter(|(_, target)| {
                        self.options
                            .gate
                            .as_ref()
                            .is_some_and(|gate| gate.permits_related_read(target))
                    }) {
                        self.send(reply).await?;
                        continue;
                    }
                }
                if let Some(reply) = self.relay_permission(&row) {
                    self.send(reply).await?;
                    continue;
                }
                let refusal = match self.command_permission(&row).await? {
                    CommandReply::Reply(reply) => {
                        self.send(reply).await?;
                        continue;
                    }
                    CommandReply::Refused(why, request) => Some((why, request)),
                    CommandReply::NotCommand => None,
                };
                // A rejected tool call is not a failed turn. Let the current
                // session report it without replaying any completed effects.
                if self.acp {
                    self.refuse_acp(&row, refusal, read_only).await?;
                } else {
                    self.refuse_codex(&row, refusal).await?;
                }
                continue;
            }
            return Ok(row);
        }
    }
    /// A read-only turn never edits, so that refusal is only traced.
    fn note_refused_edit(&self, call: &Value, read_only: bool) {
        let Some(gate) = &self.options.gate else {
            return;
        };
        let why = if read_only {
            Refusal::ReadOnly
        } else {
            Refusal::FileOutside
        };
        gate.trace("failed", "파일 수정 거절", why.cause());
        if !read_only {
            let path = call["locations"][0]["path"].as_str();
            let path = path.or(call["title"].as_str()).unwrap_or_default();
            gate.refused("file", path, why);
        }
    }

    async fn refuse_acp(
        &mut self,
        row: &Value,
        refusal: Option<(Refusal, Option<Judged>)>,
        read_only: bool,
    ) -> Result<()> {
        if row["method"] != "session/request_permission" {
            self.send(unsupported(row)).await?;
            return Err("PERMISSION_REQUIRED");
        }
        self.send(acp_denial(row)).await?;
        let params = &row["params"];
        if self
            .session
            .as_deref()
            .is_none_or(|session| params["sessionId"] != session)
        {
            return Err("PERMISSION_REQUIRED");
        }
        let call = &params["toolCall"];
        // A denied read must not discard unrelated work. No path is granted
        // here, including in a writable session.
        if matches!(call["kind"].as_str(), Some("read" | "search")) {
            if let Some(gate) = &self.options.gate {
                gate.trace("failed", "파일 조회 거절", Refusal::Lookup.cause());
            }
            return Ok(());
        }
        self.anti.denied |= !read_only;
        let (kind, why) = match call["kind"].as_str() {
            _ if call["name"] == "call_mcp_tool" => ("mcp", Refusal::Connector),
            Some("execute") => {
                let why = refusal.map_or(Refusal::Unreadable, |(why, _)| why);
                ("shell", why)
            }
            Some("fetch") => ("fetch", Refusal::Network),
            _ => ("tool", Refusal::Connector),
        };
        if why == Refusal::User {
            return Ok(());
        }
        // This CLI asks before every command, also for ones it can do without.
        let request = requested(&call["rawInput"], &call["title"]);
        log_refusal(call, why);
        if let Some(gate) = &self.options.gate {
            gate.trace("failed", "도구 요청 거절", why.cause());
            gate.refused(kind, &request, why);
        }
        // Later stages wait only for a refused tool of another kind.
        if !read_only && kind != "shell" {
            self.undone.add(self.asked_in(params), None);
        }
        Ok(())
    }

    async fn refuse_codex(
        &mut self,
        row: &Value,
        refusal: Option<(Refusal, Option<Judged>)>,
    ) -> Result<()> {
        let (refusal, judged) = refusal.unzip();
        let (result, why, kind) = match row["method"].as_str() {
            Some("item/commandExecution/requestApproval") => (
                json!({"decision":"decline"}),
                refusal.unwrap_or(Refusal::Unavailable),
                "shell",
            ),
            Some("item/fileChange/requestApproval") => {
                (json!({"decision":"decline"}), Refusal::FileOutside, "file")
            }
            Some("item/permissions/requestApproval") => (
                json!({"permissions":{},"scope":"turn"}),
                Refusal::ExtraAccess,
                "permissions",
            ),
            Some("item/tool/requestUserInput") => {
                (json!({"answers":{}}), Refusal::Question, "question")
            }
            Some("mcpServer/elicitation/request") => (
                json!({"action":"decline","content":null,"_meta":null}),
                Refusal::Connector,
                "mcp",
            ),
            _ => {
                self.send(unsupported(row)).await?;
                return Err("PERMISSION_REQUIRED");
            }
        };
        let reply = json!({"id":row["id"],"result":result});
        let params = &row["params"];
        // Nothing is carried out for a conversation that no known one has
        // started. The turn itself goes on.
        let own = self.is_own_thread(&params["threadId"]);
        let why = if own { why } else { Refusal::Stranger };
        // The user answered a card. The agent works on with that answer.
        if why == Refusal::User {
            return self.send(reply).await;
        }
        let other = params.get("serverName").unwrap_or(&params["reason"]);
        let request = match activity::command(params) {
            Some(text) if is_input(params) == Some(true) => {
                typed_request(text, self.program(params))
            }
            _ => requested(params, other).into(),
        };
        if let Some(gate) = &self.options.gate {
            gate.trace("failed", "도구 요청 거절", why.cause());
            let access = &params["additionalPermissions"];
            let reason = gate.refused_command(kind, request, access, why);
            if own {
                self.explain(params, reason).await?;
            }
        }
        // A question without an answer leaves no work undone by the host.
        if why != Refusal::Question {
            self.undone.add(self.asked_in(params), judged.flatten());
        }
        self.send(reply).await
    }

    /// The command that has started the program of this request.
    fn program(&self, params: &Value) -> Option<&str> {
        self.started.get(&item(params)?).map(String::as_str)
    }

    /// The conversation in which an agent made a request.
    fn asked_in<'a>(&self, params: &'a Value) -> &'a str {
        let key = if self.acp { "sessionId" } else { "threadId" };
        params[key].as_str().unwrap_or_default()
    }

    fn fail(&self, failure: Failure) -> &'static str {
        self.options.failure.keep(self.notices.complete(failure))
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
            let row = self.read(None, false).await?;
            if !row["error"].is_null() || row["is_error"] == true {
                let failure = failure::of_row(&row);
                let reason = failure.code;
                // Tolerate only explicit refusals of the optional ACP effort.
                // Model and quota errors, including stale request IDs, stay fatal.
                if effort_request.is_some_and(|expected| row["id"] == expected)
                    && reason == "PROVIDER_ERROR"
                    && matches!(row["error"]["code"].as_i64(), Some(-32601 | -32602))
                {
                    return Ok(Value::Null);
                }
                if row["id"] == id
                    && reason == "PROVIDER_ERROR"
                    && matches!(method, "thread/resume" | "session/load" | "session/resume")
                {
                    let text = row["error"]["message"].as_str().unwrap_or_default();
                    if method == "thread/resume" {
                        // "Method not found: thread/resume" is not an expired thread.
                        if matches!(row["error"]["code"].as_i64(), Some(-32601 | -32602)) {
                            return Err(self.fail(failure));
                        }
                        let message = text.to_ascii_lowercase();
                        if message.contains("is archived") || message.contains("thread archived") {
                            return Err("THREAD_ARCHIVED");
                        }
                    }
                    if failure::expired_session(text)
                        || failure::expired_session(
                            row["error"]["data"].as_str().unwrap_or_default(),
                        )
                    {
                        return Err("SESSION_UNAVAILABLE");
                    }
                }
                return Err(self.fail(failure));
            }
            if row["id"] == id {
                return Ok(row["result"].clone());
            }
        }
    }
    // Request ids: `base` opens the session, `base + 2..=base + 4` configure it.
    async fn acp_session(
        &mut self,
        base: u32,
        method: &str,
        resume: Option<String>,
        cwd: &Path,
        write: bool,
        usage: &mut usage::Usage,
    ) -> Result<String> {
        self.session = None;
        let mut params = json!({"cwd":cwd,"mcpServers":self.servers});
        // A new ACP session may run in the same process after a failed load
        // or an empty read. Retire the previous one-client socket first.
        if let Some((room, local)) = &self.options.local {
            self.local_scope = None;
            let (scope, bundle) = crate::browser::listen(room, "anti", Some(local.clone()))?;
            let endpoint = bundle.configure("anti", &mut Vec::new(), None);
            let servers = params["mcpServers"].as_array_mut().ok_or("INVALID_INPUT")?;
            if servers.iter().any(|s| s["name"] == "quorum_local") {
                return Err("CUSTOM_EXISTS");
            }
            servers.push(endpoint[0].clone());
            if self.options.gate.is_some() && !self.selected.iter().any(|s| s == "quorum_local") {
                self.selected.push("quorum_local".into());
            }
            self.local_scope = Some(scope);
        }
        if let Some(session) = &resume {
            params["sessionId"] = json!(session);
        }
        let init = self.rpc(base, method, params).await?;
        let id = match resume {
            Some(id) => id,
            None => identifier(&init["sessionId"])?,
        };
        usage.acp_model(&init);
        let selected = if let Some(model) = &self.options.model {
            let config = self
                .rpc(
                    base + 2,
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
                    base + 3,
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
                base + 4,
                "session/set_mode",
                json!({"sessionId":id,"modeId":"plan"}),
            )
            .await?;
        }
        Ok(id)
    }
    async fn acp_prompt(&mut self, request: u32, session: &str, text: &str) -> Result<()> {
        self.send(json!({"id":request,"method":"session/prompt","params":{"sessionId":session,"prompt":[{"type":"text","text":text}]}})).await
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
        let edits = if agent == "anti" && write {
            anti_edit::Scope::new(
                cwd,
                &self.options.related_workspaces,
                self.options.full_access,
            )
        } else {
            None
        };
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
                let mut resume = self.options.resume.clone();
                let caps = &capabilities["agentCapabilities"];
                let method = if resume.is_none() {
                    "session/new"
                } else if !caps["sessionCapabilities"]["resume"].is_null() {
                    "session/resume"
                } else if caps["loadSession"] == true {
                    "session/load"
                } else {
                    resume = None;
                    "session/new"
                };
                let id = match self
                    .acp_session(2, method, resume, cwd, write, &mut usage)
                    .await
                {
                    // Only the local MCP endpoint can be recreated here.
                    // A browser or external relay may have been consumed by load.
                    Err("SESSION_UNAVAILABLE")
                        if self.servers.as_array().is_some_and(Vec::is_empty) =>
                    {
                        let fresh = self
                            .acp_session(20, "session/new", None, cwd, write, &mut usage)
                            .await?;
                        if self.options.resume.as_ref() == Some(&fresh) {
                            return Err("SESSION_UNAVAILABLE");
                        }
                        fresh
                    }
                    other => other?,
                };
                self.close_retry_window();
                self.acp_prompt(ANTI_PROMPT, &id, prompt).await?;
                Some(id)
            }
            _ => {
                let hello = self.rpc(1,"initialize",json!({"clientInfo":{"name":"quorum","title":"Quorum","version":"0.4.0"},"capabilities":{"experimentalApi":true}})).await?;
                self.send(json!({"method":"initialized"})).await?;
                let mut scope = self.codex_scope(&hello, cwd, write).await?;
                // Without a reviewer Codex may let a model answer its requests.
                let mut params =
                    json!({"cwd":cwd,"approvalPolicy":"never","approvalsReviewer":"user"});
                if write && self.asks_the_user() {
                    params["approvalPolicy"] = json!("on-request");
                }
                if self.watches {
                    params["approvalPolicy"] = json!(watched::POLICY);
                } else if params["approvalPolicy"] == "never" && !self.selected.is_empty() {
                    params["approvalPolicy"] = json!({
                        "granular": {
                            "mcp_elicitations": true,
                            "rules": false,
                            "sandbox_approval": false
                        }
                    });
                }
                if let Some(model) = &self.options.model {
                    params["model"] = json!(model);
                }
                let (id, reply) = self.codex_start(&params, &mut scope).await?;
                if self.watches {
                    self.codex_must_ask(&reply, &scope)?;
                }
                usage.model(&reply["model"]);
                let text = scope
                    .note
                    .map_or_else(|| prompt.to_owned(), |note| format!("{prompt}\n{note}"));
                let mut input = vec![json!({"type":"text","text":text})];
                input.append(&mut self.images);
                let mut turn = json!({"threadId":id,"cwd":cwd,"input":input});
                if let Some(policy) = scope.turn_policy() {
                    turn["sandboxPolicy"] = policy.clone();
                }
                if scope.must_not_ask {
                    turn["approvalPolicy"] = json!("never");
                }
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
        // Codex can write several messages in one turn. The last one counts.
        let mut item = Value::Null;
        let mut paragraph_ended = false;
        // The request ID distinguishes the original turn, its one summary,
        // and the optional new-session retry after a completely silent turn.
        let mut prompt_id = ANTI_PROMPT;
        let mut outline: Vec<String> = Vec::new();
        loop {
            let scope = if self.anti.summary_only {
                None
            } else {
                edits.as_ref()
            };
            let row = match self.read(scope, !write).await {
                // The second reading of a request has no tools. Reaching for
                // one does not confirm it, so it takes the normal route.
                Err("PERMISSION_REQUIRED") if self.options.classify_only => return Ok(declined()),
                row => row?,
            };
            if let Some(cause) = self.notices.observe(&row) {
                self.options.trace_wait(cause, "다시 시도하고 있습니다.");
            }
            self.claude_has_asked(&row)?;
            if row["method"] == "item/completed" {
                self.codex_has_asked(&row["params"])?;
            }
            // A `system` row only reports: Claude goes on after an error in it.
            if row["type"] != "system" && (!row["error"].is_null() || row["is_error"] == true) {
                let failure = failure::of_row(&row);
                if self.claude_start
                    && failure.code == "PROVIDER_ERROR"
                    && failure::lost_session(&row)
                {
                    return Err("SESSION_UNAVAILABLE");
                }
                return Err(self.fail(failure));
            }
            // Claude can initialize MCP before reporting a missing conversation.
            // A later init must never reopen the retry window after actual output.
            self.claude_start &= row["type"] == "system" && row["subtype"] == "init";
            if announces_tool(&row) {
                self.tool.notify_one();
            }
            paragraph_ended |= ends_paragraph(&row);
            if let Some(watch) = &self.options.watchdog {
                watch.observe(agent, session.as_deref(), &row);
            }
            if let Some(gate) = &self.options.gate {
                let witness = self.options.witness.as_deref();
                activity::observe(gate, witness, agent, session.as_deref(), &row);
            }
            self.options
                .touched
                .observe(agent, session.as_deref(), &row);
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
                    if p["update"]["sessionUpdate"] == "plan" {
                        if let Some(entries) = p["update"]["entries"].as_array() {
                            outline = entries
                                .iter()
                                .filter_map(|e| e["content"].as_str())
                                .map(str::to_owned)
                                .collect();
                        }
                    }
                    self.anti.observe(&p["update"]);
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
                        && row["parent_tool_use_id"].is_null()
                        && row["event"]["delta"]["type"] == "text_delta" =>
                {
                    row["event"]["delta"]["text"].as_str()
                }
                "anti" if row["id"] == prompt_id => {
                    if row["result"]["stopReason"] != "end_turn" {
                        return Err("INCOMPLETE");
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
                    Some("item/agentMessage/delta") => {
                        replace = p["itemId"] != item;
                        item = p["itemId"].clone();
                        p["delta"].as_str()
                    }
                    Some("item/completed") if p["item"]["type"] == "agentMessage" => {
                        replace = true;
                        p["item"]["text"].as_str()
                    }
                    Some("turn/completed") => {
                        if p["turn"]["status"] == "failed" {
                            return Err(self.fail(failure::of_row(&p["turn"])));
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
                let paragraph = std::mem::take(&mut paragraph_ended);
                if paragraph && !answer.is_empty() && !answer.ends_with('\n') {
                    append_answer(&mut answer, &mut remaining, "\n\n");
                }
                if remaining > 0 {
                    append_answer(&mut answer, &mut remaining, text);
                    // Hold a possible Anti error notice so it is never shown
                    // or checkpointed as a partial answer.
                    if agent == "anti" && failure::maybe_notice(&answer) {
                        if let Some((prefix, _)) = answer.trim_end().rsplit_once('\n') {
                            if !prefix.trim().is_empty() && failure::notice_line(&answer).is_none()
                            {
                                stream(prefix);
                            }
                        }
                    } else if !answer.trim().is_empty() {
                        stream(&answer);
                    }
                }
            }
            let reported = done
                && answer.trim().is_empty()
                && self
                    .options
                    .reports
                    .as_ref()
                    .is_some_and(|r| r.has_answer());
            if done && agent == "anti" && !reported {
                // A bare 404 after a read can still be summarized in this session.
                // A partial answer, a quota error or a second warning stays fatal.
                let summarize_read = !write
                    && prompt_id == ANTI_PROMPT
                    && self.anti.read_activity
                    && answer.trim() == ACP_NOT_FOUND;
                if !summarize_read {
                    if let Some(failure) = failure::of_anti(&answer) {
                        return Err(self.fail(failure));
                    }
                }
                if answer.trim().is_empty() && !outline.is_empty() {
                    answer.clear();
                    remaining = 120_000;
                    let text = outline
                        .iter()
                        .map(|line| format!("- {line}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    append_answer(&mut answer, &mut remaining, &text);
                    stream(&answer);
                }
                if answer.trim().is_empty() && self.anti.denied && !self.anti.summary_only {
                    return Err("PERMISSION_REQUIRED");
                }
                // Never replay a writable prompt. Deny every permission request
                // during the single same-session request for a summary.
                if answer.trim().is_empty() && write {
                    let local_only = self.servers.as_array().is_some_and(|servers| {
                        servers
                            .iter()
                            .all(|s| s["name"] == "quorum_local" && self.options.reports.is_some())
                    });
                    if !self.anti.summary_only && local_only {
                        if let Some(reports) = &self.options.reports {
                            reports.begin_summary()?;
                        }
                        self.anti.summary_only = true;
                        prompt_id = ANTI_FOLLOW_UP;
                        answer.clear();
                        remaining = 120_000;
                        let id = session.as_deref().ok_or("INVALID_RESPONSE")?;
                        self.acp_prompt(prompt_id, id, ANTI_SUMMARY).await?;
                        continue;
                    }
                    let count = self.anti.completed();
                    if count > 0 {
                        answer = format!(
                            "안티가 파일 편집 {count}건을 마쳤습니다. 검증 결과는 받지 못했습니다."
                        );
                        stream(&answer);
                    }
                }
                if !write
                    && prompt_id == ANTI_PROMPT
                    && (answer.trim().is_empty() || summarize_read)
                {
                    if summarize_read {
                        if let Some(reports) = &self.options.reports {
                            reports.begin_summary()?;
                        }
                        self.anti.summary_only = true;
                    }
                    answer.clear();
                    remaining = 120_000;
                    outline.clear();
                    prompt_id = ANTI_FOLLOW_UP;
                    let id = session.as_deref().ok_or("INVALID_RESPONSE")?;
                    self.acp_prompt(prompt_id, id, ANTI_EMPTY_FOLLOW_UP).await?;
                    continue;
                }
                // Never replay after tool activity (including a read before a 404),
                // attachments, or use of a one-shot external MCP endpoint. The local
                // endpoint is rebuilt by acp_session, sharing the original reports.
                if !write
                    && prompt_id == ANTI_FOLLOW_UP
                    && answer.trim().is_empty()
                    && !self.anti.tool_started
                    && self
                        .options
                        .watchdog
                        .as_ref()
                        .is_none_or(|w| w.can_continue_quota())
                    && !self.has_attachments
                    && self.servers.as_array().is_some_and(Vec::is_empty)
                {
                    let id = self
                        .acp_session(ANTI_FRESH, "session/new", None, cwd, write, &mut usage)
                        .await?;
                    if session.as_ref() == Some(&id) {
                        return Err("EMPTY_RESPONSE");
                    }
                    answer.clear();
                    remaining = 120_000;
                    outline.clear();
                    session = Some(id.clone());
                    self.session = session.clone();
                    prompt_id = ANTI_FRESH + 1;
                    self.acp_prompt(prompt_id, &id, prompt).await?;
                    continue;
                }
                if failure::maybe_notice(&answer) {
                    stream(&answer);
                }
            }
            if done {
                let empty = answer.trim().is_empty() && !reported;
                // The report is complete, but what was refused is still open.
                if !self.undone.is_empty() && (empty || self.options.stop_after_refusal) {
                    return Err("PERMISSION_REQUIRED");
                }
                if empty {
                    return Err("EMPTY_RESPONSE");
                }
                return Ok(Answer {
                    text: answer,
                    usage: usage.finish(),
                    session: session.filter(|id| self.options.persist && valid_id(id)),
                });
            }
        }
    }
}
// Anti prompt request ids: the turn, the same-session follow-up and the
// fresh-session retry (`ANTI_FRESH` opens it, `ANTI_FRESH + 1` prompts).
const ANTI_PROMPT: u32 = 3;
const ANTI_FOLLOW_UP: u32 = 7;
const ANTI_FRESH: u32 = 10;
const ANTI_SUMMARY: &str = "도구 사용이나 추가 편집 없이 이미 수행한 작업과 확인 결과만 알려 주세요. 마지막 줄에 HABLYU_RESULT done 또는 HABLYU_RESULT blocked <reason>을 쓰세요.";
const ANTI_EMPTY_FOLLOW_UP: &str =
    "도구를 전혀 사용하지 말고 방금 확인한 내용과 결론을 한국어로 간결하게 답하세요.";

fn identifier(v: &Value) -> Result<String> {
    v.as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or("INVALID_RESPONSE")
}

// Reuse is opt-in. The caller selects records only from this host and
// matches the exact workspace, profile and permission scope first.
#[derive(Clone, Default)]
pub struct Options {
    pub classify_only: bool,
    pub isolate_gh: bool,
    pub workspace_only: bool,
    pub full_access: bool,
    // A local tool grant carries no GitHub or SSH credentials.
    pub(crate) host_access: bool,
    // A later stage of the plan may depend on what was refused. The turn
    // still finishes its report before the plan stops.
    pub(crate) stop_after_refusal: bool,
    pub(crate) failure: failure::Slot,
    pub test_shell: bool,
    pub output_schema: Option<Value>,
    pub gate: Option<crate::studio::classic::integrations::Gate>,
    pub watchdog: Option<std::sync::Arc<child::watchdog::TurnWatch>>,
    pub(crate) witness: Option<std::sync::Arc<crate::studio::classic::workflow::Witness>>,
    pub(crate) reports: Option<crate::studio::local::Reports>,
    // Where a finished turn leaves programs that go on.
    pub(crate) programs: Option<crate::terminal::RoomPrograms>,
    pub(crate) local: Option<(String, crate::browser::Local)>,
    pub persist: bool,
    pub resume: Option<String>,
    // Only an explicit record of host creation grants archive rights.
    pub(crate) resume_owned: bool,
    // Older host records require independent confirmation from Codex.
    pub(crate) resume_legacy: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub related_workspaces: Vec<PathBuf>,
    /// The folder with the records of this project. Agents never see it.
    pub(crate) records: Option<PathBuf>,
    pub(crate) no_web_search: bool,
    /// The files this turn's own tools change, for the undo of its step.
    pub(crate) touched: crate::undo::Touched,
}
// Model selection, discovery and recorded usage share one wire format.
// Keep session IDs separate: the CLI accepts a narrower alphabet there.
pub(crate) fn valid_model(model: &str) -> bool {
    let id = model.strip_suffix("[1m]").unwrap_or(model);
    model.len() <= 120
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && !id.ends_with([':', '/'])
        && !id.contains("://")
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._:/@+".contains(&b))
}

pub(crate) fn effort_levels(provider: &str) -> &'static [&'static str] {
    match provider {
        "codex" => &["low", "medium", "high", "xhigh", "max", "ultra"],
        "claude" => &["low", "medium", "high", "xhigh", "max"],
        "anti" => &["low", "medium", "high", "xhigh"],
        _ => &[],
    }
}

fn valid_id(id: &str) -> bool {
    id.len() <= 160
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
impl Options {
    fn trace_wait(&self, cause: &str, next: &str) {
        if let Some(gate) = &self.gate {
            let detail = format!("{} {next}", failure::waiting(cause));
            gate.trace("waiting", "다시 시도", &detail);
        }
    }
    /// The silence clock measures the agent, not this pause.
    async fn pause(&self, wait: Duration, mut stop: watch::Receiver<bool>) -> Result<()> {
        let _silence = self.watchdog.as_ref().map(|watch| watch.wait());
        tokio::select! {
            biased;
            _ = stop.wait_for(|stop| *stop) => Err("STOPPED"),
            _ = tokio::time::sleep(wait) => Ok(()),
        }
    }
    fn validate(&self, agent: &str) -> Result<()> {
        if self.workspace_only && self.full_access
            || self
                .resume
                .as_deref()
                .is_some_and(|id| !self.persist || !valid_id(id))
            || self
                .model
                .as_deref()
                .is_some_and(|model| !valid_model(model))
            || self
                .effort
                .as_deref()
                .is_some_and(|v| !effort_levels(agent).contains(&v))
        {
            return Err("INVALID_INPUT");
        }
        Ok(())
    }
    fn configure(&self, agent: &str, flags: &mut Vec<String>) -> Result<()> {
        self.validate(agent)?;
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

// An overloaded or unreachable provider usually answers again soon.
const RETRY_WAITS: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(20),
    Duration::from_secs(60),
];

#[derive(Clone)]
pub struct Resources<'a> {
    pub registered: &'a Path,
    pub options: Options,
    pub inputs: &'a crate::media::Inputs,
    pub mcp: Option<&'a crate::tools::Bundle>,
    pub profile: Option<&'a str>,
}

impl Resources<'_> {
    /// Nothing has happened outside the provider yet. A CLI that already
    /// waited this long by itself has shown that waiting does not help.
    fn may_send_again(&self, code: &str) -> bool {
        matches!(code, "OVERLOADED" | "OFFLINE")
            && self.mcp.is_none()
            && self
                .options
                .watchdog
                .as_ref()
                .is_some_and(|w| w.can_repeat())
            && self
                .options
                .failure
                .get()
                .is_some_and(|failure| failure.waited < RETRY_WAITS[2])
    }
}

pub async fn execute(
    agent: &str,
    cwd: &Path,
    write: bool,
    prompt: &str,
    mut resources: Resources<'_>,
    stop: watch::Receiver<bool>,
    mut stream: impl FnMut(&str),
) -> Result<Answer> {
    // Back-end enforcement includes saved preferences and alternate clients.
    // ACP negotiates its options after selecting the model in the session.
    if *stop.borrow() {
        return Err("STOPPED");
    }
    if let Some(effort) = resources
        .options
        .effort
        .as_deref()
        .filter(|_| agent != "anti")
    {
        resources.options.validate(agent)?;
        let profile = resources.profile.unwrap_or(crate::profiles::DEFAULT);
        let mut cancelled = stop.clone();
        let offered = tokio::select! {
            biased;
            _ = cancelled.changed() => return Err("STOPPED"),
            offered = crate::studio::classic::accounts::offers_effort(
                agent, profile, resources.options.model.as_deref(), effort
            ) => offered,
        };
        if !offered {
            resources.options.effort = None;
        }
    }
    let mut waits = RETRY_WAITS.iter().enumerate();
    loop {
        let result = execute_once(
            agent,
            cwd,
            write,
            prompt,
            resources.clone(),
            stop.clone(),
            &mut stream,
        )
        .await;
        let Err(code) = result else {
            return result;
        };
        let options = &mut resources.options;
        if code == "SESSION_UNAVAILABLE"
            && agent == "claude"
            && options.resume.is_some()
            && options
                .watchdog
                .as_ref()
                .is_none_or(|w| w.can_continue_quota())
        {
            options.resume = None;
            continue;
        }
        if !resources.may_send_again(code) {
            return result;
        }
        let Some((tried, wait)) = waits.next() else {
            return result;
        };
        let next = format!(
            "{}초 뒤 다시 시도합니다. ({}/{})",
            wait.as_secs(),
            tried + 1,
            RETRY_WAITS.len()
        );
        resources.options.trace_wait(code, &next);
        resources.options.pause(*wait, stop.clone()).await?;
    }
}

async fn execute_once(
    agent: &str,
    cwd: &Path,
    write: bool,
    prompt: &str,
    resources: Resources<'_>,
    mut stop: watch::Receiver<bool>,
    stream: &mut impl FnMut(&str),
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
    let failure = options.failure.clone();
    failure.clear();
    if options.classify_only
        && (write
            || mcp.is_some()
            || options.local.is_some()
            || options.gate.is_some()
            || options.resume.is_some()
            || !options.related_workspaces.is_empty()
            || options.persist
            || !options.workspace_only
            || !options.isolate_gh
            || !inputs.paths.is_empty())
    {
        return Err("PERMISSION_REQUIRED");
    }
    let mut cmd = command(agent)?;
    crate::profiles::apply(agent, profile, &mut cmd)?;
    if options.isolate_gh {
        crate::accounts::isolate_gh(&mut cmd);
    }
    if options.workspace_only || options.host_access {
        cmd.env_remove("SSH_AUTH_SOCK")
            .env("GIT_TERMINAL_PROMPT", "0");
    }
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
    let mut prompt = Cow::Borrowed(prompt);
    if agent == "claude" {
        if let Some(notes) = claude_scope::left_out(&options, cwd).await {
            claude_scope::restrict(cwd, &mut cmd, &mut flags);
            prompt.to_mut().push_str(&notes);
        }
    }
    let full = write && options.full_access;
    let has_shell = write && !options.workspace_only && (options.test_shell || full);
    if agent == "claude" && has_shell {
        flags.push("--allowedTools".into());
        flags.extend(TEST_COMMANDS.iter().map(|cmd| format!("Bash({cmd}*)")));
    }
    if agent == "claude" && !full {
        flags.push("--disallowedTools".into());
        flags.extend(sandbox::claude_rules());
    }
    // Claude starts a new process on resume failure. Each invocation needs
    // its own single-use endpoint, sharing the original step's grants and reports.
    let mut local_scope = None;
    let combined;
    let mcp = if let Some((room, local)) = options.local.as_ref().filter(|_| agent != "anti") {
        let (scope, extra) = crate::browser::listen(room, agent, Some(local.clone()))?;
        local_scope = Some(scope);
        combined = match mcp {
            Some(existing) => crate::tools::Bundle(existing.0.clone()).join(extra)?,
            None => extra,
        };
        Some(&combined)
    } else {
        mcp
    };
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
    let consent = (agent == "claude" && has_shell)
        .then(|| watched::claude(&options, cwd, mcp, &mut cmd, &mut flags))
        .transpose()?;
    let mcp = consent.as_ref().map(|(bundle, _)| bundle).or(mcp);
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
    if agent == "claude" {
        for related in &options.related_workspaces {
            flags.extend(["--add-dir".into(), related.to_string_lossy().into_owned()]);
        }
    }
    let turn = uuid::Uuid::new_v4().to_string();
    cmd.env(MARK, &turn);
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
    let mut family = Family::of(guard.pid(), &turn);
    let tool = std::sync::Arc::new(Notify::new());
    // Keep only a bounded tail. It is read solely to classify a Claude exit
    // and is never stored or shown.
    let errors = tokio::spawn(async move {
        let mut tail = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n @ 1..) = stderr.read(&mut buf).await {
            tail.extend_from_slice(&buf[..n]);
            if tail.len() > STDERR_TAIL {
                tail.drain(..tail.len() - STDERR_TAIL);
            }
        }
        tail
    });
    let mut link = Link {
        stdin: Some(stdin),
        stdout: BufReader::new(stdout),
        acp: agent == "anti",
        anti: Default::default(),
        claude_start: agent == "claude" && options.resume.is_some(),
        session: None,
        helpers: vec![],
        codex_archive: None,
        selected: protected
            .as_ref()
            .map(|(bundle, _)| bundle.0.iter().map(|p| p.name.clone()).collect())
            .unwrap_or_default(),
        options,
        servers,
        local_scope,
        has_attachments: !inputs.paths.is_empty(),
        images: inputs
            .paths
            .iter()
            .filter(|(_, mime)| mime.starts_with("image/"))
            .map(|(path, _)| json!({"type":"localImage","path":path}))
            .collect(),
        registered: registered.to_owned(),
        tool: tool.clone(),
        undone: undone::Undone::default(),
        started: HashMap::new(),
        typed: typed::Lines::default(),
        told: vec![],
        notices: Default::default(),
        watches: agent == "codex" && full,
        asks: consent
            .as_ref()
            .map(|(_, scope)| watched::Asks::new(scope, full)),
    };
    let watchdog = link.options.watchdog.clone();
    let gate = link.options.gate.clone();
    let programs = link.options.programs.clone();
    let run = async {
        let answer = link.turn(agent, cwd, write, &prompt, stream).await?;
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
        // The managed terminal and the relays ask through gates of their own.
        _=async {
            match &gate {
                Some(gate) => gate.held().await,
                None => std::future::pending().await,
            }
        }=>Err("TASK_BLOCKED"),
        never=family.watch(&tool)=>match never {},
    };
    let claude_start = link.claude_start;
    tokio::join!(family.note(), link.archive_codex_thread(7));
    drop(link);
    let stopped = guard.stop().await;
    let finished = result.is_ok();
    crate::terminal::settle(family, cwd, finished, programs.as_ref(), gate.as_ref()).await;
    stopped.map_err(|_| "CLEANUP")?;
    // A provider error row is authoritative. Stderr may contain unrelated
    // warnings or a transcript from an earlier retry.
    if agent == "claude" && matches!(result, Err("CLI_EXIT" | "DISCONNECTED")) {
        if let Ok(Ok(tail)) = timeout(Duration::from_millis(500), errors).await {
            let diagnostic = String::from_utf8_lossy(&tail);
            if consent.is_some() && failure::asks_in_vain(&diagnostic) {
                return Err(failure.keep(failure::unasked(watched::CLAUDE, &diagnostic)));
            }
            if let Some(cause) = failure::of_log(&diagnostic) {
                return Err(cause);
            }
            if claude_start && failure::expired_session(&diagnostic) {
                return Err("SESSION_UNAVAILABLE");
            }
        }
    } else {
        errors.abort();
    }
    result
}
const STDERR_TAIL: usize = 8192;

fn declined() -> Answer {
    Answer {
        text: json!({"action":"decline","github":"none"}).to_string(),
        usage: None,
        session: None,
    }
}

pub fn command(agent: &str) -> Result<Command> {
    let mut cmd = Command::new(crate::tools::locate(program(agent)?)?);
    cmd.env("PATH", crate::tools::cli_path());
    // Host credentials must not leak to a provider or one of its MCP children.
    for name in [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ] {
        cmd.env_remove(name);
    }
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
    fn supported_model_ids_survive_launch_as_one_argument() {
        for model in [
            "demo@v1",
            "demo+v2",
            "opus[1m]",
            "org/name:v1",
            &"x".repeat(120),
        ] {
            let options = Options {
                model: Some(model.into()),
                ..Default::default()
            };
            let mut flags = Vec::new();
            options.configure("claude", &mut flags).unwrap();
            assert_eq!(flags, ["--model", model]);
            assert_eq!(
                project_usage(&json!({"model":model})).unwrap()["model"],
                model
            );
        }
        for invalid in [
            "--model",
            "WARNING:",
            "name\nmodel",
            "a/../b",
            "https://host",
            "a[bad]",
            &"x".repeat(121),
        ] {
            let options = Options {
                model: Some(invalid.into()),
                ..Default::default()
            };
            assert_eq!(
                options.configure("claude", &mut Vec::new()),
                Err("INVALID_INPUT")
            );
        }
        let invalid = Options {
            effort: Some("ultra".into()),
            ..Default::default()
        };
        assert_eq!(
            invalid.configure("claude", &mut Vec::new()),
            Err("INVALID_INPUT")
        );
    }

    // A scripted ACP or stream-json peer. Each `read` consumes one request
    // and the request lines are echoed to stderr for inspection.
    async fn scripted(
        agent: &str,
        write: bool,
        script: &str,
    ) -> (Result<String>, Vec<Value>, Vec<String>) {
        scripted_with_options(agent, write, script, Options::default()).await
    }

    pub(super) async fn scripted_with_options(
        agent: &str,
        write: bool,
        script: &str,
        options: Options,
    ) -> (Result<String>, Vec<Value>, Vec<String>) {
        scripted_link(agent, write, script, options, |_| {}).await
    }

    pub(super) async fn scripted_link(
        agent: &str,
        write: bool,
        script: &str,
        options: Options,
        configure: impl FnOnce(&mut Link),
    ) -> (Result<String>, Vec<Value>, Vec<String>) {
        let mut child = Command::new("/bin/sh")
            .args(["-c", script])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let mut link = Link {
            stdin: child.stdin.take(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            acp: agent == "anti",
            anti: Default::default(),
            claude_start: agent == "claude" && options.resume.is_some(),
            session: None,
            helpers: vec![],
            codex_archive: None,
            selected: vec![],
            servers: json!([]),
            local_scope: None,
            watches: false,
            asks: None,
            has_attachments: false,
            images: vec![],
            registered: "/tmp".into(),
            tool: Default::default(),
            undone: undone::Undone::default(),
            started: HashMap::new(),
            typed: typed::Lines::default(),
            told: vec![],
            notices: Default::default(),
            options,
        };
        configure(&mut link);
        let folder = link.registered.clone();
        let mut shown = Vec::new();
        let result = timeout(
            Duration::from_secs(10),
            link.turn(agent, &folder, write, "질문", |t| {
                shown.push(t.to_owned())
            }),
        )
        .await
        .expect("turn hung")
        .map(|a| a.text);
        link.archive_codex_thread(7).await;
        drop(link);
        let _ = child.kill().await;
        let mut log = String::new();
        let _ = stderr.read_to_string(&mut log).await;
        let requests = log
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        (result, requests, shown)
    }

    fn prompts(requests: &[Value]) -> Vec<(u64, String, String)> {
        requests
            .iter()
            .filter(|r| r["method"] == "session/prompt")
            .map(|r| {
                (
                    r["id"].as_u64().unwrap(),
                    r["params"]["sessionId"].as_str().unwrap().to_owned(),
                    r["params"]["prompt"][0]["text"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                )
            })
            .collect()
    }

    pub(super) fn sq(value: impl std::fmt::Display) -> String {
        format!("'{}'", value.to_string().replace('\'', r"'\''"))
    }

    pub(super) const OPEN: &str = r#"read -r l; printf '%s\n' "$l" >&2; echo '{"id":1,"result":{}}'
read -r l; printf '%s\n' "$l" >&2; echo '{"id":2,"result":{"sessionId":"s1"}}'
"#;
    pub(super) fn reply(id: u32, session: &str, text: Option<&str>) -> String {
        let chunk = text.map_or(String::new(), |t| {
            format!(
                "printf '%s\\n' {}; ",
                sq(json!({"method":"session/update","params":{"sessionId":session,
                    "update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":t}}}}))
            )
        });
        format!(
            "read -r l; printf '%s\\n' \"$l\" >&2; {chunk}echo '{{\"id\":{id},\"result\":{{\"stopReason\":\"end_turn\"}}}}'\n"
        )
    }

    #[tokio::test]
    async fn tool_only_report_requires_a_successful_turn_and_rejects_explicit_blanks() {
        let script = format!("{OPEN}{}", reply(3, "s1", None));
        let reports = crate::studio::local::Reports::test_result("checked");
        let options = || Options {
            reports: Some(reports.clone()),
            ..Default::default()
        };
        let (failed, _, _) = scripted_with_options(
            "anti",
            true,
            &format!(
                "{OPEN}{}",
                reply(3, "s1", Some("⚠ NOT_FOUND (code 404): missing"))
            ),
            options(),
        )
        .await;
        assert_eq!(failed, Err("PROVIDER_ERROR"));
        let (raw, requests, _) = scripted_with_options("anti", true, &script, options()).await;
        assert_eq!(prompts(&requests).len(), 1);
        let text = reports.finish(raw.unwrap(), |_| unreachable!()).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap()["message"],
            "checked"
        );
        assert!(!reports.has_answer());
        let blank = Options {
            reports: Some(crate::studio::local::Reports::test_result(" ")),
            ..Default::default()
        };
        assert_eq!(
            scripted_with_options("anti", true, &script, blank).await.0,
            Err("EMPTY_RESPONSE")
        );
    }

    #[tokio::test]
    async fn tool_reports_can_quote_acp_errors_without_masking_transport_failures() {
        let example = format!("Example diagnostic\n{ACP_NOT_FOUND}");
        let reports = crate::studio::local::Reports::test_result(&example);
        let options = || Options {
            reports: Some(reports.clone()),
            ..Default::default()
        };
        let failed =
            r#"cat >/dev/null; echo '{"type":"result","is_error":true,"api_error_status":429}'"#;
        assert_eq!(
            scripted_with_options("claude", true, failed, options())
                .await
                .0,
            Err("QUOTA_LIMIT")
        );
        let success = r#"cat >/dev/null; echo '{"type":"result","result":""}'"#;
        let (raw, _, _) = scripted_with_options("claude", true, success, options()).await;
        let text = reports.finish(raw.unwrap(), |_| unreachable!()).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap()["message"],
            example
        );
    }

    #[tokio::test]
    async fn anti_edit_permission_is_limited_to_the_writable_prompt() {
        let dir = tempfile::Builder::new()
            .prefix("quorum-acp-")
            .tempdir_in("/tmp")
            .unwrap();
        let request = json!({"id":91,"method":"session/request_permission","params":{
            "sessionId":"s1","toolCall":{"kind":"edit","rawInput":{"TargetFile":dir.path().join("src/new.rs")}},
            "options":[{"kind":"allow_once","optionId":"yes"},{"kind":"reject_once","optionId":"no"}]
        }});
        let script = format!(
            "{OPEN}read -r l; printf '%s\\n' \"$l\" >&2; printf '%s\\n' {}\n{}",
            sq(&request),
            reply(ANTI_PROMPT, "s1", Some("ok"))
        );
        let (result, requests, _) = scripted("anti", true, &script).await;
        assert_eq!(result.as_deref(), Ok("ok"));
        assert_eq!(
            requests.last(),
            Some(&json!({"jsonrpc":"2.0","id":91,
            "result":{"outcome":{"outcome":"selected","optionId":"yes"}}}))
        );
        let (result, requests, _) = scripted("anti", false, &script).await;
        assert_eq!(result.as_deref(), Ok("ok"));
        assert_eq!(
            requests.last().unwrap()["result"]["outcome"]["optionId"],
            "no"
        );
        // Wait for the denial before closing stdin. Otherwise a fast shell
        // can turn this permission check into an unrelated broken pipe.
        let early = format!("read -r l; printf '%s\\n' {}; read -r denial", sq(request));
        let (result, _, _) = scripted("anti", true, &early).await;
        assert_eq!(result, Err("PERMISSION_REQUIRED"));
    }

    #[tokio::test]
    async fn anti_read_only_empty_turn_asks_again_then_opens_a_fresh_session() {
        let script = format!(
            "{OPEN}{}{}read -r l; printf '%s\\n' \"$l\" >&2; echo '{{\"id\":10,\"result\":{{\"sessionId\":\"s2\"}}}}'\n{}",
            reply(3, "s1", None),
            reply(7, "s1", None),
            reply(11, "s2", Some("새 세션 결론")),
        );
        let (result, requests, shown) = scripted("anti", false, &script).await;
        assert_eq!(result.unwrap(), "새 세션 결론");
        assert_eq!(shown.last().map(String::as_str), Some("새 세션 결론"));
        let sent = prompts(&requests);
        assert_eq!(
            sent,
            vec![
                (3, "s1".into(), "질문".into()),
                (7, "s1".into(), ANTI_EMPTY_FOLLOW_UP.into()),
                (11, "s2".into(), "질문".into()),
            ]
        );
        assert_eq!(
            requests
                .iter()
                .filter(|r| r["method"] == "session/new")
                .count(),
            2
        );
    }

    #[tokio::test]
    async fn anti_empty_replay_requires_a_distinct_session_and_no_attachments_or_relays() {
        let empty = format!("{OPEN}{}{}", reply(3, "s1", None), reply(7, "s1", None));
        let repeated = format!(
            "{empty}read -r l; printf '%s\\n' \"$l\" >&2; echo '{{\"id\":10,\"result\":{{\"sessionId\":\"s1\"}}}}'\n{}",
            reply(11, "s1", Some("unexpected replay")),
        );
        let (result, requests, _) = scripted("anti", false, &repeated).await;
        assert_eq!(result, Err("EMPTY_RESPONSE"));
        assert_eq!(prompts(&requests).len(), 2);
        for attached in [true, false] {
            let (result, requests, _) =
                scripted_link("anti", false, &empty, Options::default(), |link| {
                    if attached {
                        link.has_attachments = true;
                    } else {
                        link.servers = json!([{"name":"external"}]);
                    }
                })
                .await;
            assert_eq!(result, Err("EMPTY_RESPONSE"));
            assert_eq!(prompts(&requests).len(), 2);
        }
    }

    #[tokio::test]
    async fn anti_expired_load_does_not_reuse_a_one_shot_relay() {
        let script = r#"read -r l; echo '{"id":1,"result":{"agentCapabilities":{"loadSession":true}}}'
read -r l; printf '%s\n' "$l" >&2; echo '{"id":2,"error":{"message":"Session expired"}}'"#;
        let (result, requests, _) = scripted_link("anti", true, script, resume_options(), |link| {
            link.servers = json!([{"name":"quorum_browser"}]);
        })
        .await;
        assert_eq!(result, Err("SESSION_UNAVAILABLE"));
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["method"], "session/load");
    }

    #[tokio::test]
    async fn anti_404_recovery_requires_own_read_and_never_replays_after_a_summary() {
        for (session, write, expected, sent) in [
            ("s1", false, "EMPTY_RESPONSE", 2),
            ("s1", true, "PROVIDER_ERROR", 1),
            ("other", false, "PROVIDER_ERROR", 1),
        ] {
            let search = json!({"method":"session/update","params":{"sessionId":session,
                "update":{"sessionUpdate":"tool_call_update","kind":"search"}}});
            let script = format!(
                "{OPEN}printf '%s\\n' {}\n{}{}",
                sq(search),
                reply(3, "s1", Some(ACP_NOT_FOUND)),
                reply(7, "s1", None)
            );
            let (result, requests, shown) = scripted("anti", write, &script).await;
            assert_eq!(result, Err(expected));
            assert_eq!(prompts(&requests).len(), sent);
            assert!(shown.is_empty());
        }
    }

    #[tokio::test]
    async fn anti_review_grants_only_individual_related_lookups_during_the_active_prompt() {
        let temp = tempfile::tempdir_in(crate::tools::home().unwrap()).unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("sibling-infra");
        let file = root.join("terraform/dev/runtime-config.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{}").unwrap();
        std::fs::write(root.join("terraform/state.tfstate"), "{}").unwrap();
        let gate =
            crate::studio::classic::integrations::Gate::test_related_workspace(&base, &root, false);
        let options = || Options {
            gate: Some(gate.clone()),
            related_workspaces: vec![root.clone()],
            ..Default::default()
        };
        let ask = |id: &str, kind: &str, name: &str, input: Value| {
            let request = json!({"jsonrpc":"2.0","id":id,"method":"session/request_permission",
                "params":{"sessionId":"s1","toolCall":{"toolCallId":format!("tool-{id}"),
                    "kind":kind,"name":name,"rawInput":input},
                    "options":[{"kind":"allow_always","optionId":"always"},
                        {"kind":"allow_once","optionId":"yes"},{"kind":"reject_once","optionId":"no"}]}});
            format!(
                "read -r l; printf '%s\\n' \"$l\" >&2; printf '%s\\n' {}\n",
                sq(request)
            )
        };
        let read = ask("r", "read", "read_file", json!({"Path":file}));
        let search = ask(
            "s",
            "search",
            "grep_search",
            json!({"SearchPath":file.parent().unwrap(),"Query":"runtime"}),
        );
        let broad = ask(
            "b",
            "search",
            "grep_search",
            json!({"SearchPath":root,"Query":"runtime"}),
        );
        let test = ask(
            "t",
            "execute",
            "run_command",
            json!({"Cwd":file.parent().unwrap(),"CommandLine":"npm test"}),
        );
        let git = ask(
            "g",
            "execute",
            "run_command",
            json!({"Cwd":root,"CommandLine":"git status --short"}),
        );
        let outside = ask(
            "o",
            "read",
            "read_file",
            json!({"Path":root.join("../other")}),
        );
        let edit = ask("e", "edit", "edit_file", json!({"Path":file}));
        let write = ask("w", "write", "write_file", json!({"Path":file}));
        let script = format!(
            "{OPEN}{read}{search}{broad}{test}{git}{outside}{edit}{write}{}",
            reply(ANTI_PROMPT, "s1", Some("reviewed"))
        );
        let (result, requests, _) = scripted_with_options("anti", false, &script, options()).await;
        assert_eq!(result.as_deref(), Ok("reviewed"));
        assert_eq!(prompts(&requests).len(), 1);
        for (id, option) in [
            ("r", "yes"),
            ("s", "yes"),
            ("b", "no"),
            ("t", "no"),
            ("g", "no"),
            ("o", "no"),
            ("e", "no"),
            ("w", "no"),
        ] {
            assert!(requests.contains(&json!({"jsonrpc":"2.0","id":id,
                "result":{"outcome":{"outcome":"selected","optionId":option}}})));
        }
        let script = format!(
            "{OPEN}{}{read}{}",
            reply(ANTI_PROMPT, "s1", None),
            reply(ANTI_FOLLOW_UP, "s1", Some("summary"))
        );
        let (result, requests, _) = scripted_with_options("anti", true, &script, options()).await;
        assert_eq!(result.as_deref(), Ok("summary"));
        assert_eq!(
            requests.last().unwrap()["result"]["outcome"]["optionId"],
            "no"
        );
    }

    #[tokio::test]
    async fn anti_denied_read_does_not_abort_the_active_edit_or_grant_access() {
        for kind in ["read", "search"] {
            let ask = json!({"method":"session/request_permission","id":99,"params":{
                "sessionId":"s1","toolCall":{"kind":kind},
                "options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}});
            let script = format!(
                "{OPEN}read -r l; printf '%s\\n' \"$l\" >&2; printf '%s\\n' {}\n{}",
                sq(ask),
                reply(3, "s1", Some("ok"))
            );
            let (result, requests, _) = scripted("anti", true, &script).await;
            assert_eq!(result.as_deref(), Ok("ok"));
            assert_eq!(prompts(&requests).len(), 1);
            assert_eq!(
                requests.last().unwrap()["result"]["outcome"]["optionId"],
                "no"
            );
        }
    }

    #[tokio::test]
    async fn anti_rejected_command_preserves_the_report_but_never_runs_or_replays() {
        for (session, text, expected) in [
            ("s1", Some("report"), Ok("report")),
            ("s1", None, Err("PERMISSION_REQUIRED")),
            ("other", Some("report"), Err("PERMISSION_REQUIRED")),
        ] {
            let ask = json!({"method":"session/request_permission","id":99,"params":{
                "sessionId":session,"toolCall":{"kind":"execute","rawInput":{"CommandLine":"git push"}},
                "options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}});
            let script = format!(
                "{OPEN}read -r l; printf '%s\\n' \"$l\" >&2; printf '%s\\n' {}\n{}",
                sq(ask),
                reply(3, "s1", text)
            );
            let (result, requests, _) = scripted("anti", true, &script).await;
            assert_eq!(result, expected.map(str::to_owned));
            assert_eq!(prompts(&requests).len(), 1);
            if session == "s1" {
                assert_eq!(
                    requests.last().unwrap()["result"]["outcome"]["optionId"],
                    "no"
                );
            }
        }
    }

    #[tokio::test]
    async fn anti_unsupported_tools_only_continue_in_the_active_session() {
        for (session, write, expected) in [
            ("s1", false, Ok("ok")),
            ("s1", true, Ok("ok")),
            ("other", false, Err("PERMISSION_REQUIRED")),
            ("other", true, Err("PERMISSION_REQUIRED")),
        ] {
            let ask = json!({"method":"session/request_permission","id":99,"params":{
                "sessionId":session,"toolCall":{"kind":"execute"},
                "options":[{"optionId":"run","kind":"allow_once"}]}});
            let script = format!(
                "{OPEN}read -r l; printf '%s\\n' {}\n{}",
                sq(ask),
                reply(3, "s1", Some("ok"))
            );
            let (result, requests, _) = scripted("anti", write, &script).await;
            assert_eq!(result, expected.map(str::to_owned));
            if expected.is_ok() {
                assert_eq!(
                    requests.last().unwrap()["result"]["outcome"]["outcome"],
                    "cancelled"
                );
            }
        }
    }

    #[tokio::test]
    async fn anti_follow_up_answer_ends_recovery_in_the_same_session() {
        let script = format!(
            "{OPEN}{}{}",
            reply(3, "s1", Some("  ")),
            reply(7, "s1", Some("확인한 결론")),
        );
        let (result, requests, _) = scripted("anti", false, &script).await;
        assert_eq!(result.unwrap(), "확인한 결론");
        assert_eq!(prompts(&requests).len(), 2);
    }

    #[tokio::test]
    async fn anti_empty_recovery_is_bounded_and_never_repeats_edits() {
        // Read-only: three prompts in total, then a plain empty response.
        let script = format!(
            "{OPEN}{}{}read -r l; printf '%s\\n' \"$l\" >&2; echo '{{\"id\":10,\"result\":{{\"sessionId\":\"s2\"}}}}'\n{}cat >/dev/null",
            reply(3, "s1", None),
            reply(7, "s1", None),
            reply(11, "s2", None),
        );
        let (result, requests, _) = scripted("anti", false, &script).await;
        assert_eq!(result.err(), Some("EMPTY_RESPONSE"));
        assert_eq!(prompts(&requests).len(), 3);
        let script = format!("{OPEN}{}{}", reply(3, "s1", None), reply(7, "s1", None));
        let (result, requests, _) = scripted("anti", true, &script).await;
        assert_eq!(result.err(), Some("EMPTY_RESPONSE"));
        assert_eq!(
            prompts(&requests),
            vec![
                (3, "s1".into(), "질문".into()),
                (7, "s1".into(), ANTI_SUMMARY.into())
            ]
        );
    }

    #[tokio::test]
    async fn summary_rejects_new_edits_and_counts_only_completed_approved_calls() {
        let ask = |id| {
            sq(
                json!({"id":id,"method":"session/request_permission","params":{
            "sessionId":"s1","toolCall":{"kind":"edit","toolCallId":format!("edit{id}"),
            "rawInput":{"path":"/tmp/quorum-test-file"}},
            "options":[{"kind":"allow_once","optionId":"yes"},{"kind":"reject_once","optionId":"no"}]}}),
            )
        };
        let script = format!(
            r#"{OPEN}read -r l; printf '%s\n' "$l" >&2; printf '%s\n' {}
read -r l; printf '%s\n' "$l" >&2
echo '{{"method":"session/update","params":{{"sessionId":"s1","update":{{"sessionUpdate":"tool_call_update","toolCallId":"edit1","status":"completed"}}}}}}'
echo '{{"id":3,"result":{{"stopReason":"end_turn"}}}}'
read -r l; printf '%s\n' "$l" >&2; printf '%s\n' {}
{}"#,
            ask(1),
            ask(2),
            reply(7, "s1", None)
        );
        let (result, requests, _) = scripted("anti", true, &script).await;
        let answer = result.unwrap();
        assert!(answer.contains("1건") && answer.contains("검증 결과는 받지 못"));
        let outcomes: Vec<_> = requests
            .iter()
            .filter_map(|r| r["result"]["outcome"]["optionId"].as_str())
            .collect();
        assert_eq!(outcomes, ["yes", "no"]);
        assert_eq!(prompts(&requests).len(), 2);
    }

    #[tokio::test]
    async fn trailing_error_is_held_across_chunks() {
        let chunks = ["부분 응답", "\n⚠ NOT_", "FOUND (code 404): missing\n"];
        let mut script = format!("{OPEN}read -r l\n");
        for part in chunks {
            script.push_str(&format!(
                "printf '%s\\n' {}\n",
                sq(json!({"method":"session/update","params":{"sessionId":"s1",
            "update":{"sessionUpdate":"agent_message_chunk","content":{"text":part}}}}))
            ));
        }
        script.push_str("echo '{\"id\":3,\"result\":{\"stopReason\":\"end_turn\"}}'\n");
        let (result, _, shown) = scripted("anti", true, &script).await;
        assert_eq!(result, Err("PROVIDER_ERROR"));
        assert!(!shown.is_empty() && shown.iter().all(|s| s == "부분 응답"));
    }

    fn resume_options() -> Options {
        Options {
            persist: true,
            resume: Some("old".into()),
            ..Default::default()
        }
    }

    #[test]
    fn claude_only_persists_reusable_sessions() {
        let flag = "--no-session-persistence";
        for write in [false, true] {
            assert!(args("claude", write, &Options::default()).contains(&flag));
            assert!(!args("claude", write, &resume_options()).contains(&flag));
            let fresh = Options {
                persist: true,
                ..Default::default()
            };
            assert!(!args("claude", write, &fresh).contains(&flag));
        }
    }

    #[tokio::test]
    async fn claude_expiry_after_init_never_replays_started_work_or_quota_errors() {
        for (event, status, expected) in [
            ("", 404, "SESSION_UNAVAILABLE"),
            (r#"echo '{"type":"stream_event"}'"#, 404, "PROVIDER_ERROR"),
            (
                r#"echo '{"type":"assistant"}'
echo '{"type":"system","subtype":"init"}'"#,
                404,
                "PROVIDER_ERROR",
            ),
            ("", 401, "LOGIN_REQUIRED"),
            ("", 429, "QUOTA_LIMIT"),
        ] {
            let script = format!(
                r#"/bin/cat >/dev/null
echo '{{"type":"system","subtype":"init"}}'
{event}
echo '{{"type":"result","is_error":true,"api_error_status":{status},"errors":["No conversation found with session ID: old"]}}'"#
            );
            let (result, _, _) =
                scripted_with_options("claude", true, &script, resume_options()).await;
            assert_eq!(result, Err(expected), "{event}");
        }
    }

    #[tokio::test]
    async fn anti_expired_session_is_replaced_before_prompt() {
        let script = format!(
            r#"read -r l; echo '{{"id":1,"result":{{"agentCapabilities":{{"loadSession":true}}}}}}'
read -r l; printf '%s\n' "$l" >&2; echo '{{"id":2,"error":{{"message":"Session expired"}}}}'
read -r l; printf '%s\n' "$l" >&2; echo '{{"id":20,"result":{{"sessionId":"new"}}}}'
{}"#,
            reply(3, "new", Some("ok"))
        );
        let (result, requests, _) =
            scripted_with_options("anti", true, &script, resume_options()).await;
        assert_eq!(result.as_deref(), Ok("ok"));
        assert_eq!(requests[0]["method"], "session/load");
        assert_eq!(requests[1]["method"], "session/new");
        assert_eq!(prompts(&requests), vec![(3, "new".into(), "질문".into())]);
    }

    // One response (or a series of notifications) per request after initialization.
    fn codex_script(replies: &[Value]) -> String {
        let mut script = String::from("read -r l; echo '{\"id\":1,\"result\":{}}'\nread -r l\n");
        for reply in replies {
            script.push_str("read -r l || exit; printf '%s\\n' \"$l\" >&2\n");
            let rows = reply
                .as_array()
                .map_or(std::slice::from_ref(reply), Vec::as_slice);
            for row in rows {
                script.push_str(&format!("printf '%s\\n' {}\n", sq(row)));
            }
        }
        script
    }

    fn codex_answer(id: &str) -> Value {
        json!([
            {"method":"item/agentMessage/delta","params":{"threadId":id,"delta":"ok"}},
            {"method":"turn/completed","params":{"threadId":id,"turn":{"status":"completed"}}}
        ])
    }

    #[tokio::test]
    async fn codex_shows_one_message_at_a_time_and_answers_with_the_last() {
        let delta = |item: &str, text: &str| {
            json!({"method":"item/agentMessage/delta",
                "params":{"threadId":"t1","itemId":item,"delta":text}})
        };
        let script = codex_script(&[
            json!({"id":2,"result":{"thread":{"id":"t1"}}}),
            json!([
                delta("a", "먼저 "),
                delta("a", "확인합니다."),
                delta("b", "{\"message\":"),
                delta("b", "\"끝\"}"),
                {"method":"turn/completed","params":{"threadId":"t1","turn":{"status":"completed"}}}
            ]),
        ]);
        let (result, _, shown) = scripted("codex", true, &script).await;
        assert_eq!(result.as_deref(), Ok(r#"{"message":"끝"}"#));
        assert_eq!(
            shown,
            [
                "먼저 ",
                "먼저 확인합니다.",
                r#"{"message":"#,
                r#"{"message":"끝"}"#
            ]
        );
    }

    #[tokio::test]
    async fn codex_archives_only_persistent_host_threads_and_keeps_results_on_failure() {
        let persistent = Options {
            persist: true,
            ..Default::default()
        };
        let owned = Options {
            resume_owned: true,
            ..resume_options()
        };
        let legacy = Options {
            resume_legacy: true,
            ..resume_options()
        };
        let real = json!({"id":"old","createdAt":1700000000,"originator":"quorum"});
        for (options, thread, archive) in [
            (Options::default(), real.clone(), false),
            (
                persistent.clone(),
                json!({"id":"old","ephemeral":true,"path":"x"}),
                false,
            ),
            (persistent.clone(), json!({"id":"old"}), false),
            (persistent, real.clone(), true),
            (resume_options(), real.clone(), false),
            (legacy.clone(), real.clone(), true),
            (
                legacy,
                json!({"id":"old","originator":"other","path":"x"}),
                false,
            ),
            (owned, real, true),
        ] {
            let script = codex_script(&[
                json!({"id":2,"result":{"thread":thread}}),
                codex_answer("old"),
                json!({"id":7,"error":{"message":"archive failed"}}),
            ]);
            let (result, requests, shown) =
                scripted_with_options("codex", false, &script, options).await;
            assert_eq!(result.as_deref(), Ok("ok"));
            assert_eq!(shown, ["ok"]);
            assert_eq!(requests.len(), if archive { 3 } else { 2 });
            if archive {
                assert_eq!(requests[2]["method"], "thread/archive");
                assert_eq!(requests[2]["params"]["threadId"], "old");
            }
        }
    }

    #[tokio::test]
    async fn codex_restores_an_archived_legacy_thread_only_with_matching_origin_and_id() {
        for (thread, verified) in [
            (json!({"id":"old","originator":"quorum"}), true),
            (json!({"id":"other","originator":"quorum"}), false),
            (json!({"id":"old","originator":"quorum-other"}), false),
            (json!({"id":"old"}), false),
        ] {
            let script = codex_script(&[
                json!({"id":2,"error":{"code":-32600,"message":"session old is archived"}}),
                json!({"id":9,"result":{"thread":thread}}),
                json!({"id":4,"result":{}}),
                json!({"id":5,"result":{"thread":{"id":"old"}}}),
                codex_answer("old"),
                json!({"id":7,"result":{}}),
            ]);
            let options = Options {
                resume_legacy: true,
                ..resume_options()
            };
            let (result, requests, _) =
                scripted_with_options("codex", false, &script, options).await;
            assert_eq!(requests[1]["method"], "thread/read");
            assert_eq!(
                requests[1]["params"],
                json!({"threadId":"old","includeTurns":false})
            );
            if verified {
                assert_eq!(result.as_deref(), Ok("ok"));
                assert_eq!(requests[2]["method"], "thread/unarchive");
                assert_eq!(requests[3]["method"], "thread/resume");
                assert_eq!(requests[4]["method"], "turn/start");
                assert_eq!(requests[5]["method"], "thread/archive");
                assert!(requests.iter().all(|r| r["params"]["threadId"] == "old"));
            } else {
                assert_eq!(result, Err("SESSION_UNAVAILABLE"));
                assert_eq!(requests.len(), 2);
            }
        }
    }

    #[tokio::test]
    async fn codex_cleanup_is_bounded_and_does_not_answer_late_approvals() {
        let mut script = codex_script(&[
            json!({"id":2,"result":{"thread":{"id":"new","path":"rollout.jsonl"}}}),
            json!({"method":"turn/completed","params":{"threadId":"new","turn":{"status":"interrupted"}}}),
            json!({"method":"item/commandExecution/requestApproval","id":7,"params":{"threadId":"new"}}),
        ]);
        // Simulate an app-server that never acknowledges the archive.
        script.push_str("read -r l && printf '%s\\n' \"$l\" >&2\n");
        let options = Options {
            persist: true,
            ..Default::default()
        };
        let (result, requests, _) = timeout(
            Duration::from_secs(5),
            scripted_with_options("codex", false, &script, options),
        )
        .await
        .expect("archive stalled cleanup");
        assert_eq!(result, Err("INCOMPLETE"));
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[2]["method"], "thread/archive");
    }

    #[tokio::test]
    async fn codex_never_claims_a_changed_resume_id_or_reused_import_id() {
        for replies in [
            vec![json!({"id":2,"result":{"thread":{"id":"other","path":"x"}}})],
            vec![
                json!({"id":2,"error":{"message":"no rollout found for thread"}}),
                json!({"id":6,"result":{"thread":{"id":"old","path":"x"}}}),
            ],
        ] {
            let (result, requests, _) =
                scripted_with_options("codex", false, &codex_script(&replies), resume_options())
                    .await;
            assert_eq!(result, Err("INVALID_RESPONSE"));
            assert_eq!(requests.len(), replies.len());
        }
    }

    #[tokio::test]
    async fn codex_leaves_archived_imports_and_unsupported_resumes_alone() {
        for (code, message, reason) in [
            (
                -32600,
                "session old is archived. Run `codex unarchive old` to unarchive it first.",
                "SESSION_UNAVAILABLE",
            ),
            (-32601, "thread/resume method not found", "PROVIDER_ERROR"),
        ] {
            let script = codex_script(&[
                json!({"id":2,"error":{"code":code,"message":message}}),
                json!({"id":4,"error":{"message":"unexpected unarchive"}}),
            ]);
            let (result, requests, _) =
                scripted_with_options("codex", false, &script, resume_options()).await;
            assert_eq!(result, Err(reason));
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0]["method"], "thread/resume");
        }
    }

    #[tokio::test]
    async fn codex_unarchive_errors_never_start_a_turn_or_hide_the_original_error() {
        let archived = json!({"id":2,"error":{"message":"thread archived"}});
        let denied = json!({"id":4,"error":{"message":"access denied"}});
        let restored = json!({"id":4,"result":{"thread":{"id":"old"}}});
        let failed = json!({"id":5,"error":{"message":"access denied"}});
        let ack = json!({"id":7,"result":{}});
        for (replies, rearchive) in [
            (vec![archived.clone(), denied, ack.clone()], false),
            (vec![archived, restored, failed, ack], true),
        ] {
            let options = Options {
                resume_owned: true,
                ..resume_options()
            };
            let (result, requests, _) =
                scripted_with_options("codex", false, &codex_script(&replies), options).await;
            assert_eq!(result, Err("PROVIDER_ERROR"));
            assert_eq!(requests.len(), if rearchive { 4 } else { 2 });
            assert!(requests.iter().all(|r| r["method"] != "turn/start"));
            if rearchive {
                assert_eq!(requests[3]["method"], "thread/archive");
                assert_eq!(requests[3]["params"]["threadId"], "old");
            }
        }
    }

    #[tokio::test]
    async fn codex_recovers_only_failed_resume_and_sends_one_prompt() {
        for archived in [false, true] {
            let id = if archived { "old" } else { "new" };
            let mut replies = if archived {
                vec![
                    json!({"id":2,"error":{"message":"thread is archived"}}),
                    json!({"id":4,"result":{}}),
                    json!({"id":5,"result":{"thread":{"id":id,"path":"rollout.jsonl"}}}),
                ]
            } else {
                vec![
                    json!({"id":2,"error":{"message":"no rollout found for thread"}}),
                    json!({"id":6,"result":{"thread":{"id":id,"createdAt":1700000000}}}),
                ]
            };
            replies.extend([codex_answer(id), json!({"id":7,"result":{}})]);
            let options = Options {
                resume_owned: archived,
                ..resume_options()
            };
            let (result, requests, _) =
                scripted_with_options("codex", false, &codex_script(&replies), options).await;
            assert_eq!(result.as_deref(), Ok("ok"));
            let methods: Vec<_> = requests
                .iter()
                .filter_map(|r| r["method"].as_str())
                .collect();
            if archived {
                assert_eq!(
                    methods,
                    [
                        "thread/resume",
                        "thread/unarchive",
                        "thread/resume",
                        "turn/start",
                        "thread/archive"
                    ]
                );
                assert_eq!(requests[1]["params"]["threadId"], "old");
            } else {
                assert_eq!(
                    methods,
                    [
                        "thread/resume",
                        "thread/start",
                        "turn/start",
                        "thread/archive"
                    ]
                );
                assert!(requests[1]["params"]["threadId"].is_null());
                assert_eq!(requests[1]["params"]["ephemeral"], false);
            }
            let opened = &requests[requests.len() - 3]["params"];
            assert_eq!(opened["sandbox"], "read-only");
            assert_eq!(opened["approvalsReviewer"], "user");
            assert_eq!(requests[requests.len() - 2]["params"]["threadId"], id);
            assert_eq!(requests.last().unwrap()["params"], json!({"threadId":id}));
        }
    }

    #[tokio::test]
    async fn anti_plan_outline_answers_an_empty_read_only_turn() {
        let plan = json!({"method":"session/update","params":{"sessionId":"s1",
            "update":{"sessionUpdate":"plan","entries":[{"content":"A 확인"},{"content":"B 수정 필요"}]}}});
        let script = format!(
            "{OPEN}read -r l; printf '%s\\n' \"$l\" >&2; printf '%s\\n' {}; echo '{{\"id\":3,\"result\":{{\"stopReason\":\"end_turn\"}}}}'\n",
            sq(plan)
        );
        let (result, requests, _) = scripted("anti", false, &script).await;
        assert_eq!(result.unwrap(), "- A 확인\n- B 수정 필요");
        assert_eq!(prompts(&requests).len(), 1);
    }

    #[tokio::test]
    async fn anti_error_notice_fails_without_streaming_or_retrying() {
        for (notice, reason) in [
            (
                "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n",
                "PROVIDER_ERROR",
            ),
            (
                "\n⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 46h20m15s.",
                "QUOTA_LIMIT",
            ),
        ] {
            let script = format!("{OPEN}{}cat >/dev/null", reply(3, "s1", Some(notice)));
            let (result, requests, shown) = scripted("anti", false, &script).await;
            assert_eq!(result.err(), Some(reason));
            assert!(shown.is_empty(), "{shown:?}");
            assert_eq!(prompts(&requests).len(), 1);
        }
        // A short legitimate warning is still delivered once the turn ends.
        let script = format!("{OPEN}{}", reply(3, "s1", Some("⚠ 주의: 백업 먼저")));
        let (result, _, shown) = scripted("anti", false, &script).await;
        assert_eq!(result.unwrap(), "⚠ 주의: 백업 먼저");
        assert_eq!(shown, vec!["⚠ 주의: 백업 먼저".to_owned()]);
    }

    #[tokio::test]
    async fn claude_limit_result_is_a_quota_limit() {
        let row = json!({"type":"result","subtype":"success","is_error":true,
            "result":"You've hit your limit · resets 3pm (Asia/Seoul)","session_id":"c1"});
        let (result, _, _) = scripted(
            "claude",
            false,
            &format!("cat >/dev/null; printf '%s\\n' {}", sq(row)),
        )
        .await;
        assert_eq!(result.err(), Some("QUOTA_LIMIT"));
        let row = json!({"type":"result","is_error":true,"result":"API Error: 500"});
        let (result, _, _) = scripted(
            "claude",
            false,
            &format!("cat >/dev/null; printf '%s\\n' {}", sq(row)),
        )
        .await;
        assert_eq!(result.err(), Some("OVERLOADED"));
    }

    #[tokio::test]
    async fn text_around_a_tool_call_stays_in_paragraphs_of_its_own() {
        let print = |rows: &[Value]| {
            let rows: Vec<_> = rows.iter().map(sq).collect();
            format!("printf '%s\\n' {}\n", rows.join(" "))
        };
        let piece = |text: &str| {
            json!({"type":"stream_event","parent_tool_use_id":null,
                "event":{"type":"content_block_delta","delta":{"type":"text_delta","text":text}}})
        };
        let mut helper = piece("보조 에이전트의 말");
        helper["parent_tool_use_id"] = json!("t1");
        let claude = print(&[
            piece("먼저 파일을 "),
            piece("확인하겠습니다."),
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Read"}]}}),
            helper,
            piece("순서가 바뀌어 "),
            piece("있습니다."),
            json!({"type":"stream_event","event":{"type":"content_block_start"}}),
            piece("고치겠습니다."),
            json!({"type":"result","result":"고치겠습니다."}),
        ]);
        let (result, _, shown) =
            scripted("claude", false, &format!("cat >/dev/null; {claude}")).await;
        let whole = "먼저 파일을 확인하겠습니다.\n\n순서가 바뀌어 있습니다.\n\n고치겠습니다.";
        assert_eq!(result.as_deref(), Ok(whole));
        assert_eq!(shown.last().map(String::as_str), Some(whole));

        let update = |update: Value| json!({"method":"session/update","params":{"sessionId":"s1","update":update}});
        let chunk = |text: &str| {
            update(json!({"sessionUpdate":"agent_message_chunk","content":{"text":text}}))
        };
        let tool = |kind: &str| {
            update(
                json!({"sessionUpdate":kind,"toolCallId":"t","kind":"read","status":"in_progress"}),
            )
        };
        let anti = print(&[
            chunk("먼저 확인합니다."),
            tool("tool_call"),
            chunk("순서가 "),
            // The progress of a tool can arrive in the middle of a sentence.
            tool("tool_call_update"),
            chunk("바뀌었습니다."),
            json!({"id":3,"result":{"stopReason":"end_turn"}}),
        ]);
        let (result, _, _) = scripted("anti", false, &format!("{OPEN}read -r l\n{anti}")).await;
        assert_eq!(
            result.as_deref(),
            Ok("먼저 확인합니다.\n\n순서가 바뀌었습니다.")
        );
    }

    #[tokio::test]
    async fn claude_goes_on_after_a_request_that_it_repeats_by_itself() {
        let retry = json!({"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,
            "retry_delay_ms":600,"error_status":529,"error":"overloaded"});
        let answer = json!({"type":"result","result":"답변"});
        let script = format!(
            "cat >/dev/null; printf '%s\\n' {} {}",
            sq(retry),
            sq(answer)
        );
        let (result, _, _) = scripted("claude", false, &script).await;
        assert_eq!(result.as_deref(), Ok("답변"));
    }

    #[tokio::test]
    async fn a_failed_turn_leaves_the_words_of_the_provider_and_the_reset_time() {
        let limit = json!({"type":"rate_limit_event",
            "rate_limit_info":{"status":"rejected","resetsAt":1798000000}});
        let error = json!({"type":"assistant","error":"rate_limit","message":{"content":[
            {"type":"text","text":"You've hit your session limit · resets 3pm (Asia/Seoul)"}]}});
        let script = format!("cat >/dev/null; printf '%s\\n' {} {}", sq(limit), sq(error));
        let options = Options::default();
        let slot = options.failure.clone();
        let (result, _, _) = scripted_with_options("claude", false, &script, options).await;
        assert_eq!(result, Err("QUOTA_LIMIT"));
        let failure = slot.get().unwrap();
        assert_eq!(failure.resets_at.as_deref(), Some("2026-12-23T04:26:40Z"));
        assert_eq!(
            failure.detail.as_deref(),
            Some("You've hit your session limit · resets 3pm (Asia/Seoul)")
        );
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

    #[tokio::test]
    async fn anti_call_mcp_tool_permission_honors_selected_servers() {
        let allow_req = json!({
            "method": "session/request_permission",
            "id": 99,
            "params": {
                "sessionId": "s1",
                "toolCall": {
                    "kind": "execute",
                    "name": "call_mcp_tool",
                    "title": "MCP Tool quorum_run_command",
                    "args": {"ServerName": "quorum_local", "ToolName": "quorum_run_command", "Arguments": {"command": "echo hi"}},
                    "rawInput": {"ServerName": "quorum_local", "ToolName": "quorum_run_command", "Arguments": {"command": "echo hi"}}
                },
                "options": [{"optionId": "yes", "kind": "allow_once"}, {"optionId": "no", "kind": "reject_once"}]
            }
        });
        let legacy_req = json!({
            "method": "session/request_permission",
            "id": 99,
            "params": {
                "sessionId": "s1",
                "toolCall": {"kind": "other", "title": "Run mcp_quorum_local_quorum_run_command"},
                "options": [{"optionId": "yes", "kind": "allow_once"}, {"optionId": "no", "kind": "reject_once"}]
            }
        });
        for req in [allow_req, legacy_req] {
            let script = format!(
                "{OPEN}read -r l; printf '%s\\n' \"$l\" >&2; printf '%s\\n' {}\n{}",
                sq(req),
                reply(3, "s1", Some("ok"))
            );
            let (result, requests, _) =
                scripted_link("anti", true, &script, Options::default(), |link| {
                    link.selected = vec!["quorum_local".into()];
                })
                .await;
            assert_eq!(result.as_deref(), Ok("ok"));
            assert_eq!(
                requests.last().unwrap()["result"]["outcome"]["optionId"],
                "yes"
            );
        }

        let denied_cases = [
            json!({
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "unselected_mcp", "ToolName": "quorum_run_command"}
            }),
            json!({
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "quorum_local", "ToolName": "bad/tool"}
            }),
            json!({
                "kind": "execute",
                "name": "call_mcp_tool",
                "args": {"ServerName": "other", "ToolName": "quorum_run_command"},
                "rawInput": {"ServerName": "quorum_local", "ToolName": "quorum_run_command"}
            }),
            json!({
                "kind": "execute",
                "name": "call_mcp_tool",
                "args": {"ServerName": "quorum_local", "ToolName": "other_tool"},
                "rawInput": {"ServerName": "quorum_local", "ToolName": "quorum_run_command"}
            }),
        ];
        for tool_call in denied_cases {
            let req = json!({
                "method": "session/request_permission",
                "id": 99,
                "params": {
                    "sessionId": "s1",
                    "toolCall": tool_call,
                    "options": [{"optionId": "yes", "kind": "allow_once"}, {"optionId": "no", "kind": "reject_once"}]
                }
            });
            let script = format!(
                "{OPEN}read -r l; printf '%s\\n' \"$l\" >&2; printf '%s\\n' {}\n{}",
                sq(req),
                reply(3, "s1", Some("ok"))
            );
            let (result, requests, _) =
                scripted_link("anti", true, &script, Options::default(), |link| {
                    link.selected = vec!["quorum_local".into()];
                })
                .await;
            // The tool never runs. The answer that the agent still gives counts.
            assert_eq!(
                requests.last().unwrap()["result"]["outcome"]["optionId"],
                "no"
            );
            assert_eq!(result.as_deref(), Ok("ok"));
        }
    }

    /// A turn that sends these rows, reads an answer to every request in them
    /// and ends with a report. It knows no messages into a running turn.
    pub(super) fn codex_turn(rows: &[&Value], report: &str) -> String {
        let requests = rows.iter().filter(|row| row.get("id").is_some()).count();
        let rows: Vec<String> = rows.iter().map(|row| sq((*row).clone())).collect();
        format!(
            r#"read -r l; echo '{{"id":1,"result":{{}}}}'
read -r l
read -r l; echo '{{"id":2,"result":{{"thread":{{"id":"t1"}}}}}}'
read -r l; echo "$l" >&2; printf '%s\n' {}
left={}
while [ $left -gt 0 ] && read -r l; do echo "$l" >&2; case "$l" in
*turn/steer*) echo '{{"id":12,"error":{{"code":-32601,"message":"unknown"}}}}';;
*) left=$((left - 1));; esac; done
echo '{{"method":"item/agentMessage/delta","params":{{"threadId":"t1","delta":"{report}"}}}}'
echo '{{"method":"turn/completed","params":{{"threadId":"t1","turn":{{"status":"completed"}}}}}}'
"#,
            rows.join(" "),
            requests.max(1)
        )
    }

    #[tokio::test]
    async fn codex_command_card_shows_the_inner_command_and_never_accepts_a_rule() {
        let command = "npm install lodash";
        let network = json!({"network":{"enabled":true},"fileSystem":null});
        let with_network = format!("이 명령에만 허용: 네트워크 사용\n{command}");
        for (extra, shown, allow, decision) in [
            (Value::Null, command, true, "accept"),
            (Value::Null, command, false, "decline"),
            (network, with_network.as_str(), true, "accept"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let gate = crate::studio::classic::integrations::Gate::test_asking(&root);
            let ask = json!({"method":"item/commandExecution/requestApproval","id":90,"params":{
                "threadId":"t1","command":"/bin/zsh -lc 'npm install lodash'","cwd":root.join("primary"),
                "additionalPermissions":extra,"proposedExecpolicyAmendment":["npm","install"]}});
            let options = Options {
                gate: Some(gate.clone()),
                ..Options::default()
            };
            let script = codex_turn(&[&ask], "reported");
            let turn = scripted_with_options("codex", true, &script, options);
            let ((answer, requests, _), card) = tokio::join!(turn, async {
                let card = gate.test_card().await;
                gate.test_answer(&card, allow, false).unwrap();
                card
            });
            assert_eq!(card["tool"], shown);
            assert_eq!(answer.as_deref(), Ok("reported"));
            let reply = requests.iter().find(|r| r["id"] == 90).unwrap();
            assert_eq!(reply["result"], json!({"decision":decision}));
            let kept = gate.test_step()["refusals"][0]["request"].clone();
            assert_eq!(kept == command, !allow);
        }
    }

    #[tokio::test]
    async fn codex_reports_after_a_refusal_before_a_plan_with_later_stages_stops() {
        for (method, extra) in [
            (
                "item/commandExecution/requestApproval",
                "networkApprovalContext",
            ),
            (
                "item/commandExecution/requestApproval",
                "additionalPermissions",
            ),
            ("item/fileChange/requestApproval", "grantRoot"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let gate = crate::studio::classic::integrations::Gate::test_asking(&root);
            let ask = json!({"method":method,"id":90,"params":{"threadId":"t1",
                "command":"npm test","cwd":root.join("primary"),extra:{"host":"example.test"}}});
            for (later, report, expected) in [
                (false, "reported", Ok("reported")),
                (true, "reported", Err("PERMISSION_REQUIRED")),
                (false, "", Err("PERMISSION_REQUIRED")),
            ] {
                let options = Options {
                    gate: Some(gate.clone()),
                    stop_after_refusal: later,
                    ..Options::default()
                };
                let script = codex_turn(&[&ask], report);
                let (answer, requests, shown) =
                    scripted_with_options("codex", true, &script, options).await;
                assert_eq!(answer.as_deref().map_err(|e| *e), expected);
                assert_eq!(shown.last().map_or("", String::as_str), report);
                let reply = requests.iter().find(|r| r["id"] == 90).unwrap();
                assert_eq!(reply["result"], json!({"decision":"decline"}));
            }
            assert!(gate.test_step()["refusals"][0]["text"].is_string());
        }
    }

    #[tokio::test]
    async fn anti_reports_after_a_refusal_before_a_plan_with_later_stages_stops() {
        let fetch = json!({"kind":"fetch","title":"Fetch https://example.test"});
        let publish =
            json!({"kind":"execute","title":"Publish","rawInput":{"CommandLine":"npm publish"}});
        for (call, later, expected, reason, request) in [
            (
                &fetch,
                false,
                Ok("report"),
                "network",
                "Fetch https://example.test",
            ),
            (
                &fetch,
                true,
                Err("PERMISSION_REQUIRED"),
                "network",
                "Fetch https://example.test",
            ),
            (&publish, true, Ok("report"), "forbidden", "npm publish"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let gate = crate::studio::classic::integrations::Gate::test_asking(&root);
            let ask = json!({"method":"session/request_permission","id":99,"params":{
                "sessionId":"s1","toolCall":call,
                "options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}});
            let script = format!(
                "{OPEN}read -r l; printf '%s\n' \"$l\" >&2; printf '%s\n' {}\n{}",
                sq(ask),
                reply(3, "s1", Some("report"))
            );
            let options = Options {
                gate: Some(gate.clone()),
                stop_after_refusal: later,
                ..Options::default()
            };
            let (answer, requests, shown) =
                scripted_with_options("anti", true, &script, options).await;
            assert_eq!(answer.as_deref().map_err(|e| *e), expected, "{call}");
            assert_eq!(shown.last().map(String::as_str), Some("report"));
            assert_eq!(
                requests.last().unwrap()["result"]["outcome"]["optionId"],
                "no"
            );
            let refused = &gate.test_step()["refusals"][0];
            assert_eq!(refused["reason"], reason);
            assert_eq!(refused["request"], request);
        }
    }

    #[tokio::test]
    async fn a_classification_that_reaches_for_a_tool_declines() {
        let ask = json!({"method":"item/started","params":{"threadId":"t1",
            "item":{"type":"commandExecution","command":"git push"}}});
        let options = Options {
            classify_only: true,
            ..Options::default()
        };
        let script = codex_turn(&[&ask], "ignored");
        let (answer, _, shown) = scripted_with_options("codex", false, &script, options).await;
        let decision: Value = serde_json::from_str(&answer.unwrap()).unwrap();
        assert_eq!(decision, json!({"action":"decline","github":"none"}));
        assert!(shown.is_empty());
    }

    #[tokio::test]
    async fn codex_denies_permissions_without_replaying_or_aborting_the_turn() {
        for (method, thread, expected) in [
            (
                "item/commandExecution/requestApproval",
                "t1",
                json!({"decision":"decline"}),
            ),
            (
                "item/fileChange/requestApproval",
                "t1",
                json!({"decision":"decline"}),
            ),
            (
                "item/permissions/requestApproval",
                "t1",
                json!({"permissions":{},"scope":"turn"}),
            ),
            ("item/tool/requestUserInput", "t1", json!({"answers":{}})),
            (
                "mcpServer/elicitation/request",
                "t1",
                json!({"action":"decline","content":null,"_meta":null}),
            ),
            // A conversation that nobody has announced gets nothing, and the
            // turn goes on.
            (
                "item/commandExecution/requestApproval",
                "other",
                json!({"decision":"decline"}),
            ),
            (
                "item/fileChange/requestApproval",
                "other",
                json!({"decision":"decline"}),
            ),
            ("unknown/request", "t1", Value::Null),
            ("unknown/request", "other", Value::Null),
        ] {
            let ask = json!({"method":method,"id":90,"params":{"threadId":thread,
                "additionalPermissions":{"network":{"enabled":true}},"command":"echo denied"}});
            let script = format!(
                r#"read -r l; echo '{{"id":1,"result":{{}}}}'
read -r l
read -r l; echo '{{"id":2,"result":{{"thread":{{"id":"t1"}}}}}}'
read -r l; echo "$l" >&2; printf '%s\n' {}
read -r l; echo "$l" >&2
echo '{{"method":"item/agentMessage/delta","params":{{"threadId":"t1","delta":"reported"}}}}'
echo '{{"method":"turn/completed","params":{{"threadId":"t1","turn":{{"status":"completed"}}}}}}'
"#,
                sq(ask)
            );
            let (answer, requests, _) =
                scripted_link("codex", true, &script, Options::default(), |_| {}).await;
            if expected.is_null() {
                assert_eq!(answer, Err("PERMISSION_REQUIRED"));
            } else {
                assert_eq!(answer.as_deref(), Ok("reported"));
                assert_eq!(
                    requests
                        .iter()
                        .filter(|r| r["method"] == "turn/start")
                        .count(),
                    1
                );
                assert!(
                    requests
                        .iter()
                        .any(|r| r["id"] == 90 && r["result"] == expected)
                );
            }
        }
    }

    #[tokio::test]
    async fn a_request_of_a_sub_agent_is_answered_like_one_of_the_turn() {
        let started = |id: &str, parent: &str| json!({"method":"thread/started","params":{"thread":{"id":id,"parentThreadId":parent}}});
        let told = |thread: &str, item: Value| json!({"method":"item/completed","params":{"threadId":thread,"item":item}});
        let spawned = |id: &str| json!({"type":"collabAgentToolCall","tool":"spawnAgent","id":"i","receiverThreadIds":[id]});
        let active = |id: &str| json!({"type":"subAgentActivity","kind":"started","id":"i","agentThreadId":id});
        for (rows, own) in [
            (vec![started("child", "t1")], true),
            (vec![told("t1", spawned("child"))], true),
            (vec![told("t1", active("child"))], true),
            (
                vec![started("first", "t1"), told("first", spawned("child"))],
                true,
            ),
            (vec![started("child", "stranger")], false),
            (vec![told("stranger", spawned("child"))], false),
            (
                vec![
                    json!({"method":"thread/started","params":{"thread":{"id":"child","parentThreadId":null}}}),
                ],
                false,
            ),
        ] {
            let ask = json!({"method":"item/commandExecution/requestApproval","id":90,
                "params":{"threadId":"child","command":"echo denied"}});
            let sent: Vec<&Value> = rows.iter().chain([&ask]).collect();
            let script = codex_turn(&sent, "reported");
            // The watched turn answers only for itself and its sub-agents.
            let (answer, requests, _) =
                scripted_link("codex", true, &script, Options::default(), |link| {
                    link.watches = true;
                })
                .await;
            assert_eq!(answer.as_deref(), Ok("reported"), "{rows:?}");
            let reply = requests.iter().find(|r| r["id"] == 90).unwrap();
            let decision = if own { "accept" } else { "decline" };
            assert_eq!(reply["result"]["decision"], decision, "{rows:?}");
        }
    }

    #[tokio::test]
    async fn codex_thread_start_uses_granular_mcp_approval_when_selected_servers_exist() {
        let script = "while IFS= read -r l; do printf '%s\\n' \"$l\" >&2; case \"$l\" in \
             *initialize*) echo '{\"id\":1,\"result\":{}}';; \
             *thread/start*) echo '{\"id\":2,\"result\":{\"thread\":{\"id\":\"t1\"}}}';; \
             *turn/start*) echo '{\"method\":\"item/agentMessage/delta\",\"params\":{\"threadId\":\"t1\",\"delta\":\"ok\"}}'; echo '{\"method\":\"turn/completed\",\"params\":{\"threadId\":\"t1\",\"turn\":{\"status\":\"completed\"}}}';; \
             esac; done\n";
        let (result_plain, reqs_plain, _) =
            scripted_link("codex", false, script, Options::default(), |_| {}).await;
        assert_eq!(result_plain.as_deref(), Ok("ok"));
        let start_plain = reqs_plain
            .iter()
            .find(|r| r["method"] == "thread/start")
            .unwrap();
        assert_eq!(start_plain["params"]["approvalPolicy"], "never");

        let (result_mcp, reqs_mcp, _) =
            scripted_link("codex", false, script, Options::default(), |link| {
                link.selected = vec!["quorum_local".into()];
            })
            .await;
        assert_eq!(result_mcp.as_deref(), Ok("ok"));
        let start_mcp = reqs_mcp
            .iter()
            .find(|r| r["method"] == "thread/start")
            .unwrap();
        assert_eq!(
            start_mcp["params"]["approvalPolicy"],
            json!({
                "granular": {
                    "mcp_elicitations": true,
                    "rules": false,
                    "sandbox_approval": false
                }
            })
        );
    }
}
