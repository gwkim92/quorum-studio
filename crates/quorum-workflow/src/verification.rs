//! Evidence, assignment and retry policy. The host parses localized text and
//! runs approved commands; no command, output or prompt crosses this boundary.
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Candidates {
    enabled: Vec<String>,
    excluded: Vec<String>,
    coordinator: String,
}

pub(crate) fn choose(input: Value, review: bool) -> Result<Value, &'static str> {
    let c: Candidates = serde_json::from_value(input).map_err(|_| "invalid candidates")?;
    let mut enabled = Vec::new();
    for id in &c.enabled {
        if !id.is_empty() && !enabled.contains(&id) {
            enabled.push(id);
        }
    }
    if review && enabled.len() < 2 {
        return Ok(Value::Null);
    }
    let mut eligible = enabled
        .iter()
        .copied()
        .filter(|id| !c.excluded.contains(id));
    if eligible.clone().any(|id| id == &c.coordinator) {
        return Ok(json!(c.coordinator));
    }
    if let Some(first) = eligible.next() {
        return Ok(json!(first));
    }
    // When every reviewer contributed, avoid the final writer. An escalation,
    // in contrast, must never select a failed agent.
    if review {
        return Ok(json!(
            enabled
                .iter()
                .copied()
                .find(|id| Some(*id) != c.excluded.last())
        ));
    }
    Ok(Value::Null)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evidence {
    explicit: bool,
    verdict: String,
    markers: usize,
    evidence_length: usize,
    generic: bool,
    contradicted: bool,
}

pub(crate) fn pass(input: Value) -> Result<Value, &'static str> {
    let e: Evidence = serde_json::from_value(input).map_err(|_| "invalid verification evidence")?;
    Ok(json!(
        e.explicit
            && e.verdict == "PASS"
            && e.markers == 1
            && e.evidence_length >= 4
            && !e.generic
            && !e.contradicted
    ))
}

#[allow(dead_code)]
mod evidence {
    pub(crate) fn valid_pass_evidence(raw: &str) -> bool {
        valid_evidence(raw, false)
    }

    /// Call only after the host has verified that every skipped test was rerun and passed.
    pub(crate) fn valid_rechecked_evidence(raw: &str) -> bool {
        valid_evidence(raw, true)
    }

    fn valid_evidence(raw: &str, skips_rechecked: bool) -> bool {
        if contains_unquoted_marker(raw) {
            return false;
        }
        let text = normalize_evidence(raw);
        let alnum: String = text.chars().filter(|c| c.is_alphanumeric()).collect();
        if alnum.chars().count() < 4 || is_generic_only(&alnum) {
            return false;
        }
        let stripped = strip_zero_phrases(&text);
        !stripped
            .lines()
            .any(|line| line_contradicts_pass(line, skips_rechecked))
    }

    fn contains_unquoted_marker(text: &str) -> bool {
        let mut fence: Option<(char, usize)> = None;
        for line in text.lines() {
            let trimmed = line.trim_start();
            if let Some((marker, width)) = fence {
                let count = trimmed.chars().take_while(|&c| c == marker).count();
                if count >= width && trimmed[count..].trim().is_empty() {
                    fence = None;
                }
                continue;
            }
            if trimmed.starts_with('>') || line.starts_with("    ") || line.starts_with('\t') {
                continue;
            }
            if let Some(marker @ ('`' | '~')) = trimmed.chars().next() {
                let width = trimmed.chars().take_while(|&c| c == marker).count();
                if width >= 3 && (marker == '~' || !trimmed[width..].contains('`')) {
                    fence = Some((marker, width));
                    continue;
                }
                if marker == '`' {
                    continue;
                }
            }
            let tag = trimmed
                .trim_end()
                .trim_matches(['*', '_'])
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(['*', '_']);
            if matches!(
                tag.to_ascii_uppercase().as_str(),
                "HABLYU_RESULT" | "VERIFY_VERDICT" | "REVIEW_VERDICT" | "SHIP_VERDICT"
            ) {
                return true;
            }
        }
        false
    }

