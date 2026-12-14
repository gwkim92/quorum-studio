//! Off by default. Only the owner can configure an absolute executable.
//! It streams stdin to the designated remote, writes checksums.json and
//! returns the server-side MD5 and byte count after verification.
use super::*;
use md5::{Digest, Md5};
use std::{os::unix::fs::MetadataExt, process::Stdio};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::{Duration, timeout},
};

const DESTINATION: &str = "gdrive:mac-agent-backups";
pub(super) fn state_text(state: &Mutex<&'static str>) -> &'static str {
    state
        .lock()
        .map(|value| match *value {
            "" => "disabled",
            current => current,
        })
        .unwrap_or("failed")
}

#[derive(Default)]
pub(super) struct Driver {
    state: Arc<Mutex<&'static str>>,
}
impl Driver {
    pub fn status(&self) -> &'static str {
        state_text(&self.state)
    }
    pub(super) fn handle(&self) -> Arc<Mutex<&'static str>> {
        self.state.clone()
    }
    pub fn submit(&mut self, text: &str) {
        let Some(path) = std::env::var_os("QUORUM_CLOUD_BACKUP_DRIVER").map(PathBuf::from) else {
            return;
        };
        let Ok(mut status) = self.state.lock() else {
            return;
        };
        if *status == "pending" {
            return;
        }
        *status = "failed";
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let Some(owner) = std::env::var_os("HOME")
            .and_then(|home| fs::metadata(home).ok())
            .map(|meta| meta.uid())
        else {
            return;
        };
        if !path.is_absolute()
            || path.canonicalize().ok().as_ref() != Some(&path)
            || !path.symlink_metadata().is_ok_and(|m| {
                m.is_file()
                    && (m.uid() == 0 || m.uid() == owner)
                    && m.mode() & 0o022 == 0
                    && m.mode() & 0o111 != 0
            })
        {
            return;
        }
        *status = "pending";
        let state = self.state.clone();
        let data = text.to_owned();
        handle.spawn(async move {
            let result = timeout(Duration::from_secs(300), send(&path, &data)).await;
            if let Ok(mut status) = state.lock() {
                *status = if matches!(result, Ok(Ok(()))) {
                    "verified"
                } else {
                    "failed"
                };
            }
        });
    }
}

fn verify(row: &Value, remote: &str, bytes: &[u8]) -> Result<()> {
    let md5 = format!("{:x}", Md5::digest(bytes));
    if row["remote"] == remote
        && row["size"].as_u64() == Some(bytes.len() as u64)
        && row["serverMd5"] == md5
        && row["checksumsVerified"] == true
    {
        Ok(())
    } else {
        Err("CLOUD_VERIFY")
    }
}

async fn send(driver: &Path, text: &str) -> Result<()> {
    let remote = format!("{DESTINATION}/quorum-{}/rooms.json", uuid::Uuid::new_v4());
    let mut child = Command::new(driver)
        .env_clear()
        .env("HOME", std::env::var_os("HOME").ok_or("HOME")?)
        .env("PATH", "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin")
        .current_dir("/")
        .arg(&remote)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "CLOUD_DRIVER")?;
    let mut input = child.stdin.take().ok_or("CLOUD_DRIVER")?;
    input
        .write_all(text.as_bytes())
        .await
        .map_err(|_| "CLOUD_DRIVER")?;
    drop(input);
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .ok_or("CLOUD_DRIVER")?
        .take(4097)
        .read_to_end(&mut output)
        .await
        .map_err(|_| "CLOUD_DRIVER")?;
    if output.len() > 4096 || !child.wait().await.is_ok_and(|s| s.success()) {
        return Err("CLOUD_DRIVER");
    }
    let result = serde_json::from_slice(&output).map_err(|_| "CLOUD_DRIVER")?;
    verify(&result, &remote, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn receipt_is_bound_to_destination_size_and_remote_digest() {
        let mut row = json!({"remote":"target","size":3,"serverMd5":"900150983cd24fb0d6963f7d28e17f72","checksumsVerified":true});
        assert_eq!(verify(&row, "target", b"abc"), Ok(()));
        assert!(verify(&row, "other", b"abc").is_err());
        assert!(verify(&row, "target", b"abd").is_err());
        row["size"] = json!(4);
        assert!(verify(&row, "target", b"abc").is_err());
    }
}
