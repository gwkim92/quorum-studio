//! Classic URLs are labels for a room's immutable copies. Imported path,
//! workspace and URL fields never grant access to the host filesystem.
mod archive;
mod files;
mod mail;
pub(crate) use mail::mail_tool;

use super::Call;
use crate::{
    Result, document, media as native,
    studio::{Shared, Studio, find},
    web::{Reply, reply},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::BodyExt;
use hyper::body::{Body, Bytes, Frame, SizeHint};
use serde_json::{Value, json};
use std::path::Path;
use std::{
    convert::Infallible,
    fs::File,
    os::unix::fs::FileExt,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
use tokio::task::JoinHandle;
use uuid::Uuid;

pub(crate) use archive::archive;
pub(crate) use files::copy_mail;
pub(crate) use mail::{needs_settlement, settle};
pub(super) use mail::{remove, summary};

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn room<'a>(data: &'a Value, id: &str) -> Result<&'a Value> {
    items(&data["rooms"])
        .iter()
        .find(|r| r["id"] == id)
        .ok_or("ROOM_NOT_FOUND")
}

fn messages(row: &Value) -> impl Iterator<Item = &Value> {
    std::iter::once(row)
        .chain(items(&row["tasks"]))
        .flat_map(|r| items(&r["messages"]))
        .filter(|m| {
            m["hidden"] != true
                && m["internal"] != true
                && m["private"] != true
                && m["author"] != "mail"
        })
}

fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id)
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn extension(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        _ => return document::extension(mime),
    })
}

fn basename(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\'))
        .take(120)
        .collect()
}

fn filename(file: &Value) -> Option<String> {
    let id = file["id"].as_str().filter(|id| valid_id(id))?;
    let ext = extension(file["mime"].as_str()?)?;
    Some(format!("{id}.{ext}"))
}

fn attachment(id: &str, file: &Value) -> Option<Value> {
    let name = filename(file)?;
    let mut meta = json!({"file":name,"name":file["name"].as_str().unwrap_or(&name),
        "mimeType":file["mime"],"bytes":file["bytes"],
        "url":format!("/api/rooms/{}/attachments/{name}", encode(id))});
    if file["carried"] == true {
        meta["carried"] = json!(true);
    }
    Some(meta)
}

// The attachment strip accepts images and documents. Standalone native videos
// use the same Markdown video renderer as archived project results.
pub(super) fn project_message(id: &str, msg: &mut Value) {
    if !msg.is_object() {
        return;
    }
    if !items(&msg["attachments"]).is_empty() && items(&msg["nativeMedia"]).is_empty() {
        msg["mediaMissing"] = json!(true);
    }
    let mut attachments = Vec::new();
    let mut videos = String::new();
    if !msg["runId"].is_string() && msg["nativeBatch"].is_string() {
        msg["runId"] = msg["nativeBatch"].clone();
    }
    for f in items(&msg["nativeMedia"]) {
        if f["link"].is_string() {
            continue;
        }
        if let Some(path) = archive::video_path(f) {
            videos.push_str(&format!(
                "\n\n[{}]({path})",
                filename(f).unwrap_or_default()
            ));
        } else if let Some(meta) = attachment(id, f) {
            attachments.push(meta);
        }
    }
    if !videos.is_empty() {
        if !msg["runId"].is_string() {
            msg["runId"] = msg["id"].clone();
        }
        msg["text"] = json!(format!(
            "{}{videos}",
            msg["text"].as_str().unwrap_or_default()
        ));
    }
    let fields = msg.as_object_mut().unwrap();
    fields.shift_remove("nativeMedia");
    // Always remove unsanitized legacy URLs, even when migration lost a file.
    fields.shift_remove("attachments");
    if !attachments.is_empty() {
        msg["attachments"] = json!(attachments);
    }
}

fn by_name<'a>(r: &'a Value, name: &str) -> Option<&'a Value> {
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        return None;
    }
    items(&r["nativeUploads"])
        .iter()
        .chain(messages(r).flat_map(|m| items(&m["nativeMedia"])))
        .find(|f| filename(f).as_deref() == Some(name) || f["file"] == name)
}