    fn normalize_evidence(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        let mut pending_space = false;
        for ch in raw.chars() {
            if matches!(ch, '`' | '*' | '_' | '#') {
                continue;
            }
            if ch == '\n' {
                pending_space = false;
                out.push('\n');
            } else if ch.is_whitespace() {
                pending_space = true;
            } else {
                if pending_space {
                    out.push(' ');
                    pending_space = false;
                }
                out.push(ch);
            }
        }
        out
    }

    fn is_generic_only(alnum: &str) -> bool {
        if alnum.is_empty() {
            return false;
        }
        const TOKENS: &[&str] = &[
            "작업",
            "완료",
            "확인",
            "검증",
            "검사",
            "테스트",
            "성공",
            "통과",
            "정상",
            "했습니다만",
            "했습니다",
            "되었습니다",
            "모두",
            "을",
            "를",
            "all",
            "tests",
            "test",
            "checks",
            "check",
            "done",
            "ok",
            "passed",
            "pass",
            "verified",
            "successfully",
            "successful",
            "success",
        ];
        let lower: String = alnum.chars().map(|c| c.to_ascii_lowercase()).collect();
        let bytes = lower.as_bytes();
        let mut dp = vec![false; bytes.len() + 1];
        dp[0] = true;
        for i in 0..bytes.len() {
            if !dp[i] || !lower.is_char_boundary(i) {
                continue;
            }
            let rest = &lower[i..];
            for tok in TOKENS {
                if rest.starts_with(tok) {
                    dp[i + tok.len()] = true;
                }
            }
        }
        dp[bytes.len()]
    }

    fn is_word_char(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b == b'_'
    }

    fn is_word_start(s: &str, idx: usize) -> bool {
        idx == 0 || !is_word_char(s.as_bytes()[idx - 1])
    }

    fn is_word_end(s: &str, idx: usize) -> bool {
        idx == s.len() || !is_word_char(s.as_bytes()[idx])
    }

    fn skip_spaces(s: &str, mut idx: usize) -> usize {
        while idx < s.len() && s.as_bytes()[idx] == b' ' {
            idx += 1;
        }
        idx
    }

