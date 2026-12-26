//! The one sentence for every error code that can reach a person: what
//! happened and what to do next. HTTP answers, run messages and tool results
//! all take it from here, so one cause never reads in two ways. The code
//! itself travels beside the sentence in a field of its own.
#[cfg(test)]
mod tests;

const UNKNOWN: &str =
    "요청을 처리하지 못했습니다. 다시 시도해도 같으면 앱을 다시 시작한 뒤 시도하세요.";
const UNFINISHED: &str = "작업을 마치지 못했습니다. 멈춘 작업부터 이어서 진행하세요.";

/// The sentence for a request that was refused.
pub(crate) fn text(code: &str) -> &'static str {
    known(code).unwrap_or(UNKNOWN)
}

/// How a run that ended with this code is grouped, and its sentence.
pub(crate) fn of_run(code: &str) -> (&'static str, &'static str) {
    (kind(code), known(code).unwrap_or(UNFINISHED))
}

/// The sentence for an agent whose tool call was refused. An agent cannot
/// allow anything, and the user may have been asked and said no.
pub(crate) fn for_agent(code: &str) -> &'static str {
    match code {
        "PERMISSION_REQUIRED" => {
            "이 단계에서 허용하지 않거나 사용자가 거절한 요청입니다. 반복하지 말고 다른 방법으로 진행하세요. 꼭 필요하면 결과에 적으세요."
        }
        "APPROVAL_EXPIRED" => {
            "사용자가 제한 시간 안에 답하지 않아 이 단계를 멈춥니다. 더 요청하지 말고 지금까지의 결과를 정리하세요."
        }
        _ => text(code),
    }
}

const AREAS: [fn(&str) -> Option<&'static str>; 13] = [
    run, provider, session, project, repository, worktree, undo, attachment, mcp, browser, account,
    remote, host,
];

fn known(code: &str) -> Option<&'static str> {
    // The table of the refusals that name something speaks for its own codes.
    let refused = crate::refusal::text(code).map(|(_, text)| text);
    refused.or_else(|| AREAS.iter().find_map(|area| area(code)))
}

pub(crate) fn status(code: &str) -> u16 {
    if let Some((status, _)) = crate::refusal::text(code) {
        return status;
    }
    match code {
        "AUTH" => 401,
        "AUTOMATION_READ_ONLY"
        | "CUSTOM_CONFIRM"
        | "EDIT_DISABLED"
        | "FORBIDDEN"
        | "PERMISSION_REQUIRED"
        | "SOURCE_UNAVAILABLE"
        | "TERMINAL_BLOCKED"
        | "UNSUPPORTED_PERMISSION" => 403,
        "ARTIFACT_NOT_FOUND"
        | "AUTOMATION_NOT_FOUND"
        | "FRAME_EXPIRED"
        | "MEDIA_MISSING"
        | "PREVIEW_UNAVAILABLE"
        | "PROFILE_MISSING"
        | "ROOM_NOT_FOUND"
        | "TASK_NOT_FOUND"
        | "UNKNOWN_ROUTE" => 404,
        "METHOD" => 405,
        "SIZE" => 413,
        "CONTENT_TYPE" => 415,
        "REMOTE_RATE_LIMIT" => 429,
        "BACKUP_BUDGET" | "ENOSPC" | "PROJECT_ACCESS" | "SAVE_FAILED" => 503,
        "APPROVAL_EXPIRED"
        | "AUTOMATIONS_DISABLED"
        | "AUTOMATION_APPROVAL_REQUIRED"
        | "BUSY"
        | "CONFIRM_REQUIRED"
        | "CUSTOM_CHANGED"
        | "DIAGNOSTICS_UNAVAILABLE"
        | "FILES_UNKNOWN"
        | "GH_BRANCH"
        | "GH_CREATE"
        | "GH_CREATE_AFTER_PUSH"
        | "GH_PUSH"
        | "GH_REMOTE"
        | "GH_URL"
        | "GIT_COMMIT"
        | "GIT_IDENTITY"
        | "LOGIN_BUSY"
        | "LOGIN_EXPIRED"
        | "LOGIN_REQUIRED"
        | "NOT_RUNNING"
        | "NO_CHANGES"
        | "OUTPUT_CHANGED"
        | "PENDING_DEPENDENCIES"
        | "PREREQUISITES_BLOCKED"
        | "PROFILE_ACTIVE"
        | "PROFILE_DUPLICATE"
        | "PROJECT_SETTINGS_CHANGED"
        | "PROJECT_SETTINGS_UNREADABLE"
        | "PROFILE_LIMIT"
        | "PROJECT_MISSING"
        | "PROJECT_OVERLAP"
        | "REMOTE_CONFIG"
        | "REMOTE_LIMIT"
        | "REMOTE_SERVE"
        | "REVIEW_BLOCKED"
        | "ROOM_SHARED"
        | "STALE_MESSAGE"
        | "STALE_PLAN"
        | "STALE_RUN"
        | "STEER_LIMIT"
        | "UNDO_CONFLICT"
        | "UNDO_GIT_CHANGED"
        | "UNDO_PARTIAL"
        | "UPDATE_NONE"
        | "WORKTREE_GRANT"
        | "WORKTREE_PENDING"
        | "WORKTREE_UNMERGED"
        | "WRONG_PROJECT" => 409,
        _ => 400,
    }
}

