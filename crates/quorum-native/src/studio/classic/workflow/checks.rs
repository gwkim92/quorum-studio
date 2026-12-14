use super::*;
use tokio::sync::watch;

// As with session.rs, share the pure policy without linking the Node-API wrapper.
#[allow(dead_code)]
#[path = "../../../../../quorum-workflow/src/verification.rs"]
mod verification;

#[cfg(test)]
mod evidence_tests;

// Read the hook manifest once, before any model is allowed to change it.
// A retry reuses the frozen list and rechecks the grant at invocation.
pub(crate) async fn project_hooks(project: &Path) -> Value {
    let root = project.to_owned();
    super::super::project_read(move || {
        let raw = rooms::read_entry(&root, ".quorum/hooks.json")
            .filter(|s| s.len() <= 16 * 1024)
            .ok_or(INVALID)?;
        let d: Value = serde_json::from_str(&raw).map_err(|_| INVALID)?;
        let mut out = json!({});
        for event in ["postEdit", "preVerify", "postRun"] {
            let commands: Vec<_> = rows(&d[event])
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 300)
                .take(3)
                .collect();
            out[event] = json!(commands);
        }
        Ok(out)
    })
    .await
    .unwrap_or_else(|_| json!({}))
}

fn hook_grant(shared: &Shared, id: &str, n: &Value, cmd: &str) -> bool {
    let Ok(s) = shared.lock() else { return false };
    let Some(room) = rows(&s.data["rooms"]).iter().find(|room| room["id"] == id) else {
        return false;
    };
    let live = &room["nativeRun"];
    if !s.edits
        || s.fault
        || s.remote_room(room)
        || live["batch"] != n["batch"]
        || live["id"] != n["id"]
        || live["status"] != "running"
        || live["stopping"] == true
    {
        return false;
    }
    let grant = current_access(room, live, &s.project);
    (n["verifyCommand"] == cmd && rooms::verification(room) == cmd)
        || grant == n["nativeAccess"]
            && ["allowTestShell", "fullAccess"].iter().any(|key| {
                grant[*key] == true
                    && (!n["retryScope"].is_object() || n["retryScope"]["prior"][*key] == true)
            })
}

pub(crate) async fn hooks(
    shared: &Shared,
    id: &str,
    n: &Value,
    project: &Path,
    event: &str,
    rx: &watch::Receiver<bool>,
) -> Result<Vec<Value>> {
    if !matches!(event, "postEdit" | "preVerify" | "postRun")
        || n["write"] != true
        || n["classic"] != true
        || n["demo"] == true
        || n["automationId"].is_string()
        || n["remote"] == true
        || n["followupId"].is_string()
        || n["computerUse"] == true
        || n["selectedWorktree"].is_string()
        || n["mailId"].is_string()
        || n["mailCall"].is_object()
    {
        return Ok(vec![]);
    }
    let mut lines = Vec::new();
    for cmd in rows(&n["projectHooks"][event])
        .iter()
        .filter_map(Value::as_str)
        .take(3)
    {
        if *rx.borrow() {
            return Err("STOPPED");
        }
        if cmd.is_empty()
            || cmd.encode_utf16().count() > 300
            || cmd.chars().any(char::is_control)
            || rooms::contains_credential(cmd)
        {
            lines.push("건너뜀 · 잘못된 형식이거나 인증 정보가 포함된 명령입니다.".to_owned());
        } else if !verification_command(cmd) {
            lines.push(format!("건너뜀 · {cmd} · 허용된 검증 명령이 아닙니다."));
        } else if !hook_grant(shared, id, n, cmd) {
            lines.push(format!(
                "건너뜀 · {cmd} · 현재 프로젝트에서 승인되지 않았습니다."
            ));
        } else {
            let verdict = match timed_check(project, cmd, rx.clone(), 60).await {
                Ok(v) if v["ok"] == true => "통과".to_owned(),
                Ok(v) => format!("실패 (종료 코드 {})", v["exitCode"].as_i64().unwrap_or(1)),
                Err("STOPPED") => return Err("STOPPED"),
                Err(e) => format!("실행 실패 ({e})"),
            };
            lines.push(format!("{verdict} · {cmd}"));
        }
    }
    if lines.is_empty() {
        return Ok(vec![]);
    }
    let mut row = message(
        "system",
        &format!("프로젝트 {event} 훅 실행\n{}", lines.join("\n")),
    );
    row["runId"] = n["id"].clone();
    Ok(vec![row])
}

mod review;
pub(crate) use review::review_diff;

