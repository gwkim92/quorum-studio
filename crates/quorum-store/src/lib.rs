//! Read-only checks for the v1 envelopes written by lib/store.js.
//! Input comes from the caller. This crate never opens a store or writes files.

#![forbid(unsafe_code)]

mod js_json;

use std::collections::HashSet;

pub use js_json::stringify;
use serde_json::Value;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn parse(input: &str) -> Result<Value, String> {
    // Do not leak session text, paths or credentials in diagnostics.
    serde_json::from_str(input).map_err(|_| "invalid storage JSON".into())
}

fn valid_ids(records: &[Value]) -> bool {
    let mut seen = HashSet::new();
    records.iter().all(|row| {
        row["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty() && seen.insert(id))
    })
}

fn valid_messages(row: &Value) -> bool {
    row["messages"]
        .as_array()
        .is_some_and(|messages| messages.iter().all(|message| message["text"].is_string()))
}

fn valid_room(room: &Value) -> bool {
    let Some(tasks) = room["tasks"].as_array() else {
        return false;
    };
    room["name"].as_str().is_some_and(|name| !name.is_empty())
        && valid_messages(room)
        && valid_ids(tasks)
        && tasks.iter().all(valid_messages)
        && room.get("sessions").is_none_or(Value::is_object)
        && room
            .get("history")
            .is_none_or(|history| history.as_array().is_some_and(|records| valid_ids(records)))
}

/// Check a v1 body before computing the checksum or persisting it.
pub fn validate_data(data: &Value) -> Result<(), String> {
    // Unversioned input belongs to the existing Node migration path.
    if data["version"].as_f64() != Some(1.0) {
        return Err("unsupported store version".into());
    }
    let rooms = data["rooms"].as_array().ok_or("invalid rooms collection")?;
    if !valid_ids(rooms) || !rooms.iter().all(valid_room) {
        return Err("invalid room or task records".into());
    }
    Ok(())
}

/// Verify a v1 rooms.json envelope and return all its fields, including checksum.
pub fn validate_store(input: &str) -> Result<Value, String> {
    let store = parse(input)?;
    validate_data(&store)?;
    let expected = store["checksum"].as_str().ok_or("missing store checksum")?;
    if js_json::checksum(&store, true) != expected {
        return Err("store checksum mismatch".into());
    }
    Ok(store)
}

/// Verify a v1 backup with the RFC 3339 timestamp emitted by Quorum.
pub fn validate_backup(input: &str) -> Result<Value, String> {
    let backup = parse(input)?;
    if backup["backupVersion"].as_f64() != Some(1.0) {
        return Err("unsupported backup version".into());
    }
    let created_at = backup["createdAt"]
        .as_str()
        .ok_or("missing backup timestamp")?;
    OffsetDateTime::parse(created_at, &Rfc3339).map_err(|_| "invalid backup timestamp")?;
    let data = &backup["data"];
    validate_data(data)?;
    let expected = backup["sha256"].as_str().ok_or("missing backup checksum")?;
    if js_json::checksum(data, false) != expected {
        return Err("backup checksum mismatch".into());
    }
    Ok(backup)
}

#[cfg(test)]
mod tests;
