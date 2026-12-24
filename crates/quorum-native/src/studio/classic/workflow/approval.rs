//! Tests that the user allows on a permission card while a turn is running.
//!
//! "계속 허용" is a permission of the room like any other. It counts for as long
//! as the room has it. "이번 실행만 허용" is worth the checks that the card
//! showed, for the review of the same turn. It is kept in memory with that
//! turn and ends with it.
use super::*;
use crate::studio::{Live, classic::devtools};
use devtools::{CommandScope, agent_grant, live_step};
use tokio::sync::watch;

type Grant = (CommandScope, watch::Receiver<bool>);

// What a call may say besides the command. None of it changes what is run.
const FIELDS: [&str; 4] = ["command", "checkId", "caseCoverage", "timeoutMs"];

/// The checks for a card: the one that the agent says it needs and the one of
/// the project. A command that the host does not know as a check is left out,
/// because the answer on the card would not cover it.
pub(crate) async fn offer(
    shared: &Shared,
    id: &str,
    project: &Path,
    named: Option<&str>,
) -> Result<Vec<String>> {
    let configured = {
        let s = shared.lock().map_err(|_| "STATE")?;
        let room = rows(&s.data["rooms"]).iter().find(|room| room["id"] == id);
        rooms::verification(room.ok_or("ROOM_NOT_FOUND")?).to_owned()
    };
    let own = if configured.is_empty() {
        project_test(project).await
    } else {
        Some(configured)
    };
    let mut checks = Vec::new();
    for command in named.map(str::to_owned).into_iter().chain(own) {
        if is_check(&command, project) && !checks.contains(&command) {
            checks.push(command);
        }
    }
    Ok(checks)
}

fn is_check(command: &str, project: &Path) -> bool {
    crate::terminal::is_read_only_verify_command(command, project) && !command.starts_with("git ")
}

/// The command that runs the tests of a project, if its own files declare one.
async fn project_test(project: &Path) -> Option<String> {
    let profile = pipeline::discover(project).await;
    let environment = |file: &str| {
        let mut files = rows(&profile["environment"]).iter();
        files.find(|row| row["source"] == file)
    };
    let declared = rows(&profile["test"])
        .iter()
        .find(|row| row["script"] == "test" || row["target"] == "test");
    let command = match declared.and_then(|row| row["source"].as_str()) {
        Some("package.json") => match environment("package.json").and_then(package_manager) {
            Some("pnpm") => "pnpm test",
            Some("yarn") => "yarn test",
            Some("bun") => "bun run test",
            _ => "npm test",
        },
        Some("Makefile") => "make test",
        Some(_) => "just test",
        None if environment("Cargo.toml").is_some() => "cargo test",
        None if environment("go.mod").is_some() => "go test ./...",
        None => return None,
    };
    Some(command.to_owned())
}

fn package_manager(environment: &Value) -> Option<&str> {
    let named = environment["packageManager"].as_str();
    named.and_then(|text| text.split('@').next()).or_else(|| {
        let locks = || rows(&environment["lockfiles"]).iter();
        let used = |name: &&str| {
            let mut files = locks().filter_map(Value::as_str);
            files.any(|file| file.starts_with(name))
        };
        ["pnpm", "yarn", "bun"].into_iter().find(used)
    })
}

/// The room permits tests from now on, so the rest of this turn may use them.
pub(crate) fn keep(room: &mut Value, project: &Path) -> Result<()> {
    let mut n = room["nativeRun"].take();
    let admitted = admit_tests(room, &mut n, project);
    room["nativeRun"] = n;
    admitted
}

/// The user allowed the checks on this card for the running turn alone.
pub(in crate::studio) fn once(live: &mut Live, checks: &Value) {
    let shown = rows(checks).iter().filter_map(Value::as_str);
    live.checks.extend(shown.map(str::to_owned));
}

