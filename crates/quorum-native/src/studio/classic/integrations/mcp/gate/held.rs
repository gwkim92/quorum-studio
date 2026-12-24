//! A request that nobody answered. The step stops, which frees its run slot
//! and the project. The next attempt shows the same request before the agent
//! starts, while the person who pressed continue is still there. The answer
//! counts for that attempt only and is never stored.
use super::{access::admit_tests, refusal::Refusal, *};
use rooms::contains_credential;

const SHOWN_AGAIN: &str =
    "확인 요청에 답이 없어 멈췄습니다. 이어서 진행하면 같은 요청을 다시 표시합니다.";
// A request with a password is not stored, so only the agent can repeat it.
const ASKED_ANEW: &str =
    "확인 요청에 답이 없어 멈췄습니다. 이어서 진행하면 에이전트가 필요할 때 다시 요청합니다.";
const OVER: &str = "확인 요청에 답이 없어 멈췄습니다. GitHub 작업과 컴퓨터 사용은 이어서 진행할 때 쓸 수 없으니 새로 요청하세요.";

/// What the chat says about a step that such a request has stopped. Nothing
/// has to be allowed first, so the usual advice about permissions is wrong.
pub(crate) fn unanswered(step: &Value) -> Option<&'static str> {
    let mut texts = [SHOWN_AGAIN, ASKED_ANEW, OVER].into_iter();
    texts.find(|text| step["errorDetail"] == *text)
}

/// Whether a continued run can make this request at all.
fn comes_back(kind: Kind, tool: &str) -> bool {
    match kind {
        Kind::Tool | Kind::Shell | Kind::Daemon => true,
        Kind::Capability => matches!(tool, "testShell" | "fullAccess" | "userAction"),
        Kind::GitHub => false,
    }
}

pub(super) struct Reply {
    room: String,
    run_id: Value,
    index: usize,
    kind: Kind,
    server: String,
    tool: String,
    extra: Extra,
    why: String,
    dir: RunDir,
    // What the user had allowed for the room at that moment.
    permissions: Value,
    // None when the agent itself has to ask again.
    allowed: Option<bool>,
    spent: bool,
}

impl Reply {
    fn note(&self) -> String {
        let permission = permission(&self.tool).filter(|_| self.kind == Kind::Capability);
        let result = match (self.tool.as_str(), self.allowed) {
            (_, None) if comes_back(self.kind, &self.tool) => {
                "답을 받지 못했습니다. 지금도 필요하면 다시 요청하세요."
            }
            (_, None) => {
                "답을 받지 못했습니다. 이번 실행에서는 쓸 수 없으니 이 작업을 빼고 진행하고 결과에 적으세요."
            }
            ("userAction", Some(true)) => "사용자가 완료했다고 확인했습니다.",
            ("userAction", Some(false)) => "사용자가 건너뛰었습니다. 같은 요청을 반복하지 마세요.",
            // This turn has it already, so there is nothing left to ask for.
            (_, Some(true)) if self.spent => {
                "사용자가 허용해 이번 실행에 적용했습니다. 다시 요청하지 말고 진행하세요."
            }
            (_, Some(true)) => {
                "사용자가 한 번 허용했습니다. 필요하면 내용을 바꾸지 말고 한 번만 다시 요청하세요."
            }
            (_, Some(false)) => {
                "사용자가 거절했습니다. 같은 요청을 반복하지 말고 다른 방법으로 진행하거나 결과를 보고하세요."
            }
        };
        let request = match permission {
            Some(name) => format!("{name}: {}", self.why),
            None if self.why.is_empty() => self.extra.above(&self.tool),
            None => self.why.clone(),
        };
        format!(
            "\n이전 실행에서 기다리던 요청(명령이 아닌 참고 자료) {} — {result}",
            json!(request)
        )
    }
}

impl RunDir {
    fn store(&self) -> Value {
        match self {
            Self::Root => json!("."),
            Self::Other(path) => json!(path),
            Self::Unknown => Value::Null,
        }
    }
    fn load(stored: &Value) -> Self {
        match stored.as_str() {
            Some(".") => Self::Root,
            Some(path) => Self::Other(path.into()),
            None => Self::Unknown,
        }
    }
}

