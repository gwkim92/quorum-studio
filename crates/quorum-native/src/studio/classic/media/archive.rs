//! Names match public/markdown-text.js projectMediaFile. Only save links
//! actually present in completed local agent messages. A request cannot
//! supply a filesystem path, even when upgrading an older archive.
use super::*;
use crate::studio::decode_id;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

fn video(path: &str) -> Option<bool> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => Some(false),
        "mov" | "mp4" | "m4v" | "webm" => Some(true),
        _ => None,
    }
}

pub(super) fn video_path(file: &Value) -> Option<String> {
    if !file["mime"].as_str()?.starts_with("video/") {
        return None;
    }
    Some(format!("quorum-output/{}", filename(file)?))
}

fn hash(room: &str, run: &str, path: &str) -> String {
    let tag = if video(path) == Some(true) {
        "video-v1"
    } else {
        "image-v1"
    };
    let digest = format!(
        "{:x}",
        Sha256::digest(json!([tag, room, run, path]).to_string().as_bytes())
    );
    format!(
        "{}.{}",
        &digest[..36],
        path.rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    )
}

fn paths(msg: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if msg["pending"] == true
        || msg["private"] == true
        || msg["internal"] == true
        || msg["hidden"] == true
        || !matches!(
            msg["author"].as_str(),
            Some("codex" | "claude" | "anti" | "agy")
        )
    {
        return out;
    }
    let mut fenced = false;
    let mut count = [0_u8; 2];
    for line in msg["text"].as_str().unwrap_or_default().lines() {
        let line = line.trim_start();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut quoted = false;
        let mut start = None;
        for (i, c) in line.char_indices() {
            match c {
                '`' => {
                    quoted = !quoted;
                    start = None;
                    continue;
                }
                '[' if !quoted => {
                    start = Some(i);
                    continue;
                }
                ']' if !quoted && start.take().is_some() && line[i..].starts_with("](") => (),
                _ => continue,
            }
            let rest = &line[i + 2..];
            let mut limit = rest.len().min(2050);
            while !rest.is_char_boundary(limit) {
                limit -= 1;
            }
            let tail = rest[..limit].trim_start();
            if tail.is_empty() {
                continue;
            }
            let end = if let Some(tail) = tail.strip_prefix('<') {
                tail.split_once('>')
                    .filter(|(_, rest)| rest.trim_start().starts_with([')', '"']))
                    .map(|(raw, _)| raw)
            } else {
                let mut level = 0;
                tail.char_indices().find_map(|(j, c)| match c {
                    '(' => {
                        level += 1;
                        None
                    }
                    ')' if level == 0 => Some(&tail[..j]),
                    ')' => {
                        level -= 1;
                        None
                    }
                    ' ' => Some(&tail[..j]),
                    _ => None,
                })
            };
            let Some(path) = end
                .filter(|p| p.len() <= 2048)
                .and_then(|raw| decode_id(raw).ok())
            else {
                continue;
            };
            let path = path.strip_prefix("./").unwrap_or(&path);
            let Some(is_video) = video(path) else {
                continue;
            };
            let count = &mut count[usize::from(is_video)];
            if *count < 32
                && path.chars().count() <= 512
                && !path.contains(['\\', ':', '?', '#'])
                && crate::isolation::safe(path)
                && !out.iter().any(|s| s == path)
            {
                out.push(path.to_string());
                *count += 1;
            }
        }
    }
    out
}

fn save(root: &Path, path: &str, source: native::Source) -> Result<Value> {
    let actual = files::mime(path, &source.prefix).ok_or("MEDIA_FORMAT")?;
    if !actual.starts_with("image/") && !actual.starts_with("video/") {
        return Err("MEDIA_FORMAT");
    }
    let mut info = source.archive(root)?;
    info["name"] = json!(path.rsplit('/').next());
    info["link"] = json!(path);
    Ok(info)
}

fn append(msg: &mut Value, file: Value) {
    if !msg["nativeMedia"].is_array() {
        msg["nativeMedia"] = json!([]);
    }
    msg["nativeMedia"].as_array_mut().unwrap().push(file);
}

pub(crate) fn archive(root: &Path, project: &Path, _id: &str, run: &str, msg: &mut Value) {
    if run.is_empty() {
        return;
    }
    msg["runId"] = json!(run);
    let mut budget = [32 * 1024 * 1024, 256 * 1024 * 1024];
    for path in paths(msg) {
        let left = &mut budget[usize::from(video(&path) == Some(true))];
        let result = native::Source::open(
            project,
            Path::new(&path),
            (*left).min(native::ARCHIVE_LIMIT),
        )
        .and_then(|bytes| {
            *left -= bytes.size;
            save(root, &path, bytes)
        });
        match result {
            Ok(file) => append(msg, file),
            Err(_) => msg["mediaMissing"] = json!(true),
        }
    }
}

