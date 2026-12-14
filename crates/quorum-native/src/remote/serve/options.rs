//! Explicitly named origins. The routing target is never caller-controlled.
//! A named Cloudflare connector reads its secret from the private helper pipe.
use super::Provider;
use crate::{Result, remote::storage::Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const SETTINGS: &str = "remote-cloudflare.json";
pub(super) const FIXED_PORT: u16 = 4388;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    project: String,
    options: Options,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::remote) struct Options {
    pub(in crate::remote) host: String,
    pub(super) token: String,
    // Only this interactive start may install. Never persist, restore or
    // forward installation consent to a tunnel subprocess.
    #[serde(skip)]
    pub(super) install: bool,
}

pub(super) fn hostname(url: &str) -> Result<String> {
    let url = url.strip_suffix('/').unwrap_or(url);
    let host = url.strip_prefix("https://").ok_or("REMOTE_URL")?;
    if host.matches(':').count() > 1 {
        return Err("REMOTE_URL");
    }
    let host = host
        .strip_suffix(":443")
        .unwrap_or(host)
        .to_ascii_lowercase();
    let domain = host
        .split_once(':')
        .map_or(Ok(host.as_str()), |(domain, port)| {
            if !port.is_empty()
                && port.bytes().all(|c| c.is_ascii_digit())
                && !port.starts_with('0')
                && port.parse::<u16>().is_ok()
            {
                Ok(domain)
            } else {
                Err("REMOTE_URL")
            }
        })?;
    if host.len() > 253
        || !domain.contains('.')
        || domain.ends_with(".localhost")
        || !domain
            .rsplit('.')
            .next()
            .is_some_and(|s| s.bytes().any(|c| c.is_ascii_alphabetic()))
        || domain.split('.').any(|s| {
            s.is_empty()
                || s.len() > 63
                || s.starts_with('-')
                || s.ends_with('-')
                || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return Err("REMOTE_URL");
    }
    Ok(host)
}

impl Options {
    pub(in crate::remote) fn saved(store: &Store) -> Result<Self> {
        let Some(saved) = store.read::<Saved>(SETTINGS)? else {
            return Ok(Self::default());
        };
        if saved.project != store.project {
            return Err("REMOTE_CONFIG");
        }
        saved.options.validate(Provider::Cloudflared)?;
        Ok(saved.options)
    }
    pub(in crate::remote) fn save(&self, store: &Store) -> Result<()> {
        store.write(
            SETTINGS,
            &serde_json::json!({"project":store.project,"options":self}),
        )
    }
    pub(in crate::remote) fn parse(provider: Provider, v: &Value, saved: &Self) -> Result<Self> {
        let field = |key: &str| match v.get(key) {
            None => Ok(""),
            Some(value) => value.as_str().ok_or("INVALID_INPUT"),
        };
        let url = field("customUrl")?.trim();
        let token = field("tunnelToken")?.trim();
        let host = if url.is_empty() {
            String::new()
        } else {
            hostname(url)?
        };
        let mut options = Self {
            host,
            token: token.into(),
            install: provider == Provider::Cloudflared
                && v["confirmed"] == true
                && v["publicConfirmed"] == true
                && v["installCloudflared"] == true,
        };
        if provider == Provider::Cloudflared
            && !options.host.is_empty()
            && token.is_empty()
            && saved.host == options.host
            && v["clearTunnelToken"] != true
        {
            options.token = saved.token.clone();
        }
        if v["clearTunnelToken"] == true
            && (provider != Provider::Cloudflared || !options.host.is_empty() || !token.is_empty())
        {
            return Err("REMOTE_TOKEN");
        }
        options.validate(provider)?;
        Ok(options)
    }
    pub(super) fn validate(&self, provider: Provider) -> Result<()> {
        if !self.host.is_empty() && hostname(&format!("https://{}", self.host))? != self.host {
            return Err("REMOTE_URL");
        }
        if !self.token.is_empty()
            && (provider != Provider::Cloudflared
                || !(20..=8192).contains(&self.token.len())
                || !self
                    .token
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_+/=".contains(&c)))
        {
            return Err("REMOTE_TOKEN");
        }
        match provider {
            Provider::Custom if self.host.is_empty() => Err("REMOTE_URL"),
            Provider::Cloudflared if self.token.is_empty() != self.host.is_empty() => {
                Err("REMOTE_TOKEN")
            }
            Provider::Tailscale if !self.host.is_empty() => Err("REMOTE_URL"),
            Provider::Ngrok if self.host.contains(':') => Err("REMOTE_URL"),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn require_exact_https_origin_and_explicitly_matching_saved_token() {
        for url in [
            "http://a.org",
            "https://127.0.0.1:4387",
            "https://example.com/foo",
            "https://example.com?secret",
            "https://a.org@b.org",
            "https://a.org#x",
            "https://a.org:0",
            "https://a.org:65536",
            "https://a.org:443:443",
        ] {
            assert!(hostname(url).is_err(), "{url}");
        }
        assert_eq!(hostname("https://A.Example:443/").unwrap(), "a.example");
        let saved = Options {
            install: false,
            host: "a.example".into(),
            token: "abcd".repeat(6),
        };
        let parse = |v: Value| Options::parse(Provider::Cloudflared, &v, &saved);
        assert!(parse(json!({"customUrl":"https://a.example"})).is_ok());
        assert!(parse(json!({"customUrl":"https://b.example"})).is_err());
        assert!(parse(json!({"customUrl":"https://a.example","clearTunnelToken":true})).is_err());
        assert!(parse(json!({"tunnelToken":saved.token})).is_err());
        assert!(
            parse(json!({"clearTunnelToken":true}))
                .unwrap()
                .token
                .is_empty()
        );
    }

    #[test]
    fn saved_token_never_transfers_to_another_project_or_unsafe_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::fixture(dir.path());
        let fixed = Options {
            install: true,
            host: "a.example".into(),
            token: "unit".repeat(7),
        };
        fixed.save(&store).unwrap();
        assert!(!Options::saved(&store).unwrap().install);
        assert!(!serde_json::to_string(&fixed).unwrap().contains("install"));
        assert_eq!(Options::saved(&store).unwrap().host, "a.example");
        let file = dir.path().join(SETTINGS);
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        store.project.push('x');
        assert!(Options::saved(&store).is_err());
        store.project.pop();
        let alias = dir.path().join("link");
        std::fs::hard_link(&file, &alias).unwrap();
        assert!(Options::saved(&store).is_err());
        std::fs::remove_file(&alias).unwrap();
        Options::default().save(&store).unwrap();
        assert!(
            !std::fs::read_to_string(file)
                .unwrap()
                .contains(&fixed.token)
        );
    }
}
