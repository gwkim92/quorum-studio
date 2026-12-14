use super::*;
use crate::projects::{Project, Projects, folder_key};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::{Mutex as AsyncMutex, watch};

// One installed host per process. A weak reference prevents the supervisor
// from keeping a closed host alive. A stop wakes even an in-flight retry.
static SUPERVISOR: OnceLock<Supervisor> = OnceLock::new();
const APPROVAL: &str = "remote-restore.json";

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Grant {
    version: u8,
    host: String,
    project: String,
    provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_url: Option<String>,
    public_confirmed: bool,
    restore_confirmed: bool,
}

impl Grant {
    fn read(root: &Path) -> Option<Self> {
        let file = root.join(APPROVAL);
        let dir = root.symlink_metadata().ok()?;
        let meta = file.symlink_metadata().ok()?;
        if !dir.is_dir()
            || dir.mode() & 0o022 != 0
            || !meta.is_file()
            || meta.uid() != dir.uid()
            || meta.nlink() != 1
            || meta.mode() & 0o777 != 0o600
        {
            return None;
        }
        let grant: Self =
            serde_json::from_str(&quorum_files::read_bounded(&file, 1024).ok()?).ok()?;
        (grant.version == 1
            && grant.host == folder_key(root)
            && grant.restore_confirmed
            && grant.project.len() == 64
            && grant.project.bytes().all(|b| b.is_ascii_hexdigit())
            && matches!(
                grant.provider.as_str(),
                "tailscale" | "cloudflared" | "ngrok" | "custom"
            )
            && (grant.provider != "custom" || grant.custom_url.is_some())
            && grant.custom_url.as_ref().is_none_or(|url| {
                grant.provider != "tailscale" && crate::remote::valid_origin(url)
            })
            && grant.public_confirmed == (grant.provider != "tailscale"))
            .then_some(grant)
    }

    fn start(&self) -> Value {
        let mut op = json!({"action":"start","confirmed":true,"provider":self.provider,
            "publicConfirmed":self.public_confirmed});
        if let Some(url) = &self.custom_url {
            op["customUrl"] = json!(url);
        }
        op
    }
}

struct Supervisor {
    root: PathBuf,
    projects: Weak<Projects>,
    grant: watch::Sender<Option<Grant>>,
    gate: AsyncMutex<()>,
}

fn supervisor(projects: &Projects) -> Option<&'static Supervisor> {
    SUPERVISOR
        .get()
        .filter(|s| std::ptr::eq(s.projects.as_ptr(), projects))
}

pub(crate) fn restore_sharing(projects: Arc<Projects>, root: PathBuf) {
    let grant = Grant::read(&root).filter(|g| projects.resolve(Some(&g.project)).is_ok());
    let (tx, mut rx) = watch::channel(grant);
    if SUPERVISOR
        .set(Supervisor {
            root,
            projects: Arc::downgrade(&projects),
            grant: tx,
            gate: Default::default(),
        })
        .is_err()
    {
        return;
    }
    let Some(host) = supervisor(&projects) else {
        return;
    };
    tokio::spawn(async move {
        let mut startup = true;
        let mut delay = 0;
        loop {
            let current = rx.borrow_and_update().clone();
            if let Some(grant) = current.filter(|g| startup || g.provider == "cloudflared") {
                let attempt = async {
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    let _gate = host.gate.lock().await;
                    if Grant::read(&host.root).as_ref() != Some(&grant) {
                        return None;
                    }
                    let entry = host
                        .projects
                        .upgrade()?
                        .resolve(Some(&grant.project))
                        .ok()?;
                    if entry.remote.active().unwrap_or(true) {
                        return Some(true);
                    }
                    Some(
                        entry
                            .remote
                            .request(&entry.app, grant.start())
                            .await
                            .is_ok(),
                    )
                };
                tokio::select! {
                    biased;
                    _ = rx.changed() => {},
                    result = attempt => {
                        match result {
                            None => { host.grant.send_replace(None); },
                            Some(true) => { startup = false; delay = 15; },
                            Some(false) => { delay = (delay * 2).clamp(15, 300); },
                        }
                        continue;
                    }
                }
            } else if rx.changed().await.is_err() {
                break;
            }
            startup = false;
            delay = 15;
        }
    });
}

