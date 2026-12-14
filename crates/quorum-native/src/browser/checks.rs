//! Numeric checks use fixed DOM reads and a closed expression grammar.
//! Other scripts require two separate local confirmations, one for the
//! source and another for the exact result. Neither is inherited.
use super::{
    actions,
    cdp::{self, Chrome},
};
use crate::Result;
use serde_json::{Value, json};
use tokio::time::{Duration, timeout};

const INVALID: &str = "BROWSER_EXPRESSION";
const DENIED: &str = "BROWSER_CHECK_DENIED";
const CHANGED: &str = "BROWSER_BLOCKED";
const MAX: usize = 240;

enum Token {
    Operator(&'static str),
    Literal(Value),
    Fact(usize),
}

struct Check {
    tokens: Vec<Token>,
    facts: Vec<String>,
}

// No arbitrary identifiers, member lookup, assignments or user-supplied
// functions. Strings are accepted only as the sole argument to a fixed
// element-count operation and encoded as JSON in a separate DOM read.
fn fact(s: &str) -> Result<(&str, String)> {
    for name in [
        "document.documentElement.scrollWidth",
        "document.documentElement.scrollHeight",
        "document.documentElement.clientWidth",
        "document.documentElement.clientHeight",
        "document.body.scrollWidth",
        "document.body.scrollHeight",
        "window.innerWidth",
        "window.innerHeight",
        "window.scrollX",
        "window.scrollY",
        "window.devicePixelRatio",
        "innerWidth",
        "innerHeight",
        "scrollX",
        "scrollY",
        "devicePixelRatio",
        "document.title.length",
    ] {
        if let Some(tail) = s.strip_prefix(name) {
            return Ok((tail, name.to_owned()));
        }
    }
    let rest = s
        .strip_prefix("document.querySelectorAll(")
        .ok_or(INVALID)?;
    let quote = rest
        .chars()
        .next()
        .filter(|c| matches!(*c, '\'' | '"'))
        .ok_or(INVALID)?;
    let (selector, tail) = rest[1..].split_once(quote).ok_or(INVALID)?;
    if selector.trim().is_empty()
        || selector.len() > 64
        || !selector
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" .#_-*>,".contains(&c))
    {
        return Err(INVALID);
    }
    let tail = tail.strip_prefix(").length").ok_or(INVALID)?;
    Ok((
        tail,
        format!("document.querySelectorAll({}).length", json!(selector)),
    ))
}

fn literal(s: &str) -> Result<(&str, Value)> {
    for (text, b) in [("true", true), ("false", false)] {
        if let Some(rest) = s.strip_prefix(text) {
            return Ok((rest, json!(b)));
        }
    }
    let end = s
        .bytes()
        .take_while(|c| c.is_ascii_digit() || *c == b'.')
        .count();
    let (raw, tail) = s.split_at(end);
    if raw.len() > 16 {
        return Err(INVALID);
    }
    let n = serde_json::from_str::<Value>(raw).map_err(|_| INVALID)?;
    if !n.is_number() {
        return Err(INVALID);
    }
    Ok((tail, n))
}

