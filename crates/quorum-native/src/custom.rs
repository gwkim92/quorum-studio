//! Explicit, local-only MCP registration. The room stores an opaque key, not
//! the server command. Opening or importing a project never launches a server.
use crate::{Result, tools};
use nix::fcntl::{Flock, FlockArg, OFlag};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(crate) mod http;

const MAX_SERVERS: usize = 32;
const MAX_FILE: u64 = 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Server {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    program: String,
    args: Vec<String>,
    enabled: bool,
    stamp: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Operation {
    List {},
    Save {
        key: Option<String>,
        name: String,
        transport: Option<String>,
        url: Option<String>,
        #[serde(default)]
        program: String,
        #[serde(default)]
        args: Vec<String>,
        enabled: bool,
        confirmed: bool,
    },
    Remove {
        key: String,
    },
    Diagnose {
        key: String,
        confirmed: bool,
    },
}

fn safe_arg(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    !value
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        && !value.contains("${")
        && !lower.starts_with("sk-")
        && ![
            "--api-key",
            "--apikey",
            "--token",
            "--auth",
            "--secret",
            "--password",
            "--cookie",
            "--header",
            "authorization:",
            "bearer ",
            "password=",
            "api_key=",
            "token=",
            "ghp_",
            "github_pat_",
        ]
        .iter()
        .any(|pattern| lower.contains(pattern))
        && !(value.contains("://") && (value.contains('@') || value.contains('?')))
}
impl Server {
    fn validate(&self) -> Result<()> {
        if self.name.len() > 48
            || !self
                .name
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
            || !self
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            || matches!(
                self.name.to_ascii_lowercase().as_str(),
                "quorum" | "cua_repl" | "blender" | "unity"
            )
        {
            return Err("CUSTOM_INPUT");
        }
        if let Some(url) = &self.url {
            if !self.program.is_empty() || !self.args.is_empty() || !http::valid(url) {
                return Err("CUSTOM_URL");
            }
            return Ok(());
        }
        if self.program.len() > 4096
            || !Path::new(&self.program).is_absolute()
            || !safe_arg(&self.program)
            || self.args.len() > 40
            || self.args.iter().any(|a| a.len() > 1024 || !safe_arg(a))
            || self.args.iter().map(String::len).sum::<usize>() > 8192
        {
            return Err("CUSTOM_INPUT");
        }
        Ok(())
    }
    // Include inode, nanosecond times and size for the selected executable
    // and file arguments (such as an interpreter's absolute script path).
    // Never walk a source tree or hash a large executable on the request loop.
    fn fingerprint(&self) -> Result<String> {
        if let Some(url) = &self.url {
            return Ok(format!("{:x}", Sha256::digest(url)));
        }
        let path = Path::new(&self.program);
        if !tools::executable(path) {
            return Err("CUSTOM_INPUT");
        }
        let target = path.canonicalize().map_err(|_| "CUSTOM_INPUT")?;
        let exe = target
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("CUSTOM_INPUT")?;
        if matches!(
            exe,
            "sh" | "bash" | "dash" | "zsh" | "fish" | "ksh" | "env" | "osascript" | "sudo" | "su"
        ) {
            return Err("CUSTOM_INPUT");
        }
        if (matches!(exe, "node" | "nodejs" | "ruby" | "perl") || exe.starts_with("python"))
            && !self
                .args
                .first()
                .is_some_and(|s| Path::new(s).is_absolute() && Path::new(s).is_file())
        {
            return Err("CUSTOM_INPUT");
        }
        let mut hash = Sha256::new();
        for file in
            std::iter::once(path).chain(self.args.iter().map(Path::new).filter(|p| p.is_absolute()))
        {
            if let Ok(m) = file.metadata() {
                if m.is_file() {
                    hash.update(format!(
                        "{}:{}:{}:{}:{}:{}:{};",
                        m.dev(),
                        m.ino(),
                        m.mtime(),
                        m.mtime_nsec(),
                        m.ctime(),
                        m.ctime_nsec(),
                        m.len()
                    ));
                }
            }
        }
        Ok(format!("{:x}", hash.finalize()))
    }
    fn key(&self) -> String {
        let config = json!([self.name, self.program, self.args, self.stamp, self.enabled]);
        format!(
            "custom:{}:{:x}",
            self.id,
            Sha256::digest(config.to_string())
        )
    }
    fn changed(&self) -> bool {
        self.fingerprint().as_ref() != Ok(&self.stamp)
    }
    fn view(&self) -> Value {
        json!({"name":self.name,"program":self.program,"args":self.args,
               "transport":if self.url.is_some() {"http"} else {"stdio"}, "url":self.url,
               "enabled":self.enabled,"key":self.key(),"changed":self.changed()})
    }
}

fn directory() -> Result<PathBuf> {
    Ok(tools::home()?.join(".quorum-native"))
}

fn load(dir: &Path) -> Result<Vec<Server>> {
    match dir.symlink_metadata() {
        Ok(m) if m.is_dir() && m.mode() & 0o077 == 0 => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        _ => return Err("CUSTOM_CONFIG"),
    }
    let data = match quorum_files::read_bounded(&dir.join("mcp.json"), MAX_FILE) {
        Ok(data) => data,
        Err("ENOENT") => return Ok(vec![]),
        Err(_) => return Err("CUSTOM_CONFIG"),
    };
    let servers: Vec<Server> = serde_json::from_str(&data).map_err(|_| "CUSTOM_CONFIG")?;
    if servers.len() > MAX_SERVERS {
        return Err("CUSTOM_CONFIG");
    }
    for (i, s) in servers.iter().enumerate() {
        if s.validate().is_err()
            || Uuid::parse_str(&s.id).is_err()
            || s.stamp.len() != 64
            || servers[..i]
                .iter()
                .any(|prev| prev.id == s.id || prev.name.eq_ignore_ascii_case(&s.name))
        {
            return Err("CUSTOM_CONFIG");
        }
    }
    Ok(servers)
}

#[derive(Debug, PartialEq)]
pub(crate) enum Endpoint {
    Stdio(PathBuf, Vec<String>),
    Http(String),
}

fn resolve_at(dir: &Path, key: &str) -> Result<(String, Endpoint)> {
    let s = load(dir)?
        .into_iter()
        .find(|s| s.key() == key)
        .ok_or("CUSTOM_CHANGED")?;
    if !s.enabled {
        return Err("CUSTOM_DISABLED");
    }
    if s.changed() {
        return Err("CUSTOM_CHANGED");
    }
    let endpoint = match s.url {
        Some(url) => Endpoint::Http(url),
        None => Endpoint::Stdio(s.program.into(), s.args),
    };
    Ok((s.name, endpoint))
}
pub fn resolve(key: &str) -> Result<(String, Endpoint)> {
    resolve_at(&directory()?, key)
}

fn manage(dir: &Path, op: Operation) -> Result<Value> {
    if matches!(op, Operation::List {}) {
        return Ok(json!({"servers":load(dir)?.iter().map(Server::view).collect::<Vec<_>>() }));
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|_| "CUSTOM_CONFIG")?;
    if !dir
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.mode() & 0o077 == 0)
    {
        return Err("CUSTOM_CONFIG");
    }
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(dir.join("mcp.lock"))
        .map_err(|_| "CUSTOM_CONFIG")?;
    let _lock: Flock<File> =
        Flock::lock(file, FlockArg::LockExclusiveNonblock).map_err(|_| "CUSTOM_BUSY")?;
    let mut servers = load(dir)?;
    let index = |key: &str| {
        servers
            .iter()
            .position(|s| s.key() == key)
            .ok_or("CUSTOM_CHANGED")
    };
    let response = match op {
        Operation::Remove { key } => {
            servers.remove(index(&key)?);
            json!({"ok":true})
        }
        Operation::Save {
            key,
            name,
            transport,
            url,
            program,
            args,
            enabled,
            confirmed,
        } => {
            if !confirmed {
                return Err("CUSTOM_CONFIRM");
            }
            match (transport.as_deref().unwrap_or("stdio"), &url) {
                ("stdio", None) | ("http", Some(_)) => (),
                _ => return Err("CUSTOM_URL"),
            }
            let at = key.as_deref().map(index).transpose()?;
            if at.is_none() && servers.len() >= MAX_SERVERS {
                return Err("CUSTOM_LIMIT");
            }
            if servers
                .iter()
                .enumerate()
                .any(|(i, s)| Some(i) != at && s.name.eq_ignore_ascii_case(&name))
            {
                return Err("CUSTOM_EXISTS");
            }
            let id = at
                .map(|i| servers[i].id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let mut server = Server {
                id,
                name,
                url,
                program,
                args,
                enabled,
                stamp: String::new(),
            };
            server.validate()?;
            server.stamp = server.fingerprint()?;
            let key = server.key();
            if let Some(i) = at {
                servers[i] = server
            } else {
                servers.push(server)
            }
            json!({"key":key})
        }
        _ => return Err("CUSTOM_INPUT"),
    };
    let data = serde_json::to_string(&servers).map_err(|_| "CUSTOM_CONFIG")?;
    if data.len() > MAX_FILE as usize {
        return Err("CUSTOM_LIMIT");
    }
    quorum_files::write(&dir.join("mcp.json"), &data).map_err(|_| "CUSTOM_CONFIG")?;
    Ok(response)
}

pub async fn request(input: Value) -> Result<Value> {
    let op: Operation = serde_json::from_value(input).map_err(|_| "CUSTOM_INPUT")?;
    match op {
        Operation::Diagnose { key, confirmed } => {
            if !confirmed {
                return Err("CUSTOM_CONFIRM");
            }
            if !key.starts_with("custom:") {
                return Err("CUSTOM_INPUT");
            }
            static PROBE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
            let _permit = PROBE.try_acquire().map_err(|_| "CUSTOM_BUSY")?;
            tools::diagnose(&key).await
        }
        other => manage(&directory()?, other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::{TempDir, tempdir};

    fn fixture() -> (TempDir, PathBuf, Value) {
        let home = tempdir().unwrap();
        let registry = home.path().join(".quorum-native");
        let path = home.path().join("demo server");
        fs::write(&path, "#!/bin/sh\nexit 4\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let spec = json!({"action":"save","program":path,"args":["--stdio"],"name":"Example-1","enabled":true,"confirmed":true});
        (home, registry, spec)
    }

    fn change(dir: &Path, spec: &Value) -> Result<Value> {
        manage(
            dir,
            serde_json::from_value(spec.clone()).map_err(|_| "CUSTOM_INPUT")?,
        )
    }

    #[test]
    fn selection_stays_bound_to_original_config() {
        let (_home, dir, mut spec) = fixture();
        assert_eq!(
            change(&dir, &json!({"action":"list"})).unwrap()["servers"],
            json!([])
        );
        assert!(!dir.exists());
        let before = change(&dir, &spec).unwrap();
        let key = before["key"].as_str().unwrap();
        assert_eq!(
            fs::metadata(dir.join("mcp.json")).unwrap().mode() & 0o777,
            0o600
        );
        assert_eq!(resolve_at(&dir, key).unwrap().0, "Example-1");
        assert_eq!(change(&dir, &spec), Err("CUSTOM_EXISTS"));
        spec["key"] = json!(key);
        spec["enabled"] = json!(false);
        let disabled = change(&dir, &spec).unwrap();
        assert_eq!(
            resolve_at(&dir, disabled["key"].as_str().unwrap()),
            Err("CUSTOM_DISABLED")
        );
        assert_eq!(resolve_at(&dir, key), Err("CUSTOM_CHANGED"));
        assert_eq!(change(&dir, &spec), Err("CUSTOM_CHANGED"));
        spec["key"] = disabled["key"].clone();
        spec["enabled"] = json!(true);
        spec["args"] = json!(["--another-option"]);
        let updated = change(&dir, &spec).unwrap();
        assert_eq!(resolve_at(&dir, key), Err("CUSTOM_CHANGED"));
        assert!(resolve_at(&dir, updated["key"].as_str().unwrap()).is_ok());
        change(&dir, &json!({"action":"remove","key":updated["key"]})).unwrap();
        assert!(load(&dir).unwrap().is_empty());
        assert!(Path::new(spec["program"].as_str().unwrap()).exists());
    }

    #[test]
    fn executable_and_script_replacements_require_review() {
        let (home, dir, mut spec) = fixture();
        let arg = home.path().join("script");
        fs::write(&arg, "before").unwrap();
        spec["args"] = json!([arg]);
        let old = change(&dir, &spec).unwrap();
        fs::write(&arg, "a different script").unwrap();
        assert_eq!(
            resolve_at(&dir, old["key"].as_str().unwrap()),
            Err("CUSTOM_CHANGED")
        );
        spec["key"] = old["key"].clone();
        let current = change(&dir, &spec).unwrap();
        fs::write(spec["program"].as_str().unwrap(), "#!/bin/sh\nexit 122\n").unwrap();
        assert_eq!(
            resolve_at(&dir, current["key"].as_str().unwrap()),
            Err("CUSTOM_CHANGED")
        );
        let list = change(&dir, &json!({"action":"list"})).unwrap();
        assert_eq!(list["servers"][0]["changed"], true);
    }

    #[test]
    fn validates_inputs_before_registering_commands() {
        let (_home, dir, spec) = fixture();
        for (key, value) in [
            ("name", json!("blender")),
            ("name", json!("cua_repl")),
            ("name", json!("a.b")),
            ("program", json!("relative")),
            ("args", json!(["--token", "private"])),
            ("args", json!(["bad\nargument"])),
            ("env", json!({"SECRET":"hidden"})),
            ("program", json!("/bin/sh")),
            ("args", json!(["${API_KEY}"])),
            ("args", json!(["--api-key=secret"])),
        ] {
            let mut bad = spec.clone();
            bad[key] = value;
            assert_eq!(change(&dir, &bad), Err("CUSTOM_INPUT"));
        }
        let mut draft = spec;
        draft["confirmed"] = json!(false);
        assert_eq!(change(&dir, &draft), Err("CUSTOM_CONFIRM"));
        assert!(load(&dir).unwrap().is_empty());
    }

    #[test]
    fn registry_ignores_project_files_and_rejects_redirects() {
        let (home, dir, spec) = fixture();
        let external = home.path().join("external");
        fs::create_dir(&external).unwrap();
        symlink(&external, &dir).unwrap();
        assert_eq!(change(&dir, &spec), Err("CUSTOM_CONFIG"));
        fs::remove_file(&dir).unwrap();
        let key = change(&dir, &spec).unwrap();
        let file = dir.join("mcp.json");
        let alternate = external.join(".mcp.json");
        fs::rename(&file, &alternate).unwrap();
        symlink(&alternate, &file).unwrap();
        assert_eq!(
            resolve_at(&dir, key["key"].as_str().unwrap()),
            Err("CUSTOM_CONFIG")
        );
    }
}
