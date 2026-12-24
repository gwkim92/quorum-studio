//! "Take it as it is": the one click that makes a result count without a
//! passed review. It is about exactly the files that the card showed, so they
//! are compared at the click, and a private copy once more when it is merged.
use super::*;
use crate::studio::dispatch::facts::{Ended, Files, UNREADABLE};
use std::time::Duration;

const CHANGED: &str = "WORKTREE_REVIEW_CHANGED";
const UNKNOWN: &str = "FILES_UNKNOWN";
// The user waits for this answer, unlike at the end of a run.
const WAIT: Duration = Duration::from_secs(30);

/// A run whose files were just found to be the ones on its card. Nothing else
/// can be accepted.
pub(super) struct Confirmed {
    run: Value,
    tree: Option<String>,
}

/// Look at the files before the store is locked, because it can take a while.
/// If they are not the ones on the card, the card is made anew instead. It
/// stays as it is if only this one try failed.
pub(super) async fn confirm(c: &Call<'_>) -> Result<Option<Confirmed>> {
    if c.body["action"] != "accept" {
        return Ok(None);
    }
    let shared = &c.entry.app;
    let ended = {
        let s = shared.lock().map_err(|_| "STATE")?;
        if s.active.contains_key(c.room) || s.recovery.available_permits() == 0 {
            return Err("BUSY");
        }
        let room = s.draft_room(c.room)?;
        let id = c.body["runId"].as_str().ok_or(INVALID)?;
        Ended::of(&s, &room, run_action::offering(&s, &room, id, "accept")?)
    };
    let files = ended.compare().await;
    match files {
        Ok(Files::Same) => {
            return Ok(Some(Confirmed {
                run: ended.run().clone(),
                tree: ended.tree().map(str::to_owned),
            }));
        }
        Err(code) if !UNREADABLE.contains(&code) => return Err(UNKNOWN),
        _ => {}
    }
    let look = ended.look(WAIT).await.ok_or(UNKNOWN)?;
    let mut s = shared.lock().map_err(|_| "STATE")?;
    let mut room = s.draft_room(c.room)?;
    let key = ["nativeRun", "nativeOpenRun"]
        .into_iter()
        .find(|key| room[*key] == *ended.run())
        .ok_or("STALE_RUN")?;
    let n = &mut room[key];
    let known = look.keep(n).is_ok();
    if !known && n["facts"]["unreadable"].is_null() {
        return Err(UNKNOWN);
    }
    if known && files == Ok(Files::Changed) {
        if n["status"] == "done" {
            // Its review has passed. Only the commit was left to decide.
            n["facts"]["changed"] = json!(true);
        } else {
            outdated(n);
        }
    }
    s.commit_room(c.room, room)?;
    Err(if known { CHANGED } else { UNKNOWN })
}

/// Whether the user took the private copy of this very attempt as it is.
pub(crate) fn taken(n: &Value) -> bool {
    n["accepted"].is_object() && n["accepted"]["runId"] == n["id"]
}

/// The decision is about the attempt that the click starts, and about no
/// other one that the same record can become.
pub(super) fn bind(n: &mut Value) {
    let own = ["accept", "merge_retry"];
    if n["accepted"].is_object() && own.iter().any(|a| n["continued"]["action"] == *a) {
        n["accepted"]["runId"] = n["id"].clone();
    }
}

/// Another try to bring the same copy into the project needs no other
/// decision, as long as it still is the same copy.
pub(super) fn repeated(n: &Value) -> Option<Value> {
    let again = n["isolated"] == true
        && n["accepted"].is_object()
        && n["continued"]["action"] == "merge_retry";
    again.then(|| {
        let mut accepted = n["accepted"].clone();
        accepted["again"] = json!(true);
        accepted
    })
}

/// The copy is another one than the user took, for example because a conflict
/// was solved in it. Its review is open again. What that needs from the user
/// is not asked for in the background.
pub(crate) fn review_again(room: &mut Value) -> Result<()> {
    let pool = enabled(room);
    let n = &mut room["nativeRun"];
    let ready = |st: &Value| pool.iter().any(|agent| st["agent"] == agent.as_str());
    if browser_review(n) || !run_action::unfinished(n).all(ready) {
        return Err(CHANGED);
    }
    if let Some(fields) = n.as_object_mut() {
        fields.shift_remove("accepted");
    }
    let steps = array(&mut n["steps"])?.iter_mut();
    for step in steps.filter(|step| step["status"] != "done") {
        retained::reset_step(step)?;
    }
    sync(room)
}

/// The review, and what the user decided about it, were about other files.
pub(crate) fn outdated(n: &mut Value) {
    n["error"] = json!(CHANGED);
    if let Some(fields) = n.as_object_mut() {
        fields.shift_remove("accepted");
    }
    let steps = n["steps"].as_array_mut().into_iter().flatten();
    for step in steps.filter(|step| step["role"] == "review") {
        step["status"] = json!("failed");
        step["error"] = json!(CHANGED);
    }
}

/// The steps keep what the review really said. A private copy still has to be
/// merged, unless that is done and only the commit was left.
pub(super) fn take(
    s: &mut Studio,
    c: &Call<'_>,
    mut next: Value,
    confirmed: Confirmed,
) -> Result<Value> {
    let Confirmed { run, tree } = confirmed;
    let id = run["id"].as_str().ok_or(INVALID)?;
    let r = find(&mut next, c.room)?;
    if *run_action::offering(s, r, id, "accept")? != run {
        return Err("STALE_RUN");
    }
    run_action::bring_back(r, id)?;
    retire_retries(r, &run["id"], None)?;
    let accepted = json!({"at":now(),"code":run["error"]});
    if run["isolated"] == true && run["status"] != "done" {
        let mut n = r["nativeRun"].clone();
        n["accepted"] = accepted;
        n["continued"] = json!({"action":"accept"});
        n["retry"] = json!(true);
        n["worktree"]["reviewTree"] = json!(tree);
        return submit(s, &c.entry.app, next, c.room, n, &json!({}), None);
    }
    let n = &mut r["nativeRun"];
    n["accepted"] = accepted;
    n["status"] = json!("done");
    n["stage"] = json!("done");
    n["error"] = Value::Null;
    projects::finish(&s.project, r);
    sync(r)?;
    s.commit(next)?;
    Ok(json!({"runId":id}))
}

#[cfg(test)]
mod tests;
