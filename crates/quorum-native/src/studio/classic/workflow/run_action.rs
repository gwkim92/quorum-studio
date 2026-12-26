//! What the user can still do with an ended run. The list that the screen
//! shows and the route that carries it out share the same conditions, so a
//! button never leads to a refusal the host could have foreseen.
use super::super::recovery;
use super::*;
use crate::studio::{dispatch, kept};

/// Work that ended without a result the user can rely on.
pub(in crate::studio::classic) fn needs_user(state: &str) -> bool {
    matches!(
        state,
        "needs_fix" | "merge_pending" | "blocked" | "unverified" | "failed" | "interrupted"
    )
}

/// The record of a run that is done although its last review proved nothing, as
/// if that review had ended it. Only this review starts again. A private copy
/// is gone by then, and its result is a part of the project.
fn before_last_check(n: &Value) -> Option<Value> {
    let review = rows(&n["steps"]).last()?;
    let again = n["status"] == "done"
        && n["classic"] == true
        && n["write"] == true
        && n["isolated"] != true
        && n["awaitingReply"] != true
        && !n["accepted"].is_object()
        && n["proof"]["status"] == "unverified"
        && review["role"] == "review"
        && review["status"] == "done";
    again.then(|| {
        let mut n = n.clone();
        let review = n["steps"].as_array_mut().and_then(|steps| steps.last_mut());
        for ended in review.into_iter() {
            ended["status"] = json!("failed");
            ended["error"] = json!("REVIEW_BLOCKED");
        }
        n["status"] = json!("failed");
        n["error"] = json!("REVIEW_BLOCKED");
        // Findings wait for the user, who has the result already.
        n["checkedAgain"] = json!(true);
        n["verifyOnly"] = json!(true);
        n
    })
}

/// The user gave the permission for tests in the settings after this run.
fn gained_tests(room: &Value, n: &Value) -> bool {
    let project = Path::new(room["workspace"].as_str().unwrap_or_default());
    n["proof"]["cause"] == "permission_tests"
        && !permits_tests(shared_access(n))
        && permits_tests(&current_access(room, n, project))
}

pub(super) fn unfinished(n: &Value) -> impl Iterator<Item = &Value> {
    rows(&n["steps"]).iter().filter(|s| s["status"] != "done")
}

/// Ended without the result that was asked for, and there is a way on.
pub(super) fn open(room: &Value, n: &Value) -> bool {
    n["classic"] == true
        && outcome::verdict(room, n).is_some_and(|v| {
            needs_user(v.state) || v.state == "stopped" && unfinished(n).next().is_some()
        })
}

/// Later turns that only answer a question must not hide work that is still
/// open. New work in the same room replaces it. A copy of its own already
/// stays with the run that owns it.
pub(super) fn keep_open(room: &mut Value, next: &Value) {
    if next["write"] == true && next["deciding"] != true {
        return replace_open(room);
    }
    let n = &room["nativeRun"];
    if n["batch"] != next["batch"] && n["write"] == true && n["isolated"] != true && open(room, n) {
        room["nativeOpenRun"] = n.clone();
    }
}

/// The same for a turn that is in the place of the earlier run already.
pub(crate) fn leave_open(room: &mut Value, earlier: Value) {
    let next = std::mem::replace(&mut room["nativeRun"], earlier);
    keep_open(room, &next);
    room["nativeRun"] = next;
}

pub(super) fn replace_open(room: &mut Value) {
    if let Some(fields) = room.as_object_mut() {
        fields.shift_remove("nativeOpenRun");
    }
}

/// The newest run that still needs the user, unless it is the latest one.
pub(in crate::studio::classic) fn open_run(s: &Studio, room: &Value) -> Value {
    let n = &room["nativeOpenRun"];
    if !n.is_object() || n["id"] == room["nativeRun"]["id"] {
        return Value::Null;
    }
    let mut out = project_run(room, n);
    if !out["outcome"]["state"].as_str().is_some_and(needs_user) {
        return Value::Null;
    }
    fill_in(s, room, n, &mut out["outcome"]);
    json!({"id":out["id"],"status":out["status"],"outcome":out["outcome"]})
}

/// Fill in the actions of the latest run.
pub(in crate::studio::classic) fn offer(s: &Studio, room: &Value, out: &mut Value) {
    if out["outcome"].is_object() {
        fill_in(s, room, &room["nativeRun"], &mut out["outcome"]);
        if recovery::resumes(s, room) {
            out["outcome"]["resumes"] = json!(true);
        }
    }
}

