//! One-shot ACP file permissions. The host checks the proposed paths, while
//! the sandboxed provider remains responsible for the actual filesystem I/O.
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Turn {
    pub summary_only: bool,
    pub denied: bool,
    pub tool_started: bool,
    pub read_activity: bool,
    edits: HashMap<String, bool>,
}

impl Turn {
    pub fn record(&mut self, params: &Value, allowed: bool) {
        self.denied |= !allowed;
        if let Some(id) = params["toolCall"]["toolCallId"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            if allowed {
                self.edits.insert(id.into(), false);
            } else {
                self.edits.remove(id);
            }
        }
    }
    pub fn observe(&mut self, update: &Value) {
        if !matches!(
            update["sessionUpdate"].as_str(),
            Some("tool_call" | "tool_call_update")
        ) {
            return;
        }
        self.tool_started = true;
        self.read_activity |= matches!(update["kind"].as_str(), Some("read" | "search"));
        if self.summary_only || update["status"] != "completed" {
            return;
        }
        if let Some(completed) = update["toolCallId"]
            .as_str()
            .and_then(|id| self.edits.get_mut(id))
        {
            *completed = true;
        }
    }
    pub fn completed(&self) -> usize {
        self.edits.values().filter(|&&done| done).count()
    }
}

pub(super) struct Scope {
    roots: Vec<(PathBuf, PathBuf)>,
    full: bool,
}

impl Scope {
    pub(super) fn new(cwd: &Path, extra: &[PathBuf], full: bool) -> Option<Self> {
        let primary = cwd.canonicalize().ok()?;
        if !cwd.is_absolute() || !primary.is_dir() {
            return None;
        }
        let mut roots = vec![(cwd.to_path_buf(), primary)];
        for path in extra {
            if let Ok(canon) = path.canonicalize() {
                if path.is_absolute()
                    && canon.is_dir()
                    && !roots.iter().any(|(_, existing)| *existing == canon)
                {
                    roots.push((path.clone(), canon));
                }
            }
        }
        Some(Self { roots, full })
    }

    fn target_in(&self, declared: &Path, root: &Path, path: &Path) -> Option<PathBuf> {
        let relative = path
            .strip_prefix(declared)
            .or_else(|_| path.strip_prefix(root))
            .ok()?;
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            || (!self.full && !safe_dot_path(relative))
        {
            return None;
        }

        // Only missing components can be appended. A dangling symlink has
        // metadata, so its failed canonicalization cannot look like a new file.
        for ancestor in path.ancestors() {
            match ancestor.symlink_metadata() {
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(_) => return None,
                Ok(_) => {}
            }
            let real = ancestor.canonicalize().ok()?;
            let tail = path.strip_prefix(ancestor).ok()?;
            let meta = real.metadata().ok()?;
            if !meta.is_dir()
                && (!tail.as_os_str().is_empty() || !meta.is_file() || meta.nlink() != 1)
            {
                return None;
            }
            let resolved = real.join(tail);
            let rel = resolved.strip_prefix(root).ok()?;
            return (!rel.as_os_str().is_empty() && (self.full || safe_dot_path(rel)))
                .then_some(resolved);
        }
        None
    }

    fn target(&self, path: &Path) -> Option<PathBuf> {
        self.roots
            .iter()
            .find_map(|(declared, root)| self.target_in(declared, root, path))
    }

    fn permits(&self, call: &Value) -> bool {
        // Check both representations. Locations may list only the source of
        // a move, with the destination supplied separately in rawInput.
        let Some(paths) = paths(call) else {
            return false;
        };
        let Some(targets) = paths
            .into_iter()
            .map(|p| self.target(p))
            .collect::<Option<HashSet<_>>>()
        else {
            return false;
        };
        if call["kind"] == "move" {
            targets.len() >= 2
        } else {
            !targets.is_empty()
        }
    }
}

fn paths(call: &Value) -> Option<HashSet<&Path>> {
    let mut paths = HashSet::new();
    if !call["locations"].is_null() {
        for item in call["locations"].as_array()? {
            paths.insert(Path::new(item["path"].as_str()?));
        }
    }
    if !call["rawInput"].is_null() {
        let raw = call["rawInput"].as_object()?;
        for key in [
            "path",
            "Path",
            "TargetFile",
            "file_path",
            "filePath",
            "destination",
            "source",
        ] {
            if let Some(value) = raw.get(key).filter(|v| !v.is_null() && **v != "") {
                paths.insert(Path::new(value.as_str()?));
            }
        }
    }
    Some(paths)
}

