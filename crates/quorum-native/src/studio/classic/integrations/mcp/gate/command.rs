//! What a command would touch, as far as its text tells. Only a command that
//! is plainly one program inside the working folder can be remembered.
use crate::studio::classic::integrations::spelled_out;
use crate::terminal::{
    denied_agent_command, leaves_folder, only_names_secrets, single_command, stays_inside,
};
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

fn has_word(command: &str, predicate: fn(&str) -> bool) -> bool {
    command
        .to_ascii_lowercase()
        .replace(['\'', '"', '\\'], "")
        .split(|c: char| c.is_ascii_whitespace() || ";&|()`".contains(c))
        .any(|word| word.rsplit('/').next().is_some_and(predicate))
}

pub(super) fn opens_browser(command: &str) -> bool {
    has_word(command, |base| {
        matches!(
            base,
            "open" | "xdg-open" | "osascript" | "sensible-browser" | "webbrowser"
        )
    })
}

pub(super) fn is_external(command: &str) -> bool {
    has_word(command, |base| {
        matches!(
            base,
            "curl"
                | "wget"
                | "ssh"
                | "scp"
                | "sftp"
                | "rsync"
                | "nc"
                | "ncat"
                | "telnet"
                | "ftp"
                | "docker"
                | "podman"
                | "kubectl"
                | "helm"
                | "terraform"
                | "aws"
                | "gcloud"
                | "launchctl"
                | "systemctl"
                | "brew"
                | "kill"
                | "killall"
                | "pkill"
                | "reboot"
                | "shutdown"
        )
    })
}

/// Git options that select another checkout.
pub(super) fn redirects_git(command: &str) -> bool {
    has_word(command, |word| word == "git")
        && command
            .replace(['\'', '"', '\\'], "")
            .split_ascii_whitespace()
            .any(|arg| {
                ["-C", "--git-dir", "--work-tree"]
                    .iter()
                    .any(|option| arg.starts_with(option))
            })
}

/// Commands that never get a card. One that only names a secret, such as a
/// search for a word, may still be shown to the user.
pub(super) fn is_forbidden(command: &str) -> bool {
    denied_agent_command(command) && !names_secret(command)
}

pub(super) fn names_secret(command: &str) -> bool {
    only_names_secrets(command, denied_agent_command)
}

/// What Codex asks for on top of the sandbox, for one command only.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Extra {
    network: bool,
    read: Vec<String>,
    write: Vec<String>,
}

impl Extra {
    /// Accept only what a card can show in full. None stands for a request
    /// that contains anything else.
    pub(crate) fn parse(raw: &Value) -> Option<Self> {
        let mut extra = Self::default();
        if raw.is_null() {
            return Some(extra);
        }
        for (key, value) in raw.as_object()? {
            match key.as_str() {
                _ if value.is_null() => {}
                "network" => extra.network = network(value)?,
                "fileSystem" => extra.add_files(value)?,
                _ => return None,
            }
        }
        Some(extra)
    }

