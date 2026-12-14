//! Discovery is advisory only. Import reads the files again and verifies
//! the exact reviewed candidates. Unrepresentable credentials, commands
//! and metadata are skipped, never passed to the agent or browser.
use super::*;

pub(super) fn list(home: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let mut names = HashSet::new();
    for (source, relative) in [
        ("antigravity", ".gemini/config/mcp_config.json"),
        ("claude", ".claude.json"),
        ("codex", ".codex/config.toml"),
    ] {
        let Ok(text) = quorum_files::read_bounded(&home.join(relative), 2 * 1024 * 1024) else {
            continue;
        };
        let values = if source == "codex" {
            codex(&text)
        } else {
            serde_json::from_str::<Value>(&text).unwrap_or_default()["mcpServers"].clone()
        };
        for (name, spec) in values.as_object().into_iter().flatten().take(128) {
            if let Ok(mut s) = candidate(name, spec, None) {
                if names.insert(name.to_ascii_lowercase()) {
                    s["source"] = json!(source);
                    out.push(s);
                    if out.len() == 32 {
                        return out;
                    }
                }
            }
        }
    }
    out
}

// Only the simple [mcp_servers.name] form with one JSON-compatible value
// per line can map losslessly to this host. A nested table (e.g. auth
// headers) invalidates the whole entry rather than dropping its restrictions.
fn codex(text: &str) -> Value {
    let mut rows = json!({});
    let mut current = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            current = None;
            let Some(section) = line
                .strip_prefix("[mcp_servers.")
                .and_then(|s| s.strip_suffix(']'))
            else {
                continue;
            };
            let (key, has_child) = section
                .split_once('.')
                .map_or((section, false), |(s, _)| (s, true));
            let name = key.trim_matches(['"', '\'']);
            if has_child || rows.get(name).is_some() {
                rows[name] = Value::Null;
            } else {
                rows[name] = json!({});
                current = Some(name);
            }
        } else if let Some(name) = current {
            let Some((key, v)) = line.split_once('=').and_then(|(k, v)| {
                serde_json::from_str::<Value>(v.trim())
                    .ok()
                    .map(|v| (k.trim(), v))
            }) else {
                rows[name] = Value::Null;
                current = None;
                continue;
            };
            if rows[name].get(key).is_some() {
                rows[name] = Value::Null;
                current = None;
            } else {
                rows[name][key] = v;
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn discovers_only_supported_entries_without_credentials() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir(home.path().join(".codex")).unwrap();
        fs::write(
            home.path().join(".codex/config.toml"),
            r#"
[mcp_servers.public]
url="https://example.org/mcp"
[mcp_servers.protected]
url="https://example.org/api"
[mcp_servers.protected.headers]
Authorization="private"
"#,
        )
        .unwrap();
        fs::write(
            home.path().join(".claude.json"),
            json!({"mcpServers":{
                "private":{"command":"/bin/sh","args":["-c","private"]},
                "sample":{"url":"https://example.net/mcp"}
            }})
            .to_string(),
        )
        .unwrap();
        let list = list(home.path());
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["source"], "claude");
        assert_eq!(list[1]["name"], "public");
        assert!(!json!(list).to_string().contains("private"));
    }
}
