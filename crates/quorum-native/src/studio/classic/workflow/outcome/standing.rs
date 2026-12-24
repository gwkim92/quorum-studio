//! A private copy that goes on takes over the changes of the project first. As
//! long as both changed the same lines nothing can start, so neither the chat
//! nor the card may sound as if the result only had to be merged once more.
use super::*;

const CONFLICT: &str = "WORKTREE_CONFLICT";
const REASON: &str = "그사이 프로젝트에서도 같은 부분이 바뀌어 시작하지 않았습니다.";
// By what is left to do, as the buttons of the card say it.
const WAYS: [&str; 2] = [
    "프로젝트에서 겹친 부분을 되돌리거나 작업 결과와 같게 맞춘 뒤 ‘이어서 진행’을 누르세요.",
    "프로젝트에서 겹친 부분을 되돌리거나 작업 결과와 같게 맞춘 뒤 ‘검토만 다시’를 누르세요.",
];

/// Why steps that are left did not start, with the files that are in the way
/// and what to do about them.
pub(in crate::studio::classic::workflow) fn standing(n: &Value) -> Option<String> {
    if code(n) != CONFLICT || only_landing_left(n) {
        return None;
    }
    let way = WAYS[usize::from(work_finished(n))];
    let text = format!("{REASON} {way}");
    Some(refusal::recorded(&text, CONFLICT, &n["refused"]))
}

/// What the chat says when a run goes on. Whether it can start is not known
/// yet if the last attempt met a conflict.
pub(in crate::studio::classic::workflow) fn announced<'a>(
    earlier: &Value,
    action: &str,
    text: &'a str,
) -> &'a str {
    if code(earlier) != CONFLICT {
        return text;
    }
    match action {
        "accept" | "merge_retry" => text,
        "retry_review" => "프로젝트와 겹치는 부분이 없으면 검토만 다시 진행합니다.",
        _ => "프로젝트와 겹치는 부분이 없으면 남은 작업을 이어서 진행합니다.",
    }
}

/// An earlier result has none of these buttons any more.
pub(super) fn settle(result: &mut Value) {
    let shorter = |text: &str| {
        let way = WAYS.iter().find(|way| text.contains(*way))?;
        Some(json!(text.replace(&format!(" {way}"), "")))
    };
    if let Some(text) = result["detail"].as_str().and_then(shorter) {
        result["detail"] = text;
    }
    for note in result["notes"].as_array_mut().into_iter().flatten() {
        if let Some(text) = note.as_str().and_then(shorter) {
            *note = text;
        }
    }
}
