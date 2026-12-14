//! Explicit, fixed-port PWA host. Keep browser verification and project
//! grants outside imported session files. Never scan the old installation.
use crate::{
    Result,
    projects::{Projects, Selection, folder_key},
};
use serde::Deserialize;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    port: u16,
    projects: Vec<Grant>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    root: PathBuf,
    edits: bool,
}
pub struct Host {
    pub port: u16,
    pub browsers: PathBuf,
    pub started: String,
}
pub async fn start(dir: &Path) -> Result<()> {
    let info = dir.symlink_metadata().map_err(|_| "HOST_DIR")?;
    if !info.is_dir() || info.mode() & 0o077 != 0 {
        return Err("HOST_DIR");
    }
    let dir = dir.canonicalize().map_err(|_| "HOST_DIR")?;
    let config: Config =
        serde_json::from_str(&quorum_files::read_bounded(&dir.join("host.json"), 65536)?)
            .map_err(|_| "HOST_CONFIG")?;
    let browsers = dir.join("local-auth.json");
    let devices: serde_json::Value =
        serde_json::from_str(&quorum_files::read_bounded(&browsers, 65536)?)
            .map_err(|_| "HOST_AUTH")?;
    if devices["version"] != 1
        || devices["devices"]
            .as_array()
            .is_none_or(|d| !d.iter().any(|v| v["kind"] == "browser"))
    {
        return Err("HOST_AUTH");
    }
    if config.projects.is_empty() || (0 < config.port && config.port < 1024) {
        return Err("HOST_CONFIG");
    }
    let data = dir.join("projects");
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
        if !store.symlink_metadata().is_ok_and(|m| m.is_dir())
            || !store
                .join("native-rooms.json")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        {
            return Err("MISSING_STORE");
        }
        selections.push(Selection {
            root,
            data: store,
            edits: grant.edits,
            import: None,
        });
    }
    for selection in selections {
        projects.add(selection)?;
    }
    let started = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| "TIME")?;
    crate::web::serve_host(
        projects,
        Host {
            port: config.port,
            browsers,
            started,
        },
    )
    .await
}
