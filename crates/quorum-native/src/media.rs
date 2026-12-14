//! Binary media stays outside the JSON snapshot. Clients can only dereference
//! opaque native IDs. Provider output may name a file below the project root.
use crate::Result;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use uuid::Uuid;

pub const LIMIT: usize = 64 * 1024 * 1024;

const SEND_IMAGE_LIMIT: usize = 6 * 1024 * 1024;
// Legacy project renders can exceed the composer's input limit. They can
// be viewed and backed up, but must still pass send limits on a new turn.
const ARCHIVE_IMAGE_LIMIT: usize = 16 * 1024 * 1024;

fn kind(data: &[u8], image_limit: usize) -> Result<(&'static str, &'static str)> {
    let format = if data.starts_with(b"\x89PNG\r\n\x1a\n") && data.get(12..16) == Some(b"IHDR") {
        ("image/png", "png")
    } else if data.starts_with(b"\xff\xd8\xff") && data.len() > 12 {
        ("image/jpeg", "jpg")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        ("image/webp", "webp")
    } else if data.starts_with(b"GIF89a") || data.starts_with(b"GIF87a") {
        ("image/gif", "gif")
    } else if data.starts_with(b"\x1aE\xdf\xa3")
        && data[..data.len().min(256)].windows(4).any(|s| s == b"webm")
    {
        ("video/webm", "webm")
    } else if data.get(4..8) == Some(b"ftyp") && data.len() >= 16 {
        match &data[8..12] {
            b"qt  " => ("video/quicktime", "mov"),
            b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1" | b"M4V " | b"iso5" | b"iso6" => {
                ("video/mp4", "mp4")
            }
            _ => return Err("MEDIA_FORMAT"),
        }
    } else {
        return Err("MEDIA_FORMAT");
    };
    if data.len() > LIMIT || (format.0.starts_with("image/") && data.len() > image_limit) {
        return Err("MEDIA_SIZE");
    }
    Ok(format)
}
pub fn root(store: &Path) -> PathBuf {
    store.with_file_name("native-media")
}
fn valid(id: &str) -> Result<()> {
    if Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id) {
        Ok(())
    } else {
        Err("MEDIA_ID")
    }
}
pub fn read(root: &Path, id: &str) -> Result<(&'static str, Vec<u8>)> {
    valid(id)?;
    let bytes = quorum_files::media(root, Path::new(id), LIMIT as u64)?;
    Ok((kind(&bytes, ARCHIVE_IMAGE_LIMIT)?.0, bytes))
}
pub fn save(root: &Path, data: &[u8]) -> Result<Value> {
    store_media(root, data, SEND_IMAGE_LIMIT)
}
fn store_media(root: &Path, data: &[u8], image_limit: usize) -> Result<Value> {
    let (mime, ext) = kind(data, image_limit)?;
    let id = Uuid::new_v4().to_string();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)
        .map_err(|_| "MEDIA_DIR")?;
    quorum_files::create_bytes(&root.join(&id), data)?;
    Ok(json!({"id":id,"mime":mime,"bytes":data.len(),"name":format!("attachment.{ext}")}))
}
pub fn resolve(root: &Path, body: &Value) -> Result<Vec<Value>> {
    let Some(items) = body.get("attachments") else {
        return Ok(Vec::new());
    };
    let items = items
        .as_array()
        .filter(|a| a.len() <= 4)
        .ok_or("MEDIA_COUNT")?;
    let mut total = 0;
    let mut out = Vec::new();
    for item in items {
        let id = item["id"].as_str().ok_or("MEDIA_ID")?;
        let (mime, data) = read(root, id)?;
        kind(&data, SEND_IMAGE_LIMIT)?;
        total += data.len();
        if total > LIMIT {
            return Err("MEDIA_SIZE");
        }
        let name: String = item["name"]
            .as_str()
            .unwrap_or("attachment")
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '/' | '\\'))
            .take(120)
            .collect();
        out.push(json!({"id":id,"mime":mime,"bytes":data.len(),"name":name}));
    }
    Ok(out)
}