/// The screens add a hint of their own to each of these groups.
fn kind(code: &str) -> &'static str {
    match code {
        "STOPPED" | "INTERRUPTED" => "stopped",
        "TIMEOUT" | "SILENT_STALL" => "timeout",
        "QUOTA_LIMIT" => "quota",
        "CI_UNAVAILABLE" | "CLAUDE_CANNOT_ASK" | "CLI_EXIT" | "CLI_MISSING" | "CLI_START"
        | "CODEX_CANNOT_ASK" | "DISCONNECTED" | "LOGIN_REQUIRED" | "OFFLINE"
        | "PROFILE_MISSING" => "connection",
        "CONTEXT_FULL" | "SESSION_UNAVAILABLE" => "session",
        "EDIT_DISABLED" | "PERMISSION_REQUIRED" | "PROJECT_ACCESS" | "RETRY_GRANT" => "permission",
        "DOCUMENT_LIMIT" | "DOCUMENT_LOCKED" | "MEDIA_FORMAT" | "MEDIA_ID" | "MEDIA_SIZE"
        | "MISSING_MEDIA" => "input",
        "PROJECT_FOLDER" | "PROJECT_PREREQUISITES" => "project",
        "EMPTY_RESPONSE" => "empty",
        "TASK_BLOCKED" => "blocked",
        "INVALID_PLAN" => "plan",
        "WORKTREE_APPROVED_CHANGED" => "conflict",
        _ if crate::refusal::text(code).is_some() => "conflict",
        _ => "unknown",
    }
}

fn run(code: &str) -> Option<&'static str> {
    Some(match code {
        // The chat recognises this exact sentence when it folds repeated stops.
        "STOPPED" => "요청을 중단했습니다.",
        "INTERRUPTED" => {
            "앱이 다시 시작되면서 작업이 끊겼습니다. 멈춘 작업부터 이어서 진행할 수 있습니다."
        }
        "BUSY" => "다른 작업이 진행 중이라 시작하지 못했습니다. 그 작업이 끝난 뒤 다시 시도하세요.",
        "STALE_RUN" => {
            "그사이 작업 상태가 바뀌어 요청을 처리하지 않았습니다. 지금 상태를 확인한 뒤 다시 시도하세요."
        }
        "STALE_MESSAGE" => {
            "지금은 이 메시지에 답하거나 다시 보낼 수 없습니다. 최근 대화를 확인해 주세요."
        }
        "STEER_LIMIT" => {
            "이 작업에는 지시를 더 보낼 수 없습니다. 작업이 끝난 뒤 새 요청으로 보내 주세요."
        }
        "FILES_UNKNOWN" => {
            "파일이 그대로인지 확인하지 못해 완료하지 않았습니다. 프로젝트 폴더를 확인한 뒤 다시 시도하거나 다시 검토하세요."
        }
        "STALE_PLAN" => {
            "그사이 계획이 바뀌어 시작하지 않았습니다. 바뀐 계획을 확인한 뒤 다시 시작하세요."
        }
        "NOT_RUNNING" => "진행 중인 작업이 없습니다. 이미 끝났다면 결과를 확인하세요.",
        "PENDING_DEPENDENCIES" => {
            "먼저 끝나야 하는 작업이 남아 있습니다. 그 작업이 끝난 뒤 다시 시작하세요."
        }
        "RETRY_GRANT" => {
            "이 작업에 필요한 권한이 꺼져 있어 시작하지 못했습니다. 세션 설정에서 권한을 확인한 뒤 다시 시도하세요."
        }
        "INVALID_AGENTS" => {
            "요청을 맡을 에이전트가 이 세션에 없거나 모자랍니다. 팀에서 에이전트를 참여시킨 뒤 다시 시도하세요."
        }
        "INVALID_PLAN" => {
            "실행 계획의 단계나 선행 조건이 서로 맞지 않습니다. 요청을 나눠 다시 시도하세요."
        }
        "PERMISSION_REQUIRED" => {
            "이 작업에 필요한 권한이 없습니다. 필요한 권한을 허용한 뒤 다시 시도하세요."
        }
        "TERMINAL_BLOCKED" => {
            "안전 규칙이 막은 명령이라 권한을 켜도 실행되지 않습니다. 비밀 값이나 되돌리기 어려운 작업을 빼고 다시 실행하세요."
        }
        "WORKSPACE_COMMAND_BLOCKED" => {
            "이 단계에서는 실행할 수 없는 명령입니다. 테스트·빌드·타입 검사나 읽기 전용 Git 조회로 확인하세요."
        }
        "APPROVAL_EXPIRED" => {
            "이미 처리했거나 만료된 승인 요청입니다. 세션에서 지금 기다리는 요청을 확인하세요."
        }
        "ALREADY_SUBMITTED" => "이미 결과를 제출했습니다. 다시 제출하지 말고 답을 마치세요.",
        "TIMEOUT" => "제한 시간 안에 끝나지 않아 멈췄습니다. 다시 시도하세요.",
        "TASK_BLOCKED" => "작업을 보류했습니다. 필요한 조건을 확인한 뒤 다시 시도하세요.",
        "TASK_UNVERIFIED" => "작업 완료를 확인하지 못했습니다. 작업 결과를 검토하세요.",
        "VERIFY_FAILED" => {
            "자동 검증에 실패했습니다. 실행 기록에서 검사 결과와 종료 코드를 확인하세요."
        }
        "VERIFY_INCOMPLETE" => {
            "테스트가 끝났는지 확인할 수 없어 자동 수정 없이 검토를 멈췄습니다. 건너뛴 테스트나 누락된 결과를 확인한 뒤 다시 시도하세요."
        }
        "REVIEW_BLOCKED" => "검증을 통과하지 못했습니다. 검토 결과를 확인하세요.",
        "CI_UNAVAILABLE" => {
            "GitHub Actions 실행 기록을 확인하지 못했습니다. GitHub 계정 연결을 확인한 뒤 다시 시도하세요."
        }
        "NO_FAILED_CI" => "현재 커밋에 실패한 CI 실행이 없어 변경하지 않았습니다.",
        "PROJECT_PREREQUISITES" => {
            "작업을 시작하는 데 필요한 항목이 빠져 있습니다. 실행 환경에서 빠진 항목을 확인한 뒤 다시 시도하세요."
        }
        "DEPENDENCIES_UNAVAILABLE" => {
            "작업 사본에 의존성을 설치하지 못했습니다. 인터넷 연결과 3GB 이상의 저장 공간을 확인한 뒤 이어서 진행하세요."
        }
        "TEST_DATABASE_MISSING" => {
            "테스트용 PostgreSQL을 찾지 못했습니다. PostgreSQL을 설치한 뒤 다시 시도하세요."
        }
        "TEST_DATABASE_SETUP" => {
            "테스트용 데이터베이스를 준비하지 못했습니다. PostgreSQL 설치 상태를 확인한 뒤 다시 시도하세요."
        }
        "TEST_DATABASE_MIGRATION" => {
            "테스트용 데이터베이스에 마이그레이션을 적용하지 못했습니다. package.json의 마이그레이션 스크립트를 확인하세요."
        }
        _ => return None,
    })
}

