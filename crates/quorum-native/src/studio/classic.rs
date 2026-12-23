//! Original Studio HTTP contracts over native, project-scoped stores. Only
//! installed, locally authenticated clients can reach this module.
pub(crate) mod accounts;
pub(crate) mod devtools;
pub(crate) mod events;
pub(crate) mod integrations;
pub(crate) mod media;
pub(crate) mod preflight;
pub(crate) mod projects;
pub(crate) mod recovery;
pub(crate) mod rooms;
mod storage;
pub(crate) mod workflow;

use crate::{
    Result,
    accounts::Accounts,
    projects::{Project, Projects},
    web::{Reply, reply},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) struct Call<'a> {
    pub owner: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub room: &'a str,
    pub action: &'a str,
    pub range: &'a str,
    pub body: &'a Value,
    pub projects: &'a Projects,
    pub entry: &'a Project,
    pub accounts: &'a Accounts,
    pub root: &'a Path,
}

// A protected folder may wait indefinitely for a macOS access dialog.
// Keep optional filesystem reads off the HTTP runtime. No
// project mutex, write or external process may be captured by these jobs.
// Detached bounded readers also cannot block runtime shutdown on that dialog.
pub(crate) async fn project_read<T: Send + 'static>(
    read: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    static PERMITS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    read_with_capacity(&PERMITS, read).await
}

async fn read_with_capacity<T: Send + 'static>(
    permits: &'static tokio::sync::Semaphore,
    read: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    // A burst of verification stamps can fill every reader slot. Queue
    // within the same deadline, without starting extra threads or extending
    // the timeout for an inaccessible project.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    let permit = tokio::time::timeout_at(deadline, permits.acquire())
        .await
        .map_err(|_| "PROJECT_ACCESS")?
        .map_err(|_| "STATE")?;
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("quorum-project-read".into())
        .spawn(move || {
            let _permit = permit;
            let _ = send.send(read());
        })
        .map_err(|_| "PROJECT_ACCESS")?;
    tokio::time::timeout_at(deadline, receive)
        .await
        .map_err(|_| "PROJECT_ACCESS")?
        .map_err(|_| "STATE")?
}

fn decode(text: &str) -> String {
    super::decode_id(&text.replace('+', " ")).unwrap_or_default()
}
pub(crate) fn param(query: &str, key: &str) -> String {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find_map(|(k, v)| (decode(k) == key).then(|| decode(v)))
        .unwrap_or_default()
}
impl Call<'_> {
    fn param(&self, name: &str) -> String {
        param(self.query, name)
    }
}
pub(crate) fn downloadable(path: &str, query: &str) -> bool {
    if path.starts_with("/api/captures/") {
        return true;
    }
    if path == "/api/storage/export" || path.starts_with("/api/storage/backups/") {
        return true;
    }
    path.strip_prefix("/api/rooms/")
        .and_then(|s| s.split_once('/'))
        .is_some_and(|(_, action)| {
            (action == "mail" && query.split('&').any(|v| v.starts_with("preview=")))
                || action == "events"
                || ["attachments/", "mail/", "captures/", "images/", "videos/"]
                    .iter()
                    .any(|p| action.starts_with(p))
        })
}

