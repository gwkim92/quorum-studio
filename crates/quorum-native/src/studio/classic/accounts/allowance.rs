//! A run keeps only the profile, opaque account identity, model and applicable
//! windows. Never copy connection diagnostics, email or a CLI response to it.
use crate::{profiles, studio::automation};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::LazyLock};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

static SALT: LazyLock<String> = LazyLock::new(crate::studio::uuid);

fn digest(fields: &Value) -> String {
    let mut hash = Sha256::new();
    hash.update(SALT.as_bytes());
    hash.update(fields.to_string());
    format!("{:x}", hash.finalize())
}

// ID-only responses are usable. An org alone cannot identify a user.
pub(super) fn identify(account: &mut Value, user: &Value, org: &Value) {
    let id = |s: &Value| s.as_str().is_some_and(|v| !v.trim().is_empty());
    if id(user) || (id(org) && id(&account["email"])) {
        account["quotaIdentity"] = json!(digest(&json!([user, org])));
    }
}

fn subject(account: &Value) -> Option<String> {
    let email = account["email"].as_str().filter(|s| !s.is_empty());
    let id = account["quotaIdentity"].as_str();
    email.or(id)?;
    Some(digest(&json!([
        account["method"],
        email,
        account["workspace"],
        id
    ])))
}

// Resolve aliases from this profile's model catalog. A default that did not
// resolve can use common windows for admission, but cannot authorize a retry.
fn resolved<'a>(link: &'a Value, requested: &'a str) -> Option<&'a str> {
    let selected = match requested {
        "" | "default" => link["defaultModel"]["id"]
            .as_str()
            .filter(|&id| id != "default")
            .unwrap_or(""),
        id => id,
    };
    let mut matches = link["availableModels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| {
            m["id"] == selected
                || m["aliases"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|a| a == selected))
        })
        .filter_map(|m| m["id"].as_str());
    let resolved = matches.next().unwrap_or(selected);
    matches.next().is_none().then_some(resolved)
}