fn resolve_file<'a>(r: &'a Value, input: &Value) -> Result<&'a Value> {
    let f = by_name(r, input["file"].as_str().ok_or("MEDIA_ID")?).ok_or("MEDIA_ID")?;
    if !f["mime"].as_str().is_some_and(|s| s.starts_with("image/")) {
        return Err("MEDIA_FORMAT");
    }
    Ok(f)
}

pub(super) fn resolve(r: &Value, body: &Value) -> Result<Vec<Value>> {
    let Some(files) = body.get("attachments") else {
        return Ok(vec![]);
    };
    files
        .as_array()
        .filter(|a| a.len() <= 4)
        .ok_or("MEDIA_COUNT")?
        .iter()
        .map(|file| {
            let meta = by_name(r, file["file"].as_str().ok_or("MEDIA_ID")?).ok_or("MEDIA_ID")?;
            let mime = meta["mime"].as_str().ok_or("MEDIA_FORMAT")?;
            if meta["mime"] != file["mimeType"]
                || !(mime.starts_with("image/") || document::extension(mime).is_some())
            {
                return Err("MEDIA_FORMAT");
            }
            Ok(meta.clone())
        })
        .collect()
}

fn upload(app: &Shared, id: &str, body: &Value) -> Result<Value> {
    let root = {
        let s = app.lock().map_err(|_| "STATE")?;
        room(&s.data, id)?;
        s.media_root()
    };
    let mime = body["mimeType"].as_str().ok_or("MEDIA_FORMAT")?;
    let text = body["dataBase64"].as_str().ok_or("MEDIA_FORMAT")?;
    let encoded = text
        .strip_prefix(&format!("data:{mime};base64,"))
        .unwrap_or(text);
    if encoded.len() > 8 * 1024 * 1024 {
        return Err("MEDIA_SIZE");
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| "MEDIA_FORMAT")?;
    let name = body["name"].as_str().unwrap_or_default();
    let file = if mime.starts_with("image/") {
        if native::kind(&bytes, 6 * 1024 * 1024)?.0 != mime {
            return Err("MEDIA_FORMAT");
        }
        let mut file = native::save(&root, &bytes)?;
        let clean = basename(name);
        if !clean.is_empty() {
            file["name"] = json!(clean);
        }
        file
    } else {
        document::save(&root, name, mime, &bytes)?
    };
    let result = attachment(id, &file).ok_or("MEDIA_FORMAT")?;
    let mut s = app.lock().map_err(|_| "STATE")?;
    let mut next = s.data.clone();
    let row = find(&mut next, id)?;
    if !row["nativeUploads"].is_array() {
        row["nativeUploads"] = json!([]);
    }
    let staged = row["nativeUploads"].as_array_mut().unwrap();
    staged.push(file);
    // Keep the staged lookup bounded. Sent attachments are also resolved
    // through their permanent message records.
    if staged.len() > 128 {
        staged.drain(..staged.len() - 128);
    }
    s.commit(next)?;
    Ok(result)
}

fn range(header: &str, len: usize) -> Option<std::ops::Range<usize>> {
    let (a, b) = header.strip_prefix("bytes=")?.split_once('-')?;
    let number = |v: &str| {
        if v.bytes().all(|n| n.is_ascii_digit()) {
            v.parse::<usize>().ok()
        } else {
            None
        }
    };
    let (start, end) = if a.is_empty() {
        (len.saturating_sub(number(b)?), len)
    } else {
        (
            number(a)?,
            if b.is_empty() {
                len
            } else {
                number(b)?.saturating_add(1).min(len)
            },
        )
    };
    (start < end).then_some(start..end)
}

