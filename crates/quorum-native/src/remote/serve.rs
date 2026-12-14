//! Foreground tunnels only. Never edit background routes or start Funnel.
//! An isolated random loopback listener is the only destination passed to a CLI.
mod public;
use crate::{Result, tools};
use quorum_process::child::{self, AgentChild, ChildGuard};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::{ChildStdin, Command},
    time::{sleep, timeout},
};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Provider {
    Tailscale = 0,
    Cloudflared = 1,
    Ngrok = 2,
}
impl Provider {
    pub(super) fn requested(v: &Value) -> Result<Self> {
        if v.as_object().is_none_or(|obj| {
            obj.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "action" | "provider" | "confirmed" | "publicConfirmed"
                )
            })
        }) {
            return Err("INVALID_INPUT");
        }
        let provider = match v.get("provider") {
            None => Self::Tailscale,
            Some(value) => match value.as_str() {
                Some("tailscale") => Self::Tailscale,
                Some("cloudflared") => Self::Cloudflared,
                Some("ngrok") => Self::Ngrok,
                _ => return Err("INVALID_INPUT"),
            },
        };
        if provider != Self::Tailscale && v["publicConfirmed"] != true {
            return Err("REMOTE_PUBLIC_CONFIRM");
        }
        Ok(provider)
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Tailscale => "tailscale",
            Self::Cloudflared => "cloudflared",
            Self::Ngrok => "ngrok",
        }
    }

    fn binary(self) -> Result<PathBuf> {
        if self == Self::Tailscale {
            executable()
        } else {
            tools::locate(self.name()).map_err(|_| "REMOTE_MISSING")
        }
    }

    pub(super) fn installed() -> Value {
        serde_json::json!({
            "tailscale": Self::Tailscale.binary().is_ok(),
            "cloudflared":Self::Cloudflared.binary().is_ok(),
            "ngrok":Self::Ngrok.binary().is_ok()
        })
    }
}

pub fn executable() -> Result<PathBuf> {
    if let Ok(path) = tools::locate("tailscale") {
        return Ok(path);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        let bundled = PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
        if bundled
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        {
            return Ok(bundled);
        }
    }
    Err("REMOTE_MISSING")
}

