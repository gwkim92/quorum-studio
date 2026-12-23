//! What the user adds while a run works. The step that is running cannot take
//! it any more, and a review could only judge it. A note therefore waits for
//! the next step that can act on it. If none is left, the last editor gets
//! one more step, before the final review as long as that has not passed. An
//! attempt that only looks answers a note, but never edits because of it.
use super::*;

/// Steps that notes alone may add to one attempt of a run.
const ROUNDS: u64 = 2;

const UNCLEAR: &str =
    "이 답변만으로는 파일을 바꾸지 않았습니다. 변경이 필요하면 추가 지시를 다시 보내세요.";

/// Notes for the next step that can act on them, and notes that no step of
/// this attempt may carry out.
const LISTS: [&str; 2] = ["steeringQueue", "steeringHeld"];

fn added(step: &Value) -> bool {
    step["role"] != "review"
        && step["stepId"]
            .as_str()
            .is_some_and(|id| id.starts_with("steer-"))
}

fn takes(n: &Value, step: &Value, may_edit: bool) -> bool {
    match step["role"].as_str() {
        Some("review" | "decide") => false,
        // Without any edit, answering is the work.
        _ => added(step) || n["write"] != true || may_edit && step["write"] == true,
    }
}

fn waiting(n: &Value) -> bool {
    n["classic"] == true && !rows(&n["steeringQueue"]).is_empty()
}

fn extendable(n: &Value) -> bool {
    n["steerTurns"].as_u64().unwrap_or_default() < ROUNDS
        && rows(&n["steps"]).len() + 3 <= coordinator::MAX_STEPS
}

/// The agent whose finished work a note can still change.
fn editor(n: &Value) -> Option<&Value> {
    if n["write"] != true || n["computerUse"] == true || n["mode"] == "consensus" {
        return None;
    }
    rows(&n["steps"])
        .iter()
        .rev()
        .find(|st| requirements::writer(st) && st["status"] == "done")
}

/// A note from the composer. The sender keeps the text if no step could act
/// on it any more.
pub(super) fn receive(s: &Studio, r: &mut Value, c: &Call<'_>) -> Result<usize> {
    let body = c.body;
    if r["demo"] == true {
        return Err(INVALID);
    }
    let text = body["text"].as_str().unwrap_or("").trim();
    if text.is_empty() || text.contains('\0') || text.encode_utf16().count() > 2000 {
        return Err(INVALID);
    }
    let may_edit = editing::may_join(s, r);
    let n = &mut r["nativeRun"];
    if body.get("runId").is_some() && body["runId"] != n["id"] {
        return Err("STALE_RUN");
    }
    if !s.active.contains_key(c.room)
        || n["classic"] != true
        || n["status"] != "running"
        || n["stopping"] == true
        || matches!(
            n["stage"].as_str(),
            Some("merging" | "mergeWait" | "cleanup" | "finishing")
        )
        || n["steerClosed"] == true
    {
        return Err("NOT_RUNNING");
    }
    let ahead = |st: &Value| st["status"] == "waiting" && takes(n, st, may_edit);
    if !extendable(n) && !rows(&n["steps"]).iter().any(ahead) {
        return Err("STEER_LIMIT");
    }
    let count = n["steeringCount"].as_u64().unwrap_or_default();
    n["steeringCount"] = json!(count.saturating_add(1));
    let queue = array(&mut n["steeringQueue"])?;
    queue.push(json!(text));
    let depth = queue.len();
    let mut row = message("user", text);
    row["runId"] = n["id"].clone();
    row["nativeBatch"] = n["batch"].clone();
    row["steering"] = json!(true);
    row["steeredTo"] = json!([]);
    array(&mut r["messages"])?.push(row);
    Ok(depth)
}

/// Nobody got this note yet. Notes from before this was recorded count as
/// delivered.
pub(super) fn undelivered(m: &Value) -> bool {
    m["steering"] == true && m["steeredTo"].as_array().is_some_and(Vec::is_empty)
}

