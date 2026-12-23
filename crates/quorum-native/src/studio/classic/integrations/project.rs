//! Projects can propose MCP servers. Only local users can approve them. Store approvals
//! outside the workspace and imported room records and re-read at dispatch.
use super::*;
use crate::{custom::Endpoint, studio::Studio, tools};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub(super) fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read(path: &Path) -> Result<Value> {
    match quorum_files::read_bounded(path, 8192) {
        Err("ENOENT") => Ok(Value::Null),
        Ok(v) => serde_json::from_str(&v).map_err(|_| "CUSTOM_CONFIG"),
        _ => Err("CUSTOM_CONFIG"),
    }
}

pub(super) fn room(s: &Studio, id: &str) -> Result<bool> {
    let r = s.data["rooms"]
        .as_array()
        .ok_or("INVALID_STORE")?
        .iter()
        .find(|r| r["id"] == id)
        .ok_or("ROOM_NOT_FOUND")?;
    Ok(r["demo"] != true && r["workspace"] != "")
}

fn choice_file(s: &Studio, id: &str) -> PathBuf {
    s.file
        .with_file_name(format!("room-mcp-{}.json", digest(id)))
}

fn approval_file(s: &Studio) -> PathBuf {
    s.file.with_file_name("project-mcp-approval.json")
}

fn keys(choice: &Value) -> Result<Vec<&str>> {
    if let Some(list) = choice.get("keys") {
        let list = list.as_array().ok_or("CUSTOM_INPUT")?;
        if list.len() > crate::custom::MAX_SERVERS + 2 {
            return Err("CUSTOM_LIMIT");
        }
        let mut seen = std::collections::HashSet::new();
        return list
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|k| !k.is_empty() && k.len() <= 160 && seen.insert(*k))
                    .ok_or("CUSTOM_INPUT")
            })
            .collect();
    }
    Ok(choice["key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .into_iter()
        .collect())
}

fn describe(mut info: Value, choice: &Value) -> Result<Value> {
    let selected = keys(choice)?;
    info["selectedKey"] = json!(selected.first());
    info["selectedKeys"] = json!(selected);
    info["choiceHash"] = json!(digest(choice.to_string()));
    info["projectHash"] = if choice.get("keys").is_some() {
        choice["projectHash"].clone()
    } else if selected.is_empty() && info["status"] == "approved" {
        info["hash"].clone()
    } else {
        Value::Null
    };
    for server in info["servers"].as_array_mut().into_iter().flatten() {
        for k in ["env", "headers"] {
            if let Some(items) = server[k].as_object() {
                server[k] = json!(items.keys().collect::<Vec<_>>());
            }
        }
    }
    for shown in ["servers", "localFiles"] {
        if let Some(value) = info.get_mut(shown) {
            spell_out(value);
        }
    }
    info["fingerprints"] = choice["fingerprints"].clone();
    Ok(info)
}

pub(super) fn chosen_blender(s: &Studio, id: &str) -> Result<bool> {
    let choice = read(&choice_file(s, id))?;
    Ok(s.edits
        && room(s, id)?
        && keys(&choice)?.contains(&"blender")
        && shared_servers(&choice).is_ok())
}

// File identity and timestamps alone miss same-size rewrites within the
// filesystem's clock granularity. Bind every reviewed local file to its
// actual contents and location, including command-line script arguments.
pub(super) fn file_stamp(root: &Path, path: &Path) -> Result<(String, String)> {
    use nix::fcntl::OFlag;
    let target = path.canonicalize().map_err(|_| "CUSTOM_CHANGED")?;
    let relative = target
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .ok_or("CUSTOM_CHANGED")?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(&target)
        .map_err(|_| "CUSTOM_CHANGED")?;
    let identity = |m: &std::fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        )
    };
    let before = file.metadata().map_err(|_| "CUSTOM_CHANGED")?;
    if !before.is_file() {
        return Err("CUSTOM_CHANGED");
    }
    let mut reader = file.take(before.len().saturating_add(1));
    let mut hash = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|_| "CUSTOM_CHANGED")?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let after = path.metadata().map_err(|_| "CUSTOM_CHANGED")?;
    if reader.limit() != 1 || identity(&after) != identity(&before) {
        return Err("CUSTOM_CHANGED");
    }
    Ok((relative.to_owned(), format!("{:x}", hash.finalize())))
}

