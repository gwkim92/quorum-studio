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
            scope.permits(&json!({"kind":"edit","rawInput":{"path":sibling.join("envs/ckyc.tf")}}))
        );
        assert!(
            !scope.permits(&json!({"kind":"edit","rawInput":{"path":sibling.join(".git/config")}}))
        );
        assert!(
            !scope
                .permits(&json!({"kind":"edit","rawInput":{"path":unrelated.join("secret.txt")}}))
        );
    }
}
