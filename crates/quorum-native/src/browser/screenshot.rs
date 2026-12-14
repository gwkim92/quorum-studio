//! One read-only, headless target per capture. No browser cookies, DOM reads,
//! user profile, ports, or input events are shared with the interactive tab.
use super::{actions, cdp, preview};
use crate::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{io::Write, os::unix::fs::PermissionsExt, time::Duration};
use tokio::{sync::Semaphore, time::sleep};

pub(super) const NAME: &str = "quorum_screenshot";
const LIMIT: u8 = 20;
const INVALID: &str = "BROWSER_INPUT";
const SAVE: &str = "BROWSER_CAPTURE_SAVE";

pub(super) fn tool() -> Value {
    json!({
        "name":NAME,
        "title":"로컬 웹 화면 캡처",
        "description":"독립된 Chrome에서 로컬 페이지를 PNG로 캡처합니다. localhost, 127.0.0.1, [::1] 주소에 1024 이상 포트를 지정하세요. Quorum 서버와 다른 출처의 요청은 차단합니다. 파일은 턴이 끝나면 삭제됩니다.",
        "annotations":{"readOnlyHint":true,"openWorldHint":false},
        "inputSchema":{"type":"object","additionalProperties":false,"required":["url"],
            "properties":{
                "url":{"type":"string","maxLength":2000},
                "width":{"type":"integer","minimum":320,"maximum":2560,"default":1280},
                "height":{"type":"integer","minimum":320,"maximum":2000,"default":800},
                "fullPage":{"type":"boolean","default":false},
                "waitMs":{"type":"integer","minimum":0,"maximum":10000,"default":500}
            }}
    })
}

fn options(args: &Value) -> Result<(&str, u64)> {
    let object = args.as_object().ok_or(INVALID)?;
    if object.keys().any(|k| {
        !matches!(
            k.as_str(),
            "url" | "width" | "height" | "waitMs" | "fullPage"
        )
    }) || object.get("fullPage").is_some_and(|v| !v.is_boolean())
    {
        return Err(INVALID);
    }
    let url = args["url"]
        .as_str()
        .filter(|v| v.encode_utf16().count() <= 2000)
        .ok_or("BROWSER_URL")?
        .trim();
    cdp::origin(url).ok_or("BROWSER_URL")?;
    actions::number(args, "width", 1280, 320, 2560)?;
    actions::number(args, "height", 800, 320, 2000)?;
    Ok((url, actions::number(args, "waitMs", 500, 0, 10000)?))
}

#[derive(Default)]
pub(super) struct Captures {
    used: u8,
    dir: Option<tempfile::TempDir>,
}

impl Captures {
    fn reserve(&mut self) -> Result<u8> {
        if self.used >= LIMIT {
            return Err("BROWSER_CAPTURE_LIMIT");
        }
        self.used += 1;
        Ok(LIMIT - self.used)
    }

