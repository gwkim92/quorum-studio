//! What a running session does right now, for its row in the list. Only the
//! step, the task and a silence: anything that changes with each output of an
//! agent would send every list a new row.
use super::*;

pub(super) fn of(r: &Value, run: &Value) -> Option<Value> {
    if !matches!(run["status"].as_str(), Some("running" | "stopping")) {
        return None;
    }
    let tasks = tasks(r, run);
    // The strip above the message box reads the same field.
    let mut agents = run["progress"].as_object().into_iter().flatten();
    let quiet =
        agents.find(|(_, signal)| matches!(signal["health"].as_str(), Some("delayed" | "stalled")));
    // Of several tasks at once, the one without an answer is the news.
    let at = quiet
        .and_then(|(_, signal)| tasks.iter().position(|t| t["id"] == signal["taskId"]))
        .or_else(|| tasks.iter().position(|t| t["status"] == "running"));
    let task = at.map(|at| tasks[at]);
    let stage = match (run["stage"].as_str(), run["mode"].as_str()) {
        (Some("work"), Some(mode @ ("plan" | "discuss" | "consensus"))) => mode,
        (stage, _) => stage.unwrap_or_default(),
    };
    let since = task.map(|t| &t["startedAt"]).filter(|at| at.is_string());
    let mut out = json!({"stage":stage,"startedAt":since.unwrap_or(&run["startedAt"])});
    if tasks.len() > 1 {
        let started = tasks.iter().filter(|t| t["status"] != "queued").count();
        out["index"] = json!(at.map_or(started.max(1), |at| at + 1));
        out["count"] = json!(tasks.len());
    }
    if run["check"].is_object() {
        out["startedAt"] = run["check"]["startedAt"].clone();
        out["command"] = public_value(&run["check"]["command"]);
        return Some(out);
    }
    if let Some(task) = task {
        out["title"] = public_value(&task["title"]);
    }
    let steps = rows(&r["nativeRun"]["steps"]).iter();
    let mut steps = steps.filter(|step| step["status"] == "running");
    if let Some((agent, signal)) = quiet {
        out["agent"] = json!(agent);
        out["quietSince"] = signal["updatedAt"].clone();
    } else if let Some(owner) = task.or(steps.next().filter(|_| steps.next().is_none())) {
        out["agent"] = owner["agent"].clone();
    }
    Some(out)
}