// Hyper requests another read only after the previous chunk is consumed.
// A stalled or disconnected client never pins a blocking thread.
const BLOCK: usize = 128 * 1024;
struct FileBody {
    file: Arc<File>,
    offset: usize,
    end: usize,
    reading: Option<JoinHandle<std::io::Result<Bytes>>>,
}
impl Body for FileBody {
    type Data = Bytes;
    type Error = Infallible;
    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact((self.end - self.offset) as u64)
    }
    fn is_end_stream(&self) -> bool {
        self.end == self.offset
    }
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, Infallible>>> {
        if self.is_end_stream() {
            return Poll::Ready(None);
        }
        if self.reading.is_none() {
            let file = Arc::clone(&self.file);
            let offset = self.offset;
            let count = (self.end - offset).min(BLOCK);
            self.reading = Some(tokio::task::spawn_blocking(move || {
                let mut buf = vec![0; count];
                file.read_exact_at(&mut buf, offset as u64)?;
                Ok(Bytes::from(buf))
            }));
        }
        let result = std::task::ready!(Pin::new(self.reading.as_mut().unwrap()).poll(cx));
        self.reading = None;
        match result {
            Ok(Ok(bytes)) => {
                self.offset += bytes.len();
                Poll::Ready(Some(Ok(Frame::data(bytes))))
            }
            // An unexpected short read ends the connection before its
            // advertised Content-Length. Never pad a changed file.
            _ => {
                self.offset = self.end;
                Poll::Ready(None)
            }
        }
    }
}

pub(crate) fn native_reply(root: &Path, id: &str, header: &str) -> Result<Reply> {
    let source = native::Source::native(root, id)?;
    let (mime, _) = source.format(false)?;
    Ok(serve(mime, source, header, None))
}

fn serve(mime: &str, source: native::Source, header: &str, download: Option<&str>) -> Reply {
    let len = source.size as usize;
    let (status, part, content_range) = if header.is_empty() {
        (200, 0..len, None)
    } else if let Some(part) = range(header, len) {
        let desc = format!("bytes {}-{}/{len}", part.start, part.end - 1);
        (206, part, Some(desc))
    } else {
        (416, 0..0, Some(format!("bytes */{len}")))
    };
    let mut res = reply(
        status,
        if download.is_some() {
            "application/octet-stream"
        } else {
            mime
        },
        Bytes::new(),
    );
    let size = part.len();
    *res.body_mut() = FileBody {
        file: Arc::new(source.file),
        offset: part.start,
        end: part.end,
        reading: None,
    }
    .boxed_unsync();
    res.headers_mut().insert(
        "content-length",
        hyper::header::HeaderValue::from(size as u64),
    );
    let headers = res.headers_mut();
    headers.insert(
        "accept-ranges",
        hyper::header::HeaderValue::from_static("bytes"),
    );
    if let Some(v) = content_range.and_then(|s| s.parse().ok()) {
        headers.insert("content-range", v);
    }
    if let Some(name) = download {
        let disposition = format!("attachment; filename*=UTF-8''{}", encode(name));
        if let Ok(value) = disposition.parse() {
            headers.insert("content-disposition", value);
        }
    }
    res
}

fn lookup(s: &Studio, id: &str, action: &str, path: &str, run: &str) -> Result<Value> {
    let found = if path.starts_with("/api/captures/") {
        native::capture_path(&json!({"url":path,"mimeType":"image/png"})).ok_or("MEDIA_ID")?;
        items(&s.data["rooms"])
            .iter()
            .flat_map(messages)
            .flat_map(|m| items(&m["nativeMedia"]))
            .find(|f| f["capture"] == path && f["mime"] == "image/png")
    } else {
        let r = room(&s.data, id)?;
        let name = action.strip_prefix("attachments/").ok_or("MEDIA_ID")?;
        by_name(r, name)
            .filter(|f| run.is_empty() || !f["link"].is_string() || f["file"] != name)
            .or_else(|| archive::lookup(r, run, name))
    };
    found.cloned().ok_or("MEDIA_ID")
}

