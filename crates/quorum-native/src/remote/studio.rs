//! The installed host may grant a separate, short-lived, Mac-approved view.
//! Neither a room token nor request parameters alone activate this path.
use super::{
    Access, Device, Endpoint, Incoming, Mutex, Reply, Request, browser_cookies, error, json_reply,
    payload,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    process::Stdio,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, process::Command, sync::Semaphore, time::timeout};

const COOKIE: &str = "__Host-quorum_studio";
static PROMPT: Semaphore = Semaphore::const_new(1);
static LAST: Mutex<Option<Instant>> = Mutex::new(None);

pub(super) fn available() -> bool {
    cfg!(all(target_os = "macos", not(test)))
        && crate::web::studio_available()
        && ["QUORUM_LOCAL_AUTH_DIALOG", "QUORUM_REMOTE_STEP_UP_DIALOG"]
            .iter()
            .all(|key| std::env::var(key).as_deref() != Ok("0"))
}

fn asset(path: &str) -> bool {
    matches!(
        path,
        "/studio"
            | "/studio-app.js"
            | "/styles.css"
            | "/manifest.webmanifest"
            | "/favicon.ico"
            | "/favicon.svg"
            | "/favicon-32x32.png"
            | "/favicon-16x16.png"
            | "/og-image.png"
    ) || path.starts_with("/classic/")
        || path.starts_with("/icons/")
}

fn inline(path: &str, query: &str) -> bool {
    path.starts_with("/api/rooms/") && crate::studio::classic::downloadable(path, query)
}

fn tickets<B>(req: &Request<B>) -> impl Iterator<Item = &str> {
    req.uri()
        .query()
        .unwrap_or("")
        .split('&')
        .filter_map(|p| p.strip_prefix("qa="))
}

pub(super) fn routed<B>(req: &Request<B>) -> bool {
    let path = req.uri().path();
    asset(path)
        || (path.starts_with("/api/")
            && (req
                .headers()
                .get_all("x-quorum-auth")
                .iter()
                .any(|h| h.as_bytes().starts_with(b"studio."))
                || tickets(req).any(|v| v.starts_with("studio."))))
}

fn same_origin<B>(req: &Request<B>, host: &str) -> bool {
    req.headers().get_all("origin").iter().count() == 1
        && req
            .headers()
            .get("origin")
            .is_some_and(|h| h == format!("https://{host}").as_str())
        && req
            .headers()
            .get("sec-fetch-site")
            .is_none_or(|h| h == "same-origin")
}

fn marker<B>(req: &Request<B>, id: &str) -> bool {
    let mut headers = req.headers().get_all("x-quorum-auth").iter();
    let header = headers.next();
    let mut params = tickets(req);
    let ticket = params.next();
    if headers.next().is_some() || params.next().is_some() {
        return false;
    }
    let path = req.uri().path();
    let expected = format!("studio.{id}");
    match (header, ticket) {
        (None, None) => req.method() == "GET" && asset(path),
        (Some(value), None) => path.starts_with("/api/") && value == expected.as_str(),
        (None, Some(value)) => {
            req.method() == "GET"
                && inline(path, req.uri().query().unwrap_or(""))
                && value == expected
        }
        _ => false,
    }
}

fn credential<B>(req: &Request<B>) -> Option<(&str, [u8; 32])> {
    let mut values = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter_map(|(key, value)| (key == COOKIE).then_some(value));
    let (id, secret) = values.next()?.split_once('.')?;
    if values.next().is_some()
        || id.len() != 32
        || secret.len() != 64
        || !id
            .bytes()
            .chain(secret.bytes())
            .all(|b| b.is_ascii_hexdigit())
        || !marker(req, id)
    {
        return None;
    }
    Some((id, Sha256::digest(secret.as_bytes()).into()))
}

fn authenticate<B>(access: &mut Access, req: &Request<B>) -> Option<(Device, [u8; 32])> {
    let (id, proof) = credential(req)?;
    if !access.studio_active(id, &proof) {
        return None;
    }
    let device = access
        .sessions(&browser_cookies(req)?)
        .into_iter()
        .find(|d| d.id == id)?;
    Some((device, proof))
}

