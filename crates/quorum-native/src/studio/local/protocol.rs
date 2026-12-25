//! Structured reports belong to one invocation. A CLI can supply an outcome,
//! never a grant, an executable, a workspace or the identity of a task.
use super::*;
use std::sync::{Arc, Mutex};
const DECIDE: &str = "quorum_submit_decision";
const REVIEW: &str = "quorum_submit_review";
const RESULT: &str = "quorum_report_result";
use workflow::RESULT_NEEDS;
const PERMISSION: &str = "quorum_request_permission";
const BRIEF: &str = "quorum_update_brief";
pub(super) const MEMORY: &str = "quorum_save_memory";
const INVALID: &str = "INVALID_INPUT";

use workflow::ReviewSpec;

#[derive(Clone)]
struct Decision {
    actions: Vec<&'static str>,
    agents: Value,
    may_edit: bool,
}

impl Decision {
    fn accepts(&self, v: &Value) -> bool {
        let Some(action) = v["action"].as_str() else {
            return false;
        };
        self.actions.contains(&action)
            && v["message"].is_string()
            && if matches!(action, "work" | "plan") {
                v["requirements"].is_array()
            } else {
                v.get("requirements")
                    .is_none_or(|r| r.as_array().is_some_and(Vec::is_empty))
            }
            && (action != "direct" || workflow::direct_proposal(v))
            && (action != "approve"
                || v["planTaskIds"]
                    .as_array()
                    .is_some_and(|ids| !ids.is_empty()))
            && v.get("computerUse").is_none_or(|v| v == false)
            && v.get("write").is_none_or(|v| {
                v == false
                    || v == true
                        && matches!(action, "work" | "team" | "approve" | "resume" | "direct")
                        && self.may_edit
            })
    }
}

pub(super) fn allowed(deciding: bool, reviewing: bool, name: &str) -> bool {
    if reviewing {
        return name == REVIEW;
    }
    name == BRIEF
        || if deciding {
            name == DECIDE
        } else {
            matches!(name, RESULT | PERMISSION)
        }
}
pub(super) fn memory_tool() -> Value {
    json!({"name":MEMORY,"description":"Save a confirmed note for this room only. Never include credentials or personal data.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["note"],"properties":{
            "note":{"type":"string","minLength":2,"maxLength":280},
            "category":{"type":"string","enum":["decision","fact","constraint","preference","status"]}}}})
}
pub(super) fn tools(reports: &Reports) -> Vec<Value> {
    let text = json!({"type":"string"});
    let items = json!({"type":"array","items":text});
    let brief = json!({"type":"object","additionalProperties":false,"properties":{"goal":text,"done":items,"next":items,"blocked":items}});
    let tool = |name: &str, description: &str, required: Vec<&str>, properties: Value| {
        json!({
        "name":name,"description":description,"inputSchema":{"type":"object","additionalProperties":false,"required":required,"properties":properties}})
    };
    if let Some(spec) = &reports.review {
        return vec![json!({
            "name": REVIEW,
            "description":"Submit per-step checks and any new defects in the current review scope.",
            "inputSchema":spec.schema()
        })];
    }
    let mut tools = vec![
        json!({"name":BRIEF,"description":"Update this room's status board.","inputSchema":brief}),
    ];
    if let Some(decision) = &reports.decision {
        let agent = json!({"type":"string","enum":decision.agents});
        let no_computer = json!({"type":"boolean","enum":[false]});
        let task = json!({"type":"object","required":["agent","title","instruction","phase","scope","stepId","dependsOn","computerUse"],"properties":{
            "stepId":text,"agent":agent,"title":text,
            "instruction":text,"scope":{"type":"string","enum":["workspace","external"]},"computerUse":no_computer,"phase":{"type":"string","enum":["implement","verify"]},"dependsOn":items}});
        let mut write = json!({"type":"boolean","description":"True only when the user requests an edit and the host allows it. False for an answer, plan or audit."});
        if !decision.may_edit {
            write["enum"] = json!([false]);
        }
        let mut required = vec!["action", "message", "write"];
        let mut properties = json!({
            "action":{"type":"string","enum":decision.actions},"message":text,"tasks":{"type":"array","items":task},
            "consultations":{"type":"array","items":{"type":"object","required":["agent","question"],"properties":{"agent":agent,"question":text}}},
            "preset":{"type":"string","enum":["","general","review","architecture","redteam"]},
            "participants":{"type":"array","items":agent.clone()},
            "temporaryRoles":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["agent","role"],"properties":{"agent":agent,"role":text}}},
            "questions":items,"questionOptions":{"type":"array","items":items},"planTaskIds":items,"taskId":text,
            "write":write,"computerUse":no_computer,"brief":brief});
        if !decision.actions.contains(&"direct") {
            properties["requirements"] = workflow::requirements::schema();
            required.push("requirements");
        }
        tools.push(tool(DECIDE,"Submit one decision. Map each requested edit to its source and implementation steps in requirements. For approve, enumerate each selected ID in planTaskIds, including when selecting all. Only workspace tasks can run. When offered, direct requires a user-requested external action, write=true and tasks=[].",required,properties));
    } else {
        tools.push(tool(RESULT,"Report this step's outcome. Check alternatives within current permissions first. If a user decision remains unresolved, report blocked with need=userAction and state the decision in message. Use reason=conflict for conflicting changes.",vec!["status","reason"],json!({
            "status":{"type":"string","enum":["done","blocked"]},"reason":{"type":"string","enum":["none","permission","external","tool","conflict","other"]},
            "need":{"type":"string","enum":RESULT_NEEDS,"description":"Omit or leave empty for done. Reporting a need does not grant access."},
            "blockedNeed":{"type":"string","enum":RESULT_NEEDS,"description":"Legacy alias for need. Supply only one."},
            "message":text,"brief":brief})));
        tools.push(tool(PERMISSION,"Check alternatives within current permissions before asking the user to act or grant access. Stop work until authorized.",vec!["why","capability"],json!({
            "capability":{"type":"string","enum":["testShell","fullAccess","computerUse","userAction"]},"why":{"type":"string","maxLength":300},
            "command":{"type":"string","maxLength":300,"description":"For testShell and fullAccess, the exact test or build command that has to run. The user sees it and can allow it for the review of this run."}})));
    }
    tools
}

