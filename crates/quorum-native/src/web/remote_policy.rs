//! An already authenticated, locally approved app session is required upstream.
//! A positive dialog result applies only to this immutable request. The caller
//! rechecks the device and session after the wait, before entering classic.
use crate::studio::classic;
use serde_json::Value;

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

fn review(name: &str, action: &str, path: &str, data: &Value) -> Option<Access> {
    // Never approve a preview with a hidden suffix. Bound the entire rendered
    // payload, including option values, and escape newlines as JSON text.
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
        "원격 기기 요청을 한 번만 허용할까요?\n{action}\n\n기기  {device}\n대상  {path}\n요청  {details}\n\n직접 요청한 내용과 다르면 거부하세요."
    )))
}

// All that a paired device may do with an ended run. Permitting tests is a
// privilege grant and stays on the Mac. A new action needs its own line here.
fn run_action(body: &Value) -> Option<(&'static str, &'static [&'static str])> {
    const RUN: &[&str] = &["runId", "action"];
    if !body.as_object()?.values().all(Value::is_string) {
        return None;
    }
    Some(match body["action"].as_str()? {
        "resume" => (
            "멈춘 작업을 이어서 진행합니다. 프로젝트가 변경될 수 있습니다.",
            RUN,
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
            &["runId", "action", "agent"],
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
    review(name, label, path, said)
}

fn classify(
    method: &str,
    path: &str,
    query: &str,
    body: &Value,
    said: &Value,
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
                &["path", "worktree", "runId"],
            ),
            "symbols" => (
                "소스 코드를 검색해 일치하는 줄을 원격 기기로 보냅니다.",
                &["q", "limit"],
            ),
            "memory" | "markdown-memory" => ("프로젝트 지침과 메모를 원격 기기로 보냅니다.", &[]),
            "worktree-merge" => ("작업 사본의 병합 가능 여부를 확인합니다.", &["worktree"]),
            _ => return None,
        };
        let args = parameters(query, keys)?;
        if matches!(action, "file" | "diff") && !crate::source::allowed(args["path"].as_str()?) {
            return None;
        }
        return review(name, label, path, &args);
    }

    // Explicit field lists prevent a client from smuggling another operation
    // (including tool selection or a privilege grant) into an approved action.
    let (label, keys): (&str, &[&str]) = match action {
        "message" | "messages" if body.get("text").is_none() => {
            return click(name, path, body, said);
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
            &["taskId"],
        ),
        "retry-message" => (
            "기존 메시지를 다시 실행합니다. 프로젝트가 변경될 수 있습니다.",
            &["messageId"],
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
        "git-commit" => (
            "현재 프로젝트의 커밋 가능한 모든 변경 사항을 Git에 커밋합니다.",
            &["message"],
        ),
        "git-pr" => (
            "현재 브랜치를 원격 저장소에 푸시하고 GitHub에 검토 가능한 일반 풀 리퀘스트를 만듭니다.",
            &["title", "body"],
        ),
        "restore-file" if crate::source::allowed(body["path"].as_str()?) => (
            "파일 하나를 에이전트가 바꾸기 전 내용으로 되돌립니다. 지금 내용은 이 Mac에 따로 보관합니다.",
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
    if body.as_object()?.iter().any(|(k, v)| {
        !keys.contains(&k.as_str()) || !(v.is_string() || v.is_boolean() || v.is_null())
    }) {
        return None;
    }
    review(name, label, path, body)
}

pub(super) async fn authorize(
    method: &str,
    path: &str,
    query: &str,
    body: &Value,
    said: &Value,
    name: &str,
) -> bool {
    match classify(method, path, query, body, said, name) {
        Some(Access::Session) => true,
        Some(Access::Once(prompt)) => confirm(&prompt).await,
        None => false,
    }
}

#[cfg(any(test, not(target_os = "macos")))]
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
    use serde_json::json;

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
        for path in [
            "/api/remote/status",
            "/api/remote/enable",
            "/api/storage/export",
            "/api/storage/backups/private",
            "/api/storage/sessions",
            "/api/storage/sessions/restore",
            "/api/storage/copies/remove",
            "/api/projects/list",
            "/api/projects/relocate",
            "/api/accounts",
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