fn fill_in(s: &Studio, room: &Value, n: &Value, result: &mut Value) {
    let missing = choices(room, n, result)
        .iter()
        .any(|id| held_back(s, room, n, id) && possible(s, room, n, result, id));
    result["actions"] = offered(s, room, n, result);
    tell_of_the_rest(room, &n["id"], result);
    if missing {
        tell_of_sharing(result);
    }
}

const WHILE_SHARED: &str = "이 세션을 다른 기기와 공유하는 동안에는 일부 버튼이 나타나지 않습니다. Mac에서 원격 접속을 끄면 다시 나타납니다.";

/// Why the card has less than usual, and how to change that.
fn tell_of_sharing(result: &mut Value) {
    let mut notes = rows(&result["notes"]).to_vec();
    notes.push(json!(WHILE_SHARED));
    result["notes"] = Value::Array(notes);
}

const NOBODY_CLAIMS: &str =
    "되돌리지 않은 파일은 에이전트가 바꿨다는 기록이 없습니다. 직접 바꾼 파일인지 확인하세요.";

/// Files can be left of a run that was taken back. They are the user's own, or
/// a script made them, and the host cannot tell which.
fn tell_of_the_rest(room: &Value, id: &Value, result: &mut Value) {
    let undo = super::super::devtools::undo_state(room, id);
    let left = undo["files"].as_u64().unwrap_or_default();
    if result["state"] == "reverted" && left > 0 && undo["maybeMine"] == left {
        let mut notes = rows(&result["notes"]).to_vec();
        notes.insert(0, json!(NOBODY_CLAIMS));
        result["notes"] = Value::Array(notes);
    }
}

/// The results that were put aside, with what can be done about them now.
/// Their entries in the history say why that is nothing.
pub(in crate::studio::classic) fn put_aside(s: &Studio, room: &Value, out: &mut Value) {
    let mut list = kept::listed(room);
    if s.remote_room(room) {
        for row in list.as_array_mut().into_iter().flatten() {
            if rows(&row["actions"]).is_empty() {
                continue;
            }
            row["actions"] = json!([]);
            let mut entries = out["history"].as_array_mut().into_iter().flatten();
            if let Some(entry) = entries.find(|entry| entry["id"] == row["runId"]) {
                tell_of_sharing(&mut entry["outcome"]);
            }
        }
    }
    out["savedTrees"] = list;
}

/// An archived run keeps its result, except that its edits may have been
/// taken back since. Only looking and undoing remain possible.
pub(in crate::studio::classic) fn settle_archived(
    s: &Studio,
    room: &Value,
    open: &Value,
    entry: &mut Value,
) {
    if !entry["outcome"].is_object() {
        return;
    }
    outcome::settle_files(room, entry);
    if entry["id"] == open["id"] {
        entry["outcome"] = open["outcome"].clone();
        return;
    }
    // A result that was put aside can still be fetched.
    if !rows(&room["savedTrees"])
        .iter()
        .any(|row| row["runId"] == entry["id"])
    {
        outcome::settle_advice(room, entry);
    }
    let mut mine = rows(&room["nativeCheckpoints"])
        .iter()
        .filter(|c| c["batch"] == entry["lineageId"] && c["runId"] == entry["id"])
        .flat_map(|c| rows(&c["changes"]))
        .peekable();
    if mine.peek().is_some() && mine.all(|f| f["undone"] == true) {
        for (key, value) in [("state", json!("reverted")), ("cause", Value::Null)] {
            entry["outcome"][key] = value;
        }
    }
    let id = entry["id"].clone();
    tell_of_the_rest(room, &id, &mut entry["outcome"]);
    let mut actions = Vec::new();
    if entry["outcome"]["files"]["count"]
        .as_u64()
        .unwrap_or_default()
        > 0
    {
        actions.push(json!({"id":"view_changes","primary":false}));
    }
    if entry["checkpoint"].is_object() && undoable(room, &entry["id"]) {
        // The files are in another folder that the user had chosen.
        if entry["worktree"].is_string() && s.remote_room(room) {
            tell_of_sharing(&mut entry["outcome"]);
        } else {
            actions.push(json!({"id":"undo","primary":false}));
        }
    }
    entry["outcome"]["actions"] = Value::Array(actions);
}