fn fail(code: &str) -> Reply {
    let (status, msg) = match code {
        "ROOM_NOT_FOUND" => (404, "이 세션을 찾지 못했습니다. 목록을 새로고침하세요."),
        "UNKNOWN_ROUTE" => (404, "이 기능은 현재 호스트에서 지원하지 않습니다."),
        "PROJECT_ACCESS" => (
            503,
            "프로젝트 폴더를 열지 못했습니다. 이 Mac에서 폴더 접근을 허용한 뒤 다시 시도하세요.",
        ),
        "PROJECT_MISSING" => (409, "이 호스트에 등록된 프로젝트를 선택하세요."),
        "EDIT_DISABLED" => (
            403,
            "이 프로젝트에는 편집 권한이 없습니다. 편집을 허용한 프로젝트에서 실행하세요.",
        ),
        "PREREQUISITES_BLOCKED" => (
            409,
            "선행 작업이 완료되지 않았습니다. 프로젝트 현황에서 확인하세요.",
        ),
        "OUTPUT_CHANGED" => (
            409,
            "결과 파일이 달라졌습니다. 변경 내용을 다시 확인하세요.",
        ),
        "WRONG_PROJECT" => (409, "현재 세션과 일치하는 프로젝트 폴더를 선택하세요."),
        "CUSTOM_CHANGED" => (
            409,
            "MCP 설정이 달라졌습니다. 설정을 확인한 뒤 다시 연결하세요.",
        ),
        "CUSTOM_CONFIRM" => (403, "MCP 연결 대상을 확인하고 다시 시도하세요."),
        "PROFILE_DIR" => (
            400,
            "홈 폴더 안에 본인만 접근할 수 있는 전용 설정 폴더를 지정하세요.",
        ),
        "PROFILE_ACTIVE" => (409, "사용 중인 계정입니다. 다른 계정으로 전환하세요."),
        "APPROVAL_EXPIRED" => (409, "이미 처리했거나 만료된 승인 요청입니다."),
        "REMOTE_LIMIT" => (
            409,
            "원격 기기는 최대 50대까지 등록할 수 있습니다. 사용하지 않는 기기를 해제하세요.",
        ),
        "REMOTE_URL" => (400, "원격 접속에 사용할 HTTPS 주소를 확인하세요."),
        "REMOTE_TOKEN" => (400, "고정 터널 주소와 토큰을 확인하세요."),
        "REMOTE_SERVE" => (409, "원격 접속용 포트 4388과 터널 연결을 확인하세요."),
        "REMOTE_CONFIG" => (409, "저장한 원격 연결 설정을 확인하세요."),
        "REMOTE_RATE_LIMIT" => (
            429,
            "Cloudflare가 임시 주소 발급을 제한했습니다. 잠시 후 다시 시도하거나 고정 터널 또는 Tailscale을 사용하세요.",
        ),
        "REMOTE_INSTALL" => (
            400,
            "cloudflared를 설치하지 못했습니다. Homebrew 상태를 확인하거나 직접 설치한 뒤 다시 시도하세요.",
        ),
        "BILLING_DATE" => (400, "결제일을 확인하세요."),
        "LOGIN_EXPIRED" => (409, "로그인 요청이 만료됐습니다. 다시 연결하세요."),
        "AUTOMATION_APPROVAL_REQUIRED" => {
            (409, "이전 예약의 시간과 내용을 확인한 뒤 새로 등록하세요.")
        }
        "AUTOMATION_NOT_FOUND" => (404, "예약을 찾지 못했습니다."),
        "AUTOMATIONS_DISABLED" => (409, "예약 실행이 꺼져 있습니다."),
        "AUTOMATION_READ_ONLY" => (
            403,
            "작업·팀 예약은 편집 가능한 프로젝트에서 파일 수정에 동의한 뒤 등록하세요.",
        ),
        "LOGIN_BUSY" => (
            409,
            "계정 연결이 진행 중입니다. 연결이 끝나면 다시 시도하세요.",
        ),
        "LOGIN_CODE" => (400, "인증 코드를 다시 확인하세요."),
        "PROFILE_MISSING" => (404, "등록된 계정을 선택하세요."),
        "PROFILE_DUPLICATE" => (409, "이미 등록된 계정입니다."),
        "PROFILE_NAME" => (400, "계정 이름을 확인하세요."),
        "PROFILE_LIMIT" => (409, "등록 가능한 계정 수를 초과했습니다."),
        "TASK_NOT_FOUND" => (404, "작업을 찾지 못했습니다. 세션을 새로고침하세요."),
        "INVALID_PLAN" => (400, "실행 계획을 확인하세요."),
        "PREVIEW_UNAVAILABLE" => (404, "미리 볼 파일이나 Blender 앱을 찾지 못했습니다."),
        "UNSUPPORTED_PERMISSION" => (403, "이 호스트에서는 해당 권한을 지원하지 않습니다."),
        "SOURCE_UNAVAILABLE" => (403, "프로젝트에서 이 파일을 열 수 없습니다."),
        "CONFIRM_REQUIRED" => (409, "실행할 작업을 확인한 후 다시 시도하세요."),
        "DIAGNOSTICS_UNAVAILABLE" => (409, "이 파일을 검사할 도구가 없습니다."),
        "NO_CHANGES" => (409, "저장할 변경 사항이 없습니다."),
        "GIT_IDENTITY" => (409, "Git 사용자 이름과 이메일을 설정하세요."),
        "GIT_COMMIT" => (409, "커밋에 실패했습니다. 저장소 상태를 확인하세요."),
        "GH_BRANCH" | "GH_REMOTE" => (409, "현재 브랜치와 원격 저장소를 확인하세요."),
        "GH_PUSH" => (409, "원격 저장소에 변경 사항을 올리지 못했습니다."),
        "GH_CREATE" | "GH_CREATE_AFTER_PUSH" | "GH_URL" => (
            409,
            "PR을 확인하지 못했습니다. 다시 시도하기 전에 GitHub에서 생성 여부를 확인하세요.",
        ),
        "WORKTREE_GRANT" => (
            409,
            "원래 요청과 같은 Git 작업 사본 설정에서 이어서 실행하세요.",
        ),
        "WORKTREE_UNMERGED" => (
            409,
            "병합되지 않은 작업 사본이 남아 있어 정리할 수 없습니다. 변경 사항을 병합하거나 따로 보관한 뒤 삭제하세요.",
        ),
        "WORKTREE_PENDING" => (
            409,
            "완료되지 않은 작업 사본(worktree)이 남아 있습니다. 진행 중인 작업을 이어서 완료하거나 사본을 따로 보관한 뒤 새 요청을 보내세요.",
        ),
        "REVIEW_BLOCKED" => (409, "리뷰 결과를 확인하고 문제를 해결하세요."),
        "UNDO_GIT_CHANGED" => (
            409,
            "Git 커밋이나 스테이징 상태가 달라졌습니다. 마지막 커밋과 작업 폴더를 확인하세요.",
        ),
        "UNDO_CONFLICT" | "UNDO_PARTIAL" => (
            409,
            "일부 변경을 되돌릴 수 없습니다. 현재 파일 내용을 확인하세요.",
        ),
        "PROJECT_OVERLAP" => (
            409,
            "기존 프로젝트 또는 데이터 폴더와 겹치지 않는 폴더를 선택하세요.",
        ),
        "BUSY" | "STALE_RUN" | "STALE_PLAN" | "NOT_RUNNING" | "PENDING_DEPENDENCIES" => (
            409,
            "다른 작업이 진행 중이거나 실행 상태가 바뀌었습니다. 작업 상태를 확인하세요.",
        ),
        "WORKTREE_REVIEW_CHANGED" => (
            409,
            "결과가 나온 뒤에 파일이 바뀌었을 수 있어 완료하지 않았습니다. 지금 내용을 확인한 뒤 다시 선택하세요.",
        ),
        "FILES_UNKNOWN" => (
            409,
            "파일이 그대로인지 확인하지 못해 완료하지 않았습니다. 프로젝트 폴더를 확인한 뒤 다시 시도하거나 다시 검토하세요.",
        ),
        "STEER_LIMIT" => (
            409,
            "이 작업에는 지시를 더 보낼 수 없습니다. 작업이 끝난 뒤 새 요청으로 보내 주세요.",
        ),
        "STALE_MESSAGE" => (
            409,
            "지금은 이 메시지에 답하거나 다시 보낼 수 없습니다. 최근 대화를 확인해 주세요.",
        ),
        "BACKUP_BUDGET" => (503, "복구 기록의 저장 한도에 도달했습니다."),
        "SAVE_FAILED" | "ENOSPC" => (
            503,
            "저장하지 못했습니다. 저장 공간과 폴더 권한을 확인하세요.",
        ),
        "AUTH" => (401, "이 브라우저를 다시 연결하세요."),
        "LOGIN_REQUIRED" => (
            409,
            "연결된 에이전트가 없습니다. 계정을 연결한 뒤 다시 시도하세요.",
        ),
        "METHOD" => (405, "지원하지 않는 요청 방식입니다."),
        "DOCUMENT_LOCKED" => (400, "암호를 해제한 문서를 첨부하세요."),
        "DOCUMENT_LIMIT" => (
            400,
            "문서 처리 한도를 넘었습니다. 필요한 부분만 나눠 첨부하세요.",
        ),
        "MEDIA_FORMAT" => (
            400,
            "파일 형식이나 내용을 확인하세요. 텍스트 파일은 UTF-8로 저장해 주세요.",
        ),
        "MEDIA_SIZE" => (
            400,
            "파일이 비어 있거나 크기 제한을 넘었습니다. 더 작은 파일로 나눠 첨부하세요.",
        ),
        "MEDIA_COUNT" => (400, "파일은 한 번에 4개까지 첨부할 수 있습니다."),
        "INVALID_INPUT" => (400, "입력 내용을 확인하세요."),
        "TERMINAL_BLOCKED" | "FORBIDDEN" | "PERMISSION_REQUIRED" => {
            (403, "실행 권한을 확인하세요.")
        }
        _ => (400, code),
    };
    reply(
        status,
        "application/json",
        json!({"error":msg,"code":code}).to_string(),
    )
}

