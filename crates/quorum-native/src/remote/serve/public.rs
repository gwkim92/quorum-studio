//! Temporary names must come from the current child and belong to the chosen
//! provider. Fixed origins require explicit local approval and exact matching.
use super::{Options, Provider};
use crate::Result;
use serde_json::Value;
use std::{io::Write, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
};

pub(super) fn check_host(provider: Provider, host: &str) -> Result<()> {
    let (label, suffix) = host.split_once('.').ok_or("REMOTE_PUBLIC")?;
    let accepted = match provider {
        Provider::Cloudflared => suffix == "trycloudflare.com",
        Provider::Ngrok => matches!(
            suffix,
            "ngrok-free.app" | "ngrok-free.dev" | "ngrok.app" | "ngrok.io" | "ngrok.dev"
        ),
        Provider::Tailscale | Provider::Custom => false,
    };
    if !accepted
        || label.is_empty()
        || label.len() > 63
        || label.starts_with('-')
        || label.ends_with('-')
        || !label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("REMOTE_PUBLIC");
    }
    Ok(())
}

fn reported_host(provider: Provider, line: &str, target: &str) -> Option<String> {
    let log: Value;
    let urls = match provider {
        Provider::Cloudflared => line.split_ascii_whitespace().collect::<Vec<_>>(),
        Provider::Ngrok => {
            log = serde_json::from_str(line).ok()?;
            if log["msg"] != "started tunnel"
                || log["addr"].as_str()?.trim_end_matches('/') != target
            {
                return None;
            }
            vec![log["url"].as_str()?]
        }
        Provider::Tailscale | Provider::Custom => return None,
    };
    urls.into_iter()
        .filter_map(|word| word.strip_prefix("https://"))
        .map(|host| host.strip_suffix('/').unwrap_or(host))
        .find(|host| check_host(provider, host).is_ok())
        .map(str::to_string)
}

// Bound individual lines as well as queued output, and keep draining both
// pipes once the hostname is known. No CLI text is forwarded to the host.
async fn read_logs(source: impl AsyncRead + Unpin, tx: mpsc::Sender<String>) {
    let mut input = BufReader::new(source);
    while !tx.is_closed() {
        let mut line = String::new();
        match (&mut input).take(16_385).read_line(&mut line).await {
            Ok(1..=16_384) => {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
            _ => return,
        }
    }
    let _ = tokio::io::copy(&mut input, &mut tokio::io::sink()).await;
}

// Older cloudflared versions report a per-connection identifier instead
// of "Registered tunnel connection". A published URL alone is not readiness.
fn registered(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower
        .match_indices("registered tunnel connection")
        .any(|(i, _)| {
            lower[..i]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric())
        })
    {
        return true;
    }
    lower.split("connection ").skip(1).any(|text| {
        text.split_once(" registered").is_some_and(|(id, rest)| {
            uuid::Uuid::parse_str(id).is_ok()
                && rest
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_ascii_alphanumeric())
        })
    })
}

fn limited(line: &str) -> bool {
    let text = line.to_ascii_lowercase();
    text.contains("too many requests")
        || text.contains("rate limit")
        || text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|s| s == "429")
}

async fn announce(
    provider: Provider,
    target: &str,
    expected: &str,
    mut rx: mpsc::Receiver<String>,
) -> Result<()> {
    let mut host = None;
    let mut connected = provider == Provider::Ngrok;
    while let Some(line) = rx.recv().await {
        if provider == Provider::Cloudflared && limited(&line) {
            // A zero-length hostname is reserved for rate limiting.
            let mut stdout = std::io::stdout().lock();
            stdout
                .write_all(&[0])
                .and_then(|_| stdout.flush())
                .map_err(|_| "REMOTE_PUBLIC")?;
            return Err("REMOTE_RATE_LIMIT");
        }
        if provider == Provider::Cloudflared && registered(&line) {
            connected = true;
        }
        if host.is_none() {
            host = if expected.is_empty() {
                reported_host(provider, &line, target)
            } else if provider == Provider::Cloudflared {
                Some(expected.to_owned())
            } else {
                serde_json::from_str::<Value>(&line)
                    .ok()
                    .filter(|v| {
                        v["msg"] == "started tunnel"
                            && v["addr"]
                                .as_str()
                                .is_some_and(|a| a.trim_end_matches('/') == target)
                            && v["url"].as_str().is_some_and(|a| {
                                a.trim_end_matches('/') == format!("https://{expected}")
                            })
                    })
                    .map(|_| expected.to_owned())
            };
        }
        if let (true, Some(host)) = (connected, &host) {
            let mut stdout = std::io::stdout().lock();
            stdout
                .write_all(&[host.len() as u8])
                .and_then(|_| stdout.write_all(host.as_bytes()))
                .and_then(|_| stdout.flush())
                .map_err(|_| "REMOTE_PUBLIC")?;
            return Ok(());
        }
    }
    Err("REMOTE_PUBLIC")
}

