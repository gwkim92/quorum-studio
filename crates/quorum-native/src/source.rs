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

/// Templates such as .env.example document the settings and hold no values.
/// The word stands at the end or right before the kind of the file. Whatever
/// follows makes it a copy that somebody could have filled in.
fn template(name: &str) -> bool {
    let name = name.strip_suffix(".json").unwrap_or(name);
    let kinds = [".env", ".tfvars"].iter();
    let before = kinds.filter_map(|kind| name.strip_suffix(kind)).next();
    let name = before.filter(|before| !before.is_empty()).unwrap_or(name);
    matches!(
        name.rsplit(['.', '-', '_']).next(),
        Some("defaults" | "dist" | "example" | "sample" | "schema" | "template")
    )
}

/// The name itself, and the ones that it could be a copy of: `.npmrc~`,
/// `id_rsa.old`, `credentials (1).json` and `server.pem2`.
fn originals(name: &str) -> [String; 3] {
    let mut parts: Vec<String> = Vec::new();
    for sign in name.chars() {
        match parts.last_mut() {
            Some(part) if !".-_ (~#".contains(sign) => part.push(sign),
            _ => parts.push(sign.to_string()),
        }
    }
    let is_mark = |part: &String| {
        let word = part.trim_matches([' ', '(', ')', '-', '.', '_', '~', '#']);
        word.chars().all(|c| c.is_ascii_digit())
            || matches!(
                word,
                "backup"
                    | "bak"
                    | "copy"
                    | "local"
                    | "new"
                    | "old"
                    | "orig"
                    | "original"
                    | "prev"
                    | "save"
                    | "saved"
                    | "swp"
                    | "temp"
                    | "tmp"
            )
    };
    let first = parts.first().cloned().unwrap_or_default();
    let rest: Vec<_> = parts
        .drain(..)
        .skip(1)
        .filter(|part| !is_mark(part))
        .collect();
    let kept = [&[first][..], &rest].concat();
    let numbered = |part: &String| {
        part.trim_end_matches(|c: char| c.is_ascii_digit())
            .to_owned()
    };
    let plain = kept.iter().map(numbered).collect();
    [name.to_owned(), kept.concat(), plain]
}

/// Files from which programs read their secret settings.
pub(crate) fn environment_file(path: &str) -> bool {
    let name = file_name(path);
    let begins = name.starts_with(".env") || name.starts_with(".dev.vars");
    let ends = || originals(&name).iter().any(|name| name.ends_with(".env"));
    (begins || ends()) && !template(&name)
}

/// Files that hold real keys or passwords, judged by name alone.
pub(crate) fn secret(path: &str) -> bool {
    let name = file_name(path);
    let firebase = name.contains("firebase-adminsdk") && name.ends_with(".json");
    if environment_file(&name) || firebase || name.contains(".tfvars") && !template(&name) {
        return true;
    }
    originals(&name).iter().any(|name| holds_keys(name))
}

fn holds_keys(name: &str) -> bool {
    // `.vault_pass` and `vault-password.txt`
    let letters = name.strip_suffix(".txt").unwrap_or(name);
    let letters = letters.replace(['.', '-', '_', ' '], "");
    let letters = letters.strip_prefix("ansible").unwrap_or(&letters);
    if matches!(letters, "vaultpass" | "vaultpassword") {
        return true;
    }
    matches!(
        name,
        ".htpasswd"
            | ".netrc"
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
        ".p8",
        ".pfx",
        ".ppk",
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
        // Copies hold the same values, whatever they were made of.
        ".env~",
        "#.env#",
        ".env.swp",
        ".env1",
        ".env.2",
        ".env.bak",
        ".env copy",
        ".envrc~",
        ".env.example~",
        ".env.example.local",
        ".env.sample.bak",
        ".env.sample1",
        "prod.env~",
        "prod.env.old",
        "prod.env2",
        "example.env.local",
        ".npmrc~",
        ".netrc.bak",
        "id_rsa.old",
        "id_ed25519.1",
        "server.pem~",
        "server.key.bak",
        "credentials (1).json",
        "credentials copy.json",
        "service-account-2.json",
        "auth.json.orig",
        "secrets.bak.yml",
        "dev.tfvars.bak",
        "example.tfvars.bak",
        ".vault-password",
        ".vault_pass",
        "ansible/vault-password.txt",
        ".dev.vars",
        ".dev.vars.local",
    ] {
        assert!(secret(path), "{path}");
    }
    for path in [
        ".env.example",
        ".env.local.example",
        ".env.sample",
        ".env-example",
        ".env_example",
        ".env.template",
        ".env.dist",
        ".env.staging.example",
        ".envrc.example",
        ".dev.vars.example",
        "example.env",
        "docker.example.env",
        "infra/example.tfvars",
        "infra/dev.example.tfvars.json",
        "infra/terraform.tfvars.example",
        "id_ed25519.pub",
        "server.pem.md",
        "credentials.example.json",
        "scripts/vault-password.sh",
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
