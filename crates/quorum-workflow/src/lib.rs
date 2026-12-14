//! Synchronous, stateless workflow decisions. No filesystem, process, account
//! or network access. The host retains ownership of all mutable task objects.
#![forbid(unsafe_code)]

mod plan;
mod recovery;
mod routing;
mod session;
mod verification;

use serde_json::Value;

fn decide(op: &str, payload: &str) -> Result<Value, &'static str> {
    if payload.len() > 8 * 1024 * 1024 {
        return Err("workflow request too large");
    }
    let input: Value = serde_json::from_str(payload).map_err(|_| "invalid workflow data")?;
    if !input.is_object() {
        return Err("expected a workflow object");
    }
    match op {
        "session-entry" => session::entry(input),
        "session-approval" => session::approval(input),
        "session-route" => session::route(input),
        "session-message" => session::message(input),
        "session-dispatch" => session::dispatch(input),
        "session-resume" => session::resume(input),
        "session-queue" => session::queue(input),
        "session-ready" => session::ready(input),

        "rank" => routing::rank(input),
        "route" => routing::route(input),
        "order" => plan::order(input),
        "waves" => plan::waves(input),
        "complete" => plan::complete(input),
        "next" => plan::next(input),
        "repair" => plan::repair(input),
        "invalidate" => plan::invalidate(input),
        "preview" => recovery::preview(input),
        "assign" => recovery::assign(input),
        "reviewer" => verification::choose(input, true),
        "escalate" => verification::choose(input, false),
        "pass" => verification::pass(input),
        "retry" => verification::retry(input),
        "gate" => verification::gate(input),
        _ => Err("unknown workflow operation"),
    }
}

// Keep the ABI small and versioned. Invalid requests fail closed, never
// include user text in the error and never fall back to a different engine.
#[cfg(not(test))]
#[napi_derive::napi]
pub fn workflow_v1(op: String, payload: String) -> napi::Result<String> {
    decide(&op, &payload)
        .map(|result| result.to_string())
        .map_err(napi::Error::from_reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_or_malformed_operations_without_echoing_data() {
        assert_eq!(
            decide("unexpected", "{}"),
            Err("unknown workflow operation")
        );
        assert_eq!(decide("order", "sensitive"), Err("invalid workflow data"));
        assert!(decide("retry", "[]").is_err());
        assert!(decide("pass", "{}").is_err());
    }
}
