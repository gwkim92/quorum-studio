//! The Rust process owns the only TCP listener. The host accepts authenticated
//! internal requests on one temporary Unix socket and retains the app policies.
#![forbid(unsafe_code)]

mod assets;
mod bridge;
mod events;
mod ingress;
mod media;

use assets::{Asset, Assets};
use hyper::{header::HeaderValue, server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Deserialize;
use std::io::{self, BufRead, Read, Write};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Semaphore, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{Duration, timeout};

type Result<T> = std::result::Result<T, &'static str>;
const MAX_CONFIG: u64 = 1024 * 1024;
const MAX_CONNECTIONS: usize = 128;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Launch {
    version: u8,
    #[serde(default)]
    port: u16,
    secret: String,
    proxy_headers: Vec<String>,
    assets: Vec<Asset>,
    attachments_root: Option<PathBuf>,
}

struct Server {
    socket: PathBuf,
    secret: HeaderValue,
    port: u16,
    proxy_headers: Vec<String>,
    assets: Assets,
    attachments: Option<Arc<std::fs::File>>,
    uploads: Semaphore,
}

fn launch(input: impl BufRead) -> Result<Launch> {
    let mut data = Vec::new();
    input
        .take(MAX_CONFIG + 1)
        .read_until(b'\n', &mut data)
        .map_err(|_| "cannot read configuration")?;
    if data.len() as u64 > MAX_CONFIG || data.last() != Some(&b'\n') {
        return Err("invalid configuration");
    }
    let config: Launch = serde_json::from_slice(&data).map_err(|_| "invalid configuration")?;
    if config.version != 1
        || config.secret.len() != 64
        || !config.secret.bytes().all(|b| b.is_ascii_hexdigit())
        || config.proxy_headers.is_empty()
    {
        return Err("unsupported configuration");
    }
    Ok(config)
}

// Only start accepting connections after the application has taken its data
// lock and finished initialization. EOF also shuts down an orphaned listener.
fn control() -> (oneshot::Receiver<()>, oneshot::Receiver<()>) {
    let (start, ready) = oneshot::channel();
    let (closed, done) = oneshot::channel();
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        let mut ack = [0; 6];
        if input.read_exact(&mut ack).is_ok() && &ack == b"ready\n" {
            let _ = start.send(());
            let _ = input.read(&mut [0]);
        }
        let _ = closed.send(());
    });
    (ready, done)
}

async fn serve(
    listener: TcpListener,
    state: Arc<Server>,
    mut done: oneshot::Receiver<()>,
) -> Result<()> {
    let mut term = signal(SignalKind::terminate()).map_err(|_| "signal handler unavailable")?;
    let mut interrupt =
        signal(SignalKind::interrupt()).map_err(|_| "signal handler unavailable")?;
    let (stop, drain) = watch::channel(false);
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut done => break,
            _ = term.recv() => break,
            _ = interrupt.recv() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => (),
            result = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                let (socket, _) = result.map_err(|_| "loopback accept failed")?;
                let _ = socket.set_nodelay(true);
                let state = state.clone();
                let mut drain = drain.clone();
                connections.spawn(async move {
                    let service = service_fn(move |request| bridge::respond(request, state.clone()));
                    let connection = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(15))
                        .max_header_size(16 * 1024)
                        .max_headers(128)
                        .serve_connection(TokioIo::new(socket), service);
                    tokio::pin!(connection);
                    tokio::select! {
                        _ = &mut connection => (),
                        _ = drain.changed() => {
                            connection.as_mut().graceful_shutdown();
                            let _ = connection.await;
                        }
                    }
                });
            }
        }
    }
    drop(listener);
    let _ = stop.send(true);
    let _ = timeout(Duration::from_secs(2), async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    Ok(())
}

async fn run() -> Result<()> {
    let config = launch(io::stdin().lock())?;
    // A short private directory also fits macOS's sockaddr_un even when
    // TMPDIR is already longer than the platform's socket path limit.
    let dir = tempfile::Builder::new()
        .prefix("quorum-http-")
        .rand_bytes(12)
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in("/tmp")
        .map_err(|_| "cannot create private directory")?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
        .await
        .map_err(|_| "cannot bind loopback")?;
    let port = listener
        .local_addr()
        .map_err(|_| "missing loopback address")?
        .port();
    let mut secret = HeaderValue::from_str(&config.secret).map_err(|_| "invalid configuration")?;
    secret.set_sensitive(true);
    let state = Arc::new(Server {
        socket: dir.path().join("api.sock"),
        port,
        secret,
        assets: Assets::load(config.assets)?,
        attachments: config.attachments_root.map(media::root).transpose()?,
        proxy_headers: config.proxy_headers,
        uploads: Semaphore::new(6),
    });
    let (ready, done) = control();
    let init = serde_json::json!({"version":1,"port":port,"socket":state.socket});
    writeln!(io::stdout().lock(), "{init}").map_err(|_| "host disconnected")?;
    timeout(Duration::from_secs(60), ready)
        .await
        .map_err(|_| "startup timeout")?
        .map_err(|_| "host disconnected")?;
    serve(listener, state, done).await
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("Quorum HTTP: {reason}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_requires_a_bounded_private_configuration() {
        let valid = serde_json::json!({
            "version": 1, "secret":"a".repeat(64), "proxyHeaders":["via"], "assets":[]
        });
        assert_eq!(launch(format!("{valid}\n").as_bytes()).unwrap().port, 0);
        let mut installed = valid.clone();
        installed["port"] = serde_json::json!(4387);
        assert_eq!(
            launch(format!("{installed}\n").as_bytes()).unwrap().port,
            4387
        );
        assert!(launch(valid.to_string().as_bytes()).is_err());
        for (field, value) in [
            ("secret", serde_json::json!("abc")),
            ("version", serde_json::json!(2)),
            ("port", serde_json::json!(65536)),
            ("host", serde_json::json!("0.0.0.0")),
            ("proxyHeaders", serde_json::json!([])),
        ] {
            let mut altered = valid.clone();
            altered[field] = value;
            assert!(launch(format!("{altered}\n").as_bytes()).is_err());
        }
        assert!(launch(io::BufReader::new(io::repeat(b'a'))).is_err());
    }
}