pub(super) async fn serve(ep: &Arc<Endpoint>, req: Request<Incoming>) -> Reply {
    if !available()
        || ep.closed.load(Ordering::Acquire)
        || !(req.method() == "GET" || req.method() == "POST" && same_origin(&req, &ep.host))
    {
        return error(403, "AUTH");
    }
    let auth = ep
        .grants
        .lock()
        .ok()
        .and_then(|mut g| authenticate(&mut g, &req));
    let Some((device, proof)) = auth else {
        return error(401, "AUTH");
    };
    if req.uri().path() == "/api/studio/close" {
        if req.method() != "POST"
            || !ep
                .grants
                .lock()
                .is_ok_and(|mut g| g.close_studio(&device.id, &proof))
        {
            return error(403, "AUTH");
        }
        let mut out = json_reply(200, json!({"ok":true}));
        out.headers_mut().insert(
            "set-cookie",
            hyper::header::HeaderValue::from_static(
                "__Host-quorum_studio=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0",
            ),
        );
        return out;
    }
    let endpoint = Arc::downgrade(ep);
    let id = device.id.clone();
    let active: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
        endpoint.upgrade().is_some_and(|e| {
            !e.closed.load(Ordering::Acquire)
                && e.grants
                    .lock()
                    .is_ok_and(|mut g| g.studio_active(&id, &proof))
        })
    });
    if !active() {
        return error(401, "AUTH");
    }
    let response = crate::web::remote_studio(req, device.id, device.name, active.clone()).await;
    if !active() {
        return error(401, "AUTH");
    }
    response
}

// Keep untrusted text out of the AppleScript grammar and the process arguments.
fn label(s: &str) -> String {
    s.chars()
        .map(|ch| {
            if ch.is_alphanumeric() || " ._:-()[]@".contains(ch) {
                ch
            } else {
                '·'
            }
        })
        .collect()
}

async fn confirm(device: &Device, host: &str) -> Option<bool> {
    if !available() {
        return None;
    }
    let script = format!(
        r#"set decision to display dialog "Quorum 전체 앱 열람 요청\n\n기기 이름(기기에서 입력)  {}\n접속 주소  https://{}\n\n허용하면 이 기기가 30분 동안 현재 등록된 모든 프로젝트와 새로 추가하는 프로젝트의 대화, 첨부 파일, 프로젝트 파일 목록과 작업 내역을 열람할 수 있습니다. 민감한 정보도 포함될 수 있습니다. 프로젝트 파일 내용 열람과 메시지 전송 등은 Mac에서 건별로 확인합니다.\n\n이 기기에서 직접 요청한 경우에만 허용하세요." with title "Quorum Studio" buttons {{"거절", "30분 허용"}} default button 1 cancel button 1 with icon caution giving up after 40
if (gave up of decision) is false and (button returned of decision) is "30분 허용" then return "allow"
"#,
        label(&device.name),
        label(host)
    );
    let mut child = Command::new("/usr/bin/osascript")
        .arg("-")
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    input.write_all(script.as_bytes()).await.ok()?;
    drop(input);
    let output = child.wait_with_output().await.ok()?;
    Some(output.status.success() && output.stdout == b"allow\n")
}

fn rate_allowed() -> bool {
    let Ok(mut last) = LAST.lock() else {
        return false;
    };
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
        return false;
    }
    *last = Some(Instant::now());
    true
}