fn provider(code: &str) -> Option<&'static str> {
    Some(match code {
        "LOGIN_REQUIRED" => {
            "에이전트 로그인이 없거나 만료됐습니다. 계정을 연결한 뒤 다시 시도하세요."
        }
        "QUOTA_LIMIT" => {
            "에이전트의 사용 한도에 도달했습니다. 한도가 풀린 뒤 다시 시도하거나 다른 에이전트로 바꾸세요."
        }
        "OVERLOADED" => "제공사 서버가 혼잡해 응답을 받지 못했습니다. 잠시 뒤 다시 시도하세요.",
        "OFFLINE" => "제공사 서버에 연결하지 못했습니다. 인터넷 연결을 확인한 뒤 다시 시도하세요.",
        "CONTEXT_FULL" => {
            "대화가 너무 길어 이어갈 수 없습니다. 세션을 초기화한 뒤 다시 시도하세요."
        }
        "MODEL_UNAVAILABLE" => {
            "선택한 모델을 쓸 수 없습니다. 설정에서 다른 모델을 고른 뒤 다시 시도하세요."
        }
        "PROVIDER_ERROR" => {
            "제공사가 요청을 처리하지 못했습니다. 다시 시도해도 같으면 다른 에이전트로 바꾸세요."
        }
        "SESSION_UNAVAILABLE" | "THREAD_ARCHIVED" => {
            "에이전트의 이전 대화를 이어갈 수 없습니다. 세션을 초기화한 뒤 다시 시도하세요."
        }
        "CLAUDE_CANNOT_ASK" => {
            "Claude가 실행할 명령을 미리 확인할 수 없어 멈췄습니다. Claude Code를 업데이트하고 앱을 다시 시작하거나 다른 에이전트로 바꾸세요."
        }
        "CODEX_CANNOT_ASK" => {
            "이 컴퓨터의 Codex 설정 때문에 실행할 명령을 미리 확인할 수 없어 멈췄습니다. 전체 권한을 끄고 다시 시도하거나 다른 에이전트로 바꾸세요."
        }
        "SILENT_STALL" => {
            "에이전트가 오래 응답하지 않아 멈췄습니다. 이어서 진행하거나 다른 에이전트로 바꾸세요."
        }
        "EMPTY_RESPONSE" => "에이전트가 내용 없이 응답했습니다. 같은 요청을 다시 보내세요.",
        "INCOMPLETE" => "응답이 중간에 끊겼습니다. 다시 시도하세요.",
        "INVALID_RESPONSE" => {
            "에이전트의 응답을 해석하지 못했습니다. 다시 시도해도 같으면 다른 에이전트로 바꾸세요."
        }
        "OUTPUT_LIMIT" => {
            "한 번에 나온 출력이 너무 커서 멈췄습니다. 요청의 범위를 나눠 다시 시도하세요."
        }
        "CLI_MISSING" => "필요한 명령줄 도구(CLI)를 찾지 못했습니다. 설치한 뒤 다시 시도하세요.",
        "CLI_START" => {
            "명령줄 도구(CLI)를 실행하지 못했습니다. 설치 상태와 실행 권한을 확인하세요."
        }
        "CLI_EXIT" => {
            "명령줄 도구(CLI)가 예기치 않게 끝났습니다. 다시 시도해도 같으면 설치와 로그인 상태를 확인하세요."
        }
        "DISCONNECTED" => {
            "에이전트와 연결이 끊겼습니다. 설치와 로그인 상태를 확인한 뒤 다시 시도하세요."
        }
        "UNKNOWN_AGENT" => "지원하지 않는 에이전트입니다. 목록에서 다시 선택하세요.",
        _ => return None,
    })
}