fn result_report(v: &Value) -> Result<Value> {
    let fields = v.as_object().ok_or(INVALID)?;
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "status" | "reason" | "need" | "blockedNeed" | "message" | "brief"
        )
    }) || v.get("message").is_some_and(|m| !m.is_string())
    {
        return Err(INVALID);
    }
    // Match TaskReport's default and reject duplicate aliases even when they agree.
    let need = match (v.get("need"), v.get("blockedNeed")) {
        (None, None) => "",
        (Some(n), None) | (None, Some(n)) => n.as_str().ok_or(INVALID)?,
        (Some(_), Some(_)) => return Err(INVALID),
    };
    let consistent = workflow::valid_outcome(
        v["status"].as_str().ok_or(INVALID)?,
        v["reason"].as_str().ok_or(INVALID)?,
        need,
    );
    if !consistent {
        return Err(INVALID);
    }
    Ok(json!({"status":v["status"],"reason":v["reason"],"need":need,"message":v["message"]}))
}

pub(super) fn why(v: &Value) -> Result<&str> {
    v["why"]
        .as_str()
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && s.encode_utf16().count() <= 300 && !s.chars().any(char::is_control)
        })
        .ok_or(INVALID)
}
/// The check that the agent wants to run. The host decides whether it is one.
pub(super) fn check(v: &Value) -> Result<Option<&str>> {
    match &v["command"] {
        Value::Null => Ok(None),
        Value::String(command) => Ok(Some(command)),
        _ => Err(INVALID),
    }
}
fn brief(v: &Value) -> Result<Value> {
    let map = v.as_object().ok_or(INVALID)?;
    let clean = |s: &Value| {
        s.as_str()
            .is_some_and(|s| s.encode_utf16().count() <= 600 && !s.chars().any(char::is_control))
    };
    if map.is_empty()
        || !map.iter().all(|(k, x)| match k.as_str() {
            "goal" => clean(x),
            "next" | "blocked" | "done" => x
                .as_array()
                .is_some_and(|a| a.len() <= 5 && a.iter().all(clean)),
            _ => false,
        })
    {
        return Err(INVALID);
    }
    Ok(v.clone())
}
pub(crate) fn apply_brief(room: &mut Value, v: Value) -> Result<()> {
    let board = &mut room["brief"];
    if !board.is_object() {
        *board = json!({});
    }
    for (k, val) in brief(&v)?.as_object().ok_or(INVALID)? {
        board[k] = val.clone();
    }
    if v["goal"].is_string() {
        board["goalAuto"] = json!(false);
    }
    room["brief"]["runId"] = room["nativeRun"]["id"].clone();
    room["brief"]["updatedAt"] = json!(crate::studio::now());
    Ok(())
}

