//! Only the local, authenticated room API can resolve a live prompt. Answers
//! and grants live in memory. A room document keeps at most the request that
//! was refused or that nobody answered.
mod access;
mod command;
mod held;
mod input;
mod refusal;
mod request;
#[cfg(test)]
mod tests;

use crate::{
    Result,
    studio::{
        Shared, Studio,
        classic::{Call, accounts, integrations::spell_out, rooms, silence, workflow},
        find, now, uuid,
    },
    terminal::{Removal, mentions_removal, ran_removal, removal},
};
use access::{Answer, Grant, Pending, Turn, eligible, room};
pub(crate) use access::{ToolAccess, decide};
pub(crate) use command::Judged;
use command::{Extra, Once, RunDir, Seen};
pub(crate) use held::{ask_anew, earlier_requests, offer_held, unanswered};
pub(crate) use input::typed_request;
use quorum_process::child::watchdog::TurnWatch;
pub(crate) use refusal::Refusal;
use request::{Access, MOST, Request};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    sync::{oneshot, watch},
    time::timeout,
};

const SHELL: &str = "명령 실행";
const DAEMON: &str = "백그라운드 서버";
const INPUT: &str = "실행 중인 프로그램에 입력";
// A second notice for a card that is still open.
const REMIND_BEFORE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Tool,
    Shell,
    /// Text for a program that an earlier command has left running.
    Input,
    Daemon,
    Capability,
    GitHub,
}
impl Kind {
    /// All that a later attempt can show again. The program that waits for
    /// some text ends with its turn.
    const KEPT: [Self; 5] = [
        Self::Tool,
        Self::Shell,
        Self::Daemon,
        Self::Capability,
        Self::GitHub,
    ];
    /// Whether this goes through the provider's own shell.
    fn in_shell(self) -> bool {
        matches!(self, Self::Shell | Self::Input)
    }
    fn name(self) -> &'static str {
        match self {
            Self::Tool => "mcp",
            // Screens show both in the same way.
            Self::Shell | Self::Input => "shell",
            Self::Daemon => "daemon",
            Self::Capability => "capability",
            Self::GitHub => "github",
        }
    }
    fn named(name: &Value) -> Option<Self> {
        Self::KEPT.into_iter().find(|kind| *name == kind.name())
    }
}

/// A permission as the screen calls it.
fn permission(key: &str) -> Option<&'static str> {
    match key {
        "testShell" => Some("테스트·빌드 실행"),
        "fullAccess" => Some("전체 권한"),
        "computerUse" => Some("컴퓨터 사용"),
        _ => None,
    }
}