fn applies(agent: &str, scope: &str, model: &str) -> bool {
    if scope.is_empty() {
        return true;
    }
    // Match aliases and complete family segments, never arbitrary substrings.
    let lower = model.to_ascii_lowercase();
    let base = lower.strip_suffix("[1m]").unwrap_or(&lower);
    match agent {
        "claude" if matches!(scope, "sonnet" | "opus") => {
            base == scope
                || base.strip_prefix("claude-").is_some_and(|suffix| {
                    suffix
                        .split('-')
                        .find(|s| s.starts_with(|c: char| c.is_ascii_alphabetic()))
                        == Some(scope)
                })
        }
        "anti" => matches!(
            (scope, base.split('-').next()),
            ("gemini", Some("gemini")) | ("claude-gpt", Some("claude" | "gpt"))
        ),
        // Unknown additional buckets are independent, not a provider-wide cap.
        "codex" => scope.eq_ignore_ascii_case(model),
        _ => false,
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::studio) struct Evidence {
    profile: String,
    subject: Option<String>,
    requested: String,
    model: String,
    windows: BTreeMap<String, f64>,
    expires_at: i64,
}

impl Evidence {
    pub(in crate::studio) fn read(run: &Value, agent: &str) -> Option<Self> {
        serde_json::from_value(run["quotaEvidence"][agent].clone()).ok()
    }

    pub(in crate::studio) fn capture(
        agent: &str,
        profile: &str,
        preferred: &Value,
        link: &Value,
        ttl_ms: i64,
    ) -> Option<Self> {
        if link["loggedIn"] != true || !link["connectionIssue"].is_null() {
            return None;
        }
        let now = automation::clock();
        let requested = preferred[agent].as_str().unwrap_or("");
        let model = resolved(link, requested)?;
        let mut windows = BTreeMap::new();
        let mut expires_at = now + ttl_ms;
        for row in link["quota"].as_array()? {
            let scope = row["scope"].as_str()?;
            if !applies(agent, scope, model) {
                continue;
            }
            if row["conflict"] == true {
                return None;
            }
            if row["disabled"] == true {
                continue;
            }
            if let Some(reset) = row.get("resetAt") {
                let reset = OffsetDateTime::parse(reset.as_str()?, &Rfc3339).ok()?;
                let reset = i64::try_from(reset.unix_timestamp_nanos() / 1_000_000).ok()?;
                if reset <= now {
                    continue;
                }
                expires_at = expires_at.min(reset);
            }
            let remaining = row["remaining"]
                .as_f64()
                .filter(|n| (0.0..=100.0).contains(n))?;
            let id = format!("{}:{}", scope, row["windowId"].as_str()?);
            if windows.insert(id, remaining).is_some() {
                // Conflicting observations must not authorize a retry.
                return None;
            }
        }
        if windows.is_empty() || expires_at <= now {
            return None;
        }
        Some(Self {
            profile: profile.into(),
            subject: subject(&link["account"]),
            requested: requested.into(),
            model: model.into(),
            windows,
            expires_at,
        })
    }

    pub(in crate::studio) fn matches_run(&self, run: &Value, agent: &str) -> bool {
        self.profile == run["profiles"][agent].as_str().unwrap_or(profiles::DEFAULT)
            && self.requested == run["preferredModels"][agent].as_str().unwrap_or("")
    }

    pub(in crate::studio) fn remaining(&self) -> Option<f64> {
        if self.expires_at <= automation::clock() {
            return None;
        }
        self.windows.values().copied().reduce(f64::min)
    }

    pub(in crate::studio) fn identified(&self) -> bool {
        self.subject.is_some() && !self.model.is_empty()
    }

    pub(in crate::studio) fn confirms(&self, prior: &Self) -> bool {
        prior.identified()
            && self.profile == prior.profile
            && self.subject == prior.subject
            && self.requested == prior.requested
            && self.model == prior.model
            && !prior.windows.is_empty()
            && prior
                .windows
                .keys()
                .all(|key| self.windows.contains_key(key))
    }

    pub(in crate::studio) fn store(&self, run: &mut Value, agent: &str) {
        run["allowances"][agent] = json!(self.remaining());
        run["quotaEvidence"][agent] = json!(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::classic::accounts::quota;

    fn capture(agent: &str, model: &str, windows: Vec<Value>) -> Option<Evidence> {
        let link =
            json!({"loggedIn":true,"account":{"email":"example@example.org"},"quota":windows});
        Evidence::capture(agent, "default", &json!({(agent):model}), &link, 60_000)
    }

    #[test]
    fn claude_only_combines_common_windows_with_the_selected_family() {
        let rows = quota::claude(
            &json!({"rate_limits_available":true,"rate_limits":{"limits":[
                {"kind":"session","percent":50},{"kind":"weekly_all","percent":40},
                {"kind":"seven_day_opus","percent":100},{"kind":"seven_day_sonnet","percent":100,"utilization_precise":99.96},
                {"kind":"weekly_scoped","percent":100}
            ]}}),
        );
        let get = |model| {
            capture("claude", model, rows.clone())
                .unwrap()
                .remaining()
                .unwrap()
        };
        for model in ["sonnet", "claude-sonnet-4-6", "claude-3-7-sonnet-20250219"] {
            assert!((get(model) - 0.04).abs() < 1e-9);
        }
        assert_eq!(get("opus"), 0.);
        assert_eq!(get("claude-opus-4-6"), 0.);
        for model in ["", "claude-opusplan", "not-opus", "haiku"] {
            assert_eq!(get(model), 50.);
        }
    }

    #[test]
    fn codex_limits_keep_provider_bucket_slot_and_window_duration() {
        let rows = |slot: &str, duration| {
            quota::codex(&json!({
                "rateLimits":{"primary":{"usedPercent":20,"windowDurationMins":300}},
                "rateLimitsByLimitId":{"selected":{(slot):{"usedPercent":100,"windowDurationMins":duration}}}
            }))
        };
        let other = capture("codex", "other", rows("primary", 300)).unwrap();
        assert_eq!(other.remaining(), Some(80.));
        let blocked = capture("codex", "selected", rows("primary", 300)).unwrap();
        assert_eq!(blocked.remaining(), Some(0.));
        assert!(
            !capture("codex", "selected", rows("secondary", 300))
                .unwrap()
                .confirms(&blocked)
        );
        assert!(
            !capture("codex", "selected", rows("primary", 10080))
                .unwrap()
                .confirms(&blocked)
        );
    }

    #[test]
    fn antigravity_quota_groups_are_disjoint_and_disabled_is_unknown() {
        let rows = quota::anti(
            &json!({"status":"SUCCESS","response":"Gemini Models\tWeekly Limit Remaining\t0%\nClaude and GPT models\tWeekly Limit Remaining\t61%\nClaude and GPT models\tFive Hour Limit Remaining\tdisabled"}),
        );
        assert_eq!(
            capture("anti", "gemini-pro", rows.clone())
                .unwrap()
                .remaining(),
            Some(0.)
        );
        assert_eq!(
            capture("anti", "gpt-model", rows.clone())
                .unwrap()
                .remaining(),
            Some(61.)
        );
        assert!(capture("anti", "other", rows.clone()).is_none());
        assert!(capture("anti", "claude-opus", vec![rows[2].clone()]).is_none());
    }

    #[test]
    fn window_identity_is_stable_across_claude_formats_and_reordered_rows() {
        let old = quota::claude(&json!({"rate_limits_available":true,"rate_limits":{
            "seven_day":{"utilization":100},"five_hour":{"utilization":30}
        }}));
        let blocked = capture("claude", "sonnet", old).unwrap();
        let mut new = quota::claude(
            &json!({"rate_limits_available":true,"rate_limits":{"limits":[
                {"kind":"weekly_all","percent":10},{"kind":"session","percent":30}
            ]}}),
        );
        let fresh = capture("claude", "sonnet", new.clone()).unwrap();
        assert!(fresh.confirms(&blocked));
        assert_eq!(fresh.remaining(), Some(70.));
        assert!(
            !capture("claude", "opus", new.clone())
                .unwrap()
                .confirms(&blocked)
        );
        new[0]["resetAt"] = json!("1970-01-01T00:00:01Z");
        assert!(
            !capture("claude", "sonnet", new.clone())
                .unwrap()
                .confirms(&blocked)
        );
        new[0]["resetAt"] = json!("bad");
        assert!(capture("claude", "sonnet", new).is_none());
    }

    #[test]
    fn simultaneous_quota_views_must_agree_before_recovery() {
        let claude = |legacy| {
            quota::claude(&json!({
                "rate_limits_available":true,"rate_limits":{
                    "limits":[{"kind":"weekly_all","percent":20,"resets_at":4_102_444_800_i64}],
                    "seven_day":legacy
                }
            }))
        };
        let same = claude(json!({"utilization":20,"resets_at":"2100-01-01T00:00:00Z"}));
        assert_eq!(same.len(), 1);
        assert_eq!(
            capture("claude", "sonnet", same).unwrap().remaining(),
            Some(80.)
        );
        for legacy in [
            json!({"utilization":100,"resets_at":4_102_444_800_i64}),
            json!({"utilization":20,"resets_at":4_102_444_801_i64}),
            json!({"utilization":20}),
        ] {
            assert!(capture("claude", "sonnet", claude(legacy)).is_none());
        }
        let scoped = quota::claude(&json!({"rate_limits_available":true,"rate_limits":{
            "limits":[{"kind":"seven_day_opus","percent":20}],
            "five_hour":{"utilization":40},"seven_day_opus":{"utilization":100}
        }}));
        assert!(capture("claude", "opus", scoped.clone()).is_none());
        assert_eq!(
            capture("claude", "sonnet", scoped).unwrap().remaining(),
            Some(60.)
        );

        let codex = |used, minutes| {
            quota::codex(&json!({
                "rateLimits":{"primary":{"usedPercent":used,"windowDurationMins":minutes}},
                "rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":20,"windowDurationMins":300},
                    "secondary":{"usedPercent":10,"windowDurationMins":10080}}}
            }))
        };
        let same = codex(20, 300);
        assert_eq!(same.len(), 2);
        assert_eq!(
            capture("codex", "demo", same).unwrap().remaining(),
            Some(80.)
        );
        assert!(capture("codex", "demo", codex(100, 300)).is_none());
        assert!(capture("codex", "demo", codex(20, 1440)).is_none());
    }

    #[test]
    fn changed_alias_or_unresolved_default_cannot_authorize_recovery() {
        let mut link = json!({"loggedIn":true,"account":{"email":"example@example.org"},
            "availableModels":[{"id":"claude-sonnet-4-6","aliases":["chosen"]}],
            "quota":[{"windowId":"week","scope":"","remaining":20},
            {"windowId":"week","scope":"sonnet","remaining":0}]});
        let capture = |link: &Value, preferred| {
            Evidence::capture("claude", "default", &preferred, link, 60_000).unwrap()
        };
        assert!(!capture(&link, Value::Null).identified());
        let blocked = capture(&link, json!({"claude":"chosen"}));
        assert_eq!(blocked.remaining(), Some(0.));
        link["availableModels"][0]["id"] = json!("claude-sonnet-5");
        link["quota"][1]["remaining"] = json!(50);
        assert!(!capture(&link, json!({"claude":"chosen"})).confirms(&blocked));
    }

    #[test]
    fn identity_requires_a_known_user_and_never_persists_private_cli_fields() {
        let mut link = json!({"loggedIn":true,"account":{"workspace":"example-org"},"defaultModel":{"id":"sonnet"},
            "quota":[{"windowId":"week","scope":"","remaining":0}]});
        let read =
            |v: &Value| Evidence::capture("claude", "default", &Value::Null, v, 60_000).unwrap();
        identify(&mut link["account"], &Value::Null, &json!("org-id"));
        assert!(!read(&link).identified());
        identify(&mut link["account"], &json!("account-id"), &json!("org-id"));
        let prior = read(&link);
        assert!(prior.identified());
        let mut run = json!({});
        prior.store(&mut run, "claude");
        assert!(!run.to_string().contains("account-id"));
        assert!(!run.to_string().contains("example-org"));
        assert!(super::super::limited(&run, "claude"));
        run["quotaEvidence"]["claude"]["expiresAt"] = json!(automation::clock());
        assert!(!super::super::limited(&run, "claude"));
        link["account"]["plan"] = json!("new plan");
        assert!(read(&link).confirms(&prior));
        link["defaultModel"]["id"] = json!("opus");
        assert!(!read(&link).confirms(&prior));
        link["defaultModel"]["id"] = json!("sonnet");
        identify(&mut link["account"], &json!("other-user"), &json!("org-id"));
        assert!(!read(&link).confirms(&prior));
        link["loggedIn"] = json!(false);
        assert!(Evidence::capture("claude", "default", &Value::Null, &link, 60_000).is_none());
        link["loggedIn"] = json!(true);
        link["connectionIssue"] = json!("cli-start");
        assert!(Evidence::capture("claude", "default", &Value::Null, &link, 60_000).is_none());
    }
}
