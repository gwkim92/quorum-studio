//! The browser can name profiles, never choose paths. Only the two CLIs
//! with dedicated config roots support switching. Removal detaches metadata
//! but leaves the CLI's directory and credentials intact.
use crate::{Result, tools};
use nix::fcntl::{Flock, FlockArg, OFlag};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tokio::process::Command;
use uuid::Uuid;

const INVALID: &str = "PROFILE_STORE";
const LIMIT: usize = 32;
pub const DEFAULT: &str = "default";

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    codex: Vec<Profile>,
    claude: Vec<Profile>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    id: String,
    name: String,
}

fn variable(provider: &str) -> Result<&'static str> {
    match provider {
        "codex" => Ok("CODEX_HOME"),
        "claude" => Ok("CLAUDE_CONFIG_DIR"),
        _ => Err("PROFILE_UNSUPPORTED"),
    }
}

fn name(value: &str) -> Result<&str> {
    let clean = value.trim();
    if clean.is_empty()
        || clean.chars().count() > 32
        || clean == "기본"
        || value
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err("PROFILE_NAME");
    }
    Ok(clean)
}

fn directory(path: &Path, create: bool) -> Result<bool> {
    if create {
        match fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            _ => return Err(INVALID),
        }
    }
    match path.symlink_metadata() {
        Ok(info) if info.is_dir() && info.mode() & 0o077 == 0 => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound && !create => Ok(false),
        _ => Err(INVALID),
    }
}

fn root(home: &Path, create: bool) -> Result<Option<PathBuf>> {
    let base = home.join(".quorum-native");
    let dir = base.join("profiles");
    if directory(&base, create)? && directory(&dir, create)? {
        Ok(Some(dir))
    } else {
        Ok(None)
    }
}

impl Registry {
    fn load(dir: &Path) -> Result<Self> {
        let text = match quorum_files::read_bounded(&dir.join("profiles.json"), 65536) {
            Ok(text) => text,
            Err("ENOENT") => return Ok(Self::default()),
            _ => return Err(INVALID),
        };
        let data: Self = serde_json::from_str(&text).map_err(|_| INVALID)?;
        let mut ids = HashSet::new();
        for list in [&data.codex, &data.claude] {
            if list.len() > LIMIT {
                return Err(INVALID);
            }
            let mut names = HashSet::new();
            for p in list {
                if Uuid::parse_str(&p.id)
                    .map(|id| id.to_string())
                    .ok()
                    .as_ref()
                    != Some(&p.id)
                    || !ids.insert(&p.id)
                    || name(&p.name) != Ok(p.name.as_str())
                    || !names.insert(p.name.to_lowercase())
                {
                    return Err(INVALID);
                }
            }
        }
        Ok(data)
    }
    fn find(&self, provider: &str, id: &str) -> Result<&Profile> {
        let list = match provider {
            "codex" => &self.codex,
            "claude" => &self.claude,
            _ => return Err("PROFILE_UNSUPPORTED"),
        };
        list.iter().find(|p| p.id == id).ok_or("PROFILE_MISSING")
    }
}