#[derive(Default)]
struct State {
    summary_only: bool,
    report: Option<Value>,
    // A review report with a slip in its form.
    draft: Option<Value>,
    approved: Option<String>,
    brief: Option<Value>,
}
#[derive(Clone, Default)]
pub(crate) struct Reports {
    state: Arc<Mutex<State>>,
    decision: Option<Decision>,
    review: Option<ReviewSpec>,
    pub(crate) proofs: workflow::ReviewProofs,
}
impl Reports {
    pub(super) fn new(run: Option<&Value>) -> Self {
        Self {
            decision: run.map(|n| Decision {
                actions: crate::studio::classic::workflow::offered(n),
                agents: n["pool"].clone(),
                may_edit: n["mayEdit"] == true,
            }),
            ..Self::default()
        }
    }
    pub(super) fn for_review(run: &Value, step: &Value) -> Self {
        Self {
            review: Some(ReviewSpec::new(run, step)),
            ..Self::default()
        }
    }
    pub(super) fn deciding(&self) -> bool {
        self.decision.is_some()
    }
    pub(super) fn reviewing(&self) -> bool {
        self.review.is_some()
    }

    #[cfg(test)]
    pub(crate) fn test_result(message: &str) -> Self {
        let reports = Self::default();
        reports
            .submit(
                RESULT,
                &json!({"message":message, "status":"done", "reason":"none"}),
            )
            .unwrap();
        reports
    }
    // A successful provider turn can finish with just a terminal MCP report.
    // A validated result can omit its optional message. Decisions still need one.
    // The message may quote a transport error. Only the CLI reports that error.
    pub(crate) fn has_answer(&self) -> bool {
        self.state.lock().is_ok_and(|s| {
            s.report.as_ref().or(s.draft.as_ref()).is_some_and(|r| {
                (r["status"].is_string() && r["message"].is_null())
                    || r["message"].as_str().is_some_and(|m| !m.trim().is_empty())
            })
        })
    }
    pub(crate) fn begin_summary(&self) -> Result<()> {
        let mut state = self.state.lock().map_err(|_| "STATE")?;
        if state.report.is_some() || state.approved.is_some() {
            return Err("EMPTY_RESPONSE");
        }
        state.summary_only = true;
        Ok(())
    }
    pub(super) fn summary_only(&self) -> bool {
        self.state.lock().map_or(true, |state| state.summary_only)
    }
    pub(super) fn approve(&self, key: &str) -> Result<()> {
        self.state.lock().map_err(|_| "STATE")?.approved = Some(key.to_owned());
        Ok(())
    }
    pub(crate) fn take_approval(&self) -> Result<Option<String>> {
        Ok(self.state.lock().map_err(|_| "STATE")?.approved.take())
    }
    pub(super) fn submit(&self, name: &str, v: &Value) -> Result<Value> {
        if !v.is_object() || v.to_string().len() > 48000 {
            return Err(INVALID);
        }
        let mut state = self.state.lock().map_err(|_| "STATE")?;
        let report = match name {
            BRIEF => {
                state.brief = Some(brief(v)?);
                return Ok(json!({"ok":true}));
            }
            DECIDE if self.decision.as_ref().is_some_and(|d| d.accepts(v)) => v.clone(),
            REVIEW => {
                let spec = self.review.as_ref().ok_or(INVALID)?;
                let problems = spec.problems(v);
                // Say once what is wrong. Keep this report in case no better
                // one follows: it may hold the only words about a defect.
                if !problems.is_empty() && state.report.is_none() && state.draft.is_none() {
                    state.draft = Some(v.clone());
                    return Ok(json!({"ok":false,"error":INVALID,"problems":problems,
                        "requiredCheckIds":spec.ids()}));
                }
                v.clone()
            }
            RESULT => result_report(v)?,
            PERMISSION
                if matches!(
                    v["capability"].as_str(),
                    Some("testShell" | "fullAccess" | "computerUse")
                ) =>
            {
                json!({"status":"blocked","reason":"permission","need":v["capability"],"message":why(v)?})
            }
            _ => return Err(INVALID),
        };
        if state.report.is_some() {
            return Err("ALREADY_SUBMITTED");
        }
        if !v["brief"].is_null() {
            state.brief = Some(brief(&v["brief"])?);
        }
        state.report = Some(report);
        Ok(if name == PERMISSION {
            json!({"approved":false,"blocked":true})
        } else {
            json!({"ok":true})
        })
    }
    // Inspect the original reports before finish() fills missing display text.
    // An omitted outcome, a permission turn or two incompatible answers must
    // not turn into an automatic second write.
    pub(crate) fn conflict(&self, raw: &str) -> Option<Value> {
        let state = self.state.lock().ok()?;
        if state.summary_only || state.approved.is_some() {
            return None;
        }
        let Some(mcp) = &state.report else {
            return workflow::conflict::blocked(raw);
        };
        let report = workflow::conflict::blocked(&mcp.to_string())?;
        let cli = workflow::task_result(raw);
        (cli.is_null() || cli == report).then_some(report)
    }

