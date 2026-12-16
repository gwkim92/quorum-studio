//! Keep cumulative work separate from the latest result for each command.
//! These numbers have no role in granting access or approving a review.
use super::{requirements, rows};
use serde_json::{Value, json};
use std::time::Duration;

fn amount(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n < 1 << 53)
}
fn cost(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && *n >= 0.)
}
fn add(v: &mut Value, key: &str, n: &Value) {
    if let Some(n) = amount(n) {
        v[key] = json!(amount(&v[key]).unwrap_or(0).saturating_add(n));
    }
}

pub(crate) fn record(
    run: &mut Value,
    index: usize,
    elapsed: Duration,
    usage: Option<&Value>,
    stats: &Value,
) {
    let work = &mut run["reviewWork"];
    add(work, "elapsedMs", &json!(elapsed.as_millis()));
    for key in ["executed", "reused"] {
        add(work, key, &stats[key]);
    }
    if let Some(usage) = usage {
        add(work, "inputTokens", &usage["input"]);
        add(work, "outputTokens", &usage["output"]);
        if let Some(n) = cost(&usage["costUsd"]) {
            work["costUsd"] = json!(cost(&work["costUsd"]).unwrap_or(0.) + n);
        }
    }
    let step = &mut run["steps"][index];
    step["reviewStats"] = stats.clone();
}

pub(crate) fn safe(raw: &Value) -> Option<Value> {
    let mut out = json!({});
    for key in [
        "elapsedMs",
        "inputTokens",
        "outputTokens",
        "executed",
        "reused",
        "passed",
        "failed",
        "pending",
        "total",
    ] {
        if let Some(n) = amount(&raw[key]) {
            out[key] = json!(n);
        }
    }
    if let Some(n) = cost(&raw["costUsd"]) {
        out["costUsd"] = json!(n);
    }
    for key in ["existing", "new", "unknown"] {
        if let Some(n) = amount(&raw["baseline"][key]) {
            out["baseline"][key] = json!(n);
        }
    }
    if let (Some(done), Some(total)) = (
        amount(&raw["requirements"]["done"]),
        amount(&raw["requirements"]["total"]),
    ) {
        if total > 0 && done <= total {
            out["requirements"] = json!({"done":done,"total":total});
            if let Some(partial) =
                amount(&raw["requirements"]["partial"]).filter(|&p| p > 0 && p <= total - done)
            {
                out["requirements"]["partial"] = json!(partial);
            }
        }
    }
    if matches!(raw["browser"].as_str(), Some("observed" | "not_run")) {
        out["browser"] = raw["browser"].clone();
        if raw["browser"] == "not_run"
            && matches!(
                raw["browserReason"].as_str(),
                Some(
                    "BROWSER_URL"
                        | "BROWSER_REVISION"
                        | "BROWSER_UNCHANGED"
                        | "BROWSER_NOT_OPEN"
                        | "BROWSER_ACTION_REQUIRED"
                        | "BROWSER_RESULT_REQUIRED"
                        | "PERMISSION_REQUIRED"
                        | "BROWSER_ISOLATED"
                        | "BROWSER_PAGE"
                )
            )
        {
            out["browserReason"] = raw["browserReason"].clone();
        }
    }
    if let (Some(files), Some(tests)) = (
        amount(&raw["impact"]["changedFiles"]),
        amount(&raw["impact"]["candidates"]),
    ) {
        if files > 0 && tests > 0 && raw["impact"]["requiresFull"].is_boolean() {
            out["impact"] = json!({"changedFiles":files,"candidates":tests,"requiresFull":raw["impact"]["requiresFull"]});
        }
    }
    (out != json!({})).then_some(out)
}

pub(crate) fn project(run: &Value) -> Option<Value> {
    let mut out = run["reviewWork"].clone();
    if !out.is_object() {
        out = json!({});
    }
    let items = rows(&run["requirements"]);
    if !items.is_empty() {
        let done = items
            .iter()
            .filter(|r| requirements::status(run, r) == "passed")
            .count();
        let partial = items
            .iter()
            .filter(|r| requirements::status(run, r) == "partial")
            .count();
        out["requirements"] = json!({"done":done,"total":items.len(),"partial":partial});
    }
    for step in rows(&run["steps"]).iter().filter(|s| s["role"] == "review") {
        let stats = &step["reviewStats"];
        for key in ["passed", "failed", "pending"] {
            add(&mut out, key, &stats[key]);
            add(&mut out, "total", &stats[key]);
        }
        for key in ["existing", "new", "unknown"] {
            add(&mut out["baseline"], key, &stats["baseline"][key]);
        }
        if step["impact"].is_object() {
            let scope = &step["impact"];
            out["impact"] = json!({"changedFiles":scope["changedFiles"],"candidates":rows(&scope["tests"]).len(),"requiresFull":scope["requiresFull"]});
        }
        if step["browserRequired"] == true && out["browser"] != "not_run" {
            out["browserReason"] = if run["isolated"] == true {
                json!("BROWSER_ISOLATED")
            } else {
                step["browserProof"]["reason"].clone()
            };
            out["browser"] = json!(if step["browserProof"]["status"] == "observed" {
                "observed"
            } else {
                "not_run"
            });
        }
    }
    safe(&out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn count_attempt_cost_once_but_show_only_latest_command_results() {
        let mut run = json!({"steps":[{"role":"review","browserRequired":true}]});
        record(
            &mut run,
            0,
            Duration::from_millis(50),
            Some(&json!({"input":30,"costUsd":0.25})),
            &json!({"executed":2,"failed":2}),
        );
        record(
            &mut run,
            0,
            Duration::from_millis(70),
            Some(&json!({"output":18})),
            &json!({"executed":1,"reused":1,"passed":2,"baseline":{"new":1}}),
        );
        let out = project(&run).unwrap();
        assert_eq!(
            out,
            json!({"total":2,"passed":2,"executed":3,"reused":1,"elapsedMs":120,"inputTokens":30,"outputTokens":18,"costUsd":0.25,"browser":"not_run","baseline":{"new":1}})
        );
        assert!(safe(&json!({"costUsd":-1,"commands":["secret"],"requirements":{"done":2,"total":1},"browser":"url"})).is_none());
        assert!(project(&json!({})).is_none());
    }
}
