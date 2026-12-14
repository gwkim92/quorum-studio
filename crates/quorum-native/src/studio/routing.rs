//! Local, per-session evidence. Do not use message text as telemetry. A role,
//! account or observed model change starts a separate comparison.
use super::*;
use sha2::{Digest, Sha256};
use std::time::Duration;

const WINDOW: i64 = 30 * 86400 * 1000;

fn profile(run: &Value, agent: &str) -> Value {
    json!(
        run["profiles"][agent]
            .as_str()
            .map(|id| format!("{:x}", Sha256::digest(id.as_bytes())))
    )
}

fn role(step: &Value, run: &Value) -> &'static str {
    match step["role"].as_str() {
        Some("plan") => "plan",
        Some("review") => "review",
        _ if run["write"] == true && step["write"] != false => "edit",
        _ => "work",
    }
}

pub(super) fn observe(
    room: &mut Value,
    index: usize,
    ok: bool,
    elapsed: Duration,
    usage: Option<&Value>,
) {
    let run = &room["nativeRun"];
    if run["remote"] == true || room["nativeSmartRouting"] == false {
        return;
    }
    let step = &run["steps"][index];
    let Some(agent) = step["agent"].as_str() else {
        return;
    };
    let row = json!({"agent":agent,"role":role(step,run),"at":automation::clock(),"ok":ok,
        "profile":profile(run,agent),"ms":elapsed.as_millis().max(1),
        "tokens":usage.and_then(|v|v["contextUsed"].as_u64()),
        "model":usage.and_then(|v|v["model"].as_str())});
    if !room["nativeSamples"].is_array() {
        room["nativeSamples"] = json!([]);
    }
    if let Some(list) = room["nativeSamples"].as_array_mut() {
        list.push(row);
        list.drain(..list.len().saturating_sub(180));
    }
}

fn median(mut values: Vec<u64>) -> Option<u64> {
    values.sort_unstable();
    values.get(values.len() / 2).copied()
}

#[derive(serde::Serialize)]
struct Row<'a> {
    agent: &'a str,
    role: &'a str,
    model: Option<&'a str>,
    count: usize,
    successes: usize,
    ms: Option<u64>,
    tokens: Option<u64>,
    remaining: Option<f64>,
    score: i32,
}

fn stats<'a>(room: &'a Value, agent: &'a str, role: &'a str, now: i64) -> Row<'a> {
    let account = profile(&room["nativeRun"], agent);
    let recent = room["nativeSamples"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|s| {
            s["agent"] == agent
                && s["profile"] == account
                && s["at"]
                    .as_i64()
                    .is_some_and(|at| (now - WINDOW..=now).contains(&at))
        });
    let model = recent.clone().find_map(|s| s["model"].as_str());
    // Failed calls can lack a model envelope. Count them among attempts
    // since this model was observed, without inventing a model for a call
    // or carrying a failure from an earlier generation across a switch.
    let mut generation: Vec<_> = recent
        .take_while(|s| s["model"].is_null() || s["model"].as_str() == model)
        .collect();
    if model.is_some() {
        while generation.last().is_some_and(|s| s["model"].is_null()) {
            generation.pop();
        }
    }
    let rows: Vec<_> = generation
        .into_iter()
        .filter(|s| s["role"] == role)
        .take(30)
        .collect();
    let successes = rows.iter().filter(|s| s["ok"] == true);
    let ms = median(successes.clone().filter_map(|s| s["ms"].as_u64()).collect());
    let tokens = median(rows.iter().filter_map(|s| s["tokens"].as_u64()).collect());
    Row {
        agent,
        role,
        model,
        count: rows.len(),
        successes: successes.count(),
        ms,
        tokens,
        remaining: room["nativeRun"]["allowances"][agent]
            .as_f64()
            .filter(|n| (0.0..=100.0).contains(n)),
        score: 0,
    }
}