// The order on the screen. The first action that is possible leads, except
// for those that end the work or take it back.
fn menu(state: &str, cause: &str) -> &'static [&'static str] {
    match (state, cause) {
        ("unverified", "permission_tests") => {
            &["allow_tests_retry", "accept", "view_changes", "undo"]
        }
        // Another look at the same files would say the same.
        ("unverified", "tests_unavailable" | "tests_unread" | "check_changed" | "check_failed") => {
            &["view_changes", "accept", "retry_review", "undo"]
        }
        ("unverified", "quota") => &[
            "switch_agent",
            "retry_review",
            "accept",
            "view_changes",
            "undo",
        ],
        ("unverified", "login") => &[
            "login",
            "retry_review",
            "switch_agent",
            "accept",
            "view_changes",
            "undo",
        ],
        (
            "unverified",
            "overloaded" | "offline" | "context_full" | "model_missing" | "claude_unasked"
            | "codex_unasked" | "cli" | "timeout",
        ) => &[
            "retry_review",
            "switch_agent",
            "accept",
            "view_changes",
            "undo",
        ],
        ("unverified", _) => &["retry_review", "accept", "view_changes", "undo"],
        ("needs_fix", _) => &[
            "fix_findings",
            "retry_review",
            "accept",
            "view_changes",
            "undo",
        ],
        ("blocked", "permission_tests") => &["allow_tests_retry", "resume", "view_changes", "undo"],
        ("blocked" | "failed", "project") => &["environment", "resume", "view_changes", "undo"],
        ("blocked", _) => &["resume", "view_changes", "undo"],
        ("failed", "quota" | "codex_unasked") => {
            &["switch_agent", "resume", "view_changes", "undo"]
        }
        ("failed", "login") => &["login", "resume", "switch_agent", "view_changes", "undo"],
        ("failed", _) => &["resume", "switch_agent", "view_changes", "undo"],
        ("interrupted" | "stopped", _) => &["resume", "view_changes", "undo"],
        ("merge_pending", _) => &["merge_retry", "view_changes"],
        ("done" | "accepted" | "reverted", _) => &["view_changes", "commit", "undo"],
        ("answered", _) => &["commit"],
        _ => &[],
    }
}

// Everything is done except the commit, and that is up to the user.
const COMMIT_LEFT: [&str; 4] = ["commit", "accept", "view_changes", "undo"];

/// The result is in the project, and a commit is up to the user. Another look at
/// it takes nothing away, and neither does a pass that lacks a record.
fn unproven(n: &Value, state: &str) -> bool {
    (n["status"] == "done" || n["proof"]["claimed"] == true) && state == "unverified"
        || n["checkedAgain"] == true
            && matches!(state, "unverified" | "stopped" | "interrupted" | "failed")
}

/// Everything that makes sense after this result.
fn choices(room: &Value, n: &Value, result: &Value) -> Vec<&'static str> {
    let state = result["state"].as_str().unwrap_or_default();
    let cause = result["cause"].as_str().unwrap_or_default();
    let mut ids = if state == "blocked" && n["status"] == "done" {
        COMMIT_LEFT.to_vec()
    } else {
        menu(state, cause).to_vec()
    };
    if state == "unverified" && gained_tests(room, n) {
        ids.insert(0, "retry_review");
    }
    if cause == "tests_unavailable" && checks::started_by_itself(n) {
        ids.retain(|id| *id != "retry_review");
    }
    if unproven(n, state) {
        let place = |id: &str| ids.iter().position(|other| *other == id);
        let at = place("accept").or_else(|| place("view_changes"));
        ids.insert(at.unwrap_or(ids.len()), "commit");
    }
    // Whoever has to go on may not be in the session any more.
    let resume = ids.iter().position(|id| *id == "resume");
    if let Some(at) = resume.filter(|_| !ids.contains(&"switch_agent")) {
        if !agents_ready(room, n) {
            ids.insert(at + 1, "switch_agent");
        }
    }
    // Its own copy keeps this room busy until the user decides about it.
    if n["isolated"] == true && kept::unfinished(n) {
        ids.extend(["keep_copy", "discard_copy"]);
    }
    ids
}

pub(super) fn offered(s: &Studio, room: &Value, n: &Value, result: &Value) -> Value {
    let state = result["state"].as_str().unwrap_or_default();
    let settled = matches!(state, "done" | "accepted" | "stopped" | "reverted");
    let mut ids = choices(room, n, result);
    ids.retain(|id| possible(s, room, n, result, id) && !held_back(s, room, n, id));
    // Nobody has to give the permission again.
    if gained_tests(room, n) && ids.contains(&"retry_review") {
        ids.retain(|id| *id != "allow_tests_retry");
    }
    let list = ids
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            // Nobody recommends the commit of a result without proof.
            let ends = matches!(id, "accept" | "undo" | "keep_copy" | "discard_copy")
                || id == "commit" && unproven(n, state);
            json!({"id":id,"primary":i == 0 && !settled && !ends})
        })
        .collect();
    Value::Array(list)
}

