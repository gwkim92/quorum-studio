//! Only the local, authenticated room API can resolve a live prompt. Neither
//! the prompt nor the grant is loaded from, or persisted in, a room document.
use crate::{
    Result,
    studio::{
        Shared, Studio,
        classic::{Call, accounts, rooms, workflow},
        find, now, uuid,
    },
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::oneshot, time::timeout};

/// The names under which a provider tells the folder of a command.
const CWD_KEYS: &[&str] = &[
    "cwd",
    "Cwd",
    "CWD",
    "workdir",
    "workingDir",
    "WorkingDir",
    "workingDirectory",
    "WorkingDirectory",
    "working_directory",
    "working_dir",
];

#[derive(PartialEq, Clone)]
struct Grant {
    room: String,
    workspace: String,
    profile: String,
    selection: String,
    agent: String,
    server: String,
    tool: String,
}
impl Grant {
    fn matches(&self, room: &Value) -> bool {
        room["id"] == self.room && room["workspace"] == self.workspace && room["demo"] != true
    }
    fn public(&self) -> Value {
        json!({"agent":self.agent,"server":self.server,"tool":self.tool})
    }
}

struct Pending {
    id: String,
    batch: Value,
    run_id: Value,
    index: usize,
    key: Grant,
    request: Value,
    sender: oneshot::Sender<bool>,
}
#[derive(Default)]
pub(crate) struct ToolAccess {
    pending: Vec<Pending>,
    grants: Vec<Grant>,
    // Only one direct writer can run in a project. This permits asking for a
    // new decision, never executing a command or restoring a prior decision.
    shell_retry: Option<(String, String, String)>,
}
impl ToolAccess {
    pub(crate) fn retry_shell(&mut self, room: &str, run: &str, task: &str) {
        self.shell_retry = Some((room.into(), run.into(), task.into()));
    }

    pub(crate) fn project(&self, room: &Value, run: &mut Value) {
        if run["status"] != "running" {
            return;
        }
        run["mcpPermissions"] = Value::Array(
            self.pending
                .iter()
                .filter(|p| {
                    p.key.matches(room)
                        && p.batch == room["nativeRun"]["batch"]
                        && p.run_id == room["nativeRun"]["id"]
                        && !p.sender.is_closed()
                })
                .map(|p| p.request.clone())
                .collect(),
        );
        for step in room["nativeRun"]["steps"].as_array().into_iter().flatten() {
            if step["status"] != "running" {
                continue;
            }
            let Some(agent) = step["agent"].as_str() else {
                continue;
            };
            let Some(last) = step["trace"].as_array().and_then(|a| a.last()) else {
                continue;
            };
            if run["progress"][agent].is_object() && last["kind"].is_string() {
                run["progress"][agent]["kind"] = last["kind"].clone();
                run["progress"][agent]["label"] = last["label"].clone();
                run["progress"][agent]["updatedAt"] = last["at"].clone();
            }
        }
    }
    pub(crate) fn allowed(&self, room: &Value) -> Value {
        Value::Array(
            self.grants
                .iter()
                .filter(|g| g.matches(room))
                .map(Grant::public)
                .collect(),
        )
    }
}

fn room<'a>(s: &'a Studio, id: &str) -> Result<&'a Value> {
    s.data["rooms"]
        .as_array()
        .and_then(|a| a.iter().find(|r| r["id"] == id))
        .ok_or("ROOM_NOT_FOUND")
}

fn has_command_word(command: &str, predicate: fn(&str) -> bool) -> bool {
    command
        .to_ascii_lowercase()
        .replace(['\'', '"', '\\'], "")
        .split(|c: char| c.is_ascii_whitespace() || ";&|()`".contains(c))
        .any(|word| word.rsplit('/').next().is_some_and(predicate))
}

fn opens_browser(command: &str) -> bool {
    has_command_word(command, |base| {
        matches!(
            base,
            "open" | "xdg-open" | "osascript" | "sensible-browser" | "webbrowser"
        )
    })
}

