//! Fixed-port PWA host. Keep browser verification and project
//! grants outside imported session files. Never scan the old installation.
mod bootstrap;
use crate::{
    Result,
    projects::{Projects, Selection, folder_key},
};
use serde::Deserialize;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    #[serde(default = "default_port")]
    port: u16,
    projects: Vec<Grant>,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    root: PathBuf,
    edits: bool,
}
fn default_port() -> u16 {
    4387
}
static SETTINGS_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static ACTIVE_PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
pub(crate) fn active_port() -> Option<u16> {
    ACTIVE_PORT.get().copied()
}
pub(crate) fn settings_for(home: &Path) -> PathBuf {
    SETTINGS_ROOT
        .get()
        .cloned()
        .unwrap_or_else(|| home.join(".quorum-native"))
}
pub(crate) fn settings_root() -> Result<PathBuf> {
    Ok(settings_for(&crate::tools::home()?))
}
pub struct Host {
    pub binary_version: String,
    pub(crate) events: std::sync::Arc<std::sync::Mutex<crate::studio::classic::events::Journal>>,
    pub port: u16,
    pub browsers: PathBuf,
    pub started: String,
    pub version: String,
}
pub(super) fn private_config(dir: &Path) -> Result<(PathBuf, Config)> {
    let info = dir.symlink_metadata().map_err(|_| "HOST_DIR")?;
    if !info.is_dir() || info.mode() & 0o077 != 0 {
        return Err("HOST_DIR");
    }
    let dir = dir.canonicalize().map_err(|_| "HOST_DIR")?;
    let config: Config =
        serde_json::from_str(&quorum_files::read_bounded(&dir.join("host.json"), 65536)?)
            .map_err(|_| "HOST_CONFIG")?;
    if config.projects.is_empty() || (0 < config.port && config.port < 1024) {
        return Err("HOST_CONFIG");
    }
    Ok((dir, config))
}
#[cfg(target_os = "macos")]
pub(crate) fn add_grant(dir: &Path, root: &Path, edits: bool) -> Result<()> {
    use nix::fcntl::{Flock, FlockArg};
    let _lock = Flock::lock(
        std::fs::File::open(dir).map_err(|_| "HOST_DIR")?,
        FlockArg::LockExclusiveNonblock,
    )
    .map_err(|_| "BUSY")?;
    let (dir, mut config) = private_config(dir)?;
    if root.canonicalize().map_err(|_| "PROJECT")? != root
        || root.starts_with(&dir)
        || dir.starts_with(root)
        || config
            .projects
            .iter()
            .any(|g| g.root.starts_with(root) || root.starts_with(&g.root))
    {
        return Err("PROJECT_OVERLAP");
    }
    config.projects.push(Grant {
        root: root.to_owned(),
        edits,
    });
    let text = serde_json::to_string(&config).map_err(|_| "HOST_CONFIG")?;
    if text.len() > 65536 {
        return Err("HOST_CONFIG");
    }
    quorum_files::write(&dir.join("host.json"), &text)
}

fn trusted_devices(browsers: &Path, enrollment: bool) -> Result<serde_json::Value> {
    let devices: serde_json::Value =
        serde_json::from_str(&quorum_files::read_bounded(browsers, 65536)?)
            .map_err(|_| "HOST_AUTH")?;
    if enrollment && devices == bootstrap::pending() {
        bootstrap::validate_pending(browsers.parent().ok_or("HOST_AUTH")?)?;
        return Ok(devices);
    }
    if devices["version"] != 1
        || devices["devices"]
            .as_array()
            .is_none_or(|d| !d.iter().any(|v| v["kind"] == "browser"))
    {
        return Err("HOST_AUTH");
    }
    Ok(devices)
}

