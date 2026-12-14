//! Rebuild interrupted room records before the first post-restart snapshot.
//! Keep unknown fields and native CLI session identifiers in their original order.
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

const INVALID: &str = "INVALID_RECORDS";

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty())
}

fn stop_messages(messages: &mut Value, retryable: bool) -> Result<(), &'static str> {
    for message in messages.as_array_mut().ok_or(INVALID)? {
        if message["pending"] != true {
            continue;
        }
        let notice = "앱이 재시작되어 응답이 중단됐습니다.";
        let text = nonempty(&message["text"])
            .or_else(|| nonempty(&message["partialText"]))
            .map_or_else(
                || notice.to_owned(),
                |partial| format!("{partial}\n\n{notice}"),
            );
        message["pending"] = json!(false);
        message["error"] = json!(true);
        message["text"] = Value::String(text);
        message["failure"] = json!({"kind":"stopped", "retryable":retryable});
        message
            .as_object_mut()
            .ok_or(INVALID)?
            .shift_remove("partialText");
    }
    Ok(())
}

fn resume_point(run: &mut Value, tasks: &[Value], now: &str) -> Result<(), &'static str> {
    let Some(workflow) = nonempty(&run["workflowId"]) else {
        return Ok(());
    };
    let steps: Vec<_> = tasks
        .iter()
        .filter(|t| t["workflowId"] == workflow)
        .collect();
    let completed = steps.iter().filter(|s| s["status"] == "done");
    let done: HashSet<_> = completed
        .clone()
        .filter_map(|s| s["stepId"].as_str())
        .collect();
    for step in &steps {
        if step["status"] == "done" {
            continue;
        }
        let deps = &step["dependsOn"];
        if !deps.is_null()
            && !deps
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .all(|id| id.as_str().is_some_and(|id| done.contains(id)))
        {
            continue;
        }
        let title = step["title"].as_str().unwrap_or("undefined");
        let mut point = json!({"taskId":step["id"]});
        if let Some(value) = step.get("title") {
            point["title"] = value.clone();
        }
        point["completed"] = Value::Array(completed.map(|s| s["id"].clone()).collect());
        point["at"] = json!(now);
        point["interrupted"] = json!(true);
        run["interrupted"] = json!(true);
        run["stage"] = json!(format!("재개 가능 · {title}"));
        run["resumePoint"] = point;
        break;
    }
    Ok(())
}

fn stop_room(room: &mut Value, now: &str) -> Result<(), &'static str> {
    let mut run = room["run"].clone();
    run["status"] = json!("stopped");
    run["stage"] = json!("재시작으로 중단됨");
    run["agents"] = json!({});
    run.as_object_mut().ok_or(INVALID)?.shift_remove("progress");
    run["mcpPermissions"] = json!([]);
    run["endedAt"] = json!(now);
    let tasks = room["tasks"].as_array_mut().ok_or(INVALID)?;
    let ids = run["taskIds"].as_array();
    let retryable = nonempty(&run["mailId"]).is_none() && ids.is_none_or(Vec::is_empty);
    let selected: HashSet<_> = ids
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut results = Vec::new();
    for task in &mut *tasks {
        if matches!(task["status"].as_str(), Some("running" | "queued")) {
            task["status"] = json!("stopped");
        }
        if task["id"].as_str().is_some_and(|id| selected.contains(id)) {
            let mut result = json!({"id":task["id"]});
            if let Some(status) = task.get("status") {
                result["status"] = status.clone();
            }
            results.push(result);
        }
        stop_messages(&mut task["messages"], true)?;
    }
    resume_point(&mut run, tasks, now)?;
    run["taskResults"] = Value::Array(results);
    if nonempty(&run["mode"]).is_some_and(|mode| mode != "discuss") {
        if room.get("history").is_none() {
            room["history"] = json!([]);
        }
        let history = room["history"].as_array_mut().ok_or(INVALID)?;
        history.retain(|old| old["id"] != run["id"]);
        history.push(run.clone());
    }
    stop_messages(&mut room["messages"], retryable)?;
    let mut notice = json!({
        "id": Uuid::new_v4().to_string(), "author":"system",
        "text":"앱이 재시작되어 진행 중이던 요청이 중단됐습니다.", "at":now,
    });
    if let Some(id) = nonempty(&run["id"]) {
        notice["runId"] = json!(id);
    }
    room["messages"].as_array_mut().ok_or(INVALID)?.push(notice);
    room["run"] = run;
    Ok(())
}

