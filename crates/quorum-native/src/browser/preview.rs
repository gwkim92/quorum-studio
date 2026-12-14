//! Ephemeral browser images are local-only and never enter a transcript,
//! attachment store or replay journal. Watchers retain only a metadata event.
use base64::{Engine, engine::general_purpose::STANDARD};
use hyper::body::Bytes;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
use tokio::sync::watch;
use uuid::Uuid;

const LIMIT: usize = 6 * 1024 * 1024;
struct Picture {
    id: String,
    mime: &'static str,
    bytes: Bytes,
    dimensions: Option<(u32, u32)>,
}
struct Slot {
    picture: Option<Picture>,
    signal: watch::Sender<Value>,
}
fn closed() -> Value {
    json!({"phase":"closed","clear":true})
}
impl Default for Slot {
    fn default() -> Self {
        Self {
            picture: None,
            signal: watch::channel(closed()).0,
        }
    }
}
static ROOMS: LazyLock<Mutex<HashMap<String, Slot>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) struct Subscription {
    room: String,
    rx: watch::Receiver<Value>,
}
impl Subscription {
    pub fn snapshot(&mut self) -> Value {
        self.rx.borrow_and_update().clone()
    }
    pub async fn changed(&mut self) -> bool {
        self.rx.changed().await.is_ok()
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        if let Ok(mut rooms) = ROOMS.lock() {
            if rooms.get(&self.room).is_some_and(|s| {
                s.signal.receiver_count() == 1 && s.signal.borrow()["phase"] == "closed"
            }) {
                rooms.remove(&self.room);
            }
        }
    }
}
pub(crate) fn subscribe(room: &str) -> Option<Subscription> {
    let mut rooms = ROOMS.lock().ok()?;
    let rx = rooms.entry(room.to_owned()).or_default().signal.subscribe();
    Some(Subscription {
        room: room.to_owned(),
        rx,
    })
}

pub(crate) fn clear(room: &str) {
    let Ok(mut rooms) = ROOMS.lock() else { return };
    let Some(slot) = rooms.get_mut(room) else {
        return;
    };
    slot.picture = None;
    if slot.signal.receiver_count() == 0 {
        rooms.remove(room);
    } else {
        slot.signal.send_replace(closed());
    }
}

pub(crate) fn image(room: &str, id: &str) -> Option<(&'static str, Bytes)> {
    let map = ROOMS.lock().ok()?;
    let picture = map.get(room)?.picture.as_ref()?;
    (picture.id == id).then(|| (picture.mime, picture.bytes.clone()))
}

fn picture(result: &Value) -> Option<Picture> {
    if result["isError"] == true {
        return None;
    }
    let content = result["content"].as_array().or_else(|| result.as_array())?;
    let item = content.iter().find(|v| v["type"] == "image")?;
    let expected = item["mimeType"]
        .as_str()
        .filter(|s| matches!(*s, "image/png" | "image/jpeg"))?;
    let encoded = item["data"]
        .as_str()
        .filter(|s| s.len() <= LIMIT.div_ceil(3) * 4)?;
    let bytes = STANDARD.decode(encoded).ok()?;
    let (mime, _) = crate::media::kind(&bytes, LIMIT).ok()?;
    if mime != expected {
        return None;
    }
    let dimensions = if mime == "image/png" {
        Some(png_dimensions(&bytes)?)
    } else {
        None
    };
    Some(Picture {
        id: Uuid::new_v4().to_string(),
        mime,
        bytes: Bytes::from(bytes),
        dimensions,
    })
}

pub(super) fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if crate::media::kind(bytes, LIMIT).ok()?.0 != "image/png" {
        return None;
    }
    let w = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    ((1..=2560).contains(&w) && (1..=10000).contains(&h)).then_some((w, h))
}

pub(super) fn counts(errors: &[String]) -> Value {
    let console = errors
        .iter()
        .filter(|e| matches!(e.as_str(), "Page exception" | "Console error"))
        .count();
    json!({"consoleErrorCount":console,"networkErrorCount":errors.len()-console})
}

fn segment(room: &str) -> String {
    let mut out = String::new();
    for b in room.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}

