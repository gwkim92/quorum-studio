//! Session API routing and dispatch. No message text, account credentials,
//! workspace paths or mutable session objects cross this boundary.
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

type Result = std::result::Result<Value, &'static str>;
const INVALID: &str = "invalid session request";
fn parse<T: serde::de::DeserializeOwned>(input: Value) -> std::result::Result<T, &'static str> {
    serde_json::from_value(input).map_err(|_| INVALID)
}

fn identifier(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}
fn media(file: &str) -> bool {
    const TYPES: &[&str] = &[
        "png", "jpg", "jpeg", "webp", "gif", "mp4", "m4v", "mov", "webm", "pdf", "docx", "xlsx",
        "pptx", "hwp", "hwpx", "txt", "md", "csv", "tsv", "json", "doc", "xls", "ppt",
    ];
    file.split_once('.').is_some_and(|(id, ext)| {
        identifier(id) && TYPES.contains(&ext.to_ascii_lowercase().as_str())
    })
}

pub fn route(input: Value) -> Result {
    let Some(tail) = input["path"]
        .as_str()
        .and_then(|s| s.strip_prefix("/api/rooms/"))
    else {
        return Ok(Value::Null);
    };
    let parts: Vec<_> = tail.split('/').collect();
    let room = parts[0];
    if room.is_empty() || !room.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Ok(Value::Null);
    }
    let allowed = match &parts[1..] {
        [] => true,
        [action] => matches!(
            *action,
            "events"
                | "message"
                | "mail"
                | "stop"
                | "steer"
                | "settings"
                | "approve-plan"
                | "dismiss-plan"
                | "retry-task"
                | "resolve-task"
                | "ack-failure"
                | "retry-message"
                | "mcp-permission"
                | "mcp-allowed"
                | "project-mcp"
                | "reset-session"
                | "git-info"
                | "diff"
                | "delete"
                | "files"
                | "restore-file"
                | "rollback"
                | "restore-step"
                | "worktree-merge"
                | "worktree-remove"
                | "git-workflow"
                | "git-commit"
                | "git-pr"
                | "decisions"
                | "consensus-decide"
                | "memory"
                | "markdown-memory"
                | "external-sessions"
                | "adopt-session"
                | "automations"
                | "rules"
                | "compact"
                | "tree"
                | "file"
                | "symbols"
                | "diagnostics"
                | "daemons"
                | "artifacts"
                | "attachments"
                | "terminal"
        ),
        ["daemons", "stop"] | ["artifacts", "delete"] | ["automations", "delete" | "toggle"] => {
            true
        }
        ["automations", id, "trigger"] | ["mail", id] => identifier(id),
        ["attachments", file] => media(file),
        _ => false,
    };
    Ok(if allowed { json!(parts) } else { Value::Null })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    mode: String,
    preset: Option<bool>,
    task: Option<bool>,
    from_room: Option<bool>,
    computer: Option<bool>,
    invalid_computer: bool,
    worktree: bool,
}

