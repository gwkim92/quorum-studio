//! Owner-issued terminal grants. An imported browser database cannot authorize
//! a CLI, and the terminal secret is never passed to a child or a URL.
use crate::Result;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use nix::fcntl::{Flock, FlockArg};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{IsTerminal, Read},
    os::unix::fs::MetadataExt,
    path::Path,
};
use time::OffsetDateTime;
use uuid::Uuid;

const TTL: i64 = 86400;
const STORE: &str = "local-cli.json";

fn table(dir: &Path) -> Result<Value> {
    let path = dir.join(STORE);
    let err = "CLI_GRANTS";
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json!({"version":1,"tokens":[]}));
        }
        Ok(m)
            if m.is_file()
                && m.nlink() == 1
                && m.mode() & 0o077 == 0
                && m.uid() == dir.metadata().map_err(|_| err)?.uid() => {}
        _ => return Err(err),
    }
    let data: Value =
        serde_json::from_str(&quorum_files::read_bounded(&path, 8192)?).map_err(|_| err)?;
    if data["version"] != 1 || data["tokens"].as_array().is_none_or(|rows| rows.len() > 5) {
        return Err(err);
    }
    Ok(data)
}
fn valid(row: &Value, now: i64) -> bool {
    row["issued"]
        .as_i64()
        .is_some_and(|start| now >= start && now.saturating_sub(start) < TTL)
}
pub(super) fn verifier(dir: &Path, id: &str) -> Option<String> {
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let data = table(dir).ok()?;
    let mut rows = data["tokens"].as_array()?.iter().filter(|t| t["id"] == id);
    let row = rows.next()?;
    if rows.next().is_some() || !valid(row, now) {
        return None;
    }
    let digest = row["tokenHash"].as_str()?;
    (digest.len() == 64 && digest.bytes().all(|v| v.is_ascii_hexdigit())).then(|| digest.to_owned())
}

fn independent(text: &str, mut current: u32, server: u32) -> bool {
    let parents: HashMap<u32, u32> = text
        .lines()
        .filter_map(|line| {
            let mut values = line.split_whitespace();
            Some((values.next()?.parse().ok()?, values.next()?.parse().ok()?))
        })
        .collect();
    if server <= 1 || server == current || !parents.contains_key(&server) {
        return false;
    }
    for _ in 0..128 {
        let Some(&next) = parents.get(&current) else {
            return false;
        };
        if next == server || next == 0 {
            return false;
        }
        if next == 1 {
            return true;
        }
        current = next;
    }
    false
}

fn issue(dir: &Path, now: i64) -> Result<String> {
    let _lock = Flock::lock(
        File::open(dir).map_err(|_| "HOST_DIR")?,
        FlockArg::LockExclusiveNonblock,
    )
    .map_err(|_| "IN_USE")?;
    let mut data = table(dir)?;
    let rows = data["tokens"].as_array_mut().ok_or("CLI_GRANTS")?;
    rows.retain(|t| valid(t, now));
    let id = Uuid::new_v4();
    let mut bytes = [0u8; 32];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "CLI_RANDOM")?;
    let secret = URL_SAFE_NO_PAD.encode(bytes);
    rows.push(json!({"id":id.to_string(),"issued":now,"tokenHash":format!("{:x}",Sha256::digest(secret.as_bytes()))}));
    rows.drain(..rows.len().saturating_sub(5));
    quorum_files::write(&dir.join(STORE), &data.to_string())?;
    Ok(format!("qc1.{id}.{secret}"))
}

pub(super) fn mint(dir: &Path) -> Result<()> {
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err("TERMINAL_REQUIRED");
    }
    let (dir, _) = crate::installed::private_config(dir)?;
    let pid = quorum_files::read_bounded(&dir.join("host.pid"), 32)?
        .trim()
        .parse::<u32>()
        .map_err(|_| "HOST_PID")?;
    let ps = std::process::Command::new("/bin/ps")
        .args(["-A", "-o", "pid=,ppid="])
        .env_clear()
        .output()
        .map_err(|_| "TERMINAL_REQUIRED")?;
    if !ps.status.success()
        || !independent(
            &String::from_utf8_lossy(&ps.stdout),
            std::process::id(),
            pid,
        )
    {
        return Err("TERMINAL_REQUIRED");
    }
    println!(
        "{}",
        issue(&dir, OffsetDateTime::now_utc().unix_timestamp())?
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_children_loops_and_unobservable_ancestry() {
        let rows = "9 1\n8 7\n7 6\n6 1\n5 4\n4 5\n3 2";
        assert!(independent(rows, 8, 9));
        assert!(!independent(rows, 8, 10));
        assert!(!independent(rows, 8, 6));
        assert!(!independent(rows, 5, 6));
        assert!(!independent(rows, 3, 6));
    }
    #[test]
    fn terminal_verifiers_are_separate_capped_and_expire() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let browser = root.join("local-auth.json");
        let first = issue(root, now).unwrap();
        let stored = table(root).unwrap();
        assert!(
            !stored
                .to_string()
                .contains(first.split('.').next_back().unwrap())
        );
        assert!(crate::installed_auth::authorized(&browser, &first));
        assert!(!crate::installed_auth::authorized(
            &browser,
            &first.replace("qc1.", "qa1.")
        ));
        assert!(!valid(&stored["tokens"][0], now + TTL));
        for _ in 0..5 {
            issue(root, now).unwrap();
        }
        assert_eq!(table(root).unwrap()["tokens"].as_array().unwrap().len(), 5);
        assert!(!crate::installed_auth::authorized(&browser, &first));
    }
}