// A run that the coordinator chose to go on with keeps its own batch, but
// takes the ID under which the note was sent.
fn sent_to(n: &Value, m: &Value) -> bool {
    m["runId"].is_string() && m["runId"] == n["id"] || request_message(n, m)
}

/// What became of a note, for the chat.
pub(in crate::studio::classic) fn steering_state(room: &Value, m: &Value) -> Option<&'static str> {
    let n = &room["nativeRun"];
    if !m["steeredTo"].is_array() {
        return None;
    }
    let queued = || {
        n["status"] == "running" && sent_to(n, m) && rows(&n["steeringQueue"]).contains(&m["text"])
    };
    Some(if !undelivered(m) {
        "delivered"
    } else if queued() {
        "queued"
    } else {
        "missed"
    })
}

/// These steps start now. Give the waiting notes to those that can act on
/// them, and tell every later editor as well.
pub(crate) fn deliver(room: &mut Value, starting: &[usize], may_edit: bool) -> Result<()> {
    let n = &mut room["nativeRun"];
    if !waiting(n) {
        return Ok(());
    }
    let notes = rows(&n["steeringQueue"]).to_vec();
    let takers: Vec<_> = starting
        .iter()
        .copied()
        .filter(|&i| takes(n, &n["steps"][i], may_edit))
        .collect();
    let steps = array(&mut n["steps"])?;
    if takers.is_empty() {
        // A plan has to fit the note. An editor still has to carry it out.
        for &i in starting {
            if steps[i]["role"] == "plan" {
                steps[i]["steering"] = json!(notes);
            }
        }
        return Ok(());
    }
    let mut to = Vec::new();
    let mut owners = Vec::new();
    for (i, st) in steps.iter_mut().enumerate() {
        let starts = takers.contains(&i);
        let edits = may_edit && requirements::writer(st);
        let later = edits && st["status"] == "waiting";
        if !starts && !later {
            continue;
        }
        array(&mut st["steering"])?.extend(notes.iter().cloned());
        if edits {
            owners.push(st["stepId"].clone());
        }
        if starts && !to.contains(&st["agent"]) {
            to.push(st["agent"].clone());
        }
    }
    n["steeringQueue"] = json!([]);
    ask(n, &notes, owners)?;
    let mine = |m: &Value| sent_to(&room["nativeRun"], m) && notes.contains(&m["text"]);
    let got: Vec<_> = rows(&room["messages"])
        .iter()
        .enumerate()
        .filter(|(_, m)| undelivered(m) && mine(m))
        .map(|(i, _)| i)
        .collect();
    for i in got {
        room["messages"][i]["steeredTo"] = json!(to);
    }
    Ok(())
}

fn ask(n: &mut Value, notes: &[Value], owners: Vec<Value>) -> Result<()> {
    let wishes: Vec<_> = notes
        .iter()
        .filter_map(Value::as_str)
        .filter(|text| continuation::agreement(text).is_none())
        .collect();
    requirements::ask(n, requirements::WISH, &wishes.join("\n"), owners)
}

/// Only the last review is left, and it cannot act on a waiting note.
pub(crate) fn steering_due(n: &Value, starting: &[usize]) -> bool {
    let steps = rows(&n["steps"]);
    waiting(n)
        && extendable(n)
        && editor(n).is_some()
        && matches!(starting, [i] if i + 1 == steps.len() && steps[*i]["role"] == "review")
}

/// The last review did not pass, and its result stands.
pub(crate) fn review_ended(n: &Value) -> bool {
    let failed = |st: &Value| {
        st["role"] == "review" && st["status"] == "failed" && st["error"] == "REVIEW_BLOCKED"
    };
    n["classic"] == true && rows(&n["steps"]).last().is_some_and(failed)
}

