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
}
