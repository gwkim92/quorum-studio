//! The code panel also includes untracked, non-ignored files. The native
//! index-only viewer deliberately keeps its narrower contract.
use super::{super::project_read, Call, Result, Value, json};
use crate::{source, tools::git_bytes, undo};
use nix::{
    dir::Dir,
    fcntl::{AtFlags, OFlag, openat},
    sys::stat::{Mode, SFlag, fstatat},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const UNAVAILABLE: &str = "SOURCE_UNAVAILABLE";
const MAX_FILE: u64 = 2 * 1024 * 1024;
const SEARCH_MAX: u64 = MAX_FILE;
const MAX_PATHS: usize = 20_000;
const MAX_LIST: u64 = 8 * 1024 * 1024;

pub(super) fn allowed(name: &str) -> bool {
    source::allowed(name)
        && !name.split('/').any(|part| {
            let lower = part.to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "dist"
                    | "target"
                    | "build"
                    | "coverage"
                    | "__pycache__"
                    | "secrets"
                    | "service-account.json"
                    | "serviceaccount.json"
                    | "private_key"
            ) || lower.ends_with(".secret")
                || lower.ends_with(".kdbx")
                || lower.ends_with(".sqlite")
                || lower.ends_with(".db")
        })
}

fn flags() -> OFlag {
    OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_RDONLY | OFlag::O_DIRECTORY
}

fn root_dir(root: &Path) -> Result<Dir> {
    if root.canonicalize().as_deref().ok() != Some(root) {
        return Err(UNAVAILABLE);
    }
    Dir::open(root, flags(), Mode::empty()).map_err(|_| UNAVAILABLE)
}

pub(super) fn size(root: &Path, name: &str) -> Option<u64> {
    if allowed(name) {
        regular_size(root, name)
    } else {
        None
    }
}

/// The caller decides whether the name may be read.
pub(super) fn regular_size(root: &Path, name: &str) -> Option<u64> {
    let mut dir = root_dir(root).ok()?;
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            let st = fstatat(&dir, part, AtFlags::AT_SYMLINK_NOFOLLOW).ok()?;
            return (SFlag::from_bits_truncate(st.st_mode) == SFlag::S_IFREG && st.st_nlink == 1)
                .then_some(st.st_size as u64);
        }
        dir = Dir::from_fd(openat(&dir, part, flags(), Mode::empty()).ok()?).ok()?;
    }
    None
}

fn plain_safe(dir: &Dir) -> bool {
    [".git", ".gitignore"].iter().all(|marker| {
        matches!(
            fstatat(dir, *marker, AtFlags::AT_SYMLINK_NOFOLLOW),
            Err(nix::errno::Errno::ENOENT)
        )
    })
}

// Recheck all ancestors for a scoped request. A direct path must never
// bypass the same ignore boundaries enforced by recursive discovery.
fn plain_dir(root: &Path, path: &str) -> Result<Dir> {
    if !path.is_empty() && (!allowed(path) || path.split('/').count() > 32) {
        return Err(UNAVAILABLE);
    }
    let mut dir = root_dir(root)?;
    if !plain_safe(&dir) {
        return Err(UNAVAILABLE);
    }
    for child in path.split('/').filter(|s| !s.is_empty()) {
        let fd = openat(&dir, child, flags(), Mode::empty()).map_err(|_| UNAVAILABLE)?;
        dir = Dir::from_fd(fd).map_err(|_| UNAVAILABLE)?;
        if !plain_safe(&dir) {
            return Err(UNAVAILABLE);
        }
    }
    Ok(dir)
}
fn plain_folder(mut dir: Dir, prefix: &str, names: &mut Vec<String>, budget: &mut usize) {
    if !plain_safe(&dir) {
        return;
    }
    let children: Vec<_> = dir
        .iter()
        .take(*budget)
        .flatten()
        .filter_map(|e| e.file_name().to_str().ok().map(str::to_owned))
        .collect();
    *budget -= children.len();
    for child in children {
        let name = format!("{prefix}{child}");
        if !allowed(&name) {
            continue;
        }
        let Ok(st) = fstatat(&dir, child.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW) else {
            continue;
        };
        let ty = SFlag::from_bits_truncate(st.st_mode);
        if ty == SFlag::S_IFREG && st.st_nlink == 1 {
            names.push(name);
        } else if ty == SFlag::S_IFDIR && *budget > 0 && prefix.matches('/').count() < 16 {
            if let Ok(next) =
                openat(&dir, child.as_str(), flags(), Mode::empty()).and_then(Dir::from_fd)
            {
                plain_folder(next, &format!("{name}/"), names, budget);
            }
        }
    }
}