/// The tasks of this run in their order, as `runTasks` in
/// public/layout-rules.js counts them.
fn tasks<'a>(r: &'a Value, run: &Value) -> Vec<&'a Value> {
    let started = run["startedAt"].as_str().unwrap_or_default();
    let own = |task: &&Value| match run["workflowId"].as_str() {
        Some(plan) => task["workflowId"] == plan,
        None => task["createdAt"].as_str().unwrap_or_default() >= started,
    };
    let all = rows(&r["tasks"]);
    let named = rows(&run["taskIds"]).iter();
    named
        .filter_map(|id| all.iter().find(|task| task["id"] == *id))
        .filter(own)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(stage: &str, more: Value) -> Value {
        let mut run = json!({"status":"running","stage":stage,"mode":"work",
            "startedAt":"2026-01-01T00:00:00Z","taskIds":[],"progress":{}});
        for (key, value) in more.as_object().unwrap() {
            run[key] = value.clone();
        }
        run
    }

    fn three() -> Value {
        let task = |id: &str, status: &str, agent: &str| {
            json!({"id":id,"title":format!("일 {id}"),"status":status,"agent":agent,
                "createdAt":"2026-01-01T00:00:05Z","startedAt":"2026-01-01T00:01:00Z"})
        };
        let mut old = task("old", "done", "codex");
        old["createdAt"] = json!("2025-12-31T00:00:00Z");
        json!({"tasks":[old, task("a", "done", "claude"), task("b", "running", "claude"),
            task("c", "running", "codex")]})
    }

    #[test]
    fn a_row_gets_the_step_and_the_place_of_its_task() {
        let ended = json!({"status":"done","stage":"done"});
        assert_eq!(of(&json!({}), &ended), None);
        let begun = running("preparing", json!({}));
        assert_eq!(
            of(&json!({}), &begun).unwrap(),
            json!({"stage":"preparing","startedAt":"2026-01-01T00:00:00Z"})
        );
        // Hosts call a discussion work as well.
        let talk = running("work", json!({"mode":"consensus"}));
        assert_eq!(of(&json!({}), &talk).unwrap()["stage"], "consensus");
        // One agent at work has a name in the row, several have none.
        let at_work = |agents: &[&str]| {
            let steps = agents.iter().map(|a| json!({"agent":a,"status":"running"}));
            let room = json!({"nativeRun":{"steps":steps.collect::<Vec<_>>()}});
            of(&room, &talk).unwrap()["agent"].clone()
        };
        assert_eq!(at_work(&["anti"]), "anti");
        assert_eq!(at_work(&["anti", "codex"]), Value::Null);

        let run = running(
            "work",
            json!({"taskIds":["old","a","b","c"],"progress":{"claude":{"kind":"editing","taskId":"b"},
                "codex":{"kind":"working","taskId":"c"}}}),
        );
        assert_eq!(
            of(&three(), &run).unwrap(),
            json!({"stage":"work","startedAt":"2026-01-01T00:01:00Z","index":2,"count":3,
                "title":"일 b","agent":"claude"})
        );
        // Between two tasks the number says how many have begun.
        let mut between = three();
        between["tasks"][2]["status"] = json!("done");
        between["tasks"][3]["status"] = json!("queued");
        let row = of(&between, &run).unwrap();
        assert_eq!((&row["index"], &row["count"]), (&json!(2), &json!(3)));
        assert_eq!(row["title"], Value::Null);
    }

    /// The next agent has not started yet, and its last silence is no news.
    #[test]
    fn a_check_of_the_host_names_its_command_and_no_agent() {
        let row = |stage: &str| {
            let mut room = three();
            let steps = json!([{"taskId":"a","agent":"claude","status":"done"},
                {"taskId":"b","agent":"claude","status":"running","health":"stalled"}]);
            room["nativeRun"] = json!({"id":"r","batch":"r","classic":true,"status":"running",
                "mode":"work","stage":stage,"startedAt":"2026-01-01T00:00:00Z","steps":steps,
                "check":{"command":"npm test","startedAt":"2026-01-01T00:03:00Z","minutes":2,"limit":5}});
            of(&room, &super::run(&room)).unwrap()
        };
        for stage in ["baseline", "verification"] {
            assert_eq!(
                row(stage),
                json!({"stage":stage,"startedAt":"2026-01-01T00:03:00Z","index":2,"count":2,
                    "command":"npm test"})
            );
        }
        // The record of the last check stays, and the row speaks of the work again.
        let work = row("work");
        assert_eq!(
            (&work["agent"], &work["command"]),
            (&json!("claude"), &Value::Null)
        );
    }

    #[test]
    fn a_silence_names_the_agent_that_is_silent_and_an_output_changes_nothing() {
        let signal = |health: &str, at: &str| {
            running(
                "work",
                json!({"taskIds":["a","b","c"],"progress":{
                    "claude":{"kind":"reading","label":"읽는 중","updatedAt":at,"taskId":"b"},
                    "codex":{"kind":"working","health":health,"updatedAt":at,"taskId":"c"}}}),
            )
        };
        let first = of(&three(), &signal("", "2026-01-01T00:02:00Z")).unwrap();
        let next = of(&three(), &signal("", "2026-01-01T00:02:01Z")).unwrap();
        assert_eq!(first, next);
        for health in ["delayed", "stalled"] {
            let row = of(&three(), &signal(health, "2026-01-01T00:02:00Z")).unwrap();
            assert_eq!(row["quietSince"], "2026-01-01T00:02:00Z");
            assert_eq!((&row["index"], &row["agent"]), (&json!(3), &json!("codex")));
        }
    }
}
