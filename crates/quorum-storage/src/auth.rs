//! Synchronous per-instance policy. No paths, I/O or persistent plaintext
//! credentials. The host supplies only the current device hashes and times.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use subtle::ConstantTimeEq;

const DAY: i64 = 86_400_000;
const TEN_MINUTES: i64 = 600_000;
const MAX_CODES: usize = 20;

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

fn matches(hash: &Value, value: &str) -> bool {
    let Some(stored) = hash
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return false;
    };
    let actual = format!("{:x}", Sha256::digest(value.as_bytes()));
    bool::from(
        actual
            .as_bytes()
            .ct_eq(stored.to_ascii_lowercase().as_bytes()),
    )
}

fn parts(value: &str) -> Option<(&str, &str)> {
    let (id, secret) = value.split_once('.')?;
    (id.len() == 36
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
        && secret.len() == 43
        && secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then_some((id, secret))
}

fn local(input: &Value, value: &str, read_only: bool, now: i64) -> Option<Value> {
    if value.is_empty() {
        return None;
    }
    if let Some(env) = input["env"].as_str().filter(|s| s.len() >= 32) {
        if bool::from(digest(env).ct_eq(&digest(value))) {
            return Some(json!({"source":"env","readOnly":read_only}));
        }
    }
    let (id, secret) = parts(value.strip_prefix(if read_only { "qt1." } else { "qa1." })?)?;
    let (source, device) =
        if let Some(d) = input["devices"].as_array()?.iter().find(|d| d["id"] == id) {
            ("browser", d)
        } else {
            if read_only {
                return None;
            }
            let cli = &input["cli"];
            if cli["id"] != id || cli["expires"].as_i64()? <= now {
                return None;
            }
            ("cli", cli)
        };
    matches(
        &device[if read_only { "ticketHash" } else { "tokenHash" }],
        secret,
    )
    .then(|| json!({"source":source,"id":id,"readOnly":read_only}))
}

fn decide(input: &Value) -> Option<Value> {
    let now = input["now"].as_i64().filter(|n| *n >= 0)?;
    match input["kind"].as_str()? {
        "local" => local(input, input["header"].as_str()?, false, now).or_else(|| {
            if input["method"] != "GET" {
                return None;
            }
            local(input, input["ticket"].as_str()?, true, now)
        }),
        "remote" => {
            let (id, secret) = parts(input["cookie"].as_str()?)?;
            let device = &input["device"];
            if device["id"] != id || !matches(&device["tokenHash"], secret) {
                return None;
            }
            let action = if device["expires"].as_i64().is_none_or(|n| n <= now) {
                "expire"
            } else if device["seen"]
                .as_i64()
                .is_none_or(|n| now.saturating_sub(n) > DAY)
            {
                "renew"
            } else {
                "accept"
            };
            Some(json!({"action":action,"id":id}))
        }
        _ => None,
    }
}

struct Pending {
    hash: [u8; 32],
    created: i64,
    label: String,
    remaining: u8,
}

impl Pending {
    fn new(code: &str, label: String, now: i64, remaining: u8) -> Self {
        Self {
            hash: digest(code),
            label,
            created: now,
            remaining,
        }
    }
    fn live(&self, now: i64) -> bool {
        now >= self.created && now - self.created < TEN_MINUTES
    }
}

#[derive(Default)]
pub(crate) struct Codes {
    dialog: Option<Pending>,
    pairs: VecDeque<Pending>,
}

impl Codes {
    pub(crate) fn run(&mut self, input: &Value) -> Option<Value> {
        let now = input["now"]
            .as_i64()
            .filter(|n| *n >= 0 && *n < i64::MAX - TEN_MINUTES)?;
        self.pairs.retain(|p| p.live(now));
        let op = input["op"].as_str()?;
        let code = input["code"].as_str().unwrap_or("");
        match op {
            "authorize" => decide(input),
            "dialog" if code.len() == 8 => {
                self.dialog = Some(Pending::new(code, String::new(), now, 5));
                Some(json!({"expiresAt":now+TEN_MINUTES}))
            }
            "check" => {
                let mut pending = self.dialog.take()?;
                if !pending.live(now) {
                    return None;
                }
                if bool::from(pending.hash.ct_eq(&digest(code))) {
                    return Some(json!("ok"));
                }
                pending.remaining -= 1;
                if pending.remaining == 0 {
                    return None;
                }
                self.dialog = Some(pending);
                Some(json!("retry"))
            }
            "dismiss" => {
                self.dialog = None;
                Some(json!(true))
            }
            "clear" => {
                self.pairs.clear();
                Some(json!(true))
            }
            "issue" if code.len() == 32 => {
                let label = input["label"].as_str()?.to_owned();
                if self.pairs.len() >= MAX_CODES {
                    self.pairs.pop_front();
                }
                self.pairs.push_back(Pending::new(code, label, now, 1));
                Some(json!({"expiresAt":now+TEN_MINUTES}))
            }
            "peek" | "redeem" if code.len() == 32 => {
                let hash = digest(code);
                let index = self
                    .pairs
                    .iter()
                    .position(|p| bool::from(p.hash.ct_eq(&hash)))?;
                let item = &self.pairs[index];
                let reply = json!({"label":item.label,"createdAt":item.created,"expiresAt":item.created+TEN_MINUTES});
                if op == "redeem" {
                    self.pairs.remove(index);
                }
                Some(reply)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_attempts_expiration_and_replay() {
        let mut engine = Codes::default();
        let start = json!({"op":"dialog","now":0,"code":"ABCDEFGH"});
        let valid = json!({"op":"check","now":1,"code":"ABCDEFGH"});
        let invalid = json!({"op":"check","now":1,"code":"wrong"});
        engine.run(&start).unwrap();
        for _ in 0..4 {
            assert_eq!(engine.run(&invalid), Some(json!("retry")));
        }
        assert!(engine.run(&invalid).is_none());
        assert!(engine.run(&valid).is_none());
        engine.run(&start).unwrap();
        assert_eq!(engine.run(&valid), Some(json!("ok")));
        assert!(engine.run(&valid).is_none());
        engine.run(&start).unwrap();
        assert!(
            engine
                .run(&json!({"now":TEN_MINUTES,"op":"check","code":"ABCDEFGH"}))
                .is_none()
        );
    }

    #[test]
    fn pairing_capacity_expiry_and_consumption_are_per_instance() {
        let mut engine = Codes::default();
        let op = |op: &str, i: usize, now: i64| json!({"op":op,"code":format!("{i:032}"),"now":now,"label":"시험"});
        for i in 0..MAX_CODES {
            engine.run(&op("issue", i, 0)).unwrap();
        }
        let peek = op("peek", 0, 1);
        assert!(engine.run(&peek).is_some());
        assert!(engine.run(&peek).is_some());
        assert!(Codes::default().run(&peek).is_none());
        engine.run(&op("issue", MAX_CODES, 2)).unwrap();
        assert!(engine.run(&op("peek", 0, 2)).is_none());
        assert!(engine.run(&op("redeem", 1, 3)).is_some());
        assert!(engine.run(&op("redeem", 1, 3)).is_none());
        assert!(engine.run(&op("redeem", 2, TEN_MINUTES)).is_none());
        assert!(engine.run(&op("peek", MAX_CODES, TEN_MINUTES)).is_some());
        engine.run(&op("clear", 0, TEN_MINUTES)).unwrap();
        assert!(engine.run(&op("peek", MAX_CODES, TEN_MINUTES)).is_none());
    }

    #[test]
    fn device_renewal_requires_a_valid_cookie_and_live_expiry() {
        let id = "a".repeat(36);
        let secret = "X".repeat(43);
        let mut request = json!({"kind":"remote","cookie":format!("{id}.{secret}"),"now":DAY,
            "device":{"id":id,"tokenHash":format!("{:x}",Sha256::digest(&secret)),"expires":2*DAY,"seen":0}});
        assert_eq!(decide(&request).unwrap()["action"], "accept");
        request["now"] = json!(DAY + 1);
        assert_eq!(decide(&request).unwrap()["action"], "renew");
        request["now"] = json!(2 * DAY);
        assert_eq!(decide(&request).unwrap()["action"], "expire");
        request["device"]["tokenHash"] = json!("z".repeat(64));
        assert!(decide(&request).is_none());
        request["cookie"] = json!("bad");
        assert!(decide(&request).is_none());
    }

    #[test]
    fn invalid_inputs_deny_without_returning_credentials() {
        let mut engine = Codes::default();
        for input in [
            Value::Null,
            json!({"op":"unknown","now":1}),
            json!({"op":"authorize","kind":"local","now":1,"header":"qa1.bad","method":"GET","ticket":"invalid"}),
            json!({"op":"issue","now":i64::MAX,"code":"a".repeat(32)}),
        ] {
            assert!(engine.run(&input).is_none());
        }
    }
}
