//! Legacy two-channel SSE. The announced POST address must use the reviewed
//! origin. Both the session query and user headers stay off the command line.
use super::params::Pairs;
use crate::Result;
use hyper::Uri;
use serde_json::{Value, json};
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
};

const ERROR: &str = "CUSTOM_HTTP";
pub(super) struct Stream {
    _process: Child,
    reader: BufReader<ChildStdout>,
    post: String,
}

fn location(url: &str, value: &str) -> Result<String> {
    let uri = url.parse::<Uri>().map_err(|_| ERROR)?;
    let origin = format!(
        "{}://{}",
        uri.scheme_str().ok_or(ERROR)?,
        uri.authority().ok_or(ERROR)?
    );
    let path = value.strip_prefix(&origin).unwrap_or(value);
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.len() > 4096
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-._~?=&%".contains(&b))
        || path
            .split('?')
            .next()
            .unwrap_or_default()
            .split('/')
            .any(|s| matches!(s, "." | ".."))
    {
        return Err(ERROR);
    }
    Ok(format!("{origin}{path}"))
}

async fn launch(
    url: &str,
    headers: &Pairs,
    data: Option<&Value>,
) -> Result<(Child, BufReader<ChildStdout>)> {
    let mut config = format!("url = {}\n", json!(url));
    for (k, v) in headers {
        config.push_str(&format!("header = {}\n", json!(format!("{k}: {v}"))));
    }
    if let Some(data) = data {
        config.push_str(&format!("data-binary = {}\n", json!(data.to_string())));
    }
    let mut proc = Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "-q",
            "--silent",
            "--http1.1",
            "--no-buffer",
            "--globoff",
            "--include",
            "--connect-timeout",
            "12",
            "--max-time",
            if data.is_some() { "30" } else { "7200" },
            "--proto",
            "=http,https",
            "--noproxy",
            "*",
            "-H",
            "Content-Type: application/json",
            "-H",
            "Accept: application/json, text/event-stream",
            "-H",
            "Expect:",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| ERROR)?;
    proc.stdin
        .take()
        .ok_or(ERROR)?
        .write_all(config.as_bytes())
        .await
        .map_err(|_| ERROR)?;
    let mut input = BufReader::new(proc.stdout.take().ok_or(ERROR)?);
    let mut head = (&mut input).take(32768);
    let mut line = String::new();
    head.read_line(&mut line).await.map_err(|_| ERROR)?;
    match line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
    {
        Some(200..=299) => (),
        Some(401 | 403) => return Err("CUSTOM_HTTP_AUTH"),
        _ => return Err(ERROR),
    }
    let mut stream = false;
    loop {
        line.clear();
        if head.read_line(&mut line).await.map_err(|_| ERROR)? == 0 {
            return Err(ERROR);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-type")
                && value
                    .trim()
                    .split(';')
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case("text/event-stream"))
            {
                stream = true;
            }
        }
    }
    if data.is_none() && !stream {
        return Err(ERROR);
    }
    Ok((proc, input))
}

impl Stream {
    async fn event(&mut self) -> Result<(String, String)> {
        let mut kind = String::new();
        let mut payload = String::new();
        let mut input = (&mut self.reader).take(4 * 1024 * 1024);
        loop {
            let mut line = String::new();
            if input.read_line(&mut line).await.map_err(|_| ERROR)? == 0 {
                return Err(ERROR);
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if !payload.is_empty() {
                    return Ok((kind, payload));
                }
                kind.clear();
            } else if let Some(s) = line.strip_prefix("event:") {
                kind = s.trim().into()
            } else if let Some(s) = line.strip_prefix("data:") {
                payload.push_str(s.trim_start());
            }
        }
    }
    pub(super) async fn open(url: &str, headers: &Pairs) -> Result<Self> {
        let (process, reader) = launch(url, headers, None).await?;
        let mut stream = Self {
            _process: process,
            reader,
            post: String::new(),
        };
        let (kind, path) = stream.event().await?;
        if kind != "endpoint" {
            return Err(ERROR);
        }
        stream.post = location(url, path.trim())?;
        Ok(stream)
    }
    pub(super) async fn send(&mut self, headers: &Pairs, row: &Value) -> Result<Value> {
        let _ = launch(&self.post, headers, Some(row)).await?;
        if row["id"].is_null() {
            return Ok(Value::Null);
        }
        for _ in 0..64 {
            let (kind, data) = self.event().await?;
            if !kind.is_empty() && kind != "message" {
                continue;
            }
            let value: Value = serde_json::from_str(&data).map_err(|_| ERROR)?;
            if value["id"] == row["id"] && value.get("method").is_none() {
                return Ok(value);
            }
        }
        Err(ERROR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_origin_change_on_post() {
        let url = "https://example.org/sse";
        assert_eq!(
            location(url, "/msg?id=1").unwrap(),
            "https://example.org/msg?id=1"
        );
        assert!(location(url, "https://example.org/msg?id=1").is_ok());
        for s in [
            "//other.org/msg",
            "https://example.org.evil.org/msg",
            "https://other.org/msg",
            "/m\nheader",
            "/m/../a",
        ] {
            assert!(location(url, s).is_err());
        }
    }
}
