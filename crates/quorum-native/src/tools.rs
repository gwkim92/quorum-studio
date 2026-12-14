//! Resolve built-in presets and user-confirmed custom MCP IDs on the host.
//! Agent turns cannot supply their own command line or arbitrary MCP method.
use crate::{Result, custom::Endpoint};
use quorum_process::{child, probe};
use serde_json::{Value, json};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub(crate) fn executable(p: &Path) -> bool {
    p.is_absolute()
        && p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
pub fn locate(name: &str) -> Result<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(name))
        .find(|p| executable(p))
        .or_else(|| match name {
            "codex" | "claude" | "agy" => {
                Some(home().ok()?.join(".local/bin").join(name)).filter(|p| executable(p))
            }
            _ => None,
        })
        .ok_or("CLI_MISSING")
}
pub fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("HOME")
}
#[cfg(target_os = "macos")]
fn config() -> Result<PathBuf> {
    Ok(home()?.join("Library/Application Support/Quorum Native/blender-mcp.path"))
}
#[cfg(target_os = "macos")]
pub async fn choose_blender() -> Result<Value> {
    use std::os::unix::fs::DirBuilderExt;
    let path = crate::desktop::choose_blender().await?;
    if !executable(&path) || path.file_name() != Some(std::ffi::OsStr::new("mcp-for-blender")) {
        return Err("INVALID_EXE");
    }
    let file = config()?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(file.parent().ok_or("HOME")?)
        .map_err(|_| "CONFIG")?;
    quorum_files::write(&file, path.to_str().ok_or("INVALID_EXE")?)?;
    Ok(json!({"ok":true}))
}
fn blender_default(root: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Ok(s) = config().and_then(|p| quorum_files::read_bounded(&p, 4096)) {
        let path = PathBuf::from(s);
        if path.file_name() == Some(std::ffi::OsStr::new("mcp-for-blender")) {
            return path;
        }
    }
    root.join(".local/bin/mcp-for-blender")
}
pub struct Preset {
    name: String,
    endpoint: Endpoint,
    env: Vec<(&'static str, &'static str)>,
}
pub fn preset(name: &str) -> Result<Preset> {
    if name.starts_with("custom:") {
        let (name, endpoint) = crate::custom::resolve(name)?;
        return Ok(Preset {
            name,
            endpoint,
            env: vec![],
        });
    }
    let root = home()?;
    let (name, var, default, args, env) = match name {
        "unity" => (
            "unity",
            "QUORUM_NATIVE_UNITY",
            root.join(".unity/bin/unity"),
            vec![
                "mcp",
                "--tool-groups",
                "--cli-tools",
                "--exclude-annotations",
                "destructive",
            ],
            vec![],
        ),
        "blender" => (
            "blender",
            "QUORUM_NATIVE_BLENDER_MCP",
            blender_default(&root),
            vec![],
            vec![
                ("BLENDER_HOST", "127.0.0.1"),
                ("BLENDER_MCP_DISABLE_TELEMETRY", "1"),
                ("BLENDER_MCP_SAFE_MODE", "1"),
            ],
        ),
        _ => return Err("UNKNOWN_TOOL"),
    };
    let program = std::env::var_os(var).map(PathBuf::from).unwrap_or(default);
    let program = if !executable(&program) && name == "blender" && std::env::var_os(var).is_none() {
        locate("mcp-for-blender")?
    } else {
        program
    };
    if !executable(&program) {
        return Err("CLI_MISSING");
    }
    Ok(Preset {
        name: name.to_owned(),
        endpoint: Endpoint::Stdio(program, args.into_iter().map(str::to_string).collect()),
        env,
    })
}
pub fn available() -> Value {
    json!({"codex":locate("codex").is_ok(),"claude":locate("claude").is_ok(),"anti":locate("agy").is_ok(),
    "blender":preset("blender").is_ok(),"unity":preset("unity").is_ok(),"git":locate("git").is_ok()})
}
impl Preset {
    pub fn configure(&self, agent: &str, flags: &mut Vec<String>) -> Value {
        let name = self.name.as_str();
        match agent {
            "codex" => {
                let options = match &self.endpoint {
                    Endpoint::Http(url) => format!(
                        "url={},startup_timeout_sec=20,tool_timeout_sec=180",
                        json!(url)
                    ),
                    Endpoint::Stdio(command, args) => {
                        let pairs = self
                            .env
                            .iter()
                            .map(|(k, v)| format!("{k}={}", json!(v)))
                            .collect::<Vec<_>>()
                            .join(",");
                        format!(
                            "command={},args={},env={{{pairs}}},startup_timeout_sec=20",
                            json!(command),
                            json!(args)
                        )
                    }
                };
                flags.extend(["-c".into(), format!("mcp_servers.{name}={{{options}}}")]);
            }
            "claude" => {
                if let Some(index) = flags.iter().position(|s| s == "--mcp-config") {
                    let entry = match &self.endpoint {
                        Endpoint::Http(url) => json!({"type":"http","url":url}),
                        Endpoint::Stdio(command, args) => {
                            let env: std::collections::BTreeMap<_, _> =
                                self.env.iter().copied().collect();
                            json!({"command":command,"args":args,"env":env})
                        }
                    };
                    flags[index + 1] = json!({"mcpServers":{(name):entry}}).to_string();
                    if !matches!(name, "blender" | "unity") {
                        flags.extend(["--allowedTools".to_string(), format!("mcp__{name}__*")]);
                    }
                }
            }
            _ => {
                return match &self.endpoint {
                    Endpoint::Http(url) => {
                        json!([{"type":"http","name":name,"url":url,"headers":[]}])
                    }
                    Endpoint::Stdio(command, args) => {
                        let env = self
                            .env
                            .iter()
                            .map(|(k, v)| json!({"name":k,"value":v}))
                            .collect::<Vec<_>>();
                        json!([{"name":name,"command":command,"args":args,"env":env}])
                    }
                };
            }
        }
        json!([])
    }
}
pub async fn diagnose(name: &str) -> Result<Value> {
    let p = preset(name)?;
    let (program, args) = match p.endpoint {
        Endpoint::Http(url) => return crate::custom::http::diagnose(&url).await,
        Endpoint::Stdio(program, args) => (program, args),
    };
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for k in ["HOME", "USER", "LANG", "PATH", "TMPDIR"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    cmd.envs(p.env);
    let child::AgentChild {
        stdin,
        stdout,
        mut stderr,
        mut guard,
    } = child::spawn_command(cmd, &args, &home()?).map_err(|_| "CLI_START")?;
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    });
    let mut info = serde_json::Map::new();
    let check = probe::check(stdin, stdout, name, |v| {
        if let Value::Object(fields) = v {
            info.extend(fields);
        }
        std::future::ready(Ok(()))
    });
    let result = timeout(Duration::from_secs(15), check).await;
    guard.stop().await.map_err(|_| "CLEANUP")?;
    result.map_err(|_| "TIMEOUT")??;
    info.insert("stage".into(), json!("ready"));
    Ok(Value::Object(info))
}

