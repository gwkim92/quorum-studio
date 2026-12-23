//! A commit is a step of the user. No agent of an ordinary run can make one,
//! so the host keeps the wish for it, says so to everybody involved, and
//! never calls a run complete because an agent reports a commit.
use super::*;

mod claim;

pub(super) const HINT: &str = "\n- 커밋: 이 실행의 에이전트는 커밋할 수 없습니다. 사용자가 결과의 ‘커밋’ 버튼을 눌러 직접 커밋합니다. 사용자가 커밋해 달라고 했으면 결정에 commit을 true로 넣고, 아니면 false로 두세요. 커밋을 과제나 완료 기준으로 만들지 마세요. 고칠 것 없이 커밋만 요청했으면 answer를 선택해 어떤 변경이 커밋될지 짧게 설명하세요. uncommitted는 호스트가 확인한 커밋하지 않은 파일입니다. 커밋했다고 말하지 마세요.";
const WRITER: &str = "\n이 단계에는 커밋 권한이 없습니다. 스테이징, 커밋, 브랜치 이동을 시도하지 마세요. 요청에 커밋이 포함돼 있으면 파일 변경만 마치고 완료로 보고하되, 커밋은 하지 않았다고 적으세요. 커밋은 사용자가 결과를 확인한 뒤 직접 합니다.";
const REVIEWER: &str = "\n커밋은 이번 검토 대상이 아닙니다. 커밋하지 않은 것을 결함이나 미확인 항목으로 보고하지 마세요. 새 커밋이 있는지는 호스트가 직접 확인해 결과에 표시합니다.";

const CLAIMED: &str = "커밋했다는 보고가 있지만 새 커밋이 없습니다.";
const NOT_YET: &str = "아직 커밋하지 않았습니다. ‘커밋’을 눌러 파일과 메시지를 확인하세요.";
const NONE_MADE: &str = "이 답변으로 새로 만든 커밋은 없습니다.";

/// Keep the wish that the coordinator found in the request. Whatever it
/// says about a commit, the last words come from the host.
pub(super) fn ask(n: &mut Value, d: &Value, row: &mut Value) {
    let text = row["text"].as_str().unwrap_or_default();
    let claimed = claim::made(text);
    let wanted = d["commit"] == true || claimed && claim::wanted(request(n));
    let asked = wanted && n["uncommitted"].is_object();
    if asked {
        n["commitAsked"] = json!(true);
    }
    if d["action"] != "answer" || text.is_empty() {
        return;
    }
    let clean = n["uncommitted"]["count"] == 0;
    let fact = match (asked, claimed) {
        (true, _) if !clean => NOT_YET,
        (true, false) => "지금 커밋할 변경은 없습니다.",
        (true, true) => "이 답변으로 새로 만든 커밋은 없습니다. 지금 커밋할 변경도 없습니다.",
        (false, true) => NONE_MADE,
        (false, false) => return,
    };
    row["text"] = json!(format!("{text}\n\n{fact}"));
}

fn request(n: &Value) -> &str {
    n["text"].as_str().unwrap_or_default()
}

/// An agent that only answers cannot have made a commit either.
pub(super) fn correct(n: &Value, row: &mut Value) {
    let text = row["text"].as_str().unwrap_or_default();
    if n["classic"] == true && n["write"] != true && claim::made(text) {
        row["text"] = json!(format!("{text}\n\n{NONE_MADE}"));
    }
}

/// A run that goes on with an earlier one still owes its commit.
pub(super) fn inherit(n: &mut Value, earlier: &Value) {
    if earlier["commitAsked"] == true {
        n["commitAsked"] = json!(true);
    }
}

/// Only a writer with full access can change the repository itself.
fn writes_all(n: &Value, st: &Value) -> bool {
    st["write"] == true
        && n["isolated"] != true
        && n["nativeAccess"]["fullAccess"] == true
        && !workspace_only(n, st)
}

/// Whether an agent of this run could have made a commit in the project.
pub(crate) fn permitted(n: &Value) -> bool {
    n["mode"] == "heal-ci"
        || n["computerUse"] == true
        || rows(&n["steps"]).iter().any(|st| writes_all(n, st))
}

/// Work in a private copy has its own rules for the writer.
pub(crate) fn guidance(n: &Value, st: &Value, full_access: bool) -> &'static str {
    let in_place = n["startHead"].is_string();
    if n["mode"] == "heal-ci" || !in_place && n["isolated"] != true {
        ""
    } else if st["write"] == true {
        if in_place && !full_access { WRITER } else { "" }
    } else if st["role"] == "review" && !rows(&n["steps"]).iter().any(|st| writes_all(n, st)) {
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
    let asked = || n["commitAsked"] == true || claim::wanted(request(n)) && reported(room, n);
    (made_none(n) && uncommitted(n) == Some(true) && asked())
        .then_some("요청한 커밋이 남았습니다. 파일과 메시지를 확인한 뒤 커밋하세요.")
}

/// The report is about a change and its commit, and there is neither.
pub(super) fn unfounded(room: &Value, n: &Value) -> bool {
    let mut writers = rows(&n["steps"]).iter().filter(|st| st["write"] == true);
    made_none(n)
        && rows(&n["facts"]["files"]).is_empty()
        && writers.all(|st| st["changed"] == false)
        && reported(room, n)
}

