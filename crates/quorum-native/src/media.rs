//! Binary media stays outside the JSON snapshot. Clients can only dereference
//! opaque native IDs. Provider output may name a file below the project root.
use crate::{Result, document};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Seek},
    os::unix::fs::{DirBuilderExt, FileExt, MetadataExt},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use uuid::Uuid;

pub const LIMIT: usize = 64 * 1024 * 1024;
pub(crate) const ARCHIVE_LIMIT: u64 = 128 * 1024 * 1024;

const SEND_IMAGE_LIMIT: usize = 6 * 1024 * 1024;
// Legacy project renders can exceed the composer's input limit. They can
// be viewed and backed up, but must still pass send limits on a new turn.
const ARCHIVE_IMAGE_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn kind(data: &[u8], image_limit: usize) -> Result<(&'static str, &'static str)> {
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
            b"isom" | b"iso2" | b"iso3" | b"iso4" | b"iso5" | b"iso6" | b"iso7" | b"iso8"
            | b"iso9" | b"mp41" | b"mp42" | b"avc1" | b"M4V " | b"dash" | b"MSNV" => {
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
// The download and migration paths keep the same descriptor from the
// no-follow component walk through MIME validation and the last byte.
pub(crate) struct Source {
    pub file: fs::File,
    pub size: u64,
    pub prefix: Vec<u8>,
    stamp: (i64, i64, i64, i64),
}

fn stamp(meta: &fs::Metadata) -> (i64, i64, i64, i64) {
    (
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    )
}

impl Source {
    pub fn open(root: &Path, path: &Path, limit: u64) -> Result<Self> {
        let file = quorum_files::open_media(root, path, limit)?;
        let meta = file.metadata().map_err(|_| "MEDIA_IO")?;
        let size = meta.len();
        if size == 0 || size > limit {
            return Err("MEDIA_SIZE");
        }
        let mut prefix = vec![0; size.min(256) as usize];
        file.read_exact_at(&mut prefix, 0).map_err(|_| "MEDIA_IO")?;
        Ok(Self {
            file,
            size,
            prefix,
            stamp: stamp(&meta),
        })
    }
    pub fn native(root: &Path, id: &str) -> Result<Self> {
        valid(id)?;
        Self::open(root, Path::new(id), ARCHIVE_LIMIT)
    }
    pub fn format(&self, send: bool) -> Result<(&'static str, &'static str)> {
        let format = kind(&self.prefix, ARCHIVE_IMAGE_LIMIT)?;
        check_size(format.0, self.size, send)?;
        Ok(format)
    }
    pub fn archive(self, root: &Path) -> Result<Value> {
        let (mime, ext) = self.format(false)?;
        let size = self.size;
        let id = Uuid::new_v4().to_string();
        create_dir(root)?;
        quorum_files::create_from_reader(&root.join(&id), size, self)?;
        Ok(json!({"id":id,"mime":mime,"bytes":size,"name":format!("attachment.{ext}")}))
    }
    pub fn digest(&mut self) -> Result<String> {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        let size = self.size;
        let copied =
            io::copy(&mut self.by_ref().take(size + 1), &mut hasher).map_err(|_| "MEDIA_IO")?;
        if copied != size {
            return Err("MISSING_MEDIA");
        }
        self.file.rewind().map_err(|_| "MEDIA_IO")?;
        Ok(format!("{:x}", hasher.finalize()))
    }
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        if n == 0 {
            let meta = self.file.metadata()?;
            if meta.len() != self.size || meta.nlink() != 1 || stamp(&meta) != self.stamp {
                return Err(io::Error::other("CHANGED"));
            }
        }
        Ok(n)
    }
}

fn check_size(mime: &str, size: u64, send: bool) -> Result<()> {
    let limit = if mime.starts_with("image/") {
        if send {
            SEND_IMAGE_LIMIT as u64
        } else {
            ARCHIVE_IMAGE_LIMIT as u64
        }
    } else if send {
        LIMIT as u64
    } else {
        ARCHIVE_LIMIT
    };
    if size > limit {
        Err("MEDIA_SIZE")
    } else {
        Ok(())
    }
}

pub(crate) fn create_dir(root: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)
        .map_err(|_| "MEDIA_DIR")
}

