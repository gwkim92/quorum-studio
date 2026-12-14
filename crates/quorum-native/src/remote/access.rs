//! Capabilities are room-scoped. Store only token digests and
//! expire at the first deadline. Wall time covers machine sleep, while
//! monotonic time enforces expiry even if the system clock is set back.
use super::storage::Store;
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant, SystemTime};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const PAIR_TTL: Duration = Duration::from_secs(600);
const DEVICE_TTL: Duration = Duration::from_secs(180 * 86400);
const RENEW_AFTER: Duration = Duration::from_secs(86400);
const MAX_DEVICES: usize = 50;
const MAX_PAIRS: usize = 20;
const DEVICES: &str = "remote-devices.json";
pub(super) const MAX_AGE: u64 = DEVICE_TTL.as_secs();

type Hash = [u8; 32];
fn digest(text: &str) -> Hash {
    Sha256::digest(text.as_bytes()).into()
}
fn matches(hash: &Hash, text: &str) -> bool {
    bool::from(hash.ct_eq(&digest(text)))
}
fn id() -> String {
    Uuid::new_v4().simple().to_string()
}

#[derive(Clone, Copy)]
struct Deadline {
    monotonic: Instant,
    wall: SystemTime,
}
impl Deadline {
    fn after(ttl: Duration) -> Self {
        Self {
            monotonic: Instant::now() + ttl,
            wall: SystemTime::now() + ttl,
        }
    }
    fn remaining(self, now: Instant) -> Duration {
        self.monotonic.saturating_duration_since(now).min(
            self.wall
                .duration_since(SystemTime::now())
                .unwrap_or_default(),
        )
    }
    fn seconds(self, now: Instant) -> u64 {
        let time = self.remaining(now);
        time.as_secs() + u64::from(time.subsec_nanos() > 0)
    }
}

struct Invitation {
    id: String,
    code: Hash,
    expires: Deadline,
    room: String,
    ask: bool,
    label: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    // A temporary, Mac-approved view is tied to this exact registration.
    // Removing the device removes it. Reopening the store never restores it.
    #[serde(skip)]
    studio: Option<Permit>,
    pub(super) id: String,
    pub name: String,
    token: Hash,
    pub room: String,
    pub ask: bool,
    #[serde(skip)]
    pub(super) renewed: bool,
    host: String,
    created: SystemTime,
    seen: SystemTime,
    #[serde(skip, default = "expired")]
    expires: Deadline,
}

#[derive(Clone)]
struct Permit {
    hash: Hash,
    expires: Deadline,
}

fn expired() -> Deadline {
    Deadline::after(Duration::ZERO)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: u8,
    project: String,
    devices: Vec<Device>,
}

#[derive(Default)]
pub struct Access {
    invites: Vec<Invitation>,
    devices: Vec<Device>,
    store: Option<Store>,
    host: String,
    failures: u8,
    other_devices: usize,
    pending_revocation: bool,
}

