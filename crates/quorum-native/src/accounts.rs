//! Default and named CLI accounts. Never put CLI output, codes or OAuth links in the store.
use crate::{Result, agent, profiles, tools};
use quorum_process::child::{self, AgentChild};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{Semaphore, mpsc},
    time::{sleep, timeout},
};
use uuid::Uuid;

#[derive(Default)]
pub struct Accounts {
    login: Arc<Mutex<Option<Login>>>,
    pub(crate) snapshots: tokio::sync::Mutex<ConnectionSnapshots>,
    pub(crate) remembered: crate::studio::classic::accounts::Remembered,
    pub(crate) newest: crate::studio::classic::accounts::Newest,
}
pub(crate) type ConnectionSnapshots =
    std::collections::HashMap<(&'static str, bool), (std::time::Instant, Value, Value)>;
struct Login {
    id: String,
    owner: String,
    provider: String,
    profile: String,
    state: &'static str,
    link: Option<String>,
    device_auth: bool,
    device_code: Option<String>,
    tx: mpsc::Sender<Action>,
}
enum Action {
    Cancel,
    Code(String),
}

pub(crate) fn spawn(
    provider: &str,
    profile: &str,
    args: &[&str],
) -> Result<(AgentChild, tempfile::TempDir)> {
    let mut cmd = if provider == "gh" {
        let mut cmd = tokio::process::Command::new(tools::locate("gh")?);
        cmd.env_clear()
            .env("HOME", tools::home()?)
            .env("PATH", tools::cli_path())
            .env("GH_PROMPT_DISABLED", "1");
        if let Some(dir) = std::env::var_os("GH_CONFIG_DIR") {
            cmd.env("GH_CONFIG_DIR", dir);
        }
        cmd
    } else {
        let mut cmd = agent::command(provider)?;
        profiles::apply(provider, Some(profile), &mut cmd)?;
        cmd
    };
    cmd.env("NO_COLOR", "1").env("BROWSER", "/usr/bin/false");
    let dir = tempfile::tempdir().map_err(|_| "CLI_START")?;
    let child = child::spawn_command(
        cmd,
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        dir.path(),
    )
    .map_err(|_| "CLI_START")?;
    Ok((child, dir))
}
// agy models prints a two-column table. Use exactly the same rows for
// the account state and the picker, even when diagnostics share stdout.
pub(crate) fn anti_model_rows(out: &str) -> impl Iterator<Item = (&str, &str)> {
    out.lines().filter_map(|line| {
        let line = line.trim();
        let (id, label) = line.split_once('\t').or_else(|| line.split_once("  "))?;
        let label = label.trim();
        if !agent::valid_model(id)
            || label.is_empty()
            || label.chars().any(char::is_control)
            || matches!(
                id.to_ascii_lowercase().as_str(),
                "id" | "model"
                    | "name"
                    | "warn"
                    | "warning"
                    | "error"
                    | "info"
                    | "debug"
                    | "notice"
                    | "fatal"
            )
        {
            return None;
        }
        Some((id, label))
    })
}

pub(crate) fn classify(provider: &str, ok: bool, out: &str, err: &str) -> &'static str {
    if provider == "claude" {
        return match serde_json::from_str::<Value>(out)
            .ok()
            .and_then(|v| v["loggedIn"].as_bool())
        {
            Some(true) if ok => "connected",
            Some(false) => "signedOut",
            _ => "unknown",
        };
    }
    // Codex prints its own status on stderr. Optional integrations can
    // append warnings on either stream, so only match standalone statuses.
    let mut positive = provider == "anti" && anti_model_rows(out).next().is_some();
    let mut negative = false;
    for line in out.lines().chain(err.lines()) {
        let line = line.trim().to_ascii_lowercase();
        positive |= provider == "codex"
            && line
                .strip_prefix("logged in using ")
                .is_some_and(|mode| !mode.trim().is_empty());
        negative |= match provider {
            "codex" => line == "not logged in",
            "anti" => matches!(
                line.trim_end_matches('.'),
                "not logged in"
                    | "unauthenticated"
                    | "login required"
                    | "sign in required"
                    | "not authenticated"
            ),
            _ => false,
        };
    }
    match (positive, negative) {
        (true, false) if ok && provider == "anti" => "models",
        (true, false) if ok => "connected",
        (false, true) => "signedOut",
        _ => "unknown",
    }
}
pub(crate) async fn check(provider: &str, profile: &str) -> Result<Value> {
    let args: &[&str] = match provider {
        "codex" => &["login", "status"],
        "claude" => &["auth", "status", "--json"],
        "anti" => &["models"],
        _ => return Err("UNKNOWN_AGENT"),
    };
    let state = match capture(provider, profile, args, 8).await {
        Ok((ok, out, err)) => classify(provider, ok, &out, &err),
        Err("CLI_MISSING") => "missing",
        Err("TIMEOUT") => "timeout",
        Err("INVALID_RESPONSE") => "unknown",
        Err(e) => return Err(e),
    };
    Ok(json!({"state":state}))
}

