//! Only the two CLIs with dedicated config roots support switching. Removal
//! detaches metadata but leaves the CLI's directory and credentials intact.
//! Only the local installed account manager may attach existing config roots.
use crate::{Result, tools};
use nix::fcntl::{Flock, FlockArg, OFlag};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    active: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dir: Option<PathBuf>,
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
    let base = crate::installed::settings_for(home);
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
        for (provider, id) in &data.active {
            data.find(provider, id).map_err(|_| INVALID)?;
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

fn registry(home: &Path) -> Result<Registry> {
    Ok(root(home, false)?
        .map(|dir| Registry::load(&dir))
        .transpose()?
        .unwrap_or_default())
}

pub fn active() -> Result<Value> {
    Ok(json!(registry(&tools::home()?)?.active))
}

pub fn active_dir(provider: &str) -> Result<(String, Option<PathBuf>)> {
    let home = tools::home()?;
    let registry = registry(&home)?;
    if let Some(id) = registry.active.get(provider) {
        Ok((id.clone(), Some(resolve(&home, provider, id)?)))
    } else {
        Ok((DEFAULT.to_owned(), None))
    }
}

/// The folders of all accounts beside the default ones.
pub(crate) fn folders(home: &Path) -> Result<Vec<PathBuf>> {
    let Registry { codex, claude, .. } = registry(home)?;
    let managed = crate::installed::settings_for(home).join("profiles");
    let all = codex.into_iter().chain(claude);
    let folders = all.map(|p| p.dir.unwrap_or_else(|| managed.join(&p.id)));
    Ok(folders.collect())
}

pub fn account_list() -> Result<Value> {
    account_list_at(&tools::home()?)
}

fn account_list_at(home: &Path) -> Result<Value> {
    let data = registry(home)?;
    let mut list = json!({"anti":{"supported":false,"active":DEFAULT,"profiles":[],
        "reason":"Antigravity CLI(agy)에는 설정 폴더나 프로필을 바꾸는 옵션이 없어 계정을 나눠 둘 수 없습니다."}});
    for (provider, profiles, login) in [
        ("claude", data.claude, "claude auth login"),
        ("codex", data.codex, "codex login"),
    ] {
        let current = data
            .active
            .get(provider)
            .map(String::as_str)
            .unwrap_or(DEFAULT);
        let mut items = vec![
            json!({"id":DEFAULT,"name":"기본","default":true,"active":current == DEFAULT,
            "dir":"","managed":false,"loginCommand":login}),
        ];
        for p in profiles {
            let managed = p.dir.is_none();
            let dir = p.dir.unwrap_or_else(|| {
                crate::installed::settings_for(home)
                    .join("profiles")
                    .join(&p.id)
            });
            let quoted = dir.to_str().ok_or(INVALID)?.replace('\'', "'\\''");
            let command = format!("{}='{quoted}' {login}", variable(provider)?);
            items.push(
                json!({"id":p.id,"name":p.name,"default":false,"active":current == p.id,
                "managed":managed,"dir":dir,"loginCommand":command}),
            );
        }
        list[provider] = json!({"supported":true,"overrides":[],"active":current,"profiles":items});
    }
    Ok(list)
}

// A supplied profile must remain a private, real directory under this user's
// home. Re-check its canonical location before every CLI launch.
fn attached_path(home: &Path, path: &Path) -> Result<PathBuf> {
    let home = home.canonicalize().map_err(|_| INVALID)?;
    let actual = path.canonicalize().map_err(|_| "PROFILE_MISSING")?;
    if actual == home
        || !actual.starts_with(&home)
        || [
            ".ssh",
            ".gnupg",
            ".aws",
            ".kube",
            ".docker",
            "Library",
            ".codex",
            ".claude",
            ".quorum-native",
        ]
        .iter()
        .any(|name| actual.starts_with(home.join(name)))
        || !directory(&actual, false).map_err(|_| "PROFILE_DIR")?
    {
        return Err("PROFILE_DIR");
    }
    Ok(actual)
}

pub fn attach(provider: &str, name: &str, path: &str, forbidden: &[PathBuf]) -> Result<Value> {
    let home = tools::home()?;
    let path = path.trim();
    if path.len() > 1024 || path.chars().any(char::is_control) {
        return Err("PROFILE_DIR");
    }
    let input = path
        .strip_prefix("~/")
        .map(|p| home.join(p))
        .unwrap_or_else(|| PathBuf::from(path));
    if !input.is_absolute() {
        return Err("PROFILE_DIR");
    }
    let actual = attached_path(&home, &input)?;
    if forbidden
        .iter()
        .any(|protected| protected.starts_with(&actual) || actual.starts_with(protected))
    {
        return Err("PROFILE_DIR");
    }
    change(
        &home,
        &json!({"provider":provider,"action":"create","name":name}),
        Some(actual),
    )
}

fn manage(home: &Path, body: &Value) -> Result<Value> {
    change(home, body, None)
}

fn change(home: &Path, body: &Value, existing: Option<PathBuf>) -> Result<Value> {
    let action = body["action"].as_str().ok_or("INVALID_INPUT")?;
    if action == "list" {
        let data = registry(home)?;
        let public = |items: Vec<Profile>| {
            items
                .into_iter()
                .map(|p| json!({"id":p.id,"name":p.name}))
                .collect::<Vec<_>>()
        };
        return Ok(json!({"claude":public(data.claude),"codex":public(data.codex)}));
    }
    let provider = body["provider"].as_str().ok_or("INVALID_INPUT")?;
    variable(provider)?;
    let allowed: &[&str] = match action {
        "create" => &["action", "provider", "name"],
        "rename" => &["action", "provider", "name", "profile"],
        "remove" | "activate" => &["action", "provider", "profile"],
        _ => return Err("INVALID_INPUT"),
    };
    if body.as_object().is_none_or(|fields| {
        fields.len() != allowed.len() || !fields.keys().all(|k| allowed.contains(&k.as_str()))
    }) {
        return Err("INVALID_INPUT");
    }
    let id = body["profile"].as_str();
    if action != "create" && id.is_none_or(|id| id == DEFAULT && action != "activate") {
        return Err("PROFILE_MISSING");
    }
    let dir = root(home, matches!(action, "create" | "activate"))?.ok_or("PROFILE_MISSING")?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW).bits())
        .open(&dir)
        .map_err(|_| INVALID)?;
    let _lock = Flock::lock(file, FlockArg::LockExclusiveNonblock).map_err(|_| "BUSY")?;
    let mut data = Registry::load(&dir)?;
    if let Some(path) = existing.as_ref() {
        if data
            .codex
            .iter()
            .chain(data.claude.iter())
            .any(|p| p.dir.as_ref() == Some(path))
        {
            return Err("PROFILE_DUPLICATE");
        }
    }
    let list = if provider == "codex" {
        &mut data.codex
    } else {
        &mut data.claude
    };
    let index = id
        .filter(|id| *id != DEFAULT)
        .map(|id| {
            list.iter()
                .position(|p| p.id == id)
                .ok_or("PROFILE_MISSING")
        })
        .transpose()?;
    let result = if action == "activate" {
        if let Some(i) = index {
            let id = &list[i].id;
            resolve(home, provider, id)?;
            data.active.insert(provider.to_owned(), id.clone());
            json!({"id":id,"name":list[i].name})
        } else {
            data.active.remove(provider);
            json!({"id":DEFAULT,"name":"기본"})
        }
    } else if action == "remove" {
        if data.active.get(provider).map(String::as_str) == id {
            return Err("PROFILE_ACTIVE");
        }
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
                dir: existing,
            };
            if p.dir.is_none() {
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(dir.join(&p.id))
                    .map_err(|_| INVALID)?;
            }
            let result = json!(p);
            list.push(p);
            result
        }
    };
    let content = serde_json::to_string(&data).map_err(|_| INVALID)?;
    if content.len() > 65536 {
        return Err("PROFILE_LIMIT");
    }
    quorum_files::write(&dir.join("profiles.json"), &content).map_err(|_| INVALID)?;
    Ok(result)
}