impl Supervisor {
    async fn stop(&self, projects: &Projects, entry: Option<&Project>) -> Result<Value> {
        self.grant.send_replace(None);
        let _gate = self.gate.lock().await;
        self.grant.send_replace(None);
        let file = self.root.join(APPROVAL);
        let cleared = match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("CONFIG"),
        };
        let active;
        let entry = match entry {
            Some(entry) => entry,
            None => {
                active = active_owner(projects)?;
                &active
            }
        };
        let stopped = entry
            .remote
            .request(&entry.app, json!({"action":"stop"}))
            .await;
        cleared?;
        stopped
    }
}

pub(crate) async fn remote_request(
    projects: &Projects,
    entry: &Project,
    v: Value,
) -> Result<Value> {
    if let Some(host) = supervisor(projects) {
        let grant = host.grant.borrow().clone();
        if v["action"] == "stop" {
            if let Some(grant) = grant {
                let selected = projects.resolve(Some(&grant.project))?;
                if !std::ptr::eq(selected.as_ref(), entry) {
                    return Err("WRONG_PROJECT");
                }
            }
            return host.stop(projects, Some(entry)).await;
        }
        if v["action"] == "start" && grant.is_some() {
            return Err("REMOTE_BUSY");
        }
    }
    if v["action"] == "pair" {
        return issue(projects, entry, v).await;
    }
    entry.remote.request(&entry.app, v).await
}

// Only one project can have a live listener. Devices registered to any
// other project can only disappear while this invitation is outstanding.
async fn issue(projects: &Projects, entry: &Project, mut op: Value) -> Result<Value> {
    let mut count = 0;
    for other in projects.entries()? {
        if !std::ptr::eq(entry, other.as_ref()) {
            let status = other
                .remote
                .request(&other.app, json!({"action":"status"}))
                .await?;
            count += status["devices"].as_array().ok_or("STATE")?.len();
        }
    }
    op["otherDevices"] = json!(count);
    entry.remote.request(&entry.app, op).await
}

fn active_owner(projects: &Projects) -> Result<Arc<Project>> {
    for entry in projects.entries()? {
        if entry.remote.active()? {
            return Ok(entry);
        }
    }
    projects.resolve(None)
}

fn expires(seconds: &Value) -> Result<String> {
    let seconds = seconds
        .as_u64()
        .filter(|s| *s <= 180 * 86400)
        .ok_or("STATE")?;
    (OffsetDateTime::now_utc() + time::Duration::seconds(seconds as i64))
        .format(&Rfc3339)
        .map_err(|_| "TIME")
}

