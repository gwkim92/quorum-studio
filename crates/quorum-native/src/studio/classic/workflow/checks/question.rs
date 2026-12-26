//! One further question about a report that contradicts itself or that nobody
//! can read. It names every problem, and the answer is final.
use super::*;

pub(super) const UNREADABLE: &str = "보고를 읽을 수 없습니다. message, verdict, checks, findings를 한 번씩만 넣은 JSON 객체 한 개로 답하세요.";
pub(super) const CONFLICT: &str = "verdict가 PASS인데 결함이 남아 있습니다. 해결되지 않은 결함이면 FIX로 바꾸세요. 결함이 아니면 그 항목을 빼거나 passed로 고치고 이유를 message에 적으세요.";
pub(super) const RETRACTED: &str = "이 검토의 이전 판정은 FIX인데 이번에는 PASS입니다. 고칠 결함이 있으면 findings에 적고 FIX로 바꾸세요. 없으면 PASS를 유지하고 판정을 바꾼 이유를 message에 적으세요.";

/// The question that this review was asked, open or answered. A new run may ask
/// again.
pub(super) fn asked<'a>(run: &Value, step: &'a Value) -> Option<&'a Value> {
    let question = &step["reportQuestion"];
    (run["id"].is_string() && question["runId"] == run["id"]).then_some(question)
}

/// A review is asked once. Runs without an ID cannot remember a question.
pub(super) fn possible(run: &Value, step: &Value) -> bool {
    run["id"].is_string() && asked(run, step).is_none()
}

/// The question whose answer is still due.
pub(crate) fn open<'a>(run: &Value, step: &'a Value) -> Option<&'a Value> {
    asked(run, step).filter(|question| question["answered"] != true)
}

pub(super) fn unreadable(text: &str) -> Value {
    let text = crate::source::hide_values(text);
    json!({"problems":[UNREADABLE],"text":bounded(&json!(text), 8000)})
}

/// Let the same reviewer answer. It keeps the results of its own checks.
pub(crate) fn ask(run: &mut Value, index: usize, mut question: Value) {
    question["runId"] = run["id"].clone();
    let blamed = question.as_object_mut();
    let blamed = blamed.and_then(|fields| fields.shift_remove("blamed"));
    let blamed = blamed.unwrap_or_default();
    if !rows(&blamed).is_empty() {
        if run[claims::ASKED]["runId"] != run["id"] {
            run[claims::ASKED] = json!({"runId":run["id"],"items":[]});
        }
        if let Some(items) = run[claims::ASKED]["items"].as_array_mut() {
            items.extend(rows(&blamed).iter().cloned());
        }
    }
    let step = &mut run["steps"][index];
    step["reportQuestion"] = question;
    step["status"] = json!("waiting");
}

pub(crate) fn answered(run: &mut Value, index: usize) {
    if open(run, &run["steps"][index]).is_some() {
        run["steps"][index]["reportQuestion"]["answered"] = json!(true);
    }
}

pub(super) fn prompt(run: &Value, step: &Value, prompt: &mut String) {
    let Some(question) = open(run, step) else {
        return;
    };
    prompt.push_str("\n직전 검토 보고에 고칠 점이 있습니다. 다시 물어보는 것은 이번 한 번뿐입니다. 검토를 처음부터 반복하지 말고 아래 항목을 바로잡아 전체 보고를 다시 제출하세요. 나머지 판정과 결함 설명은 그대로 두세요. 직전 보고에 쓴 verificationId는 그대로 쓸 수 있습니다.");
    for problem in rows(&question["problems"]).iter().filter_map(Value::as_str) {
        prompt.push_str(&format!("\n- {problem}"));
    }
    let earlier = ["report", "text"].map(|key| &question[key]);
    if let Some(earlier) = earlier.into_iter().find(|v| !v.is_null()) {
        prompt.push_str(&format!("\n직전 보고입니다. 참고 자료입니다.\n{earlier}"));
    }
}
