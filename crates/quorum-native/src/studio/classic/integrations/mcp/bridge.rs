//! One private Unix socket per reviewed server per step. The provider may
//! enumerate tools but cannot bypass the host prompt by selecting a different
//! transport, issuing batches, or calling an unlisted method.
use super::gate::{Gate, tool_id};
use crate::{
    Result,
    custom::{Endpoint, http},
    studio::classic::integrations::unity,
    tools::{Bundle, Preset},
};
use quorum_process::child;
use serde_json::{Value, json};
use std::{
    net::Shutdown,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
    process::{ChildStdin, ChildStdout, Command},
    task::JoinSet,
    time::timeout,
};

const ERROR: &str = "MCP_CONNECTION";
const LIMIT: u64 = 4 * 1024 * 1024;

pub(crate) struct Scope {
    jobs: JoinSet<()>,
    dirs: Vec<tempfile::TempDir>,
}

pub(crate) fn relay(path: &Path) -> Result<()> {
    use std::io;
    if path.file_name().and_then(|v| v.to_str()) != Some("mcp.sock")
        || !path.parent().is_some_and(|p| {
            p.parent() == Some(Path::new("/tmp"))
                && p.file_name()
                    .and_then(|v| v.to_str())
                    .is_some_and(|s| s.starts_with("quorum-tool-"))
                && p.symlink_metadata()
                    .is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o077 == 0)
        })
    {
        return Err(ERROR);
    }
    let mut read = UnixStream::connect(path).map_err(|_| ERROR)?;
    let mut send = read.try_clone().map_err(|_| ERROR)?;
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut send);
        let _ = send.shutdown(Shutdown::Write);
    });
    io::copy(&mut read, &mut io::stdout().lock()).map_err(|_| ERROR)?;
    Ok(())
}

pub(crate) fn mediate(
    gate: &Gate,
    servers: &Bundle,
    cwd: &Path,
    unity: Option<unity::Project<'_>>,
) -> Result<(Bundle, Scope)> {
    let mut scope = Scope {
        jobs: JoinSet::new(),
        dirs: Vec::new(),
    };
    let mut local = Vec::new();
    for provider in &servers.0 {
        if matches!(provider.name.as_str(), "quorum_browser" | "quorum_local") {
            local.push(provider.clone());
            continue;
        }
        let dir = tempfile::Builder::new()
            .prefix("quorum-tool-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .map_err(|_| ERROR)?;
        let path = dir.path().join("mcp.sock");
        let listener = UnixListener::bind(&path).map_err(|_| ERROR)?;
        let exe = std::env::current_exe().map_err(|_| ERROR)?;
        local.push(Preset::registered(
            provider.name.clone(),
            Endpoint::Stdio(
                exe,
                vec!["tool-stdio".into(), path.to_str().ok_or(ERROR)?.into()],
            ),
        ));
        let gate = gate.clone();
        let target = provider.clone();
        let cwd = cwd.to_owned();
        let project = unity
            .filter(|_| provider.unity_args().is_some())
            .map(|p| p.path().to_owned());
        scope.dirs.push(dir);
        scope.jobs.spawn(async move {
            if let Ok(Ok((socket, _))) = timeout(Duration::from_secs(240), listener.accept()).await
            {
                drop(listener);
                let _ = serve(socket, gate, target, cwd, project).await;
            }
        });
    }
    Ok((Bundle::new(local)?, scope))
}

enum Transport<'a> {
    Stdio(ChildStdin, BufReader<ChildStdout>, child::ChildGuard),
    Http(http::Probe<'a>),
}
impl<'a> Transport<'a> {
    fn open(
        target: &'a Preset,
        cwd: &Path,
        project: Option<String>,
        isolate_gh: bool,
    ) -> Result<Self> {
        let (program, args) = match &target.endpoint {
            Endpoint::Http(url) => {
                return Ok(Self::Http(http::Probe::connect(
                    url,
                    &target.parameters,
                    false,
                )));
            }
            Endpoint::Sse(url) => {
                return Ok(Self::Http(http::Probe::connect(
                    url,
                    &target.parameters,
                    true,
                )));
            }
            Endpoint::Stdio(cmd, args) => (cmd, args),
        };
        let mut cmd = Command::new(program);
        cmd.env_clear();
        for key in ["HOME", "USER", "LANG", "TMPDIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("PATH", crate::tools::cli_path())
            .envs(target.env.iter().copied())
            .envs(&target.parameters);
        // This server is spawned by the host, outside the provider's environment.
        if isolate_gh {
            crate::accounts::isolate_gh(&mut cmd);
        }
        if let Some(path) = project {
            cmd.env(unity::KEY, path);
        }
        let child::AgentChild {
            stdin,
            stdout,
            mut stderr,
            guard,
        } = child::spawn_command(cmd, args, cwd).map_err(|_| ERROR)?;
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        });
        Ok(Self::Stdio(stdin, BufReader::new(stdout), guard))
    }

    async fn exchange(&mut self, request: Value) -> Result<Value> {
        match self {
            Self::Http(http) => http.exchange(request).await,
            Self::Stdio(input, output, _) => {
                let id = &request["id"];
                input
                    .write_all(format!("{request}\n").as_bytes())
                    .await
                    .map_err(|_| ERROR)?;
                if id.is_null() {
                    return Ok(Value::Null);
                }
                for _ in 0..64 {
                    let response = read(output).await?;
                    if response["id"] == *id && response.get("method").is_none() {
                        return Ok(response);
                    }
                    if !response["id"].is_null() {
                        return Err(ERROR);
                    }
                }
                Err(ERROR)
            }
        }
    }
}

