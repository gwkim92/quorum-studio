use super::*;
use tokio::sync::watch;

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
    let rest = rest.trim_start();
    [
        "같은 문구",
        "라는 문구",
        "문자열",
        "라는 표현",
        "같은 표현",
        "패턴",
        "literal",
        "substring",
    ]
    .iter()
    .any(|prefix| rest.starts_with(prefix))
        || (rest.starts_with("같은 경우") && describes_rejection(rest))
        || (rest.starts_with(['은', '는', '이', '가', '에'])
            && rest.split(['.', '\n']).next().is_some_and(|s| {
                ["걸립니다", "일치합니다", "매칭", "감지합니다"]
                    .iter()
                    .any(|p| s.contains(p))
            }))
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

fn failed_check(line: &str) -> bool {
    for phrase in [
        "tests failed",
        "build failed",
        "테스트 실패",
        "실행 실패",
        "검증 실패",
    ] {
        if line
            .match_indices(phrase)
            .any(|(at, _)| !mentions_diagnostic(line, at, phrase.len()))
        {
            return true;
        }
    }
    // Examine the complete exit code. In particular, a comparison of
    // two quoted strings must not match just the first digit of a code.
    for (at, prefix) in line.match_indices("exit ") {
        let digits = &line[at + prefix.len()..];
        let len = digits.bytes().take_while(u8::is_ascii_digit).count();
        if digits[..len].bytes().any(|b| b != b'0')
            && !mentions_diagnostic(line, at, prefix.len() + len)
        {
            return true;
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
        "cannot verify",
        "unverified",
        "tests skipped",
        "미검증",
        "미실행",
        "검증하지 못",
        "확인하지 못",
        "실행하지 않",
        "실행하지 못",
    ] {
        for (at, _) in line.match_indices(phrase) {
            let tail = &line[at + phrase.len()..];
            if mentions_diagnostic(line, at, phrase.len()) {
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
            if phrase == "실행하지 않" && tail.starts_with('고') {
                let before = line[..at].rsplit(['.', ',', '|']).next().unwrap_or("");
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

// Only a reviewer can separate deferred, out-of-scope checks from the
// evidence for this step. A generic "미검증" heading is not such a declaration.
// Actual failures still count anywhere in the report.
fn conflicting_review(evidence: &str) -> bool {
    let mut supported = false;
    for raw in evidence.lines() {
        let normalized = raw.replace("실패 0건", "").replace("실패 없음", "");
        let line = normalized.trim_start_matches([' ', '\t', '-', '*', '•']);
        if failed_check(line) {
            return true;
        }
        if line.starts_with("[검토 범위 밖] ") || line.starts_with("[out of scope] ") {
            continue;
        }
        // Match a zero count as a token, not the tail of "10 unverified".
        let line = format!(" {line}")
            .replace(" 0 unverified", "")
            .replace("미검증 항목 없음", "")
            .replace("미검증 없음", "")
            .replace("미검증 0건", "");
        if missing_check(&line) {
            return true;
        }
        supported |= line.chars().filter(|c| c.is_alphanumeric()).take(4).count() == 4;
    }
    !supported
}

pub(crate) fn verification_verdict(text: &str, strict: bool) -> Option<bool> {
    let d = reply::decode(text);
    if matches!(d["status"].as_str(), Some("blocked" | "unverified")) {
        return Some(false);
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
        "FIX" | "BLOCKED" => Some(false),
        "PASS" => {
            if strict && conflicting_review(&evidence) {
                return None;
            }
            Some(true)
        }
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