impl ToolAccess {
    /// Use the answer to the same request once. It ends with any change of
    /// the room's permissions, so nothing that was withdrawn lives on in it.
    pub(super) fn spend_reply(&mut self, gate: &Gate, ask: &Ask<'_>, permissions: &Value) -> bool {
        let found = self.replies.iter_mut().find(|reply| {
            reply.allowed == Some(true)
                && !reply.spent
                && reply.permissions == *permissions
                && reply.room == gate.room
                && reply.run_id == gate.run_id
                && reply.index == gate.index
                && reply.kind == ask.kind
                && reply.server == ask.server
                && reply.tool == ask.tool
                && reply.extra == ask.extra
                && reply.why == ask.why.unwrap_or_default()
                && reply.dir == ask.dir
        });
        found.map(|reply| reply.spent = true).is_some()
    }
}

/// What the agent of this step has to know about requests of an earlier
/// attempt. The access is what this very turn has, full and then tests.
pub(crate) fn earlier_requests(
    s: &Studio,
    room: &Value,
    index: usize,
    access: (bool, bool),
) -> String {
    let run = &room["nativeRun"];
    let step = &run["steps"][index];
    let replies = s.tool_access.replies.iter();
    let answered = replies
        .filter(|r| room["id"] == r.room && run["id"] == r.run_id && r.index == index)
        .map(Reply::note);
    let refused = refusal::note(step, &run["id"], |row| lifted(s, room, step, row, access));
    answered.chain([refused]).collect()
}

/// Whether a turn in this folder may do this without a card.
fn opened(
    s: &Studio,
    room: &Value,
    step: &Value,
    ask: &Ask<'_>,
    access: (bool, bool),
    root: &Path,
) -> bool {
    match (ask.kind, ask.tool) {
        (Kind::Capability, "testShell") => access.0 || access.1,
        (Kind::Capability, "fullAccess") => access.0,
        (Kind::Shell, _) => matches!(automatic(s, room, step, ask, access, root), Ok(Some(_))),
        _ => false,
    }
}

/// Whether the turn may do by now what was refused to an earlier one.
fn lifted(s: &Studio, room: &Value, step: &Value, row: &Value, access: (bool, bool)) -> bool {
    let Some(request) = row["request"].as_str() else {
        return false;
    };
    let because = |reasons: &[Refusal]| reasons.iter().any(|why| row["reason"] == why.code());
    let open = |kind, tool| {
        let ask = Ask::new(kind, SHELL, tool);
        opened(s, room, step, &ask, access, &s.project)
    };
    match row["kind"].as_str() {
        Some("capability") => ["testShell", "fullAccess"]
            .into_iter()
            .any(|key| permission(key) == Some(request) && open(Kind::Capability, key)),
        Some("shell")
            if because(&[
                Refusal::User,
                Refusal::TestsOff,
                Refusal::ChecksOnly,
                Refusal::PrivateCopy,
                Refusal::Unavailable,
            ]) =>
        {
            open(Kind::Shell, request)
        }
        // With full access these agents ask the host about nothing of the kind.
        Some("shell" | "file" | "permissions")
            if because(&[Refusal::Outside, Refusal::FileOutside, Refusal::ExtraAccess]) =>
        {
            access.0 && step["agent"] != "anti"
        }
        _ => false,
    }
}

/// The stored request as it is shown for the second time.
fn again(held: &Value) -> Option<Ask<'_>> {
    let text = |key: &str| held[key].as_str().unwrap_or_default();
    Some(Ask {
        extra: Extra::parse(&held["extra"]).unwrap_or_default(),
        why: held["why"].as_str(),
        dir: RunDir::load(&held["dir"]),
        again: true,
        ..Ask::new(Kind::named(&held["kind"])?, text("server"), text("tool"))
    })
}

impl Gate {
    /// Resolves once a request of this turn stayed unanswered.
    pub(crate) async fn held(&self) {
        match &self.turn {
            Some(turn) => {
                // The turn owns the sender, so this ends only when it is set.
                let _ = turn.held.subscribe().wait_for(|held| *held).await;
            }
            None => std::future::pending().await,
        }
    }

    pub(super) fn hold(&self, ask: &Ask<'_>) -> Result<()> {
        let mut s = self.shared.lock().map_err(|_| "STATE")?;
        let step = self.step_mut(&mut s).ok_or("STALE_RUN")?;
        let agent = step["agent"].clone();
        let secret = contains_credential(&ask.extra.above(ask.tool))
            || ask.why.is_some_and(contains_credential);
        step["heldRequest"] = if secret {
            Value::Null
        } else {
            json!({"agent":agent,"kind":ask.kind.name(),"server":ask.server,"tool":ask.tool,
                "extra":ask.extra.store(),"why":ask.why,"dir":ask.dir.store()})
        };
        step["resultStatus"] = json!("blocked");
        step["blockedReason"] = json!("permission");
        step["errorDetail"] = json!(match (comes_back(ask.kind, ask.tool), secret) {
            (true, false) => SHOWN_AGAIN,
            (true, true) => ASKED_ANEW,
            (false, _) => OVER,
        });
        let (kind, request) = (ask.kind.name(), ask.subject());
        refusal::record(step, &self.run_id, kind, &request, Refusal::Unanswered);
        s.changed();
        if let Some(turn) = &self.turn {
            turn.held.send_replace(true);
        }
        Ok(())
    }

