//! A private, single-provider stdio worker. The host selects a trusted absolute
//! CLI path and supplies the approved working directory, environment and flags.
#![forbid(unsafe_code)]

use quorum_process::child;
use quorum_process::probe;
mod session;
mod tools;
mod transport;

use child::AgentChild;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use session::Provider;
use std::path::PathBuf;
use std::process::ExitCode;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Duration, timeout};

type Result<T> = std::result::Result<T, &'static str>;
const DRAIN: Duration = Duration::from_secs(3);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    version: u8,
    provider: Provider,
    program: PathBuf,
    args: Vec<String>,
    session: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Event {
    Line { value: Value },
    Exit { code: Option<i32>, stderr: String },
    Error { reason: &'static str },
}

async fn run(
    mut input: mpsc::Receiver<Result<Value>>,
    disconnected: oneshot::Receiver<()>,
    output: mpsc::Sender<Event>,
) -> Result<Event> {
    let mut term = signal(SignalKind::terminate()).map_err(|_| "signal handler unavailable")?;
    let mut interrupt =
        signal(SignalKind::interrupt()).map_err(|_| "signal handler unavailable")?;
    let shutdown = async {
        tokio::select! {
            _ = disconnected => (),
            _ = term.recv() => (),
            _ = interrupt.recv() => (),
            _ = output.closed() => (),
        }
    };
    tokio::pin!(shutdown);
    let header = tokio::select! {
        biased;
        _ = &mut shutdown => return Err("host disconnected"),
        row = input.recv() => row.ok_or("missing launch request")??,
    };
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--tool-v1")) {
        return tools::run(header, &output, shutdown).await;
    }
    let mut launch: Launch =
        serde_json::from_value(header).map_err(|_| "invalid launch request")?;
    if launch.version != 1 || !launch.program.is_absolute() {
        return Err("unsupported launch request");
    }
    session::prepare_args(launch.provider, &mut launch.args, launch.session.as_deref())?;
    let cwd = std::env::current_dir().map_err(|_| "missing working directory")?;
    let AgentChild {
        mut guard,
        stdin,
        stdout,
        stderr,
    } = child::spawn(&launch.program, &launch.args, &cwd).map_err(|_| "CLI launch failed")?;
    let errors = tokio::spawn(transport::stderr_tail(stderr));
    let bridge = transport::relay(launch.provider, input, output.clone(), stdin, stdout);
    tokio::pin!(bridge);

    // Keep the shutdown path independent of backpressure in either direction.
    // A final Claude result may still be buffered after the child has exited.
    let status = tokio::select! {
        biased;
        _ = &mut shutdown => {
            guard.stop().await.map_err(|_| "CLI cleanup failed")?;
            return Err("host disconnected");
        }
        result = &mut bridge => {
            if let Err(reason) = result {
                let _ = guard.stop().await;
                return Err(reason);
            }
            match timeout(DRAIN, guard.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    let _ = guard.stop().await;
                    return Err("CLI closed stdout without exiting");
                }
            }
        }
        status = guard.wait() => {
            timeout(DRAIN, &mut bridge).await.map_err(|_| "CLI output drain timed out")??;
            status
        }
    }
    .map_err(|_| "CLI wait failed")?;
    let stderr = timeout(DRAIN, errors)
        .await
        .map_err(|_| "CLI stderr drain timed out")?
        .map_err(|_| "CLI stderr failed")?;
    Ok(Event::Exit {
        code: status.code(),
        stderr,
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let (input, disconnected) = transport::host_input();
    let (output, flushed) = transport::host_output();
    let result = run(input, disconnected, output.clone()).await;
    let success = result.is_ok();
    let finish = async {
        let last = result.unwrap_or_else(|reason| Event::Error { reason });
        output.send(last).await.map_err(|_| ())?;
        drop(output);
        flushed.await.map_err(|_| ())
    };
    if matches!(timeout(DRAIN, finish).await, Ok(Ok(()))) && success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