// Keep in sync with isSafeDotPath in lib/command-policy.js.
fn safe_dot_path(relative: &Path) -> bool {
    let Some(s) = relative.to_str() else {
        return false;
    };
    let mut parts = s.split(['/', '\\']).filter(|p| !p.is_empty());
    match parts.next() {
        None => false,
        Some(".github") => true,
        Some(".vscode") => {
            matches!(parts.next(), Some("settings.json" | "extensions.json"))
                && parts.next().is_none()
        }
        Some(first) if first.starts_with('.') => {
            parts.next().is_none()
                && (matches!(
                    first,
                    ".gitignore"
                        | ".gitattributes"
                        | ".editorconfig"
                        | ".nvmrc"
                        | ".node-version"
                        | ".npmrc"
                        | ".env.example"
                        | ".env.sample"
                        | ".prettierignore"
                        | ".eslintignore"
                ) || [".eslint", ".prettier", ".stylelint", ".babelrc"]
                    .iter()
                    .any(|prefix| first.starts_with(prefix)))
        }
        Some(_) => !parts.any(|part| part.starts_with('.')),
    }
}

pub(super) fn once<'a>(params: &'a Value, kind: &str) -> Option<&'a str> {
    let options = params["options"].as_array()?;
    let id = options.iter().find(|o| o["kind"] == kind)?["optionId"].as_str()?;
    (!id.trim().is_empty() && options.iter().filter(|o| o["optionId"] == id).count() == 1)
        .then_some(id)
}

pub(super) fn permission(
    params: &Value,
    session: Option<&str>,
    edits: Option<&Scope>,
) -> Option<(Value, bool)> {
    let call = &params["toolCall"];
    if !matches!(call["kind"].as_str(), Some("edit" | "delete" | "move")) {
        return None;
    }
    let allow = once(params, "allow_once").filter(|_| {
        session.is_some_and(|id| params["sessionId"] == id)
            && edits.is_some_and(|scope| scope.permits(call))
    });
    let outcome = match allow.or_else(|| once(params, "reject_once")) {
        Some(id) => json!({"outcome":"selected","optionId":id}),
        None => json!({"outcome":"cancelled"}),
    };
    Some((outcome, allow.is_some()))
}

// ACP locations are hints, sometimes accompanied by a tool-specific
// rawInput and an agy args map. Never authorize from the display title.
// Any supplied representations must describe a single, identical target.
fn read_target(call: &Value) -> Option<PathBuf> {
    let mut path = None;
    let mut add = |value: &Value| {
        let p = PathBuf::from(value.as_str()?);
        if !p.is_absolute() || path.as_ref().is_some_and(|old| old != &p) {
            return None;
        }
        path = Some(p);
        Some(())
    };
    if !call["locations"].is_null() {
        for item in call["locations"].as_array()? {
            add(&item["path"])?;
        }
    }
    for source in ["rawInput", "args"] {
        if call[source].is_null() {
            continue;
        }
        for (key, value) in call[source].as_object()? {
            // agy serializes some args as JSON literals. Decode exactly
            // once before comparing them to rawInput and locations.
            let decoded;
            let value = match (source, value.as_str()) {
                ("args", Some(text)) if text.starts_with(['"', '[']) => {
                    decoded = serde_json::from_str::<Value>(text).ok()?;
                    &decoded
                }
                _ => value,
            };
            match key.as_str() {
                "path" | "Path" | "TargetFile" | "file_path" | "filePath" | "AbsolutePath"
                | "DirectoryPath" | "SearchPath" | "SearchDirectory" | "directory" | "dir"
                | "root" => {
                    add(value)?;
                }
                "StartLine" | "EndLine" | "MaxDepth" | "MaxResults" | "ContextLines"
                | "CaseInsensitive" | "IsRegex" | "MatchPerLine" | "FixedStrings" | "FullPath"
                | "Query" | "query" | "toolSummary" | "Type"
                    if value.is_string() || value.is_number() || value.is_boolean() => {}
                "Pattern" | "pattern" if value.as_str().is_some_and(safe_pattern) => {}
                "Includes" | "Extensions"
                    if value.as_array().is_some_and(|list| {
                        list.iter().all(|v| v.as_str().is_some_and(safe_pattern))
                    }) => {}
                "Excludes"
                    if value
                        .as_array()
                        .is_some_and(|list| list.iter().all(Value::is_string)) => {}
                // Unknown fields might contain a second path, a write payload
                // or flags to follow symlinks or expose hidden files.
                _ => return None,
            }
        }
    }
    path
}