impl Access {
    pub(super) fn load(store: Store, host: &str) -> Result<Self> {
        let mut access = Self {
            host: host.into(),
            ..Self::default()
        };
        if let Some(registry) = store.read::<Registry>(DEVICES)? {
            if registry.version != 1
                || registry.project != store.project
                || registry.devices.len() > MAX_DEVICES
            {
                return Err("REMOTE_CONFIG");
            }
            let now = SystemTime::now();
            for mut d in registry.devices {
                let Ok(age) = now.duration_since(d.seen) else {
                    continue;
                };
                if age >= DEVICE_TTL
                    || d.created > d.seen
                    || d.host.is_empty()
                    || d.room.is_empty()
                    || d.id.len() != 32
                    || d.name.is_empty()
                {
                    continue;
                }
                d.expires = Deadline::after(DEVICE_TTL - age);
                access.devices.push(d);
            }
        }
        access.store = Some(store);
        Ok(access)
    }
    pub(super) fn set_other_devices(&mut self, count: usize) {
        self.other_devices = count;
    }
    fn save(&self) -> Result<()> {
        if let Some(store) = &self.store {
            store.write(
                DEVICES,
                &Registry {
                    version: 1,
                    project: store.project.clone(),
                    devices: self.devices.clone(),
                },
            )?;
        }
        Ok(())
    }
    fn purge(&mut self, now: Instant) {
        self.invites.retain(|i| !i.expires.remaining(now).is_zero());
        self.devices.retain(|d| !d.expires.remaining(now).is_zero());
    }
    // Pending codes and redeemed devices both reserve their rooms. No
    // schedule metadata, codes or device identifiers leave this boundary.
    pub(super) fn rooms(&mut self) -> Vec<String> {
        self.purge(Instant::now());
        let mut rooms: Vec<_> = self
            .devices
            .iter()
            .filter(|d| d.host == self.host)
            .map(|d| d.room.clone())
            .chain(self.invites.iter().map(|i| i.room.clone()))
            .collect();
        rooms.sort_unstable();
        rooms.dedup();
        rooms
    }
    #[cfg(test)]
    pub fn issue(&mut self, room: &str, ask: bool) -> Result<String> {
        self.issue_label(room, ask, "")
    }
    pub fn issue_label(&mut self, room: &str, ask: bool, label: &str) -> Result<String> {
        let now = Instant::now();
        self.purge(now);
        if self.devices.len().saturating_add(self.other_devices) >= MAX_DEVICES {
            return Err("REMOTE_LIMIT");
        }
        if label.chars().count() > 48 || label.chars().any(char::is_control) {
            return Err("INVALID_INPUT");
        }
        if self.invites.len() == MAX_PAIRS {
            self.invites.remove(0);
        }
        if self.invites.is_empty() {
            self.failures = 0;
        }
        let code = id()[..12].to_ascii_uppercase();
        self.invites.push(Invitation {
            id: id(),
            code: digest(&code),
            room: room.into(),
            ask,
            expires: Deadline::after(PAIR_TTL),
            label: label.trim().into(),
        });
        Ok(code)
    }
    pub(super) fn has_code(&mut self, code: &str) -> bool {
        self.purge(Instant::now());
        code.len() == 12
            && code.bytes().all(|b| b.is_ascii_hexdigit())
            && self
                .invites
                .iter()
                .any(|i| matches(&i.code, &code.to_ascii_uppercase()))
    }
    pub fn unpair(&mut self) {
        self.invites.clear()
    }
    pub fn redeem(&mut self, body: &Value) -> Result<Value> {
        let now = Instant::now();
        self.purge(now);
        let name = body["name"].as_str().unwrap_or("").trim();
        if name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err("INVALID_INPUT");
        }
        let code = body["code"]
            .as_str()
            .unwrap_or("")
            .trim()
            .replace(['-', ' '], "")
            .to_ascii_uppercase();
        let Some(index) = self.invites.iter().position(|i| matches(&i.code, &code)) else {
            // One attempt budget across all currently outstanding codes.
            self.failures = self.failures.saturating_add(1);
            if self.failures >= 5 {
                self.unpair();
            }
            return Err("AUTH");
        };
        if self.devices.len().saturating_add(self.other_devices) >= MAX_DEVICES {
            return Err("REMOTE_LIMIT");
        }
        let invite = &self.invites[index];
        let name = if name.is_empty() {
            if invite.label.is_empty() && body["browser"] == true {
                "브라우저"
            } else {
                invite.label.as_str()
            }
        } else {
            name
        };
        if name.is_empty() {
            return Err("INVALID_INPUT");
        }
        let name = name.to_owned();
        let issued = SystemTime::now();
        let invite = self.invites.remove(index);
        let token = id() + &id();
        let device = Device {
            studio: None,
            id: id(),
            token: digest(&token),
            name,
            renewed: false,
            created: issued,
            seen: issued,
            host: self.host.clone(),
            expires: Deadline::after(DEVICE_TTL),
            ask: invite.ask,
            room: invite.room,
        };
        let device_id = device.id.clone();
        self.devices.push(device);
        if let Err(e) = self.save() {
            self.devices.pop();
            return Err(e);
        }
        Ok(json!({"token":token,"ask":invite.ask,"id":device_id}))
    }
    // Listing registrations must not extend unused rooms' deadlines.
    pub(super) fn sessions(&mut self, cookies: &[(&str, &str)]) -> Vec<Device> {
        self.purge(Instant::now());
        self.devices
            .iter()
            .filter(|d| {
                d.host == self.host
                    && cookies.iter().any(|(id, token)| {
                        (id.is_empty() || *id == d.id) && matches(&d.token, token)
                    })
            })
            .cloned()
            .collect()
    }
    pub fn authorize(&mut self, token: &str) -> Option<Device> {
        self.purge(Instant::now());
        let d = self
            .devices
            .iter_mut()
            .find(|d| d.host == self.host && matches(&d.token, token))?;
        if d.seen.elapsed().ok()? < RENEW_AFTER {
            return Some(d.clone());
        }
        let old = d.clone();
        d.seen = SystemTime::now();
        d.expires = Deadline::after(DEVICE_TTL);
        let mut next = d.clone();
        next.renewed = true;
        if self.save().is_err() {
            *self.devices.iter_mut().find(|d| d.id == next.id)? = old;
            return None;
        }
        Some(next)
    }
    // Keep a failed revocation effective in memory and retry its write even
    // if the next local request no longer finds that id in the current list.
    fn registered(&mut self, id: &str) -> Option<&mut Device> {
        self.purge(Instant::now());
        self.devices
            .iter_mut()
            .find(|d| d.host == self.host && d.id == id)
    }
    pub(super) fn open_studio(&mut self, device: &str, registration: &str) -> Option<String> {
        let row = self.registered(device)?;
        if !matches(&row.token, registration) {
            return None;
        }
        let secret = id() + &id();
        row.studio = Some(Permit {
            hash: digest(&secret),
            expires: Deadline::after(Duration::from_secs(1800)),
        });
        Some(secret)
    }
    pub(super) fn studio_active(&mut self, device: &str, proof: &[u8; 32]) -> bool {
        self.registered(device)
            .and_then(|row| row.studio.as_ref())
            .is_some_and(|p| {
                !p.expires.remaining(Instant::now()).is_zero() && bool::from(p.hash.ct_eq(proof))
            })
    }
    pub(super) fn close_studio(&mut self, device: &str, proof: &[u8; 32]) -> bool {
        if !self.studio_active(device, proof) {
            return false;
        }
        if let Some(d) = self.registered(device) {
            d.studio = None;
            return true;
        }
        false
    }
    fn save_revocation(&mut self) -> Result<()> {
        self.pending_revocation = true;
        self.save()?;
        self.pending_revocation = false;
        Ok(())
    }
    pub fn revoke(&mut self, id: &str) -> Result<()> {
        let before = self.devices.len();
        self.devices.retain(|d| d.id != id);
        if self.devices.len() != before || self.pending_revocation {
            self.save_revocation()?;
        }
        Ok(())
    }
    pub fn revoke_all(&mut self) -> Result<()> {
        self.unpair();
        if self.devices.is_empty() && !self.pending_revocation {
            return Ok(());
        }
        self.devices.clear();
        self.save_revocation()
    }
    pub fn logout(&mut self, token: &str) -> Result<()> {
        self.devices.retain(|d| !matches(&d.token, token));
        self.save_revocation()
    }
    pub fn view(&mut self) -> Value {
        let now = Instant::now();
        self.purge(now);
        let devices: Vec<_> = self
            .devices
            .iter()
            .map(|d| {
                json!({
                    "id":d.id,"name":d.name,"roomId":d.room,"ask":d.ask,
                    "expiresIn":d.expires.seconds(now),"host":d.host,
                    "createdAt":d.created.duration_since(SystemTime::UNIX_EPOCH).ok().map(|t|t.as_millis() as u64),
                    "lastSeenAt":d.seen.duration_since(SystemTime::UNIX_EPOCH).ok().map(|t|t.as_millis() as u64)
                })
            })
            .collect();
        json!({"pending":self.invites.iter().map(|i|json!({"id":i.id,"roomId":i.room,"ask":i.ask,"expiresIn":i.expires.seconds(now)})).collect::<Vec<_>>(),
            "pairId":self.invites.last().map(|i|i.id.as_str()),
            "pairExpiresIn":self.invites.last().map_or(0,|i|i.expires.seconds(now)),
            "devices":devices})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedule_pause_follows_invitations_and_devices() {
        let mut grants = Access::default();
        let code = grants.issue("a", false).unwrap();
        assert_eq!(grants.rooms(), ["a"]);
        let first = grants.redeem(&json!({"name":"one","code":code})).unwrap();
        let second = grants.issue("a", true).unwrap();
        grants.redeem(&json!({"name":"two","code":second})).unwrap();
        assert_eq!(grants.rooms(), ["a"]);
        grants.issue("b", false).unwrap();
        assert_eq!(grants.rooms(), ["a", "b"]);
        grants.logout(first["token"].as_str().unwrap()).unwrap();
        grants.unpair();
        assert_eq!(grants.rooms(), ["a"]);
        grants.devices[0].expires.wall = SystemTime::now();
        assert!(grants.rooms().is_empty());
    }
    #[test]
    fn one_time_codes_coexist_and_never_leak_tokens() {
        let mut access = Access::default();
        let old = access.issue("a", true).unwrap();
        let new = access.issue("b", false).unwrap();
        assert!(!access.view().to_string().contains(&new));
        assert!(access.redeem(&json!({"name":"phone","code":old})).is_ok());
        let payload = json!({"name":"phone","code":new.to_lowercase(),"ask":true,"roomId":"a"});
        let pair = access.redeem(&payload).unwrap();
        let token = pair["token"].as_str().unwrap();
        assert!(access.redeem(&payload).is_err());
        assert!(access.authorize(&new).is_none());
        let device = access.authorize(token).unwrap();
        assert_eq!(device.room, "b");
        assert!(!device.ask);
        assert!(!access.view().to_string().contains(token));
        access.revoke(&device.id).unwrap();
        assert!(access.authorize(token).is_none());
    }
    #[test]
    fn invite_and_device_expiry_attempt_budget_and_logout() {
        let mut access = Access::default();
        let sleeping = access.issue("a", false).unwrap();
        access.invites.last_mut().unwrap().expires.wall = SystemTime::now();
        assert!(
            access
                .redeem(&json!({"name":"phone","code":sleeping}))
                .is_err()
        );
        let code = access.issue("a", false).unwrap();
        let request = json!({"name":"phone","code":code});
        access.purge(Instant::now() + PAIR_TTL);
        assert!(access.redeem(&request).is_err());
        let code = access.issue("a", false).unwrap();
        for _ in 0..5 {
            assert!(
                access
                    .redeem(&json!({"name":"phone","code":"invalid"}))
                    .is_err()
            );
        }
        assert!(access.redeem(&json!({"name":"phone","code":code})).is_err());
        let code = access.issue("a", true).unwrap();
        let a = access.redeem(&json!({"name":"phone","code":code})).unwrap();
        let code = access.issue("b", false).unwrap();
        let b = access.redeem(&json!({"name":"other","code":code})).unwrap();
        let (a, b) = (a["token"].as_str().unwrap(), b["token"].as_str().unwrap());
        access.logout(a).unwrap();
        assert!(access.authorize(a).is_none());
        assert!(access.authorize(b).is_some());
        access.purge(Instant::now() + DEVICE_TTL);
        assert!(access.authorize(b).is_none());
    }

    #[test]
    fn rolling_device_registry_is_origin_bound_and_excludes_invites() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::fixture(dir.path());
        let mut access = Access::load(store.clone(), "stable.example").unwrap();
        let code = access.issue_label("r", true, "Phone").unwrap();
        let first = access.redeem(&json!({"code":code})).unwrap();
        let token = first["token"].as_str().unwrap();
        let pending = access.issue("other", false).unwrap();
        let file = dir.path().join(DEVICES);
        let text = std::fs::read_to_string(&file).unwrap();
        for secret in [&code, &pending, &token.to_string()] {
            assert!(!text.contains(secret));
        }
        assert!(
            Access::load(store.clone(), "other.example")
                .unwrap()
                .authorize(token)
                .is_none()
        );
        let mut loaded = Access::load(store.clone(), "stable.example").unwrap();
        assert_eq!(loaded.rooms(), ["r"]);
        let device = loaded.authorize(token).unwrap();
        assert_eq!(device.name, "Phone");
        assert!(device.ask);
        loaded.devices[0].seen -= RENEW_AFTER + Duration::from_secs(1);
        let before = loaded.devices[0].seen;
        assert!(loaded.authorize(token).unwrap().seen > before);
        loaded.revoke_all().unwrap();
        assert!(
            Access::load(store, "stable.example")
                .unwrap()
                .authorize(token)
                .is_none()
        );
    }
    #[test]
    fn studio_grant_expires_without_extending_and_never_survives_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::fixture(dir.path());
        let mut access = Access::load(store.clone(), "local.example").unwrap();
        let code = access.issue("room", true).unwrap();
        let item = access.redeem(&json!({"code":code,"name":"Phone"})).unwrap();
        let id = item["id"].as_str().unwrap();
        let token = item["token"].as_str().unwrap();
        let proof = digest(&access.open_studio(id, token).unwrap());
        assert!(access.studio_active(id, &proof));
        access.save().unwrap();
        let mut restored = Access::load(store, "local.example").unwrap();
        assert!(restored.authorize(token).is_some());
        assert!(!restored.studio_active(id, &proof));
        access.devices[0].studio.as_mut().unwrap().expires = expired();
        assert!(!access.studio_active(id, &proof));
        assert!(access.authorize(token).is_some());
    }
    #[test]
    fn bounded_codes_and_devices() {
        let mut a = Access::default();
        let first = a.issue("old", false).unwrap();
        for _ in 0..20 {
            a.issue("new", false).unwrap();
        }
        assert_eq!(a.invites.len(), 20);
        assert_eq!(a.view()["pairExpiresIn"], 600);
        assert!(a.redeem(&json!({"name":"phone","code":first})).is_err());
        a.set_other_devices(49);
        let one = a.issue("r", false).unwrap();
        let two = a.issue("r", false).unwrap();
        a.redeem(&json!({"name":"phone","code":one})).unwrap();
        assert_eq!(
            a.redeem(&json!({"name":"phone","code":two})),
            Err("REMOTE_LIMIT")
        );
        a.set_other_devices(0);
        for _ in 0..49 {
            let code = a.issue("r", false).unwrap();
            a.redeem(&json!({"name":"phone","code":code})).unwrap();
        }
        assert_eq!(a.issue("r", false), Err("REMOTE_LIMIT"));
        assert_eq!(a.view()["devices"][49]["expiresIn"], 180 * 86400);
    }
}
