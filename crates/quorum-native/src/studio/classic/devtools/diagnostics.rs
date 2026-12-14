//! Syntax checks consume bounded source via stdin, never execute project
//! scripts, load build plugins or download packages.
use super::{Result, Value, code, json};
use crate::{tools, undo};
use quorum_process::child;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

const UNAVAILABLE: &str = "DIAGNOSTICS_UNAVAILABLE";

pub(super) fn problem(path: &str, line: usize, column: usize, message: &str) -> Value {
    json!({"file":path,"line":line.max(1),"column":column.max(1),"severity":"error",
        "message":message.trim().chars().take(240).collect::<String>()})
}

fn parse(path: &str, stderr: &str) -> Result<Value> {
    let location = stderr
        .lines()
        .find_map(|line| {
            let (_, location) = line.split_once("<stdin>:")?;
            let (line, rest) = location.split_once(':')?;
            let column = rest.trim_end_matches(':').parse::<usize>().ok()?;
            Some((line.parse::<usize>().ok()?, column))
        })
        .ok_or(UNAVAILABLE)?;
    let message = stderr
        .lines()
        .find(|line| line.contains("error") || line.contains("ERROR"))
        .ok_or(UNAVAILABLE)?;
    Ok(problem(path, location.0, location.1, message))
}

// Node writes the offending source and a stack after the location. Never
// copy either into a diagnostic. Ignore warnings and non-parser failures.
fn node_error(path: &str, stderr: &str) -> Result<Value> {
    let mut lines = stderr.lines();
    let line = lines
        .find_map(|s| s.strip_prefix("[stdin]:")?.parse::<usize>().ok())
        .ok_or(UNAVAILABLE)?;
    lines.next().ok_or(UNAVAILABLE)?;
    let message = lines
        .map(str::trim)
        .find(|s| s.starts_with("SyntaxError: "))
        .ok_or(UNAVAILABLE)?;
    if message.chars().any(char::is_control) {
        return Err(UNAVAILABLE);
    }
    Ok(problem(path, line, 1, message))
}

#[derive(Clone, Copy)]
enum Parser<'a> {
    Node(&'static str),
    Rust,
    Esbuild(&'a str),
}

async fn syntax(
    tool: &Path,
    dir: &Path,
    parser: Parser<'_>,
    path: &str,
    text: &str,
) -> Result<Option<Value>> {
    let mut cmd = Command::new(tool);
    cmd.env_clear()
        .env("LANG", "C")
        .env("HOME", dir)
        .env("TMPDIR", dir)
        .env("PATH", "/usr/bin:/bin");
    let args = match parser {
        Parser::Node(mode) => vec!["--check".into(), format!("--input-type={mode}"), "-".into()],
        Parser::Rust => {
            cmd.env("RUSTUP_AUTO_INSTALL", "0")
                .env("PATH", tools::cli_path());
            for k in ["HOME", "RUSTUP_HOME", "CARGO_HOME"] {
                if let Some(v) = std::env::var_os(k) {
                    cmd.env(k, v);
                }
            }
            vec![
                "--emit".into(),
                "stdout".into(),
                "--edition".into(),
                "2024".into(),
            ]
        }
        Parser::Esbuild(ext) => {
            let loader = match ext {
                "mjs" | "cjs" => "js",
                "mts" | "cts" => "ts",
                _ => ext,
            };
            vec![
                format!("--loader={loader}"),
                "--color=false".into(),
                "--log-limit=1".into(),
            ]
        }
    };
    let child::AgentChild {
        mut stdin,
        mut stdout,
        stderr,
        mut guard,
    } = child::spawn_command(cmd, &args, dir).map_err(|_| UNAVAILABLE)?;
    let mut log = Vec::new();
    let mut err = stderr.take(64 * 1024);
    let mut sink = tokio::io::sink();
    let result = timeout(Duration::from_secs(4), async {
        tokio::try_join!(
            guard.leader(),
            async move {
                stdin.write_all(text.as_bytes()).await?;
                stdin.shutdown().await
            },
            tokio::io::copy(&mut stdout, &mut sink),
            err.read_to_end(&mut log)
        )
    })
    .await;
    guard.stop().await.map_err(|_| "CLEANUP")?;
    let (status, _, _, _) = result.map_err(|_| "TIMEOUT")?.map_err(|_| UNAVAILABLE)?;
    if status.success() {
        Ok(None)
    } else if matches!(parser, Parser::Node(_)) {
        node_error(path, &String::from_utf8_lossy(&log)).map(Some)
    } else {
        parse(path, &String::from_utf8_lossy(&log)).map(Some)
    }
}

// CLI wrappers under node_modules and project-provided shims are not part
// of the native diagnostics contract. Only accept native executable images.
fn external(root: &Path, name: &str) -> Option<std::path::PathBuf> {
    use std::io::Read;
    let tool = tools::locate(name).ok()?;
    let canonical = tool.canonicalize().ok()?;
    if canonical.starts_with(root) || tool.starts_with(root) {
        return None;
    }
    let mut magic = [0; 4];
    std::fs::File::open(&canonical)
        .ok()?
        .read_exact(&mut magic)
        .ok()?;
    matches!(
        magic,
        [0x7f, b'E', b'L', b'F']
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xca, 0xfe, 0xba, 0xbe]
            | [0xca, 0xfe, 0xba, 0xbf]
    )
    .then_some(if name == "node" { canonical } else { tool })
}

