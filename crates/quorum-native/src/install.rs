//! Installation is an explicit local account action. No request supplies an
//! executable, script, environment, destination or download URL.
use crate::{Result, agent, tools};
use nix::fcntl::{Flock, FlockArg, OFlag};
use quorum_process::child::{self, AgentChild};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub struct Install {
    home: PathBuf,
    name: &'static str,
    shell: &'static str,
    url: &'static str,
    update: Option<(Native, String)>,
    _lock: Flock<File>,
}

/// Three numbers between dots, and nothing else.
pub(crate) fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(|part| {
        ((1..=10).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    });
    let found = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(found)
}
pub(crate) fn newer(version: &str, than: &str) -> bool {
    numbers(version)
        .zip(numbers(than))
        .is_some_and(|(version, than)| version > than)
}

/// Claude Code as its own installer leaves it: a link to one file for each
/// version. Only this one updates itself. npm and Homebrew have their own way.
pub(crate) struct Native {
    link: PathBuf,
    target: PathBuf,
    file: PathBuf,
}
impl Native {
    pub(crate) fn find() -> Option<Self> {
        if tools::configured_cli("claude").is_some() {
            return None;
        }
        Self::at(&tools::home().ok()?, &tools::locate("claude").ok()?)
    }

    /// `program` is the one that Quorum starts.
    fn at(home: &Path, program: &Path) -> Option<Self> {
        let link = home.join(".local/bin/claude");
        if program != link {
            return None;
        }
        let target = fs::read_link(&link).ok()?;
        let file = link.parent()?.join(&target);
        let versions = home.join(".local/share/claude/versions");
        (file.symlink_metadata().ok()?.is_file()
            && file.parent()?.canonicalize().ok()? == versions.canonicalize().ok()?)
        .then_some(Self { link, target, file })
    }

    /// Puts the link back to the version from before. False if that one is
    /// gone, or if something else than a link has taken its place.
    fn restore(&self) -> bool {
        if !tools::executable(&self.file) {
            return false;
        }
        match self.link.symlink_metadata() {
            Ok(now) if !now.is_symlink() => return false,
            Ok(_) if fs::read_link(&self.link).is_ok_and(|now| now == self.target) => return true,
            _ => (),
        }
        let spare = self
            .link
            .with_file_name(format!(".claude-{}", uuid::Uuid::new_v4().simple()));
        let done = symlink(&self.target, &spare).is_ok() && fs::rename(&spare, &self.link).is_ok();
        if !done {
            let _ = fs::remove_file(&spare);
        }
        done
    }
}
/// An update that fails, takes too long or is cancelled leaves the version
/// from before.
struct Keep<'a>(Option<&'a Native>);
impl Drop for Keep<'_> {
    fn drop(&mut self) {
        if let Some(native) = self.0 {
            native.restore();
        }
    }
}