// The shared client uses this value to distinguish a restart from a new
// executable and to avoid reloading over a draft.
fn executable_version() -> String {
    use sha2::{Digest, Sha256};
    let base = concat!("quorum-native-", env!("CARGO_PKG_VERSION"));
    let Ok(mut file) = std::env::current_exe().and_then(std::fs::File::open) else {
        return base.to_owned();
    };
    let mut sum = Sha256::new();
    if std::io::copy(&mut file, &mut sum).is_err() {
        return base.to_owned();
    }
    format!("{base}+{}", &format!("{:x}", sum.finalize())[..12])
}
pub async fn start(dir: &Path, import: Option<&Path>, implicit: bool) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let enrollment = implicit && import.is_none();
    let port = bootstrap::port_override()?;
    if enrollment {
        bootstrap::prepare(dir, port.unwrap_or_else(default_port))?;
    }
    let (dir, mut config) = private_config(dir)?;
    config.port = port.unwrap_or(config.port);
    SETTINGS_ROOT.set(dir.clone()).map_err(|_| "HOST_CONFIG")?;
    ACTIVE_PORT.set(config.port).map_err(|_| "HOST_CONFIG")?;
    let browsers = dir.join("local-auth.json");
    trusted_devices(&browsers, enrollment)?;
    let data = dir.join("projects");
    if import.is_some() && !data.try_exists().map_err(|_| "DATA_DIR")? {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&data)
            .map_err(|_| "DATA_DIR")?;
    }
    if !data.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("DATA_DIR");
    }
    let projects = Projects::installed();
    let mut selections = Vec::new();
    for grant in config.projects {
        let root = grant.root.canonicalize().map_err(|_| "PROJECT")?;
        if root != grant.root
            || !root.is_dir()
            || root.starts_with(&dir)
            || dir.starts_with(&root)
            || selections
                .iter()
                .any(|p: &Selection| p.root.starts_with(&root) || root.starts_with(&p.root))
        {
            return Err("PROJECT_OVERLAP");
        }
        let store = data.join(folder_key(&root));
        // A missing disk or stale config must never silently start an empty store.
        if import.is_some() && !store.try_exists().map_err(|_| "DATA_DIR")? {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&store)
                .map_err(|_| "DATA_DIR")?;
        }
        if !store.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("MISSING_STORE");
        }
        if import.is_none() {
            match store.join("native-rooms.json").symlink_metadata() {
                Ok(m) if m.is_file() => (),
                Err(e)
                    if e.kind() == std::io::ErrorKind::NotFound
                        && crate::storage::recoverable(&store, &root) => {}
                _ => return Err("MISSING_STORE"),
            }
        }
        selections.push(Selection {
            root,
            data: store,
            edits: grant.edits,
            import: None,
        });
    }
    if let Some(path) = import {
        crate::storage::prepare_import(path, &mut selections)?;
    }
    let _group = crate::storage::register_host(&dir, &selections)?;
    for selection in selections {
        projects.add(selection)?;
    }
    crate::studio::classic::rooms::recover_moves(&projects)?;
    let started = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| "TIME")?;
    crate::web::serve_host(
        projects,
        Host {
            events: Default::default(),
            port: config.port,
            browsers,
            started,
            version: env!("QUORUM_ASSET_VERSION").into(),
            binary_version: executable_version(),
        },
    )
    .await
}

// Separate, interactive owner command. The browser dialog uses the same verifier format.
// The pasted request contains the public verifier, never the browser secret.
pub fn trust_browser(dir: &Path) -> Result<()> {
    use std::io::{self, BufRead, IsTerminal, Read};
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err("TERMINAL_REQUIRED");
    }
    let (dir, config) = private_config(dir)?;
    eprintln!("이 브라우저에서 모든 등록 프로젝트에 접근할 수 있습니다.");
    eprintln!(
        "직접 연 http://127.0.0.1:{}/ 탭의 등록 요청만 붙여넣고 Enter를 누르세요.",
        config.port
    );
    let mut request = String::new();
    io::stdin()
        .lock()
        .take(160)
        .read_line(&mut request)
        .map_err(|_| "INPUT")?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    approve(&dir, config.port, request.trim(), now)?;
    eprintln!("등록했습니다. 해당 탭에서 ‘연결 확인’을 누르세요.");
    Ok(())
}

