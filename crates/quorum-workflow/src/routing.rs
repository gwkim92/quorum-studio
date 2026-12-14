//! Routing uses only room telemetry and a host-provided connection snapshot.
//! Model selection and date parsing happen once on the host, before ranking.
use crate::plan::{Step, assignment_order};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::BTreeMap;

const WINDOW_MS: f64 = 30.0 * 86_400_000.0;
const MAX_SAMPLES: usize = 30;

#[derive(Deserialize)]
struct Input {
    pool: Vec<String>,
    now: f64,
    #[serde(default)]
    links: Vec<Link>,
    #[serde(default)]
    models: BTreeMap<String, String>,
    #[serde(default)]
    samples: Vec<Sample>,
    phase: Option<String>,
    steps: Option<Vec<Step>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Link {
    id: String,
    installed: Option<bool>,
    logged_in: Option<bool>,
    #[serde(default)]
    connection_issue: bool,
    #[serde(default)]
    quota: Vec<Quota>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Quota {
    #[serde(default)]
    disabled: bool,
    remaining: Option<f64>,
    reset_at: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sample {
    agent: String,
    phase: String,
    model_id: Option<String>,
    ok: bool,
    at: f64,
    ms: Option<f64>,
    tokens: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    agent: &'a str,
    model_id: &'a str,
    count: usize,
    successes: usize,
    ms: Option<f64>,
    tokens: Option<f64>,
    remaining: Option<f64>,
    score: i64,
}

fn median(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut values: Vec<_> = values.collect();
    values.sort_unstable_by(f64::total_cmp);
    values.get(values.len() / 2).copied()
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = values
        .filter(|&v| v > 0.0)
        .fold((0.0, 0), |(sum, n), v| (sum + v, n + 1));
    (n >= 2).then(|| sum / f64::from(n))
}

fn relative(mean: Option<f64>, value: Option<f64>) -> f64 {
    match (mean, value) {
        (Some(avg), Some(v)) if v != 0.0 => avg / (avg + v),
        _ => 0.5,
    }
}

impl Input {
    fn row<'a>(&'a self, agent: &'a str, phase: &str) -> Option<Row<'a>> {
        let link = self.links.iter().find(|l| l.id == agent);
        if link.is_some_and(|l| {
            l.installed == Some(false) || l.logged_in == Some(false) || l.connection_issue
        }) {
            return None;
        }
        let remaining = link
            .into_iter()
            .flat_map(|l| &l.quota)
            .filter(|q| !q.disabled && q.reset_at.is_none_or(|reset| reset > self.now))
            .filter_map(|q| q.remaining)
            .reduce(f64::min);
        if remaining == Some(0.0) {
            return None;
        }
        let model_id = self.models.get(agent).map_or("", String::as_str);
        let samples: Vec<_> = self
            .samples
            .iter()
            .rev()
            .filter(|s| {
                s.agent == agent
                    && s.phase == phase
                    && s.model_id.as_deref().unwrap_or("") == model_id
                    && (0.0..WINDOW_MS).contains(&(self.now - s.at))
            })
            .take(MAX_SAMPLES)
            .collect();
        Some(Row {
            agent,
            model_id,
            count: samples.len(),
            successes: samples.iter().filter(|s| s.ok).count(),
            ms: median(samples.iter().filter(|s| s.ok).filter_map(|s| s.ms)),
            tokens: median(samples.iter().filter_map(|s| s.tokens)),
            remaining,
            score: 0,
        })
    }

    fn rankings(&self, phase: &str) -> Vec<Row<'_>> {
        let mut rows: Vec<_> = self
            .pool
            .iter()
            .filter_map(|agent| self.row(agent, phase))
            .collect();
        let avg_ms = mean(rows.iter().filter_map(|r| r.ms));
        let avg_tokens = mean(rows.iter().filter_map(|r| r.tokens));
        for row in &mut rows {
            let success = (row.successes + 2) as f64 / (row.count + 3) as f64;
            let capacity = row.remaining.unwrap_or(60.0) / 100.0;
            row.score = (60.0 * success
                + 15.0 * relative(avg_ms, row.ms)
                + 10.0 * relative(avg_tokens, row.tokens)
                + 15.0 * capacity)
                .round() as i64;
        }
        // Stable sort preserves pool order on a tie.
        rows.sort_by_key(|r| Reverse(r.score));
        rows
    }
}

pub(crate) fn rank(input: Value) -> Result<Value, &'static str> {
    let input: Input = serde_json::from_value(input).map_err(|_| "invalid ranking input")?;
    let phase = input.phase.as_deref().ok_or("missing phase")?;
    Ok(json!(input.rankings(phase)))
}

pub(crate) fn route(input: Value) -> Result<Value, &'static str> {
    let input: Input = serde_json::from_value(input).map_err(|_| "invalid routing input")?;
    let steps = input.steps.as_ref().ok_or("missing steps")?;
    let mut rankings = BTreeMap::new();
    let mut chosen = BTreeMap::new();
    // Resolve dependencies first, but return owners in display order.
    let mut agents = vec![""; steps.len()];
    for index in assignment_order(steps)? {
        let step = &steps[index];
        let phase = step
            .phase
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("implement");
        let rows = rankings
            .entry(phase)
            .or_insert_with(|| input.rankings(phase));
        let id = (!step.step_id.is_empty()).then_some(step.step_id.as_str());
        let mut agent = step.agent.as_str();
        if !step.computer_use && (id.is_some() || steps.len() == 1) {
            // Use actual assigned owners, including any changes earlier in this plan.
            let independent = |r: &Row<'_>| {
                !step
                    .depends_on
                    .iter()
                    .any(|dep| chosen.get(dep.as_str()) == Some(&r.agent))
            };
            let isolate = phase == "verify" && rows.iter().any(independent);
            let mut candidates = rows.iter().filter(|r| !isolate || independent(r));
            if let Some(best) = candidates.next() {
                let change = candidates.find(|r| r.agent == agent).is_none_or(|current| {
                    best.score >= current.score + 7
                        && (best.count >= 3
                            || current.count >= 3
                            || current.remaining.is_some_and(|left| left <= 15.0))
                });
                if change {
                    agent = best.agent;
                }
            }
        }
        if let Some(id) = id {
            chosen.insert(id, agent);
        }
        agents[index] = agent;
    }
    Ok(json!({ "agents": agents, "rankings": rankings }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_telemetry_is_neutral_and_ties_are_stable() {
        let rows = rank(json!({
            "phase":"implement", "pool":["codex","anti","claude"], "now":100,
        }))
        .unwrap();
        assert_eq!(
            rows,
            json!(["codex", "anti", "claude"].map(|agent| json!({
                "agent":agent, "modelId":"", "count":0, "successes":0,
                "ms":null, "tokens":null, "remaining":null, "score":62
            })))
        );
    }

    #[test]
    fn only_active_quota_windows_and_usable_links_participate() {
        let rows = rank(json!({
            "phase":"implement", "pool":["a","b","c","d","e"], "now":100, "links":[
                {"id":"a","installed":false}, {"id":"b","loggedIn":false}, {"id":"c","connectionIssue":true},
                {"id":"d","quota":[{"remaining":80},{"remaining":0,"resetAt":101}]},
                {"id":"e","quota":[{"remaining":0,"resetAt":100},{"remaining":0,"disabled":true},
                    {"remaining":89},{"remaining":41,"resetAt":null},{"remaining":null}]}
            ]
        })).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["agent"], "e");
        assert_eq!(rows[0]["remaining"], 41.0);
    }

    #[test]
    fn model_phase_and_age_are_filtered_before_the_sample_cap() {
        let now = WINDOW_MS + 1.0;
        let sample = |model, phase, at, ok, ms, tokens| {
            json!({
                "agent":"a", "modelId":model, "phase":phase, "at":at, "ok":ok, "ms":ms, "tokens":tokens
            })
        };
        let mut samples = vec![sample("v2", "verify", now, false, 5, 200); 31];
        samples.extend([
            sample("v2", "verify", now, true, 40, 70),
            sample("v2", "verify", now, true, 10, 80),
            sample("v1", "verify", now, true, 1, 1),
            sample("v2", "implement", now, true, 1, 1),
            sample("v2", "verify", now + 1.0, true, 1, 1),
            sample("v2", "verify", 1.0, true, 1, 1),
        ]);
        let rows = rank(json!({"pool":["a"], "models":{"a":"v2"}, "now":now,
            "samples":samples, "phase":"verify"}))
        .unwrap();
        assert_eq!(rows[0]["count"], 30);
        assert_eq!(rows[0]["successes"], 2);
        assert_eq!(rows[0]["ms"], 40.0);
        assert_eq!(rows[0]["tokens"], 200.0);
        assert_eq!(rows[0]["score"], 29);
    }

    #[test]
    fn verification_follows_the_reassigned_writer_and_respects_fixed_steps() {
        let mut input = json!({
            "pool":["a","b"], "now":100, "links":[
                {"id":"a","quota":[{"remaining":4}]}, {"id":"b","quota":[{"remaining":97}]}
            ],
            "steps":[
                {"stepId":"write","agent":"a"},
                {"stepId":"read","agent":"b","phase":"verify","dependsOn":["write"]},
                {"stepId":"ui","agent":"a","computerUse":true},
                {"agent":"a"}
            ]
        });
        let result = route(input.clone()).unwrap();
        assert_eq!(result["agents"], json!(["b", "a", "a", "a"]));
        assert_eq!(result["rankings"]["verify"][0]["agent"], "b");
        input["pool"] = json!(["b"]);
        assert_eq!(route(input).unwrap()["agents"], json!(["b", "b", "a", "a"]));
    }

    #[test]
    fn measured_advantage_requires_enough_history() {
        let mut input = json!({
            "pool":["a","b"], "now":100, "steps":[{"agent":"a"}],
            "samples":[{"agent":"a","phase":"implement","ok":false,"at":100,"ms":10}]
        });
        assert_eq!(route(input.clone()).unwrap()["agents"], json!(["a"]));
        input["samples"] = json!(vec![input["samples"][0].clone(); 3]);
        assert_eq!(route(input).unwrap()["agents"], json!(["b"]));
    }
}
