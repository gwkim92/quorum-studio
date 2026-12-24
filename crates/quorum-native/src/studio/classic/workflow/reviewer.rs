//! Who reviews an edit: another agent than its author whenever there is one.
use super::super::recovery;
use super::{Result, Value, array, enabled, json, rows};

/// A mention or a task decides who writes, not who reviews. The peer comes
/// from the agents of the room that can be used right now.
pub(super) fn invite(room: &Value, n: &mut Value) -> Result<()> {
    let one_author = n["target"].is_string() || n["named"] == true && rows(&n["pool"]).len() < 2;
    if !one_author {
        return Ok(());
    }
    let team: Vec<String> = enabled(room)
        .into_iter()
        .filter(|id| !rows(&n["absentAgents"]).iter().any(|v| v == id.as_str()))
        .collect();
    let limited: Vec<&str> = team
        .iter()
        .map(String::as_str)
        .filter(|id| exhausted(room, n, id))
        .collect();
    let mut steps = std::mem::take(array(&mut n["steps"])?);
    ensure_independent_reviewer(&mut steps, &team, &limited);
    let reviewer = steps.last().filter(|s| s["role"] == "review");
    let guest = reviewer
        .map(|s| s["agent"].clone())
        .filter(|id| !rows(&n["pool"]).contains(id));
    n["steps"] = json!(steps);
    if let Some(guest) = guest {
        array(&mut n["pool"])?.push(guest);
    }
    Ok(())
}

fn exhausted(room: &Value, n: &Value, agent: &str) -> bool {
    match n["allowances"][agent].as_f64() {
        Some(left) => left == 0.0,
        None => recovery::limited(room, agent),
    }
}

/// The only author also reviewed the result.
pub(super) fn alone(n: &Value) -> bool {
    let steps = rows(&n["steps"]);
    let mut writers = steps
        .iter()
        .filter(|s| s["role"] == "work" && s["write"] == true)
        .map(|s| &s["agent"])
        .peekable();
    writers.peek().is_some()
        && steps
            .iter()
            .rfind(|s| s["role"] == "review")
            .is_some_and(|review| writers.all(|agent| *agent == review["agent"]))
}

pub(super) fn select_reviewer(
    candidates: &[String],
    writers: &[&str],
    limited: &[&str],
) -> Option<String> {
    let write_count = |agent: &str| writers.iter().filter(|w| **w == agent).count();
    let last_writer = writers.last().copied();
    let healthy: Vec<&String> = candidates
        .iter()
        .filter(|a| !limited.contains(&a.as_str()))
        .collect();
    // 1. Strict non-writer among healthy candidates.
    if let Some(id) = healthy.iter().find(|a| write_count(a.as_str()) == 0) {
        return Some((*id).clone());
    }
    // 2. When every healthy candidate authored edits, pick the one with fewest write steps
    // (avoiding the most recent writer on ties) so self-review is minimized.
    if let Some(id) = healthy.iter().min_by_key(|a| {
        let count = write_count(a.as_str());
        let is_last = usize::from(last_writer == Some(a.as_str()));
        (count, is_last)
    }) {
        return Some((*id).clone());
    }
    // 3. Fallback when all candidates are limited.
    candidates
        .iter()
        .min_by_key(|a| {
            let count = write_count(a.as_str());
            let is_last = usize::from(last_writer == Some(a.as_str()));
            (count, is_last)
        })
        .cloned()
}

/// Hand the one review of a run to somebody who did not write, if possible.
pub(super) fn ensure_independent_reviewer(steps: &mut [Value], pool: &[String], limited: &[&str]) {
    let review_count = steps.iter().filter(|s| s["role"] == "review").count();
    if review_count != 1 {
        return;
    }
    let writers: Vec<String> = steps
        .iter()
        .filter(|s| s["role"] == "work" && s["write"] == true)
        .filter_map(|s| s["agent"].as_str().map(str::to_owned))
        .collect();
    if writers.is_empty() {
        return;
    }
    let writer_refs: Vec<&str> = writers.iter().map(String::as_str).collect();
    let Some(last) = steps.last_mut().filter(|s| s["role"] == "review") else {
        return;
    };
    let current = last["agent"].as_str().unwrap_or_default();
    if !writer_refs.contains(&current) {
        return;
    }
    if let Some(candidate) = select_reviewer(pool, &writer_refs, limited) {
        if !writer_refs.contains(&candidate.as_str()) {
            last["agent"] = json!(candidate);
        }
    }
}

#[cfg(test)]
mod tests;