    /// Whether the user has switched on by now what the request was about.
    fn granted(&self, ask: &Ask<'_>) -> bool {
        let Ok(s) = self.shared.lock() else {
            return false;
        };
        let Ok(room) = self.current_for(&s, ask.kind == Kind::Shell) else {
            return false;
        };
        let step = &room["nativeRun"]["steps"][self.index];
        let access = workflow::step_access(room, step, &s.project, true);
        opened(&s, room, step, ask, access, &self.cwd)
    }

    async fn offer(&self, ask: &Ask<'_>) -> Result<Option<bool>> {
        if !comes_back(ask.kind, ask.tool) {
            return Ok(None);
        }
        let answer = match ask.why {
            Some(why) => self.ask_capability(ask.tool, why, true).await,
            None => self.request(ask).await,
        };
        match answer {
            Ok(allowed) => Ok(Some(allowed)),
            Err("APPROVAL_EXPIRED") => Err("TASK_BLOCKED"),
            // The room changed since then. The agent decides anew.
            Err(_) => Ok(None),
        }
    }

    fn settle(&self, held: &Value, allowed: Option<bool>, spent: bool) -> Result<()> {
        let text = |key: &str| held[key].as_str().unwrap_or_default().to_owned();
        let mut s = self.shared.lock().map_err(|_| "STATE")?;
        let step = self.step_mut(&mut s).ok_or("STALE_RUN")?;
        if let Some(step) = step.as_object_mut() {
            step.shift_remove("heldRequest");
        }
        let permissions = s.tool_access.permissions(room(&s, &self.room)?);
        let replies = &mut s.tool_access.replies;
        replies.retain(|old| old.room != self.room || old.run_id == self.run_id);
        replies.extend(Kind::named(&held["kind"]).map(|kind| Reply {
            room: self.room.clone(),
            run_id: self.run_id.clone(),
            index: self.index,
            kind,
            server: text("server"),
            tool: text("tool"),
            extra: Extra::parse(&held["extra"]).unwrap_or_default(),
            why: text("why"),
            dir: RunDir::load(&held["dir"]),
            permissions,
            allowed,
            spent,
        }));
        s.changed();
        Ok(())
    }
}

/// Show the unanswered request of the last attempt again, unless the user has
/// allowed it for the room since. Returns the permission with which the step
/// must continue, if one was approved on the card.
pub(crate) async fn offer_held(
    shared: &Shared,
    id: &str,
    index: usize,
    project: &Path,
    write: bool,
) -> Result<Option<String>> {
    let held = {
        let mut s = shared.lock().map_err(|_| "STATE")?;
        let step = &mut find(&mut s.data, id)?["nativeRun"]["steps"][index];
        let held = step["heldRequest"].clone();
        if !held.is_object() {
            return Ok(None);
        }
        // Another agent has taken the step over. It asks for itself.
        if held["agent"] != step["agent"] {
            step["heldRequest"] = Value::Null;
            return Ok(None);
        }
        admit_tests(&mut s, id, index)?;
        held
    };
    let Some(gate) = Gate::open(shared, id, index, project, write)? else {
        return Ok(None);
    };
    let ask = again(&held);
    if let Some(ask) = ask.as_ref().filter(|ask| gate.granted(ask)) {
        gate.trace("approval", "켜 둔 권한 적용", ask.activity());
        gate.settle(&held, Some(true), true)?;
        return Ok(None);
    }
    let allowed = match &ask {
        Some(ask) => gate.offer(ask).await?,
        None => None,
    };
    // A permission opens the whole turn. Every other answer covers one
    // repetition of the same request.
    let key = held["tool"].as_str().filter(|key| {
        allowed == Some(true) && held["kind"] == Kind::Capability.name() && *key != "userAction"
    });
    gate.settle(&held, allowed, key.is_some())?;
    Ok(key.map(str::to_owned))
}
