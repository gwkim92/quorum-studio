//! Local management APIs only. Remote clients have their own listener, pairing
//! protocol and room projection in remote.rs. Never forward local auth there.
mod blender;
pub(crate) mod claude_settings;
pub(crate) mod computer;
mod mcp;
mod project;
mod sharing;
pub(crate) mod unity;

use super::Call;
use crate::Result;
pub(crate) use mcp::{
    bridge::{mediate, relay},
    gate::{Extra, Gate, Refusal, ToolAccess, offer_held},
};
use serde_json::{Value, json};

pub(in crate::studio) fn blender_instruction(
    prompt: &mut String,
    room: &str,
    selected: Option<&str>,
) -> Result<Option<tempfile::NamedTempFile>> {
    if !selected.is_some_and(|k| k == "blender" || k.starts_with("room:blender:"))
        || !blender::installed()
    {
        return Ok(None);
    }
    blender::instruction(&crate::tools::home()?, prompt, room)
}

pub(super) fn no_selected_mcp(s: &crate::studio::Studio, id: &str) -> bool {
    matches!(project::selection_for(s, id), Ok(None))
}

pub(super) fn approved_mcp(c: &Call<'_>) -> Result<Option<String>> {
    project::selection(c)
}

fn room_owner(c: &Call<'_>, room: &str) -> Result<std::sync::Arc<crate::projects::Project>> {
    let mut found = None;
    for entry in c.projects.entries()? {
        let is_demo = entry.app.lock().map_err(|_| "STATE")?.data["rooms"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == room))
            .map(|r| r["demo"] == true);
        match is_demo {
            Some(true) => return Err("ROOM_NOT_FOUND"),
            Some(false) if found.is_some() => return Err("AMBIGUOUS_ROOM"),
            Some(false) => found = Some(entry),
            None => (),
        }
    }
    found.ok_or("ROOM_NOT_FOUND")
}

pub(super) async fn route(c: &Call<'_>) -> Option<Result<Value>> {
    match (c.method, c.path) {
        ("POST", _)
            if !c.room.is_empty() && matches!(c.action, "mcp-permission" | "mcp-allowed") =>
        {
            Some(mcp::gate::decide(c))
        }
        ("GET", "/api/computer/status") => Some(Ok(computer::status().await)),
        (_, path) if path.starts_with("/api/remote/") => Some(sharing::request(c).await),
        (_, path) if path.starts_with("/api/mcp/") => Some(mcp::request(c).await),
        ("GET", _) if !c.room.is_empty() && c.action == "project-mcp" => {
            Some(project::lookup(c).await)
        }
        _ if !c.room.is_empty() && c.action == "project-mcp" => Some(project::request(c)),
        _ if !c.room.is_empty() && c.action == "project-cli" => {
            Some(claude_settings::request(c).await)
        }
        _ => None,
    }
}

pub(crate) use sharing::{remote_request, restore_sharing};
