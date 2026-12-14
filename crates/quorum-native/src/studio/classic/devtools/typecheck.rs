//! Optional project compiler. Never run a package manager, install a package,
//! trust an inherited PATH shim, or execute a project tool from a basic scan.
use super::{Result, Value, code, json};
use crate::tools;
use quorum_process::child;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    time::timeout,
};

const UNAVAILABLE: &str = "DIAGNOSTICS_UNAVAILABLE";
fn compiler(root: &Path) -> Option<(PathBuf, Value)> {
    use std::os::unix::fs::MetadataExt;
    let config = crate::undo::read_text(root, "tsconfig.json", 2 * 1024 * 1024).ok()?;
    let modules = root.join("node_modules");
    if modules.canonicalize().ok()?.as_path() != modules {
        return None;
    }
    // Match the original tsc when Node is available. An installation with
    // only a standalone compiler must still work offline. In either case
    // the selected project executable requires confirmation before use.
    let order = if tools::locate("node").is_ok() {
        ["tsc", "tsgo"]
    } else {
        ["tsgo", "tsc"]
    };
    for name in order {
        let rel = format!("node_modules/.bin/{name}");
        let Ok(target) = root.join(&rel).canonicalize() else {
            continue;
        };
        if !target.starts_with(&modules)
            || !tools::executable(&target)
            || !target
                .metadata()
                .is_ok_and(|m| m.nlink() == 1 && m.len() <= 128 * 1024 * 1024)
        {
            continue;
        }
        let mut hash = Sha256::new();
        hash.update(target.as_os_str().as_encoded_bytes());
        hash.update(config.as_bytes());
        let mut file = std::fs::File::open(&target).ok()?;
        std::io::copy(&mut file, &mut hash).ok()?;
        return Some((
            target,
            json!({"path":rel,"name":name,"digest":format!("{:x}",hash.finalize())}),
        ));
    }
    None
}

async fn inspect(root: &Path) -> Result<Option<(PathBuf, Value)>> {
    let root = root.to_owned();
    super::super::project_read(move || Ok(compiler(&root))).await
}

pub(super) async fn choice(root: &Path) -> Result<Option<Value>> {
    Ok(inspect(root).await?.map(|(_, v)| v))
}

fn local<'a>(root: &Path, path: &'a str) -> Option<&'a str> {
    let rel = Path::new(path);
    let path = if rel.is_absolute() {
        rel.strip_prefix(root).ok()?.to_str()?
    } else {
        path.trim_start_matches("./")
    };
    code::allowed(path).then_some(path)
}

// Parse the location, not the last "): " on the line. TypeScript messages
// often contain function signatures with the same punctuation.
fn location(line: &str) -> Option<(&str, usize, usize, &str, &str)> {
    for (index, _) in line.match_indices("):") {
        let rest = line[index + 2..].trim_start();
        let Some((severity, message)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        let message = message.trim_start();
        if !matches!(severity, "error" | "warning") || !message.starts_with("TS") {
            continue;
        }
        let Some((path, position)) = line[..index].rsplit_once('(') else {
            continue;
        };
        let Some((ln, col)) = position.split_once(',') else {
            continue;
        };
        if let (Ok(ln), Ok(col)) = (ln.parse(), col.parse()) {
            return Some((path, ln, col, severity, message));
        }
    }
    None
}

fn parse(root: &Path, output: &str, success: bool, tool: &str) -> Result<Value> {
    let mut issues = Vec::new();
    let mut checked = 0usize;
    let mut skipped = 0usize;
    for line in output.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        let Some((path, ln, col, severity, message)) = location(line) else {
            if line.starts_with("error TS") || line.starts_with("warning TS") {
                let mut row = super::diagnostics::problem("tsconfig.json", 1, 1, line);
                if line.starts_with("warning") {
                    row["severity"] = json!("warning");
                }
                if issues.len() < 60 {
                    issues.push(row);
                } else {
                    skipped += 1;
                }
            } else if Path::new(line).is_absolute() && local(root, line).is_some() {
                checked += 1;
            }
            continue;
        };
        let Some(path) = local(root, path) else {
            skipped += 1;
            continue;
        };
        if issues.len() >= 60 {
            skipped += 1;
            continue;
        }
        let mut row = super::diagnostics::problem(path, ln, col, message);
        row["severity"] = json!(severity);
        issues.push(row);
    }
    if !success && issues.is_empty() {
        return Err(UNAVAILABLE);
    }
    Ok(
        json!({"tool":tool,"ok":success && issues.is_empty() && skipped==0,"count":issues.len(),
        "checkedFiles":checked.max(1),"skipped":skipped,"projectTypeChecked":true,"diagnostics":issues}),
    )
}

