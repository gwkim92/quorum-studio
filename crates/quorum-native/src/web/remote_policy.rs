//! An already authenticated, locally approved app session is required upstream.
//! A positive dialog result applies only to this immutable request. The caller
//! rechecks the device and session after the wait, before entering classic.
use crate::{
    refusal, source,
    studio::classic::{
        self,
        integrations::{listed, spelled_out},
    },
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// As much of a list of files as the question about a commit shows, and of
/// one path in it.
const NAMES: usize = 320;
const NAME: usize = 100;

/// An undo changes files, so its question names all of them in full. These are
/// the rows it has for that, and the columns of a row. A longer question can
/// push its own buttons off a small screen.
const ROWS: usize = 20;
const COLUMNS: usize = 60;

/// As many tasks as a choice may name. The host starts at most 14 of a plan.
/// One that an older version stored can be longer, and its page names every
/// ticked task. A lower number would refuse the words that come with them.
const TASKS: usize = 64;

pub(super) const OTHER_PLAN: &str =
    "그사이 계획이 바뀌어 메시지를 보내지 않았습니다. 지금 계획을 확인한 뒤 다시 보내세요.";

#[derive(Debug, PartialEq)]
enum Access {
    Session,
    Once(String),
}

fn visible(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control() || (c.is_whitespace() && c != ' ')
            || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
               | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}')
    })
}

fn id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// Keep the decoder identical to classic's. Reject aliases, duplicate keys,
// empty fields with an invalid escape, and read tickets on this channel.
fn parameters(query: &str, allowed: &[&str]) -> Option<Value> {
    let mut fields = serde_json::Map::new();
    if !query.is_empty() {
        for field in query.split('&') {
            let (key, raw) = field.split_once('=')?;
            if !allowed.contains(&key) || fields.contains_key(key) {
                return None;
            }
            let value = classic::param(field, key);
            if (value.is_empty() && !raw.is_empty()) || !visible(&value) {
                return None;
            }
            fields.insert(key.into(), Value::String(value));
        }
    }
    Some(Value::Object(fields))
}

/// A path in quotes. The end of a long one says more than its start.
fn quoted(path: &str) -> String {
    let long = path.chars().count().saturating_sub(NAME);
    let more = if long > 0 { "…" } else { "" };
    let end: String = path.chars().skip(long).collect();
    spelled_out(&json!(format!("{more}{end}")).to_string())
}

/// The whole path in quotes.
fn whole(path: &str) -> String {
    spelled_out(&json!(path).to_string())
}

/// The files that the user has picked on the device. None if there is one that
/// no request from elsewhere may touch.
fn picked(files: &Value) -> Option<BTreeSet<&str>> {
    let files: Option<BTreeSet<_>> = files.as_array()?.iter().map(Value::as_str).collect();
    files.filter(|files| !files.is_empty() && files.iter().all(|path| source::allowed(path)))
}

/// Whether the question about an undo has room for all of these. Hangul takes
/// two columns.
fn fits(files: &BTreeSet<&str>) -> bool {
    let columns = |path: &str| -> usize {
        let whole = whole(path);
        whole.chars().map(|c| 2 - usize::from(c.is_ascii())).sum()
    };
    let rows = files.iter().map(|path| columns(path).div_ceil(COLUMNS));
    rows.sum::<usize>() <= ROWS
}

pub(super) fn too_many(redo: bool) -> &'static str {
    if redo {
        "파일이 많거나 경로가 길어 이 기기에서는 되돌리기를 취소할 수 없습니다. Mac에서 취소하세요."
    } else {
        "파일이 많거나 경로가 길어 이 기기에서는 되돌릴 수 없습니다. 파일을 줄이거나 Mac에서 되돌리세요."
    }
}

/// The run whose files a device wants to undo or to bring again. This Mac
/// looks at them before it asks anybody.
pub(super) fn undone_run<'a>(method: &str, path: &str, body: &'a Value) -> Option<&'a str> {
    let (room, action) = path.strip_prefix("/api/rooms/")?.split_once('/')?;
    let run = body["runId"].as_str()?;
    let named = id(room) && id(run) && body["files"].is_array();
    (method == "POST" && action == "rollback" && named).then_some(run)
}

fn undoable<'a>(list: &'a Value, path: &str, redo: bool) -> Option<&'a Value> {
    let mut rows = list["files"].as_array()?.iter();
    rows.find(|row| row["path"] == path && row["undone"] == redo)
}

/// Why an undo cannot happen now, whatever somebody would answer. `list` is
/// what the run changed.
pub(super) fn impossible(body: &Value, list: &Value) -> Option<(&'static str, String)> {
    let redo = body["redo"] == true;
    let files = picked(&body["files"])?;
    let named = |wanted: &dyn Fn(Option<&Value>) -> bool| -> Vec<Value> {
        let found = files
            .iter()
            .filter(|path| wanted(undoable(list, path, redo)));
        found.map(|path| json!({"path":path})).collect()
    };
    let missing = named(&|row| row.is_none());
    if !missing.is_empty() {
        let text = if redo {
            "지금 되돌리기를 취소할 수 있는 파일이 아닙니다. 화면을 새로고침해 확인하세요."
        } else {
            "이 실행에서 되돌릴 수 있는 파일이 아닙니다. 화면을 새로고침한 뒤 다시 고르세요."
        };
        let text = format!("{text} 해당 파일: {}", refusal::names(&missing));
        return Some(("STALE_RUN", text));
    }
    let late = named(&|row| row.is_some_and(|row| row["changedSince"] != false));
    let code = "UNDO_CONFLICT";
    let text = refusal::text(code)?.1;
    (!late.is_empty()).then(|| {
        let details = vec![("paths", Value::Array(late))];
        (code, refusal::sentence(text, &details))
    })
}

/// Whether a second look finds the chosen files as the question told of them.
pub(super) fn unchanged(body: &Value, shown: &Value, now: &Value) -> bool {
    let redo = body["redo"] == true;
    let same = |path: &&str| undoable(shown, path, redo) == undoable(now, path, redo);
    shown["moved"] == now["moved"]
        && picked(&body["files"]).is_some_and(|files| files.iter().all(same))
}

/// All files of an undo as its question shows them, each in a row of its own,
/// and what the person at this Mac has to know about them. None if this Mac
/// does not know one of them.
fn undone_files(files: &BTreeSet<&str>, redo: bool, list: &Value) -> Option<String> {
    let (mut agents, mut shared) = (Vec::new(), Vec::new());
    for path in files {
        let row = undoable(list, path, redo).filter(|row| row["changedSince"] == false)?;
        if row["maybeMine"] == false && row["mixed"] == false {
            agents.push(whole(path));
        } else {
            shared.push(whole(path));
        }
    }
    let groups = [
        ("파일", agents),
        ("직접 고친 내용도 함께 바뀔 수 있는 파일", shared),
    ];
    let mut parts: Vec<_> = groups
        .iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(title, names)| format!("{title}  {}개\n{}", names.len(), names.join("\n")))
        .collect();
    if list["moved"] != false {
        parts.push("이 실행 뒤에 새 커밋이 생겼거나 브랜치가 바뀌었습니다. 커밋은 그대로 두고 파일만 바꿉니다.".into());
    }
    fits(files).then(|| format!("\n{}", parts.join("\n\n")))
}

