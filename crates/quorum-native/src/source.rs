//! Local, read-only project browser. Enumerate the index and then validate
//! exact membership again on each read. Never interpret a user path as a glob.
use crate::{Result, isolation, tools::git_bytes, undo};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
mod credentials;
#[cfg(test)]
pub(crate) use credentials::tests::measured;
pub(crate) use credentials::{
    HIDDEN, contains_credential, contains_key, hands_over_secret, hide_credentials, hide_values,
};

const DENIED: &str = "SOURCE_UNAVAILABLE";
const MAX_PATHS: usize = 10_000;
const MAX_LIST: u64 = 4 * 1024 * 1024;
const MAX_TEXT: u64 = 512 * 1024;

pub(crate) fn allowed(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 4096
        && !name.contains('\\')
        && isolation::safe(name)
        && !matches!(
            name.rsplit('/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "id_dsa"
                | "id_xmss"
                | "id_ecdsa_sk"
                | "id_ed25519_sk"
                | "service-account.json"
                | "serviceaccount.json"
                | "secrets"
                | "netrc"
        )
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase()
}

/// Templates such as .env.example document the variables and hold no values.
fn template(name: &str) -> bool {
    name.split(['.', '-', '_']).any(|part| {
        matches!(
            part,
            "example" | "sample" | "template" | "dist" | "defaults"
        )
    })
}

/// Files from which programs read their secret settings.
pub(crate) fn environment_file(path: &str) -> bool {
    let name = file_name(path);
    let mut starts = [".env.", ".env-", ".env_"].iter();
    let begins = starts.any(|start| name.starts_with(start));
    (name == ".envrc" || begins || name.ends_with(".env")) && !template(&name)
}

/// Files that hold real keys or passwords, judged by name alone.
pub(crate) fn secret(path: &str) -> bool {
    let name = file_name(path);
    let firebase = name.contains("firebase-adminsdk") && name.ends_with(".json");
    if environment_file(&name) || firebase || name.contains(".tfvars") && !template(&name) {
        return true;
    }
    matches!(
        name.as_str(),
        ".netrc"
            | "netrc"
            | ".npmrc"
            | ".pypirc"
            | ".pgpass"
            | ".git-credentials"
            | "credentials"
            | "credentials.json"
            | "secrets.json"
            | "secrets.yml"
            | "secrets.yaml"
            | "auth.json"
            | "token.json"
            | "service-account.json"
            | "serviceaccount.json"
            | "id_rsa"
            | "id_dsa"
            | "id_xmss"
            | "id_ecdsa"
            | "id_ecdsa_sk"
            | "id_ed25519"
            | "id_ed25519_sk"
    ) || [
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".jks",
        ".keystore",
        ".kdbx",
        ".mobileprovision",
        ".tfstate",
        ".tfstate.backup",
        ".tfplan",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

#[test]
fn templates_of_secret_files_stay_readable() {
    for path in [
        ".env",
        "app/.env.local",
        ".env.production",
        ".env.development.local",
        ".envrc",
        ".env-prod",
        ".env_prod",
        "prod.env",
        "shop-firebase-adminsdk-1a2b.json",
        "certs/server.pem",
        "infra/dev.tfvars",
        "terraform.tfstate",
        "home/.aws/credentials",
        "id_ed25519",
    ] {
        assert!(secret(path), "{path}");
    }
    for path in [
        ".env.example",
        ".env.local.example",
        ".env.sample",
        ".env-example",
        "example.env",
        "infra/example.tfvars",
        "src/password.rs",
        "tests/token.test.mjs",
        "docs/secrets.md",
        "keys.md",
    ] {
        assert!(!secret(path), "{path}");
    }
}

pub(crate) fn regular(record: &[u8]) -> Option<&str> {
    let (info, name) = std::str::from_utf8(record).ok()?.split_once('\t')?;
    if !(info.starts_with("100644 ") || info.starts_with("100755 "))
        || !info.ends_with(" 0")
        || !allowed(name)
    {
        return None;
    }
    Some(name)
}

pub async fn files(project: &Path) -> Result<Value> {
    let (bytes, mut truncated) =
        git_bytes(project, &["ls-files", "--stage", "-z", "--", "."], MAX_LIST).await?;
    let mut paths = Vec::new();
    for record in bytes.split_inclusive(|b| *b == 0) {
        if let Some(name) = record.strip_suffix(&[0]).and_then(regular) {
            if paths.len() == MAX_PATHS {
                truncated = true;
                break;
            }
            paths.push(name);
        }
    }
    Ok(json!({"paths":paths,"truncated":truncated}))
}

pub async fn file(project: PathBuf, body: Value) -> Result<Value> {
    let name = body["path"].as_str().filter(|p| allowed(p)).ok_or(DENIED)?;
    let (entry, truncated) = git_bytes(
        &project,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--",
            name,
        ],
        8192,
    )
    .await?;
    if truncated || entry.strip_suffix(&[0]).and_then(regular) != Some(name) {
        return Err(DENIED);
    }
    let path = name.to_owned();
    let text = tokio::task::spawn_blocking(move || undo::read_text(&project, &path, MAX_TEXT))
        .await
        .map_err(|_| DENIED)?
        .map_err(|_| DENIED)?;
    Ok(json!({"text":text}))
}

pub async fn branch(project: &Path) -> Result<Value> {
    let (bytes, truncated) = git_bytes(
        project,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        4096,
    )
    .await?;
    if truncated {
        return Err("GIT");
    }
    Ok(json!({"branch":String::from_utf8_lossy(&bytes).trim()}))
}