// Never serialize the raw result. Login status and gh may include account
// identifiers and other private fields even in error output.
pub(crate) async fn capture(
    provider: &str,
    profile: &str,
    args: &[&str],
    seconds: u64,
) -> Result<(bool, String, String)> {
    static LIMIT: Semaphore = Semaphore::const_new(6);
    let _permit = LIMIT.acquire().await.map_err(|_| "BUSY")?;
    let (
        AgentChild {
            stdin,
            stdout,
            stderr,
            mut guard,
        },
        _dir,
    ) = spawn(provider, profile, args)?;
    drop(stdin);
    async fn read(stream: impl tokio::io::AsyncRead + Unpin) -> std::io::Result<String> {
        let mut data = String::new();
        stream.take(65537).read_to_string(&mut data).await?;
        if data.len() > 65536 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(data)
    }
    let result = timeout(Duration::from_secs(seconds), async {
        tokio::try_join!(guard.leader(), read(stdout), read(stderr))
    })
    .await;
    guard.stop().await.map_err(|_| "CLEANUP")?;
    let (status, out, err) = result
        .map_err(|_| "TIMEOUT")?
        .map_err(|_| "INVALID_RESPONSE")?;
    Ok((status.success(), out, err))
}

// A general shell must not silently use the host gh profile in a room
// with a selected account. Only the mediated gh process receives a token.
pub(crate) fn isolate_gh(cmd: &mut tokio::process::Command) {
    cmd.env("GH_CONFIG_DIR", "/dev/null")
        .env("GH_PROMPT_DISABLED", "1");
}

pub(crate) fn valid_gh(account: &str) -> bool {
    (1..=39).contains(&account.len())
        && !account.starts_with('-')
        && !account.ends_with('-')
        && account
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub(crate) async fn bind_gh(cmd: &mut tokio::process::Command, account: &str) -> Result<()> {
    if account.is_empty() {
        return Ok(());
    }
    if !valid_gh(account) {
        return Err("GH_ACCOUNT");
    }
    let (success, out, _) = capture(
        "gh",
        profiles::DEFAULT,
        &["auth", "token", "--hostname", "github.com", "-u", account],
        4,
    )
    .await?;
    let token = out.trim();
    if !success || token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("GH_ACCOUNT");
    }
    cmd.env_remove("GITHUB_TOKEN").env("GH_TOKEN", token);
    Ok(())
}