impl Check {
    fn parse(raw: &str) -> Result<Self> {
        // A single, fully visible line in the confirmation dialog.
        if raw.len() > MAX
            || !raw.bytes().all(|c| c == b' ' || c.is_ascii_graphic())
            || ["++", "--", "//", "/*", "*/"]
                .iter()
                .any(|v| raw.contains(*v))
        {
            return Err(INVALID);
        }
        let mut tokens = vec![];
        let mut facts = vec![];
        let mut depth = 0u8;
        let mut operand = true;
        let mut s = raw.trim();
        while !s.is_empty() {
            if tokens.len() >= 64 {
                return Err(INVALID);
            }
            if operand {
                if let Some(rest) = s.strip_prefix('(') {
                    if depth >= 8 {
                        return Err(INVALID);
                    }
                    depth += 1;
                    tokens.push(Token::Operator("("));
                    s = rest;
                } else if let Some(op) = ["!", "+", "-"].into_iter().find(|op| s.starts_with(*op)) {
                    tokens.push(Token::Operator(op));
                    s = &s[op.len()..];
                } else if let Ok((rest, value)) = literal(s) {
                    tokens.push(Token::Literal(value));
                    operand = false;
                    s = rest;
                } else {
                    let (rest, value) = fact(s)?;
                    if facts.len() >= 12 {
                        return Err(INVALID);
                    }
                    tokens.push(Token::Fact(facts.len()));
                    facts.push(value);
                    operand = false;
                    s = rest;
                }
            } else if let Some(rest) = s.strip_prefix(')') {
                depth = depth.checked_sub(1).ok_or(INVALID)?;
                tokens.push(Token::Operator(")"));
                s = rest;
            } else {
                let op = [
                    "===", "!==", "<=", ">=", "<", ">", "&&", "||", "+", "-", "*", "/", "%",
                ]
                .into_iter()
                .find(|op| s.starts_with(*op))
                .ok_or(INVALID)?;
                tokens.push(Token::Operator(op));
                operand = true;
                s = &s[op.len()..];
            }
            s = s.trim_start();
        }
        if operand || depth != 0 || facts.is_empty() {
            return Err(INVALID);
        }
        Ok(Self { tokens, facts })
    }

    fn source(&self, snapshot: &Value) -> Result<String> {
        let values = snapshot.as_array().ok_or(INVALID)?;
        if values.len() != self.facts.len() || !values.iter().all(Value::is_number) {
            return Err(INVALID);
        }
        let mut out = String::new();
        for token in &self.tokens {
            match token {
                Token::Operator(op) => out.push_str(op),
                Token::Literal(v) => out.push_str(&v.to_string()),
                Token::Fact(i) => out.push_str(&values[*i].to_string()),
            }
            // Separating tokens prevents accidental ++, -- or comments.
            out.push(' ');
        }
        Ok(out)
    }
}

// The fixed dialog script reads JSON from stdin. No part of the page, the
// expression, or the user profile is interpolated into OS commands or argv.
#[cfg(all(target_os = "macos", not(test)))]
async fn approve(origin: &str, raw: &str) -> Result<()> {
    use std::process::Stdio;
    use tokio::{io::AsyncWriteExt, process::Command};
    const DIALOG: &str = r#"
        ObjC.import('Foundation');
        const bytes = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
        const data = JSON.parse(ObjC.unwrap($.NSString.alloc.initWithDataEncoding(bytes,$.NSUTF8StringEncoding)));
        const app = Application.currentApplication();
        app.includeStandardAdditions = true;
        app.activate();
        const text = '전용 Chrome의 현재 페이지를 한 번 검사할까요?\n' + data.origin
            + '\n\n확인식\n' + data.expression
            + '\n\n페이지 크기와 요소 수 등 숫자만 읽습니다. 현재 대화의 에이전트에는 참·거짓 또는 숫자 한 개만 보냅니다.';
        const result = app.displayDialog(text, {withTitle:'Quorum Studio', buttons:['거절','한 번 검사'],
            defaultButton:1,cancelButton:1,givingUpAfter:30});
        (result.gaveUp === false && result.buttonReturned === '한 번 검사') ? 'approved' : 'denied';
    "#;
    static PROMPT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    if std::env::var("QUORUM_LOCAL_AUTH_DIALOG").as_deref() == Ok("0") {
        return Err(DENIED);
    }
    let _permit = PROMPT.try_acquire().map_err(|_| DENIED)?;
    let mut dialog = Command::new("/usr/bin/osascript")
        .env_clear()
        .current_dir("/")
        .args(["-l", "JavaScript", "-e", DIALOG])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| DENIED)?;
    let input = json!({"origin":origin,"expression":raw});
    dialog
        .stdin
        .take()
        .ok_or(DENIED)?
        .write_all(input.to_string().as_bytes())
        .await
        .map_err(|_| DENIED)?;
    let out = dialog.wait_with_output().await.map_err(|_| DENIED)?;
    if out.status.success() && out.stdout == b"approved\n" {
        Ok(())
    } else {
        Err(DENIED)
    }
}