fn safe_pattern(pattern: &str) -> bool {
    !pattern.contains(['/', '\\', '[', ']', '{', '}', '!', '"'])
        && !pattern.starts_with('-')
        && safe_read_component(pattern)
}

fn safe_read_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    crate::source::allowed(name)
        && !matches!(lower.as_str(), "private_key" | "secret" | "secret.json")
        && !lower.contains(".tfstate")
        && !lower.contains(".tfvars")
        && ![".secret", ".kdbx", ".sqlite", ".db"]
            .iter()
            .any(|ext| lower.ends_with(ext))
}

// A provider may return matches from every file below the given directory.
// There is no client callback to filter individual results. Check the entire
// subtree without following links; if it is too large, require a narrower target.
fn safe_search_tree(path: &Path) -> Option<()> {
    use nix::{
        dir::Dir,
        fcntl::{AtFlags, OFlag, openat},
        sys::stat::{Mode, SFlag, fstatat},
    };
    let flags = OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_DIRECTORY | OFlag::O_RDONLY;
    let mut pending = vec![Dir::open(path, flags, Mode::empty()).ok()?];
    let mut remaining = 1024usize;
    while let Some(mut dir) = pending.pop() {
        let names = dir
            .iter()
            .take(remaining + 1)
            .map(|entry| {
                let entry = entry.ok()?;
                Some(entry.file_name().to_str().ok()?.to_owned())
            })
            .collect::<Option<Vec<_>>>()?;
        remaining = remaining.checked_sub(names.len())?;
        for name in names {
            if matches!(name.as_str(), "." | "..") {
                continue;
            }
            if !safe_read_component(&name) {
                return None;
            }
            let st = fstatat(&dir, name.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW).ok()?;
            match SFlag::from_bits_truncate(st.st_mode) {
                SFlag::S_IFREG if st.st_nlink == 1 => {}
                SFlag::S_IFDIR if pending.len() < 32 => {
                    let fd = openat(&dir, name.as_str(), flags, Mode::empty()).ok()?;
                    pending.push(Dir::from_fd(fd).ok()?);
                }
                _ => return None,
            }
        }
    }
    Some(())
}

fn read_allowed(roots: &[PathBuf], path: &Path, directory: bool) -> bool {
    // Room grants contain canonical paths. Re-resolving a replaced root and
    // trusting its new referent would silently transfer that grant.
    let Some(relative) = roots.iter().find_map(|root| {
        if root.parent().is_none() || !root.is_absolute() {
            return None;
        }
        path.strip_prefix(root).ok()
    }) else {
        return false;
    };
    if !relative.components().all(|part| {
        let Component::Normal(part) = part else {
            return false;
        };
        part.to_str().is_some_and(safe_read_component)
    }) || path.canonicalize().ok().as_deref() != Some(path)
    {
        return false;
    }
    path.symlink_metadata().is_ok_and(|m| {
        (directory && m.is_dir())
            || (!relative.as_os_str().is_empty() && m.is_file() && m.nlink() == 1)
    })
}

