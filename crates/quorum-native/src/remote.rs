//! Dedicated, paired device endpoint. This listener never has the local admin
//! key and does not proxy any local routes, even after successful pairing.
mod access;
mod serve;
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
use serve::{Provider, Tunnel};
use std::{
    convert::Infallible,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex as AsyncMutex, Semaphore, SemaphorePermit, oneshot, watch},
    task::{JoinHandle, JoinSet},
    time::timeout,
};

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
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

struct Endpoint {
    app: Shared,
    host: String,
    grants: Mutex<Access>,
    closed: AtomicBool,
}

impl Remote {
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
        match action {
            "start" if v["confirmed"] != true => return Err("INVALID_INPUT"),
            "start" => {
                let provider = Provider::requested(&v)?;
                if session.is_some() {
                    return Err("REMOTE_BUSY");
                }
                let permit = TUNNEL.try_acquire().map_err(|_| "REMOTE_BUSY")?;
                let mut shutdown = self.closing.subscribe();
                let tunnel = tokio::select! {
                    biased;
                    _=shutdown.wait_for(|s|*s)=>return Err("REMOTE_INACTIVE"),
                    result=Tunnel::start(provider)=>result?,
                };
                *session = Some(Running::start(app.clone(), tunnel, provider, permit));
            }
            "stop" => {
                if let Some(running) = session.take() {
                    running.stop().await
                }
            }
            _ => {}
        }
        let Some(running) = session.as_ref() else {
            if !matches!(action, "stop" | "status") {
                return Err("REMOTE_INACTIVE");
            }
            let providers = Provider::installed();
            return Ok(json!({
                "installed":providers["tailscale"],"providers":providers,
                "active":false,"otherActive":TUNNEL.available_permits()==0,
                "url":null,"devices":[],"pairId":null,"pairExpiresIn":0
            }));
        };
        let ep = &running.endpoint;
        let mut grants = ep.grants.lock().map_err(|_| "STATE")?;
        if ep.closed.load(Ordering::Acquire) {
            return Err("REMOTE_INACTIVE");
        }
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
                let code = grants.issue(room, v["ask"] == true)?;
                studio.set_shared(grants.rooms());
                Some(code)
            }
            "unpair" => {
                grants.unpair();
                None
            }
            "revoke" => {
                grants.revoke(v["id"].as_str().ok_or("INVALID_INPUT")?);
                None
            }
            "start" | "status" => None,
            _ => return Err("INVALID_INPUT"),
        };
        if code.is_none() {
            ep.update_rooms(&mut grants)?;
        }
        let mut out = grants.view();
        let url = format!("https://{}", ep.host);
        out["active"] = json!(true);
        out["provider"] = json!(running.provider.name());
        out["installed"] = json!(true);
        out["url"] = json!(url);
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
            grants: Default::default(),
            closed: AtomicBool::new(false),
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
                    _=guard.leader()=>break,
                    _=expiry.tick()=>{
                        if let Ok(mut grants)=ep.grants.lock() {
                            let _=ep.update_rooms(&mut grants);
                        }
                        continue;
                    }
                    _=clients.join_next(),if !clients.is_empty()=>continue,
                    accepted=listener.accept()=>match accepted{Ok((stream,_))=>stream,Err(_)=>break}
                };
                if clients.len() >= 10 {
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
                *grants = Access::default();
                let _ = ep.update_rooms(&mut grants);
            }
            drop(lifetime);
            let _ = guard.stop().await;
            drop(permit);
        });
        Self {
            provider,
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
    !req.uri().path().contains('%')
        && req.uri().authority().is_none()
        && req.uri().query().is_none()
        && h.get_all("host").iter().count() == 1
        && h.get("host").is_some_and(|v| v == host)
        && h.get_all("x-forwarded-proto").iter().count() == 1
        && h.get("x-forwarded-proto").is_some_and(|v| v == "https")
        && !h.contains_key("tailscale-funnel-request")
        && h.get_all("origin")
            .iter()
            .all(|v| v == format!("https://{host}").as_str())
        && h.get("sec-fetch-site").is_none_or(|v| {
            v == "same-origin" || v == "none" || (req.method() == "GET" && req.uri().path() == "/")
        })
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
    Some(json!({"providers":available,"rooms":[{
        "id":device.room,"name":row["name"].as_str(),"messages":visible_messages(&row["messages"]),
        "tasks":tasks,"partial":row["partial"].as_str(),"run":{"status":row["run"]["status"].as_str()}
    }],"revision":state["revision"].as_u64(),"ask":device.ask}))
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
    async fn route(&self, req: Request<Incoming>) -> Reply {
        if !valid_request(&req, &self.host) {
            return error(403, "AUTH");
        }
        let path = req.uri().path().to_owned();
        let get = req.method() == "GET";
        let post = req.method() == "POST";
        if get {
            match path.as_str() {
                "/" => return reply(200, "text/html; charset=utf-8", include_str!("remote.html")),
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
            let outcome = access.redeem(&data);
            if self.update_rooms(&mut access).is_err() {
                return error(503, "STATE");
            }
            return match outcome {
                Ok(v) => json_reply(200, v),
                Err("INVALID_INPUT") => error(400, "INVALID_INPUT"),
                Err(_) => error(403, "AUTH"),
            };
        }
        let Some(token) = req
            .headers()
            .get("x-quorum-auth")
            .and_then(|h| h.to_str().ok())
            .filter(|s| s.len() == 64)
            .map(str::to_owned)
        else {
            return error(403, "AUTH");
        };
        let Some(device) = self.device(&token) else {
            return error(403, "AUTH");
        };
        if post && path == "/api/logout" {
            let Ok(mut access) = self.grants.lock() else {
                return error(503, "STATE");
            };
            access.logout(&token);
            if self.update_rooms(&mut access).is_err() {
                return error(503, "STATE");
            }
            return json_reply(200, json!({"ok":true}));
        }
        if get && path == "/api/state" {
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
                    return json_reply(200, current);
                }
            }
            return match self.snapshot(&device) {
                Some(state) => json_reply(200, state),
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
            "run":{"status":"running","profile":"private"},"checkpoints":["private"],"partial":"typing"}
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