fn is_external_workspace_command(command: &str) -> bool {
    has_command_word(command, |base| {
        matches!(
            base,
            "curl"
                | "wget"
                | "ssh"
                | "scp"
                | "sftp"
                | "rsync"
                | "nc"
                | "ncat"
                | "telnet"
                | "ftp"
                | "docker"
                | "podman"
                | "kubectl"
                | "helm"
                | "terraform"
                | "aws"
                | "gcloud"
                | "launchctl"
                | "systemctl"
                | "brew"
                | "kill"
                | "killall"
                | "pkill"
                | "reboot"
                | "shutdown"
        )
    })
}

fn eligible(s: &Studio, r: &Value, index: usize, shell: bool) -> bool {
    let run = &r["nativeRun"];
    let step = &run["steps"][index];
    if shell
        && step["role"] == "review"
        && step["write"] == false
        && workflow::review_shell_access(r, step, &s.project)
    {
        return s.edits
            && !s.fault
            && !s.remote_room(r)
            && run["status"] == "running"
            && run["stopping"] != true
            && step["status"] == "running";
    }
    s.edits
        && !s.fault
        && !s.remote_room(r)
        && r["demo"] != true
        && run["classic"] == true
        && run["write"] == true
        && run["status"] == "running"
        && run["stopping"] != true
        && step["role"] == "work"
        && step["status"] == "running"
        && step["write"] != false
        && r["workspace"].as_str() == s.project.to_str()
        && r["followup"]["status"] != "started"
        && ["automationId", "followupId", "mailId", "mailCall"]
            .iter()
            .all(|k| run[*k].is_null())
        && ["remote", "demo", "transfer", "computerUse"]
            .iter()
            .all(|k| run[*k] != true)
        && (run["isolated"] != true
            || (shell && run["selectedWorktree"].is_null() && run["mcp"].is_null() && {
                let access = workflow::step_access(r, step, &s.project, true);
                access.0 || access.1
            }))
        && (run["retry"] != true
            || (shell && {
                let access = workflow::step_access(r, step, &s.project, true);
                access.0 || access.1
            })
            || (shell
                && step["write"] == true
                && step["agent"] == "anti"
                && run["selectedWorktree"].is_null()
                && run["mcp"].is_null()
                && run["nativeAccess"]["allowTestShell"] == true
                && run["nativeAccess"]["workspace"] == r["workspace"]
                && rooms::access(r, &s.project, "allowTestShell")
                && s.tool_access
                    .shell_retry
                    .as_ref()
                    .is_some_and(|(room, attempt, task)| {
                        r["id"] == *room && run["id"] == *attempt && step["taskId"] == *task
                    })))
        && s.active
            .get(r["id"].as_str().unwrap_or(""))
            .is_some_and(|live| !*live.stop.borrow())
}

pub(crate) fn decide(c: &Call<'_>) -> Result<Value> {
    let mut s = c.entry.app.lock().map_err(|_| "STATE")?;
    let b = c.body;
    if c.action == "mcp-allowed" {
        let n = s.tool_access.grants.len();
        s.tool_access.grants.retain(|g| {
            !(g.room == c.room
                && b["agent"] == g.agent
                && b["server"] == g.server
                && b["tool"] == g.tool)
        });
        if s.tool_access.grants.len() == n {
            return Err("APPROVAL_EXPIRED");
        }
        s.changed();
        return rooms::view(&s, c.room);
    }
    let allow = b["allow"].as_bool().ok_or("INVALID_INPUT")?;
    let remember = match b.get("remember") {
        None => false,
        Some(v) => v.as_bool().ok_or("INVALID_INPUT")?,
    };
    let pos = s
        .tool_access
        .pending
        .iter()
        .position(|p| b["id"] == p.id && p.key.room == c.room && !p.sender.is_closed())
        .ok_or("APPROVAL_EXPIRED")?;
    let p = &s.tool_access.pending[pos];
    let r = room(&s, c.room)?;
    if !eligible(&s, r, p.index, p.request["kind"] == "shell")
        || !p.key.matches(r)
        || r["nativeRun"]["batch"] != p.batch
        || r["nativeRun"]["id"] != p.run_id
    {
        return Err("APPROVAL_EXPIRED");
    }
    if remember && (!allow || p.request["rememberable"] != true) {
        return Err("INVALID_INPUT");
    }
    let capability = p.request["kind"] == "capability";
    if remember && capability {
        let mut next = s.data.clone();
        let room = find(&mut next, c.room)?;
        let key = match p.request["capability"].as_str() {
            Some("testShell") => "allowTestShell",
            Some("fullAccess") => "fullAccess",
            Some("computerUse") if cfg!(target_os = "macos") => "computerUse",
            _ => return Err("INVALID_INPUT"),
        };
        let mut grant = json!({"workspace":s.project,"roomId":room["id"]});
        for field in ["allowTestShell", "fullAccess", "computerUse"] {
            grant[field] = json!(field == key || rooms::access(room, &s.project, field));
        }
        room["nativeClassicAccess"] = grant;
        // Persist only the explicit room choice. A one-shot grant lives
        // exclusively in the awaiting invocation and cannot survive restart.
        s.commit(next)?;
    }
    if remember && !capability && s.tool_access.grants.len() >= 512 {
        return Err("CUSTOM_LIMIT");
    }
    let p = s.tool_access.pending.remove(pos);
    s.changed();
    p.sender.send(allow).map_err(|_| "APPROVAL_EXPIRED")?;
    if remember && !capability {
        s.tool_access
            .grants
            .retain(|g| g.room != p.key.room || g.public() != p.key.public());
        s.tool_access.grants.push(p.key);
    }
    Ok(json!({"decided":true}))
}

