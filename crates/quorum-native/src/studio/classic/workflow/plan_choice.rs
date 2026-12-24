//! Which tasks of a waiting plan may start. The user ticks them on the page.
//! A choice takes tasks away from what a run may start and never adds one.
use super::*;
use crate::projects::Projects;

/// The chosen tasks: exactly {planId, taskIds}, about the plan that waits.
fn chosen<'a>(room: &Value, given: &'a Value) -> Result<&'a [Value]> {
    let fields = given.as_object().ok_or(INVALID)?;
    let ids = given["taskIds"].as_array().ok_or(INVALID)?;
    let named = given["planId"].is_string() && ids.iter().all(Value::is_string);
    if !named || fields.len() != 2 {
        return Err(INVALID);
    }
    let (plan, tasks) = (&room["plan"], rows(&room["plan"]["tasks"]));
    let known = |id: &Value| tasks.iter().any(|task| task["id"] == *id);
    if !rooms::pending_plan(room) || plan["id"] != given["planId"] || !ids.iter().all(known) {
        return Err("STALE_PLAN");
    }
    let mut each = ids.iter().enumerate();
    if ids.len() > tasks.len() || each.any(|(i, id)| ids[..i].contains(id)) {
        return Err(INVALID);
    }
    Ok(ids)
}

/// Whether the plan that waits is the one that this run was offered.
pub(super) fn offered(room: &Value, n: &Value) -> bool {
    let plan = &room["plan"];
    rooms::pending_plan(room)
        && plan["id"] == n["offeredPlanId"]
        && n["offeredPlanHash"] == hash(plan)
}

/// The chosen tasks that this undecided run may still start.
fn left(room: &Value, n: &Value, chosen: &[Value]) -> Vec<Value> {
    if n["deciding"] != true || n["approvalOffered"] != true || !offered(room, n) {
        return Vec::new();
    }
    let limit = rows(&n["approvalLimit"]).iter();
    limit.filter(|id| chosen.contains(id)).cloned().collect()
}

/// Somebody starts a stored run again. While its coordinator has not decided,
/// it keeps only those tasks that are chosen now. With none left it can only
/// answer, like a message with none. Without a choice it stays as it is.
pub(super) fn narrow(room: &Value, n: &mut Value, body: &Value) -> Result<()> {
    let Some(given) = body.get("planSelection") else {
        return Ok(());
    };
    let chosen = chosen(room, given)?;
    if n["deciding"] != true || n["pendingPlan"].is_null() {
        return Ok(());
    }
    let left = left(room, n, chosen);
    if chosen.is_empty() || (n["approvalOffered"] == true && left.is_empty()) {
        n["mayEdit"] = json!(false);
    }
    n["approvalOffered"] = json!(!left.is_empty());
    let fields = n.as_object_mut().ok_or("INVALID_STORE")?;
    if left.is_empty() {
        for key in ["offeredPlanId", "offeredPlanHash", "approvalLimit"] {
            fields.shift_remove(key);
        }
    } else {
        fields.insert("approvalLimit".into(), json!(left));
    }
    Ok(())
}

/// The steps for these tasks of the waiting plan, if the host may start them.
pub(super) fn steps(room: &Value, ids: &[Value]) -> Result<Vec<Value>> {
    let plan = &room["plan"];
    let task = |id: &Value| {
        let mut tasks = rows(&plan["tasks"]).iter();
        tasks.find(|t| id.is_string() && t["id"] == *id)
    };
    let tasks: Option<Vec<_>> = ids.iter().map(task).collect();
    let tasks = tasks.ok_or("INVALID_PLAN")?;
    // Pre-scope plans require a fresh, direct selection in the plan
    // editor. They cannot become executable through a model response.
    if tasks
        .iter()
        .any(|t| t["phase"] != "verify" && t["write"] != false && t["scope"] != "workspace")
    {
        return Err("INVALID_PLAN");
    }
    selected(room, &json!({"planId":plan["id"],"tasks":tasks}))
}

/// One of the chosen tasks and all other chosen ones that it waits for.
fn with_earlier(plan: &Value, chosen: &[Value], id: &Value) -> Vec<Value> {
    // Older plans name the agent instead of a step.
    let name = |task: &Value| match &task["stepId"] {
        Value::Null => task["agent"].clone(),
        step => step.clone(),
    };
    let tasks = rows(&plan["tasks"]);
    let mut group = vec![id.clone()];
    let mut next = 0;
    while let Some(id) = group.get(next).cloned() {
        next += 1;
        let waits = |task: &&Value| {
            let mut waiting = tasks.iter().filter(|t| t["id"] == id);
            waiting.any(|t| rows(&t["dependsOn"]).contains(&name(task)))
        };
        for earlier in tasks.iter().filter(waits) {
            if chosen.contains(&earlier["id"]) && !group.contains(&earlier["id"]) {
                group.push(earlier["id"].clone());
            }
        }
    }
    group
}

/// The tasks of the waiting plan that a request of a paired device permits to
/// start, as the question on this Mac names them. Without a choice there are
/// none, because such a page has not shown them to anybody. There are none
/// either if nothing that was chosen could start now.
pub(crate) fn startable(projects: &Projects, path: &str, body: &Value) -> Vec<Value> {
    let route = path.strip_prefix("/api/rooms/");
    let Some((id, action)) = route.and_then(|rest| rest.split_once('/')) else {
        return Vec::new();
    };
    for entry in projects.entries().unwrap_or_default() {
        let Ok(s) = entry.app.lock() else { continue };
        if let Some(room) = rows(&s.data["rooms"]).iter().find(|r| r["id"] == id) {
            return permitted(&s, room, action, body).unwrap_or_default();
        }
    }
    Vec::new()
}

fn permitted(s: &Studio, room: &Value, action: &str, body: &Value) -> Result<Vec<Value>> {
    let chosen = chosen(room, &body["planSelection"])?;
    let mut n = match action {
        "message" | "messages" => turn(s, room, body)?,
        // The other run that a button can be about has its own tasks.
        "run-action" if body["runId"] != room["nativeRun"]["id"] => return Err("STALE_RUN"),
        _ => room["nativeRun"].clone(),
    };
    let left = left(room, &n, chosen);
    // The decision would be admitted like this.
    n["write"] = json!(true);
    let can_start = |id| steps(room, &with_earlier(&room["plan"], &left, id)).is_ok();
    let any = automatic_turn::admits(s, room, &n) && left.iter().any(can_start);
    Ok(if any { left } else { Vec::new() })
}

/// The turn that this message would start, as far as the plan is concerned.
fn turn(s: &Studio, room: &Value, body: &Value) -> Result<Value> {
    if command_name(input(body, "text", 9000)?).is_some() {
        // A command of the project never starts a plan.
        return Ok(json!({}));
    }
    let mut n = prepare_turn(room, body, s.edits, &s.project, None)?;
    automatic_turn::offer_plan(room, &mut n, body, s.edits, &s.project);
    n["deciding"] = json!(true);
    Ok(n)
}

#[cfg(test)]
mod tests;