// A neutral prior avoids promoting a fast failure or missing usage data.
// No remaining quota is inferred from a provider's context size.
fn rank<'a>(room: &'a Value, pool: &'a [String], role: &'a str) -> Vec<Row<'a>> {
    let now = automation::clock();
    let mut rows: Vec<_> = pool
        .iter()
        .map(|agent| stats(room, agent, role, now))
        .collect();
    let baseline = |get: fn(&Row) -> Option<u64>| {
        let values: Vec<_> = rows.iter().filter_map(get).filter(|v| *v > 0).collect();
        (values.len() >= 2)
            .then(|| values.iter().map(|v| *v as f64).sum::<f64>() / values.len() as f64)
    };
    let times = baseline(|r| r.ms);
    let context = baseline(|r| r.tokens);
    let relative = |mean: Option<f64>, value: Option<u64>| {
        mean.zip(value.filter(|v| *v > 0))
            .map_or(0.5, |(m, x)| m / (m + x as f64))
    };
    for row in &mut rows {
        let success = (row.successes + 2) as f64 / (row.count + 3) as f64;
        row.score = (60.0 * success
            + 15.0 * relative(times, row.ms)
            + 10.0 * relative(context, row.tokens)
            + 0.15 * row.remaining.unwrap_or(60.0))
        .round() as i32;
    }
    rows.sort_by_key(|r| -r.score);
    rows
}

pub(super) fn summary(room: &Value) -> Value {
    if !room["nativeSamples"].is_array() {
        return json!({"enabled":room["nativeSmartRouting"]!=false,"rows":[]});
    }
    let pool = ["codex".to_owned(), "claude".to_owned(), "anti".to_owned()];
    let rows: Vec<_> = ["plan", "work", "edit", "review"]
        .into_iter()
        .flat_map(|role| rank(room, &pool, role))
        .filter(|r| r.count > 0)
        .collect();
    json!({"enabled":room["nativeSmartRouting"]!=false,"rows":rows})
}

fn candidate(room: &Value, pool: &[String], step: &Value) -> Option<(String, Value)> {
    let run = &room["nativeRun"];
    if run["routeByHistory"] != true
        || run["remote"] == true
        || room["nativeSmartRouting"] == false
        || pool.len() < 2
    {
        return None;
    }
    let rows = rank(room, pool, role(step, run));
    let current = rows.iter().find(|r| step["agent"] == r.agent)?;
    let best = rows.first()?;
    let limited = current.remaining.is_some_and(|n| n <= 15.0);
    if best.score < current.score + 7
        || (!limited && (best.count == 0 || best.count.max(current.count) < 3))
    {
        return None;
    }
    let note = json!({"stepId":step["stepId"],"from":current,"to":best});
    Some((best.agent.to_owned(), note))
}

fn record(room: &mut Value, note: Value) {
    let log = &mut room["nativeRun"]["routing"];
    if !log.is_array() {
        *log = json!([])
    }
    if let Some(rows) = log.as_array_mut() {
        rows.push(note);
    }
}

pub(super) fn lead(room: &mut Value, pool: &mut [String]) {
    if preference(room) != "auto" || pool.is_empty() {
        return;
    }
    let mut step = room["nativeRun"]["steps"][0].clone();
    step["agent"] = json!(pool[0]);
    if let Some((best, note)) = candidate(room, pool, &step) {
        pool.sort_by_key(|agent| agent != &best);
        record(room, note);
    }
}

