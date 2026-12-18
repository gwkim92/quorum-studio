//! Long-lived identity of the macOS LaunchAgent. Install the signed app once.
//! A release can only select a private Quorum binary, never a command line.
#![forbid(unsafe_code)]
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, Uid, User};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::{fs, io, process::ExitCode};
use tokio::process::Command;
use tokio::signal::unix::{SignalKind, signal};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    release: String,
    sha256: String,
}

fn require(ok: bool, message: &'static str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(message))
    }
}

fn owned(path: &Path, directory: bool) -> io::Result<fs::Metadata> {
    let meta = path.symlink_metadata()?;
    let valid = if directory {
        meta.is_dir() && meta.mode() & 0o077 == 0
    } else {
        meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o022 == 0
    };
    require(
        valid && meta.uid() == Uid::current().as_raw(),
        "unsafe Quorum install",
    )?;
    Ok(meta)
}

fn resolve(root: &Path) -> io::Result<PathBuf> {
    owned(root, true)?;
    let file = root.join("host-release.json");
    let meta = owned(&file, false)?;
    require(
        meta.len() <= 1024 && meta.mode() & 0o077 == 0,
        "invalid release file",
    )?;
    let cfg: Release = serde_json::from_slice(&fs::read(file)?)?;
    require(
        !cfg.release.is_empty()
            && cfg.release.len() <= 96
            && cfg
                .release
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
        "invalid release name",
    )?;
    let releases = root.join("releases");
    owned(&releases, true)?;
    let dir = releases.join(cfg.release);
    owned(&dir, true)?;
    let program = dir.join("quorum-native");
    let meta = owned(&program, false)?;
    require(meta.mode() & 0o100 != 0, "not executable")?;
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(&program)?, &mut hash)?;
    require(
        format!("{:x}", hash.finalize()) == cfg.sha256,
        "Quorum release changed",
    )?;
    Ok(program)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<ExitCode> {
    require(std::env::args_os().len() == 1, "no arguments accepted")?;
    let user = User::from_uid(Uid::current())?.ok_or_else(|| io::Error::other("missing user"))?;
    let base = user.dir.join("Library/Application Support");
    let root = base.join("Quorum Studio");
    let data = base.join("Quorum Native");
    require(
        std::env::current_exe()? == root.join("Quorum Host.app/Contents/MacOS/Quorum Host"),
        "run the installed Quorum Host app",
    )?;
    owned(&data, true)?;
    let exe = resolve(&root)?;
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    // Keep this main executable alive. The engine runs its own child reaper.
    let mut engine = Command::new(&exe)
        .args(["host"])
        .arg(&data)
        .current_dir(exe.parent().unwrap())
        .env("HOME", user.dir)
        .kill_on_drop(true)
        .spawn()?;
    let status = tokio::select! {
        status = engine.wait() => status?,
        _ = async { tokio::select! { _ = term.recv() => {}, _ = interrupt.recv() => {} } } => {
            if let Some(id) = engine.id() {
                let _ = kill(Pid::from_raw(id as i32), Signal::SIGTERM);
            }
            engine.wait().await?
        }
    };
    Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let dir = root.join("releases/test-1");
        fs::create_dir_all(&dir).unwrap();
        for p in [root, dir.parent().unwrap(), &dir] {
            fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let exe = dir.join("quorum-native");
        fs::write(&exe, b"quorum-fixture").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        let hash = format!("{:x}", Sha256::digest(b"quorum-fixture"));
        let file = root.join("host-release.json");
        fs::write(
            &file,
            serde_json::json!({"release":"test-1","sha256":hash}).to_string(),
        )
        .unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
        (home, exe)
    }
    #[test]
    fn release_is_bound_to_content() {
        let (root, exe) = fixture();
        assert_eq!(resolve(root.path()).unwrap(), exe);
        fs::write(&exe, "changed").unwrap();
        assert!(resolve(root.path()).is_err());
    }
    #[test]
    fn reject_symlink_and_public_manifest() {
        let (root, exe) = fixture();
        let file = root.path().join("host-release.json");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(resolve(root.path()).is_err());
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
        let other = root.path().join("other");
        fs::rename(&exe, &other).unwrap();
        symlink(other, exe).unwrap();
        assert!(resolve(root.path()).is_err());
    }
    #[test]
    fn reject_path_traversal_or_added_args() {
        let (root, _) = fixture();
        let file = root.path().join("host-release.json");
        let text = fs::read_to_string(&file).unwrap();
        for name in ["../releases/test-1", "/tmp", "test-1/.", ""] {
            fs::write(&file, text.replace("test-1", name)).unwrap();
            assert!(resolve(root.path()).is_err());
        }
        fs::write(&file, text.replace('{', r#"{"args":[],"#)).unwrap();
        assert!(resolve(root.path()).is_err());
    }
}