fn possible(s: &Studio, room: &Value, n: &Value, result: &Value, id: &str) -> bool {
    let files = result["files"]["count"].as_u64().unwrap_or_default() > 0;
    match id {
        "view_changes" => return files,
        "login" | "environment" => return true,
        _ => {}
    }
    // What is left of a run that was taken back is only worth a commit if its
    // result was.
    let back = result["state"] == "reverted";
    let passed = n["rollback"]["status"] == "done";
    // After a failed save the click tries to save again first.
    let busy = room["id"]
        .as_str()
        .is_some_and(|id| s.active.contains_key(id));
    if busy {
        return false;
    }
    match id {
        "undo" => undoable(room, &n["id"]),
        "commit" => s.edits && (files && passed || !back) && commit::offered(room, n, result),
        "accept" => n["classic"] == true && outcome::unreadable(n).is_none(),
        "keep_copy" | "discard_copy" | "merge_retry" => s.edits,
        _ => restartable(s, room, n) && restarts(s, room, n, id),
    }
}

/// Whether the run itself still allows an action that goes on with it.
pub(super) fn continues(s: &Studio, room: &Value, n: &Value, id: &str) -> bool {
    restartable(s, room, n) && restarts(s, room, n, id) && !held_back(s, room, n, id)
}

/// Possible as such, but not while other devices can see the session: then a
/// private copy stays where it is, and nothing starts that needs this Mac.
fn held_back(s: &Studio, room: &Value, n: &Value, id: &str) -> bool {
    s.remote_room(room)
        && match id {
            "allow_tests_retry" | "merge_retry" | "keep_copy" | "discard_copy" => true,
            "undo" => n["selectedWorktree"].is_string(),
            "retry_review" if gained_tests(room, n) => true,
            "resume" | "retry_review" | "fix_findings" | "switch_agent" => {
                needs_this_mac(n)
                    || browser_review(n)
                    || goes_on_editing(n, id) && !editing::chosen(n)
            }
            _ => false,
        }
}

fn goes_on_editing(n: &Value, id: &str) -> bool {
    id == "fix_findings" || unfinished(n).any(requirements::writer)
}

fn restarts(s: &Studio, room: &Value, n: &Value, id: &str) -> bool {
    let again = before_last_check(n);
    if again.is_some() && !matches!(id, "allow_tests_retry" | "retry_review") {
        return false;
    }
    let n = again.as_ref().unwrap_or(n);
    if goes_on_editing(n, id) && !editing::in_place(s, room, n) {
        return false;
    }
    match id {
        "resume" | "retry_review" => agents_ready(room, n),
        "allow_tests_retry" => {
            agents_ready(room, n)
                && room["workspace"].as_str() == s.project.to_str()
                && (n["write"] != true || local_write(room, n, &s.project))
        }
        "fix_findings" => repair_source(room, n).is_some(),
        "switch_agent" => {
            n["mode"] != "consensus" && !substitutes(room, n, given_up(room, n)).is_empty()
        }
        _ => false,
    }
}

/// There is something to take back, in the project or of a merged copy.
fn undoable(room: &Value, id: &Value) -> bool {
    let files = &super::super::devtools::undo_state(room, id)["files"];
    files.as_u64().is_some_and(|files| files > 0)
}

// The same conditions as an ordinary retry of this record.
fn restartable(s: &Studio, room: &Value, n: &Value) -> bool {
    let again = before_last_check(n);
    let n = again.as_ref().unwrap_or(n);
    let current = room["nativeRun"]["id"] == n["id"];
    n["classic"] == true
        && n["computerUse"] != true
        && (n["parallelWorktrees"] != true || rooms::parallel(room))
        && matches!(n["status"].as_str(), Some("failed" | "stopped"))
        && (!n["rollback"].is_object() || n["error"] == "RESTORED")
        && unfinished(n).next().is_some()
        && !outcome::gone(n)
        && (n["write"] != true || s.edits)
        && look_again(
            room,
            &mut n.clone(),
            &s.project,
            s.remote_room(room),
            &Value::Null,
        )
        .is_ok()
        && if n["automationId"].is_string() {
            current && s.validate_scheduled_retry(room).is_ok()
        } else {
            current || !changed_since(s, room, n)
        }
}

fn agents_ready(room: &Value, n: &Value) -> bool {
    let pool = enabled(room);
    unfinished(n).all(|st| joins_in(&pool, st))
}

fn joins_in(pool: &[String], step: &Value) -> bool {
    pool.iter().any(|agent| step["agent"] == agent.as_str())
}