/// What the user decides about. The texts can come from an agent. The screen
/// shows them as text and never as a link or markup.
struct Ask<'a> {
    kind: Kind,
    server: &'a str,
    tool: &'a str,
    /// The command that has started the program which gets a typed text.
    program: Option<&'a str>,
    extra: Extra,
    /// What the card names beside the words of the agent.
    access: Vec<Access>,
    why: Option<&'a str>,
    /// The command it is for, and what an answer for this run alone is worth.
    check: Option<&'a str>,
    checks: Vec<String>,
    dir: RunDir,
    again: bool,
    /// Why an answer counts for this one time only.
    once: Option<Once>,
    /// An agent with full access runs it. Such an agent never had to ask, so
    /// nothing else is looked at.
    watched: bool,
}
impl<'a> Ask<'a> {
    fn new(kind: Kind, server: &'a str, tool: &'a str) -> Self {
        let lasting = match kind {
            Kind::Tool => true,
            Kind::Capability => tool != "userAction",
            // `within` finds out more about a command.
            Kind::Shell | Kind::Daemon | Kind::GitHub => false,
            // The next program can take the same text for something else.
            Kind::Input => false,
        };
        Self {
            kind,
            server,
            tool,
            program: None,
            extra: Extra::default(),
            access: Vec::new(),
            why: None,
            check: None,
            checks: Vec::new(),
            dir: RunDir::Root,
            again: false,
            once: (!lasting).then_some(Once::Local),
            watched: false,
        }
    }
    /// What a card in this folder has to name, and whether an answer about
    /// this command can be kept for the room.
    fn within(mut self, root: &Path) -> Self {
        let program = (self.kind == Kind::Input).then(|| input::into(self.program));
        self.access = program.into_iter().chain(self.extra.opens(root)).collect();
        if let Some(why) = self.removal(root) {
            self.once = Some(Once::Removes(why));
            return self;
        }
        let command = match self.kind {
            Kind::Shell | Kind::Daemon => Once::reason(self.tool, &self.dir, root),
            _ => self.once.take(),
        };
        self.once = match (command, self.extra.once(root)) {
            // Of these reasons the place is the one that the user has to know.
            (Some(Once::Joined | Once::Local), Some(Once::Outside)) => Some(Once::Outside),
            (command, access) => command.or(access),
        };
        self
    }
    /// The one in which it starts, if that is certain.
    fn folder<'b>(&'b self, root: &'b Path) -> Option<&'b Path> {
        match &self.dir {
            RunDir::Root => Some(root),
            RunDir::Other(folder) => Some(folder),
            RunDir::Unknown => None,
        }
    }
    /// Why the user has to decide about this command although the turn has
    /// every permission. The known checks of the project stay as they are.
    fn removal(&self, root: &Path) -> Option<Removal> {
        let folder = self.folder(root);
        // Another checkout that the user has linked is a project of its own.
        // Nobody has looked whether a watched command stands in one.
        let project = folder.filter(|folder| !self.watched && !folder.starts_with(root));
        let project = project.unwrap_or(root);
        match self.kind {
            Kind::Shell | Kind::Daemon => {
                let at = folder.unwrap_or(root);
                let known = || {
                    crate::terminal::is_automatic_check(self.tool, at)
                        || crate::terminal::is_read_only_verify_command(self.tool, at)
                };
                removal(self.tool, folder, project).filter(|_| !known())
            }
            // Nobody knows in which folder that program is by now.
            Kind::Input => {
                let text = input::lines(self.tool)?;
                mentions_removal(&text).then_some(Removal::Unclear)
            }
            Kind::Tool | Kind::Capability | Kind::GitHub => None,
        }
    }
    /// What a card says about an answer that counts only once.
    fn describe(&self, card: &mut Value) {
        if let Some(once) = &self.once {
            once.describe(card);
        }
        // Where it deletes something is a part of the question.
        if let (Some(Once::Removes(_)), RunDir::Other(folder)) = (&self.once, &self.dir) {
            card["runDir"] = json!(folder.to_string_lossy());
        }
    }
    /// Whether this is only the start of a line, so that nobody can tell what
    /// the whole of it will be.
    fn goes_on(&self) -> bool {
        self.kind == Kind::Input && input::goes_on(self.tool)
    }
    fn opens_too_much(&self) -> bool {
        self.access.len() > MOST
    }
    /// Whether the answer to `shown` answers this as well: every name leads to
    /// the same place, and nothing got stricter.
    fn is_still(&self, shown: &Self) -> bool {
        self.extra == shown.extra
            && self.dir == shown.dir
            && (self.once.is_none() || self.once == shown.once)
    }
    /// The request in words for the run card.
    fn subject(&self) -> Request {
        match self.kind {
            Kind::Tool => format!("{} / {}", self.server, self.tool).into(),
            Kind::Capability => permission(self.tool)
                .or(self.why)
                .unwrap_or_default()
                .into(),
            _ => self.request(),
        }
    }
    /// The words of the agent, and what they would open or where they go.
    fn request(&self) -> Request {
        Request {
            access: self.access.clone(),
            words: match self.kind {
                Kind::Input => input::shown(self.tool),
                _ => self.tool.into(),
            },
        }
    }
    /// The same request as a line for the activity record. Of the commands
    /// that were carried out it only names the known checks.
    fn activity(&self) -> &str {
        match self.kind {
            Kind::Tool => self.tool,
            Kind::Capability => "사용자 확인",
            Kind::Shell | Kind::Daemon | Kind::GitHub => SHELL,
            Kind::Input => INPUT,
        }
    }
    fn remembered(&self) -> Allowed {
        match self.kind {
            Kind::Tool => Allowed::Known("계속 허용한 도구 실행", self.subject().in_one()),
            _ => Allowed::Known("계속 허용한 명령 실행", String::new()),
        }
    }
}

/// What became of a request to run a command.
pub(crate) struct Verdict {
    /// None allows it.
    pub(crate) refusal: Option<Refusal>,
    /// The request as it was judged and shown. None if nobody can tell what it
    /// was about, or if no other request can stand for it.
    pub(crate) request: Option<Judged>,
}

enum Entry {
    Allowed(Allowed),
    Waiting(String, oneshot::Receiver<Answer>),
}

/// Why a request may be carried out. `Gate::note` writes it down.
enum Allowed {
    /// A permission of the room, as a line for the activity record.
    Known(&'static str, String),
    /// The answer to the same request of an earlier attempt.
    Earlier,
    /// The answer on a card, with what the user keeps for the room.
    Card(Option<Box<Grant>>),
}

#[derive(Clone)]
pub(crate) struct Gate {
    shared: Shared,
    room: String,
    index: usize,
    cwd: PathBuf,
    extra_cwds: Vec<PathBuf>,
    batch: Value,
    run_id: Value,
    write: bool,
    shell: bool,
    turn: Option<Arc<Turn>>,
    limit: Duration,
    /// Places that this turn hides. No card can open them. While they are not
    /// known, every place could be one.
    closed: Option<Vec<PathBuf>>,
}

struct Waiting(Shared, String);
impl Drop for Waiting {
    fn drop(&mut self) {
        if let Ok(mut s) = self.0.lock() {
            let n = s.tool_access.pending.len();
            s.tool_access.pending.retain(|p| p.id != self.1);
            if n != s.tool_access.pending.len() {
                s.changed();
            }
        }
    }
}

pub(crate) fn tool_id(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
        && !name.starts_with("sk-")
        && !name.starts_with("ghp_")
}

/// How long a card stays open. A longer wait holds a run slot and the project.
fn approval_limit(value: Option<&str>) -> Duration {
    value
        .and_then(|text| text.trim().parse().ok())
        .filter(|ms| (1..=86_400_000).contains(ms))
        .map_or(Duration::from_secs(600), Duration::from_millis)
}

/// What the permissions of a turn say about a provider command.
enum Automatic<'a> {
    /// It needs no card. This is the line for the activity record, with the
    /// command if it is a known check.
    Yes(&'static str, &'a str),
    /// It would need none, but it can delete or move files somewhere else.
    Asks,
    No,
}

