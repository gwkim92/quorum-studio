//! Resolve a verification request to a fixed argv. Linked tests additionally
//! require a live full-access review grant for that exact checkout.
use super::*;
use crate::studio::classic::devtools;
use std::os::unix::fs::MetadataExt;

const DENIED: &str = "PERMISSION_REQUIRED";
const FILE_LIMIT: u64 = 512 * 1024;

pub(super) enum Check {
    Command(Vec<String>),
    ListFiles(Vec<String>),
    Syntax { argv: Vec<String>, source: String },
}

pub(super) fn resolve_command_cwd(
    base: &Path,
    related: &[PathBuf],
    requested: Option<&str>,
) -> Result<PathBuf> {
    let raw = checked(requested.unwrap_or("."), 2500)?;
    let path = Path::new(raw);
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(DENIED);
    }
    let candidate = base.join(path);
    // Stored paths are canonical. Compare the lexical path as well, so that
    // a symlink into a different checkout cannot silently change the scope.
    let canonical = candidate.canonicalize().map_err(|_| DENIED)?;
    if !(candidate.starts_with(base) || related.contains(&candidate))
        || !candidate.is_dir()
        || canonical != candidate
    {
        return Err(DENIED);
    }
    Ok(canonical)
}

pub(super) fn selects_cargo_packages(command: &str) -> bool {
    let mut args = command.split_ascii_whitespace();
    args.next() == Some("cargo")
        && args.next() == Some("test")
        && args.take_while(|&a| a != "--").any(|arg| {
            let flag = arg.split('=').next().unwrap_or_default();
            matches!(flag, "--workspace" | "--all" | "--package" | "--exclude")
                || flag.starts_with('-') && !flag.starts_with("--") && flag.contains('p')
        })
}

// A member has its own Cargo.toml but can still select its siblings. Ask
// Cargo itself outside the Studio lock, with the test runner's isolation.
pub(super) async fn check_cargo_workspace(
    root: &Path,
    stop: watch::Receiver<bool>,
    seconds: u64,
) -> Result<()> {
    let command = "cargo locate-project --workspace --message-format plain";
    let argv = command
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect();
    let result = run_read_only_verify(
        root,
        command,
        Check::Command(argv),
        stop,
        seconds.min(10),
        None,
    )
    .await?;
    if result["ok"] != true
        || result["truncated"] != false
        || result["stdout"].as_str() != root.join("Cargo.toml").to_str()
    {
        return Err(DENIED);
    }
    Ok(())
}

// The shared argv policy rejects absolute paths and traversal. Also check
// existing path components of explicit test operands, including flag values.
// Ordinary filters and package names need not exist on disk.
pub(super) fn linked_test_args(root: &Path, command: &str) -> Result<()> {
    let parts = command.split_ascii_whitespace().collect::<Vec<_>>();
    let args = test_args(&parts).ok_or(DENIED)?;
    // Do not let a package runner walk up to an unrelated parent project.
    let manifest = match parts.as_slice() {
        ["npm" | "pnpm" | "yarn" | "npx", ..] | ["bun", "run", ..] => Some("package.json"),
        ["cargo", ..] => Some("Cargo.toml"),
        ["swift", ..] => Some("Package.swift"),
        _ => None,
    };
    if let Some(name) = manifest {
        let meta = root.join(name).symlink_metadata().map_err(|_| DENIED)?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(DENIED);
        }
    }
    // Do not let package managers redirect a test to another workspace.
    // After the separator these are arguments to the test script itself.
    if matches!(parts[0], "npm" | "npx" | "pnpm" | "yarn" | "bun")
        && args.iter().take_while(|&&arg| arg != "--").any(|arg| {
            let flag = arg.split('=').next().unwrap_or_default();
            matches!(
                flag,
                "--ws"
                    | "--workspace"
                    | "--workspaces"
                    | "--workspace-root"
                    | "--include-workspace-root"
                    | "--recursive"
                    | "--dir"
                    | "--top-level"
                    | "--filter"
                    | "--filter-prod"
            ) || flag.starts_with('-')
                && !flag.starts_with("--")
                && flag.contains(['w', 'F', 'r', 'C', 'T'])
        })
    {
        return Err(DENIED);
    }
    let pytest = matches!(
        parts.as_slice(),
        ["pytest", ..] | ["python" | "python3", "-m", "pytest", ..]
    );
    for (index, &arg) in args.iter().enumerate() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        // Do not delegate to a supplied reporter module, output file or tool.
        if matches!(key, "--test-reporter-destination" | "-exec" | "-toolexec")
            || (key == "--test-reporter"
                && inline.or_else(|| args.get(index + 1).copied()) != Some("tap"))
        {
            return Err(DENIED);
        }
        let path = if arg.starts_with('-') {
            let Some(value) = inline else { continue };
            value
        } else if pytest {
            arg.split_once("::").map_or(arg, |(path, _)| path)
        } else {
            arg
        };
        if !options::plain(path) {
            return Err(DENIED);
        }
        let mut candidate = root.to_owned();
        for part in Path::new(path).components() {
            candidate.push(part);
            match candidate.symlink_metadata() {
                Ok(meta) if meta.is_dir() || meta.is_file() && meta.nlink() == 1 => (),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                _ => return Err(DENIED),
            }
        }
    }
    Ok(())
}

