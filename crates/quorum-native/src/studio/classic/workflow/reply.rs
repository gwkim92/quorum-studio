use super::*;

mod preview;
pub(crate) mod unfinished;
pub(crate) use preview::{Form, readable, stored_report};

pub(super) fn content(raw: &str) -> &str {
    let mut clean = raw.trim();
    if let Some(fenced) = clean
        .strip_prefix("```")
        .and_then(|s| s.strip_suffix("```"))
    {
        clean = fenced.strip_prefix("json").unwrap_or(fenced).trim();
    }
    clean
}

pub(super) fn extract_review_json(raw: &str) -> Option<&str> {
    let clean = content(raw);
    if clean.starts_with('{') && clean.ends_with('}') {
        return Some(clean);
    }
    let mut fence: Option<(char, usize, usize)> = None;
    let mut found: Option<&str> = None;
    let mut outside = String::new();
    let mut offset = 0;
    for chunk in raw.split_inclusive('\n') {
        let line = chunk.strip_suffix('\n').unwrap_or(chunk);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim_start();
        if let Some((marker, width, body_start)) = fence {
            let count = trimmed.chars().take_while(|&c| c == marker).count();
            if count >= width && trimmed[count..].trim().is_empty() {
                let inner = raw[body_start..offset].trim();
                if inner.starts_with('{') && inner.ends_with('}') {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(inner);
                } else {
                    return None;
                }
                fence = None;
            }
        } else if let Some(marker @ ('`' | '~')) = trimmed.chars().next() {
            let width = trimmed.chars().take_while(|&c| c == marker).count();
            if width >= 3 && (marker == '~' || !trimmed[width..].contains('`')) {
                if found.is_some() {
                    return None;
                }
                fence = Some((marker, width, offset + chunk.len()));
            } else {
                outside.push_str(chunk);
            }
        } else {
            outside.push_str(chunk);
        }
        offset += chunk.len();
    }
    if fence.is_some() || checks::has_marker(&outside) {
        return None;
    }
    found
}

pub(super) fn decode(raw: &str) -> Value {
    let clean = content(raw);
    if let Ok(v) = serde_json::from_str::<Value>(clean) {
        if v.is_object()
            && (v["message"].is_string()
                || v["action"].is_string()
                || v["questions"].is_array()
                || v["consultations"].is_array())
        {
            return v;
        }
    }
    let mut lines = clean.lines().collect::<Vec<_>>();
    let mut out = json!({});
    while let Some(line) = lines.last() {
        let line = line.trim().trim_matches(['`', '*', '_']);
        if line.is_empty() {
            lines.pop();
            continue;
        }
        let Some((tag, value)) = line.split_once(char::is_whitespace) else {
            break;
        };
        match tag {
            "HABLYU_DECISION" | "HABLYU_CONSULT" | "HABLYU_QUESTIONS" | "HABLYU_BRIEF"
            | "HABLYU_TASKS" => {
                let Ok(v) = serde_json::from_str::<Value>(value.trim()) else {
                    break;
                };
                if tag == "HABLYU_DECISION" {
                    if !v.is_object() {
                        break;
                    }
                    out = v;
                } else {
                    let key = match tag {
                        "HABLYU_CONSULT" => "consultations",
                        "HABLYU_QUESTIONS" => "questions",
                        "HABLYU_TASKS" => "tasks",
                        _ => "brief",
                    };
                    out[key] = v;
                }
            }
            _ => break,
        }
        lines.pop();
    }
    if out.as_object().is_none_or(|o| o.is_empty()) {
        return Value::Null;
    }
    if !out["message"].is_string() {
        out["message"] = json!(lines.join("\n").trim());
    }
    out
}

// In classic automatic runs, an absent edit report stops as TASK_UNVERIFIED;
// manual CLI runs keep free-form answers unless explicit failures or markers appear.
// Invalid reports, mixed protocols and repeated fields are explicit conflicts.
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct TaskReport {
    message: String,
    status: String,
    reason: String,
    #[serde(default, alias = "blockedNeed")]
    need: String,
}

pub(crate) const RESULT_NEEDS: [&str; 5] =
    ["", "testShell", "fullAccess", "computerUse", "userAction"];

pub(crate) fn valid_outcome(status: &str, reason: &str, need: &str) -> bool {
    match status {
        "done" => reason == "none" && need.is_empty(),
        "blocked" => {
            matches!(
                reason,
                "permission" | "external" | "tool" | "conflict" | "other"
            ) && RESULT_NEEDS.contains(&need)
        }
        _ => false,
    }
}

pub(crate) fn task_result(raw: &str) -> Value {
    let clean = content(raw);
    let invalid = || json!({"status":"unverified"});
    let report = if clean.starts_with('{') {
        // Parse directly into the wire type so duplicate fields are rejected
        // before a generic JSON map could overwrite an earlier value.
        let Ok(report) = serde_json::from_str::<TaskReport>(clean) else {
            return invalid();
        };
        report
    } else {
        let (body, tail) = clean.rsplit_once('\n').unwrap_or(("", clean));
        let mut fields = tail.trim().trim_matches(['`', '*', '_']).split_whitespace();
        if fields.next() != Some("HABLYU_RESULT") {
            return if checks::has_marker(clean) {
                invalid()
            } else {
                Value::Null
            };
        }
        let status = fields.next().unwrap_or("");
        let reason = fields
            .next()
            .unwrap_or(if status == "done" { "none" } else { "other" });
        let need = fields.next().unwrap_or("");
        if fields.next().is_some() || body.trim_start().starts_with('{') {
            return invalid();
        }
        TaskReport {
            message: body.trim().into(),
            status: status.into(),
            reason: reason.into(),
            need: need.into(),
        }
    };
    let consistent = valid_outcome(&report.status, &report.reason, &report.need)
        && (report.status != "done" || !report.message.trim().is_empty());
    if !consistent || checks::has_marker(&report.message) {
        return json!({"message":report.message,"status":"unverified"});
    }
    json!(report)
}

