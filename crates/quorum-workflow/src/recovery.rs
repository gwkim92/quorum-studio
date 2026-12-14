//! Recovery decisions use durable step metadata only. The host retains paths,
//! commands, approval keys and account sessions, and commits changes atomically.
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const BAD_PLAN: &str = "선행 단계가 누락되었거나 순환합니다. 세션에서 계획을 확인하세요.";
const BAD_COUNT: &str = "남은 단계별 담당자를 선택하세요.";
const BAD_OWNER: &str = "사용 가능한 담당자를 선택하세요.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    id: String,
    step_id: String,
    agent: String,
    status: String,
    workspace: u64,
    #[serde(default)]
    depends_on: Vec<String>,
    phase: Option<String>,
    #[serde(default)]
    command_gate: bool,
    #[serde(default)]
    requires_command: bool,
    #[serde(default)]
    has_outputs: bool,
    #[serde(default)]
    pending_integration: bool,
    #[serde(default)]
    attempts: u64,
    #[serde(default)]
    project_revision: u64,
}

#[derive(Deserialize)]
struct Candidate {
    agent: String,
    count: usize,
}

#[derive(Deserialize)]
struct Scores {
    implement: Vec<Candidate>,
    verify: Vec<Candidate>,
}

#[derive(Deserialize)]
struct Member {
    id: String,
    connected: bool,
}

#[derive(Deserialize)]
struct Preview {
    steps: Vec<Step>,
    revision: u64,
    command: bool,
    scores: Scores,
    team: Vec<Member>,
}

impl Preview {
    fn anchor(&self) -> Result<&Step, &'static str> {
        if self.steps.is_empty() {
            return Err("중단된 계획을 찾을 수 없습니다.");
        }
        if self.steps.iter().any(|t| t.status == "running") {
            return Err("진행 중인 실행이 끝난 뒤 다시 확인하세요.");
        }
        if self.steps.iter().any(|t| t.pending_integration) {
            return Err("미반영 작업 사본을 먼저 병합하거나 정리하세요.");
        }
        let anchor = self
            .steps
            .iter()
            .find(|t| {
                matches!(
                    t.status.as_str(),
                    "error" | "stopped" | "unverified" | "blocked"
                )
            })
            .ok_or("재개할 단계가 없습니다.")?;
        if self.steps.iter().any(|t| t.workspace != anchor.workspace) {
            return Err("단계별 작업 폴더가 다릅니다. 작업 사본을 먼저 확인하세요.");
        }
        let gate = self
            .steps
            .iter()
            .find(|t| t.command_gate && t.status != "done");
        if !self.command && gate.is_some_and(|t| t.requires_command || !t.has_outputs) {
            return Err("세션 설정에서 검증 명령을 복원하세요.");
        }
        Ok(anchor)
    }

    fn suggest(&self, step: &Step, owners: &HashSet<&str>) -> (&str, &'static str) {
        let verify = step.phase.as_deref() == Some("verify");
        let options = if verify {
            &self.scores.verify
        } else {
            &self.scores.implement
        };
        let connected =
            |row: &Candidate| self.team.iter().any(|m| m.id == row.agent && m.connected);
        // Unknown connections can be considered only if none is confirmed.
        let confirmed = options.iter().any(connected);
        let available = options.iter().filter(|row| !confirmed || connected(row));
        let independent = verify
            && available
                .clone()
                .any(|r| !owners.contains(r.agent.as_str()));
        let mut candidates =
            available.filter(|r| !independent || !owners.contains(r.agent.as_str()));
        if let Some(current) = candidates.clone().find(|r| r.agent == step.agent) {
            return (&current.agent, "기존 담당 유지");
        }
        let Some(pick) = candidates.next() else {
            return ("", "");
        };
        let basis = if independent {
            "선행 작업과 분리 검증"
        } else if pick.count > 0 {
            "가용 후보 중 역할별 성과 우선"
        } else {
            "가용 후보 중 배정"
        };
        (&pick.agent, basis)
    }
}