pub(super) fn split_git_c(command: &str) -> Option<(&str, String)> {
    let parts = command.split_ascii_whitespace().collect::<Vec<_>>();
    if command != parts.join(" ") {
        return None;
    }
    match parts.as_slice() {
        ["git", "-C", dir, rest @ ..] if !rest.is_empty() && !dir.starts_with('-') => {
            Some((*dir, format!("git {}", rest.join(" "))))
        }
        _ => None,
    }
}

// These commands need host-side path checks and output filtering. Do not add
// them to is_read_only_verify_command, which also approves provider shells.
pub(super) fn source_name(name: &str) -> bool {
    crate::source::allowed(name)
        && !name.starts_with('-')
        && !crate::studio::classic::rooms::contains_credential(name)
        && !name.split('/').any(|part| {
            let part = part.to_ascii_lowercase();
            [
                "secret",
                "credential",
                "password",
                "private_key",
                "private-key",
                "tfvars",
                "tfstate",
                "tfplan",
                "api_key",
                "api-key",
            ]
            .iter()
            .any(|pattern| part.contains(pattern))
                || part.split(['.', '-', '_']).any(|word| word == "token")
        })
}

pub(super) fn source_path(root: &Path, cwd: &Path, path: &str) -> Result<String> {
    if path.starts_with('-')
        || !path
            .chars()
            .all(|ch| ch.is_alphanumeric() || "/._-".contains(ch))
        || path.split('/').any(|part| part == "..")
    {
        return Err(DENIED);
    }
    let full = cwd.join(path);
    let name = full
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .filter(|name| source_name(name))
        .ok_or(DENIED)?;
    Ok(name.to_owned())
}

// Accept just the single-input SHA-256 forms. Never pass these arguments
// to a provider shell or look up a checksum executable on PATH.
pub(super) fn checksum_path(command: &str) -> Result<Option<&str>> {
    if !matches!(
        command.split_ascii_whitespace().next(),
        Some("shasum" | "sha256sum")
    ) {
        return Ok(None);
    }
    let parts = command.split_ascii_whitespace().collect::<Vec<_>>();
    if denied_command(command) || command != parts.join(" ") {
        return Err(DENIED);
    }
    match parts.as_slice() {
        ["shasum", "-a", "256", path]
        | ["shasum", "-a", "256", "--", path]
        | ["sha256sum", path]
        | ["sha256sum", "--", path] => Ok(Some(path)),
        _ => Err(DENIED),
    }
}

pub(crate) async fn checksum_digest(root: &Path, cwd: &Path, path: &str) -> Result<String> {
    let name = source_path(root, cwd, path)?;
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        resolve_command_cwd(&root, &[], None)?;
        crate::undo::file_sha256(&root, &name)
    })
    .await
    .map_err(|_| DENIED)?
    .map_err(|_| DENIED)
}