fn indexed(bytes: &[u8], tracked: bool) -> Vec<String> {
    bytes
        .split_inclusive(|b| *b == 0)
        .filter_map(|r| {
            let record = r.strip_suffix(&[0])?;
            // Keep the two streams separate. An untracked file named like a
            // stage record must not authorize a different, ignored path.
            let path = if tracked {
                source::regular(record)?
            } else {
                std::str::from_utf8(record).ok()?
            };
            allowed(path).then(|| path.to_owned())
        })
        .take(MAX_PATHS)
        .collect()
}

fn plain_root(root: &Path) -> bool {
    root.ancestors().all(|p| {
        [".git", ".gitignore"].iter().all(|name| {
            matches!(p.join(name).symlink_metadata(), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        })
    })
}

pub(super) async fn names(root: &Path) -> Result<Vec<String>> {
    Ok(listing(root, "").await?.0)
}

// Limit ls-files at the source. A directory or exact path beyond the first
// page of a monorepo should remain accessible without enumerating its peers.
async fn listing(root: &Path, scope: &str) -> Result<(Vec<String>, bool)> {
    if !scope.is_empty() && !allowed(scope) {
        return Err(UNAVAILABLE);
    }
    // A linked checkout can be readable while its backlink is inside a
    // protected folder. Never hold the HTTP executor waiting for that dialog.
    let checkout = root.to_owned();
    project_read(move || match checkout.join(".git").symlink_metadata() {
        Ok(_) => super::git::check_registration(&checkout),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("PROJECT_ACCESS"),
    })
    .await?;
    let path = if scope.is_empty() { "." } else { scope };
    let tracked = ["ls-files", "--stage", "-z", "--", path];
    let others = [
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
        "--",
        path,
    ];
    match git_bytes(root, &[super::git::OPTIONS, &tracked].concat(), MAX_LIST).await {
        Ok((data, cut)) => {
            let mut paths = indexed(&data, true);
            let mut truncated = cut || paths.len() == MAX_PATHS;
            if paths.len() < MAX_PATHS {
                let (raw, cut) =
                    git_bytes(root, &[super::git::OPTIONS, &others].concat(), MAX_LIST).await?;
                let other = indexed(&raw, false);
                truncated |= cut || paths.len() + other.len() >= MAX_PATHS;
                paths.extend(other.into_iter().take(MAX_PATHS - paths.len()));
            }
            Ok((paths, truncated))
        }
        Err(e @ ("GIT" | "CLI_MISSING")) => {
            let root = root.to_owned();
            project_read(move || {
                if !plain_root(&root) {
                    return Err(e);
                }
                let mut names = Vec::new();
                let mut budget = MAX_PATHS;
                plain_folder(root_dir(&root)?, "", &mut names, &mut budget);
                names.sort_unstable();
                Ok((names, budget == 0))
            })
            .await
        }
        Err(e) => Err(e),
    }
}

fn plain_tree(root: &Path, dir: &str) -> Result<Value> {
    let mut folder = plain_dir(root, dir)?;
    let mut rows = BTreeMap::new();
    let mut truncated = false;
    for (i, entry) in folder.iter().enumerate() {
        if i == MAX_PATHS {
            truncated = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        let path = if dir.is_empty() {
            name.to_owned()
        } else {
            format!("{dir}/{name}")
        };
        if !allowed(&path) {
            continue;
        }
        let (file, bytes) = if let Some(bytes) = size(root, &path) {
            (true, bytes)
        } else if plain_dir(root, &path).is_ok() {
            (false, 0)
        } else {
            continue;
        };
        rows.insert(
            (file, name.to_owned()),
            json!({"name":name,"path":path,"size":bytes,"kind":if file{"file"}else{"dir"}}),
        );
    }
    Ok(
        json!({"dir":dir,"entries":rows.values().take(200).collect::<Vec<_>>(),"truncated":truncated||rows.len()>200}),
    )
}

fn tree(root: &Path, paths: &[String], dir: &str) -> Result<Value> {
    if !dir.is_empty() && !allowed(dir) {
        return Err(UNAVAILABLE);
    }
    let prefix = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    let mut rows = BTreeMap::new();
    for path in paths {
        let Some(rest) = path.strip_prefix(&prefix) else {
            continue;
        };
        let name = rest.split('/').next().ok_or(UNAVAILABLE)?;
        let is_file = name == rest;
        if rows.contains_key(&(is_file, name)) {
            continue;
        }
        let Some(bytes) = size(root, path) else {
            continue;
        };
        rows.insert(
            (is_file, name),
            json!({"name":name, "path":format!("{prefix}{name}"),
            "size":if is_file {bytes} else {0}, "kind":if is_file {"file"} else {"dir"}}),
        );
    }
    let truncated = rows.len() > 200;
    Ok(
        json!({"dir":dir,"entries":rows.into_values().take(200).collect::<Vec<_>>(),"truncated":truncated}),
    )
}

// macOS directory entries can contain decomposed Hangul. Fold only search
// keys, never the underlying file name used for display or checked reads.
fn folded(input: &str) -> String {
    let lower = input.to_lowercase();
    if lower.is_ascii()
        || !lower
            .chars()
            .any(|c| matches!(c, '\u{1161}'..='\u{1175}' | '\u{11a8}'..='\u{11c2}'))
    {
        return lower;
    }
    let mut key = String::with_capacity(lower.len());
    for c in lower.chars() {
        let prev = key.chars().next_back().unwrap_or_default() as u32;
        let composed = match (prev, c as u32) {
            (l @ 0x1100..=0x1112, v @ 0x1161..=0x1175) => {
                0xac00 + ((l - 0x1100) * 21 + (v - 0x1161)) * 28
            }
            (lv @ 0xac00..=0xd7a3, t @ 0x11a8..=0x11c2) if (lv - 0xac00) % 28 == 0 => {
                lv + t - 0x11a7
            }
            _ => {
                key.push(c);
                continue;
            }
        };
        key.pop();
        key.push(char::from_u32(composed).unwrap());
    }
    key
}

fn files(root: &Path, paths: &[String], query: &str, limit: usize) -> Value {
    let query = folded(query.trim());
    let mut matches: Vec<_> = paths
        .iter()
        .filter_map(|path| {
            let lower = folded(path);
            if !lower.contains(&query) {
                return None;
            }
            let base = lower.rsplit('/').next()?;
            let rank = if base.starts_with(&query) {
                0
            } else if base.contains(&query) {
                1
            } else {
                2
            };
            Some((rank, path.encode_utf16().count(), path))
        })
        .collect();
    if !query.is_empty() {
        matches.sort_unstable();
    }
    let files: Vec<_> = matches
        .into_iter()
        .map(|(_, _, name)| name)
        .filter(|name| size(root, name).is_some())
        .take(limit + 1)
        .collect();
    json!({"files":files.iter().take(limit).collect::<Vec<_>>(),"truncated":files.len()>limit})
}

fn lines(path: &str, text: &str, start: usize, end: usize) -> Value {
    let total = text.lines().count().max(1);
    let start = start.clamp(1, total);
    let end = end.clamp(start, total.min(start + 249));
    let lines: Vec<_> = text
        .lines()
        .chain(std::iter::once(""))
        .skip(start - 1)
        .take(end - start + 1)
        .enumerate()
        .map(|(i, row)| json!({"num":start+i,"text":row}))
        .collect();
    json!({"path":path,"totalLines":total,"startLine":start,"endLine":end,"lines":lines,"truncated":end<total})
}

fn identifier(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

// An arrow inside a callback, comment or string does not turn the outer
// binding into a function declaration. Check the start of the initializer.
fn callable(rhs: &str) -> bool {
    let mut value = rhs.trim_start();
    if let Some(rest) = value
        .strip_prefix("async")
        .filter(|s| s.starts_with(char::is_whitespace) || s.starts_with('('))
    {
        value = rest.trim_start();
    }
    if let Some(rest) = value.strip_prefix("function") {
        return !rest.starts_with(identifier);
    }
    if let Some((_, rest)) = value.strip_prefix('<').and_then(|v| v.split_once('>')) {
        value = rest.trim_start();
    }
    if value.starts_with('(') {
        let mut depth = 0;
        for (index, c) in value.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let tail = value[index + 1..].trim_start();
                        return tail.starts_with("=>")
                            || (tail.starts_with(':') && tail.contains("=>"));
                    }
                }
                _ => (),
            }
        }
        return false;
    }
    value.starts_with(identifier)
        && value
            .trim_start_matches(identifier)
            .trim_start()
            .starts_with("=>")
}