fn session(code: &str) -> Option<&'static str> {
    Some(match code {
        "ROOM_NOT_FOUND" => "이 세션을 찾지 못했습니다. 목록을 새로고침하세요.",
        "TASK_NOT_FOUND" => "작업을 찾지 못했습니다. 세션을 새로고침하세요.",
        "UNKNOWN_MAIL" => "보낸 메시지를 찾지 못했습니다. 세션을 새로고침하세요.",
        "ARTIFACT_NOT_FOUND" => "삭제할 항목을 찾지 못했습니다. 세션을 새로고침하세요.",
        "SAME_ROOM" => "같은 세션에는 보낼 수 없습니다. 다른 세션을 고르세요.",
        "AMBIGUOUS_ROOM" => {
            "같은 세션이 두 프로젝트에 있어 어느 것인지 알 수 없습니다. 한쪽 프로젝트에서 세션을 삭제한 뒤 다시 시도하세요."
        }
        "ROOM_SCOPE" => "세션마다 따로 설정하는 기능입니다. 세션을 먼저 선택하세요.",
        "ROOM_SHARED" => {
            "이 세션을 다른 기기와 공유하는 동안에는 할 수 없습니다. Mac에서 원격 접속을 끈 뒤 다시 시도하세요."
        }
        "DEMO_ROOM" => "데모 세션에서는 실행할 수 없습니다. 새 세션을 만들어 요청하세요.",
        "SESSION_MISSING" => {
            "가져올 CLI 대화를 찾지 못했습니다. 지워졌거나 다른 프로젝트의 대화인지 확인하세요."
        }
        "INVALID_INPUT" => "입력한 내용을 처리할 수 없습니다. 내용을 확인한 뒤 다시 시도하세요.",
        "CONFIRM_REQUIRED" => "먼저 확인해야 하는 작업입니다. 내용을 확인한 뒤 다시 실행하세요.",
        "SIZE" => "내용이 너무 길어 보내지 못했습니다. 나눠서 보내거나 파일로 첨부하세요.",
        "TOO_LARGE" => "내용이 너무 깁니다. 줄인 뒤 다시 시도하세요.",
        "UNSAFE" => {
            "저장할 수 없는 문서입니다. 비밀 값이 들어 있거나 링크로 연결된 파일인지 확인하세요."
        }
        "FORBIDDEN" => {
            "이 세션에서는 할 수 없는 작업입니다. 이 Mac에서 연 프로젝트의 세션에서 다시 시도하세요."
        }
        "UNSUPPORTED_PERMISSION" => {
            "이 세션에서는 켤 수 없는 권한입니다. 세션을 새로고침한 뒤 설정을 다시 확인하세요."
        }
        "AUTOMATION_APPROVAL_REQUIRED" => "이전 예약의 시간과 내용을 확인한 뒤 새로 등록하세요.",
        "AUTOMATION_NOT_FOUND" => "예약을 찾지 못했습니다. 목록을 새로고침하세요.",
        "AUTOMATIONS_DISABLED" => {
            "예약 실행을 끈 상태로 앱이 실행 중입니다. 예약 실행을 켜고 앱을 다시 시작하세요."
        }
        "AUTOMATION_READ_ONLY" => {
            "작업·팀 예약은 편집 가능한 프로젝트에서 파일 수정에 동의한 뒤 등록하세요."
        }
        "PREREQUISITES_BLOCKED" => "선행 작업이 완료되지 않았습니다. 프로젝트 현황에서 확인하세요.",
        "OUTPUT_CHANGED" => "결과 파일이 달라졌습니다. 변경 내용을 다시 확인하세요.",
        _ => return None,
    })
}

fn project(code: &str) -> Option<&'static str> {
    Some(match code {
        "PROJECT" => {
            "프로젝트 폴더를 찾지 못했습니다. 폴더를 옮기거나 이름을 바꿨다면 프로젝트를 다시 추가하세요."
        }
        "PROJECT_ACCESS" => {
            "프로젝트 폴더를 열지 못했습니다. 이 Mac에서 폴더 접근을 허용한 뒤 다시 시도하세요."
        }
        "PROJECT_MISSING" => "등록된 프로젝트가 아닙니다. 프로젝트 목록에서 다시 선택하세요.",
        "PROJECT_SETTINGS_CHANGED" => {
            "확인하는 동안 프로젝트의 Claude 설정이 바뀌었습니다. 새 내용을 확인한 뒤 다시 고르세요."
        }
        "PROJECT_SETTINGS_UNREADABLE" => {
            "프로젝트의 Claude 설정을 읽지 못했습니다. .claude 폴더의 settings.json과 settings.local.json을 확인하세요."
        }
        "PROJECT_OVERLAP" | "SEPARATE_DIRECTORIES" => {
            "이미 등록한 프로젝트나 Quorum 데이터 폴더와 겹칩니다. 다른 폴더를 선택하세요."
        }
        "WRONG_PROJECT" => {
            "이 세션은 다른 프로젝트에 속합니다. 세션의 프로젝트를 선택한 뒤 다시 시도하세요."
        }
        "EDIT_DISABLED" => {
            "이 프로젝트에는 편집 권한이 없습니다. 편집을 허용한 프로젝트에서 실행하세요."
        }
        "SOURCE_UNAVAILABLE" => {
            "여기에서 열 수 없는 파일입니다. 너무 크거나 텍스트가 아니거나 프로젝트 밖에 있는 파일은 편집기에서 여세요."
        }
        "PREVIEW_UNAVAILABLE" => {
            "미리 볼 파일이나 Blender 앱을 찾지 못했습니다. 파일이 있는지, Blender가 설치되어 있는지 확인하세요."
        }
        "DIAGNOSTICS_UNAVAILABLE" => {
            "이 파일을 검사할 도구가 없습니다. 프로젝트에 검사 도구를 설치한 뒤 다시 시도하세요."
        }
        "DIALOG" => "폴더 선택 창을 열지 못했습니다. 다시 시도하세요.",
        _ => return None,
    })
}

fn repository(code: &str) -> Option<&'static str> {
    Some(match code {
        "GIT" => "Git 저장소나 커밋을 찾지 못했습니다. 프로젝트의 Git 상태를 확인하세요.",
        "GIT_ROOT_REQUIRED" => {
            "Git 저장소의 최상위 폴더가 아닙니다. 저장소의 최상위 폴더를 프로젝트로 추가하세요."
        }
        "GIT_UNMERGED" => "병합 충돌이 남은 파일이 있습니다. 충돌을 해결한 뒤 다시 시도하세요.",
        "GIT_IDENTITY" => {
            "커밋에 쓸 Git 사용자 이름과 이메일이 없습니다. Git에 user.name과 user.email을 설정하세요."
        }
        "GIT_COMMIT" => {
            "커밋하지 못했습니다. 터미널에서 git status를 실행해 저장소 상태를 확인하세요."
        }
        "NO_CHANGES" => "커밋할 변경 내용이 없습니다. 커밋할 파일을 선택했는지 확인하세요.",
        "GH_ACCOUNT" => {
            "GitHub 계정을 확인하지 못했습니다. GitHub 계정을 연결하거나 다시 로그인하세요."
        }
        "GH_BRANCH" => {
            "지금 브랜치로는 진행할 수 없습니다. 작업 브랜치를 선택했는지, 원격 브랜치와 맞는지 확인하세요."
        }
        "GH_REMOTE" => {
            "GitHub 원격 저장소를 확인하지 못했습니다. origin 주소와 저장소 권한을 확인하세요."
        }
        "GH_FETCH" => {
            "GitHub에서 최신 내용을 받지 못했습니다. 연결과 저장소 권한을 확인한 뒤 다시 시도하세요."
        }
        "GH_READ" => {
            "GitHub의 정보를 읽지 못했습니다. 연결과 저장소 권한을 확인한 뒤 다시 시도하세요."
        }
        "GH_PUSH" => {
            "원격 저장소에 올리지 못했습니다. 저장소 권한과 원격 브랜치의 새 커밋을 확인하세요."
        }
        "GH_PRE_PUSH" => {
            "저장소의 푸시 전 검사를 통과하지 못해 올리지 않았습니다. 검사 결과를 고친 뒤 다시 시도하세요."
        }
        "GH_CREATE" | "GH_CREATE_AFTER_PUSH" | "GH_URL" => {
            "PR을 확인하지 못했습니다. 다시 시도하기 전에 GitHub에서 생성 여부를 확인하세요."
        }
        "GH_MERGE_STALE" => {
            "그사이 PR의 커밋이나 검사 결과가 바뀌어 병합하지 않았습니다. 최신 상태를 확인한 뒤 다시 시도하세요."
        }
        "GH_MERGE_BLOCKED" => {
            "GitHub의 병합 조건을 채우지 못했습니다. PR의 검사와 리뷰 상태를 확인하세요."
        }
        "GH_MERGE_UNKNOWN" => "병합됐는지 확인하지 못했습니다. GitHub에서 PR 상태를 확인하세요.",
        _ => return None,
    })
}