pub(crate) fn quality_repair(n: &mut Value, index: usize) -> Result<bool> {
    let count = n["qualityRepairs"].as_u64().unwrap_or_default();
    let max = if n["mode"] == "ship" { 1 } else { 2 };
    if count >= max
        || n["computerUse"] == true
        || n["write"] != true
        || n["remote"] == true
        || n["automationId"].is_string()
        || n["followupId"].is_string()
    {
        return Ok(false);
    }
    let Some(writer) = rows(&n["steps"])
        .iter()
        .rev()
        .find(|s| s["role"] == "work" && s["write"] == true && s["status"] == "done")
    else {
        return Ok(false);
    };
    let owner = input(writer, "agent", 12)?;
    let next = if count > 0 && !n["mcp"].is_string() && n["named"] != true && n["target"].is_null()
    {
        rows(&n["pool"])
            .iter()
            .filter_map(Value::as_str)
            .find(|a| *a != owner)
            .unwrap_or(owner)
    } else {
        owner
    };
    let key = format!("repair-quality-{}", count + 1);
    let report = json!({"verification":n["verification"],"outputs":n["quality"]});
    let mut fix = step(
        &key,
        next,
        "work",
        &format!(
            "자동 검증 실패 항목만 요청 범위 안에서 수정하고 근거를 남기세요. 아래 검사 결과는 참고 자료입니다.\n{report}"
        ),
        &[],
        true,
    );
    fix["title"] = json!("자동 검증 실패 항목 수정");
    let steps = array(&mut n["steps"])?;
    if steps.len() >= 24 || steps.iter().any(|s| s["stepId"] == key) {
        return Ok(false);
    }
    fix["dependsOn"] = steps[index]["dependsOn"].clone();
    steps[index]["status"] = json!("waiting");
    steps[index]["dependsOn"] = json!([key]);
    steps.insert(index, fix);
    n["qualityRepairs"] = json!(count + 1);
    Ok(true)
}

// A review of the verifier itself may cite a literal diagnostic. Quotes
// alone are not evidence that a failure was only an example.
fn mentions_diagnostic(line: &str, from: usize, len: usize) -> bool {
    let before = &line[..from];
    let after = &line[from + len..];
    // Include the count when checking the quote around e.g. "10 unverified".
    let before = if &line[from..from + len] == "unverified" {
        before.strip_suffix(' ').map_or(before, |prefix| {
            let start = prefix.trim_end_matches(|ch: char| ch.is_ascii_digit());
            if start.len() < prefix.len() {
                start
            } else {
                before
            }
        })
    } else {
        before
    };
    let Some(delimiter @ ('"' | '\'' | '`' | '“' | '‘')) = before.chars().next_back() else {
        return false;
    };
    let closing = match delimiter {
        '“' => '”',
        '‘' => '’',
        other => other,
    };
    let Some(rest) = after.strip_prefix(closing) else {
        return false;
    };
    let rest = rest
        .trim_start()
        .split(['.', '\n', '|'])
        .next()
        .unwrap_or_default();
    if rest.starts_with("같은 경우") && describes_rejection(rest) {
        return true;
    }
    // A reported log can also contain a quoted diagnostic. Require a
    // statement about examples, not merely a match with the current result.
    if ["같은 문구", "라는 문구", "같은 표현", "라는 표현"]
        .iter()
        .any(|prefix| rest.starts_with(prefix))
        && ["인용", "과거 문제를 설명", "예시로", "예제로"]
            .iter()
            .any(|context| rest.contains(context))
    {
        return true;
    }
    // A prefix collision compares two inline exit literals. Neither a
    // lone quoted exit nor a statement about the actual log qualifies.
    let exit_code = |digits: &str| !digits.is_empty() && digits.bytes().all(|d| d.is_ascii_digit());
    if delimiter != '`' || !line[from..from + len].starts_with("exit ") {
        return false;
    }
    let prefix = before.strip_suffix('`').unwrap_or_default();
    let left = prefix
        .strip_suffix("`은 ")
        .or_else(|| prefix.strip_suffix("`는 "));
    let right = rest
        .strip_prefix("은 `exit ")
        .or_else(|| rest.strip_prefix("는 `exit "));
    (rest == "에도 걸립니다"
        && left
            .and_then(|s| s.rsplit_once("`exit "))
            .is_some_and(|(_, digits)| exit_code(digits)))
        || right
            .and_then(|s| s.strip_suffix("`에도 걸립니다"))
            .is_some_and(exit_code)
}