pub fn message(input: Value) -> Result {
    let m: Message = parse(input)?;
    let mode = m.mode.as_str();
    let denial = if !matches!(
        mode,
        "auto" | "discuss" | "plan" | "work" | "team" | "consensus" | "ship" | "heal-ci"
    ) {
        "mode"
    } else if m.preset == Some(false) {
        "preset"
    } else if m.preset.is_some() && !matches!(mode, "consensus" | "auto") {
        "presetMode"
    } else if m.task == Some(false)
        || m.from_room.is_some() && (m.from_room == Some(false) || m.task != Some(true))
    {
        "task"
    } else if m.invalid_computer {
        "computer"
    } else if m.worktree && (mode != "team" || m.task.is_some()) {
        "worktree"
    } else if mode == "consensus" && m.task.is_some() {
        "consensusTask"
    } else if mode == "consensus" && m.computer == Some(true) {
        "consensusComputer"
    } else {
        return Ok(Value::Null);
    };
    Ok(json!(denial))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dispatch {
    mode: String,
    enabled: Vec<String>,
    limited: Vec<String>,
    preferred: Option<String>,
    previous: Option<String>,
    computer: bool,
    mail: bool,
    mentioned: Vec<String>,
    selection: Option<Vec<String>>,
    task: Option<String>,
}

pub fn dispatch(input: Value) -> Result {
    let d: Dispatch = parse(input)?;
    let first = d.enabled.first().ok_or(INVALID)?;
    let preferred = d
        .preferred
        .as_ref()
        .filter(|p| d.enabled.contains(p))
        .or_else(|| d.enabled.iter().find(|a| *a == "codex"))
        .unwrap_or(first);
    let healthy = |id: &&String| !d.limited.contains(id);
    let lead = if d.limited.contains(preferred) {
        d.enabled
            .iter()
            .filter(healthy)
            .find(|a| *a == "codex")
            .or_else(|| d.enabled.iter().find(healthy))
            .unwrap_or(preferred)
    } else {
        preferred
    };
    let speaker = d
        .previous
        .as_ref()
        .filter(|id| !d.computer && d.mode == "discuss" && d.enabled.contains(id) && healthy(id))
        .unwrap_or(lead);
    let mut mentioned = d.mentioned;
    if d.mail {
        mentioned.push(lead.clone());
    }
    let ids = match d.mode.as_str() {
        "auto" => vec![lead.clone()],
        "team" => d.enabled.clone(),
        "consensus" if mentioned.len() < 2 => d.enabled.clone(),
        "consensus" => mentioned.clone(),
        _ => {
            if let Some(selection) = d.selection {
                selection
            } else if let Some(task) = d.task {
                vec![task]
            } else if !mentioned.is_empty() {
                mentioned.clone()
            } else {
                vec![speaker.clone()]
            }
        }
    };
    Ok(json!({"coordinator":lead,"ids":ids,"mentioned":mentioned}))
}

#[derive(Deserialize)]
struct Candidate {
    strength: u32,
    mentioned: bool,
    recent: bool,
}
#[derive(Deserialize)]
struct Resume {
    candidates: Vec<Candidate>,
    named: bool,
    quoted: bool,
}

pub fn resume(input: Value) -> Result {
    let Resume {
        candidates,
        named,
        quoted,
    } = parse(input)?;
    let max = candidates
        .iter()
        .map(|c| c.strength)
        .max()
        .unwrap_or_default();
    let mut choices: Vec<_> = candidates
        .iter()
        .enumerate()
        .filter_map(|(i, c)| (c.strength == max && (!named || c.mentioned)).then_some(i))
        .collect();
    // A title pointing at a different participant is never auto-resolved.
    if named && max > 0 && choices.is_empty() {
        choices.extend((0..candidates.len()).filter(|&i| candidates[i].strength == max));
        choices.extend((0..candidates.len()).filter(|&i| candidates[i].mentioned));
        return Ok(json!({"indices":choices,"ambiguous":true}));
    }
    let unknown = quoted && max == 0;
    if !unknown && max == 0 && choices.iter().any(|&i| candidates[i].recent) {
        choices.retain(|&i| candidates[i].recent);
    }
    Ok(json!({"indices":choices,"ambiguous":unknown || choices.len()!=1}))
}

#[derive(Deserialize)]
struct Queue {
    status: String,
    active: bool,
    armed: bool,
}
pub fn queue(input: Value) -> Result {
    let q: Queue = parse(input)?;
    Ok(json!(match q.status.as_str() {
        "started" if !q.active => "stop",
        "waiting" if !q.armed => "hold",
        "waiting" => "check",
        _ => "skip",
    }))
}

#[derive(Deserialize)]
struct Ready {
    required: Vec<(String, Option<String>)>,
    baseline: Vec<(String, String)>,
    overlap: bool,
}
pub fn ready(input: Value) -> Result {
    let r: Ready = parse(input)?;
    let old: HashSet<_> = r.baseline.into_iter().collect();
    let waiting = r
        .required
        .into_iter()
        .position(|(id, run)| run.is_some_and(|run| old.contains(&(id, run))));
    if let Some(i) = waiting {
        return Ok(json!({"state":"wait","index":i}));
    }
    Ok(json!({"state":if r.overlap {"busy"}else{"ready"}}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    mode: String,
    task: bool,
    demo: bool,
    mentions: usize,
    team_reply: bool,
    computer: bool,
}
pub fn entry(input: Value) -> Result {
    let e: Entry = parse(input)?;
    Ok(json!(
        if e.mode == "auto" && !e.task && !e.demo && e.mentions != 1 && !e.team_reply {
            "coordinator"
        } else if !e.computer && !e.task && matches!(e.mode.as_str(), "auto" | "discuss") {
            "continuation"
        } else {
            "direct"
        }
    ))
}

#[derive(Deserialize)]
struct Approval {
    current: bool,
    total: usize,
    choices: Vec<(Option<usize>, usize)>,
}

// Only indices and UTF-16 lengths enter the engine. A re-ordered request
// cannot change execution order or substitute a different agent.
pub fn approval(input: Value) -> Result {
    let a: Approval = parse(input)?;
    if !a.current {
        return Ok(json!({"error":"stale"}));
    }
    if a.choices.is_empty() || a.choices.len() > a.total {
        return Ok(json!({"error":"empty"}));
    }
    let mut unique = HashSet::new();
    let mut order = Vec::new();
    for (i, (task, len)) in a.choices.into_iter().enumerate() {
        let Some(index) = task.filter(|idx| *idx < a.total && unique.insert(*idx)) else {
            return Ok(json!({"error":"choice"}));
        };
        if !(1..=2000).contains(&len) {
            return Ok(json!({"error":"choice"}));
        }
        order.push((index, i));
    }
    order.sort_unstable();
    Ok(json!({"order":order}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_routes_never_alias_writes() {
        let id = "a".repeat(36);
        assert!(media(&format!("{id}.pdf")));
        assert!(media(&format!("{id}.HWPX")));
        assert!(!media(&format!("{id}.pdf.html")));
        assert!(!media(&format!("../{id}.md")));
        for tail in [
            "delete",
            "message",
            "retry-task",
            "stop",
            "reset-session",
            "approve-plan",
        ] {
            assert_eq!(
                route(json!({"path":format!("/api/rooms/r/{tail}/{id}")})).unwrap(),
                Value::Null
            );
        }
        assert_eq!(
            route(json!({"path":format!("/api/rooms/r/automations/{id}/trigger")})).unwrap(),
            json!(["r", "automations", id, "trigger"])
        );
    }

    #[test]
    fn approvals_are_current_unique_and_ordered() {
        let run = |current: bool, choices: Value| {
            approval(json!({"current":current,"total":3,"choices":choices})).unwrap()
        };
        assert_eq!(
            run(true, json!([[2, 10], [0, 2000]])),
            json!({"order":[[0,1],[2,0]]})
        );
        assert_eq!(run(false, json!([]))["error"], "stale");
        assert_eq!(run(true, json!([]))["error"], "empty");
        for choices in [
            json!([[0, 1], [0, 1]]),
            json!([[1, 0]]),
            json!([[3, 2]]),
            json!([[null, 4]]),
            json!([[0, 2001]]),
        ] {
            assert_eq!(run(true, choices)["error"], "choice");
        }
    }

    #[test]
    fn stale_or_unarmed_followups_cannot_start() {
        assert_eq!(
            queue(json!({"status":"waiting","active":false,"armed":false})).unwrap(),
            "hold"
        );
        assert_eq!(
            queue(json!({"status":"started","active":false,"armed":true})).unwrap(),
            "stop"
        );
        assert!(queue(json!({"status":"waiting"})).is_err());
        let old = json!([["first", "1"], ["second", "1"]]);
        let check = |required: Value, overlap: bool| {
            ready(json!({"required":required,"baseline":old,"overlap":overlap})).unwrap()
        };
        assert_eq!(
            check(json!([["first", "2"], ["second", "1"]]), true),
            json!({"state":"wait","index":1})
        );
        assert_eq!(check(json!([["first", "2"]]), true)["state"], "busy");
        assert_eq!(check(json!([["first", "2"]]), false)["state"], "ready");
    }

    #[test]
    fn conflicting_title_and_agent_require_confirmation() {
        let rows = json!([{"strength":8,"mentioned":false,"recent":false},
            {"strength":0,"mentioned":true,"recent":true}]);
        assert_eq!(
            resume(json!({"named":true,"quoted":false,"candidates":rows})).unwrap(),
            json!({"ambiguous":true,"indices":[0,1]})
        );
        assert!(dispatch(json!({})).is_err());
    }
}