// Only publish complete, allowlisted authorization links. Never join two streams.
fn link(provider: &str, bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    for (i, _) in text.match_indices("https://") {
        let tail = &text[i..];
        let Some(end) = tail.find(|c: char| c.is_whitespace() || "<>\"'\x1b".contains(c)) else {
            continue;
        };
        let url = &tail[..end];
        let Some((base, query)) = url.split_once('?') else {
            continue;
        };
        if query.is_empty() || !url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') {
            continue;
        }
        let valid = match provider {
            "anti" => matches!(
                base,
                "https://accounts.google.com/o/oauth2/auth"
                    | "https://accounts.google.com/o/oauth2/v2/auth"
            ),
            "codex" => matches!(
                base,
                "https://auth.openai.com/oauth/authorize"
                    | "https://chatgpt.com/authorize"
                    | "https://auth.openai.com/authorize"
            ),
            "claude" => [
                "https://claude.ai",
                "https://claude.com",
                "https://platform.claude.com",
                "https://console.anthropic.com",
            ]
            .iter()
            .any(|origin| {
                matches!(
                    base.strip_prefix(origin),
                    Some("/oauth/authorize" | "/authorize")
                )
            }),
            _ => false,
        };
        if valid {
            return Some(url.to_owned());
        }
    }
    None
}
fn device_login(bytes: &[u8]) -> Option<(String, String)> {
    // Codex may wrap both lines in ANSI colors. Only accept whole lines,
    // with a fixed origin/path and the separate, short device code.
    let output = std::str::from_utf8(bytes).ok()?;
    let mut chars = output.chars().peekable();
    let mut clean = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.next_if_eq(&'[').is_some() {
            while chars.next_if(|c| c.is_ascii_digit() || *c == ';').is_some() {}
            chars.next_if_eq(&'m')?;
        } else {
            clean.push(ch);
        }
    }
    let mut url = None;
    let mut code = None;
    for line in clean
        .split_inclusive('\n')
        .filter(|s| s.ends_with('\n'))
        .map(str::trim)
    {
        if matches!(
            line,
            "https://auth.openai.com/codex/device" | "https://chatgpt.com/codex/device"
        ) {
            url = Some(line);
        }
        if let Some((left, right)) = line.split_once('-') {
            if [left, right].iter().all(|part| {
                (4..=5).contains(&part.len())
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            }) {
                code = Some(line);
            }
        }
    }
    Some((url?.to_owned(), code?.to_owned()))
}
impl Login {
    fn view(&self) -> Value {
        let mut view = json!({"id":self.id,"provider":self.provider,"profile":self.profile,"state":self.state,"url":self.link});
        if self.device_auth && self.state == "pending" {
            view["deviceCode"] = json!(self.device_code);
        }
        view
    }
    fn active(&self) -> bool {
        matches!(
            self.state,
            "pending" | "submitted" | "cancelling" | "downloading" | "installing" | "verifying"
        )
    }
}
impl Accounts {
    pub async fn request(&self, v: Value) -> Result<Value> {
        self.request_as("", v).await
    }
    pub(crate) async fn request_as(&self, owner: &str, v: Value) -> Result<Value> {
        let action = v["action"].as_str().ok_or("INVALID_INPUT")?;
        let provider = v["provider"].as_str().unwrap_or("");
        let profile = match v.get("profile") {
            None => profiles::DEFAULT,
            Some(value) => value.as_str().ok_or("INVALID_INPUT")?,
        };
        if matches!(action, "list" | "create" | "rename" | "remove") {
            if action == "remove"
                && self
                    .login
                    .lock()
                    .map_err(|_| "STATE")?
                    .as_ref()
                    .is_some_and(|job| {
                        job.active() && job.provider == provider && job.profile == profile
                    })
            {
                return Err("LOGIN_BUSY");
            }
            return profiles::request(&v);
        }
        if action == "check" {
            if let Some(job) = self.login.lock().map_err(|_| "STATE")?.as_ref() {
                if job.provider == provider
                    && matches!(
                        job.state,
                        "downloading" | "installing" | "verifying" | "cancelling"
                    )
                {
                    return Err("LOGIN_BUSY");
                }
            }
            return check(provider, profile).await;
        }
        let mut slot = self.login.lock().map_err(|_| "STATE")?;
        if matches!(action, "start" | "install" | "update") {
            if let Some(job) = slot.as_ref().filter(|job| job.active()) {
                if action == "start"
                    && !owner.is_empty()
                    && owner == job.owner
                    && job.provider == provider
                    && job.profile == profile
                    && matches!(job.state, "pending" | "submitted")
                    && job.device_auth == (provider == "codex" && v["deviceAuth"] == true)
                {
                    return Ok(job.view());
                }
                return Err("LOGIN_BUSY");
            }
            let (tx, rx) = mpsc::channel(2);
            let mut job = Login {
                id: Uuid::new_v4().to_string(),
                owner: owner.to_owned(),
                provider: provider.to_owned(),
                profile: profile.to_owned(),
                state: "pending",
                link: None,
                device_auth: provider == "codex" && v["deviceAuth"] == true,
                device_code: None,
                tx,
            };
            if action != "start" {
                if v["confirmed"] != true || v.as_object().is_none_or(|body| body.len() != 3) {
                    return Err("INVALID_INPUT");
                }
                let install = if action == "install" {
                    job.state = "downloading";
                    crate::install::Install::prepare(provider)?
                } else if provider == "claude" {
                    job.state = "installing";
                    crate::install::Install::update(self.newest.offered().ok_or("UPDATE_NONE")?)?
                } else {
                    return Err("INVALID_INPUT");
                };
                tokio::spawn(install_cli(install, self.login.clone(), rx));
            } else {
                let args: &[&str] = match provider {
                    "codex" if job.device_auth => &["login", "--device-auth"],
                    "codex" => &["login"],
                    "claude" => &["auth", "login"],
                    "anti" => &["acp", "--login"],
                    _ => return Err("UNKNOWN_AGENT"),
                };
                let (child, dir) = spawn(provider, profile, args)?;
                tokio::spawn(run(child, dir, self.login.clone(), rx));
            }
            let result = job.view();
            *slot = Some(job);
            return Ok(result);
        }
        let Some(job) = slot.as_mut() else {
            return Err("LOGIN_EXPIRED");
        };
        if owner != job.owner
            || v["id"] != job.id
            || provider != job.provider
            || profile != job.profile
        {
            return Err("LOGIN_EXPIRED");
        }
        match action {
            "status" => {}
            "cancel" if job.active() && job.state != "cancelling" => {
                job.tx
                    .try_send(Action::Cancel)
                    .map_err(|_| "LOGIN_EXPIRED")?;
                job.link = None;
                job.device_code = None;
                job.state = "cancelling";
            }
            "code" if job.state == "pending" && job.link.is_some() && provider != "codex" => {
                let code = v["code"].as_str().unwrap_or("").trim();
                if !(8..=2048).contains(&code.len())
                    || !code.bytes().all(|b| {
                        if provider == "anti" {
                            b.is_ascii_alphanumeric() || b"_/-".contains(&b)
                        } else {
                            b.is_ascii_graphic()
                        }
                    })
                {
                    return Err("LOGIN_CODE");
                }
                job.tx
                    .try_send(Action::Code(format!("{code}\n")))
                    .map_err(|_| "LOGIN_EXPIRED")?;
                job.link = None;
                job.state = "submitted";
            }
            _ => return Err("INVALID_INPUT"),
        }
        Ok(job.view())
    }
}
async fn run(
    child: AgentChild,
    _dir: tempfile::TempDir,
    slot: Arc<Mutex<Option<Login>>>,
    mut rx: mpsc::Receiver<Action>,
) {
    let AgentChild {
        mut guard,
        stdin,
        mut stdout,
        mut stderr,
    } = child;
    let mut input = Some(stdin);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (mut a, mut b) = ([0; 4096], [0; 4096]);
    let (mut open_a, mut open_b) = (true, true);
    let timer = sleep(Duration::from_secs(180));
    tokio::pin!(timer);
    let state = loop {
        let (n, data, buf) = tokio::select! {
            _=&mut timer=>break "expired",
            exit=guard.leader()=>break if exit.is_ok_and(|s|s.success()){"finished"}else{"failed"},
            action=rx.recv()=>match action{
                Some(Action::Code(code))=>{
                    let Some(mut stdin)=input.take() else{break "failed"};
                    if !matches!(timeout(Duration::from_secs(2),async{stdin.write_all(code.as_bytes()).await?;stdin.shutdown().await}).await,Ok(Ok(()))){break "failed"}
                    continue
                },
                _=>break "cancelled"
            },
            n=stdout.read(&mut a),if open_a=>{open_a=matches!(n,Ok(1..));(n,&a,&mut out)},
            n=stderr.read(&mut b),if open_b=>{open_b=matches!(n,Ok(1..));(n,&b,&mut err)}
        };
        let Ok(n) = n else { break "failed" };
        let Ok(mut lock) = slot.lock() else {
            break "failed";
        };
        let Some(job) = lock.as_mut() else {
            break "failed";
        };
        if job.state == "pending" && job.link.is_none() {
            buf.extend_from_slice(&data[..n]);
            if buf.len() > 65536 {
                break "failed";
            }
            if job.device_auth {
                if let Some((url, code)) = device_login(buf) {
                    job.link = Some(url);
                    job.device_code = Some(code);
                }
            } else {
                job.link = link(&job.provider, buf);
            }
            if job.link.is_some() {
                out.clear();
                err.clear()
            }
        }
    };
    let cleaned = guard.stop().await.is_ok();
    if let Ok(mut lock) = slot.lock() {
        if let Some(job) = lock.as_mut() {
            job.state = if !cleaned {
                "failed"
            } else if job.state == "cancelling" {
                "cancelled"
            } else {
                state
            };
            job.link = None;
            job.device_code = None;
        }
    }
}