/// Whether a provider command needs a card. It uses the same local,
/// step-scoped grant as the managed terminal. Never reuse a previous one-time
/// answer. A browser launch and a command that names a secret still need a
/// confirmation. The access is full, then tests.
fn automatic<'a>(
    s: &Studio,
    r: &Value,
    step: &Value,
    ask: &Ask<'a>,
    access: (bool, bool),
    root: &Path,
) -> Result<Automatic<'a>> {
    Ok(match permitted(s, r, step, ask, access, root)? {
        Some(_) if ask.removal(root).is_some() || ask.goes_on() => Automatic::Asks,
        Some((label, check)) => Automatic::Yes(label, check),
        None => Automatic::No,
    })
}

fn permitted<'a>(
    s: &Studio,
    r: &Value,
    step: &Value,
    ask: &Ask<'a>,
    access: (bool, bool),
    root: &Path,
) -> Result<Option<(&'static str, &'a str)>> {
    let tool = ask.tool;
    // The rules read what a running program gets, not how Codex writes it.
    let typed = match ask.kind {
        Kind::Input => input::lines(tool),
        _ => None,
    };
    let text = typed.as_deref().unwrap_or(tool);
    let folder = ask.dir.path(root);
    let n = &r["nativeRun"];
    let review = step["role"] == "review"
        && step["write"] == false
        && workflow::review_shell_access(r, step, &s.project);
    let inspects = crate::terminal::is_read_only_verify_command(tool, folder);
    // Provider commands have no check ID or receipt. During a targeted
    // correction only Git inspection can bypass the managed runner.
    if review && workflow::targeted_review(n, step) && !(tool.starts_with("git ") && inspects) {
        return Err("WORKSPACE_COMMAND_BLOCKED");
    }
    if command::opens_browser(text) || command::names_secret(text) {
        return Ok(None);
    }
    Ok(if access.0 {
        Some(("전체 권한으로 명령 실행", ""))
    } else if !ask.extra.is_empty() {
        None
    } else if workflow::sandboxed_shell_access(r, step, &s.project) && !command::is_external(text) {
        Some(("작업 폴더 전체 권한으로 명령 실행", ""))
    } else if review && inspects {
        Some(("검토에 필요한 명령 실행", tool))
    } else if access.1
        && (workflow::workspace_only(n, step) && inspects
            || crate::terminal::is_automatic_check(tool, folder))
    {
        Some(("테스트·빌드 실행 권한으로 명령 실행", tool))
    } else {
        None
    })
}

impl Gate {
    pub(crate) fn open(
        shared: &Shared,
        id: &str,
        index: usize,
        project: &Path,
        write: bool,
    ) -> Result<Option<Self>> {
        let s = shared.lock().map_err(|_| "STATE")?;
        let r = room(&s, id)?;
        let n = &r["nativeRun"];
        if n["classic"] != true {
            return Ok(None);
        }
        if n["remote"] == true || n["demo"] == true || s.remote_room(r) {
            if n["mcp"].is_string() && write {
                return Err("PERMISSION_REQUIRED");
            }
            return Ok(None);
        }
        let cwd_matches = crate::studio::classic::devtools::step_cwd_matches(&s, n, index, project);
        let review_shell = !write
            && n["steps"][index]["role"] == "review"
            && n["steps"][index]["write"] == false
            && workflow::review_shell_access(r, &n["steps"][index], &s.project);
        let writable =
            write && cwd_matches && s.project == project && eligible(&s, r, index, false);
        let shell = cwd_matches
            && ((write && eligible(&s, r, index, true))
                || (review_shell && eligible(&s, r, index, true)));
        if n["mcp"].is_string() && write && !writable {
            return Err("PERMISSION_REQUIRED");
        }
        let extra_cwds = if n["withoutWorkspace"] == true {
            Vec::new()
        } else {
            rooms::related_workspaces(r, &s.project)
        };
        Ok(Some(Self {
            shared: shared.clone(),
            room: id.into(),
            index,
            cwd: project.to_path_buf(),
            extra_cwds,
            batch: n["batch"].clone(),
            run_id: n["id"].clone(),
            write: writable,
            shell,
            turn: s.tool_access.turn(id, &n["id"], index),
            limit: approval_limit(std::env::var("QUORUM_APPROVAL_TIMEOUT").ok().as_deref()),
            closed: None,
        }))
    }

    /// Make this the gate of a running turn: an open card stops the silence
    /// clock, and a request that nobody answers ends the turn.
    pub(crate) fn attend(&mut self, silence: Arc<TurnWatch>) -> Result<()> {
        let turn = Arc::new(Turn {
            room: self.room.clone(),
            run_id: self.run_id.clone(),
            index: self.index,
            silence,
            held: watch::channel(false).0,
        });
        let mut s = self.shared.lock().map_err(|_| "STATE")?;
        s.tool_access.turns.retain(|t| t.strong_count() > 0);
        s.tool_access.turns.push(Arc::downgrade(&turn));
        self.turn = Some(turn);
        Ok(())
    }

