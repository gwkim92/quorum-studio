//! Authenticated native API and a separate read-only archive projection.
use crate::studio::classic;
mod markdown;
mod remote_policy;
mod studio_access;
use crate::{Result, errors, media, projects::Projects, studio::Studio};
use http_body_util::{BodyExt, Full, combinators::UnsyncBoxBody};
use hyper::{Request, Response, body::Bytes, server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use std::{convert::Infallible, sync::Arc, time::Duration};
pub(crate) use studio_access::{remote_studio, studio_available};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::Semaphore, time::timeout};
use uuid::Uuid;

pub fn messages(row: &Value) -> Vec<Value> {
    display_messages(row, false)
}
pub fn local_messages(row: &Value) -> Vec<Value> {
    display_messages(row, true)
}
fn display_messages(row: &Value, local: bool) -> Vec<Value> {
    row["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["hidden"] != true && m["internal"] != true)
        .map(|m| {
            let mut msg = json!({
                "author":m["author"].as_str(),"deviceName":m["deviceName"].as_str(),
                "text":m["text"].as_str(),"at":m["at"].as_str(),
                "attachments":m["nativeMedia"].as_array(),"missing":m["mediaMissing"]==true,
                "mail":m["mail"].as_object()
            });
            if local {
                if let Some(usage) = crate::agent::project_usage(&m["nativeUsage"]) {
                    msg["usage"] = usage;
                }
                if let Some(passed) = m["nativeReview"].as_bool() {
                    msg["reviewPassed"] = json!(passed);
                }
                if m["nativeBatch"].is_string() && m["nativeBatch"] == row["nativeRun"]["batch"] {
                    msg["stepId"] = json!(m["nativeStep"].as_str());
                }
            }
            msg
        })
        .collect()
}
pub fn project(rooms: &[Value]) -> Bytes {
    let rows: Vec<_> = rooms
        .iter()
        .map(|r| {
            let tasks: Vec<_> = r["tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| {
                    json!({
                        "title":t["title"].as_str(),"agent":t["agent"].as_str(),
                        "status":t["status"].as_str(),"messages":messages(t)
                    })
                })
                .collect();
            json!({"name":r["name"].as_str(),"messages":messages(r),"tasks":tasks})
        })
        .collect();
    Value::Array(rows).to_string().into()
}
// An explicit allowlist keeps the app self-contained. The read-only archive
// and remote device endpoints never serve the local session client.
fn module_source(path: &str) -> Option<&'static str> {
    Some(match path {
        "/diff.js" => include_str!("../../../public/diff.js"),
        "/inspector.js" => include_str!("inspector.js"),
        "/projects.js" => include_str!("projects.js"),
        "/automation.js" => include_str!("automation.js"),
        "/terminal.js" => include_str!("terminal.js"),
        "/app.js" => include_str!("studio.js"),
        "/browser-link.js" => include_str!("browser-link.js"),
        "/qr-svg.js" => include_str!("../../../lib/qr-svg.js"),
        "/profiles.js" => include_str!("profiles.js"),
        "/custom.js" => include_str!("custom.js"),
        "/sharing.js" => include_str!("sharing.js"),
        "/navigation.js" => include_str!("navigation.js"),
        "/composer.js" => include_str!("composer.js"),
        "/workspace.js" => include_str!("workspace.js"),
        "/conversation.js" => include_str!("conversation.js"),
        "/sidebar-ui.js" => include_str!("../../../public/sidebar-ui.js"),
        "/needs-you-ui.js" => include_str!("../../../public/needs-you-ui.js"),
        "/uistacks-ui.js" => include_str!("../../../public/uistacks-ui.js"),
        "/search-ui.js" => include_str!("../../../public/search-ui.js"),
        "/layout-rules.js" => include_str!("../../../public/layout-rules.js"),
        "/ui-format.js" => include_str!("../../../public/ui-format.js"),
        "/run-state.js" => include_str!("../../../public/run-state.js"),
        "/markdown-text.js" => include_str!("../../../public/markdown-text.js"),
        "/api-client.js" => include_str!("../../../public/api-client.js"),
        "/markdown-it.js" => markdown::library()?,
        "/markdown.js" => markdown::renderer(),
        _ => return None,
    })
}