fn resolve(home: &Path, provider: &str, id: &str) -> Result<PathBuf> {
    variable(provider)?;
    let dir = root(home, false)?.ok_or("PROFILE_MISSING")?;
    let data = Registry::load(&dir)?;
    let profile = data.find(provider, id)?;
    if let Some(path) = &profile.dir {
        return attached_path(home, path).and_then(|actual| {
            if &actual == path {
                Ok(actual)
            } else {
                Err("PROFILE_DIR")
            }
        });
    }
    let path = dir.join(&profile.id);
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
    fn installed_profile_selection_persists_and_cannot_remove_active_profile() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path();
        let work = add(home, "codex", "Work").unwrap();
        let id = work["id"].as_str().unwrap();
        let select = |id: &str| {
            manage(
                home,
                &json!({"action":"activate","provider":"codex","profile":id}),
            )
        };
        select(id).unwrap();
        let list = account_list_at(home).unwrap();
        assert_eq!(list["codex"]["active"], id);
        assert_eq!(list["codex"]["profiles"][0]["active"], false);
        let current = &list["codex"]["profiles"][1];
        assert_eq!(current["active"], true);
        assert_eq!(current["managed"], true);
        assert!(
            current["loginCommand"]
                .as_str()
                .unwrap()
                .ends_with("' codex login")
        );
        assert_eq!(list["claude"]["active"], "default");
        assert_eq!(list["anti"]["supported"], false);
        let remove = json!({"action":"remove","provider":"codex","profile":id});
        assert_eq!(manage(home, &remove), Err("PROFILE_ACTIVE"));
        select(DEFAULT).unwrap();
        manage(home, &remove).unwrap();
        assert_eq!(account_list_at(home).unwrap()["codex"]["active"], DEFAULT);
    }

    #[test]
    fn attached_config_is_confined_revalidated_and_detached_without_deleting() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().canonicalize().unwrap();
        let safe = home.join("team's config");
        let protected = home.join(".ssh");
        for path in [&safe, &protected] {
            fs::DirBuilder::new().mode(0o700).create(path).unwrap();
        }
        assert_eq!(attached_path(&home, &protected), Err("PROFILE_DIR"));
        assert_eq!(attached_path(&home, &home), Err("PROFILE_DIR"));
        let path = attached_path(&home, &safe).unwrap();
        let new = json!({"action":"create","provider":"claude","name":"Team"});
        let entry = change(&home, &new, Some(path.clone())).unwrap();
        let id = entry["id"].as_str().unwrap();
        assert_eq!(resolve(&home, "claude", id), Ok(path.clone()));
        let list = account_list_at(&home).unwrap();
        let profile = &list["claude"]["profiles"][1];
        assert_eq!(profile["managed"], false);
        assert!(
            profile["loginCommand"]
                .as_str()
                .unwrap()
                .contains("team'\\''s config")
        );
        assert_eq!(
            change(&home, &new, Some(path.clone())),
            Err("PROFILE_DUPLICATE")
        );
        fs::rename(&path, home.join("original")).unwrap();
        symlink(&protected, &path).unwrap();
        assert_eq!(resolve(&home, "claude", id), Err("PROFILE_DIR"));
        manage(
            &home,
            &json!({"action":"remove","provider":"claude","profile":id}),
        )
        .unwrap();
        assert!(path.is_symlink() && protected.is_dir());
    }

    #[test]
    fn the_folders_of_all_accounts_are_known_and_a_damaged_list_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().canonicalize().unwrap();
        assert_eq!(folders(&home), Ok(vec![]));
        let own = home.join("team");
        fs::DirBuilder::new().mode(0o700).create(&own).unwrap();
        let new = json!({"action":"create","provider":"claude","name":"Team"});
        change(&home, &new, Some(own.clone())).unwrap();
        let made = add(&home, "codex", "Work").unwrap();
        let made = resolve(&home, "codex", made["id"].as_str().unwrap()).unwrap();
        assert_eq!(folders(&home), Ok(vec![made, own]));
        let list = root(&home, false).unwrap().unwrap().join("profiles.json");
        fs::write(list, "{").unwrap();
        assert_eq!(folders(&home), Err(INVALID));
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
