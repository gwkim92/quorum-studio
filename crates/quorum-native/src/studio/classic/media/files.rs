//! Session files can be non-media, so keep them out of /api/media. Every
//! download, restoration and backup verifies the saved digest and length.
use super::*;
use native::Source;
use std::io::Read;
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};
const LIMIT: u64 = 128 * 1024 * 1024;
const FOLDER: &str = "native-session-files";

fn valid(path: &str) -> bool {
    path.chars().count() <= 320
        && !path.contains(['\\', ':'])
        && crate::isolation::safe(path)
        && path.split('/').all(|p| {
            !matches!(
                p.split('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "credentials"
                    | "secret"
                    | "secrets"
                    | "id_rsa"
                    | "id_ed25519"
                    | "id_ecdsa"
                    | "token"
                    | "auth"
            )
        })
}

pub(super) fn mime(path: &str, b: &[u8]) -> Option<&'static str> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    let (mime, kind) = native::kind(&b[..b.len().min(256)], 256).ok()?;
    match (kind, ext.as_str()) {
        ("jpg", "jpeg") | ("mp4", "m4v") => Some(mime),
        ("mp4", "mov") => Some("video/quicktime"),
        ("mov", "mp4" | "m4v") => Some("video/mp4"),
        _ if ext == kind => Some(mime),
        _ => None,
    }
}

fn key<'a>(f: &'a Value, thread: &str) -> Result<&'a str> {
    if f["thread"] != thread || !valid_id(thread) || !f["path"].as_str().is_some_and(valid) {
        return Err("MEDIA_ID");
    }
    f["id"].as_str().filter(|id| valid_id(id)).ok_or("MEDIA_ID")
}

fn verify(f: &Value, input: &mut Source) -> Result<()> {
    if f["bytes"].as_u64() == Some(input.size) && f["sha256"] == input.digest()? {
        Ok(())
    } else {
        Err("MISSING_MEDIA")
    }
}

fn save(dir: &Path, id: &str, input: Source) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|_| "MEDIA_DIR")?;
    quorum_files::create_from_reader(&dir.join(id), input.size, input)
}

fn verified(dir: &Path, f: &Value, thread: &str) -> Result<Source> {
    let id = key(f, thread)?;
    let mut source = Source::open(dir, Path::new(id), LIMIT)?;
    verify(f, &mut source)?;
    Ok(source)
}

fn descriptors(t: &Value) -> impl Iterator<Item = &Value> {
    items(&t["posts"])
        .iter()
        .flat_map(|p| items(&p["files"]))
        .chain(items(&t["staged"]))
}

pub(crate) fn copy_mail(data: &Value, source: &Path, dest: &Path) -> Result<usize> {
    let mut saved = std::collections::HashSet::new();
    for t in items(&data["sessionThreads"]) {
        for f in descriptors(t) {
            if f["nativePost"].is_string() {
                continue;
            }
            let thread = t["id"].as_str().ok_or("MEDIA_ID")?;
            let id = key(f, thread)?;
            let bytes = verified(&source.with_file_name(FOLDER), f, thread)?;
            if saved.insert(id) {
                save(&dest.join(FOLDER), id, bytes)?;
                verified(&dest.join(FOLDER), f, thread)?;
            }
        }
    }
    Ok(saved.len())
}

fn restore(f: &mut Value, thread: &str, parent: &Path, target: &Path) -> Result<()> {
    let id = key(f, thread)?;
    let name = f["path"]
        .as_str()
        .and_then(|p| p.rsplit('/').next())
        .ok_or("MEDIA_ID")?;
    let mut bytes = Source::open(parent, &Path::new(FOLDER).join(id), LIMIT).or_else(|_| {
        Source::open(
            parent,
            &Path::new("session-files").join(thread).join(id).join(name),
            LIMIT,
        )
    })?;
    verify(f, &mut bytes)?;
    let kind = mime(name, &bytes.prefix);
    match save(target, id, bytes) {
        // A shared post and a staged reference may name the same immutable
        // file. Verify the existing copy rather than trusting the name.
        Err("NOT_EMPTY") => {
            verified(target, f, thread)?;
        }
        result => result?,
    }
    f["mime"] = json!(kind);
    Ok(())
}

