//! Only a retained, native failed/stopped batch can be retried. Imported
//! task transcripts are not authority to resume an external CLI session.
use super::super::workflow;
use super::*;

fn resumable(r: &Value) -> bool {
    let n = &r["nativeRun"];
    n["id"].is_string()
        && matches!(text(&n["status"]), "failed" | "stopped")
        && n["batch"].is_string()
        && !n["rollback"].is_object()
        && !n["automationId"].is_string()
        && n["remote"] != true
        && n["computerUse"] != true
        && arr(&n["steps"]).iter().any(|st| st["status"] != "done")
}
pub(super) fn unfinished(r: &Value) -> Vec<Value> {
    if !resumable(r) {
        return Vec::new();
    }
    let n = &r["nativeRun"];
    let tasks = arr(&n["steps"]);
    let Some(st) = tasks.iter().find(|t| t["status"] != "done") else {
        return Vec::new();
    };
    vec![
        json!({"id":n["batch"],"title":step_title(st),"done":tasks.iter().filter(|t|t["status"]=="done").count(),
        "total":tasks.len(),"createdAt":n["startedAt"]}),
    ]
}
fn preview(data: &Value, r: &Value, id: &Value, links: &Value) -> Result<Value> {
    let n = &r["nativeRun"];
    if !resumable(r) || n["batch"] != *id {
        return Err("STALE_RUN");
    }
    let rev = num(&brief(data)["revision"]);
    let mut team = team(r);
    for person in &mut team {
        if let Some(link) = arr(links).iter().find(|l| l["id"] == person["id"]) {
            let reason = if link["installed"] == false {
                "설치 필요"
            } else if link["connectionIssue"].is_string() {
                "연결 오류"
            } else if link["loggedIn"] == false {
                "로그인 필요"
            } else {
                ""
            };
            person["reason"] = json!(reason);
            person["connected"] = json!(reason.is_empty() && link["loggedIn"] == true);
            if person["model"] == "" {
                person["model"] = json!(text(&link["defaultModel"]["id"]));
            }
        }
    }
    let tasks = arr(&n["steps"]);
    let mut steps = Vec::new();
    let mut anchor = None;
    for (i, t) in tasks.iter().enumerate() {
        let key = step_id(t, i);
        let fixed = t["status"] == "done";
        if !fixed && anchor.is_none() {
            anchor = Some(key.clone());
        }
        let deps = arr(&t["dependsOn"]);
        let waiting: Vec<_> = tasks
            .iter()
            .filter(|st| deps.contains(&st["stepId"]) && st["status"] != "done")
            .map(step_title)
            .collect();
        let agent = text(&t["agent"]);
        let suggested = team
            .iter()
            .filter(|a| a["reason"] == "")
            .min_by_key(|a| (a["connected"] != true, a["id"] != agent))
            .map(|a| text(&a["id"]))
            .unwrap_or("");
        steps.push(json!({"id":key,"fixed":fixed,"suggested":suggested,"agent":agent,"title":step_title(t),
            "instruction":if fixed||secret(text(&t["instruction"])) {""}else{text(&t["instruction"])},
            "phase":phase(t),"status":t["status"],"waiting":waiting,"requires":deps,"gate":false,
            "model":text(&n["preferredModels"][agent]),"revision":revision(t,n),"stale":revision(t,n)!=rev,"basis":if fixed{""}else if suggested==agent{"기존 담당 유지"}else{"가용 후보 중 배정"}}));
    }
    let key = digest(&json!([
        r["id"],
        transfer::scope(data, r),
        rev,
        n,
        team,
        r["notes"],
        crate::profiles::active()?
    ]));
    let command = rooms::verification(r);
    let approved = if n["verifyCommand"] == command {
        command
    } else {
        ""
    };
    Ok(
        json!({"key":key,"workflowId":id,"revision":rev,"anchorId":anchor,"team":team,"steps":steps,
        "workspace":n["worktree"]["path"].as_str().unwrap_or_else(||project(data)),"goal":clean_line(&n["text"]),
        "verifyCommand":approved,"outputs":arr(&r["outputFiles"]),"computerUse":false,
        "fullAccess":false,"allowTestShell":false}),
    )
}
pub(super) fn handle(
    s: &mut Studio,
    shared: &Shared,
    id: &str,
    body: &Value,
    resume: bool,
    connections: &Value,
) -> Result<Value> {
    let r = get(&s.data, id)?;
    if !s.edits && r["nativeRun"]["write"] == true {
        return Err("EDIT_DISABLED");
    }
    if s.remote_room(r) {
        return Err("ROOM_SHARED");
    }
    let view = preview(&s.data, r, &body["workflowId"], connections)?;
    if !resume {
        return Ok(view);
    }
    if view["key"] != body["key"] {
        return Err("STALE_RUN");
    }
    let mut next = s.data.clone();
    let r = find(&mut next, id)?;
    let mut n = r["nativeRun"].take();
    let choices = body["assignments"].as_array().ok_or("INVALID_INPUT")?;
    if choices.len()
        != arr(&view["steps"])
            .iter()
            .filter(|v| v["fixed"] != true)
            .count()
    {
        return Err("INVALID_INPUT");
    }
    let active = crate::profiles::active()?;
    for (i, t) in n["steps"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .iter_mut()
        .enumerate()
    {
        if t["status"] == "done" {
            continue;
        }
        let choice = choices
            .iter()
            .find(|v| v["id"] == view["steps"][i]["id"])
            .ok_or("INVALID_INPUT")?;
        let agent = field(choice, "agent", 12)?;
        if !choice["fresh"].is_boolean()
            || !arr(&view["team"])
                .iter()
                .any(|p| p["id"] == agent && p["reason"] == "")
        {
            return Err("INVALID_INPUT");
        }
        if choice["fresh"] == true || t["agent"] != agent {
            let change =
                json!({"from":t["agent"],"to":agent,"at":now(),"revision":view["revision"]});
            let mut changes = arr(&t["transfers"]).to_vec();
            changes.push(change);
            changes.drain(..changes.len().saturating_sub(12));
            t["transfers"] = json!(changes);
            t["agent"] = json!(agent);
            if let Some(task) = r["tasks"]
                .as_array_mut()
                .and_then(|a| a.iter_mut().find(|task| task["id"] == t["taskId"]))
            {
                task["agent"] = json!(agent);
                task["transfers"] = t["transfers"].clone();
                task["nativeSession"] = Value::Null;
            } else if let Some(map) = r["nativeSessions"].as_object_mut() {
                map.shift_remove(agent);
            }
        }
        t["status"] = json!("waiting");
    }
    for agent in enabled(r) {
        if !arr(&n["pool"]).iter().any(|a| a == agent) && active[agent].is_string() {
            n["profiles"][agent] = active[agent].clone();
        }
    }
    n["pool"] = json!(enabled(r));
    n["action"] = json!("resume");
    // A new attempt owes its own review, whatever the user took before.
    workflow::forget_attempt(&mut n);
    let mcp = n["mcp"].as_str().map(str::to_owned);
    if n["classic"] == true {
        n["retry"] = json!(true);
        if n["followupId"].is_string() && r["followup"]["id"] == n["followupId"] {
            r["followup"]["status"] = json!("started");
        }
        r["nativeRun"] = current(get(&s.data, id)?).clone();
        workflow::submit(s, shared, next, id, n, &json!({}), mcp)
    } else {
        let input = json!({"runId":n["id"],"write":n["requiresEdit"]==true,"isolate":n["isolated"]==true,"mcp":mcp});
        r["nativeRun"] = n;
        s.enqueue(shared, next, id, "retry", input, Origin::Local)
    }
}
