//! One private Chrome and a single attached target. Only the host
//! builds CDP requests. Browser-facing HTTP never carries a debugging port.
use crate::Result;
use quorum_process::child::{self, AgentChild};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU16, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, Command},
    sync::{mpsc, oneshot},
    time::timeout,
};

const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
// Shell text is fixed. The program and every option are separate arguments.
// Duplicate the two anonymous pipes before disconnecting all standard streams.
const EXEC: &str = r#"exec "$@" 3<&0 4>&1 </dev/null >/dev/null 2>/dev/null"#;
const CLOSED: &str = "BROWSER_CLOSED";
const INVALID: &str = "BROWSER_PROTOCOL";
const LIMIT: usize = 12 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(15);
static HOST_PORT: AtomicU16 = AtomicU16::new(0);

pub(crate) fn block_host_port(port: u16) {
    HOST_PORT.store(port, Ordering::Relaxed);
}

pub(super) fn origin(url: &str) -> Option<String> {
    if url.len() > 8192
        || url
            .chars()
            .any(|c| c.is_control() || c == '\\' || c.is_whitespace())
    {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let (host, raw_port) = authority.rsplit_once(':')?;
    if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
        return None;
    }
    let port: u16 = raw_port.parse().ok()?;
    if port < 1024
        || port == 4387
        || port == HOST_PORT.load(Ordering::Relaxed)
        || raw_port != port.to_string()
    {
        return None;
    }
    Some(format!("{scheme}://{host}:{port}"))
}

fn spawn(allowed: &str, headless: bool) -> Result<(AgentChild, tempfile::TempDir)> {
    if !cfg!(target_os = "macos") || !crate::tools::executable(Path::new(CHROME)) {
        return Err("BROWSER_MISSING");
    }
    let profile = tempfile::Builder::new()
        .prefix("quorum-browser-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .map_err(|_| "BROWSER_PROFILE")?;
    let root = profile
        .path()
        .canonicalize()
        .map_err(|_| "BROWSER_PROFILE")?;
    let path = root.to_str().ok_or("BROWSER_PROFILE")?;
    let mut args = [
        "-c",
        EXEC,
        "quorum-chrome",
        CHROME,
        "--remote-debugging-pipe",
        &format!("--user-data-dir={path}"),
        "--no-first-run",
        "--no-default-browser-check",
        "--no-startup-window",
        "--window-size=1280,860",
        "--disable-extensions",
        // This profile is private, empty, and deleted with the task. Chrome
        // must not ask the login keychain for the user's browser secrets.
        // macOS can hold the first navigation until that UI is answered.
        "--use-mock-keychain",
        "--disable-sync",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-default-apps",
        "--disable-domain-reliability",
        "--no-pings",
        "--dns-prefetch-disable",
        "--disable-quic",
        "--mute-audio",
        // On macOS every start of Chrome clones the whole app, about 2,000
        // files, into a temporary folder outside this profile. Only a normal
        // exit removes it. This browser is killed with its group, so the
        // clones would pile up until emptying them holds up the next boot.
        // Chrome obeys only the last of these options. Keep one list.
        "--disable-features=Translate,MediaRouter,OptimizationHints,MacAppCodeSignClone",
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        // Remove Chrome's implicit bypass for ALL loopback ports. Only the
        // selected origin goes direct. The sink proxy is unresolvable.
        "--proxy-server=http://quorum-disabled.invalid:9",
        &format!("--proxy-bypass-list=<-loopback>;{allowed}"),
        "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1",
    ]
    .map(str::to_owned)
    .to_vec();
    if headless {
        args.extend(["--headless=new".into(), "--hide-scrollbars".into()]);
    }
    let mut command = Command::new("/bin/sh");
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &root)
        .env("TMPDIR", &root);
    let child = child::spawn_command(command, &args, &root).map_err(|_| "BROWSER_START")?;
    Ok((child, profile))
}

