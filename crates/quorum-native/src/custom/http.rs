//! Streamable HTTP for bounded probes and mediated calls. Never follow redirects
//! or load user curl configuration. Credentials pass only through private stdin.
use crate::Result;
use hyper::Uri;
use serde_json::{Value, json};
use std::{collections::HashSet, net::IpAddr, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;

// Use one unambiguous subset for curl, browser URL parsers and all three CLIs.
// Credentials, query strings, fragments and noncanonical IPs are not portable.
pub(super) fn valid(url: &str) -> bool {
    if url.len() > 2048
        || !super::safe_arg(url)
        || !url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/[]".contains(&b))
    {
        return false;
    }
    let Ok(uri) = url.parse::<Uri>() else {
        return false;
    };
    let (Some(scheme), Some(authority)) = (uri.scheme_str(), uri.authority()) else {
        return false;
    };
    let host = authority.host();
    let socket = if let Some(port) = authority.port_u16() {
        if port == 0 {
            return false;
        }
        format!("{host}:{port}")
    } else {
        host.to_owned()
    };
    if authority.as_str() != socket
        || !url.starts_with(&format!("{scheme}://"))
        || host.len() > 253
        || uri.path().contains(['[', ']'])
        || uri
            .path()
            .split('/')
            .any(|s| matches!(s, "." | "..") || s.starts_with("sk-"))
    {
        return false;
    }
    let address = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let local = if let Ok(ip) = address.parse::<IpAddr>() {
        if ip.is_unspecified() || ip.is_multicast() || ip.is_ipv6() != host.starts_with('[') {
            return false;
        }
        ip.is_loopback()
    } else {
        if host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }) || host.rsplit('.').next().is_none_or(|s| {
            s.bytes().all(|b| b.is_ascii_digit()) || s.to_ascii_lowercase().starts_with("0x")
        }) {
            return false;
        }
        host.eq_ignore_ascii_case("localhost")
    };
    scheme == "https" || (scheme == "http" && local)
}

pub(crate) struct Probe<'a> {
    url: &'a str,
    headers: &'a super::params::Pairs,
    legacy: bool,
    stream: Option<super::sse::Stream>,
    session: Option<String>,
    version: Option<String>,
}

async fn receive(
    mut input: impl AsyncBufRead + Unpin,
    id: Option<u64>,
    session: &mut Option<String>,
    stream: &mut bool,
) -> Result<Value> {
    let mut line = String::new();
    input
        .read_line(&mut line)
        .await
        .map_err(|_| "CUSTOM_HTTP")?;
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse::<u16>().ok())
        .ok_or("CUSTOM_HTTP")?;
    match status {
        200..=299 => (),
        401 | 403 => return Err("CUSTOM_HTTP_AUTH"),
        _ => return Err("CUSTOM_HTTP"),
    }
    if id.is_none() {
        return Ok(Value::Null);
    }
    loop {
        line.clear();
        if input.read_line(&mut line).await.map_err(|_| "protocol")? == 0 || line.len() > 8192 {
            return Err("protocol");
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        let (key, value) = line.split_once(':').ok_or("protocol")?;
        let value = value.trim();
        if key.eq_ignore_ascii_case("content-type") {
            *stream = value
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("text/event-stream");
        }
        if id == Some(1) && key.eq_ignore_ascii_case("mcp-session-id") {
            if session.is_some()
                || value.is_empty()
                || value.len() > 512
                || !value.bytes().all(|b| b.is_ascii_graphic())
            {
                return Err("protocol");
            }
            *session = Some(value.to_owned());
        }
    }
    let mut body = String::new();
    if !*stream {
        input
            .read_to_string(&mut body)
            .await
            .map_err(|_| "protocol")?;
        return serde_json::from_str(&body).map_err(|_| "protocol");
    }
    // Streamable HTTP may leave the connection open after the matching event.
    loop {
        line.clear();
        if input.read_line(&mut line).await.map_err(|_| "protocol")? == 0 {
            return Err("protocol");
        }
        if let Some(data) = line.strip_prefix("data:") {
            body.push_str(data);
        } else if (line == "\r\n" || line == "\n") && !body.is_empty() {
            let reply: Value = serde_json::from_str(&body).map_err(|_| "protocol")?;
            if reply["id"].as_u64() == id {
                return Ok(reply);
            }
            body.clear();
        }
    }
}

impl<'a> Probe<'a> {
    pub(crate) fn connect(url: &'a str, headers: &'a super::params::Pairs, legacy: bool) -> Self {
        Self {
            url,
            headers,
            legacy,
            stream: None,
            session: None,
            version: None,
        }
    }
    pub(crate) async fn exchange(&mut self, request: Value) -> Result<Value> {
        let init = request["method"] == "initialize";
        let result = self.send(Some(request)).await?;
        if init {
            let version = result["result"]["protocolVersion"]
                .as_str()
                .filter(|s| s.len() <= 24 && s.bytes().all(|c| c.is_ascii_digit() || c == b'-'))
                .ok_or("protocol")?;
            self.version = Some(version.into());
        }
        Ok(result)
    }

