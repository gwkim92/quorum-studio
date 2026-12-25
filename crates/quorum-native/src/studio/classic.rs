//! Original Studio HTTP contracts over native, project-scoped stores. Only
//! installed, locally authenticated clients can reach this module.
pub(crate) mod accounts;
pub(crate) mod devtools;
pub(crate) mod events;
pub(crate) mod integrations;
pub(crate) mod media;
pub(crate) mod preflight;
pub(crate) mod projects;
pub(crate) mod recovery;
pub(crate) mod rooms;
pub(crate) mod silence;
mod storage;
pub(crate) mod workflow;

use crate::{
    Result,
    accounts::Accounts,
    errors,
    projects::{Project, Projects},
    refusal,
    web::{Reply, reply},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) struct Call<'a> {
    pub owner: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub room: &'a str,
    pub action: &'a str,
    pub range: &'a str,
    pub body: &'a Value,
    pub projects: &'a Projects,
    pub entry: &'a Project,
    pub accounts: &'a Accounts,
    pub root: &'a Path,
}

// A protected folder may wait indefinitely for a macOS access dialog.
// Keep optional filesystem reads off the HTTP runtime. No
// project mutex, write or external process may be captured by these jobs.
// Detached bounded readers also cannot block runtime shutdown on that dialog.
pub(crate) async fn project_read<T: Send + 'static>(
    read: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    static PERMITS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    read_with_capacity(&PERMITS, read).await
}

async fn read_with_capacity<T: Send + 'static>(
    permits: &'static tokio::sync::Semaphore,
    read: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    // A burst of verification stamps can fill every reader slot. Queue
    // within the same deadline, without starting extra threads or extending
    // the timeout for an inaccessible project.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    let permit = tokio::time::timeout_at(deadline, permits.acquire())
        .await
        .map_err(|_| "PROJECT_ACCESS")?
        .map_err(|_| "STATE")?;
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("quorum-project-read".into())
        .spawn(move || {
            let _permit = permit;
            let _ = send.send(read());
        })
        .map_err(|_| "PROJECT_ACCESS")?;
    tokio::time::timeout_at(deadline, receive)
        .await
        .map_err(|_| "PROJECT_ACCESS")?
        .map_err(|_| "STATE")?
}

fn decode(text: &str) -> String {
    super::decode_id(&text.replace('+', " ")).unwrap_or_default()
}
pub(crate) fn param(query: &str, key: &str) -> String {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find_map(|(k, v)| (decode(k) == key).then(|| decode(v)))
        .unwrap_or_default()
}
impl Call<'_> {
    fn param(&self, name: &str) -> String {
        param(self.query, name)
    }
}
pub(crate) fn downloadable(path: &str, query: &str) -> bool {
    if path.starts_with("/api/captures/") {
        return true;
    }
    if path == "/api/storage/export" || path.starts_with("/api/storage/backups/") {
        return true;
    }
    path.strip_prefix("/api/rooms/")
        .and_then(|s| s.split_once('/'))
        .is_some_and(|(_, action)| {
            (action == "mail" && query.split('&').any(|v| v.starts_with("preview=")))
                || action == "events"
                || ["attachments/", "mail/", "captures/", "images/", "videos/"]
                    .iter()
                    .any(|p| action.starts_with(p))
        })
}

pub(crate) fn fail(code: &str) -> Reply {
    refuse(code, Vec::new())
}

fn refuse(code: &str, details: refusal::Details) -> Reply {
    let mut body = json!({"error":refusal::sentence(errors::text(code), &details),"code":code});
    for (key, value) in details {
        if key != refusal::EXPLANATION {
            body[key] = value;
        }
    }
    reply(errors::status(code), "application/json", body.to_string())
}

async fn dispatch(c: &Call<'_>) -> Result<Value> {
    if !c.room.is_empty() && c.action == "preflight" {
        return preflight::route(c).await;
    }
    if let Some(response) = accounts::route(c).await {
        return response;
    }
    if let Some(response) = projects::route(c).await {
        return response;
    }
    if let Some(response) = integrations::route(c).await {
        return response;
    }
    if let Some(response) = devtools::route(c).await {
        return response;
    }
    if let Some(response) = media::route(c).await {
        return response;
    }
    if let Some(response) = workflow::route(c).await {
        return response;
    }
    if let Some(response) = rooms::route(c).await {
        return response;
    }
    if let Some(response) = storage::route(c).await {
        return response;
    }
    Err("UNKNOWN_ROUTE")
}

pub(crate) struct Request<'a> {
    pub last_event_id: Option<u64>,
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub range: &'a str,
    pub body: &'a Value,
    pub projects: &'a Arc<Projects>,
    pub accounts: &'a Accounts,
    pub host: &'a crate::installed::Host,
    pub pass: &'a str,
    pub active_device: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub key: &'a str,
    pub version: &'a str,
}
fn room_response(c: &Call<'_>) -> Reply {
    // Serialize immutable messages outside the studio lock.
    let frame = c
        .entry
        .app
        .lock()
        .map_err(|_| "STATE")
        .and_then(|mut s| rooms::Frame::read(&mut s, c.room));
    match frame.and_then(|f| f.encode()) {
        Ok(snapshot) => reply(200, "application/json", snapshot.flatten()),
        Err(e) => fail(e),
    }
}