fn worktree(code: &str) -> Option<&'static str> {
    Some(match code {
        "WORKTREE_UNAVAILABLE" => {
            "작업 사본을 만들 수 없습니다. 프로젝트가 저장소의 최상위 폴더인지, 커밋이 있고 브랜치를 선택했는지 확인하세요."
        }
        "WORKTREE_DIRTY" => {
            "프로젝트에 커밋하지 않은 변경이나 끝나지 않은 Git 작업이 있습니다. 정리한 뒤 이어서 진행하세요."
        }
        "WORKTREE_CHANGED" => {
            "작업 사본을 만든 뒤 프로젝트의 브랜치나 커밋이 바뀌었습니다. Git 상태를 확인한 뒤 이어서 진행하세요."
        }
        "WORKTREE_MISSING" => "작업 사본을 찾을 수 없습니다. 폴더를 옮기거나 지웠는지 확인하세요.",
        "WORKTREE_UNSAFE" => {
            "작업 사본에서 다룰 수 없는 파일이나 Git 설정이 있습니다. 링크, 보호된 파일, 저장소의 Git 설정을 확인하세요."
        }
        "WORKTREE_FAILED" => {
            "작업 사본을 준비하거나 합치는 Git 명령이 실패했습니다. 저장소 상태와 저장 공간을 확인한 뒤 이어서 진행하세요."
        }
        "WORKTREE_CONFLICT" => {
            "프로젝트의 변경과 겹쳐 합치지 못했습니다. 작업 사본에서 충돌을 해결한 뒤 이어서 진행하세요."
        }
        "WORKTREE_APPROVED_CHANGED" => {
            "검토한 새 파일과 원본 상태가 달라 반영을 멈췄습니다. 원본과 작업 사본의 변경을 확인하세요."
        }
        "WORKTREE_GRANT" => {
            "처음 요청할 때와 작업 사본 설정이 다릅니다. 원래 설정으로 되돌린 뒤 이어서 진행하세요."
        }
        "WORKTREE_PENDING" => {
            "완료되지 않은 작업 사본이 남아 있습니다. 진행 중인 작업을 이어서 완료하거나 사본을 따로 보관한 뒤 새 요청을 보내세요."
        }
        "WORKTREE_UNMERGED" => {
            "병합되지 않은 작업 사본이 남아 있어 정리할 수 없습니다. 변경 사항을 병합하거나 따로 보관한 뒤 삭제하세요."
        }
        _ => return None,
    })
}

fn undo(code: &str) -> Option<&'static str> {
    Some(match code {
        "UNDO_GIT_CHANGED" => {
            "Git 커밋이나 스테이징 상태가 달라졌습니다. 마지막 커밋과 작업 폴더를 확인하세요."
        }
        "UNDO_CONFLICT" => {
            "그 뒤에 다시 바뀐 파일이 있어 되돌리지 않았습니다. 지금 파일 내용을 확인하세요."
        }
        "UNDO_PARTIAL" => "일부 파일만 되돌렸습니다. 지금 파일 내용을 확인하세요.",
        "UNDO_IO" => "이전 내용을 읽거나 쓰지 못했습니다. 저장 공간과 폴더 권한을 확인하세요.",
        "UNDO_LIMIT" => {
            "파일이 너무 많거나 커서 이전 내용을 저장하지 못했습니다. 작업할 파일을 나눠 다시 시도하세요."
        }
        "UNDO_PATH" => {
            "되돌릴 수 없는 위치의 파일입니다. 링크이거나 프로젝트 밖의 파일인지 확인하세요."
        }
        "UNDO_RACE" => {
            "되돌리는 동안 다른 프로그램이 파일을 바꿨습니다. 같은 폴더의 .quorum-old- 파일과 비교하세요."
        }
        "BACKUP_BUDGET" => {
            "복구 기록의 저장 한도에 도달했습니다. 쓰지 않는 세션을 삭제한 뒤 다시 시도하세요."
        }
        _ => return None,
    })
}