// Only inspect type metadata in visible package files from this project.
// A nested package starts a new scope even when it has no explicit type.
fn js_mode(
    root: &Path,
    path: &str,
    packages: &mut BTreeMap<String, Option<&'static str>>,
) -> Option<&'static str> {
    if path.ends_with(".mjs") {
        return Some("module");
    }
    if path.ends_with(".cjs") {
        return Some("commonjs");
    }
    for dir in Path::new(path).ancestors().skip(1) {
        let package = dir.join("package.json");
        let rel = package.to_str()?;
        let Some(mode) = packages.get_mut(rel) else {
            continue;
        };
        let mode = *mode.get_or_insert_with(|| {
            let value = undo::read_text(root, rel, 128 * 1024)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok());
            match value.as_ref().and_then(|v| v["type"].as_str()) {
                Some("module") => "module",
                Some("commonjs") => "commonjs",
                _ => "auto",
            }
        });
        return (mode != "auto").then_some(mode);
    }
    None
}

async fn javascript(
    exe: &Path,
    dir: &Path,
    path: &str,
    text: &str,
    mode: Option<&'static str>,
) -> Result<Option<Value>> {
    // stdin has no file extension. For ambiguous .js, also try the module
    // grammar after a failed CommonJS check, as with Node syntax detection.
    let first = syntax(
        exe,
        dir,
        Parser::Node(mode.unwrap_or("commonjs")),
        path,
        text,
    )
    .await?;
    if mode.is_some() || first.is_none() {
        return Ok(first);
    }
    match syntax(exe, dir, Parser::Node("module"), path, text).await? {
        None => Ok(None),
        Some(issue)
            if first
                .as_ref()
                .and_then(|d| d["message"].as_str())
                .is_some_and(|s| {
                    s.contains("export") || s.contains("import") || s.contains("await")
                }) =>
        {
            Ok(Some(issue))
        }
        Some(_) => Ok(first),
    }
}

const NODE_FILES: usize = 80;

fn prioritize_javascript(paths: &mut [String]) {
    // The original JS pass selects .js and .mjs only. A large collection
    // of .cjs files or early errors from additional checks must not consume
    // its slots. Keep the original discovery order within both groups.
    paths.sort_by_key(|p| {
        !p.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("js") || ext.eq_ignore_ascii_case("mjs")
        })
    });
}