pub(super) fn compact(v: &Value, limit: usize) -> String {
    let source = v
        .as_str()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if source.encode_utf16().count() <= limit {
        return source;
    }
    let mut left = limit - 1;
    let mut result: String = source
        .chars()
        .take_while(|c| {
            if let Some(next) = left.checked_sub(c.len_utf16()) {
                left = next;
                true
            } else {
                false
            }
        })
        .collect();
    result.push('…');
    result
}
pub(super) fn questions(row: &mut Value, d: &Value) {
    let raw = rows(&d["questions"]);
    let aligned = rows(&d["questionOptions"]).len() == raw.len();
    let mut questions = Vec::new();
    let mut choices = Vec::new();
    for (i, q) in raw.iter().enumerate() {
        let text = answers::question(if q.is_string() { q } else { &q["question"] });
        if text.is_empty() || questions.contains(&text) {
            continue;
        }
        let opts = if q.is_object() {
            rows(&q["options"])
        } else if aligned {
            rows(&d["questionOptions"][i])
        } else {
            &[]
        };
        let mut list = Vec::new();
        for option in opts {
            let text = answers::option(option);
            if !text.is_empty() && !list.contains(&text) {
                list.push(text);
            }
            if list.len() == 3 {
                break;
            }
        }
        questions.push(text);
        choices.push(list);
        if questions.len() == 3 {
            break;
        }
    }
    if !questions.is_empty() {
        row["questions"] = json!(questions);
    }
    if choices.iter().any(|v| !v.is_empty()) {
        row["questionOptions"] = json!(choices);
    }
}

pub(crate) fn plan_question(raw: &str) -> bool {
    let d = decode(raw);
    !rows(&d["questions"]).is_empty() && rows(&d["tasks"]).is_empty()
}
pub(crate) fn ask_plan(
    room: &mut Value,
    index: usize,
    raw: &str,
    usage: Option<Value>,
) -> Result<()> {
    let d = decode(raw);
    let n = &mut room["nativeRun"];
    let mut row = message(
        input(&n["steps"][index], "agent", 12)?,
        &bounded(&d["message"], 48000),
    );
    questions(&mut row, &d);
    if rows(&row["questions"]).is_empty() {
        return Err("INVALID_PLAN");
    }
    row["runId"] = n["id"].clone();
    row["nativeBatch"] = n["batch"].clone();
    row["coordinator"] = json!(true);
    if let Some(usage) = usage {
        row["nativeUsage"] = usage;
    }
    n["steps"][index]["status"] = json!("done");
    n["awaitingReply"] = json!(true);
    if n["worktree"].is_null() && !rows(&n["steps"]).iter().any(|st| st["write"] == true) {
        n["write"] = json!(false);
        n["requiresEdit"] = json!(false);
        n["isolated"] = json!(false);
        for key in [
            "nativeAccess",
            "verifyCommand",
            "projectHooks",
            "mcp",
            "parallelWorktrees",
        ] {
            n[key] = Value::Null;
        }
    }
    array(&mut room["messages"])?.push(row);
    sync(room)
}

// Peer reports share one prompt budget. A few long reports get more room; a
// cut report is marked and the stored message keeps the full text.
const RELAY_BUDGET: usize = 24000;
const RELAY_COUNT: usize = 12;
const RELAY_MAX: usize = 12000;

/// Stored messages use author, relayed snapshots use agent. ACP notices
/// are only ambiguous on old Antigravity records without a receipt.
pub(super) fn received(m: &Value) -> bool {
    let Some(text) = m["text"].as_str().filter(|t| !t.trim().is_empty()) else {
        return false;
    };
    m["received"].as_bool().unwrap_or_else(|| {
        m.get("author").unwrap_or(&m["agent"]) != "anti" || !agent::legacy_anti_notice(text)
    })
}

fn omission(count: usize) -> String {
    format!("\n…(이하 {count}자 생략. 원본은 대화 기록에 보존됩니다)")
}

pub(super) fn relay(m: &Value, limit: usize) -> Value {
    // A second clarification can carry a previously shortened report. Keep
    // its original length and replace the notice instead of nesting notices.
    let mut full = m["text"].as_str().unwrap_or_default().trim();
    let ok = received(m);
    let agent = m.get("author").unwrap_or(&m["agent"]);
    let mut out = json!({"agent":agent,"received":ok});
    if !ok {
        out["text"] = json!(bounded(&m["text"], 300));
        return out;
    }
    let cached = m["author"].is_null() && m["truncated"] == true;
    if cached {
        full = full
            .rsplit_once("\n…(이하 ")
            .map_or(full, |(prefix, _)| prefix);
    }
    let available = full.chars().count();
    let length = if cached {
        available.max(m["length"].as_u64().unwrap_or_default() as usize)
    } else {
        available
    };
    let keep = available.min(limit);
    if length == keep {
        out["text"] = json!(full);
        return out;
    }
    let mut text: String = full.chars().take(keep).collect();
    text.push_str(&omission(length - keep));
    out["text"] = json!(text);
    out["truncated"] = json!(true);
    out["length"] = json!(length);
    out
}

fn relay_note(failed: bool, cut: bool) -> &'static str {
    match (failed, cut) {
        (true, true) => {
            "\nreceived가 false인 항목은 응답을 받지 못한 참여자이므로 그 의견으로 인용하지 마세요. truncated가 true인 항목은 일부만 전달됐으니 생략된 부분을 추측하지 마세요."
        }
        (true, false) => {
            "\nreceived가 false인 항목은 응답을 받지 못한 참여자이므로 그 의견으로 인용하지 마세요."
        }
        (false, true) => {
            "\ntruncated가 true인 항목은 일부만 전달됐으니 생략된 부분을 추측하지 마세요."
        }
        (false, false) => "",
    }
}