/// The agent that failed, so that somebody else has to go on with its steps.
/// One that only stopped or waits keeps them if another agent is the one who
/// has left the session.
fn given_up<'a>(room: &Value, n: &'a Value) -> &'a Value {
    let Some(step) = stopped_step(n) else {
        return &Value::Null;
    };
    let failed = n["status"] == "failed" && !failures::blocked(n);
    let keeps = !failed && joins_in(&enabled(room), step) && !agents_ready(room, n);
    if keeps { &Value::Null } else { &step["agent"] }
}

// Another run may have edited the same files after this one ended. Its
// findings and checks then describe text that no longer exists.
fn changed_since(s: &Studio, room: &Value, n: &Value) -> bool {
    let mine: Vec<_> = rows(&room["nativeCheckpoints"])
        .iter()
        .filter(|c| c["batch"] == n["batch"])
        .collect();
    let Some(last) = mine.iter().filter_map(|c| c["at"].as_str()).max() else {
        return false;
    };
    let paths: std::collections::HashSet<_> = mine
        .iter()
        .flat_map(|c| rows(&c["changes"]))
        .filter_map(|f| f["path"].as_str())
        .collect();
    rows(&s.data["rooms"]).iter().any(|r| {
        let edited = rows(&r["nativeCheckpoints"])
            .iter()
            .filter(|c| c["batch"] != n["batch"] && c["at"].as_str().is_some_and(|at| at > last))
            .flat_map(|c| rows(&c["changes"]))
            .filter(|f| f["undone"] != true);
        let merged = merged(r)
            .into_iter()
            .filter(|(at, _)| at.as_str().is_none_or(|at| at > last))
            .map(|(_, file)| file);
        edited
            .chain(merged)
            .any(|f| f["path"].as_str().is_some_and(|path| paths.contains(path)))
    })
}

/// The files that the runs of a session brought into the project from a
/// private copy, and when that run ended. Older ones left no undo record.
fn merged(room: &Value) -> Vec<(&Value, &Value)> {
    let n = &room["nativeRun"];
    let back = outcome::undone(room, &n["batch"]);
    let latest = rows(&n["mergedChanges"]["files"])
        .iter()
        .filter(|f| n["merge"]["changed"] == true && !back.has(&f["path"]))
        .map(|f| (&n["endedAt"], f));
    let recorded = |batch: &Value| {
        rows(&room["nativeCheckpoints"])
            .iter()
            .any(|c| c["batch"] == *batch)
    };
    let earlier = rows(&room["history"])
        .iter()
        .filter(|run| run["status"] == "done" && !recorded(&run["lineageId"]))
        .flat_map(|run| {
            let files = rows(&run["changes"]["files"]).iter();
            files.map(|f| (&run["endedAt"], f))
        });
    latest.chain(earlier).collect()
}

/// The step that ended the run, or the first one that never started.
pub(super) fn stopped_step(n: &Value) -> Option<&Value> {
    unfinished(n)
        .find(|s| matches!(s["status"].as_str(), Some("failed" | "stopped")))
        .or_else(|| unfinished(n).next())
}

fn edits(n: &Value) -> impl DoubleEndedIterator<Item = &Value> {
    rows(&n["steps"])
        .iter()
        .filter(|s| s["role"] == "work" && s["write"] == true && s["status"] == "done")
}

// Prefer somebody who can answer and has no part in the work yet. Then the
// review of the result stays independent. Whoever tried in vain comes last.
fn substitutes(room: &Value, n: &Value, from: &Value) -> Vec<String> {
    let mut list: Vec<_> = enabled(room)
        .into_iter()
        .filter(|a| *from != a.as_str() && !recovery::limited(room, a))
        .collect();
    list.sort_by_key(|a| {
        let absent = rows(&n["absentAgents"]).iter().any(|v| v == a.as_str());
        let last = edits(n).rfind(|s| s["agent"] == a.as_str());
        let in_vain = last.is_some_and(|s| s["changed"] == false);
        let involved = rows(&n["steps"]).iter().any(|s| s["agent"] == a.as_str());
        (absent, in_vain, last.is_some(), involved)
    });
    list
}

/// The names of the buttons that only the user can press on a result with this
/// state, so that an agent can point to them. A test compares them with the
/// screen.
pub(super) fn label(action: &str, state: &str) -> Option<&'static str> {
    Some(match action {
        "allow_tests_retry" if state == "unverified" => "테스트를 허용하고 확인",
        "allow_tests_retry" => "테스트를 허용하고 이어서",
        "accept" => "이대로 완료",
        "merge_retry" => "지금 프로젝트에 다시 반영",
        "keep_copy" => "따로 보관하고 새로 시작",
        "discard_copy" => "작업 결과 버리기",
        "undo" => "되돌리기",
        "commit" => "커밋",
        "login" => "다시 로그인",
        "environment" => "실행 환경 확인",
        _ => return None,
    })
}

