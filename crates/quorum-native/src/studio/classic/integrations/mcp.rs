//! Translate the shared screen's registration records to the native registry.
//! All mutations of existing entries require the key last seen by the user.
use super::*;
use crate::{
    custom::{self, Endpoint},
    studio::now,
    tools,
};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};
pub(crate) mod bridge;
pub(crate) mod consent;
mod discovery;
pub(crate) mod gate;

pub(super) fn endpoint(v: &Value) -> Result<Endpoint> {
    match v["transport"].as_str() {
        Some("sse") => Ok(Endpoint::Sse(
            v["url"].as_str().ok_or("CUSTOM_URL")?.to_owned(),
        )),
        Some("http") => Ok(Endpoint::Http(
            v["url"].as_str().ok_or("CUSTOM_URL")?.to_owned(),
        )),
        Some("stdio") => Ok(Endpoint::Stdio(
            v["command"].as_str().ok_or("CUSTOM_INPUT")?.into(),
            serde_json::from_value(v["args"].clone()).map_err(|_| "CUSTOM_INPUT")?,
        )),
        _ => Err("CUSTOM_INPUT"),
    }
}

pub(super) fn candidate(name: &str, spec: &Value, workspace: Option<&Path>) -> Result<Value> {
    let fields = spec.as_object().ok_or("CUSTOM_INPUT")?;
    for (key, value) in fields {
        match key.as_str() {
            "command" | "args" | "url" | "serverUrl" | "type" | "transport" | "disabled"
            | "enabled" => (),
            "env" | "headers"
                if workspace.is_some() || value.as_object().is_some_and(|o| o.is_empty()) => {}
            _ => return Err("CUSTOM_INPUT"),
        }
    }
    let url = spec.get("url").or_else(|| spec.get("serverUrl"));
    let transport = if url.is_some() && (spec["type"] == "sse" || spec["transport"] == "sse") {
        "sse"
    } else if url.is_some() {
        "http"
    } else {
        "stdio"
    };
    if ["transport", "type"]
        .iter()
        .any(|k| spec.get(*k).is_some_and(|v| v != transport))
        || (spec.get("serverUrl").is_some() && spec.get("url").is_some())
        || (url.is_some() && (spec.get("command").is_some() || spec.get("args").is_some()))
    {
        return Err("CUSTOM_INPUT");
    }
    let mut view = json!({"name":name,"transport":transport,
        "enabled":spec["disabled"]!=true && spec["enabled"]!=false});
    if let Some(url) = url {
        view["url"] = url.clone();
    } else {
        let cmd = spec["command"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("CUSTOM_INPUT")?;
        let path = if !cmd.contains('/') {
            tools::locate(cmd)?
        } else if Path::new(cmd).is_absolute() {
            cmd.into()
        } else {
            local(workspace.ok_or("CUSTOM_INPUT")?, cmd)?
        };
        let mut args: Vec<String> =
            serde_json::from_value(spec.get("args").cloned().unwrap_or_else(|| json!([])))
                .map_err(|_| "CUSTOM_INPUT")?;
        if let Some(project) = workspace {
            // Relative project files must be pinned to the selected root.
            for arg in &mut args {
                if !arg.is_empty()
                    && !arg.starts_with('-')
                    && !Path::new(arg).is_absolute()
                    && (arg.starts_with('.') || arg.contains('/') || project.join(&arg).is_file())
                {
                    *arg = local(project, arg)?
                        .to_str()
                        .ok_or("CUSTOM_INPUT")?
                        .to_owned();
                }
            }
        }
        view["command"] = json!(path);
        view["args"] = json!(args);
    }
    let params = custom::params::read(spec, url.is_some())?;
    if !params.is_empty() {
        view[if url.is_some() { "headers" } else { "env" }] = json!(params);
    }
    let stamp = custom::review(name, &endpoint(&view)?)?;
    view["fingerprint"] = json!(format!(
        "{:x}",
        Sha256::digest(json!([view, stamp]).to_string())
    ));
    Ok(view)
}

fn local(project: &Path, path: &str) -> Result<std::path::PathBuf> {
    let full = project
        .join(path)
        .canonicalize()
        .map_err(|_| "CUSTOM_INPUT")?;
    if !full.starts_with(project) || !full.is_file() {
        return Err("CUSTOM_INPUT");
    }
    Ok(full)
}

async fn registry() -> Result<Vec<Value>> {
    let raw = custom::request(json!({"action":"list"})).await?;
    let mut servers = raw["servers"].as_array().ok_or("CUSTOM_CONFIG")?.to_vec();
    for s in &mut servers {
        s["command"] = s["program"].take();
    }
    Ok(servers)
}

fn builtin(name: &str) -> Option<Value> {
    if !matches!(name, "unity" | "blender") {
        return None;
    }
    let mut row = tools::preset(name).ok()?.local_view()?;
    if name == "blender" {
        row["preview"] = json!(blender::installed());
    }
    Some(row)
}

async fn catalog() -> Result<Value> {
    let mut servers = registry().await?;
    let enabled = servers
        .iter()
        .filter(|s| s["enabled"] == true && s["changed"] != true)
        .count();
    servers.extend(["unity", "blender"].into_iter().filter_map(builtin));
    Ok(json!({"servers":servers,"enabledCount":enabled,
        "presets":[{"name":"uistacks","label":"UI Stacks","transport":"http","url":"https://uistacks.dev/mcp","enabled":true}]}))
}

fn registration(v: &Value, key: &Value, confirmed: bool) -> Result<Value> {
    if !confirmed {
        return Err("CUSTOM_CONFIRM");
    }
    let params = custom::params::read(v, v["transport"] != "stdio")?;
    let mut out = json!({"action":"save","confirmed":true,"enabled":v["enabled"],"name":v["name"],
        "key":key,"transport":v["transport"]});
    out["parameters"] = json!(params);
    match endpoint(v)? {
        Endpoint::Stdio(path, args) => {
            out["program"] = json!(path);
            out["args"] = json!(args);
        }
        Endpoint::Http(url) | Endpoint::Sse(url) => out["url"] = json!(url),
    }
    Ok(out)
}

async fn action(name: &str, action: &str, body: &Value) -> Result<Value> {
    let s = match builtin(name) {
        Some(row) => row,
        None => registry()
            .await?
            .into_iter()
            .find(|s| s["name"] == name)
            .ok_or("CUSTOM_CHANGED")?,
    };
    if s["key"] != body["key"] {
        return Err("CUSTOM_CHANGED");
    }
    let confirmed = body["confirmed"] == true;
    match action {
        "probe" => {
            if !confirmed {
                return Err("CUSTOM_CONFIRM");
            }
            if s["enabled"] != true || s["changed"] == true {
                return Err("CUSTOM_DISABLED");
            }
            let mut info = if s["builtin"] == true {
                static PROBE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
                let _permit = PROBE.try_acquire().map_err(|_| "CUSTOM_BUSY")?;
                tools::diagnose(name).await?
            } else {
                custom::request(json!({"action":"diagnose","key":s["key"],"confirmed":true}))
                    .await?
            };
            info["ok"] = json!(info["stage"] == "ready");
            info["checkedAt"] = json!(now());
            return Ok(info);
        }
        "toggle" if s["builtin"] != true => {
            custom::request(json!({"action":"toggle","key":s["key"],"enabled":body["enabled"],"confirmed":confirmed})).await?;
        }
        "delete" if s["builtin"] != true => {
            custom::request(json!({"action":"remove","key":s["key"]})).await?;
        }
        _ => return Err("UNKNOWN_ROUTE"),
    }
    catalog().await
}

async fn import(body: &Value) -> Result<Value> {
    if body["confirmed"] != true {
        return Err("CUSTOM_CONFIRM");
    }
    let names = body["names"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 32)
        .ok_or("CUSTOM_INPUT")?;
    let mut seen = HashSet::new();
    let found = discovery::list(&tools::home()?);
    let mut batch = Vec::new();
    for name in names {
        let name = name
            .as_str()
            .filter(|s| seen.insert(*s))
            .ok_or("CUSTOM_INPUT")?;
        let item = found
            .iter()
            .find(|v| v["name"] == name)
            .ok_or("CUSTOM_CHANGED")?;
        let review = &body["reviews"][name];
        if review["fingerprint"] != item["fingerprint"] {
            return Err("CUSTOM_CHANGED");
        }
        batch.push(registration(item, &review["key"], true)?);
    }
    let count = batch.len();
    custom::import(batch)?;
    let mut out = catalog().await?;
    out["imported"] = json!(count);
    Ok(out)
}

pub(super) async fn request(c: &Call<'_>) -> Result<Value> {
    match (c.method, c.path) {
        ("GET", "/api/mcp/servers") => catalog().await,
        ("POST", "/api/mcp/servers") => {
            let v = c.body;
            let op = registration(v, &v["key"], v["confirmed"] == true)?;
            custom::request(op).await?;
            catalog().await
        }
        ("GET", "/api/mcp/discover") => Ok(json!({"servers":discovery::list(&tools::home()?)})),
        ("POST", "/api/mcp/import") => import(c.body).await,
        ("POST", "/api/mcp/blender/preview") => blender::open(c),
        ("POST", path) => {
            let (name, op) = path
                .strip_prefix("/api/mcp/servers/")
                .and_then(|s| s.split_once('/'))
                .ok_or("UNKNOWN_ROUTE")?;
            action(name, op, c.body).await
        }
        _ => Err("UNKNOWN_ROUTE"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absent_confirmation_and_unsupported_transports_are_rejected() {
        let mut body = json!({"name":"local","transport":"http","url":"https://example.org/mcp","enabled":true});
        assert_eq!(
            registration(&body, &Value::Null, false),
            Err("CUSTOM_CONFIRM")
        );
        assert!(registration(&body, &Value::Null, true).is_ok());
        body["headers"] = json!({"Host":"private"});
        assert_eq!(registration(&body, &Value::Null, true), Err("CUSTOM_PAIRS"));
        assert!(
            candidate(
                "sample",
                &json!({"url":"https://example.org/mcp?token=value"}),
                None
            )
            .is_err()
        );
        assert!(
            candidate(
                "sample",
                &json!({"type":"ftp","url":"https://example.org"}),
                None
            )
            .is_err()
        );
    }
}
