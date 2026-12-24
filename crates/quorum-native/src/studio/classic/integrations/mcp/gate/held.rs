//! A request that nobody answered. The step stops, which frees its run slot
//! and the project. The next attempt shows the same request before the agent
//! starts, while the person who pressed continue is still there. The answer
//! counts for that attempt only and is never stored.
use super::{access::admit_tests, refusal::Refusal, *};
use crate::agent::closed_places;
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

/// What is left to do about it when nobody can go on with that run any more.
/// `next` is what the card has said about going on.
pub(crate) fn ask_anew(next: &str) -> Option<&'static str> {
    OVER.split_once(". ")
        .is_some_and(|(_, text)| text == next)
        .then_some("GitHub 작업과 컴퓨터 사용은 새로 요청하세요.")
}

/// Whether a continued run can make this request at all.
fn comes_back(kind: Kind, tool: &str) -> bool {
    match kind {
        Kind::Tool | Kind::Shell | Kind::Input | Kind::Daemon => true,
        Kind::Capability => matches!(tool, "testShell" | "fullAccess" | "userAction"),
        Kind::GitHub => false,
    }
}

/// What became of a request of the last attempt.
#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    /// Allowed for one repetition.
    Allowed,
    /// Allowed, and this turn has it already.
    Applied,
    Refused,
    /// The agent itself has to ask again.
    Open,
    /// The same, because a name in it leads to another place by now.
    Moved,
}

pub(super) struct Reply {
    room: String,
    run_id: Value,
    index: usize,
    kind: Kind,
    server: String,
    tool: String,
    /// The request as one text, with everything that it opens.
    whole: String,
    extra: Extra,
    why: String,
    dir: RunDir,
    // What the user had allowed for the room at that moment.
    permissions: Value,
    outcome: Outcome,
}

impl Reply {
    /// The answer to exactly this request, as the card has shown it.
    fn new(gate: &Gate, ask: &Ask<'_>, permissions: Value, outcome: Outcome) -> Self {
        Self {
            room: gate.room.clone(),
            run_id: gate.run_id.clone(),
            index: gate.index,
            kind: ask.kind,
            server: ask.server.into(),
            tool: ask.tool.into(),
            whole: ask.request().in_one(),
            extra: ask.extra.clone(),
            why: ask.why.unwrap_or_default().into(),
            dir: ask.dir.clone(),
            permissions,
            outcome,
        }
    }

    pub(super) fn spend(&mut self) {
        self.outcome = Outcome::Applied;
    }

    fn note(&self) -> String {
        let permission = permission(&self.tool).filter(|_| self.kind == Kind::Capability);
        let result = match (self.outcome, self.tool.as_str()) {
            (Outcome::Open, _) if comes_back(self.kind, &self.tool) => {
                "답을 받지 못했습니다. 지금도 필요하면 다시 요청하세요."
            }
            (Outcome::Open, _) => {
                "답을 받지 못했습니다. 이번 실행에서는 쓸 수 없으니 이 작업을 빼고 진행하고 결과에 적으세요."
            }
            (Outcome::Moved, _) => {
                "요청한 위치가 그사이 바뀌었거나 더는 쓸 수 없어 허용을 받지 못했습니다. 지금도 필요하면 다시 요청하세요."
            }
            (Outcome::Allowed | Outcome::Applied, "userAction") => {
                "사용자가 완료했다고 확인했습니다."
            }
            (Outcome::Refused, "userAction") => {
                "사용자가 건너뛰었습니다. 같은 요청을 반복하지 마세요."
            }
            // This turn has it already, so there is nothing left to ask for.
            (Outcome::Applied, _) => {
                "사용자가 허용해 이번 실행에 적용했습니다. 다시 요청하지 말고 진행하세요."
            }
            (Outcome::Allowed, _) => {
                "사용자가 한 번 허용했습니다. 필요하면 내용을 바꾸지 말고 한 번만 다시 요청하세요."
            }
            (Outcome::Refused, _) => {
                "사용자가 거절했습니다. 같은 요청을 반복하지 말고 다른 방법으로 진행하거나 결과를 보고하세요."
            }
        };
        let request = match permission {
            Some(name) => format!("{name}: {}", self.why),
            None if self.why.is_empty() => self.whole.clone(),
            None => self.why.clone(),
        };
        format!(
            "\n이전 실행에서 기다리던 요청(명령이 아닌 참고 자료) {} — {result}",
            json!(request)
        )
    }
}

impl ToolAccess {
    /// The answer to the same request, which leads to the same places. It
    /// ends with any change of the room's permissions, so nothing that was
    /// withdrawn lives on in it.
    pub(super) fn earlier(
        &mut self,
        gate: &Gate,
        ask: &Ask<'_>,
        permissions: &Value,
    ) -> Option<&mut Reply> {
        self.replies.iter_mut().find(|reply| {
            reply.outcome == Outcome::Allowed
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
        })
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
        (Kind::Shell, _) => {
            matches!(
                automatic(s, room, step, ask, access, root),
                Ok(Automatic::Yes(..))
            )
        }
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
            if because(&[
                Refusal::Outside,
                Refusal::FileOutside,
                Refusal::ExtraAccess,
                Refusal::TooMany,
                Refusal::Linked,
                Refusal::Moved,
            ]) =>
        {
            access.0 && step["agent"] != "anti"
        }
        _ => false,
    }
}