#[derive(Clone)]
pub(crate) struct Gate {
    shared: Shared,
    room: String,
    index: usize,
    cwd: PathBuf,
    extra_cwds: Vec<PathBuf>,
    batch: Value,
    run_id: Value,
    write: bool,
    shell: bool,
}

struct Waiting(Shared, String);
impl Drop for Waiting {
    fn drop(&mut self) {
        if let Ok(mut s) = self.0.lock() {
            let n = s.tool_access.pending.len();
            s.tool_access.pending.retain(|p| p.id != self.1);
            if n != s.tool_access.pending.len() {
                s.changed();
            }
        }
    }
}

pub(crate) fn tool_id(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
        && !name.starts_with("sk-")
        && !name.starts_with("ghp_")
}

impl Gate {
    pub(crate) fn open(
        shared: &Shared,
        id: &str,
        index: usize,
        project: &Path,
        write: bool,
    ) -> Result<Option<Self>> {
        let s = shared.lock().map_err(|_| "STATE")?;
        let r = room(&s, id)?;
        let n = &r["nativeRun"];
        if n["classic"] != true {
            return Ok(None);
        }
        if n["remote"] == true || n["demo"] == true || s.remote_room(r) {
            if n["mcp"].is_string() && write {
                return Err("PERMISSION_REQUIRED");
            }
            return Ok(None);
        }
        let cwd_matches = crate::studio::classic::devtools::step_cwd_matches(&s, n, index, project);
        let review_shell = !write
            && n["steps"][index]["role"] == "review"
            && n["steps"][index]["write"] == false
            && workflow::review_shell_access(r, &n["steps"][index], &s.project);
        let writable =
            write && cwd_matches && s.project == project && eligible(&s, r, index, false);
        let shell = cwd_matches
            && ((write && eligible(&s, r, index, true))
                || (review_shell && eligible(&s, r, index, true)));
        if n["mcp"].is_string() && write && !writable {
            return Err("PERMISSION_REQUIRED");
        }
        let extra_cwds = if n["withoutWorkspace"] == true {
            Vec::new()
        } else {
            rooms::related_workspaces(r, &s.project)
        };
        Ok(Some(Self {
            shared: shared.clone(),
            room: id.into(),
            index,
            cwd: project.to_path_buf(),
            extra_cwds,
            batch: n["batch"].clone(),
            run_id: n["id"].clone(),
            write: writable,
            shell,
        }))
    }

