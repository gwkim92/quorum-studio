//! A bounded, single-turn provider transport. Requests from a CLI never
//! authorize tools on the host, and no model can change the permission grant.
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

pub fn program(agent: &str) -> Result<&'static str> {
    match agent {
        "codex" => Ok("codex"),
        "claude" => Ok("claude"),
        "anti" => Ok("agy"),
        _ => Err("UNKNOWN_AGENT"),
    }
}
fn args(agent: &str, write: bool) -> Vec<&'static str> {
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
            if write {
                "Read,Glob,Grep,Edit,Write"
            } else {
                "Read,Glob,Grep"
            },
            "--permission-mode",
            if write { "acceptEdits" } else { "dontAsk" },
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
        ],
    }
}

pub struct Answer {
    pub text: String,
    pub usage: Option<Value>,
}

struct Link {
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    remaining: u64,
    acp: bool,
    servers: Value,
    images: Vec<Value>,
}
impl Link {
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
    async fn read(&mut self) -> Result<Value> {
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
                return Err("PROVIDER_ERROR");
            }
            return Ok(row);
        }
    }
    async fn rpc(&mut self, id: u32, method: &str, params: Value) -> Result<Value> {
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let row = self.read().await?;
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
        let session = match agent {
            "claude" => {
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
                self.rpc(
                    1,
                    "initialize",
                    json!({"protocolVersion":1,"clientCapabilities":{}}),
                )
                .await?;
                let init = self
                    .rpc(
                        2,
                        "session/new",
                        json!({"cwd":cwd,"mcpServers":self.servers}),
                    )
                    .await?;
                let id = identifier(&init["sessionId"])?;
                usage.acp_model(&init);
                self.send(json!({"id":3,"method":"session/prompt","params":{"sessionId":id,"prompt":[{"type":"text","text":prompt}]}})).await?;
                Some(id)
            }
            _ => {
                self.rpc(1,"initialize",json!({"clientInfo":{"name":"quorum","title":"Quorum","version":"0.4.0"},"capabilities":{"experimentalApi":true}})).await?;
                self.send(json!({"method":"initialized"})).await?;
                let init=self.rpc(2,"thread/start",json!({"cwd":cwd,"approvalPolicy":"never","sandbox":if write{"workspace-write"}else{"read-only"},"ephemeral":true})).await?;
                let id = identifier(&init["thread"]["id"])?;
                usage.model(&init["model"]);
                let mut input = vec![json!({"type":"text","text":prompt})];
                input.append(&mut self.images);
                self.send(json!({"id":3,"method":"turn/start","params":{"threadId":id,"cwd":cwd,"input":input}})).await?;
                Some(id)
            }
        };
        let mut answer = String::new();
        loop {
            let row = self.read().await?;
            let p = &row["params"];
            let method = row["method"].as_str();
            match agent {
                "claude" => usage.claude(&row),
                "anti"
                    if method == Some("session/update")
                        && p["sessionId"].as_str() == session.as_deref() =>
                {
                    usage.acp(&p["update"])
                }
                "codex" if p["threadId"].as_str() == session.as_deref() => usage.codex(method, p),
                _ => {}
            }
            let mut done = false;
            let mut replace = false;
            let part = match agent {
                "claude" if row["type"] == "result" => {
                    done = true;
                    if answer.is_empty() {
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
                "anti" if row["id"] == 3 => {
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
                    Some("item/agentMessage/delta") => p["delta"].as_str(),
                    Some("item/completed") if p["item"]["type"] == "agentMessage" => {
                        replace = true;
                        p["item"]["text"].as_str()
                    }
                    Some("turn/completed") => {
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
                }
                if answer.len() + text.len() > 480000 {
                    return Err("OUTPUT_LIMIT");
                }
                answer.push_str(text);
                stream(&answer);
            }
            if done {
                return if answer.trim().is_empty() {
                    Err("EMPTY_RESPONSE")
                } else {
                    Ok(Answer {
                        text: answer,
                        usage: usage.finish(),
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

pub struct Resources<'a> {
    pub inputs: &'a crate::media::Inputs,
    pub mcp: Option<&'a crate::tools::Preset>,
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
        inputs,
        mcp,
        profile,
    } = resources;
    let mut cmd = command(agent)?;
    crate::profiles::apply(agent, profile, &mut cmd)?;
    let mut flags = args(agent, write)
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let servers = mcp
        .map(|p| p.configure(agent, &mut flags))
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
        servers,
        images: inputs
            .paths
            .iter()
            .filter(|(_, mime)| mime.starts_with("image/"))
            .map(|(path, _)| json!({"type":"localImage","path":path}))
            .collect(),
    };
    let run = async {
        let answer = link.turn(agent, cwd, write, prompt, stream).await?;
        if agent == "claude" && !guard.leader().await.map_err(|_| "CLI_EXIT")?.success() {
            return Err("CLI_EXIT");
        }
        Ok(answer)
    };
    let result = tokio::select! {
        biased;
        _=stop.changed()=>Err("STOPPED"),
        result=timeout(Duration::from_secs(900),run)=>result.unwrap_or(Err("TIMEOUT"))
    };
    drop(link);
    guard.stop().await.map_err(|_| "CLEANUP")?;
    result
}

pub fn command(agent: &str) -> Result<Command> {
    let mut cmd = Command::new(crate::tools::locate(program(agent)?)?);
    for (name, _) in std::env::vars_os() {
        let k = name.to_string_lossy();
        if k.starts_with("QUORUM_") || k.starts_with("HABLYU_") {
            cmd.env_remove(name);
        }
    }
    Ok(cmd)
}
