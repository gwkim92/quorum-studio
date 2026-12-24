//! A missing default installation can wait for its first owner approval.
//! Publishing host.json last makes a partial setup fail closed on restart.
use super::{Config, Grant, default_port, folder_key, private_config};
use crate::Result;
use serde_json::{Value, json};
use std::{fs, io::ErrorKind, os::unix::fs::DirBuilderExt, path::Path};

pub(super) fn port_override() -> Result<Option<u16>> {
    let Some(value) = std::env::var("PORT").ok().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let port = value.parse().map_err(|_| "HOST_CONFIG")?;
    if (1..1024).contains(&port) {
        return Err("HOST_CONFIG");
    }
    Ok(Some(port))
}

pub(super) fn pending() -> Value {
    json!({"version":1,"devices":[],"nativeFirstBrowser":true})
}

pub(super) fn validate_pending(dir: &Path) -> Result<()> {
    let (dir, config) = private_config(dir)?;
    let [grant] = config.projects.as_slice() else {
        return Err("HOST_AUTH");
    };
    if grant.edits
        || grant.root != dir.parent().ok_or("HOST_AUTH")?.join("general")
        || !grant
            .root
            .symlink_metadata()
            .is_ok_and(|info| info.is_dir())
    {
        return Err("HOST_AUTH");
    }
    Ok(())
}

fn create_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .map_err(|_| "HOST_DIR")
}

pub(super) fn prepare(path: &Path, port: u16) -> Result<()> {
    match path.symlink_metadata() {
        Ok(_) => return Ok(()), // Existing installs must pass the original checks.
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err("HOST_DIR"),
    }
    let dir = std::env::current_dir().map_err(|_| "HOST_DIR")?.join(path);
    let parent = dir.parent().ok_or("HOST_DIR")?;
    if parent.canonicalize().map_err(|_| "HOST_DIR")? != parent {
        return Err("HOST_DIR");
    }
    let root = parent.join("general");
    // Never grant a preexisting sibling (including dangling links).
    if root == dir || !matches!(root.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound)
    {
        return Err("PROJECT_OVERLAP");
    }
    let projects = dir.join("projects");
    let store = projects.join(folder_key(&root));
    let data = crate::encode(
        json!({"version":1,"rooms":[],"nativeProject":root.to_str().ok_or("PROJECT")?}),
        false,
    )?;
    let config = Config {
        port: if port == 0 { default_port() } else { port },
        projects: vec![Grant {
            root: root.clone(),
            edits: false,
            from: None,
        }],
    };
    let config = serde_json::to_string(&config).map_err(|_| "HOST_CONFIG")?;
    create_dir(&dir)?;
    create_dir(&root)?;
    create_dir(&projects)?;
    create_dir(&store)?;
    quorum_files::create(&store.join("native-rooms.json"), &data)?;
    quorum_files::create(&dir.join("local-auth.json"), &pending().to_string())?;
    quorum_files::create(&dir.join("host.json"), &config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installed::{approve, trusted_devices};
    use std::os::unix::fs::{MetadataExt, symlink};

    #[test]
    fn first_browser_uses_the_normal_owner_approval_and_no_preissued_secret() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let dir = base.join(".data");
        let root = base.join("general");
        let auth = dir.join("local-auth.json");
        prepare(&dir, 24587).unwrap();
        let (_, config) = private_config(&dir).unwrap();
        assert_eq!(config.port, 24587);
        assert_eq!(config.projects.len(), 1);
        assert_eq!(config.projects[0].root, root);
        assert!(!config.projects[0].edits);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        let projects = dir.join("projects");
        let store = projects.join(folder_key(&root));
        for path in [
            &dir,
            &root,
            &projects,
            &store,
            &auth,
            &dir.join("host.json"),
        ] {
            assert_eq!(path.metadata().unwrap().mode() & 0o077, 0);
        }
        let data = crate::load(&store.join("native-rooms.json")).unwrap();
        assert_eq!(data["rooms"], json!([]));
        assert_eq!(data["nativeProject"], json!(root));
        assert!(!dir.join("local-cli.json").exists());
        assert_eq!(trusted_devices(&auth, false), Err("HOST_AUTH"));
        assert_eq!(trusted_devices(&auth, true).unwrap(), pending());
        prepare(&dir, 33333).unwrap();
        assert_eq!(private_config(&dir).unwrap().1.port, 24587);
        let request = format!("qb1.24587.1000.{}.{}", uuid::Uuid::new_v4(), "f".repeat(64));
        assert_eq!(approve(&dir, 24587, &request, 1300), Err("BROWSER_REQUEST"));
        assert_eq!(trusted_devices(&auth, true).unwrap(), pending());
        approve(&dir, 24587, &request, 1001).unwrap();
        let approved = trusted_devices(&auth, false).unwrap();
        assert!(approved.get("nativeFirstBrowser").is_none());
        assert_eq!(approved["devices"].as_array().unwrap().len(), 1);
        prepare(&dir, 24587).unwrap();
        assert_eq!(trusted_devices(&auth, true).unwrap(), approved);
        fs::write(&auth, r#"{"version":1,"devices":[]}"#).unwrap();
        prepare(&dir, 24587).unwrap();
        assert_eq!(trusted_devices(&auth, true), Err("HOST_AUTH"));
    }

    #[test]
    fn first_enrollment_never_opens_an_editable_or_substituted_project() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let dir = base.join(".data");
        prepare(&dir, 24587).unwrap();
        let auth = dir.join("local-auth.json");
        let (_, mut config) = private_config(&dir).unwrap();
        let save = |value: &Config| {
            quorum_files::write(
                &dir.join("host.json"),
                &serde_json::to_string(value).unwrap(),
            )
            .unwrap();
        };
        config.projects[0].edits = true;
        save(&config);
        assert_eq!(trusted_devices(&auth, true), Err("HOST_AUTH"));
        config.projects[0].edits = false;
        config.projects[0].root = base.clone();
        save(&config);
        assert_eq!(trusted_devices(&auth, true), Err("HOST_AUTH"));
        config.projects[0].root = base.join("general");
        save(&config);
        fs::rename(base.join("general"), base.join("moved")).unwrap();
        symlink(base.join("moved"), base.join("general")).unwrap();
        assert_eq!(trusted_devices(&auth, true), Err("HOST_AUTH"));
    }

    #[test]
    fn never_repairs_existing_data_or_grants_existing_or_linked_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let dir = base.join("old");
        create_dir(&dir).unwrap();
        fs::write(dir.join("host.json"), "broken").unwrap();
        prepare(&dir, 4387).unwrap();
        assert_eq!(fs::read_to_string(dir.join("host.json")).unwrap(), "broken");
        assert!(!base.join("general").exists());
        let link = base.join("linked");
        symlink(&dir, &link).unwrap();
        prepare(&link, 4387).unwrap();
        assert!(matches!(private_config(&link), Err("HOST_DIR")));
        assert_eq!(prepare(&link.join("nested"), 4387), Err("HOST_DIR"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let new = base.join("new");
        symlink(base.join("missing"), base.join("general")).unwrap();
        assert_eq!(prepare(&new, 4387), Err("PROJECT_OVERLAP"));
        assert!(!new.exists());
        create_dir(&dir.join("general")).unwrap();
        assert_eq!(prepare(&dir.join("new"), 4387), Err("PROJECT_OVERLAP"));
        assert!(!dir.join("new").exists());
    }
}