/// Add a step for the notes that are still waiting. It only decides what
/// they ask for.
pub(crate) fn follow_steering(n: &mut Value) -> Result<bool> {
    if rows(&n["steeringQueue"]).is_empty() || !extendable(n) {
        n["steerClosed"] = json!(true);
        return Ok(false);
    }
    let editor = editor(n).cloned();
    let number = rows(&n["steps"]).iter().filter(|st| added(st)).count() + 1;
    let key = format!("steer-{number}");
    let owner = match &editor {
        Some(st) => input(st, "agent", 12)?,
        None => input(n, "coordinator", 12)?,
    };
    let role = if editor.is_some() { "steer" } else { "work" };
    let note = "추가 요청의 범위 안에서 답변하세요.";
    let mut st = step(&key, owner, role, note, &[], false);
    let steps = array(&mut n["steps"])?;
    let last = steps.last().ok_or("INVALID_PLAN")?;
    if let Some(editor) = &editor {
        st["priorTask"] = editor["taskId"].clone();
        let review = steps.iter().rev().find(|st| st["role"] == "review");
        st["reviewer"] = review.unwrap_or(last)["agent"].clone();
    }
    let at = steps.len() - 1;
    if editor.is_some() && last["role"] == "review" && last["status"] != "done" {
        st["dependsOn"] = last["dependsOn"].clone();
        if last["status"] != "failed" {
            // It still has to check everything, but only once and at the end.
            link_repair(&mut steps[at], &key, None)?;
        }
        steps.insert(at, st);
    } else {
        st["dependsOn"] = json!([input(last, "stepId", 40)?]);
        steps.push(st);
    }
    let turn = n["steerTurns"].as_u64().unwrap_or_default();
    n["steerTurns"] = json!(turn + 1);
    Ok(true)
}

// Only the same previously admitted writer may continue, and only after a
// read-only decision on the new user input. Reuse the original review gate.
// The answer says what the user wants. Whether that may be done now is not
// for the agent to say.
pub(crate) fn steer_decision(
    room: &mut Value,
    index: usize,
    raw: &str,
    usage: Option<Value>,
    may_edit: bool,
) -> Result<()> {
    let n = &mut room["nativeRun"];
    let edited = n["write"] == true;
    let st = &mut n["steps"][index];
    if !edited || st["role"] != "steer" || st["status"] != "running" {
        return Err("STALE_RUN");
    }
    let answer = authority::follow_up(raw);
    if answer.is_none() && st["asked"] != true {
        st["asked"] = json!(true);
        st["status"] = json!("waiting");
        return sync(room);
    }
    // Nobody can tell what the second answer asks for either. It edits
    // nothing, and the finished work goes on to its review.
    let clear = answer.is_some();
    let (asked, text) = answer.unwrap_or_else(|| (true, unclear(raw)));
    let write = asked && may_edit && clear;
    let mut row = message(input(&n["steps"][index], "agent", 12)?, &text);
    row["runId"] = n["id"].clone();
    row["nativeBatch"] = n["batch"].clone();
    row["nativeStep"] = n["steps"][index]["stepId"].clone();
    if let Some(usage) = usage {
        row["nativeUsage"] = usage;
    }
    let isolated = n["isolated"] == true;
    let ahead = rows(&n["steps"])[index + 1..]
        .iter()
        .any(|st| st["role"] == "review");
    if (write || isolated) && !ahead {
        let st = &n["steps"][index];
        let key = input(st, "stepId", 40)?.to_owned();
        let mut review = step(
            &format!("{key}-check"),
            input(st, "reviewer", 12)?,
            "review",
            "추가 지시가 제대로 반영되었는지 검증하세요.",
            std::slice::from_ref(&key),
            false,
        );
        if write {
            requirements::assign(n, std::slice::from_mut(&mut review))?;
        }
        array(&mut n["steps"])?.push(review);
    }
    let st = &mut n["steps"][index];
    if write {
        st["role"] = json!("work");
        st["status"] = json!("waiting");
        st["instruction"] = json!("추가로 요청한 변경만 기존 범위 안에서 반영하고 검증하세요.");
        st["taskId"] = st["priorTask"].clone();
        st["write"] = json!(true);
        let notes = rows(&st["steering"]).to_vec();
        let owner = st["stepId"].clone();
        n["verification"] = Value::Null;
        n["quality"] = Value::Null;
        ask(n, &notes, vec![owner])?;
    } else {
        st["status"] = json!("done");
    }
    if asked && !write {
        hold_back(room, index)?;
    }
    array(&mut room["messages"])?.push(row);
    sync(room)
}