// Only use negative-test descriptions within the same sentence.
fn describes_rejection(text: &str) -> bool {
    let sentence = text.split(['.', '\n', '|']).next().unwrap_or_default();
    [
        "통과로 처리되지 않",
        "통과하지 않",
        "거부되는지",
        "차단되는지",
    ]
    .iter()
    .any(|term| sentence.contains(term))
}

// Read whole counters on either side of a result, including "0개 실패"
// and "failed: 0". A trailing zero in a nonzero count is never enough.
fn counter(before: &str, after: &str) -> Option<bool> {
    let left = before.trim_end().trim_end_matches(['건', '개']).trim_end();
    let right = after.trim_start_matches([' ', ':', '=']);
    let right = right.strip_prefix("모두 ").unwrap_or(right);
    if left
        .split_whitespace()
        .next_back()
        .is_some_and(|w| matches!(w, "no" | "zero"))
        || right.starts_with("없")
        || right.starts_with("항목 없")
    {
        return Some(false);
    }
    let digits = |c: char| c.is_ascii_digit();
    let prev = &left[left.trim_end_matches(digits).len()..];
    let next = &right[..right.len() - right.trim_start_matches(digits).len()];
    let count = if prev.is_empty() { next } else { prev };
    (!count.is_empty()).then(|| count.bytes().any(|b| b != b'0'))
}

fn failed_check(line: &str) -> bool {
    for term in [
        "실패", "오류", "에러", "fail", "failed", "failure", "failures", "error", "errors",
    ] {
        for (at, _) in line.match_indices(term) {
            let before = &line[..at];
            let after = &line[at + term.len()..];
            if term.is_ascii()
                && (before.ends_with(char::is_alphanumeric)
                    || after.starts_with(char::is_alphanumeric))
            {
                continue;
            }
            let subject = before
                .trim_end()
                .rsplit_once(char::is_whitespace)
                .map_or(before.trim_end(), |(_, word)| word);
            let subject = subject.trim_start_matches(['"', '\'', '`', '“', '‘']);
            let check = matches!(
                subject,
                "테스트"
                    | "실행"
                    | "검증"
                    | "검사"
                    | "빌드"
                    | "test"
                    | "tests"
                    | "check"
                    | "checks"
                    | "build"
                    | "verification"
                    | "validation"
                    | "lint"
            );
            let start = if check {
                before.trim_end().len() - subject.len()
            } else {
                at
            };
            if mentions_diagnostic(line, start, at + term.len() - start) {
                continue;
            }
            // Regression assertions describe a rejected input, not a failure
            // of the run. Scope this distinction to the assertion itself.
            let clause = after.split(['.', '|', ',']).next().unwrap_or_default();
            if !check
                && describes_rejection(clause)
                && ["사례", "반례", "회귀 검사"]
                    .iter()
                    .any(|s| clause.contains(s))
            {
                continue;
            }
            let rest = after.trim_start();
            let reported = check
                || rest.is_empty()
                || rest.starts_with(['.', ',', ':', ';', '!', '(', ')', '"', '`'])
                || [
                    "하",
                    "했",
                    "됨",
                    "함",
                    "입니다",
                    "to ",
                    "test",
                    "check",
                    "build",
                    "validation",
                ]
                .iter()
                .any(|suffix| rest.starts_with(suffix));
            if counter(before, after).unwrap_or(reported) {
                return true;
            }
        }
    }
    for label in ["exit", "exited with", "종료 코드", "종료코드"] {
        for (at, _) in line.match_indices(label) {
            let rest = &line[at + label.len()..];
            let digits = rest
                .strip_prefix(" code")
                .or_else(|| rest.strip_prefix(" status"))
                .unwrap_or(rest)
                .trim_start_matches([' ', ':', '=', '-']);
            let end = digits.trim_start_matches(|c: char| c.is_ascii_digit());
            if digits[..digits.len() - end.len()]
                .bytes()
                .any(|b| b != b'0')
                && !mentions_diagnostic(line, at, line.len() - end.len() - at)
            {
                return true;
            }
        }
    }
    false
}