pub fn read(root: &Path, id: &str) -> Result<(&'static str, Vec<u8>)> {
    let mut source = Source::native(root, id)?;
    let (mime, _) = source.format(false)?;
    let mut bytes = vec![0; source.size as usize];
    source.read_exact(&mut bytes).map_err(|_| "MEDIA_IO")?;
    if source.read(&mut [0]).map_err(|_| "MEDIA_IO")? != 0 {
        return Err("MEDIA_IO");
    }
    Ok((mime, bytes))
}

pub fn save(root: &Path, data: &[u8]) -> Result<Value> {
    let (mime, ext) = kind(data, SEND_IMAGE_LIMIT)?;
    let id = Uuid::new_v4().to_string();
    create_dir(root)?;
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
    resolve_items(root, items, false)
}

// Only classic room lookup can provide a trusted document descriptor. The raw
// native endpoint accepts user-supplied IDs, and stays limited to media.
pub(crate) fn resolve_room(root: &Path, items: &[Value]) -> Result<Vec<Value>> {
    resolve_items(root, items, true)
}

fn resolve_items(root: &Path, items: &[Value], room_scoped: bool) -> Result<Vec<Value>> {
    if items.len() > 4 {
        return Err("MEDIA_COUNT");
    }
    let mut total = 0;
    let mut out = Vec::new();
    for item in items {
        let id = item["id"].as_str().ok_or("MEDIA_ID")?;
        let mut source = Source::native(root, id)?;
        total += source.size as usize;
        if total > LIMIT {
            return Err("MEDIA_SIZE");
        }
        if room_scoped && document::format(item).is_some() {
            document::verify(&mut source, item)?;
            out.push(item.clone());
            continue;
        }
        let (mime, _) = source.format(true)?;
        if room_scoped && item["mime"] != mime {
            return Err("MEDIA_FORMAT");
        }
        let name: String = item["name"]
            .as_str()
            .unwrap_or("attachment")
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '/' | '\\'))
            .take(120)
            .collect();
        out.push(json!({"id":id,"mime":mime,"bytes":source.size,"name":name}));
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
        let mut budget = LIMIT as u64;
        for (index, item) in items.iter().enumerate() {
            let mut source = Source::native(root, item["id"].as_str().ok_or("MEDIA_ID")?)?;
            let (mime, ext) = if let Some((ext, mime)) = document::format(item) {
                document::verify(&mut source, item)?;
                (mime, ext)
            } else {
                source.format(true)?
            };
            budget = budget.checked_sub(source.size).ok_or("MEDIA_SIZE")?;
            let path = dir.path().join(format!("input-{}.{ext}", index + 1));
            quorum_files::create_from_reader(&path, source.size, source)?;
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
        let result = Source::open(project, path, ARCHIVE_LIMIT).and_then(|src| src.archive(root));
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
pub(crate) fn capture_path(file: &Value) -> Option<PathBuf> {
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
    meta: &Value,
    copied: &mut std::collections::HashMap<PathBuf, Value>,
) -> Result<Value> {
    if let Some(saved) = copied.get(&path) {
        return Ok(saved.clone());
    }
    let capture = path.starts_with("captures");
    let limit = if capture {
        ARCHIVE_IMAGE_LIMIT as u64
    } else {
        ARCHIVE_LIMIT
    };
    let mut source = Source::open(base, &path, limit)?;
    let mime = meta["mime"]
        .as_str()
        .or_else(|| meta["mimeType"].as_str())
        .unwrap_or_default();
    if !capture && document::extension(mime).is_some() {
        if source.size > document::LIMIT as u64 {
            return Err("MEDIA_SIZE");
        }
        if path.starts_with("native-media") {
            document::verify(&mut source, meta)?;
        } else {
            // Node keeps the authenticated name and digest in a sibling record.
            // Do not seal a modified file under a fresh native digest.
            let filename = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("MEDIA_ID")?;
            let info = path.with_file_name(format!("{filename}.info"));
            let record = Source::open(base, &info, 2048)?;
            let record: Value =
                serde_json::from_reader(record.take(2049)).map_err(|_| "MEDIA_FORMAT")?;
            if record["name"] != meta["name"] || record["sha256"] != source.digest()? {
                return Err("MISSING_MEDIA");
            }
        }
        let mut bytes = Vec::with_capacity(source.size as usize);
        let len = source.size;
        source
            .take(len + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "MEDIA_IO")?;
        if bytes.len() as u64 != len {
            return Err("MISSING_MEDIA");
        }
        let name = meta["name"].as_str().ok_or("MEDIA_ID")?;
        let item = document::save(destination, name, mime, &bytes)?;
        copied.insert(path, item.clone());
        return Ok(item);
    }
    if capture && source.format(false)?.0 != "image/png" {
        return Err("MEDIA_FORMAT");
    }
    let item = source.archive(destination)?;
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
            // A previous migration can have succeeded for only a subset.
            // Reconcile immutable aliases, never indexes or display names.
            let archived = msg["nativeMedia"].as_array();
            let original = msg["attachments"].as_array();
            let retry = msg["mediaMissing"] == true && original.is_some_and(|a| !a.is_empty());
            let mut items = archived
                .or(original)
                .into_iter()
                .flatten()
                .take(ARCHIVED_ITEMS + 1)
                .collect::<Vec<_>>();
            if retry && archived.is_some() {
                for alias in original.into_iter().flatten().take(ARCHIVED_ITEMS + 1) {
                    if items.len() > ARCHIVED_ITEMS {
                        break;
                    }
                    if !items.iter().any(|item| {
                        (alias["file"].is_string() && item["file"] == alias["file"])
                            || (capture_path(alias).is_some() && item["capture"] == alias["url"])
                    }) {
                        items.push(alias);
                    }
                }
            }
            if items.is_empty() {
                continue;
            }
            let mut native = Vec::new();
            let mut missing =
                items.len() > ARCHIVED_ITEMS || (!retry && msg["mediaMissing"] == true);
            for file in items.into_iter().take(ARCHIVED_ITEMS) {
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
                let native_path = path.starts_with("native-media");
                let copied_file =
                    copy_media(path, base, destination, file, &mut copied).or_else(|error| {
                        if !native_path {
                            return Err(error);
                        }
                        let fallback = if let Some(name) = file["file"]
                            .as_str()
                            .filter(|s| component(s) && component(&room_id))
                        {
                            Path::new("attachments").join(&room_id).join(name)
                        } else {
                            capture_path(&json!({"mimeType":file["mime"],"url":file["capture"]}))
                                .ok_or(error)?
                        };
                        copy_media(fallback, base, destination, file, &mut copied)
                    });
                match copied_file {
                    Ok(mut item) => {
                        // Aliases only identify an existing copy in this room.
                        // Never use them as input paths when serving a request.
                        if let Some(url) = file["capture"]
                            .as_str()
                            .or_else(|| capture_path(file).and_then(|_| file["url"].as_str()))
                        {
                            item["capture"] = json!(url);
                        }
                        for key in ["file", "link"] {
                            if let Some(alias) = file[key].as_str().filter(|s| s.len() <= 2048) {
                                item[key] = json!(alias);
                            }
                        }
                        if let Some(name) = file["name"]
                            .as_str()
                            .filter(|s| component(s) && document::format(&item).is_none())
                        {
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
    use std::collections::HashMap;
    let mut data = crate::load(source)?;
    if !data["nativeProject"].is_string() {
        return Err("NATIVE_ONLY");
    }
    let mut ids = HashMap::new();
    for room in data["rooms"].as_array().ok_or("INVALID_STORE")? {
        for row in std::iter::once(room).chain(room["tasks"].as_array().into_iter().flatten()) {
            for m in row["messages"].as_array().into_iter().flatten() {
                if m["mediaMissing"] == true {
                    return Err("MISSING_MEDIA");
                }
                for file in m["nativeMedia"].as_array().into_iter().flatten() {
                    let id = file["id"].as_str().ok_or("MEDIA_ID")?;
                    valid(id)?;
                    ids.insert(id.to_owned(), file);
                }
            }
        }
    }
    let target = destination.join("native-media");
    let count = data["rooms"].as_array().unwrap().len();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(destination)
        .map_err(|_| "NEW_DIRECTORY_REQUIRED")?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&target)
        .map_err(|_| "MEDIA_DIR")?;
    for (id, file) in &ids {
        let mut input = Source::native(&root(source), id)?;
        if document::format(file).is_some() {
            document::verify(&mut input, file)?;
        } else {
            input.format(false)?;
        }
        let digest = input.digest()?;
        quorum_files::create_from_reader(&target.join(id), input.size, input)?;
        if Source::native(&target, id)?.digest()? != digest {
            return Err("COPY_FAILED");
        }
    }
    let files = ids.len() + crate::studio::classic::media::copy_mail(&data, source, destination)?;
    let fields = data.as_object_mut().ok_or("INVALID_STORE")?;
    fields.shift_remove("nativeCopies");
    for room in data["rooms"].as_array_mut().ok_or("INVALID_STORE")? {
        crate::storage::share_room(room)?;
    }
    let text = crate::encode(&data, true)?;
    quorum_files::create(&destination.join("backup.json"), &text)?;
    Ok(json!({"rooms":count,"files":files,"ok":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_video_limit_is_independent_of_new_turn_budget() {
        // Check the boundary without allocating or writing a large fixture.
        assert_eq!(ARCHIVE_LIMIT, 128 * 1024 * 1024);
        assert_eq!(LIMIT, 64 * 1024 * 1024);
        for mime in ["video/mp4", "video/quicktime", "video/webm"] {
            assert_eq!(check_size(mime, ARCHIVE_LIMIT, false), Ok(()));
            assert_eq!(
                check_size(mime, ARCHIVE_LIMIT + 1, false),
                Err("MEDIA_SIZE")
            );
            assert_eq!(check_size(mime, LIMIT as u64, true), Ok(()));
            assert_eq!(check_size(mime, LIMIT as u64 + 1, true), Err("MEDIA_SIZE"));
        }
        assert_eq!(
            check_size("image/png", ARCHIVE_IMAGE_LIMIT as u64 + 1, false),
            Err("MEDIA_SIZE")
        );
        for brand in [b"dash", b"iso9", b"MSNV"] {
            let mut clip = b"\0\0\0\x10ftypisom\0\0\0\0".to_vec();
            clip[8..12].copy_from_slice(brand);
            assert_eq!(kind(&clip, SEND_IMAGE_LIMIT).unwrap().0, "video/mp4");
        }
    }

    #[test]
    fn archived_video_is_copied_once_and_an_incomplete_source_is_never_published() {
        let tmp = tempfile::tempdir().unwrap();
        let input = tmp.path().join("attachments/room");
        let output = tmp.path().join("native-media");
        fs::create_dir_all(&input).unwrap();
        let clip = b"\0\0\0\x10ftypisom\0\0\0\0";
        fs::write(input.join("out.mp4"), clip).unwrap();
        let row = json!({"attachments":[{"file":"out.mp4","name":"video.mp4"}],"nativeMedia":[],"mediaMissing":true});
        let mut room = json!({"id":"room","messages":[row],"tasks":[{"messages":[row]}]});
        migrate(&mut room, &tmp.path().join("rooms.json"), &output);
        let msg = &room["messages"][0];
        assert_eq!(msg["mediaMissing"], false);
        let id = msg["nativeMedia"][0]["id"].as_str().unwrap();
        assert_eq!(read(&output, id).unwrap().1, clip);
        assert_eq!(
            msg["nativeMedia"],
            room["tasks"][0]["messages"][0]["nativeMedia"]
        );
        let src = Source::open(&input, Path::new("out.mp4"), ARCHIVE_LIMIT).unwrap();
        fs::write(input.join("out.mp4"), b"changed").unwrap();
        assert!(src.archive(&output).is_err());
        assert_eq!(fs::read_dir(output).unwrap().count(), 1);
    }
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
    fn reimport_can_repair_a_partial_record_without_duplicate_copies() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let source = root.join("attachments/room");
        fs::create_dir_all(&source).unwrap();
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        for file in ["one.png", "two.png"] {
            fs::write(source.join(file), png).unwrap();
        }
        let mut room = json!({"id":"room","messages":[{"mediaMissing":true,
            "nativeMedia":[{"id":Uuid::new_v4().to_string(),"mime":"image/png","file":"one.png"}],
            "attachments":[{"file":"one.png"},{"file":"two.png"}]}]});
        migrate(&mut room, &root.join("rooms.json"), &root.join("output"));
        let msg = &room["messages"][0];
        assert_eq!(msg["mediaMissing"], false);
        assert_eq!(msg["nativeMedia"].as_array().unwrap().len(), 2);
        assert_eq!(fs::read_dir(root.join("output")).unwrap().count(), 2);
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
