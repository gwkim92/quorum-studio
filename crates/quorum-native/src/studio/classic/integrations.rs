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
    gate::{
        Gate, Judged, Refusal, ToolAccess, Verdict, earlier_requests, offer_held, typed_request,
        unanswered,
    },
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

/// Characters without a picture, those that change the order of others, and
/// spaces that look like an ordinary one but do not part the words of a command.
fn unseen(c: char) -> bool {
    c.is_control()
        || c.is_whitespace() && c != ' '
        || matches!(
            c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
                | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}'
        )
}

/// Text that somebody decides about. What nobody could see in it stands there
/// as a code.
fn spelled_out(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if unseen(c) && !matches!(c, '\n' | '\t') {
            shown.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            shown.push(c);
        }
    }
    shown
}

/// The same for every text of a card.
fn spell_out(value: &mut Value) {
    match value {
        Value::String(text) => *text = spelled_out(text),
        Value::Array(items) => items.iter_mut().for_each(spell_out),
        Value::Object(entries) => entries.values_mut().for_each(spell_out),
        _ => (),
    }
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
