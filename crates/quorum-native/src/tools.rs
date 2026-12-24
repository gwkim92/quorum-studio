//! Resolve built-in presets and user-confirmed custom MCP IDs on the host.
//! Agent turns cannot supply their own command line or arbitrary MCP method.
use crate::{Result, custom::Endpoint, studio::classic::integrations::unity};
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
// LaunchAgents commonly inherit just /usr/bin:/bin. Also pass the expanded
// search path to CLI wrappers that start other programs via /usr/bin/env.
pub fn cli_path() -> std::ffi::OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let mut paths: Vec<_> = std::env::split_paths(&inherited)
        .filter(|p| p.is_absolute())
        .collect();
    // Respect deliberately isolated PATHs used for private toolchains.
    let system = inherited.is_empty()
        || paths
            .iter()
            .any(|p| p == Path::new("/usr/bin") || p == Path::new("/bin"));
    if let Ok(home) = home() {
        paths.push(home.join(".local/bin"));
        if system {
            paths.push(home.join(".cargo/bin"));
            paths.push(home.join(".bun/bin"));
            paths.push(home.join(".unity/bin"));
        }
    }
    if system {
        paths
            .extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
        #[cfg(target_os = "macos")]
        for base in [
            Some(PathBuf::from("/Applications")),
            home().ok().map(|h| h.join("Applications")),
        ]
        .into_iter()
        .flatten()
        {
            paths.push(
                base.join("Codex.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS"),
            );
        }
    }
    let mut seen = std::collections::HashSet::new();
    paths.retain(|p| seen.insert(p.clone()));
    std::env::join_paths(paths).unwrap_or(inherited)
}

pub fn configured_cli(name: &str) -> Option<PathBuf> {
    let key = match name {
        "codex" => "CODEX_BIN",
        "claude" => "CLAUDE_BIN",
        "agy" => "AGY_BIN",
        _ => return None,
    };
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}
pub fn locate(name: &str) -> Result<PathBuf> {
    if let Some(bin) = configured_cli(name) {
        return executable(&bin).then_some(bin).ok_or("CLI_MISSING");
    }
    std::env::split_paths(&cli_path())
        .map(|dir| dir.join(name))
        .find(|p| executable(p))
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
pub(crate) struct Bundle(pub(crate) Vec<Preset>);
impl Bundle {
    pub(crate) fn join(mut self, extra: Self) -> Result<Self> {
        self.0.extend(extra.0);
        Self::new(self.0)
    }
    pub(crate) fn has_direct_grant(&self) -> bool {
        self.0.iter().any(|p| p.direct_grant)
    }
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.0.iter().any(|p| p.name == name)
    }
    pub(crate) fn new(servers: Vec<Preset>) -> Result<Self> {
        let mut names = std::collections::HashSet::new();
        if servers.is_empty() || servers.len() > 2 * crate::custom::MAX_SERVERS + 4 {
            return Err("CUSTOM_LIMIT");
        }
        for server in &servers {
            if !names.insert(server.name.to_ascii_lowercase()) {
                return Err("CUSTOM_EXISTS");
            }
        }
        Ok(Self(servers))
    }

    pub(crate) fn validate_target(&self, project: Option<unity::Project<'_>>) -> Result<()> {
        self.0.iter().try_for_each(|p| p.validate_target(project))
    }

    pub(crate) fn configure(
        &self,
        agent: &str,
        flags: &mut Vec<String>,
        project: Option<unity::Project<'_>>,
    ) -> Value {
        configure_many(&self.0, agent, flags, project)
    }
}

fn configure_many(
    servers: &[Preset],
    agent: &str,
    flags: &mut Vec<String>,
    project: Option<unity::Project<'_>>,
) -> Value {
    let mut claude = serde_json::Map::new();
    let mut acp = Vec::new();
    for server in servers {
        if let Some(value) = server.append(agent, flags, project, &mut claude) {
            acp.push(value);
        }
    }
    if agent == "claude" {
        if let Some(index) = flags.iter().position(|s| s == "--mcp-config") {
            flags[index + 1] = json!({"mcpServers":claude}).to_string();
            // Claude itself calls the server that decides about its commands.
            let servers: Vec<_> = servers
                .iter()
                .filter(|s| s.name != crate::studio::classic::integrations::consent::SERVER)
                .collect();
            let mut allowed = servers
                .iter()
                // The original native client explicitly grants a single
                // reviewed custom:key for one writing turn. Classic room
                // selections use private relays and prompt at tools/call.
                .filter(|s| {
                    s.relay() || (servers.len() == 1 && s.direct_grant && s.parameters.is_empty())
                })
                .map(|s| format!("mcp__{}__*", s.name))
                .peekable();
            if allowed.peek().is_some() {
                flags.push("--allowedTools".into());
                flags.extend(allowed);
            }
        }
    }
    Value::Array(acp)
}