/// The session whose waiting plan this request can start. Words for the
/// coordinator do that, and so does a run that goes on before it has decided.
pub(super) fn coordinated<'a>(method: &str, path: &'a str, body: &Value) -> Option<&'a str> {
    let (session, action) = path.rsplit_once('/')?;
    let auto = body["mode"].as_str().is_none_or(|mode| mode == "auto");
    let open = match action {
        "message" | "messages" => body.get("text").is_some() && auto && !body["taskId"].is_string(),
        "retry-message" | "retry-task" => true,
        "run-action" => matches!(body["action"].as_str(), Some("resume" | "switch_agent")),
        _ => false,
    };
    let known = session.strip_prefix("/api/rooms/").is_some_and(id);
    (method == "POST" && known && open).then_some(session)
}

pub(super) fn at_work(session: &Value) -> bool {
    matches!(
        session["run"]["status"].as_str(),
        Some("running" | "stopping")
    )
}

/// The plan that waits in a session, with the tasks that the request permits
/// to start.
pub(super) fn waiting(mut session: Value, startable: Vec<Value>) -> Value {
    let mut plan = session["plan"].take();
    if plan["status"] != "pending" {
        return Value::Null;
    }
    plan["startable"] = Value::Array(startable);
    plan
}

/// What the page shows as chosen in a plan: exactly {planId, taskIds}.
fn selection(value: &Value) -> Option<(&str, BTreeSet<&str>)> {
    fn named(value: &Value) -> Option<&str> {
        value.as_str().filter(|name| id(name))
    }
    let list = value["taskIds"].as_array()?;
    let tasks: Option<BTreeSet<_>> = list.iter().map(named).collect();
    let choice = (named(&value["planId"])?, tasks?);
    let exact = value.as_object()?.len() == 2 && choice.1.len() == list.len();
    (exact && list.len() <= TASKS).then_some(choice)
}

/// The tasks of this plan that were chosen. None if the choice is about
/// anything else.
fn chosen<'a>((id, tasks): &(&str, BTreeSet<&str>), plan: &'a Value) -> Option<Vec<&'a Value>> {
    let list = plan["tasks"].as_array()?.iter();
    let is_chosen = |task: &&Value| task["id"].as_str().is_some_and(|id| tasks.contains(id));
    let found: Vec<_> = list.filter(is_chosen).collect();
    (plan["id"] == *id && found.len() == tasks.len()).then_some(found)
}

/// Ties a request to the plan that waits now. False if its choice is about
/// another one. Without a choice the host would take all tasks as chosen, but
/// such a client has not shown them to anybody, so it starts none. The host
/// gets no more tasks than the question names.
pub(super) fn bind_plan(body: &mut Value, plan: &Value) -> bool {
    if let Some(given) = body.get("planSelection") {
        let Some(choice) = selection(given) else {
            // Refused like any other field that is not on the list.
            return true;
        };
        if chosen(&choice, plan).is_none() {
            return false;
        }
    }
    if !plan.is_null() {
        body["planSelection"] = json!({"planId":plan["id"],"taskIds":plan["startable"]});
    }
    true
}

/// What the question says of the plan that waits. None if the request leaves
/// open which of its tasks can start.
fn started_tasks(body: &Value, plan: &Value) -> Option<String> {
    let Some(given) = body.get("planSelection") else {
        return plan.is_null().then(String::new);
    };
    let tasks = chosen(&selection(given)?, plan)?;
    if tasks.is_empty() {
        return Some("\n계획  확인을 기다리는 계획은 시작하지 않습니다.".into());
    }
    let names: Vec<_> = tasks.iter().map(|task| titled(task)).collect();
    Some(format!(
        "\n계획  확인을 기다리는 계획에서 고른 작업 {}개를 시작할 수 있습니다: {}",
        names.len(),
        listed(&names, NAMES)
    ))
}

/// The title of a task in quotes. An agent has written it.
fn titled(task: &Value) -> String {
    let title = task["title"].as_str().unwrap_or_default();
    let mut shown: String = title.chars().take(NAME).collect();
    if shown.len() < title.len() {
        shown.push('…');
    }
    spelled_out(&json!(shown).to_string())
}

/// Why nobody was asked about such files, for the person at the device.
pub(super) fn only_on_the_mac(path: &str, body: &Value) -> Option<String> {
    let (_, action) = path.strip_prefix("/api/rooms/")?.split_once('/')?;
    if action == "rollback" && picked(&body["files"]).is_some_and(|files| !fits(&files)) {
        return Some(too_many(body["redo"] == true).into());
    }
    let (files, verb, next) = match action {
        "git-commit" => (&body["files"], "커밋할", "선택에서 빼거나 Mac에서"),
        "rollback" => (&body["files"], "바꿀", "선택에서 빼거나 Mac에서"),
        "worktree-merge" => (&body["commitFiles"], "커밋할", "Mac에서"),
        _ => return None,
    };
    let denied = |path: &&Value| path.as_str().is_some_and(|path| !source::allowed(path));
    let denied = files.as_array()?.iter().filter(denied);
    let rows: Vec<_> = denied.map(|path| json!({"path":path})).collect();
    (!rows.is_empty()).then(|| {
        format!(
            "숨김 파일이나 비밀 정보가 들어 있을 수 있는 파일은 이 기기에서 {verb} 수 없습니다. {next} 진행하세요. 해당 파일: {}",
            refusal::names(&rows)
        )
    })
}

/// One state per file, or null for a file that is gone. Nothing in here can say
/// anything to the person at the Mac.
fn stamps(files: &Value, stamps: Option<Value>) -> bool {
    let Some(stamps) = stamps else { return true };
    let plain =
        |stamp: &str| stamp.len() <= 80 && stamp.bytes().all(|b| b"0123456789abcdef-".contains(&b));
    let fits = |stamp: &Value| stamp.is_null() || stamp.as_str().is_some_and(plain);
    stamps.as_array().is_some_and(|stamps| {
        files.as_array().map(Vec::len) == Some(stamps.len()) && stamps.iter().all(fits)
    })
}

fn review(name: &str, action: &str, path: &str, data: &Value, list: &str) -> Option<Access> {
    // Never approve a preview with a hidden suffix. Bound the entire rendered
    // payload, including option values, and escape newlines as JSON text. Only
    // the list of files for a commit or of tasks to start can be longer, and
    // its question says so.
    let details = data.to_string();
    if name.trim().is_empty()
        || name.chars().count() > 60
        || !visible(name)
        || !visible(&details)
        || details.encode_utf16().count() > 320
    {
        return None;
    }
    let device = Value::String(name.to_owned());
    Some(Access::Once(format!(
        "원격 기기 요청을 한 번만 허용할까요?\n{action}\n\n기기  {device}\n대상  {path}\n요청  {details}{list}\n\n직접 요청한 내용과 다르면 거부하세요."
    )))
}

