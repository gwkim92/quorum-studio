//! The host exposes only approved, live tools for this exact work step.
//! The MCP client never supplies a project, sender, command grant or run ID.
mod protocol;
use crate::Result;
use crate::studio::{
    Shared,
    classic::{devtools, media},
};
pub(crate) use protocol::{Reports, apply_brief};
use serde_json::{Value, json};
use std::path::Path;
use std::path::PathBuf;

pub(crate) struct Local {
    app: Shared,
    delivery: Option<std::sync::Arc<quorum_process::child::watchdog::TurnWatch>>,
    project: PathBuf,
    run_id: String,
    index: usize,
    shell: bool,
    reports: Reports,
    deciding: bool,
    direct: bool,
    continued: bool,
    mail: bool,
    reply: Option<String>,
}
impl Local {
    pub(crate) fn open(
        app: &Shared,
        room: &str,
        index: usize,
        project: &Path,
        run: &Value,
        write: bool,
    ) -> Result<Option<Self>> {
        let s = app.lock().map_err(|_| "STATE")?;
        let data = s.data["rooms"].as_array().ok_or("INVALID_STORE")?;
        let current = data
            .iter()
            .find(|r| r["id"] == room)
            .ok_or("ROOM_NOT_FOUND")?;
        if s.project() != project
            || s.remote_room(current)
            || run["retry"] == true
            || run["computerUse"] == true
            || run["followupId"].is_string()
        {
            return Ok(None);
        }
        let reply = run["mailId"].as_str().map(str::to_owned);
        let direct = write && run["classic"] == true && reply.is_none();
        let deciding = run["classic"] == true && run["steps"][index]["role"] == "decide";
        let mail = direct
            && data.iter().any(|r| {
                r["id"] != room
                    && r["demo"] != true
                    && r["workspace"] == current["workspace"]
                    && !s.remote_room(r)
            });
        let shell = direct && devtools::agent_grant(&s, room, index, project).is_ok();
        if !(deciding || direct || write && reply.is_some()) {
            return Ok(None);
        }
        Ok(Some(Self {
            app: app.clone(),
            delivery: None,
            project: project.into(),
            run_id: run["id"].as_str().ok_or("STALE_RUN")?.into(),
            index,
            shell,
            reports: Reports::default(),
            deciding,
            direct,
            continued: false,
            mail,
            reply,
        }))
    }
    pub(crate) fn continued(mut self, v: bool) -> Self {
        self.continued = v;
        self
    }
    pub(crate) fn watch_delivery(
        mut self,
        watch: std::sync::Arc<quorum_process::child::watchdog::TurnWatch>,
    ) -> Self {
        self.delivery = Some(watch);
        self
    }
    pub(crate) fn reports(&self) -> Reports {
        self.reports.clone()
    }
    pub(crate) fn tools(&self) -> Value {
        let mut tools = if self.shell {
            crate::terminal::agent_tools()
        } else {
            vec![]
        };
        if self.mail || self.reply.is_some() {
            let ops = if self.mail {
                json!(["list", "read", "wait", "send"])
            } else {
                json!(["attach"])
            };
            tools.push(json!({"name":"quorum_session_mail","description":"Communicate with another session in the same project. Use the latest revision. Attach files only to a running reply.",
                "inputSchema":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
                "action":{"type":"string","enum":ops},"to":{"type":"string"},"id":{"type":"string"},"rev":{"type":"string"},
                "kind":{"type":"string","enum":["message","question","task","reply","result"]},"text":{"type":"string","maxLength":4000},
                "paths":{"type":"array","maxItems":6,"items":{"type":"string"}}}}}));
        }
        if self.deciding || self.direct {
            tools.extend(protocol::tools(self.deciding));
        }
        Value::Array(tools)
    }
    pub(crate) async fn call(&self, room: &str, name: &str, args: &Value) -> Result<Value> {
        if let Some(watch) = &self.delivery {
            watch.tool_started();
        }
        let terminal = {
            let s = self.app.lock().map_err(|_| "STATE")?;
            let current = s.data["rooms"]
                .as_array()
                .and_then(|list| list.iter().find(|r| r["id"] == room))
                .ok_or("ROOM_NOT_FOUND")?;
            let n = &current["nativeRun"];
            if n["id"] != self.run_id
                || n["status"] != "running"
                || n["steps"][self.index]["status"] != "running"
                || n["stopping"] == true
                || s.remote_room(current)
            {
                return Err("STALE_RUN");
            }
            s.terminal.clone()
        };
        let data = if name == "quorum_session_mail" && (self.mail || self.reply.is_some()) {
            media::mail_tool(
                &self.app,
                room,
                self.reply.as_deref(),
                args,
                &self.run_id,
                self.index,
            )
            .await?
        } else if self.shell
            && crate::terminal::agent_tools()
                .iter()
                .any(|t| t["name"] == name)
        {
            terminal
                .agent_call(&self.app, room, self.index, &self.project, name, args)
                .await?
        } else if (self.deciding || self.direct) && protocol::allowed(self.deciding, name) {
            if name == "quorum_request_permission" {
                let key = args["capability"].as_str().ok_or("INVALID_INPUT")?;
                if key != "userAction" && self.continued {
                    return Err("PERMISSION_REQUIRED");
                }
                let why = protocol::why(args)?;
                let gate = crate::studio::classic::integrations::Gate::open(
                    &self.app,
                    room,
                    self.index,
                    &self.project,
                    true,
                )?
                .ok_or("PERMISSION_REQUIRED")?;
                if key != "userAction" {
                    self.reports.submit(name, args)?;
                }
                if let Some(watch) = &self.delivery {
                    watch.pause(true);
                }
                let decision = gate.capability(key, why).await;
                if let Some(watch) = &self.delivery {
                    watch.pause(false);
                }
                let approved = decision?;
                if approved && key != "userAction" {
                    self.reports.approve(key)?;
                }
                json!({"approved":approved,"restart":key!="userAction" && approved,"blocked":!approved})
            } else {
                self.reports.submit(name, args)?
            }
        } else {
            return Err("PERMISSION_REQUIRED");
        };
        let text = data.to_string();
        if text.len() > 1024 * 1024 {
            return Err("OUTPUT_LIMIT");
        }
        Ok(json!({"content":[{"type":"text","text":text}]}))
    }
}
