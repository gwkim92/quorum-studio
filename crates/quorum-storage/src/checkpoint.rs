//! A matching SQLite checkpoint may extend a streamed reply. Never copy
//! permissions, session identifiers, task states or instructions from it.
use serde_json::Value;
use std::collections::HashMap;

fn extend_messages(saved: &mut Value, newer: &Value) {
    let Some(messages) = saved["messages"].as_array_mut() else {
        return;
    };
    let Some(updates) = newer["messages"].as_array() else {
        return;
    };
    let by_id: HashMap<_, _> = updates
        .iter()
        .filter(|m| m["pending"] == true)
        .filter_map(|m| Some((m["id"].as_str()?, m)))
        .collect();
    for message in messages.iter_mut().filter(|m| m["pending"] == true) {
        let Some(id) = message["id"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        let Some(update) = by_id.get(id) else {
            continue;
        };
        if update["author"] != message["author"] || update["runId"] != message["runId"] {
            continue;
        }
        for key in ["text", "partialText"] {
            let previous = message[key].as_str().unwrap_or_default();
            if let Some(next) = update[key]
                .as_str()
                .filter(|text| text.len() > previous.len() && text.starts_with(previous))
            {
                message[key] = Value::String(next.to_owned());
            }
        }
    }
}

pub(crate) fn merge(data: &mut Value, checkpoints: &[Value]) {
    let Some(rooms) = data["rooms"].as_array_mut() else {
        return;
    };
    for room in rooms {
        let Some(run) = room["run"]["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if !matches!(room["run"]["status"].as_str(), Some("running" | "stopping")) {
            continue;
        }
        let Some(update) = checkpoints
            .iter()
            .find(|c| c["id"] == room["id"] && c["run"]["id"] == run)
        else {
            continue;
        };
        extend_messages(room, update);
        let (Some(tasks), Some(newer)) = (room["tasks"].as_array_mut(), update["tasks"].as_array())
        else {
            continue;
        };
        for task in tasks {
            if let Some(next) = newer
                .iter()
                .find(|t| t["id"] == task["id"] && t["agent"] == task["agent"])
            {
                extend_messages(task, next);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_extends_the_matching_pending_stream() {
        let room = json!({"id":"r","run":{"id":"run","status":"running"},"tasks":[],
            "messages":[{"id":"m","pending":true,"author":"a","text":"start"}]});
        let mut data = json!({"rooms":[room]});
        let mut update = room.clone();
        update["messages"][0]["text"] = json!("start end");
        update["fullAccess"] = json!(true);
        for bad in [
            "/id",
            "/run/id",
            "/messages/0/id",
            "/messages/0/author",
            "/messages/0/text",
            "/messages/0/pending",
        ] {
            let mut mismatched = update.clone();
            *mismatched.pointer_mut(bad).unwrap() = json!("other");
            merge(&mut data, &[mismatched]);
            assert_eq!(data["rooms"][0], room);
        }
        merge(&mut data, &[update]);
        assert_eq!(data["rooms"][0]["messages"][0]["text"], "start end");
        assert!(data["rooms"][0].get("fullAccess").is_none());
    }
}
