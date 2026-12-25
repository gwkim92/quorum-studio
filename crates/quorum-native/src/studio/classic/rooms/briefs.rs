//! Room board and session notes. Projection and import are read-only.
use super::{
    UNCHECKED, UNCHECKED_BEFORE, contains_credential, document, now, rows, save_doc, shared_line,
    short, uuid, visible,
};
use crate::Result;
use serde_json::{Value, json};
use std::path::Path;

fn clean(input: &Value) -> Option<String> {
    let s = input.as_str()?;
    (!s.trim().is_empty() && !contains_credential(s)).then(|| short(s, 200))
}

fn key(line: &str) -> String {
    line.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn add(lines: &mut Vec<String>, value: String) {
    let normalized = key(&value);
    if !normalized.is_empty() && !lines.iter().any(|s| key(s) == normalized) {
        lines.push(value);
    }
}

fn goal(input: &Value, run: &Value) -> Option<String> {
    if matches!(run["action"].as_str(), Some("resume" | "approve"))
        || !run["carriedFrom"].is_null()
        || !run["planId"].is_null()
        || !run["answer"].is_null()
    {
        return None;
    }
    let text = clean(input)?
        .split_whitespace()
        .filter(|w| !w.starts_with('@'))
        .collect::<Vec<_>>()
        .join(" ");
    let count = text.chars().count();
    if count < 12 {
        return None;
    }
    if text.ends_with('?') && count <= 40 && rows(&run["taskIds"]).is_empty() {
        return None;
    }
    Some(text)
}

pub(super) fn settle(room: &mut Value, run: &Value) {
    let old = &room["brief"];
    if !visible(old) {
        return;
    }
    let list = |field: &str| {
        rows(&old[field])
            .iter()
            .filter_map(clean)
            .take(5)
            .collect::<Vec<_>>()
    };
    let mut done = list("done");
    let mut blocked = list("blocked");
    blocked.retain(|line| {
        ![
            "응답 실패",
            "요청 실패",
            "중단됨",
            "보류",
            UNCHECKED,
            UNCHECKED_BEFORE,
        ]
        .iter()
        .any(|word| {
            line.strip_prefix(word)
                .is_some_and(|rest| rest.starts_with(" · "))
        })
    });
    let mut next = Vec::new();
    let mut previous_questions = Vec::new();
    let mut request = None;
    let mut failure = None;
    for m in rows(&room["messages"]).iter().filter(|m| visible(m)) {
        if m["runId"] == run["id"] {
            if m["author"] == "user" && request.is_none() {
                request = goal(&m["text"], run);
            }
            if m["error"] == true {
                failure = clean(&m["text"]);
            } else if run["awaitingReply"] == true {
                for question in rows(&m["questions"]).iter().filter_map(clean) {
                    add(&mut next, question);
                }
            }
        } else if old["runId"].is_string() && m["runId"] == old["runId"] {
            previous_questions.extend(
                rows(&m["questions"])
                    .iter()
                    .filter_map(clean)
                    .map(|q| key(&q)),
            );
        }
    }
    for item in list("next") {
        if !previous_questions.contains(&key(&item)) {
            add(&mut next, item);
        }
    }
    next.truncate(5);
    for task in rows(&room["tasks"])
        .iter()
        .filter(|t| visible(t) && t["status"] == "done" && rows(&run["taskIds"]).contains(&t["id"]))
    {
        if let Some(title) = clean(&task["title"]) {
            add(&mut done, title);
        }
    }
    done.drain(..done.len().saturating_sub(5));
    match run["status"].as_str() {
        Some("stopped") => {
            blocked.insert(0, "중단됨 · 필요하면 같은 요청을 다시 보내세요.".to_owned())
        }
        Some("done") if run["outcome"]["state"] == "unverified" && !super::quiet(run) => blocked
            .insert(
                0,
                format!(
                    "{UNCHECKED} · {}",
                    failure.as_deref().unwrap_or("결과를 확인하지 못했습니다.")
                ),
            ),
        Some("blocked") => blocked.insert(
            0,
            format!(
                "보류 · {}",
                failure
                    .as_deref()
                    .unwrap_or("필요한 조건을 확인한 뒤 이어서 진행하세요.")
            ),
        ),
        Some("error" | "partial") => blocked.insert(
            0,
            format!(
                "요청 실패 · {}",
                failure.as_deref().unwrap_or("요청을 처리하지 못했습니다.")
            ),
        ),
        _ => (),
    }
    blocked.truncate(5);
    let prior = clean(&old["goal"]);
    let auto = prior.is_none() || old["goalAuto"] == true;
    let goal = prior.or(request).unwrap_or_default();
    if goal.is_empty() && done.is_empty() && next.is_empty() && blocked.is_empty() {
        return;
    }
    let mut brief = json!({"goal":goal,"done":done,"next":next,"blocked":blocked});
    if auto && !goal.is_empty() {
        brief["goalAuto"] = json!(true);
    }
    if ["goal", "done", "next", "blocked"]
        .iter()
        .all(|k| old[*k] == brief[*k])
    {
        return;
    }
    brief["runId"] = run["id"].clone();
    brief["updatedAt"] = run["endedAt"]
        .as_str()
        .map(|s| json!(s))
        .unwrap_or_else(|| json!(now()));
    room["brief"] = brief;
}

pub(super) fn summarize(r: &mut Value, at: &str) {
    if !visible(&r["sessionMemory"]) {
        return;
    }
    let mut lines = Vec::new();
    let brief = &r["brief"];
    if visible(brief) {
        if let Some(goal) = clean(&brief["goal"]) {
            lines.push(format!("핵심 목표 · {goal}"));
        }
        for (field, label) in [
            ("done", "완료"),
            ("next", "다음 할 일"),
            ("blocked", "확인 필요"),
        ] {
            for text in rows(&brief[field]).iter().filter_map(shared_line).take(5) {
                lines.push(format!("- {label} · {text}"));
            }
        }
    }
    for item in rows(&r["sessionMemory"]["notes"])
        .iter()
        .rev()
        .filter(|n| visible(n))
        .take(10)
    {
        if let Some(text) = clean(&item["text"]) {
            let label = if item["category"] == "constraint" {
                "규칙"
            } else {
                "메모"
            };
            lines.push(format!("- {label} · {text}"));
        }
    }
    for item in rows(&r["projectJournal"])
        .iter()
        .rev()
        .filter(|n| visible(n) && n["workspace"] == r["workspace"] && n["kind"] == "decision")
        .take(4)
    {
        if let Some(title) = shared_line(&item["title"]) {
            lines.push(format!("- 합의 · {title}"));
        }
    }
    if visible(&r["compactedMemory"]) {
        if let Some(compacted) = shared_line(&r["compactedMemory"]["summary"]) {
            lines.push(compacted);
        }
    }
    if lines.is_empty() {
        return;
    }
    if !r["sessionMemory"].is_object() {
        r["sessionMemory"] = json!({"notes":[]});
    }
    r["sessionMemory"]["summary"] = json!(lines.join("\n").chars().take(4000).collect::<String>());
    r["sessionMemory"]["updatedAt"] = json!(at);
}

pub(super) fn remember_rule(r: &mut Value, value: &str) {
    if !visible(&r["sessionMemory"]) {
        return;
    }
    remember(r, &short(value, 280), "constraint", "user");
}

pub(super) fn remember(r: &mut Value, text: &str, category: &str, author: &str) {
    let at = now();
    let mut notes = rows(&r["sessionMemory"]["notes"]).to_vec();
    if let Some(note) = notes.iter_mut().find(|v| {
        visible(v)
            && v["text"]
                .as_str()
                .is_some_and(|s| s.to_lowercase() == text.to_lowercase())
    }) {
        // A duplicate from an agent must not reclassify a user's rule.
        if author == "user" || note["author"] != "user" {
            note["category"] = json!(category);
        }
        note["at"] = json!(at);
    } else {
        notes.push(json!({"id":uuid(),"text":text,"at":at,"author":author,"category":category}));
    }
    let mut excess = notes
        .iter()
        .filter(|v| visible(v))
        .count()
        .saturating_sub(24);
    notes.retain(|v| {
        if excess > 0 && visible(v) {
            excess -= 1;
            false
        } else {
            true
        }
    });
    if !r["sessionMemory"].is_object() {
        r["sessionMemory"] = json!({});
    }
    r["sessionMemory"]["notes"] = Value::Array(notes);
    summarize(r, &at);
}

// Only the rule the user just saved is project-scoped. Never export the
// imported room, transcript, compacted context or private notes to disk.
pub(super) fn sync_rule(root: &Path, rule: &str) -> Result<()> {
    const START: &str = "<!-- quorum:auto-memory:start -->";
    const END: &str = "<!-- quorum:auto-memory:end -->";
    let mut existing = document(root, "memory.md")?;
    if contains_credential(&existing) {
        return Err("UNSAFE");
    }
    let line = format!("- [사용자 · 규칙] {rule}");
    if existing
        .lines()
        .any(|s| s.trim().to_lowercase() == line.to_lowercase())
    {
        return Ok(());
    }
    match (existing.find(START), existing.find(END)) {
        (None, None) => {
            if !existing.is_empty() {
                existing.push_str("\n\n");
            }
            existing.push_str(&format!("{START}\n## 세션 자동 메모리\n\n{line}\n{END}\n"));
        }
        (Some(start), Some(end))
            if start < end
                && existing.matches(START).count() == 1
                && existing.matches(END).count() == 1 =>
        {
            existing.insert_str(end, &format!("\n{line}\n"));
        }
        _ => return Err("UNSAFE"),
    }
    save_doc(root, "memory.md", &existing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_goal_ignores_continuations_and_short_questions() {
        let mut r = json!({
            "messages": [
                {"id": "m1", "runId": "r1", "author": "user", "text": "내가 아까 뭐시켰지?"},
                {"id": "m2", "runId": "r2", "author": "user", "text": "아까 말한 대로 계속 진행해 주세요"},
                {"id": "m3", "runId": "r3", "author": "user", "text": "로그인 실패 시 오류 메시지를 표시하도록 수정해 주세요"}
            ],
            "tasks": []
        });
        settle(&mut r, &json!({"id": "r1", "taskIds": []}));
        assert!(r["brief"].is_null());
        settle(
            &mut r,
            &json!({"id": "r2", "action": "resume", "taskIds": []}),
        );
        assert!(r["brief"].is_null());
        settle(
            &mut r,
            &json!({"id": "r3", "action": "work", "taskIds": []}),
        );
        assert_eq!(
            r["brief"]["goal"],
            "로그인 실패 시 오류 메시지를 표시하도록 수정해 주세요"
        );
        assert_eq!(r["brief"]["goalAuto"], true);
    }

    #[test]
    fn the_line_about_an_unchecked_result_replaces_the_one_with_the_old_word() {
        let mut r = json!({"messages":[],"tasks":[],
            "brief":{"goal":"목표","blocked":["미확인 · 결과를 확인하지 못했습니다.","남은 문제"]}});
        let run = |state: &str| json!({"id":"r","status":"done","outcome":{"state":state}});
        settle(&mut r, &run("unverified"));
        assert_eq!(
            r["brief"]["blocked"],
            json!(["검증 안 됨 · 결과를 확인하지 못했습니다.", "남은 문제"])
        );
        settle(&mut r, &run("done"));
        assert_eq!(r["brief"]["blocked"], json!(["남은 문제"]));
        // Nobody has to look at this one, so the brief does not ask for it.
        let mut calm = run("unverified");
        calm["outcome"]["quiet"] = json!(true);
        settle(&mut r, &calm);
        assert_eq!(r["brief"]["blocked"], json!(["남은 문제"]));
    }
}