// Allow short, readable local routes. Never propagate parameters, fragments,
// credentials, escaped path bytes, opaque identifiers or authentication links.
fn local_route(url: &str) -> Option<String> {
    let origin = super::cdp::origin(url)?;
    let path = url.strip_prefix(&origin)?.split(['?', '#']).next()?;
    if path.is_empty() || path == "/" || path.len() > 180 {
        return Some(origin);
    }
    for part in path[1..].split('/') {
        let lower = part.to_ascii_lowercase();
        if part.len() > 32
            || part.starts_with('.')
            || part.contains("..")
            || !part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            || part.bytes().filter(u8::is_ascii_digit).count() > 8
            || part.len() > 16 && !part.contains(['-', '_', '.'])
            || [
                "password",
                "sensitive",
                "secret",
                "token",
                "session",
                "signin",
                "login",
                "auth",
                "invite",
                "reset",
                "credential",
                "callback",
                "access-key",
                "apikey",
                "api-key",
                "private",
                "verify-email",
                "otp",
            ]
            .iter()
            .any(|k| lower.contains(k))
        {
            return Some(origin);
        }
    }
    Some(format!("{origin}{path}"))
}

pub(super) fn target(url: &str, point: Option<(f64, f64)>) -> Value {
    let mut out = json!({"url":local_route(url)});
    if let Some((x, y)) =
        point.filter(|(x, y)| (0.0..2560.).contains(x) && (0.0..2000.).contains(y))
    {
        out["x"] = json!(x.round() as u64);
        out["y"] = json!(y.round() as u64);
    }
    out
}