pub(crate) fn preview(input: Value) -> Result<Value, &'static str> {
    let plan: Preview = serde_json::from_value(input).map_err(|_| BAD_PLAN)?;
    let anchor = plan.anchor()?;
    // Plan order is topological. Use the suggested owner of each dependency,
    // not the agent that was unavailable when the previous run stopped.
    let mut prior = HashMap::<&str, (&Step, &str)>::new();
    let mut rows = Vec::with_capacity(plan.steps.len());
    for step in &plan.steps {
        let mut owners = HashSet::new();
        let mut requires = Vec::new();
        let mut waiting = Vec::new();
        for key in &step.depends_on {
            let &(required, owner) = prior.get(key.as_str()).ok_or(BAD_PLAN)?;
            owners.insert(owner);
            requires.push(&required.id);
            if required.status != "done" {
                waiting.push(&required.id);
            }
        }
        let done = step.status == "done";
        let fixed = done || step.command_gate;
        let (suggested, basis) = if fixed {
            (step.agent.as_str(), "")
        } else {
            plan.suggest(step, &owners)
        };
        if prior.insert(&step.step_id, (step, suggested)).is_some() {
            return Err(BAD_PLAN);
        }
        rows.push(json!({
            "id": step.id, "fixed": fixed, "waiting": waiting, "requires": requires,
            "suggested": suggested, "basis": basis,
            "stale": (done || step.attempts > 0) && step.project_revision != plan.revision,
        }));
    }
    Ok(json!({"anchorId": anchor.id, "steps": rows}))
}