#[derive(Clone)]
pub struct Preset {
    direct_grant: bool,
    pub(crate) name: String,
    pub(crate) endpoint: Endpoint,
    pub(crate) parameters: crate::custom::params::Pairs,
    pub(crate) env: Vec<(&'static str, &'static str)>,
}
pub fn preset(name: &str) -> Result<Preset> {
    if name.starts_with("custom:") {
        let (name, endpoint, parameters) = crate::custom::resolve(name)?;
        let mut selected = Preset::registered(name, endpoint).with_parameters(parameters);
        selected.direct_grant = true;
        return Ok(selected);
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
        direct_grant: false,
        parameters: Default::default(),
        env,
    })
}
pub fn available() -> Value {
    json!({"codex":locate("codex").is_ok(),"claude":locate("claude").is_ok(),"anti":locate("agy").is_ok(),
    "blender":preset("blender").is_ok(),"unity":preset("unity").is_ok(),"git":locate("git").is_ok()})
}
impl Preset {
    pub(crate) fn registered(name: String, endpoint: Endpoint) -> Self {
        Self {
            name,
            endpoint,
            direct_grant: false,
            parameters: Default::default(),
            env: vec![],
        }
    }
    pub(crate) fn with_parameters(mut self, parameters: crate::custom::params::Pairs) -> Self {
        self.parameters = parameters;
        self
    }
    pub(crate) fn builtin_fingerprint(&self) -> Result<String> {
        let stamp = crate::custom::review("builtin", &self.endpoint)?;
        let Endpoint::Stdio(path, args) = &self.endpoint else {
            return Err("CUSTOM_INPUT");
        };
        use sha2::{Digest, Sha256};
        Ok(format!(
            "{:x}",
            Sha256::digest(json!([self.name, path, args, stamp]).to_string())
        ))
    }
    pub(crate) fn local_view(&self) -> Option<Value> {
        let Endpoint::Stdio(path, args) = &self.endpoint else {
            return None;
        };
        Some(
            json!({"name":self.name,"key":self.name,"command":path,"args":args,
            "enabled":true,"transport":"stdio","builtin":true,"fingerprint":self.builtin_fingerprint().ok()?}),
        )
    }
    fn relay(&self) -> bool {
        matches!(&self.endpoint, Endpoint::Stdio(cmd,args) if
            args.first().is_some_and(|arg| matches!(arg.as_str(),"tool-stdio"|"browser-stdio"|"local-stdio"))
            && std::env::current_exe().ok().as_ref()==Some(cmd))
    }