async fn install_cli(
    install: crate::install::Install,
    slot: Arc<Mutex<Option<Login>>>,
    mut rx: mpsc::Receiver<Action>,
) {
    let update = |stage| {
        if let Ok(mut lock) = slot.lock() {
            if let Some(job) = lock.as_mut() {
                if job.state != "cancelling" {
                    job.state = stage;
                }
            }
        }
    };
    let state = tokio::select! {
        biased;
        _=rx.recv()=>"installCancelled",
        result=timeout(Duration::from_secs(180),install.run(update))=>match result{
            Ok(Ok(()))=>"installed",
            Ok(Err(error))=>error,
            Err(_)=>"INSTALL_TIMEOUT"
        }
    };
    drop(install);
    if let Ok(mut lock) = slot.lock() {
        if let Some(job) = lock.as_mut() {
            job.state = if job.state == "cancelling" {
                "installCancelled"
            } else {
                state
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn an_update_never_takes_a_version_from_the_request() {
        let accounts = Accounts::default();
        let ask = |v| accounts.request_as("first", v);
        for wrong in [
            json!({"action":"update","provider":"claude","confirmed":true,"version":"9.9.9"}),
            json!({"action":"update","provider":"claude"}),
            json!({"action":"update","provider":"codex","confirmed":true}),
        ] {
            assert_eq!(ask(wrong).await, Err("INVALID_INPUT"));
        }
        // Nothing newer was shown, so there is nothing to install.
        let update = json!({"action":"update","provider":"claude","confirmed":true});
        assert_eq!(ask(update).await, Err("UPDATE_NONE"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn only_the_initiating_browser_can_poll_a_login() {
        let accounts = Accounts::default();
        let (tx, _rx) = mpsc::channel(1);
        *accounts.login.lock().unwrap() = Some(Login {
            id: "fixture".into(),
            owner: "first".into(),
            provider: "codex".into(),
            profile: "default".into(),
            state: "pending",
            link: Some("https://auth.openai.com/codex/device".into()),
            device_auth: true,
            device_code: Some("ABCD-1234".into()),
            tx,
        });
        let status = json!({"action":"status","provider":"codex","id":"fixture"});
        assert_eq!(
            accounts.request_as("second", status.clone()).await,
            Err("LOGIN_EXPIRED")
        );
        assert_eq!(accounts.request(status.clone()).await, Err("LOGIN_EXPIRED"));
        assert_eq!(
            accounts.request_as("first", status).await.unwrap()["deviceCode"],
            "ABCD-1234"
        );
    }

    #[test]
    fn device_auth_only_returns_verified_complete_lines() {
        let text = b"\x1b[36mhttps://auth.openai.com/codex/device\x1b[0m\n  A7BC-12345\n";
        assert_eq!(
            device_login(text),
            Some((
                "https://auth.openai.com/codex/device".into(),
                "A7BC-12345".into()
            ))
        );
        assert!(device_login(&text[..text.len() - 1]).is_none());
        assert!(
            device_login(b"https://auth.openai.com.attacker/codex/device\nA7BC-12345\n").is_none()
        );
        assert!(device_login(b"https://auth.openai.com/codex/device\nABCD-EFGH extra\n").is_none());
    }
    #[test]
    fn status_lines_ignore_incidental_warnings_and_conflicts() {
        let warning = "Optional integration not logged in";
        assert_eq!(
            classify(
                "codex",
                true,
                "",
                &format!("Logged in using ChatGPT\n{warning}")
            ),
            "connected"
        );
        assert_eq!(classify("codex", true, warning, ""), "unknown");
        assert_eq!(
            classify("codex", false, "", "Logged in using ChatGPT"),
            "unknown"
        );
        assert_eq!(
            classify("codex", true, "Logged in using ChatGPT", "Not logged in"),
            "unknown"
        );
        for warning in [
            "WARNING:  Could not retrieve models",
            "WARN\tNot logged in",
            "error:  failed",
            "Model\tName",
        ] {
            assert_eq!(classify("anti", true, warning, ""), "unknown");
            assert_eq!(anti_model_rows(warning).count(), 0);
        }
        let out = "Warning:  Failed to read optional config\ngemini-demo  Demo";
        assert_eq!(classify("anti", true, out, warning), "models");
        assert_eq!(
            anti_model_rows(out).collect::<Vec<_>>(),
            [("gemini-demo", "Demo")]
        );
        assert_eq!(classify("anti", true, out, "Not logged in"), "unknown");
    }

    #[test]
    fn failed_or_ambiguous_cli_checks_never_imply_login() {
        assert_eq!(
            classify("claude", false, r#"{"loggedIn":true}"#, ""),
            "unknown"
        );
        assert_eq!(classify("codex", true, "", "Not logged in"), "signedOut");
        assert_eq!(
            classify("codex", true, "", "Logged in using ChatGPT"),
            "connected"
        );
        assert_eq!(classify("anti", true, "Model\tName", ""), "unknown");
        assert_eq!(classify("anti", true, "demo\tDemo", ""), "models");
    }
}
