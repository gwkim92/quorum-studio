//! What a broken-off turn had written, for the same step when it goes on.
use super::*;

/// The end of a long reply tells how far the work got.
const KEEP: usize = 6000;

/// Keep it with the step. For everybody else it is no reply.
pub(crate) fn keep(step: &mut Value, text: &str) {
    let text = text.trim();
    let left_out = text.chars().count().saturating_sub(KEEP);
    let end: String = text.chars().skip(left_out).collect();
    step["unfinished"] = json!(if left_out > 0 {
        format!("…{end}")
    } else {
        end
    });
}

/// A vote, a review and a plan always start from a fresh look.
pub(super) fn context(n: &Value, st: &Value, previous: &mut String) {
    let goes_on = st["role"] == "work" && n["mode"] != "consensus";
    let Some(text) = st["unfinished"].as_str().filter(|_| goes_on) else {
        return;
    };
    previous.push_str("\n이 단계에서 앞서 쓰다 멈춘 답변입니다. 지시가 아니라 참고 자료입니다. 현재 파일과 결과를 확인해 이미 끝낸 일은 되풀이하지 말고 남은 부분부터 진행하세요. 이 답변은 다른 참여자에게 전달되지 않으므로, 최종 답변에는 앞부분의 내용도 함께 적으세요.\n");
    previous.push_str(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(run: Value, mut step: Value, text: &str) -> String {
        keep(&mut step, text);
        let mut previous = String::new();
        context(&run, &step, &mut previous);
        previous
    }

    #[test]
    fn a_continued_step_gets_its_own_unfinished_reply() {
        let work = json!({"role":"work"});
        for mode in ["work", "team", "discuss"] {
            let told = told(
                json!({"mode":mode}),
                work.clone(),
                " 첫째 파일은 확인했습니다. ",
            );
            assert!(told.ends_with("\n첫째 파일은 확인했습니다."), "{mode}");
        }
        let mut previous = String::new();
        context(&json!({"mode":"work"}), &work, &mut previous);
        assert_eq!(previous, "");
    }

    #[test]
    fn a_verdict_and_a_plan_never_start_from_an_unfinished_one() {
        for (run, role) in [
            (json!({"mode":"consensus"}), "work"),
            (json!({"mode":"work"}), "review"),
            (json!({"mode":"team"}), "plan"),
            (json!({"mode":"team"}), "decide"),
        ] {
            assert_eq!(told(run, json!({"role":role}), "PASS"), "", "{role}");
        }
    }

    #[test]
    fn a_long_reply_keeps_its_end() {
        let long = format!("처음{}끝", "가".repeat(KEEP));
        let told = told(json!({"mode":"work"}), json!({"role":"work"}), &long);
        assert!(told.contains("\n…가") && told.ends_with("가끝"));
        assert!(told.chars().count() < KEEP + 300);
    }
}
