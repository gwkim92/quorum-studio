//! Separate from rooms and backups. Never load grants from a copied project
//! folder, a shared file, or the Node host's unrestricted device registry.
use crate::{Result, studio::Shared};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{os::unix::fs::MetadataExt, path::PathBuf};

#[derive(Clone)]
pub(super) struct Store {
    root: PathBuf,
    pub(super) project: String,
}
impl Store {
    pub(super) fn new(app: &Shared) -> Result<Self> {
        let studio = app.lock().map_err(|_| "STATE")?;
        let root = studio
            .media_root()
            .parent()
            .ok_or("REMOTE_CONFIG")?
            .to_owned();
        let mut scope = Sha256::new();
        for path in [&root, &studio.project()] {
            let meta = path.symlink_metadata().map_err(|_| "REMOTE_CONFIG")?;
            if !meta.is_dir() || path.canonicalize().ok().as_ref() != Some(path) {
                return Err("REMOTE_CONFIG");
            }
            scope.update(path.as_os_str().as_encoded_bytes());
            scope.update(meta.dev().to_le_bytes());
            scope.update(meta.ino().to_le_bytes());
            scope.update(meta.uid().to_le_bytes());
        }
        let project = format!("{:x}", scope.finalize());
        Ok(Self { root, project })
    }
    fn exists(&self, name: &str) -> Result<bool> {
        let dir = self.root.symlink_metadata().map_err(|_| "REMOTE_CONFIG")?;
        if !dir.is_dir() || dir.mode() & 0o022 != 0 {
            return Err("REMOTE_CONFIG");
        }
        match self.root.join(name).symlink_metadata() {
            Ok(meta)
                if meta.is_file()
                    && meta.uid() == dir.uid()
                    && meta.nlink() == 1
                    && meta.mode() & 0o777 == 0o600 =>
            {
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            _ => Err("REMOTE_CONFIG"),
        }
    }
    pub(super) fn read<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        if !self.exists(name)? {
            return Ok(None);
        }
        let data = quorum_files::read_bounded(&self.root.join(name), 128 * 1024)
            .map_err(|_| "REMOTE_CONFIG")?;
        serde_json::from_str(&data)
            .map(Some)
            .map_err(|_| "REMOTE_CONFIG")
    }
    pub(super) fn write<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        self.exists(name)?;
        let data = serde_json::to_string(value).map_err(|_| "REMOTE_CONFIG")?;
        if data.len() > 128 * 1024 {
            return Err("REMOTE_CONFIG");
        }
        quorum_files::write(&self.root.join(name), &data).map_err(|_| "REMOTE_CONFIG")
    }
    #[cfg(test)]
    pub(super) fn fixture(root: &std::path::Path) -> Self {
        Self {
            root: root.to_owned(),
            project: "test-project".into(),
        }
    }
}