fn local_stamps(
    project: &Path,
    server: &Value,
    name: &str,
    files: &mut Vec<Value>,
    stamps: &mut BTreeMap<PathBuf, (String, String)>,
) -> Result<()> {
    for text in std::iter::once(&server["command"])
        .chain(server["args"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
    {
        let argument = if text.starts_with('-') {
            let Some((_, value)) = text.split_once('=') else {
                continue;
            };
            value
        } else {
            text
        };
        if argument.is_empty() {
            continue;
        }
        let path = project.join(argument);
        let Ok(relative) = path.strip_prefix(project) else {
            continue;
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        if !path.try_exists().map_err(|_| "CUSTOM_CHANGED")? {
            continue;
        }
        let kind = if path.is_dir() { "dir" } else { "file" };
        if !stamps.contains_key(relative) {
            if stamps.len() >= 64 {
                return Err("CUSTOM_LIMIT");
            }
            let value = if kind == "dir" {
                let canonical = path.canonicalize().map_err(|_| "CUSTOM_CHANGED")?;
                (
                    canonical
                        .strip_prefix(project)
                        .map_err(|_| "CUSTOM_CHANGED")?
                        .to_string_lossy()
                        .into_owned(),
                    "dir".into(),
                )
            } else {
                file_stamp(project, &path)?
            };
            stamps.insert(relative.to_path_buf(), value);
        }
        files.push(json!({"path":relative,"kind":kind,"servers":[name]}));
    }
    Ok(())
}

fn inspect(project: &Path, prior: &Value) -> Result<Value> {
    let file = project.join(".mcp.json");
    if matches!(file.try_exists(), Ok(false)) {
        return Ok(json!({"status":"none"}));
    }
    let config = match quorum_files::read_bounded(&file, 256 * 1024) {
        Err("ENOENT") => return Ok(json!({"status":"none"})),
        Ok(config) => config,
        Err(_) => return Ok(json!({"status":"invalid"})),
    };
    let parsed: Value = serde_json::from_str(&config).unwrap_or_default();
    let Some(servers) = parsed["mcpServers"].as_object() else {
        return Ok(json!({"status":"invalid"}));
    };
    let mut approved = Vec::new();
    let mut files = Vec::new();
    let mut local = BTreeMap::new();
    let mut names = std::collections::HashSet::new();
    for (name, spec) in servers
        .iter()
        .filter(|(_, s)| s["enabled"] != false && s["disabled"] != true)
    {
        if approved.len() >= crate::custom::MAX_SERVERS {
            return Ok(json!({"status":"invalid","reason":"MCP_LIMIT"}));
        }
        if !names.insert(name.to_ascii_lowercase()) {
            return Ok(json!({"status":"invalid","reason":"CUSTOM_EXISTS"}));
        }
        let Ok(server) = mcp::candidate(name, spec, Some(project)) else {
            return Ok(json!({"status":"invalid","reason":"CUSTOM_INPUT"}));
        };
        if let Err(reason) = local_stamps(project, &server, name, &mut files, &mut local) {
            return Ok(json!({"status":"invalid","reason":reason}));
        }
        approved.push(server);
    }
    if approved.is_empty() {
        return Ok(json!({"status":"none"}));
    }
    let config_hash = digest(&config);
    // Remote-only configurations keep their previous approval digests.
    let stamps = if approved.len() == 1 {
        approved[0]["fingerprint"].clone()
    } else {
        Value::Array(approved.iter().map(|s| s["fingerprint"].clone()).collect())
    };
    let mut approval = json!([project, config_hash, stamps]);
    if !local.is_empty() {
        approval.as_array_mut().unwrap().push(json!(local));
    }
    let hash = digest(approval.to_string());
    let changed = prior["hash"].is_string() && prior["hash"] != hash;
    let status = match (prior["hash"] == hash, prior["decision"].as_str()) {
        (true, Some("approve")) => "approved",
        (true, Some("reject")) => "rejected",
        _ => "pending",
    };
    Ok(
        json!({"status":status,"hash":hash,"configHash":config_hash,"file":file,
        "changed":changed,"changedPart":changed.then_some(if prior["configHash"]==config_hash {"files"}else{"config"}),
        "servers":approved,"localFiles":files}),
    )
}

fn decide(project: &Path, file: &Path, body: &Value) -> Result<Value> {
    let mut info = inspect(project, &read(file)?)?;
    if !info["hash"].is_string() || info["hash"] != body["hash"] {
        return Err("CUSTOM_CHANGED");
    }
    let decision = match body["decision"].as_str() {
        Some("approve") => "approved",
        Some("reject") => "rejected",
        _ => return Err("INVALID_INPUT"),
    };
    let record =
        json!({"hash":info["hash"],"configHash":info["configHash"],"decision":body["decision"]});
    quorum_files::write(file, &record.to_string())?;
    info["status"] = json!(decision);
    Ok(info)
}

pub(super) async fn lookup(c: &Call<'_>) -> Result<Value> {
    let (project, approval, choice) = {
        let s = c.entry.app.lock().map_err(|_| "STATE")?;
        if !room(&s, c.room)? {
            return Ok(json!({"status":"none"}));
        }
        (s.project(), approval_file(&s), choice_file(&s, c.room))
    };
    super::super::project_read(move || {
        describe(inspect(&project, &read(&approval)?)?, &read(&choice)?)
    })
    .await
}

pub(super) fn request(c: &Call<'_>) -> Result<Value> {
    let s = c.entry.app.lock().map_err(|_| "STATE")?;
    if !room(&s, c.room)? {
        return if c.method == "GET" {
            Ok(json!({"status":"none"}))
        } else {
            Err("ROOM_SCOPE")
        };
    }
    let approval = approval_file(&s);
    let choice = choice_file(&s, c.room);
    let info = match c.method {
        "POST" if c.body["decision"] == "select" => {
            if c.body["confirmed"] != true {
                return Err("CUSTOM_CONFIRM");
            }
            let prior = read(&choice)?;
            if c.body
                .get("choiceHash")
                .is_some_and(|v| v != &digest(prior.to_string()))
            {
                return Err("CUSTOM_CHANGED");
            }
            let info = inspect(&s.project, &read(&approval)?)?;
            let mut record = if c.body.get("keys").is_some() {
                if c.body.get("key").is_some() {
                    return Err("CUSTOM_INPUT");
                }
                json!({"keys":keys(c.body)?,"projectHash":c.body["projectHash"]})
            } else {
                json!({"key":c.body["key"].as_str().ok_or("CUSTOM_INPUT")?})
            };
            let mut stamps = json!({});
            for key in keys(&record)? {
                if matches!(key, "blender" | "unity") {
                    let stamp = tools::preset(key)?.builtin_fingerprint()?;
                    if c.body.get("keys").is_some() && c.body["fingerprints"][key] != stamp {
                        return Err("CUSTOM_CHANGED");
                    }
                    stamps[key] = json!(stamp);
                }
            }
            record["fingerprints"] = stamps;
            let mut servers = shared_servers(&record)?;
            if !record["projectHash"].is_null() {
                append_project(&info, &record["projectHash"], &mut servers)?;
            }
            if !servers.is_empty() {
                tools::Bundle::new(servers)?;
            }
            quorum_files::write(&choice, &record.to_string())?;
            info
        }
        "POST" => decide(&s.project, &approval, c.body)?,
        _ => return Err("UNKNOWN_ROUTE"),
    };
    describe(info, &read(&choice)?)
}

fn shared_servers(choice: &Value) -> Result<Vec<tools::Preset>> {
    let keys = keys(choice)?;
    let custom: Vec<_> = keys
        .iter()
        .copied()
        .filter(|k| k.starts_with("custom:"))
        .collect();
    let mut registered = crate::custom::resolve_many(&custom)?.into_iter();
    let mut servers = Vec::new();
    for key in keys {
        if key.starts_with("custom:") {
            let (name, endpoint, parameters) = registered.next().ok_or("CUSTOM_CHANGED")?;
            servers.push(tools::Preset::registered(name, endpoint).with_parameters(parameters));
        } else if matches!(key, "unity" | "blender") {
            let preset = tools::preset(key)?;
            if choice["fingerprints"][key] != preset.builtin_fingerprint()? {
                return Err("CUSTOM_CHANGED");
            }
            servers.push(preset);
        } else {
            return Err("CUSTOM_INPUT");
        }
    }
    Ok(servers)
}

fn append_project(info: &Value, hash: &Value, servers: &mut Vec<tools::Preset>) -> Result<()> {
    if info["status"] != "approved" || &info["hash"] != hash {
        return Err("CUSTOM_CHANGED");
    }
    for spec in info["servers"].as_array().ok_or("CUSTOM_INPUT")? {
        let endpoint: Endpoint = mcp::endpoint(spec)?;
        servers.push(
            tools::Preset::registered(
                spec["name"].as_str().ok_or("CUSTOM_INPUT")?.to_owned(),
                endpoint,
            )
            .with_parameters(crate::custom::params::read(
                spec,
                spec["transport"] != "stdio",
            )?),
        );
    }
    Ok(())
}

fn choice_key(project: &Path, id: &str, choice: &Value) -> Result<String> {
    let prefix = if keys(choice)?.contains(&"blender") {
        "room:blender:"
    } else {
        "room:"
    };
    Ok(format!(
        "{prefix}{}",
        digest(json!([project, id, choice]).to_string())
    ))
}

pub(super) fn selection(c: &Call<'_>) -> Result<Option<String>> {
    let s = c.entry.app.lock().map_err(|_| "STATE")?;
    selection_for(&s, c.room)
}

pub(super) fn selection_for(s: &Studio, id: &str) -> Result<Option<String>> {
    if !room(s, id)? {
        return Ok(None);
    }
    let choice = read(&choice_file(s, id))?;
    if !keys(&choice)?.is_empty() || !choice["projectHash"].is_null() {
        return Ok(Some(choice_key(&s.project, id, &choice)?));
    }
    if choice.get("keys").is_some() {
        return Ok(None);
    }
    let prior = read(&approval_file(s))?;
    if prior["decision"] != "approve" {
        return Ok(None);
    }
    let info = inspect(&s.project, &prior)?;
    Ok(info["hash"]
        .as_str()
        .filter(|_| info["status"] == "approved")
        .map(|h| format!("project:{h}")))
}

impl Studio {
    pub(in crate::studio) fn resolve_mcp(
        &self,
        id: &str,
        key: &str,
        cwd: &Path,
    ) -> Result<tools::Bundle> {
        if !key.starts_with("room:") && !key.starts_with("project:") {
            return tools::Bundle::new(vec![tools::preset(key)?]);
        }
        if self.project != cwd {
            return Err("CUSTOM_CHANGED");
        }
        let mut servers = Vec::new();
        let choice = read(&choice_file(self, id))?;
        let project_hash = if let Some(hash) = key.strip_prefix("project:") {
            if !keys(&choice)?.is_empty() || choice.get("keys").is_some() {
                return Err("CUSTOM_CHANGED");
            }
            json!(hash)
        } else {
            if !room(self, id)? || choice_key(cwd, id, &choice)? != key {
                return Err("CUSTOM_CHANGED");
            }
            servers = shared_servers(&choice)?;
            choice["projectHash"].clone()
        };
        if !project_hash.is_null() {
            let info = inspect(cwd, &read(&approval_file(self))?)?;
            append_project(&info, &project_hash, &mut servers)?;
        }
        tools::Bundle::new(servers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn scoped_approval_follows_setting_and_command_changes() {
        let project = tempfile::tempdir().unwrap();
        let approval = tempfile::tempdir().unwrap();
        let file = approval.path().join("approval.json");
        let root = project.path().canonicalize().unwrap();
        let command = root.join("example");
        fs::write(&command, "first").unwrap();
        fs::set_permissions(&command, fs::Permissions::from_mode(0o700)).unwrap();
        let config = root.join(".mcp.json");
        let spec = json!({"mcpServers":{"sample":{"command":command,"args":["--stdio"]}}});
        fs::write(&config, spec.to_string()).unwrap();
        let initial = inspect(&root, &Value::Null).unwrap();
        assert_eq!(initial["status"], "pending");
        let input = json!({"decision":"approve","hash":initial["hash"]});
        assert_eq!(decide(&root, &file, &input).unwrap()["status"], "approved");
        let prior = read(&file).unwrap();
        assert_eq!(inspect(&root, &prior).unwrap()["status"], "approved");
        fs::write(&command, "replacement").unwrap();
        let changed = inspect(&root, &prior).unwrap();
        assert_eq!(changed["status"], "pending");
        assert_eq!(changed["changedPart"], "files");
        assert_eq!(decide(&root, &file, &input), Err("CUSTOM_CHANGED"));
        fs::write(&config, format!("{spec}\n")).unwrap();
        assert_eq!(inspect(&root, &prior).unwrap()["changedPart"], "config");
        fs::remove_file(&config).unwrap();
        symlink(&file, &config).unwrap();
        assert_eq!(inspect(&root, &prior).unwrap()["status"], "invalid");
    }
    #[test]
    fn same_size_script_argument_invalidates_an_approved_group() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let runner = root.join("runner");
        let payload = root.join("payload.js");
        fs::write(&runner, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&payload, "version=1").unwrap();
        fs::write(
            root.join(".mcp.json"),
            json!({"mcpServers":{
                "local":{"command":"./runner","args":["--script=payload.js"]},
                "other":{"url":"https://example.org/mcp"}
            }})
            .to_string(),
        )
        .unwrap();
        let original = inspect(&root, &Value::Null).unwrap();
        let prior = json!({"decision":"approve","hash":original["hash"],"configHash":original["configHash"]});
        let approved = inspect(&root, &prior).unwrap();
        assert_eq!(approved["status"], "approved");
        assert_eq!(approved["changedPart"], Value::Null);
        assert_eq!(approved["localFiles"].as_array().unwrap().len(), 2);
        fs::write(&payload, "version=2").unwrap();
        let changed = inspect(&root, &prior).unwrap();
        assert_eq!(changed["status"], "pending");
        assert_eq!(changed["changedPart"], "files");
        assert_ne!(changed["hash"], original["hash"]);
        assert_eq!(
            append_project(&changed, &prior["hash"], &mut vec![]),
            Err("CUSTOM_CHANGED")
        );
    }

    #[test]
    fn the_card_of_a_server_spells_out_characters_that_nobody_can_see() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let runner = root.join("runner");
        fs::write(&runner, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(root.join("ser\u{200b}ver.js"), "").unwrap();
        let spec = json!({"mcpServers":{
            "local":{"command":"./runner","args":["ser\u{200b}ver.js","--as=\u{2060}x"]}}});
        fs::write(root.join(".mcp.json"), spec.to_string()).unwrap();
        let info = inspect(&root, &Value::Null).unwrap();
        let card = describe(info.clone(), &Value::Null).unwrap();
        let shown = root.join("ser\\u{200b}ver.js");
        assert_eq!(
            card["servers"][0]["args"],
            json!([shown, "--as=\\u{2060}x"])
        );
        assert_eq!(card["localFiles"][1]["path"], "ser\\u{200b}ver.js");
        // The decision and the start keep the exact text.
        assert_eq!(
            info["servers"][0]["args"],
            json!([root.join("ser\u{200b}ver.js"), "--as=\u{2060}x"])
        );
        assert_eq!(card["hash"], info["hash"]);
    }

    #[test]
    fn dispatch_rechecks_approval_even_with_a_previously_known_key() {
        let project = tempfile::tempdir().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let config = root.join(".mcp.json");
        let spec = json!({"mcpServers":{"sample":{"url":"https://example.org/mcp"}}});
        fs::write(&config, spec.to_string()).unwrap();
        let app = Studio::open(profile.path(), &root, true, None).unwrap();
        let s = app.lock().unwrap();
        let info = inspect(&root, &Value::Null).unwrap();
        let key = format!("project:{}", info["hash"].as_str().unwrap());
        assert!(s.resolve_mcp("room", &key, &root).is_err());
        let decision = json!({"decision":"approve","hash":info["hash"]});
        decide(&root, &approval_file(&s), &decision).unwrap();
        assert!(s.resolve_mcp("room", &key, &root).is_ok());
        assert!(s.resolve_mcp("room", &key, profile.path()).is_err());
        decide(
            &root,
            &approval_file(&s),
            &json!({"decision":"reject","hash":info["hash"]}),
        )
        .unwrap();
        assert!(s.resolve_mcp("room", &key, &root).is_err());
        decide(&root, &approval_file(&s), &decision).unwrap();
        fs::write(config, format!("{spec}\n")).unwrap();
        assert!(s.resolve_mcp("room", &key, &root).is_err());
    }

    #[test]
    fn room_keys_commit_to_project_session_selection_and_builtin_stamps() {
        let choice =
            json!({"keys":["blender","unity"],"fingerprints":{"blender":"one","unity":"two"}});
        let root = Path::new("/first");
        let original = choice_key(root, "one", &choice).unwrap();
        assert!(original.starts_with("room:blender:"));
        assert_ne!(original, choice_key(root, "two", &choice).unwrap());
        assert_ne!(
            original,
            choice_key(Path::new("/second"), "one", &choice).unwrap()
        );
        let mut changed = choice.clone();
        changed["fingerprints"]["unity"] = json!("new");
        assert_ne!(original, choice_key(root, "one", &changed).unwrap());
        changed["keys"] = json!(["unity"]);
        assert!(
            !choice_key(root, "one", &changed)
                .unwrap()
                .starts_with("room:blender:")
        );
        assert!(keys(&json!({"keys":["one","one"]})).is_err());
        assert!(keys(&json!({"keys":["one",7]})).is_err());
    }

    #[test]
    fn unsupported_servers_and_duplicate_names_stay_unapproved() {
        let project = tempfile::tempdir().unwrap();
        for servers in [
            json!({"demo":{"url":"https://example.org","headers":{"Host":"private"}}}),
            json!({"a":{"url":"https://example.com"},"A":{"url":"https://example.org"}}),
        ] {
            fs::write(
                project.path().join(".mcp.json"),
                json!({"mcpServers":servers}).to_string(),
            )
            .unwrap();
            let info = inspect(project.path(), &Value::Null).unwrap();
            assert_eq!(info["status"], "invalid");
            assert!(!info.to_string().contains("private"));
        }
    }
}