fn preview(line: &str) -> &str {
    let mut units = 0;
    for (index, c) in line.char_indices() {
        units += c.len_utf16();
        if units > 140 {
            return &line[..index];
        }
    }
    line
}

fn symbol(line: &str) -> Option<&str> {
    let mut rest = line.trim_start();
    loop {
        let (word, tail) = rest.split_once(char::is_whitespace)?;
        rest = tail.trim_start();
        match word {
            "pub" | "open" | "fileprivate" | "public" | "private" | "internal" | "async"
            | "export" | "default" | "static" | "unsafe" | "abstract" | "declare" | "readonly"
            | "protected" | "override" | "final" | "sealed" | "partial" => continue,
            s if s.starts_with("pub(") && s.ends_with(')') => continue,
            "function*" | "function" => rest = rest.trim_start_matches('*').trim_start(),
            "const" if rest.starts_with("fn ") => continue,
            "const" | "var" | "let" => {
                let (_, rhs) = rest.split_once('=')?;
                if !callable(rhs) {
                    return None;
                }
            }
            "func" if rest.starts_with('(') => rest = rest.split_once(')')?.1.trim_start(),
            "func" | "fn" | "namespace" | "module" | "class" | "struct" | "enum" | "trait"
            | "type" | "interface" | "protocol" | "def" => (),
            _ => return None,
        }
        return rest
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
            .next()
            .filter(|s| !s.is_empty());
    }
}

