//! Korean imperative endings used by the native automatic-mode fallback.

// These replies refer to an earlier instruction. By themselves they do
// not authorize a write or approve a pending plan.
pub(super) fn continuation(text: &str) -> bool {
    let compact = text.split_whitespace().collect::<String>().to_lowercase();
    let request = compact.trim_end_matches(['.', '!', '~', '。', '！']);
    let request = [
        "그래",
        "응",
        "네",
        "좋아",
        "그럼",
        "이어서",
        "그대로",
        "마저",
    ]
    .iter()
    .find_map(|s| request.strip_prefix(s))
    .unwrap_or(request);
    matches!(
        request,
        "진행"
            | "계속"
            | "계속진행"
            | "작업진행"
            | "다음단계진행"
            | "진행부탁"
            | "이어서진행"
            | "ㄱㄱ"
            | "goahead"
            | "continue"
            | "proceed"
    )
}

pub(super) fn question_or_negation(normalized: &str) -> bool {
    let text = normalized.trim_end_matches(['.', '!', '~', '。', '！']);
    if text.ends_with(['?', '？']) {
        return true;
    }
    // Chat questions often omit punctuation. Only inspect the final sentence
    // so that "왜 이래? 고쳐줘" still ends in a directive.
    let last = text
        .rsplit(['.', '!', '?', '？', '。', '！'])
        .next()
        .unwrap_or("");
    matches!(last.split_whitespace().rev().nth(1), Some("안" | "못"))
        || last.split_whitespace().any(|word| {
            matches!(
                word,
                "어떻게" | "왜" | "누가" | "언제" | "어디서" | "뭘" | "뭐로"
            )
        })
}

fn strip_one<'a>(text: &'a str, endings: &[&str]) -> &'a str {
    endings
        .iter()
        .find_map(|s| text.strip_suffix(s))
        .unwrap_or(text)
}

fn is_action(text: &str, actions: &[&str]) -> bool {
    actions
        .iter()
        .find_map(|s| text.strip_suffix(s))
        .is_some_and(|prefix| !prefix.ends_with('왜') && !prefix.ends_with("어떻게"))
}

pub(super) fn korean(clean: &str) -> bool {
    let text = clean.trim_end_matches(['.', '!', '~', '。', '！']);
    let verb = strip_one(text, &["주십시오", "주세요", "주라", "줘", "라", "봐"]);
    if is_action(
        verb,
        &[
            "고쳐",
            "바꿔",
            "만들어",
            "끝내",
            "마쳐",
            "돌려",
            "지워",
            "옮겨",
        ],
    ) {
        return true;
    }
    let action = strip_one(verb, &["해", "하세요", "하십시오", "하자", "합시다"]);
    if action == verb {
        return false;
    }
    // "재실행까지 직접해" is a directive because of the requested action.
    // Bare "해" or "직접해" must not promote an arbitrary review to work.
    let action = strip_one(action, &["직접", "마저", "전부", "모두", "다", "좀"]);
    let action = strip_one(action, &["까지", "도", "을", "를"]);
    is_action(
        action,
        &[
            "수정",
            "구현",
            "추가",
            "적용",
            "삭제",
            "리팩터링",
            "리팩토링",
            "완성",
            "진행",
            "해결",
            "개선",
            "변경",
            "반영",
            "마무리",
            "처리",
            "작업",
            "개발",
            "업데이트",
            "병합",
            "머지",
            "빌드",
            "재실행",
            "실행",
            "재시작",
            "재기동",
            "커밋",
            "푸시",
            "배포",
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::super::automatic;

    #[test]
    fn korean_actions_and_compound_requests_are_directives() {
        for text in [
            "그래 해결해",
            "문제들 다해결해서 메인에 병합하고 재실행까지 직접해",
            "문제들 다 해결해서 메인에 병합하고 재실행까지 직접 해 주세요!",
            "@코덱 다 해결해줘",
            "이거 왜 이래? 고쳐 줘",
            "버그를 수정하고 메인에 병합해",
            "병합한 뒤 재실행해 주세요.",
            "수정 후 빌드하고 재시작까지 해줘",
            "테스트까지 마무리해라",
            "계획대로 진행해",
            "A안 적용해",
            "로그인이 안 돼 해결해",
        ] {
            assert_eq!(
                automatic(text, true, false),
                ("work", "directive"),
                "{text}"
            );
            assert_eq!(
                automatic(text, false, false),
                ("discuss", "read-only"),
                "{text}"
            );
        }
    }

    #[test]
    fn action_words_alone_do_not_authorize_work() {
        for text in [
            "해결하지 마",
            "아직 안 해결해",
            "지금은 못 재실행해",
            "이걸 어떻게해결해",
            "읽기 전용으로 실행해",
            "수정하지 말고 원인만 조사해",
            "문제들 다 해결해서 메인에 병합하고 재실행까지 직접해?",
            "이건 어떻게 해결해",
            "왜 직접 재실행해",
            "재실행해도 될까",
            "‘그래 해결해’",
            "「그래 해결해」라고 했어",
            "검토는 직접해",
            "직접 해",
            "검토만 하고 진행해",
            "분석만 해",
            "확인만 하고 재실행해",
            "수정 없이 해결해",
            "그래 해결해서 다행이야",
        ] {
            assert_eq!(automatic(text, true, false).0, "discuss", "{text}");
        }
        for text in ["해결 계획만 작성해", "재실행까지의 계획만 세워줘"] {
            assert_eq!(automatic(text, true, false), ("plan", "plan-cue"), "{text}");
            assert_eq!(
                automatic(text, true, true),
                ("discuss", "read-only"),
                "{text}"
            );
        }
    }
}
