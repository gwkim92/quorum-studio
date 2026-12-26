//! Error codes are static text. The names that belong to one refusal, such as
//! the file that cannot be copied or the room that holds the project, travel
//! beside the code and end up in the same reply.
use crate::Result;
use serde_json::{Value, json};
use std::cell::RefCell;

pub(crate) type Details = Vec<(&'static str, Value)>;
pub(crate) const EXPLANATION: &str = "explanation";

tokio::task_local! {
    static NOTED: RefCell<Vec<(&'static str, &'static str, Value)>>;
}

/// Run one request and return what was noted for the code it failed with.
pub(crate) async fn scope<T>(
    work: impl Future<Output = Result<T>>,
) -> std::result::Result<T, (&'static str, Details)> {
    NOTED
        .scope(RefCell::default(), async {
            work.await.map_err(|code| (code, taken(code)))
        })
        .await
}

/// Run on a task of its own, so that a closed connection cannot cut the work
/// off half-way.
pub(crate) async fn detached<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    let result = tokio::spawn(scope(work)).await.map_err(|_| "STATE")?;
    result.map_err(|(code, details)| {
        for (key, value) in details {
            with(code, key, value);
        }
        code
    })
}

/// What was noted for a code. It goes no further than this.
pub(crate) fn taken(code: &'static str) -> Details {
    let noted = NOTED
        .try_with(|cell| std::mem::take(&mut *cell.borrow_mut()))
        .unwrap_or_default();
    noted
        .into_iter()
        .filter(|(noted, ..)| *noted == code)
        .map(|(_, key, value)| (key, value))
        .collect()
}

/// Outside of a scope this only passes the code on.
pub(crate) fn with(code: &'static str, key: &'static str, value: Value) -> &'static str {
    let _ = NOTED.try_with(|cell| cell.borrow_mut().push((code, key, value)));
    code
}