pub fn request(body: &Value) -> Result<Value> {
    manage(&tools::home()?, body)
}
fn manage(home: &Path, body: &Value) -> Result<Value> {
    let action = body["action"].as_str().ok_or("INVALID_INPUT")?;
    if action == "list" {
        let data = root(home, false)?
            .map(|dir| Registry::load(&dir))
            .transpose()?
            .unwrap_or_default();
        return Ok(json!(data));
    }
    let provider = body["provider"].as_str().ok_or("INVALID_INPUT")?;
    variable(provider)?;
    let allowed: &[&str] = match action {
        "create" => &["action", "provider", "name"],
        "rename" => &["action", "provider", "name", "profile"],
        "remove" => &["action", "provider", "profile"],
        _ => return Err("INVALID_INPUT"),
    };
    if body.as_object().is_none_or(|fields| {
        fields.len() != allowed.len() || !fields.keys().all(|k| allowed.contains(&k.as_str()))
    }) {
        return Err("INVALID_INPUT");
    }
    let id = body["profile"].as_str();
    if action != "create" && id.is_none_or(|id| id == DEFAULT) {
        return Err("PROFILE_MISSING");
    }
    let dir = root(home, action == "create")?.ok_or("PROFILE_MISSING")?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW).bits())
        .open(&dir)
        .map_err(|_| INVALID)?;
    let _lock = Flock::lock(file, FlockArg::LockExclusiveNonblock).map_err(|_| "BUSY")?;
    let mut data = Registry::load(&dir)?;
    let list = if provider == "codex" {
        &mut data.codex
    } else {
        &mut data.claude
    };
    let index = id
        .map(|id| {
            list.iter()
                .position(|p| p.id == id)
                .ok_or("PROFILE_MISSING")
        })
        .transpose()?;
    let result = if action == "remove" {
        list.remove(index.ok_or("PROFILE_MISSING")?);
        json!({"ok":true})
    } else {
        let clean = name(body["name"].as_str().ok_or("PROFILE_NAME")?)?.to_string();
        if list
            .iter()
            .any(|p| Some(p.id.as_str()) != id && p.name.to_lowercase() == clean.to_lowercase())
        {
            return Err("PROFILE_DUPLICATE");
        }
        if let Some(i) = index {
            list[i].name = clean;
            json!(list[i])
        } else {
            if list.len() >= LIMIT {
                return Err("PROFILE_LIMIT");
            }
            let p = Profile {
                id: Uuid::new_v4().to_string(),
                name: clean,
            };
            fs::DirBuilder::new()
                .mode(0o700)
                .create(dir.join(&p.id))
                .map_err(|_| INVALID)?;
            let result = json!(p);
            list.push(p);
            result
        }
    };
    let content = serde_json::to_string(&data).map_err(|_| INVALID)?;
    quorum_files::write(&dir.join("profiles.json"), &content).map_err(|_| INVALID)?;
    Ok(result)
}

fn resolve(home: &Path, provider: &str, id: &str) -> Result<PathBuf> {
    variable(provider)?;
    let dir = root(home, false)?.ok_or("PROFILE_MISSING")?;
    let data = Registry::load(&dir)?;
    let path = dir.join(&data.find(provider, id)?.id);
    if !directory(&path, false)? {
        return Err("PROFILE_MISSING");
    }
    Ok(path)
}

pub fn validate(selection: &Value) -> Result<Value> {
    if selection.is_null() {
        return Ok(json!({}));
    }
    let map = selection.as_object().ok_or("INVALID_INPUT")?;
    let mut result = json!({});
    for (provider, id) in map {
        variable(provider)?;
        let id = id.as_str().ok_or("INVALID_INPUT")?;
        if id != DEFAULT {
            resolve(&tools::home()?, provider, id)?;
            result[provider] = json!(id);
        }
    }
    Ok(result)
}

pub fn apply(provider: &str, profile: Option<&str>, cmd: &mut Command) -> Result<()> {
    if let Some(id) = profile.filter(|id| *id != DEFAULT) {
        let dir = resolve(&tools::home()?, provider, id)?;
        configure(cmd, provider, &dir)?;
    }
    Ok(())
}