pub(super) async fn run(root: &Path) -> Result<Value> {
    let mut paths = code::names(root).await?;
    let mut diagnostics = Vec::new();
    let mut tools = BTreeSet::new();
    let mut count = 0;
    let mut skipped = 0;
    let node = external(root, "node");
    if node.is_some() {
        prioritize_javascript(&mut paths);
    }
    let mut packages = paths
        .iter()
        .filter(|p| {
            Path::new(p)
                .file_name()
                .is_some_and(|n| n == "package.json")
        })
        .map(|p| (p.clone(), None))
        .collect::<BTreeMap<_, _>>();
    let mut node_checks = 0;
    let esbuild = external(root, "esbuild");
    let rustfmt = external(root, "rustfmt");
    let dir = tempfile::tempdir().map_err(|_| UNAVAILABLE)?;
    let started = std::time::Instant::now();
    let mut budget = 64 * 1024 * 1024usize;
    for path in paths {
        let ext = path
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let ext = ext.as_str();
        if !matches!(
            ext,
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "rs" | "json"
        ) {
            continue;
        }
        if count >= 2000
            || diagnostics.len() >= 60
            || started.elapsed().as_secs() >= 15
            || budget == 0
        {
            skipped += 1;
            continue;
        }
        let Ok(text) = undo::read_text(root, &path, 2 * 1024 * 1024) else {
            skipped += 1;
            continue;
        };
        if text.len() > budget {
            skipped += 1;
            continue;
        }
        budget -= text.len();
        match ext {
            "json" => {
                tools.insert("serde_json");
                if let Err(e) = serde_json::from_str::<Value>(&text) {
                    diagnostics.push(problem(&path, e.line(), e.column(), &e.to_string()))
                }
            }
            "rs" => {
                let Some(exe) = &rustfmt else {
                    skipped += 1;
                    continue;
                };
                match syntax(exe, dir.path(), Parser::Rust, &path, &text).await {
                    Ok(issue) => {
                        tools.insert("rustfmt");
                        diagnostics.extend(issue);
                    }
                    Err("CLEANUP") => return Err("CLEANUP"),
                    Err(_) => {
                        skipped += 1;
                        continue;
                    }
                }
            }
            _ => {
                let mut simple = true;
                if let Some(exe) = node
                    .as_deref()
                    .filter(|_| matches!(ext, "js" | "mjs" | "cjs") && node_checks < NODE_FILES)
                {
                    node_checks += 1;
                    let mode = js_mode(root, &path, &mut packages);
                    match javascript(exe, dir.path(), &path, &text, mode).await {
                        Ok(issue) => {
                            tools.insert("node --check");
                            diagnostics.extend(issue);
                            count += 1;
                            continue;
                        }
                        Err("CLEANUP") => return Err("CLEANUP"),
                        Err(_) => (),
                    }
                }
                if let Some(exe) = &esbuild {
                    match syntax(exe, dir.path(), Parser::Esbuild(ext), &path, &text).await {
                        Ok(issue) => {
                            tools.insert("esbuild");
                            simple = false;
                            diagnostics.extend(issue);
                        }
                        Err("CLEANUP") => return Err("CLEANUP"),
                        Err(_) => (),
                    }
                }
                if simple {
                    tools.insert("JS/TS basic syntax");
                }
                if matches!(ext, "ts" | "tsx" | "mts" | "cts") {
                    tools.insert("TS literal checks");
                }
                diagnostics.extend(super::script::check(&path, &text, ext, simple));
            }
        }
        count += 1;
    }
    if count == 0 {
        return Err(UNAVAILABLE);
    }
    diagnostics.truncate(60);
    diagnostics.sort_by_key(|v| {
        (
            v["file"].as_str().unwrap_or_default().to_owned(),
            v["line"].as_u64(),
            v["column"].as_u64(),
        )
    });
    let mut tool = tools.into_iter().collect::<Vec<_>>().join(", ");
    if skipped != 0 {
        tool.push_str(&format!(" ({skipped} skipped)"));
    }
    Ok(
        json!({"ok":diagnostics.is_empty(),"tool":tool,"count":diagnostics.len(),"checkedFiles":count,"skipped":skipped,
        "projectTypeChecked":false,"diagnostics":diagnostics}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extended_formats_do_not_displace_the_original_eighty_js_files() {
        let mut paths = (0..NODE_FILES)
            .map(|i| format!("before-{i}.cjs"))
            .collect::<Vec<_>>();
        paths.push("bad.json".into());
        paths.extend((1..NODE_FILES).map(|i| format!("{i}.js")));
        paths.push("last.mjs".into());
        prioritize_javascript(&mut paths);
        assert_eq!(paths[0], "1.js");
        assert_eq!(paths[NODE_FILES - 1], "last.mjs");
        assert_eq!(paths[NODE_FILES], "before-0.cjs");
    }

    #[test]
    fn node_reports_syntax_errors_without_the_offending_source_or_stack() {
        let error = node_error("input.js", "loader warning\n[stdin]:2\r\nconst secret = ;\n    ^\n\nSyntaxError: Unexpected token ';'\n at node:internal").unwrap();
        assert_eq!(error["message"], "SyntaxError: Unexpected token ';'");
        assert_eq!(error["line"], 2);
        assert_eq!(error["column"], 1);
        assert!(node_error("input.js", "unknown argument").is_err());
        assert!(node_error("input.js", "[stdin]:4\nSyntaxError: forged source\n").is_err());
    }

    #[test]
    fn only_source_positions_are_reported() {
        assert_eq!(
            parse("file.ts", "✘ [ERROR] Unexpected token\n    <stdin>:3:8:\n").unwrap()["line"],
            3
        );
        assert_eq!(
            parse("test.rs", "error: bad type\n --> <stdin>:4:19\n").unwrap()["column"],
            19
        );
        assert!(parse("test.rs", "tool not installed").is_err());
    }
}