pub(crate) fn assign(input: Value) -> Result<Value, &'static str> {
    let steps = input["steps"].as_array().ok_or(BAD_COUNT)?;
    let editable = steps.iter().filter(|s| s["fixed"] == false);
    let choices = input["assignments"].as_array().ok_or(BAD_COUNT)?;
    if choices.len() != editable.clone().count() {
        return Err(BAD_COUNT);
    }
    let team = input["team"].as_array().ok_or(BAD_OWNER)?;
    let mut by_id = HashMap::new();
    for choice in choices {
        let id = choice["id"].as_str().ok_or(BAD_OWNER)?;
        if by_id.insert(id, choice).is_some() {
            return Err(BAD_OWNER);
        }
    }
    let mut changes = Vec::new();
    for step in editable {
        let id = step["id"].as_str().ok_or(BAD_OWNER)?;
        let choice = by_id.remove(id).ok_or(BAD_OWNER)?;
        let agent = choice["agent"].as_str().ok_or(BAD_OWNER)?;
        let fresh = choice["fresh"].as_bool().ok_or(BAD_OWNER)?;
        if !team
            .iter()
            .any(|m| m["id"] == agent && m["available"] == true)
        {
            return Err(BAD_OWNER);
        }
        if fresh || step["agent"] != agent {
            changes.push(json!({"id": id, "agent": agent}));
        }
    }
    Ok(Value::Array(changes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        let scores = json!([{"agent":"codex","count":10},{"agent":"claude","count":4}]);
        json!({
            "revision":2,"command":true,
            "team":[{"id":"codex","connected":true},{"id":"claude","connected":true}],
            "scores":{"implement":scores,"verify":scores},
            "steps":[
                {"id":"1","stepId":"a","workspace":0,"agent":"anti","status":"done","projectRevision":1},
                {"id":"2","stepId":"b","workspace":0,"agent":"anti","status":"stopped","attempts":1,"dependsOn":["a"]},
                {"id":"3","stepId":"c","workspace":0,"agent":"codex","status":"blocked","phase":"verify","dependsOn":["b"]},
                {"id":"4","stepId":"d","workspace":0,"agent":"anti","status":"blocked","commandGate":true,"dependsOn":["a","c"]}
            ],
        })
    }

    #[test]
    fn suggestions_follow_reassigned_dependencies_and_leave_done_and_gate_fixed() {
        let result = preview(sample()).unwrap();
        assert_eq!(result["anchorId"], "2");
        let steps = &result["steps"];
        assert_eq!(steps[0]["suggested"], "anti");
        assert_eq!(steps[0]["fixed"], true);
        assert_eq!(steps[0]["stale"], true);
        assert_eq!(steps[1]["suggested"], "codex");
        assert_eq!(steps[1]["stale"], true);
        assert_eq!(steps[2]["suggested"], "claude");
        assert_eq!(steps[2]["basis"], "선행 작업과 분리 검증");
        assert_eq!(steps[2]["stale"], false);
        assert_eq!(steps[3]["fixed"], true);
        assert_eq!(steps[3]["requires"], json!(["1", "3"]));
        assert_eq!(steps[3]["waiting"], json!(["3"]));
    }

    #[test]
    fn prefer_connected_agents_then_allow_unknowns_but_never_invent_an_owner() {
        let mut input = sample();
        input["team"][1]["connected"] = json!(false);
        let plan = preview(input.clone()).unwrap();
        assert_eq!(plan["steps"][2]["basis"], "기존 담당 유지");
        input["team"][0]["connected"] = json!(false);
        assert_eq!(
            preview(input.clone()).unwrap()["steps"][2]["suggested"],
            "claude"
        );
        input["scores"]["verify"] = json!([]);
        assert_eq!(preview(input).unwrap()["steps"][2]["suggested"], "");
    }

    #[test]
    fn check_workspace_status_dependencies_and_command_before_resuming() {
        for (key, value, text) in [
            ("status", json!("running"), "진행 중"),
            ("workspace", json!(1), "작업 폴더"),
            ("pendingIntegration", json!(true), "미반영"),
            ("dependsOn", json!(["c"]), "누락"),
        ] {
            let mut input = sample();
            input["steps"][1][key] = value;
            assert!(preview(input).unwrap_err().contains(text));
        }
        let mut input = sample();
        input["command"] = json!(false);
        assert!(preview(input.clone()).unwrap_err().contains("검증 명령"));
        input["steps"][3]["hasOutputs"] = json!(true);
        assert!(preview(input.clone()).is_ok());
        input["steps"][3]["requiresCommand"] = json!(true);
        assert!(preview(input.clone()).unwrap_err().contains("검증 명령"));
        for step in input["steps"].as_array_mut().unwrap() {
            step["status"] = json!("done");
        }
        assert_eq!(preview(input), Err("재개할 단계가 없습니다."));
    }

    #[test]
    fn validate_all_assignments_before_returning_only_transfers_and_fresh_sessions() {
        let mut input = json!({
            "steps":[{"id":"a","agent":"codex","fixed":true},{"id":"b","agent":"codex","fixed":false},{"id":"c","agent":"anti","fixed":false}],
            "team":[{"id":"codex","available":true},{"id":"anti","available":false}],
            "assignments":[{"id":"c","agent":"codex","fresh":false},{"id":"b","agent":"codex","fresh":false}]
        });
        assert_eq!(
            assign(input.clone()).unwrap(),
            json!([{"id":"c","agent":"codex"}])
        );
        input["assignments"][1]["fresh"] = json!(true);
        assert_eq!(
            assign(input.clone()).unwrap(),
            json!([{"id":"b","agent":"codex"},{"id":"c","agent":"codex"}])
        );
        for (key, value) in [
            ("id", json!("a")),
            ("id", json!("c")),
            ("agent", json!("anti")),
            ("fresh", json!("false")),
        ] {
            let mut invalid = input.clone();
            invalid["assignments"][1][key] = value;
            assert_eq!(assign(invalid), Err(BAD_OWNER));
        }
        input["assignments"] = json!([]);
        assert_eq!(assign(input), Err(BAD_COUNT));
    }
}
