//! Browser approval on the installed Mac. Only a matching one-use challenge
//! may add the browser-generated verifier to this host's private device file.
//! The browser secret stays in that tab; codes never enter argv or responses.
use crate::{
    installed::{self, Host},
    web::{Reply, reply},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    process::Stdio,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    sync::{Mutex, oneshot},
    time::timeout,
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(300);
const WINDOW: Duration = Duration::from_secs(600);
const REQUESTS: usize = 6;
const ATTEMPTS: u8 = 5;

struct Challenge {
    request: String,
    id: String,
    hash: [u8; 32],
    issued: Instant,
    attempts: u8,
    // Dropping this sender dismisses the old dialog on rotation, successful
    // redemption or exhaustion of attempts. No subprocess is shared by codes.
    dismiss: Option<oneshot::Sender<()>>,
}
#[derive(Default)]
struct Pairing {
    issued: VecDeque<Instant>,
    pending: Option<Challenge>,
}
static PAIRING: Mutex<Pairing> = Mutex::const_new(Pairing {
    issued: VecDeque::new(),
    pending: None,
});

fn new_code() -> String {
    // UUID v4's first 32 bits are random. Reject the incomplete final range
    // before reducing to eight digits, including leading zeroes.
    const RANGE: u32 = 100_000_000;
    loop {
        let value = Uuid::new_v4().as_fields().0;
        if value < u32::MAX - (u32::MAX % RANGE) {
            return format!("{:08}", value % RANGE);
        }
    }
}

fn digest(id: &str, code: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(id)
        .chain_update(code)
        .finalize()
        .into()
}

impl Pairing {
    fn rotate(&mut self, request: &str, now: Instant) -> Option<(String, String)> {
        self.issued
            .retain(|at| now.saturating_duration_since(*at) < WINDOW);
        if self.issued.len() >= REQUESTS {
            return None;
        }
        self.issued.push_back(now);
        let code = new_code();
        let id = Uuid::new_v4().to_string();
        self.pending = Some(Challenge {
            request: request.to_owned(),
            id: id.clone(),
            hash: digest(&id, &code),
            issued: now,
            attempts: 0,
            dismiss: None,
        });
        Some((id, code))
    }

    fn consume(&mut self, request: &str, id: &str, code: &str, now: Instant) -> bool {
        let Some(current) = &mut self.pending else {
            return false;
        };
        if now.saturating_duration_since(current.issued) >= TTL {
            self.pending = None;
            return false;
        }
        if request != current.request || id != current.id {
            return false;
        }
        let valid = code.len() == 8
            && code.bytes().all(|b| b.is_ascii_digit())
            && bool::from(current.hash.ct_eq(&digest(id, code)));
        current.attempts += 1;
        if valid || current.attempts >= ATTEMPTS {
            self.pending = None;
        }
        valid
    }
}

// The script interpolates only server-generated decimal digits. osascript
// reads the program through a private pipe; all diagnostic output is discarded.
async fn present(port: u16, code: &str, id: String) -> Option<oneshot::Sender<()>> {
    let script = format!(
        "display dialog \"Quorum 브라우저 연결 코드\\n\\n{}-{}\\n\\n직접 연 http://127.0.0.1:{port}/ 창에만 입력하세요. 코드는 5분 뒤 만료됩니다.\\n연결하면 이 브라우저에서 모든 등록 프로젝트에 접근할 수 있습니다. 직접 요청하지 않았다면 취소하세요.\" with title \"Quorum Studio\" buttons {{\"취소\", \"닫기\"}} default button 2 cancel button 1 with icon caution giving up after 300\n",
        &code[..4],
        &code[4..]
    );
    let mut child = Command::new("/usr/bin/osascript")
        .arg("-")
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    timeout(Duration::from_secs(1), stdin.write_all(script.as_bytes()))
        .await
        .ok()?
        .ok()?;
    drop(stdin);
    let (tx, rx) = oneshot::channel();
    // A Mac without a UI session can start osascript but exit immediately.
    if let Ok(exit) = timeout(Duration::from_millis(350), child.wait()).await {
        return exit.ok()?.success().then_some(tx);
    }
    tokio::spawn(async move {
        tokio::select! {
            _=rx=>{let _=child.kill().await;return;}
            result=child.wait()=>if result.is_ok_and(|exit|exit.success()){return;},
        }
        let mut pairing = PAIRING.lock().await;
        if pairing.pending.as_ref().is_some_and(|p| p.id == id) {
            pairing.pending = None;
        }
    });
    Some(tx)
}

fn answer(status: u16, value: Value) -> Reply {
    reply(status, "application/json", value.to_string())
}

pub(crate) async fn pair(host: &Host, path: &str, body: &Value) -> Reply {
    let issuing = path == "/api/local-auth/request";
    if !issuing && path != "/api/local-auth/redeem" {
        return answer(404, json!({"error":"요청한 화면을 찾지 못했습니다."}));
    }
    let unavailable = || answer(200, json!({"ok":true,"dialog":false}));
    // In particular, never call a real system dialog in test or ephemeral mode.
    if !cfg!(all(target_os = "macos", not(test))) || host.port == 0 {
        return if issuing {
            unavailable()
        } else {
            answer(403, json!({"error":"터미널에서 브라우저를 연결하세요."}))
        };
    }
    let request = body["request"].as_str().unwrap_or_default();
    let mut pairing = PAIRING.lock().await;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let expected = if issuing { 1 } else { 3 };
    if body
        .as_object()
        .is_none_or(|fields| fields.len() != expected)
        || request.len() > 160
        || installed::browser_request(host.port, request, now).is_err()
    {
        return answer(
            400,
            json!({"error":"등록 요청을 확인할 수 없습니다. 새 코드를 받으세요."}),
        );
    }
    if issuing {
        let Some((id, code)) = pairing.rotate(request, Instant::now()) else {
            return answer(
                429,
                json!({"error":"코드를 여러 번 요청했습니다. 잠시 후 다시 시도하거나 터미널에서 연결하세요."}),
            );
        };
        let Some(dismiss) = present(host.port, &code, id.clone()).await else {
            pairing.pending = None;
            return unavailable();
        };
        if let Some(challenge) = pairing.pending.as_mut() {
            challenge.dismiss = Some(dismiss);
        }
        return answer(200, json!({"ok":true,"dialog":true,"challenge":id}));
    }
    let id = body["challenge"].as_str().unwrap_or_default();
    let code = body["code"].as_str().unwrap_or_default();
    if !pairing.consume(request, id, code, Instant::now()) {
        return answer(
            401,
            json!({"error":"코드가 맞지 않거나 만료됐습니다. 다시 입력하거나 새 코드를 받으세요."}),
        );
    }
    let Some(dir) = host.browsers.parent() else {
        return answer(503, json!({"error":"호스트 설정 폴더를 확인하세요."}));
    };
    match installed::approve(dir, host.port, request, now) {
        Ok(()) => answer(200, json!({"ok":true})),
        Err("BROWSER_CONFLICT") => {
            answer(409, json!({"error":"등록된 브라우저 목록을 확인하세요."}))
        }
        Err(_) => answer(
            503,
            json!({"error":"브라우저를 등록하지 못했습니다. 새 코드를 받아 다시 시도하세요."}),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_is_bound_to_one_browser_request_and_process() {
        let now = Instant::now();
        let mut pairing = Pairing::default();
        let (id, code) = pairing.rotate("first", now).unwrap();
        assert_eq!(code.len(), 8);
        assert!(code.bytes().all(|d| d.is_ascii_digit()));
        assert!(!Pairing::default().consume("first", &id, &code, now));
        assert!(!pairing.consume("other", &id, &code, now));
        assert!(!pairing.consume("first", "unknown", &code, now));
        assert!(pairing.consume("first", &id, &code, now));
        assert!(!pairing.consume("first", &id, &code, now));
    }

    #[test]
    fn rotation_dismisses_old_dialog_and_five_failures_retire_the_current_code() {
        let now = Instant::now();
        let mut pairing = Pairing::default();
        let (old_id, old_code) = pairing.rotate("same", now).unwrap();
        let (tx, mut rx) = oneshot::channel();
        pairing.pending.as_mut().unwrap().dismiss = Some(tx);
        let (id, code) = pairing.rotate("same", now).unwrap();
        assert_eq!(rx.try_recv(), Err(oneshot::error::TryRecvError::Closed));
        assert!(!pairing.consume("same", &old_id, &old_code, now));
        let wrong = if code == "00000000" {
            "00000001"
        } else {
            "00000000"
        };
        for _ in 0..ATTEMPTS {
            assert!(!pairing.consume("same", &id, wrong, now));
        }
        assert!(!pairing.consume("same", &id, &code, now));
    }

    #[test]
    fn expires_at_five_minutes_and_limits_requests_across_browsers() {
        let now = Instant::now();
        let mut pairing = Pairing::default();
        let (id, code) = pairing.rotate("first", now).unwrap();
        assert!(!pairing.consume("first", &id, &code, now + TTL));
        for _ in 1..REQUESTS {
            assert!(pairing.rotate("second", now + TTL).is_some());
        }
        assert!(
            pairing
                .rotate("third", now + WINDOW - Duration::from_secs(1))
                .is_none()
        );
        assert!(pairing.rotate("third", now + WINDOW).is_some());
    }
}
