//! One local browser per explicitly selected, interactive work step.
//! The CLI only relays MCP on stdio. The host owns the temporary profile,
//! private socket, lifetime and preview. Nothing is registered globally.
mod actions;
mod cdp;
mod checks;
pub(crate) mod preview;
mod review;
mod screenshot;
pub(crate) use cdp::block_host_port;
pub(crate) use review::{
    Review, STALE as STALE_SCREEN, opens_again, unavailable, valid_review_url,
};

use crate::{
    Result,
    custom::Endpoint,
    tools::{Bundle, Preset},
};
use serde_json::{Value, json};
use std::{
    net::Shutdown,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
    task::JoinHandle,
    time::timeout,
};

const NAMES: [&str; 6] = [
    "quorum_browser_open",
    "quorum_browser_click",
    "quorum_browser_type",
    "quorum_browser_inspect",
    "quorum_browser_eval",
    screenshot::NAME,
];
const MAX_LINE: u64 = 64 * 1024;

pub(crate) struct Scope {
    task: JoinHandle<()>,
    _dir: tempfile::TempDir,
}
impl Drop for Scope {
    fn drop(&mut self) {
        self.task.abort();
    }
}
pub(crate) use crate::studio::local::Local;
struct Session {
    local: Option<Local>,
    mac_remaining: u8,
    captures: screenshot::Captures,
    room: String,
    agent: String,
    url: String,
    chrome: Option<cdp::Chrome>,
}
impl Drop for Session {
    fn drop(&mut self) {
        if self.local.is_none() {
            preview::clear(&self.room);
        }
    }
}

pub(crate) fn listen(room: &str, agent: &str, local: Option<Local>) -> Result<(Scope, Bundle)> {
    let (server, command) = if local.is_some() {
        ("quorum_local", "local-stdio")
    } else {
        ("quorum_browser", "browser-stdio")
    };
    let err = "BROWSER_START";
    let dir = tempfile::Builder::new()
        .prefix("quorum-chrome-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .map_err(|_| err)?;
    let path = dir.path().join("mcp.sock");
    let listener = UnixListener::bind(&path).map_err(|_| err)?;
    let exe = std::env::current_exe().map_err(|_| err)?;
    let bundle = Bundle::new(vec![Preset::registered(
        server.into(),
        Endpoint::Stdio(exe, vec![command.into(), path.to_str().ok_or(err)?.into()]),
    )])?;
    let session = Session {
        local,
        mac_remaining: 60,
        captures: screenshot::Captures::default(),
        room: room.into(),
        agent: agent.into(),
        url: String::new(),
        chrome: None,
    };
    let task = tokio::spawn(async move {
        if let Ok(Ok((stream, _))) = timeout(Duration::from_secs(120), listener.accept()).await {
            drop(listener);
            let _ = serve(stream, session).await;
        }
    });
    Ok((Scope { task, _dir: dir }, bundle))
}

// A helper cannot start Chrome. It can only relay stdio to the host that
// created this per-step socket. The accept queue closes on first connect.
pub(crate) fn relay(path: &Path) -> Result<()> {
    use std::io;
    let err = "BROWSER_CONNECTION";
    if path.file_name() != Some(std::ffi::OsStr::new("mcp.sock"))
        || !path.parent().is_some_and(|dir| {
            dir.parent() == Some(Path::new("/tmp"))
                && dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.starts_with("quorum-chrome-"))
        })
    {
        return Err(err);
    }
    let mut stream = UnixStream::connect(path).map_err(|_| err)?;
    let mut out = stream.try_clone().map_err(|_| err)?;
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut out);
        let _ = out.shutdown(Shutdown::Write);
    });
    io::copy(&mut stream, &mut io::stdout().lock()).map_err(|_| err)?;
    Ok(())
}