pub(super) async fn request(
    ep: &Arc<Endpoint>,
    req: Request<Incoming>,
    device: &Device,
    registration: &str,
) -> Reply {
    if !available()
        || !same_origin(&req, &ep.host)
        || req.uri().query().is_some()
        || payload(req).await != Some(json!({"confirmed":true}))
        || ep.device(registration).is_none()
        || ep.snapshot(device).is_none()
    {
        return error(403, "AUTH");
    }
    let Ok(_guard) = PROMPT.try_acquire() else {
        return error(429, "STUDIO_WAIT");
    };
    if !rate_allowed() {
        return error(429, "STUDIO_WAIT");
    }
    if !matches!(
        timeout(Duration::from_secs(44), confirm(device, &ep.host)).await,
        Ok(Some(true))
    ) {
        return error(403, "STUDIO_DENIED");
    }
    if ep.closed.load(Ordering::Acquire) || !available() || ep.snapshot(device).is_none() {
        return error(403, "AUTH");
    }
    let secret = ep
        .grants
        .lock()
        .ok()
        .and_then(|mut g| g.open_studio(&device.id, registration));
    let Some(secret) = secret else {
        return error(403, "AUTH");
    };
    let mut out = json_reply(200, json!({"ok":true}));
    let value = format!(
        "{COOKIE}={}.{secret}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=1800",
        device.id
    );
    let Ok(cookie) = value.parse() else {
        return error(503, "STATE");
    };
    out.headers_mut().insert("set-cookie", cookie);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_marker_and_grant_must_all_match_one_device() {
        assert!(!available());
        let mut grants = Access::default();
        let code = grants.issue("room", false).unwrap();
        let item = grants.redeem(&json!({"name":"Phone","code":code})).unwrap();
        let id = item["id"].as_str().unwrap();
        let token = item["token"].as_str().unwrap();
        let auth = format!("studio.{id}");
        let registration = format!("{}.{id}={token}", super::super::COOKIE);
        let make = |path: &str, cookie: &str, marker: Option<&str>| {
            let mut request = Request::builder().uri(path).header("cookie", cookie);
            if let Some(m) = marker {
                request = request.header("x-quorum-auth", m);
            }
            request.body(()).unwrap()
        };
        assert!(authenticate(&mut grants, &make("/studio", &registration, None)).is_none());
        assert!(grants.open_studio(id, "mismatch").is_none());
        let key = grants.open_studio(id, token).unwrap();
        let session = format!("{COOKIE}={id}.{key}");
        let both = format!("{registration}; {session}");
        let (_, proof) =
            authenticate(&mut grants, &make("/studio?room=active", &both, None)).unwrap();
        assert!(grants.studio_active(id, &proof));
        assert!(authenticate(&mut grants, &make("/studio", &session, None)).is_none());
        assert!(
            authenticate(
                &mut grants,
                &make("/studio", &format!("{both}; {session}"), None)
            )
            .is_none()
        );
        assert!(authenticate(&mut grants, &make("/api/rooms", &both, None)).is_none());
        assert!(authenticate(&mut grants, &make("/api/rooms", &both, Some(&auth))).is_some());
        assert!(
            authenticate(
                &mut grants,
                &make("/api/rooms", &both, Some("studio.other"))
            )
            .is_none()
        );
        for path in [
            "/api/rooms/r/events?",
            "/api/rooms/r/mail/doc?",
            "/api/rooms/r/mail?preview=yes&",
            "/api/rooms/r/attachments/image?",
        ] {
            let url = format!("{path}qa={auth}");
            assert!(authenticate(&mut grants, &make(&url, &both, None)).is_some());
            assert!(authenticate(&mut grants, &make(&url, &both, Some(&auth))).is_none());
        }
        for path in [
            "/api/storage/export",
            "/api/rooms/r/terminal",
            "/api/rooms/r/mail",
            "/api/rooms",
        ] {
            let url = format!("{path}?qa={auth}");
            assert!(authenticate(&mut grants, &make(&url, &both, None)).is_none());
        }
        assert!(grants.close_studio(id, &proof));
        assert!(!grants.studio_active(id, &proof));
        assert!(grants.authorize(token).is_some());
        let new_key = grants.open_studio(id, token).unwrap();
        let new_proof = Sha256::digest(new_key.as_bytes()).into();
        assert!(!grants.close_studio(id, &proof));
        assert!(grants.studio_active(id, &new_proof));
        grants.revoke(id).unwrap();
        assert!(!grants.studio_active(id, &new_proof));
    }

    #[test]
    fn no_script_syntax_or_direction_overrides_in_approval_label() {
        assert_eq!(label("폰 1"), "폰 1");
        assert_eq!(label("host.example:8444"), "host.example:8444");
        assert_eq!(label("\"\\\n\u{202e}"), "····");
    }
}
