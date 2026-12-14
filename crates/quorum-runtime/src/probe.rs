//! Read-only MCP stdio diagnostics. Only counters and validated version
//! numbers cross back to the browser host, never the server's raw replies.
type Result<T> = std::result::Result<T, &'static str>;
use serde_json::{Value, json};
use std::collections::HashSet;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
};

struct Client {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    id: u32,
    remaining: u64,
}
impl Client {
    async fn send(&mut self, mut value: Value) -> Result<()> {
        value["jsonrpc"] = json!("2.0");
        let mut bytes = value.to_string().into_bytes();
        bytes.push(b'\n');
        self.input.write_all(&bytes).await.map_err(|_| "process")
    }
    async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        self.send(json!({"id":self.id,"method":method,"params":params}))
            .await?;
        loop {
            let mut line = Vec::new();
            let n = (&mut self.output)
                .take(self.remaining + 1)
                .read_until(b'\n', &mut line)
                .await
                .map_err(|_| "process")?;
            if n == 0 {
                return Err("process");
            }
            self.remaining = self.remaining.checked_sub(n as u64).ok_or("protocol")?;
            if line.last() != Some(&b'\n') {
                return Err("protocol");
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let mut msg: Value = serde_json::from_slice(&line).map_err(|_| "protocol")?;
            if msg["id"] != self.id || msg.get("method").is_some() {
                continue;
            }
            if msg["jsonrpc"] != "2.0" || !msg["error"].is_null() || !msg["result"].is_object() {
                return Err("protocol");
            }
            return Ok(msg["result"].take());
        }
    }
    async fn read(&mut self, name: &str) -> Result<String> {
        let result = self
            .rpc("tools/call", json!({"name":name,"arguments":{}}))
            .await?;
        if result["isError"] == true {
            return Err("protocol");
        }
        result["content"]
            .as_array()
            .and_then(|items| items.iter().find(|v| v["type"] == "text"))
            .and_then(|v| v["text"].as_str())
            .map(str::to_owned)
            .ok_or("protocol")
    }
}
fn valid_version(s: &str) -> bool {
    s.len() <= 48
        && matches!(s.split('.').count(), 2 | 3)
        && s.split('.')
            .all(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
}
fn scene_ok(text: &str) -> bool {
    text.strip_prefix("Scene ")
        .and_then(|s| s.lines().next())
        .and_then(|s| s.split_once('|'))
        .is_some_and(|(name, _)| !name.is_empty())
        || serde_json::from_str::<Value>(text).is_ok_and(|v| v.get("objects").is_some())
}
pub async fn check<F: Future<Output = Result<()>> + Send>(
    input: ChildStdin,
    output: ChildStdout,
    name: &str,
    mut notify: impl FnMut(Value) -> F,
) -> Result<()> {
    let mut client = Client {
        input,
        output: BufReader::new(output),
        id: 0,
        remaining: 2 * 1024 * 1024,
    };
    let init=client.rpc("initialize",json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"Quorum","version":"1.0"}})).await?;
    if init["protocolVersion"].as_str().is_none_or(str::is_empty) || !init["serverInfo"].is_object()
    {
        return Err("protocol");
    }
    client
        .send(json!({"method":"notifications/initialized"}))
        .await?;
    notify(json!({"stage":"tools"})).await?;
    let mut names = HashSet::new();
    let mut params = json!({});
    for page in 0..12 {
        let result = client.rpc("tools/list", params).await?;
        for tool in result["tools"].as_array().ok_or("protocol")? {
            if let Some(s) = tool["name"].as_str().filter(|s| !s.is_empty()) {
                names.insert(s.to_owned());
            }
        }
        let cursor = &result["nextCursor"];
        if cursor.is_null() || cursor == "" {
            break;
        }
        if page == 11 || !cursor.is_string() {
            return Err("protocol");
        }
        params = json!({"cursor":cursor});
    }
    notify(json!({"toolCount":names.len()})).await?;
    if names.is_empty() {
        return Err("empty");
    }
    let addon = "get_addon_status";
    let scene = "get_scene_info";
    // Custom native servers consent only to discovery, even if a server
    // advertises tools with the same names as the Blender add-on.
    if name == "blender"
        || !name.starts_with("custom:") && names.contains(addon) && names.contains(scene)
    {
        notify(json!({"stage":"addon"})).await?;
        if !names.contains(addon) {
            return Err("protocol");
        }
        let status: Value =
            serde_json::from_str(&client.read(addon).await?).map_err(|_| "protocol")?;
        let version = status["blender_version"]
            .as_str()
            .filter(|s| valid_version(s))
            .ok_or("protocol")?;
        notify(json!({"blenderVersion":version})).await?;
        if status["up_to_date"] == false {
            return Err("outdated");
        }
        notify(json!({"stage":"scene"})).await?;
        if !names.contains(scene) || !scene_ok(&client.read(scene).await?) {
            return Err("protocol");
        }
    }
    if name == "unity" {
        notify(json!({"editorTools":names.contains("job_start")})).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_fields_are_bounded() {
        assert!(valid_version("4.5.1"));
        for s in ["", "4.", "4.2\nsecret", "4.2.1.1", "4.２"] {
            assert!(!valid_version(s));
        }
        assert!(!valid_version(&format!("4.{}", "9".repeat(50))));
        assert!(scene_ok(r#"{"objects":[]}"#));
        assert!(!scene_ok("Scene unavailable"));
    }
}
