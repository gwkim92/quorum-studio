//! A request that nobody answered. The step stops, which frees its run slot
//! and the project. The next attempt shows the same request before the agent
//! starts, while the person who pressed continue is still there. The answer
//! counts for that attempt only and is never stored.
use super::{refusal::Refusal, *};
use rooms::contains_credential;

const UNANSWERED: &str =
    "확인 요청에 답이 없어 멈췄습니다. 이어서 진행하면 같은 요청을 다시 표시합니다.";

/// What the chat says about a step that such a request has stopped. Nothing
/// has to be allowed first, so the usual advice about permissions is wrong.
pub(crate) fn unanswered(step: &Value) -> Option<&'static str> {
    (step["errorDetail"] == UNANSWERED).then_some(UNANSWERED)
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
            (_, None) => "답을 받지 못했습니다. 지금도 필요하면 다시 요청하세요.",
            ("userAction", Some(true)) => "사용자가 완료했다고 확인했습니다.",
            ("userAction", Some(false)) => "사용자가 건너뛰었습니다. 같은 요청을 반복하지 마세요.",
            // It opens the whole turn, which has nothing left to ask for.
            (_, Some(true)) if permission.is_some() => {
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

    /// What the agent of this step has to know about requests of the last
    /// attempt.
    pub(crate) fn notes(&self, room: &Value, index: usize) -> String {
        let run = &room["nativeRun"];
        let answered = self
            .replies
            .iter()
            .filter(|r| room["id"] == r.room && run["id"] == r.run_id && r.index == index)
            .map(Reply::note);
        let refused = refusal::note(&run["steps"][index], &run["id"]);
        answered.chain(refused).collect()
    }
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
        let secret = contains_credential(&ask.extra.above(ask.tool))
            || ask.why.is_some_and(contains_credential);
        step["heldRequest"] = if secret {
            Value::Null
        } else {
            json!({"kind":ask.kind.name(),"server":ask.server,"tool":ask.tool,"extra":ask.extra.store(),"why":ask.why,
                "dir":ask.dir.store()})
        };
        step["resultStatus"] = json!("blocked");
        step["blockedReason"] = json!("permission");
        step["errorDetail"] = json!(UNANSWERED);
        let (kind, request) = (ask.kind.name(), ask.subject());
        refusal::record(step, &self.run_id, kind, &request, Refusal::Unanswered);
        s.changed();
        if let Some(turn) = &self.turn {
            turn.held.send_replace(true);
        }
        Ok(())
    }

    async fn offer(&self, held: &Value) -> Result<Option<bool>> {
        let text = |key: &str| held[key].as_str().unwrap_or_default();
        let kind = Kind::ALL
            .into_iter()
            .find(|kind| held["kind"] == kind.name());
        let answer = match kind {
            Some(Kind::Capability) if text("tool") != "computerUse" => {
                self.ask_capability(text("tool"), text("why"), true).await
            }
            Some(kind @ (Kind::Tool | Kind::Shell | Kind::Daemon)) => {
                let ask = Ask {
                    extra: Extra::parse(&held["extra"]).unwrap_or_default(),
                    dir: RunDir::load(&held["dir"]),
                    again: true,
                    ..Ask::new(kind, text("server"), text("tool"))
                };
                self.request(&ask).await
            }
            _ => return Ok(None),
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
        let kind = Kind::ALL
            .into_iter()
            .find(|kind| held["kind"] == kind.name());
        let permissions = s.tool_access.permissions(room(&s, &self.room)?);
        let replies = &mut s.tool_access.replies;
        replies.retain(|old| old.room != self.room || old.run_id == self.run_id);
        replies.extend(kind.map(|kind| Reply {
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

/// Show the unanswered request of the last attempt again. Returns the
/// permission with which the step must continue, if one was approved.
pub(crate) async fn offer_held(
    shared: &Shared,
    id: &str,
    index: usize,
    project: &Path,
    write: bool,
) -> Result<Option<String>> {
    let held = {
        let s = shared.lock().map_err(|_| "STATE")?;
        room(&s, id)?["nativeRun"]["steps"][index]["heldRequest"].clone()
    };
    if !held.is_object() {
        return Ok(None);
    }
    let Some(gate) = Gate::open(shared, id, index, project, write)? else {
        return Ok(None);
    };
    let allowed = gate.offer(&held).await?;
    // A permission opens the whole turn. Every other answer covers one
    // repetition of the same request.
    let key = held["tool"].as_str().filter(|key| {
        allowed == Some(true) && held["kind"] == Kind::Capability.name() && *key != "userAction"
    });
    gate.settle(&held, allowed, key.is_some())?;
    Ok(key.map(str::to_owned))
}
