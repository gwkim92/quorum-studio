//! Scheduling is a pure decision over a snapshot. Git, provider calls and
//! persisting transitions are left to the host that owns the original tasks.
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

type Decision = Result<Value, &'static str>;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Step {
    pub(super) step_id: String,
    pub(super) agent: String,
    pub(super) depends_on: Vec<String>,
    pub(super) phase: Option<String>,
    status: Option<String>,
    attempts: u64,
    worktree: bool,
    pending_integration: bool,
    command_gate: bool,
    pub(super) computer_use: bool,
}

impl Step {
    fn verify(&self) -> bool {
        self.phase.as_deref() == Some("verify")
    }

    fn done(&self) -> bool {
        self.status.as_deref() == Some("done")
    }
}

fn steps(input: &Value) -> Result<Vec<Step>, &'static str> {
    // serde also accepts positional arrays for structs. The host must send
    // named fields so that step IDs cannot be reinterpreted by field order.
    if input["steps"]
        .as_array()
        .is_none_or(|rows| rows.iter().any(|row| !row.is_object()))
    {
        return Err("invalid plan steps");
    }
    Vec::deserialize(&input["steps"]).map_err(|_| "invalid plan steps")
}

struct Plan<'a> {
    by_id: HashMap<&'a str, &'a Step>,
    ordered: Vec<&'a Step>,
}

impl<'a> Plan<'a> {
    fn new(steps: &'a [Step]) -> Result<Self, &'static str> {
        let mut by_id = HashMap::new();
        for step in steps {
            if step.step_id.trim().is_empty() || by_id.insert(step.step_id.as_str(), step).is_some()
            {
                return Err("invalid or duplicate step ID");
            }
        }
        // Match orderPlanSteps' depth-first encounter order without recursing
        // on arbitrary depth from a saved workflow.
        let mut ordered = Vec::with_capacity(steps.len());
        let mut done = HashSet::new();
        let mut visiting = HashSet::new();
        let mut stack = Vec::new();
        for root in steps {
            stack.push((root, false));
            while let Some((step, exit)) = stack.pop() {
                let id = step.step_id.as_str();
                if exit {
                    visiting.remove(id);
                    done.insert(id);
                    ordered.push(step);
                } else if !done.contains(id) {
                    if !visiting.insert(id) {
                        return Err("cyclic dependencies");
                    }
                    stack.push((step, true));
                    for dep in step.depends_on.iter().rev() {
                        let parent = *by_id.get(dep.as_str()).ok_or("unknown dependency")?;
                        stack.push((parent, false));
                    }
                }
            }
        }
        Ok(Self { by_id, ordered })
    }

    fn ancestors(&self, check: &'a Step) -> HashSet<&'a str> {
        let mut ids: HashSet<_> = check.depends_on.iter().map(String::as_str).collect();
        for step in self.ordered.iter().rev() {
            if ids.contains(step.step_id.as_str()) {
                ids.extend(step.depends_on.iter().map(String::as_str));
            }
        }
        ids
    }

    // Propagate through all descendants, including completed writers, but
    // only ask the host to repeat evidence checks. Command gates run separately.
    fn stale(&self, writer: Option<&'a Step>) -> Vec<&'a str> {
        let mut affected = HashSet::new();
        if let Some(step) = writer {
            affected.insert(step.step_id.as_str());
        }
        let mut checks = Vec::new();
        for step in &self.ordered {
            if writer.is_some()
                && !step
                    .depends_on
                    .iter()
                    .any(|id| affected.contains(id.as_str()))
            {
                continue;
            }
            affected.insert(&step.step_id);
            if step.verify() && !step.command_gate && step.done() {
                checks.push(step.step_id.as_str());
            }
        }
        checks
    }
}

pub(crate) fn order(input: Value) -> Decision {
    let rows = steps(&input)?;
    let plan = Plan::new(&rows)?;
    let ordered: Vec<_> = plan.ordered.iter().map(|s| &s.step_id).collect();
    if input["schedule"] == true {
        let remaining: Vec<_> = plan
            .ordered
            .iter()
            .filter(|s| !s.done() && !s.command_gate)
            .map(|s| &s.step_id)
            .collect();
        return Ok(json!({"ordered":ordered,"remaining":remaining}));
    }
    Ok(json!(ordered))
}

pub(super) fn assignment_order(rows: &[Step]) -> Result<Vec<usize>, &'static str> {
    if rows.iter().any(|s| s.step_id.is_empty()) {
        return Ok((0..rows.len()).collect());
    }
    let indices: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, s)| (&s.step_id, i))
        .collect();
    Ok(Plan::new(rows)?
        .ordered
        .iter()
        .map(|s| indices[&s.step_id])
        .collect())
}