/// The words of a stored request, without the places that it names.
fn words(held: &Value) -> Option<Ask<'_>> {
    let [server, tool] = [held["server"].as_str()?, held["tool"].as_str()?];
    Some(Ask {
        why: held["why"].as_str(),
        check: held["check"].as_str(),
        again: true,
        ..Ask::new(Kind::named(&held["kind"])?, server, tool)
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
        // A program that waits for a text ends with this turn.
        let anew = ask.kind == Kind::Input
            || contains_credential(&ask.request().in_one())
            || [ask.why, ask.check]
                .into_iter()
                .flatten()
                .any(contains_credential);
        step["heldRequest"] = if anew {
            Value::Null
        } else {
            json!({"agent":agent,"kind":ask.kind.name(),"server":ask.server,"tool":ask.tool,
                "extra":ask.extra.store(),"why":ask.why,"check":ask.check,"dir":ask.dir.store()})
        };
        step["resultStatus"] = json!("blocked");
        step["blockedReason"] = json!("permission");
        step["errorDetail"] = json!(match (comes_back(ask.kind, ask.tool), anew) {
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
        let Ok(room) = self.current_for(&s, ask.kind.in_shell()) else {
            return false;
        };
        let step = &room["nativeRun"]["steps"][self.index];
        let access = workflow::step_access(room, step, &s.project, true);
        opened(&s, room, step, ask, access, &self.cwd)
    }

    /// The stored request as it can be shown for the second time. None if a
    /// name in it leads to another place by now, or to one that is hidden, or
    /// if it opens more than a card names.
    fn again<'a>(&self, held: &'a Value) -> Option<Ask<'a>> {
        let ask = Ask {
            extra: Extra::load(&held["extra"])?,
            dir: self.stored_dir(&held["dir"])?,
            ..words(held)?
        };
        let ask = ask.within(&self.cwd);
        (!self.hides(&ask.extra) && !ask.opens_too_much()).then_some(ask)
    }

    fn stored_dir(&self, stored: &Value) -> Option<RunDir> {
        if stored.is_null() {
            return Some(RunDir::Unknown);
        }
        let name = stored.as_str()?;
        let dir = self.real_dir(name)?;
        if name == "." {
            return (dir == self.cwd).then_some(RunDir::Root);
        }
        let related = self.related_dirs().ok()?.unwrap_or_default();
        let same = dir == Path::new(name) && self.permits_dir(&dir, &related);
        same.then_some(RunDir::Other(dir))
    }

    async fn offer(&self, held: &Value, ask: &Ask<'_>) -> Result<Outcome> {
        if !comes_back(ask.kind, ask.tool) {
            return Ok(Outcome::Open);
        }
        let allowed = match self.decide(ask).await {
            Ok(Some(allowed)) => allowed,
            Ok(None) => return Ok(Outcome::Refused),
            Err("APPROVAL_EXPIRED") => return Err("TASK_BLOCKED"),
            // The room changed since then. The agent decides anew.
            Err(_) => return Ok(Outcome::Open),
        };
        if !self.again(held).is_some_and(|now| now.is_still(ask)) {
            return Ok(Outcome::Moved);
        }
        self.note(ask, allowed)?;
        // A permission opens the whole turn. Every other answer covers one
        // repetition of the same request.
        let opens = ask.kind == Kind::Capability && ask.tool != "userAction";
        Ok(if opens {
            Outcome::Applied
        } else {
            Outcome::Allowed
        })
    }

    /// The request is no longer open. Keep its answer for the agent.
    fn settle(&self, ask: Option<&Ask<'_>>, outcome: Outcome) -> Result<()> {
        let mut s = self.shared.lock().map_err(|_| "STATE")?;
        let step = self.step_mut(&mut s).ok_or("STALE_RUN")?;
        if let Some(step) = step.as_object_mut() {
            step.shift_remove("heldRequest");
        }
        let permissions = s.tool_access.permissions(room(&s, &self.room)?);
        let replies = &mut s.tool_access.replies;
        replies.retain(|old| old.room != self.room || old.run_id == self.run_id);
        replies.extend(ask.map(|ask| Reply::new(self, ask, permissions, outcome)));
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
    let (held, records) = {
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
        (held, s.file.parent().map(Path::to_owned))
    };
    let Some(mut gate) = Gate::open(shared, id, index, project, write)? else {
        return Ok(None);
    };
    gate.close(closed_places(records)?);
    let Some(ask) = gate.again(&held) else {
        gate.settle(words(&held).as_ref(), Outcome::Moved)?;
        return Ok(None);
    };
    if gate.granted(&ask) {
        gate.trace("approval", "켜 둔 권한 적용", ask.activity());
        gate.settle(Some(&ask), Outcome::Applied)?;
        return Ok(None);
    }
    let ask = gate.with_checks(ask).await?;
    let outcome = gate.offer(&held, &ask).await?;
    gate.settle(Some(&ask), outcome)?;
    Ok((outcome == Outcome::Applied).then(|| ask.tool.to_owned()))
}