#[cfg(any(not(target_os = "macos"), test))]
async fn approve(_: &str, _: &str) -> Result<()> {
    Err(DENIED)
}

fn same_page(before: &Value, current: &Value) -> Result<()> {
    if !["id", "loaderId", "url"].into_iter().all(|key| {
        before[key].as_str().is_some_and(|s| !s.is_empty()) && before[key] == current[key]
    }) || before["url"].as_str().and_then(cdp::origin).is_none()
    {
        return Err(CHANGED);
    }
    Ok(())
}

fn evaluation(id: u64, expression: String) -> Value {
    json!({"contextId":id,"expression":expression,"returnByValue":true,
        "throwOnSideEffect":true,"includeCommandLineAPI":false,"userGesture":false,
        "awaitPromise":false,"silent":true,"timeout":250})
}

fn result(reply: &Value) -> Result<Value> {
    let value = &reply["result"]["value"];
    if !reply["exceptionDetails"].is_null() || !(value.is_boolean() || value.is_number()) {
        return Err(INVALID);
    }
    Ok(json!({"content":[{"type":"text","text":value.to_string()}]}))
}

pub(super) async fn evaluate(c: &mut Chrome, raw: &str) -> Result<Value> {
    let Ok(check) = Check::parse(raw) else {
        if cfg!(test) || std::env::var("QUORUM_LOCAL_AUTH_DIALOG").as_deref() == Ok("0") {
            return Err(INVALID);
        }
        static BUSY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let _permit = BUSY.try_acquire().map_err(|_| DENIED)?;
        return script(c, raw, |origin, text, output| async move {
            crate::studio::classic::integrations::computer::review_script(&origin, &text, output)
                .await
                .map_err(|_| DENIED)
        })
        .await;
    };
    if c.is_headless() {
        return Err(DENIED);
    }
    let before = actions::frame(c).await?;
    same_page(&before, &before)?;
    let origin = before["url"]
        .as_str()
        .and_then(cdp::origin)
        .ok_or(CHANGED)?;
    timeout(Duration::from_secs(32), approve(&origin, raw))
        .await
        .map_err(|_| DENIED)??;
    timeout(Duration::from_secs(4), async {
        same_page(&before, &actions::frame(c).await?)?;
        let script = format!("return [{}];", check.facts.join(","));
        let snapshot = actions::read(c, &before, &script).await?;
        let source = check.source(&snapshot)?;
        // This final check has neither DOM names nor user-provided source.
        let context = c
            .call(
                "Page.createIsolatedWorld",
                json!({
                    "frameId":before["id"],"worldName":"quorum-numeric-checks"
                }),
            )
            .await?;
        let id = context["executionContextId"].as_u64().ok_or(INVALID)?;
        same_page(&before, &actions::frame(c).await?)?;
        let reply = c.call("Runtime.evaluate", evaluation(id, source)).await?;
        same_page(&before, &actions::frame(c).await?)?;
        result(&reply)
    })
    .await
    .map_err(|_| "BROWSER_CHECK_TIMEOUT")?
}

