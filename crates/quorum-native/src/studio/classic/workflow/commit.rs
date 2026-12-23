//! A commit is a step of the user. No agent of an ordinary run can make one,
//! so the host keeps the wish for it, says so to everybody involved, and
//! never calls a run complete because an agent reports a commit.
use super::*;

pub(super) const HINT: &str = "\n- 커밋: 이 실행의 에이전트는 커밋할 수 없습니다. 사용자가 결과의 ‘커밋’ 버튼을 눌러 직접 커밋합니다. 사용자가 커밋해 달라고 했으면 결정에 commit을 true로 넣고, 아니면 false로 두세요. 커밋을 과제나 완료 기준으로 만들지 마세요. 고칠 것 없이 커밋만 요청했으면 answer를 선택해 어떤 변경이 커밋될지 짧게 설명하세요. uncommitted는 호스트가 확인한 커밋하지 않은 파일입니다. 커밋했다고 말하지 마세요.";
const WRITER: &str = "\n이 단계에는 커밋 권한이 없습니다. 스테이징, 커밋, 브랜치 이동을 시도하지 마세요. 요청에 커밋이 포함돼 있으면 파일 변경만 마치고 완료로 보고하되, 커밋은 하지 않았다고 적으세요. 커밋은 사용자가 결과를 확인한 뒤 직접 합니다.";
const REVIEWER: &str = "\n커밋은 이번 검토 대상이 아닙니다. 커밋하지 않은 것을 결함이나 미확인 항목으로 보고하지 마세요. 새 커밋이 있는지는 호스트가 직접 확인해 결과에 표시합니다.";

/// Keep the wish that the coordinator found in the request. Whatever it
/// says about a commit, the last words come from the host.
pub(super) fn ask(n: &mut Value, d: &Value, row: &mut Value) {
    if d["commit"] != true || !n["uncommitted"].is_object() {
        return;
    }
    n["commitAsked"] = json!(true);
    let text = row["text"].as_str().unwrap_or_default();
    if d["action"] == "answer" && !text.is_empty() {
        let fact = if n["uncommitted"]["count"] == 0 {
            "지금 커밋할 변경은 없습니다."
        } else {
            "아직 커밋하지 않았습니다. ‘커밋’을 눌러 파일과 메시지를 확인하세요."
        };
        row["text"] = json!(format!("{text}\n\n{fact}"));
    }
}

/// A run that goes on with an earlier one still owes its commit.
pub(super) fn inherit(n: &mut Value, earlier: &Value) {
    if earlier["commitAsked"] == true {
        n["commitAsked"] = json!(true);
    }
}

/// Only a writer with full access can change the repository itself. Work in
/// a private copy has its own rules for the writer.
pub(crate) fn guidance(n: &Value, st: &Value, full_access: bool) -> &'static str {
    let in_place = n["startHead"].is_string();
    let permitted = |st: &Value| {
        n["isolated"] != true && n["nativeAccess"]["fullAccess"] == true && !workspace_only(n, st)
    };
    if n["mode"] == "heal-ci" || !in_place && n["isolated"] != true {
        ""
    } else if st["write"] == true {
        if in_place && !full_access { WRITER } else { "" }
    } else if st["role"] == "review"
        && !rows(&n["steps"])
            .iter()
            .any(|st| st["write"] == true && permitted(st))
    {
        REVIEWER
    } else {
        ""
    }
}

fn made_none(n: &Value) -> bool {
    n["facts"].is_object() && rows(&n["facts"]["commits"]).is_empty()
}

fn uncommitted(n: &Value) -> Option<bool> {
    n["facts"]["uncommitted"].as_u64().map(|count| count > 0)
}

/// Why a run whose review passed is not complete yet.
pub(super) fn left(room: &Value, n: &Value) -> Option<&'static str> {
    if !made_none(n) || uncommitted(n) != Some(true) {
        None
    } else if n["commitAsked"] == true {
        Some("요청한 커밋이 남았습니다. 파일과 메시지를 확인한 뒤 커밋하세요.")
    } else if reported(room, n) {
        Some("커밋했다는 보고가 있지만 새 커밋이 없습니다. 변경을 확인한 뒤 커밋하세요.")
    } else {
        None
    }
}

