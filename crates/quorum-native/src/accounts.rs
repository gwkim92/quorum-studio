//! Default and named CLI accounts. Never put CLI output, codes or OAuth links in the store.
use crate::{Result, agent, profiles};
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
}
struct Login {
    id: String,
    provider: String,
    profile: String,
    state: &'static str,
    link: Option<String>,
    tx: mpsc::Sender<Action>,
}
enum Action {
    Cancel,
    Code(String),
}

fn spawn(provider: &str, profile: &str, args: &[&str]) -> Result<(AgentChild, tempfile::TempDir)> {
    let mut cmd = agent::command(provider)?;
    profiles::apply(provider, Some(profile), &mut cmd)?;
    cmd.env("NO_COLOR", "1");
    let dir = tempfile::tempdir().map_err(|_| "CLI_START")?;
    let child = child::spawn_command(
        cmd,
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        dir.path(),
    )
    .map_err(|_| "CLI_START")?;
    Ok((child, dir))
}
fn classify(provider: &str, ok: bool, out: &str, err: &str) -> &'static str {
    let text = format!("{out}\n{err}").to_ascii_lowercase();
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
    if [
        "not logged in",
        "unauthenticated",
        "login required",
        "sign in required",
        "not authenticated",
    ]
    .iter()
    .any(|p| text.contains(p))
    {
        return "signedOut";
    }
    if !ok {
        return "unknown";
    }
    match provider {
        "codex"
            if text
                .lines()
                .any(|l| l.trim().starts_with("logged in using ")) =>
        {
            "connected"
        }
        "anti"
            if out.lines().any(|l| {
                let Some((id, name)) = l
                    .trim()
                    .split_once('\t')
                    .or_else(|| l.trim().split_once("  "))
                else {
                    return false;
                };
                !id.is_empty()
                    && !name.trim().is_empty()
                    && !["id", "model", "name"].contains(&id.to_ascii_lowercase().as_str())
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-_:/@+".contains(&b))
            }) =>
        {
            "models"
        }
        _ => "unknown",
    }
}
pub(crate) async fn check(provider: &str, profile: &str) -> Result<Value> {
    static LIMIT: Semaphore = Semaphore::const_new(3);
    let _permit = LIMIT.acquire().await.map_err(|_| "BUSY")?;
    let args: &[&str] = match provider {
        "codex" => &["login", "status"],
        "claude" => &["auth", "status", "--json"],
        "anti" => &["models"],
        _ => return Err("UNKNOWN_AGENT"),
    };
    let (
        AgentChild {
            stdin,
            stdout,
            stderr,
            mut guard,
        },
        _dir,
    ) = match spawn(provider, profile, args) {
        Err("CLI_MISSING") => return Ok(json!({"state":"missing"})),
        other => other?,
    };
    drop(stdin);
    async fn read(stream: impl tokio::io::AsyncRead + Unpin) -> std::io::Result<String> {
        let mut data = String::new();
        stream.take(65537).read_to_string(&mut data).await?;
        if data.len() > 65536 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(data)
    }
    let result = timeout(Duration::from_secs(8), async {
        tokio::try_join!(guard.leader(), read(stdout), read(stderr))
    })
    .await;
    guard.stop().await.map_err(|_| "CLEANUP")?;
    let state = match result {
        Ok(Ok((status, out, err))) => classify(provider, status.success(), &out, &err),
        Ok(Err(_)) => "unknown",
        Err(_) => "timeout",
    };
    Ok(json!({"state":state}))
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
impl Login {
    fn view(&self) -> Value {
        json!({"id":self.id,"provider":self.provider,"profile":self.profile,"state":self.state,"url":self.link})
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
        if matches!(action, "start" | "install") {
            if slot.as_ref().is_some_and(Login::active) {
                return Err("LOGIN_BUSY");
            }
            let (tx, rx) = mpsc::channel(2);
            let mut job = Login {
                id: Uuid::new_v4().to_string(),
                provider: provider.to_owned(),
                profile: profile.to_owned(),
                state: "pending",
                link: None,
                tx,
            };
            if action == "install" {
                if v["confirmed"] != true || v.as_object().is_none_or(|body| body.len() != 3) {
                    return Err("INVALID_INPUT");
                }
                let install = crate::install::Install::prepare(provider)?;
                job.state = "downloading";
                tokio::spawn(install_cli(install, self.login.clone(), rx));
            } else {
                let args: &[&str] = match provider {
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
        if v["id"] != job.id || provider != job.provider || profile != job.profile {
            return Err("LOGIN_EXPIRED");
        }
        match action {
            "status" => {}
            "cancel" if job.active() && job.state != "cancelling" => {
                job.tx
                    .try_send(Action::Cancel)
                    .map_err(|_| "LOGIN_EXPIRED")?;
                job.link = None;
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
            job.link = link(&job.provider, buf);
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
