//! Installation is an explicit local account action. No request supplies an
//! executable, script, environment, destination or download URL.
use crate::{Result, agent, tools};
use nix::fcntl::{Flock, FlockArg, OFlag};
use quorum_process::child::{self, AgentChild};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub struct Install {
    home: PathBuf,
    name: &'static str,
    shell: &'static str,
    url: &'static str,
    _lock: Flock<File>,
}

fn vacant(target: &Path) -> Result<()> {
    match target.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("INSTALL_EXISTS"),
    }
}

impl Install {
    pub fn prepare(provider: &str) -> Result<Self> {
        let name = agent::program(provider)?;
        if tools::locate(name).is_ok() {
            return Err("INSTALL_EXISTS");
        }
        Self::new(name, tools::home()?)
    }

    fn new(name: &'static str, home: PathBuf) -> Result<Self> {
        let (shell, url) = match name {
            "codex" => ("/bin/sh", "https://chatgpt.com/codex/install.sh"),
            "claude" => ("/bin/bash", "https://claude.ai/install.sh"),
            "agy" => ("/bin/bash", "https://antigravity.google/cli/install.sh"),
            _ => return Err("UNKNOWN_AGENT"),
        };
        if !cfg!(all(
            any(target_os = "macos", target_os = "linux"),
            any(target_arch = "aarch64", target_arch = "x86_64")
        )) {
            return Err("INSTALL_UNSUPPORTED");
        }
        vacant(&home.join(".local/bin").join(name))?;
        let dir = home.join(".cache/quorum-native");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|_| "INSTALL_DIR")?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
            .open(dir.join("install.lock"))
            .map_err(|_| "INSTALL_DIR")?;
        let lock = Flock::lock(file, FlockArg::LockExclusiveNonblock).map_err(|_| "LOGIN_BUSY")?;
        Ok(Self {
            home,
            name,
            shell,
            url,
            _lock: lock,
        })
    }

    async fn command(&self, dir: &Path, exe: &Path, args: &[&str], version: bool) -> Result<()> {
        let mut cmd = Command::new(exe);
        cmd.env_clear()
            .env("HOME", &self.home)
            .env(
                "PATH",
                "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
            )
            .env("SHELL", "/bin/sh")
            .env("CODEX_NON_INTERACTIVE", "1")
            .env("NO_COLOR", "1");
        let args = args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let AgentChild {
            stdin,
            stdout,
            stderr,
            mut guard,
        } = child::spawn_command(cmd, &args, dir).map_err(|_| "INSTALL_FAILED")?;
        drop(stdin);
        async fn drain(
            mut stream: impl tokio::io::AsyncRead + Unpin,
            verify: bool,
        ) -> std::io::Result<bool> {
            if !verify {
                tokio::io::copy(&mut stream, &mut tokio::io::sink()).await?;
                return Ok(false);
            }
            let mut bytes = Vec::new();
            stream.take(16385).read_to_end(&mut bytes).await?;
            Ok(bytes.len() <= 16384
                && bytes
                    .split(|b| !b.is_ascii_digit() && *b != b'.')
                    .any(|token| {
                        let mut parts = token.split(|b| *b == b'.');
                        (0..3).all(|_| parts.next().is_some_and(|s| !s.is_empty() && s.len() <= 10))
                            && parts.next().is_none()
                    }))
        }
        let result = tokio::try_join!(
            guard.leader(),
            drain(stdout, version),
            drain(stderr, version)
        );
        guard.stop().await.map_err(|_| "INSTALL_FAILED")?;
        match result {
            Ok((status, a, b)) if status.success() && (!version || a || b) => Ok(()),
            _ => Err("INSTALL_FAILED"),
        }
    }

    pub async fn run(&self, stage: impl Fn(&'static str)) -> Result<()> {
        self.execute(Path::new("/usr/bin/curl"), stage).await
    }
    async fn execute(&self, curl: &Path, stage: impl Fn(&'static str)) -> Result<()> {
        let tmp = tempfile::tempdir().map_err(|_| "INSTALL_DIR")?;
        let dir = tmp.path();
        let target = self.home.join(".local/bin").join(self.name);
        self.command(
            dir,
            curl,
            &[
                "-q",
                "-fsSL",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-time",
                "45",
                "--max-filesize",
                "1048576",
                "-o",
                "install.sh",
                self.url,
            ],
            false,
        )
        .await
        .map_err(|_| "INSTALL_DOWNLOAD")?;
        let script = quorum_files::read_bounded(&dir.join("install.sh"), 1048576)
            .map_err(|_| "INSTALL_DOWNLOAD")?;
        if !script.starts_with(&format!("#!{}\n", self.shell)) || script.contains('\0') {
            return Err("INSTALL_DOWNLOAD");
        }
        vacant(&target)?;
        stage("installing");
        self.command(dir, Path::new(self.shell), &["install.sh"], false)
            .await?;
        stage("verifying");
        timeout(
            Duration::from_secs(12),
            self.command(dir, &target, &["--version"], true),
        )
        .await
        .map_err(|_| "INSTALL_VERIFY")?
        .map_err(|_| "INSTALL_VERIFY")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn downloader(home: &Path, body: &str) -> PathBuf {
        let file = home.join("fixture-download");
        fs::write(&file, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
        file
    }

    #[tokio::test]
    async fn all_official_presets_install_into_disposable_homes() {
        for (name, domain) in [
            ("codex", "chatgpt.com/codex"),
            ("claude", "claude.ai"),
            ("agy", "antigravity.google/cli"),
        ] {
            let home = tempfile::tempdir().unwrap();
            let install = Install::new(name, home.path().into()).unwrap();
            let curl = downloader(
                home.path(),
                &format!(
                    r#"
test "$1" = -q
test "$4" = '=https'
test "$6" = '=https'
test "${{12}}" = install.sh
test "${{13}}" = https://{domain}/install.sh
cat > install.sh <<'SCRIPT'
#!{shell}
set -eu
test "$CODEX_NON_INTERACTIVE" = 1
test -z "${{QUORUM_DATA_DIR:-}}"
mkdir -p "$HOME/.local/bin"
cat > "$HOME/.local/bin/{name}" <<'BIN'
#!/bin/sh
test "$1" = --version || exit 1
echo 1.2.3
BIN
chmod +x "$HOME/.local/bin/{name}"
SCRIPT"#,
                    shell = install.shell
                ),
            );
            let stages = std::cell::RefCell::new(vec![]);
            install
                .execute(&curl, |s| stages.borrow_mut().push(s))
                .await
                .unwrap();
            assert_eq!(*stages.borrow(), ["installing", "verifying"]);
            assert!(home.path().join(".local/bin").join(name).is_file());
        }
    }

    #[tokio::test]
    async fn failed_download_or_unverified_executable_cannot_report_success() {
        let home = tempfile::tempdir().unwrap();
        let install = Install::new("codex", home.path().into()).unwrap();
        for (body, expected) in [
            ("exit 1", "INSTALL_DOWNLOAD"),
            ("echo '<html>login</html>' > install.sh", "INSTALL_DOWNLOAD"),
            (
                "printf '#!/bin/bash\\nexit 0\\n' > install.sh",
                "INSTALL_DOWNLOAD",
            ),
            (
                "printf '#!/bin/sh\\nexit 2\\n' > install.sh",
                "INSTALL_FAILED",
            ),
            (
                "printf '#!/bin/sh\\nexit 0\\n' > install.sh",
                "INSTALL_VERIFY",
            ),
            (
                r#"cat > install.sh <<'SCRIPT'
#!/bin/sh
mkdir -p "$HOME/.local/bin"
printf '#!/bin/sh\necho error 123\n' > "$HOME/.local/bin/codex"
chmod +x "$HOME/.local/bin/codex"
SCRIPT"#,
                "INSTALL_VERIFY",
            ),
        ] {
            let curl = downloader(home.path(), body);
            assert_eq!(install.execute(&curl, |_| {}).await, Err(expected));
        }
    }

    #[tokio::test]
    async fn lock_and_late_file_check_preserve_existing_paths() {
        let home = tempfile::tempdir().unwrap();
        let install = Install::new("agy", home.path().into()).unwrap();
        assert!(matches!(
            Install::new("claude", home.path().into()),
            Err("LOGIN_BUSY")
        ));
        fs::create_dir_all(home.path().join(".local/bin")).unwrap();
        let path = home.path().join(".local/bin/agy");
        symlink("missing", &path).unwrap();
        let curl = downloader(home.path(), "printf '#!/bin/bash\\nexit 1\\n' > install.sh");
        assert_eq!(install.execute(&curl, |_| {}).await, Err("INSTALL_EXISTS"));
        assert!(path.is_symlink());
        drop(install);
        assert!(matches!(
            Install::new("agy", home.path().into()),
            Err("INSTALL_EXISTS")
        ));
        assert!(Install::new("claude", home.path().into()).is_ok());
    }

    #[tokio::test]
    async fn interrupting_download_stops_child_before_install() {
        let home = tempfile::tempdir().unwrap();
        let install = Install::new("agy", home.path().into()).unwrap();
        let curl = downloader(
            home.path(),
            r#"touch "$HOME/started"
sleep 1
touch "$HOME/late""#,
        );
        let run = install.execute(&curl, |_| panic!("unexpected installation"));
        tokio::select! {
            _=run=>panic!("unexpected exit"),
            _=async{while !home.path().join("started").exists(){tokio::time::sleep(Duration::from_millis(10)).await}}=>{}
        }
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(!home.path().join("late").exists());
    }
}
