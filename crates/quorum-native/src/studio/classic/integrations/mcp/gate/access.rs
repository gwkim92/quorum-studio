//! The user's side of a gate: open cards, answers for the room and the turns
//! that wait. Nothing here is stored except a permission the user keeps.
use super::*;

#[derive(PartialEq, Clone)]
pub(super) struct Grant {
    pub(super) room: String,
    pub(super) workspace: String,
    pub(super) profile: String,
    pub(super) selection: String,
    pub(super) agent: String,
    pub(super) server: String,
    pub(super) request: Request,
    /// With the places to which its names led when the user kept it.
    pub(super) extra: Extra,
}
impl Grant {
    fn matches(&self, room: &Value) -> bool {
        room["id"] == self.room && room["workspace"] == self.workspace && room["demo"] != true
    }
    fn public(&self) -> Value {
        json!({"agent":self.agent,"server":self.server,"tool":self.request.in_one()})
    }
}

/// What the user has answered on a card.
pub(super) enum Answer {
    No,
    /// With what holds for the room from now on.
    Yes(Option<Box<Grant>>),
}

pub(super) struct Pending {
    pub(super) id: String,
    pub(super) batch: Value,
    pub(super) run_id: Value,
    pub(super) index: usize,
    pub(super) key: Grant,
    pub(super) request: Value,
    pub(super) sender: oneshot::Sender<Answer>,
}

/// One running agent turn. The managed terminal and the permission tool open
/// a gate of their own for each call and share this with the turn's gate.
pub(super) struct Turn {
    pub(super) room: String,
    pub(super) run_id: Value,
    pub(super) index: usize,
    pub(super) silence: Arc<TurnWatch>,
    pub(super) held: watch::Sender<bool>,
}

#[derive(Default)]
pub(crate) struct ToolAccess {
    pub(super) pending: Vec<Pending>,
    pub(super) grants: Vec<Grant>,
    pub(super) turns: Vec<Weak<Turn>>,
    pub(super) replies: Vec<held::Reply>,
}
impl ToolAccess {
    pub(crate) fn project(&self, room: &Value, run: &mut Value) {
        let refused = refusal::of_run(&room["nativeRun"]);
        if !refused.is_empty() {
            run["refusedRequests"] = json!(refused);
        }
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
            let Some(progress) = run
                .get_mut("progress")
                .and_then(|all| all.get_mut(agent))
                .filter(|progress| progress.is_object())
            else {
                continue;
            };
            let trace = step["trace"].as_array().and_then(|a| a.last());
            if let Some(last) = trace.filter(|last| last["kind"].is_string()) {
                progress["kind"] = last["kind"].clone();
                progress["label"] = last["label"].clone();
                progress["updatedAt"] = last["at"].clone();
            }
            silence::project(step, progress);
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
    /// Everything the user allows in this room until it is withdrawn.
    pub(super) fn permissions(&self, room: &Value) -> Value {
        json!([room["nativeClassicAccess"], self.allowed(room)])
    }
    pub(super) fn keep(&mut self, grant: Grant) {
        self.grants
            .retain(|old| old.room != grant.room || old.public() != grant.public());
        self.grants.push(grant);
    }
    pub(super) fn turn(&self, room: &str, run: &Value, index: usize) -> Option<Arc<Turn>> {
        self.turns
            .iter()
            .filter_map(Weak::upgrade)
            .find(|t| t.room == room && t.run_id == *run && t.index == index)
    }
}

pub(super) fn room<'a>(s: &'a Studio, id: &str) -> Result<&'a Value> {
    s.data["rooms"]
        .as_array()
        .and_then(|a| a.iter().find(|r| r["id"] == id))
        .ok_or("ROOM_NOT_FOUND")
}

// A retry may ask as well. Every card needs a new answer, and nothing that
// was allowed before is restored by it.
pub(super) fn eligible(s: &Studio, r: &Value, index: usize, shell: bool) -> bool {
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
        && s.active
            .get(r["id"].as_str().unwrap_or(""))
            .is_some_and(|live| !*live.stop.borrow())
}

/// Take back what the user allowed for the room before.
pub(super) fn forget(s: &mut Studio, id: &str, body: &Value) -> Result<Value> {
    let n = s.tool_access.grants.len();
    s.tool_access.grants.retain(|g| {
        !(g.room == id
            && body["agent"] == g.agent
            && body["server"] == g.server
            && body["tool"] == g.request.in_one())
    });
    if s.tool_access.grants.len() == n {
        return Err("APPROVAL_EXPIRED");
    }
    s.changed();
    rooms::view(s, id)
}

