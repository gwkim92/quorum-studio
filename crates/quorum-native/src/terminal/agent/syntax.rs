//! Single-file parsers receive a private snapshot and a constant file name.
//! Neither the checked-out file nor a sibling module is ever a CLI argument.
use super::*;
use std::io::Read;

const DENIED: &str = "PERMISSION_REQUIRED";

pub(super) fn requested(command: &str) -> bool {
    matches!(
        command.split_ascii_whitespace().next(),
        Some("bash" | "tofu" | "terraform")
    )
}

pub(super) fn check(root: &Path, cwd: &Path, command: &str) -> Result<Check> {
    let parts = command.split_ascii_whitespace().collect::<Vec<_>>();
    if denied_command(command) || command != parts.join(" ") {
        return Err(DENIED);
    }
    let (path, argv) = match parts.as_slice() {
        ["bash", "-n", path] | ["bash", "-n", "--", path]
            if path.ends_with(".sh") || path.ends_with(".bash") =>
        {
            (
                *path,
                vec!["bash", "--noprofile", "--norc", "-n", "--", "source.sh"],
            )
        }
        [tool @ ("tofu" | "terraform"), "fmt", flags @ .., path]
            if path.ends_with(".tf") || (*tool == "tofu" && path.ends_with(".tofu")) =>
        {
            if !flags.contains(&"-check")
                || flags
                    .iter()
                    .any(|arg| !matches!(*arg, "-check" | "-diff" | "-write=false" | "-no-color"))
            {
                return Err(DENIED);
            }
            let mut argv = vec![*tool, "fmt", "-check", "-write=false", "-no-color"];
            if flags.contains(&"-diff") {
                argv.push("-diff");
            }
            argv.push(if path.ends_with(".tofu") {
                "source.tofu"
            } else {
                "source.tf"
            });
            (*path, argv)
        }
        _ => return Err(DENIED),
    };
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
        .filter(|name| verification::source_name(name))
        .ok_or(DENIED)?;
    // read_text walks each component with O_NOFOLLOW, and checks the opened
    // file's type, link count, size and UTF-8 before returning any bytes.
    let source = crate::undo::read_text(root, name, 512 * 1024).map_err(|_| DENIED)?;
    Ok(Check::Syntax {
        argv: argv.into_iter().map(str::to_owned).collect(),
        source,
    })
}