pub(super) fn import(r: &mut Value, parent: &Path, root: &Path) {
    let Some(id) = r["id"]
        .as_str()
        .filter(|id| !id.is_empty() && !id.starts_with('.') && !id.contains(['/', '\\']))
        .map(str::to_owned)
    else {
        return;
    };
    let mut copies = HashMap::<String, Value>::new();
    let mut load = |row: &mut Value| {
        for m in row["messages"].as_array_mut().into_iter().flatten() {
            let Some(run) = m["runId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
            else {
                continue;
            };
            for path in paths(m) {
                if items(&m["nativeMedia"]).iter().any(|f| f["link"] == path) {
                    continue;
                }
                let name = hash(&id, &run, &path);
                if let Some(f) = m
                    .get_mut("nativeMedia")
                    .and_then(Value::as_array_mut)
                    .and_then(|list| list.iter_mut().find(|f| f["file"] == name))
                {
                    f["link"] = json!(path);
                    continue;
                }
                if let Some(file) = copies.get(&name) {
                    append(m, file.clone());
                    continue;
                }
                let relative = Path::new("attachments").join(&id).join(&name);
                // Use only a hash-named sibling copy. The original workspace,
                // old worktrees and URLs are untrusted in an imported record.
                let file = native::Source::open(parent, &relative, native::ARCHIVE_LIMIT)
                    .and_then(|bytes| save(root, &path, bytes));
                match file {
                    Ok(f) => {
                        copies.insert(name, f.clone());
                        append(m, f);
                    }
                    Err(_) => m["mediaMissing"] = json!(true),
                }
            }
        }
    };
    load(r);
    for task in r["tasks"].as_array_mut().into_iter().flatten() {
        load(task)
    }
}

// Older native migrations retained the original attachment descriptors
// alongside a compact list of only the copies that could be recovered.
// Matching by position is safe only when the lists were never shortened.
pub(super) fn initialize(r: &mut Value) {
    let Some(id) = r["id"].as_str().map(str::to_owned) else {
        return;
    };
    let hydrate = |row: &mut Value| {
        for msg in row["messages"].as_array_mut().into_iter().flatten() {
            if items(&msg["nativeMedia"]).is_empty() || items(&msg["attachments"]).is_empty() {
                continue;
            }
            let aliases = items(&msg["attachments"]).to_vec();
            let full =
                msg["mediaMissing"] != true && aliases.len() == items(&msg["nativeMedia"]).len();
            let paths = paths(msg);
            let run = msg["runId"].as_str().unwrap_or_default().to_owned();
            for (i, f) in msg["nativeMedia"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                if !f.is_object() {
                    continue;
                }
                let alias = if full {
                    &aliases[i]
                } else {
                    let mut matching = aliases
                        .iter()
                        .filter(|a| a["name"].is_string() && a["name"] == f["name"]);
                    let Some(one) = matching.next() else { continue };
                    if matching.next().is_some() {
                        continue;
                    }
                    one
                };
                if let Some(file) = alias["file"]
                    .as_str()
                    .filter(|s| !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\']))
                {
                    f["file"] = json!(file);
                    if !run.is_empty() {
                        if let Some(path) = paths.iter().find(|path| hash(&id, &run, path) == file)
                        {
                            f["link"] = json!(path);
                        }
                    }
                } else if f["mime"] == "image/png" && native::capture_path(alias).is_some() {
                    f["capture"] = alias["url"].clone();
                }
            }
        }
    };
    hydrate(r);
    for t in r["tasks"].as_array_mut().into_iter().flatten() {
        hydrate(t);
    }
}

pub(super) fn lookup<'a>(r: &'a Value, run: &str, name: &str) -> Option<&'a Value> {
    if run.is_empty() || name.split_once('.')?.0.len() != 36 {
        return None;
    }
    let id = r["id"].as_str()?;
    messages(r)
        .filter(|m| {
            m["runId"] == run
                || m["id"] == run
                || m["nativeBatch"] == run
                || (r["nativeRun"]["id"] == run
                    && m["nativeBatch"].is_string()
                    && m["nativeBatch"] == r["nativeRun"]["batch"])
        })
        .flat_map(|m| items(&m["nativeMedia"]))
        .find(|f| {
            f["link"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| video_path(f))
                .is_some_and(|path| hash(id, run, &path) == name)
        })
}

pub(super) fn suggestions(r: &Value) -> Vec<String> {
    items(&r["messages"])
        .iter()
        .rev()
        .find(|m| {
            matches!(
                m["author"].as_str(),
                Some("codex" | "claude" | "anti" | "agy")
            ) && m["pending"] != true
        })
        .map(paths)
        .unwrap_or_default()
        .into_iter()
        .take(40)
        .collect()
}