/// The same fact for results that are about something else first.
pub(super) fn note(n: &Value, state: &str) -> Option<&'static str> {
    if n["commitAsked"] != true || !made_none(n) {
        return None;
    }
    match (state, uncommitted(n)?) {
        ("done" | "accepted", false) => Some("커밋할 변경이 없었습니다."),
        ("accepted" | "unverified" | "needs_fix", true) => {
            Some("요청한 커밋은 아직 하지 않았습니다.")
        }
        _ => None,
    }
}

/// Whether the button would find something to commit that belongs here. A
/// question of the coordinator comes first.
pub(super) fn offered(n: &Value, result: &Value) -> bool {
    let files = result["files"]["count"].as_u64().unwrap_or_default() > 0;
    n["awaitingReply"] != true
        && (n["isolated"] != true || n["merge"]["patched"] == true)
        && (files || n["commitAsked"] == true || result["state"] == "blocked")
        && uncommitted(n) == Some(true)
        && n["facts"]["nested"] != true
        && rows(&result["commits"]).is_empty()
}

/// The user made a commit with the button. It completes the run whose files
/// it contains, or the one that was asked for it.
pub(crate) fn made(room: &mut Value, sha: &str, subject: &str, paths: &[&str]) {
    for key in ["nativeRun", "nativeOpenRun"] {
        let n = &mut room[key];
        let own = |f: &Value| f["path"].as_str().is_some_and(|path| paths.contains(&path));
        if n["status"] == "running"
            || !n["facts"].is_object()
            || n["commitAsked"] != true && !rows(&n["facts"]["files"]).iter().any(own)
        {
            continue;
        }
        let mut commits = vec![json!({"sha":sha,"subject":subject})];
        commits.extend(rows(&n["facts"]["commits"]).iter().cloned());
        n["facts"]["commits"] = json!(commits);
        if key == "nativeOpenRun" {
            settle_open(room);
        }
    }
}

// The list of earlier runs still shows what was open before.
fn settle_open(room: &mut Value) {
    let result = project_run(room, &room["nativeOpenRun"]);
    if let Some(entry) = room["history"]
        .as_array_mut()
        .and_then(|h| h.iter_mut().find(|h| h["id"] == result["id"]))
    {
        *entry = result;
    }
}

fn reported(room: &Value, n: &Value) -> bool {
    rows(&n["steps"])
        .iter()
        .filter(|st| st["role"] == "work" && st["write"] == true)
        .filter_map(|st| outcome::report(room, n, st)["text"].as_str())
        .any(reports_commit)
}

const PARTICLES: [&str; 7] = ["까지", "을", "도", "은", "는", "이", "가"];
const DONE: [&str; 7] = ["했", "하였", "완료", "마쳤", "끝냈", "됐", "되었"];
const NOT_DONE: [&str; 8] = ["않", "못", "는지", "다면", "으면", "려면", "하면", "할 "];
const DENIED: [&str; 14] = [
    "not", "never", "nothing", "no", "none", "without", "be", "if", "once", "until", "when",
    "before", "after", "cannot",
];

/// "커밋했습니다" or "I committed it", but no sentence that denies, asks for
/// or plans a commit. It can only take back a "complete", never grant one.
fn reports_commit(text: &str) -> bool {
    text.split(['.', '!', '?', ';', '\n'])
        .any(|sentence| korean(sentence) || english(&sentence.to_lowercase()))
}

fn korean(sentence: &str) -> bool {
    sentence.match_indices("커밋").any(|(at, word)| {
        let rest = sentence[at + word.len()..].trim_start();
        let rest = PARTICLES
            .iter()
            .find_map(|p| rest.strip_prefix(p))
            .unwrap_or(rest)
            .trim_start();
        DONE.iter().any(|w| rest.starts_with(w)) && !NOT_DONE.iter().any(|w| rest.contains(w))
    })
}

fn english(sentence: &str) -> bool {
    let words: Vec<_> = sentence
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, word)| {
        *word == "committed"
            && !words[i.saturating_sub(4)..i]
                .iter()
                .any(|w| DENIED.contains(w) || w.ends_with("n't"))
    })
}

#[cfg(test)]
mod tests;