/// What the chat says when only the check of a finished result starts again.
pub(super) const CHECKS: &str = "테스트·빌드 실행을 허용하고 검토만 다시 진행합니다.";

pub(super) fn notice(action: &str) -> &'static str {
    match action {
        "fix_findings" => "지적된 부분을 고치고 다시 검토합니다.",
        "retry_review" => "이전 결과를 유지하고 검토만 다시 진행합니다.",
        "allow_tests_retry" => "테스트·빌드 실행을 허용하고 남은 작업을 이어서 진행합니다.",
        "switch_agent" => "이전 결과를 유지하고 다른 에이전트가 남은 작업을 이어서 진행합니다.",
        "accept" => "확인하지 못한 항목을 남기고 작업 결과를 프로젝트에 반영합니다.",
        _ => "이전 결과를 유지하고 남은 작업을 이어서 진행합니다.",
    }
}

/// What a click needs before the store is locked for it. Nothing may start or
/// be merged that could not be saved.
pub(super) async fn ready(c: &Call<'_>) -> Result<Option<accept::Confirmed>> {
    if c.action != "run-action" {
        return Ok(None);
    }
    let shared = &c.entry.app;
    shared.lock().map_err(|_| "STATE")?.retry_persistence()?;
    accept::confirm(c).await
}

/// A button on the latest or the open run. The name of the action counts
/// exactly as it was sent, as it does where a request is let in.
pub(super) fn perform(
    s: &mut Studio,
    c: &Call<'_>,
    next: Value,
    confirmed: Option<accept::Confirmed>,
) -> Result<Value> {
    let action = c.body["action"].as_str().ok_or(INVALID)?;
    let id = c.body["runId"].as_str().ok_or(INVALID)?;
    let started = match confirmed {
        Some(confirmed) => accept::take(s, c, next, confirmed),
        None => carry_out(s, c, next, id, action, None),
    };
    // Saving worked just before the click, so nothing else went wrong.
    let started = started.map_err(|code| if s.fault { "SAVE_FAILED" } else { code })?;
    Ok(json!({"ok":true,"runId":started["runId"]}))
}

/// The run with this id, if the action is one of its buttons right now.
pub(super) fn offering<'a>(
    s: &Studio,
    room: &'a Value,
    id: &str,
    action: &str,
) -> Result<&'a Value> {
    let target = ["nativeRun", "nativeOpenRun"]
        .into_iter()
        .map(|key| &room[key])
        .find(|n| n["id"] == id)
        .ok_or("STALE_RUN")?;
    let result = project_run(room, target)["outcome"].take();
    let known = choices(room, target, &result).contains(&action);
    if !known || !possible(s, room, target, &result, action) {
        return Err("STALE_RUN");
    }
    if held_back(s, room, target, action) {
        return Err(SHARED);
    }
    Ok(target)
}

/// Do one of the offered actions that go on with the run. `said` is the
/// message of a user who asked for it in words instead of pressing the button.
pub(super) fn carry_out(
    s: &mut Studio,
    c: &Call<'_>,
    mut next: Value,
    id: &str,
    action: &str,
    said: Option<&str>,
) -> Result<Value> {
    let r = find(&mut next, c.room)?;
    offering(s, r, id, action)?;
    bring_back(r, id)?;
    let mut n = r["nativeRun"].clone();
    if n["discover"] == true && n["error"] == "QUOTA_LIMIT" {
        let models = n["preferredModels"].clone();
        super::super::accounts::bind_allowances(&mut n, c.accounts, &models);
    }
    let old = n["id"].clone();
    retire_retries(r, &old, None)?;
    n["continued"] = json!({"action":action,"said":said});
    prepare(s, r, &mut n, action, &c.body["agent"])?;
    let shell = (action == "allow_tests_retry")
        .then(|| blocked_shell(&n))
        .flatten();
    let mut body = json!({"runId":id,"action":action});
    if let Some(choice) = c.body.get("planSelection") {
        body["planSelection"] = choice.clone();
    }
    relaunch(s, &c.entry.app, next, c.room, n, &body, shell)
}

