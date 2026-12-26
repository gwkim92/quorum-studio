//! The remote studio is a separately approved, short-lived client. Never
//! issue a desktop token, forward a request to localhost, or use Archive::route
//! here. The remote listener verifies both cookies and the exact HTTPS origin.
use super::*;
use http_body_util::Limited;
use std::sync::{OnceLock, Weak};
static INSTALLED: OnceLock<Weak<Archive>> = OnceLock::new();
type Active = Arc<dyn Fn() -> bool + Send + Sync>;

pub(super) fn register(archive: &Arc<Archive>) {
    if cfg!(target_os = "macos")
        && !cfg!(test)
        && archive.installed.as_ref().is_some_and(|h| h.port != 0)
    {
        let _ = INSTALLED.set(Arc::downgrade(archive));
    }
}
pub(crate) fn studio_available() -> bool {
    INSTALLED.get().and_then(Weak::upgrade).is_some()
}
fn reject() -> Reply {
    refuse("이 기기에서 사용할 수 없거나 Mac의 승인이 필요합니다.")
}
fn refuse(text: &str) -> Reply {
    refuse_as("LOCAL_REQUIRED", text)
}
fn refuse_as(code: &str, text: &str) -> Reply {
    let status = if code == "LOCAL_REQUIRED" {
        403
    } else {
        errors::status(code)
    };
    let body = json!({"code":code,"error":text});
    reply(status, "application/json", body.to_string())
}
/// What this Mac has found out about an undo, or why it cannot tell. A device
/// gets no more than the reason, since the answer for the page of the Mac can
/// name files as well.
async fn looked_up(answer: Reply) -> std::result::Result<Value, Reply> {
    let known = answer.status().is_success();
    let Ok(bytes) = answer.into_body().collect().await;
    let told: Value = serde_json::from_slice(&bytes.to_bytes()).unwrap_or_default();
    if known {
        return Ok(told);
    }
    Err(told["code"].as_str().map_or_else(reject, classic::fail))
}
fn asset(path: &str, id: &str) -> Option<Reply> {
    let js = "text/javascript; charset=utf-8";
    if let Some(module) = classic_source(path) {
        return Some(reply(200, js, module));
    }
    macro_rules! binary {
        ($name:literal,$mime:literal) => {
            reply(
                200,
                $mime,
                Bytes::from_static(include_bytes!(concat!("../../../../public/", $name))),
            )
        };
    }
    Some(match path {
        "/studio" => reply(
            200,
            "text/html; charset=utf-8",
            markdown::index().replace("src=\"/app.js?", "src=\"/studio-app.js?"),
        ),
        "/studio-app.js" => reply(
            200,
            js,
            include_str!("../remote/studio-app.js").replace("__QUORUM_DEVICE_ID__", id),
        ),
        "/styles.css" => reply(
            200,
            "text/css; charset=utf-8",
            include_str!("../../../../public/styles.css"),
        ),
        "/favicon.ico" => binary!("favicon.ico", "image/x-icon"),
        "/favicon-32x32.png" => binary!("favicon-32x32.png", "image/png"),
        "/favicon-16x16.png" => binary!("favicon-16x16.png", "image/png"),
        "/favicon.svg" => binary!("favicon.svg", "image/svg+xml"),
        "/icons/apple-touch-icon.png" => binary!("icons/apple-touch-icon.png", "image/png"),
        "/icons/icon-192.png" => binary!("icons/icon-192.png", "image/png"),
        "/icons/icon-512.png" => binary!("icons/icon-512.png", "image/png"),
        "/icons/icon-maskable-512.png" => binary!("icons/icon-maskable-512.png", "image/png"),
        "/icons/icon.svg" => binary!("icons/icon.svg", "image/svg+xml"),
        "/og-image.png" => binary!("og-image.png", "image/png"),
        "/manifest.webmanifest" => binary!("manifest.webmanifest", "application/manifest+json"),
        _ => return None,
    })
}
fn ticketed(path: &str, query: &str) -> bool {
    (path.starts_with("/api/rooms/") || path.starts_with("/api/captures/"))
        && classic::downloadable(path, query)
}
fn marked<B>(req: &Request<B>, marker: &str) -> bool {
    let path = req.uri().path();
    let query = req.uri().query().unwrap_or("");
    let auth = req.headers().get_all("x-quorum-auth");
    if auth.iter().count() == 1 && auth.iter().next().is_some_and(|v| v == marker) {
        return true;
    }
    if req.method() != "GET" || auth.iter().next().is_some() || !ticketed(path, query) {
        return false;
    }
    let mut qa = query.split('&').filter_map(|p| p.strip_prefix("qa="));
    qa.next() == Some(marker) && qa.next().is_none()
}
pub(crate) async fn remote_studio(
    req: Request<hyper::body::Incoming>,
    device_id: String,
    name: String,
    active: Active,
) -> Reply {
    let Some(app) = INSTALLED.get().and_then(Weak::upgrade) else {
        return reject();
    };
    dispatch(&app, req, device_id, name, active).await
}
async fn dispatch<B>(
    app: &Archive,
    req: Request<B>,
    device_id: String,
    name: String,
    active: Active,
) -> Reply
where
    B: hyper::body::Body<Data = Bytes> + Send,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let (Some(host), Some(projects)) = (&app.installed, &app.projects) else {
        return reject();
    };
    if !active() || device_id.len() != 32 || !device_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return reject();
    }
    // Reading, looking and asking take time. A device that is gone by then
    // hears nothing about the project.
    let tell = |answer: Reply| if active() { answer } else { reject() };
    let path = req.uri().path().to_string();
    let get = req.method() == "GET";
    if get {
        if let Some(resource) = asset(&path, &device_id) {
            return resource;
        }
    }
    let marker = format!("studio.{device_id}");
    if !marked(&req, &marker) || (!get && req.method() != "POST") || !path.starts_with("/api/") {
        return reject();
    }
    let query = req.uri().query().unwrap_or_default().to_owned();
    if path.len() > 2048
        || query.len() > 8192
        || path.contains("//")
        || path.split('/').any(|s| matches!(s, "." | ".."))
    {
        return reject();
    }
    if get && path == "/api/version" {
        return reply(
            200,
            "application/json",
            json!({"engine":"quorum-native","version":host.version,"startedAt":host.started})
                .to_string(),
        );
    }
    if get && path == "/api/remote/status" {
        return reply(
            200,
            "application/json",
            json!({"enabled":true,"isRemoteClient":true,"device":{"id":device_id,"name":name}})
                .to_string(),
        );
    }
    let last_event_id = req
        .headers()
        .get("last-event-id")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .or_else(|| classic::param(&query, "lastEventId").parse().ok());
    let range = req
        .headers()
        .get("range")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let mut body = if get {
        Value::Null
    } else {
        if !req
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| {
                s.split(';')
                    .next()
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json"))
            })
        {
            return reject();
        }
        let limit = if path.ends_with("/attachments") {
            9 * 1024 * 1024
        } else {
            48000
        };
        let Ok(buf) = Limited::new(req.into_body(), limit).collect().await else {
            // All that can be long in an undo is its list of files.
            if path.ends_with("/rollback") {
                return tell(refuse(remote_policy::too_many(false)));
            }
            return tell(classic::fail("SIZE"));
        };
        match serde_json::from_slice::<Value>(&buf.to_bytes()) {
            Ok(v) if v.is_object() => v,
            _ => return reject(),
        }
    };
    let method = if get { "GET" } else { "POST" };
    // Large, and needed up to three times. On the heap they do not add up.
    let serve = |method, path, query, body| {
        let request = classic::Request {
            last_event_id,
            method,
            path,
            query,
            range: &range,
            body,
            projects,
            accounts: &app.accounts,
            host,
            pass: &marker,
            key: "",
            version: &host.version,
            active_device: Some(active.clone()),
        };
        Box::pin(request.serve())
    };
    let none = Value::Null;
    // The person at the Mac has to know what of a waiting plan the request can
    // start. A run that is still going on takes no message and does not start
    // again, and it can bring a plan at any moment.
    let session = remote_policy::coordinated(method, &path, &body);
    let waiting = async |session, body: &Value| {
        let view = looked_up(serve("GET", session, "", &none).await).await?;
        if remote_policy::at_work(&view) {
            return Err(classic::fail("BUSY"));
        }
        let startable = classic::workflow::startable(projects, &path, body);
        Ok(remote_policy::waiting(view, startable))
    };
    let other_plan = |body: &Value| match body.get("text") {
        Some(_) => refuse_as("STALE_PLAN", remote_policy::OTHER_PLAN),
        None => classic::fail("STALE_PLAN"),
    };
    let mut plan = Value::Null;
    if let Some(session) = session {
        plan = match waiting(session, &body).await {
            Ok(plan) => plan,
            Err(answer) => return tell(answer),
        };
        if !remote_policy::bind_plan(&mut body, &plan) {
            return tell(other_plan(&body));
        }
    }
    let run = remote_policy::undone_run(method, &path, &body);
    let changed = format!("runId={}", run.unwrap_or_default());
    let known = if session.is_some() {
        plan
    } else if run.is_none() {
        classic::workflow::said(projects, &path, &body)
    } else if let Some(text) = remote_policy::only_on_the_mac(&path, &body) {
        return tell(refuse(&text));
    } else {
        // The person at the Mac has to know what the undo takes along. The
        // device only gets to know why it is not possible.
        let list = match looked_up(serve("GET", &path, &changed, &none).await).await {
            Ok(list) => list,
            Err(answer) => return tell(answer),
        };
        if let Some((code, text)) = remote_policy::impossible(&body, &list) {
            return tell(refuse_as(code, &text));
        }
        list
    };
    if !(get && ticketed(&path, &query)
        || remote_policy::authorize(method, &path, &query, &body, &known, &name).await)
    {
        let text = remote_policy::only_on_the_mac(&path, &body);
        return tell(text.map_or_else(reject, |text| refuse(&text)));
    }
    // The question can stay open for a while, and its answer only counts for
    // what it said.
    if let Some(session) = session {
        match waiting(session, &body).await {
            Ok(now) if now == known => {}
            Ok(_) => return tell(other_plan(&body)),
            Err(answer) => return tell(answer),
        }
    }
    if run.is_some() {
        match looked_up(serve("GET", &path, &changed, &none).await).await {
            Ok(now) if remote_policy::unchanged(&body, &known, &now) => {}
            Ok(_) => return tell(classic::fail("STALE_RUN")),
            Err(answer) => return tell(answer),
        }
    }
    if !active() {
        return reject();
    }
    tell(serve(method, &path, &query, &body).await)
}