pub(super) fn import(data: &mut Value, parent: &Path, file: &Path) {
    let target = file.with_file_name(FOLDER);
    for t in data
        .get_mut("sessionThreads")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(map) = t.as_object_mut() {
            map.shift_remove("nativeClaim");
        }
        if t["state"] == "running" {
            t["state"] = json!("blocked");
        }
        let Some(id) = t["id"].as_str().map(str::to_owned) else {
            continue;
        };
        let load = |f: &mut Value| {
            if f.is_object() && !f["nativePost"].is_string() {
                f["mediaMissing"] = json!(restore(f, &id, parent, &target).is_err());
            }
        };
        for p in t["posts"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter(|p| p.is_object())
        {
            for f in p
                .get_mut("files")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                load(f)
            }
        }
        for f in t
            .get_mut("staged")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            load(f)
        }
    }
}

pub(super) fn download(
    app: &Shared,
    id: &str,
    action: &str,
    query: &str,
    tree: &str,
) -> Result<(Option<&'static str>, Source, String)> {
    let s = app.lock().map_err(|_| "STATE")?;
    let r = room(&s.data, id)?;
    if !mail::enabled(r) {
        return Err("ROOM_NOT_FOUND");
    }
    if action == "mail" {
        if !valid(query) || !tree.is_empty() {
            return Err("MEDIA_ID");
        }
        let project = s.project();
        drop(s);
        let bytes = Source::open(&project, Path::new(query), LIMIT)?;
        let actual = mime(query, &bytes.prefix)
            .filter(|m| m.starts_with("image/"))
            .ok_or("MEDIA_FORMAT")?;
        return Ok((Some(actual), bytes, query.to_owned()));
    }
    let file = action
        .strip_prefix("mail/")
        .filter(|id| valid_id(id))
        .ok_or("MEDIA_ID")?;
    let (thread, f) = mail::visible(&s.data, id)
        .find_map(|t| {
            items(&t["posts"])
                .iter()
                .flat_map(|p| items(&p["files"]))
                .find(|f| f["id"] == file)
                .map(|f| (t["id"].clone(), f.clone()))
        })
        .ok_or("MEDIA_ID")?;
    let name = f["path"]
        .as_str()
        .and_then(|path| path.rsplit('/').next())
        .ok_or("MEDIA_ID")?
        .to_string();
    if let Some(post) = f["nativePost"].as_str() {
        let existing = items(&r["messages"])
            .iter()
            .find(|m| m["author"] == "mail" && m["mail"]["id"] == post)
            .and_then(|m| items(&m["nativeMedia"]).get(f["index"].as_u64()? as usize))
            .ok_or("MEDIA_ID")?;
        let media_id = existing["id"].as_str().ok_or("MEDIA_ID")?.to_owned();
        let root = s.media_root();
        drop(s);
        let bytes = Source::native(&root, &media_id)?;
        let (kind, _) = bytes.format(false)?;
        return Ok((Some(kind), bytes, name));
    }
    let root = s.file.with_file_name(FOLDER);
    drop(s);
    let bytes = verified(&root, &f, thread.as_str().ok_or("MEDIA_ID")?)?;
    Ok((mime(&name, &bytes.prefix), bytes, name))
}

fn paths(input: &Value) -> Result<Vec<&str>> {
    let source: Vec<_> = match input {
        Value::Null => vec![],
        Value::String(s) => s.lines().map(str::trim).filter(|s| !s.is_empty()).collect(),
        Value::Array(a) => a
            .iter()
            .map(|p| p.as_str().ok_or("INVALID_INPUT"))
            .collect::<Result<_>>()?,
        _ => return Err("INVALID_INPUT"),
    };
    if source.len() > 16 || source.iter().any(|path| !valid(path)) {
        return Err("INVALID_INPUT");
    }
    let mut unique = Vec::new();
    for path in source {
        if !unique.contains(&path) {
            unique.push(path)
        }
    }
    Ok(unique)
}