pub(super) async fn checksum(root: &Path, cwd: &Path, command: &str, path: &str) -> Result<Value> {
    let start = Instant::now();
    let hash = checksum_digest(root, cwd, path).await?;
    Ok(json!({
        "ok": true, "command": command, "cwd": cwd, "exitCode": 0,
        "durationMs": start.elapsed().as_millis(), "truncated": false,
        "stdout": format!("{hash}  {path}\n"), "stderr": "",
        "_testExecution": {"format":"command","sha256":hash},
    }))
}

fn list_paths<'a>(parts: &[&'a str]) -> Result<Vec<&'a str>> {
    let mut paths = Vec::new();
    let mut options = true;
    for &arg in parts {
        if options {
            match arg {
                "--cached" | "-c" | "--full-name" => continue,
                "--" => {
                    options = false;
                    continue;
                }
                _ => options = false,
            }
        }
        let path = arg.strip_suffix('/').unwrap_or(arg);
        let path = path.strip_prefix("./").unwrap_or(path);
        if path != "."
            && (!source_name(path)
                || !path
                    .chars()
                    .all(|c| c.is_alphanumeric() || "/._-".contains(c)))
        {
            return Err(DENIED);
        }
        paths.push(arg);
    }
    Ok(paths)
}

pub(super) fn listed_files(bytes: &[u8]) -> String {
    bytes
        .split_inclusive(|b| *b == 0)
        .filter_map(|row| row.strip_suffix(&[0]).and_then(crate::source::regular))
        .filter(|name| source_name(name) && !denied_command(name))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) async fn git_check(root: &Path, command: &str) -> Result<Check> {
    let parts = command.split_ascii_whitespace().collect::<Vec<_>>();
    if denied_command(command) || command != parts.join(" ") {
        return Err(DENIED);
    }
    let listing = match parts.as_slice() {
        ["git", "ls-files", rest @ ..] => Some(list_paths(rest)?),
        _ if safe_verify_git(&parts) => None,
        _ => return Err(DENIED),
    };
    devtools::check_verification_repo(root).await?;
    let mut argv = vec!["git", "--no-pager", "--no-replace-objects"];
    argv.extend_from_slice(devtools::VERIFY_GIT_OPTIONS);
    argv.extend([
        "-c",
        "log.showSignature=false",
        "-c",
        "format.pretty=medium",
    ]);
    argv.push(parts[1]);
    if let Some(paths) = listing {
        // Only index entries, never untracked files or links. NUL records
        // let the caller drop incomplete or sensitive names before returning.
        argv.extend(["--stage", "-z", "--"]);
        argv.extend(paths);
        return Ok(Check::ListFiles(
            argv.into_iter().map(str::to_owned).collect(),
        ));
    }
    match parts[1] {
        "status" => argv.push("--ignore-submodules=all"),
        "diff" | "log" | "show" => {
            argv.extend(["--no-ext-diff", "--no-textconv"]);
            argv.extend(["--ignore-submodules=all", "--submodule=short"]);
        }
        _ => {}
    }
    argv.extend_from_slice(&parts[2..]);
    Ok(Check::Command(
        argv.into_iter().map(str::to_owned).collect(),
    ))
}

fn local_text(root: &Path, relative: &str) -> Result<String> {
    let path = root.join(relative);
    let meta = path.symlink_metadata().map_err(|_| DENIED)?;
    if !meta.is_file() || meta.nlink() != 1 || path.canonicalize().ok().as_ref() != Some(&path) {
        return Err(DENIED);
    }
    quorum_files::read_bounded(&path, FILE_LIMIT).map_err(|_| DENIED)
}

async fn original(root: &Path, base: &str, relative: &str) -> Result<String> {
    let object = format!("{base}:{relative}");
    let args = [
        devtools::VERIFY_GIT_OPTIONS,
        &["--no-replace-objects", "cat-file", "blob", &object],
    ]
    .concat();
    let (bytes, cut) = crate::tools::git_bytes(root, &args, FILE_LIMIT)
        .await
        .map_err(|_| DENIED)?;
    if cut {
        return Err(DENIED);
    }
    String::from_utf8(bytes).map_err(|_| DENIED)
}

