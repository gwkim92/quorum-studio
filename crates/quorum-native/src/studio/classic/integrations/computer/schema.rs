// The advertised argument constraints and server-side validation share a
// single definition. Never forward free-form provider objects to the helper.
use super::*;
const INVALID: &str = "INVALID_INPUT";

pub(crate) fn tools() -> Vec<Value> {
    let edit_keys = "abcdefghijklmnopqrstuvwxyz0123456789"
        .chars()
        .map(|c| c.to_string())
        .chain(
            [
                "return",
                "enter",
                "tab",
                "space",
                "delete",
                "backspace",
                "escape",
                "esc",
                "home",
                "pageup",
                "forwarddelete",
                "end",
                "pagedown",
                "left",
                "right",
                "down",
                "up",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .collect::<Vec<_>>();
    let xy = json!({"type":"number","minimum":0,"maximum":20000});
    let capture = json!({"type":"boolean","default":true,"description":"동작 후 별도 확인을 받고 창을 캡처합니다."});
    let mods = json!({"type":"array","items":{"type":"string","enum":["command","cmd","meta","super","shift","option","alt","control","ctrl"]},"maxItems":4,"default":[]});
    let tool = |name: &str,
                title: &str,
                description: &str,
                required: Vec<&str>,
                properties: Value| {
        json!({
            "name":format!("quorum_computer_{name}"),"title":title,"description":description,
            "inputSchema":{"type":"object","additionalProperties":false,"required":required,"properties":properties},
            "annotations":{"readOnlyHint":name=="screen" || name=="wait","openWorldHint":true}
        })
    };
    vec![
        tool(
            "screen",
            "Mac 화면 캡처",
            "사용자가 활성 창이나 주 화면 전체를 선택하고 미리보기에서 전송을 승인하면 PNG 한 장을 반환합니다. 창 이미지의 좌표만 조작에 사용할 수 있습니다.",
            vec![],
            json!({}),
        ),
        tool(
            "click",
            "마우스 클릭·이동",
            "승인한 창 안에서 클릭하거나 포인터를 옮깁니다.",
            vec!["x", "y"],
            json!({
                "x":xy,"y":xy,"button":{"type":"string","enum":["left","right","middle"],"default":"left"},
                "clicks":{"type":"integer","minimum":1,"maximum":3,"default":1},
                "moveOnly":{"type":"boolean","default":false},"modifiers":mods,"capture":capture
            }),
        ),
        tool(
            "drag",
            "마우스 드래그",
            "승인한 창 안에서 시작 좌표부터 끝 좌표까지 끕니다.",
            vec!["fromX", "fromY", "toX", "toY"],
            json!({
                "fromX":xy,"fromY":xy,"toX":xy,"toY":xy,
                "steps":{"type":"integer","minimum":4,"maximum":40,"default":12},
                "durationMs":{"type":"integer","minimum":60,"maximum":3000,"default":240},"capture":capture
            }),
        ),
        tool(
            "type",
            "텍스트 입력",
            "일반 편집 영역에 텍스트를 입력합니다. 비밀번호와 인증 정보는 입력할 수 없습니다.",
            vec!["text"],
            json!({
                "text":{"type":"string","minLength":1,"maxLength":4000},"submit":{"type":"boolean","default":false},"capture":capture
            }),
        ),
        tool(
            "key",
            "단축키·특수 키",
            "승인한 창에서 방향키, Return, 문서 편집 단축키를 누릅니다.",
            vec!["key"],
            json!({
                "key":{"type":"string","enum":edit_keys},"modifiers":mods,"capture":capture
            }),
        ),
        tool(
            "scroll",
            "창 스크롤",
            "승인한 창의 지정 좌표에서 스크롤합니다. deltaY가 음수면 아래로 이동합니다.",
            vec!["x", "y"],
            json!({
                "x":xy,"y":xy,"deltaX":{"type":"number","minimum":-4000,"maximum":4000,"default":0},
                "deltaY":{"type":"number","minimum":-4000,"maximum":4000,"default":-300},"capture":capture
            }),
        ),
        tool(
            "app",
            "앱 목록·전환·주소 열기",
            "지원하는 실행 앱을 확인하거나 해당 앱으로 전환합니다. 공개 웹 주소는 실행 중인 브라우저에서 엽니다.",
            vec!["action"],
            json!({
                "action":{"type":"string","enum":["list","focus","open"]},"app":{"type":"string","minLength":1,"maxLength":120},
                "url":{"type":"string","minLength":1,"maxLength":2000},"capture":capture
            }),
        ),
        tool(
            "wait",
            "잠시 기다리기",
            "최대 10초 기다린 뒤 요청한 경우 창을 다시 확인합니다.",
            vec![],
            json!({
                "waitMs":{"type":"integer","minimum":0,"maximum":10000,"default":1000},"capture":capture
            }),
        ),
    ]
}

fn valid(spec: &Value, v: &Value) -> bool {
    if let Some(values) = spec["enum"].as_array() {
        return values.contains(v);
    }
    match spec["type"].as_str() {
        Some("string") => v.as_str().is_some_and(|s| {
            let n = s.encode_utf16().count() as u64;
            n >= spec["minLength"].as_u64().unwrap_or(0)
                && n <= spec["maxLength"].as_u64().unwrap_or(0)
                && !s.chars().any(|c| {
                    c.is_control() && c != '\n'
                        || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        }),
        Some("boolean") => v.is_boolean(),
        Some("integer" | "number") => v.as_f64().is_some_and(|n| {
            (spec["type"] != "integer" || v.is_u64())
                && n >= spec["minimum"].as_f64().unwrap_or_default()
                && n <= spec["maximum"].as_f64().unwrap_or_default()
        }),
        Some("array") => v
            .as_array()
            .is_some_and(|a| a.len() <= 4 && a.iter().all(|i| valid(&spec["items"], i))),
        _ => false,
    }
}

fn public_url(value: &Value) -> bool {
    let Some(raw) = value.as_str() else {
        return false;
    };
    let Ok(uri) = raw.parse::<hyper::Uri>() else {
        return false;
    };
    let host = uri.host().unwrap_or_default().to_ascii_lowercase();
    matches!(uri.scheme_str(), Some("http" | "https"))
        && !raw.contains(['@', '\\'])
        && uri.port().is_none()
        && host.split('.').count() >= 2
        && host
            .split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        && host.rsplit('.').next().is_some_and(|s| {
            s.len() > 1
                && s.bytes().all(|b| b.is_ascii_alphabetic())
                && !matches!(s, "localhost" | "local" | "internal" | "lan" | "home")
        })
}

pub(super) fn request(name: &str, args: &Value) -> Result<Value> {
    let tool = tools()
        .into_iter()
        .find(|t| t["name"] == name)
        .ok_or(INVALID)?;
    let schema = &tool["inputSchema"];
    let props = &schema["properties"];
    let mut values = args.as_object().ok_or(INVALID)?.clone();
    if values.iter().any(|(key, v)| !valid(&props[key], v))
        || schema["required"]
            .as_array()
            .ok_or(INVALID)?
            .iter()
            .any(|k| !values.contains_key(k.as_str().unwrap_or_default()))
    {
        return Err(INVALID);
    }
    for (key, spec) in props.as_object().ok_or(INVALID)? {
        if let Some(default) = spec.get("default") {
            values.entry(key.clone()).or_insert_with(|| default.clone());
        }
    }
    let action = name.strip_prefix("quorum_computer_").ok_or(INVALID)?;
    let mut normalized = Value::Object(values);
    if action == "key" {
        let modifiers = normalized["modifiers"].as_array().ok_or(INVALID)?;
        let has = |names: &[&str]| {
            modifiers
                .iter()
                .any(|v| names.contains(&v.as_str().unwrap_or_default()))
        };
        if has(&["control", "ctrl"])
            || has(&["cmd", "command", "meta", "super"])
                && (has(&["option", "alt"])
                    || !matches!(
                        normalized["key"].as_str(),
                        Some("a" | "z" | "b" | "i" | "u" | "left" | "right" | "up" | "down")
                    ))
        {
            return Err("COMPUTER_DENIED");
        }
    }
    if action == "app" {
        if let Some(app) = normalized["app"].as_str() {
            if app.trim() != app
                || app.contains(['/', '\n'])
                || matches!(
                    app.to_lowercase().as_str(),
                    "keychain access"
                        | "키체인 접근"
                        | "passwords"
                        | "암호"
                        | "system settings"
                        | "시스템 설정"
                        | "com.apple.systempreferences"
                        | "com.apple.passwords"
                        | "com.apple.keychainaccess"
                )
            {
                return Err("COMPUTER_DENIED");
            }
        }
        match normalized["action"].as_str() {
            Some("list") if normalized["app"].is_null() && normalized["url"].is_null() => {
                normalized["capture"] = json!(false)
            }
            Some("focus") if normalized["app"].is_string() && normalized["url"].is_null() => (),
            Some("open") if public_url(&normalized["url"]) => (),
            _ => return Err(INVALID),
        }
    }
    Ok(json!({"action":action,"args":normalized}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tools_and_untrusted_arguments() {
        assert_eq!(tools().len(), 8);
        let req = |tool: &str, args: Value| request(&format!("quorum_computer_{tool}"), &args);
        assert_eq!(
            req("click", json!({"x":25.2,"y":8})).unwrap()["args"]["clicks"],
            1
        );
        for input in [
            json!({"x":1}),
            json!({"x":-1,"y":2}),
            json!({"x":0,"y":1,"clicks":4}),
            json!({"x":2,"y":2,"modifiers":["bad"]}),
        ] {
            assert!(req("click", input).is_err());
        }
        assert!(req("screen", json!({"confirmed":true})).is_err());
        assert!(req("key", json!({"key":"power"})).is_err());
        assert!(req("key", json!({"key":"v","modifiers":["command"]})).is_err());
        assert!(req("key", json!({"key":"left","modifiers":["shift"]})).is_ok());
        assert!(
            req(
                "drag",
                json!({"fromX":1,"fromY":1,"toX":20,"toY":20,"durationMs":30})
            )
            .is_err()
        );
        assert!(req("type", json!({"text":"x".repeat(4001)})).is_err());
        assert!(req("wait", json!({"waitMs":10001})).is_err());
        assert!(req("scroll", json!({"x":1,"y":2,"deltaX":4001})).is_err());
        assert!(req("app", json!({"action":"focus","app":"Passwords"})).is_err());
        for url in [
            "file:///tmp/a",
            "javascript:alert(1)",
            "http://127.0.0.1:4387",
            "https://a@host.com",
            "http://localhost",
            "http://[::1]",
            "http://0x7f.0.0.1",
        ] {
            assert!(req("app", json!({"action":"open","url":url})).is_err());
        }
        assert!(req("app", json!({"action":"open","url":"https://example.org"})).is_ok());
    }
}