// Only remove files freshly created by an unsuccessful send. Existing mail
// and media may be referenced by both peers or an older backup.
pub(super) struct Pending {
    pub files: Vec<Value>,
    root: PathBuf,
    pub committed: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.committed {
            for f in &self.files {
                if let Some(id) = f["id"].as_str().filter(|id| valid_id(id)) {
                    let _ = fs::remove_file(self.root.join(id));
                }
            }
        }
    }
}

pub(super) fn snapshot(s: &Studio, r: &Value, thread: &str, body: &Value) -> Result<Pending> {
    if !valid_id(thread) || body["tree"].as_str().is_some_and(|s| !s.is_empty()) {
        return Err("INVALID_INPUT");
    }
    let paths = paths(&body["paths"])?;
    let uploads = items(&body["uploads"]);
    if !body["uploads"].is_null() && !body["uploads"].is_array() || paths.len() + uploads.len() > 6
    {
        return Err("MEDIA_COUNT");
    }
    let mut pending = Pending {
        files: vec![],
        root: s.file.with_file_name(FOLDER),
        committed: false,
    };
    let mut left = LIMIT;
    let mut add = |path: &str, mut source: Source, budget: &mut u64| -> Result<()> {
        if !valid(path) || source.size > *budget {
            return Err("MEDIA_SIZE");
        }
        *budget -= source.size;
        let id = Uuid::new_v4().to_string();
        let sha256 = source.digest()?;
        let meta = json!({"thread":thread,"id":id,"path":path,"bytes":source.size,
            "sha256":sha256,"mime":mime(path,&source.prefix)});
        save(&pending.root, &id, source)?;
        pending.files.push(meta);
        Ok(())
    };
    for path in paths {
        add(
            path,
            Source::open(&s.project, Path::new(path), left)?,
            &mut left,
        )?;
    }
    for input in uploads {
        let f = resolve_file(r, input)?;
        let bytes = Source::native(&s.media_root(), f["id"].as_str().ok_or("MEDIA_ID")?)?;
        let (kind, _) = bytes.format(true)?;
        let name = basename(f["name"].as_str().unwrap_or("image"));
        let stem = name.rsplit_once('.').map(|t| t.0).unwrap_or(&name).trim();
        let path = format!(
            "{}.{}",
            if valid(stem) { stem } else { "image" },
            extension(kind).ok_or("MEDIA_FORMAT")?
        );
        add(&path, bytes, &mut left)?;
    }
    Ok(pending)
}

// Revalidate copies and pass only native-validated media or bounded UTF-8
// excerpts to the provider. Other file types require manual inspection.
pub(super) fn inputs(s: &Studio, r: &Value, t: &Value, text: &mut String) -> Result<Vec<Value>> {
    let mut media = Vec::new();
    for f in items(&t["posts"])
        .iter()
        .rev()
        .take(5)
        .flat_map(|p| items(&p["files"]))
    {
        if let Some(post) = f["nativePost"].as_str() {
            let file = items(&r["messages"])
                .iter()
                .find(|m| m["author"] == "mail" && m["mail"]["id"] == post)
                .and_then(|m| items(&m["nativeMedia"]).get(f["index"].as_u64()? as usize))
                .ok_or("MEDIA_ID")?;
            media.push(file.clone());
            continue;
        }
        let mut data = verified(
            &s.file.with_file_name(FOLDER),
            f,
            t["id"].as_str().ok_or("MEDIA_ID")?,
        )?;
        if mime(f["path"].as_str().unwrap_or_default(), &data.prefix).is_some() {
            data.format(true)?;
            let mut meta = data.archive(&s.media_root())?;
            meta["name"] = f["path"].clone();
            media.push(meta);
        } else {
            if data.size > 8192 {
                return Err("MEDIA_FORMAT");
            }
            let mut bytes = vec![0; data.size as usize];
            data.read_exact(&mut bytes).map_err(|_| "MEDIA_IO")?;
            if bytes.contains(&0) {
                return Err("MEDIA_FORMAT");
            }
            let excerpt = std::str::from_utf8(&bytes).map_err(|_| "MEDIA_FORMAT")?;
            if mail::sensitive(excerpt) {
                return Err("INVALID_INPUT");
            }
            text.push_str(&format!("\n{}\n{}", f["path"], json!(excerpt)));
        }
    }
    Ok(media)
}
