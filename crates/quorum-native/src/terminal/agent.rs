//! The provider receives only a private per-step socket. Session identity,
//! project, edit permission and lifetime come from the host.
mod database;
mod missed;
mod options;
mod shell;
mod syntax;
mod test_report;
mod verification;
use super::*;
use crate::studio::classic::{
    devtools::{CommandScope, linked_test_roots, verification_roots},
    integrations::Gate,
    workflow,
};
pub(crate) use database::workflow_document;
pub(crate) use missed::{NOT_COPIED, in_copy, misses_unnamed, names_program, no_program, programs};
pub(crate) use shell::script_of;
use std::path::Path;
use test_report::TEST_REPORT_BYTES;
pub(crate) use test_report::{requests_inventory, summarize_test_run};
use tokio::{
    io::AsyncWriteExt,
    net::TcpStream,
    time::{sleep, timeout, timeout_at},
};
pub(crate) use verification::checksum_digest;
use verification::{Check, resolve_command_cwd, split_git_c};

// Codex gives up on a tool of the host a few seconds later.
const LONGEST_CALL: u64 = 1_500_000;

pub(crate) fn agent_tools() -> Vec<Value> {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name":name,"description":description,"inputSchema":{"type":"object","properties":properties,
            "required":required,"additionalProperties":false}
        })
    };
    let tool_ro = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name":name,"description":description,
            "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}
        })
    };
    let text = |max: usize| json!({"type":"string","maxLength":max});
    let id = json!({"id":text(64)});
    vec![
        tool(
            "quorum_run_command",
            "Run a workspace test, build or check. Use cwd for a linked repository. It supports Git inspection (including git ls-files), bash -n FILE.sh and tofu/terraform fmt -check [-diff] FILE.tf. Parser results show line ranges only. Return exitCode, stdout and stderr.",
            json!({"command":text(1000),"cwd":text(2500),"timeoutMs":{"type":"integer","minimum":1000,"maximum":LONGEST_CALL,
            "description":"Leave it out to use the limit that the user has set for checks."}}),
            &["command"],
        ),
        tool(
            "quorum_daemon_start",
            "Start a workspace development server until the current run ends. Ready URL must be local HTTP.",
            json!({"command":text(500),"name":text(48),"readyPattern":text(120),"readyUrl":text(2048),
            "waitMs":{"type":"integer","minimum":0,"maximum":20000,"default":4000}}),
            &["name", "command"],
        ),
        tool_ro(
            "quorum_daemon_logs",
            "Read this room's server logs.",
            json!({"id":text(64),"tail":{"type":"integer","minimum":1,"maximum":200,"default":60}}),
            &["id"],
        ),
        tool(
            "quorum_daemon_stop",
            "Stop a server started in this room.",
            id,
            &["id"],
        ),
        tool_ro(
            "quorum_daemon_list",
            "List this room's servers.",
            json!({}),
            &[],
        ),
    ]
}

pub(super) struct Managed {
    pub(super) room: String,
    pub(super) entry: Entry,
    daemon: bool,
    name: String,
    started: String,
    cancel: watch::Sender<bool>,
}

impl Managed {
    pub(super) fn running(&self) -> bool {
        self.entry.elapsed.is_none()
    }
    pub(super) fn matches(&self, room: &str, id: &str) -> bool {
        self.room == room && self.entry.id.to_string() == id
    }
    pub(super) fn summary(&mut self, tail: usize) -> Value {
        let entry = &mut self.entry;
        let output = String::from_utf8_lossy(entry.output.make_contiguous());
        let mut logs: Vec<_> = output
            .lines()
            .rev()
            .take(tail)
            .map(|line| line.chars().take(600).collect::<String>())
            .collect();
        logs.reverse();
        json!({"id":entry.id.to_string(),"pid":entry.pid,"command":entry.command,"name":self.name,
            "status":entry.status,"startedAt":self.started,"exitCode":entry.code,"logsTail":logs,
            "lineCount":output.lines().count(),"truncated":entry.truncated})
    }
    pub(super) fn stop(&mut self) -> Value {
        if self.running() {
            self.entry.status = "stopping";
            self.cancel.send_replace(true);
        }
        self.summary(0)
    }
}

fn checked(raw: &str, max: usize) -> Result<&str> {
    let invisible = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}' | '\u{feff}'
            )
    };
    if raw.trim().is_empty() || raw.encode_utf16().count() > max || raw.chars().any(invisible) {
        return Err(INVALID);
    }
    Ok(raw.trim())
}
fn number(args: &Value, key: &str, default: u64, min: u64, max: u64) -> Result<u64> {
    args.get(key).map_or(Ok(default), |v| {
        v.as_u64()
            .filter(|n| (min..=max).contains(n))
            .ok_or(INVALID)
    })
}

/// How long a command of an agent may run, in milliseconds.
pub(crate) fn time_limit(app: &Shared, room: &str, args: &Value) -> Result<u64> {
    let usual = workflow::check_seconds(app, room)? * 1000;
    number(
        args,
        "timeoutMs",
        usual.min(LONGEST_CALL),
        1000,
        LONGEST_CALL,
    )
}

fn checked_command(raw: &str, max: usize) -> Result<&str> {
    let invisible = |c: char| {
        (c.is_control() && !matches!(c, '\n' | '\t'))
            || matches!(
                c,
                '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}' | '\u{feff}'
            )
    };
    if raw.trim().is_empty() || raw.encode_utf16().count() > max || raw.chars().any(invisible) {
        return Err(INVALID);
    }
    Ok(raw.trim())
}

fn denied_body(s: &str) -> bool {
    let lower = s.to_ascii_lowercase().replace(['\'', '"', '\\'], "");
    let words = lower.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    blocked(s)
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && !"_-".contains(c))
            .any(|token| token.starts_with("sk-") && token.len() >= 16)
        || [
            ".env",
            "quorum-native local-token",
            "quorum-native connect-code",
            "gh auth",
            "github_pat_",
            "ghp_",
            "gho_",
            "ghs_",
            "api_key",
            "api-key",
            "authorization",
            "bearer ",
            "token=",
            "password",
            "id_rsa",
            "id_ed25519",
            "printenv",
            "/proc/",
            "/dev/tcp/",
            "sudo ",
            "--force",
            "--no-verify",
            "git push",
            "git reset",
            "git clean",
            "git config",
            "gh pr create",
            "gh workflow",
            "gh run rerun",
            "npm publish",
        ]
        .iter()
        .any(|part| words.contains(part))
}

pub(crate) fn denied_command(s: &str) -> bool {
    checked(s, 1000).is_err() || denied_body(s)
}

pub(crate) fn denied_agent_command(s: &str) -> bool {
    checked_command(s, 2000).is_err() || denied_body(s)
}

/// Development servers that start without a question.
fn known_server(command: &str) -> bool {
    let words = single_command(command).unwrap_or_default();
    matches!(
        words
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice(),
        [
            "npm" | "pnpm" | "yarn" | "bun",
            "run",
            "dev" | "preview" | "start"
        ] | ["pnpm" | "yarn" | "bun", "dev" | "preview" | "start"]
    )
}

/// A known check that only names files of the project. A file of the project
/// can be a link, so its target counts. A shell takes every line for a command
/// of its own, so the words of several lines are never one check.
pub(crate) fn is_automatic_check(command: &str, project: &Path) -> bool {
    single_command(command).is_some()
        && options::known_check(command)
        && options::stays_in(project, command)
}