#[cfg(test)]
mod plan_tests;
#[cfg(test)]
mod undo_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn approved_studio_loads_shared_assets_and_revocation_stops_subsequent_reads() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let projects = Arc::new(Projects::installed());
        let root = dir.path().join("test-room");
        std::fs::create_dir(&root).unwrap();
        projects
            .add(crate::projects::Selection {
                root,
                data: dir.path().join("store"),
                edits: false,
                import: None,
            })
            .unwrap();
        let app = Archive {
            host: String::new(),
            key: "private-host-key".into(),
            rooms: Bytes::new(),
            projects: Some(projects),
            accounts: Default::default(),
            installed: Some(crate::installed::Host {
                events: Default::default(),
                port: 0,
                browsers: dir.path().join("local-auth.json"),
                started: "test".into(),
                version: "asset".into(),
                binary_version: "runtime".into(),
            }),
        };
        let id = "0123456789abcdef0123456789abcdef";
        let granted = Arc::new(AtomicBool::new(true));
        let flag = granted.clone();
        let active: Active = Arc::new(move || flag.load(Ordering::SeqCst));
        let send = |path: &str, marker: bool| {
            let mut req = Request::builder().uri(path);
            if marker {
                req = req.header("x-quorum-auth", format!("studio.{id}"));
            }
            dispatch(
                &app,
                req.body(Full::new(Bytes::new())).unwrap(),
                id.into(),
                "fixture".into(),
                active.clone(),
            )
        };
        for (path, needed) in [
            ("/studio", "/studio-app.js?v="),
            ("/studio-app.js", id),
            ("/classic/app.js", "api-client.js"),
            ("/api/remote/status", "isRemoteClient"),
            ("/api/version", "asset"),
            ("/api/rooms", "["),
        ] {
            let res = send(path, path.starts_with("/api/")).await;
            assert_eq!(res.status(), 200, "{path}");
            let bytes = res.into_body().collect().await.unwrap().to_bytes();
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(
                text.contains(needed)
                    && !text.contains("private-host-key")
                    && !text.contains("__QUORUM_DEVICE_ID__"),
                "{path}"
            );
        }
        assert_eq!(send("/api/rooms", false).await.status(), 403);
        for path in [
            "/api/storage/export",
            "/api/local-auth/status",
            "/api/projects/choose",
            "/api/projects/offers",
            "/api/mcp/servers",
            "/api/accounts/install",
            "/api/accounts/claude/install",
            "/api/accounts/claude/update",
            "/api/rooms/r/terminal",
        ] {
            assert_eq!(send(path, true).await.status(), 403, "{path}");
        }
        granted.store(false, Ordering::SeqCst);
        assert_eq!(send("/api/rooms", true).await.status(), 403);
        assert_eq!(send("/studio", false).await.status(), 403);
    }

    #[tokio::test]
    async fn a_refusal_names_the_files_that_only_the_mac_may_touch() {
        let dir = tempfile::tempdir().unwrap();
        let app = Archive {
            host: String::new(),
            key: "private-host-key".into(),
            rooms: Bytes::new(),
            projects: Some(Arc::new(Projects::installed())),
            accounts: Default::default(),
            installed: Some(crate::installed::Host {
                events: Default::default(),
                port: 0,
                browsers: dir.path().join("local-auth.json"),
                started: "test".into(),
                version: "asset".into(),
                binary_version: "runtime".into(),
            }),
        };
        let id = "0123456789abcdef0123456789abcdef";
        let send = async |action: &str, body: Value| {
            let request = Request::builder()
                .method("POST")
                .uri(format!("/api/rooms/r/{action}"))
                .header("x-quorum-auth", format!("studio.{id}"))
                .header("content-type", "application/json")
                .body(Full::new(Bytes::from(body.to_string())))
                .unwrap();
            let active: Active = Arc::new(|| true);
            let answer = dispatch(&app, request, id.into(), "Phone".into(), active).await;
            let status = answer.status().as_u16();
            let bytes = answer.into_body().collect().await.unwrap().to_bytes();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        };
        // Nobody answers a question in a test, so this is what a no looks like.
        let (status, plain) =
            send("git-commit", json!({"message":"test","files":["src/a.rs"]})).await;
        assert_eq!((status, &plain["code"]), (403, &json!("LOCAL_REQUIRED")));

        let hidden = json!(["src/a.rs", ".gitignore", ".github/workflows/ci.yml"]);
        for (action, body) in [
            ("git-commit", json!({"message":"test","files":hidden})),
            ("rollback", json!({"runId":"run-1","files":hidden})),
            (
                "worktree-merge",
                json!({"worktree":"/copy","commitFiles":hidden}),
            ),
        ] {
            let (status, told) = send(action, body).await;
            assert_eq!((status, &told["code"]), (403, &json!("LOCAL_REQUIRED")));
            let text = told["error"].as_str().unwrap();
            assert!(
                text.contains(".gitignore, .github/workflows/ci.yml"),
                "{text}"
            );
            assert!(
                text.contains("Mac에서") && !text.contains("src/a.rs"),
                "{text}"
            );
        }
        // Any other request is refused without more words than before.
        let (_, other) = send("settings", json!({"files":[".env"]})).await;
        assert_eq!(other["error"], plain["error"]);

        let many: Vec<_> = (0..1_000)
            .map(|i| format!("src/{}/{i}.rs", "part-".repeat(10)))
            .collect();
        let (status, told) = send("git-commit", json!({"message":"test","files":many})).await;
        assert_eq!((status, &told["code"]), (413, &json!("SIZE")));
        // An undo with that many files has a way out.
        let (status, told) = send("rollback", json!({"runId":"run-1","files":many})).await;
        assert_eq!((status, &told["code"]), (403, &json!("LOCAL_REQUIRED")));
        assert!(told["error"].as_str().unwrap().contains("파일을 줄이거나"));
    }

    #[test]
    fn desktop_credentials_and_backups_never_use_remote_media_markers() {
        let key = "studio.0123456789abcdef0123456789abcdef";
        let req = |p: &str, m: &str| {
            Request::builder()
                .method(m)
                .uri(format!("{p}?qa={key}"))
                .body(())
                .unwrap()
        };
        assert!(marked(&req("/api/rooms/room/events", "GET"), key));
        assert!(!marked(&req("/api/rooms/room/events", "POST"), key));
        assert!(!marked(
            &req("/api/rooms/room/events", "GET"),
            "studio.other"
        ));
        for p in [
            "/api/storage/export",
            "/api/storage/backups/test",
            "/api/rooms",
            "/api/local-auth/status",
            "/api/rooms/r/terminal",
        ] {
            assert!(!marked(&req(p, "GET"), key));
        }
        assert!(asset("/classic/app.js", key).is_some());
        assert!(asset("/browser-link.js", key).is_none());
        assert!(asset("/app.js", key).is_none());
        assert!(!studio_available());
    }
}