/// Turn the stored record into one whose unfinished steps do what was asked.
pub(super) fn prepare(
    s: &Studio,
    r: &mut Value,
    n: &mut Value,
    action: &str,
    agent: &Value,
) -> Result<()> {
    if let Some(again) = before_last_check(n) {
        *n = again;
    }
    match action {
        "allow_tests_retry" => allow_tests(r, n, &s.project)?,
        "fix_findings" => fix(s, r, n)?,
        "switch_agent" => switch(r, n, agent)?,
        "resume" => refresh(r, n),
        "retry_review" => {
            // Only a look at what was edited. Findings wait for the user.
            n["verifyOnly"] = json!(n["write"] == true);
            if gained_tests(r, n) {
                admit_tests(r, n, &s.project)?;
            }
            refresh(r, n);
        }
        _ => return Err(INVALID),
    }
    Ok(())
}

// Antigravity asks for each command. Its cancelled conversation cannot take
// the answer any more, so this step starts afresh and may ask again.
fn blocked_shell(n: &Value) -> Option<String> {
    unfinished(n)
        .find(|st| {
            st["agent"] == "anti"
                && st["role"] == "work"
                && st["write"] == true
                && st["status"] == "failed"
                && st["blockedNeed"] == "testShell"
        })
        .and_then(|st| st["taskId"].as_str().map(str::to_owned))
}

// The open run is not the latest one. Put it back first, so that every
// action works on the record exactly as it ended.
pub(super) fn bring_back(room: &mut Value, id: &str) -> Result<()> {
    if room["nativeRun"]["id"] != id {
        archive(room)?;
        room["nativeRun"] = room["nativeOpenRun"].take();
        replace_open(room);
    }
    Ok(())
}

// Settings the user has to change before a second attempt can work.
fn refresh(r: &Value, n: &mut Value) {
    let models = r["preferredModels"].clone();
    let mut changed = Vec::new();
    for st in n["steps"].as_array_mut().into_iter().flatten() {
        match st["error"].as_str() {
            Some("CONTEXT_FULL") => st["freshSession"] = json!(true),
            Some("MODEL_UNAVAILABLE") => changed.extend(st["agent"].as_str().map(str::to_owned)),
            _ => {}
        }
    }
    for agent in changed {
        n["preferredModels"][&agent] = models[&agent].clone();
    }
}

// The click permits tests in this room from now on, and in the steps of this
// run that are still open.
fn allow_tests(r: &mut Value, n: &mut Value, project: &Path) -> Result<()> {
    rooms::allow_tests(r, project)?;
    if n["write"] == true {
        admit_tests(r, n, project)?;
    }
    Ok(())
}

// Findings of the last review, or the check that the project itself failed.
enum Repair {
    Findings(usize, Value),
    ProjectCheck(usize),
}

/// A check of the project that failed although the reviewer found no defect.
fn only_seen_by_host(review: &Value) -> Option<Value> {
    let proof = &review["proof"];
    if proof["status"] != "failed" || proof["cause"] != "check_failed" {
        return None;
    }
    let open = rows(&proof["open"]);
    let item = open.iter().find(|item| item["command"] != "")?;
    let [command, said] = ["command", "evidence"].map(|key| item[key].as_str().unwrap_or_default());
    let told = format!("Quorum이 실행한 검사({command})가 실패했습니다. {said}");
    Some(json!({"scope":review["stepId"],"evidence":told}))
}

fn repair_source(room: &Value, n: &Value) -> Option<Repair> {
    let steps = rows(&n["steps"]);
    let review = outcome::review_step(n);
    let index = steps.iter().position(|s| std::ptr::eq(s, review))?;
    let writer = steps
        .iter()
        .any(|s| s["role"] == "work" && s["write"] == true && s["status"] == "done");
    if !writer || n["write"] != true || steps.len() >= coordinator::MAX_STEPS {
        return None;
    }
    if verification_status(&n["verification"]) == Some("failed") || n["quality"]["ok"] == false {
        return Some(Repair::ProjectCheck(index));
    }
    let report = outcome::report(room, n, review);
    let checks = outcome::checks(review, report);
    let mut findings = rows(&report["nativeFindings"]).to_vec();
    let failed = checks.iter().any(|c| c["status"] == "failed");
    if !failed && findings.is_empty() {
        findings.extend(only_seen_by_host(review));
    }
    let defects = failed || !findings.is_empty();
    defects.then(|| {
        let mut feedback = json!({"verdict":"FIX","checks":checks,"findings":findings});
        if review["pendingVerification"].is_array() {
            feedback["pendingVerification"] = review["pendingVerification"].clone();
        }
        Repair::Findings(index, feedback)
    })
}

