//! One more review on the new state. When others change a file that a check or
//! the reviewer may have read, nothing of the first round counts any more. The
//! second round is the last one.
use super::*;

const SHOWN: usize = 8;

/// The files whose change led to the second round of this review.
pub(super) fn files<'a>(run: &Value, step: &'a Value) -> Option<&'a [Value]> {
    let marker = &step["reviewAgain"];
    (run["id"].is_string() && marker["runId"] == run["id"]).then(|| rows(&marker["files"]))
}

/// Whether this review can still start over.
pub(crate) fn review_can_restart(run: &Value, step: &Value) -> bool {
    run["id"].is_string() && files(run, step).is_none()
}

/// Let the same reviewer start over. Checks that it still owes stay owed.
pub(crate) fn restart_review<'a>(
    run: &mut Value,
    index: usize,
    files: impl IntoIterator<Item = &'a String>,
) {
    let files: Vec<_> = files.into_iter().take(SHOWN).collect();
    let marker = json!({"runId":run["id"],"files":files});
    let step = &mut run["steps"][index];
    if let Some(fields) = step.as_object_mut() {
        for key in ["reviewCorrection", "reportQuestion", "browserProof"] {
            fields.shift_remove(key);
        }
    }
    step["reviewAgain"] = marker;
    step["status"] = json!("waiting");
}

pub(super) fn prompt(run: &Value, step: &Value, prompt: &mut String) {
    let Some(files) = files(run, step) else {
        return;
    };
    prompt.push_str("\n앞선 검토 중에 프로젝트 파일이 바뀌어 지금 파일로 처음부터 다시 검토합니다. 앞선 검토의 판정과 verificationId는 쓰지 마세요.");
    if !files.is_empty() {
        prompt.push_str(&format!(
            " 바뀐 파일은 참고 자료입니다. 이번 작업의 결과나 검사 기준에 영향을 주는지 함께 확인하세요.\n{}",
            json!(files)
        ));
    }
}