fn cli(exe: &Path, args: &[&str]) -> Result<AgentChild> {
    let mut cmd = Command::new(exe);
    cmd.env_clear();
    for key in ["HOME", "USER", "LANG", "PATH", "TMPDIR"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    let args = args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    child::spawn_command(cmd, &args, &tools::home()?).map_err(|_| "REMOTE_SERVE")
}

async fn query(exe: &Path, args: &[&str]) -> Result<Value> {
    let AgentChild {
        stdin,
        stdout,
        mut stderr,
        mut guard,
    } = cli(exe, args)?;
    drop(stdin);
    let mut data = vec![];
    let mut discard = tokio::io::sink();
    let mut source = stdout.take(4 * 1024 * 1024 + 1);
    let result = timeout(Duration::from_secs(4), async {
        tokio::try_join!(
            guard.leader(),
            source.read_to_end(&mut data),
            tokio::io::copy(&mut stderr, &mut discard)
        )
    })
    .await;
    guard.stop().await.map_err(|_| "REMOTE_SERVE")?;
    match result {
        Ok(Ok((exit, count, _))) if exit.success() && count <= 4 * 1024 * 1024 => {
            serde_json::from_slice(&data).map_err(|_| "REMOTE_SERVE")
        }
        _ => Err("REMOTE_SERVE"),
    }
}

fn public_host(status: &Value) -> Option<String> {
    if status["BackendState"] != "Running" {
        return None;
    }
    let name = status["Self"]["DNSName"]
        .as_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if !name.ends_with(".ts.net")
        || name.len() > 253
        || name.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    Some(format!("{name}:8444"))
}

// All status checks use Serve's actual routing table, never a success banner.
// Fail closed on competing foreground routes, public ingress or other handlers.
fn available(config: &Value, host: &str, target: Option<&str>) -> bool {
    if config.is_null() {
        return target.is_none();
    }
    if !config.is_object() {
        return false;
    }
    let applies = |key: &str| key.ends_with(":8444");
    let mut matched = false;
    let foreground = config["Foreground"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values());
    for (index, row) in std::iter::once(config).chain(foreground).enumerate() {
        if row["AllowFunnel"].as_object().is_some_and(|o| {
            o.iter()
                .any(|(name, value)| applies(name) && value != false)
        }) {
            return false;
        }
        if row["TCP"].get("8444").is_none()
            && !row["Web"]
                .as_object()
                .is_some_and(|o| o.keys().any(|k| applies(k)))
        {
            continue;
        }
        let Some(destination) = target else {
            return false;
        };
        let handlers = &row["Web"][host]["Handlers"];
        if index == 0
            || matched
            || row["TCP"]["8444"]["HTTPS"] != true
            || handlers.as_object().is_none_or(|o| o.len() != 1)
            || handlers["/"]["Proxy"]
                .as_str()
                .is_none_or(|url| url.trim_end_matches('/') != destination)
        {
            return false;
        }
        matched = true;
    }
    matched == target.is_some()
}

pub struct Tunnel {
    pub host: String,
    pub guard: ChildGuard,
    pub listener: TcpListener,
    pub lifetime: ChildStdin,
}

impl Tunnel {
    pub(super) async fn start(provider: Provider) -> Result<Self> {
        let exe = provider.binary()?;
        let private_host = if provider == Provider::Tailscale {
            let state = query(&exe, &["status", "--json"])
                .await
                .map_err(|_| "REMOTE_OFFLINE")?;
            let host = public_host(&state).ok_or("REMOTE_OFFLINE")?;
            let current = query(&exe, &["serve", "status", "--json"]).await?;
            if !available(&current, &host, None) {
                return Err("REMOTE_BUSY");
            }
            Some(host)
        } else {
            None
        };
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|_| "REMOTE_SERVE")?;
        let target = format!(
            "http://{}",
            listener.local_addr().map_err(|_| "REMOTE_SERVE")?
        );
        let AgentChild {
            mut stdin,
            mut stdout,
            mut guard,
            ..
        } = cli(
            &std::env::current_exe().map_err(|_| "REMOTE_SERVE")?,
            &["watch-serve"],
        )?;
        // The private pipe carries the ephemeral port and a nonce. Require
        // proof that the listening socket is ours before publishing it.
        let mut nonce = [0; 16];
        timeout(Duration::from_secs(3), async {
            stdin.write_u16(listener.local_addr()?.port()).await?;
            stdin.write_u8(provider as u8).await?;
            stdout.read_exact(&mut nonce).await?;
            let (mut peer, _) = listener.accept().await?;
            peer.write_all(&nonce).await
        })
        .await
        .map_err(|_| "REMOTE_SERVE")?
        .map_err(|_| "REMOTE_SERVE")?;
        let host = if let Some(host) = private_host {
            let ready = async {
                loop {
                    sleep(Duration::from_millis(160)).await;
                    let status = query(&exe, &["serve", "status", "--json"]).await?;
                    if available(&status, &host, Some(&target)) {
                        return Ok(());
                    }
                }
            };
            tokio::select! {
                biased;
                _=guard.leader()=>return Err("REMOTE_SERVE"),
                result=timeout(Duration::from_secs(8),ready)=>result.map_err(|_|"REMOTE_SERVE")??,
            }
            host
        } else {
            let ready = async {
                let len = stdout.read_u8().await.map_err(|_| "REMOTE_PUBLIC")?;
                let mut data = vec![0; usize::from(len)];
                stdout
                    .read_exact(&mut data)
                    .await
                    .map_err(|_| "REMOTE_PUBLIC")?;
                let host = String::from_utf8(data).map_err(|_| "REMOTE_PUBLIC")?;
                public::check_host(provider, &host)?;
                Ok(host)
            };
            tokio::select! {
                biased;
                _=guard.leader()=>return Err("REMOTE_PUBLIC"),
                result=timeout(Duration::from_secs(30),ready)=>result.map_err(|_|"REMOTE_PUBLIC")??,
            }
        };
        Ok(Self {
            host,
            guard,
            listener,
            lifetime: stdin,
        })
    }
}

