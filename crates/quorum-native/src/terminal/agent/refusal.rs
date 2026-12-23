//! What an agent reads when its command does not run: what was refused, why,
//! and which way is open instead. With a code alone it guesses or gives up.
use super::judge;
use serde_json::Value;

/// A command that no permission can allow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(super) rule: Rule,
    /// The part of the command that the rule is about, if it can be shown.
    pub(super) part: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rule {
    Secret,
    Login,
    SecretValue,
    QuorumData,
    QuorumPort,
    Root,
    Machine,
    DeletesOutside,
    Downloaded,
    OpenToAll,
    ForcedPush,
    SkipsChecks,
    LosesWork,
    GitHubLogin,
    GitHubWrite,
    GitHubRead,
    Publish,
    Unreadable,
}

// Longer parts would push the reason out of sight.
const PART_CHARS: usize = 80;

impl Rule {
    pub(super) fn on(self, part: &str) -> Refusal {
        let line = part.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut part: String = line.chars().take(PART_CHARS).collect();
        if part.len() < line.len() {
            part.push('…');
        }
        Refusal { rule: self, part }
    }

    /// The reason, and what works instead.
    fn texts(self) -> [&'static str; 2] {
        match self {
            Self::Secret => [
                "비밀 값이 들어 있는 파일이라 열거나 바꿀 수 없습니다.",
                "값이 없는 예시 파일(`.env.example`)을 확인하거나 필요한 내용을 사용자에게 물어보세요.",
            ],
            Self::Login => [
                "로그인 정보나 개인 키가 있는 곳이라 열 수 없습니다.",
                "로그인이 필요한 작업은 사용자에게 부탁하세요.",
            ],
            Self::SecretValue => [
                "명령에 실제 키나 비밀번호로 보이는 값이 있습니다. 명령은 작업 기록에 남습니다.",
                "그 값을 빼고 실행하거나, 값이 필요한 작업은 사용자에게 부탁하세요.",
            ],
            Self::QuorumData => [
                "Quorum의 기록과 접속 키는 열 수 없습니다.",
                "필요한 내용은 사용자에게 물어보세요.",
            ],
            Self::QuorumPort => [
                "Quorum이 쓰는 포트라 연결할 수 없습니다.",
                "프로젝트 서버를 다른 포트로 실행하고 그 주소를 쓰세요.",
            ],
            Self::Root => [
                "관리자 권한으로 실행하는 명령입니다.",
                "관리자 권한이 필요 없는 방법을 쓰거나 사용자에게 직접 실행해 달라고 부탁하세요.",
            ],
            Self::Machine => [
                "컴퓨터 전체에 영향을 주는 명령입니다.",
                "작업 폴더 안에서 끝나는 방법을 찾거나 사용자에게 직접 실행해 달라고 부탁하세요.",
            ],
            Self::DeletesOutside => [
                "작업 폴더 전체나 그 밖을 지우는 명령입니다.",
                "작업 폴더 안에서 지울 폴더의 이름을 적으세요.",
            ],
            Self::Downloaded => [
                "내려받은 내용을 확인하지 않고 바로 실행하는 명령입니다.",
                "파일로 저장해 내용을 확인한 뒤 그 파일을 실행하세요.",
            ],
            Self::OpenToAll => [
                "모든 사용자가 파일을 바꿀 수 있게 하는 명령입니다.",
                "필요한 권한만 주세요. 예: `chmod 755`",
            ],
            Self::ForcedPush => [
                "원격 저장소의 기록을 덮어쓰는 푸시입니다.",
                "새 커밋을 더한 뒤 강제 옵션 없이 푸시하세요.",
            ],
            Self::SkipsChecks => [
                "커밋이나 푸시 전에 실행되는 검사를 건너뛰는 명령입니다.",
                "이 옵션을 빼고 실행한 뒤 검사에서 나온 문제를 고치세요.",
            ],
            Self::LosesWork => [
                "커밋하지 않은 작업이 사라지며, 사라진 내용은 되돌릴 수 없습니다.",
                "바꿀 파일만 직접 고치세요. 추적하지 않는 파일의 목록은 `git clean -n`으로 볼 수 있습니다.",
            ],
            Self::GitHubLogin => [
                "GitHub 로그인 정보를 보거나 바꾸는 명령입니다.",
                "연결 상태는 `gh auth status`로 확인하고, 로그인은 사용자에게 부탁하세요.",
            ],
            Self::GitHubWrite => [
                "GitHub에 풀 리퀘스트를 만들거나 워크플로를 실행하는 명령입니다.",
                "`quorum_github` 도구가 있으면 그 도구로 풀 리퀘스트를 만들고, 없으면 사용자에게 부탁하세요.",
            ],
            Self::GitHubRead => [
                "연결된 GitHub 계정으로는 정해진 읽기 명령 하나만 실행합니다.",
                "`gh pr list`처럼 `gh`로 시작하는 읽기 명령만 따로 실행하고, 다른 저장소를 지정하지 마세요.",
            ],
            Self::Publish => [
                "패키지를 공개하는 명령입니다. 공개한 버전은 되돌릴 수 없습니다.",
                "내용은 `npm pack --dry-run`으로 확인하고, 공개는 사용자에게 부탁하세요.",
            ],
            Self::Unreadable => [
                "보이지 않는 문자가 있거나 너무 긴 명령입니다.",
                "명령을 짧게 나누거나 스크립트 파일로 만들어 실행하세요.",
            ],
        }
    }
}

impl Refusal {
    pub(crate) fn text(&self) -> String {
        let [reason, instead] = self.rule.texts();
        match self.part.as_str() {
            "" => format!("{reason} {instead}"),
            part => format!("`{part}`: {reason} {instead}"),
        }
    }
}

/// The sentence beside the error code of a command tool, if one helps.
pub(crate) fn explain(code: &str, tool: &str, args: &Value) -> Option<String> {
    let daemon = match tool {
        "quorum_run_command" => false,
        "quorum_daemon_start" => true,
        _ => return None,
    };
    let otherwise = match code {
        // The rules allow it, so the account of the room stopped it.
        "TERMINAL_BLOCKED" => Rule::GitHubRead.on("").text(),
        "PERMISSION_REQUIRED" | "WORKSPACE_COMMAND_BLOCKED" => {
            "사용자가 거절했거나 이 단계에서 허용하지 않는 명령입니다. 같은 명령을 다시 요청하지 마세요. 확인이 필요하면 `npm test`처럼 옵션이 없는 프로젝트 검사를 실행하고, 이 명령이 꼭 필요하면 결과에 그 이유를 적으세요.".into()
        }
        _ => return None,
    };
    let refused = judge::refusal(args["command"].as_str()?, daemon);
    Some(refused.map_or(otherwise, |refused| refused.text()))
}