impl Request<'_> {
    fn resolve(&self, id: &str, root: &Path) -> Result<Arc<Project>> {
        if !id.is_empty() {
            let mut found = None;
            for p in self.projects.entries()? {
                let matches = p.app.lock().map_err(|_| "STATE")?.data["rooms"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|v| v["id"] == id));
                if matches {
                    if found.is_some() {
                        return Err("AMBIGUOUS_ROOM");
                    }
                    found = Some(p);
                }
            }
            return found.ok_or("ROOM_NOT_FOUND");
        }
        if self.method == "POST" && self.path == "/api/rooms" {
            let ws = self.body["workspace"].as_str().unwrap_or("").trim();
            let target = if ws.is_empty() {
                root.parent().ok_or("PROJECT_MISSING")?.join("general")
            } else if let Some(s) = ws.strip_prefix("~/") {
                PathBuf::from(std::env::var_os("HOME").ok_or("PROJECT_MISSING")?).join(s)
            } else {
                PathBuf::from(ws)
            };
            if !target.is_absolute() {
                return Err("PROJECT_MISSING");
            }
            for p in self.projects.entries()? {
                if p.app.lock().map_err(|_| "STATE")?.project() == target {
                    return Ok(p);
                }
            }
            return Err(self.projects.absence(&target));
        }
        self.projects.resolve(None)
    }

    pub async fn serve(self) -> Reply {
        let Some(root) = self.host.browsers.parent() else {
            return fail("HOST_DIR");
        };
        if !matches!(self.method, "GET" | "POST") {
            return fail("METHOD");
        }
        if let Some(result) =
            crate::projects::route(self.projects, root, self.method, self.path, self.body).await
        {
            return match result {
                Ok(v) => reply(200, "application/json", v.to_string()),
                Err("CANCELLED") => reply(200, "application/json", r#"{"cancelled":true}"#),
                Err(code) => fail(code),
            };
        }
        let (id, action) = self
            .path
            .strip_prefix("/api/rooms/")
            .map(|s| s.split_once('/').unwrap_or((s, "")))
            .unwrap_or(("", ""));
        let Ok(room) = super::decode_id(id) else {
            return fail("INVALID_INPUT");
        };
        if room.contains(['/', '\0']) || (room.is_empty() && self.path.starts_with("/api/rooms/")) {
            return fail("ROOM_NOT_FOUND");
        }
        let entry = match refusal::scope(async { self.resolve(&room, root) }).await {
            Ok(p) => p,
            Err((code, details)) => return refuse(code, details),
        };
        let c = Call {
            method: self.method,
            path: self.path,
            owner: self.pass.split('.').nth(1).unwrap_or(""),
            query: self.query,
            range: self.range,
            body: self.body,
            projects: self.projects,
            entry: &entry,
            accounts: self.accounts,
            root,
            room: &room,
            action,
        };
        match (self.method, room.is_empty(), action) {
            ("GET", false, "" | "config" | "settings") => return room_response(&c),
            ("GET", false, "events") => return events::open(&self, entry, room),
            ("GET", _, _) => {
                if let Some(res) = media::binary(&c).await {
                    return res;
                }
                if let Some(res) = storage::download(&c) {
                    return res;
                }
            }
            _ => {}
        }
        // This future is large, and every caller around it would hold a copy.
        match refusal::scope(Box::pin(dispatch(&c))).await {
            Ok(value) => {
                let status = match (c.method, c.path, c.action) {
                    (
                        "POST",
                        "/api/accounts/codex/profiles"
                        | "/api/accounts/claude/profiles"
                        | "/api/rooms"
                        | "/api/projects/followup-schedule"
                        | "/api/remote/pair-code"
                        | "/api/projects/transfer-plan",
                        _,
                    )
                    | ("POST", _, "attachments" | "automations") => 201,
                    ("POST", "/api/projects/resume" | "/api/mcp/blender/preview", _) => 202,
                    (
                        "POST",
                        _,
                        "messages" | "message" | "approve-plan" | "retry-task" | "retry-message"
                        | "run-action" | "steer" | "continue",
                    ) => 202,
                    _ => 200,
                };
                reply(status, "application/json", value.to_string())
            }
            Err((code, details)) => refuse(code, details),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn busy_project_readers_wait_for_capacity_instead_of_reporting_access_denied() {
        static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let busy = ONE.acquire().await.unwrap();
        let waiting = read_with_capacity(&ONE, || Ok(42));
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            result = &mut waiting => panic!("failed before capacity was released: {result:?}"),
            () = tokio::task::yield_now() => {}
        }
        drop(busy);
        assert_eq!(waiting.await, Ok(42));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn blocked_project_lookup_cannot_stall_an_unrelated_request() {
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, permission) = std::sync::mpsc::channel();
        let pending = tokio::spawn(project_read(move || {
            let _ = entered.send(());
            permission
                .recv_timeout(std::time::Duration::from_secs(2))
                .map_err(|_| "STALL")
        }));
        started.await.unwrap();
        let other = project_read(|| Ok(42)).await;
        assert_eq!(other, Ok(42));
        release.send(()).unwrap();
        assert_eq!(pending.await.unwrap(), Ok(()));
    }
}