/// The words of an answer that misses its form. They are only shown.
fn unclear(raw: &str) -> String {
    let content = reply::content(raw);
    let (lead, form) = content.split_at(content.find('{').unwrap_or(content.len()));
    let said = match serde_json::from_str::<Value>(form.trim_end_matches('`').trim_end()) {
        Ok(d) if lead.is_empty() => d["message"].clone(),
        Ok(_) => json!(
            lead.trim_end()
                .trim_end_matches("```json")
                .trim_end_matches('`')
        ),
        Err(_) if lead.is_empty() => Value::Null, // A form that was cut off.
        Err(_) => json!(content),
    };
    format!("{}\n\n{UNCLEAR}", bounded(&said, 48000))
        .trim_start()
        .to_owned()
}

/// The notes of this step ask for an edit that nobody made. They count as
/// missed and wait for an attempt that the user starts to edit.
fn hold_back(room: &mut Value, index: usize) -> Result<()> {
    let notes = rows(&room["nativeRun"]["steps"][index]["steering"]).to_vec();
    for note in &notes {
        let n = &room["nativeRun"];
        let sent = |m: &Value| m["text"] == *note && m["steering"] == true && sent_to(n, m);
        if let Some(at) = rows(&room["messages"]).iter().rposition(sent) {
            room["messages"][at]["steeredTo"] = json!([]);
        }
    }
    array(&mut room["nativeRun"]["steeringHeld"])?.extend(notes);
    Ok(())
}

/// A note to the latest run that nobody got.
pub(super) fn missed(room: &Value, id: &str) -> Option<usize> {
    rows(&room["messages"]).iter().position(|m| {
        m["id"] == id && sent_to(&room["nativeRun"], m) && steering_state(room, m) == Some("missed")
    })
}

/// Take such a note back, to send it as a message of its own. The run it was
/// for must not get it as well when it goes on.
pub(super) fn withdraw(room: &mut Value, id: &str) -> Option<Value> {
    let at = missed(room, id)?;
    let note = &mut room["messages"][at];
    note.as_object_mut()?.shift_remove("steeredTo");
    let text = note["text"].clone();
    let n = &mut room["nativeRun"];
    for list in LISTS {
        if let Some(at) = rows(&n[list]).iter().position(|left| *left == text) {
            array(&mut n[list]).ok()?.remove(at);
            break;
        }
    }
    Some(text)
}

/// A new attempt can take notes again. What nobody carried out so far is for
/// an editor, and does not make one of an attempt that only looks.
pub(super) fn reopen(n: &mut Value) -> Result<()> {
    n["steerClosed"] = json!(false);
    n["steerTurns"] = json!(0);
    let mut left = std::mem::take(array(&mut n["steeringHeld"])?);
    left.append(array(&mut n["steeringQueue"])?);
    let list = LISTS[usize::from(n["verifyOnly"] == true)];
    n[list] = json!(left);
    Ok(())
}

/// How many notes nobody carried out, and whether one of them reached an
/// agent that was not allowed to edit.
pub(super) fn left(n: &Value) -> (usize, bool) {
    let [waiting, held] = LISTS.map(|list| rows(&n[list]).len());
    (waiting + held, held > 0)
}

/// Notes sent while the coordinator was deciding are for the run it chose.
pub(super) fn take_over(run: &mut Value, decision: &Value) -> Result<()> {
    let notes = rows(&decision["steeringQueue"]);
    if notes.is_empty() {
        return Ok(());
    }
    array(&mut run["steeringQueue"])?.extend(notes.iter().cloned());
    let count = |n: &Value| n["steeringCount"].as_u64().unwrap_or_default();
    run["steeringCount"] = json!(count(run) + count(decision));
    Ok(())
}

#[cfg(test)]
mod tests;