pub(crate) fn browser_request(port: u16, request: &str, now: i64) -> Result<(&str, &str)> {
    let fields: Vec<_> = request.split('.').collect();
    let ["qb1", target, issued, id, digest] = fields.as_slice() else {
        return Err("BROWSER_REQUEST");
    };
    let issued = issued.parse::<i64>().map_err(|_| "BROWSER_REQUEST")?;
    if port == 0
        || *target != port.to_string()
        || !(0..300).contains(&now.saturating_sub(issued))
        || !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == *id)
        || digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("BROWSER_REQUEST");
    }

    Ok((*id, *digest))
}

pub(crate) fn approve(dir: &Path, port: u16, request: &str, now: i64) -> Result<()> {
    use nix::fcntl::{Flock, FlockArg};
    use std::fs::File;
    let (id, digest) = browser_request(port, request, now)?;
    let _lock = Flock::lock(
        File::open(dir).map_err(|_| "HOST_DIR")?,
        FlockArg::LockExclusiveNonblock,
    )
    .map_err(|_| "IN_USE")?;
    let path = dir.join("local-auth.json");
    let mut state = trusted_devices(&path, true)?;
    if state == bootstrap::pending() {
        state = serde_json::json!({"version":1,"devices":[]});
    }
    let devices = state["devices"].as_array_mut().ok_or("HOST_AUTH")?;
    if devices.len() >= 40
        || devices.iter().any(|d| {
            d["id"] == id
                || d["tokenHash"]
                    .as_str()
                    .is_some_and(|h| h.eq_ignore_ascii_case(digest))
        })
    {
        return Err("BROWSER_CONFLICT");
    }
    devices.push(serde_json::json!({"id":id, "kind":"browser", "tokenHash":digest,
        "createdAt":time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).map_err(|_| "TIME")?}));
    let text = state.to_string();
    if text.len() > 65536 {
        return Err("HOST_AUTH");
    }
    quorum_files::write(&path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::fs;
    #[test]
    fn registration_requires_a_fresh_local_verifier_and_preserves_existing_browsers() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("local-auth.json");
        let existing = json!({"id":uuid::Uuid::new_v4().to_string(),"kind":"browser","tokenHash":"a".repeat(64)});
        let original = json!({"version":1,"devices":[existing]}).to_string();
        fs::write(&file, &original).unwrap();
        let id = uuid::Uuid::new_v4();
        let secret = "b".repeat(43);
        let hash = format!("{:x}", Sha256::digest(&secret));
        let request = format!("qb1.4387.1234.{id}.{hash}");
        let token = format!("qa1.{id}.{secret}");
        let add = |text: &str, now| approve(tmp.path(), 4387, text, now);
        for (bad, now) in [
            (request.clone(), 1233),
            (request.clone(), 1534),
            (request.replace("4387.", "4388."), 1234),
            (request.replace(&id.to_string(), "bad"), 1234),
            (request.replace(&hash, &"g".repeat(64)), 1234),
            (token.clone(), 1234),
        ] {
            assert_eq!(add(&bad, now), Err("BROWSER_REQUEST"));
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert!(!crate::installed_auth::authorized(&file, &token));
        add(&request, 1235).unwrap();
        assert!(crate::installed_auth::authorized(&file, &token));
        assert_eq!(add(&request, 1236), Err("BROWSER_CONFLICT"));
        assert_eq!(
            add(
                &request.replace(&id.to_string(), &uuid::Uuid::new_v4().to_string()),
                1236
            ),
            Err("BROWSER_CONFLICT")
        );
        let saved = trusted_devices(&file, false).unwrap();
        assert_eq!(saved["devices"][0], existing);
        assert_eq!(saved["devices"].as_array().unwrap().len(), 2);
        assert!(!saved.to_string().contains(&secret));
        fs::write(
            &file,
            json!({"version":1,"devices":vec![existing;40]}).to_string(),
        )
        .unwrap();
        assert_eq!(add(&request, 1237), Err("BROWSER_CONFLICT"));
    }
}
