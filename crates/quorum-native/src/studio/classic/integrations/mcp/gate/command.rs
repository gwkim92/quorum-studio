//! What a command would touch, as far as its text tells. Only a command that
//! is plainly one program inside the working folder can be remembered.
use crate::terminal::{denied_agent_command, leaves_folder, only_names_secrets, single_command};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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

/// The folder in which a provider wants to run a command.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum RunDir {
    Root,
    Other(PathBuf),
    Unknown,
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
                card["runDir"] = json!(path);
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
    fn a_word_does_not_hide_a_forbidden_command() {
        assert!(!is_forbidden("grep -rn password src"));
        assert!(!is_forbidden("npm test"));
        for command in ["git push origin password", "cat .env", "sudo ls"] {
            assert!(is_forbidden(command), "{command}");
        }
    }
}