pub(super) async fn watch(
    provider: Provider,
    port: u16,
    closed: oneshot::Receiver<()>,
    options: Options,
) -> Result<()> {
    let target = format!("http://127.0.0.1:{port}");
    let mut cmd = Command::new(provider.binary()?);
    match provider {
        Provider::Cloudflared => {
            // Never load a named tunnel from the user's home directory.
            cmd.env("HOME", "/var/empty")
                .args(["tunnel", "--no-autoupdate"]);
            if options.token.is_empty() {
                cmd.args(["--url", &target]);
            } else {
                cmd.env("TUNNEL_TOKEN", &options.token).arg("run");
            }
        }
        Provider::Ngrok => {
            // Use the CLI's existing login. Disable capture of pairing codes,
            // local device tokens and conversations in the traffic inspector.
            cmd.args([
                "http",
                &target,
                "--inspect=false",
                "--log=stdout",
                "--log-format=json",
            ]);
            if !options.host.is_empty() {
                cmd.arg(format!("--url={}", options.host));
            }
        }
        Provider::Tailscale | Provider::Custom => return Err("REMOTE_PUBLIC"),
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "REMOTE_PUBLIC")?;
    let (tx, rx) = mpsc::channel(16);
    tokio::spawn(read_logs(
        child.stdout.take().ok_or("REMOTE_PUBLIC")?,
        tx.clone(),
    ));
    tokio::spawn(read_logs(child.stderr.take().ok_or("REMOTE_PUBLIC")?, tx));
    let ready = async {
        announce(provider, &target, &options.host, rx).await?;
        std::future::pending::<Result<()>>().await
    };
    tokio::pin!(ready);
    let result = tokio::select! {
        biased;
        _=closed=>Ok(()),
        result=&mut ready=>result,
        _=child.wait()=>{
            // Drain the final diagnostic when the CLI exits on a 429.
            let _=tokio::time::timeout(std::time::Duration::from_millis(150),ready).await;
            return Ok(());
        }
    };
    let _ = child.kill().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rate_limit_is_not_a_tunnel_url_or_random_identifier() {
        assert!(limited("ERR statusCode=429"));
        assert!(limited("HTTP 429 Too Many Requests"));
        assert!(!limited("connected, id=14299"));
    }
    #[test]
    fn require_current_or_legacy_registration_confirmation() {
        assert!(registered("INF Registered tunnel connection connIndex=0"));
        assert!(registered(
            "INF Connection 12345678-1234-4123-8123-123456789abc registered"
        ));
        assert!(!registered("INF Connection is not registered"));
        assert!(!registered("INF Unregistered tunnel connection"));
        assert!(!registered("INF https://quick.trycloudflare.com"));
    }

    #[test]
    fn only_https_on_the_selected_provider_and_target() {
        let target = "http://127.0.0.1:45321";
        for line in [
            "https://x.trycloudflare.com.fake",
            "https://x.trycloudflare.com/foo",
            "https://user@x.trycloudflare.com",
            "http://x.trycloudflare.com",
            "https://a.b.trycloudflare.com",
            "https://x.ngrok-free.app",
        ] {
            assert!(reported_host(Provider::Cloudflared, line, target).is_none());
        }
        assert_eq!(
            reported_host(
                Provider::Cloudflared,
                "| https://quick-1.trycloudflare.com |",
                target
            )
            .unwrap(),
            "quick-1.trycloudflare.com"
        );
        let line=serde_json::json!({"msg":"started tunnel","url":"https://a.ngrok-free.app","addr":target}).to_string();
        assert_eq!(
            reported_host(Provider::Ngrok, &line, target).unwrap(),
            "a.ngrok-free.app"
        );
        assert!(reported_host(Provider::Ngrok, &line, "http://127.0.0.1:9999").is_none());
    }
}
