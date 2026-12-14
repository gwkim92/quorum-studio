//! Only the registered directory itself can become a Unity target. Never
//! search a parent, inspect version contents or trust a path from a turn.
use std::path::Path;

pub(crate) const KEY: &str = "UNITY_PROJECT_PATH";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Project<'a>(&'a str);

impl<'a> Project<'a> {
    pub(crate) fn detect(registered: &'a Path, cwd: &Path) -> Option<Self> {
        if !registered.is_absolute()
            || cwd != registered
            || registered.canonicalize().ok()? != registered
        {
            return None;
        }
        let settings = registered.join("ProjectSettings");
        if !registered.join("Assets").symlink_metadata().ok()?.is_dir()
            || !settings.symlink_metadata().ok()?.is_dir()
            || !settings
                .join("ProjectVersion.txt")
                .symlink_metadata()
                .ok()?
                .is_file()
        {
            return None;
        }
        Some(Self(registered.to_str()?))
    }

    pub(crate) fn path(self) -> &'a str {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{custom::Endpoint, tools::Preset};
    use serde_json::{Value, json};
    use std::{fs, os::unix::fs::symlink};

    fn markers(path: &Path) {
        fs::create_dir(path.join("Assets")).unwrap();
        fs::create_dir(path.join("ProjectSettings")).unwrap();
        fs::write(path.join("ProjectSettings/ProjectVersion.txt"), "").unwrap();
    }

    #[test]
    fn requires_real_markers_in_the_registered_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let other = root.join("nested");
        fs::create_dir(&other).unwrap();
        markers(&other);
        assert_eq!(Project::detect(&root, &root), None);
        assert_eq!(Project::detect(&root, &other), None);
        markers(&root);
        assert_eq!(
            Project::detect(&root, &root).unwrap().path(),
            root.to_str().unwrap()
        );
        for item in [
            "Assets",
            "ProjectSettings/ProjectVersion.txt",
            "ProjectSettings",
        ] {
            let original = root.join(item);
            let backup = root.join("renamed");
            fs::rename(&original, &backup).unwrap();
            symlink(other.join(item), &original).unwrap();
            assert_eq!(Project::detect(&root, &root), None);
            fs::remove_file(&original).unwrap();
            fs::rename(backup, original).unwrap();
        }
        let alias = root.join("alias");
        symlink(&other, &alias).unwrap();
        assert_eq!(Project::detect(&alias, &alias), None);
    }

    #[test]
    fn stdio_unity_only_uses_verified_paths_across_provider_formats() {
        let temp = tempfile::Builder::new()
            .prefix("Unity 작업 ")
            .tempdir()
            .unwrap();
        let root = temp.path().canonicalize().unwrap();
        markers(&root);
        let project = Project::detect(&root, &root);
        let server = |command: &str, args: Vec<String>| {
            Preset::registered("studio".into(), Endpoint::Stdio(command.into(), args))
        };
        let unity = server("/bin/Unity", vec![]);
        assert!(
            server("/bin/unity", vec!["--project-path=../outside".into()])
                .validate_target(project)
                .is_err()
        );
        assert!(
            server(
                "/bin/unity",
                vec!["--project-path".into(), root.to_str().unwrap().into()]
            )
            .validate_target(project)
            .is_ok()
        );
        assert!(
            server("/bin/unity", vec!["--project-path=.".into()])
                .validate_target(None)
                .is_err()
        );
        let mut flags = vec!["--mcp-config".into(), "{}".into()];
        unity.configure("claude", &mut flags, project);
        let parsed: Value = serde_json::from_str(&flags[1]).unwrap();
        assert_eq!(parsed["mcpServers"]["studio"]["env"][KEY], json!(root));
        let mut flags = vec![];
        unity.configure("codex", &mut flags, project);
        assert!(flags[1].contains(&format!("{KEY}={}", json!(root))));
        assert_eq!(
            unity.configure("anti", &mut flags, project)[0]["env"],
            json!([{"name":KEY, "value":root}])
        );
        for skipped in [
            server("/bin/unity", vec!["--project-path".into(), ".".into()]),
            server("/bin/unity", vec!["--project-path=.".into()]),
            server("/bin/tool", vec![]),
        ] {
            assert_eq!(
                skipped.configure("anti", &mut flags, project)[0]["env"],
                json!([])
            );
        }
        assert_eq!(
            unity.configure("anti", &mut flags, None)[0]["env"],
            json!([])
        );
    }
}