/// The whole sentence, for a reason that a name alone does not explain.
pub(crate) fn explain(code: &'static str, text: String) -> &'static str {
    with(code, EXPLANATION, json!(text))
}

pub(crate) fn file(code: &'static str, path: &str) -> &'static str {
    files(code, vec![json!({"path":path})])
}

pub(crate) fn files(code: &'static str, rows: Vec<Value>) -> &'static str {
    with(code, "paths", Value::Array(rows))
}

/// What happened and what to do next, for refusals that name something.
pub(crate) fn text(code: &str) -> Option<(u16, &'static str)> {
    Some(match code {
        "UNDO_CONFLICT" => (
            409,
            "이 실행 뒤에 다시 바뀐 파일이 있어 되돌리지 않았습니다. 해당 파일을 빼고 다시 시도하세요.",
        ),
        "UNDO_PARTIAL" => (
            409,
            "되돌리는 중에 문제가 생겨 일부 파일만 바뀌었습니다. 파일 내용을 확인하세요.",
        ),
        "UNDO_GIT_CHANGED" => (
            409,
            "이 실행 뒤에 새 커밋이 생겼습니다. 커밋은 그대로 두고 되돌릴 파일을 골라 주세요.",
        ),
        "UNDO_CHOOSE" => (
            409,
            "에이전트가 바꿨다고 확인된 파일이 없습니다. 되돌릴 파일을 직접 골라 주세요.",
        ),
        "UNDO_NO_RECORD" => (
            409,
            "이 파일의 이전 내용이 남아 있지 않아 되돌릴 수 없습니다. Git 기록을 확인하세요.",
        ),
        "UNDO_IO" => (
            409,
            "저장해 둔 이전 내용을 읽지 못해 되돌리지 않았습니다. 파일은 그대로입니다.",
        ),
        "UNDO_WRITE" => (
            409,
            "파일을 쓰지 못해 되돌리지 않았습니다. 파일은 그대로입니다. 저장 공간과 폴더 권한을 확인한 뒤 다시 시도하세요.",
        ),
        "UNDO_LIMIT" => (
            409,
            "파일이 너무 많거나 커서 이전 내용을 저장하지 못했습니다.",
        ),
        "COMMIT_SECRET" => (
            409,
            "비밀 정보가 들어 있을 수 있는 파일입니다. 내용을 확인한 뒤 다시 선택하세요.",
        ),
        "COMMIT_UNSAFE" => (
            409,
            "다른 위치와 연결된 파일이나 폴더는 커밋할 수 없습니다. 선택에서 빼 주세요.",
        ),
        "COMMIT_CONFIRM" => (
            409,
            "로그인 정보나 개인 설정이 들어 있을 수 있는 파일이 함께 커밋됩니다. 내용을 확인하고 파일을 승인한 뒤 다시 병합하세요.",
        ),
        "BRANCH_CHANGED" => (
            409,
            "그사이 브랜치가 바뀌어 커밋하지 않았습니다. 지금 브랜치를 확인한 뒤 다시 커밋하세요.",
        ),
        "GIT_UNMERGED" => (
            409,
            "병합 충돌이 남아 있는 파일이 있습니다. 충돌을 해결한 뒤 커밋하세요.",
        ),
        "WORKTREE_CONFLICT" => (
            409,
            "그사이 프로젝트에서도 같은 부분이 바뀌어 반영하지 않았습니다. 겹친 내용을 확인한 뒤 다시 반영하세요.",
        ),
        "WORKTREE_CHANGED" => (
            409,
            "반영하는 동안 프로젝트 파일이 계속 바뀌었습니다. 잠시 후 다시 반영하세요.",
        ),
        "WORKTREE_REVIEW_CHANGED" => (
            409,
            "결과가 나온 뒤에 파일이 바뀌어 완료하지 않았습니다. 바뀐 내용을 확인한 뒤 다시 검토하거나 이대로 완료하세요.",
        ),
        "WORKTREE_DIRTY" => (
            409,
            "Git 병합이나 리베이스가 끝나지 않았습니다. 마치거나 취소한 뒤 다시 시도하세요.",
        ),
        "WORKTREE_UNSAFE" => (
            409,
            "작업 사본에서 다룰 수 없는 파일이나 Git 설정이 있습니다.",
        ),
        "WORKTREE_UNAVAILABLE" => (
            409,
            "Git 작업 사본을 만들 수 없습니다. 프로젝트가 Git 저장소이고 커밋이 하나 이상 있는지 확인하세요.",
        ),
        "WORKTREE_FAILED" => (
            409,
            "Git 작업을 마치지 못했습니다. 저장 공간과 폴더 권한을 확인한 뒤 다시 시도하세요.",
        ),
        "WORKTREE_MISSING" => (
            409,
            "작업 사본을 찾을 수 없습니다. 폴더를 옮기거나 지웠는지 확인하세요.",
        ),
        "WORKTREE_UNIQUE" => (
            409,
            "작업 사본에만 있는 파일이 있어 지우지 않았습니다. 필요한 파일을 옮긴 뒤 다시 시도하세요.",
        ),
        "WORKTREE_OVERLAP" => (
            409,
            "저장하지 않은 변경이 합치려는 파일과 겹칩니다. 커밋하거나 되돌린 뒤 다시 시도하세요.",
        ),
        "GIT" => (
            409,
            "Git 저장소나 커밋을 찾지 못했습니다. 프로젝트의 Git 상태를 확인하세요.",
        ),
        "GIT_ROOT_REQUIRED" => (
            409,
            "Git 저장소의 최상위 폴더가 아닙니다. 저장소의 최상위 폴더를 프로젝트로 추가하세요.",
        ),
        "INVALID_AGENTS" => (
            400,
            "요청을 맡을 에이전트가 이 세션에 없거나 모자랍니다. 팀에서 에이전트를 참여시킨 뒤 다시 시도하세요.",
        ),
        "IO" => (
            503,
            "파일을 읽거나 쓰지 못했습니다. 저장 공간과 폴더 권한을 확인하세요.",
        ),
        "PROJECT" => (
            400,
            "프로젝트 폴더가 필요한 작업입니다. 세션 설정에서 폴더를 연결한 뒤 다시 시도하세요.",
        ),
        "PROJECT_MISSING" => (
            409,
            "등록된 프로젝트가 아닙니다. 프로젝트를 다시 선택하세요.",
        ),
        "PROJECT_CLOSED" => (
            409,
            "대화 기록을 읽을 수 있는 프로젝트가 없어 저장하지 않았습니다. 프로젝트 목록에서 기록을 다시 열거나 다른 폴더를 연결하세요.",
        ),
        "INVALID_BACKUP" => (
            409,
            "이 백업을 읽을 수 없습니다. 다른 날짜의 백업을 선택하세요.",
        ),
        "PROJECT_OVERLAP" => (
            409,
            "기존 프로젝트 또는 데이터 폴더와 겹치지 않는 폴더를 선택하세요.",
        ),
        "PROJECT_FOLDER" => (
            409,
            if cfg!(target_os = "macos") {
                "프로젝트 폴더를 찾을 수 없습니다. 이름이나 위치를 바꿨다면 ‘새 세션’에서 그 폴더를 다시 선택하세요."
            } else {
                "프로젝트 폴더를 찾을 수 없습니다. 이름이나 위치를 바꿨다면 터미널의 quorum-native projects 명령으로 다시 지정하세요."
            },
        ),
        "PROJECT_CONSENT" => (
            403,
            "처음 연결하는 폴더입니다. 이 Mac에서 앱을 열고 ‘새 세션’에서 폴더를 직접 선택하세요.",
        ),
        "NEW_FOLDER_PLACE" => (
            409,
            "홈 폴더의 Quorum이라는 항목이 일반 폴더가 아니거나 이름의 대소문자가 다릅니다. 그 항목의 이름을 바꾸거나 다른 폴더를 직접 선택하세요.",
        ),
        "NEW_FOLDER_TAKEN" => (
            409,
            "그사이 같은 이름의 폴더가 생겨 새 폴더를 만들지 않았습니다. 다시 시도하면 다른 번호를 붙여 만듭니다.",
        ),
        "PROJECT_LAST" => (
            409,
            "연결된 프로젝트가 하나뿐이라 제거할 수 없습니다. 다른 프로젝트를 먼저 추가하세요.",
        ),
        "PROJECT_GENERAL" => (
            409,
            "프로젝트 없이 나누는 대화가 저장된 곳이라 제거할 수 없습니다.",
        ),
        "MISSING_STORE" => (
            409,
            "대화 기록 파일을 찾을 수 없습니다. 백업에서 복원하거나 프로젝트를 다시 추가하세요.",
        ),
        "HOST_RUNNING" => (409, "앱이 실행 중입니다. 앱을 끝낸 뒤 다시 실행하세요."),
        "TERMINAL_REQUIRED" => (
            403,
            "처음 연결하는 폴더라 확인이 필요합니다. 터미널에서 직접 실행하세요.",
        ),
        _ => return None,
    })
}

/// The sentence for the user, with the names it is about.
pub(crate) fn sentence(text: &str, details: &Details) -> String {
    let find = |key: &str| details.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
    if let Some(whole) = find(EXPLANATION).and_then(Value::as_str) {
        return whole.to_owned();
    }
    let paths = find("paths").and_then(Value::as_array).map(|r| names(r));
    let setting = find("setting").and_then(Value::as_str);
    if let Some(names) = paths.filter(|names| !names.is_empty()) {
        format!("{text} 해당 파일: {names}")
    } else if let Some(name) = setting {
        format!("{text} 해당 설정: {name}")
    } else {
        text.to_owned()
    }
}

/// The details of a refusal as they are kept with a stored run.
pub(crate) fn record(code: &str, details: Details) -> Value {
    let mut row = json!({"code":code});
    for (key, value) in details {
        row[key] = value;
    }
    row
}

/// The sentence of a stored refusal, as long as it still is the reason.
pub(crate) fn recorded(text: &str, code: &str, row: &Value) -> String {
    let noted = ["paths", "setting", EXPLANATION].map(|key| (key, row[key].clone()));
    if row["code"] == code {
        sentence(text, &noted.into())
    } else {
        text.to_owned()
    }
}

/// "a.js, b.js 외 2개" for rows with a path.
pub(crate) fn names(rows: &[Value]) -> String {
    names_of(rows, 3, 0)
}

/// The same with room for `shown` names. The rows can be a part of `all` files.
pub(crate) fn names_of(rows: &[Value], shown: usize, all: usize) -> String {
    let names: Vec<_> = rows.iter().filter_map(|row| row["path"].as_str()).collect();
    let named = names.len().min(shown);
    let rest = match all.max(names.len()) - named {
        0 => String::new(),
        more => format!(" 외 {more}개"),
    };
    names[..named].join(", ") + &rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_final_code_carries_its_names() {
        let (code, found) = scope(async {
            let _: Result<()> = Err(file("FIRST", "a.js"));
            Err::<(), _>(file("SECOND", "b.js"))
        })
        .await
        .unwrap_err();
        assert_eq!(code, "SECOND");
        assert_eq!(found, [("paths", json!([{"path":"b.js"}]))]);
        assert_eq!(scope(async { Ok(1) }).await, Ok(1));
        assert_eq!(file("OUTSIDE", "c.js"), "OUTSIDE");
    }

    #[tokio::test]
    async fn names_survive_a_task_of_their_own() {
        let result = scope(detached(async { Err::<(), _>(file("CODE", "a.js")) })).await;
        let (code, found) = result.unwrap_err();
        assert_eq!(code, "CODE");
        assert_eq!(
            sentence("바뀌었습니다.", &found),
            "바뀌었습니다. 해당 파일: a.js"
        );
        let many = (0..5).map(|n| json!({"path":format!("{n}.js")})).collect();
        assert_eq!(
            sentence("확인하세요.", &vec![("paths", Value::Array(many))]),
            "확인하세요. 해당 파일: 0.js, 1.js, 2.js 외 2개"
        );
        assert_eq!(sentence("그대로", &Vec::new()), "그대로");
        let row = record("CODE", vec![("setting", json!("filter.example.clean"))]);
        assert_eq!(
            recorded("확인하세요.", "CODE", &row),
            "확인하세요. 해당 설정: filter.example.clean"
        );
        assert_eq!(recorded("확인하세요.", "OTHER", &row), "확인하세요.");
        let row = record("CODE", vec![(EXPLANATION, json!("쓰지 못했습니다."))]);
        assert_eq!(recorded("확인하세요.", "CODE", &row), "쓰지 못했습니다.");
    }
}