// File names confer no authority. Require a single Node entry under a
// tooling directory, with no shell, arguments, npm config or lifecycle.
fn entry<'a>(package: &'a Value, name: &str) -> Result<&'a str> {
    let scripts = package["scripts"].as_object().ok_or(DENIED)?;
    if scripts.contains_key(&format!("pre{name}")) || scripts.contains_key(&format!("post{name}")) {
        return Err(DENIED);
    }
    let relative = scripts
        .get(name)
        .and_then(Value::as_str)
        .and_then(|cmd| cmd.strip_prefix("node "))
        .ok_or(DENIED)?;
    let (dir, file) = relative.split_once('/').ok_or(DENIED)?;
    let (stem, ext) = file.rsplit_once('.').ok_or(DENIED)?;
    if !matches!(dir, "tools" | "scripts")
        || !matches!(ext, "mjs" | "cjs" | "js")
        || stem.is_empty()
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(DENIED);
    }
    Ok(relative)
}

pub(super) fn static_check_name(command: &str) -> Result<&str> {
    let name = command.strip_prefix("npm run ").ok_or(DENIED)?;
    // A verification namespace limits what may be requested. It does
    // not authorize npm or anything the working copy declares on its own.
    let (kind, suffix) = name.split_once(':').ok_or(DENIED)?;
    if !matches!(kind, "check" | "verify" | "lint")
        || !suffix.split(':').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        })
        || denied_command(command)
    {
        return Err(DENIED);
    }
    Ok(name)
}