type Errors = Arc<Mutex<VecDeque<String>>>;
type Loads = Arc<Mutex<VecDeque<String>>>;
struct Request {
    method: String,
    params: Value,
    session: Option<String>,
    reply: oneshot::Sender<Result<Value>>,
}

pub(super) struct Chrome {
    tx: mpsc::Sender<Request>,
    session: Option<String>,
    allowed: String,
    errors: Errors,
    loads: Option<Loads>,
}

impl Chrome {
    pub(super) async fn launch_for(url: &str) -> Result<Self> {
        let allowed = origin(url).ok_or("BROWSER_URL")?;
        // The legacy read-only screenshot tool supports IPv6 loopback.
        // Interactive access keeps its narrower original allowlist.
        if allowed.contains("[::1]") {
            return Err("BROWSER_URL");
        }
        timeout(Duration::from_secs(25), Self::start(allowed, false))
            .await
            .map_err(|_| "BROWSER_TIMEOUT")?
    }

    pub(super) async fn headless(url: &str) -> Result<Self> {
        Self::start(origin(url).ok_or("BROWSER_URL")?, true).await
    }

    pub(super) fn is_headless(&self) -> bool {
        self.loads.is_some()
    }

    pub(super) fn is_loaded(&self, loader: &Value) -> bool {
        self.loads.as_ref().is_some_and(|loads| {
            loads
                .lock()
                .is_ok_and(|list| list.iter().any(|v| Some(v.as_str()) == loader.as_str()))
        })
    }

    async fn start(allowed: String, headless: bool) -> Result<Self> {
        let scope = allowed.clone();
        let (child, profile) = tokio::task::spawn_blocking(move || spawn(&scope, headless))
            .await
            .map_err(|_| "BROWSER_START")??;
        let (tx, rx) = mpsc::channel(1);
        let errors = Errors::default();
        let scope = allowed.clone();
        let log = errors.clone();
        let loads = headless.then(Loads::default);
        let tracker = loads.clone();
        // The sole sender is owned by Chrome. Dropping it wakes the worker,
        // which reaps the whole private group before removing its profile.
        tokio::spawn(async move {
            let AgentChild {
                stdin,
                stdout,
                stderr,
                mut guard,
            } = child;
            drop(stderr);
            let _ = serve(
                stdin,
                BufReader::new(stdout),
                rx,
                &scope,
                &log,
                tracker.as_ref(),
            )
            .await;
            let _ = guard.stop().await;
            drop(guard);
            let _ = tokio::task::spawn_blocking(move || drop(profile)).await;
        });
        let mut chrome = Self {
            tx,
            session: None,
            allowed,
            errors,
            loads,
        };
        chrome
            .send("Browser.setDownloadBehavior", json!({"behavior":"deny"}))
            .await?;
        let target = chrome
            .send(
                "Target.createTarget",
                if headless {
                    json!({"url":"about:blank"})
                } else {
                    json!({"url":"about:blank","newWindow":true})
                },
            )
            .await?;
        let id = identifier(&target, "targetId")?;
        let attached = chrome
            .send(
                "Target.attachToTarget",
                json!({"targetId":id,"flatten":true}),
            )
            .await?;
        chrome.session = Some(identifier(&attached, "sessionId")?);
        chrome.send("Page.enable", json!({})).await?;
        chrome
            .send(
                "Page.setInterceptFileChooserDialog",
                json!({"enabled":true}),
            )
            .await?;
        chrome.send("Network.enable", json!({})).await?;
        chrome
            .send("Network.setBypassServiceWorker", json!({"bypass":true}))
            .await?;
        chrome
            .send(
                "Fetch.enable",
                json!({"patterns":[{"urlPattern":"*","requestStage":"Request"}]}),
            )
            .await?;
        if headless {
            chrome
                .send("Page.setLifecycleEventsEnabled", json!({"enabled":true}))
                .await?;
        }
        chrome.send("Runtime.enable", json!({})).await?;
        Ok(chrome)
    }