// Keep incomplete checks distinct from descriptions of the verifier and
// from an intentional no-replay invariant. Never exempt an omitted test.
fn missing_check(line: &str) -> bool {
    for phrase in [
        "not run",
        "not executed",
        "not verified",
        "not tested",
        "not checked",
        "not pass",
        "unable to verify",
        "unable to test",
        "unable to run",
        "unable to check",
        "cannot verify",
        "cannot test",
        "cannot run",
        "cannot check",
        "unverified",
        "untested",
        "skipped",
        "미검증",
        "미실행",
        "미수행",
        "생략",
        "건너뛰",
        "건너뛴",
        "건너뜀",
        "스킵",
        "실행 불가",
        "검증 불가",
        "테스트 불가",
        "수행 불가",
        "하지 못",
        "하지 않",
        "되지 않",
        "되지 못",
    ] {
        for (at, _) in line.match_indices(phrase) {
            let tail = &line[at + phrase.len()..];
            if counter(&line[..at], tail) == Some(false)
                || mentions_diagnostic(line, at, phrase.len())
            {
                continue;
            }
            if matches!(phrase, "미검증" | "미실행")
                && tail
                    .trim_start_matches("·실패")
                    .starts_with("를 숨기는 경우")
                && describes_rejection(tail)
            {
                continue;
            }
            if matches!(phrase, "미검증" | "미실행")
                && [" 판정", " 분류", " 처리", " 탐지"].iter().any(|term| {
                    tail.strip_prefix(term).is_some_and(|rest| {
                        [" 로직", " 규칙", " 기준", "에서", "으로 분류하는"]
                            .iter()
                            .any(|suffix| rest.starts_with(suffix))
                    })
                })
            {
                continue;
            }
            if phrase.starts_with("하지") || phrase.starts_with("되지") {
                let before = line[..at]
                    .rsplit(['.', ',', '|'])
                    .next()
                    .unwrap_or("")
                    .trim_end();
                let subject = before
                    .trim_end_matches(['을', '를', '은', '는', '이', '가'])
                    .trim_end();
                // A read-only reviewer can attest that it did not perform
                // mutations. This says nothing about unexecuted checks.
                if phrase == "하지 않"
                    && ["배포", "푸시", "권한 변경", "파일 수정", "커밋"]
                        .iter()
                        .any(|s| {
                            subject.strip_suffix("수행").is_some_and(|prefix| {
                                prefix
                                    .trim_end()
                                    .trim_end_matches(['을', '를', '은', '는'])
                                    .ends_with(s)
                            })
                        })
                {
                    continue;
                }
                if ![
                    "테스트",
                    "검증",
                    "검사",
                    "빌드",
                    "확인",
                    "실행",
                    "수행",
                    "통과",
                ]
                .iter()
                .any(|word| subject.ends_with(word))
                {
                    continue;
                }
            }
            if phrase == "하지 않" && tail.starts_with('고') {
                let before = line[..at].rsplit(['.', ',', '|']).next().unwrap_or("");
                let before = before.strip_suffix("실행").unwrap_or(before);
                if (before.ends_with("git을 다시 ") || before.ends_with("git을 재"))
                    && ![
                        "테스트",
                        "검증",
                        "검사",
                        "빌드",
                        "필수",
                        "test",
                        "check",
                        "build",
                    ]
                    .iter()
                    .any(|word| before.contains(word))
                {
                    continue;
                }
            }
            return true;
        }
    }
    false
}