    async fn send(&mut self, message: Option<Value>) -> Result<Value> {
        if self.legacy {
            let Some(row) = message else {
                self.stream = None;
                return Ok(Value::Null);
            };
            if self.stream.is_none() {
                self.stream = Some(super::sse::Stream::open(self.url, self.headers).await?);
            }
            return self
                .stream
                .as_mut()
                .ok_or("CUSTOM_HTTP")?
                .send(self.headers, &row)
                .await;
        }
        let id = message.as_ref().and_then(|v| v["id"].as_u64());
        // Secrets issued by the server and pagination cursors stay on the
        // private stdin pipe, never in argv, logs, error messages or the room.
        let mut config = format!("url = {}\n", json!(self.url));
        for (key, value) in self.headers {
            config.push_str(&format!("header = {}\n", json!(format!("{key}: {value}"))));
        }
        for (key, value) in [
            ("Mcp-Session-Id", &self.session),
            ("MCP-Protocol-Version", &self.version),
        ] {
            if let Some(value) = value {
                config.push_str(&format!("header = {}\n", json!(format!("{key}: {value}"))));
            }
        }
        if let Some(message) = &message {
            config.push_str(&format!("data-binary = {}\n", json!(message.to_string())));
        } else {
            config.push_str("request = DELETE\n");
        }
        let mut child = Command::new("/usr/bin/curl")
            .env_clear()
            .args([
                "-q",
                "--silent",
                "--http1.1",
                "--no-buffer",
                "--globoff",
                "--include",
                "--max-time",
                if message
                    .as_ref()
                    .is_some_and(|m| m["method"] == "tools/call")
                {
                    "180"
                } else {
                    "15"
                },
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
            .map_err(|_| "CUSTOM_HTTP")?;
        child
            .stdin
            .take()
            .ok_or("CUSTOM_HTTP")?
            .write_all(config.as_bytes())
            .await
            .map_err(|_| "CUSTOM_HTTP")?;
        let source = child
            .stdout
            .take()
            .ok_or("CUSTOM_HTTP")?
            .take(MAX_BYTES + 1);
        let mut input = BufReader::new(source);
        let mut stream = false;
        let response = receive(&mut input, id, &mut self.session, &mut stream).await;
        // A valid event can arrive before EOF. Stop reading immediately.
        if input.get_ref().limit() == 0 || response.is_err() || id.is_none() || stream {
            let _ = child.kill().await;
            if input.get_ref().limit() == 0 {
                return Err("protocol");
            }
        } else if !child.wait().await.map_err(|_| "CUSTOM_HTTP")?.success() {
            return Err("CUSTOM_HTTP");
        }
        response
    }

    async fn rpc(&mut self, id: u64, method: &str, params: Value) -> Result<Value> {
        let mut reply = self
            .send(Some(
                json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            ))
            .await?;
        if reply["jsonrpc"] != "2.0"
            || reply["id"] != id
            || reply.get("error").is_some()
            || !reply["result"].is_object()
        {
            return Err("protocol");
        }
        Ok(reply["result"].take())
    }

    async fn check(&mut self) -> Result<Value> {
        let init = self.rpc(1,"initialize",json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"Quorum","version":"1.0"}})).await?;
        let version = init["protocolVersion"]
            .as_str()
            .filter(|v| {
                v.len() == 10
                    && v.bytes().enumerate().all(|(i, b)| {
                        if i == 4 || i == 7 {
                            b == b'-'
                        } else {
                            b.is_ascii_digit()
                        }
                    })
            })
            .ok_or("protocol")?;
        if !init["serverInfo"].is_object() {
            return Err("protocol");
        }
        self.version = Some(version.to_owned());
        self.send(Some(
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        ))
        .await?;
        let mut tools = HashSet::new();
        let mut params = json!({});
        for id in 2..14 {
            let list = self.rpc(id, "tools/list", params).await?;
            for tool in list["tools"].as_array().ok_or("protocol")? {
                let name = tool["name"]
                    .as_str()
                    .filter(|n| !n.is_empty() && n.len() <= 512)
                    .ok_or("protocol")?;
                tools.insert(name.to_owned());
                if tools.len() > 16384 {
                    return Err("protocol");
                }
            }
            match &list["nextCursor"] {
                Value::String(cursor) if !cursor.is_empty() && cursor.len() <= 8192 => {
                    params = json!({"cursor":cursor})
                }
                Value::Null => {
                    if tools.is_empty() {
                        return Err("empty");
                    }
                    return Ok(json!({"stage":"ready","toolCount":tools.len()}));
                }
                _ => return Err("protocol"),
            }
        }
        Err("protocol")
    }
}

pub(crate) async fn diagnose(
    url: &str,
    headers: &super::params::Pairs,
    legacy: bool,
) -> Result<Value> {
    if !valid(url) {
        return Err("CUSTOM_URL");
    }
    let mut probe = Probe::connect(url, headers, legacy);
    let outcome = timeout(Duration::from_secs(15), probe.check()).await;
    if probe.session.is_some() {
        let _ = timeout(Duration::from_millis(1500), probe.send(None)).await;
    }
    outcome.map_err(|_| "TIMEOUT")?
}

#[cfg(test)]
mod tests {
    use super::valid;
    #[test]
    fn only_unambiguous_credential_free_endpoints() {
        for url in [
            "http://127.0.0.1:1234/mcp",
            "http://localhost/mcp",
            "http://[::1]/mcp",
            "https://mcp.example.org:8899/mcp/v1",
        ] {
            assert!(valid(url), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "http://10.0.0.1",
            "http://example.com",
            "http://localhost.bad",
            "http://127.1",
            "https://127.1",
            "https://0x7f000001",
            "https://host:0",
            "https://host:99999",
            "https://user:pw@host",
            "https://host/path?secret",
            "https://host/path#fragment",
            "https://host/%0a",
            "https://host/../mcp",
            "https://host/sk-key",
            "https://host/\nfile",
        ] {
            assert!(!valid(url), "{url}");
        }
    }
}