// Pre-stepId plans used agent names as dependencies. Return indices so even
// legacy assignments with identical agents keep their original task objects.
pub(crate) fn waves(input: Value) -> Decision {
    let rows = steps(&input)?;
    let present: HashSet<_> = rows.iter().map(|s| &s.agent).collect();
    let mut completed = HashSet::new();
    let mut remaining: Vec<_> = (0..rows.len()).collect();
    let mut waves = Vec::new();
    while !remaining.is_empty() {
        let mut ready = Vec::new();
        remaining.retain(|&index| {
            let step = &rows[index];
            let waits = step
                .depends_on
                .iter()
                .any(|dep| dep != &step.agent && present.contains(dep) && !completed.contains(dep));
            if !waits {
                ready.push(index);
            }
            waits
        });
        if ready.is_empty() {
            ready.push(remaining.remove(0));
        }
        completed.extend(ready.iter().map(|&i| &rows[i].agent));
        waves.push(ready);
    }
    Ok(json!(waves))
}

pub(crate) fn complete(mut input: Value) -> Decision {
    let mut rows = steps(&input)?;
    let command = input["command"] == true;
    let mut output = input["steps"].take();
    let originals = output.as_array_mut().ok_or("invalid plan steps")?;
    let legacy = originals.iter().all(|step| step.get("stepId").is_none());
    let required: HashSet<_> = rows
        .iter()
        .flat_map(|s| s.depends_on.iter().cloned())
        .collect();
    if legacy {
        for step in &mut rows {
            step.step_id.clone_from(&step.agent);
        }
    }
    let writers: Vec<_> = rows
        .iter()
        .filter(|step| !step.verify())
        .map(|s| s.step_id.clone())
        .collect();
    for (step, record) in rows.iter_mut().zip(originals.iter_mut()) {
        if legacy && step.verify() {
            let mut seen = HashSet::new();
            step.depends_on.extend(writers.iter().cloned());
            step.depends_on.retain(|id| seen.insert(id.clone()));
        }
        record["stepId"] = json!(step.step_id);
        record["dependsOn"] = json!(step.depends_on);
        if step.verify() {
            record["phase"] = json!("verify");
        }
    }
    let plan = Plan::new(&rows)?;
    if command || writers.is_empty() {
        return Ok(output);
    }
    // Extending an intermediate check could create a cycle. Prefer the
    // terminal check with the widest coverage, breaking ties in reverse order.
    let mut best: Option<(&str, Vec<&String>)> = None;
    for check in plan.ordered.iter().rev() {
        if !check.verify() || required.contains(&check.step_id) {
            continue;
        }
        let covered = plan.ancestors(check);
        let missing: Vec<_> = writers
            .iter()
            .filter(|id| !covered.contains(id.as_str()))
            .collect();
        if missing.is_empty() {
            return Ok(output);
        }
        if best
            .as_ref()
            .is_none_or(|(_, prev)| missing.len() < prev.len())
        {
            best = Some((&check.step_id, missing));
        }
    }
    if let Some((id, missing)) = best {
        let check = originals
            .iter_mut()
            .find(|s| s["stepId"] == id)
            .ok_or("missing check")?;
        let deps = check["dependsOn"]
            .as_array_mut()
            .ok_or("invalid dependencies")?;
        deps.extend(missing.into_iter().map(|id| json!(id)));
    } else {
        let reviewer = input["reviewer"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                plan.ordered
                    .iter()
                    .rfind(|s| !s.verify())
                    .map(|s| s.agent.as_str())
            })
            .ok_or("missing reviewer")?;
        let mut id = String::from("auto-verify");
        let mut suffix = 2;
        while plan.by_id.contains_key(id.as_str()) {
            id = format!("auto-verify-{suffix}");
            suffix += 1;
        }
        originals.push(json!({
            "stepId":id, "agent":reviewer, "phase":"verify",
            "dependsOn":writers, "automaticCheck":true,
        }));
    }
    Ok(output)
}