// Charge short reports and failure notices first. Longer reports then split
// the remaining space equally, regardless of their position in the history.
fn reports(picked: &[&Value]) -> (Vec<Value>, &'static str) {
    let mut items: Vec<_> = picked.iter().map(|m| relay(m, RELAY_MAX)).collect();
    let failed = items.iter().any(|v| v["received"] == false);
    let cut = items.iter().any(|v| v["truncated"] == true);
    let note = relay_note(failed, cut);
    let mut order: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, item)| (item["text"].as_str().unwrap_or_default().chars().count(), i))
        .collect();
    if order.iter().map(|(len, _)| len).sum::<usize>() + note.chars().count() <= RELAY_BUDGET {
        return (items, note);
    }
    let note = relay_note(failed, true);
    let mut remaining = RELAY_BUDGET - note.chars().count();
    order.sort_unstable();
    for (pos, (len, index)) in order.into_iter().enumerate() {
        let slot = remaining / (items.len() - pos);
        if len > slot {
            let item = &mut items[index];
            let length = item["length"].as_u64().map_or(len, |n| n as usize);
            // The digit count of the full length bounds that of the omitted tail.
            *item = relay(item, slot.saturating_sub(omission(length).chars().count()));
        }
        remaining -= items[index]["text"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .count();
    }
    (items, note)
}

fn completed_peer(n: &Value, m: &Value) -> bool {
    m["opinion"] == true
        && m["nativeStep"] == m["stepId"]
        && m["taskId"].is_null()
        && rows(&n["steps"]).iter().any(|s| {
            s["status"] == "done" && s["stepId"] == m["stepId"] && s["agent"] == m["author"]
        })
}

// A team clarification can fill just one missing opinion. Never include
// both a fresh consultation and an older snapshot for the same peer.
fn consultations(n: &Value) -> impl Iterator<Item = &Value> {
    rows(&n["steps"]).iter().filter(|s| {
        s["stepId"]
            .as_str()
            .is_some_and(|id| id.starts_with("consult-"))
    })
}

fn carried_opinions(n: &Value) -> impl Iterator<Item = &Value> {
    rows(&n["priorOpinions"]).iter().rev().filter(|m| {
        completed_exchange(m) && received(m) && !consultations(n).any(|s| s["agent"] == m["agent"])
    })
}

// Keep only successful opinions for deciding whether the next plan can skip
// consultations. A question-only turn can inherit the previous snapshot.
pub(super) fn prior_opinions(room: &Value) -> Value {
    let prior = &room["nativeRun"];
    let mut current = rows(&room["messages"])
        .iter()
        .rev()
        .filter(|m| {
            m["opinion"] == true
                && m["taskId"].is_null()
                && request_message(prior, m)
                && (m["runId"] == prior["id"] || completed_peer(prior, m))
        })
        .peekable();
    // Older runs without step identities cannot safely merge snapshots.
    let unknown_peers = consultations(prior).next().is_none() && current.peek().is_some();
    let mut peers: Vec<_> = current
        .filter(|m| completed_exchange(m) && received(m))
        .chain(carried_opinions(prior).filter(|_| !unknown_peers))
        .take(RELAY_COUNT)
        .collect();
    peers.reverse();
    Value::Array(reports(&peers).0)
}

/// Peers whose consult step finished with a received opinion in this request.
fn reviewers(room: &Value) -> Vec<Value> {
    let n = &room["nativeRun"];
    let mut peers = Vec::new();
    for s in consultations(n) {
        if s["status"] != "done" || peers.contains(&s["agent"]) {
            continue;
        }
        let answered = rows(&room["messages"]).iter().any(|m| {
            m["author"] == s["agent"]
                && m["stepId"] == s["stepId"]
                && completed_exchange(m)
                && request_message(n, m)
                && received(m)
        });
        if answered {
            peers.push(s["agent"].clone());
        }
    }
    peers
}