async fn dispatch(c: &Call<'_>) -> Result<Value> {
    if !c.room.is_empty() && c.action == "preflight" {
        return preflight::route(c).await;
    }
    if let Some(response) = accounts::route(c).await {
        return response;
    }
    if let Some(response) = projects::route(c).await {
        return response;
    }
    if let Some(response) = integrations::route(c).await {
        return response;
    }
    if let Some(response) = devtools::route(c).await {
        return response;
    }
    if let Some(response) = media::route(c).await {
        return response;
    }
    if let Some(response) = workflow::route(c).await {
        return response;
    }
    if let Some(response) = rooms::route(c).await {
        return response;
    }
    if let Some(response) = storage::route(c).await {
        return response;
    }
    Err("UNKNOWN_ROUTE")
}

pub(crate) struct Request<'a> {
    pub last_event_id: Option<u64>,
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub range: &'a str,
    pub body: &'a Value,
    pub projects: &'a Arc<Projects>,
    pub accounts: &'a Accounts,
    pub host: &'a crate::installed::Host,
    pub pass: &'a str,
    pub active_device: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub key: &'a str,
    pub version: &'a str,
}
fn room_response(c: &Call<'_>) -> Reply {
    // Serialize immutable messages outside the studio lock.
    let frame = c
        .entry
        .app
        .lock()
        .map_err(|_| "STATE")
        .and_then(|mut s| rooms::Frame::read(&mut s, c.room));
    match frame.and_then(|f| f.encode()) {
        Ok(snapshot) => reply(200, "application/json", snapshot.flatten()),
        Err(e) => fail(e),
    }
}