    pub(super) async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        if self.loads.is_some()
            && !matches!(
                method,
                "Page.navigate"
                    | "Page.getFrameTree"
                    | "Page.getLayoutMetrics"
                    | "Page.captureScreenshot"
                    | "Emulation.setDeviceMetricsOverride"
            )
        {
            return Err("FORBIDDEN");
        }
        match method {
            "Page.navigate" => {
                let url = params["url"].as_str().ok_or("BROWSER_URL")?;
                if origin(url).as_deref() != Some(self.allowed.as_str()) {
                    return Err("BROWSER_URL");
                }
                return self.send(method, json!({"url":url})).await;
            }
            "Page.getFrameTree" => {
                let tree = self.send(method, json!({})).await?;
                let url = tree["frameTree"]["frame"]["url"].as_str().ok_or(INVALID)?;
                if url != "about:blank" && origin(url).as_deref() != Some(self.allowed.as_str()) {
                    return Err("BROWSER_URL");
                }
                return Ok(tree);
            }
            "Runtime.evaluate"
                if !params["contextId"].is_u64()
                    || params["returnByValue"] != true
                    || params["userGesture"] == true
                    || params["includeCommandLineAPI"] == true =>
            {
                return Err("FORBIDDEN");
            }
            "Page.createIsolatedWorld"
                if params["grantUniveralAccess"] == true
                    || params["grantUniversalAccess"] == true =>
            {
                return Err("FORBIDDEN");
            }
            "Page.enable"
            | "Page.createIsolatedWorld"
            | "Page.getLayoutMetrics"
            | "Page.bringToFront"
            | "Page.captureScreenshot"
            | "Emulation.setDeviceMetricsOverride"
            | "Runtime.evaluate"
            | "Input.dispatchMouseEvent"
            | "Input.dispatchKeyEvent"
            | "Input.insertText"
            | "DOM.enable"
            | "Overlay.enable"
            | "Overlay.highlightQuad"
            | "Overlay.hideHighlight" => {}
            _ => return Err("FORBIDDEN"),
        }
        self.send(method, params).await
    }

    pub(super) fn errors(&mut self, clear: bool) -> Vec<String> {
        let Ok(mut errors) = self.errors.lock() else {
            return vec![];
        };
        let result = errors.iter().cloned().collect();
        if clear {
            errors.clear();
        }
        result
    }

    async fn send(&self, method: &str, params: Value) -> Result<Value> {
        if !params.is_object() {
            return Err(INVALID);
        }
        let (reply, answer) = oneshot::channel();
        let request = Request {
            method: method.into(),
            params,
            session: self.session.clone(),
            reply,
        };
        // A cold, isolated Chrome can take longer to start than a normal
        // page command. It is still bounded by the outer launch deadline.
        let deadline = if method == "Browser.setDownloadBehavior" {
            Duration::from_secs(24)
        } else {
            DEADLINE
        };
        timeout(deadline, async {
            self.tx.send(request).await.map_err(|_| CLOSED)?;
            answer.await.map_err(|_| CLOSED)?
        })
        .await
        .map_err(|_| match method {
            "Browser.setDownloadBehavior" => "BROWSER_START_TIMEOUT",
            "Target.createTarget" | "Target.attachToTarget" => "BROWSER_TARGET_TIMEOUT",
            "Page.navigate" => "BROWSER_NAVIGATE_TIMEOUT",
            "Page.captureScreenshot" => "BROWSER_CAPTURE_TIMEOUT",
            "Page.getFrameTree" | "Page.getLayoutMetrics" => "BROWSER_FRAME_TIMEOUT",
            "Runtime.evaluate" | "Page.createIsolatedWorld" => "BROWSER_READ_TIMEOUT",
            _ => "BROWSER_COMMAND_TIMEOUT",
        })?
    }
}

