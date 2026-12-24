//! Dedicated, paired device endpoint. This listener never has the local admin
//! key and does not proxy any local routes, even after successful pairing.
mod access;
mod serve;
mod storage;
mod studio;
use crate::{
    Result, agent, media,
    studio::{Shared, Studio},
    web::{Reply, reply},
};
use access::{Access, Device};
use http_body_util::{BodyExt, Limited};
use hyper::{Request, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
pub use serve::watch_serve;
use serve::{Options, Provider, Tunnel};
use std::{
    convert::Infallible,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use storage::Store;
use tokio::{
    sync::{Mutex as AsyncMutex, Semaphore, SemaphorePermit, oneshot, watch},
    task::{JoinHandle, JoinSet},
    time::timeout,
};

pub(crate) fn valid_origin(url: &str) -> bool {
    serve::valid_origin(url)
}

// Foreground Serve routes and CLI logins are host resources shared by projects.
// Reserve through startup and until the previous child has fully shut down.
static TUNNEL: Semaphore = Semaphore::const_new(1);

pub struct Remote {
    session: AsyncMutex<Option<Running>>,
    closing: watch::Sender<bool>,
}
impl Default for Remote {
    fn default() -> Self {
        Self {
            session: Default::default(),
            closing: watch::channel(false).0,
        }
    }
}

struct Running {
    provider: Provider,
    endpoint: Arc<Endpoint>,
    fixed: bool,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

struct Endpoint {
    app: Shared,
    host: String,
    grants: Mutex<Access>,
    closed: AtomicBool,
    sleep: Mutex<Option<tokio::process::Child>>,
}

impl Remote {
    pub(crate) fn pair_origin(&self, code: &str) -> Option<String> {
        let session = self.session.try_lock().ok()?;
        let running = session.as_ref()?;
        if !running.endpoint.grants.lock().ok()?.has_code(code) {
            return None;
        }
        (!running.task.is_finished() && !running.endpoint.closed.load(Ordering::Acquire))
            .then(|| format!("https://{}", running.endpoint.host))
    }
    pub(crate) fn active(&self) -> Result<bool> {
        Ok(self
            .session
            .try_lock()
            .map_err(|_| "REMOTE_BUSY")?
            .as_ref()
            .is_some_and(|s| !s.task.is_finished()))
    }
    pub async fn shutdown(&self) {
        self.closing.send_replace(true);
        if let Some(running) = self.session.lock().await.take() {
            running.stop().await;
        }
    }
    pub async fn request(&self, app: &Shared, v: Value) -> Result<Value> {
        let action = v["action"].as_str().ok_or("INVALID_INPUT")?;
        let mut session = self.session.try_lock().map_err(|_| "REMOTE_BUSY")?;
        if session.as_ref().is_some_and(|s| s.task.is_finished()) {
            *session = None
        }
        // A broken settings file or an unavailable project can never keep
        // the listener alive after an explicit stop.
        if action == "stop" {
            if let Some(running) = session.take() {
                running.stop().await
            }
        }
        let store = Store::new(app)?;
        let mut saved = match action {
            "stop" | "revoke" | "revokeAll" | "clearToken" => {
                Options::saved(&store).unwrap_or_default()
            }
            _ => Options::saved(&store)?,
        };
        match action {
            "start" if v["confirmed"] != true => return Err("INVALID_INPUT"),
            "start" => {
                let provider = Provider::requested(&v)?;
                if session.is_some() {
                    return Err("REMOTE_BUSY");
                }
                let options = Options::parse(provider, &v, &saved)?;
                let permit = TUNNEL.try_acquire().map_err(|_| "REMOTE_BUSY")?;
                let mut shutdown = self.closing.subscribe();
                let tunnel = tokio::select! {
                    biased;
                    _=shutdown.wait_for(|s|*s)=>return Err("REMOTE_INACTIVE"),
                    result=Tunnel::start(provider,&options,&store)=>result?,
                };
                let mut access = Access::load(store.clone(), &tunnel.host)?;
                let fixed = !options.host.is_empty();
                if provider == Provider::Cloudflared && (fixed || v["clearTunnelToken"] == true) {
                    options.save(&store)?;
                    saved = options;
                }
                app.lock().map_err(|_| "STATE")?.set_shared(access.rooms());
                *session = Some(Running::start(
                    app.clone(),
                    tunnel,
                    provider,
                    permit,
                    access,
                    fixed,
                ));
            }
            _ => {}
        }
        let Some(running) = session.as_ref() else {
            if !matches!(
                action,
                "stop" | "status" | "revoke" | "revokeAll" | "clearToken"
            ) {
                return Err("REMOTE_INACTIVE");
            }
            if action == "clearToken" {
                saved = Options::default();
                saved.save(&store)?;
            }
            let mut access = Access::load(store, "")?;
            match action {
                "revoke" => access.revoke(v["id"].as_str().ok_or("INVALID_INPUT")?)?,
                "revokeAll" => access.revoke_all()?,
                _ => {}
            }
            let providers = Provider::installed();
            return Ok(json!({
                "installed":providers["tailscale"],"providers":providers,
                "active":false,"otherActive":TUNNEL.available_permits()==0,
                "url":null,"devices":access.view()["devices"],"pending":[],"pairId":null,"pairExpiresIn":0,
                "cloudflareHost":saved.host
            }));
        };
        let ep = &running.endpoint;
        let mut grants = ep.grants.lock().map_err(|_| "STATE")?;
        if ep.closed.load(Ordering::Acquire) {
            return Err("REMOTE_INACTIVE");
        }
        let sleep = ep.prevent_sleep(if action == "sleep" {
            Some(v["preventSleep"].as_bool().ok_or("INVALID_INPUT")?)
        } else {
            None
        })?;
        let code = match action {
            "pair" => {
                let room = v["roomId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("INVALID_INPUT")?;
                // Hold both locks in grants -> Studio order while issuing the
                // code, so no scheduled run can start in the grant window.
                let mut studio = app.lock().map_err(|_| "STATE")?;
                let state = studio.state();
                if !state["rooms"]
                    .as_array()
                    .is_some_and(|rooms| rooms.iter().any(|r| r["id"] == room))
                {
                    return Err("ROOM_NOT_FOUND");
                }
                grants.set_other_devices(v["otherDevices"].as_u64().ok_or("STATE")? as usize);
                let code = grants.issue_label(
                    room,
                    v["ask"] == true,
                    v["label"].as_str().unwrap_or(""),
                )?;
                studio.set_shared(grants.rooms());
                Some(code)
            }
            "unpair" => {
                grants.unpair();
                None
            }
            "revoke" => {
                grants.revoke(v["id"].as_str().ok_or("INVALID_INPUT")?)?;
                None
            }
            "revokeAll" => {
                grants.revoke_all()?;
                None
            }
            "start" | "status" | "sleep" => None,
            _ => return Err("INVALID_INPUT"),
        };
        if code.is_none() {
            ep.update_rooms(&mut grants)?;
        }
        let mut out = grants.view();
        let url = format!("https://{}", ep.host);
        out["active"] = json!(true);
        out["sleepActive"] = json!(sleep);
        out["provider"] = json!(running.provider.name());
        out["installed"] = json!(true);
        out["url"] = json!(url);
        out["cloudflareHost"] = json!(saved.host);
        if running.fixed {
            out["customUrl"] = json!(url);
        }
        if let Some(code) = code {
            out["link"] = json!(format!("{url}/#{code}"));
            out["code"] = json!(code);
        }
        Ok(out)
    }
}

impl Running {
    fn start(
        app: Shared,
        tunnel: Tunnel,
        provider: Provider,
        permit: SemaphorePermit<'static>,
        access: Access,
        fixed: bool,
    ) -> Self {
        let Tunnel {
            listener,
            host,
            mut guard,
            lifetime,
        } = tunnel;
        let endpoint = Arc::new(Endpoint {
            app,
            host,
            grants: Mutex::new(access),
            closed: AtomicBool::new(false),
            sleep: Default::default(),
        });
        let ep = endpoint.clone();
        let (stop, mut rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            let mut clients = JoinSet::new();
            let mut expiry = tokio::time::interval(Duration::from_secs(1));
            expiry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let stream = tokio::select! {
                    biased;
                    _=&mut rx=>break,
                    _=async {
                        if let Some(child) = guard.as_mut() { let _ = child.leader().await; }
                        else { std::future::pending::<()>().await; }
                    }=>break,
                    _=expiry.tick()=>{
                        if let Ok(mut grants)=ep.grants.lock() {
                            let _=ep.update_rooms(&mut grants);
                        }
                        continue;
                    }
                    _=clients.join_next(),if !clients.is_empty()=>continue,
                    accepted=listener.accept()=>match accepted{Ok((stream,_))=>stream,Err(_)=>break}
                };
                if clients.len() >= 64 {
                    continue;
                }
                let ep = ep.clone();
                clients.spawn(async move {
                    let handler = service_fn(move |req| {
                        let ep = ep.clone();
                        async move { Ok::<_, Infallible>(ep.route(req).await) }
                    });
                    let _ = timeout(
                        Duration::from_secs(60),
                        http1::Builder::new()
                            .timer(TokioTimer::new())
                            .header_read_timeout(Duration::from_secs(5))
                            .serve_connection(TokioIo::new(stream), handler),
                    )
                    .await;
                });
            }
            clients.abort_all();
            if let Ok(mut grants) = ep.grants.lock() {
                ep.closed.store(true, Ordering::Release);
                let _ = ep.prevent_sleep(Some(false));
                *grants = Access::default();
                let _ = ep.update_rooms(&mut grants);
            }
            drop(lifetime);
            if let Some(mut child) = guard {
                let _ = child.stop().await;
            }
            drop(permit);
        });
        Self {
            provider,
            fixed,
            endpoint,
            stop,
            task,
        }
    }
    async fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

fn json_reply(status: u16, data: Value) -> Reply {
    reply(status, "application/json", data.to_string())
}
fn error(status: u16, code: &str) -> Reply {
    json_reply(status, json!({"error":code}))
}
fn valid_request<B>(req: &Request<B>, host: &str) -> bool {
    let h = req.headers();
    let document = req.method() == "GET"
        && matches!(req.uri().path(), "/" | "/pair")
        && h.get("sec-fetch-mode").is_some_and(|v| v == "navigate")
        && h.get("sec-fetch-dest").is_some_and(|v| v == "document");
    let query = req.uri().query();
    let legacy_pair = req.method() == "GET"
        && req.uri().path() == "/pair"
        && query
            .and_then(|q| q.strip_prefix("code="))
            .is_some_and(|code| code.len() == 12 && code.bytes().all(|b| b.is_ascii_hexdigit()));
    !req.uri().path().contains('%')
        && req.uri().authority().is_none()
        && (query.is_none() || legacy_pair || studio::routed(req))
        && h.get_all("host").iter().count() == 1
        && h.get("host").is_some_and(|v| v == host)
        && h.get_all("x-forwarded-host").iter().all(|v| v == host)
        && h.get_all("sec-fetch-site").iter().count() <= 1
        && h.get_all("origin").iter().count() <= 1
        && h.get_all("x-forwarded-proto").iter().count() == 1
        && h.get("x-forwarded-proto").is_some_and(|v| v == "https")
        && !h.contains_key("tailscale-funnel-request")
        && h.get_all("origin")
            .iter()
            .all(|v| v == format!("https://{host}").as_str())
        && h.get("sec-fetch-site")
            .is_none_or(|v| v == "same-origin" || v == "none" || document)
}

const COOKIE: &str = "__Host-quorum_device";
// Keep one HttpOnly secret per registration. A second code never replaces
// an existing room's grant. Older unqualified cookies still represent one
// registration only, and must pass exactly the same server-side checks.
fn browser_cookies<B>(req: &Request<B>) -> Option<Vec<(&str, &str)>> {
    let mut found = Vec::new();
    let mut names = std::collections::HashSet::new();
    for header in req.headers().get_all("cookie").iter() {
        for pair in header.to_str().ok()?.split(';') {
            let Some((name, token)) = pair.trim().split_once('=') else {
                continue;
            };
            let id = if name == COOKIE {
                ""
            } else if let Some(id) = name.strip_prefix(COOKIE).and_then(|s| s.strip_prefix('.')) {
                if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                id
            } else {
                continue;
            };
            if !names.insert(name) {
                return None;
            }
            if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
                found.push((id, token));
            }
        }
    }
    Some(found)
}
fn device_token<B>(req: &Request<B>) -> Option<(String, Option<String>)> {
    let headers = req.headers();
    if headers.get_all("x-quorum-auth").iter().count() != 1 {
        return None;
    }
    let auth = headers.get("x-quorum-auth")?.to_str().ok()?;
    if auth == "device" || auth.starts_with("device.") {
        let cookies = browser_cookies(req)?;
        let &(id, token) = if auth == "device" {
            if cookies.len() != 1 {
                return None;
            }
            cookies.first()?
        } else {
            let target = auth.strip_prefix("device.")?;
            cookies
                .iter()
                .find(|(id, _)| *id == target)
                .or_else(|| cookies.iter().find(|(id, _)| id.is_empty()))?
        };
        return Some((token.to_owned(), Some(id.to_owned())));
    }
    (auth.len() == 64 && auth.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| (auth.to_owned(), None))
}

fn with_cookie(mut response: Reply, id: &str, token: &str, age: u64) -> Reply {
    let name = if id.is_empty() {
        COOKIE.to_owned()
    } else {
        format!("{COOKIE}.{id}")
    };
    if let Ok(header) =
        format!("{name}={token}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={age}").parse()
    {
        response.headers_mut().insert("set-cookie", header);
    }
    response
}

async fn payload(req: Request<Incoming>) -> Option<Value> {
    if req.headers().get("content-type")? != "application/json" {
        return None;
    }
    let bytes = Limited::new(req.into_body(), 49152)
        .collect()
        .await
        .ok()?
        .to_bytes();
    serde_json::from_slice(&bytes).ok()
}

// Explicitly project fields. A local state snapshot can also contain project
// paths, account details, file history and metadata about other rooms.
fn visible_messages(list: &Value) -> Vec<Value> {
    list.as_array().into_iter().flatten().map(|m|{
        let attachments:Vec<_>=m["attachments"].as_array().into_iter().flatten().map(|a|json!({
            "id":a["id"].as_str(),"name":a["name"].as_str(),"mime":a["mime"].as_str(),"bytes":a["bytes"].as_u64()
        })).collect();
        json!({"author":m["author"].as_str(),"text":m["text"].as_str(),"at":m["at"].as_str(),"deviceName":m["deviceName"].as_str(),
            "attachments":attachments,"missing":m["missing"]==true})
    }).collect()
}
fn project(state: &Value, device: &Device) -> Option<Value> {
    let row = state["rooms"]
        .as_array()?
        .iter()
        .find(|r| r["id"] == device.room)?;
    let tasks:Vec<_>=row["tasks"].as_array().into_iter().flatten().map(|t|json!({
        "title":t["title"].as_str(),"agent":t["agent"].as_str(),"status":t["status"].as_str(),"messages":visible_messages(&t["messages"])
    })).collect();
    let available: Vec<_> = ["codex", "claude", "anti"]
        .into_iter()
        .filter(|provider| {
            device.ask
                && agent::program(provider)
                    .and_then(crate::tools::locate)
                    .is_ok()
        })
        .collect();
    Some(
        json!({"device":{"name":device.name,"id":device.id},"providers":available,"rooms":[{
        "id":device.room,"name":row["name"].as_str(),"messages":visible_messages(&row["messages"]),
        "tasks":tasks,"partial":row["partial"].as_str(),"run":{"status":row["run"]["status"].as_str()}
    }],"revision":state["revision"].as_u64(),"ask":device.ask}),
    )
}
fn allowed_media(state: &Value, requested: &str) -> bool {
    let room = &state["rooms"][0];
    std::iter::once(room)
        .chain(room["tasks"].as_array().into_iter().flatten())
        .any(|r| {
            r["messages"].as_array().into_iter().flatten().any(|m| {
                m["attachments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|a| a["id"] == requested)
            })
        })
}

impl Endpoint {
    // Only this tunnel owns this assertion. Closing the listener (including a
    // provider exit) drops the child even if no browser polls status again.
    fn prevent_sleep(&self, request: Option<bool>) -> Result<bool> {
        let mut child = self.sleep.lock().map_err(|_| "STATE")?;
        if request == Some(false)
            || child
                .as_mut()
                .is_some_and(|p| !matches!(p.try_wait(), Ok(None)))
        {
            *child = None;
        }
        if request == Some(true) && child.is_none() {
            #[cfg(not(target_os = "macos"))]
            return Err("REMOTE_SLEEP");
            #[cfg(target_os = "macos")]
            {
                use std::process::Stdio;
                *child = Some(
                    tokio::process::Command::new("/usr/bin/caffeinate")
                        .env_clear()
                        .arg("-i")
                        .arg("-w")
                        .arg(std::process::id().to_string())
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .kill_on_drop(true)
                        .spawn()
                        .map_err(|_| "REMOTE_SLEEP")?,
                );
            }
        }
        Ok(child.is_some())
    }
    fn update_rooms(&self, grants: &mut Access) -> Result<()> {
        self.app
            .lock()
            .map_err(|_| "STATE")?
            .set_shared(grants.rooms());
        Ok(())
    }
    fn device(&self, token: &str) -> Option<Device> {
        self.grants.lock().ok()?.authorize(token)
    }
    fn snapshot(&self, device: &Device) -> Option<Value> {
        project(&self.app.lock().ok()?.state(), device)
    }
    async fn route(self: &Arc<Self>, req: Request<Incoming>) -> Reply {
        if !valid_request(&req, &self.host) {
            return error(403, "AUTH");
        }
        if studio::routed(&req) {
            return studio::serve(self, req).await;
        }
        let path = req.uri().path().to_owned();
        let get = req.method() == "GET";
        let post = req.method() == "POST";
        if get {
            match path.as_str() {
                "/" | "/pair" => {
                    return reply(200, "text/html; charset=utf-8", include_str!("remote.html"));
                }
                "/api-client.js" => {
                    return reply(
                        200,
                        "text/javascript; charset=utf-8",
                        include_str!("remote/api-client.js"),
                    );
                }
                "/remote.js" => {
                    return reply(
                        200,
                        "text/javascript; charset=utf-8",
                        include_str!("remote.js"),
                    );
                }
                "/remote.css" => {
                    return reply(200, "text/css; charset=utf-8", include_str!("remote.css"));
                }
                _ => {}
            }
        }
        if post && path == "/api/pair" {
            let Some(data) = payload(req).await else {
                return error(400, "INVALID_INPUT");
            };
            let Ok(mut access) = self.grants.lock() else {
                return error(503, "STATE");
            };
            if self.closed.load(Ordering::Acquire) {
                return error(403, "AUTH");
            }
            let outcome = access.redeem(&data);
            if self.update_rooms(&mut access).is_err() {
                return error(503, "STATE");
            }
            return match outcome {
                Ok(v) if data["browser"] == true => with_cookie(
                    json_reply(200, json!({"ask":v["ask"],"id":v["id"]})),
                    v["id"].as_str().unwrap_or(""),
                    v["token"].as_str().unwrap_or(""),
                    access::MAX_AGE,
                ),
                Ok(v) => json_reply(200, v),
                Err("REMOTE_CONFIG") => error(503, "REMOTE_CONFIG"),
                Err("REMOTE_LIMIT") => error(409, "REMOTE_LIMIT"),
                Err("INVALID_INPUT") => error(400, "INVALID_INPUT"),
                Err(_) => error(403, "AUTH"),
            };
        }
        if get && path == "/api/sessions" {
            if req.headers().get_all("x-quorum-auth").iter().count() != 1
                || req
                    .headers()
                    .get("x-quorum-auth")
                    .is_none_or(|h| h != "device")
            {
                return error(403, "AUTH");
            }
            let Some(cookies) = browser_cookies(&req) else {
                return error(403, "AUTH");
            };
            let Ok(mut grants) = self.grants.lock() else {
                return error(503, "STATE");
            };
            let sessions = grants.sessions(&cookies);
            if sessions.is_empty() {
                return error(403, "AUTH");
            }
            let Ok(studio) = self.app.lock() else {
                return error(503, "STATE");
            };
            let state = studio.state();
            let rooms: Vec<_> = sessions
                .iter()
                .filter_map(|d| {
                    let room = state["rooms"]
                        .as_array()?
                        .iter()
                        .find(|r| r["id"] == d.room)?;
                    Some(
                        json!({"id":d.id,"roomId":d.room,"name":room["name"].as_str(),"ask":d.ask}),
                    )
                })
                .collect();
            return json_reply(
                200,
                json!({"sessions":rooms,"studioAvailable":studio::available()}),
            );
        }
        let Some((token, cookie)) = device_token(&req) else {
            return error(403, "AUTH");
        };
        let Some(device) = self.device(&token) else {
            return error(403, "AUTH");
        };
        if let Some(id) = cookie.as_deref() {
            if !id.is_empty() && id != device.id {
                return error(403, "AUTH");
            }
            let marker = req.headers()["x-quorum-auth"].to_str().unwrap_or_default();
            if !(marker == "device" && get && path == "/api/state")
                && marker != format!("device.{}", device.id)
            {
                return error(403, "AUTH");
            }
        }
        if post && path == "/api/studio/request" {
            if cookie.is_none() {
                return error(403, "AUTH");
            }
            return studio::request(self, req, &device, &token).await;
        }
        if get && path == "/api/remote/status" {
            return json_reply(
                200,
                json!({"enabled":true,"isRemoteClient":true,
                "device":{"name":device.name,"id":device.id,"ask":device.ask,"roomId":device.room}}),
            );
        }
        if get
            && (path == "/api/rooms"
                || path.strip_prefix("/api/rooms/") == Some(device.room.as_str()))
        {
            let Some(state) = self.snapshot(&device) else {
                return error(404, "ROOM_NOT_FOUND");
            };
            return json_reply(
                200,
                if path == "/api/rooms" {
                    state["rooms"].clone()
                } else {
                    state["rooms"][0].clone()
                },
            );
        }
        if post && path == "/api/logout" {
            let Ok(mut access) = self.grants.lock() else {
                return error(503, "STATE");
            };
            if access.logout(&token).is_err() {
                return error(503, "REMOTE_CONFIG");
            }
            if self.update_rooms(&mut access).is_err() {
                return error(503, "STATE");
            }
            let result = json_reply(200, json!({"ok":true}));
            return if let Some(id) = cookie.as_deref() {
                with_cookie(result, id, "", 0)
            } else {
                result
            };
        }
        if get && path == "/api/state" {
            let state_reply = |v: Value| {
                let result = json_reply(200, v);
                if let Some(id) = cookie.as_deref().filter(|_| device.renewed) {
                    with_cookie(result, id, &token, access::MAX_AGE)
                } else {
                    result
                }
            };
            if let Some(previous) = req
                .headers()
                .get("x-quorum-revision")
                .and_then(|h| h.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
            {
                let Ok(current) = self.app.lock().map(|s| s.revision()) else {
                    return error(503, "STATE");
                };
                if current["revision"] == previous {
                    return state_reply(current);
                }
            }
            return match self.snapshot(&device) {
                Some(state) => state_reply(state),
                None => error(404, "ROOM_NOT_FOUND"),
            };
        }
        if get {
            if let Some(id) = path.strip_prefix("/api/media/") {
                if !self
                    .snapshot(&device)
                    .is_some_and(|s| allowed_media(&s, id))
                {
                    return error(404, "MEDIA_ID");
                }
                let Ok(root) = self.app.lock().map(|s| s.media_root()) else {
                    return error(503, "STATE");
                };
                let id = id.to_owned();
                let result = tokio::task::spawn_blocking(move || media::read(&root, &id)).await;
                if self.device(&token).is_none() {
                    return error(403, "AUTH");
                }
                return match result {
                    Ok(Ok((kind, bytes))) => reply(200, kind, bytes),
                    _ => error(404, "MEDIA_ID"),
                };
            }
        }
        if post && path == "/api/message" {
            if !device.ask {
                return error(403, "READ_ONLY");
            }
            let Some(data) = payload(req).await else {
                return error(400, "INVALID_INPUT");
            };
            let Some(device) = self.device(&token) else {
                return error(403, "AUTH");
            };
            if data["roomId"] != device.room {
                return error(403, "ROOM_SCOPE");
            }
            let agent = data["agent"].as_str().unwrap_or("");
            let text = data["text"].as_str().unwrap_or("").trim();
            if data.as_object().is_none_or(|o| o.len() != 3)
                || agent::program(agent).is_err()
                || text.is_empty()
            {
                return error(400, "INVALID_INPUT");
            }
            if agent::program(agent)
                .and_then(crate::tools::locate)
                .is_err()
            {
                return error(400, "CLI_MISSING");
            }
            return match Studio::remote_message(&self.app, &device.room, agent, text, &device.name)
            {
                Ok(_) => json_reply(200, json!({"ok":true})),
                Err("BUSY") => error(409, "BUSY"),
                Err(code) => error(400, code),
            };
        }
        error(404, "UNKNOWN_ROUTE")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_private_https_and_same_origin() {
        let host = "mac.private.ts.net:8444";
        let base = || {
            Request::builder()
                .uri("/api/state")
                .header("Host", host)
                .header("X-Forwarded-Proto", "https")
        };
        let ok = |req: Request<()>| valid_request(&req, host);
        assert!(ok(base().body(()).unwrap()));
        assert!(ok(base()
            .header("Origin", format!("https://{host}"))
            .body(())
            .unwrap()));
        for (header, value) in [
            ("Origin", "null"),
            ("Origin", "https://attacker.invalid"),
            ("Sec-Fetch-Site", "cross-site"),
            ("Tailscale-Funnel-Request", "?1"),
            ("X-Forwarded-Proto", "http"),
            ("Host", "attacker.invalid"),
            ("X-Forwarded-Host", "attacker.invalid"),
        ] {
            assert!(!ok(base().header(header, value).body(()).unwrap()));
        }
        assert!(!ok(base().uri("/api/state?token=code").body(()).unwrap()));
        assert!(!ok(Request::builder()
            .header("Host", host)
            .body(())
            .unwrap()));
    }

    #[test]
    fn allow_only_visible_media_and_chat_from_one_room() {
        let mut access = Access::default();
        let code = access.issue("expected", false).unwrap();
        let token = access.redeem(&json!({"name":"test","code":code})).unwrap();
        let device = access.authorize(token["token"].as_str().unwrap()).unwrap();
        let raw = json!({"project":"private","rooms":[
            {"name":"private","id":"hidden","messages":[{"attachments":[{"id":"unrelated"}]}]},
            {"name":"shared","id":"expected","messages":[{"text":"announcement","mail":{"id":"private"},"deviceName":"Phone",
            "attachments":[{"id":"visible","path":"private"}]}],
            "tasks":[{"title":"ticket","messages":[{"attachments":[{"id":"task-file"}]}]}],
            "run":{"status":"running","profile":"private","checkOutput":"private","error":"private",
            "steps":[{"agent":"codex","title":"private","later":"private"}],"later":{"steps":["private"]}},
            "checkpoints":["private"],"partial":"typing"}
        ],"revision":1});
        let snapshot = project(&raw, &device).unwrap();
        assert!(!snapshot.to_string().contains("private"));
        assert_eq!(snapshot["rooms"][0]["messages"][0]["deviceName"], "Phone");
        assert_eq!(snapshot["rooms"][0]["run"], json!({"status":"running"}));
        assert_eq!(snapshot["revision"], 1);
        assert_eq!(snapshot["ask"], false);
        assert!(allowed_media(&snapshot, "visible"));
        assert!(allowed_media(&snapshot, "task-file"));
        assert!(!allowed_media(&snapshot, "unrelated"));
    }
}