fn attachment(code: &str) -> Option<&'static str> {
    Some(match code {
        "DOCUMENT_LOCKED" => {
            "암호가 걸린 문서는 읽을 수 없습니다. 암호를 해제한 뒤 다시 첨부하세요."
        }
        "DOCUMENT_LIMIT" => "문서 처리 한도를 넘었습니다. 필요한 부분만 나눠서 첨부하세요.",
        "MEDIA_FORMAT" => {
            "첨부 파일을 읽지 못했습니다. 파일 형식을 확인하고, 텍스트 파일은 UTF-8로 저장한 뒤 다시 첨부하세요."
        }
        "MEDIA_SIZE" => {
            "파일이 비어 있거나 크기 제한을 넘었습니다. 더 작은 파일로 나눠 첨부하세요."
        }
        "MEDIA_COUNT" => "파일은 한 번에 4개까지 첨부할 수 있습니다.",
        "MEDIA_ID" | "MISSING_MEDIA" => "첨부 파일이 바뀌었거나 없습니다. 원본을 다시 첨부하세요.",
        "MEDIA_IO" | "MEDIA_DIR" => {
            "첨부 파일을 처리하지 못했습니다. 저장 공간과 폴더 권한을 확인한 뒤 다시 첨부하세요."
        }
        "MEDIA_MISSING" => "파일을 찾을 수 없습니다. 지웠거나 옮겼는지 확인하세요.",
        "FRAME_EXPIRED" => "이미 지난 화면입니다. 최신 화면을 확인하세요.",
        _ => return None,
    })
}

fn mcp(code: &str) -> Option<&'static str> {
    Some(match code {
        "CUSTOM_NAME" => {
            "서버 이름은 영문자로 시작하고 영문자, 숫자, -, _만 48자까지 쓸 수 있습니다. quorum, blender, unity는 쓸 수 없습니다."
        }
        "CUSTOM_PROGRAM" => {
            "실행 파일의 절대 경로를 입력하세요. 셸이나 sudo는 쓸 수 없고, node나 python은 첫 인수에 스크립트의 절대 경로가 필요합니다."
        }
        "CUSTOM_ARGUMENTS" => {
            "인수에 암호나 토큰을 넣을 수 없습니다. 비밀 값은 환경변수에 입력하세요."
        }
        "CUSTOM_PAIRS" => {
            "쓸 수 없는 환경변수나 헤더가 있습니다. 이름의 철자를 확인하고, PATH나 HOME처럼 시스템이 정하는 값은 빼세요."
        }
        "CUSTOM_INPUT" => {
            "MCP 서버 설정을 읽을 수 없습니다. 서버 이름과 실행 파일 또는 주소를 확인하세요."
        }
        "CUSTOM_URL" => {
            "HTTPS 주소나 이 Mac의 HTTP 주소를 입력하세요. 주소에 계정 정보나 물음표 뒤의 값을 넣을 수 없습니다."
        }
        "CUSTOM_CHANGED" => "MCP 설정이 달라졌습니다. 설정을 확인한 뒤 다시 연결하세요.",
        "CUSTOM_CONFIRM" => "MCP 연결 대상을 확인하고 다시 시도하세요.",
        "CUSTOM_EXISTS" => "같은 이름의 MCP 서버가 이미 있습니다. 다른 이름을 사용하세요.",
        "CUSTOM_LIMIT" | "MCP_LIMIT" => {
            "MCP 서버는 32개까지 쓸 수 있습니다. 쓰지 않는 서버를 지우거나 선택을 해제하세요."
        }
        "CUSTOM_BUSY" => "다른 창에서 MCP 설정을 바꾸고 있습니다. 잠시 뒤 다시 시도하세요.",
        "CUSTOM_DISABLED" => "꺼 둔 MCP 서버입니다. 서버를 켠 뒤 다시 선택하세요.",
        "CUSTOM_CONFIG" => {
            "저장한 MCP 설정을 읽지 못했습니다. 설정 폴더의 mcp.json 내용과 권한을 확인하세요."
        }
        "CUSTOM_HTTP" => "MCP 서버에 연결하지 못했습니다. 주소와 서버 실행 상태를 확인하세요.",
        "CUSTOM_HTTP_AUTH" => {
            "MCP 서버가 인증을 요구합니다. 필요한 헤더를 입력한 뒤 다시 연결하세요."
        }
        "MCP_CONNECTION" => {
            "MCP 서버와 연결이 끊겼습니다. 서버 실행 상태를 확인한 뒤 다시 시도하세요."
        }
        "UNKNOWN_TOOL" => "연결할 수 없는 도구입니다. 목록에서 다시 선택하세요.",
        "INVALID_EXE" => "Blender MCP 실행 파일이 아닙니다. mcp-for-blender 파일을 선택하세요.",
        "COMPUTER_UNAVAILABLE" => {
            "화면 조작 도구를 시작하지 못했습니다. 앱을 다시 시작한 뒤 시도하세요."
        }
        "COMPUTER_PERMISSION" => {
            "macOS가 화면 조작을 막았습니다. 시스템 설정의 개인정보 보호 및 보안에서 손쉬운 사용과 화면 녹음을 허용하세요."
        }
        "COMPUTER_DENIED" => "허용하지 않은 화면 조작이라 실행하지 않았습니다.",
        "COMPUTER_BUSY" => "다른 화면 조작이 진행 중입니다. 끝난 뒤 다시 시도하세요.",
        "COMPUTER_TIMEOUT" => "화면 조작이 제한 시간 안에 끝나지 않았습니다. 다시 시도하세요.",
        "COMPUTER_TARGET_CHANGED" => {
            "그사이 화면이나 앱이 바뀌어 조작하지 않았습니다. 화면을 다시 확인한 뒤 시도하세요."
        }
        "COMPUTER_CAPTURE_FAILED" => {
            "화면을 캡처하지 못했습니다. 시스템 설정의 개인정보 보호 및 보안에서 화면 녹음을 허용했는지 확인하세요."
        }
        _ => return None,
    })
}