// All that a paired device may do with an ended run. Permitting tests is a
// privilege grant and stays on the Mac. A new action needs its own line here.
fn run_action(body: &Value) -> Option<(&'static str, &'static [&'static str])> {
    const RUN: &[&str] = &["runId", "action"];
    let mut fields = body.as_object()?.iter();
    if !fields.all(|(key, value)| value.is_string() || key == "planSelection") {
        return None;
    }
    Some(match body["action"].as_str()? {
        "resume" => (
            "멈춘 작업을 이어서 진행합니다. 프로젝트가 변경될 수 있습니다.",
            &["runId", "action", "planSelection"],
        ),
        "retry_review" => (
            "작업 결과를 고치지 않고 다시 검토합니다. 세션 권한에 따라 테스트를 실행할 수 있습니다.",
            RUN,
        ),
        "fix_findings" => (
            "지적된 부분을 고치고 다시 검토합니다. 프로젝트가 변경될 수 있습니다.",
            RUN,
        ),
        "switch_agent" => (
            "다른 에이전트가 남은 작업을 이어서 진행합니다. 프로젝트가 변경될 수 있습니다.",
            &["runId", "action", "agent", "planSelection"],
        ),
        "accept" => (
            "확인하지 못한 항목을 남기고 작업을 완료로 처리합니다. 작업 사본이 있으면 변경 사항을 현재 프로젝트에 반영합니다.",
            RUN,
        ),
        _ => return None,
    })
}

// These name a stored message by its ID. Show the words that this Mac sends
// for it, and let nothing else come along.
fn click(name: &str, path: &str, body: &Value, said: &Value) -> Option<Access> {
    let mut fields = body.as_object()?.iter();
    let label = match fields.next()?.0.as_str() {
        "answer" => {
            "에이전트의 질문에 고른 답을 보냅니다. 세션 권한에 따라 파일을 편집하거나 도구를 실행할 수 있습니다."
        }
        "resend" => {
            "전달되지 않은 지시를 메시지로 다시 보냅니다. 세션 권한에 따라 파일을 편집하거나 도구를 실행할 수 있습니다."
        }
        _ => return None,
    };
    if fields.next().is_some() || !said.is_object() {
        return None;
    }
    review(name, label, path, said, "")
}

/// `known` is what this Mac has on record about the request: the words of a
/// stored message, the plan that the request can start, or the files of the
/// run that an undo is about.
fn classify(
    method: &str,
    path: &str,
    query: &str,
    body: &Value,
    known: &Value,
    name: &str,
) -> Option<Access> {
    if query.len() > 4096 || path.len() > 192 {
        return None;
    }
    let get = match method {
        "GET" if body.is_null() || body.as_object().is_some_and(|v| v.is_empty()) => true,
        "POST" if query.is_empty() && body.is_object() => false,
        _ => return None,
    };
    let session = |keys: &[&str]| parameters(query, keys).map(|_| Access::Session);
    if get {
        match path {
            "/api/version" | "/api/rooms" | "/api/reputation" => return session(&[]),
            "/api/connections" => return session(&["agent", "refresh", "details"]),
            "/api/metrics" => return session(&["days"]),
            "/api/search" | "/api/runs/search" => return session(&["q"]),
            "/api/projects/board" => return session(&["roomId"]),
            _ => (),
        }
    }
    let route = path.strip_prefix("/api/rooms/")?;
    let Some((room, action)) = route.split_once('/') else {
        return (get && id(route) && query.is_empty()).then_some(Access::Session);
    };
    if !id(room) {
        return None;
    }
    if get {
        let (label, keys): (&str, &[&str]) = match action {
            "artifacts" | "decisions" | "git-info" | "git-workflow" => return session(&[]),
            "tree" => return session(&["dir"]),
            "files" => return session(&["q", "limit"]),
            "file" => (
                "프로젝트 파일 내용을 원격 기기로 보냅니다.",
                &["path", "start", "end"],
            ),
            "diff" => (
                "파일의 변경 전후 내용을 원격 기기로 보냅니다.",
                &["path", "from", "worktree", "runId"],
            ),
            "symbols" => (
                "소스 코드를 검색해 일치하는 줄을 원격 기기로 보냅니다.",
                &["q", "limit"],
            ),
            "memory" | "markdown-memory" => ("프로젝트 지침과 메모를 원격 기기로 보냅니다.", &[]),
            "worktree-merge" => ("작업 사본의 병합 가능 여부를 확인합니다.", &["worktree"]),
            "rollback" => (
                "이 실행이 바꾼 파일의 목록을 원격 기기로 보냅니다.",
                &["runId"],
            ),
            _ => return None,
        };
        let args = parameters(query, keys)?;
        let shown = ["path", "from"].map(|key| args.get(key).and_then(Value::as_str));
        if matches!(action, "file" | "diff")
            && !(shown[0].is_some() && shown.into_iter().flatten().all(source::allowed))
        {
            return None;
        }
        if action == "rollback" && args.get("runId").is_none() {
            return None;
        }
        return review(name, label, path, &args, "");
    }

    // Explicit field lists prevent a client from smuggling another operation
    // (including tool selection or a privilege grant) into an approved action.
    let (label, keys): (&str, &[&str]) = match action {
        "message" | "messages" if body.get("text").is_none() => {
            return click(name, path, body, known);
        }
        "message" | "messages" => {
            if body["text"].as_str()?.trim().is_empty()
                || body.get("computerUse").is_some_and(|v| v != false)
            {
                return None;
            }
            (
                "에이전트에게 메시지를 보냅니다. 세션 권한에 따라 파일을 편집하거나 도구를 실행할 수 있습니다.",
                &[
                    "text",
                    "mode",
                    "preset",
                    "taskId",
                    "fromRoom",
                    "computerUse",
                    "worktree",
                    "planSelection",
                ],
            )
        }
        "steer" => (
            "진행 중인 에이전트 작업에 지시를 추가합니다.",
            &["text", "runId"],
        ),
        "stop" => ("진행 중인 작업을 중단합니다.", &["runId"]),
        "continue" => (
            "기존 작업을 이어서 실행합니다. 프로젝트가 변경될 수 있습니다.",
            &["taskId", "text"],
        ),
        "retry-task" => (
            "기존 작업을 다시 실행합니다. 프로젝트가 변경될 수 있습니다.",
            &["taskId", "planSelection"],
        ),
        "retry-message" => (
            "기존 메시지를 다시 실행합니다. 프로젝트가 변경될 수 있습니다.",
            &["messageId", "planSelection"],
        ),
        "run-action" => run_action(body)?,
        "terminal" => {
            if body["confirmed"] != true
                || crate::terminal::denied_command(body["command"].as_str()?)
            {
                return None;
            }
            (
                "Mac의 프로젝트 폴더에서 터미널 명령을 실행하고 결과를 원격 기기로 보냅니다.",
                &["command", "confirmed"],
            )
        }
        "git-commit" if body.get("files").is_some() => (
            "고른 파일의 변경 사항만 현재 프로젝트의 Git에 커밋합니다.",
            &["message", "files"],
        ),
        "git-commit" => (
            "현재 프로젝트의 커밋 가능한 모든 변경 사항을 Git에 커밋합니다.",
            &["message"],
        ),
        // The undo of a whole run stays on the Mac.
        "rollback" if body.get("files").is_none() => return None,
        "rollback" if body["redo"] == true => (
            "되돌렸던 파일을 에이전트가 바꾼 내용으로 다시 바꿉니다. 지금 내용은 이 Mac에 따로 보관합니다.",
            &["runId", "files", "redo"],
        ),
        "rollback" => (
            "고른 파일을 에이전트가 바꾸기 전 내용으로 되돌립니다. 지금 내용은 이 Mac에 따로 보관합니다.",
            &["runId", "files"],
        ),
        "git-pr" => (
            "현재 브랜치를 원격 저장소에 푸시하고 GitHub에 검토 가능한 일반 풀 리퀘스트를 만듭니다.",
            &["title", "body"],
        ),
        "restore-file" if source::allowed(body["path"].as_str()?) => (
            "파일 하나를 에이전트가 바꾸기 전 내용으로 되돌립니다. 직접 고친 내용이 있으면 함께 되돌아가고, 커밋은 그대로 둡니다. 지금 내용은 이 Mac에 따로 보관합니다.",
            &["path", "worktree", "runId"],
        ),
        "worktree-merge" => (
            "작업 사본의 변경 사항을 현재 프로젝트에 병합합니다.",
            &["worktree"],
        ),
        "memory" => (
            "프로젝트 메모 파일에 내용을 기록합니다.",
            &["heading", "content"],
        ),
        "markdown-memory" => (
            "프로젝트 지침 또는 메모 파일의 내용을 덮어씁니다.",
            &["kind", "content"],
        ),
        "diagnostics" => ("이 Mac에서 프로젝트 구문 진단을 실행합니다.", &[]),
        _ => return None,
    };
    // Only these may come with a list: of files, or of the tasks in a plan.
    let mut fields = body.as_object()?.clone();
    let list = if keys.contains(&"files") {
        fields.shift_remove("files");
        // What the page saw of each file, and the branch that it named. The host
        // only gets stricter by them.
        if action == "git-commit"
            && !(stamps(&body["files"], fields.shift_remove("stamps"))
                && fields
                    .shift_remove("branch")
                    .is_none_or(|branch| branch.is_string()))
        {
            return None;
        }
        let files = picked(&body["files"])?;
        if action == "rollback" {
            undone_files(&files, body["redo"] == true, known)?
        } else {
            let names: Vec<_> = files.iter().map(|path| quoted(path)).collect();
            format!("\n파일  {}개: {}", names.len(), listed(&names, NAMES))
        }
    } else if keys.contains(&"planSelection") {
        fields.shift_remove("planSelection");
        started_tasks(body, known)?
    } else {
        String::new()
    };
    if fields.iter().any(|(k, v)| {
        !keys.contains(&k.as_str()) || !(v.is_string() || v.is_boolean() || v.is_null())
    }) {
        return None;
    }
    review(name, label, path, &Value::Object(fields), &list)
}

pub(super) async fn authorize(
    method: &str,
    path: &str,
    query: &str,
    body: &Value,
    known: &Value,
    name: &str,
) -> bool {
    match classify(method, path, query, body, known, name) {
        Some(Access::Session) => true,
        Some(Access::Once(prompt)) => confirm(&prompt).await,
        None => false,
    }
}

/// Tests have nobody at a screen. They set the answer, read the questions and
/// let something happen while one is open.
#[cfg(test)]
#[derive(Default)]
pub(super) struct Screen {
    pub(super) answer: bool,
    pub(super) asked: Vec<String>,
    pub(super) meanwhile: Option<Box<dyn FnOnce()>>,
}

#[cfg(test)]
thread_local! {
    pub(super) static MAC: std::cell::RefCell<Screen> = std::cell::RefCell::default();
}

#[cfg(test)]
async fn confirm(prompt: &str) -> bool {
    let meanwhile = MAC.with_borrow_mut(|screen| {
        screen.asked.push(prompt.to_owned());
        screen.meanwhile.take()
    });
    if let Some(change) = meanwhile {
        change();
    }
    MAC.with_borrow(|screen| screen.answer)
}

#[cfg(all(not(test), not(target_os = "macos")))]
async fn confirm(_: &str) -> bool {
    false
}

#[cfg(any(test, target_os = "macos"))]
fn accepted(success: bool, output: &[u8]) -> bool {
    success && output == b"APPROVED_ONCE\n"
}

#[cfg(all(not(test), target_os = "macos"))]
async fn confirm(prompt: &str) -> bool {
    use std::{process::Stdio, time::Duration};
    use tokio::{io::AsyncWriteExt, process::Command, sync::Semaphore, time::timeout};
    static DISPLAY: Semaphore = Semaphore::const_new(1);
    if ["QUORUM_LOCAL_AUTH_DIALOG", "QUORUM_REMOTE_STEP_UP_DIALOG"]
        .iter()
        .any(|key| std::env::var(key).as_deref() == Ok("0"))
    {
        return false;
    }
    // Never queue stale requests or share a decision between concurrent calls.
    let Ok(_permit) = DISPLAY.try_acquire() else {
        return false;
    };
    // Only the static program is an argument. Input goes through a private
    // pipe as UTF-8 data, never as source, shell arguments, or a log entry.
    const SCRIPT: &str = r#"
        ObjC.import('Foundation');
        const input = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
        const message = ObjC.unwrap($.NSString.alloc.initWithDataEncoding(input, $.NSUTF8StringEncoding));
        if (!message) throw Error('empty');
        const app = Application.currentApplication();
        app.includeStandardAdditions = true;
        const result = app.displayDialog(message, {withTitle:'Quorum Studio · 원격 요청',
          buttons:['거부','한 번 허용'],defaultButton:1,cancelButton:1,withIcon:'caution',givingUpAfter:40});
        result.gaveUp === false && result.buttonReturned === '한 번 허용' ? 'APPROVED_ONCE' : 'DENIED';
    "#;
    let request = async {
        let mut child = Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", SCRIPT])
            .current_dir("/")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        let mut input = child.stdin.take()?;
        input.write_all(prompt.as_bytes()).await.ok()?;
        drop(input);
        let out = child.wait_with_output().await.ok()?;
        Some(accepted(out.status.success(), &out.stdout))
    };
    matches!(
        timeout(Duration::from_secs(43), request).await,
        Ok(Some(true))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(path: &str, query: &str) -> Option<Access> {
        classify("GET", path, query, &Value::Null, &Value::Null, "Phone")
    }

    fn post(action: &str, body: Value) -> Option<Access> {
        say(action, body, &Value::Null)
    }

    fn say(action: &str, body: Value, said: &Value) -> Option<Access> {
        let path = format!("/api/rooms/r/{action}");
        classify("POST", &path, "", &body, said, "Phone")
    }

    #[test]
    fn session_lists_do_not_authorize_local_administration_or_path_aliases() {
        for (path, query) in [
            ("/api/rooms", ""),
            ("/api/rooms/r", ""),
            ("/api/rooms/r/files", "q=a"),
            ("/api/rooms/r/tree", "dir=src"),
            ("/api/connections", "details=yes&agent=claude"),
            ("/api/metrics", "days=7"),
            ("/api/search", "q=hello+world"),
        ] {
            assert_eq!(get(path, query), Some(Access::Session));
        }
        // The commits of a run are for this computer only.
        assert_eq!(get("/api/search", "q=hello&commits=1"), None);
        for path in [
            "/api/remote/status",
            "/api/remote/enable",
            "/api/storage/export",
            "/api/storage/backups/private",
            "/api/storage/sessions",
            "/api/storage/sessions/restore",
            "/api/storage/copies/remove",
            "/api/projects/list",
            "/api/projects/offers",
            "/api/projects/relocate",
            "/api/accounts",
            "/api/accounts/claude/install",
            "/api/accounts/claude/update",
            "/api/local-auth/status",
            "/api/preferences/notify",
            "/api/mcp/servers",
            "/api/rooms/r/project-mcp",
            "/api/rooms/r/sibling-repos",
            "/api/rooms/r/settings",
            "/api/rooms/r/mail",
            "/api/rooms/r/events",
            "/api/rooms/r/attachments/a",
            "/api/rooms/..",
            "/api/rooms/r%2Fsettings",
            "/api/rooms/r//files",
            "/api/rooms/r/tree/../config",
            "/api/rooms/r/files/",
            "/api/rooms//files",
            "/api/rooms/r/unknown",
        ] {
            assert_eq!(get(path, ""), None, "{path}");
            assert_eq!(
                classify("POST", path, "", &json!({}), &Value::Null, "Phone"),
                None,
                "{path}"
            );
        }
        for action in [
            "settings",
            "approve-tool",
            "approve-plan",
            "delete",
            "automations",
            "project-mcp",
            "project-cli",
            "worktree-remove",
            "worktree-keep",
            "worktree-discard",
            "worktree-remerge",
            "rollback",
            "seen",
            "ack-failure",
        ] {
            assert_eq!(post(action, json!({"confirmed":true})), None);
        }
        for (method, path, body) in [
            ("POST", "/api/rooms", json!({})),
            (
                "POST",
                "/api/projects/choose",
                json!({"action":"create","name":"a"}),
            ),
            (
                "POST",
                "/api/projects/choose",
                json!({"action":"name","name":"a"}),
            ),
            ("PUT", "/api/rooms/r", Value::Null),
        ] {
            assert_eq!(
                classify(method, path, "", &body, &Value::Null, "Phone"),
                None
            );
        }
        assert_eq!(get("/api/rooms/r", "qa=read"), None);
    }

    #[test]
    fn shared_form_discloses_the_default_ready_pr_and_push() {
        let Some(Access::Once(prompt)) = post("git-pr", json!({"title":"Review","body":"Fix"}))
        else {
            panic!()
        };
        assert!(prompt.contains("일반 풀 리퀘스트") && prompt.contains("푸시"));
        assert!(!prompt.contains("초안"));
        for flag in ["draft", "push"] {
            assert_eq!(post("git-pr", json!({"title":"Review",(flag):true})), None);
        }
    }

    #[test]
    fn sensitive_reads_and_writes_have_individual_complete_prompts() {
        let file = "/api/rooms/r/file";
        let Some(Access::Once(prompt)) = get(file, "path=src%2Fmain.rs&start=10&end=21") else {
            panic!()
        };
        assert!(prompt.contains("src/main.rs") && prompt.contains("21") && prompt.contains(file));
        let diff = get("/api/rooms/r/diff", "path=src%2Fmain.rs&runId=run-1");
        assert!(matches!(diff, Some(Access::Once(prompt)) if prompt.contains("run-1")));
        // The other name of the file is asked about like the file itself.
        let both = get("/api/rooms/r/diff", "path=b.rs&from=old.rs");
        assert!(matches!(both, Some(Access::Once(prompt)) if prompt.contains("old.rs")));
        for query in ["path=b.rs&from=.env", "from=old.rs"] {
            assert_eq!(get("/api/rooms/r/diff", query), None, "{query}");
        }
        for query in [
            "path=.env",
            "path=..%2Fhidden",
            "path=a&path=b",
            "path=a&p%61th=b",
            "path=a%00b",
            "path=a%FF",
            "path=a&qa=secret",
            "path=%E2%80%AEtest",
        ] {
            assert_eq!(get(file, query), None, "{query}");
        }
        for (action, body) in [
            ("terminal", json!({"command":"pwd","confirmed":true})),
            (
                "message",
                json!({"text":"hello \"quoted\"\nsecond line","mode":"work","computerUse":false}),
            ),
            ("git-commit", json!({"message":"test"})),
            (
                "restore-file",
                json!({"path":"src/main.rs","runId":"run-1"}),
            ),
            ("memory", json!({"content":"memo"})),
        ] {
            let Some(Access::Once(prompt)) = post(action, body.clone()) else {
                panic!("{action}")
            };
            assert!(
                prompt.contains(&body.to_string())
                    && prompt.contains("Phone")
                    && prompt.contains(action)
            );
        }
    }

    fn question(access: Option<Access>) -> String {
        match access {
            Some(Access::Once(prompt)) => prompt,
            other => panic!("{other:?}"),
        }
    }

    /// What this Mac knows about files that only the agent changed.
    fn changed(files: &Value, undone: bool) -> Value {
        let files = files.as_array().into_iter().flatten();
        let rows = files.map(|path| {
            json!({"path":path,"undone":undone,"maybeMine":false,"mixed":false,"changedSince":false})
        });
        json!({"moved":false,"files":rows.collect::<Vec<_>>()})
    }

    // The bodies are those of the page.
    #[test]
    fn a_device_commits_and_takes_back_the_files_that_the_user_picks_on_it() {
        let files = json!(["src/main.rs", "docs/사용 안내.md"]);
        for (action, body, effect) in [
            (
                "git-commit",
                json!({"message":"Fix the login","files":files}),
                "고른 파일의 변경 사항만",
            ),
            (
                "rollback",
                json!({"runId":"run-1","files":files}),
                "바꾸기 전 내용으로 되돌립니다",
            ),
            (
                "rollback",
                json!({"runId":"run-1","files":files,"redo":true}),
                "바꾼 내용으로 다시 바꿉니다",
            ),
        ] {
            let known = changed(&files, body["redo"] == true);
            let prompt = question(say(action, body.clone(), &known));
            let names = if action == "rollback" {
                "2개\n\"docs/사용 안내.md\"\n\"src/main.rs\"\n\n"
            } else {
                "2개: \"docs/사용 안내.md\", \"src/main.rs\"\n\n"
            };
            for shown in [effect, names, "Phone", action] {
                assert!(prompt.contains(shown), "{prompt}");
            }
            let mut rest = body;
            rest.as_object_mut().unwrap().shift_remove("files");
            assert!(prompt.contains(&rest.to_string()), "{prompt}");
        }
        let list = question(get("/api/rooms/r/rollback", "runId=run-1"));
        assert!(list.contains("파일의 목록") && list.contains("run-1"));
        // What the device saw of the files changes nothing in the question, and
        // it cannot hold anything else.
        let commit = |stamps: Value| {
            let mut body = json!({"message":"Fix the login","files":files});
            body["stamps"] = stamps;
            post("git-commit", body)
        };
        let plain = post(
            "git-commit",
            json!({"message":"Fix the login","files":files}),
        );
        assert_eq!(commit(json!(["1a-2b-3c", null])), plain);
        for stamps in [
            json!(["1a-2b-3c"]),
            json!(["허용", null]),
            json!([1, null]),
            json!("1a"),
            json!(null),
        ] {
            assert_eq!(commit(stamps.clone()), None, "{stamps}");
        }
        let onto = |branch: Value| {
            let body = json!({"message":"Fix the login","files":files,"branch":branch});
            post("git-commit", body)
        };
        assert_eq!(onto(json!("main")), plain);
        assert_eq!(onto(json!(["main"])), None);
        // Without a choice it still says that everything goes into the commit.
        let all = question(post("git-commit", json!({"message":"test"})));
        assert!(all.contains("모든 변경 사항") && !all.contains("고른 파일"));
    }

    /// A plan with these tasks waits in a session of this Mac.
    fn plan(titles: &[&str]) -> Value {
        let tasks = titles.iter().enumerate();
        let tasks: Vec<_> = tasks
            .map(|(i, title)| json!({"id":format!("t{i}"),"title":title,"agent":"codex"}))
            .collect();
        let session = json!({"plan":{"id":"p","status":"pending","tasks":tasks}});
        waiting(session, vec![json!("t0")])
    }

    fn rows(ids: &Value) -> Vec<Value> {
        ids.as_array().unwrap().clone()
    }

    fn words(selection: Value) -> Value {
        json!({"text":"진행해","mode":"auto","planSelection":selection})
    }

    #[test]
    fn a_question_about_a_message_tells_which_tasks_of_a_waiting_plan_can_start() {
        let plan = plan(&["로그인 고치기", "a\"\n기기  \"Mac\u{200b}"]);
        let ask = |ids: Value| {
            let prompt = question(say(
                "message",
                words(json!({"planId":"p","taskIds":ids})),
                &plan,
            ));
            assert!(
                prompt.contains(r#"{"text":"진행해","mode":"auto"}"#),
                "{prompt}"
            );
            prompt
        };
        let row = "\n계획  확인을 기다리는 계획에서 고른 작업";
        let both = ask(json!(["t1", "t0"]));
        let names = r#" 2개를 시작할 수 있습니다: "로그인 고치기", "a\"\n기기  \"Mac\u{200b}""#;
        assert!(both.contains(&format!("{row}{names}\n\n")), "{both}");
        let one = ask(json!(["t0"]));
        let names = r#" 1개를 시작할 수 있습니다: "로그인 고치기""#;
        assert!(one.contains(&format!("{row}{names}\n\n")), "{one}");
        let none = ask(json!([]));
        assert!(
            none.contains("\n계획  확인을 기다리는 계획은 시작하지 않습니다.\n\n"),
            "{none}"
        );
    }

    #[test]
    fn tasks_that_do_not_fit_into_the_question_are_shown_by_their_number() {
        let titles: Vec<_> = (0..TASKS)
            .map(|i| format!("{i} {}", "긴 제목 ".repeat(30)))
            .collect();
        let titles: Vec<_> = titles.iter().map(String::as_str).collect();
        let ids: Vec<_> = (0..TASKS).map(|i| format!("t{i}")).collect();
        let body = words(json!({"planId":"p","taskIds":ids}));
        let prompt = question(say("message", body, &plan(&titles)));
        assert!(prompt.contains("작업 64개를") && prompt.contains("…\""));
        let shown = prompt.matches("…\"").count();
        assert!((1..5).contains(&shown), "{prompt}");
        assert!(
            prompt.contains(&format!(" 외 {}개\n\n", TASKS - shown)),
            "{prompt}"
        );
        assert!(prompt.encode_utf16().count() < 1_000, "{prompt}");
    }

    #[test]
    fn a_choice_of_tasks_counts_only_in_its_exact_form_and_for_the_waiting_plan() {
        let plan = plan(&["A", "B"]);
        let right = json!({"planId":"p","taskIds":["t0"]});
        let many: Vec<_> = (0..=TASKS).map(|i| format!("t{i}")).collect();
        let wrong = [
            Value::Null,
            json!(true),
            json!("p"),
            json!(["t0"]),
            json!({}),
            json!({"planId":"p"}),
            json!({"taskIds":["t0"]}),
            json!({"planId":null,"taskIds":["t0"]}),
            json!({"planId":["p"],"taskIds":["t0"]}),
            json!({"planId":"p","taskIds":"t0"}),
            json!({"planId":"p","taskIds":{"0":"t0"}}),
            json!({"planId":"p","taskIds":["t0",1]}),
            json!({"planId":"p","taskIds":["t0",["t1"]]}),
            json!({"planId":"p","taskIds":["t0","t0"]}),
            json!({"planId":"p","taskIds":["t0"],"all":true}),
            json!({"planId":"p","taskIds":["t0 "]}),
            json!({"planId":"p","taskIds":["t".repeat(129)]}),
            json!({"planId":"p","taskIds":many}),
        ];
        let other = [
            json!({"planId":"old","taskIds":["t0"]}),
            json!({"planId":"old","taskIds":[]}),
            json!({"planId":"p","taskIds":["t0","t2"]}),
        ];
        for (selection, known) in wrong
            .iter()
            .map(|selection| (selection, true))
            .chain(other.iter().map(|selection| (selection, false)))
        {
            let mut body = words(selection.clone());
            assert_eq!(bind_plan(&mut body, &plan), known, "{selection}");
            assert_eq!(body["planSelection"], *selection);
            assert_eq!(say("message", body, &plan), None, "{selection}");
        }
        // Nothing waits, so there is nothing to choose.
        assert!(!bind_plan(&mut words(right.clone()), &Value::Null));
        assert_eq!(post("message", words(right.clone())), None);
        // It belongs to words for the coordinator and to a run that goes on.
        for (action, mut body) in [
            ("steer", json!({"text":"진행해"})),
            ("continue", json!({"text":"진행해"})),
            ("git-commit", json!({"message":"test"})),
            ("run-action", json!({"runId":"r","action":"accept"})),
            ("run-action", json!({"runId":"r","action":"fix_findings"})),
        ] {
            assert!(matches!(post(action, body.clone()), Some(Access::Once(_))));
            body["planSelection"] = right.clone();
            assert_eq!(say(action, body, &plan), None, "{action}");
        }
    }

    /// What a device sends for a run that goes on.
    fn restarts() -> [(&'static str, Value); 4] {
        [
            ("run-action", json!({"runId":"r","action":"resume"})),
            (
                "run-action",
                json!({"runId":"r","action":"switch_agent","agent":"claude"}),
            ),
            ("retry-message", json!({"messageId":"m"})),
            ("retry-task", json!({"taskId":"t"})),
        ]
    }

    #[test]
    fn a_run_that_goes_on_takes_the_same_choice_as_a_message() {
        let plan = plan(&["로그인 고치기", "문서 고치기"]);
        for (action, plain) in restarts() {
            // No plan waits, so the question stays as it was.
            let before = question(post(action, plain.clone()));
            assert!(before.contains(&plain.to_string()) && !before.contains("계획"));
            assert_eq!(say(action, plain.clone(), &plan), None, "{action}");
            let mut body = plain.clone();
            body["planSelection"] = json!({"planId":"p","taskIds":["t1"]});
            let prompt = question(say(action, body.clone(), &plan));
            let row = r#"작업 1개를 시작할 수 있습니다: "문서 고치기""#;
            assert!(prompt.contains(row), "{prompt}");
            assert!(prompt.contains(&plain.to_string()), "{prompt}");
            for wrong in [
                Value::Null,
                json!("p"),
                json!(["t1"]),
                json!({"planId":"p","taskIds":["t1"],"all":true}),
                json!({"planId":"p","taskIds":["t1","t1"]}),
                json!({"planId":"old","taskIds":["t1"]}),
            ] {
                body["planSelection"] = wrong;
                assert_eq!(say(action, body.clone(), &plan), None, "{body}");
            }
            body["planSelection"] = json!({"planId":"p","taskIds":[]});
            body["all"] = json!({"planId":"p"});
            assert_eq!(say(action, body, &plan), None, "{action}");
        }
    }

    #[test]
    fn a_message_without_a_choice_starts_nothing_of_a_waiting_plan() {
        let plain = json!({"text":"진행해","mode":"auto"});
        let none = json!({"planId":"p","taskIds":[]});
        let plan = plan(&["A", "B"]);
        // It cannot get to the question as it is.
        assert_eq!(say("message", plain.clone(), &plan), None);
        let tasks = json!([{"id":"t0","title":"A"},{"id":"t1","title":"B"}]);
        let session = json!({"plan":{"id":"p","status":"pending","tasks":tasks}});
        let mut body = plain.clone();
        assert!(bind_plan(&mut body, &waiting(session.clone(), vec![])));
        assert_eq!(body, words(none.clone()));
        // The host gets only those of the chosen tasks that it can start.
        for ids in [json!([]), json!(["t1"])] {
            let plan = waiting(session.clone(), rows(&ids));
            let mut body = words(json!({"planId":"p","taskIds":["t0","t1"]}));
            assert!(bind_plan(&mut body, &plan));
            assert_eq!(body, words(json!({"planId":"p","taskIds":ids})));
        }
        // Without a waiting plan the message and its question stay as they are.
        for status in ["approved", "dismissed"] {
            let plan = json!({"plan":{"id":"p","status":status,"tasks":tasks}});
            let plan = waiting(plan, vec![]);
            let mut body = plain.clone();
            assert!(plan.is_null() && bind_plan(&mut body, &plan));
            assert_eq!(body, plain);
            assert!(!question(say("message", body, &plan)).contains("계획"));
        }
        assert!(waiting(json!({"id":"r"}), vec![]).is_null());
    }

    #[test]
    fn only_words_for_the_coordinator_or_a_run_that_goes_on_can_start_a_plan() {
        let at = |action: &str, body: Value| {
            let path = format!("/api/rooms/r/{action}");
            coordinated("POST", &path, &body) == Some("/api/rooms/r")
        };
        assert!(at("message", json!({"text":"진행해"})));
        assert!(at("messages", json!({"text":"진행해","mode":"auto"})));
        for (action, body) in [
            ("message", json!({"text":"진행해","mode":"work"})),
            ("message", json!({"text":"진행해","taskId":"t0"})),
            ("message", json!({"answer":{"messageId":"m"}})),
            ("steer", json!({"text":"진행해"})),
            ("run-action", json!({"runId":"r","action":"retry_review"})),
            ("run-action", json!({"runId":"r"})),
        ] {
            assert!(!at(action, body));
        }
        for (action, body) in restarts() {
            assert!(at(action, body));
        }
        let body = json!({"text":"진행해"});
        assert_eq!(coordinated("GET", "/api/rooms/r/message", &body), None);
        assert_eq!(coordinated("POST", "/api/rooms/../message", &body), None);
    }

    #[test]
    fn a_list_that_does_not_fit_is_shown_by_its_number_and_first_names() {
        let files: Vec<_> = (0..512).map(|i| format!("src/part-{i}/index.rs")).collect();
        let body = json!({"message":"x".repeat(290),"files":files});
        let prompt = question(post("git-commit", body));
        assert!(prompt.contains(r#"512개: "src/part-0/index.rs", "src/part-1/"#));
        let shown = prompt.matches("/index.rs").count();
        assert!((4..40).contains(&shown), "{prompt}");
        let rest = format!(" 외 {}개\n", 512 - shown);
        assert!(prompt.contains(&rest), "{prompt}");
        assert!(prompt.encode_utf16().count() < 1_000, "{prompt}");
        // One name is longer than the whole line. Its end tells the most.
        let long = format!("src/{}/end.rs", "deep/".repeat(200).trim_end_matches('/'));
        let body = json!({"message":"test","files":[long, "src/main.rs"]});
        let prompt = question(post("git-commit", body));
        assert!(
            prompt.contains("2개: \"…") && prompt.contains("/end.rs\""),
            "{prompt}"
        );
        assert!(prompt.contains("\"src/main.rs\""), "{prompt}");
        assert!(prompt.encode_utf16().count() < 1_000, "{prompt}");
        // Nobody would see the difference between these two names.
        let files = json!(["a\u{200b}.rs", "a.rs"]);
        let body = json!({"message":"test","files":files});
        let prompt = question(post("git-commit", body));
        assert!(prompt.contains(r#""a.rs", "a\u{200b}.rs""#), "{prompt}");
        let body = json!({"runId":"run-1","files":files});
        let prompt = question(say("rollback", body, &changed(&files, false)));
        assert!(prompt.contains("\"a.rs\"\n\"a\\u{200b}.rs\"\n"), "{prompt}");
    }

    #[test]
    fn a_question_about_an_undo_names_every_file_in_full_or_is_not_asked() {
        let ask = |files: &Value, known: &Value| {
            let body = json!({"runId":"run-1","files":files});
            assert_eq!(
                undone_run("POST", "/api/rooms/r/rollback", &body),
                Some("run-1")
            );
            let reason = only_on_the_mac("/api/rooms/r/rollback", &body);
            match say("rollback", body, known) {
                Some(Access::Once(prompt)) => {
                    assert_eq!(reason, None);
                    Ok(prompt)
                }
                _ => Err(reason),
            }
        };
        let some = |count: usize, path: &str| -> Value {
            (0..count)
                .map(|i| json!(format!("{i:02}/{path}")))
                .collect()
        };
        // 58 columns and the quotes are one row, and so is Hangul of half as
        // many letters.
        for (path, most) in [
            ("a".repeat(55), 20),
            ("a".repeat(56), 10),
            ("가".repeat(27), 20),
            ("가".repeat(28), 10),
            ("deep/".repeat(200) + "end.rs", 1),
        ] {
            let files = some(most, &path);
            let prompt = ask(&files, &changed(&files, false)).unwrap();
            for file in files.as_array().unwrap() {
                assert!(prompt.contains(&format!("\n{file}\n")), "{prompt}");
            }
            assert!(
                !prompt.contains('…') && !prompt.contains(" 외 "),
                "{prompt}"
            );
            let more = some(most + 1, &path);
            let reason = ask(&more, &changed(&more, false)).unwrap_err().unwrap();
            assert!(
                reason.contains("파일을 줄이거나 Mac에서") && !reason.contains(&path),
                "{reason}"
            );
        }
        // The same name twice is one file.
        let one = json!(vec!["src/main.rs"; 30]);
        let prompt = ask(&one, &changed(&one, false)).unwrap();
        assert!(prompt.contains("1개\n\"src/main.rs\"\n"), "{prompt}");
    }

    #[test]
    fn a_question_about_an_undo_tells_what_this_mac_does_not_know() {
        let files = json!(["a.js", "b.js"]);
        let ask = |change: &dyn Fn(&mut Value)| {
            let mut known = changed(&files, false);
            change(&mut known);
            say("rollback", json!({"runId":"run-1","files":files}), &known)
        };
        let warned = |prompt: &str| (prompt.contains("직접 고친"), prompt.contains("새 커밋"));
        assert_eq!(warned(&question(ask(&|_| ()))), (false, false));
        for key in ["maybeMine", "mixed"] {
            for value in [json!(true), Value::Null] {
                let prompt = question(ask(&|known| known["files"][1][key] = value.clone()));
                assert_eq!(warned(&prompt), (true, false));
                assert!(prompt.contains("파일  1개\n\"a.js\"\n\n직접"), "{prompt}");
                assert!(prompt.contains("파일  1개\n\"b.js\"\n\n직접"), "{prompt}");
            }
        }
        for value in [json!(true), Value::Null] {
            let prompt = question(ask(&|known| known["moved"] = value.clone()));
            assert_eq!(warned(&prompt), (false, true));
        }
        for wrong in [json!(true), Value::Null] {
            let late = |known: &mut Value| known["files"][1]["changedSince"] = wrong.clone();
            assert_eq!(ask(&late), None);
        }
        assert_eq!(
            ask(&|known| known["files"][1]["undone"] = json!(true)),
            None
        );
        assert_eq!(
            ask(&|known| known["files"][1]["path"] = json!("c.js")),
            None
        );
        assert_eq!(ask(&|known| *known = Value::Null), None);
        // A single file goes back by its path alone. That question says it too.
        let one = question(post("restore-file", json!({"path":"a.js"})));
        assert_eq!(warned(&one), (true, false));
        assert!(one.contains("커밋은 그대로"), "{one}");
    }

    #[test]
    fn a_list_from_a_device_names_only_files_and_comes_with_nothing_else() {
        for files in [
            Value::Null,
            json!([]),
            json!("src/main.rs"),
            json!({"0":"src/main.rs"}),
            json!([["src/main.rs"]]),
            json!([1]),
            json!([""]),
            json!(["src/main.rs", ".env"]),
            json!([".github/workflows/ci.yml"]),
            json!(["config/credentials.json"]),
            json!(["../other/main.rs"]),
            json!(["/etc/hosts"]),
            json!(["a\nb"]),
        ] {
            for body in [
                json!({"message":"test","files":files}),
                json!({"runId":"run-1","files":files}),
            ] {
                let action = if body["runId"].is_null() {
                    "git-commit"
                } else {
                    "rollback"
                };
                let known = changed(&files, false);
                assert_eq!(say(action, body.clone(), &known), None, "{body}");
            }
        }
        let one = json!(["src/main.rs"]);
        let known = changed(&one, false);
        let fine = json!({"runId":"run-1","files":one});
        assert!(say("rollback", fine, &known).is_some());
        for (action, body) in [
            // The undo of a whole run stays on the Mac.
            ("rollback", json!({"runId":"run-1"})),
            (
                "rollback",
                json!({"runId":"run-1","confirmedHead":"1234567"}),
            ),
            (
                "rollback",
                json!({"runId":"run-1","files":one,"confirmedHead":"1234567"}),
            ),
            (
                "rollback",
                json!({"runId":"run-1","files":one,"redo":"true"}),
            ),
            (
                "rollback",
                json!({"runId":"run-1","files":one,"redo":false}),
            ),
            ("restore-step", json!({"runId":"run-1","files":one})),
            (
                "git-commit",
                json!({"message":"test","files":one,"confirmSecret":true}),
            ),
            ("message", json!({"text":"hello","files":one})),
            ("restore-file", json!({"path":"src/main.rs","files":one})),
            (
                "worktree-merge",
                json!({"worktree":"/copy","commitFiles":one}),
            ),
            ("worktree-merge", json!({"worktree":"/copy","files":one})),
        ] {
            assert_eq!(say(action, body.clone(), &known), None, "{action} {body}");
        }
        // This Mac only looks at a run whose files a device names itself.
        let look = |method: &str, path: &str, body: &Value| {
            undone_run(method, path, body).map(String::from)
        };
        let path = "/api/rooms/r/rollback";
        let body = json!({"runId":"run-1","files":one});
        assert_eq!(look("POST", path, &body).as_deref(), Some("run-1"));
        assert_eq!(look("GET", path, &body), None);
        for other in ["/api/rooms/r%2F/rollback", "/api/rooms/r/git-commit"] {
            assert_eq!(look("POST", other, &body), None);
        }
        for body in [
            json!({"runId":"run-1"}),
            json!({"runId":"run-1&redo=true","files":one}),
            json!({"runId":["run-1"],"files":one}),
        ] {
            assert_eq!(look("POST", path, &body), None);
        }
        let list = "/api/rooms/r/rollback";
        for query in ["", "runId=run-1&files=a", "runId=run-1&redo=true", "run=1"] {
            assert_eq!(get(list, query), None, "{query}");
        }
    }

    #[test]
    fn a_device_can_only_ask_for_the_listed_run_actions_by_their_exact_names() {
        let act = |action: Value| post("run-action", json!({"runId":"run","action":action}));
        for (action, effect) in [
            ("resume", "이어서 진행"),
            ("retry_review", "고치지 않고 다시 검토"),
            ("fix_findings", "고치고"),
            ("switch_agent", "다른 에이전트"),
            ("accept", "완료로 처리"),
        ] {
            let Some(Access::Once(prompt)) = act(json!(action)) else {
                panic!("{action}")
            };
            assert!(
                prompt.contains(effect) && prompt.contains(action),
                "{prompt}"
            );
            for other in [
                format!(" {action}"),
                format!("{action} "),
                format!("{action}\n"),
                format!("\u{a0}{action}"),
                action.to_uppercase(),
                format!("{action}_"),
            ] {
                assert_eq!(act(json!(other)), None, "{other:?}");
            }
            for wrong in [
                json!([action]),
                json!({"name":action}),
                json!(true),
                json!(1),
            ] {
                assert_eq!(act(wrong), None);
            }
        }
        for action in [
            "allow_tests_retry",
            "allow_tests_retry ",
            "undo",
            "commit",
            "later",
            "",
        ] {
            assert_eq!(act(json!(action)), None, "{action:?}");
        }
        assert_eq!(post("run-action", json!({"runId":"run"})), None);
    }

    #[test]
    fn a_run_action_from_a_device_carries_nothing_else() {
        let with = |action: &str, key: &str, value: Value| {
            let mut body = json!({"runId":"run","action":action});
            body[key] = value;
            post("run-action", body)
        };
        assert!(with("switch_agent", "agent", json!("codex")).is_some());
        assert_eq!(with("switch_agent", "agent", json!(["codex"])), None);
        assert_eq!(with("switch_agent", "agent", json!(true)), None);
        assert_eq!(with("resume", "agent", json!("codex")), None);
        assert_eq!(with("resume", "fullAccess", json!(true)), None);
        assert_eq!(with("resume", "fullAccess", json!("true")), None);
        assert_eq!(with("resume", "runId", json!(true)), None);
    }

    #[test]
    fn a_click_on_a_device_is_shown_in_the_words_of_this_mac() {
        let pick = json!({"answer":{"messageId":"m","choices":[{"question":0,"option":1}]}});
        let said = json!({"answer":[{"질문":"어디부터 고칠까요?","답":"결제"}]});
        let Some(Access::Once(prompt)) = say("message", pick.clone(), &said) else {
            panic!()
        };
        for shown in ["고른 답", "어디부터 고칠까요?", "결제"] {
            assert!(prompt.contains(shown), "{prompt}");
        }
        let again = json!({"resend":{"messageId":"m"}});
        let note = json!({"text":"환불도 고쳐줘"});
        let Some(Access::Once(prompt)) = say("message", again.clone(), &note) else {
            panic!()
        };
        for shown in ["다시 보냅니다", "환불도 고쳐줘"] {
            assert!(prompt.contains(shown), "{prompt}");
        }

        // Nothing that this Mac cannot put into words, and nothing besides.
        assert_eq!(say("message", pick.clone(), &Value::Null), None);
        for (key, value) in [
            ("text", json!("확인")),
            ("mode", json!("work")),
            ("resend", again["resend"].clone()),
        ] {
            let mut more = pick.clone();
            more[key] = value;
            assert_eq!(say("message", more, &said), None, "{key}");
        }
        for wrong in [
            json!({"Answer":pick["answer"]}),
            json!({"answer ":pick["answer"]}),
            json!({"answers":pick["answer"]}),
            json!({"mode":"auto"}),
            json!({}),
        ] {
            assert_eq!(say("message", wrong.clone(), &said), None, "{wrong}");
        }
        assert_eq!(say("steer", pick, &said), None);
    }

    #[test]
    fn no_hidden_payload_or_implicit_grant() {
        for body in [
            json!({"text":"x","fullAccess":true}),
            json!({"text":"x","mcp":"a"}),
            json!({"text":"x","computerUse":true}),
            json!({"text":"x","preset":{"command":"x"}}),
            json!({"text":"a\u{2066}b"}),
            json!({"text":"x".repeat(321)}),
        ] {
            assert_eq!(post("message", body), None);
        }
        assert_eq!(post("terminal", json!({"command":"pwd"})), None);
        assert_eq!(
            post("terminal", json!({"command":"pwd\nls","confirmed":true})),
            None
        );
        let ask = |query: &str, name: &str| {
            let (path, body) = ("/api/rooms/r/message", json!({"text":"ok"}));
            classify("POST", path, query, &body, &Value::Null, name)
        };
        assert!(ask("", "Phone").is_some());
        assert_eq!(ask("", "name\nforged"), None);
        assert_eq!(ask("x=1", "Phone"), None);
    }

    #[tokio::test]
    async fn dialog_failure_or_non_exact_result_never_grants_a_request() {
        assert!(accepted(true, b"APPROVED_ONCE\n"));
        assert!(!accepted(false, b"APPROVED_ONCE\n"));
        for output in ["", "DENIED\n", "APPROVED_ONCE\nDENIED\n", "gave up:true"] {
            assert!(!accepted(true, output.as_bytes()));
        }
        // Test builds have no system dialog presenter.
        assert!(
            !authorize(
                "POST",
                "/api/rooms/r/message",
                "",
                &json!({"text":"hello"}),
                &Value::Null,
                "Phone"
            )
            .await
        );
    }
}