    pub(crate) fn unity_args(&self) -> Option<&[String]> {
        let Endpoint::Stdio(command, args) = &self.endpoint else {
            return None;
        };
        (self.name == "unity"
            || command
                .file_name()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.eq_ignore_ascii_case("unity")))
        .then_some(args)
    }

    // A previously approved custom server can be shared across projects.
    // A pinned target is valid only when it still denotes this exact root.
    pub(crate) fn validate_target(&self, project: Option<unity::Project<'_>>) -> Result<()> {
        if let Some(args) = self.unity_args() {
            let mut iter = args.iter();
            while let Some(arg) = iter.next() {
                let path = if arg == "--project-path" {
                    iter.next().ok_or("CUSTOM_INPUT")?.as_str()
                } else if let Some(path) = arg.strip_prefix("--project-path=") {
                    path
                } else {
                    continue;
                };
                let root = project.ok_or("CUSTOM_CHANGED")?.path();
                if path != "." && path != root {
                    return Err("CUSTOM_CHANGED");
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn configure(
        &self,
        agent: &str,
        flags: &mut Vec<String>,
        project: Option<unity::Project<'_>>,
    ) -> Value {
        configure_many(std::slice::from_ref(self), agent, flags, project)
    }

    fn append(
        &self,
        agent: &str,
        flags: &mut Vec<String>,
        project: Option<unity::Project<'_>>,
        claude: &mut serde_json::Map<String, Value>,
    ) -> Option<Value> {
        let name = self.name.as_str();
        let mut environment: Vec<(&'static str, &str)> = self.env.clone();
        if let (Some(project), Some(args)) = (project, self.unity_args()) {
            let explicit = args
                .iter()
                .any(|arg| arg == "--project-path" || arg.starts_with("--project-path="));
            if !explicit && !environment.iter().any(|(k, _)| *k == unity::KEY) {
                environment.push((unity::KEY, project.path()));
            }
        }
        match agent {
            "codex" => {
                let options = match &self.endpoint {
                    Endpoint::Http(url) | Endpoint::Sse(url) => format!(
                        "url={},startup_timeout_sec=20,tool_timeout_sec=180",
                        json!(url)
                    ),
                    Endpoint::Stdio(command, args) => {
                        let pairs = environment
                            .iter()
                            .map(|(k, v)| format!("{k}={}", json!(v)))
                            .collect::<Vec<_>>()
                            .join(",");
                        format!(
                            "command={},args={},env={{{pairs}}},startup_timeout_sec=20{}",
                            json!(command),
                            json!(args),
                            if name == "quorum_local" {
                                ",tool_timeout_sec=1510"
                            } else {
                                ""
                            }
                        )
                    }
                };
                flags.extend(["-c".into(), format!("mcp_servers.{name}={{{options}}}")]);
            }
            "claude" => {
                let entry = match &self.endpoint {
                    Endpoint::Http(url) => json!({"type":"http","url":url}),
                    Endpoint::Sse(url) => json!({"type":"sse","url":url}),
                    Endpoint::Stdio(command, args) => {
                        let env: std::collections::BTreeMap<_, _> =
                            environment.iter().copied().collect();
                        json!({"command":command,"args":args,"env":env})
                    }
                };
                claude.insert(name.to_owned(), entry);
            }
            _ => {
                return Some(match &self.endpoint {
                    Endpoint::Sse(url) => json!({"type":"sse","name":name,"url":url,"headers":[]}),
                    Endpoint::Http(url) => {
                        json!({"type":"http","name":name,"url":url,"headers":[]})
                    }
                    Endpoint::Stdio(command, args) => {
                        let env = environment
                            .iter()
                            .map(|(k, v)| json!({"name":k,"value":v}))
                            .collect::<Vec<_>>();
                        json!({"name":name,"command":command,"args":args,"env":env})
                    }
                });
            }
        }
        None
    }
}
pub async fn diagnose(name: &str) -> Result<Value> {
    let p = preset(name)?;
    let (program, args) = match p.endpoint {
        Endpoint::Http(url) => {
            return crate::custom::http::diagnose(&url, &p.parameters, false).await;
        }
        Endpoint::Sse(url) => {
            return crate::custom::http::diagnose(&url, &p.parameters, true).await;
        }
        Endpoint::Stdio(program, args) => (program, args),
    };
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for k in ["HOME", "USER", "LANG", "PATH", "TMPDIR"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    cmd.envs(p.env).envs(p.parameters);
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
    let mut withheld = Vec::new();
    if diff {
        withheld = crate::file_rule::withheld(project, "HEAD").await?;
    }
    let without = withheld
        .iter()
        .map(|name| format!(":(exclude,literal){name}"));
    let without: Vec<_> = without.collect();
    if diff {
        args.extend([
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "HEAD",
            "--",
            ".",
        ]);
        args.extend(without.iter().map(String::as_str));
    } else {
        args.extend([
            "status",
            "--porcelain=v1",
            "--branch",
            "--untracked-files=normal",
            // These are added below, with the changes inside them.
            "--ignore-submodules=all",
            "--",
            ".",
        ]);
    }
    let (mut out, truncated) = git_bytes(project, &args, 512 * 1024).await?;
    for name in withheld {
        let row = format!("{name}: 비밀 정보가 들어 있을 수 있어 내용을 표시하지 않습니다.\n");
        out.extend(row.into_bytes());
    }
    out.extend(crate::studio::classic::devtools::inside(project, diff).await);
    Ok(json!({"text":String::from_utf8_lossy(&out),"truncated":truncated}))
}

pub async fn git_bytes(project: &Path, tail: &[&str], limit: u64) -> Result<(Vec<u8>, bool)> {
    let args = crate::git_call::reading(project, tail).await?;
    git_output(project, &args, limit).await
}

// For reading a repository only. A missing object must not start a download, or
// the program that the repository names for one.
pub(crate) async fn git_output(
    project: &Path,
    args: &[String],
    limit: u64,
) -> Result<(Vec<u8>, bool)> {
    let mut cmd = Command::new(locate("git")?);
    cmd.env_clear()
        .env("LANG", "C")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .arg("--no-optional-locks");
    let child::AgentChild {
        stdin,
        stdout,
        mut stderr,
        mut guard,
    } = child::spawn_command(cmd, args, project).map_err(|_| "CLI_START")?;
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
    fn combines_verified_servers_per_provider_without_expanding_builtin_permissions() {
        let network = |name: &str| {
            Preset::registered(
                name.into(),
                Endpoint::Http("https://example.org/mcp".into()),
            )
        };
        assert!(Bundle::new(vec![network("A"), network("a")]).is_err());
        let unity = Preset::registered(
            "unity".into(),
            Endpoint::Stdio("/opt/local/unity".into(), vec!["mcp".into()]),
        );
        let bundle = Bundle::new(vec![network("first"), network("second"), unity]).unwrap();
        let mut flags = vec![
            "--mcp-config".into(),
            r#"{"mcpServers":{"untrusted":{}}}"#.into(),
        ];
        bundle.configure("claude", &mut flags, None);
        let config: Value = serde_json::from_str(&flags[1]).unwrap();
        let map = config["mcpServers"].as_object().unwrap();
        assert_eq!(map.len(), 3);
        assert!(!map.contains_key("untrusted"));
        assert_eq!(map["unity"]["command"], "/opt/local/unity");
        assert_eq!(flags.len(), 2);
        flags.clear();
        bundle.configure("codex", &mut flags, None);
        assert_eq!(flags.len(), 6);
        for (pair, name) in flags.chunks_exact(2).zip(["first", "second", "unity"]) {
            assert_eq!(pair[0], "-c");
            assert!(pair[1].starts_with(&format!("mcp_servers.{name}=")));
        }
        flags.clear();
        let acp = bundle.configure("anti", &mut flags, None);
        assert_eq!(acp.as_array().unwrap().len(), 3);
        assert_eq!(acp[0]["name"], "first");
        assert_eq!(acp[1]["name"], "second");
        assert_eq!(acp[2]["name"], "unity");
        assert!(flags.is_empty());
    }

    #[test]
    fn direct_grant_cannot_expand_to_other_servers_or_carry_credentials() {
        let mut server = Preset::registered(
            "selected".into(),
            Endpoint::Http("https://example.org/mcp".into()),
        );
        server.direct_grant = true;
        let allowed = |servers: Vec<Preset>| {
            let mut flags = vec!["--mcp-config".into(), "{}".into()];
            let bundle = Bundle::new(servers).unwrap();
            assert!(bundle.has_direct_grant());
            bundle.configure("claude", &mut flags, None);
            flags.into_iter().skip(2).collect::<Vec<_>>()
        };
        assert_eq!(
            allowed(vec![server.clone()]),
            ["--allowedTools", "mcp__selected__*"]
        );
        let second = Preset::registered(
            "other".into(),
            Endpoint::Http("https://example.org/other".into()),
        );
        assert!(allowed(vec![server.clone(), second]).is_empty());
        server
            .parameters
            .insert("Authorization".into(), "example".into());
        assert!(allowed(vec![server]).is_empty());
    }
    #[test]
    fn http_servers_use_the_provider_transport_without_a_command() {
        let url = "https://mcp.example.org/mcp";
        let p = Preset {
            name: "sample".into(),
            endpoint: Endpoint::Http(url.into()),
            direct_grant: false,
            parameters: Default::default(),
            env: vec![],
        };
        let mut flags = vec!["--mcp-config".into(), "{}".into()];
        p.configure("claude", &mut flags, None);
        let config: Value = serde_json::from_str(&flags[1]).unwrap();
        assert_eq!(
            config["mcpServers"]["sample"],
            json!({"type":"http","url":url})
        );
        assert_eq!(flags.len(), 2);
        flags.clear();
        p.configure("codex", &mut flags, None);
        assert_eq!(
            flags[1],
            format!(
                "mcp_servers.sample={{url={},startup_timeout_sec=20,tool_timeout_sec=180}}",
                json!(url)
            )
        );
        flags.clear();
        assert_eq!(
            p.configure("anti", &mut flags, None),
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
            direct_grant: false,
            parameters: Default::default(),
            env: vec![],
        };
        let mut flags = vec![
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            "{}".into(),
        ];
        p.configure("claude", &mut flags, None);
        let config: Value = serde_json::from_str(&flags[2]).unwrap();
        assert_eq!(config["mcpServers"]["sample"]["args"], json!(args));
        assert_eq!(flags.len(), 3);
        flags.clear();
        p.configure("codex", &mut flags, None);
        assert_eq!(flags[0], "-c");
        assert!(flags[1].starts_with("mcp_servers.sample={command=\"/path to/server\","));
        assert!(flags[1].contains(&json!(args).to_string()));
        flags.clear();
        let servers = p.configure("anti", &mut flags, None);
        assert_eq!(servers[0]["args"], json!(args));
        assert!(flags.is_empty());
    }
}
