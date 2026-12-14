//! Explicit public tunnels. Accept a provider-owned hostname only from the
//! current child, never from local discovery ports, room data, or the browser.
use super::Provider;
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
        Provider::Tailscale => false,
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
        Provider::Tailscale => return None,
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

async fn announce(provider: Provider, target: &str, mut rx: mpsc::Receiver<String>) -> Result<()> {
    let mut host = None;
    let mut connected = provider == Provider::Ngrok;
    while let Some(line) = rx.recv().await {
        if provider == Provider::Cloudflared && line.contains("Registered tunnel connection") {
            connected = true;
        }
        if host.is_none() {
            host = reported_host(provider, &line, target)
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
) -> Result<()> {
    let target = format!("http://127.0.0.1:{port}");
    let mut cmd = Command::new(provider.binary()?);
    match provider {
        Provider::Cloudflared => {
            // Never load a named tunnel from the user's home directory.
            cmd.env("HOME", "/var/empty")
                .args(["tunnel", "--no-autoupdate", "--url", &target]);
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
        }
        Provider::Tailscale => return Err("REMOTE_PUBLIC"),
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
        announce(provider, &target, rx).await?;
        std::future::pending::<Result<()>>().await
    };
    let result = tokio::select! {
        biased;
        _=closed=>Ok(()),
        _=child.wait()=>return Ok(()),
        result=ready=>result,
    };
    let _ = child.kill().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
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