fn identifier(data: &Value, key: &str) -> Result<String> {
    data[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .map(str::to_owned)
        .ok_or(INVALID)
}

// Preserve partially consumed frames across select! cancellation. Never grow
// the buffer beyond the limit, even when no NUL terminator arrives.
async fn frame(input: &mut (impl AsyncBufRead + Unpin), buf: &mut Vec<u8>) -> Result<()> {
    loop {
        let part = input.fill_buf().await.map_err(|_| CLOSED)?;
        if part.is_empty() {
            return Err(CLOSED);
        }
        let nul = part.iter().position(|b| *b == 0);
        let len = nul.unwrap_or(part.len());
        if buf.len() + len > LIMIT {
            return Err("BROWSER_FRAME");
        }
        buf.extend_from_slice(&part[..len]);
        input.consume(len + usize::from(nul.is_some()));
        if nul.is_some() {
            return Ok(());
        }
    }
}

async fn write(
    output: &mut ChildStdin,
    id: &mut u64,
    session: Option<&str>,
    method: &str,
    params: Value,
) -> Result<()> {
    *id = id.checked_add(1).ok_or(INVALID)?;
    let mut msg = json!({"id":*id,"method":method,"params":params});
    if let Some(session) = session {
        msg["sessionId"] = json!(session);
    }
    let mut data = serde_json::to_vec(&msg).map_err(|_| INVALID)?;
    if data.len() > 1024 * 1024 {
        return Err("BROWSER_FRAME");
    }
    data.push(0);
    timeout(Duration::from_secs(3), output.write_all(&data))
        .await
        .map_err(|_| "BROWSER_TIMEOUT")?
        .map_err(|_| CLOSED)
}

async fn serve(
    mut output: ChildStdin,
    mut input: impl AsyncBufRead + Unpin,
    mut rx: mpsc::Receiver<Request>,
    scope: &str,
    errors: &Errors,
    loads: Option<&Loads>,
) -> Result<()> {
    let mut id = 0;
    let mut pending: Option<(u64, Request)> = None;
    let mut buf = Vec::new();
    let mut attached = None;
    loop {
        tokio::select! {
            biased;
            command=rx.recv()=>{
                let Some(mut command)=command else {return Ok(())};
                if let Some((_,previous))=pending.take() {
                    if !previous.reply.is_closed(){return Err(INVALID);}
                }
                attached=command.session.clone();
                write(&mut output,&mut id,attached.as_deref(),&command.method,command.params.take()).await?;
                pending=Some((id,command));
                continue;
            }
            incoming=frame(&mut input,&mut buf)=>incoming?,
        };
        // Decode screenshot-size replies off the HTTP runtime. The frame is
        // complete before yielding, so a cancelled command cannot split it.
        let mut msg: Value = if buf.len() > 128 * 1024 {
            let raw = std::mem::take(&mut buf);
            tokio::task::spawn_blocking(move || serde_json::from_slice::<Value>(&raw))
                .await
                .map_err(|_| CLOSED)?
                .map_err(|_| INVALID)?
        } else {
            let msg = serde_json::from_slice(&buf).map_err(|_| INVALID)?;
            buf.clear();
            msg
        };
        if msg["sessionId"].as_str() != attached.as_deref() {
            continue;
        }
        if let Some(seq) = msg["id"].as_u64() {
            if pending.as_ref().is_some_and(|(n, _)| *n == seq) {
                let (_, request) = pending.take().ok_or(INVALID)?;
                let result = if msg["error"].is_null() && msg["result"].is_object() {
                    Ok(msg["result"].take())
                } else {
                    Err(INVALID)
                };
                let _ = request.reply.send(result);
            }
            continue;
        }
        let Some(session) = attached.as_deref() else {
            continue;
        };
        let params = &msg["params"];
        let note = match msg["method"].as_str() {
            Some("Page.lifecycleEvent") if params["name"] == "load" => {
                if let Some(tracker) = loads {
                    let loader = identifier(params, "loaderId")?;
                    if let Ok(mut loaded) = tracker.lock() {
                        if loaded.len() >= 64 {
                            loaded.pop_front();
                        }
                        loaded.push_back(loader);
                    }
                }
                continue;
            }
            Some("Fetch.requestPaused") => {
                let request = identifier(params, "requestId")?;
                let allow = params["request"]["url"]
                    .as_str()
                    .and_then(origin)
                    .as_deref()
                    == Some(scope);
                let (method, args) = if allow {
                    ("Fetch.continueRequest", json!({"requestId":request}))
                } else {
                    (
                        "Fetch.failRequest",
                        json!({"requestId":request,"errorReason":"BlockedByClient"}),
                    )
                };
                write(&mut output, &mut id, Some(session), method, args).await?;
                if allow {
                    continue;
                }
                "Blocked cross-origin request"
            }
            Some("Inspector.detached" | "Inspector.targetCrashed") => return Err(CLOSED),
            Some("Runtime.exceptionThrown") => "Page exception",
            Some("Runtime.consoleAPICalled") if params["type"] == "error" => "Console error",
            Some("Network.loadingFailed") if params["canceled"] != true => "Network request failed",
            Some("Network.responseReceived")
                if params["response"]["status"]
                    .as_f64()
                    .is_some_and(|n| n >= 400.0) =>
            {
                "HTTP error"
            }
            _ => continue,
        };
        if let Ok(mut log) = errors.lock() {
            if log.len() >= 32 {
                log.pop_front();
            }
            log.push_back(note.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_local_web_origins_only() {
        assert_eq!(
            origin("http://localhost:3000/page?q=1#x").as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(
            origin("https://127.0.0.1:65535?q=2").as_deref(),
            Some("https://127.0.0.1:65535")
        );
        for url in [
            "file:///tmp/index.html",
            "chrome://settings",
            "https://localhost",
            "https://example.com:8443",
            "http://localhost:4387",
            "http://127.0.0.1:04387",
            "http://localhost:1023/",
            "http://localhost:65536",
            "http://localhost:+8080",
            "http://localhost:3000@elsewhere:9000/",
            "http://127.0.0.1:3000\\@elsewhere/",
            "http://localhost.example:3000",
            "http://localhost:3000\n",
        ] {
            assert_eq!(origin(url), None, "{url:?}");
        }
        assert_ne!(
            origin("http://localhost:3000"),
            origin("http://127.0.0.1:3000")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn captures_cannot_issue_input_or_evaluation_commands() {
        let (tx, _rx) = mpsc::channel(1);
        let mut chrome = Chrome {
            tx,
            session: None,
            allowed: "http://localhost:5000".into(),
            errors: Errors::default(),
            loads: Some(Loads::default()),
        };
        for method in [
            "Runtime.evaluate",
            "Page.createIsolatedWorld",
            "Input.insertText",
            "Input.dispatchMouseEvent",
            "Page.bringToFront",
        ] {
            assert_eq!(
                chrome
                    .call(method, json!({"contextId":1,"returnByValue":true}))
                    .await,
                Err("FORBIDDEN")
            );
        }
        assert_eq!(
            chrome
                .call("Page.navigate", json!({"url":"http://localhost:5001"}))
                .await,
            Err("BROWSER_URL")
        );
        assert!(!chrome.is_loaded(&json!("first")));
        chrome
            .loads
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .push_back("first".into());
        assert!(chrome.is_loaded(&json!("first")));
        assert!(!chrome.is_loaded(&json!("next")));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn bounded_nul_frames_preserve_following_data_and_reject_truncation() {
        let mut stream = BufReader::with_capacity(4, &b"{\"a\":1}\0{}\0partial"[..]);
        let mut buf = Vec::new();
        frame(&mut stream, &mut buf).await.unwrap();
        assert_eq!(buf, b"{\"a\":1}");
        buf.clear();
        frame(&mut stream, &mut buf).await.unwrap();
        assert_eq!(buf, b"{}");
        buf.clear();
        assert_eq!(frame(&mut stream, &mut buf).await, Err(CLOSED));
        let mut oversized = &b"z\0"[..];
        buf.resize(LIMIT, 0);
        assert_eq!(frame(&mut oversized, &mut buf).await, Err("BROWSER_FRAME"));
    }
}