fn operation(path: &str, body: &Value) -> Result<Value> {
    Ok(match path {
        "/api/remote/enable" => {
            if body["confirmed"] != true {
                return Err("REMOTE_CONFIRM");
            }
            if body["autoRestore"] == true && body["restoreConfirmed"] != true {
                return Err("REMOTE_CONFIRM");
            }
            let provider = body["provider"].as_str().ok_or("INVALID_INPUT")?;
            if !matches!(provider, "tailscale" | "cloudflared" | "ngrok" | "custom") {
                return Err("REMOTE_UNSUPPORTED");
            }
            if provider != "tailscale" && body["publicConfirmed"] != true {
                return Err("REMOTE_PUBLIC_CONFIRM");
            }
            let mut op = json!({"action":"start","provider":provider,"confirmed":true,"publicConfirmed":body["publicConfirmed"]==true});
            if provider == "cloudflared" && body["installCloudflared"] == true {
                op["installCloudflared"] = json!(true);
            }
            for name in ["customUrl", "tunnelToken", "clearTunnelToken"] {
                if let Some(value) = body.get(name) {
                    op[name] = value.clone();
                }
            }
            op
        }
        "/api/remote/clear-token" if body["confirmed"] == true => json!({"action":"clearToken"}),
        "/api/remote/codes/revoke" if body["confirmed"] == true => json!({"action":"unpair"}),
        "/api/remote/disable" => json!({"action":"stop"}),
        "/api/remote/sleep" => {
            json!({"action":"sleep","preventSleep":body["preventSleep"].as_bool().ok_or("INVALID_INPUT")?})
        }
        "/api/remote/pair-code" => {
            let id = body["roomId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("ROOM_SCOPE")?;
            if body["confirmed"] != true {
                return Err("REMOTE_CONFIRM");
            }
            let mut op = json!({"action":"pair","roomId":id,"ask":body["ask"]==true});
            if let Some(label) = body["label"].as_str() {
                op["label"] = json!(label);
            }
            op
        }
        "/api/remote/devices/revoke" if body["all"] == true => json!({"action":"revokeAll"}),
        "/api/remote/devices/revoke" => {
            let id = body["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("INVALID_INPUT")?;
            json!({"action":"revoke","id":id})
        }
        _ => return Err("UNKNOWN_ROUTE"),
    })
}

fn status(raw: &Value) -> Result<Value> {
    let enabled = raw["active"] == true;
    let mut providers = json!({});
    for name in ["tailscale", "cloudflared", "ngrok", "custom"] {
        let running = enabled && raw["provider"] == name;
        providers[name] =
            json!({"installed": running || raw["providers"][name]==true,"running":running});
    }
    let mut devices = raw["devices"].clone();
    for device in devices.as_array_mut().ok_or("STATE")? {
        device["expiresAt"] = json!(expires(&device["expiresIn"])?);
    }
    let cf_url = raw["cloudflareHost"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| format!("https://{s}"));
    Ok(json!({
        "appVersion":concat!("quorum-native-",env!("CARGO_PKG_VERSION")),
        "isRemoteClient":false,"enabled":enabled,"otherActive":raw["otherActive"]==true,
        "publicUrl":raw["url"],"provider":raw["provider"].as_str().unwrap_or("tailscale"),
        "providers":providers,"devices":devices,"sleepActive":raw["sleepActive"]==true,
        "preventSleep":raw["sleepActive"]==true,"sleepSupported":cfg!(target_os="macos"),
        "pairId":raw["pairId"],"pending":raw["pending"],"customUrl":raw["customUrl"],
        "hasCloudflaredToken":cf_url.is_some(),"cloudflareUrl":cf_url
    }))
}

// One live tunnel is allowed across the host. Address it directly for status
// and teardown. For new grants resolve the explicit room in exactly one store.
fn owner(c: &Call<'_>) -> Result<Arc<Project>> {
    if matches!(c.path, "/api/remote/enable" | "/api/remote/pair-code") {
        return room_owner(
            c,
            c.body["roomId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("ROOM_SCOPE")?,
        );
    }
    let active = active_owner(c.projects)?;
    if !active.remote.active()? {
        let room = crate::studio::classic::param(c.query, "roomId");
        if !room.is_empty() {
            return room_owner(c, &room);
        }
        if c.path == "/api/remote/disable" {
            if let Some(room) = c.body["roomId"].as_str() {
                return room_owner(c, room).or(Ok(active));
            }
        }
        if c.path == "/api/remote/clear-token" {
            return room_owner(c, c.body["roomId"].as_str().ok_or("ROOM_SCOPE")?);
        }
    }
    Ok(active)
}

// A disabled tunnel has no active owner. Keep the registered device list
// manageable across all installed project stores, including while offline.
async fn with_devices(
    c: &Call<'_>,
    owner: &Project,
    mut raw: Value,
    revoke: Option<&Value>,
) -> Result<Value> {
    let mut devices = Vec::new();
    for project in c.projects.entries()? {
        let other;
        let view = if std::ptr::eq(owner, project.as_ref()) {
            &raw
        } else {
            let op = revoke
                .cloned()
                .unwrap_or_else(|| json!({"action":"status"}));
            other = project.remote.request(&project.app, op).await?;
            &other
        };
        let app = project.app.lock().map_err(|_| "STATE")?;
        for d in view["devices"].as_array().into_iter().flatten() {
            let mut device = d.clone();
            device["roomName"] = app.data["rooms"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["id"] == d["roomId"])
                .map(|r| r["name"].clone())
                .unwrap_or(Value::Null);
            devices.push(device);
        }
    }
    raw["devices"] = json!(devices);
    status(&raw)
}

pub(super) async fn request(c: &Call<'_>) -> Result<Value> {
    let op = match (c.method, c.path) {
        ("GET", "/api/remote/status") => json!({"action":"status"}),
        ("POST", path) => operation(path, c.body)?,
        // Pairing is redeemed on the separate listener. The local browser
        // renders the QR itself to avoid leaking the invitation to URL logs.
        _ => return Err("UNKNOWN_ROUTE"),
    };
    let host = supervisor(c.projects).filter(|s| s.root == c.root);
    if let Some(host) = host {
        if c.path == "/api/remote/disable" {
            let stopped = host.stop(c.projects, None).await?;
            let selected = owner(c)?;
            let raw = selected
                .remote
                .request(&selected.app, json!({"action":"status"}))
                .await
                .unwrap_or(stopped);
            return with_devices(c, &selected, raw, None).await;
        }
        if c.path == "/api/remote/status" && host.gate.try_lock().is_err() {
            if let Some(grant) = host.grant.borrow().as_ref() {
                return Ok(
                    json!({"enabled":false,"autoRestore":true,"provider":grant.provider,
                    "devices":[],"providers":{},"isRemoteClient":false}),
                );
            }
        }
    }
    let entry = owner(c)?;
    let revoke = (c.path == "/api/remote/devices/revoke").then(|| op.clone());
    if c.path == "/api/remote/clear-token" && host.is_some_and(|s| s.grant.borrow().is_some()) {
        return Err("REMOTE_BUSY");
    }
    let raw = if c.path == "/api/remote/enable" {
        let host = host.ok_or("REMOTE_UNSUPPORTED")?;
        let _gate = host.gate.try_lock().map_err(|_| "REMOTE_BUSY")?;
        if host.grant.borrow().is_some() {
            return Err("REMOTE_BUSY");
        }
        let mut cancel = host.grant.subscribe();
        let raw = tokio::select! {
            biased;
            _ = cancel.changed() => return Err("REMOTE_INACTIVE"),
            result = entry.remote.request(&entry.app, op) => result?,
        };
        if c.body["autoRestore"] == true {
            let grant = Grant {
                version: 1,
                host: folder_key(&host.root),
                project: folder_key(&entry.app.lock().map_err(|_| "STATE")?.project()),
                provider: raw["provider"].as_str().ok_or("STATE")?.into(),
                custom_url: raw["customUrl"].as_str().map(str::to_owned),
                public_confirmed: raw["provider"] != "tailscale",
                restore_confirmed: true,
            };
            if quorum_files::write(&host.root.join(APPROVAL), &json!(grant).to_string()).is_err()
                || Grant::read(&host.root).as_ref() != Some(&grant)
            {
                let _ = entry
                    .remote
                    .request(&entry.app, json!({"action":"stop"}))
                    .await;
                return Err("CONFIG");
            }
            host.grant.send_replace(Some(grant));
        }
        raw
    } else if c.path == "/api/remote/pair-code" {
        issue(c.projects, &entry, op).await?
    } else {
        entry.remote.request(&entry.app, op).await?
    };
    if c.path == "/api/remote/pair-code" {
        return Ok(
            json!({"code":raw["code"],"pairId":raw["pairId"],"pairUrl":raw["link"],
            "pending":raw["pending"],"expiresAt":expires(&raw["pairExpiresIn"])?}),
        );
    }
    let mut out = with_devices(c, &entry, raw, revoke.as_ref()).await?;
    if c.path == "/api/remote/enable" && c.body["preventSleep"] == true {
        match entry
            .remote
            .request(&entry.app, json!({"action":"sleep","preventSleep":true}))
            .await
        {
            Ok(s) => {
                out["sleepActive"] = s["sleepActive"].clone();
                out["preventSleep"] = s["sleepActive"].clone();
            }
            Err(_) => out["sleepError"] = json!(true),
        }
    }
    if let Some(grant) = host.and_then(|s| s.grant.borrow().clone()) {
        out["autoRestore"] = json!(true);
        if out["enabled"] != true {
            out["provider"] = json!(grant.provider);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_public_grants_and_scoped_invites() {
        let enable = "/api/remote/enable";
        let pair = "/api/remote/pair-code";
        assert_eq!(
            operation(enable, &json!({"provider":"tailscale"})),
            Err("REMOTE_CONFIRM")
        );
        assert_eq!(
            operation(
                enable,
                &json!({"confirmed":true,"provider":"tailscale","autoRestore":true})
            ),
            Err("REMOTE_CONFIRM")
        );
        let mut v = json!({"confirmed":true,"provider":"ngrok"});
        assert_eq!(operation(enable, &v), Err("REMOTE_PUBLIC_CONFIRM"));
        v["publicConfirmed"] = json!(true);
        assert_eq!(operation(enable, &v).unwrap()["action"], "start");
        v["customUrl"] = json!("https://example.org");
        assert_eq!(
            operation(enable, &v).unwrap()["customUrl"],
            "https://example.org"
        );
        v["provider"] = json!("custom");
        assert_eq!(operation(enable, &v).unwrap()["provider"], "custom");
        v["installCloudflared"] = json!(true);
        assert!(operation(enable, &v).unwrap()["installCloudflared"].is_null());
        v["provider"] = json!("cloudflared");
        assert_eq!(operation(enable, &v).unwrap()["installCloudflared"], true);
        v["installCloudflared"] = json!("true");
        assert!(operation(enable, &v).unwrap()["installCloudflared"].is_null());
        assert_eq!(operation(pair, &json!({})), Err("ROOM_SCOPE"));
        assert_eq!(
            operation(pair, &json!({"roomId":"room"})),
            Err("REMOTE_CONFIRM")
        );
        assert_eq!(
            operation(pair, &json!({"roomId":"room","confirmed":true})).unwrap(),
            json!({"action":"pair","roomId":"room","ask":false})
        );
        assert_eq!(
            operation("/api/remote/pair", &json!({})),
            Err("UNKNOWN_ROUTE")
        );
    }
    #[test]
    fn restore_requires_private_host_bound_approval_without_unknown_fields() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let file = root.join(APPROVAL);
        let value = json!({"version":1,"provider":"cloudflared","host":folder_key(root),
            "project":folder_key(Path::new("/fixture")),"restoreConfirmed":true,"publicConfirmed":true});
        let write = |v: Value| {
            quorum_files::write(&file, &v.to_string()).unwrap();
            Grant::read(root)
        };
        let allowed = write(value.clone()).unwrap();
        assert_eq!(
            allowed.start(),
            json!({"action":"start","confirmed":true,"provider":"cloudflared","publicConfirmed":true})
        );
        for (key, invalid) in [
            ("version", json!(2)),
            ("host", json!("elsewhere")),
            ("project", json!("/outside")),
            ("provider", json!("custom")),
            ("restoreConfirmed", json!(false)),
            ("publicConfirmed", json!(false)),
            ("devices", json!([])),
            ("code", json!("no")),
        ] {
            let mut bad = value.clone();
            bad[key] = invalid;
            assert!(write(bad).is_none());
        }
        assert!(write(value).is_some());
        std::fs::hard_link(&file, root.join("alias")).unwrap();
        assert!(Grant::read(root).is_none());
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink("alias", &file).unwrap();
        assert!(Grant::read(root).is_none());
    }

    #[test]
    fn projecting_status_never_reuses_a_code_or_token() {
        let out=status(&json!({"active":true,"provider":"tailscale","devices":[{"id":"local","expiresIn":50}],
            "url":"https://private.ts.net:8444","link":"private-code","code":"private-code","token":"private-code"})).unwrap();
        assert_eq!(out["devices"][0]["id"], "local");
        assert!(out["devices"][0]["expiresAt"].is_string());
        assert!(!out.to_string().contains("private-code"));
        assert_eq!(out["providers"]["tailscale"]["installed"], true);
    }
}