// A page script may mutate the temporary tab. Do not reuse the isolated
// worlds used by the host for trusted reads or numeric comparisons.
fn visible(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(|c| {
        (c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
            || matches!(c, '\u{061c}' | '\u{00ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    })
}

fn rendered(reply: &Value) -> Result<String> {
    if !reply["exceptionDetails"].is_null() || !reply["result"].is_object() {
        return Err(INVALID);
    }
    let mut text = serde_json::to_string_pretty(&reply["result"]["value"]).map_err(|_| INVALID)?;
    if !visible(&text) {
        return Err(INVALID);
    }
    let mut units = 0;
    let end = text.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > 4000
    });
    if let Some((at, _)) = end {
        text.truncate(at);
    }
    Ok(text)
}

async fn script<F: Future<Output = Result<()>>>(
    c: &mut Chrome,
    source: &str,
    review: impl Fn(String, String, bool) -> F,
) -> Result<Value> {
    if c.is_headless() || !visible(source) || source.encode_utf16().count() > 2000 {
        return Err(INVALID);
    }
    let before = actions::frame(c).await?;
    same_page(&before, &before)?;
    let origin = before["url"]
        .as_str()
        .and_then(cdp::origin)
        .ok_or(CHANGED)?;
    let source = source.trim();
    review(origin.clone(), source.to_owned(), false).await?;
    let text =
        timeout(Duration::from_secs(7), async {
            same_page(&before, &actions::frame(c).await?)?;
            let context=c.call("Page.createIsolatedWorld",json!({
            "frameId":before["id"],"worldName":format!("quorum-script-{}",uuid::Uuid::new_v4())
        })).await?;
            let id = context["executionContextId"].as_u64().ok_or(INVALID)?;
            same_page(&before, &actions::frame(c).await?)?;
            let reply=c.call("Runtime.evaluate",json!({
            "contextId":id,"expression":source,"returnByValue":true,"awaitPromise":true,
            "silent":true,"timeout":2000,"userGesture":false,"includeCommandLineAPI":false
        })).await?;
            same_page(&before, &actions::frame(c).await?)?;
            rendered(&reply)
        })
        .await
        .map_err(|_| "BROWSER_CHECK_TIMEOUT")??;
    review(origin, text.clone(), true).await?;
    same_page(&before, &actions::frame(c).await?)?;
    Ok(json!({"content":[{"type":"text","text":format!("평가 결과\n{text}")}]}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions_only_compile_scalar_values_and_fixed_operators() {
        let check=Check::parse("(document.documentElement.scrollWidth - innerWidth) > 1 && document.querySelectorAll('main > button').length === 2").unwrap();
        assert_eq!(
            check.facts,
            [
                "document.documentElement.scrollWidth",
                "innerWidth",
                "document.querySelectorAll(\"main > button\").length"
            ]
        );
        let source = check.source(&json!([1200, 1024, 2])).unwrap();
        assert_eq!(source.trim(), "( 1200 - 1024 ) > 1 && 2 === 2");
        assert_eq!(
            check.source(&json!(["not a number", 1024, 2])),
            Err(INVALID)
        );
        assert_eq!(check.source(&json!([1, 2])), Err(INVALID));
        let params = evaluation(3, source);
        assert_eq!(params["throwOnSideEffect"], true);
        assert_eq!(params["includeCommandLineAPI"], false);
        assert_eq!(params["userGesture"], false);
        assert_eq!(params["timeout"], 250);
        assert_eq!(params["contextId"], 3);
        assert!(!params["expression"].as_str().unwrap().contains("document"));
        let response = result(&json!({"result":{"value":true},"additional":"private"})).unwrap();
        assert_eq!(response, json!({"content":[{"type":"text","text":"true"}]}));
        for v in [json!("text"), json!({"value":1}), json!([1]), Value::Null] {
            assert_eq!(result(&json!({"result":{"value":v}})), Err(INVALID));
        }
    }

    #[test]
    fn general_scripts_are_never_numeric_checks() {
        for input in [
            "document.title = 'changed'",
            "document.cookie",
            "window.localStorage.length",
            "document.querySelectorAll('input[value]').length > 0",
            "document.querySelectorAll('input[type=file]').length",
            "location.href",
            "document.querySelector('#secret').value.length > 0",
            "innerWidth.constructor('return 2')()",
            "innerWidth === window.top.innerWidth",
            "window.innerWidth && fetch('https://example.org')",
            "0; innerWidth",
            "innerWidth++",
            "innerWidth/**/+3",
            "innerWidth\n+2",
            "innerWidth || foo()",
            "innerWidth || eval('true')",
            "innerWidth + (2",
            "innerWidth > 100)",
            "(((((((((innerWidth)))))))))",
            "innerWidth +",
            "innerWidth = 1",
            "2 + 2",
            "window.sessionStorage",
            "document.URL",
        ] {
            assert!(Check::parse(input).is_err(), "{input:?}");
        }
        assert!(Check::parse(&format!("innerWidth{}", "+ 1".repeat(100))).is_err());
    }

    #[test]
    fn approval_does_not_follow_a_changed_frame_loader_or_page() {
        let before = json!({"id":"tab","loaderId":"load","url":"http://localhost:5555/"});
        assert_eq!(same_page(&before, &before), Ok(()));
        for (key, replacement) in [
            ("id", "tab2"),
            ("loaderId", "next"),
            ("url", "http://localhost:5555/other"),
            ("url", "https://example.org"),
        ] {
            let mut new_page = before.clone();
            new_page[key] = json!(replacement);
            assert_eq!(same_page(&before, &new_page), Err(CHANGED));
        }
    }

    #[test]
    fn reviewed_text_is_bounded_and_does_not_include_unapproved_metadata() {
        assert!(!visible("   "));
        assert!(!visible("x\u{202e}y"));
        assert!(visible("const s='검사';\ns.length"));
        let text =
            rendered(&json!({"result":{"value":"🎼".repeat(3000)},"other":"ignore"})).unwrap();
        assert_eq!(text.encode_utf16().count(), 3999);
        assert_eq!(
            rendered(&json!({"result":{"type":"undefined"}})).unwrap(),
            "null"
        );
        assert_eq!(
            rendered(&json!({"result":{"value":"secret"},"exceptionDetails":{}})),
            Err(INVALID)
        );
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn script_uses_private_chrome_and_requires_both_reviews() {
        if std::env::var("QUORUM_TEST_PRIVATE_CHROME").as_deref() != Ok("1") {
            return;
        }
        use http_body_util::Full;
        use hyper::{Response, body::Bytes, server::conn::http1, service::service_fn};
        use hyper_util::rt::TokioIo;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        let page = format!("{origin}/");
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = server.accept().await {
                tokio::spawn(async move {
                    // Read the complete HTTP request even when the browser
                    // preconnects or writes its headers in several chunks.
                    let handler = service_fn(|_| async {
                        Response::builder()
                            .header("content-type", "text/html")
                            .body(Full::new(Bytes::from_static(
                                b"<!doctype html><title>before</title>",
                            )))
                    });
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), handler)
                        .await;
                });
            }
        });
        let mut c = Chrome::launch_for(&page).await.unwrap();
        actions::open(&mut c, &json!({"url":page})).await.unwrap();
        let source = "document.title='after'; Promise.resolve({title:document.title})";
        assert_eq!(
            script(&mut c, source, |_, _, _| async { Err(DENIED) }).await,
            Err(DENIED)
        );
        let f = actions::frame(&mut c).await.unwrap();
        assert_eq!(
            actions::read(&mut c, &f, "return document.title;")
                .await
                .unwrap(),
            "before"
        );
        let reviewed = std::cell::RefCell::new(Vec::new());
        let reply = script(&mut c, source, |url, text, output| {
            assert_eq!(url, origin);
            reviewed.borrow_mut().push((output, text));
            async { Ok(()) }
        })
        .await
        .unwrap();
        let shown = "{\n  \"title\": \"after\"\n}";
        assert_eq!(
            reviewed.into_inner(),
            [(false, source.into()), (true, shown.into())]
        );
        assert_eq!(reply["content"][0]["text"], format!("평가 결과\n{shown}"));
        assert_eq!(
            script(
                &mut c,
                "document.title.toUpperCase()",
                |_, _, output| async move { if output { Err(DENIED) } else { Ok(()) } }
            )
            .await,
            Err(DENIED)
        );
        task.abort();
    }

    #[tokio::test]
    async fn automated_tests_cannot_approve_expressions() {
        assert_eq!(
            approve("http://localhost:5555", "innerWidth > 0").await,
            Err(DENIED)
        );
    }
}