fn tools() -> Value {
    let int = |min: u32, max: u32| json!({"type":"integer","minimum":min,"maximum":max});
    let wait = int(0, 10000);
    let flag = json!({"type":"boolean"});
    let selector = json!({"type":"string","maxLength":400});
    let number = json!({"type":"number"});
    let tool = |i: usize, desc: &str, props: Value, required: Vec<&str>| {
        json!({
            "name":NAMES[i],"description":desc,
            "inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}
        })
    };
    json!([
        tool(
            0,
            "Open a local HTTP(S) page on localhost or 127.0.0.1 with an explicit port >=1024 except 4387. Uses an empty temporary Chrome profile.",
            json!({"url":{"type":"string","maxLength":2000},"width":int(320,2560),"height":int(320,2000),"waitMs":wait}),
            vec!["url"]
        ),
        tool(
            1,
            "Click a CSS selector or viewport coordinates.",
            json!({"selector":selector,"x":number,"y":number,"capture":flag,"waitMs":wait}),
            vec![]
        ),
        tool(
            2,
            "Type in a field or the focused input.",
            json!({"selector":selector,"text":{"type":"string","maxLength":4000},"replace":flag,"submit":flag,"capture":flag,"waitMs":wait}),
            vec!["text"]
        ),
        tool(
            3,
            "Inspect page text and interactive elements.",
            json!({"capture":flag,"fullPage":flag,"clearErrors":flag}),
            vec![]
        ),
        tool(
            4,
            "Read a supported DOM value such as document.title. With one-time Mac confirmation, compare viewport dimensions and element counts in a short expression, e.g. document.documentElement.scrollWidth > innerWidth. Comparisons return a boolean or finite number. Other JavaScript runs only after local review in the isolated temporary Chrome page. A separate prompt confirms sharing the result.",
            json!({"expression":{"type":"string","maxLength":2000}}),
            vec!["expression"]
        ),
        screenshot::tool()
    ])
}