pub(crate) fn next(input: Value) -> Decision {
    let rows = steps(&input)?;
    let plan = Plan::new(&rows)?;
    let enabled: HashSet<&str> =
        Deserialize::deserialize(&input["enabled"]).map_err(|_| "invalid agents")?;
    let remaining: Vec<&str> =
        Deserialize::deserialize(&input["remaining"]).map_err(|_| "invalid queue")?;
    let mut seen = HashSet::new();
    let mut queue = Vec::new();
    for id in remaining {
        let step = *plan.by_id.get(id).ok_or("unknown queued step")?;
        if !seen.insert(id) || step.done() || step.command_gate {
            return Err("invalid queued step");
        }
        queue.push(step);
    }
    let Some(first) = queue.first() else {
        return Ok(json!({"wave":[], "blockedBy":[], "disabled":false}));
    };
    let pending = |id: &String| !plan.by_id[id.as_str()].done();
    let blocked: Vec<_> = first.depends_on.iter().filter(|id| pending(id)).collect();
    let disabled = !enabled.contains(first.agent.as_str());
    let mut wave = Vec::new();
    if input["parallel"] == true {
        let mut used = HashSet::new();
        for step in &queue {
            if step.verify() || step.computer_use {
                break;
            }
            if step.status.as_deref() != Some("queued")
                || step.attempts > 0
                || step.worktree
                || !enabled.contains(step.agent.as_str())
                || step.depends_on.iter().any(pending)
                || !used.insert(step.agent.as_str())
            {
                continue;
            }
            wave.push(&step.step_id);
        }
        if wave.len() < 2 || wave[0] != &first.step_id {
            wave.clear();
        }
    }
    Ok(json!({"wave":wave, "blockedBy":blocked, "disabled":disabled}))
}

pub(crate) fn repair(input: Value) -> Decision {
    let rows = steps(&input)?;
    let plan = Plan::new(&rows)?;
    let enabled: HashSet<&str> =
        Deserialize::deserialize(&input["enabled"]).map_err(|_| "invalid agents")?;
    let id = input["check"].as_str().ok_or("missing check ID")?;
    let check = *plan
        .by_id
        .get(id)
        .filter(|s| s.verify() && !s.command_gate)
        .ok_or("invalid check")?;
    let ancestors = plan.ancestors(check);
    let writer = plan.ordered.iter().copied().rfind(|s| {
        ancestors.contains(s.step_id.as_str())
            && !s.verify()
            && s.done()
            && enabled.contains(s.agent.as_str())
            && !s.pending_integration
    });
    let stale = writer
        .map(|step| plan.stale(Some(step)))
        .unwrap_or_default();
    Ok(json!({"writer":writer.map(|s| &s.step_id), "stale":stale}))
}

