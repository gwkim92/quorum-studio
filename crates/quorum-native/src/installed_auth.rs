//! Read-only migration bridge for a trusted copy of the installed browser
//! device list. Owner-issued terminal grants use a separate private file.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;
use subtle::ConstantTimeEq;

pub(crate) fn authorized(file: &Path, header: &str) -> bool {
    let cli = header.starts_with("qc1.");
    let Some((id, secret)) = header
        .strip_prefix(if cli { "qc1." } else { "qa1." })
        .and_then(|s| s.split_once('.'))
    else {
        return false;
    };
    if id.len() != 36
        || !uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id)
        || secret.len() != 43
        || !secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return false;
    }
    let Some(stored) = (if cli {
        file.parent()
            .and_then(|dir| crate::installed_cli::verifier(dir, id))
    } else {
        browser_hash(file, id)
    }) else {
        return false;
    };
    // lib/local-auth.js hashes the base64url text itself, not decoded bytes.
    let actual = format!("{:x}", Sha256::digest(secret.as_bytes()));
    bool::from(
        actual
            .as_bytes()
            .ct_eq(stored.to_ascii_lowercase().as_bytes()),
    )
}

fn browser_hash(file: &Path, id: &str) -> Option<String> {
    let data = quorum_files::read_bounded(file, 64 * 1024).ok()?;
    let state: Value = serde_json::from_str(&data).ok()?;
    let devices = state["devices"]
        .as_array()
        .filter(|_| state["version"] == 1)?;
    let mut matches = devices.iter().filter(|d| d["id"] == id);
    let device = matches.next()?;
    if matches.next().is_some() || device["kind"] != "browser" {
        return None;
    }
    let hash = device["tokenHash"].as_str()?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

// A process-specific, read-only pass for EventSource and embedded media.
// Hash fixed-size fields only. No bearer is retained by the host. Re-reading
// the verifier also revokes existing streams after device deletion.
pub(crate) fn ticket(file: &Path, key: &str, id: &str) -> Option<String> {
    if id.len() != 36 || !uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
        return None;
    }
    let verifier =
        browser_hash(file, id).or_else(|| crate::installed_cli::verifier(file.parent()?, id))?;
    let digest = Sha256::new()
        .chain_update(b"quorum/read/v1")
        .chain_update(key)
        .chain_update(id)
        .chain_update(verifier)
        .finalize();
    Some(format!("qr1.{id}.{digest:x}"))
}
pub(crate) fn readable(file: &Path, key: &str, pass: &str) -> bool {
    let Some(id) = pass
        .strip_prefix("qr1.")
        .and_then(|v| v.split_once('.'))
        .map(|v| v.0)
    else {
        return false;
    };
    ticket(file, key, id).is_some_and(|v| bool::from(v.as_bytes().ct_eq(pass.as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, os::unix::fs::symlink};

    const ID: &str = "77300822-2665-4c9e-98c7-393dcc4aec7c";

    fn fixture() -> (String, Value) {
        let secret = format!("{}-_A", "x".repeat(40));
        let hash = format!("{:x}", Sha256::digest(secret.as_bytes()));
        let state = json!({"version":1, "devices":[
            {"id":ID, "kind":"browser", "tokenHash":hash, "ticketHash":"ignored"}
        ]});
        (format!("qa1.{ID}.{secret}"), state)
    }

    #[test]
    fn legacy_browser_only_and_revocation() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("local-auth.json");
        let (token, mut state) = fixture();
        fs::write(&file, state.to_string()).unwrap();
        assert!(authorized(&file, &token));
        assert!(!authorized(&file, &token.replace('x', "y")));
        assert!(!authorized(&file, &token.replace("qa1.", "qt1.")));
        assert!(!authorized(&file, &token.replace(ID, &ID.to_uppercase())));
        assert!(!authorized(&file, &format!("{token}A")));
        for kind in ["cli", "env", "remote"] {
            state["devices"][0]["kind"] = json!(kind);
            fs::write(&file, state.to_string()).unwrap();
            assert!(!authorized(&file, &token));
        }
        state["devices"] = json!([]);
        fs::write(&file, state.to_string()).unwrap();
        assert!(!authorized(&file, &token));
    }

    #[test]
    fn reject_untrusted_or_ambiguous_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("local-auth.json");
        let (token, state) = fixture();
        let device = &state["devices"][0];
        assert!(!authorized(&file, &token));
        for bad in [
            json!({"version":1,"tokens":[device]}),
            json!({"version":1,"devices":[device,device]}),
            json!({"version":2,"devices":[device]}),
            json!({"version":1,"devices":[{"id":ID,"kind":"browser","ticketHash":device["tokenHash"]}]}),
        ] {
            fs::write(&file, bad.to_string()).unwrap();
            assert!(!authorized(&file, &token));
        }
        fs::write(&file, state.to_string()).unwrap();
        let alias = tmp.path().join("alias");
        symlink(&file, &alias).unwrap();
        assert!(!authorized(&alias, &token));
    }
}