// Same vocabulary as lib/verify-loop.js. A sequence of completion words
// does not identify what was checked, even when repeated across lines.
fn generic(mut text: &str) -> bool {
    const WORDS: &[&str] = &[
        "작업",
        "완료",
        "확인",
        "검증",
        "검사",
        "검토",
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
    while !text.is_empty() {
        let Some(rest) = WORDS.iter().find_map(|word| text.strip_prefix(word)) else {
            return false;
        };
        text = rest;
    }
    true
}

fn supported_pass(evidence: &str) -> bool {
    let mut detail = String::new();
    let mut contradicted = false;
    for raw in evidence.lines() {
        let normalized = raw
            .replace(['*', '_', '#'], "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let line = normalized.trim_start_matches([' ', '-', '•']);
        contradicted |= failed_check(line);
        // Deferred work is neither positive evidence nor a reason to ignore a failure.
        if line.starts_with("[검토 범위 밖] ") || line.starts_with("[out of scope] ") {
            continue;
        }
        contradicted |= missing_check(line);
        detail.extend(line.chars().filter(|c| c.is_alphanumeric()));
    }
    verification::pass(json!({
        "explicit": true, "verdict": "PASS", "markers": 1,
        "evidenceLength": detail.encode_utf16().count(),
        "generic": generic(&detail), "contradicted": contradicted
    }))
    .is_ok_and(|result| result == true)
}

#[cfg(test)]
pub(crate) fn verification_verdict(text: &str, strict: bool) -> Option<bool> {
    review_decision(text, strict).map(|decision| decision == "PASS")
}

pub(crate) fn review_decision(text: &str, strict: bool) -> Option<&'static str> {
    let d = reply::decode(text);
    if matches!(d["status"].as_str(), Some("blocked" | "unverified")) {
        return Some("BLOCKED");
    }
    let raw = d["message"].as_str().unwrap_or(text).trim();
    let (evidence, verdict) = if let Some(v) = d["verdict"].as_str() {
        (raw, v.to_owned())
    } else {
        let (body, tail) = raw.rsplit_once('\n')?;
        let tail = tail.trim().replace(['`', '*'], "").to_ascii_uppercase();
        let mut fields = tail.split_whitespace();
        if !matches!(
            fields.next(),
            Some("VERIFY_VERDICT" | "REVIEW_VERDICT" | "SHIP_VERDICT")
        ) {
            return None;
        }
        let v = fields.next()?.trim_end_matches('.').to_owned();
        if fields.next().is_some() {
            return None;
        }
        (body, v)
    };
    let evidence = evidence.trim().to_lowercase();
    if evidence.is_empty()
        || ["verify_verdict", "review_verdict", "ship_verdict"]
            .iter()
            .any(|k| evidence.contains(k))
        || strict
            && evidence
                .chars()
                .filter(|c| c.is_alphanumeric())
                .take(4)
                .count()
                < 4
    {
        return None;
    }
    match verdict.as_str() {
        "FIX" => Some("FIX"),
        "BLOCKED" => Some("BLOCKED"),
        "PASS" if !strict || supported_pass(&evidence) => Some("PASS"),
        _ => None,
    }
}

pub(super) fn artifact(r: &mut Value) -> Result<()> {
    let n = &r["nativeRun"];
    let kind = match n["mode"].as_str() {
        Some("ship") => "ship",
        Some("heal-ci") if n["ci"]["status"] == "failed" => "ci-heal",
        Some("plan") if r["plan"]["id"] == n["planId"] && n["planId"].is_string() => "plan",
        _ => return Ok(()),
    };
    if n["demo"] == true
        || n["remote"] == true
        || rows(&r["artifacts"])
            .iter()
            .any(|a| a["runId"] == n["id"] && a["kind"] == kind)
    {
        return Ok(());
    }
    let title = match kind {
        "ship" => "Ship 작업 요약",
        "plan" => "작업 계획",
        _ => "CI 수리 보고",
    };
    let mut lines = vec![format!("# {title}"), bounded(&n["text"], 500)];
    if kind == "plan" {
        for task in rows(&r["plan"]["tasks"]) {
            lines.push(format!(
                "- {} · {} · {}",
                bounded(&task["agent"], 12),
                bounded(&task["title"], 100),
                bounded(&task["instruction"], 2000)
            ));
        }
    } else {
        if kind == "ci-heal" {
            lines.push(format!(
                "{} · {}",
                bounded(&n["ci"]["branch"], 120),
                bounded(&n["ci"]["url"], 350)
            ));
        }
        for st in rows(&n["steps"]) {
            lines.push(format!(
                "- {} · {} · {}",
                bounded(&st["agent"], 12),
                bounded(&st["title"], 100),
                bounded(&st["status"], 30)
            ));
        }
        if let Some(ok) = n["verification"]["ok"].as_bool() {
            lines.push(format!("자동 검증 {}", if ok { "통과" } else { "실패" }));
        }
        for file in rows(&run(r)["changes"]["files"]).iter().take(8) {
            lines.push(format!("- {}", bounded(&file["path"], 320)));
        }
    }
    let artifact = json!({"id":uuid(),"kind":kind,"title":title,"runId":n["id"],"author":n["coordinator"],"content":lines.join("\n"),"updatedAt":now()});
    array(&mut r["artifacts"])?.push(artifact);
    Ok(())
}

#[cfg(test)]
mod hook_tests {
    use super::*;
    #[tokio::test]
    async fn three_hook_events_are_bounded_and_frozen_before_edit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join(".quorum")).unwrap();
        let path = root.join(".quorum/hooks.json");
        std::fs::write(
            &path,
            json!({
                "postEdit":["  npm run lint ",false,"","npm test","cargo test","cargo build"],
                "preVerify":["cargo check"],"postRun":["npm run check"],"external":["npm test"]
            })
            .to_string(),
        )
        .unwrap();
        let hooks = project_hooks(&root).await;
        std::fs::write(path, "{}").unwrap();
        assert_eq!(
            hooks["postEdit"],
            json!(["npm run lint", "npm test", "cargo test"])
        );
        assert_eq!(hooks["preVerify"], json!(["cargo check"]));
        assert_eq!(hooks["postRun"], json!(["npm run check"]));
        assert!(hooks["external"].is_null());
    }
}