/// What a program has to say before its success counts.
#[derive(Clone, Copy)]
enum Check<'a> {
    Nothing,
    Version,
    Exactly(&'a str),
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
        let lock = Self::lock(&home)?;
        Ok(Self {
            home,
            name,
            shell,
            url,
            update: None,
            _lock: lock,
        })
    }

    /// `version` is what the host learned and showed, never what a request
    /// says.
    pub fn update(version: String) -> Result<Self> {
        let native = Native::find().ok_or("UPDATE_NONE")?;
        Self::renewal(tools::home()?, native, version)
    }

    fn renewal(home: PathBuf, native: Native, version: String) -> Result<Self> {
        // The terminal may have been faster since the notice.
        let present = native.file.file_name().and_then(|name| name.to_str());
        if present.is_some_and(|name| numbers(name).is_some() && !newer(&version, name)) {
            return Err("UPDATE_NONE");
        }
        let lock = Self::lock(&home)?;
        Ok(Self {
            home,
            name: "claude",
            shell: "",
            url: "",
            update: Some((native, version)),
            _lock: lock,
        })
    }

    fn lock(home: &Path) -> Result<Flock<File>> {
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
        Flock::lock(file, FlockArg::LockExclusiveNonblock).map_err(|_| "LOGIN_BUSY")
    }

    async fn command(&self, dir: &Path, exe: &Path, args: &[&str], check: Check<'_>) -> Result<()> {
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
            check: Check<'_>,
        ) -> std::io::Result<bool> {
            let wanted = match check {
                Check::Nothing => {
                    tokio::io::copy(&mut stream, &mut tokio::io::sink()).await?;
                    return Ok(false);
                }
                Check::Version => None,
                Check::Exactly(version) => Some(version.as_bytes()),
            };
            let mut bytes = Vec::new();
            stream.take(16385).read_to_end(&mut bytes).await?;
            Ok(bytes.len() <= 16384
                && bytes
                    .split(|b| !b.is_ascii_digit() && *b != b'.')
                    .any(|token| {
                        let mut parts = token.split(|b| *b == b'.');
                        (0..3).all(|_| parts.next().is_some_and(|s| !s.is_empty() && s.len() <= 10))
                            && parts.next().is_none()
                            && wanted.is_none_or(|version| token == version)
                    }))
        }
        let result = tokio::try_join!(guard.leader(), drain(stdout, check), drain(stderr, check));
        guard.stop().await.map_err(|_| "INSTALL_FAILED")?;
        match result {
            Ok((status, a, b))
                if status.success() && (matches!(check, Check::Nothing) || a || b) =>
            {
                Ok(())
            }
            _ => Err("INSTALL_FAILED"),
        }
    }

    /// The only way to a real installer. A test build has none, whatever is
    /// broken in it.
    pub async fn run(&self, stage: impl Fn(&'static str)) -> Result<()> {
        if cfg!(test) {
            return Err("INSTALL_FAILED");
        }
        match &self.update {
            Some((native, version)) => self.renew(native, version, stage).await,
            None => self.execute(Path::new("/usr/bin/curl"), stage).await,
        }
    }

    /// The installed program brings its own next version.
    async fn renew(
        &self,
        native: &Native,
        version: &str,
        stage: impl Fn(&'static str),
    ) -> Result<()> {
        let tmp = tempfile::tempdir().map_err(|_| "INSTALL_DIR")?;
        let mut keep = Keep(Some(native));
        stage("installing");
        let install = ["install", version];
        let mut done = self
            .command(tmp.path(), &native.link, &install, Check::Nothing)
            .await;
        if done.is_ok() {
            stage("verifying");
            let check = Check::Exactly(version);
            let answer = self.command(tmp.path(), &native.link, &["--version"], check);
            done = timeout(Duration::from_secs(12), answer)
                .await
                .unwrap_or(Err("INSTALL_VERIFY"));
        }
        if done.is_err() {
            // Only say that the version from before works if it is in place.
            return Err(if native.restore() {
                "UPDATE_FAILED"
            } else {
                "INSTALL_VERIFY"
            });
        }
        keep.0 = None;
        Ok(())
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
            Check::Nothing,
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
        self.command(dir, Path::new(self.shell), &["install.sh"], Check::Nothing)
            .await?;
        stage("verifying");
        timeout(
            Duration::from_secs(12),
            self.command(dir, &target, &["--version"], Check::Version),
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

    #[test]
    fn versions_are_compared_as_numbers_and_nothing_else_is_a_version() {
        assert!(newer("2.1.10", "2.1.9"));
        assert!(newer("3.0.0", "2.99.99"));
        assert!(!newer("2.1.9", "2.1.10"));
        assert!(!newer("2.1.10", "2.1.10"));
        for wrong in [
            "",
            "2.1",
            "2.1.3.4",
            "2.1.",
            "v2.1.3",
            "2.1.3-beta",
            "2.1.+3",
            "2.1.12345678901",
        ] {
            assert_eq!(numbers(wrong), None, "{wrong}");
            assert!(!newer(wrong, "0.0.1"));
            assert!(!newer("2.1.3", wrong));
        }
    }

    /// A home as the official installer leaves it, with a program that says
    /// `2.1.9` and does `body` when it is asked to install.
    fn installed(home: &Path, body: &str) -> Native {
        let versions = home.join(".local/share/claude/versions");
        fs::create_dir_all(&versions).unwrap();
        fs::create_dir_all(home.join(".local/bin")).unwrap();
        let program = versions.join("2.1.9");
        fs::write(
            &program,
            format!(
                r#"#!/bin/sh
set -eu
V="$HOME/.local/share/claude/versions"
offer() {{
  printf '#!/bin/sh\necho "%s (Claude Code)"\n' "$2" > "$V/$1"
  chmod +x "$V/$1"
  ln -sfn "$V/$1" "$HOME/.local/bin/claude"
}}
if test "$1" = --version; then echo "2.1.9 (Claude Code)"; exit; fi
echo "$*" > "$HOME/asked"
{body}
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        let link = home.join(".local/bin/claude");
        symlink(&program, &link).unwrap();
        Native::at(home, &link).unwrap()
    }
    fn says(home: &Path) -> String {
        let answer = std::process::Command::new(home.join(".local/bin/claude"))
            .arg("--version")
            .env("HOME", home)
            .output()
            .unwrap();
        String::from_utf8(answer.stdout).unwrap()
    }
    async fn renew(home: &Path, body: &str) -> (Result<()>, Vec<&'static str>) {
        let install =
            Install::renewal(home.into(), installed(home, body), "2.1.10".into()).unwrap();
        let (native, version) = install.update.as_ref().unwrap();
        let stages = std::cell::RefCell::new(vec![]);
        let done = install
            .renew(native, version, |s| stages.borrow_mut().push(s))
            .await;
        (done, stages.into_inner())
    }

    #[tokio::test]
    async fn an_update_asks_the_installed_program_for_exactly_that_version() {
        let home = tempfile::tempdir().unwrap();
        let (done, stages) = renew(home.path(), "offer 2.1.10 2.1.10").await;
        assert_eq!(done, Ok(()));
        assert_eq!(stages, ["installing", "verifying"]);
        let asked = fs::read_to_string(home.path().join("asked")).unwrap();
        assert_eq!(asked, "install 2.1.10\n");
        assert_eq!(says(home.path()), "2.1.10 (Claude Code)\n");
        // Quorum itself takes nothing away.
        assert!(
            home.path()
                .join(".local/share/claude/versions/2.1.9")
                .is_file()
        );
    }

    #[tokio::test]
    async fn a_failed_update_leaves_the_version_from_before() {
        for body in [
            "exit 1",
            "offer 2.1.10 2.1.10; exit 1",
            // It says that all went well, and it did not.
            "exit 0",
            "offer 2.1.10 2.1.11",
            "offer 2.1.10 broken",
            r#"rm "$HOME/.local/bin/claude"; exit 1"#,
            r#"ln -sfn missing "$HOME/.local/bin/claude""#,
        ] {
            let home = tempfile::tempdir().unwrap();
            let (done, _) = renew(home.path(), body).await;
            assert_eq!(done, Err("UPDATE_FAILED"), "{body}");
            assert_eq!(says(home.path()), "2.1.9 (Claude Code)\n", "{body}");
            let names = fs::read_dir(home.path().join(".local/bin")).unwrap();
            assert_eq!(names.count(), 1, "{body}");
        }
        // Nothing to go back to: the answer does not claim that there is.
        for body in [
            r#"rm "$V/2.1.9"; exit 1"#,
            r#"rm "$HOME/.local/bin/claude"; echo mine > "$HOME/.local/bin/claude"; exit 1"#,
        ] {
            let home = tempfile::tempdir().unwrap();
            assert_eq!(
                renew(home.path(), body).await.0,
                Err("INSTALL_VERIFY"),
                "{body}"
            );
        }
    }

    #[tokio::test]
    async fn an_interrupted_update_stops_the_program_and_goes_back() {
        let home = tempfile::tempdir().unwrap();
        let body = r#"offer 2.1.10 2.1.10; touch "$HOME/started"; sleep 1; touch "$HOME/late""#;
        tokio::select! {
            _=renew(home.path(), body)=>panic!("unexpected exit"),
            _=async{while !home.path().join("started").exists(){tokio::time::sleep(Duration::from_millis(10)).await}}=>{}
        }
        assert_eq!(says(home.path()), "2.1.9 (Claude Code)\n");
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(!home.path().join("late").exists());
    }

    #[test]
    fn an_update_needs_a_newer_version_and_the_lock_of_the_installation() {
        let home = tempfile::tempdir().unwrap();
        let link = home.path().join(".local/bin/claude");
        let install = Install::renewal(
            home.path().into(),
            installed(home.path(), ""),
            "2.1.10".into(),
        );
        let native = || Native::at(home.path(), &link).unwrap();
        assert!(matches!(
            Install::renewal(home.path().into(), native(), "2.1.10".into()),
            Err("LOGIN_BUSY")
        ));
        drop(install);
        for old in ["2.1.9", "2.1.8"] {
            assert!(matches!(
                Install::renewal(home.path().into(), native(), old.into()),
                Err("UPDATE_NONE")
            ));
        }
    }

    #[test]
    fn only_the_layout_of_the_official_installer_updates_itself() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        installed(home, "");
        let link = home.join(".local/bin/claude");
        let versions = home.join(".local/share/claude/versions");
        // Another program comes first, for example the one of npm or Homebrew.
        assert!(Native::at(home, &home.join("other/claude")).is_none());
        fs::create_dir(versions.join("deep")).unwrap();
        fs::copy(versions.join("2.1.9"), versions.join("deep/2.1.9")).unwrap();
        fs::copy(versions.join("2.1.9"), home.join("cli.js")).unwrap();
        symlink("2.1.9", versions.join("current")).unwrap();
        for target in [
            home.join("cli.js"),
            versions.join("deep/2.1.9"),
            versions.join("current"),
            versions.join("missing"),
            versions.join("deep"),
        ] {
            fs::remove_file(&link).unwrap();
            symlink(&target, &link).unwrap();
            assert!(Native::at(home, &link).is_none(), "{target:?}");
        }
        fs::remove_file(&link).unwrap();
        assert!(Native::at(home, &link).is_none());
        fs::copy(versions.join("2.1.9"), &link).unwrap();
        assert!(Native::at(home, &link).is_none());
        fs::remove_file(&link).unwrap();
        symlink("../share/claude/versions/2.1.9", &link).unwrap();
        assert!(Native::at(home, &link).is_some());
    }

    /// Only the update is tried here, in a home of its own: without the guard
    /// an installation would go to the network.
    #[tokio::test]
    async fn a_test_never_starts_a_real_installer() {
        let home = tempfile::tempdir().unwrap();
        let native = installed(home.path(), "offer 2.1.10 2.1.10");
        let install = Install::renewal(home.path().into(), native, "2.1.10".into()).unwrap();
        assert_eq!(install.run(|_| {}).await, Err("INSTALL_FAILED"));
        assert!(!home.path().join("asked").exists());
        let source = include_str!("install.rs")
            .split("mod tests {")
            .next()
            .unwrap();
        assert_eq!(source.matches("/usr/bin/curl").count(), 1);
        assert_eq!(source.matches("Command::new(").count(), 1);
    }
}