pub(super) async fn static_check_argv(
    root: &Path,
    base: Option<&str>,
    command: &str,
) -> Result<Vec<String>> {
    let name = static_check_name(command)?;
    let base = base
        .filter(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(DENIED)?;
    devtools::check_verification_repo(root).await?;
    let manifest = original(root, base, "package.json").await?;
    let package: Value = serde_json::from_str(&manifest).map_err(|_| DENIED)?;
    let relative = entry(&package, name)?;
    let source = original(root, base, relative).await?;
    if local_text(root, "package.json")? != manifest || local_text(root, relative)? != source {
        return Err(DENIED);
    }
    // Node denies writes, child processes, workers and native addons by
    // default in permission mode. A check needing those requires other grants.
    let dir = root
        .to_str()
        .filter(|s| !s.contains(['*', ',']))
        .ok_or(DENIED)?;
    let mut argv = vec![
        "node".into(),
        "--permission".into(),
        format!("--allow-fs-read={dir}"),
    ];
    // JS/TS resolvers probe <dir>.<ext> before <dir>/index.<ext>. For a
    // package at the workspace root these are *outside* it. Permit the exact
    // negative probes only, never a sibling file, a symlink or the parent.
    for ext in [
        "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "d.ts", "d.mts", "d.cts", "json",
    ] {
        let path = format!("{dir}.{ext}");
        if std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            argv.push(format!("--allow-fs-read={path}"));
        }
    }
    argv.push(relative.to_owned());
    Ok(argv)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn cargo_package_selection_requires_the_linked_workspace_root() {
        for command in [
            "cargo test --workspace",
            "cargo test --all",
            "cargo test -p sibling",
            "cargo test -qpsibling",
            "cargo test --package=sibling",
        ] {
            assert!(selects_cargo_packages(command), "{command}");
        }
        assert!(!selects_cargo_packages("cargo test --all-features"));
        assert!(!selects_cargo_packages("cargo test -- --workspace"));
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let child = root.join("member");
        fs::create_dir_all(child.join("src")).unwrap();
        fs::write(child.join("src/lib.rs"), "").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"member\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        fs::write(
            child.join("Cargo.toml"),
            "[package]\nname = \"member\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let (_tx, stop) = watch::channel(false);
        check_cargo_workspace(&root, stop.clone(), 10)
            .await
            .unwrap();
        assert_eq!(check_cargo_workspace(&child, stop, 10).await, Err(DENIED));
        assert!(!root.join("Cargo.lock").exists());
    }

    #[test]
    fn linked_package_tests_require_their_own_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("linked");
        fs::create_dir(&root).unwrap();
        for (command, name) in [("npm test", "package.json"), ("cargo test", "Cargo.toml")] {
            let parent = tmp.path().join(name);
            fs::write(&parent, "").unwrap();
            assert_eq!(linked_test_args(&root, command), Err(DENIED));
            std::os::unix::fs::symlink(&parent, root.join(name)).unwrap();
            assert_eq!(linked_test_args(&root, command), Err(DENIED));
            fs::remove_file(root.join(name)).unwrap();
            fs::write(root.join(name), "").unwrap();
            assert!(linked_test_args(&root, command).is_ok());
        }
    }

    #[test]
    fn linked_test_operands_do_not_follow_file_or_directory_links() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("linked");
        fs::create_dir(&root).unwrap();
        fs::write(tmp.path().join("outside.mjs"), "").unwrap();
        symlink(tmp.path(), root.join("alias")).unwrap();
        symlink(tmp.path().join("outside.mjs"), root.join("file.mjs")).unwrap();
        fs::hard_link(tmp.path().join("outside.mjs"), root.join("hard.mjs")).unwrap();
        fs::write(root.join("inside.mjs"), "").unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        fs::write(root.join("Cargo.toml"), "").unwrap();
        for command in [
            "node --test --test-reporter=tap inside.mjs",
            "npm run test:unit -- --filter abc",
            "cargo test -p my-library module::case",
        ] {
            assert!(review_test(command));
            assert!(linked_test_args(&root, command).is_ok());
        }
        for command in [
            "node --test alias/outside.mjs",
            "npm test --workspaces",
            "npm test --workspace=sibling",
            "npm test -wsibling",
            "pnpm test --filter sibling",
            "pnpm test -Fsibling",
            "yarn test --top-level",
            "node --test file.mjs",
            "node --test hard.mjs",
            "node --test --test-reporter=file.mjs",
            "node --test --test-reporter inside.mjs",
            "node --test --test-reporter-destination=inside.mjs",
            "go test -exec=sh",
            "pytest file.mjs::case",
        ] {
            assert_eq!(linked_test_args(&root, command), Err(DENIED), "{command}");
        }
    }

    #[test]
    fn checksum_has_exactly_one_operand_and_no_shell_or_manifest_mode() {
        for command in [
            "shasum -a 256 data",
            "shasum -a 256 -- data",
            "sha256sum data",
            "sha256sum -- data",
        ] {
            assert_eq!(checksum_path(command), Ok(Some("data")));
        }
        for command in [
            "sha256sum",
            "shasum -a 1 data",
            "sha256sum -c data",
            "shasum -c data",
            "sha256sum file other",
            "shasum -a 256 file && echo ok",
            "sha256sum -",
            "sha256sum -- -c",
            "sha256sum data;true",
            "sha256sum $(id)",
            "sha256sum a*",
            "sha256sum ../file",
            "sha256sum /etc/passwd",
            "sha256sum .git/config",
            "sha256sum .env",
            "sha256sum private.key",
            "sha256sum dev.tfvars",
            "sha256sum credentials.json",
        ] {
            let home = Path::new("/project");
            let parsed = checksum_path(command)
                .and_then(|p| source_path(home, home, p.ok_or("UNRECOGNIZED")?));
            assert_eq!(parsed, Err(DENIED), "{command}");
        }
    }

    #[tokio::test]
    async fn checksum_reads_exact_bytes_without_following_links_or_returning_contents() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let root = root.as_path();
        let output = root.join("output");
        fs::create_dir(&output).unwrap();
        let bytes = b"PRIVATE_MARKER\0\xff\r\n";
        fs::write(output.join("receipt"), bytes).unwrap();
        let result = checksum(root, &output, "sha256sum receipt", "receipt")
            .await
            .unwrap();
        assert_eq!(
            result["stdout"],
            "9f055b689d67d753e948eebc7e40ee994ce066bb0b6ea2028012e72663785e51  receipt\n"
        );
        assert!(!result.to_string().contains("PRIVATE_MARKER"));
        std::os::unix::fs::symlink(&output, root.join("alias")).unwrap();
        std::os::unix::fs::symlink(output.join("receipt"), root.join("link")).unwrap();
        fs::write(output.join("linked"), bytes).unwrap();
        fs::hard_link(output.join("linked"), root.join("hard")).unwrap();
        fs::File::create(root.join("large"))
            .unwrap()
            .set_len(8 * 1024 * 1024 + 1)
            .unwrap();
        for name in [
            "alias/receipt",
            "link",
            "hard",
            "output/linked",
            "large",
            "output",
            "absent",
        ] {
            assert_eq!(
                checksum(root, root, &format!("sha256sum {name}"), name).await,
                Err(DENIED),
                "{name}"
            );
        }
    }

    #[test]
    fn check_alias_cannot_admit_shell_arguments_or_lifecycle() {
        for scripts in [
            json!({"verify:one":"node lib/check.mjs"}),
            json!({"verify:one":"node tools/check-x.mjs && echo unsafe"}),
            json!({"verify:one":"node tools/check-x.mjs --fix"}),
            json!({"verify:one":"node -e x"}),
            json!({"verify:one":"node ../tools/check-x.mjs"}),
            json!({"verify:one":"node tools/check-x.mjs", "preverify:one":"echo pre"}),
            json!({"verify:one":"node tools/check-x.mjs", "postverify:one":"echo post"}),
        ] {
            assert!(
                entry(&json!({"scripts":scripts}), "verify:one").is_err(),
                "{scripts}"
            );
        }
    }

    #[tokio::test]
    async fn static_checks_use_original_alias_and_unchanged_entry_without_npm() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let root = home.join("project");
        fs::create_dir(&root).unwrap();
        fs::write(home.join("project.js"), "outside").unwrap();
        std::os::unix::fs::symlink(home.join("missing"), home.join("project.ts")).unwrap();
        let git = |args: &[&str]| {
            let o = std::process::Command::new("git")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
            String::from_utf8(o.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        let manifest = json!({"scripts":{
            "check:boundaries":"node tools/check-boundaries.mjs",
            "architecture":"node tools/check-boundaries.mjs",
            "verify:graph":"node tools/check-boundaries.mjs",
            "lint:structure":"node tools/architecture.mjs",
            "verify:unsafe":"node tools/check-boundaries.mjs && echo unsafe",
            "verify:write":"node tools/check-write.mjs",
            "verify:spawn":"node tools/check-spawn.mjs"
        }})
        .to_string();
        let package = root.join("package.json");
        let entry_path = root.join("tools/check-boundaries.mjs");
        fs::create_dir(root.join("tools")).unwrap();
        fs::write(&package, &manifest).unwrap();
        fs::write(&entry_path, "console.log('checked')").unwrap();
        fs::write(
            root.join("tools/architecture.mjs"),
            "console.log('checked')",
        )
        .unwrap();
        fs::write(
            root.join("tools/check-write.mjs"),
            "import {writeFileSync} from 'node:fs'; writeFileSync('bad', 'x')",
        )
        .unwrap();
        fs::write(
            root.join("tools/check-spawn.mjs"),
            "import {execFileSync} from 'node:child_process'; execFileSync(process.execPath, ['-v'])",
        ).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "fixture"]);
        let base = git(&["rev-parse", "HEAD"]);
        let (tx, rx) = watch::channel(false);
        for alias in [
            "check:boundaries",
            "lint:structure",
            "verify:graph",
            "verify:write",
            "verify:spawn",
        ] {
            let command = format!("npm run {alias}");
            assert!(review_check(&command));
            assert!(!review_test(&command));
            let argv = static_check_argv(&root, Some(&base), &command)
                .await
                .unwrap();
            assert_eq!(argv[0], "node");
            for (suffix, allowed) in [("js", false), ("ts", false), ("mjs", true)] {
                assert_eq!(
                    argv.contains(&format!("--allow-fs-read={}.{suffix}", root.display())),
                    allowed
                );
            }
            let result =
                run_read_only_verify(&root, &command, Check::Command(argv), rx.clone(), 10, None)
                    .await
                    .unwrap();
            if matches!(alias, "verify:write" | "verify:spawn") {
                assert_eq!(result["ok"], false);
                assert!(
                    result["stderr"]
                        .as_str()
                        .unwrap()
                        .contains("ERR_ACCESS_DENIED"),
                    "{result}"
                );
                assert!(!root.join("bad").exists());
            } else {
                assert_eq!(result["stdout"], "checked", "{result}");
            }
        }
        drop(tx);
        for alias in [
            "architecture",
            "verify:missing",
            "check:",
            "verify:unsafe",
            "check:boundaries -- --fix",
        ] {
            assert!(
                static_check_argv(&root, Some(&base), &format!("npm run {alias}"))
                    .await
                    .is_err()
            );
        }
        let command = "npm run check:boundaries";
        for unfixed in [None, Some("HEAD"), Some("HEAD~1"), Some("abc1234")] {
            assert!(static_check_argv(&root, unfixed, command).await.is_err());
        }
        fs::write(&package, format!("{manifest}\n")).unwrap();
        assert!(
            static_check_argv(&root, Some(&base), command)
                .await
                .is_err()
        );
        fs::write(&package, &manifest).unwrap();
        fs::write(&entry_path, "console.log('changed')").unwrap();
        git(&["commit", "-qam", "untrusted child commit"]);
        assert!(
            static_check_argv(&root, Some(&base), command)
                .await
                .is_err()
        );
        fs::rename(&entry_path, root.join("other")).unwrap();
        fs::write(root.join("other"), "console.log('checked')").unwrap();
        std::os::unix::fs::symlink(root.join("other"), &entry_path).unwrap();
        assert!(
            static_check_argv(&root, Some(&base), command)
                .await
                .is_err()
        );
    }
}

