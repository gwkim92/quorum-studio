//! Prepare npm checks in a *registered, detached* checkout after a live shell
//! grant. npm ci deletes existing installations, so it only sees a private
//! manifest tree, never the source or the working checkout.
use super::*;
use nix::sys::statvfs::statvfs;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

const UNAVAILABLE_DEPS: &str = "DEPENDENCIES_UNAVAILABLE";
const MANIFEST_LIMIT: u64 = 4 * 1024 * 1024;

pub(crate) struct Lease {
    path: PathBuf,
    stamp: [u8; 32],
}

impl Lease {
    pub(crate) async fn release(self) {
        let _ = tokio::task::spawn_blocking(move || {
            // Leave changed, replaced or unrecognizable installations alone.
            // The normal worktree cleanup retains any ignored files left over.
            if fingerprint(&self.path) == Ok(self.stamp) {
                let _ = fs::remove_dir_all(&self.path);
            }
        })
        .await;
    }
}

// Walk only real directories. A linked executable or workspace must resolve
// inside this checkout. No link is followed for deletion or traversal.
fn fingerprint(path: &Path) -> Result<[u8; 32]> {
    let root = path.parent().ok_or(UNSAFE)?;
    if path.canonicalize().as_deref().ok() != Some(path) {
        return Err(UNSAFE);
    }
    let mut hash = Sha256::new();
    let mut stack = vec![path.to_owned()];
    let mut count = 0;
    while let Some(item) = stack.pop() {
        count += 1;
        if count > 250_000 {
            return Err(UNSAFE);
        }
        let meta = item.symlink_metadata().map_err(|_| UNSAFE)?;
        hash.update(item.as_os_str().as_encoded_bytes());
        for n in [
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.ctime() as u64,
            meta.ctime_nsec() as u64,
            meta.mode() as u64,
        ] {
            hash.update(n.to_le_bytes());
        }
        if meta.is_dir() {
            let mut children = fs::read_dir(item)
                .map_err(|_| UNSAFE)?
                .map(|e| e.map(|x| x.path()))
                .collect::<std::io::Result<Vec<_>>>()
                .map_err(|_| UNSAFE)?;
            children.sort_unstable();
            stack.extend(children);
        } else if meta.is_symlink() {
            let target = fs::read_link(&item).map_err(|_| UNSAFE)?;
            if target.is_absolute() || !item.canonicalize().is_ok_and(|p| p.starts_with(root)) {
                return Err(UNSAFE);
            }
        } else if !meta.is_file() || meta.nlink() != 1 {
            return Err(UNSAFE);
        }
    }
    Ok(hash.finalize().into())
}

fn manifest(root: &Path, name: &str) -> Result<String> {
    quorum_files::read_bounded(&root.join(name), MANIFEST_LIMIT).map_err(|_| UNSAFE)
}

// npm expands workspace globs relative to the manifest. Refuse absolute,
// parent, hidden and negated patterns before passing any input to npm.
fn package(root: &Path, name: &str) -> Result<String> {
    let raw = manifest(root, name)?;
    let doc: Value = serde_json::from_str(&raw).map_err(|_| UNSAFE)?;
    if let Some(workspaces) = doc.get("workspaces") {
        let patterns = workspaces
            .get("packages")
            .unwrap_or(workspaces)
            .as_array()
            .ok_or(UNSAFE)?;
        for pattern in patterns {
            let pattern = pattern.as_str().ok_or(UNSAFE)?;
            if !safe(pattern)
                || !pattern
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/-_@.*".contains(&b))
            {
                return Err(UNSAFE);
            }
        }
    }
    Ok(raw)
}

fn files(root: &Path) -> Result<Vec<(String, String)>> {
    let lock = manifest(root, "package-lock.json")?;
    let doc: Value = serde_json::from_str(&lock).map_err(|_| UNSAFE)?;
    let packages = doc["packages"]
        .as_object()
        .filter(|p| p.contains_key("") && p.len() <= 50_000)
        .ok_or(UNSAFE)?;
    if !matches!(doc["lockfileVersion"].as_u64(), Some(2 | 3)) {
        return Err(UNSAFE);
    }
    let mut files: Vec<(String, String)> = vec![
        ("package-lock.json".into(), lock),
        ("package.json".into(), package(root, "package.json")?),
    ];
    for (key, entry) in packages {
        if key.is_empty() {
            continue;
        }
        if key.len() > 1024
            || key.split('/').any(|c| {
                c.is_empty()
                    || c.starts_with('.')
                    || !c
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_@.".contains(&b))
            })
        {
            return Err(UNSAFE);
        }
        if key.starts_with("node_modules/") {
            if entry["link"] == true {
                let dest = entry["resolved"].as_str().ok_or(UNSAFE)?;
                if !packages.contains_key(dest) || !safe(dest) {
                    return Err(UNSAFE);
                }
            } else if !entry["resolved"]
                .as_str()
                .is_some_and(|s| s.starts_with("https://registry.npmjs.org/"))
                || !entry["integrity"].is_string()
            {
                return Err(UNSAFE);
            }
        } else {
            // A workspace with its own nested installation needs a separate
            // lease. Do not publish a partially prepared tree.
            if !safe(key) || files.len() >= 128 {
                return Err(UNSAFE);
            }
            let name = format!("{key}/package.json");
            let contents = package(root, &name)?;
            files.push((name, contents));
        }
    }
    if files.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() > 16 * 1024 * 1024 {
        return Err(UNSAFE);
    }
    Ok(files)
}