/// The user took permissions away while the turn goes on.
pub(crate) fn lower(room: &mut Value, project: &Path) {
    if room["nativeRun"]["nativeAccess"].is_object() {
        room["nativeRun"]["nativeAccess"] = held_access(room, &room["nativeRun"], project);
    }
}

/// The permissions of the room changed. What a card allowed before that does
/// not count any more.
pub(in crate::studio) fn forget(s: &mut Studio, id: &str) {
    if let Some(live) = s.active.get_mut(id) {
        live.checks.clear();
    }
}

/// The checks that a review may run although the room does not permit tests.
pub(crate) fn approved<'a>(s: &'a Studio, id: &str, index: usize, root: &Path) -> &'a [String] {
    match live_step(s, id, index, root) {
        Ok((room, step, live))
            if runs_checks(room, step, &s.project)
                && !review_shell_access(room, step, &s.project) =>
        {
            &live.checks
        }
        _ => &[],
    }
}

/// The permission of a step for this one call. A review with nothing but an
/// approved card may run what the card showed, and nothing around it.
pub(crate) fn command_grant(
    s: &Studio,
    id: &str,
    index: usize,
    root: &Path,
    call: &Value,
) -> Result<Grant> {
    match agent_grant(s, id, index, root) {
        Err(_) if covers(approved(s, id, index, root), call) => review_grant(s, id, index, root),
        granted => granted,
    }
}

/// Whether the call is one of these checks, word for word and nothing else.
pub(crate) fn covers(checks: &[String], call: &Value) -> bool {
    let known = |(key, value): (&String, &Value)| FIELDS.contains(&key.as_str()) || value.is_null();
    call.as_object()
        .is_some_and(|fields| fields.iter().all(known))
        && checks.iter().any(|check| call["command"] == check.as_str())
}

/// Whether a review may run checks at all, no matter which.
pub(crate) fn review_grant(s: &Studio, id: &str, index: usize, root: &Path) -> Result<Grant> {
    match agent_grant(s, id, index, root) {
        Err(_) if !approved(s, id, index, root).is_empty() => {
            let (_, _, live) = live_step(s, id, index, root)?;
            Ok((CommandScope::ReadOnlyVerify, live.stop.subscribe()))
        }
        granted => granted,
    }
}

/// A review that left a check out is asked for it once more. That is of no
/// use when the card did not allow this check.
pub(crate) fn within_reach(
    s: &Studio,
    id: &str,
    index: usize,
    root: &Path,
    outcome: ReviewOutcome,
) -> ReviewOutcome {
    let checks = approved(s, id, index, root);
    let allowed = |owed: &Value| {
        let here = owed["cwd"].as_str().unwrap_or_default().is_empty();
        here && covers(checks, &json!({"command":owed["command"]}))
    };
    match outcome {
        ReviewOutcome::Correct(detail)
            if detail["issue"] == "recheck"
                && !checks.is_empty()
                && !rows(&detail["pending"]).iter().all(allowed) =>
        {
            ReviewOutcome::Blocked
        }
        outcome => outcome,
    }
}

/// The command tool of such a review.
pub(crate) fn narrow(tool: &mut Value, checks: &[String]) {
    tool["description"] =
        json!("Run one of the checks that the user approved for this run. Nothing else can run.");
    if let Some(fields) = tool["inputSchema"]["properties"].as_object_mut() {
        fields.retain(|name, _| FIELDS.contains(&name.as_str()));
    }
    tool["inputSchema"]["properties"]["command"]["enum"] = json!(checks);
}

pub(crate) fn guidance(checks: &[String]) -> String {
    format!(
        "\n사용자는 이번 실행의 검토에 다음 검사만 허용했습니다: {}. quorum_run_command의 command에 그대로 적어 실행하세요. checkId가 있으면 확인하는 필수 검사 ID를 지정하세요. 다른 명령은 실행되지 않습니다. 이 검사로 확인할 수 없는 항목은 파일을 읽어 확인하거나 not_run으로 보고하세요.",
        checks.join(", ")
    )
}

#[cfg(test)]
mod tests;