fn browser(code: &str) -> Option<&'static str> {
    Some(match code {
        "BROWSER_MISSING" => "Chrome을 찾지 못했습니다. Chrome을 설치한 뒤 다시 시도하세요.",
        "BROWSER_START" | "BROWSER_START_TIMEOUT" | "BROWSER_CONNECTION" => {
            "Chrome을 시작하지 못했습니다. 다시 시도해도 같으면 Chrome을 업데이트하세요."
        }
        "BROWSER_PROFILE" => {
            "Chrome이 쓸 폴더를 만들지 못했습니다. 저장 공간과 폴더 권한을 확인하세요."
        }
        "BROWSER_CLOSED" | "BROWSER_NOT_OPEN" => {
            "열려 있는 페이지가 없습니다. 페이지를 먼저 여세요."
        }
        "BROWSER_PROTOCOL" => "Chrome과 연결이 끊겼습니다. 페이지를 다시 여세요.",
        "BROWSER_URL" => "열 수 없는 주소입니다. 허용된 http 또는 https 주소인지 확인하세요.",
        "BROWSER_BLOCKED" => {
            "그사이 페이지가 바뀌었거나 허용하지 않은 조작입니다. 페이지를 다시 읽은 뒤 시도하세요."
        }
        "BROWSER_REVISION" => {
            "확인하는 동안 프로젝트 파일이 바뀌었습니다. 페이지를 새로 열어 다시 확인하세요."
        }
        "BROWSER_PAGE" | "BROWSER_FRAME" => {
            "페이지 내용을 읽지 못했습니다. 페이지를 다시 연 뒤 시도하세요."
        }
        "BROWSER_ELEMENT" => {
            "페이지에서 대상을 찾지 못했습니다. 페이지를 다시 읽고 보이는 대상을 고르세요."
        }
        "BROWSER_INPUT" | "BROWSER_TOOL" => {
            "브라우저 도구에 넘긴 값이 올바르지 않습니다. 도구 설명에 맞춰 다시 호출하세요."
        }
        "BROWSER_EXPRESSION" => "허용하지 않은 식입니다. 읽기만 하는 식으로 바꿔 다시 시도하세요.",
        "BROWSER_CHECK_DENIED" => "페이지 검사를 허용하지 않아 실행하지 않았습니다.",
        "BROWSER_CAPTURE_LIMIT" => {
            "이번 작업에서 찍을 수 있는 화면을 모두 찍었습니다. 앞에서 찍은 화면을 사용하세요."
        }
        "BROWSER_CAPTURE_SIZE" => {
            "화면이 너무 커서 캡처하지 못했습니다. 확인할 영역을 줄여 다시 시도하세요."
        }
        "BROWSER_CAPTURE_SAVE" => {
            "캡처한 화면을 저장하지 못했습니다. 저장 공간을 확인한 뒤 다시 시도하세요."
        }
        "BROWSER_TIMEOUT"
        | "BROWSER_CAPTURE_TIMEOUT"
        | "BROWSER_CHECK_TIMEOUT"
        | "BROWSER_COMMAND_TIMEOUT"
        | "BROWSER_FRAME_TIMEOUT"
        | "BROWSER_NAVIGATE_TIMEOUT"
        | "BROWSER_READ_TIMEOUT"
        | "BROWSER_TARGET_TIMEOUT" => {
            "페이지가 제한 시간 안에 응답하지 않았습니다. 페이지가 열리는지 확인한 뒤 다시 시도하세요."
        }
        _ => return None,
    })
}

fn account(code: &str) -> Option<&'static str> {
    Some(match code {
        "PROFILE_DIR" => "홈 폴더 안에 본인만 접근할 수 있는 전용 설정 폴더를 지정하세요.",
        "PROFILE_ACTIVE" => "사용 중인 계정입니다. 다른 계정으로 전환하세요.",
        "PROFILE_MISSING" => "등록된 계정이 아닙니다. 계정을 다시 선택하세요.",
        "PROFILE_DUPLICATE" => "이미 등록된 계정입니다. 목록에서 선택하세요.",
        "PROFILE_NAME" => {
            "계정 이름은 32자까지 쓸 수 있고 ‘기본’은 쓸 수 없습니다. 다른 이름을 입력하세요."
        }
        "PROFILE_LIMIT" => {
            "에이전트마다 계정을 32개까지 등록할 수 있습니다. 쓰지 않는 계정을 지운 뒤 다시 추가하세요."
        }
        "PROFILE_STORE" => {
            "저장한 계정 목록을 읽거나 쓰지 못했습니다. 저장 공간과 폴더 권한을 확인하세요."
        }
        "PROFILE_UNSUPPORTED" => {
            "이 에이전트는 계정을 여러 개 등록할 수 없습니다. 터미널에서 로그인한 계정을 사용합니다."
        }
        "ACCOUNTS" => "에이전트 연결 상태를 확인하지 못했습니다. 잠시 뒤 다시 시도하세요.",
        "LOGIN_EXPIRED" => "로그인 요청이 만료됐습니다. 다시 연결하세요.",
        "LOGIN_BUSY" => "설치나 로그인이 이미 진행 중입니다. 끝내거나 취소한 뒤 다시 시도하세요.",
        "LOGIN_CODE" => "인증 코드가 올바르지 않습니다. 인증 페이지의 코드를 다시 확인하세요.",
        "BILLING_DATE" => "올바른 결제일이 아닙니다. 날짜를 확인하세요.",
        "BILLING_STORE" => {
            "저장한 결제일을 읽거나 쓰지 못했습니다. 저장 공간과 폴더 권한을 확인하세요."
        }
        "INSTALL_EXISTS" => {
            "같은 이름의 파일이 이미 있어 덮어쓰지 않았습니다. 설치 경로를 확인한 뒤 다시 확인하세요."
        }
        "INSTALL_UNSUPPORTED" => {
            "여기에서는 자동으로 설치할 수 없습니다. 설치 안내를 따라 직접 설치하세요."
        }
        "INSTALL_DIR" => "설치할 폴더를 만들지 못했습니다. 홈 폴더 권한과 저장 공간을 확인하세요.",
        "INSTALL_DOWNLOAD" => {
            "설치 파일을 받지 못했습니다. 인터넷 연결을 확인한 뒤 다시 시도하세요."
        }
        "INSTALL_FAILED" => {
            "설치 프로그램이 실패했습니다. 설치 안내를 따라 터미널에서 직접 설치하세요."
        }
        "INSTALL_VERIFY" => {
            "설치한 프로그램의 버전을 확인하지 못했습니다. 터미널에서 실행되는지 확인하세요."
        }
        "INSTALL_TIMEOUT" => {
            "설치가 제한 시간 안에 끝나지 않아 멈췄습니다. 인터넷 연결을 확인한 뒤 다시 시도하세요."
        }
        "UPDATE_NONE" => "설치할 새 버전을 확인하지 못했습니다. 새로고침한 뒤 다시 시도하세요.",
        "UPDATE_FAILED" => {
            "업데이트하지 못했습니다. 쓰던 버전은 그대로 쓸 수 있습니다. 인터넷 연결을 확인한 뒤 다시 시도하세요."
        }
        _ => return None,
    })
}