// A named login must not quietly use the default profile's API key.
// Leave the parent process and all default-profile launches untouched.
fn configure(cmd: &mut Command, provider: &str, dir: &Path) -> Result<()> {
    cmd.env(variable(provider)?, dir);
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
    ] {
        cmd.env_remove(key);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn add(home: &Path, provider: &str, name: &str) -> Result<Value> {
        manage(
            home,
            &json!({"action":"create","provider":provider,"name":name}),
        )
    }

    #[test]
    fn profiles_are_private_cross_provider_safe_and_detached_without_deleting_auth() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        assert_eq!(
            manage(home, &json!({"action":"list"})).unwrap(),
            json!({"codex":[],"claude":[]})
        );
        let work = add(home, "codex", "  Work  ").unwrap();
        let id = work["id"].as_str().unwrap();
        assert_eq!(work["name"], "Work");
        assert_eq!(add(home, "codex", "work"), Err("PROFILE_DUPLICATE"));
        let second = add(home, "claude", "Work").unwrap();
        assert_ne!(second["id"], work["id"]);
        let dir = resolve(home, "codex", id).unwrap();
        assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
        assert_eq!(resolve(home, "claude", id), Err("PROFILE_MISSING"));
        fs::write(dir.join("auth.json"), "sample").unwrap();
        let edited = manage(
            home,
            &json!({"action":"rename","provider":"codex","profile":id,"name":"개인"}),
        )
        .unwrap();
        assert_eq!(edited, json!({"id":id,"name":"개인"}));
        let listing = manage(home, &json!({"action":"list"})).unwrap();
        assert_eq!(listing, json!({"codex":[edited],"claude":[second]}));
        manage(
            home,
            &json!({"action":"remove","provider":"codex","profile":id}),
        )
        .unwrap();
        assert_eq!(resolve(home, "codex", id), Err("PROFILE_MISSING"));
        assert_eq!(fs::read_to_string(dir.join("auth.json")).unwrap(), "sample");
        assert_eq!(
            manage(
                home,
                &json!({"action":"remove","provider":"codex","profile":"default"})
            ),
            Err("PROFILE_MISSING")
        );
    }

    #[test]
    fn only_config_directories_generated_by_the_server_can_be_selected() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        for invalid in [
            "기본",
            "\n",
            " \t",
            "bad\nname",
            "\u{202e}abc",
            &"a".repeat(33),
        ] {
            assert_eq!(add(home, "codex", invalid), Err("PROFILE_NAME"));
        }
        assert_eq!(add(home, "anti", "demo"), Err("PROFILE_UNSUPPORTED"));
        assert_eq!(
            manage(
                home,
                &json!({"action":"create","provider":"codex","name":"Work","dir":"/tmp"})
            ),
            Err("INVALID_INPUT")
        );
        assert_eq!(
            resolve(home, "codex", "../../outside"),
            Err("PROFILE_MISSING")
        );
        let p = add(home, "claude", "Work").unwrap();
        let id = p["id"].as_str().unwrap();
        let path = resolve(home, "claude", id).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(resolve(home, "claude", id), Err(INVALID));
        fs::remove_dir(&path).unwrap();
        symlink(home, &path).unwrap();
        assert_eq!(resolve(home, "claude", id), Err(INVALID));
        let file = path.parent().unwrap().join("profiles.json");
        let data = r#"{"codex":[{"id":"../../outside","name":"Work"}],"claude":[]}"#;
        fs::write(&file, data).unwrap();
        assert_eq!(add(home, "codex", "Next"), Err(INVALID));
        assert_eq!(fs::read_to_string(file).unwrap(), data);
    }

    #[test]
    fn named_profiles_override_only_the_child_environment() {
        let mut cmd = Command::new("unused");
        cmd.env("ANTHROPIC_AUTH_TOKEN", "fixture");
        let dir = Path::new("/test/config");
        configure(&mut cmd, "claude", dir).unwrap();
        let env = cmd
            .as_std()
            .get_envs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(
            env[std::ffi::OsStr::new("CLAUDE_CONFIG_DIR")],
            Some(dir.as_os_str())
        );
        assert_eq!(env[std::ffi::OsStr::new("ANTHROPIC_AUTH_TOKEN")], None);
        assert!(!env.contains_key(std::ffi::OsStr::new("CODEX_HOME")));
        let mut default = Command::new("unused");
        apply("claude", Some(DEFAULT), &mut default).unwrap();
        assert_eq!(default.as_std().get_envs().count(), 0);
        assert_eq!(validate(&json!(null)), Ok(json!({})));
        assert_eq!(validate(&json!({"claude":"default"})), Ok(json!({})));
        assert_eq!(validate(&json!({"anti":"id"})), Err("PROFILE_UNSUPPORTED"));
        assert_eq!(validate(&json!({"codex":42})), Err("INVALID_INPUT"));
    }
}
