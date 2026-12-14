//! One private invocation per tool. The host checks policy before launching
//! this process. Never reinterpret a Git argument or MCP command as a shell.
use crate::{Event, Result, child, probe};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, future::Future, io::ErrorKind, path::Path};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::mpsc,
    time::{Duration, timeout},
};

pub type Output = mpsc::Sender<Event>;

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Git,
    Gh,
    Shell,
    Node,
    Tsc,
    Mcp,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    version: u8,
    kind: Kind,
    program: String,
    args: Vec<String>,
    env: HashMap<String, String>,
    max_buffer: Option<usize>,
    name: Option<String>,
}

fn valid(req: &Request) -> bool {
    if req.version != 1
        || req.program.is_empty()
        || req.program.contains('\0')
        || req.args.iter().any(|s| s.contains('\0'))
    {
        return false;
    }
    match req.kind {
        Kind::Git => req.program == "git",
        Kind::Gh => req.program == "gh",
        Kind::Shell => req.program == "/bin/sh" && req.args.len() == 2 && req.args[0] == "-lc",
        Kind::Node => {
            Path::new(&req.program).is_absolute() && req.args.len() == 2 && req.args[0] == "--check"
        }
        Kind::Tsc => {
            req.program == "npx"
                && req.args == ["--no-install", "tsc", "--noEmit", "--pretty", "false"]
        }
        Kind::Mcp => req.name.is_some(),
    }
}

pub async fn emit(output: &Output, value: Value) -> Result<()> {
    output
        .send(Event::Line { value })
        .await
        .map_err(|_| "host disconnected")
}

async fn pipe(
    mut reader: impl AsyncRead + Unpin,
    stream: &str,
    output: &Output,
    limit: Option<usize>,
) -> Result<()> {
    let mut buf = vec![0; 32768];
    let mut total = 0usize;
    loop {
        let n = reader
            .read(&mut buf)
            .await
            .map_err(|_| "tool read failed")?;
        if n == 0 {
            return Ok(());
        }
        total = total.saturating_add(n);
        if limit.is_some_and(|max| total > max) {
            return Err("buffer");
        }
        emit(
            output,
            json!({"stream":stream,"data":STANDARD.encode(&buf[..n])}),
        )
        .await?;
    }
}

async fn execute(
    req: &Request,
    output: &Output,
    child: &mut child::ChildGuard,
    stdout: tokio::process::ChildStdout,
    stderr: tokio::process::ChildStderr,
) -> Result<Option<i32>> {
    let limit = if req.kind == Kind::Shell {
        None
    } else {
        Some(req.max_buffer.unwrap_or(1_048_576).min(32 * 1024 * 1024))
    };
    let pipes = async {
        tokio::try_join!(
            pipe(stdout, "stdout", output, limit),
            pipe(stderr, "stderr", output, limit)
        )?;
        Ok::<_, &'static str>(())
    };
    tokio::pin!(pipes);
    let status = tokio::select! {
        result=&mut pipes=>{result?;child.leader().await}
        status=child.leader()=>{
            // A process that exits before its last write is read must not
            // lose the final diff, verification marker or error message.
            timeout(Duration::from_secs(1),&mut pipes).await.map_err(|_|"drain")??;
            status
        }
    };
    Ok(status.map_err(|_| "tool wait failed")?.code())
}

pub async fn run(
    header: Value,
    output: &Output,
    shutdown: impl Future<Output = ()>,
) -> Result<Event> {
    let req: Request = serde_json::from_value(header).map_err(|_| "invalid tool request")?;
    if !valid(&req) {
        return Err("invalid tool request");
    }
    let cwd = std::env::current_dir().map_err(|_| "missing working directory")?;
    let mut command = Command::new(&req.program);
    command.env_clear().envs(req.env.iter().filter(|(k, _)| {
        !matches!(
            k.as_str(),
            "QUORUM_DATA_DIR"
                | "HABLYU_DATA_DIR"
                | "QUORUM_AUTH_DIR"
                | "QUORUM_LOCAL_AUTH_DIALOG"
                | "QUORUM_LOCAL_TOKEN"
        )
    }));
    let child::AgentChild {
        mut guard,
        stdin,
        stdout,
        stderr,
    } = child::spawn_command(command, &req.args, &cwd).map_err(|e| match e.kind() {
        ErrorKind::NotFound => "missing",
        ErrorKind::PermissionDenied => "permission",
        _ => "process",
    })?;
    let result = tokio::select! {
        biased;
        _=shutdown=>Err("cancelled"),
        result=async{
            if req.kind==Kind::Mcp {
                tokio::spawn(async move {
                    let mut diagnostics=stderr;
                    let _=tokio::io::copy(&mut diagnostics,&mut tokio::io::sink()).await;
                });
                probe::check(stdin,stdout,req.name.as_deref().unwrap_or_default(),|value|emit(output,value)).await.map(|_|Some(0))
            } else {
                drop(stdin);
                execute(&req,output,&mut guard,stdout,stderr).await
            }
        }=>result
    };
    guard.stop().await.map_err(|_| "tool cleanup failed")?;
    Ok(Event::Exit {
        code: result?,
        stderr: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_must_match_their_declared_tool() {
        let mut req: Request = serde_json::from_value(json!({
            "version":1,"kind":"git","program":"git","args":["status"],"env":{}
        }))
        .unwrap();
        assert!(valid(&req));
        req.program = "/bin/sh".into();
        assert!(!valid(&req));
        req.kind = Kind::Node;
        req.args = vec!["-e".into(), "unexpected".into()];
        assert!(!valid(&req));
        req.kind = Kind::Shell;
        assert!(!valid(&req));
        req.args[0] = "-lc".into();
        assert!(valid(&req));
        req.args[1].push('\0');
        assert!(!valid(&req));
    }
}