// Only the files selected for this turn are placed in a private staging folder.
pub struct Inputs {
    pub dir: Option<TempDir>,
    pub paths: Vec<(PathBuf, String)>,
}
impl Inputs {
    pub fn prepare(root: &Path, items: &Value) -> Result<Self> {
        let mut files = Self {
            dir: None,
            paths: Vec::new(),
        };
        let Some(items) = items.as_array().filter(|a| !a.is_empty()) else {
            return Ok(files);
        };
        let dir = tempfile::tempdir().map_err(|_| "MEDIA_DIR")?;
        for (index, item) in items.iter().enumerate() {
            let (mime, bytes) = read(root, item["id"].as_str().ok_or("MEDIA_ID")?)?;
            let path = dir.path().join(format!(
                "input-{}.{}",
                index + 1,
                kind(&bytes, SEND_IMAGE_LIMIT)?.1
            ));
            quorum_files::create_bytes(&path, &bytes)?;
            files.paths.push((path, mime.to_owned()));
        }
        files.dir = Some(dir);
        Ok(files)
    }
}
pub fn collect(root: &Path, project: &Path, text: &str) -> (Vec<Value>, bool) {
    let mut failed = false;
    let mut out = Vec::new();
    for value in text
        .lines()
        .filter_map(|s| s.strip_prefix("QUORUM_MEDIA "))
        .take(4)
    {
        let path = Path::new(value.trim());
        let result =
            quorum_files::media(project, path, LIMIT as u64).and_then(|data| save(root, &data));
        match result {
            Ok(mut info) => {
                info["name"] = json!(path.file_name().unwrap_or_default().to_string_lossy());
                out.push(info);
            }
            Err(_) => failed = true,
        }
    }
    (out, failed)
}

// The old capture API stored an internal URL instead of a filename. Recognize
// only its literal route and open the corresponding sibling file, never a URL.
fn capture_path(file: &Value) -> Option<PathBuf> {
    if file["mimeType"] != "image/png" {
        return None;
    }
    let (dir, name) = file["url"]
        .as_str()?
        .strip_prefix("/api/captures/")?
        .split_once('/')?;
    if !(1..=90).contains(&dir.len())
        || !dir
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let (prefix, digits) = name.strip_suffix(".png")?.split_once('-')?;
    if !matches!(prefix, "capture" | "browser" | "computer")
        || digits.len() != 2
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(Path::new("captures").join(dir).join(name))
}

fn copy_media(
    path: PathBuf,
    base: &Path,
    destination: &Path,
    copied: &mut std::collections::HashMap<PathBuf, Value>,
) -> Result<Value> {
    if let Some(saved) = copied.get(&path) {
        return Ok(saved.clone());
    }
    let capture = path.starts_with("captures");
    let limit = if capture { SEND_IMAGE_LIMIT } else { LIMIT };
    let bytes = quorum_files::media(base, &path, limit as u64)?;
    if capture && kind(&bytes, SEND_IMAGE_LIMIT)?.0 != "image/png" {
        return Err("MEDIA_FORMAT");
    }
    let item = store_media(destination, &bytes, ARCHIVE_IMAGE_LIMIT)?;
    copied.insert(path, item.clone());
    Ok(item)
}