async fn install(scratch: &Path, stop: &watch::Receiver<bool>) -> Result<()> {
    let npm = tools::locate("npm")?;
    let home = tools::home()?;
    let mut cmd = Command::new(npm);
    cmd.env_clear()
        .env("HOME", scratch)
        .env("PATH", tools::cli_path())
        .env("CI", "1")
        .env("npm_config_cache", home.join(".npm"))
        .env("npm_config_logs_dir", scratch.join("logs"))
        .env("npm_config_userconfig", "/dev/null")
        .env("npm_config_update_notifier", "false")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0");
    let args = [
        "ci",
        "--offline",
        "--ignore-scripts",
        "--include=dev",
        "--no-audit",
        "--no-fund",
        "--git=/usr/bin/false",
    ]
    .map(String::from);
    let mut cancel = stop.clone();
    if *cancel.borrow() {
        return Err("STOPPED");
    }
    let child::AgentChild {
        stdin,
        mut stdout,
        mut stderr,
        mut guard,
    } = child::spawn_command(cmd, &args, scratch).map_err(|_| UNAVAILABLE_DEPS)?;
    drop(stdin);
    // Neither registry URLs nor npm diagnostics are part of a room report.
    let result = tokio::select! {
        biased;
        _=cancel.changed()=>Err("STOPPED"),
        status=timeout(Duration::from_secs(90),async {
            let mut out=tokio::io::sink();
            let mut err=tokio::io::sink();
            tokio::try_join!(guard.leader(),tokio::io::copy(&mut stdout,&mut out),tokio::io::copy(&mut stderr,&mut err))
        })=>match status {Ok(Ok((exit,_,_))) if exit.success()=>Ok(()),_=>Err(UNAVAILABLE_DEPS)}
    };
    guard.stop().await.map_err(|_| FAILED)?;
    result
}

/// Called after isolation::resume verified the registered checkout. Only
/// tracked, unchanged manifests are used, including workspace packages.
pub(crate) async fn prepare(root: &Path, stop: &watch::Receiver<bool>) -> Result<Option<Lease>> {
    if !root.join("package-lock.json").exists() || !root.join("package.json").exists() {
        return Ok(None);
    }
    let dest = root.join("node_modules");
    match dest.symlink_metadata() {
        Ok(m) if m.is_dir() => return Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        _ => return Err(UNSAFE),
    }
    let git = Git::new(root);
    if git
        .exec(&["check-ignore", "-q", "--", "node_modules/"], None)
        .await?
        .0
        != 0
        || !git
            .run(&["ls-files", "--", "node_modules"])
            .await?
            .is_empty()
    {
        return Err(UNSAFE);
    }
    let manifests = files(root)?;
    let mut paths = vec!["ls-files", "--error-unmatch", "--"];
    paths.extend(manifests.iter().map(|(name, _)| name.as_str()));
    git.run(&paths).await?;
    let mut diff = vec![
        "diff",
        "--quiet",
        "--no-ext-diff",
        "--no-textconv",
        "HEAD",
        "--",
    ];
    diff.extend_from_slice(&paths[3..]);
    if git.exec(&diff, None).await?.0 != 0 {
        return Err(CHANGED);
    }
    let disk = statvfs(root).map_err(|_| UNAVAILABLE_DEPS)?;
    if u128::from(disk.blocks_available()) * u128::from(disk.fragment_size())
        < 3 * 1024 * 1024 * 1024
    {
        return Err(UNAVAILABLE_DEPS);
    }
    let temp = tempfile::Builder::new()
        .prefix(".npm-check-")
        .tempdir_in(root.parent().ok_or(UNSAFE)?)
        .map_err(|_| FAILED)?;
    let scratch = temp.path();
    for (name, bytes) in &manifests {
        let path = scratch.join(name);
        fs::create_dir_all(path.parent().ok_or(UNSAFE)?).map_err(|_| FAILED)?;
        fs::write(path, bytes).map_err(|_| FAILED)?;
    }
    install(scratch, stop).await?;
    let staged = scratch.join("node_modules");
    if !staged.is_dir() {
        return Ok(None);
    }
    if files(root)? != manifests
        || dest.symlink_metadata().is_ok()
        || root.canonicalize().as_deref().ok() != Some(root)
    {
        return Err(CHANGED);
    }
    if *stop.borrow() {
        return Err("STOPPED");
    }
    let lease = tokio::task::spawn_blocking(move || {
        let _keep = temp;
        fingerprint(&staged)?;
        if dest.symlink_metadata().is_ok() {
            return Err(CHANGED);
        }
        fs::rename(&staged, &dest).map_err(|_| FAILED)?;
        Ok::<_, &'static str>(Lease {
            stamp: fingerprint(&dest)?,
            path: dest,
        })
    })
    .await
    .map_err(|_| FAILED)??;
    Ok(Some(lease))
}