// Do not run project-local tools, version manager shims or shell wrappers.
// A user's PATH (including tool dirs under HOME) is not a trust boundary.
pub(super) fn binary(tool: &str) -> Result<PathBuf> {
    if tool == "bash" {
        return Ok(PathBuf::from("/bin/bash"));
    }
    let dirs = ["/opt/homebrew", "/usr/local", "/usr"];
    let path = dirs
        .iter()
        .map(|dir| Path::new(dir).join("bin").join(tool))
        .find(|file| crate::tools::executable(file))
        .ok_or("CLI_MISSING")?
        .canonicalize()
        .map_err(|_| DENIED)?;
    if !dirs.iter().any(|dir| path.starts_with(dir)) {
        return Err(DENIED);
    }
    // The common shell wrappers may install a toolchain or read a project
    // version file on startup. Only allow native executables here.
    let mut magic = [0u8; 4];
    std::fs::File::open(&path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(|_| DENIED)?;
    if !matches!(
        u32::from_be_bytes(magic),
        0x7f454c46 | 0xcffaedfe | 0xcafebabe | 0xcafebabf
    ) {
        return Err(DENIED);
    }
    Ok(path)
}

// Compiler diagnostics and unified diff bodies can quote credentials. Return
// only line numbers and hunk ranges, not arbitrary source or error text.
pub(super) fn output(stdout: &[u8], stderr: &[u8], code: Option<i32>) -> (String, String) {
    let ranges = String::from_utf8_lossy(stdout)
        .lines()
        .filter(|line| {
            line.starts_with("@@ -")
                && line.ends_with(" @@")
                && line
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"@ +-,".contains(&b))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let message = match code {
        Some(0) => String::new(),
        Some(3) => "Formatting differs".to_owned(),
        _ => {
            let errors = String::from_utf8_lossy(stderr);
            let line = errors
                .lines()
                .filter_map(|s| s.split_once(" line "))
                .filter_map(|(_, tail)| tail.split([',', ':']).next()?.parse::<u32>().ok())
                .next();
            line.map_or_else(
                || "Check failed".to_owned(),
                |n| format!("Check failed at line {n}"),
            )
        }
    };
    (ranges, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parser_accepts_one_plain_file_in_scope_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir(root.join("scripts")).unwrap();
        let path = root.join("scripts/check.sh");
        fs::write(&path, "false").unwrap();
        fs::write(root.join("main.tf"), "locals {}").unwrap();
        fs::write(root.join("secrets.sh"), "false").unwrap();
        fs::write(root.join("terraform.tfvars"), "key = 1").unwrap();
        fs::write(root.join("bad.sh"), b"\0binary").unwrap();
        fs::write(root.join("large.sh"), vec![1; 512 * 1024 + 1]).unwrap();
        fs::write(root.join("original.sh"), "false").unwrap();
        fs::hard_link(root.join("original.sh"), root.join("hard.sh")).unwrap();
        std::os::unix::fs::symlink(&path, root.join("link.sh")).unwrap();
        std::os::unix::fs::symlink(root.join("scripts"), root.join("linked")).unwrap();

        for command in [
            "bash -n scripts/check.sh",
            "bash -n -- ./scripts/check.sh",
            "tofu fmt -diff -check main.tf",
            "terraform fmt -check -write=false -no-color main.tf",
        ] {
            assert!(check(&root, &root, command).is_ok(), "{command}");
            assert!(!is_read_only_verify_command(command));
            assert!(!is_automatic_check(command));
        }
        assert!(check(&root, &root, &format!("bash -n {}", path.display())).is_ok());
        assert!(check(&root, &root.join("scripts"), "bash -n check.sh").is_ok());
        for command in [
            "bash scripts/check.sh",
            "bash -n -c scripts/check.sh",
            "bash -n scripts/check.sh ; id",
            "bash -n scripts/check.sh scripts/check.sh",
            "bash -n scripts/*.sh",
            "bash -n /bin/other.sh",
            "bash -n scripts/../scripts/check.sh",
            "bash -n secrets.sh",
            "bash -n link.sh",
            "bash -n hard.sh",
            "bash -n bad.sh",
            "bash -n large.sh",
            "bash -n linked/check.sh",
            "tofu fmt main.tf",
            "tofu fmt -check .",
            "tofu fmt -check -write=true main.tf",
            "tofu fmt -check -recursive main.tf",
            "tofu fmt -check terraform.tfvars",
            "tofu -chdir=/tmp fmt -check main.tf",
            "tofu validate",
            "terraform init",
            "terraform apply",
        ] {
            assert!(check(&root, &root, command).is_err(), "{command}");
        }
    }

    #[tokio::test]
    async fn formatter_checks_snapshot_without_returning_source() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let path = root.join("main.tf");
        let original = "locals {\n a=\"opaque-test-value\"\n}\n";
        let (_tx, rx) = watch::channel(false);
        for tool in ["tofu", "terraform"] {
            if binary(tool).is_err() {
                continue;
            }
            let command = format!("{tool} fmt -check -diff main.tf");
            for (text, code) in [
                (original, 3),
                ("locals {\n  a = 1\n}\n", 0),
                ("locals {\n  a = \n}\n", 2),
            ] {
                fs::write(&path, text).unwrap();
                let snapshot = check(&root, &root, &command).unwrap();
                let result = run_read_only_verify(&root, &command, snapshot, rx.clone(), 10)
                    .await
                    .unwrap();
                assert_eq!(result["exitCode"], code, "{result}");
                assert_eq!(fs::read_to_string(&path).unwrap(), text);
                assert!(!result.to_string().contains("opaque-test-value"));
                if code == 3 {
                    assert!(
                        result["stdout"].as_str().unwrap().starts_with("@@ -"),
                        "{result}"
                    );
                }
            }
        }
    }
}