// A normal shutdown signals the entire private process group. If the host
// is killed, its end of the pipe closes and this helper still stops Serve.
// No caller-supplied argument, host address or command is accepted.
pub async fn watch_serve() -> Result<()> {
    use nix::{
        sys::signal::{Signal, kill},
        unistd::Pid,
    };
    use std::io::{IsTerminal, Read, Write};
    use std::process::Stdio;
    let mut input = std::io::stdin();
    if input.is_terminal() {
        return Err("REMOTE_SERVE");
    }
    let mut port = [0; 2];
    let nonce = uuid::Uuid::new_v4();
    input.read_exact(&mut port).map_err(|_| "REMOTE_SERVE")?;
    let mut kind = [0];
    input.read_exact(&mut kind).map_err(|_| "REMOTE_SERVE")?;
    let provider = match kind[0] {
        0 => Provider::Tailscale,
        1 => Provider::Cloudflared,
        2 => Provider::Ngrok,
        _ => return Err("REMOTE_SERVE"),
    };
    std::io::stdout()
        .write_all(nonce.as_bytes())
        .and_then(|_| std::io::stdout().flush())
        .map_err(|_| "REMOTE_SERVE")?;
    let addr = (std::net::Ipv4Addr::LOCALHOST, u16::from_be_bytes(port));
    let mut challenge = [0; 16];
    timeout(Duration::from_secs(3), async {
        TcpStream::connect(addr)
            .await?
            .read_exact(&mut challenge)
            .await
    })
    .await
    .map_err(|_| "REMOTE_SERVE")?
    .map_err(|_| "REMOTE_SERVE")?;
    if &challenge != nonce.as_bytes() {
        return Err("REMOTE_SERVE");
    }
    let (notify, closed) = tokio::sync::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _ = input.read_exact(&mut [0; 1]);
        drop(notify);
    });
    if provider != Provider::Tailscale {
        return public::watch(provider, addr.1, closed).await;
    }
    // Inherit the helper's process group. All three streams must be
    // disconnected from the parent lifetime pipe.
    let mut process = Command::new(executable()?)
        .args([
            "serve",
            "--https=8444",
            &format!("http://127.0.0.1:{}", addr.1),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "REMOTE_SERVE")?;
    tokio::select! {
        _=process.wait()=>{},
        _=closed=>{
            if let Some(pid)=process.id(){
                let _=kill(Pid::from_raw(pid as i32),Signal::SIGTERM);
                if timeout(Duration::from_millis(1000),process.wait()).await.is_err(){
                    let _=process.kill().await;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn require_running_tailnet_and_valid_magic_dns() {
        for name in [
            "a.invalid",
            "x.ts.net:8444",
            "x@abc.ts.net",
            "a..ts.net",
            "a.b/evil.ts.net",
            "a-.ts.net",
        ] {
            assert!(
                public_host(&json!({"BackendState":"Running","Self":{"DNSName":name}})).is_none()
            );
        }
        let mut status = json!({"BackendState":"Running","Self":{"DNSName":"Node.demo.ts.net."}});
        assert_eq!(public_host(&status).unwrap(), "node.demo.ts.net:8444");
        status["BackendState"] = json!("NeedsLogin");
        assert!(public_host(&status).is_none());
    }

    #[test]
    fn require_exact_private_foreground_route() {
        let host = "host.example.ts.net:8444";
        let target = "http://127.0.0.1:55555";
        let route = json!({"TCP":{"8444":{"HTTPS":true}},"Web":{(host):{"Handlers":{"/":{"Proxy":target}}}}});
        let current = json!({"Foreground":{"a":route}});
        assert!(available(&json!({}), host, None));
        assert!(available(
            &json!({"TCP":{"443":{"HTTPS":true}}}),
            host,
            None
        ));
        assert!(!available(&route, host, None));
        assert!(!available(&route, host, Some(target)));
        assert!(!available(&current, host, None));
        assert!(!available(&current, host, Some("http://127.0.0.1:1234")));
        assert!(available(&current, host, Some(target)));
        let mut funnel = current.clone();
        funnel["AllowFunnel"] = json!({(host):true});
        assert!(!available(&funnel, host, Some(target)));
        let mut shadow = current.clone();
        shadow["Foreground"]["a"]["Web"][host]["Handlers"]["/api"] =
            json!({"Proxy":"http://127.0.0.1:443"});
        assert!(!available(&shadow, host, Some(target)));
        let mut duplicate = current;
        duplicate["Foreground"]["b"] = route;
        assert!(!available(&duplicate, host, Some(target)));
    }
}