pub async fn git(project: &Path, diff: bool) -> Result<Value> {
    let mut args = vec![];
    if diff {
        args.extend([
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "HEAD",
            "--",
            ".",
            ":(exclude,glob)**/.env*",
            ":(exclude,glob)**/*.key",
            ":(exclude,glob)**/*.pem",
        ]);
    } else {
        args.extend([
            "status",
            "--porcelain=v1",
            "--branch",
            "--untracked-files=normal",
            "--",
            ".",
        ]);
    }
    let (out, truncated) = git_bytes(project, &args, 512 * 1024).await?;
    Ok(json!({"text":String::from_utf8_lossy(&out),"truncated":truncated}))
}

pub async fn git_bytes(project: &Path, tail: &[&str], limit: u64) -> Result<(Vec<u8>, bool)> {
    let mut cmd = Command::new(locate("git")?);
    cmd.env_clear()
        .env("LANG", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    let mut args = vec![
        "--no-pager",
        "--no-optional-locks",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
        "-c",
        "core.quotePath=false",
    ];
    args.extend_from_slice(tail);
    let args: Vec<_> = args.into_iter().map(str::to_owned).collect();
    let child::AgentChild {
        stdin,
        stdout,
        mut stderr,
        mut guard,
    } = child::spawn_command(cmd, &args, project).map_err(|_| "CLI_START")?;
    drop(stdin);
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    });
    let mut out = Vec::new();
    let result = timeout(Duration::from_secs(8), async {
        stdout
            .take(limit + 1)
            .read_to_end(&mut out)
            .await
            .map_err(|_| "GIT")?;
        if out.len() as u64 <= limit && !guard.leader().await.map_err(|_| "GIT")?.success() {
            return Err("GIT");
        }
        Ok(())
    })
    .await;
    guard.stop().await.map_err(|_| "CLEANUP")?;
    result.map_err(|_| "TIMEOUT")??;
    let truncated = out.len() as u64 > limit;
    out.truncate(limit as usize);
    Ok((out, truncated))
}

#[cfg(test)]
mod custom_tests {
    use super::*;
    #[test]
    fn http_servers_use_the_provider_transport_without_a_command() {
        let url = "https://mcp.example.org/mcp";
        let p = Preset {
            name: "sample".into(),
            endpoint: Endpoint::Http(url.into()),
            env: vec![],
        };
        let mut flags = vec!["--mcp-config".into(), "{}".into()];
        p.configure("claude", &mut flags);
        let config: Value = serde_json::from_str(&flags[1]).unwrap();
        assert_eq!(
            config["mcpServers"]["sample"],
            json!({"type":"http","url":url})
        );
        assert_eq!(&flags[2..], ["--allowedTools", "mcp__sample__*"]);
        flags.clear();
        p.configure("codex", &mut flags);
        assert_eq!(
            flags[1],
            format!(
                "mcp_servers.sample={{url={},startup_timeout_sec=20,tool_timeout_sec=180}}",
                json!(url)
            )
        );
        flags.clear();
        assert_eq!(
            p.configure("anti", &mut flags),
            json!([{"name":"sample","type":"http","url":url,"headers":[]}])
        );
        assert!(flags.is_empty());
    }

    #[test]
    fn only_the_registered_server_is_passed_to_each_provider() {
        let args = vec!["--stdio".into(), "quoted \"value\"".into()];
        let p = Preset {
            name: "sample".into(),
            endpoint: Endpoint::Stdio("/path to/server".into(), args.clone()),
            env: vec![],
        };
        let mut flags = vec![
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            "{}".into(),
        ];
        p.configure("claude", &mut flags);
        let config: Value = serde_json::from_str(&flags[2]).unwrap();
        assert_eq!(config["mcpServers"]["sample"]["args"], json!(args));
        assert_eq!(&flags[3..], ["--allowedTools", "mcp__sample__*"]);
        flags.clear();
        p.configure("codex", &mut flags);
        assert_eq!(flags[0], "-c");
        assert!(flags[1].starts_with("mcp_servers.sample={command=\"/path to/server\","));
        assert!(flags[1].contains(&json!(args).to_string()));
        flags.clear();
        let servers = p.configure("anti", &mut flags);
        assert_eq!(servers[0]["args"], json!(args));
        assert!(flags.is_empty());
    }
}