fn remote(code: &str) -> Option<&'static str> {
    Some(match code {
        "REMOTE_LIMIT" => {
            "원격 기기는 최대 50대까지 등록할 수 있습니다. 사용하지 않는 기기를 해제하세요."
        }
        "REMOTE_URL" => "원격 접속에 사용할 HTTPS 주소를 확인하세요.",
        "REMOTE_TOKEN" => "고정 터널 주소와 토큰을 확인하세요.",
        "REMOTE_SERVE" => "원격 접속용 포트 4388과 터널 연결을 확인하세요.",
        "REMOTE_CONFIG" => "저장한 원격 연결 설정을 확인하세요.",
        "REMOTE_RATE_LIMIT" => {
            "Cloudflare가 임시 주소 발급을 제한했습니다. 잠시 후 다시 시도하거나 고정 터널 또는 Tailscale을 사용하세요."
        }
        "REMOTE_INSTALL" => {
            "cloudflared를 설치하지 못했습니다. Homebrew 상태를 확인하거나 직접 설치한 뒤 다시 시도하세요."
        }
        "REMOTE_BUSY" => {
            "다른 원격 연결 작업이 진행 중입니다. 다른 프로젝트에서 공유 중이라면 그 연결을 먼저 끝내세요."
        }
        "REMOTE_CONFIRM" => "원격 접속을 켜기 전에 확인이 필요합니다. 안내를 확인하고 동의하세요.",
        "REMOTE_PUBLIC_CONFIRM" => {
            "인터넷에 공개되는 연결입니다. 공개 범위를 확인하고 동의한 뒤 연결하세요."
        }
        "REMOTE_INACTIVE" => "원격 접속이 꺼졌습니다. 다시 켠 뒤 시도하세요.",
        "REMOTE_MISSING" => {
            "선택한 연결 프로그램이 설치되어 있지 않습니다. 설치한 뒤 다시 시도하세요."
        }
        "REMOTE_OFFLINE" => {
            "Tailscale이 연결되어 있지 않습니다. 로그인과 네트워크 상태를 확인하세요."
        }
        "REMOTE_PUBLIC" => {
            "외부 주소를 받지 못했습니다. 연결 프로그램의 설치와 로그인 상태를 확인하세요."
        }
        "REMOTE_SLEEP" => {
            "잠자기 방지를 켜지 못했습니다. 시스템 설정에서 잠자기 시간을 직접 바꾸세요."
        }
        "REMOTE_UNSUPPORTED" => "지원하지 않는 연결 방법입니다. 목록에 있는 방법을 선택하세요.",
        _ => return None,
    })
}

fn host(code: &str) -> Option<&'static str> {
    Some(match code {
        "AUTH" => "이 브라우저의 연결이 풀렸습니다. 새로고침한 뒤 다시 연결하세요.",
        "UNKNOWN_ROUTE" => {
            "지금 실행 중인 앱에는 이 기능이 없습니다. 앱을 다시 시작한 뒤 새로고침하세요."
        }
        "METHOD" | "CONTENT_TYPE" => {
            "지원하지 않는 요청 방식입니다. 화면을 새로고침한 뒤 다시 시도하세요."
        }
        "SAVE_FAILED" | "ENOSPC" => "저장하지 못했습니다. 저장 공간과 폴더 권한을 확인하세요.",
        "IO" | "COPY_FAILED" => {
            "파일을 읽거나 쓰지 못했습니다. 저장 공간과 폴더 권한을 확인하세요."
        }
        "DATA_DIR" | "HOME" | "HOST_DIR" => {
            "Quorum 데이터 폴더를 쓸 수 없습니다. 저장 공간과 폴더 권한을 확인하세요."
        }
        "CONFIG" | "PREFERENCES" => {
            "앱 설정을 읽거나 쓰지 못했습니다. 저장 공간과 폴더 권한을 확인하세요."
        }
        "STATE" | "TIME" => {
            "앱 안에서 문제가 생겨 처리하지 못했습니다. 앱을 다시 시작한 뒤 시도하세요."
        }
        "INVALID_STORE" | "UNSUPPORTED_JSON" | "INVALID_UTF8" | "SQLITE" => {
            "저장된 기록이 올바르지 않아 처리하지 못했습니다. 새로고침해도 같으면 백업에서 복원하세요."
        }
        "INVALID_BACKUP" | "INVALID_STORE_OR_BACKUP" => {
            "백업 파일을 읽을 수 없습니다. Quorum에서 만든 백업인지 확인하세요."
        }
        "STORE_VERSION" => "더 새로운 Quorum이 저장한 기록입니다. 앱을 업데이트한 뒤 다시 여세요.",
        "IN_USE" => {
            "다른 Quorum이 이 데이터를 쓰고 있습니다. 먼저 실행한 앱을 끝낸 뒤 다시 시도하세요."
        }
        "NOT_EMPTY" => "같은 이름의 파일이 이미 있습니다. 비어 있는 폴더를 선택하세요.",
        "CLEANUP" => {
            "실행한 프로그램이 모두 끝났는지 확인하지 못했습니다. 활성 상태 보기에서 남은 프로그램을 확인하세요."
        }
        "CLOUD_DRIVER" | "CLOUD_VERIFY" => {
            "클라우드에 백업하지 못했습니다. 클라우드 연결을 확인하세요. 이 Mac의 백업은 그대로 있습니다."
        }
        _ => return None,
    })
}