    fn strip_zero_phrases(text: &str) -> String {
        let lower: String = text.chars().map(|c| c.to_ascii_lowercase()).collect();
        let mut cuts: Vec<(usize, usize)> = Vec::new();

        for (i, _) in lower.char_indices() {
            let rest = &lower[i..];
            // Korean: (실패|오류|에러|생략|건너뜀|스킵) *[:=]? *(0(?!\d)|없)
            for kw in ["실패", "오류", "에러", "생략", "건너뜀", "스킵"] {
                if rest.starts_with(kw) {
                    let mut pos = skip_spaces(&lower, i + kw.len());
                    if lower[pos..].starts_with(':') || lower[pos..].starts_with('=') {
                        pos = skip_spaces(&lower, pos + 1);
                    }
                    if lower[pos..].starts_with('0')
                        && !lower
                            .as_bytes()
                            .get(pos + 1)
                            .is_some_and(u8::is_ascii_digit)
                    {
                        cuts.push((i, pos + 1));
                    } else if lower[pos..].starts_with("없") {
                        cuts.push((i, pos + "없".len()));
                    }
                }
            }
            // Korean: (?<!\d)0 *(?:건|개)? *(?:실패|오류|에러|생략|건너뜀|스킵)
            if rest.starts_with('0') && (i == 0 || !lower.as_bytes()[i - 1].is_ascii_digit()) {
                let mut pos = skip_spaces(&lower, i + 1);
                for unit in ["건", "개"] {
                    if lower[pos..].starts_with(unit) {
                        pos = skip_spaces(&lower, pos + unit.len());
                        break;
                    }
                }
                for kw in ["실패", "오류", "에러", "생략", "건너뜀", "스킵"] {
                    if lower[pos..].starts_with(kw) {
                        cuts.push((i, pos + kw.len()));
                    }
                }
            }
            // English: \b(fail|failed|failure|failures|error|errors|skipped) *[:=]? *0\b
            if is_word_start(&lower, i) {
                for kw in [
                    "failures", "failure", "failed", "fail", "errors", "error", "skipped",
                ] {
                    if rest.starts_with(kw) && is_word_end(&lower, i + kw.len()) {
                        let mut pos = skip_spaces(&lower, i + kw.len());
                        if matches!(lower.as_bytes().get(pos), Some(b':' | b'=')) {
                            pos = skip_spaces(&lower, pos + 1);
                        }
                        if lower.as_bytes().get(pos) == Some(&b'0') && is_word_end(&lower, pos + 1)
                        {
                            cuts.push((i, pos + 1));
                        }
                        break;
                    }
                }
                // English: \b(0|no|zero) (fail|failed|failure|failures|error|errors|skipped)\b
                for prefix in ["zero", "no", "0"] {
                    if rest.starts_with(prefix) && is_word_end(&lower, i + prefix.len()) {
                        let pos = skip_spaces(&lower, i + prefix.len());
                        if pos > i + prefix.len() {
                            for kw in [
                                "failures", "failure", "failed", "fail", "errors", "error",
                                "skipped",
                            ] {
                                if lower[pos..].starts_with(kw)
                                    && is_word_end(&lower, pos + kw.len())
                                {
                                    cuts.push((i, pos + kw.len()));
                                    break;
                                }
                            }
                        }
                        break;
                    }
                }
            }
        }

        if cuts.is_empty() {
            return lower;
        }
        cuts.sort_unstable();
        let mut out = String::with_capacity(lower.len());
        let mut cursor = 0;
        for (start, end) in cuts {
            if start < cursor {
                if end > cursor {
                    cursor = end;
                }
                continue;
            }
            out.push_str(&lower[cursor..start]);
            out.push(' ');
            cursor = end;
        }
        out.push_str(&lower[cursor..]);
        out
    }

    fn is_nonzero_digit(b: Option<&u8>) -> bool {
        matches!(b, Some(b'1'..=b'9'))
    }

