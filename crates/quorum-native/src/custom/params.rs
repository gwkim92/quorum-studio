//! Credentials belong to the reviewed server only. Mask all values, even if
//! the key does not resemble a password or other known secret.
use crate::Result;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

pub(crate) type Pairs = BTreeMap<String, String>;
pub(crate) const MASK: &str = "••••••••";
pub(crate) fn read(spec: &Value, network: bool) -> Result<Pairs> {
    let (field, other) = if network {
        ("headers", "env")
    } else {
        ("env", "headers")
    };
    if spec
        .get(other)
        .is_some_and(|v| !v.as_object().is_some_and(|m| m.is_empty()))
    {
        return Err("CUSTOM_INPUT");
    }
    let Some(raw) = spec.get(field) else {
        return Ok(Pairs::new());
    };
    let pairs = serde_json::from_value(raw.clone()).map_err(|_| "CUSTOM_INPUT")?;
    validate(&pairs, network)?;
    Ok(pairs)
}
pub(super) fn validate(pairs: &Pairs, network: bool) -> Result<()> {
    if pairs.len() > if network { 20 } else { 30 } {
        return Err("CUSTOM_PAIRS");
    }
    let mut names = HashSet::new();
    for (k, v) in pairs {
        let upper = k.to_ascii_uppercase();
        if !k.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            || k.len() > 96
            || !k
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || network && b == b'-')
            || !names.insert(upper.clone())
            || v.len() > 4096
            || v.contains("${")
            || v.chars().any(char::is_control)
        {
            return Err("CUSTOM_PAIRS");
        }
        if network {
            if !v.is_ascii() && v != MASK
                || matches!(
                    upper.as_str(),
                    "HOST"
                        | "CONTENT-LENGTH"
                        | "TRANSFER-ENCODING"
                        | "CONNECTION"
                        | "EXPECT"
                        | "UPGRADE"
                        | "PROXY-AUTHORIZATION"
                        | "CONTENT-TYPE"
                        | "ACCEPT"
                        | "MCP-SESSION-ID"
                        | "MCP-PROTOCOL-VERSION"
                        | "ORIGIN"
                        | "TE"
                        | "TRAILER"
                )
            {
                return Err("CUSTOM_PAIRS");
            }
        } else if matches!(
            upper.as_str(),
            "PATH"
                | "HOME"
                | "USER"
                | "SHELL"
                | "TMPDIR"
                | "ENV"
                | "BASH_ENV"
                | "ZDOTDIR"
                | "IFS"
                | "UNITY_PROJECT_PATH"
                | "RUBYOPT"
                | "RUBYLIB"
                | "JAVA_TOOL_OPTIONS"
                | "NODE_OPTIONS"
                | "NODE_PATH"
                | "GIT_SSH_COMMAND"
        ) || [
            "LD_",
            "DYLD_",
            "PYTHON",
            "PERL",
            "QUORUM_",
            "HABLYU_",
            "GIT_CONFIG_",
        ]
        .iter()
        .any(|s| upper.starts_with(s))
        {
            return Err("CUSTOM_PAIRS");
        }
    }
    Ok(())
}

pub(super) fn masked(pairs: &Pairs) -> Value {
    json!(pairs.keys().map(|k| (k, MASK)).collect::<BTreeMap<_, _>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserved_process_settings_and_headers_are_rejected() {
        for k in [
            "NODE_OPTIONS",
            "PATH",
            "DYLD_INSERT_LIBRARIES",
            "UNITY_PROJECT_PATH",
            "QUORUM_DATA_DIR",
        ] {
            assert!(read(&json!({"env":{(k):"a"}}), false).is_err());
        }
        for k in [
            "Host",
            "content-length",
            "Transfer-Encoding",
            "Mcp-Session-Id",
            "Content-Type",
        ] {
            assert!(read(&json!({"headers":{(k):"a"}}), true).is_err());
        }
        let good = read(&json!({"headers":{"Authorization":"Bearer private"}}), true).unwrap();
        assert!(!masked(&good).to_string().contains("private"));
        assert!(
            read(
                &json!({"headers":{"Authorization":"injected\nheader"}}),
                true
            )
            .is_err()
        );
    }
}