/// The host settles the brief only for the returned rooms. A second call on a
/// recovered snapshot never appends another notice or duplicates run history.
pub(crate) fn recover(data: &mut Value, now: &str) -> Result<Vec<String>, &'static str> {
    let mut interrupted = Vec::new();
    let rooms = data
        .get_mut("rooms")
        .and_then(Value::as_array_mut)
        .ok_or(INVALID)?;
    for room in rooms {
        if matches!(room["run"]["status"].as_str(), Some("running" | "stopping")) {
            interrupted.push(nonempty(&room["id"]).ok_or(INVALID)?.to_owned());
            stop_room(room, now)?;
        }
    }
    Ok(interrupted)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-14T02:03:04.005Z";

    #[test]
    fn inactive_records_are_unchanged() {
        let mut data = json!({"rooms":[
            {"id":"a","run":null}, {"id":"b","run":{"status":"done"}}, {"id":"c"},
            {"id":"d","run":{"status":"partial"},"messages":[{"pending":true}]}
        ]});
        let before = data.to_string();
        assert!(recover(&mut data, NOW).unwrap().is_empty());
        assert_eq!(data.to_string(), before);
    }

    #[test]
    fn interruption_preserves_owners_history_and_partial_output() {
        let mut data = json!({"rooms":[{
            "id":"main","sessions":{"codex":"thread"},"history":[{"id":"r"},{"id":"old"}],
            "run":{"id":"r","mode":"work","status":"running","taskIds":["t1","t2"],
                "workflowId":"w","agents":{"anti":"busy"},"progress":4,"mcpPermissions":[1],"unknown":42},
            "tasks":[
                {"id":"t0","stepId":"prepare","workflowId":"w","status":"done","messages":[]},
                {"id":"t1","title":"검증","stepId":"check","workflowId":"w",
                    "dependsOn":["write"],"status":"queued","messages":[]},
                {"id":"t2","title":"구현","stepId":"write","workflowId":"w","dependsOn":["prepare"],
                    "status":"running","session":"child","messages":[
                        {"text":"","partialText":"한글 🧭","pending":true},
                        {"text":"기존","partialText":"무시","pending":true}
                    ]}
            ],"messages":[{"text":"","pending":true}]
        }]});
        assert_eq!(recover(&mut data, NOW).unwrap(), ["main"]);
        let room = &data["rooms"][0];
        let run = &room["run"];
        assert_eq!(run["stage"], "재개 가능 · 구현");
        assert_eq!(
            run["resumePoint"],
            json!({"taskId":"t2","title":"구현","completed":["t0"],"at":NOW,"interrupted":true})
        );
        assert_eq!(
            run["taskResults"],
            json!([{"id":"t1","status":"stopped"},{"id":"t2","status":"stopped"}])
        );
        assert!(run.get("progress").is_none());
        assert_eq!(run["agents"], json!({}));
        assert_eq!(run["mcpPermissions"], json!([]));
        assert_eq!(run["unknown"], 42);
        assert_eq!(room["history"], json!([{"id":"old"},run]));
        assert_eq!(room["sessions"]["codex"], "thread");
        let child = &room["tasks"][2];
        assert_eq!(child["session"], "child");
        let msg = &child["messages"][0];
        assert_eq!(
            msg["text"],
            "한글 🧭\n\n앱이 재시작되어 응답이 중단됐습니다."
        );
        assert!(msg.get("partialText").is_none());
        assert_eq!(msg["failure"]["retryable"], true);
        assert_eq!(
            child["messages"][1]["text"],
            "기존\n\n앱이 재시작되어 응답이 중단됐습니다."
        );
        assert_eq!(room["messages"][0]["failure"]["retryable"], false);
        assert_eq!(room["messages"][1]["runId"], "r");
        let recovered = data.to_string();
        assert!(recover(&mut data, NOW).unwrap().is_empty());
        assert_eq!(data.to_string(), recovered);
    }

    #[test]
    fn shared_retry_is_disabled_for_mail_and_discussion_history_is_not_added() {
        let mut data = json!({"rooms":[
            {"id":"a","tasks":[],"messages":[{"text":"a","pending":true}],
                "run":{"status":"stopping","id":"discussion","mode":"discuss"}},
            {"id":"b","tasks":[],"messages":[{"text":"b","pending":true}],
                "run":{"status":"running","id":"mail","mode":"work","mailId":"m"}}
        ]});
        assert_eq!(recover(&mut data, NOW).unwrap(), ["a", "b"]);
        let rooms = &data["rooms"];
        assert!(rooms[0].get("history").is_none());
        assert_eq!(rooms[0]["messages"][0]["failure"]["retryable"], true);
        assert_eq!(rooms[1]["messages"][0]["failure"]["retryable"], false);
        assert_ne!(rooms[0]["messages"][1]["id"], rooms[1]["messages"][1]["id"]);
    }
}