#[cfg(test)]
#[tokio::test]
async fn a_question_of_an_agent_starts_no_program_of_an_inner_repository() {
    let project = crate::undo::inner::Inner::new();
    project.edit(200);
    project.save();
    for form in ["short", "log", "diff"] {
        project.git(&["config", "diff.submodule", form]);
        project.edit(300);
        for command in [
            "git status --short",
            "git diff",
            "git diff HEAD~1 HEAD",
            "git show HEAD",
            "git log --stat -n 2",
        ] {
            let Check::Command(argv) = git_check(&project.root, command).await.unwrap() else {
                panic!("{command}");
            };
            let args: Vec<_> = argv[1..].iter().map(String::as_str).collect();
            crate::tools::git_bytes(&project.root, &args, 8192)
                .await
                .unwrap();
            assert_eq!(project.started(), [""; 0], "{form}: {command}");
        }
    }
}

#[cfg(test)]
#[test]
fn managed_listing_only_allows_literal_index_paths() {
    assert!(!only_verifies("git ls-files terraform/dev scripts/"));
    assert!(list_paths(&["--cached", "--full-name", "--", "terraform/dev", "scripts/"]).is_ok());
    for path in [
        "..",
        "../a",
        "a/../b",
        "/tmp",
        ":(glob)foo",
        "*.tf",
        "[a-z]",
        "x?",
        "a;b",
        "--others",
        "--recurse-submodules",
        "--format=x",
        "--exclude-from=x",
        ".env",
        "credentials.json",
        "private.pem",
        "x/.ssh",
        "secrets",
        "dev.tfvars",
        "terraform.tfstate",
    ] {
        assert!(list_paths(&[path]).is_err(), "{path}");
        assert!(list_paths(&["--", path]).is_err(), "{path}");
    }
    assert_eq!(
        listed_files(
            b"100644 abc 0\tgood.tf\0\
                       100644 abc 0\tsecrets/a.tf\0\
                       100644 abc 0\tbad\nname.tf\0\
                       120000 abc 0\tlink.sh\0\
                       100644 abc 0\ttruncated"
        ),
        "good.tf"
    );
}