    fn save(&mut self, bytes: &[u8]) -> Result<std::path::PathBuf> {
        if self.dir.is_none() {
            self.dir = Some(
                tempfile::Builder::new()
                    .prefix("quorum-captures-")
                    .permissions(std::fs::Permissions::from_mode(0o700))
                    .tempdir_in("/tmp")
                    .map_err(|_| SAVE)?,
            );
        }
        let dir = self.dir.as_ref().ok_or(SAVE)?.path();
        let path = dir.join(format!("capture-{:02}.png", self.used));
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| SAVE)?;
        tmp.write_all(bytes).map_err(|_| SAVE)?;
        tmp.persist_noclobber(&path).map_err(|_| SAVE)?;
        Ok(path)
    }

    pub(super) async fn take(&mut self, room: &str, agent: &str, args: &Value) -> Result<Value> {
        static ACTIVE: Semaphore = Semaphore::const_new(2);
        let (url, wait) = options(args)?;
        let remaining = self.reserve()?;
        let _slot = ACTIVE.acquire().await.map_err(|_| "BROWSER_CLOSED")?;
        preview::publish(room, agent, NAME, url, None);
        let mut chrome = cdp::Chrome::headless(url).await?;
        actions::open(&mut chrome, args).await?;
        if wait > 0 {
            sleep(Duration::from_millis(wait)).await;
        }
        let before = actions::frame(&mut chrome).await?;
        let (image, truncated) = actions::capture(&mut chrome, args["fullPage"] == true).await?;
        let after = actions::frame(&mut chrome).await?;
        if !before["loaderId"].is_string()
            || before["loaderId"] != after["loaderId"]
            || before["url"] != after["url"]
        {
            return Err("BROWSER_BLOCKED");
        }
        let errors = chrome.errors(false);
        drop(chrome);
        let bytes = STANDARD
            .decode(image["data"].as_str().ok_or("BROWSER_CAPTURE_SIZE")?)
            .map_err(|_| "BROWSER_CAPTURE_SIZE")?;
        let (width, height) = preview::png_dimensions(&bytes).ok_or("BROWSER_CAPTURE_SIZE")?;
        let path = self.save(&bytes)?;
        let final_url = after["url"]
            .as_str()
            .ok_or("BROWSER_URL")?
            .split(['?', '#'])
            .next()
            .ok_or("BROWSER_URL")?;
        let blocked = errors
            .iter()
            .filter(|s| s.as_str() == "Blocked cross-origin request")
            .count();
        let mut lines = vec![
            format!("{width}×{height} PNG 화면을 캡처했습니다."),
            format!("턴이 끝날 때까지 {}에 저장합니다.", path.display()),
            format!("주소  {final_url}"),
        ];
        if truncated {
            lines.push("페이지 위쪽 10,000픽셀까지 캡처했습니다.".to_owned());
        }
        if blocked > 0 {
            lines.push(format!("다른 출처로 보낸 요청 {blocked}건을 차단했습니다."));
        }
        lines.push(format!("이 턴에 {remaining}장을 더 캡처할 수 있습니다."));
        let result = json!({"content":[{"type":"text","text":lines.join("\n")},image],"_meta":preview::counts(&errors)});
        preview::publish(room, agent, NAME, final_url, Some(&result));
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_contract_rejects_actions_and_nonlocal_or_self_urls() {
        let schema = tool();
        assert_eq!(schema["name"], NAME);
        assert_eq!(schema["annotations"]["readOnlyHint"], true);
        assert_eq!(
            schema["inputSchema"]["properties"]
                .as_object()
                .unwrap()
                .len(),
            5
        );
        assert_eq!(
            options(&json!({"url":"http://localhost:5123/"})).unwrap().1,
            500
        );
        assert!(options(&json!({"url":"https://[::1]:5001/","width":320,"height":2000,"waitMs":0,"fullPage":true})).is_ok());
        for invalid in [
            json!({"width":319}),
            json!({"height":2001}),
            json!({"waitMs":10001}),
            json!({"fullPage":1}),
            json!({"expression":"document.title"}),
            json!({"click":"#next"}),
            json!({"path":"/tmp/other"}),
        ] {
            let mut obj = invalid;
            obj["url"] = json!("http://localhost:5123/");
            assert_eq!(options(&obj), Err(INVALID));
        }
        for url in [
            "http://127.0.0.1:4387/",
            "https://[::1]:4387",
            "file:///tmp/x",
            "http://localhost:5151@outside.org:5151",
            "http://[::2]:5001",
            "https://example.org:3000",
        ] {
            assert_eq!(options(&json!({"url":url})), Err("BROWSER_URL"));
        }
    }

    #[test]
    fn twenty_captures_max_and_private_turn_scoped_files() {
        let mut session = Captures::default();
        assert_eq!(session.reserve(), Ok(19));
        let path = session.save(b"fixture").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"fixture");
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        assert_eq!(session.save(b"do not overwrite"), Err(SAVE));
        for remaining in (0..19).rev() {
            assert_eq!(session.reserve(), Ok(remaining));
        }
        assert_eq!(session.reserve(), Err("BROWSER_CAPTURE_LIMIT"));
        drop(session);
        assert!(!path.exists());
    }
}