/// What the host knows about the commit, next to every result.
pub(super) fn note(room: &Value, n: &Value, state: &str) -> Option<&'static str> {
    if !made_none(n) {
        return None;
    }
    if reported(room, n) {
        return Some(CLAIMED);
    }
    if n["commitAsked"] != true {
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
pub(super) fn offered(room: &Value, n: &Value, result: &Value) -> bool {
    let facts = &n["facts"];
    let first = rows(&result["commits"]).is_empty();
    let files = result["files"]["count"].as_u64().unwrap_or_default() > 0;
    let own = match facts["left"].as_array() {
        Some(left) if !facts["unlisted"].is_string() => {
            left.iter().any(|path| !outcome::undone(room, n, path))
        }
        _ => first && (files || facts["unlisted"].is_string()),
    };
    let asked = first && (n["commitAsked"] == true || result["state"] == "blocked");
    n["awaitingReply"] != true
        && (n["isolated"] != true || n["merge"]["patched"] == true)
        && (own || asked)
        && uncommitted(n) == Some(true)
        && facts["nested"] != true
}

/// The user made a commit with the button. It belongs to the run whose files
/// it contains. Without files of its own, a run only asked for the commit.
pub(crate) fn made(room: &mut Value, sha: &str, subject: &str, paths: &[&str]) {
    let own = |path: &Value| path.as_str().is_some_and(|path| paths.contains(&path));
    for key in ["nativeRun", "nativeOpenRun"] {
        if !room[key]["facts"].is_object() || room[key]["status"] == "running" {
            continue;
        }
        let n = &mut room[key];
        let asked = n["commitAsked"] == true;
        let facts = &mut n["facts"];
        // The list of files can be cut, but this one is complete.
        let mut part = rows(&facts["files"]).iter().any(|f| own(&f["path"]));
        if let Some(left) = facts["left"].as_array_mut() {
            let all = left.len();
            left.retain(|path| !own(path));
            part |= left.len() < all;
        }
        if let Some(count) = facts["uncommitted"].as_u64() {
            // It may also hold files that were changed after the run.
            let left = rows(&facts["left"]).len() as u64;
            facts["uncommitted"] = json!(count.saturating_sub(paths.len() as u64).max(left));
        }
        let only_asked = asked && rows(&facts["files"]).is_empty();
        if !(part || only_asked) {
            continue;
        }
        let mut commits = vec![json!({"sha":sha,"subject":subject})];
        commits.extend(rows(&facts["commits"]).iter().cloned());
        facts["commits"] = json!(commits);
        if key == "nativeOpenRun" {
            settle_open(room);
        }
    }
}

/// Undo compares the project with the state right after an edit, so a later
/// commit ends it. It can only follow one of exactly the files of one edit,
/// and never on the main branch.
pub(crate) fn stays(room: &mut Value, sha: &str, branch: &str, paths: &[&str]) {
    let main = matches!(branch, "main" | "master");
    let records = records(room, "nativeCheckpoints");
    let batches: Vec<_> = records
        .iter()
        .map(|record| record["batch"].clone())
        .collect();
    for (record, batch) in records.iter_mut().zip(&batches) {
        let alone = batches.iter().filter(|other| *other == batch).count() == 1;
        let changes = rows(&record["changes"]);
        let exact = changes.len() == paths.len()
            && changes.iter().all(|f| {
                f["undone"] == false && f["path"].as_str().is_some_and(|path| paths.contains(&path))
            });
        if record["fixed"].is_null() && (main || !alone || !exact) {
            record["fixed"] = json!(sha);
        }
    }
}

/// Undo moved the branch back behind this commit.
pub(crate) fn taken_back(room: &mut Value, head: &str) {
    let gone = |sha: &Value| {
        sha.as_str()
            .is_some_and(|sha| !sha.is_empty() && head.starts_with(sha))
    };
    let forget = |commits: &mut Value| {
        if let Some(commits) = commits.as_array_mut() {
            commits.retain(|commit| !gone(&commit["sha"]));
        }
    };
    for key in ["nativeRun", "nativeOpenRun"] {
        if room[key]["facts"].is_object() {
            forget(&mut room[key]["facts"]["commits"]);
        }
    }
    for entry in records(room, "history") {
        if entry["outcome"].is_object() {
            forget(&mut entry["outcome"]["commits"]);
        }
    }
    for record in records(room, "nativeCheckpoints") {
        if gone(&record["fixed"]) {
            record["fixed"] = Value::Null;
        }
    }
}

// The list of earlier runs still shows what was open before.
fn settle_open(room: &mut Value) {
    let result = project_run(room, &room["nativeOpenRun"]);
    let mut earlier = records(room, "history").iter_mut();
    if let Some(entry) = earlier.find(|h| h["id"] == result["id"]) {
        *entry = result;
    }
}

// A list that is not there stays missing. The store refuses an empty value.
fn records<'a>(room: &'a mut Value, key: &str) -> &'a mut [Value] {
    room.get_mut(key)
        .and_then(Value::as_array_mut)
        .map_or(&mut [], Vec::as_mut_slice)
}

/// A writer of this run says that it made one.
pub(crate) fn reported(room: &Value, n: &Value) -> bool {
    rows(&n["steps"])
        .iter()
        .filter(|st| st["role"] == "work" && st["write"] == true)
        .filter_map(|st| outcome::report(room, n, st)["text"].as_str())
        .any(claim::made)
}

#[cfg(test)]
mod tests;