// The URL allowlist is fixed. The optional Markdown library is verified
// once at startup, never resolved from a requested URL or a room.
fn classic_source(path: &str) -> Option<&'static str> {
    let file = path.strip_prefix("/classic/")?;
    macro_rules! assets {
        ($($name:literal),+ $(,)?) => {
            match file {
                $($name => Some(include_str!(concat!("../../../public/", $name))),)+
                "markdown.js" => module_source("/markdown.js"),
                "markdown-it.js" => module_source("/markdown-it.js"),
                _ => None,
            }
        }
    }
    assets!(
        "account-ui.js",
        "api-client.js",
        "app.js",
        "attachment-types.js",
        "billing-ui.js",
        "changes-ui.js",
        "citations-ui.js",
        "code-ui.js",
        "composer-extras.js",
        "diagnostics-ui.js",
        "diff-rail-ui.js",
        "diff-review-ui.js",
        "diff.js",
        "feed-groups.js",
        "gh-account-ui.js",
        "git-quickbar-ui.js",
        "i18n.js",
        "layout-rules.js",
        "local-auth-ui.js",
        "markdown-text.js",
        "mcp-ui.js",
        "metrics-ui.js",
        "needs-you-ui.js",
        "orca-tools-ui.js",
        "page-title.js",
        "press-guard.js",
        "preview-ui.js",
        "project-board.js",
        "project-cli-ui.js",
        "project-coordination.js",
        "project-followups.js",
        "project-mcp-ui.js",
        "project-recovery.js",
        "project-transfer.js",
        "quorum-ui.js",
        "quota-ui.js",
        "remote-ui.js",
        "run-card.js",
        "run-state.js",
        "search-ui.js",
        "session-mail.js",
        "sidebar-ui.js",
        "silence-setting.js",
        "sound-ui.js",
        "storage-ui.js",
        "terminal-drawer-ui.js",
        "ui-format.js",
        "uistacks-ui.js",
        "voice-ui.js",
    )
}

// A top-level document navigation conveys no authority. Pair codes are
// redeemed exclusively by the origin which issued the live invitation.
fn pairing_page(projects: &Projects, query: &str) -> Reply {
    let code = query.strip_prefix("code=").unwrap_or_default();
    if code.len() == 12 && code.bytes().all(|b| b.is_ascii_hexdigit()) {
        if let Ok(entries) = projects.entries() {
            if let Some(origin) = entries.iter().find_map(|p| p.remote.pair_origin(code)) {
                if let Ok(location) = format!("{origin}/pair#{code}").parse() {
                    let mut res = reply(302, "text/plain", "");
                    res.headers_mut().insert("location", location);
                    return res;
                }
            }
        }
    }
    let error = if query.is_empty() {
        ""
    } else {
        r#"<p class="form-error" role="alert">연결 코드가 만료되었거나 이미 사용되었습니다. Mac에서 새 QR 코드를 만드세요.</p>"#
    };
    let page = include_str!("pair.html")
        .replace("${appVersion}", markdown::version())
        .replace("${errorLine}", error);
    let mut res = reply(401, "text/html; charset=utf-8", page);
    let key = "content-security-policy";
    if let Some(policy) = res
        .headers()
        .get(key)
        .and_then(|p| p.to_str().ok())
        .and_then(|p| {
            p.replace("form-action 'none'", "form-action 'self'")
                .parse()
                .ok()
        })
    {
        res.headers_mut().insert(key, policy);
    }
    res
}