async fn read(stream: impl AsyncRead + Unpin) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

pub(super) async fn run(root: &Path, body: &Value) -> Result<Value> {
    if body["confirmed"] != true {
        return Err("CONFIRM_REQUIRED");
    }
    let (exe, info) = inspect(root).await?.ok_or(UNAVAILABLE)?;
    if body["projectCompiler"] != info {
        return Err("STALE_RUN");
    }
    let dir = tempfile::tempdir().map_err(|_| UNAVAILABLE)?;
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .env("PATH", tools::cli_path())
        .env("HOME", dir.path())
        .env("TMPDIR", dir.path())
        .env("LANG", "C")
        .env("NO_COLOR", "1")
        .env("npm_config_offline", "true");
    let args = [
        "--noEmit",
        "--pretty",
        "false",
        "--listFiles",
        "--incremental",
        "--tsBuildInfoFile",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain(std::iter::once(
        dir.path()
            .join("check.tsbuildinfo")
            .to_string_lossy()
            .into_owned(),
    ))
    .collect::<Vec<_>>();
    let child::AgentChild {
        stdin,
        stdout,
        stderr,
        mut guard,
    } = child::spawn_command(cmd, &args, root).map_err(|_| UNAVAILABLE)?;
    drop(stdin);
    let result = timeout(Duration::from_secs(15), async {
        tokio::try_join!(guard.leader(), read(stdout), read(stderr))
    })
    .await;
    guard.stop().await.map_err(|_| "CLEANUP")?;
    let (status, out, err) = result.map_err(|_| "TIMEOUT")?.map_err(|_| UNAVAILABLE)?;
    let raw = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    parse(
        root,
        &raw,
        status.success(),
        info["name"].as_str().ok_or(UNAVAILABLE)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_signatures_in_type_errors() {
        let output = "src/test(archived).ts(12,8):  error TS2322: Type '(s: string): boolean' cannot be assigned.";
        let v = parse(Path::new("/project"), output, false, "tsc").unwrap();
        assert_eq!(v["diagnostics"][0]["file"], "src/test(archived).ts");
        assert_eq!(v["diagnostics"][0]["line"], 12);
        assert_eq!(v["diagnostics"][0]["column"], 8);
        assert_eq!(
            v["diagnostics"][0]["message"],
            "TS2322: Type '(s: string): boolean' cannot be assigned."
        );
    }

    #[test]
    fn parses_project_errors_without_publishing_external_paths() {
        let root = Path::new("/tmp/project");
        let out = "/tmp/project/src/a.ts(3,2): error TS2322: Incorrect type\n../other.ts(1,1): error TS1234: private\n/tmp/project/src/a.ts\n/tmp/project/src/b.ts";
        let v = parse(root, out, false, "tsc").unwrap();
        assert_eq!(v["checkedFiles"], 2);
        assert_eq!(v["skipped"], 1);
        assert_eq!(v["diagnostics"][0]["file"], "src/a.ts");
        assert_eq!(v["diagnostics"][0]["line"], 3);
        assert!(parse(root, "unknown error", false, "tsc").is_err());
    }
}