    fn current<'a>(&self, s: &'a Studio) -> Result<&'a Value> {
        self.current_for(s, false)
    }
    fn current_for<'a>(&self, s: &'a Studio, shell: bool) -> Result<&'a Value> {
        let r = room(s, &self.room)?;
        if !(self.write || shell && self.shell)
            || !eligible(s, r, self.index, shell)
            || r["nativeRun"]["batch"] != self.batch
            || r["nativeRun"]["id"] != self.run_id
        {
            return Err("PERMISSION_REQUIRED");
        }
        Ok(r)
    }

    pub(crate) fn interactive(&self) -> bool {
        self.write
    }

    // A file lookup does not require shell privileges. Intersect the roots
    // at launch with those still granted to this specific local turn.
    pub(crate) fn permits_related_read(&self, path: &Path) -> bool {
        let Ok(s) = self.shared.lock() else {
            return false;
        };
        let Ok(r) = room(&s, &self.room) else {
            return false;
        };
        let run = &r["nativeRun"];
        if s.fault
            || s.remote_room(r)
            || run["batch"] != self.batch
            || run["id"] != self.run_id
            || run["status"] != "running"
            || run["steps"][self.index]["status"] != "running"
            || run["stopping"] == true
            || run["withoutWorkspace"] == true
            || run["demo"] == true
            || s.active
                .get(&self.room)
                .is_none_or(|live| *live.stop.borrow())
        {
            return false;
        }
        rooms::related_workspaces(r, &s.project)
            .iter()
            .any(|root| self.extra_cwds.contains(root) && path.starts_with(root))
    }

    pub(crate) fn gh_account(&self) -> Result<Option<String>> {
        let s = self.shared.lock().map_err(|_| "STATE")?;
        let room = self.current_for(&s, !self.write)?;
        if room["nativeRun"]["isolated"] == true {
            return Ok(None);
        }
        match &room["ghAccount"] {
            Value::Null => Ok(None),
            Value::String(login) if login.is_empty() => Ok(None),
            Value::String(login) => Ok(Some(login.clone())),
            _ => Err("GH_ACCOUNT"),
        }
    }

    pub(crate) fn permits_command(&self, raw: &Value) -> bool {
        let Ok(s) = self.shared.lock() else {
            return false;
        };
        let Ok(r) = self.current_for(&s, true) else {
            return false;
        };
        let run = &r["nativeRun"];
        let step = &run["steps"][self.index];
        // A provider shell bypasses the host's restricted Git runner. Only
        // a directly authorized full-access writer may use a related cwd.
        let full = workflow::step_access(r, step, &s.project, true).0;
        if !full {
            for key in ["CommandLine", "commandLine", "command", "Command"] {
                let Some(command) = raw[key].as_str() else {
                    continue;
                };
                let plain = command.replace(['\'', '"', '\\'], "");
                if self
                    .extra_cwds
                    .iter()
                    .any(|path| path.to_str().is_some_and(|p| plain.contains(p)))
                    || (has_command_word(&plain, |word| word == "git")
                        && plain.split_ascii_whitespace().any(|arg| {
                            arg.starts_with("-C")
                                || arg.starts_with("--git-dir")
                                || arg.starts_with("--work-tree")
                        }))
                {
                    return false;
                }
            }
        }
        CWD_KEYS.iter().all(|k| match raw.get(*k) {
            None | Some(Value::Null) => true,
            Some(Value::String(v)) if v == "." || v.is_empty() => true,
            Some(Value::String(v)) => {
                let p = Path::new(v);
                if p.components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    return false;
                }
                let candidate = self.cwd.join(p);
                let Ok(resolved) = candidate.canonicalize() else {
                    return false;
                };
                if !resolved.is_dir() {
                    return false;
                }
                self.cwd
                    .canonicalize()
                    .is_ok_and(|base| resolved.starts_with(base))
                    || (full
                        && rooms::related_workspaces(r, &s.project).iter().any(|root| {
                            self.extra_cwds.contains(root) && resolved.starts_with(root)
                        }))
            }
            Some(_) => false,
        })
    }

    pub(crate) fn validate_server(&self, server: &str) -> Result<()> {
        let s = self.shared.lock().map_err(|_| "STATE")?;
        let run = &self.current(&s)?["nativeRun"];
        let key = run["mcp"].as_str().ok_or("CUSTOM_CHANGED")?;
        if !s.resolve_mcp(&self.room, key, &s.project)?.contains(server) {
            return Err("CUSTOM_CHANGED");
        }
        Ok(())
    }

    pub(crate) fn trace(&self, kind: &str, label: &str, detail: &str) {
        let Ok(mut s) = self.shared.lock() else {
            return;
        };
        let Ok(r) = find(&mut s.data, &self.room) else {
            return;
        };
        if r["nativeRun"]["batch"] != self.batch || r["nativeRun"]["id"] != self.run_id {
            return;
        }
        let step = &mut r["nativeRun"]["steps"][self.index];
        if step["status"] != "running" {
            return;
        }
        if !step["trace"].is_array() {
            step["trace"] = json!([])
        }
        let trace = step["trace"].as_array_mut().unwrap();
        if trace.len() >= 80 {
            trace.remove(0);
        }
        trace.push(json!({"kind":kind,"label":label,"detail":detail,"at":now()}));
        if let Some(live) = s.active.get_mut(&self.room) {
            live.streams.entry(self.index).or_default();
        }
        s.changed();
    }

    pub(crate) async fn capability(&self, key: &str, why: &str) -> Result<bool> {
        {
            let s = self.shared.lock().map_err(|_| "STATE")?;
            let r = self.current(&s)?;
            let n = &r["nativeRun"];
            let step = &n["steps"][self.index];
            match key {
                "userAction" => (),
                "fullAccess" | "computerUse" if workflow::workspace_only(n, step) => {
                    return Err("PERMISSION_REQUIRED");
                }
                "testShell" | "fullAccess"
                    if !n["mcp"].is_string() && n["selectedWorktree"].is_null() => {}
                "computerUse"
                    if cfg!(target_os = "macos")
                        && n["mode"] == "work"
                        && step["stepId"] == "execute"
                        && step["write"] == true
                        && !n["mcp"].is_string()
                        && n["selectedWorktree"].is_null() => {}
                _ => return Err("PERMISSION_REQUIRED"),
            }
        }
        self.request("Quorum", key, true, Some(why), false, true)
            .await
    }
    pub(crate) async fn ask(&self, server: &str, tool: &str, command: bool) -> Result<bool> {
        let always =
            command && crate::terminal::asks_every_time_in(tool, Some(&self.cwd), &self.cwd);
        self.request(server, tool, command, None, false, always)
            .await
    }

    /// A command that the provider starts itself, after `permits_command` has
    /// checked its request. What it deletes lies in the folder that it names.
    pub(crate) async fn ask_command(&self, raw: &Value, command: &str) -> Result<bool> {
        let folder = self.folder(raw);
        let related = self.extra_cwds.iter();
        let mut related =
            related.filter(|root| folder.as_ref().is_some_and(|f| f.starts_with(root)));
        let root = related.next().unwrap_or(&self.cwd);
        let always = crate::terminal::asks_every_time_in(command, folder.as_deref(), root);
        self.request("명령 실행", command, true, None, false, always)
            .await
    }

    /// The one folder that a request names.
    fn folder(&self, raw: &Value) -> Option<PathBuf> {
        let named = CWD_KEYS.iter().filter_map(|key| raw.get(*key));
        let folders = named.filter(|value| !value.is_null()).map(|value| {
            let folder = self.cwd.join(value.as_str()?);
            folder.canonicalize().ok()
        });
        let mut folders = folders.collect::<Option<Vec<_>>>()?;
        folders.dedup();
        folders.pop().filter(|_| folders.is_empty())
    }
    // This is host-formatted review text, never an executable command.
    // It always needs a new one-time decision and cannot share shell grants.
    pub(crate) async fn github_approval(&self, summary: &str) -> Result<bool> {
        self.request("GitHub", summary, true, None, true, true)
            .await
    }
    async fn request(
        &self,
        server: &str,
        tool: &str,
        command: bool,
        why: Option<&str>,
        github: bool,
        always: bool,
    ) -> Result<bool> {
        if command
            && !github
            && (crate::terminal::denied_agent_command(tool)
                || (why.is_some() && !crate::custom::safe_arg(tool)))
        {
            return Err("PERMISSION_REQUIRED");
        }
        if !command {
            if !tool_id(tool) {
                return Err("PERMISSION_REQUIRED");
            }
            self.validate_server(server)?;
        }
        let id = uuid();
        let (sender, receiver) = oneshot::channel();
        let shell = command && why.is_none() && server == "명령 실행";
        {
            let mut s = self.shared.lock().map_err(|_| "STATE")?;
            let r = self.current_for(&s, shell)?;
            let n = &r["nativeRun"];
            let step = &n["steps"][self.index];
            let agent = step["agent"].as_str().ok_or("INVALID_INPUT")?;
            // A provider's own shell uses the same local, step-scoped grant
            // as the managed terminal. Never reuse a previous one-shot reply.
            // Browser launches and capability changes still need confirmation.
            let access = workflow::step_access(r, step, &s.project, true);
            let sandboxed_full = workflow::sandboxed_shell_access(r, step, &s.project);
            let review_shell = step["role"] == "review"
                && step["write"] == false
                && workflow::review_shell_access(r, step, &s.project);
            // Provider commands have no check ID or receipt. During a targeted
            // correction only Git inspection can bypass the managed runner.
            if shell
                && review_shell
                && workflow::targeted_review(n, step)
                && !(tool.starts_with("git ")
                    && crate::terminal::is_read_only_verify_command(tool, &s.project))
            {
                return Err("WORKSPACE_COMMAND_BLOCKED");
            }
            if shell
                && !opens_browser(tool)
                && !always
                && (access.0
                    || (sandboxed_full && !is_external_workspace_command(tool))
                    || ((review_shell || (access.1 && workflow::workspace_only(n, step)))
                        && crate::terminal::is_read_only_verify_command(tool, &s.project))
                    || (access.1 && crate::terminal::is_automatic_check(tool, &s.project)))
            {
                let label = if access.0 {
                    "전체 권한으로 명령 실행"
                } else if sandboxed_full {
                    "작업 폴더 전체 권한으로 명령 실행"
                } else if review_shell {
                    "검증 셸 권한으로 명령 실행"
                } else {
                    "테스트 셸 권한으로 명령 실행"
                };
                drop(s);
                self.trace("approval", label, "");
                return Ok(true);
            }
            if command && why.is_none() && workflow::workspace_only(n, step) {
                // The restricted terminal path already admits known checks.
                // No arbitrary command or background service can be promoted.
                return Err("WORKSPACE_COMMAND_BLOCKED");
            }
            let key = Grant {
                room: self.room.clone(),
                workspace: r["workspace"].as_str().unwrap_or("").into(),
                profile: n["profiles"][agent].as_str().unwrap_or_default().into(),
                selection: n["mcp"].as_str().unwrap_or_default().into(),
                agent: agent.into(),
                server: server.into(),
                tool: tool.into(),
            };
            if !command && s.tool_access.grants.contains(&key) {
                drop(s);
                self.trace(
                    "approval",
                    "계속 허용한 도구 실행",
                    &format!("{server} / {tool}"),
                );
                return Ok(true);
            }
            if s.tool_access.pending.len() >= 64 {
                return Err("CUSTOM_BUSY");
            }
            let kind = match (command, server) {
                (false, _) => "mcp",
                (true, "백그라운드 서버") => "daemon",
                _ => "shell",
            };
            let mut request = json!({"id":id,"agent":agent,"taskId":step["taskId"],"kind":kind,
                "server":server,"tool":tool,"rememberable":!command});
            if let Some(why) = why {
                request["kind"] = json!("capability");
                request["capability"] = json!(tool);
                request["rememberable"] = json!(tool != "userAction");
                request["why"] = json!(why);
            } else if command {
                request["onceReason"] = json!("local-command")
            }
            accounts::notify_approval(r);
            // A conflict fallback cannot cross an interactive decision. Keep only
            // a revision marker, never the prompt, credentials or an approval.
            let room = find(&mut s.data, &self.room)?;
            room["nativeRun"]["steps"][self.index]["approvalRevision"] = json!(id);
            s.tool_access.pending.push(Pending {
                id: id.clone(),
                batch: self.batch.clone(),
                run_id: self.run_id.clone(),
                index: self.index,
                key,
                request,
                sender,
            });
            s.changed();
        }
        let _wait = Waiting(self.shared.clone(), id);
        let response = timeout(Duration::from_secs(600), receiver).await;
        let allowed = matches!(response, Ok(Ok(true)));
        if allowed {
            if command {
                let s = self.shared.lock().map_err(|_| "STATE")?;
                self.current_for(&s, shell)?;
            } else {
                self.validate_server(server)?;
            }
        }
        self.trace(
            "approval",
            if allowed {
                "실행 허용"
            } else if response.is_err() {
                "승인 대기 시간 만료"
            } else {
                "실행 거절"
            },
            if why.is_some() {
                "사용자 확인"
            } else if command {
                "명령 실행"
            } else {
                tool
            },
        );
        Ok(allowed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{projects::Projects, studio::Live};
    use tokio::sync::watch;

    impl Gate {
        pub(crate) fn test_related_workspace(root: &Path, extra: &Path, write: bool) -> Self {
            let primary = root.join("primary");
            std::fs::create_dir_all(&primary).unwrap();
            let projects =
                Projects::from_args(&root.join("state"), vec![primary.clone()], true, None)
                    .unwrap();
            let entry = projects.resolve(None).unwrap();
            let shared = &entry.app;
            {
                let mut s = shared.lock().unwrap();
                s.data["rooms"] = json!([{
                    "id": "room",
                    "name": "Room",
                    "workspace": primary,
                    "nativeClassicAccess": {"roomId": "room", "workspace": primary, "fullAccess": true, "allowTestShell": true},
                    "nativeClassicRelated": {"roomId":"room", "workspace":primary, "paths":[extra], "allowSiblingRepos":false},
                    "messages": [],
                    "tasks": [],
                    "nativeRun": {
                        "id": "run",
                        "batch": "batch",
                        "classic": true,
                        "nativeAccess": {"workspace":primary,"fullAccess":true,"allowTestShell":true},
                        "write": write,
                        "mode": "work",
                        "status": "running",
                        "steps": [{"role": if write {"work"} else {"review"}, "write": write, "agent": "anti", "status": "running"}]
                    }
                }]);
                let (stop, _) = watch::channel(false);
                s.active.insert("room".into(), Live::new(stop));
            }

            Self::open(shared, "room", 0, &primary, write)
                .unwrap()
                .unwrap()
        }
    }

    #[test]
    fn permits_command_allows_approved_extra_cwds_and_rejects_outside() {
        let tmp = tempfile::tempdir_in(crate::tools::home().unwrap()).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let primary = root.join("primary");
        let extra = root.join("sibling-infra");
        let outside = root.join("outside");
        for d in [&extra, &outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        let gate = Gate::test_related_workspace(&root, &extra, true);
        assert!(gate.permits_command(&json!({"cwd": primary})));
        assert!(gate.permits_command(&json!({"cwd": extra})));
        assert!(gate.permits_command(&json!({"Cwd": extra, "CommandLine":"npm test"})));
        assert!(!gate.permits_command(&json!({"cwd": outside})));
        assert!(!gate.permits_command(&json!({"cwd": "../sibling-infra"})));
        assert!(gate.permits_related_read(&extra.join("main.tf")));
        assert!(!gate.permits_related_read(&outside));
        gate.shared.lock().unwrap().data["rooms"][0]["nativeClassicRelated"]["paths"] =
            json!([outside]);
        assert!(!gate.permits_command(&json!({"cwd": extra})));
        assert!(!gate.permits_command(&json!({"cwd": outside})));
        assert!(!gate.permits_related_read(&extra));
        assert!(!gate.permits_related_read(&outside));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_deletion_is_judged_in_the_folder_that_the_request_names() {
        let tmp = tempfile::tempdir_in(crate::tools::home().unwrap()).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (primary, extra) = (root.join("primary"), root.join("extra"));
        for folder in [
            primary.join("src/inner"),
            extra.join("dist"),
            root.join("other"),
        ] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let link = |at: PathBuf| std::os::unix::fs::symlink(root.join("other"), at).unwrap();
        link(primary.join("src/away"));
        link(extra.join("away"));
        let gate = Gate::test_related_workspace(&root, &extra, true);
        let waits = async |raw: Value, command: &str| {
            assert!(gate.permits_command(&raw), "{raw}");
            let answer = gate.ask_command(&raw, command);
            match timeout(Duration::from_millis(200), answer).await {
                Ok(answer) => {
                    assert_eq!(answer, Ok(true), "{command}");
                    false
                }
                Err(_) => true,
            }
        };
        let src = primary.join("src");
        for (raw, command) in [
            (json!({"cwd":src}), "rm -rf away/"),
            (json!({"cwd":"src"}), "rm -rf away/"),
            (json!({"cwd":extra}), "rm -rf away/"),
            (json!({"cwd":src}), "mv away/a.txt b.txt"),
            // Nobody knows in which folder this runs.
            (json!({}), "rm -rf dist"),
            (json!({"cwd":null}), "mv a.txt b.txt"),
            (json!({"cwd":primary,"workdir":src}), "rm -rf dist"),
        ] {
            assert!(waits(raw.clone(), command).await, "{raw}: {command}");
        }
        for (raw, command) in [
            (json!({"cwd":primary}), "rm -rf dist"),
            (json!({"cwd":""}), "rm -rf dist"),
            (json!({"cwd":src}), "rm -rf inner/"),
            (json!({"cwd":src,"workdir":"src"}), "rm -rf inner/"),
            (json!({"cwd":extra}), "rm -rf dist/"),
            (json!({}), "ls src"),
        ] {
            assert!(!waits(raw.clone(), command).await, "{raw}: {command}");
        }
    }

    #[tokio::test]
    async fn targeted_review_requires_managed_checks_but_keeps_git_inspection() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let gate = Gate::test_related_workspace(&root, &root.join("extra"), false);
        {
            let mut s = gate.shared.lock().unwrap();
            let run = &mut s.data["rooms"][0]["nativeRun"];
            run["requiresEdit"] = json!(true);
            run["steps"][0]["stepId"] = json!("review");
        }
        let ask = |cmd| gate.ask("명령 실행", cmd, true);
        assert_eq!(ask("npm test").await, Ok(true));
        for issue in ["recheck", "insufficient_evidence"] {
            gate.shared.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][0]["reviewCorrection"] =
                json!({"runId":"run","issue":issue,"checkIds":["review"]});
            assert_eq!(ask("git status --short").await, Ok(true));
            for cmd in [
                "npm test",
                "cargo build",
                "npm run typecheck",
                "node --test tests/example.js",
                "git status && npm test",
            ] {
                assert_eq!(
                    timeout(Duration::from_secs(1), ask(cmd)).await.unwrap(),
                    Err("WORKSPACE_COMMAND_BLOCKED"),
                    "{issue}: {cmd}"
                );
            }
            assert!(gate.shared.lock().unwrap().tool_access.pending.is_empty());
        }
        gate.shared.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][0]["reviewCorrection"]
            ["runId"] = json!("previous");
        assert_eq!(ask("cargo build").await, Ok(true));
    }

    #[test]
    fn restricted_provider_shell_never_runs_in_a_related_checkout() {
        for auto_work in [false, true] {
            let tmp = tempfile::tempdir_in(crate::tools::home().unwrap()).unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let extra = root.join("sibling-infra");
            let nested = extra.join("terraform/dev");
            std::fs::create_dir_all(&nested).unwrap();
            let gate = Gate::test_related_workspace(&root, &extra, auto_work);
            if auto_work {
                gate.shared.lock().unwrap().data["rooms"][0]["nativeRun"]["requestedMode"] =
                    json!("auto");
            }
            assert!(gate.permits_command(&json!({"cwd":gate.cwd,"command":"git status"})));
            for raw in [
                json!({"Cwd":nested, "CommandLine":"npm test"}),
                json!({"cwd":extra, "command":"git diff --stat"}),
                json!({"workingDirectory":extra, "command":"git status --short"}),
                json!({"cwd":gate.cwd, "Cwd":extra, "command":"git status"}),
                json!({"CommandLine":format!("git -C '{}' status --short", extra.display())}),
                json!({"command":format!("cd '{}' && npm test", nested.display())}),
            ] {
                assert!(!gate.permits_command(&raw), "{raw}");
            }
        }
    }
}