// Import only sibling attachment trees. Never follow URLs, absolute paths
// or CLI-provided working directories stored in an imported snapshot.
pub fn migrate(room: &mut Value, source: &Path, destination: &Path) {
    let Some(base) = source.parent() else { return };
    let base = if base.as_os_str().is_empty() {
        Path::new(".")
    } else {
        base
    };
    let room_id = room["id"].as_str().unwrap_or_default().to_owned();
    let component =
        |name: &str| !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\']);
    // Archived replies can include 20 captures and 32 each of the image and
    // video snapshots, in addition to the four ordinary composer attachments.
    // The four-file limit for a new request is enforced separately in resolve.
    const ARCHIVED_ITEMS: usize = 20 + 32 + 32 + 4;
    // A task reply is frequently mirrored in the room transcript. Keep a
    // single immutable copy and let each reference retain its display name.
    let mut copied = std::collections::HashMap::<PathBuf, Value>::new();
    let mut migrate_messages = |row: &mut Value| {
        for msg in row["messages"].as_array_mut().into_iter().flatten() {
            let old = msg
                .get("nativeMedia")
                .and_then(Value::as_array)
                .or_else(|| msg["attachments"].as_array());
            let Some(items) = old else { continue };
            if items.is_empty() {
                continue;
            }
            let mut native = Vec::new();
            let mut missing = items.len() > ARCHIVED_ITEMS || msg["mediaMissing"] == true;
            for file in items.iter().take(ARCHIVED_ITEMS) {
                let path = if let Some(id) = file["id"]
                    .as_str()
                    .filter(|s| valid(s).is_ok() && file.get("mime").is_some())
                {
                    Path::new("native-media").join(id)
                } else if let Some(name) = file["file"]
                    .as_str()
                    .filter(|s| component(s) && component(&room_id))
                {
                    Path::new("attachments").join(&room_id).join(name)
                } else if let Some(path) = capture_path(file) {
                    path
                } else {
                    missing = true;
                    continue;
                };
                match copy_media(path, base, destination, &mut copied) {
                    Ok(mut item) => {
                        if let Some(name) = file["name"].as_str().filter(|s| component(s)) {
                            item["name"] = json!(name.chars().take(120).collect::<String>());
                        }
                        native.push(item);
                    }
                    Err(_) => missing = true,
                }
            }
            msg["nativeMedia"] = json!(native);
            msg["mediaMissing"] = json!(missing);
        }
    };
    migrate_messages(room);
    for task in room["tasks"].as_array_mut().into_iter().flatten() {
        migrate_messages(task);
    }
}