pub(crate) fn invalidate(input: Value) -> Decision {
    let rows = steps(&input)?;
    let plan = Plan::new(&rows)?;
    let writer = match input.get("writer") {
        Some(Value::String(id)) => Some(*plan.by_id.get(id.as_str()).ok_or("unknown writer")?),
        Some(Value::Null) | None => None,
        _ => return Err("invalid writer ID"),
    };
    Ok(json!(plan.stale(writer)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_is_stable_including_diamonds_and_forward_references() {
        let input = json!({"steps":[
            {"stepId":"D","dependsOn":["C","B"]}, {"stepId":"B","dependsOn":["A"]},
            {"stepId":"E"}, {"stepId":"A"}, {"stepId":"C","dependsOn":["A"]},
        ]});
        assert_eq!(order(input).unwrap(), json!(["A", "C", "B", "D", "E"]));
    }

    #[test]
    fn reject_invalid_plans_even_with_command_gate() {
        for rows in [
            json!([[]]),
            json!([{"stepId":"x"}, {"stepId":"x"}]),
            json!([{"stepId":"x"}, {"agent":"a"}]),
            json!([{"stepId":" "}]),
            json!([{"stepId":"x", "dependsOn":"x"}]),
            json!([{"stepId":"x", "dependsOn":["missing"]}]),
            json!([{"stepId":"x", "dependsOn":["y"]}, {"stepId":"y", "dependsOn":["x"]}]),
            json!([{"agent":"a", "dependsOn":["b"]}, {"agent":"b","phase":"verify"}]),
        ] {
            let input = json!({"steps":rows, "command":true});
            assert!(order(input.clone()).is_err());
            assert!(complete(input).is_err());
        }
    }

    #[test]
    fn legacy_checks_wait_for_writers_and_command_supplies_final_gate() {
        let rows = complete(json!({"steps":[
            {"agent":"check","phase":"verify","dependsOn":["build"]},
            {"agent":"setup"}, {"agent":"build","dependsOn":["setup"]},
        ]}))
        .unwrap();
        assert_eq!(rows[0]["dependsOn"], json!(["build", "setup"]));
        assert_eq!(rows[1]["stepId"], "setup");
        assert_eq!(rows.as_array().unwrap().len(), 3);
        let work = json!([{"stepId":"a","agent":"codex","dependsOn":[]}]);
        assert_eq!(
            complete(json!({"steps":work,"command":true})).unwrap(),
            work
        );
    }

    #[test]
    fn terminal_check_preserves_transitive_coverage_and_explicit_phase() {
        let rows = complete(json!({"steps":[
            {"stepId":"a"}, {"stepId":"b","dependsOn":["a"]}, {"stepId":"c"},
            {"stepId":"early","phase":"verify","dependsOn":["c"]},
            {"stepId":"last","phase":"verify","dependsOn":["b"]},
        ]}))
        .unwrap();
        assert_eq!(rows[3]["dependsOn"], json!(["c"]));
        assert_eq!(rows[4]["dependsOn"], json!(["b", "c"]));
        assert_eq!(rows[4]["phase"], "verify");
        assert_eq!(complete(json!({"steps":rows})).unwrap(), rows);
    }

    #[test]
    fn missing_phase_does_not_replace_a_final_check() {
        let rows = complete(json!({"steps":[
            {"stepId":"a","agent":"a"}, {"stepId":"b","agent":"b","dependsOn":["a"]},
        ]}))
        .unwrap();
        assert!(rows[1].get("phase").is_none());
        assert_eq!(rows[2]["phase"], "verify");
        assert_eq!(rows[2]["dependsOn"], json!(["a", "b"]));
    }

    #[test]
    fn intermediate_check_does_not_gain_cyclic_dependencies() {
        let rows = complete(json!({"steps":[
            {"stepId":"auto-verify","agent":"a"},
            {"stepId":"auto-verify-2","agent":"b","phase":"verify","dependsOn":["auto-verify"]},
            {"stepId":"finish","agent":"a","dependsOn":["auto-verify-2"]},
        ],"reviewer":"c"}))
        .unwrap();
        assert_eq!(
            rows[3],
            json!({
                "stepId":"auto-verify-3","agent":"c","phase":"verify","automaticCheck":true,
                "dependsOn":["auto-verify","finish"],
            })
        );
        assert!(order(json!({"steps":rows})).is_ok());
    }

    #[test]
    fn parallelism_requires_new_independent_steps_and_stops_at_barriers() {
        let mut input = json!({"steps":[
            {"stepId":"setup","agent":"a","status":"done"},
            {"stepId":"first","agent":"a","status":"queued","dependsOn":["setup"]},
            {"stepId":"same","agent":"a","status":"queued"},
            {"stepId":"wait","agent":"b","status":"queued","dependsOn":["first"]},
            {"stepId":"retry","agent":"b","status":"queued","attempts":1},
            {"stepId":"tree","agent":"b","status":"queued","worktree":true},
            {"stepId":"new","agent":"b","status":"queued"},
            {"stepId":"check","agent":"c","status":"queued","phase":"verify"},
            {"stepId":"later","agent":"c","status":"queued"},
        ],"remaining":["first","same","wait","retry","tree","new","check","later"],
        "parallel":true,"enabled":["a","b","c"]});
        assert_eq!(
            next(input.clone()).unwrap()["wave"],
            json!(["first", "new"])
        );
        input["steps"][6]["computerUse"] = json!(true);
        assert_eq!(next(input.clone()).unwrap()["wave"], json!([]));
        input["remaining"] = json!(["setup"]);
        assert!(next(input.clone()).is_err());
        input["remaining"] = json!(["unknown"]);
        assert!(next(input).is_err());
    }

    #[test]
    fn blocked_or_disabled_head_cannot_be_skipped() {
        let mut input = json!({"steps":[
            {"stepId":"first","agent":"a","status":"blocked"},
            {"stepId":"wait","agent":"b","status":"queued","dependsOn":["first"]},
            {"stepId":"new","agent":"c","status":"queued"},
            {"stepId":"other","agent":"a","status":"queued"},
        ],"remaining":["wait","new","other"], "parallel":true,"enabled":["a","c"]});
        assert_eq!(
            next(input.clone()).unwrap(),
            json!({"wave":[],"blockedBy":["first"],"disabled":true})
        );
        input["steps"][0]["status"] = json!("done");
        input["enabled"] = json!(["a", "b", "c"]);
        input["parallel"] = json!(false);
        assert_eq!(
            next(input).unwrap(),
            json!({"wave":[],"blockedBy":[],"disabled":false})
        );
    }

    #[test]
    fn repair_selects_only_eligible_ancestors_and_invalidates_dependent_checks() {
        let mut input = json!({"steps":[
            {"stepId":"a","agent":"a","status":"done"},
            {"stepId":"b","agent":"b","dependsOn":["a"],"status":"done"},
            {"stepId":"early","phase":"verify","dependsOn":["b"],"status":"done"},
            {"stepId":"pending","agent":"b","dependsOn":["early"],"status":"done","pendingIntegration":true},
            {"stepId":"unrelated","agent":"b","status":"done"},
            {"stepId":"independent","phase":"verify","dependsOn":["unrelated"],"status":"done"},
            {"stepId":"failed","phase":"verify","dependsOn":["pending"],"status":"blocked"},
            {"stepId":"gate","phase":"verify","dependsOn":["early"],"status":"done","commandGate":true},
        ],"enabled":["a","b"],"check":"failed"});
        assert_eq!(
            repair(input.clone()).unwrap(),
            json!({"writer":"b","stale":["early"]})
        );
        input["enabled"] = json!(["a"]);
        assert_eq!(
            repair(input.clone()).unwrap(),
            json!({"writer":"a","stale":["early"]})
        );
        input["enabled"] = json!([]);
        assert_eq!(
            repair(input.clone()).unwrap(),
            json!({"writer":null,"stale":[]})
        );
        input["writer"] = Value::Null;
        assert_eq!(
            invalidate(input.clone()).unwrap(),
            json!(["early", "independent"])
        );
        input["writer"] = json!("a");
        assert_eq!(invalidate(input).unwrap(), json!(["early"]));
    }
}