pub(super) fn read_permission(
    row: &Value,
    session: Option<&str>,
    roots: &[PathBuf],
) -> Option<(Value, PathBuf)> {
    let params = &row["params"];
    let call = &params["toolCall"];
    let valid_id = |id: &str| !id.trim().is_empty() && !id.chars().any(char::is_control);
    if roots.is_empty()
        || !session.is_some_and(|id| valid_id(id) && params["sessionId"] == id)
        || !call["toolCallId"].as_str().is_some_and(valid_id)
        || !(row["id"].is_u64() || row["id"].is_i64() || row["id"].as_str().is_some_and(valid_id))
        || !matches!(call["kind"].as_str(), Some("read" | "search"))
        || (!call["name"].is_null()
            && !matches!(
                call["name"].as_str(),
                Some(
                    "read_file"
                        | "view_file"
                        | "view_file_outline"
                        | "list_dir"
                        | "list_directory"
                        | "find_by_name"
                        | "grep_search"
                        | "search"
                )
            ))
    {
        return None;
    }
    let option = once(params, "allow_once")?;
    if params["options"]
        .as_array()?
        .iter()
        .filter(|o| o["kind"] == "allow_once")
        .count()
        != 1
    {
        return None;
    }
    let directory = match call["name"].as_str() {
        Some("read_file" | "view_file" | "view_file_outline") => false,
        Some("list_dir" | "list_directory") => true,
        _ => call["kind"] == "search",
    };
    let target = read_target(call)?;
    if !read_allowed(roots, &target, directory) {
        return None;
    }
    if target.is_dir()
        && !matches!(
            call["name"].as_str(),
            Some("list_dir" | "list_directory" | "find_by_name")
        )
    {
        safe_search_tree(&target)?;
    }
    Some((
        json!({"id":row["id"],"result":{"outcome":{"outcome":"selected","optionId":option}}}),
        target,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn checks_all_acp_paths_including_both_move_endpoints() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let a = root.join("a");
        let b = root.join("new/nested/b");
        let other = root.with_extension("outside").join("b");
        fs::write(&a, "a").unwrap();
        let scope = Scope::new(root, &[], false).unwrap();
        for key in ["path", "Path", "TargetFile", "file_path", "filePath"] {
            assert!(scope.permits(&json!({"kind":"edit","rawInput":{(key):b}})));
        }
        assert!(scope.permits(&json!({"kind":"delete","locations":[{"path":a}]})));
        assert!(scope.permits(&json!({"kind":"edit","locations":[{"path":a}],"rawInput":{"destination":null,"source":""}})));
        assert!(scope.permits(&json!({"kind":"move","rawInput":{"source":a,"destination":b}})));
        assert!(scope.permits(&json!({"kind":"move","locations":[{"path":a},{"path":b}]})));
        for call in [
            json!({"kind":"edit"}),
            json!({"kind":"move","rawInput":{"source":a,"destination":null}}),
            json!({"kind":"delete","locations":[{"path":a},{}]}),
            json!({"kind":"edit","locations":[{"path":a},{"path":other}]}),
            json!({"kind":"edit","locations":[{"path":a}],"rawInput":{"TargetFile":other}}),
            json!({"kind":"edit","rawInput":{"path":a,"Path":42}}),
            json!({"kind":"move","locations":[{"path":a}],"rawInput":{"source":a}}),
            json!({"kind":"move","locations":[{"path":a}],"rawInput":{"source":a,"destination":other}}),
            json!({"kind":"move","rawInput":{"source":other,"destination":a}}),
        ] {
            assert!(!scope.permits(&call), "{call}");
        }
    }

    #[test]
    fn resolves_existing_ancestors_and_keeps_full_access_inside_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let alias = dir.path().join("alias");
        fs::create_dir_all(root.join("src")).unwrap();
        symlink(&root, &alias).unwrap();
        symlink(root.join("src"), root.join("inside")).unwrap();
        symlink(dir.path(), root.join("outside")).unwrap();
        symlink(dir.path().join("missing"), root.join("dangling")).unwrap();
        fs::write(root.join(".env"), "private").unwrap();
        symlink(root.join(".env"), root.join("link")).unwrap();
        fs::write(dir.path().join("other"), "other").unwrap();
        fs::hard_link(dir.path().join("other"), root.join("hard")).unwrap();
        let real = root.canonicalize().unwrap();
        for full in [false, true] {
            let scope = Scope::new(&alias, &[], full).unwrap();
            assert!(scope.target(&alias.join("inside/new/dir/file")).is_some());
            assert!(scope.target(&real.join("src/new")).is_some());
            assert_eq!(scope.target(&alias.join("link")).is_some(), full);
            for path in [
                alias.clone(),
                real.clone(),
                PathBuf::from("src/file"),
                alias.join("../other"),
                alias.join("outside/new/file"),
                alias.join("dangling/new"),
                alias.join("dangling"),
                alias.join("hard"),
                alias.join("link/new"),
                dir.path().join("other"),
            ] {
                assert!(scope.target(&path).is_none(), "{path:?}, full={full}");
            }
        }
    }

    #[test]
    fn dot_paths_match_the_project_allowlist_for_normal_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let normal = Scope::new(root, &[], false).unwrap();
        let full = Scope::new(root, &[], true).unwrap();
        for path in [
            ".github/workflows/ci.yml",
            ".gitignore",
            ".env.example",
            ".env.sample",
            ".prettierrc.json",
            ".vscode/settings.json",
            ".vscode/extensions.json",
            "src/app.rs",
        ] {
            assert!(normal.target(&root.join(path)).is_some(), "{path}");
        }
        for path in [
            ".git/hooks/pre-commit",
            ".env",
            ".env.local",
            ".ssh/id",
            ".aws/credentials",
            ".claude/settings.json",
            ".codex/config.toml",
            ".vscode/tasks.json",
            "src/.env",
        ] {
            assert!(normal.target(&root.join(path)).is_none(), "{path}");
            assert!(full.target(&root.join(path)).is_some(), "{path}");
        }
    }

    #[test]
    fn only_an_unambiguous_once_option_for_the_active_writer_can_be_selected() {
        let dir = tempfile::tempdir().unwrap();
        let scope = Scope::new(dir.path(), &[], false).unwrap();
        let mut p = json!({"sessionId":"s1","toolCall":{"kind":"edit","rawInput":{"path":dir.path().join("file")}},
            "options":[{"kind":"allow_always","optionId":"always"},{"kind":"reject_once","optionId":"no"},
                {"kind":"allow_once","optionId":"yes"}]});
        let decide = |p: &Value, session, scope| permission(p, session, scope).unwrap();
        let yes = (json!({"outcome":"selected","optionId":"yes"}), true);
        let no = (json!({"outcome":"selected","optionId":"no"}), false);
        assert_eq!(decide(&p, Some("s1"), Some(&scope)), yes);
        assert_eq!(decide(&p, Some("s2"), Some(&scope)), no);
        assert_eq!(decide(&p, None, None), no);
        assert_eq!(decide(&p, Some("s1"), None), no);
        p["options"][2]["optionId"] = json!("always");
        assert_eq!(decide(&p, Some("s1"), Some(&scope)), no);
        p["options"] = json!([{"kind":"allow_always","optionId":"always"}]);
        assert_eq!(
            decide(&p, Some("s1"), Some(&scope)),
            (json!({"outcome":"cancelled"}), false)
        );
        for kind in ["execute", "other", "read"] {
            p["toolCall"]["kind"] = json!(kind);
            assert!(permission(&p, Some("s1"), Some(&scope)).is_none());
        }
    }

    #[test]
    fn scope_allows_approved_related_workspaces_and_rejects_outside() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("primary");
        let sibling = dir.path().join("sibling-infra");
        let unrelated = dir.path().join("other");
        fs::create_dir_all(&primary).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::create_dir_all(&unrelated).unwrap();
        let scope = Scope::new(&primary, std::slice::from_ref(&sibling), false).unwrap();
        assert!(
            scope.permits(&json!({"kind":"edit","rawInput":{"path":primary.join("src/a.ts")}}))
        );
        assert!(
            scope.permits(&json!({"kind":"edit","rawInput":{"path":sibling.join("envs/main.tf")}}))
        );
        assert!(
            !scope.permits(&json!({"kind":"edit","rawInput":{"path":sibling.join(".git/config")}}))
        );
        assert!(
            !scope
                .permits(&json!({"kind":"edit","rawInput":{"path":unrelated.join("secret.txt")}}))
        );
    }

    #[test]
    fn related_reads_require_an_existing_safe_target_and_a_unique_one_shot_grant() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let sibling = base.join("sibling-infra");
        let target = sibling.join("terraform/dev/runtime-config.json");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, "{}").unwrap();
        let roots = std::slice::from_ref(&sibling);
        let request = json!({
            "id": "req-42", "method": "session/request_permission",
            "params": {"sessionId": "s1", "toolCall": {
                "toolCallId":"r1", "kind": "read", "name":"read_file",
                "rawInput": {"Path": target, "StartLine":1, "EndLine":20},
                "args": {"Path": json!(target).to_string()},
                "locations": [{"path":target,"line":1}]
            }, "options": [{"kind":"allow_once","optionId":"yes"},{"kind":"reject_once","optionId":"no"}]}
        });
        let permitted = |row: &Value| read_permission(row, Some("s1"), roots).is_some();
        assert!(permitted(&request));
        let mut search = request.clone();
        search["id"] = json!(95);
        search["params"]["toolCall"] = json!({
            "toolCallId":"s1", "kind":"search", "name":"find_by_name",
            "rawInput":{"SearchDirectory":sibling,"Pattern":"*.tf"},
            "args":{"SearchDirectory":json!(sibling).to_string(),"Pattern":"\"*.tf\""}
        });
        assert!(permitted(&search));
        search["params"]["toolCall"]["args"]["Pattern"] = json!("\"*.tfstate*\"");
        assert!(!permitted(&search));
        assert!(read_permission(&request, None, roots).is_none());
        assert!(read_permission(&request, Some("s2"), roots).is_none());
        assert!(read_permission(&request, Some("s1"), &[]).is_none());
        for (field, bad) in [
            ("/id", json!(false)),
            ("/id", json!(" ")),
            ("/params/toolCall/toolCallId", Value::Null),
            ("/params/toolCall/name", json!("write_file")),
            ("/params/toolCall/kind", json!("edit")),
            ("/params/toolCall/kind", json!("execute")),
            (
                "/params/toolCall/locations",
                json!([{"path": target}, {"path": sibling}]),
            ),
            ("/params/toolCall/args", json!({"Path":base.join("other")})),
            (
                "/params/toolCall/rawInput",
                json!({"Path":target,"Paths":[base.join("other")]}),
            ),
            (
                "/params/toolCall/rawInput",
                json!({"Path":target,"Content":"replacement"}),
            ),
            (
                "/params/toolCall/rawInput",
                json!({"Path":target,"source":null}),
            ),
            (
                "/params/toolCall/rawInput",
                json!({"Path":target,"FollowSymlinks":true}),
            ),
            (
                "/params/toolCall/rawInput",
                json!({"Path":target,"Includes":[".env"]}),
            ),
            (
                "/params/toolCall/rawInput",
                json!({"Path":target,"Pattern":"../*"}),
            ),
            (
                "/params/toolCall/rawInput",
                json!({"Path":target,"root":""}),
            ),
            ("/params/toolCall/rawInput", json!({"Path":[target]})),
            ("/params/options/0/kind", json!("allow_always")),
            ("/params/options/1/kind", json!("allow_once")),
            ("/params/options/1/optionId", json!("yes")),
        ] {
            let mut row = request.clone();
            *row.pointer_mut(field).unwrap() = bad;
            assert!(!permitted(&row), "{row}");
        }
        let outside = base.join("other");
        fs::write(&outside, "other").unwrap();
        symlink(&outside, sibling.join("outside")).unwrap();
        symlink(&target, sibling.join("inside")).unwrap();
        symlink(target.parent().unwrap(), sibling.join("dir-link")).unwrap();
        fs::hard_link(&outside, sibling.join("hard")).unwrap();
        for file in [
            ".env",
            ".npmrc",
            ".github/.env",
            "config/.env",
            "id_rsa",
            "secrets/api.json",
            "credentials.json",
            "cert.PEM",
            "key.key",
            "prod.tfvars",
            "terraform.tfstate.backup",
            "dev.tfvars.json",
        ] {
            let path = sibling.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "sensitive").unwrap();
            assert!(!read_allowed(roots, &path, true), "{file}");
        }
        assert!(read_allowed(roots, &sibling, true));
        assert!(!read_allowed(roots, &sibling, false));
        for file in [
            "outside",
            "inside",
            "dir-link/runtime-config.json",
            "hard",
            "missing",
            "../other",
            "terraform/../terraform/dev/runtime-config.json",
        ] {
            assert!(!read_allowed(roots, &sibling.join(file), true), "{file}");
        }
        fs::rename(&sibling, base.join("old")).unwrap();
        symlink(base.join("old"), &sibling).unwrap();
        assert!(!permitted(&request));
        assert!(!read_allowed(roots, &sibling, true));
    }
}