// Search the original source formats first. Extra formats remain searchable
// without displacing the original matches when a query reaches its limit.
fn searchable(paths: &[String]) -> impl Iterator<Item = &String> {
    let mut primary = Vec::new();
    let mut extra = Vec::new();
    for path in paths {
        let Some((_, ext)) = path.rsplit_once('.') else {
            continue;
        };
        match ext.to_ascii_lowercase().as_str() {
            "rs" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "py" | "go" | "swift" | "css"
            | "html" | "md" | "json" => primary.push(path),
            "mts" | "cts" | "vue" | "svelte" | "kt" | "java" | "c" | "cpp" | "cs" | "h" | "hpp"
            | "php" | "rb" | "sh" | "sql" | "yaml" | "yml" | "toml" | "txt" => extra.push(path),
            _ => (),
        }
    }
    primary.into_iter().chain(extra)
}

fn search(root: &Path, paths: &[String], query: &str, limit: usize) -> Value {
    let query = query.trim();
    let needle = folded(query);
    let mut symbols = Vec::new();
    let mut text = Vec::new();
    let mut budget = 128 * 1024 * 1024usize;
    let mut scanned = 0;
    let mut truncated = false;
    for path in searchable(paths) {
        if budget == 0 {
            truncated = true;
            break;
        }
        scanned += 1;
        let Ok(source) = undo::read_text(root, path, SEARCH_MAX) else {
            truncated = true;
            continue;
        };
        if source.len() > budget {
            truncated = true;
            continue;
        }
        budget -= source.len();
        for (index, line) in source.lines().enumerate() {
            let line = line.trim();
            let name = symbol(line).filter(|s| folded(s).contains(&needle));
            let target = if name.is_some() {
                &mut symbols
            } else if !needle.is_empty() && text.len() < limit && folded(line).contains(&needle) {
                &mut text
            } else {
                continue;
            };
            target.push(
                json!({"path":path,"line":index+1,"kind":if name.is_some() {"symbol"} else {"text"},
                "name":name.unwrap_or(""),"preview":preview(line)}),
            );
            if symbols.len() == limit {
                break;
            }
        }
        if symbols.len() == limit {
            break;
        }
    }
    symbols.extend(text.into_iter().take(limit - symbols.len()));
    json!({"query":query,"matches":symbols,"scanned":scanned,"truncated":truncated||symbols.len()==limit})
}