pub(super) async fn binary(c: &Call<'_>) -> Option<Reply> {
    // The installed local gate has already checked the browser's ticket
    // and resolved a unique room. Never fall back to an attachment or path.
    if c.method == "GET" {
        if let Some(id) = c.action.strip_prefix("captures/live-") {
            return Some(match crate::browser::preview::image(c.room, id) {
                Some((mime, bytes)) => reply(200, mime, bytes),
                None => reply(404, "application/json", r#"{"error":"FRAME_EXPIRED"}"#),
            });
        }
    }
    let preview = c.action == "mail"
        && c.query
            .split('&')
            .any(|s| s.split('=').next() == Some("preview"));
    let mailbox = c.action.starts_with("mail/") || preview;
    if c.method != "GET"
        || !(mailbox
            || c.action.starts_with("attachments/")
            || c.path.starts_with("/api/captures/"))
    {
        return None;
    }
    let (app, id, action, path, range) = (
        c.entry.app.clone(),
        c.room.to_owned(),
        c.action.to_owned(),
        c.path.to_owned(),
        c.range.to_owned(),
    );
    let (run, query, inline, tree) = (
        c.param("runId"),
        c.param("preview"),
        c.param("inline") == "1",
        c.param("tree"),
    );
    let projects = if path.starts_with("/api/captures/") {
        c.projects.entries().ok()
    } else {
        None
    };
    let res = tokio::task::spawn_blocking(move || -> Result<Reply> {
        if mailbox {
            let (mime, bytes, name) = files::download(&app, &id, &action, &query, &tree)?;
            let download = (!preview && (!inline || mime.is_none())).then_some(name.as_str());
            Ok(serve(
                mime.unwrap_or("application/octet-stream"),
                bytes,
                &range,
                download,
            ))
        } else {
            let (root, file) = if let Some(entries) = projects {
                let mut candidate = None;
                for entry in entries {
                    let s = entry.app.lock().map_err(|_| "STATE")?;
                    if let Ok(file) = lookup(&s, &id, &action, &path, &run) {
                        if candidate.is_some() {
                            return Err("AMBIGUOUS_ROOM");
                        }
                        candidate = Some((s.media_root(), file));
                    }
                }
                candidate.ok_or("MEDIA_ID")?
            } else {
                let s = app.lock().map_err(|_| "STATE")?;
                (s.media_root(), lookup(&s, &id, &action, &path, &run)?)
            };
            let key = file["id"].as_str().ok_or("MEDIA_ID")?;
            if let Some((_, mime)) = document::format(&file) {
                let mut source = native::Source::native(&root, key)?;
                document::verify(&mut source, &file)?;
                Ok(serve(mime, source, &range, file["name"].as_str()))
            } else {
                native_reply(&root, key, &range)
            }
        }
    })
    .await;
    Some(match res {
        Ok(Ok(r)) => r,
        _ => reply(404, "application/json", r#"{"error":"MEDIA_MISSING"}"#),
    })
}

pub(super) async fn route(c: &Call<'_>) -> Option<Result<Value>> {
    let is_upload = c.method == "POST" && c.action == "attachments";
    if !is_upload && (c.action != "mail" || !matches!(c.method, "GET" | "POST")) {
        return None;
    }
    let app = c.entry.app.clone();
    let id = c.room.to_owned();
    let body = c.body.clone();
    let view = c.method == "GET";
    let feed = c
        .query
        .split('&')
        .any(|s| s.split('=').next() == Some("feed"));
    Some(
        tokio::task::spawn_blocking(move || {
            if is_upload {
                upload(&app, &id, &body)
            } else if view {
                mail::view(&app, &id, feed)
            } else {
                mail::action(&app, &id, &body)
            }
        })
        .await
        .unwrap_or(Err("STATE")),
    )
}

pub(crate) fn import(data: &mut Value, source: &Path, file: &Path) -> Result<()> {
    let parent = source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    for r in data["rooms"].as_array_mut().ok_or("INVALID_STORE")? {
        archive::import(r, parent, &native::root(file));
        // Pending uploads from another store are not media grants.
        if let Some(map) = r.as_object_mut() {
            map.shift_remove("nativeUploads");
        }
    }
    files::import(data, parent, file);
    Ok(())
}

pub(crate) fn initialize(data: &mut Value) {
    for r in data["rooms"].as_array_mut().into_iter().flatten() {
        archive::initialize(r);
    }
}

#[cfg(test)]
mod tests;
