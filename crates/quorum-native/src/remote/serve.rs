//! Foreground tunnels only. Never edit background routes or start Funnel.
//! The remote listener is always separate from the desktop API.
mod options;
mod public;
pub(super) use options::Options;
pub(super) fn valid_origin(url: &str) -> bool {
    options::hostname(url).is_ok()
}
use super::{Access, Store};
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
    Custom = 3,
}
impl Provider {
    pub(super) fn requested(v: &Value) -> Result<Self> {
        if v.as_object().is_none_or(|obj| {
            obj.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "action"
                        | "provider"
                        | "confirmed"
                        | "publicConfirmed"
                        | "customUrl"
                        | "tunnelToken"
                        | "clearTunnelToken"
                        | "installCloudflared"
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
                Some("custom") => Self::Custom,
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
            Self::Custom => "custom",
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
            "ngrok":Self::Ngrok.binary().is_ok(),"custom":true
        })
    }
}

async fn install_cloudflared() -> Result<()> {
    use std::process::Stdio;
    if !cfg!(all(target_os = "macos", not(test))) || !crate::web::studio_available() {
        return Err("REMOTE_INSTALL");
    }
    let brew = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .ok_or("REMOTE_INSTALL")?;
    let mut command = Command::new(brew);
    command
        .args(["install", "--formula", "cloudflared"])
        .current_dir("/")
        .env_clear()
        .env("HOME", tools::home()?)
        .env(
            "PATH",
            "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        )
        .env("NONINTERACTIVE", "1")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_INSTALL_CLEANUP", "1")
        .env("HOMEBREW_NO_ANALYTICS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if matches!(timeout(Duration::from_secs(180),command.status()).await,Ok(Ok(status)) if status.success())
        && Provider::Cloudflared.binary().is_ok()
    {
        Ok(())
    } else {
        Err("REMOTE_INSTALL")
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
    Some(name)
}

// A registration binds the browser and the selected project to a precise
// authority. Do not strand it on another port when the routing table changes.
fn choose_port(store: &Store, dns: &str, config: &Value) -> Result<u16> {
    let legacy = format!("{dns}:8444");
    let registered = Access::load(store.clone(), "")?.view();
    let bound = |name: &str| {
        registered["devices"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|d| d["host"] == name))
    };
    let port = match (bound(dns), bound(&legacy)) {
        (true, true) => return Err("REMOTE_BUSY"),
        (false, true) => 8444,
        (true, false) => 443,
        (false, false) if config.is_object() && available(config, &format!("{dns}:443"), None) => {
            443
        }
        (false, false) => 8444,
    };
    if available(config, &format!("{dns}:{port}"), None) {
        Ok(port)
    } else {
        Err("REMOTE_BUSY")
    }
}

// Only a valid Serve table is evidence that the requested port is free.
// Include foreground and background handlers, Funnel and all virtual hosts.
// Require our own single private foreground route after the CLI starts.
fn available(config: &Value, host: &str, target: Option<&str>) -> bool {
    let Some((_, port @ ("443" | "8444"))) = host.rsplit_once(':') else {
        return false;
    };
    if config.is_null() {
        return port == "8444" && target.is_none();
    }
    if !(config.is_object() && (config["Foreground"].is_null() || config["Foreground"].is_object()))
    {
        return false;
    }
    let applies = |key: &str| {
        key.rsplit_once(':')
            .map_or(port == "443", |(_, p)| p == port)
    };
    let mut matched = false;
    let foreground = config["Foreground"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values());
    for (index, row) in std::iter::once(config).chain(foreground).enumerate() {
        if !row.is_object()
            || (port == "443"
                && row.as_object().is_some_and(|fields| {
                    fields.keys().any(|k| {
                        !matches!(k.as_str(), "TCP" | "Web" | "AllowFunnel" | "Foreground")
                    })
                }))
            || ["TCP", "Web", "AllowFunnel"]
                .iter()
                .any(|key| !row[*key].is_null() && !row[*key].is_object())
            || index != 0 && !row["Foreground"].is_null()
            || row["AllowFunnel"]
                .as_object()
                .is_some_and(|o| o.iter().any(|(name, v)| applies(name) && v != false))
        {
            return false;
        }
        let count = row["Web"]
            .as_object()
            .map_or(0, |o| o.keys().filter(|k| applies(k)).count());
        if row["TCP"].get(port).is_none() && count == 0 {
            continue;
        }
        let Some(destination) = target else {
            return false;
        };
        let handlers = &row["Web"][host]["Handlers"];
        if index == 0
            || matched
            || count != 1
            || row["TCP"][port]["HTTPS"] != true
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
    pub guard: Option<ChildGuard>,
    pub listener: TcpListener,
    pub lifetime: Option<ChildStdin>,
}

impl Tunnel {
    pub(super) async fn start(
        provider: Provider,
        options: &Options,
        store: &Store,
    ) -> Result<Self> {
        let port = if provider == Provider::Custom || !options.token.is_empty() {
            options::FIXED_PORT
        } else {
            0
        };
        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|_| "REMOTE_SERVE")?;
        if provider == Provider::Custom {
            return Ok(Self {
                host: options.host.clone(),
                listener,
                guard: None,
                lifetime: None,
            });
        }
        if options.install && provider == Provider::Cloudflared && provider.binary().is_err() {
            install_cloudflared().await?;
        }
        let exe = provider.binary()?;
        let private_host = if provider == Provider::Tailscale {
            let state = query(&exe, &["status", "--json"])
                .await
                .map_err(|_| "REMOTE_OFFLINE")?;
            let host = public_host(&state).ok_or("REMOTE_OFFLINE")?;
            let current = query(&exe, &["serve", "status", "--json"]).await?;
            let port = choose_port(store, &host, &current)?;
            Some((host, port))
        } else {
            None
        };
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
        let settings = serde_json::to_vec(options).map_err(|_| "REMOTE_CONFIG")?;
        let mut nonce = [0; 16];
        timeout(Duration::from_secs(3), async {
            stdin.write_u16(listener.local_addr()?.port()).await?;
            stdin.write_u8(provider as u8).await?;
            stdout.read_exact(&mut nonce).await?;
            let (mut peer, _) = listener.accept().await?;
            peer.write_all(&nonce).await?;
            stdin.write_u16(settings.len() as u16).await?;
            stdin.write_all(&settings).await?;
            if let Some((_, port)) = &private_host {
                stdin.write_u16(*port).await?;
            }
            Ok::<(), std::io::Error>(())
        })
        .await
        .map_err(|_| "REMOTE_SERVE")?
        .map_err(|_| "REMOTE_SERVE")?;
        let host = if let Some((dns, port)) = private_host {
            let host = format!("{dns}:{port}");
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
            if port == 443 { dns } else { host }
        } else {
            let ready = async {
                let len = stdout.read_u8().await.map_err(|_| "REMOTE_PUBLIC")?;
                if len == 0 && provider == Provider::Cloudflared {
                    return Err("REMOTE_RATE_LIMIT");
                }
                let mut data = vec![0; usize::from(len)];
                stdout
                    .read_exact(&mut data)
                    .await
                    .map_err(|_| "REMOTE_PUBLIC")?;
                let host = String::from_utf8(data).map_err(|_| "REMOTE_PUBLIC")?;
                if options.host.is_empty() {
                    public::check_host(provider, &host)?;
                } else if options.host != host {
                    return Err("REMOTE_PUBLIC");
                }
                Ok(host)
            };
            tokio::select! {
                biased;
                result=timeout(Duration::from_secs(30),ready)=>result.map_err(|_|"REMOTE_PUBLIC")??,
                _=guard.leader()=>return Err("REMOTE_PUBLIC"),
            }
        };
        Ok(Self {
            host,
            guard: Some(guard),
            listener,
            lifetime: Some(stdin),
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
    let mut len = [0; 2];
    input.read_exact(&mut len).map_err(|_| "REMOTE_SERVE")?;
    let mut data = vec![0; usize::from(u16::from_be_bytes(len))];
    input.read_exact(&mut data).map_err(|_| "REMOTE_SERVE")?;
    let options: Options = serde_json::from_slice(&data).map_err(|_| "REMOTE_SERVE")?;
    options.validate(provider)?;
    if !options.token.is_empty() && addr.1 != options::FIXED_PORT {
        return Err("REMOTE_SERVE");
    }
    let mut selected = [0; 2];
    if provider == Provider::Tailscale {
        input
            .read_exact(&mut selected)
            .map_err(|_| "REMOTE_SERVE")?;
    }
    let (notify, closed) = tokio::sync::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _ = input.read_exact(&mut [0; 1]);
        drop(notify);
    });
    if provider != Provider::Tailscale {
        return public::watch(provider, addr.1, closed, options).await;
    }
    let port = u16::from_be_bytes(selected);
    if !matches!(port, 443 | 8444) {
        return Err("REMOTE_SERVE");
    }
    let exe = executable()?;
    // Recheck after the ownership handshake. A concurrent Serve change
    // must never be "fixed" by removing or reconfiguring a competing route.
    let current = query(&exe, &["serve", "status", "--json"]).await?;
    if !available(&current, &format!("local:{port}"), None) {
        return Err("REMOTE_BUSY");
    }
    // Inherit the helper's process group. All three streams must be
    // disconnected from the parent lifetime pipe.
    let mut process = Command::new(exe)
        .args([
            "serve",
            &format!("--https={port}"),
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
        assert_eq!(public_host(&status).unwrap(), "node.demo.ts.net");
        status["BackendState"] = json!("NeedsLogin");
        assert!(public_host(&status).is_none());
    }

    #[test]
    fn default_https_respects_existing_registrations_and_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::fixture(dir.path());
        let dns = "mac.mock.ts.net";
        let free = json!({});
        let occupied = json!({"TCP":{"443":{"HTTPS":true}}});
        let other = json!({"Foreground":{"q":{"Web":{"other.ts.net:443":{"Handlers":{}}}}}});
        let funnel = json!({"AllowFunnel":{"mac.mock.ts.net:443":true}});
        assert_eq!(choose_port(&store, dns, &free), Ok(443));
        for table in [&occupied, &other, &funnel] {
            assert_eq!(choose_port(&store, dns, table), Ok(8444));
        }
        assert_eq!(
            choose_port(&store, dns, &json!({"TCP":[]})),
            Err("REMOTE_BUSY")
        );
        assert_eq!(
            choose_port(&store, dns, &json!({"TCP":{"443":{},"8444":{}}})),
            Err("REMOTE_BUSY")
        );
        let mut access = Access::load(store.clone(), "mac.mock.ts.net:8444").unwrap();
        let code = access.issue("shared", false).unwrap();
        access.redeem(&json!({"code":code,"name":"phone"})).unwrap();
        assert_eq!(choose_port(&store, dns, &free), Ok(8444));
        assert_eq!(
            choose_port(&store, dns, &json!({"TCP":{"8444":{}}})),
            Err("REMOTE_BUSY")
        );
        access.revoke_all().unwrap();
        let mut access = Access::load(store.clone(), dns).unwrap();
        let code = access.issue("shared", false).unwrap();
        access.redeem(&json!({"code":code,"name":"phone"})).unwrap();
        assert_eq!(choose_port(&store, dns, &occupied), Err("REMOTE_BUSY"));
        assert_eq!(choose_port(&store, dns, &free), Ok(443));
    }

    #[test]
    fn default_port_requires_one_private_foreground_destination() {
        let host = "mac.mock.ts.net:443";
        let target = "http://127.0.0.1:46782";
        let mut table = json!({"Foreground":{"one":{"TCP":{"443":{"HTTPS":true}},"Web":{(host):{"Handlers":{"/":{"Proxy":target}}}}}}});
        assert!(available(&table, host, Some(target)));
        assert!(!available(&table, host, None));
        table["Foreground"]["one"]["Web"]["another.ts.net:443"] = json!({});
        assert!(!available(&table, host, Some(target)));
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