pub(super) async fn browse(c: &Call<'_>, root: PathBuf) -> Result<Value> {
    let action = c.action.to_owned();
    let dir = c.param("dir");
    if dir.starts_with('/') {
        return Err(UNAVAILABLE);
    }
    let dir = if dir == "." {
        String::new()
    } else {
        dir.trim_end_matches('/').to_owned()
    };
    let path = c.param("path");
    let query = c.param("q");
    if query.len() > 1024 {
        return Err("INVALID_INPUT");
    }
    let scope = match action.as_str() {
        "tree" => dir.as_str(),
        "file" if !path.is_empty() => path.as_str(),
        "file" => return Err(UNAVAILABLE),
        _ => "",
    };
    if !scope.is_empty() && !allowed(scope) {
        return Err(UNAVAILABLE);
    }
    let read_plain = if matches!(action.as_str(), "tree" | "file") {
        let checkout = root.clone();
        project_read(move || Ok(plain_root(&checkout))).await?
    } else {
        false
    };
    let (paths, truncated) = if read_plain {
        (Vec::new(), false)
    } else {
        listing(&root, scope).await?
    };
    let number = |key: &str, default: usize| {
        c.param(key)
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or(default)
    };
    let start = number("start", 1);
    let end = number("end", start.saturating_add(199));
    let files_limit = number("limit", 15).min(2000);
    let symbols_limit = number("limit", 40).min(100);
    project_read(move || {
        let mut v = match action.as_str() {
            "tree" if read_plain => plain_tree(&root, &dir)?,
            "tree" => tree(&root, &paths, &dir)?,
            "files" => files(&root, &paths, &query, files_limit),
            "file" if read_plain || paths.contains(&path) => {
                if read_plain {
                    plain_dir(
                        &root,
                        path.rsplit_once('/').map_or("", |(parent, _)| parent),
                    )?;
                }
                let text = undo::read_text(&root, &path, MAX_FILE).map_err(|_| UNAVAILABLE)?;
                return Ok(lines(&path, &text, start, end));
            }
            "symbols" => search(&root, &paths, &query, symbols_limit),
            _ => return Err(UNAVAILABLE),
        };
        if truncated {
            v["truncated"] = json!(true)
        }
        Ok(v)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "current_thread")]
    async fn listing_checks_linked_worktree_backlinks_before_invoking_git() {
        let temp = tempfile::tempdir().unwrap();
        let checkout = temp.path().canonicalize().unwrap();
        let admin = checkout.join("worktrees").join("linked");
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::write(
            checkout.join(".git"),
            format!("gitdir: {}", admin.display()),
        )
        .unwrap();
        std::fs::write(admin.join("gitdir"), "/another/checkout/.git").unwrap();
        assert_eq!(listing(&checkout, "").await, Err("WORKTREE_UNSAFE"));
    }
    #[test]
    fn indexed_paths_exclude_links_hidden_keys_and_partial_records() {
        assert_eq!(
            indexed(b"100644 a 0\tfile.js\x00120000 b 0\tlink\0", true),
            ["file.js"]
        );
        assert_eq!(
            indexed(
                b"new.rs\0x/.env\0s.key\0../escape\x00100644 a 0\tforged\0cut",
                false
            ),
            ["new.rs"]
        );
        for name in [
            "src/.git/config",
            "name/../../x",
            "a//b",
            "x\\y",
            "credentials.json",
            "a.key",
            "secret.p12",
            "/root/file",
        ] {
            assert!(!allowed(name));
        }
    }
    #[test]
    fn secondary_formats_do_not_displace_source_matches() {
        let paths = ["a.txt", "b.MJS", "c.mts", "d.py", "e.bin"].map(String::from);
        assert_eq!(
            searchable(&paths).map(String::as_str).collect::<Vec<_>>(),
            ["b.MJS", "d.py", "a.txt", "c.mts"]
        );
    }

    #[test]
    fn symbol_bindings_and_utf16_previews() {
        for value in [
            "const row = items.map(x => x)",
            "const label = 'x => x'",
            "let count = functionCount",
            "const a = 3; // => 3",
        ] {
            assert_eq!(symbol(value), None, "{value}");
        }
        for value in [
            "export const calc = async x => x",
            "var calc = function() {}",
            "const calc = (x = f()) => x",
            "const calc = <T>(x:T): T => x",
        ] {
            assert_eq!(symbol(value), Some("calc"), "{value}");
        }
        assert_eq!(preview(&"😀".repeat(80)).encode_utf16().count(), 140);
        assert_eq!(folded("검색.JS"), "검색.js");
        assert_eq!(folded("각"), "각");
    }
    #[test]
    fn line_ranges_and_symbol_priority() {
        let result = lines("a", "hello\r\nworld\n", usize::MAX, usize::MAX);
        assert_eq!(result["lines"], json!([{"num":2,"text":"world"}]));
        assert_eq!(symbol("pub(crate) async fn save() {}"), Some("save"));
        assert_eq!(symbol("export const save = () => 1"), Some("save"));
        assert_eq!(symbol("func (t Test) Save()"), Some("Save"));
        assert_eq!(symbol("const save = 12;"), None);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("a.rs"), "// save\npub fn save() {}").unwrap();
        std::os::unix::fs::symlink("a.rs", root.join("link.rs")).unwrap();
        let paths = ["a.rs".to_owned(), "link.rs".to_owned()];
        assert_eq!(
            tree(&root, &paths, "").unwrap()["entries"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let matches = search(&root, &paths, "save", 40);
        assert_eq!(matches["matches"][0]["kind"], "symbol");
        assert_eq!(matches["matches"][1]["kind"], "text");
    }
}