pub(super) fn context(room: &Value, st: &Value, previous: &mut String) {
    let n = &room["nativeRun"];
    unfinished::context(n, st, previous);
    if !rows(&st["steering"]).is_empty() {
        previous.push_str(&format!(
            "\n현재 요청에 추가한 사용자 지시입니다. 기존 권한은 유지합니다.\n{}",
            st["steering"]
        ));
    }
    let carried_team = n["mode"] == "team" && n["priorOpinions"].is_array();
    let carried = n["carriedFrom"].is_string();
    let review = st["role"] == "review";
    let mut picked: Vec<_> = rows(&room["messages"])
        .iter()
        .rev()
        .filter(|m| {
            let opinion = m["opinion"] == true
                || m["stepId"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("consult-"));
            // A note that no editor got yet is no part of what was done.
            let steering = review && m["steering"] == true && !steering::undelivered(m);
            // Most historical messages cannot be relayed. Only check lineage
            // and visibility for candidates, including legacy consultations.
            if !opinion && !steering && !carried {
                return false;
            }
            if request_message(n, m) {
                if steering {
                    return true;
                }
                // Earlier attempts' peers belong only to the conclusion or
                // plan that depends on them, never a re-run peer's own prompt.
                return opinion
                    && (m["runId"] == n["id"]
                        || ((st["stepId"] == "conclude"
                            || st["role"] == "plan"
                            || (n["mode"] == "discuss" && st["stepId"] == "answer"))
                            && rows(&st["dependsOn"]).contains(&m["stepId"])
                            && completed_peer(n, m)));
            }
            // A team answer uses its bounded snapshot below. Do not also
            // inject those same opinions from the preceding run or batch.
            carried
                && m["taskId"].is_null()
                && !(carried_team && opinion)
                && (m["runId"] == n["carriedFrom"]
                    || (opinion
                        && n["carriedBatch"].is_string()
                        && m["nativeBatch"] == n["carriedBatch"]))
        })
        .filter(|m| completed_exchange(m))
        .chain(carried_opinions(n).filter(|_| carried_team))
        .take(RELAY_COUNT)
        .collect();
    picked.reverse();
    let (mut exchanges, note) = reports(&picked);
    for (item, m) in exchanges.iter_mut().zip(picked) {
        if item["received"] == true {
            item["questions"] = m["questions"].clone();
            item["questionOptions"] = m["questionOptions"].clone();
            item["observations"] = m["observations"].clone();
        }
    }
    let observation = n["priorObservation"]
        .as_str()
        .filter(|_| n["mode"] == "team");
    if !exchanges.is_empty() || n["priorRequest"].is_string() || observation.is_some() {
        previous.push_str(&format!(
            "\n이전 요청, 팀 의견과 관찰 기록입니다. 이번 사용자 답변을 반영하고 이미 받은 답을 다시 묻지 마세요.{note}\n{}",
            json!({"request":n["priorRequest"],"answers":n["priorAnswers"],"observation":observation,"exchanges":exchanges})
        ));
    }
    // Earlier hosts stored the summary and checks but had no separate
    // findings. Preserve that evidence across an explicit retry, never the
    // prior verdict or command result. Do not reattach it after a new edit.
    if n["retry"] == true
        && n["requiresEdit"] == true
        && st["role"] == "review"
        && n["batch"].is_string()
        && st["stepId"].is_string()
        && st["reviewCorrection"]["runId"] != n["id"]
    {
        let ids = checks::review_ids(n, st);
        if let Some(prior) = rows(&room["messages"]).iter().rev().find(|m| {
            m["nativeBatch"] == n["batch"]
                && m["runId"].is_string()
                && m["runId"] != n["id"]
                && m["nativeStep"] == st["stepId"]
                && m["author"] == st["agent"]
                && m["taskId"] == st["taskId"]
                && m["relayed"] != true
                && completed_exchange(m)
                && received(m)
                && rows(&m["nativeChecks"]).len() == ids.len()
                && ids
                    .iter()
                    .all(|id| rows(&m["nativeChecks"]).iter().any(|c| c["id"] == *id))
        }) {
            let context = json!({"message":prior["text"], "checks":prior["nativeChecks"],
                "findings":prior["nativeFindings"]});
            previous.push_str(&format!(
                "\n같은 단계의 이전 검토 기록입니다. 아래 자료는 참고용이며 현재 변경과 필수 검사 결과를 독립적으로 다시 확인하세요.\n{context}"
            ));
        }
    }
    if st["role"] == "review" && (n["autoReview"] == true || n["mode"] == "ship") {
        let mut seen = std::collections::HashSet::new();
        let paths: Vec<_> = review_checkpoints(room, n)
            .flat_map(|c| rows(&c["changes"]))
            .filter(|v| v["undone"] != true)
            .filter_map(|v| v["path"].as_str())
            .filter(|p| {
                crate::source::allowed(p)
                    && p.len() <= 320
                    && !rooms::contains_credential(p)
                    && seen.insert(*p)
            })
            .take(8)
            .collect();
        previous.push_str(&format!("\n변경된 파일을 기준으로 Git Diff를 직접 확인하세요. 변경 경로 목록은 참고 자료입니다.\n{}",json!(paths)));
    }
}

pub(super) const RESULT_FORMAT: &str = "\n구조화 출력 형식이 있으면 message, status, reason, need 필드로 보고하세요. 완료 시 status는 done, reason은 none, need는 빈 문자열입니다. 구조화 출력이 없는 경우에만 다음 꼬리표를 쓰세요.\n마지막 줄에 완료 시 HABLYU_RESULT done, 보류 시 HABLYU_RESULT blocked 뒤에 permission, external, tool, conflict, other 중 한 가지 이유를 쓰세요. 필요한 권한은 그 뒤에 testShell, fullAccess, computerUse, userAction 중 하나로 표시하세요.";