    pub(crate) fn finish(
        &self,
        raw: String,
        save: impl FnOnce(Value) -> Result<()>,
    ) -> Result<String> {
        let mut state = self.state.lock().map_err(|_| "STATE")?;
        if let Some(board) = state.brief.take() {
            save(board)?;
        }
        let spec = self.review.as_ref();
        let draft = state.draft.take();
        let draft = draft.filter(|_| !spec.is_some_and(|spec| spec.reads(&raw)));
        let Some(mut row) = state.report.take().or(draft) else {
            return Ok(raw);
        };
        // Missing MCP fields cannot cancel an explicit request for a user
        // decision in a simultaneous structured final answer.
        if row["status"] == "blocked" && row["need"] == "" {
            let cli = workflow::task_result(&raw);
            if cli["status"] == "blocked" && cli["need"] != "" {
                row["need"] = cli["need"].clone();
            }
        }
        if !row["action"].is_string()
            && !row["verdict"].is_string()
            && row["message"].as_str().is_none_or(|s| s.trim().is_empty())
        {
            let parsed = serde_json::from_str::<Value>(&raw).unwrap_or_default();
            let body = parsed["message"].as_str().unwrap_or(&raw);
            row["message"] = if !body.trim().is_empty() {
                json!(body)
            } else if row["status"] == "done" {
                json!("담당자가 이 단계의 완료를 보고했습니다.")
            } else {
                json!("담당자가 이 단계를 진행할 수 없다고 보고했습니다.")
            };
        }
        Ok(row.to_string())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_tool_advertises_and_preserves_the_planner_requirement_schema() {
        let run = json!({"pool":["codex"],"mayEdit":true,"hasWorkspace":true});
        let reports = Reports::new(Some(&run));
        let catalog = tools(&reports);
        let input = &catalog.iter().find(|t| t["name"] == DECIDE).unwrap()["inputSchema"];
        assert_eq!(
            input["properties"]["requirements"],
            workflow::requirements::schema()
        );
        assert!(
            input["required"]
                .as_array()
                .unwrap()
                .contains(&json!("requirements"))
        );
        let mut proposal = json!({"action":"work","message":"Edit","write":true,
            "tasks":[{"stepId":"edit","agent":"codex","title":"Edit","instruction":"Fix control",
            "phase":"implement","scope":"workspace","dependsOn":[],"computerUse":false}]});
        assert_eq!(reports.submit(DECIDE, &proposal), Err(INVALID));
        proposal["requirements"] = json!([{"id":"R1","source":"S1","criterion":"click navigates",
            "stepIds":["edit"],"browser":true}]);
        reports.submit(DECIDE, &proposal).unwrap();
        let raw = reports.finish(String::new(), |_| unreachable!()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(), proposal);
    }

    #[test]
    fn review_tool_preserves_new_findings_and_only_accepts_the_host_scope() {
        let run = json!({"classic":true,"requiresEdit":true,"steps":[
            {"stepId":"repair2","role":"work","write":true},
            {"stepId":"final-review","role":"review","dependsOn":["repair2"],"agent":"codex"}
        ]});
        let step = &run["steps"][1];
        let reports = Reports::for_review(&run, step);
        let schema = &tools(&reports)[0]["inputSchema"];
        assert_eq!(schema, &workflow::review_schema(&run, step).unwrap());
        let mut report = json!({"message":"결함 발견","verdict":"FIX",
            "checks":[{"id":"repair2","status":"passed","evidence":"repair.rs:9 확인"}],
            "findings":[{"scope":"other","evidence":"src/store.rs:7 중복 저장"}]});
        // The host knows the scope, so a wrong one costs nothing.
        assert_eq!(reports.submit(REVIEW, &report).unwrap()["ok"], true);
        let raw = reports.finish(String::new(), |_| unreachable!()).unwrap();
        assert_eq!(workflow::review_decision(&raw, &run, 1), Some("FIX"));
        let judged = workflow::judge(&raw, &run, 1, &Default::default());
        report["findings"][0]["scope"] = json!("final-review");
        assert_eq!(judged.report["findings"], report["findings"]);
    }

    #[test]
    fn result_without_message_keeps_status_and_prefers_provider_text() {
        for (status, reason) in [("done", "none"), ("blocked", "external")] {
            for body in ["", "보고 내용"] {
                let r = Reports::default();
                r.submit(RESULT, &json!({"status":status,"reason":reason}))
                    .unwrap();
                assert!(r.has_answer());
                let raw = r.finish(body.into(), |_| unreachable!()).unwrap();
                let result: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(result["status"], status);
                assert_eq!(result["reason"], reason);
                assert_eq!(result["need"], "");
                assert!(!result["message"].as_str().unwrap().is_empty());
                if !body.is_empty() {
                    assert_eq!(result["message"], body);
                }
            }
        }
    }

    #[test]
    fn a_conflicting_or_incomplete_mcp_report_cannot_start_an_alternative() {
        let raw =
            r#"{"status":"blocked","reason":"conflict","need":"userAction","message":"choose"}"#;
        for report in [
            json!({"status":"blocked","reason":"conflict"}),
            json!({"status":"blocked","reason":"conflict","message":"choose"}),
        ] {
            let reports = Reports::default();
            reports.submit(RESULT, &report).unwrap();
            assert!(reports.conflict(raw).is_none());
            let resolved = reports.finish(raw.into(), |_| unreachable!()).unwrap();
            assert_eq!(workflow::task_result(&resolved)["need"], "userAction");
        }
        let reports = Reports::default();
        reports
            .submit(RESULT, &json!({"status":"blocked","reason":"conflict"}))
            .unwrap();
        assert!(reports.conflict("").is_none());
        let reports = Reports::default();
        reports.begin_summary().unwrap();
        assert!(reports.conflict(raw).is_none());
    }

    #[test]
    fn invalid_result_needs_do_not_consume_the_report_or_update_the_brief() {
        let reports = Reports::default();
        for mut invalid in [
            json!({"status":"done","reason":"none","need":"userAction"}),
            json!({"status":"done","reason":"none","blockedNeed":"testShell"}),
            json!({"status":"blocked","reason":"none","need":"testShell"}),
            json!({"status":"blocked","reason":"other","need":null}),
            json!({"status":"blocked","reason":"other","blockedNeed":false}),
            json!({"status":"blocked","reason":"permission","need":"admin"}),
            json!({"status":"blocked","reason":"tool","blockedNeed":" testShell"}),
            json!({"status":"blocked","reason":"conflict","need":"userAction","blockedNeed":"userAction"}),
            json!({"status":"blocked","reason":"conflict","need":"userAction","blockedNeed":"fullAccess"}),
            json!({"status":"blocked","reason":"external","message":[]}),
            json!({"status":"blocked","reason":"permission","capability":"fullAccess"}),
        ] {
            invalid["brief"] = json!({"goal":"ignored"});
            assert_eq!(reports.submit(RESULT, &invalid), Err(INVALID), "{invalid}");
        }
        assert!(!reports.has_answer());
        reports
            .submit(RESULT, &json!({"status":"done","reason":"none","need":""}))
            .unwrap();
        let raw = reports.finish("ok".into(), |_| unreachable!()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&raw).unwrap()["need"], "");
    }