pub(super) fn assign(room: &mut Value, steps: &mut [Value]) {
    let run = &room["nativeRun"];
    if run["routeByHistory"] != true || run["mcp"].is_string() {
        return;
    }
    let Some((review, tasks)) = steps.split_last_mut() else {
        return;
    };
    if review["role"] != "review" {
        return;
    }
    let pool: Vec<_> = run["pool"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    // Reserve the reviewer. Never collapse independent assignments into one
    // provider, or promote a read-only helper into the reserved review slot.
    for index in 0..tasks.len() {
        let step = &tasks[index];
        let available: Vec<_> = pool
            .iter()
            .filter(|name| {
                let name = name.as_str();
                name != review["agent"]
                    && (name == step["agent"] || !tasks.iter().any(|t| t["agent"] == name))
            })
            .cloned()
            .collect();
        if let Some((best, note)) = candidate(room, &available, step) {
            tasks[index]["agent"] = json!(best);
            record(room, note);
        }
    }
    let independent: Vec<_> = pool
        .into_iter()
        .filter(|name| !tasks.iter().any(|t| t["agent"] == name.as_str()))
        .collect();
    if let Some((best, note)) = candidate(room, &independent, review) {
        review["agent"] = json!(best);
        record(room, note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn room() -> Value {
        let mut r = json!({"nativeRun":{"routeByHistory":true,"pool":["codex","claude","anti"],
            "steps":[{"role":"work","agent":"codex"},{"role":"work","agent":"claude"}]}});
        for _ in 0..4 {
            observe(&mut r, 0, false, Duration::from_millis(1), None);
            observe(
                &mut r,
                1,
                true,
                Duration::from_secs(2),
                Some(&json!({"model":"v1","contextUsed":1024})),
            );
        }
        r
    }
    #[test]
    fn explicit_choices_and_independent_review_survive_ranking() {
        let mut r = room();
        let pool = || vec!["codex".to_owned(), "claude".to_owned(), "anti".to_owned()];
        let mut agents = pool();
        lead(&mut r, &mut agents);
        assert_eq!(agents[0], "claude");
        let mut tasks = [
            json!({"role":"work","agent":"codex"}),
            json!({"role":"review","agent":"claude"}),
        ];
        assign(&mut r, &mut tasks);
        assert_eq!(tasks[0]["agent"], "codex");
        tasks[1]["agent"] = json!("anti");
        assign(&mut r, &mut tasks);
        assert_eq!(tasks[0]["agent"], "claude");
        assert_eq!(tasks[1]["agent"], "anti");
        for flag in [
            "nativeCoordinator",
            "nativeSmartRouting",
            "explicit",
            "remote",
            "account",
        ] {
            let mut r = room();
            match flag {
                "nativeCoordinator" => r[flag] = json!("codex"),
                "nativeSmartRouting" => r[flag] = json!(false),
                "explicit" => r["nativeRun"]["routeByHistory"] = json!(false),
                "account" => r["nativeRun"]["profiles"] = json!({"claude":"other"}),
                _ => r["nativeRun"]["remote"] = json!(true),
            }
            let mut agents = pool();
            lead(&mut r, &mut agents);
            assert_eq!(agents[0], "codex", "{flag}");
        }
    }
    #[test]
    fn remaining_capacity_breaks_a_cold_start_tie_only_when_low() {
        let mut r =
            json!({"nativeRun":{"routeByHistory":true,"steps":[{"role":"work","agent":"codex"}]}});
        let mut agents = vec!["codex".to_owned(), "claude".to_owned()];
        for (left, chosen) in [
            (Value::Null, "codex"),
            (json!(32), "codex"),
            (json!(10), "claude"),
        ] {
            r["nativeRun"]["allowances"] = json!({"codex":left,"claude":100});
            lead(&mut r, &mut agents);
            assert_eq!(agents[0], chosen);
        }
    }
    #[test]
    fn changed_model_and_expired_samples_do_not_count() {
        let mut r = room();
        observe(
            &mut r,
            1,
            true,
            Duration::from_secs(3),
            Some(&json!({"model":"v2"})),
        );
        let row = stats(&r, "claude", "work", automation::clock());
        assert_eq!((row.count, row.ms, row.tokens), (1, Some(3000), None));
        observe(&mut r, 1, false, Duration::from_secs(1), None);
        let row = stats(&r, "claude", "work", automation::clock());
        assert_eq!((row.count, row.successes, row.ms), (2, 1, Some(3000)));
        assert_eq!(
            stats(&r, "claude", "work", automation::clock() + WINDOW + 10).count,
            0
        );
    }
}