impl Request<'_> {
    fn resolve(&self, id: &str, root: &Path) -> Result<Arc<Project>> {
        if !id.is_empty() {
            let mut found = None;
            for p in self.projects.entries()? {
                let matches = p.app.lock().map_err(|_| "STATE")?.data["rooms"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|v| v["id"] == id));
                if matches {
                    if found.is_some() {
                        return Err("AMBIGUOUS_ROOM");
                    }
                    found = Some(p);
                }
            }
            return found.ok_or("ROOM_NOT_FOUND");
        }
        if self.method == "POST" && self.path == "/api/rooms" {
            let ws = self.body["workspace"].as_str().unwrap_or("").trim();
            let target = if ws.is_empty() {
                root.parent().ok_or("PROJECT_MISSING")?.join("general")
            } else if let Some(s) = ws.strip_prefix("~/") {
                PathBuf::from(std::env::var_os("HOME").ok_or("PROJECT_MISSING")?).join(s)
            } else {
                PathBuf::from(ws)
            };
            if !target.is_absolute() {
                return Err("PROJECT_MISSING");
            }
            for p in self.projects.entries()? {
                if p.app.lock().map_err(|_| "STATE")?.project() == target {
                    return Ok(p);
                }
            }
            return Err("PROJECT_MISSING");
        }
        self.projects.resolve(None)
    }

    pub async fn serve(self) -> Reply {
        let Some(root) = self.host.browsers.parent() else {
            return fail("HOST_DIR");
        };
        if !matches!(self.method, "GET" | "POST") {
            return fail("METHOD");
        }
        #[cfg(target_os = "macos")]
        if self.method == "POST" && self.path == "/api/projects/choose" {
            return match self.projects.choose_installed(root, self.body).await {
                Ok(v) => reply(200, "application/json", v.to_string()),
                Err("CANCELLED") => reply(200, "application/json", r#"{"cancelled":true}"#),
                Err(code) => fail(code),
            };
        }
        let (id, action) = self
            .path
            .strip_prefix("/api/rooms/")
            .map(|s| s.split_once('/').unwrap_or((s, "")))
            .unwrap_or(("", ""));
        let Ok(room) = super::decode_id(id) else {
            return fail("INVALID_INPUT");
        };
        if room.contains(['/', '\0']) || (room.is_empty() && self.path.starts_with("/api/rooms/")) {
            return fail("ROOM_NOT_FOUND");
        }
        let entry = match self.resolve(&room, root) {
            Ok(p) => p,
            Err(e) => return fail(e),
        };
        let c = Call {
            method: self.method,
            path: self.path,
            owner: self.pass.split('.').nth(1).unwrap_or(""),
            query: self.query,
            range: self.range,
            body: self.body,
            projects: self.projects,
            entry: &entry,
            accounts: self.accounts,
            root,
            room: &room,
            action,
        };
        match (self.method, room.is_empty(), action) {
            ("GET", false, "" | "config" | "settings") => return room_response(&c),
            ("GET", false, "events") => return events::open(&self, entry, room),
            ("GET", _, _) => {
                if let Some(res) = media::binary(&c).await {
                    return res;
                }
                if let Some(res) = storage::download(&c) {
                    return res;
                }
            }
            _ => {}
        }
        match dispatch(&c).await {
            Ok(value) => {
                let status = match (c.method, c.path, c.action) {
                    (
                        "POST",
                        "/api/accounts/codex/profiles"
                        | "/api/accounts/claude/profiles"
                        | "/api/rooms"
                        | "/api/projects/followup-schedule"
                        | "/api/remote/pair-code"
                        | "/api/projects/transfer-plan",
                        _,
                    )
                    | ("POST", _, "attachments" | "automations") => 201,
                    ("POST", "/api/projects/resume" | "/api/mcp/blender/preview", _) => 202,
                    (
                        "POST",
                        _,
                        "messages" | "message" | "approve-plan" | "retry-task" | "retry-message"
                        | "run-action" | "steer" | "continue",
                    ) => 202,
                    _ => 200,
                };
                reply(status, "application/json", value.to_string())
            }
            Err(e) => fail(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn busy_project_readers_wait_for_capacity_instead_of_reporting_access_denied() {
        static ONE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let busy = ONE.acquire().await.unwrap();
        let waiting = read_with_capacity(&ONE, || Ok(42));
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            result = &mut waiting => panic!("failed before capacity was released: {result:?}"),
            () = tokio::task::yield_now() => {}
        }
        drop(busy);
        assert_eq!(waiting.await, Ok(42));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn blocked_project_lookup_cannot_stall_an_unrelated_request() {
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, permission) = std::sync::mpsc::channel();
        let pending = tokio::spawn(project_read(move || {
            let _ = entered.send(());
            permission
                .recv_timeout(std::time::Duration::from_secs(2))
                .map_err(|_| "STALL")
        }));
        started.await.unwrap();
        let other = project_read(|| Ok(42)).await;
        assert_eq!(other, Ok(42));
        release.send(()).unwrap();
        assert_eq!(pending.await.unwrap(), Ok(()));
    }
}
