//! Capabilities are room-scoped. Keep only digests in process memory and
//! expire at the first deadline. Wall time covers machine sleep, while
//! monotonic time enforces expiry even if the system clock is set back.
use crate::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant, SystemTime};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const PAIR_TTL: Duration = Duration::from_secs(300);
const DEVICE_TTL: Duration = Duration::from_secs(12 * 3600);
const MAX_DEVICES: usize = 16;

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
    tries: u8,
}

#[derive(Clone)]
pub struct Device {
    id: String,
    pub name: String,
    token: Hash,
    pub room: String,
    pub ask: bool,
    expires: Deadline,
}

#[derive(Default)]
pub struct Access {
    invite: Option<Invitation>,
    devices: Vec<Device>,
}

impl Access {
    fn purge(&mut self, now: Instant) {
        if self
            .invite
            .as_ref()
            .is_some_and(|i| i.expires.remaining(now).is_zero())
        {
            self.invite = None
        }
        self.devices.retain(|d| !d.expires.remaining(now).is_zero());
    }
    // Pending codes and redeemed devices both reserve their rooms. No
    // schedule metadata, codes or device identifiers leave this boundary.
    pub(super) fn rooms(&mut self) -> Vec<String> {
        self.purge(Instant::now());
        let mut rooms: Vec<_> = self
            .devices
            .iter()
            .map(|d| d.room.clone())
            .chain(self.invite.iter().map(|i| i.room.clone()))
            .collect();
        rooms.sort_unstable();
        rooms.dedup();
        rooms
    }
    pub fn issue(&mut self, room: &str, ask: bool) -> Result<String> {
        let now = Instant::now();
        self.purge(now);
        if self.devices.len() >= MAX_DEVICES {
            return Err("REMOTE_LIMIT");
        }
        let code = id()[..12].to_ascii_uppercase();
        self.invite = Some(Invitation {
            id: id(),
            code: digest(&code),
            room: room.into(),
            ask,
            expires: Deadline::after(PAIR_TTL),
            tries: 5,
        });
        Ok(code)
    }
    pub fn unpair(&mut self) {
        self.invite = None
    }
    pub fn redeem(&mut self, body: &Value) -> Result<Value> {
        let now = Instant::now();
        self.purge(now);
        let name = body["name"].as_str().unwrap_or("").trim();
        if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err("INVALID_INPUT");
        }
        let code = body["code"]
            .as_str()
            .unwrap_or("")
            .trim()
            .replace(['-', ' '], "")
            .to_ascii_uppercase();
        let mut invite = self.invite.take().ok_or("AUTH")?;
        if !matches(&invite.code, &code) {
            invite.tries -= 1;
            if invite.tries > 0 {
                self.invite = Some(invite)
            }
            return Err("AUTH");
        }
        let token = id() + &id();
        let device = Device {
            id: id(),
            token: digest(&token),
            name: name.into(),
            expires: Deadline::after(DEVICE_TTL),
            ask: invite.ask,
            room: invite.room,
        };
        self.devices.push(device);
        Ok(json!({"token":token,"ask":invite.ask}))
    }
    pub fn authorize(&mut self, token: &str) -> Option<Device> {
        self.purge(Instant::now());
        self.devices
            .iter()
            .find(|d| matches(&d.token, token))
            .cloned()
    }
    pub fn revoke(&mut self, id: &str) {
        self.devices.retain(|d| d.id != id)
    }
    pub fn logout(&mut self, token: &str) {
        self.devices.retain(|d| !matches(&d.token, token))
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
                    "expiresIn":d.expires.seconds(now)
                })
            })
            .collect();
        json!({"pairId":self.invite.as_ref().map(|i|i.id.as_str()),
            "pairExpiresIn":self.invite.as_ref().map_or(0,|i|i.expires.seconds(now)),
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
        grants.logout(first["token"].as_str().unwrap());
        grants.unpair();
        assert_eq!(grants.rooms(), ["a"]);
        grants.devices[0].expires.wall = SystemTime::now();
        assert!(grants.rooms().is_empty());
    }
    #[test]
    fn one_time_code_rotates_and_never_leaks_token() {
        let mut access = Access::default();
        let old = access.issue("a", true).unwrap();
        let new = access.issue("b", false).unwrap();
        assert!(!access.view().to_string().contains(&new));
        assert!(access.redeem(&json!({"name":"phone","code":old})).is_err());
        let payload = json!({"name":"phone","code":new.to_lowercase(),"ask":true,"roomId":"a"});
        let pair = access.redeem(&payload).unwrap();
        let token = pair["token"].as_str().unwrap();
        assert!(access.redeem(&payload).is_err());
        assert!(access.authorize(&new).is_none());
        let device = access.authorize(token).unwrap();
        assert_eq!(device.room, "b");
        assert!(!device.ask);
        assert!(!access.view().to_string().contains(token));
        access.revoke(&device.id);
        assert!(access.authorize(token).is_none());
    }
    #[test]
    fn invite_and_device_expiry_attempt_budget_and_logout() {
        let mut access = Access::default();
        let sleeping = access.issue("a", false).unwrap();
        access.invite.as_mut().unwrap().expires.wall = SystemTime::now();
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
        access.logout(a);
        assert!(access.authorize(a).is_none());
        assert!(access.authorize(b).is_some());
        access.purge(Instant::now() + DEVICE_TTL);
        assert!(access.authorize(b).is_none());
    }
}