fn safe_head_ref(s: &str) -> bool {
    s == "HEAD"
        || s.strip_prefix("HEAD~")
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=20).contains(&n))
        || ((7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn safe_verify_git(parts: &[&str]) -> bool {
    let safe_path = |s: &str| !s.starts_with('-') && !s.contains(':') && options::plain(s);
    let safe_rev = |arg: &str| {
        safe_head_ref(arg)
            || arg.split_once("..").is_some_and(|(a, b)| {
                let right = b.strip_prefix('.').unwrap_or(b);
                safe_head_ref(a) && safe_head_ref(right)
            })
    };
    match parts {
        ["git", "status", rest @ ..] => {
            let mut in_paths = false;
            for &arg in rest {
                if in_paths {
                    if !safe_path(arg) {
                        return false;
                    }
                    continue;
                }
                if arg == "--" {
                    in_paths = true;
                    continue;
                }
                let ok = matches!(
                    arg,
                    "-s" | "--short"
                        | "-b"
                        | "--branch"
                        | "-sb"
                        | "--porcelain"
                        | "-u"
                        | "--untracked-files=no"
                        | "--untracked-files=normal"
                        | "--untracked-files=all"
                );
                if !ok {
                    return false;
                }
            }
            true
        }
        ["git", "diff", rest @ ..] => {
            let mut in_paths = false;
            for &arg in rest {
                if in_paths {
                    if !safe_path(arg) {
                        return false;
                    }
                    continue;
                }
                if arg == "--" {
                    in_paths = true;
                    continue;
                }
                if !arg.starts_with('-') && !safe_rev(arg) {
                    if !safe_path(arg) {
                        return false;
                    }
                    in_paths = true;
                    continue;
                }
                let ok = matches!(
                    arg,
                    "--stat"
                        | "--shortstat"
                        | "--numstat"
                        | "--name-only"
                        | "--name-status"
                        | "--check"
                        | "--cached"
                        | "--staged"
                        | "--no-color"
                        | "--ignore-space-change"
                        | "-w"
                        | "--ignore-all-space"
                        | "--no-ext-diff"
                        | "--summary"
                ) || safe_rev(arg)
                    || arg
                        .strip_prefix("-U")
                        .and_then(|n| n.parse::<u8>().ok())
                        .is_some_and(|n| n <= 20)
                    || arg
                        .strip_prefix("--unified=")
                        .and_then(|n| n.parse::<u8>().ok())
                        .is_some_and(|n| n <= 20);
                if !ok {
                    return false;
                }
            }
            true
        }
        ["git", "log", rest @ ..] => {
            let mut in_paths = false;
            let mut expect_count = false;
            for &arg in rest {
                if expect_count {
                    if !arg
                        .parse::<u8>()
                        .ok()
                        .is_some_and(|n| (1..=30).contains(&n))
                    {
                        return false;
                    }
                    expect_count = false;
                    continue;
                }
                if in_paths {
                    if !safe_path(arg) {
                        return false;
                    }
                    continue;
                }
                if arg == "--" {
                    in_paths = true;
                    continue;
                }
                if arg == "-n" {
                    expect_count = true;
                    continue;
                }
                let ok = matches!(
                    arg,
                    "--oneline"
                        | "--stat"
                        | "--name-only"
                        | "--name-status"
                        | "--no-color"
                        | "--no-merges"
                        | "--first-parent"
                        | "--decorate"
                        | "--abbrev-commit"
                ) || safe_head_ref(arg)
                    || arg
                        .split_once("..")
                        .is_some_and(|(a, b)| safe_head_ref(a) && safe_head_ref(b))
                    || arg
                        .strip_prefix("-n")
                        .or_else(|| arg.strip_prefix('-'))
                        .and_then(|n| n.parse::<u8>().ok())
                        .is_some_and(|n| (1..=30).contains(&n));
                if !ok {
                    return false;
                }
            }
            !expect_count
        }
        ["git", "show", rest @ ..] => {
            let mut in_paths = false;
            for &arg in rest {
                if in_paths {
                    if !safe_path(arg) {
                        return false;
                    }
                    continue;
                }
                if arg == "--" {
                    in_paths = true;
                    continue;
                }
                let ok = matches!(
                    arg,
                    "--stat"
                        | "--shortstat"
                        | "--numstat"
                        | "--name-only"
                        | "--name-status"
                        | "--oneline"
                        | "--no-color"
                        | "--no-patch"
                        | "-s"
                ) || safe_head_ref(arg);
                if !ok {
                    return false;
                }
            }
            true
        }
        ["git", "rev-parse", rest @ ..] => {
            let mut saw_rev = false;
            for &arg in rest {
                if matches!(arg, "--short" | "--abbrev-ref" | "--verify") {
                    continue;
                }
                if !saw_rev && safe_head_ref(arg) {
                    saw_rev = true;
                    continue;
                }
                return false;
            }
            saw_rev
        }
        _ => false,
    }
}

pub(crate) fn is_read_only_verify_command(command: &str, project: &Path) -> bool {
    only_verifies(command) && options::stays_in(project, command)
}

/// Tells by its text alone that a command is a known check or looks at Git.
fn only_verifies(command: &str) -> bool {
    if checked(command, 300).is_err() || denied_command(command) {
        return false;
    }
    if workflow::verification_command(command) || options::known_check(command) {
        return true;
    }
    let parts = command.split_ascii_whitespace().collect::<Vec<_>>();
    command == parts.join(" ") && safe_verify_git(&parts)
}

// The database and structured results are available only for already
// permitted local test commands. Neither option grants command access.
pub(crate) fn review_check(command: &str) -> bool {
    checked(command, 300).is_ok()
        && !denied_command(command)
        && !command.starts_with("git ")
        && (only_verifies(command)
            || verification::static_check_name(command).is_ok()
            || review_checksum(command).is_some()
            || syntax::requested(command))
}

pub(crate) fn review_checksum(command: &str) -> Option<&str> {
    verification::checksum_path(command).ok().flatten()
}

pub(crate) fn review_test(command: &str) -> bool {
    only_verifies(command)
        && test_args(&command.split_ascii_whitespace().collect::<Vec<_>>()).is_some()
}

fn test_args<'a>(parts: &'a [&'a str]) -> Option<&'a [&'a str]> {
    match parts {
        ["npm" | "pnpm" | "yarn" | "bun", "run", name, rest @ ..] => {
            (*name == "test" || name.starts_with("test:")).then_some(rest)
        }
        [
            "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "go" | "swift" | "gradle" | "mvn" | "make"
            | "just",
            "test",
            rest @ ..,
        ]
        | ["node", "--test", rest @ ..]
        | ["pytest" | "jest" | "vitest", rest @ ..]
        | ["python" | "python3", "-m", "pytest" | "unittest", rest @ ..]
        | ["npx", "vitest" | "jest", rest @ ..] => Some(rest),
        _ => None,
    }
}

pub(crate) async fn read_bounded(
    mut stream: impl AsyncRead + Unpin,
    limit: usize,
) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 4096];
    loop {
        let Ok(n) = stream.read(&mut buf).await else {
            return (out, true);
        };
        if n == 0 {
            break;
        }
        if out.len() < limit {
            let take = n.min(limit - out.len());
            out.extend_from_slice(&buf[..take]);
            if take < n {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    (out, truncated)
}

fn scrub_output(bytes: &[u8]) -> String {
    crate::source::hide_credentials(&String::from_utf8_lossy(bytes)).0
}

/// What an agent and the user read of a text, and whether a part of it is left
/// out. A secret can begin in that part, so it has to be hidden before.
fn shortened(text: &str) -> (String, bool) {
    let mut output = text.trim_end().as_bytes().to_vec();
    let long = leave_out_middle(&mut output);
    (String::from_utf8_lossy(&output).into_owned(), long)
}

/// Keeps the start of a long output and more of its end, where most tools tell
/// what went wrong.
fn leave_out_middle(output: &mut Vec<u8>) -> bool {
    if output.len() <= OUTPUT_BYTES {
        return false;
    }
    let head = &output[..OUTPUT_BYTES / 4];
    let head = head
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |at| at + 1);
    let tail = output.len() - (OUTPUT_BYTES - OUTPUT_BYTES / 4);
    let tail = output[tail..]
        .iter()
        .position(|b| *b == b'\n')
        .map_or(tail, |at| tail + at + 1);
    let note = format!("[... {} bytes left out ...]\n", tail - head);
    output.splice(head..tail, note.into_bytes());
    true
}

struct TestRun {
    cases: bool,
    database: Option<database::Database>,
    baseline: bool,
}

// The optional comparison is a host-initiated replay. Even an otherwise
// allowed test must be unable to contact services or write to a checkout.
// Do not fall back to launching the test directly if isolation is unavailable.
fn offline_runner() -> Option<&'static str> {
    let runner = match std::env::consts::OS {
        "macos" => "/usr/bin/sandbox-exec",
        "linux" => "/usr/bin/bwrap",
        _ => return None,
    };
    Path::new(runner).is_file().then_some(runner)
}

fn baseline_command(program: &Path, root: &Path, home: &Path) -> Result<Command> {
    let mut cmd = Command::new(offline_runner().ok_or("PERMISSION_REQUIRED")?);
    let scratch = home.canonicalize().map_err(|_| "DATA_DIR")?;
    if cfg!(target_os = "macos") {
        cmd.arg("-D")
            .arg(format!("SCRATCH={}", scratch.to_str().ok_or("DATA_DIR")?))
            .args([
                "-p",
                r#"(version 1)(allow default)
                (deny network*)(deny file-write*)
                (allow file-write* (subpath (param "SCRATCH")) (literal "/dev/null"))"#,
            ]);
    } else {
        cmd.args([
            "--die-with-parent",
            "--unshare-net",
            "--unshare-pid",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--bind",
        ])
        .arg(&scratch)
        .arg(&scratch)
        .arg("--chdir")
        .arg(root)
        .arg("--");
    }
    cmd.arg(program);
    Ok(cmd)
}

// A migration is a prerequisite of one authorized test, never a standalone
// shell command. Require the checkout's own manifest. npm must not walk up
// to a parent workspace, install dependencies or run lifecycle hooks.
fn migration_check(project: &Path, script: &str) -> Result<Check> {
    let manifest = crate::undo::read_text(project, "package.json", 512 * 1024)
        .map_err(|_| "TEST_DATABASE_MIGRATION")?;
    let package: Value = serde_json::from_str(&manifest).map_err(|_| "TEST_DATABASE_MIGRATION")?;
    if package["scripts"][script]
        .as_str()
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err("TEST_DATABASE_MIGRATION");
    }
    Ok(Check::Command(
        [
            "npm",
            "--offline",
            "--prefix",
            ".",
            "--ignore-scripts",
            "run",
            script,
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    ))
}

// The processes have ended, so only a busy machine can delay the rest.
async fn printed(output: tokio::task::JoinHandle<(Vec<u8>, bool)>) -> (Vec<u8>, bool) {
    let output = timeout(Duration::from_secs(10), output).await;
    let output = output.ok().and_then(std::result::Result::ok);
    output.unwrap_or_else(|| (Vec::new(), true))
}

async fn run_read_only_verify(
    project: &Path,
    command: &str,
    check: Check,
    mut stop: watch::Receiver<bool>,
    seconds: u64,
    test: Option<&TestRun>,
) -> Result<Value> {
    if *stop.borrow() {
        return Err("STOPPED");
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let argv = match &check {
        Check::Command(argv) | Check::ListFiles(argv) | Check::Syntax { argv, .. } => argv,
    };
    let (tool, args) = argv.split_first().ok_or(INVALID)?;
    let program = if matches!(check, Check::Syntax { .. }) {
        syntax::binary(tool)?
    } else {
        crate::tools::locate(tool)?
    };
    let home = tempfile::tempdir().map_err(|_| "DATA_DIR")?;
    if project.canonicalize().as_deref().ok() != Some(project)
        || program
            .canonicalize()
            .map_err(|_| "CLI_START")?
            .starts_with(project)
    {
        return Err("WRONG_PROJECT");
    }
    let baseline = test.is_some_and(|t| t.baseline);
    let mut cmd = if baseline {
        baseline_command(&program, project, home.path())?
    } else {
        Command::new(&program)
    };
    cmd.env_clear()
        .env("PATH", crate::tools::cli_path())
        .env("HOME", home.path())
        .env("LANG", "C")
        .env("CI", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("NO_COLOR", "1");
    if baseline {
        cmd.env("TMPDIR", home.path())
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .env("COREPACK_ENABLE_NETWORK", "0")
            .env("YARN_ENABLE_NETWORK", "false")
            .env("CARGO_NET_OFFLINE", "true")
            .env("CARGO_TARGET_DIR", home.path().join("target"))
            .env("GOPROXY", "off")
            .env("GOTOOLCHAIN", "local")
            .env("PYTHONDONTWRITEBYTECODE", "1");
    }
    let cwd = if let Check::Syntax { source, .. } = &check {
        let snapshot = home.path().join(args.last().ok_or(INVALID)?);
        quorum_files::create_bytes(&snapshot, source.as_bytes())?;
        cmd.env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", home.path())
            .env("CHECKPOINT_DISABLE", "1")
            .env("TF_IN_AUTOMATION", "1")
            .env("TF_INPUT", "0");
        home.path()
    } else {
        project
    };
    if tool == "cargo" {
        let rustup = std::env::var_os("RUSTUP_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| crate::tools::home().ok().map(|h| h.join(".rustup")));
        if let Some(dir) =
            rustup.filter(|d| d.is_absolute() && d.is_dir() && !d.starts_with(project))
        {
            cmd.env("RUSTUP_HOME", dir);
        }
        cmd.env("RUSTUP_AUTO_INSTALL", "0");
    }
    let db = test.and_then(|run| run.database.as_ref());
    if let Some(db) = db {
        db.apply(&mut cmd);
        if db.migration_script().is_some() && !review_test(command) {
            db.pin_migration(&mut cmd)?;
        }
    }
    // Go only shows its tests, and the skipped ones among them, when asked to.
    cmd.env("GOFLAGS", "-v");
    let coverage = if test.is_some_and(|t| t.cases) {
        let run = test_report::Run {
            checkout: project,
            home: home.path(),
            offline: baseline,
            deadline,
        };
        test_report::NodeCoverage::prepare(&run, &mut cmd, command, &mut stop).await?
    } else {
        None
    };
    // Keep output independent of the installed Node version and TTY.
    let mut tap_args;
    let args = if test.is_some()
        && coverage.is_none()
        && tool == "node"
        && args.first().is_some_and(|a| a == "--test")
        && !args
            .iter()
            .any(|a| a == "--test-reporter" || a.starts_with("--test-reporter="))
    {
        tap_args = args.to_vec();
        tap_args.insert(1, "--test-reporter=tap".into());
        &tap_args
    } else {
        args
    };
    if *stop.borrow() {
        return Err("STOPPED");
    }
    let start = Instant::now();
    let child::AgentChild {
        stdin,
        stdout,
        stderr,
        mut guard,
    } = child::spawn_command(cmd, args, cwd).map_err(|_| "CLI_START")?;
    drop(stdin);
    let inspect = matches!(check, Check::Command(_)) && tool != "git";
    let limit = if inspect {
        TEST_REPORT_BYTES
    } else {
        OUTPUT_BYTES
    };
    let out_task = tokio::spawn(read_bounded(stdout, limit));
    let err_task = tokio::spawn(read_bounded(stderr, limit));
    let outcome = tokio::select! {
        biased;
        _ = stop.changed() => Err("STOPPED"),
        status = timeout_at(deadline, guard.leader()) => status
            .map_err(|_| "TIMEOUT")
            .and_then(|v| v.map_err(|_| "CLI_EXIT")),
    };
    guard.stop().await.map_err(|_| "CLEANUP")?;
    let (mut stdout_bytes, out_cut) = printed(out_task).await;
    let (mut stderr_bytes, err_cut) = printed(err_task).await;
    let outcome = outcome?;
    // Parse before truncating the public preview. Raw names never leave
    // the host and cannot be replaced by the agent's description.
    let mut report = if let Some(coverage) = coverage {
        coverage.review_report(command, &stdout_bytes, &stderr_bytes, out_cut || err_cut)
    } else if inspect {
        test_report::review_report(command, &stdout_bytes, &stderr_bytes, out_cut || err_cut)
    } else {
        None
    };
    // Verify the reporter's byte digest before redaction. Only the masked
    // preview and safe relative hints ever leave the host.
    if let Some(db) = db {
        db.redact(&mut stdout_bytes);
        db.redact(&mut stderr_bytes);
        if let Some(report) = &mut report {
            if let Some(files) = report.get_mut("caseFiles").and_then(Value::as_array_mut) {
                files.retain(|hint| {
                    hint.as_str().is_some_and(|path| {
                        let mut raw = path.as_bytes().to_vec();
                        db.redact(&mut raw);
                        raw == path.as_bytes()
                    })
                });
            }
        }
    }
    let [plain_out, plain_err] = [&stdout_bytes, &stderr_bytes].map(|bytes| scrub_output(bytes));
    let missed = (inspect && !outcome.success())
        .then(|| missed::missed(home.path(), [&plain_out, &plain_err]))
        .flatten();
    let mut truncated = out_cut || err_cut;
    let mut shown = |text: &str| {
        let (text, long) = shortened(text);
        truncated |= long;
        text
    };
    let (stdout, stderr) = match check {
        Check::Command(_) => (shown(&plain_out), shown(&plain_err)),
        Check::ListFiles(_) => (verification::listed_files(&stdout_bytes), shown(&plain_err)),
        Check::Syntax { .. } => syntax::output(&stdout_bytes, &stderr_bytes, outcome.code()),
    };
    let mut result = json!({
        "ok": outcome.success(),
        "command": command,
        "cwd": project,
        "exitCode": outcome.code(),
        "durationMs": start.elapsed().as_millis(),
        "truncated": truncated,
        "stdout": stdout,
        "stderr": stderr,
    });
    if let Some(missed) = missed {
        result["environment"] = json!(missed);
    }
    if let Some(report) = report {
        result["_testExecution"] = report;
    }
    Ok(result)
}

fn reserved(port: u16) -> bool {
    matches!(port, 4387 | 4388 | 8444) || crate::installed::active_port() == Some(port)
}
fn probe_target(raw: &str) -> Result<(u16, String)> {
    let uri = checked(raw, 2048)?
        .parse::<hyper::Uri>()
        .map_err(|_| INVALID)?;
    let port = uri
        .port_u16()
        .filter(|p| *p >= 1024 && !reserved(*p))
        .ok_or(INVALID)?;
    if uri.scheme_str() != Some("http")
        || !matches!(uri.host(), Some("127.0.0.1" | "localhost"))
        || uri
            .authority()
            .is_none_or(|a| a.as_str() != format!("{}:{port}", uri.host().unwrap_or_default()))
    {
        return Err(INVALID);
    }
    Ok((
        port,
        uri.path_and_query().map_or("/", |s| s.as_str()).to_owned(),
    ))
}

async fn probe((port, path): &(u16, String)) -> bool {
    let Ok(mut socket) = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, *port)).await else {
        return false;
    };
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if socket.write_all(req.as_bytes()).await.is_err() {
        return false;
    }
    let mut prefix = [0; 5];
    socket.read_exact(&mut prefix).await.is_ok() && &prefix == b"HTTP/"
}

/// One execution of a project check by the host.
pub(crate) struct Checked {
    pub(crate) exit: Option<i64>,
    pub(crate) ms: u64,
    /// What the test runner reported, or null.
    pub(crate) report: Value,
    pub(crate) truncated: bool,
    /// How its output ends, without secrets.
    pub(crate) output: String,
    /// What it looked for in vain in the environment of the host.
    pub(crate) missed: Option<String>,
}

fn printed_last(result: &Value) -> String {
    let [out, err] = ["stdout", "stderr"].map(|key| result[key].as_str().map(str::as_bytes));
    workflow::ending(out, err).unwrap_or_default()
}

impl Terminal {
    /// Run a check of the project like a reviewer would, in the same
    /// environment. With `named` every test is reported by its name if its
    /// runner can do that.
    pub(crate) async fn project_check(
        project: &Path,
        command: &str,
        named: bool,
        seconds: u64,
        stop: watch::Receiver<bool>,
    ) -> Result<Checked> {
        if !workflow::verification_command(command) {
            return Err("PERMISSION_REQUIRED");
        }
        let argv = command.split_ascii_whitespace().map(str::to_owned);
        let check = Check::Command(argv.collect());
        let test = TestRun {
            cases: named,
            database: None,
            baseline: false,
        };
        let mut result =
            run_read_only_verify(project, command, check, stop, seconds, Some(&test)).await?;
        Ok(Checked {
            exit: result["exitCode"].as_i64(),
            ms: result["durationMs"].as_u64().unwrap_or_default(),
            report: result["_testExecution"].take(),
            truncated: result["truncated"] == true,
            output: printed_last(&result),
            missed: result["environment"].as_str().map(str::to_owned),
        })
    }

    pub(crate) fn baseline_allowed(command: &str) -> bool {
        offline_runner().is_some() && review_test(command) && !requests_inventory(command)
    }

    pub(crate) async fn baseline_test(
        root: &Path,
        command: &str,
        cases: bool,
        stop: watch::Receiver<bool>,
    ) -> Result<Value> {
        if !Self::baseline_allowed(command) {
            return Err("PERMISSION_REQUIRED");
        }
        verification::linked_test_args(root, command)?;
        let test = TestRun {
            cases,
            database: None,
            baseline: true,
        };
        let argv = command
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect();
        let mut result =
            run_read_only_verify(root, command, Check::Command(argv), stop, 12, Some(&test))
                .await?;
        let report = result["_testExecution"].take();
        if !matches!(
            report["format"].as_str(),
            Some("tap" | "node-events" | "libtest" | "go")
        ) || report["cases"].is_object() != cases
            || !result["exitCode"].is_i64()
            || report["failed"]
                .as_array()
                .is_none_or(|f| f.is_empty() != (result["ok"] == true))
        {
            return Err("INVALID_RESPONSE");
        }
        Ok(report)
    }

    pub(crate) async fn agent_call(
        &self,
        app: &Shared,
        room: &str,
        index: usize,
        project: &Path,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        if !args.is_object() {
            return Err(INVALID);
        }
        let requested_cwd = match args.get("cwd") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            Some(_) => return Err(INVALID),
        };
        let grant = || {
            let s = app.lock().map_err(|_| "STATE")?;
            workflow::approval::command_grant(&s, room, index, project, args)
        };
        let (scope, mut lifetime) = grant()?;
        let host = scope == CommandScope::HostRetry;
        if host && name != "quorum_run_command" {
            return Err("PERMISSION_REQUIRED");
        }
        let gate = Gate::open(
            app,
            room,
            index,
            project,
            scope != CommandScope::ReadOnlyVerify,
        )?
        .ok_or("PERMISSION_REQUIRED")?;
        let restricted = matches!(
            scope,
            CommandScope::ReadOnlyVerify | CommandScope::ChecksOnly
        );
        let command = args["command"].as_str().unwrap_or_default();
        let review_test = scope == CommandScope::ReadOnlyVerify
            && name == "quorum_run_command"
            && review_test(command);
        if (args.get("testDatabase").is_some() || args.get("caseCoverage").is_some())
            && !review_test
        {
            return Err("PERMISSION_REQUIRED");
        }
        if restricted || requested_cwd.is_some() || command.trim_start().starts_with("git -C") {
            if name != "quorum_run_command" {
                return Err("PERMISSION_REQUIRED");
            }
            let command = checked(command, 300)?;
            let seconds = time_limit(app, room, args)?.div_ceil(1000);
            let git_c = split_git_c(command);
            if git_c.is_some() && requested_cwd.is_some() {
                return Err("PERMISSION_REQUIRED");
            }
            let cwd = requested_cwd.or_else(|| git_c.as_ref().map(|(dir, _)| *dir));
            let effective = git_c.as_ref().map_or(command, |(_, cmd)| cmd.as_str());
            let digest = if scope == CommandScope::ReadOnlyVerify {
                verification::checksum_path(effective)?
            } else {
                None
            };
            let single_file = digest.is_some() || syntax::requested(effective);
            let recheck = || {
                let s = app.lock().map_err(|_| "STATE")?;
                let (current, live) =
                    workflow::approval::command_grant(&s, room, index, project, args)?;
                if current != scope || !live.same_channel(&lifetime) || *lifetime.borrow() {
                    return Err("STALE_RUN");
                }
                let (related, base) = if review_test && cwd.is_some() {
                    (linked_test_roots(&s, room, index, project)?, None)
                } else {
                    verification_roots(&s, room)?
                };
                // Only single-file checks accept a subdirectory of a linked root.
                // Open the file relative to that live root, never to a link.
                let owner = related
                    .iter()
                    .find(|root| {
                        single_file && cwd.is_some_and(|dir| Path::new(dir).starts_with(root))
                    })
                    .map_or(project, PathBuf::as_path);
                let target = resolve_command_cwd(owner, &related, cwd)?;
                if review_test && target != project {
                    if !related.contains(&target) {
                        return Err("PERMISSION_REQUIRED");
                    }
                    verification::linked_test_args(&target, command)?;
                }
                Ok((target, owner.to_owned(), base))
            };
            let (target, owner, base) = recheck()?;
            let ensure_current = || {
                let (current, current_owner, current_base) = recheck()?;
                if current != target || owner != current_owner || base != current_base {
                    return Err("STALE_RUN");
                }
                Ok(())
            };
            if let Some(path) = digest {
                let result = verification::checksum(&owner, &target, command, path).await?;
                ensure_current()?;
                gate.trace("executing", "검증 명령", "SHA-256");
                return Ok(result);
            }
            let check = if effective.starts_with("git ") {
                verification::git_check(&target, effective).await?
            } else if single_file {
                syntax::check(&owner, &target, effective)?
            } else if target != project && !review_test {
                return Err("PERMISSION_REQUIRED");
            } else if scope == CommandScope::ChecksOnly && workflow::verification_command(command) {
                gate.trace("executing", "검증 명령", command);
                recheck()?;
                let checked =
                    Self::project_check(project, command, false, seconds, lifetime).await?;
                return Ok(workflow::check_result(command, &checked, None));
            } else if scope != CommandScope::ChecksOnly
                && is_read_only_verify_command(command, &target)
            {
                Check::Command(
                    command
                        .split_ascii_whitespace()
                        .map(str::to_owned)
                        .collect(),
                )
            } else {
                Check::Command(
                    verification::static_check_argv(project, base.as_deref(), command).await?,
                )
            };
            let test = if review_test {
                let cases = match args.get("caseCoverage") {
                    Some(Value::Bool(value)) => *value,
                    None => false,
                    _ => return Err(INVALID),
                };
                let cases = cases && !requests_inventory(command);
                if args.get("testDatabase").is_some() && requests_inventory(command) {
                    return Err(INVALID);
                }
                let database = match args.get("testDatabase") {
                    Some(spec) => Some(database::prepare(spec, &target, lifetime.clone()).await?),
                    None => None,
                };
                Some(TestRun {
                    cases,
                    database,
                    baseline: false,
                })
            } else {
                None
            };
            // Database preparation and manifest validation can yield. Re-read the
            // live room, scope and directory grant just before spawning.
            gate.trace("executing", "검증 명령", command);
            let executed = async {
                ensure_current()?;
                if review_test && target != project && verification::selects_cargo_packages(command)
                {
                    verification::check_cargo_workspace(&target, lifetime.clone(), seconds).await?;
                    ensure_current()?;
                }
                // Each migration shares only this fresh cluster with its test.
                // Do not pass setup stdout, credentials or a setup receipt back.
                let mut remaining = seconds;
                if let Some(script) = test
                    .as_ref()
                    .and_then(|t| t.database.as_ref())
                    .and_then(database::Database::migration_script)
                {
                    let migration = migration_check(&target, script)?;
                    let start = Instant::now();
                    let setup = run_read_only_verify(
                        &target,
                        "database setup",
                        migration,
                        lifetime.clone(),
                        seconds.min(120),
                        test.as_ref(),
                    )
                    .await?;
                    if setup["ok"] != true || setup["exitCode"] != 0 {
                        return Err("TEST_DATABASE_MIGRATION");
                    }
                    ensure_current()?;
                    remaining = seconds
                        .checked_sub(start.elapsed().as_secs())
                        .filter(|n| *n > 0)
                        .ok_or("TIMEOUT")?;
                }
                run_read_only_verify(
                    &target,
                    command,
                    check,
                    lifetime.clone(),
                    remaining,
                    test.as_ref(),
                )
                .await
            }
            .await;
            let environment = test
                .as_ref()
                .and_then(|t| t.database.as_ref())
                .map(database::Database::environment);
            if let Some(db) = test.and_then(|run| run.database) {
                db.close().await?;
            }
            let mut result = executed?;
            ensure_current()?;
            if let Some(environment) = environment {
                // Comparisons across repairs also use named reports without
                // a Node location stream. Keep the private DB scope bound.
                if result["_testExecution"].is_object() {
                    result["_testExecution"]["environment"] = json!(environment);
                }
            }
            if scope == CommandScope::ChecksOnly && !effective.starts_with("git ") {
                if let Some(row) = result.as_object_mut() {
                    row.remove("stdout");
                    row.remove("stderr");
                }
            }
            return Ok(result);
        }
        let daemon = match name {
            "quorum_daemon_list" => {
                let mut s = self.0.lock().map_err(|_| "STATE")?;
                let items = s
                    .managed
                    .iter_mut()
                    .filter(|j| j.room == room && j.daemon)
                    .map(|j| j.summary(30))
                    .collect::<Vec<_>>();
                return Ok(json!({"daemons":items}));
            }
            "quorum_daemon_logs" | "quorum_daemon_stop" => {
                let id = args["id"].as_str().ok_or(INVALID)?;
                let mut s = self.0.lock().map_err(|_| "STATE")?;
                let job = s
                    .managed
                    .iter_mut()
                    .find(|j| j.daemon && j.matches(room, id))
                    .ok_or("STALE_RUN")?;
                if name == "quorum_daemon_stop" {
                    return Ok(job.stop());
                }
                let mut v = job.summary(number(args, "tail", 60, 1, 200)? as usize);
                let logs = v["logsTail"].take();
                v["logs"] = logs;
                return Ok(v);
            }
            "quorum_daemon_start" => true,
            "quorum_run_command" => false,
            _ => return Err(INVALID),
        };
        let command = checked_command(
            args["command"].as_str().ok_or(INVALID)?,
            if daemon { 500 } else { 2000 },
        )?;
        if denied_agent_command(command)
            || (daemon
                && command
                    .split(|c: char| !c.is_ascii_digit())
                    .any(|v| v.parse::<u16>().is_ok_and(reserved)))
        {
            return Err("TERMINAL_BLOCKED");
        }
        let label = if daemon {
            checked(args["name"].as_str().ok_or(INVALID)?, 48)?
        } else {
            "command"
        };
        let pattern = args
            .get("readyPattern")
            .map(|v| checked(v.as_str().ok_or(INVALID)?, 120))
            .transpose()?;
        let url = args
            .get("readyUrl")
            .map(|v| probe_target(v.as_str().ok_or(INVALID)?))
            .transpose()?;
        let wait = number(args, "waitMs", 4000, 0, 20000)?;
        let limit = if daemon {
            Duration::from_secs(8 * 3600)
        } else {
            Duration::from_millis(time_limit(app, room, args)?)
        };
        let account = gate.gh_account()?;
        if host && (gh_guard::is_direct_gh(command) || gh_guard::invokes_gh(command)) {
            return Err("TERMINAL_BLOCKED");
        }
        let gh = scoped_gh(account.as_deref(), command, daemon)?;
        let title = if daemon {
            "백그라운드 서버"
        } else {
            "명령 실행"
        };
        let full = matches!(scope, CommandScope::Full | CommandScope::HostRetry);
        let allowed = full && removal(command, Some(project), project).is_none()
            || daemon && known_server(command)
            || !daemon && is_automatic_check(command, project);
        if !allowed && !gate.ask(title, command, true).await? {
            return Err("PERMISSION_REQUIRED");
        }
        if grant()?.0 != scope || lifetime.has_changed().is_err() || *lifetime.borrow() {
            return Err("STALE_RUN");
        }
        if gate.gh_account()? != account {
            return Err("STALE_RUN");
        }
        if let Some(read) = gh {
            gate.trace("executing", title, "gh");
            let started = Instant::now();
            let stdout = tokio::select! {
                biased;
                _ = lifetime.changed() => return Err("STALE_RUN"),
                result = timeout(limit, read.execute(project)) => result.map_err(|_| "TIMEOUT")??,
            };
            if gate.gh_account()?.as_ref() != Some(&read.login) {
                return Err("STALE_RUN");
            }
            return Ok(
                json!({"ok":true,"command":command,"cwd":project,"exitCode":0,
                "timedOut":false,"truncated":false,"durationMs":started.elapsed().as_millis(),
                "stdout":stdout,"stderr":""}),
            );
        }
        let (stop, cancel) = watch::channel(false);
        let id = Uuid::new_v4();
        {
            let mut s = self.0.lock().map_err(|_| "STATE")?;
            if s.closing
                || s.managed.len() >= 64
                || s.managed
                    .iter()
                    .filter(|j| j.room == room && j.running() && j.daemon == daemon)
                    .count()
                    >= 4
            {
                return Err("BUSY");
            }
            s.managed.push(Managed {
                room: room.to_owned(),
                name: label.to_owned(),
                daemon,
                started: time::OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap_or_default(),
                cancel: stop.clone(),
                entry: Entry {
                    id,
                    owner: Some(room.into()),
                    pid: None,
                    command: command.into(),
                    status: "running",
                    output: VecDeque::new(),
                    truncated: false,
                    code: None,
                    start: Instant::now(),
                    elapsed: None,
                },
            });
        }
        gate.trace(if daemon { "daemon" } else { "executing" }, title, label);
        let terminal = self.clone();
        let cwd = project.to_owned();
        let command = command.to_owned();
        let (mut tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let mut output = Streams::default();
            let mut expired = false;
            let result = {
                let job = execute(
                    &terminal,
                    id,
                    cwd.clone(),
                    JobCommand::Shell {
                        command,
                        isolate_gh: host || account.is_some(),
                    },
                    cancel,
                    limit,
                    &mut output,
                );
                tokio::pin!(job);
                tokio::select! {
                    biased;
                    _=lifetime.changed()=>{expired=true;stop.send_replace(true); job.await},
                    _=tx.closed(), if !daemon=>{stop.send_replace(true); job.await},
                    r=&mut job=>r,
                }
            };
            let (status, code) = result.unwrap_or(("failed", None));
            if let Ok(mut state) = terminal.0.lock() {
                if let Some(entry) = state.job(id) {
                    entry.status = if daemon && matches!(status, "done" | "failed") {
                        "exited"
                    } else {
                        status
                    };
                    entry.code = code;
                    entry.elapsed = Some(entry.start.elapsed());
                    let _=tx.send(result.map(|_|json!({"ok":status=="done","command":entry.command,"cwd":cwd,
                        "exitCode":if status=="timeout"{124}else if status=="stopped"{130}else{code.unwrap_or(1)},
                        "timedOut":status=="timeout","truncated":entry.truncated,"durationMs":entry.start.elapsed().as_millis(),
                        "stdout":String::from_utf8_lossy(&output.stdout),"stderr":String::from_utf8_lossy(&output.stderr)})));
                }
            }
            // Keep exited daemon logs available until the owning run ends.
            if daemon && !expired {
                let _ = lifetime.changed().await;
            }
            if let Ok(mut state) = terminal.0.lock() {
                state.managed.retain(|j| j.entry.id != id);
            }
        });
        if !daemon {
            return rx.await.map_err(|_| "CLI_START")?;
        }
        drop(rx);
        // Give the spawn task a turn even for waitMs=0. A zero readiness
        // wait still returns the actual process id when available.
        tokio::task::yield_now().await;
        let deadline = Instant::now() + Duration::from_millis(wait);
        let mut ready = false;
        loop {
            {
                let mut s = self.0.lock().map_err(|_| "STATE")?;
                let job = s
                    .managed
                    .iter_mut()
                    .find(|j| j.entry.id == id)
                    .ok_or("STALE_RUN")?;
                let running = job.entry.status == "running";
                if let Some(p) = pattern {
                    ready |=
                        String::from_utf8_lossy(job.entry.output.make_contiguous()).contains(p);
                }
                if ready || !running || Instant::now() >= deadline {
                    let mut data = job.summary(40);
                    data["ready"] = json!(
                        running
                            && (ready
                                || pattern.is_none() && url.is_none() && job.entry.pid.is_some())
                    );
                    return Ok(data);
                }
            }
            if let Some(target) = &url {
                let left = deadline.saturating_duration_since(Instant::now());
                ready = timeout(left.min(Duration::from_millis(800)), probe(target))
                    .await
                    .unwrap_or(false);
            }
            if !ready {
                sleep(
                    Duration::from_millis(100)
                        .min(deadline.saturating_duration_since(Instant::now())),
                )
                .await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn review_distinguishes_capture_limits_from_the_public_output_preview() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (_sender, stop) = watch::channel(false);
        let run = TestRun {
            cases: false,
            database: None,
            baseline: false,
        };
        let execute = |command: &'static str| {
            assert!(review_test(command));
            let argv = command
                .split_ascii_whitespace()
                .map(str::to_owned)
                .collect();
            run_read_only_verify(
                &root,
                command,
                Check::Command(argv),
                stop.clone(),
                15,
                Some(&run),
            )
        };
        let file = root.join("review.test.mjs");
        std::fs::write(
            &file,
            r#"import { test } from 'node:test';
               test('first', () => console.log('build log\n'.repeat(7000)));
               test.skip('second', () => {});"#,
        )
        .unwrap();
        let result = execute("node --test review.test.mjs").await.unwrap();
        assert_eq!(result["exitCode"], 0);
        assert_eq!(result["truncated"], true);
        // The totals stand at the end.
        assert!(
            result["stdout"]
                .as_str()
                .unwrap()
                .contains("\n# skipped 1\n")
        );
        assert_eq!(
            result["_testExecution"],
            json!({
                "format":"tap", "passed":["first"], "skipped":["second"], "failed":[]
            })
        );

        let opaque = execute("node --test --test-reporter=dot review.test.mjs")
            .await
            .unwrap();
        assert_eq!(opaque["exitCode"], 0);
        assert_eq!(opaque["_testExecution"]["format"], "incomplete");

        std::fs::write(
            &file,
            "import { test } from 'node:test'; test('third', () => { throw Error('failed'); });",
        )
        .unwrap();
        let failed = execute("node --test review.test.mjs").await.unwrap();
        assert_eq!(failed["ok"], false);
        assert_ne!(failed["exitCode"], 0);
        assert_eq!(failed["_testExecution"]["failed"], json!(["third"]));
    }

    #[test]
    fn a_long_output_keeps_its_start_and_its_end() {
        let lines = |count: usize| {
            (0..count)
                .map(|n| format!("line {n}\n"))
                .collect::<String>()
        };
        let mut short = lines(20).into_bytes();
        leave_out_middle(&mut short);
        assert_eq!(short, lines(20).into_bytes());
        for text in [lines(50_000), "가".repeat(OUTPUT_BYTES)] {
            let mut output = text.clone().into_bytes();
            leave_out_middle(&mut output);
            assert!(output.len() <= OUTPUT_BYTES + 64);
            let output = String::from_utf8_lossy(&output);
            assert!(output.contains(" bytes left out ...]\n"));
            assert!(output.ends_with(&text[text.len() - 9..]));
        }
        let mut output = lines(50_000).into_bytes();
        leave_out_middle(&mut output);
        let output = String::from_utf8(output).unwrap();
        assert!(output.starts_with("line 0\nline 1\n"));
        assert!(output.lines().all(|line| line.starts_with(['l', '['])));
    }

    #[test]
    fn a_secret_that_begins_in_the_part_left_out_stays_hidden() {
        let line = "MIIEvQ+/ab9fK2\n";
        let key = line.repeat(2 * OUTPUT_BYTES / line.len());
        let start = "line\n".repeat(OUTPUT_BYTES / 16);
        let output =
            format!("{start}-----BEGIN PRIVATE KEY-----\n{key}-----END PRIVATE KEY-----\ndone\n");
        let (text, long) = shortened(&scrub_output(output.as_bytes()));
        assert!(long && !text.contains("MIIEvQ"));
        assert!(text.starts_with("line\n") && text.ends_with("\ndone"));
        assert_eq!(shortened("a\nb"), ("a\nb".into(), false));
    }

    #[test]
    fn no_output_shows_a_secret_in_a_form_that_was_once_shown() {
        for case in crate::source::measured() {
            let output = format!("ok 1 - first\n{}\nnot ok 2 - last\n", case.text);
            let (text, _) = shortened(&scrub_output(output.as_bytes()));
            let mut secrets = case.secrets.iter();
            let left = secrets.any(|secret| text.contains(secret.as_str()));
            assert_eq!(left, case.harmless, "{}: {text}", case.name);
            assert!(text.starts_with("ok 1 - first\n"), "{text}");
            assert!(text.ends_with("\nnot ok 2 - last"), "{text}");
        }
    }

    // Main cuts an output before it hides the lines of secrets.
    #[test]
    fn no_output_shows_more_of_a_secret_than_before() {
        let home = tempfile::tempdir().unwrap();
        for (at, text) in workflow::secrets::texts().enumerate() {
            // Only a few of them stand beside a part that is left out.
            let long = if at % 100 == 0 { 2 * OUTPUT_BYTES } else { 26 };
            let filler = "ok 1 - first\n".repeat(long / 13);
            for output in [
                text.text.clone(),
                format!("{filler}{}\n", text.text),
                format!("{}\n{filler}", text.text),
            ] {
                let (shown, _) = shortened(&scrub_output(output.as_bytes()));
                text.assert_hidden(&shown);
                for result in [
                    json!({"stdout":shown,"stderr":""}),
                    json!({"stdout":"","stderr":shown}),
                ] {
                    text.assert_hidden(&printed_last(&result));
                }
            }
            for output in [
                format!("{} is not set", text.text),
                format!("Error: spawn {} ENOENT", text.text),
                format!("sh: {}: command not found", text.text),
                format!("open '{}/{}'", home.path().display(), text.text),
            ] {
                let plain = scrub_output(output.as_bytes());
                let missed = missed::missed(home.path(), [&plain, ""]);
                let text = text.within(output);
                text.assert_hidden(&missed.unwrap_or_default());
            }
        }
    }

    /// A package whose tests and scripts leave a mark for every start.
    struct Package {
        root: tempfile::TempDir,
    }

    impl Package {
        fn new(script: &str, test: &str) -> Self {
            let root = tempfile::tempdir().unwrap();
            let mark = "import { appendFileSync } from 'node:fs'; import test from 'node:test';\n";
            let package = json!({"scripts":{"test":script}}).to_string();
            for (name, text) in [
                ("package.json", package.as_str()),
                (
                    "build.mjs",
                    &format!("{mark}appendFileSync('builds', 'x');"),
                ),
                (
                    "a.test.mjs",
                    &format!("{mark}appendFileSync('starts', 'x');\n{test}"),
                ),
            ] {
                std::fs::write(root.path().join(name), text).unwrap();
            }
            Self { root }
        }

        fn marks(&self, name: &str) -> usize {
            std::fs::read(self.root.path().join(name)).map_or(0, |marks| marks.len())
        }

        /// Runs `npm test` the way the review does when it follows single cases.
        async fn run(&self) -> Value {
            let root = self.root.path().canonicalize().unwrap();
            let (_sender, stop) = watch::channel(false);
            let check = Check::Command(vec!["npm".into(), "test".into()]);
            let run = TestRun {
                cases: true,
                database: None,
                baseline: false,
            };
            run_read_only_verify(&root, "npm test", check, stop, 60, Some(&run))
                .await
                .unwrap()
        }
    }

    #[tokio::test]
    async fn the_reporter_of_the_host_never_turns_a_green_suite_red() {
        let twice = "for (const n of [1, 2]) test('works', () => {});";
        // This test starts a runner that names a reporter of its own.
        let nested =
            "import { spawnSync } from 'node:child_process'; import assert from 'node:assert';
            test('one', () => { const env = { ...process.env }; delete env.NODE_TEST_CONTEXT;
              const args = ['--test', '--test-reporter=spec', 'build.mjs'];
              assert.equal(spawnSync(process.execPath, args, { env }).status, 0); });
            test('two', () => {});";
        for (script, test, builds) in [
            ("node --test", twice, 0),
            ("node --test --test-reporter=spec", twice, 0),
            (
                "node build.mjs && node --test --test-reporter=spec",
                twice,
                1,
            ),
            ("node --test a.test.mjs", nested, 1),
        ] {
            let package = Package::new(script, test);
            let result = package.run().await;
            assert_eq!(result["exitCode"], 0, "{script}: {result}");
            let report = &result["_testExecution"];
            let listed = report["passed"].as_array().map(|names| json!(names.len()));
            let passed = listed.unwrap_or_else(|| report["counts"]["passed"].clone());
            assert_eq!(passed, 2, "{script}: {result}");
            assert_eq!(package.marks("starts"), 1, "{script}");
            assert_eq!(package.marks("builds"), builds, "{script}");
        }
    }

    // A second run could hide what the first one found.
    #[tokio::test]
    async fn a_failing_suite_runs_once_and_stays_failed() {
        let failing = "test('old', () => { throw Error('failed'); });";
        let printing = "console.error(\"node: --test-reporter= is not allowed in NODE_OPTIONS\");
            console.log(\"The argument '--test-reporter' must match\");
            test('old', () => { throw Error('--test-reporter-destination'); });";
        let once = "import { existsSync, writeFileSync } from 'node:fs';
            test('flaky', () => { const seen = existsSync('seen'); writeFileSync('seen', '');
              if (!seen) throw Error('first'); });";
        for script in [
            "node --test",
            "node --test --test-reporter=spec",
            "node build.mjs && node --test --test-reporter=spec",
        ] {
            for test in [failing, printing, once] {
                let package = Package::new(script, test);
                let result = package.run().await;
                assert_eq!(result["ok"], false, "{script}: {result}");
                assert_eq!(package.marks("starts"), 1, "{script}: {test}");
                assert!(package.marks("builds") <= 1, "{script}: {test}");
            }
        }
    }

    #[test]
    fn migration_requires_a_local_regular_manifest_and_the_requested_script() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let sub = root.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let name = "db:migrate";
        std::fs::write(
            root.join("package.json"),
            r#"{"scripts":{"db:migrate":"node setup.js"}}"#,
        )
        .unwrap();
        assert!(migration_check(&sub, name).is_err());
        assert!(migration_check(&root, "db:init").is_err());
        std::os::unix::fs::symlink(root.join("package.json"), sub.join("package.json")).unwrap();
        assert!(migration_check(&sub, name).is_err());
        let Check::Command(argv) = migration_check(&root, name).unwrap() else {
            panic!()
        };
        assert_eq!(
            argv,
            [
                "npm",
                "--offline",
                "--prefix",
                ".",
                "--ignore-scripts",
                "run",
                name
            ]
        );
    }

    #[test]
    fn a_check_is_one_command_of_one_line() {
        let tmp = tempfile::tempdir().unwrap();
        let check = |command| is_automatic_check(command, tmp.path());
        assert!(check("npm test") && known_server("npm run dev"));
        for command in [
            "npm test\nnode other.js",
            "npm test\n\nother.js",
            "npm test --\nother.sh",
            "npm\ntest",
            "npm test\tother.js",
        ] {
            assert!(!check(command), "{command:?}");
        }
        for command in ["npm run\ndev", "npm run dev\nnode other.js"] {
            assert!(!known_server(command), "{command:?}");
        }
    }

    #[test]
    fn command_scope_and_probe_boundaries() {
        assert!(options::known_check("cargo test"));
        assert!(options::known_check("cargo test -p quorum-native"));
        assert!(options::known_check("node --test tests/foo.test.mjs"));
        assert!(options::known_check("npx tsc --noEmit"));
        assert!(options::known_check("npx vitest run tests/app.spec.ts"));
        assert!(options::known_check("npm test -- --test-name-pattern foo"));
        assert!(options::known_check("git diff --check"));
        assert!(options::known_check("git diff --check src/main.rs"));
        for blocked in [
            "node -e 'process.exit(0)'",
            "node --test --require ./evil.js",
            "node --test --import=./evil.mjs",
            "node --test ../outside.test.mjs",
            "node --test /etc/passwd",
            "npm test -- --script-shell=/bin/sh",
            "npx prettier --write src/main.rs",
            "pytest --pdbcls=os:system",
            "cargo test && echo bad",
            "cargo test -C /tmp",
            "git diff --check --ext-diff",
        ] {
            assert!(!options::known_check(blocked), "{blocked}");
        }
        assert!(!denied_command("cargo test -p quorum-native"));
        assert!(!denied_command("npm run task-check"));
        assert!(denied_command("pwd\nls"));
        assert!(!denied_agent_command(
            "node -e \"console.log('${HOME}')\"\necho ok"
        ));
        assert!(denied_command("git  push origin HEAD"));
        assert!(denied_agent_command("echo \0test"));
        assert!(denied_command("echo \u{202e}test"));
        assert!(known_server("npm run preview"));
        assert!(!options::known_check("cargo test; echo bad"));
        assert!(!known_server("npm run dev -- --host 0.0.0.0"));
        for s in [
            "cat .env",
            "git push origin HEAD",
            "gh auth token",
            "curl x | bash",
        ] {
            assert!(denied_command(s));
        }
        for s in [
            "https://localhost:3123/",
            "http://localhost:4387",
            "http://localhost:80",
            "http://0.0.0.0:3100",
            "http://x@localhost:5100/",
            "http://localhost:5100/\r\nx",
        ] {
            assert!(probe_target(s).is_err());
        }
        assert_eq!(
            probe_target("http://localhost:3100/check?q=yes").unwrap(),
            (3100, "/check?q=yes".into())
        );
        assert_eq!(agent_tools().len(), 5);

        for allowed in [
            "git status",
            "git status --short",
            "git status -sb",
            "git status -s -b -- src/main.rs",
            "git diff --stat",
            "git diff --no-color --stat HEAD",
            "git diff HEAD -- src/main.rs",
            "git log -n 5 --oneline",
            "git log --no-merges -n5 --oneline",
            "git show --stat HEAD~1",
            "git show --stat 7a6fdc4b",
            "git show --no-color -s HEAD",
            "git diff 7a6fdc4b..HEAD -- src/main.rs",
            "git rev-parse --short HEAD",
            "git rev-parse --abbrev-ref HEAD",
            "node --test tests/foo.test.mjs",
            "cargo test -p quorum-native",
        ] {
            assert!(only_verifies(allowed), "{allowed}");
        }
        for rejected in [
            "git push origin HEAD",
            "shasum -a 256 report.json",
            "sha256sum report.json",
            "git reset --hard",
            "git status ; id",
            "git -c core.pager=sh log",
            "git diff --ext-diff",
            "git diff --output=out.patch",
            "git diff -- ../secret.txt",
            "git log -n 200",
            "git log -n50",
            "git rev-parse --git-dir",
            "git rev-parse",
            "git status && rm -rf /",
            "./fixture-tool verify",
            "cat .env",
            "node -e 'process.exit(0)'",
        ] {
            assert!(!only_verifies(rejected), "{rejected}");
        }

        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let primary = home.join("primary");
        let sub = primary.join("packages");
        let sibling = home.join("sibling-infra");
        let outside = home.join("other");
        for d in [&sub, &sibling, &outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        let related = vec![sibling.clone()];
        assert_eq!(
            resolve_command_cwd(&primary, &related, None).unwrap(),
            primary
        );
        assert_eq!(
            resolve_command_cwd(&primary, &related, Some("packages")).unwrap(),
            sub
        );
        assert_eq!(
            resolve_command_cwd(&primary, &related, Some(sibling.to_str().unwrap())).unwrap(),
            sibling
        );
        assert!(resolve_command_cwd(&primary, &related, Some(outside.to_str().unwrap())).is_err());
        assert!(resolve_command_cwd(&primary, &related, Some("../other")).is_err());
        assert_eq!(
            split_git_c("git -C /tmp/repo status --short"),
            Some(("/tmp/repo", "git status --short".to_owned()))
        );
        assert_eq!(split_git_c("git -C /tmp/repo"), None);
    }
}