struct Archive {
    installed: Option<crate::installed::Host>,
    accounts: crate::accounts::Accounts,
    projects: Option<Arc<Projects>>,
    host: String,
    key: String,
    rooms: Bytes,
}
pub(crate) type Reply = Response<UnsyncBoxBody<Bytes, Infallible>>;
pub(crate) fn reply(status: u16, mime: &str, body: impl Into<Bytes>) -> Reply {
    Response::builder().status(status)
    .header("content-type",mime)
    .header("cache-control","no-store")
    .header("x-content-type-options","nosniff")
    .header("referrer-policy","no-referrer")
    .header("cross-origin-resource-policy","same-origin")
    .header("content-security-policy","default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; manifest-src 'self'; img-src 'self' blob:; media-src 'self' blob:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'")
    .body(Full::new(body.into()).boxed_unsync()).expect("static headers")
}
impl Archive {
    fn is_classic<B>(&self, req: &Request<B>) -> bool {
        self.installed.is_some()
            && (req
                .headers()
                .get("x-quorum-classic")
                .is_some_and(|h| h == "1")
                || req
                    .headers()
                    .get("x-quorum-auth")
                    .is_some_and(|h| h.as_bytes().starts_with(b"qc1.")))
    }
    fn pass<B>(&self, req: &Request<B>) -> Option<String> {
        let file = &self.installed.as_ref()?.browsers;
        let id = req
            .headers()
            .get("x-quorum-auth")?
            .to_str()
            .ok()?
            .split('.')
            .nth(1)?;
        crate::installed_auth::ticket(file, &self.key, id)
    }
    async fn route(&self, req: Request<hyper::body::Incoming>) -> Reply {
        use http_body_util::Limited;
        let Some(projects) = &self.projects else {
            return self.handle(&req);
        };
        if !self.allowed(&req) {
            return reply(403, "text/plain", "Forbidden");
        }
        let path = req.uri().path().to_string();

        let classic = self.is_classic(&req);
        if let Some(host) = &self.installed {
            if req.method() == "GET" {
                if path == "/pair" {
                    return pairing_page(projects, req.uri().query().unwrap_or(""));
                }
                if path == "/app.js" {
                    return reply(
                        200,
                        "text/javascript; charset=utf-8",
                        include_str!("classic.js"),
                    );
                }
                if path == "/styles.css" {
                    return reply(
                        200,
                        "text/css; charset=utf-8",
                        include_str!("../../../public/styles.css"),
                    );
                }
                if let Some(source) = classic_source(&path) {
                    return reply(200, "text/javascript; charset=utf-8", source);
                }
            }
            if classic && req.method() == "GET" && path == "/api/local-auth/status" {
                let ticket = self.auth(&req).then(|| self.pass(&req)).flatten();
                return reply(
                    200,
                    "application/json",
                    json!({"authenticated":ticket.is_some(),"ticket":ticket}).to_string(),
                );
            }
            let query = req.uri().query().unwrap_or_default().to_owned();
            if classic
                && req.method() == "POST"
                && matches!(
                    path.as_str(),
                    "/api/local-auth/request" | "/api/local-auth/redeem"
                )
            {
                if req.uri().query().is_some()
                    || req.headers().keys().any(|h| {
                        h.as_str() == "forwarded" || h.as_str().starts_with("x-forwarded-")
                    })
                    || !req
                        .headers()
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|v| {
                            v.split(';')
                                .next()
                                .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
                        })
                {
                    return classic::fail("FORBIDDEN");
                }
                let Ok(buf) = Limited::new(req.into_body(), 1024).collect().await else {
                    return classic::fail("SIZE");
                };
                let Ok(body) = serde_json::from_slice::<Value>(&buf.to_bytes()) else {
                    return classic::fail("INVALID_INPUT");
                };
                return crate::installed_pair::pair(host, &path, &body).await;
            }
            let read = classic::param(&query, "qa");
            let asset =
                req.method() == "GET" && !read.is_empty() && classic::downloadable(&path, &query);
            if (classic || asset) && path.starts_with("/api/") && path != "/api/version" {
                let authenticated = classic && self.auth(&req);
                if !(authenticated
                    || asset && crate::installed_auth::readable(&host.browsers, &self.key, &read))
                {
                    return reply(
                        401,
                        "application/json",
                        json!({"error":errors::text("AUTH"),"code":"AUTH","localAuthRequired":true})
                            .to_string(),
                    );
                }
                let pass = if authenticated {
                    self.pass(&req).unwrap_or_default()
                } else {
                    read
                };
                let last_event_id = req
                    .headers()
                    .get("last-event-id")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|value| value.parse().ok())
                    .or_else(|| classic::param(&query, "lastEventId").parse().ok());
                let method = req.method().to_string();
                let range = req
                    .headers()
                    .get("range")
                    .and_then(|h| h.to_str().ok())
                    .unwrap_or("")
                    .to_owned();
                let body = if method == "POST" {
                    if !req
                        .headers()
                        .get("content-type")
                        .and_then(|h| h.to_str().ok())
                        .is_some_and(|v| {
                            v.split(';')
                                .next()
                                .is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json"))
                        })
                    {
                        return classic::fail("CONTENT_TYPE");
                    }
                    let limit = if path.ends_with("/attachments") || path.contains("/mail") {
                        9 * 1024 * 1024
                    } else if path.starts_with("/api/projects/") {
                        1536 * 1024
                    } else {
                        48_000
                    };
                    let Ok(buf) = Limited::new(req.into_body(), limit).collect().await else {
                        return classic::fail("SIZE");
                    };
                    match serde_json::from_slice::<Value>(&buf.to_bytes()) {
                        Ok(v) if v.is_object() => v,
                        _ => return classic::fail("INVALID_INPUT"),
                    }
                } else {
                    Value::Null
                };
                return classic::Request {
                    last_event_id,
                    method: &method,
                    path: &path,
                    query: &query,
                    range: &range,
                    body: &body,
                    projects,
                    accounts: &self.accounts,
                    host,
                    pass: &pass,
                    active_device: None,
                    key: &self.key,
                    version: &host.version,
                }
                .serve()
                .await;
            }
        }
        if req.method() == "GET" && path == "/api/version" {
            if let Some(host) = &self.installed {
                let Ok((running, terminals)) = projects.activity() else {
                    return reply(503, "text/plain", "Busy");
                };
                return reply(200,"application/json",json!({"version":host.version,"runtimeVersion":host.binary_version,
                  "engine":"quorum-native","startedAt":host.started,"runningRooms":running,"runningTerminals":terminals}).to_string());
            }
        }
        if req.method() == "GET" {
            if path == "/host-mode.js" {
                return reply(
                    200,
                    "text/javascript; charset=utf-8",
                    if self.installed.is_some() {
                        "export default true;"
                    } else {
                        "export default false;"
                    },
                );
            }
            if let Some(module) = module_source(&path) {
                return reply(200, "text/javascript; charset=utf-8", module);
            }
            match path.as_str() {
                "/" => {
                    let mut home = reply(
                        200,
                        "text/html; charset=utf-8",
                        if self.installed.is_some() {
                            markdown::index()
                        } else {
                            include_str!("../../../public/index.html")
                        },
                    );
                    // Sandboxed development frames are local-only and available
                    // solely on the full workspace, never on remote devices.
                    let policy = "content-security-policy";
                    if let Some(value) = home
                        .headers()
                        .get(policy)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|base| {
                            format!(
                                "{base}; frame-src http://127.0.0.1:*{}",
                                if self.installed.is_some() {
                                    " http://localhost:*"
                                } else {
                                    ""
                                }
                            )
                            .parse::<hyper::header::HeaderValue>()
                            .ok()
                        })
                    {
                        home.headers_mut().insert(policy, value);
                    }
                    return home;
                }
                "/styles.css" => {
                    return reply(
                        200,
                        "text/css; charset=utf-8",
                        concat!(
                            include_str!("../../../public/styles.css"),
                            "\n",
                            include_str!("studio.css"),
                            "\n",
                            include_str!("profiles.css"),
                            "\n",
                            include_str!("custom.css"),
                            "\n",
                            include_str!("sharing.css"),
                            "\n",
                            include_str!("navigation.css"),
                            "\n",
                            include_str!("composer.css"),
                            "\n",
                            include_str!("inspector.css"),
                            "\n",
                            include_str!("workspace.css"),
                            "\n",
                            include_str!("automation.css"),
                            "\n",
                            include_str!("terminal.css"),
                            "\n",
                            include_str!("projects.css")
                        ),
                    );
                }
                "/manifest.webmanifest" => {
                    return reply(
                        200,
                        "application/manifest+json",
                        include_str!("../../../public/manifest.webmanifest"),
                    );
                }
                "/favicon.ico" => {
                    return reply(
                        200,
                        "image/x-icon",
                        Bytes::from_static(include_bytes!("../../../public/favicon.ico")),
                    );
                }
                "/favicon-16x16.png" => {
                    return reply(
                        200,
                        "image/png",
                        Bytes::from_static(include_bytes!("../../../public/favicon-16x16.png")),
                    );
                }
                "/favicon-32x32.png" => {
                    return reply(
                        200,
                        "image/png",
                        Bytes::from_static(include_bytes!("../../../public/favicon-32x32.png")),
                    );
                }
                "/icons/apple-touch-icon.png" => {
                    return reply(
                        200,
                        "image/png",
                        Bytes::from_static(include_bytes!(
                            "../../../public/icons/apple-touch-icon.png"
                        )),
                    );
                }
                "/icons/icon-192.png" => {
                    return reply(
                        200,
                        "image/png",
                        Bytes::from_static(include_bytes!("../../../public/icons/icon-192.png")),
                    );
                }
                "/icons/icon-512.png" => {
                    return reply(
                        200,
                        "image/png",
                        Bytes::from_static(include_bytes!("../../../public/icons/icon-512.png")),
                    );
                }
                "/icons/icon-maskable-512.png" => {
                    return reply(
                        200,
                        "image/png",
                        Bytes::from_static(include_bytes!(
                            "../../../public/icons/icon-maskable-512.png"
                        )),
                    );
                }
                "/favicon.svg" => {
                    return reply(
                        200,
                        "image/svg+xml",
                        include_str!("../../../public/favicon.svg"),
                    );
                }
                "/api/local-auth/status" => {
                    return reply(
                        200,
                        "application/json",
                        json!({"authenticated":self.auth(&req)}).to_string(),
                    );
                }
                _ => {}
            }
        }
        if !self.auth(&req) {
            return reply(403, "application/json", r#"{"error":"AUTH"}"#);
        }
        let mut ids = req.headers().get_all("x-quorum-project").iter();
        let requested = ids.next().map(|h| h.to_str().unwrap_or(""));
        let Some(entry) = projects
            .resolve(requested)
            .ok()
            .filter(|_| ids.next().is_none())
        else {
            return reply(404, "application/json", r#"{"error":"PROJECT_MISSING"}"#);
        };
        let app = &entry.app;
        if path == "/api/uploads" || path.starts_with("/api/media/") {
            let Ok(root) = app.lock().map(|s| s.media_root()) else {
                return reply(503, "text/plain", "Busy");
            };
            if req.method() == "POST" && path == "/api/uploads" {
                let Ok(data) = Limited::new(req.into_body(), media::LIMIT).collect().await else {
                    return reply(413, "application/json", r#"{"error":"MEDIA_SIZE"}"#);
                };
                let bytes = data.to_bytes();
                return match tokio::task::spawn_blocking(move || media::save(&root, &bytes)).await {
                    Ok(Ok(info)) => reply(201, "application/json", info.to_string()),
                    Ok(Err(e)) => reply(400, "application/json", json!({"error":e}).to_string()),
                    Err(_) => reply(500, "application/json", r#"{"error":"MEDIA_IO"}"#),
                };
            }
            if req.method() == "GET" {
                if let Some(id) = path.strip_prefix("/api/media/") {
                    let id = id.to_owned();
                    let range = req
                        .headers()
                        .get("range")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_owned();
                    if let Ok(Ok(res)) = tokio::task::spawn_blocking(move || {
                        classic::media::native_reply(&root, &id, &range)
                    })
                    .await
                    {
                        return res;
                    }
                }
            }
            return reply(404, "text/plain", "Not found");
        }
        let result = match (req.method().as_str(), path.as_str()) {
            #[cfg(target_os = "macos")]
            ("POST", "/api/tools/choose-blender") => crate::tools::choose_blender().await,
            #[cfg(target_os = "macos")]
            ("POST", "/api/tools/export") => {
                let Ok(source) = app.lock().map(|s| s.snapshot()) else {
                    return reply(503, "text/plain", "Busy");
                };
                crate::desktop::export(source).await
            }
            ("GET", "/api/projects") => projects.index(&entry),
            ("GET", "/api/tools") => Ok(crate::tools::available()),
            ("POST", "/api/tools/unity" | "/api/tools/blender") => {
                crate::tools::diagnose(path.trim_start_matches("/api/tools/")).await
            }
            ("GET", "/api/git/status" | "/api/git/diff" | "/api/git/files" | "/api/git/branch") => {
                let Ok(project) = app.lock().map(|s| s.project()) else {
                    return reply(503, "text/plain", "Busy");
                };
                match path.as_str() {
                    "/api/git/files" => crate::source::files(&project).await,
                    "/api/git/branch" => crate::source::branch(&project).await,
                    _ => crate::tools::git(&project, path.ends_with("diff")).await,
                }
            }
            ("GET", "/api/state" | "/api/rooms" | "/api/revision") => app
                .lock()
                .map_err(|_| "STATE")
                .map(|s| match path.as_str() {
                    "/api/revision" => s.revision(),
                    "/api/rooms" => s.state()["rooms"].take(),
                    _ => s.state(),
                }),
            ("POST", _)
                if req
                    .headers()
                    .get("content-type")
                    .is_some_and(|v| v == "application/json") =>
            {
                let Ok(body) = Limited::new(
                    req.into_body(),
                    if path.ends_with("/mail") {
                        524288
                    } else {
                        65536
                    },
                )
                .collect()
                .await
                else {
                    return reply(413, "application/json", r#"{"error":"SIZE"}"#);
                };
                match serde_json::from_slice::<Value>(&body.to_bytes()) {
                    #[cfg(target_os = "macos")]
                    Ok(v) if path == "/api/projects" => projects.choose(v).await,
                    Ok(v) if path == "/api/terminal" => entry.terminal.request(app, v),
                    Ok(v) if path == "/api/accounts" => {
                        if v["action"] == "remove" && !projects.idle() {
                            Err("BUSY")
                        } else {
                            self.accounts.request(v).await
                        }
                    }
                    Ok(v) if path == "/api/git/file" => {
                        let Ok(project) = app.lock().map(|s| s.project()) else {
                            return reply(503, "text/plain", "Busy");
                        };
                        crate::source::file(project, v).await
                    }
                    Ok(v) if path == "/api/custom" => crate::custom::request(v).await,
                    Ok(v) if path == "/api/remote" => {
                        classic::integrations::remote_request(projects, &entry, v).await
                    }
                    Ok(v) if path == "/api/git/restore" || path == "/api/git/preview" => {
                        Studio::restore(app, v, path.ends_with("preview")).await
                    }
                    Ok(v) => Studio::change(app, &path, v),
                    Err(_) => Err("INVALID_INPUT"),
                }
            }
            _ => Err("UNKNOWN_ROUTE"),
        };
        match result {
            Ok(v) => reply(200, "application/json", v.to_string()),
            Err(e) => reply(
                match e {
                    "UNKNOWN_ROUTE" | "ROOM_NOT_FOUND" => 404,
                    "EDIT_DISABLED" | "TERMINAL_BLOCKED" => 403,
                    "BUSY" | "STALE_RUN" | "UNDO_CONFLICT" | "UNDO_GIT_CHANGED" => 409,
                    _ => 400,
                },
                "application/json",
                json!({"error":e}).to_string(),
            ),
        }
    }
    fn auth<B>(&self, req: &Request<B>) -> bool {
        let mut values = req.headers().get_all("x-quorum-auth").iter();
        let Some(token) = values.next().filter(|_| values.next().is_none()) else {
            return false;
        };
        if let Some(host) = &self.installed {
            return token
                .to_str()
                .is_ok_and(|v| crate::installed_auth::authorized(&host.browsers, v));
        }
        bool::from(token.as_bytes().ct_eq(self.key.as_bytes()))
    }
    fn allowed<B>(&self, req: &Request<B>) -> bool {
        let h = req.headers();
        let query = req.uri().query();
        let path = req.uri().path();
        let permitted_query = self.installed.is_some()
            && ((self.is_classic(req) && path.starts_with("/api/"))
                || (req.method() == "GET"
                    && classic::downloadable(path, query.unwrap_or_default()))
                || (req.method() == "GET"
                    && (matches!(path, "/" | "/pair")
                        || (matches!(path, "/app.js" | "/styles.css")
                            && query.is_some_and(|q| {
                                q.strip_prefix("v=").is_some_and(|v| {
                                    v.len() == 12 && v.bytes().all(|b| b.is_ascii_hexdigit())
                                })
                            })))));
        if (query.is_some() && !permitted_query)
            || h.get("host").is_none_or(|v| v != self.host.as_str())
            || h.get("origin")
                .is_some_and(|v| v != format!("http://{}", self.host).as_str())
        {
            return false;
        }
        match h.get("sec-fetch-site").map(|v| v.as_bytes()) {
            None | Some(b"same-origin" | b"none") => true,
            // Chrome marks a tab opened from an external link as cross-site.
            // Only the installed app's static landing document can be opened this way.
            Some(b"cross-site" | b"same-site") => {
                self.installed.is_some()
                    && req.method() == "GET"
                    && matches!(path, "/" | "/pair")
                    && h.get("sec-fetch-mode").is_some_and(|v| v == "navigate")
                    && h.get("sec-fetch-dest").is_some_and(|v| v == "document")
            }
            _ => false,
        }
    }
    fn handle<B>(&self, req: &Request<B>) -> Reply {
        let deny = || reply(403, "text/plain", "Forbidden");
        if req.method() != "GET" || !self.allowed(req) {
            return deny();
        }
        match req.uri().path() {
            "/" => reply(200, "text/html; charset=utf-8", include_str!("index.html")),
            "/reader.js" => reply(
                200,
                "text/javascript; charset=utf-8",
                include_str!("reader.js"),
            ),
            "/reader.css" => reply(200, "text/css; charset=utf-8", include_str!("reader.css")),
            "/api/rooms" if self.auth(req) => reply(200, "application/json", self.rooms.clone()),
            "/api/rooms" => deny(),
            _ => reply(404, "text/plain", "Not found"),
        }
    }
}

pub async fn listen(rooms: Bytes, projects: Option<Projects>, desktop: bool) -> Result<()> {
    listen_at(rooms, projects, desktop, None).await
}
pub(crate) async fn serve_host(projects: Projects, mut host: crate::installed::Host) -> Result<()> {
    host.version = markdown::version().to_owned();
    listen_at(Bytes::new(), Some(projects), false, Some(host)).await
}
// Account probes run independently from HTTP and from the scheduling clock.
// The pending marker is bound to this process and a specific unsent request.
async fn watch_allowances(archive: Arc<Archive>) {
    classic::recovery::start();
    let Some(projects) = &archive.projects else {
        return;
    };
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Ok(open) = projects.entries() else { return };
        if !open
            .iter()
            .any(|entry| classic::recovery::pending(&entry.app))
        {
            continue;
        }
        let remaining = classic::recovery::probe(&archive.accounts).await;
        for entry in open {
            if classic::recovery::tick(&entry.app, &remaining).unwrap_or(false) {
                break;
            }
        }
        tokio::time::sleep(Duration::from_secs(29)).await;
    }
}

async fn listen_at(
    rooms: Bytes,
    projects: Option<Projects>,
    desktop: bool,
    installed: Option<crate::installed::Host>,
) -> Result<()> {
    let port = installed.as_ref().map_or(0, |s| s.port);
    let managed = installed.is_some();
    if projects.is_some() {
        markdown::initialize();
    }
    let socket = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|_| "BIND")?;
    let address = socket.local_addr().map_err(|_| "BIND")?;
    crate::browser::block_host_port(address.port());
    let host = address.to_string();
    let key = Uuid::new_v4().simple().to_string();
    let archive = Arc::new(Archive {
        installed,
        accounts: Default::default(),
        host,
        key,
        rooms,
        projects: projects.map(Arc::new),
    });
    if managed && port > 0 {
        studio_access::register(&archive);
    }
    // Keep the preview cap separate from the long-lived installed server.
    // Each open room can hold a streaming connection for its entire lifetime.
    let slots = (!managed).then(|| Arc::new(Semaphore::new(16)));
    let url = format!("http://{}/#{}", archive.host, archive.key);
    if managed {
        println!("http://{}/", archive.host);
    } else if !desktop {
        println!("{url}");
    }
    let window = async {
        #[cfg(target_os = "macos")]
        if desktop {
            return crate::desktop::window(&url).await;
        }
        std::future::pending::<()>().await
    };
    tokio::pin!(window);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|_| "SIGNAL")?;
    #[cfg(not(test))]
    let reaper = archive.projects.as_ref().and_then(|_| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| quorum_process::child::reaper::start(&exe, "watch-children"))
    });
    if let (Some(projects), Some(host)) = (&archive.projects, &archive.installed) {
        if let Some(root) = host.browsers.parent() {
            quorum_files::write(&root.join("host.pid"), &std::process::id().to_string())?;
            classic::accounts::enable_notifications(root, port);
            classic::integrations::restore_sharing(projects.clone(), root.to_path_buf());
        }
    }
    let recovery = (managed
        && port != 0
        && std::env::var_os("QUORUM_NO_AUTOMATIONS").as_deref() != Some(std::ffi::OsStr::new("1")))
    .then(|| tokio::spawn(watch_allowances(archive.clone())));
    let mut awake = crate::awake::Awake::default();
    let mut classic_schedules = Studio::classic_timer();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let (stream, _) = tokio::select! {
            _ = classic_schedules.tick(), if archive.projects.is_some() => {
                if let Some(projects) = &archive.projects {
                    for entry in projects.entries()? {
                        let _ = Studio::tick_classic(&entry.app, managed && port == 0);
                    }
                }
                continue;
            }
            _ = tick.tick(), if archive.projects.is_some() => {
                if let Some(projects) = &archive.projects {
                    for entry in projects.entries()? {
                        // The studio records skipped jobs and flags failed writes.
                        // Other projects can still run independently.
                        let _ = Studio::tick(&entry.app, managed && port == 0);
                    }
                    if port != 0 {
                        awake.update(!projects.idle());
                    }
                }
                continue;
            }
            r = socket.accept() => match r {
                Ok(pair) => pair,
                Err(e) if managed && matches!(e.raw_os_error(), Some(nix::libc::EMFILE | nix::libc::ENFILE)) => {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionAborted => continue,
                Err(_) => return Err("ACCEPT"),
            },
            _ = tokio::signal::ctrl_c() => break,
            _ = term.recv() => break,
            _ = &mut window => break,
        };
        let Ok(permit) = slots.clone().map(Semaphore::try_acquire_owned).transpose() else {
            continue;
        };
        let state = archive.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let handler = service_fn(move |req| {
                let state = state.clone();
                async move { Ok::<_, Infallible>(state.route(req).await) }
            });
            let mut server = http1::Builder::new();
            server
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(if managed { 60 } else { 5 }));
            let connection = server.serve_connection(TokioIo::new(stream), handler);
            if managed {
                // A live event stream remains open until either peer closes it.
                let _ = connection.await;
            } else {
                let _ = timeout(
                    Duration::from_secs(if desktop { 600 } else { 60 }),
                    connection,
                )
                .await;
            }
        });
    }
    if let Some(recovery) = recovery {
        recovery.abort();
        let _ = recovery.await;
    }
    if let Some(projects) = &archive.projects {
        let opened = projects.entries()?;
        for entry in &opened {
            entry.app.lock().map_err(|_| "STATE")?.stop_all();
        }
        let mut shutdown = tokio::task::JoinSet::new();
        for entry in opened {
            shutdown.spawn(async move {
                tokio::join!(entry.remote.shutdown(), entry.terminal.shutdown());
                let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
                loop {
                    let done = entry
                        .app
                        .lock()
                        .map(|s| {
                            s.idle()
                                || (tokio::time::Instant::now() >= deadline
                                    && !s.changing_checkout())
                        })
                        .unwrap_or(true);
                    if done {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
        }
        while let Some(result) = shutdown.join_next().await {
            result.map_err(|_| "STATE")?;
        }
    }
    #[cfg(not(test))]
    drop(reaper);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_display_fields_survive() {
        let bytes = project(&[json!({"name":"한글","sessions":{"codex":"private"},
            "messages":[{"text":"private","hidden":true},{"author":{"id":"private"},"text":"ok"}],
            "tasks":[{"agent":"codex","title":"검증","messages":[{"internal":true,"text":"private"}]}]
        })]);
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(!text.contains("private"));
        assert!(text.contains("검증") && text.contains("ok"));
    }

    #[tokio::test]
    async fn an_old_pairing_code_names_the_place_of_the_next_one() {
        let page = async |query: &str| {
            let reply = pairing_page(&Projects::installed(), query);
            let bytes = reply.into_body().collect().await.unwrap().to_bytes();
            String::from_utf8(bytes.to_vec()).unwrap()
        };
        let error = "Mac에서 새 QR 코드를 만드세요.";
        assert!(!page("").await.contains(error));
        let old = page("code=0123456789ab").await;
        assert!(old.contains(error) && !old.contains("맥에서"));
    }

    #[test]
    fn bearer_is_required_and_does_not_override_origin_or_method() {
        let a = Archive {
            installed: None,
            accounts: Default::default(),
            projects: None,
            host: "127.0.0.1:9000".into(),
            key: "test".into(),
            rooms: Bytes::new(),
        };
        let status = |method: &str, host: &str, key: &str, origin: &str| {
            let req = Request::builder()
                .uri("/api/rooms")
                .method(method)
                .header("host", host)
                .header("origin", origin)
                .header("x-quorum-auth", key)
                .body(())
                .unwrap();
            a.handle(&req).status()
        };
        let origin = "http://127.0.0.1:9000";
        assert_eq!(status("GET", &a.host, "test", origin), 200);
        assert_eq!(status("GET", &a.host, "other", origin), 403);
        assert_eq!(status("GET", "example.invalid", "test", origin), 403);
        assert_eq!(status("POST", &a.host, "test", origin), 403);
        assert_eq!(status("GET", &a.host, "test", "null"), 403);
    }
}