pub(super) async fn read(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Value> {
    let mut buf = Vec::new();
    let n = reader
        .take(LIMIT + 1)
        .read_until(b'\n', &mut buf)
        .await
        .map_err(|_| ERROR)?;
    if n == 0 || n as u64 > LIMIT {
        return Err(ERROR);
    }
    let row: Value = serde_json::from_slice(&buf).map_err(|_| ERROR)?;
    if row["jsonrpc"] != "2.0" || !row.is_object() {
        return Err(ERROR);
    }
    Ok(row)
}

async fn serve(
    socket: tokio::net::UnixStream,
    gate: Gate,
    target: Preset,
    cwd: PathBuf,
    project: Option<String>,
) -> Result<()> {
    let (input, mut output) = socket.into_split();
    let mut input = BufReader::new(input);
    let mut transport = None;
    let mut names = std::collections::HashSet::<String>::new();
    let mut serial = 0u64;
    let mut ready = false;
    while let Ok(mut row) = read(&mut input).await {
        let method = row["method"].as_str().ok_or(ERROR)?.to_owned();
        let id = row["id"].clone();
        if id.is_null() {
            if method == "notifications/initialized" && !ready {
                let io: &mut Transport<'_> = transport.as_mut().ok_or(ERROR)?;
                io.exchange(json!({"jsonrpc":"2.0","method":method}))
                    .await?;
                ready = true;
            }
            continue;
        }
        if !id.is_number() && !id.is_string() {
            return Err(ERROR);
        }
        let accepted = match method.as_str() {
            "initialize" if transport.is_none() => {
                gate.validate_server(&target.name)?;
                transport = Some(Transport::open(
                    &target,
                    &cwd,
                    project.clone(),
                    gate.gh_account()?.is_some(),
                )?);
                row["params"]["capabilities"] = json!({});
                true
            }
            "ping" | "tools/list" if ready => true,
            "tools/call" if ready => {
                let name = row["params"]["name"].as_str().ok_or(ERROR)?;
                if names.contains(name) && gate.ask(&target.name, name, false).await? {
                    gate.trace(
                        "tool",
                        "MCP 도구 실행",
                        &format!("{} / {name}", target.name),
                    );
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        let mut response = if !accepted {
            json!({"jsonrpc":"2.0","error":{"code":-32601,"message":"Tool or operation not approved"}})
        } else {
            serial += 1;
            row["id"] = json!(serial);
            let io = transport.as_mut().ok_or(ERROR)?;
            let mut answer = timeout(Duration::from_secs(180), io.exchange(row))
                .await
                .map_err(|_| ERROR)??;
            if answer["id"] != serial || answer.get("method").is_some() {
                return Err(ERROR);
            }
            if method == "initialize" && answer["result"].is_object() {
                answer["result"]["capabilities"] = json!({"tools":{}});
            }
            if method == "tools/list" && answer["result"]["tools"].is_array() {
                let list = answer["result"]["tools"].as_array_mut().unwrap();
                list.retain(|v| v["name"].as_str().is_some_and(tool_id));
                for item in list {
                    names.insert(item["name"].as_str().ok_or(ERROR)?.into());
                }
                if names.len() > 2048 {
                    return Err(ERROR);
                }
            }
            if method == "tools/call"
                && (!answer["error"].is_null() || answer["result"]["isError"] == true)
            {
                gate.trace("failed", "MCP 도구 실행 실패", &target.name);
            }
            answer
        };
        response["id"] = id;
        output
            .write_all(format!("{response}\n").as_bytes())
            .await
            .map_err(|_| ERROR)?;
    }
    if let Some(Transport::Stdio(_, _, mut guard)) = transport {
        let _ = guard.stop().await;
    }
    Ok(())
}