// Publish the JSON last. If a referenced file cannot be copied, callers
// must never mistake an incomplete folder for a restorable backup.
pub fn bundle(source: &Path, destination: &Path) -> Result<Value> {
    use std::collections::HashSet;
    let data = crate::load(source)?;
    if !data["nativeProject"].is_string() {
        return Err("NATIVE_ONLY");
    }
    let mut ids = HashSet::new();
    for room in data["rooms"].as_array().ok_or("INVALID_STORE")? {
        for row in std::iter::once(room).chain(room["tasks"].as_array().into_iter().flatten()) {
            for m in row["messages"].as_array().into_iter().flatten() {
                if m["mediaMissing"] == true {
                    return Err("MISSING_MEDIA");
                }
                for file in m["nativeMedia"].as_array().into_iter().flatten() {
                    let id = file["id"].as_str().ok_or("MEDIA_ID")?;
                    valid(id)?;
                    ids.insert(id.to_owned());
                }
            }
        }
    }
    let target = destination.join("native-media");
    let count = data["rooms"].as_array().unwrap().len();
    let text = crate::encode(data, true)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(destination)
        .map_err(|_| "NEW_DIRECTORY_REQUIRED")?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&target)
        .map_err(|_| "MEDIA_DIR")?;
    for id in &ids {
        let (_, bytes) = read(&root(source), id)?;
        quorum_files::create_bytes(&target.join(id), &bytes)?;
        if read(&target, id)?.1 != bytes {
            return Err("COPY_FAILED");
        }
    }
    quorum_files::create(&destination.join("backup.json"), &text)?;
    Ok(json!({"rooms":count,"files":ids.len(),"ok":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imported_render_is_viewable_without_relaxing_the_composer_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let folder = root.join("attachments/room");
        fs::create_dir_all(&folder).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.resize(SEND_IMAGE_LIMIT + 1, 0);
        fs::write(folder.join("large.png"), &png).unwrap();
        let mut room = json!({"id":"room","messages":[{"attachments":[{"file":"large.png"}]}]});
        let dest = root.join("output");
        migrate(&mut room, &root.join("rooms.json"), &dest);
        let files = &room["messages"][0]["nativeMedia"];
        assert_eq!(
            read(&dest, files[0]["id"].as_str().unwrap()).unwrap().1,
            png
        );
        assert_eq!(save(&dest, &png), Err("MEDIA_SIZE"));
        assert_eq!(
            resolve(&dest, &json!({"attachments":files})),
            Err("MEDIA_SIZE")
        );
    }
    #[test]
    fn imports_all_capture_kinds_and_reuses_mirrored_files() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        let input = base.join("captures/20261214T100000-agent_Brw-abc123");
        let dest = base.join("output");
        fs::create_dir_all(&input).unwrap();
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        let mut items = vec![];
        for name in [
            "capture-01.png",
            "computer-01.png",
            "browser-01.png",
            "browser-02.png",
            "browser-03.png",
        ] {
            fs::write(input.join(name), png).unwrap();
            items.push(json!({"name":name,"mimeType":"image/png","url":format!("/api/captures/20261214T100000-agent_Brw-abc123/{name}")}));
        }
        let mut room = json!({"id":"room","messages":[{"attachments":items}],"tasks":[{"messages":[{"attachments":items}]}]});
        migrate(&mut room, &base.join("rooms.json"), &dest);
        let msg = &room["messages"][0];
        assert_eq!(msg["mediaMissing"], false);
        assert_eq!(msg["nativeMedia"].as_array().unwrap().len(), 5);
        assert_eq!(
            room["tasks"][0]["messages"][0]["nativeMedia"],
            msg["nativeMedia"]
        );
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 5);
        assert_eq!(
            read(&dest, msg["nativeMedia"][4]["id"].as_str().unwrap())
                .unwrap()
                .1,
            png
        );
        assert_eq!(
            resolve(&dest, &json!({"attachments":msg["nativeMedia"]})),
            Err("MEDIA_COUNT")
        );
    }

    #[test]
    fn capture_import_rejects_links_traversal_queries_and_spoofed_types() {
        for url in [
            "/api/captures/../capture-01.png",
            "/api/captures/a%2Fb/capture-01.png",
            "/api/captures/turn/x/browser-01.png",
            "/api/captures/turn/browser-02.png?foo",
            "/api/captures/turn/other-02.png",
            "http://localhost/api/captures/turn/capture-01.png",
        ] {
            assert!(capture_path(&json!({"mimeType":"image/png","url":url})).is_none());
        }
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        let input = base.join("captures/turn");
        fs::create_dir_all(&input).unwrap();
        fs::write(base.join("secret.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        std::os::unix::fs::symlink(base.join("secret.png"), input.join("capture-01.png")).unwrap();
        fs::write(input.join("capture-02.png"), b"GIF89a").unwrap();
        let mut room = json!({"id":"room","messages":[{"attachments":[
            {"url":"/api/captures/turn/capture-01.png","mimeType":"image/png"},
            {"url":"/api/captures/turn/capture-02.png","mimeType":"image/png"}
        ]}]});
        migrate(&mut room, &base.join("rooms.json"), &base.join("output"));
        assert_eq!(room["messages"][0]["mediaMissing"], true);
        assert_eq!(room["messages"][0]["nativeMedia"], json!([]));
    }
    #[test]
    fn only_scoped_files_can_be_collected() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("project");
        let dest = root.path().join("media");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("result.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        std::os::unix::fs::symlink(&dir, dir.join("link")).unwrap();
        let (items, failed) = collect(
            &dest,
            &dir,
            "QUORUM_MEDIA result.png\nQUORUM_MEDIA link/result.png\nQUORUM_MEDIA ../project/result.png",
        );
        assert!(failed);
        assert_eq!(items.len(), 1);
        assert!(read(&dest, "../result.png").is_err());
        assert!(save(&dest, b"<svg/>").is_err());
    }
}
