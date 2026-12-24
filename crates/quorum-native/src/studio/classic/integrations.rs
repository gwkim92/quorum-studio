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
    consent,
    gate::{
        Gate, Judged, Refusal, ToolAccess, Verdict, ask_anew, earlier_requests, offer_held,
        typed_request, unanswered,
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
            // Default_Ignorable_Code_Point and the separators.
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
                | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
                // The other format characters.
                | '\u{600}'..='\u{605}' | '\u{6dd}' | '\u{70f}' | '\u{890}' | '\u{891}'
                | '\u{8e2}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}'
                // An empty picture.
                | '\u{2800}' | '\u{16fe4}' | '\u{1d159}'
        )
}

/// Text that somebody decides about. What nobody could see in it stands there
/// as a code.
pub(crate) fn spelled_out(text: &str) -> String {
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

/// As many names as fit, and how many there are besides.
pub(crate) fn listed(names: &[String], limit: usize) -> String {
    let mut line = String::new();
    let mut left = limit;
    for (at, name) in names.iter().enumerate() {
        let length = name.chars().count() + 2;
        if at > 0 && length > left {
            return format!("{line} 외 {}개", names.len() - at);
        }
        if at > 0 {
            line.push_str(", ");
        }
        line.extend(name.chars().take(limit));
        left = left.saturating_sub(length);
    }
    line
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Unicode 17: every character with the property
    /// Default_Ignorable_Code_Point and of the category Cf, the separators of
    /// lines and paragraphs, and three with an empty picture.
    const UNSEEN: [(u32, u32); 30] = [
        (0xad, 0xad),
        (0x34f, 0x34f),
        (0x600, 0x605),
        (0x61c, 0x61c),
        (0x6dd, 0x6dd),
        (0x70f, 0x70f),
        (0x890, 0x891),
        (0x8e2, 0x8e2),
        (0x115f, 0x1160),
        (0x17b4, 0x17b5),
        (0x180b, 0x180f),
        (0x200b, 0x200f),
        (0x2028, 0x202e),
        (0x2060, 0x206f),
        (0x2800, 0x2800),
        (0x3164, 0x3164),
        (0xfe00, 0xfe0f),
        (0xfeff, 0xfeff),
        (0xffa0, 0xffa0),
        (0xfff0, 0xfffb),
        (0x110bd, 0x110bd),
        (0x110cd, 0x110cd),
        (0x13430, 0x1343f),
        (0x16fe4, 0x16fe4),
        (0x1bca0, 0x1bca3),
        (0x1d159, 0x1d159),
        (0x1d173, 0x1d17a),
        (0xe0000, 0xe0fff),
        (0x7f, 0xa0),
        (0x3000, 0x3000),
    ];

    #[test]
    fn a_card_spells_out_every_character_that_nobody_sees() {
        for (first, last) in UNSEEN {
            for code in first..=last {
                let text = format!("a{}b", char::from_u32(code).unwrap());
                assert_eq!(spelled_out(&text), format!("a\\u{{{code:x}}}b"));
            }
        }
        let seen = "npm run build\n\tgrep 한글 \u{1112}\u{1161} é e\u{301} 日本 ٠ ⠁ ✓ 🙂 𝄞";
        assert_eq!(spelled_out(seen), seen);
    }
}