    fn line_contradicts_pass(line: &str, skips_rechecked: bool) -> bool {
        let ignore_skip = |token: &str| {
            skips_rechecked
                && matches!(
                    token,
                    "skipped" | "생략" | "건너뜀" | "스킵" | "건너뛰" | "건너뛴"
                )
        };
        for (i, _) in line.char_indices() {
            let rest = &line[i..];

            // 1. Korean non-execution / skip / inability
            for subj in ["테스트", "검증", "검사", "빌드", "실행", "확인"] {
                if rest.starts_with(subj) {
                    let mut pos = i + subj.len();
                    for particle in ["를", "을", "은", "는", "이", "가"] {
                        if line[pos..].starts_with(particle) {
                            pos += particle.len();
                            break;
                        }
                    }
                    pos = skip_spaces(line, pos);
                    for mid in ["실행", "수행", "통과"] {
                        if line[pos..].starts_with(mid) {
                            pos = skip_spaces(line, pos + mid.len());
                            break;
                        }
                    }
                    for neg in [
                        "하지 못",
                        "하지 않",
                        "되지 못",
                        "되지 않",
                        "못 함",
                        "못 했",
                        "못함",
                        "못했",
                        "안 함",
                        "안 했",
                        "안함",
                        "안했",
                        "불가",
                        "차단됨",
                        "차단되",
                        "할 수 없",
                        "할수없",
                        "건너뛰",
                        "건너뛴",
                    ] {
                        if line[pos..].starts_with(neg) && !ignore_skip(neg) {
                            return true;
                        }
                    }
                }
            }

            // 2. Korean failure / unverified / skipped tokens & 오류/에러 N
            for kw in [
                "실패",
                "생략",
                "건너뜀",
                "미실행",
                "미검증",
                "미수행",
                "스킵",
            ] {
                if rest.starts_with(kw) && !ignore_skip(kw) {
                    let after = &line[i + kw.len()..];
                    if ["하", "했", "됨", "함", "입니다"]
                        .iter()
                        .any(|s| after.starts_with(s))
                    {
                        return true;
                    }
                    let trimmed = after.trim_start_matches(' ');
                    if trimmed.is_empty()
                        || trimmed
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_digit() || ".,:;!()".contains(c))
                    {
                        return true;
                    }
                }
            }
            for kw in ["오류", "에러"] {
                if rest.starts_with(kw) {
                    let mut pos = skip_spaces(line, i + kw.len());
                    if matches!(line.as_bytes().get(pos), Some(b':' | b'=')) {
                        pos = skip_spaces(line, pos + 1);
                    }
                    if is_nonzero_digit(line.as_bytes().get(pos)) {
                        return true;
                    }
                }
            }

            // 3-6. English & exit codes
            if is_word_start(line, i) {
                // 3. \b(fail|failed|failure|failures|skipped|unverified|untested)\b followed by end/punct/digit/to/tests/checks/build/validation
                for kw in [
                    "failures",
                    "failure",
                    "failed",
                    "fail",
                    "skipped",
                    "unverified",
                    "untested",
                ] {
                    if rest.starts_with(kw) && is_word_end(line, i + kw.len()) && !ignore_skip(kw) {
                        let after = line[i + kw.len()..].trim_start_matches(' ');
                        if after.is_empty()
                            || after
                                .chars()
                                .next()
                                .is_some_and(|c| c.is_ascii_digit() || ".,:;!()".contains(c))
                            || after.starts_with("to ")
                            || ["tests", "test", "checks", "check", "build", "validation"]
                                .iter()
                                .any(|w| after.starts_with(w) && is_word_end(after, w.len()))
                        {
                            return true;
                        }
                        break;
                    }
                }

                // 4a. \b(tests?|checks?|build|verification|validation|lint|[1-9]\d*) (failed|skipped|errors?)\b
                let matched_head_len = [
                    "verification",
                    "validation",
                    "checks",
                    "check",
                    "tests",
                    "test",
                    "build",
                    "lint",
                ]
                .iter()
                .find(|w| rest.starts_with(**w) && is_word_end(line, i + w.len()))
                .map(|w| w.len())
                .or_else(|| {
                    if is_nonzero_digit(line.as_bytes().get(i)) {
                        let len = rest.bytes().take_while(u8::is_ascii_digit).count();
                        is_word_end(line, i + len).then_some(len)
                    } else {
                        None
                    }
                });
                if let Some(len) = matched_head_len {
                    let mut pos = skip_spaces(line, i + len);
                    if matches!(line.as_bytes().get(pos), Some(b':' | b'=')) {
                        pos = skip_spaces(line, pos + 1);
                    }
                    if pos > i + len {
                        for verb in ["failed", "skipped", "errors", "error"] {
                            if line[pos..].starts_with(verb)
                                && is_word_end(line, pos + verb.len())
                                && !ignore_skip(verb)
                            {
                                return true;
                            }
                        }
                    }
                }

                // 4b. \berrors? *[:=]? *[1-9]
                for kw in ["errors", "error"] {
                    if rest.starts_with(kw) && is_word_end(line, i + kw.len()) {
                        let mut pos = skip_spaces(line, i + kw.len());
                        if matches!(line.as_bytes().get(pos), Some(b':' | b'=')) {
                            pos = skip_spaces(line, pos + 1);
                        }
                        if is_nonzero_digit(line.as_bytes().get(pos)) {
                            return true;
                        }
                        break;
                    }
                }

                // 5. not (run|executed|verified|tested|checked|pass|passed) and (couldn't|can't|didn't|unable to|cannot) (run|verify|test|check)
                if rest.starts_with("not") && is_word_end(line, i + 3) {
                    let pos = skip_spaces(line, i + 3);
                    if pos > i + 3 {
                        for verb in [
                            "run", "executed", "verified", "tested", "checked", "passed", "pass",
                        ] {
                            if line[pos..].starts_with(verb) && is_word_end(line, pos + verb.len())
                            {
                                return true;
                            }
                        }
                    }
                }
                for neg in [
                    "couldn't",
                    "couldn’t",
                    "can't",
                    "can’t",
                    "didn't",
                    "didn’t",
                    "unable to",
                    "cannot",
                ] {
                    if rest.starts_with(neg) && is_word_end(line, i + neg.len()) {
                        let pos = skip_spaces(line, i + neg.len());
                        if pos > i + neg.len() {
                            for verb in ["run", "verify", "test", "check"] {
                                if line[pos..].starts_with(verb)
                                    && is_word_end(line, pos + verb.len())
                                {
                                    return true;
                                }
                            }
                        }
                        break;
                    }
                }

                // 6a. English exit code: \bexit(ed with)?( code| status)? *[:=]? *-?[1-9]
                if rest.starts_with("exit") {
                    let mut pos = i + 4;
                    if line[pos..].starts_with("ed with") {
                        pos += "ed with".len();
                    }
                    if is_word_end(line, pos) {
                        if line[pos..].starts_with(" code") && is_word_end(line, pos + 5) {
                            pos += 5;
                        } else if line[pos..].starts_with(" status") && is_word_end(line, pos + 7) {
                            pos += 7;
                        }
                        pos = skip_spaces(line, pos);
                        if matches!(line.as_bytes().get(pos), Some(b':' | b'=')) {
                            pos = skip_spaces(line, pos + 1);
                        }
                        if line.as_bytes().get(pos) == Some(&b'-') {
                            pos += 1;
                        }
                        if is_nonzero_digit(line.as_bytes().get(pos)) {
                            return true;
                        }
                    }
                }
            }

            // 6b. Korean exit code: 종료 *코드 *[:=]? *-?[1-9]
            if rest.starts_with("종료") {
                let mut pos = skip_spaces(line, i + "종료".len());
                if line[pos..].starts_with("코드") {
                    pos = skip_spaces(line, pos + "코드".len());
                    if matches!(line.as_bytes().get(pos), Some(b':' | b'=')) {
                        pos = skip_spaces(line, pos + 1);
                    }
                    if line.as_bytes().get(pos) == Some(&b'-') {
                        pos += 1;
                    }
                    if is_nonzero_digit(line.as_bytes().get(pos)) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

#[allow(unused_imports)]
pub(crate) use evidence::{valid_pass_evidence, valid_rechecked_evidence};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attempt {
    ok: bool,
    aborted: bool,
    attempt: u32,
    max_fix_attempts: u32,
    can_fix: bool,
}

pub(crate) fn retry(input: Value) -> Result<Value, &'static str> {
    let a: Attempt = serde_json::from_value(input).map_err(|_| "invalid verification attempt")?;
    Ok(json!(
        !a.ok && !a.aborted && a.can_fix && (1..=a.max_fix_attempts).contains(&a.attempt)
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Gate {
    statuses: Vec<String>,
    command: bool,
    requires_command: bool,
    has_outputs: bool,
    has_gate: bool,
}

pub(crate) fn gate(input: Value) -> Result<Value, &'static str> {
    let g: Gate = serde_json::from_value(input).map_err(|_| "invalid verification gate")?;
    let decision = if g.statuses.iter().any(|s| s != "done") {
        "wait"
    } else if g.has_gate && !g.command && (g.requires_command || !g.has_outputs) {
        "missing"
    } else {
        "ready"
    };
    Ok(json!(decision))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_review_and_escalation_have_different_fallbacks() {
        let all = json!({"enabled":["x","x","y"],"excluded":["x","y"],"coordinator":"y"});
        assert_eq!(choose(all.clone(), true).unwrap(), "x");
        assert!(choose(all, false).unwrap().is_null());
    }

    #[test]
    fn missing_or_conflicting_evidence_is_not_a_pass() {
        let evidence = json!({"explicit":true,"verdict":"PASS","markers":1,"evidenceLength":4,
            "generic":false,"contradicted":false});
        assert_eq!(pass(evidence.clone()).unwrap(), true);
        for (key, bad) in [
            ("explicit", json!(false)),
            ("verdict", json!("FIX")),
            ("markers", json!(2)),
            ("evidenceLength", json!(3)),
            ("generic", json!(true)),
            ("contradicted", json!(true)),
        ] {
            let mut changed = evidence.clone();
            changed[key] = bad;
            assert_eq!(pass(changed).unwrap(), false);
        }
    }

    #[test]
    fn retries_are_bounded_and_respect_cancellation() {
        for (attempt, aborted, allowed) in [
            (1, false, true),
            (2, false, true),
            (3, false, false),
            (1, true, false),
        ] {
            let state = json!({"ok":false,"aborted":aborted,"attempt":attempt,"maxFixAttempts":2,"canFix":true});
            assert_eq!(retry(state).unwrap(), allowed);
        }
    }

    #[test]
    fn output_checks_cannot_replace_a_required_command() {
        let mut request = json!({"statuses":["done","blocked"],"command":false,
            "hasGate":true,"requiresCommand":true,"hasOutputs":true});
        assert_eq!(gate(request.clone()).unwrap(), "wait");
        request["statuses"][1] = json!("done");
        assert_eq!(gate(request.clone()).unwrap(), "missing");
        request["requiresCommand"] = json!(false);
        assert_eq!(gate(request).unwrap(), "ready");
    }

    #[test]
    fn rechecked_evidence_only_relaxes_skip_contradictions() {
        for report in [
            "node --test tests/sample.test.mjs: 1 skipped initially; 2 tests passed separately",
            "Skipped tests: sample; rerun passed",
            "테스트를 건너뛰었습니다. 별도 실행 2개 통과",
            "처음에 테스트를 건너뛴 뒤 2개 통과",
            "테스트 1개 생략, 별도 실행 2개 통과",
            "테스트 1개 건너뜀, 별도 실행 2개 통과",
            "테스트 1개 스킵, 별도 실행 2개 통과",
        ] {
            assert!(!valid_pass_evidence(report), "{report}");
            assert!(valid_rechecked_evidence(report), "{report}");
        }
        for denial in [
            "1 failed",
            "errors: 1",
            "tests not run",
            "exit status: 2",
            "검증 미실행",
            "빌드 실패",
            "오류 1건",
            "종료 코드 1",
            "VERIFY_VERDICT PASS",
        ] {
            let report = format!("npm test: 1 skipped, 2 passed separately\n{denial}");
            assert!(!valid_rechecked_evidence(&report), "{report}");
        }
    }

    #[test]
    fn evidence_fixtures_match_shared_pass_policy() {
        let cases: Value = serde_json::from_str(include_str!(
            "../../../test/fixtures/verification-evidence.json"
        ))
        .unwrap();
        for text in cases["unsupported"].as_array().unwrap() {
            let s = text.as_str().unwrap();
            assert!(!valid_pass_evidence(s), "unsupported passed: {s:?}");
            assert!(!valid_rechecked_evidence(s), "unsupported passed: {s:?}");
        }
        for text in cases["contradicted"].as_array().unwrap() {
            let s = text.as_str().unwrap();
            assert!(!valid_pass_evidence(s), "contradicted passed: {s:?}");
        }
        for text in cases["supported"].as_array().unwrap() {
            let s = text.as_str().unwrap();
            assert!(valid_pass_evidence(s), "supported rejected: {s:?}");
            assert!(valid_rechecked_evidence(s), "supported rejected: {s:?}");
        }
        assert!(!valid_pass_evidence("a"));
        assert!(!valid_pass_evidence("ok"));
        assert!(valid_pass_evidence(
            "verdict.rs:61 확인:\n`VERIFY_VERDICT` 제거 확인"
        ));
        assert!(!valid_pass_evidence("확인했습니다.\nVERIFY_VERDICT PASS"));
    }
}