    pub(crate) fn close(&mut self, places: Vec<PathBuf>) {
        self.closed = Some(places);
    }
    fn hides(&self, extra: &Extra) -> bool {
        match &self.closed {
            Some(closed) => extra.opens_hidden(closed, &self.cwd),
            None => extra.names_places(),
        }
    }

    fn current<'a>(&self, s: &'a Studio) -> Result<&'a Value> {
        self.current_for(s, false)
    }
    fn current_for<'a>(&self, s: &'a Studio, shell: bool) -> Result<&'a Value> {
        let r = room(s, &self.room)?;
        if !(self.write || shell && self.shell)
            || !eligible(s, r, self.index, shell)
            || r["nativeRun"]["batch"] != self.batch
            || r["nativeRun"]["id"] != self.run_id
        {
            return Err("PERMISSION_REQUIRED");
        }
        Ok(r)
    }
    /// This gate's step, while it is still running in the same attempt.
    fn step_mut<'a>(&self, s: &'a mut Studio) -> Option<&'a mut Value> {
        let run = &mut find(&mut s.data, &self.room).ok()?["nativeRun"];
        if run["batch"] != self.batch || run["id"] != self.run_id {
            return None;
        }
        Some(&mut run["steps"][self.index]).filter(|step| step["status"] == "running")
    }

    pub(crate) fn interactive(&self) -> bool {
        self.write
    }

    // A file lookup does not require shell privileges. Intersect the roots
    // at launch with those still granted to this specific local turn.
    pub(crate) fn permits_related_read(&self, path: &Path) -> bool {
        let Ok(s) = self.shared.lock() else {
            return false;
        };
        let Ok(r) = room(&s, &self.room) else {
            return false;
        };
        let run = &r["nativeRun"];
        if s.fault
            || s.remote_room(r)
            || run["batch"] != self.batch
            || run["id"] != self.run_id
            || run["status"] != "running"
            || run["steps"][self.index]["status"] != "running"
            || run["stopping"] == true
            || run["withoutWorkspace"] == true
            || run["demo"] == true
            || s.active
                .get(&self.room)
                .is_none_or(|live| *live.stop.borrow())
        {
            return false;
        }
        rooms::related_workspaces(r, &s.project)
            .iter()
            .any(|root| self.extra_cwds.contains(root) && path.starts_with(root))
    }

    pub(crate) fn gh_account(&self) -> Result<Option<String>> {
        let s = self.shared.lock().map_err(|_| "STATE")?;
        let room = self.current_for(&s, !self.write)?;
        if room["nativeRun"]["isolated"] == true {
            return Ok(None);
        }
        match &room["ghAccount"] {
            Value::Null => Ok(None),
            Value::String(login) if login.is_empty() => Ok(None),
            Value::String(login) => Ok(Some(login.clone())),
            _ => Err("GH_ACCOUNT"),
        }
    }

    /// The other checkouts this step may use for a command. A provider shell
    /// bypasses the host's restricted Git runner, so only a directly
    /// authorized full-access writer has any.
    fn related_dirs(&self) -> Result<Option<Vec<PathBuf>>> {
        let s = self.shared.lock().map_err(|_| "STATE")?;
        let r = self.current_for(&s, true)?;
        let step = &r["nativeRun"]["steps"][self.index];
        Ok(workflow::step_access(r, step, &s.project, true).0.then(|| {
            rooms::related_workspaces(r, &s.project)
                .into_iter()
                .filter(|root| self.extra_cwds.contains(root))
                .collect()
        }))
    }

    /// The real folder behind a name that a provider gives.
    fn real_dir(&self, text: &str) -> Option<PathBuf> {
        let path = Path::new(text);
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return None;
        }
        // The folder of the step itself can have become a link by now.
        let dir = self.cwd.join(path).canonicalize().ok()?;
        dir.is_dir().then_some(dir)
    }
    fn permits_dir(&self, dir: &Path, related: &[PathBuf]) -> bool {
        let mut roots = related.iter().chain([&self.cwd]);
        roots.any(|root| dir.starts_with(root))
    }

    /// Every folder that a request names. None if one of them leads nowhere.
    fn named_dirs(&self, raw: &Value) -> Option<Vec<PathBuf>> {
        let mut dirs = Vec::new();
        for value in CWD_KEYS.iter().filter_map(|key| raw.get(*key)) {
            if !value.is_null() {
                dirs.push(self.real_dir(value.as_str()?)?);
            }
        }
        dirs.dedup();
        Some(dirs)
    }

    fn see(&self, raw: &Value, access: &Value) -> Seen {
        Seen {
            dirs: self.named_dirs(raw),
            extra: Extra::parse(access),
        }
    }

    /// The folder a provider names for a command, when this step may use it.
    fn run_dir(
        &self,
        command: &str,
        dirs: Option<&[PathBuf]>,
    ) -> std::result::Result<RunDir, Refusal> {
        let related = self.related_dirs().map_err(|_| self.unavailable())?;
        let plain = command.replace(['\'', '"', '\\'], "");
        if related.is_none()
            && (command::redirects_git(command)
                || self
                    .extra_cwds
                    .iter()
                    .any(|path| path.to_str().is_some_and(|p| plain.contains(p))))
        {
            return Err(Refusal::Outside);
        }
        let related = related.unwrap_or_default();
        let dirs = dirs
            .filter(|dirs| dirs.iter().all(|dir| self.permits_dir(dir, &related)))
            .ok_or(Refusal::Outside)?;
        Ok(match dirs {
            [dir] if *dir == self.cwd => RunDir::Root,
            [dir] => RunDir::Other(dir.clone()),
            _ => RunDir::Unknown,
        })
    }

    /// The request as the user can decide about it, or why nobody is asked.
    fn look<'a>(&self, ask: &Ask<'a>, seen: &Seen) -> std::result::Result<Ask<'a>, Refusal> {
        let dir = self.run_dir(ask.tool, seen.dirs.as_deref())?;
        if let Some(why) = command::refusal(ask.kind, ask.tool) {
            return Err(why);
        }
        let extra = seen.extra.clone().ok_or(Refusal::ExtraAccess)?;
        if self.hides(&extra) {
            return Err(Refusal::Hidden);
        }
        if extra.follows_link() {
            return Err(Refusal::Linked);
        }
        let ask = Ask {
            program: ask.program,
            extra,
            dir,
            ..Ask::new(ask.kind, ask.server, ask.tool)
        };
        let ask = ask.within(&self.cwd);
        if ask.opens_too_much() {
            return Err(Refusal::TooMany);
        }
        Ok(ask)
    }

    pub(crate) fn validate_server(&self, server: &str) -> Result<()> {
        let s = self.shared.lock().map_err(|_| "STATE")?;
        let run = &self.current(&s)?["nativeRun"];
        let key = run["mcp"].as_str().ok_or("CUSTOM_CHANGED")?;
        if !s.resolve_mcp(&self.room, key, &s.project)?.contains(server) {
            return Err("CUSTOM_CHANGED");
        }
        Ok(())
    }

    pub(crate) fn trace(&self, kind: &str, label: &str, detail: &str) {
        let Ok(mut s) = self.shared.lock() else {
            return;
        };
        let Some(step) = self.step_mut(&mut s) else {
            return;
        };
        if !step["trace"].is_array() {
            step["trace"] = json!([])
        }
        let trace = step["trace"].as_array_mut().unwrap();
        if trace.len() >= 80 {
            trace.remove(0);
        }
        // It can be a command with a password.
        let detail = crate::source::hide_values(detail);
        trace.push(json!({"kind":kind,"label":label,"detail":detail,"at":now()}));
        if let Some(live) = s.active.get_mut(&self.room) {
            live.streams.entry(self.index).or_default();
        }
        s.changed();
    }

    /// Keep a refused command with what it asked for on top of the sandbox.
    /// Returns what the agent hears about it.
    pub(crate) fn refused_command(
        &self,
        kind: &str,
        request: Request,
        access: &Value,
        why: Refusal,
    ) -> String {
        let request = command::refused(request, access, why, &self.cwd);
        self.record(kind, &request, why);
        refusal::explained(&request, why)
    }

    /// Keep a refused request in the words of the agent.
    pub(crate) fn refused(&self, kind: &str, words: &str, why: Refusal) {
        self.record(kind, &words.into(), why);
    }

    /// Keep a refused request and its reason with the step.
    fn record(&self, kind: &str, request: &Request, why: Refusal) {
        let Ok(mut s) = self.shared.lock() else {
            return;
        };
        let Some(step) = self.step_mut(&mut s) else {
            return;
        };
        refusal::record(step, &self.run_id, kind, request, why);
        s.changed();
    }

    /// `check` is the command that the agent wants to run with it.
    pub(crate) async fn capability(
        &self,
        key: &str,
        why: &str,
        check: Option<&str>,
    ) -> Result<bool> {
        let ask = Ask {
            why: Some(why),
            check,
            ..Ask::new(Kind::Capability, "Quorum", key)
        };
        self.request(&self.with_checks(ask).await?).await
    }
    /// The card names the checks that an answer for this run alone covers.
    async fn with_checks<'a>(&self, mut ask: Ask<'a>) -> Result<Ask<'a>> {
        if ask.kind == Kind::Capability && matches!(ask.tool, "testShell" | "fullAccess") {
            ask.checks =
                workflow::approval::offer(&self.shared, &self.room, &self.cwd, ask.check).await?;
        }
        Ok(ask)
    }
    /// Whether this step may ask for a permission at all.
    fn may_need(&self, key: &str) -> Result<()> {
        let s = self.shared.lock().map_err(|_| "STATE")?;
        let r = self.current(&s)?;
        let n = &r["nativeRun"];
        let step = &n["steps"][self.index];
        match key {
            "userAction" => Ok(()),
            "fullAccess" | "computerUse" if workflow::workspace_only(n, step) => {
                Err("PERMISSION_REQUIRED")
            }
            "testShell" | "fullAccess"
                if !n["mcp"].is_string() && n["selectedWorktree"].is_null() =>
            {
                Ok(())
            }
            "computerUse"
                if cfg!(target_os = "macos")
                    && n["mode"] == "work"
                    && n["retry"] != true
                    && step["stepId"] == "execute"
                    && step["write"] == true
                    && !n["mcp"].is_string()
                    && n["selectedWorktree"].is_null() =>
            {
                Ok(())
            }
            _ => Err("PERMISSION_REQUIRED"),
        }
    }
    pub(crate) async fn ask(&self, server: &str, tool: &str, command: bool) -> Result<bool> {
        let kind = match (command, server) {
            (false, _) => Kind::Tool,
            (true, DAEMON) => Kind::Daemon,
            (true, _) => Kind::Shell,
        };
        let ask = Ask::new(kind, server, tool).within(&self.cwd);
        self.request(&ask).await
    }
    /// Whether this is a check that the step could run if the user had
    /// switched tests on for the room.
    fn needs_tests(&self, command: &str) -> bool {
        let Ok(s) = self.shared.lock() else {
            return false;
        };
        let Ok(r) = room(&s, &self.room) else {
            return false;
        };
        let run = &r["nativeRun"];
        let step = &run["steps"][self.index];
        let from_room = run["transfer"] != true
            && run["computerUse"] != true
            && [
                "automationId",
                "followupId",
                "mailId",
                "mailCall",
                "selectedWorktree",
            ]
            .iter()
            .all(|key| run[*key].is_null());
        let on = |key| rooms::access(r, &s.project, key);
        from_room
            && (step["role"] == "review" || step["role"] == "work" && step["write"] == true)
            && !on("allowTestShell")
            && !on("fullAccess")
            && crate::terminal::is_read_only_verify_command(command, &self.cwd)
    }
    /// Decide about a command of the provider's own shell and the access that
    /// it wants on top of the sandbox.
    pub(crate) async fn command(
        &self,
        raw: &Value,
        command: &str,
        access: &Value,
    ) -> Result<Verdict> {
        let command = crate::terminal::unwrap_shell(command);
        let ask = Ask::new(Kind::Shell, SHELL, &command);
        self.verdict(&ask, raw, access).await
    }
    /// The same about text for a program that an earlier command has left
    /// running, in the words of Codex. The program is that command.
    pub(crate) async fn input(
        &self,
        raw: &Value,
        command: &str,
        access: &Value,
        program: Option<&str>,
    ) -> Result<Verdict> {
        let ask = Ask {
            program,
            ..Ask::new(Kind::Input, INPUT, command)
        };
        self.verdict(&ask, raw, access).await
    }

    /// Decide about a command that an agent with full access runs itself. It
    /// waits for the user only if it can delete or move files elsewhere. None
    /// allows it.
    pub(crate) async fn watched(&self, raw: &Value, command: &str) -> Result<Option<Refusal>> {
        let command = crate::terminal::unwrap_shell(command);
        let ask = self.watch(raw, &command);
        if !matches!(ask.once, Some(Once::Removes(_))) {
            return Ok(None);
        }
        let allowed = match self.decide(&ask).await {
            Ok(Some(allowed)) => allowed,
            Ok(None) => return Ok(Some(Refusal::User)),
            Err("APPROVAL_EXPIRED") => return Err("TASK_BLOCKED"),
            Err(_) => return Ok(Some(Refusal::Unavailable)),
        };
        if !self.watch(raw, &command).is_still(&ask) {
            return Ok(Some(Refusal::Moved));
        }
        let noted = self.note(&ask, allowed);
        Ok(noted.is_err().then_some(Refusal::Unavailable))
    }
    /// Whether a command that has run without a question could have deleted or
    /// moved something about which the user would have been asked.
    pub(crate) fn missed(&self, raw: &Value, command: &str) -> bool {
        let command = crate::terminal::unwrap_shell(command);
        let ask = self.watch(raw, &command);
        matches!(ask.once, Some(Once::Removes(_)))
            && ran_removal(&command, ask.folder(&self.cwd), &self.cwd).is_some()
    }
    fn watch<'a>(&self, raw: &Value, command: &'a str) -> Ask<'a> {
        let dir = match self.named_dirs(raw).as_deref() {
            Some([dir]) if *dir == self.cwd => RunDir::Root,
            Some([dir]) => RunDir::Other(dir.clone()),
            _ => RunDir::Unknown,
        };
        let ask = Ask {
            dir,
            watched: true,
            ..Ask::new(Kind::Shell, SHELL, command)
        };
        ask.within(&self.cwd)
    }

    async fn verdict(&self, ask: &Ask<'_>, raw: &Value, access: &Value) -> Result<Verdict> {
        let seen = self.see(raw, access);
        let refusal = self.judge(ask, raw, access, &seen).await?;
        // A hidden place stays closed, whatever is opened around it later.
        let named = !matches!(refusal, Some(Refusal::Hidden | Refusal::Unreadable));
        let request = seen.judged(ask.kind, ask.tool.to_owned());
        Ok(Verdict {
            refusal,
            request: request.filter(|_| named),
        })
    }

    /// Why this request is not carried out, by what it named at the start.
    async fn judge(
        &self,
        request: &Ask<'_>,
        raw: &Value,
        access: &Value,
        seen: &Seen,
    ) -> Result<Option<Refusal>> {
        let blocked = |why| {
            let plain = seen.extra.as_ref().is_some_and(Extra::is_empty);
            let tests = plain && self.needs_tests(request.tool);
            Ok(Some(if tests { Refusal::TestsOff } else { why }))
        };
        let ask = match self.look(request, seen) {
            Ok(ask) => ask,
            Err(why @ (Refusal::PrivateCopy | Refusal::Unavailable)) => return blocked(why),
            Err(why) => return Ok(Some(why)),
        };
        let allowed = match self.decide(&ask).await {
            Ok(Some(allowed)) => allowed,
            Ok(None) => return Ok(Some(Refusal::User)),
            Err("APPROVAL_EXPIRED") => return Err("TASK_BLOCKED"),
            Err("WORKSPACE_COMMAND_BLOCKED") => return blocked(Refusal::ChecksOnly),
            Err(_) => return Ok(Some(Refusal::Unavailable)),
        };
        // The provider hears only yes or no and uses the names of its request,
        // whatever they lead to by then. A card can be open for minutes.
        match self.look(request, &self.see(raw, access)) {
            Ok(now) if now.is_still(&ask) => {}
            Err(why @ (Refusal::PrivateCopy | Refusal::Unavailable)) => return Ok(Some(why)),
            _ => return Ok(Some(Refusal::Moved)),
        }
        let noted = self.note(&ask, allowed);
        Ok(noted.is_err().then_some(Refusal::Unavailable))
    }

    /// Why no command of this turn gets a card. In a private copy it takes the
    /// permission for tests, and the user has to know that.
    fn unavailable(&self) -> Refusal {
        let copied = self.shared.lock().is_ok_and(|s| {
            room(&s, &self.room).is_ok_and(|room| room["nativeRun"]["isolated"] == true)
        });
        if copied && !self.shell {
            Refusal::PrivateCopy
        } else {
            Refusal::Unavailable
        }
    }

    // This is host-formatted review text, never an executable command.
    // It always needs a new one-time decision and cannot share shell grants.
    pub(crate) async fn github_approval(&self, summary: &str) -> Result<bool> {
        self.request(&Ask::new(Kind::GitHub, "GitHub", summary))
            .await
    }

    /// Decide about a request that names no place.
    async fn request(&self, ask: &Ask<'_>) -> Result<bool> {
        match self.decide(ask).await? {
            Some(allowed) => self.note(ask, allowed).map(|()| true),
            None => Ok(false),
        }
    }

    /// Why this may be carried out. None if the user refuses it.
    async fn decide(&self, ask: &Ask<'_>) -> Result<Option<Allowed>> {
        match ask.kind {
            Kind::Tool if !tool_id(ask.tool) => return Err("PERMISSION_REQUIRED"),
            Kind::Tool => self.validate_server(ask.server)?,
            Kind::Capability => self.may_need(ask.tool)?,
            Kind::Shell | Kind::Input | Kind::Daemon
                if !ask.watched && command::refusal(ask.kind, ask.tool).is_some() =>
            {
                return Err("PERMISSION_REQUIRED");
            }
            _ => {}
        }
        let (id, receiver) = match self.enter(ask)? {
            Entry::Allowed(allowed) => return Ok(Some(allowed)),
            Entry::Waiting(id, receiver) => (id, receiver),
        };
        let _card = Waiting(self.shared.clone(), id);
        let _pause = self.turn.as_ref().map(|turn| turn.silence.wait());
        let Some(answer) = self.answer(receiver).await else {
            self.trace("approval", "승인 대기 시간 만료", ask.activity());
            self.hold(ask)?;
            return Err("APPROVAL_EXPIRED");
        };
        let Answer::Yes(kept) = answer else {
            self.record(ask.kind.name(), &ask.subject(), Refusal::User);
            self.trace("approval", "실행 거절", ask.activity());
            return Ok(None);
        };
        if ask.kind == Kind::Tool {
            self.validate_server(ask.server)?;
        } else {
            let s = self.shared.lock().map_err(|_| "STATE")?;
            self.current_for(&s, ask.kind.in_shell())?;
        }
        Ok(Some(Allowed::Card(kept)))
    }

    /// Write down that a request is carried out. An answer that counts once is
    /// used up by this, and one for the room begins to hold.
    fn note(&self, ask: &Ask<'_>, allowed: Allowed) -> Result<()> {
        let (label, detail) = match allowed {
            Allowed::Known(label, detail) => (label, detail),
            Allowed::Earlier => {
                let mut s = self.shared.lock().map_err(|_| "STATE")?;
                let permissions = s.tool_access.permissions(room(&s, &self.room)?);
                let reply = s.tool_access.earlier(self, ask, &permissions);
                reply.ok_or("STALE_RUN")?.spend();
                ("실행 허용", ask.activity().to_owned())
            }
            Allowed::Card(kept) => {
                if let Some(grant) = kept {
                    let mut s = self.shared.lock().map_err(|_| "STATE")?;
                    s.tool_access.keep(*grant);
                    s.changed();
                }
                ("실행 허용", ask.activity().to_owned())
            }
        };
        self.trace("approval", label, &detail);
        Ok(())
    }

    /// The answer, or None when nobody gave one in time.
    async fn answer(&self, mut receiver: oneshot::Receiver<Answer>) -> Option<Answer> {
        let mut left = self.limit;
        if left > 2 * REMIND_BEFORE {
            if let Ok(answer) = timeout(left - REMIND_BEFORE, &mut receiver).await {
                return Some(answer.unwrap_or(Answer::No));
            }
            self.remind();
            left = REMIND_BEFORE;
        }
        let answer = timeout(left, receiver).await.ok()?;
        Some(answer.unwrap_or(Answer::No))
    }

    fn remind(&self) {
        if let Ok(s) = self.shared.lock() {
            if let Ok(r) = room(&s, &self.room) {
                accounts::notify_approval(r);
            }
        }
    }

    /// Admit a request that is already allowed, or open a card for it.
    fn enter(&self, ask: &Ask<'_>) -> Result<Entry> {
        let mut s = self.shared.lock().map_err(|_| "STATE")?;
        let r = self.current_for(&s, ask.kind.in_shell())?;
        let n = &r["nativeRun"];
        let step = &n["steps"][self.index];
        let (mut allowed, mut asks) = (None, false);
        if ask.kind.in_shell() {
            let access = workflow::step_access(r, step, &s.project, true);
            match automatic(&s, r, step, ask, access, &self.cwd)? {
                Automatic::Yes(label, check) => {
                    let check = Request::from(check).recorded().unwrap_or_default();
                    allowed = Some(Allowed::Known(label, check));
                }
                Automatic::Asks => asks = true,
                Automatic::No => (),
            }
        }
        if allowed.is_none()
            && !asks
            && !matches!(ask.kind, Kind::Tool | Kind::Capability)
            && workflow::workspace_only(n, step)
        {
            // The restricted terminal path already admits known checks.
            // No arbitrary command or background service can be promoted.
            return Err("WORKSPACE_COMMAND_BLOCKED");
        }
        let agent = step["agent"].as_str().ok_or("INVALID_INPUT")?;
        let key = Grant {
            room: self.room.clone(),
            workspace: r["workspace"].as_str().unwrap_or("").into(),
            profile: n["profiles"][agent].as_str().unwrap_or_default().into(),
            selection: n["mcp"].as_str().unwrap_or_default().into(),
            agent: agent.into(),
            server: ask.server.into(),
            request: ask.request(),
            extra: ask.extra.clone(),
        };
        let task = step["taskId"].clone();
        let permissions = s.tool_access.permissions(r);
        if ask.once.is_none() && ask.why.is_none() && s.tool_access.grants.contains(&key) {
            allowed = allowed.or_else(|| Some(ask.remembered()));
        }
        if allowed.is_none() && s.tool_access.earlier(self, ask, &permissions).is_some() {
            allowed = Some(Allowed::Earlier);
        }
        if let Some(allowed) = allowed {
            return Ok(Entry::Allowed(allowed));
        }
        if s.tool_access.pending.len() >= 64 {
            return Err("CUSTOM_BUSY");
        }

        let id = uuid();
        let mut card = json!({"id":id,"agent":key.agent,"taskId":task,"server":ask.server,
            "kind":if ask.kind == Kind::GitHub { "shell" } else { ask.kind.name() },
            "tool":key.request.in_one(),"rememberable":ask.once.is_none(),"expiresAt":after(self.limit)});
        if let Some(access) = key.request.card_access() {
            card["access"] = access;
            card["command"] = json!(key.request.words);
        }
        ask.describe(&mut card);
        if let Some(why) = ask.why {
            card["capability"] = json!(ask.tool);
            let space = |c: char| c.is_whitespace() && c != '\n';
            card["why"] = json!(why.replace(space, " "));
            if matches!(ask.tool, "testShell" | "fullAccess") {
                card["checks"] = json!(ask.checks);
            }
        }
        if ask.again {
            card["again"] = json!(true);
        }
        spell_out(&mut card);
        accounts::notify_approval(room(&s, &self.room)?);
        // A conflict fallback cannot cross an interactive decision. Keep only
        // a revision marker, never the prompt, credentials or an approval.
        let room = find(&mut s.data, &self.room)?;
        room["nativeRun"]["steps"][self.index]["approvalRevision"] = json!(id);
        let (sender, receiver) = oneshot::channel();
        s.tool_access.pending.push(Pending {
            id: id.clone(),
            batch: self.batch.clone(),
            run_id: self.run_id.clone(),
            index: self.index,
            key,
            request: card,
            sender,
        });
        s.changed();
        Ok(Entry::Waiting(id, receiver))
    }
}

fn after(limit: Duration) -> String {
    (OffsetDateTime::now_utc() + limit)
        .format(&Rfc3339)
        .unwrap_or_default()
}

const CWD_KEYS: &[&str] = &[
    "cwd",
    "Cwd",
    "CWD",
    "workdir",
    "workingDir",
    "WorkingDir",
    "workingDirectory",
    "WorkingDirectory",
    "working_directory",
    "working_dir",
];