impl Session {
    fn catalog(&self) -> Value {
        if let Some(local) = &self.local {
            return local.tools();
        }
        let mut defs = tools();
        if self.mac_remaining > 0 {
            defs.as_array_mut()
                .unwrap()
                .extend(crate::studio::classic::integrations::computer::tools());
        }
        defs
    }
    async fn invoke(&mut self, name: &str, args: &Value) -> Result<Value> {
        if let Some(local) = &self.local {
            return local.call(&self.room, name, args).await;
        }
        if name.starts_with("quorum_computer_") && self.mac_remaining > 0 {
            let left = self.mac_remaining;
            // Stop, timeout or declined action invalidates this turn's grant.
            self.mac_remaining = 0;
            let result = crate::studio::classic::integrations::computer::invoke(name, args).await?;
            if result["isError"] != true {
                self.mac_remaining = left - 1;
            }
            return Ok(result);
        }
        if !NAMES.contains(&name) || !args.is_object() {
            return Err("BROWSER_TOOL");
        }
        if name == screenshot::NAME {
            return self.captures.take(&self.room, &self.agent, args).await;
        }
        if name == NAMES[0] {
            let url = args["url"]
                .as_str()
                .filter(|s| s.len() <= 2000)
                .ok_or("BROWSER_URL")?;
            let origin = cdp::origin(url).ok_or("BROWSER_URL")?;
            if self.url != origin || self.chrome.is_none() {
                self.chrome = None;
                self.chrome = Some(cdp::Chrome::launch_for(url).await?);
                self.url = origin;
            }
        }
        let chrome = self.chrome.as_mut().ok_or("BROWSER_NOT_OPEN")?;
        let requested = if name == NAMES[0] {
            args["url"].as_str().unwrap_or(&self.url)
        } else {
            &self.url
        };
        preview::publish(&self.room, &self.agent, name, requested, None);
        let mut result = actions::act(chrome, name, args).await?;
        preview::publish(&self.room, &self.agent, name, &self.url, Some(&result));
        if let Some(meta) = result.get_mut("_meta").and_then(Value::as_object_mut) {
            meta.shift_remove("preview");
        }
        Ok(result)
    }
    async fn process(&mut self, row: &Value, ready: &mut bool) -> Value {
        let id = &row["id"];
        let params = &row["params"];
        let result = match row["method"].as_str() {
            Some("initialize") => {
                *ready = true;
                let protocol = params["protocolVersion"]
                    .as_str()
                    .filter(|p| {
                        matches!(
                            *p,
                            "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25"
                        )
                    })
                    .unwrap_or("2025-06-18");
                json!({"protocolVersion":protocol,"serverInfo":{"name":if self.local.is_some(){"quorum-local"}else{"quorum-browser"},"version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}}})
            }
            Some("ping") => json!({}),
            Some("tools/list") if *ready => json!({"tools":self.catalog()}),
            Some("tools/call") if *ready => {
                let name = params["name"].as_str().unwrap_or("");
                let empty = json!({});
                let args = params.get("arguments").unwrap_or(&empty);
                let seconds = if self.local.is_some() {
                    1510
                } else if name == screenshot::NAME {
                    30
                } else if name.starts_with("quorum_computer_") || name == "quorum_browser_eval" {
                    120
                } else {
                    45
                };
                let outcome = timeout(Duration::from_secs(seconds), self.invoke(name, args)).await;
                match outcome {
                    Ok(Ok(data)) => data,
                    failure => {
                        if self.local.is_none() {
                            preview::clear(&self.room);
                        }
                        let error = match failure {
                            Ok(Err(e))
                                if matches!(e, "BROWSER_CLOSED" | "BROWSER_PROTOCOL")
                                    || e.ends_with("_TIMEOUT") =>
                            {
                                if name != screenshot::NAME {
                                    self.chrome = None;
                                }
                                e
                            }
                            Ok(Err(e)) => e,
                            _ => {
                                if name != screenshot::NAME {
                                    self.chrome = None;
                                }
                                "BROWSER_TIMEOUT"
                            }
                        };
                        let mut content = vec![json!({"type":"text","text":error})];
                        if let Some(text) = crate::terminal::explain(error, name, args) {
                            content.push(json!({"type":"text","text":text}));
                        }
                        json!({"isError":true,"content":content})
                    }
                }
            }
            _ => {
                return json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method unavailable"}});
            }
        };
        json!({"jsonrpc":"2.0","id":id,"result":result})
    }
}
async fn serve(stream: tokio::net::UnixStream, mut session: Session) -> Result<()> {
    let (input, mut output) = stream.into_split();
    let mut input = BufReader::new(input);
    let mut ready = false;
    let mut line = Vec::new();
    let err = "BROWSER_PROTOCOL";
    loop {
        line.clear();
        if (&mut input)
            .take(MAX_LINE)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| err)?
            == 0
        {
            return Ok(());
        }
        if !line.ends_with(b"\n") {
            return Err(err);
        }
        let row: Value = serde_json::from_slice(&line).map_err(|_| err)?;
        if row["jsonrpc"] != "2.0" {
            return Err(err);
        }
        if !row["id"].is_string() && !row["id"].is_number() {
            continue;
        }
        let data = session.process(&row, &mut ready).await;
        let mut encoded = serde_json::to_vec(&data).map_err(|_| err)?;
        encoded.push(b'\n');
        output.write_all(&encoded).await.map_err(|_| err)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn screenshot_has_its_own_dispatch_and_quota_without_an_open_browser() {
        let mut session = Session {
            local: None,
            mac_remaining: 0,
            captures: screenshot::Captures::default(),
            room: "browser-catalog-test".to_owned(),
            agent: "codex".to_owned(),
            url: String::new(),
            chrome: None,
        };
        let catalog = session.catalog();
        for name in NAMES {
            assert!(
                catalog
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["name"] == name)
            );
        }
        let mut ready = true;
        let request = json!({"id":2,"method":"tools/call","params":{
            "name":screenshot::NAME,"arguments":{"url":"http://127.0.0.1:4387/"}
        }});
        let denied = session.process(&request, &mut ready).await;
        assert_eq!(denied["result"]["isError"], true);
        assert_eq!(denied["result"]["content"][0]["text"], "BROWSER_URL");
        assert!(session.chrome.is_none());
    }

    #[tokio::test]
    async fn a_refused_command_comes_with_its_reason_and_another_way() {
        let (_dir, app, project, run) = crate::studio::local::fixture();
        let access = json!({"workspace":project,"fullAccess":true,"allowTestShell":true});
        crate::studio::local::change_room(&app, |room| {
            room["nativeClassicAccess"] = access.clone();
            room["nativeRun"]["nativeAccess"] = access;
        });
        let mut session = Session {
            local: crate::studio::local::Local::open(&app, "one", 0, &project, &run, true).unwrap(),
            mac_remaining: 0,
            captures: screenshot::Captures::default(),
            room: "one".to_owned(),
            agent: "codex".to_owned(),
            url: String::new(),
            chrome: None,
        };
        let request = json!({"id":2,"method":"tools/call","params":{
            "name":"quorum_run_command","arguments":{"command":"cat app/.env"}
        }});
        let refused = session.process(&request, &mut true).await["result"].take();
        assert_eq!(refused["isError"], true);
        assert_eq!(refused["content"][0]["text"], "TERMINAL_BLOCKED");
        assert_eq!(
            refused["content"][1]["text"],
            "`app/.env`: 비밀 값이 들어 있는 파일이라 열거나 바꿀 수 없습니다. 값이 없는 예시 파일(`.env.example`)을 확인하거나 필요한 내용을 사용자에게 물어보세요."
        );
        assert_eq!(refused["content"].as_array().unwrap().len(), 2);
    }
}