/// Turn an answer for the room into its lasting permission. Only this explicit
/// choice is stored. It also holds for the steps of this run that have not
/// started, unless the run is narrower than the room for another reason.
fn keep_capability(s: &mut Studio, id: &str, capability: &str) -> Result<()> {
    let key = match capability {
        "testShell" => "allowTestShell",
        "fullAccess" => "fullAccess",
        "computerUse" if cfg!(target_os = "macos") => "computerUse",
        _ => return Err("INVALID_INPUT"),
    };
    let mut next = s.data.clone();
    let room = find(&mut next, id)?;
    let mut grant = json!({"workspace":s.project,"roomId":room["id"]});
    for field in ["allowTestShell", "fullAccess", "computerUse"] {
        grant[field] = json!(field == key || rooms::access(room, &s.project, field));
    }
    room["nativeClassicAccess"] = grant;
    if matches!(capability, "testShell" | "fullAccess") {
        workflow::approval::keep(room, &s.project)?;
    }
    s.commit(next)?;
    workflow::approval::forget(s, id);
    Ok(())
}

/// Tests that the user has switched on while a request stayed unanswered are
/// the answer to it. As in every other retry, they reach this step alone.
pub(super) fn admit_tests(s: &mut Studio, id: &str, index: usize) -> Result<()> {
    let current = room(s, id)?;
    let run = &current["nativeRun"];
    let access = workflow::current_access(current, run, &s.project);
    let task = &run["steps"][index]["taskId"];
    // A run that has permissions already was let in with exactly these.
    if access["allowTestShell"] != true
        || access["computerUse"] == true
        || !run["nativeAccess"].is_null()
        || !run["mcp"].is_null()
        || !task.is_string()
        || !eligible(s, current, index, false)
    {
        return Ok(());
    }
    let scope = json!({"taskId":task,"key":"allowTestShell","prior":null});
    let mut next = s.data.clone();
    let run = &mut find(&mut next, id)?["nativeRun"];
    run["nativeAccess"] = access;
    run["retryScope"] = scope;
    s.commit(next)
}

pub(crate) fn decide(c: &Call<'_>) -> Result<Value> {
    let mut s = c.entry.app.lock().map_err(|_| "STATE")?;
    if c.action == "mcp-allowed" {
        return forget(&mut s, c.room, c.body);
    }
    resolve(&mut s, c.room, c.body)
}

/// Answer an open card. The room, the run and the step must be the ones that
/// asked, and must still be allowed to ask.
pub(super) fn resolve(s: &mut Studio, id: &str, body: &Value) -> Result<Value> {
    let allow = body["allow"].as_bool().ok_or("INVALID_INPUT")?;
    let remember = match body.get("remember") {
        None => false,
        Some(v) => v.as_bool().ok_or("INVALID_INPUT")?,
    };
    let pos = s
        .tool_access
        .pending
        .iter()
        .position(|p| body["id"] == p.id && p.key.room == id && !p.sender.is_closed())
        .ok_or("APPROVAL_EXPIRED")?;
    let p = &s.tool_access.pending[pos];
    let r = room(s, id)?;
    if !eligible(s, r, p.index, p.request["kind"] == "shell")
        || !p.key.matches(r)
        || r["nativeRun"]["batch"] != p.batch
        || r["nativeRun"]["id"] != p.run_id
    {
        return Err("APPROVAL_EXPIRED");
    }
    if remember && (!allow || p.request["rememberable"] != true) {
        return Err("INVALID_INPUT");
    }
    let capability = p.request["capability"].as_str().map(str::to_owned);
    match capability {
        Some(capability) if remember => keep_capability(s, id, &capability)?,
        None if remember && s.tool_access.grants.len() >= 512 => return Err("CUSTOM_LIMIT"),
        _ => {}
    }
    let p = s.tool_access.pending.remove(pos);
    s.changed();
    let keeps = remember && p.request["capability"].is_null();
    let answer = if allow {
        Answer::Yes(keeps.then(|| Box::new(p.key)))
    } else {
        Answer::No
    };
    p.sender.send(answer).map_err(|_| "APPROVAL_EXPIRED")?;
    let named = matches!(
        p.request["capability"].as_str(),
        Some("testShell" | "fullAccess")
    );
    if let Some(live) = s.active.get_mut(id).filter(|_| allow && !remember && named) {
        workflow::approval::once(live, &p.request["checks"]);
    }
    Ok(json!({"decided":true}))
}