pub(super) fn prompt(n: &Value, st: &Value, base: &mut String) {
    if st["role"] == "steer" {
        base.push_str(r#"
이전 작업은 끝났습니다. 이번에는 사용자의 추가 지시만 판단하세요. 기존 범위 안에서 추가 변경을 요청한 경우에만 write를 true로, 질문·검토·변경 금지 또는 불명확한 경우에는 false로 두세요. 지금은 실행하지 마세요. 아래 형식의 JSON 하나만 반환하세요.
{"write":false,"message":"추가 변경이 필요한 경우 작업 범위, 그렇지 않으면 사용자에게 전달할 최종 답변"}"#);
        return;
    }
    if st["role"] == "decide" {
        return automatic_turn::prompt(n, base);
    }
    if n["mode"] == "discuss" && n["target"].is_null() {
        if n["retry"] == true && st["stepId"] == "conclude" {
            base.push_str("\n이전 실행의 결론은 자문이 누락됐을 수 있습니다. 이번에 전달된 참여자별 의견과 근거를 각각 확인하고 누락된 내용을 보완하여 결론을 다시 정리하세요.");
        }
        base.push_str("\n선택이 꼭 필요할 때만 마지막 줄에 HABLYU_QUESTIONS [{\"question\":\"질문\",\"options\":[\"후보1\",\"후보2\"]}]를 쓰세요. 질문별로 최대 세 가지 후보를 제안하세요.");
        if st["stepId"] == "answer" && rows(&n["steps"]).len() == 1 && rows(&n["pool"]).len() > 1 {
            base.push_str(&format!("\n필요하면 진행자를 제외한 참여자 {} 중 자문할 사람을 골라 마지막 줄에 HABLYU_CONSULT [{{\"agent\":\"ID\",\"question\":\"질문\"}}]를 쓰세요.",n["pool"]));
        }
    }
    if st["role"] == "plan" {
        base.push_str("\n이번 계획은 message, tasks, requirements, questions, questionOptions를 포함한 JSON으로 반환하세요. summary와 reviewer는 생략하고 각 과제는 write 대신 phase(implement 또는 verify)를 사용하세요. computerUse는 false입니다. 사용자 결정이 필요하지 않으면 questions와 questionOptions는 빈 배열입니다.");
        requirements::plan_prompt(n, base);
    }
    if n["mode"] == "team" && st["role"] == "plan" {
        base.push_str("\n사용자 결정이 꼭 필요하다면 작업은 시작하지 말고 {\"message\":\"안내\",\"tasks\":[],\"requirements\":[],\"questions\":[\"질문\"],\"questionOptions\":[[\"선택지\"]]}를 반환하세요.");
    }
    if st["write"] == true {
        requirements::prompt(n, st, base);
        base.push_str("\n막힌 방법과 요청 자체를 구분하세요. 기존 작업과 성공한 검사를 보존하고 실제로 남은 목표, 제한 조건, 현재 도구와 작업 지침을 대조하세요. 한 경로가 다른 변경과 충돌하면 같은 범위에서 목표를 달성할 다른 경로를 확인하세요. 안전하고 검증 가능한 방법이 있으면 직접 적용하고 결과를 확인하세요. 이미 실행했거나 결과가 불명확한 작업은 다시 실행하지 마세요. 거절된 작업을 다른 방법으로 우회하지 마세요. 해결할 수 없을 때만 충돌 근거, 살펴본 대안과 그 한계, 완료한 부분, 남은 최소 조치를 보고하세요. 사용자만 결정할 수 있는 사항이 있을 때만 need=userAction으로 두세요.");
        base.push_str(RESULT_FORMAT);
        base.push_str("\n수정을 마쳤지만 테스트만 실행하지 못했다면 보류가 아니라 완료로 보고하고, 실행하지 못한 검사를 답에 적으세요. 이어지는 검토가 그 결과를 확인합니다.");
    }
}

/// Votes and the second reading of a request are for the host alone.
pub(crate) fn internal_step(n: &Value, st: &Value) -> bool {
    match st["role"].as_str() {
        Some("decide") => delivery::checking(n),
        Some("steer") => false,
        _ => protocol_step(n, st),
    }
}

/// What a reply without a given form tells the host. JSON in it is for the
/// person, unless the whole reply is an answer to the host.
fn decode_free(raw: &str) -> Value {
    let clean = content(raw);
    match serde_json::from_str::<Value>(clean) {
        Ok(v) if !preview::answers_the_host(&v, clean.len() < raw.trim().len()) => Value::Null,
        _ => decode(raw),
    }
}

/// The coordinator's words until the host accepts or rejects the decision.
pub(crate) fn draft_step(n: &Value, st: &Value) -> bool {
    match st["role"].as_str() {
        Some("decide" | "steer") => !internal_step(n, st),
        Some("plan") => n["automatic"] == true,
        _ => false,
    }
}

pub(crate) fn mark_discussion(n: &Value, st: &Value, row: &mut Value) {
    if n["classic"] != true || n["demo"] == true || n["mode"] == "consensus" {
        return;
    }
    if st["stepId"]
        .as_str()
        .is_some_and(|s| s.starts_with("consult-"))
    {
        row["nativeStep"] = st["stepId"].clone();
        row["opinion"] = json!(true);
        row["relayed"] = json!(true);
    } else if n["mode"] == "discuss" && n["target"].is_null() {
        row["coordinator"] = json!(true);
    }
}

fn record_review(row: &mut Value, report: &Value) {
    for (source, target) in [("checks", "nativeChecks"), ("findings", "nativeFindings")] {
        if report[source].is_array() {
            row[target] = report[source].clone();
            if source == "checks" {
                for check in row[target].as_array_mut().into_iter().flatten() {
                    if let Some(fields) = check.as_object_mut() {
                        fields.shift_remove("verificationId");
                    }
                }
            }
        }
    }
}

fn display_report(row: &mut Value, report: &Value) {
    if let Some(message) = report["message"].as_str() {
        row["text"] = json!(bounded(&report["message"], 48000));
        // Preserve the transport result before the structured envelope is
        // discarded. A quoted ACP diagnostic is just part of this message.
        if row["author"] == "anti" && row["received"].is_null() {
            row["received"] = json!(!message.trim().is_empty());
        }
    }
}

pub(super) fn interpret(room: &mut Value, index: usize, row: &mut Value) -> Result<()> {
    let n = &room["nativeRun"];
    let st = n["steps"][index].clone();
    if n["demo"] == true || n["mode"] == "consensus" {
        return Ok(());
    }
    let raw = row["text"].as_str().unwrap_or("").trim().to_owned();
    let editing = n["requiresEdit"] == true && st["role"] == "work" && st["write"] != false;
    if n["classic"] != true {
        // Manual CLI work can still return a free-form answer. If the
        // provider explicitly submits a result, respect its failure too.
        if editing
            && (checks::has_marker(&raw)
                || serde_json::from_str::<Value>(content(&raw))
                    .is_ok_and(|o| o.get("status").is_some()))
        {
            apply_task(
                &mut room["nativeRun"]["steps"][index],
                row,
                &task_result(&raw),
            );
        } else if n["requiresEdit"] == true && st["role"] == "review" {
            let d = extract_review_json(&raw)
                .map(decode)
                .unwrap_or_else(|| decode(&raw));
            display_report(row, &d);
            record_review(row, &d);
        }
        return Ok(());
    }
    // A failed or empty consult is not a review, even if its step finished.
    let peers = reviewers(room);
    let n = &mut room["nativeRun"];
    let form = Form::of(n, &st);
    let d = match form {
        Form::Work => task_result(&raw),
        Form::Review => extract_review_json(&raw)
            .map(decode)
            .unwrap_or_else(|| decode(&raw)),
        Form::Free => decode_free(&raw),
        _ => decode(&raw),
    };
    if d["message"].is_string() {
        display_report(row, &d);
    } else {
        row["text"] = json!(preview::undecoded(&raw, form));
    }
    mark_discussion(n, &st, row);
    if row["coordinator"] == true {
        if st["stepId"] == "answer"
            && rows(&n["steps"]).len() == 1
            && !rows(&d["consultations"]).is_empty()
        {
            let next = automatic_turn::consultations(n, &d)?;
            array(&mut n["steps"])?.extend(next);
        } else {
            questions(row, &d);
            n["awaitingReply"] = json!(!rows(&row["questions"]).is_empty());
            if !peers.is_empty() {
                row["reviewedBy"] = json!(peers);
            }
        }
    }
    if st["role"] == "review" && n["requiresEdit"] == true {
        record_review(row, &d);
        if st["requirementIds"].is_array() {
            let attempt = n["id"].clone();
            requirements::record(&mut n["steps"][index], &d["checks"], attempt);
        }
        if row["nativeReview"] != true {
            n["steps"][index]["resultStatus"] = json!("unverified");
            row["taskStatus"] = json!("unverified");
        } else {
            n["steps"][index]["resultStatus"] = json!("done");
        }
    }
    if st["write"] == true {
        apply_task(&mut n["steps"][index], row, &d);
    }
    Ok(())
}

fn apply_task(step: &mut Value, row: &mut Value, d: &Value) {
    let status = d["status"].as_str().unwrap_or("");
    if status == "blocked" {
        row["blockedReason"] = d["reason"].clone();
        step["blockedReason"] = d["reason"].clone();
        if d["need"] != "" {
            step["blockedNeed"] = d["need"].clone();
            row["blockedNeed"] = d["need"].clone();
        }
        step["resultStatus"] = json!("blocked");
        row["taskStatus"] = json!("blocked");
    } else if status != "done" {
        step["resultStatus"] = json!("unverified");
        row["taskStatus"] = json!("unverified");
    } else {
        step["resultStatus"] = json!("done");
    }
}

pub(crate) fn result_error(room: &Value, index: usize) -> Option<&'static str> {
    let n = &room["nativeRun"];
    let step = &n["steps"][index];
    match step["resultStatus"].as_str() {
        Some("blocked") => Some("TASK_BLOCKED"),
        Some("unverified") if step["role"] == "work" => Some("TASK_UNVERIFIED"),
        _ => None,
    }
}