fn fix(s: &Studio, r: &Value, n: &mut Value) -> Result<()> {
    if !editing::permitted(s, r, n) {
        return Err("EDIT_DISABLED");
    }
    let in_vain = edits(n).next_back().is_some_and(|s| s["changed"] == false);
    let stalled = n["repairStalled"] == true || in_vain;
    let everyone = AGENTS.map(str::to_owned);
    // The last attempt may have been asked to look only. This is the one way
    // back to editing the same work.
    n["verifyOnly"] = json!(false);
    if let Some(fields) = n.as_object_mut() {
        fields.shift_remove("checkedAgain");
    }
    // Both kinds put the new step right before the review.
    let index = match repair_source(r, n).ok_or("STALE_RUN")? {
        Repair::Findings(index, report) => {
            dispatch::repair_again(n, index, report, &everyone)?;
            index
        }
        Repair::ProjectCheck(index) => {
            // Leave room for exactly one more round of the automatic limit.
            n["qualityRepairs"] = json!(if n["mode"] == "ship" { 0 } else { 1 });
            if !quality_repair(n, index, &everyone)? {
                return Err("STALE_RUN");
            }
            index
        }
    };
    let writer = &n["steps"][index]["agent"];
    if stalled || !enabled(r).iter().any(|a| writer == a.as_str()) {
        hand_over(r, n, index)?;
    }
    review_apart(r, n, index)
}

// The last writer could not solve it. Give the round to somebody else.
fn hand_over(r: &Value, n: &mut Value, index: usize) -> Result<()> {
    let last = edits(n).next_back();
    let from = last.map_or(Value::Null, |s| s["agent"].clone());
    let Some(to) = substitutes(r, n, &from).into_iter().next() else {
        return Ok(());
    };
    assign(n, index, &to)
}

// Nobody reviews their own fix while somebody else can do it.
fn review_apart(r: &Value, n: &mut Value, index: usize) -> Result<()> {
    let writer = n["steps"][index]["agent"].clone();
    let Some(other) = substitutes(r, n, &writer).into_iter().next() else {
        return Ok(());
    };
    let usable = enabled(r);
    let fits = |st: &Value| {
        st["role"] != "review"
            || st["status"] == "done"
            || st["agent"] != writer && usable.iter().any(|a| st["agent"] == a.as_str())
    };
    let mut joins = false;
    for st in array(&mut n["steps"])?.iter_mut().filter(|st| !fits(st)) {
        st["agent"] = json!(other);
        joins = true;
    }
    if joins { join(n, &other) } else { Ok(()) }
}

fn assign(n: &mut Value, index: usize, to: &str) -> Result<()> {
    let from = n["steps"][index]["agent"].clone();
    let st = &mut n["steps"][index];
    st["agent"] = json!(to);
    st["handoffFrom"] = from;
    st["freshSession"] = json!(true);
    if matches!(st["role"].as_str(), Some("plan" | "decide")) {
        n["coordinator"] = json!(to);
    }
    join(n, to)
}

// The agent takes part in the run from now on.
fn join(n: &mut Value, to: &str) -> Result<()> {
    if !rows(&n["pool"]).iter().any(|p| p == to) {
        array(&mut n["pool"])?.push(json!(to));
    }
    if n["profiles"][to].is_null() {
        // An agent without an entry uses its default profile.
        if let Some(profile) = crate::profiles::active()?.get(to) {
            n["profiles"][to] = profile.clone();
        }
    }
    Ok(())
}

// Everything the stopped agent still had to do moves to the other one, and
// so do the steps of those who are not in the session any more.
fn switch(r: &mut Value, n: &mut Value, wanted: &Value) -> Result<()> {
    let from = given_up(r, n).clone();
    let pool = enabled(r);
    let choices = substitutes(r, n, &from);
    let to = match wanted {
        Value::Null => choices.first(),
        Value::String(name) => choices.iter().find(|a| *a == name),
        _ => None,
    }
    .ok_or("INVALID_AGENTS")?
    .clone();
    let moved: Vec<_> = rows(&n["steps"])
        .iter()
        .enumerate()
        .filter(|(_, s)| s["status"] != "done" && (s["agent"] == from || !joins_in(&pool, s)))
        .map(|(i, _)| i)
        .collect();
    for index in moved {
        let from = n["steps"][index]["agent"].clone();
        assign(n, index, &to)?;
        let id = n["steps"][index]["taskId"].clone();
        if id.is_string() {
            let t = task(r, &id)?;
            t["agent"] = json!(to);
            t["handoffFromAgent"] = from;
            if let Some(fields) = t.as_object_mut() {
                fields.shift_remove("nativeSession");
            }
        }
    }
    let steps = array(&mut n["steps"])?;
    if steps.last().is_some_and(|s| s["status"] != "done") {
        ensure_independent_reviewer(steps, &choices, &[]);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
