//! Structured reports belong to one invocation. A CLI can supply an outcome,
//! never a grant, an executable, a workspace or the identity of a task.
use super::*;
use std::sync::{Arc, Mutex};
const DECIDE: &str = "quorum_submit_decision";
const REVIEW: &str = "quorum_submit_review";
const RESULT: &str = "quorum_report_result";
const PERMISSION: &str = "quorum_request_permission";
const BRIEF: &str = "quorum_update_brief";
pub(super) const MEMORY: &str = "quorum_save_memory";
const INVALID: &str = "INVALID_INPUT";

#[derive(Clone)]
struct ReviewSpec {
    ids: Vec<String>,
}

impl ReviewSpec {
    fn accepts(&self, v: &Value) -> bool {
        let Some(message) = v["message"].as_str() else {
            return false;
        };
        let Some(verdict) = v["verdict"].as_str() else {
            return false;
        };
        let Some(checks) = v["checks"].as_array() else {
            return false;
        };
        if message.trim().is_empty()
            || self.ids.is_empty()
            || checks.len() != self.ids.len()
            || !v.as_object().is_some_and(|m| {
                m.keys()
                    .all(|k| matches!(k.as_str(), "message" | "verdict" | "checks"))
            })
        {
            return false;
        }
        let mut seen = std::collections::HashSet::new();
        let mut failed = false;
        let mut incomplete = false;
        for c in checks {
            let Some(id) = c["id"].as_str() else {
                return false;
            };
            if !c.as_object().is_some_and(|m| {
                m.keys()
                    .all(|k| matches!(k.as_str(), "id" | "status" | "evidence"))
            }) || !self.ids.iter().any(|allowed| allowed == id)
                || !seen.insert(id)
                || c["evidence"].as_str().is_none_or(|e| e.trim().is_empty())
            {
                return false;
            }
            match c["status"].as_str() {
                Some("passed") => (),
                Some("failed") => failed = true,
                Some("not_run") => incomplete = true,
                _ => return false,
            }
        }
        match verdict {
            "PASS" => !failed && !incomplete,
            "FIX" => failed && !incomplete,
            "BLOCKED" => true,
            _ => false,
        }
    }
}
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
            && (action != "approve"
                || v["planTaskIds"]
                    .as_array()
                    .is_some_and(|ids| !ids.is_empty()))
            && v.get("computerUse").is_none_or(|v| v == false)
            && v.get("write").is_none_or(|v| {
                v == false
                    || v == true
                        && matches!(action, "work" | "team" | "approve" | "resume")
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
        let check = json!({
            "type":"object",
            "additionalProperties":false,
            "required":["id","status","evidence"],
            "properties":{
                "id":{"type":"string","enum":spec.ids},
                "status":{"type":"string","enum":["passed","failed","not_run"]},
                "evidence":text
            }
        });
        return vec![tool(
            REVIEW,
            "Submit the final post-edit review verdict with per-step checks and concrete evidence.",
            vec!["message", "verdict", "checks"],
            json!({
                "message":text,
                "verdict":{"type":"string","enum":["PASS","FIX","BLOCKED"]},
                "checks":{"type":"array","items":check}
            }),
        )];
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
        tools.push(tool(DECIDE,"Submit one decision. For approve, enumerate each selected ID in planTaskIds, including when selecting all. Only workspace tasks can run.",vec!["action","message","write"],json!({
            "action":{"type":"string","enum":decision.actions},"message":text,"tasks":{"type":"array","items":task},
            "consultations":{"type":"array","items":{"type":"object","required":["agent","question"],"properties":{"agent":agent,"question":text}}},
            "preset":{"type":"string","enum":["","general","review","architecture","redteam"]},
            "participants":{"type":"array","items":agent.clone()},
            "temporaryRoles":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["agent","role"],"properties":{"agent":agent,"role":text}}},
            "questions":items,"questionOptions":{"type":"array","items":items},"planTaskIds":items,"taskId":text,
            "write":write,"computerUse":no_computer,"brief":brief})));
    } else {
        tools.push(tool(RESULT,"Report the outcome of this work step.",vec!["status","reason"],json!({
            "status":{"type":"string","enum":["done","blocked"]},"reason":{"type":"string","enum":["none","permission","external","tool","conflict","other"]},"message":text,"brief":brief})));
        tools.push(tool(PERMISSION,"Ask the user to act or request access for a blocked step. Stop work until authorized.",vec!["why","capability"],json!({
            "capability":{"type":"string","enum":["testShell","fullAccess","computerUse","userAction"]},"why":{"type":"string","maxLength":300}})));
    }
    tools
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
    approved: Option<String>,
    brief: Option<Value>,
}
#[derive(Clone, Default)]
pub(crate) struct Reports {
    state: Arc<Mutex<State>>,
    decision: Option<Decision>,
    review: Option<ReviewSpec>,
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
        let ids = crate::studio::classic::workflow::review_ids(run, step)
            .into_iter()
            .map(str::to_owned)
            .collect();
        Self {
            review: Some(ReviewSpec { ids }),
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
    pub(crate) fn has_answer(&self) -> bool {
        self.state.lock().is_ok_and(|s| {
            s.report.as_ref().is_some_and(|r| {
                (r["status"].is_string() && r["message"].is_null())
                    || r["message"]
                        .as_str()
                        .is_some_and(|m| !m.trim().is_empty() && !crate::agent::failure_notice(m))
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
            REVIEW if self.review.as_ref().is_some_and(|spec| spec.accepts(v)) => v.clone(),
            RESULT
                if (v["status"] == "done" && v["reason"] == "none"
                    || v["status"] == "blocked"
                        && matches!(
                            v["reason"].as_str(),
                            Some("permission" | "external" | "tool" | "conflict" | "other")
                        ))
                    && (v.get("message").is_none() || v["message"].is_string()) =>
            {
                json!({"status":v["status"],"reason":v["reason"],"message":v["message"]})
            }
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
    pub(crate) fn finish(
        &self,
        raw: String,
        save: impl FnOnce(Value) -> Result<()>,
    ) -> Result<String> {
        let mut state = self.state.lock().map_err(|_| "STATE")?;
        if let Some(board) = state.brief.take() {
            save(board)?;
        }
        let Some(mut row) = state.report.take() else {
            return Ok(raw);
        };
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
                assert!(!result["message"].as_str().unwrap().is_empty());
                if !body.is_empty() {
                    assert_eq!(result["message"], body);
                }
            }
        }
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