// Both structured CLIs use the same strict objects. Every nested property is
// required, including arrays which are empty for an unused action.
pub(super) fn object(properties: Value) -> Value {
    let required = properties
        .as_object()
        .expect("schema fields")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
pub(crate) fn review_schema(n: &Value, st: &Value) -> Option<Value> {
    if st["role"] != "review"
        || n["requiresEdit"] != true
        || st["write"] == true
        || n["demo"] == true
        || n["remote"] == true
        || n["computerUse"] == true
        || st["agent"] == "anti"
    {
        return None;
    }
    Some(ReviewSpec::new(n, st).schema())
}

pub(crate) fn schema(n: &Value, st: &Value) -> Option<Value> {
    if n["demo"] == true || n["remote"] == true || n["computerUse"] == true || st["agent"] == "anti"
    {
        return None;
    }
    let string = json!({"type":"string"});
    if st["role"] == "steer" {
        return Some(object(json!({"message":string,"write":{"type":"boolean"}})));
    }
    let strings = json!({"type":"array","items":string});
    let boolean = json!({"type":"boolean"});
    let agent = json!({"type":"string","enum":n["pool"]});
    let discussion = st["stepId"] == "answer" || st["stepId"] == "conclude";
    let deciding = st["role"] == "decide";
    if st["role"] == "plan"
        || deciding
        || discussion && n["mode"] == "discuss" && n["target"].is_null() && n["named"] != true
    {
        let mut properties = json!({"message":string,"questions":strings,"questionOptions":{"type":"array","items":strings}});
        if deciding || discussion {
            properties["consultations"] =
                json!({"type":"array","items":object(json!({"agent":agent,"question":string}))});
        }
        if deciding || st["role"] == "plan" {
            let task = object(
                json!({"agent":agent,"title":string,"instruction":string,"stepId":string,"scope":{"type":"string","enum":["workspace","external"]},"phase":{"type":"string","enum":["implement","verify"]},"dependsOn":strings,"computerUse":boolean}),
            );
            properties["tasks"] = json!({"type":"array","items":task});
            if !deciding || !delivery::routing(n) {
                properties["requirements"] = requirements::schema();
            }
        }
        if deciding {
            properties["action"] = json!({"type":"string","enum":automatic_turn::offered(n)});
            properties["taskId"] = string.clone();
            properties["write"] = if n["mayEdit"] == true {
                boolean.clone()
            } else {
                json!({"type":"boolean","enum":[false]})
            };
            properties["computerUse"] = json!({"type":"boolean","enum":[false]});
            properties["planTaskIds"] = strings;
            properties["preset"] =
                json!({"type":"string","enum":["","general","review","architecture","redteam"]});
            properties["participants"] = json!({"type":"array","items":agent.clone()});
            properties["temporaryRoles"] = json!({
                "type":"array",
                "items":object(json!({"agent":agent,"role":string}))
            });
            let files = earlier_files::offered(n)
                .into_iter()
                .map(|f| f["id"].clone());
            let files: Vec<_> = files.collect();
            if !files.is_empty() && !delivery::routing(n) {
                properties["files"] =
                    json!({"type":"array","items":{"type":"string","enum":files}});
            }
            if n["uncommitted"].is_object() && !delivery::routing(n) {
                properties["commit"] = json!({"type":"boolean"});
            }
        }
        return Some(object(properties));
    }
    if st["write"] == true {
        return Some(object(
            json!({"message":string,"status":{"type":"string","enum":["done","blocked"]},"reason":{"type":"string","enum":["none","permission","external","tool","conflict","other"]},"need":{"type":"string","enum":RESULT_NEEDS}}),
        ));
    }
    if n["mode"] == "consensus"
        && st["stepId"]
            .as_str()
            .is_some_and(|id| id.starts_with("vote-"))
    {
        return Some(object(
            json!({"vote":{"type":"string","enum":["approve","concern","block"]},"summary":string,"confidence":{"type":"string","enum":["high","medium","low"]},"conditions":strings,"critiques":strings}),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_len(item: &Value) -> usize {
        item["text"].as_str().unwrap().chars().count()
    }

    #[test]
    fn a_report_the_host_cannot_decode_never_reaches_the_chat_as_json() {
        let mut room = json!({"nativeRun":{"classic":true,"requiresEdit":true,"mode":"work","steps":[
            {"agent":"anti","stepId":"execute","role":"work","write":true},
            {"agent":"anti","stepId":"check","role":"review","write":false},
            {"agent":"anti","stepId":"answer","role":"work","write":false}
        ]}});
        for (index, raw, shown) in [
            // Two required fields are missing, or the reply was cut off.
            (
                0,
                r#"{"message":"고쳤습니다.","status":"done"}"#,
                "고쳤습니다.",
            ),
            (0, r#"{"message":"고치는 "중"#, "고치는 "),
            (
                1,
                "검토했습니다.\n{\"message\":\"통과\",\"verdict\":\"PASS\",\"checks\":[]}",
                "검토했습니다.\n\n통과",
            ),
            // A plain question can be answered with JSON.
            (2, r#"{"name":"shop"}"#, r#"{"name":"shop"}"#),
        ] {
            let mut row = json!({"author":"anti","text":raw});
            interpret(&mut room, index, &mut row).unwrap();
            assert_eq!(row["text"], shown);
        }
        let mut row = json!({"author":"codex","text":r#"{"status":"done","reason":"none"}"#});
        interpret(&mut room, 0, &mut row).unwrap();
        assert!(!row["text"].as_str().unwrap().contains(['{', '"']));
        assert_eq!(row["taskStatus"], "unverified");
    }

    #[test]
    fn an_answer_that_begins_with_json_is_stored_complete() {
        let mut room = json!({"nativeRun":{"classic":true,"mode":"discuss","named":true,
            "pool":["codex","claude","anti"],"steps":[]}});
        let fence = "```json\n{ \"message\": \"Not found\", \"code\": 404 }\n```";
        for agent in ["codex", "claude", "anti"] {
            for id in ["answer", "consult-1"] {
                room["nativeRun"]["steps"] = json!([{"agent":agent,"stepId":id,"role":"work"}]);
                for text in [
                    format!("{fence}\n\n찾는 주문이 없으면 위와 같이 응답합니다."),
                    format!("```\n{{ \"summary\": \"A\" }}\n```\n둘째입니다.\n{fence}"),
                    fence.to_owned(),
                    r#"{"message":"안녕"} 형식으로 보내면 됩니다."#.to_owned(),
                    "{\"message\":\"시작\"}\n{\"message\":\"실패\"}".to_owned(),
                    r#"{"title":"회의","summary":"배포 일정","questions":["언제?"]}"#.to_owned(),
                    r#"{"to":"고객","message":"늦어집니다"}"#.to_owned(),
                ] {
                    let mut row = json!({"author":agent,"text":text});
                    interpret(&mut room, 0, &mut row).unwrap();
                    assert_eq!(row["text"], text, "{agent} {id}");
                    assert!(row["questions"].is_null());
                }
                // The form of an answer to the host still counts as one.
                let answer = json!({"message":"어느 쪽인가요?","questions":["배포할까요?"]});
                let mut row = json!({"author":agent,"text":answer.to_string()});
                interpret(&mut room, 0, &mut row).unwrap();
                assert_eq!(row["text"], "어느 쪽인가요?");
                assert_eq!(row["questions"].is_array(), id == "answer");
            }
        }
        room["nativeRun"] = json!({"classic":true,"requiresEdit":true,"mode":"work",
            "steps":[{"agent":"anti","stepId":"execute","role":"work","write":true}]});
        let text = r#"{ "message": "Not found" } 를 돌려주도록 바꿨습니다."#;
        let mut row = json!({"author":"anti","text":format!("{text}\nHABLYU_RESULT done")});
        interpret(&mut room, 0, &mut row).unwrap();
        assert_eq!(row["text"], text);
    }

    #[test]
    fn quoted_acp_notices_survive_relay_but_legacy_anti_failures_do_not() {
        let text = format!("Example diagnostic\n{}", agent::ACP_NOT_FOUND);
        for author in ["claude", "codex", "user"] {
            let message = json!({"author":author,"text":text});
            let snapshot = relay(&message, RELAY_MAX);
            assert!(received(&snapshot));
            assert_eq!(snapshot["text"], text);
        }
        assert!(!received(&json!({"author":"anti","text":text})));
        assert!(!received(&json!({"agent":"anti","text":text})));
        assert!(!received(
            &json!({"author":"claude","received":false,"text":text})
        ));
        assert!(!received(
            &json!({"author":"anti","received":true,"text":" "})
        ));

        let mut room = json!({"nativeRun":{"classic":true,"steps":[
            {"agent":"anti","stepId":"consult-anti","write":false}
        ]}});
        let mut row = json!({"author":"anti","text":json!({"message":text}).to_string()});
        interpret(&mut room, 0, &mut row).unwrap();
        assert_eq!(row["text"], text);
        assert!(received(&row));
        assert!(received(&relay(&row, RELAY_MAX)));
    }

    #[test]
    fn relay_budget_includes_notices_for_one_to_twelve_reports() {
        for count in [1, 2, 3, 10, 11, 12] {
            let source: Vec<_> = (0..count)
                .map(|i| json!({"author":format!("peer-{i}"),"text":"한🌏".repeat(7500)}))
                .collect();
            let (items, note) = reports(&source.iter().collect::<Vec<_>>());
            let total = items.iter().map(text_len).sum::<usize>() + note.chars().count();
            assert_eq!(items.len(), count);
            assert!(total <= RELAY_BUDGET, "{count} reports: {total}");
            if count > 1 {
                assert!(total >= RELAY_BUDGET - count);
            }
            for (i, item) in items.iter().enumerate() {
                assert_eq!(item["agent"], source[i]["author"]);
                assert_eq!(item["length"], 15000);
                let text = item["text"].as_str().unwrap();
                let (prefix, _) = text.split_once("\n…(이하 ").unwrap();
                let kept = prefix.chars().count();
                assert_eq!(text, format!("{prefix}{}", omission(15000 - kept)));
                assert!(kept.abs_diff((RELAY_BUDGET / count).min(RELAY_MAX)) < 100);
                assert_eq!(text_len(&source[i]), 15000);
            }
        }
    }

    #[test]
    fn relay_redistributes_unused_short_and_failed_shares() {
        let long = json!({"author":"claude","text":"긴".repeat(15000)});
        let mut source = vec![long.clone()];
        source.extend((0..9).map(|_| json!({"author":"anti","text":"짧은 답변"})));
        source.push(json!({"author":"anti","text":"⚠ Individual quota reached. Try later."}));
        source.push(long);
        let (items, note) = reports(&source.iter().collect::<Vec<_>>());
        assert!(items.iter().map(text_len).sum::<usize>() + note.chars().count() <= RELAY_BUDGET);
        assert!(text_len(&items[0]) > 11500 && text_len(&items[11]) > 11500);
        assert!(text_len(&items[0]).abs_diff(text_len(&items[11])) <= 2);
        assert!(items[1..10].iter().all(|m| m["text"] == "짧은 답변"));
        assert_eq!(items[10]["received"], false);
        assert!(note.contains("received") && note.contains("truncated"));
    }

    #[test]
    fn team_answer_shares_one_budget_with_cached_opinions_and_new_exchanges() {
        let mut room = json!({"id":"r","coordinator":"codex","workspace":"/project",
            "messages":[],"history":[],"tasks":[],
            "nativeRun":{"classic":true,"id":"prior","batch":"b","mode":"team",
                "text":"팀 작업","status":"done","awaitingReply":true}});
        let messages = array(&mut room["messages"]).unwrap();
        for i in 0..14 {
            messages.push(
                json!({"author":"claude","opinion":true,"runId":"prior","nativeBatch":"b",
                "text":format!("peer-{i:02}|{}", "동".repeat(15000))}),
            );
        }
        messages.extend([
            json!({"author":"anti","opinion":true,"runId":"prior","nativeBatch":"b",
                "text":"⚠ NOT_FOUND (code 404): Requested entity was not found."}),
            json!({"author":"codex","runId":"prior","nativeBatch":"b","text":"질문",
                "questions":["어느 쪽인가요?"],"questionOptions":[["첫째","둘째"]]}),
        ]);
        let original = room["messages"].clone();
        let mut next = prepare(
            &room,
            &json!({"mode":"team","text":"둘째"}),
            true,
            Path::new("/project"),
        )
        .unwrap();
        assert_eq!(room["messages"], original);
        let prior = rows(&next["priorOpinions"]);
        assert_eq!(prior.len(), RELAY_COUNT);
        assert!(prior.iter().map(text_len).sum::<usize>() <= RELAY_BUDGET);
        assert!(prior[0]["text"].as_str().unwrap().starts_with("peer-02|"));
        assert!(
            prior
                .iter()
                .all(|m| m["received"] == true && m["length"] == 15008)
        );
        next["id"] = json!("next");
        array(&mut room["messages"])
            .unwrap()
            .push(json!({"runId":"next","nativeBatch":next["batch"],
            "author":"anti","opinion":true,"text":format!("fresh|{}", "새".repeat(15000))}));
        room["nativeRun"] = next;
        let mut prompt = String::new();
        context(&room, &json!({"role":"plan"}), &mut prompt);
        let payload: Value = serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
        let items = rows(&payload["exchanges"]);
        assert_eq!(items.len(), RELAY_COUNT);
        assert!(items.iter().map(text_len).sum::<usize>() <= RELAY_BUDGET);
        assert!(prompt.contains("어느 쪽인가요?") && prompt.contains("둘째"));
        assert!(!prompt.contains("NOT_FOUND") && !prompt.contains("peer-03|"));
        assert_eq!(prompt.matches("fresh|").count(), 1);
        for i in 4..14 {
            assert_eq!(prompt.matches(&format!("peer-{i:02}|")).count(), 1);
        }
        for item in &items[..10] {
            assert_eq!(item["length"], 15008);
            assert_eq!(item["text"].as_str().unwrap().matches("이하 ").count(), 1);
        }
    }

    #[test]
    fn relay_filters_unfinished_candidates_before_limiting_legacy_opinions_and_steering() {
        let mut room = json!({"nativeRun":{"id":"r","batch":"b"},"messages":[
            {"runId":"r","author":"claude","stepId":"consult-claude","text":"legacy opinion"},
            {"runId":"r","author":"user","steering":true,"text":"review instruction"},
            {"runId":"r","author":"user","text":"ordinary"}
        ]});
        for _ in 0..RELAY_COUNT {
            array(&mut room["messages"]).unwrap().push(json!({
                "runId":"r","author":"anti","opinion":true,"pending":true,"text":"unfinished"
            }));
        }
        for role in ["review", "work"] {
            let mut prompt = String::new();
            context(&room, &json!({"role":role}), &mut prompt);
            assert!(prompt.contains("legacy opinion"));
            assert_eq!(prompt.contains("review instruction"), role == "review");
            assert!(!prompt.contains("ordinary") && !prompt.contains("unfinished"));
        }
    }

    #[test]
    fn question_only_turn_rebounds_legacy_opinions_without_reviving_failures() {
        let mut room = json!({"nativeRun":{"id":"prior","batch":"b","priorOpinions":[]},
            "messages":[]});
        let snapshot = array(&mut room["nativeRun"]["priorOpinions"]).unwrap();
        snapshot.extend((0..13).map(|_| json!({"agent":"claude","text":"장".repeat(3000)})));
        snapshot.push(json!({"agent":"anti","received":false,"text":"failed"}));
        snapshot.push(json!({"agent":"anti","text":"⚠ Individual quota reached. Try later."}));
        let prior = prior_opinions(&room);
        assert_eq!(rows(&prior).len(), RELAY_COUNT);
        assert!(rows(&prior).iter().all(|m| m["agent"] == "claude"));
        assert!(rows(&prior).iter().map(text_len).sum::<usize>() <= RELAY_BUDGET);
        room["nativeRun"]["priorOpinions"] = prior.clone();
        assert_eq!(prior_opinions(&room), prior);
        room["messages"] = json!([{"author":"claude","opinion":true,"runId":"prior",
            "nativeBatch":"b","error":true,"text":"failed"}]);
        assert!(rows(&prior_opinions(&room)).is_empty());
    }
}