    fn add_files(&mut self, files: &Value) -> Option<()> {
        for (key, value) in files.as_object()? {
            match key.as_str() {
                _ if value.is_null() => {}
                "read" | "write" => {
                    for path in value.as_array()? {
                        self.add(key, path)?;
                    }
                }
                "entries" => {
                    for entry in value.as_array()? {
                        let path = &entry["path"];
                        if path["type"] != "path" {
                            return None;
                        }
                        self.add(entry["access"].as_str()?, &path["path"])?;
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn add(&mut self, access: &str, path: &Value) -> Option<()> {
        let path = path.as_str()?;
        let exact = Path::new(path).is_absolute()
            && !Path::new(path)
                .components()
                .any(|part| part == Component::ParentDir)
            && !path.chars().any(char::is_control);
        if !exact {
            return None;
        }
        let list = match access {
            "read" => &mut self.read,
            "write" => &mut self.write,
            _ => return None,
        };
        if !list.iter().any(|known| known == path) {
            list.push(path.to_owned());
        }
        Some(())
    }

    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn paths(&self) -> Vec<String> {
        self.read.iter().chain(&self.write).cloned().collect()
    }

    pub(super) fn leaves(&self, root: &Path) -> bool {
        let Ok(root) = root.canonicalize() else {
            return !self.paths().is_empty();
        };
        self.paths()
            .iter()
            .any(|path| !stays_inside(Path::new(path), &root))
    }

    pub(super) fn opens_hidden(&self) -> bool {
        self.paths()
            .iter()
            .any(|path| crate::agent::is_hidden(Path::new(path)))
    }

    /// The command below a line that names the access. A long command cannot
    /// push that line out of sight.
    pub(super) fn above(&self, command: &str) -> String {
        let network = self.network.then(|| "네트워크 사용".to_owned());
        let read = self.read.iter().map(|path| spelled_out(path) + " 읽기");
        let write = self.write.iter().map(|path| spelled_out(path) + " 쓰기");
        let access: Vec<_> = network.into_iter().chain(read).chain(write).collect();
        if access.is_empty() {
            return command.to_owned();
        }
        format!("이 명령에만 허용: {}\n{command}", access.join(", "))
    }

    /// The same form in which Codex sends it.
    pub(super) fn store(&self) -> Value {
        if self.is_empty() {
            return Value::Null;
        }
        json!({"network":{"enabled":self.network},
            "fileSystem":{"read":self.read,"write":self.write}})
    }
}

fn network(value: &Value) -> Option<bool> {
    let known = value
        .as_object()?
        .iter()
        .all(|(key, value)| key == "enabled" && (value.is_boolean() || value.is_null()));
    known.then(|| value["enabled"] == true)
}

/// The folder in which a provider wants to run a command.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum RunDir {
    Root,
    Other(PathBuf),
    Unknown,
}

impl RunDir {
    pub(super) fn path<'a>(&'a self, root: &'a Path) -> &'a Path {
        match self {
            Self::Other(path) => path,
            Self::Root | Self::Unknown => root,
        }
    }
}

/// Why an answer counts for this one time only. The screen explains each
/// reason in its own words.
#[derive(Debug, PartialEq)]
pub(super) enum Once {
    Joined,
    Local,
    Outside,
    OtherFolder(PathBuf),
    UnknownFolder,
}

impl Once {
    /// None means that exactly this command may be remembered for the room.
    pub(super) fn reason(command: &str, dir: &RunDir, root: &Path) -> Option<Self> {
        match dir {
            RunDir::Other(path) => return Some(Self::OtherFolder(path.clone())),
            RunDir::Unknown => return Some(Self::UnknownFolder),
            RunDir::Root => {}
        }
        let Some(words) = single_command(command) else {
            return Some(Self::Joined);
        };
        if leaves_folder(&words, root) {
            return Some(Self::Outside);
        }
        (opens_browser(command) || is_external(command) || names_secret(command))
            .then_some(Self::Local)
    }

    pub(super) fn describe(&self, card: &mut Value) {
        let reason = match self {
            Self::Joined => return,
            Self::Local => "local-command",
            Self::Outside => "outside",
            Self::UnknownFolder => "cwd-unknown",
            Self::OtherFolder(path) => {
                card["runDir"] = json!(spelled_out(&path.to_string_lossy()));
                "cwd-other"
            }
        };
        card["onceReason"] = json!(reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_plain_command_in_the_folder_can_be_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let once = |command: &str| Once::reason(command, &RunDir::Root, &root);
        for command in [
            "npm install lodash",
            "cargo build --release",
            "./gradlew test",
        ] {
            assert_eq!(once(command), None, "{command}");
        }
        for (command, reason) in [
            ("npm test && git status", Once::Joined),
            ("npm test > log.txt", Once::Joined),
            ("cat ../other/file", Once::Outside),
            ("rm -rf /tmp/x", Once::Outside),
            ("curl localhost", Once::Local),
            ("open index.html", Once::Local),
            ("grep -rn password src", Once::Local),
        ] {
            assert_eq!(once(command), Some(reason), "{command}");
        }
        for (folder, reason) in [
            (RunDir::Unknown, Once::UnknownFolder),
            (
                RunDir::Other(root.join("web")),
                Once::OtherFolder(root.join("web")),
            ),
        ] {
            assert_eq!(Once::reason("npm test", &folder, &root), Some(reason));
        }
    }

    #[test]
    fn only_access_that_a_card_can_show_is_accepted() {
        let path = |path: &str| json!({"type":"path","path":path});
        assert_eq!(Extra::parse(&Value::Null), Some(Extra::default()));
        let full = Extra::parse(&json!({"network":{"enabled":true},"fileSystem":{
            "read":["/a"],"write":["/b"],"entries":[
                {"path":path("/a"),"access":"read"},{"path":path("/c"),"access":"write"}]}}))
        .unwrap();
        assert_eq!(
            full.above("ls"),
            "이 명령에만 허용: 네트워크 사용, /a 읽기, /b 쓰기, /c 쓰기\nls"
        );
        assert_eq!(Extra::parse(&full.store()), Some(full));
        let entry = |path: Value, access: &str| json!({"fileSystem":{"entries":[{"path":path,"access":access}]}});
        for raw in [
            json!(true),
            json!({"network":{"enabled":"yes"}}),
            json!({"network":{"enabled":true,"hosts":["a"]}}),
            json!({"macos":{"automation":true}}),
            json!({"fileSystem":{"write":["relative"]}}),
            json!({"fileSystem":{"write":["/a\n/b"]}}),
            json!({"fileSystem":{"write":["/a/../b"]}}),
            json!({"fileSystem":{"globScanMaxDepth":2}}),
            entry(json!({"type":"glob_pattern","pattern":"/a/**"}), "read"),
            entry(json!({"type":"special","value":{"kind":"root"}}), "write"),
            entry(path("/a"), "deny"),
        ] {
            assert_eq!(Extra::parse(&raw), None, "{raw}");
        }
    }

    #[test]
    fn a_card_spells_out_what_nobody_can_see_in_a_path() {
        let path = "/a/\u{202e}b\u{200b}";
        let extra = Extra::parse(&json!({"fileSystem":{"write":[path]}})).unwrap();
        assert_eq!(
            extra.above("ls"),
            "이 명령에만 허용: /a/\\u{202e}b\\u{200b} 쓰기\nls"
        );
        assert_eq!(extra.store()["fileSystem"]["write"][0], path);
        let mut card = json!({});
        Once::OtherFolder(path.into()).describe(&mut card);
        assert_eq!(card["runDir"], "/a/\\u{202e}b\\u{200b}");
    }

    #[test]
    fn a_folder_of_the_project_is_not_outside_whatever_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let leaves = |path: &Path| {
            let raw = json!({"fileSystem":{"write":[path]}});
            Extra::parse(&raw).unwrap().leaves(&root)
        };
        assert!(!leaves(&root.join("새 폴더 (1)/.git")));
        assert!(leaves(dir.path().parent().unwrap()));
        std::os::unix::fs::symlink("/", root.join("link")).unwrap();
        assert!(leaves(&root.join("link/etc")));
        assert!(!Extra::default().leaves(&root));
    }

    #[test]
    fn a_word_does_not_hide_a_forbidden_command() {
        assert!(!is_forbidden("grep -rn password src"));
        assert!(!is_forbidden("npm test"));
        for command in ["git push origin password", "cat .env", "sudo ls"] {
            assert!(is_forbidden(command), "{command}");
        }
    }
}