pub(crate) fn publish(room: &str, agent: &str, name: &str, url: &str, result: Option<&Value>) {
    if room.is_empty()
        || matches!(room, "." | "..")
        || room.contains(['/', '\\', '\0'])
        || !matches!(agent, "codex" | "claude" | "anti")
        || !super::NAMES.contains(&name)
    {
        return;
    }
    // Construct a fresh event without MCP text, typed values, page titles,
    // selectors, expressions or console output.
    let Some(origin) = super::cdp::origin(url) else {
        clear(room);
        return;
    };
    let incoming = result.and_then(picture);
    let Ok(mut rooms) = ROOMS.lock() else { return };
    let slot = rooms.entry(room.to_owned()).or_default();
    let phase = if result.is_none() { "acting" } else { "frame" };
    let agent_name = match agent {
        "claude" => "Claude",
        "anti" => "Antigravity",
        _ => "Codex",
    };
    let ui_tool = if name == super::screenshot::NAME {
        "quorum_capture_url"
    } else {
        name
    };
    let previous = slot.signal.borrow().clone();
    let prior = previous["url"].as_str().unwrap_or_default();
    let same_origin = super::cdp::origin(prior).as_deref() == Some(origin.as_str());
    let meta = result
        .map(|r| &r["_meta"]["preview"])
        .unwrap_or(&Value::Null);
    let route = meta["url"]
        .as_str()
        .and_then(local_route)
        .filter(|path| super::cdp::origin(path).as_ref() == Some(&origin))
        .or_else(|| {
            if name == super::NAMES[0] || name == super::screenshot::NAME {
                local_route(url)
            } else {
                same_origin.then(|| prior.to_owned())
            }
        })
        .unwrap_or(origin);
    let mut payload = json!({"phase":phase,"tool":ui_tool,"agent":agent,"agentName":agent_name,
        "url":route,"detail":route});
    for key in ["consoleErrorCount", "networkErrorCount"] {
        let count = match result {
            Some(r) => r["_meta"][key].as_u64().unwrap_or(0).min(32),
            None if same_origin => previous[key].as_u64().unwrap_or(0),
            None => 0,
        };
        payload[key] = json!(count);
    }
    if !same_origin {
        payload["clear"] = json!(true);
    }
    if prior != route {
        slot.picture = None;
        if same_origin {
            payload["clearImage"] = json!(true);
        }
    }
    if let Some(pic) = incoming {
        slot.picture = Some(pic);
    }
    if let Some(pic) = &slot.picture {
        if let Some((width, height)) = pic.dimensions {
            payload["width"] = json!(width);
            payload["height"] = json!(height);
        }
        payload["imageUrl"] = json!(format!(
            "/api/rooms/{}/captures/live-{}",
            segment(room),
            pic.id
        ));
    }
    if let (Some(x), Some(y)) = (meta["x"].as_u64(), meta["y"].as_u64()) {
        if matches!(name, "quorum_browser_click" | "quorum_browser_type")
            && x < payload["width"].as_u64().unwrap_or(2560)
            && y < payload["height"].as_u64().unwrap_or(2000)
        {
            payload["point"] =
                json!({"x":x,"y":y,"kind":if name=="quorum_browser_click"{"click"}else{"type"}});
        }
    }
    // A watch receiver may miss intermediate events. Include a bounded
    // history of completed actions in the latest snapshot for reconnects.
    let mut trail = if same_origin {
        previous["trail"].as_array().cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    if result.is_some() {
        let mut item = json!({"tool":ui_tool,"agent":agent,"url":route});
        if payload["point"].is_object() {
            item["point"] = payload["point"].clone();
        }
        trail.insert(0, item);
        trail.truncate(5);
    }
    payload["trail"] = json!(trail);
    slot.signal.send_replace(payload);
}

#[cfg(test)]
mod tests {
    use super::*;
    const OPEN: &str = "quorum_browser_open";
    const URL: &str = "http://localhost:5173";
    const PNG: &[u8] = include_bytes!("../../../../public/icons/icon-192.png");
    fn sample() -> Value {
        json!({"content":[{"type":"text","text":"sensitive-title"},{"type":"image","mimeType":"image/png","data":STANDARD.encode(PNG)}],
            "arguments":{"text":"sensitive-input","selector":"sensitive-id"}})
    }
    fn id(frame: &Value) -> &str {
        frame["imageUrl"]
            .as_str()
            .unwrap()
            .split_once("/captures/live-")
            .unwrap()
            .1
    }

    #[tokio::test]
    async fn metadata_and_frames_are_ephemeral_local_and_room_scoped() {
        let room = "isolated room";
        let mut active = subscribe(room).unwrap();
        let mut other = subscribe("unrelated").unwrap();
        assert_eq!(active.snapshot(), closed());
        publish(room, "codex", OPEN, URL, None);
        assert!(active.changed().await);
        assert_eq!(active.snapshot()["phase"], "acting");
        publish(
            room,
            "codex",
            OPEN,
            "http://localhost:5173/sensitive-path?key=sensitive-token",
            Some(&sample()),
        );
        assert!(active.changed().await);
        let frame = active.snapshot();
        assert_eq!(frame["phase"], "frame");
        assert_eq!(frame["url"], URL);
        assert_eq!(frame["agentName"], "Codex");
        assert_eq!(frame["width"], 192);
        assert_eq!(frame["height"], 192);
        assert!(
            frame["imageUrl"]
                .as_str()
                .unwrap()
                .starts_with("/api/rooms/isolated%20room/captures/live-")
        );
        assert!(!frame.to_string().contains("sensitive"));
        assert!(!frame.to_string().contains("base64"));
        assert!(frame.to_string().len() < 512);
        let (mime, bytes) = image(room, id(&frame)).unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(bytes.as_ref(), PNG);
        assert!(image("unrelated", id(&frame)).is_none());
        assert_eq!(other.snapshot(), closed());
        assert!(!other.rx.has_changed().unwrap());
        let mut reconnect = subscribe(room).unwrap();
        assert_eq!(reconnect.snapshot(), frame);
        publish(room, "codex", "quorum_browser_click", URL, None);
        assert_eq!(id(&active.snapshot()), id(&frame));
        publish(room, "codex", "quorum_browser_click", URL, Some(&sample()));
        let latest = active.snapshot();
        assert_ne!(id(&latest), id(&frame));
        assert!(image(room, id(&frame)).is_none());
        clear(room);
        assert!(image(room, id(&latest)).is_none());
        assert_eq!(active.snapshot(), closed());
        assert_eq!(reconnect.snapshot(), closed());
        drop(reconnect);
        drop(active);
        assert!(!ROOMS.lock().unwrap().contains_key(room));
    }

    #[test]
    fn local_paths_and_resolved_points_survive_reconnections_without_input() {
        let room = "ephemeral-trail";
        let mut sub = subscribe(room).unwrap();
        let route = "http://localhost:5173/docs/start";
        for path in [
            "/password/reset",
            "/api/token/xyz",
            "/%61bc",
            "/.env",
            "/sign-in/secret",
            "/1234567890123456",
        ] {
            assert_eq!(local_route(&format!("{URL}{path}")).as_deref(), Some(URL));
        }
        assert!(local_route("http://user:password@localhost:5173/docs").is_none());
        assert_eq!(target(route, Some((-1., 2.)))["x"], Value::Null);
        for index in 0..7 {
            let mut result = sample();
            result["_meta"]["preview"] = target(
                &format!("{route}?secret=value#hidden"),
                Some((index as f64, 25.5)),
            );
            result["_meta"]["preview"]["text"] = json!("sensitive");
            publish(room, "claude", "quorum_browser_type", URL, None);
            publish(room, "claude", "quorum_browser_type", URL, Some(&result));
        }
        let frame = sub.snapshot();
        assert_eq!(frame["url"], route);
        assert_eq!(frame["point"], json!({"kind":"type","x":6,"y":26}));
        assert_eq!(frame["trail"].as_array().unwrap().len(), 5);
        assert_eq!(frame["trail"][4]["point"]["x"], 2);
        assert_eq!(subscribe(room).unwrap().snapshot(), frame);
        for private in ["sensitive", "secret", "hidden", "?", "#"] {
            assert!(!frame.to_string().contains(private));
        }
        publish(room, "claude", OPEN, "http://localhost:5173/another", None);
        let next = sub.snapshot();
        assert_eq!(next["clearImage"], true);
        assert!(next["imageUrl"].is_null());
        assert!(next["point"].is_null());
        assert!(image(room, id(&frame)).is_none());
        clear(room);
    }

    #[test]
    fn screenshot_preview_maps_tool_and_projects_counts_only() {
        let room = "screenshot-only";
        let mut sub = subscribe(room).unwrap();
        let mut sample = sample();
        sample["_meta"] = counts(&[
            "Console error".into(),
            "Page exception".into(),
            "Network request failed".into(),
        ]);
        sample["_meta"]["private"] = json!("sensitive-value");
        publish(
            room,
            "anti",
            super::super::screenshot::NAME,
            URL,
            Some(&sample),
        );
        let frame = sub.snapshot();
        assert_eq!(frame["consoleErrorCount"], 2);
        assert_eq!(frame["networkErrorCount"], 1);
        assert_eq!(frame["tool"], "quorum_capture_url");
        assert_eq!(frame["agentName"], "Antigravity");
        assert_eq!(frame["width"], 192);
        assert!(!frame.to_string().contains("sensitive"));
        publish(room, "anti", OPEN, URL, None);
        assert_eq!(sub.snapshot()["consoleErrorCount"], 2);
        clear(room);
    }

    #[test]
    fn rejects_nonlocal_urls_unrecognized_tools_and_forged_images() {
        let room = "rejected";
        let mut sub = subscribe(room).unwrap();
        for url in [
            "https://example.org:1234",
            "http://bad@localhost:5050",
            "http://127.0.0.1:4387",
        ] {
            publish(room, "claude", OPEN, url, Some(&sample()));
            assert_eq!(sub.snapshot(), closed());
        }
        publish(room, "unknown", OPEN, URL, Some(&sample()));
        publish(room, "claude", "sensitive-input", URL, Some(&sample()));
        assert_eq!(sub.snapshot(), closed());
        for (mime, data) in [
            ("image/jpeg", STANDARD.encode(PNG)),
            ("image/png", "bad".into()),
            ("image/svg+xml", STANDARD.encode(b"<svg/>")),
        ] {
            assert!(
                picture(&json!({"content":[{"type":"image","mimeType":mime,"data":data}]}))
                    .is_none()
            );
        }
        let mut bad = sample();
        bad["isError"] = json!(true);
        assert!(picture(&bad).is_none());
        publish(room, "claude", OPEN, URL, Some(&sample()));
        let frame = sub.snapshot();
        publish(room, "claude", OPEN, "http://127.0.0.1:5151", None);
        assert!(image(room, id(&frame)).is_none());
        assert_eq!(sub.snapshot()["clear"], true);
        clear(room);
    }
}