    #[test]
    fn protocol_limits_and_reports_are_scoped_to_one_step() {
        assert!(!allowed(true, false, RESULT) && !allowed(false, false, DECIDE));
        assert!(allowed(false, true, REVIEW) && !allowed(false, true, BRIEF));
        let r = Reports::default();
        assert!(
            r.submit(RESULT, &json!({"status":"done","reason":"permission"}))
                .is_err()
        );
        assert!(r.submit(BRIEF, &json!({"nativeAccess":true})).is_err());
        r.submit(BRIEF, &json!({"done":["checked"]})).unwrap();
        assert!(!r.has_answer());
        r.submit(
            PERMISSION,
            &json!({"capability":"testShell","why":"Please run checks"}),
        )
        .unwrap();
        assert!(
            r.submit(RESULT, &json!({"status":"done","reason":"none"}))
                .is_err()
        );
        let mut room = json!({"brief":{"goal":"keep"},"nativeRun":{"id":"run"}});
        let text = r
            .finish("ignored".into(), |v| apply_brief(&mut room, v))
            .unwrap();
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["need"], "testShell");
        assert_eq!(parsed["status"], "blocked");
        assert_eq!(room["brief"]["goal"], "keep");
        assert_eq!(room["brief"]["done"][0], "checked");
        assert!(room["nativeRun"]["nativeAccess"].is_null());
        assert_eq!(r.finish("new".into(), |_| panic!()).unwrap(), "new");
    }
}
