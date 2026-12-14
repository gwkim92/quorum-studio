//! Structured reports belong to one invocation. A CLI can supply an outcome,
//! never a grant, an executable, a workspace or the identity of a task.
use super::*;
use std::sync::{Arc, Mutex};
const DECIDE: &str = "quorum_submit_decision";
const RESULT: &str = "quorum_report_result";
const PERMISSION: &str = "quorum_request_permission";
const BRIEF: &str = "quorum_update_brief";
const INVALID: &str = "INVALID_INPUT";
const ACTIONS: [&str; 9] = [
    "answer",
    "consult",
    "consensus",
    "work",
    "team",
    "plan",
    "approve",
    "resume",
    "ask",
];

pub(super) fn allowed(deciding: bool, name: &str) -> bool {
    name == BRIEF
        || if deciding {
            name == DECIDE
        } else {
            matches!(name, RESULT | PERMISSION)
        }
}
pub(super) fn tools(deciding: bool) -> Vec<Value> {
    let text = json!({"type":"string"});
    let items = json!({"type":"array","items":text});
    let brief = json!({"type":"object","additionalProperties":false,"properties":{"goal":text,"done":items,"next":items,"blocked":items}});
    let task = json!({"type":"object","required":["agent","title","instruction"],"properties":{
        "stepId":text,"agent":{"type":"string","enum":["anti","claude","codex"]},"title":text,
        "instruction":text,"computerUse":{"type":"boolean"},"phase":{"type":"string","enum":["implement","verify"]},"dependsOn":items}});
    let tool = |name: &str, description: &str, required: Vec<&str>, properties: Value| {
        json!({
        "name":name,"description":description,"inputSchema":{"type":"object","additionalProperties":false,"required":required,"properties":properties}})
    };
    let mut tools = vec![
        json!({"name":BRIEF,"description":"Update this room's status board.","inputSchema":brief}),
    ];
    if deciding {
        tools.push(tool(DECIDE,"Submit one coordinator decision.",vec!["action","message"],json!({
            "action":{"type":"string","enum":ACTIONS},"message":text,"tasks":{"type":"array","items":task},
            "consultations":{"type":"array","items":{"type":"object","required":["agent","question"],"properties":{"agent":text,"question":text}}},
            "preset":{"type":"string","enum":["general","review","architecture","redteam"]},
            "questions":items,"questionOptions":{"type":"array","items":items},"planTaskIds":items,"taskId":text,
            "write":{"type":"boolean"},"computerUse":{"type":"boolean"},"brief":brief})));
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
    report: Option<Value>,
    approved: Option<String>,
    brief: Option<Value>,
}
#[derive(Clone, Default)]
pub(crate) struct Reports(Arc<Mutex<State>>);
impl Reports {
    pub(super) fn approve(&self, key: &str) -> Result<()> {
        self.0.lock().map_err(|_| "STATE")?.approved = Some(key.to_owned());
        Ok(())
    }
    pub(crate) fn take_approval(&self) -> Result<Option<String>> {
        Ok(self.0.lock().map_err(|_| "STATE")?.approved.take())
    }
    pub(super) fn submit(&self, name: &str, v: &Value) -> Result<Value> {
        if !v.is_object() || v.to_string().len() > 48000 {
            return Err(INVALID);
        }
        let mut state = self.0.lock().map_err(|_| "STATE")?;
        let report = match name {
            BRIEF => {
                state.brief = Some(brief(v)?);
                return Ok(json!({"ok":true}));
            }
            DECIDE
                if v["message"].is_string()
                    && v["action"].as_str().is_some_and(|a| ACTIONS.contains(&a)) =>
            {
                v.clone()
            }
            RESULT
                if (v["status"] == "done" && v["reason"] == "none"
                    || v["status"] == "blocked"
                        && matches!(
                            v["reason"].as_str(),
                            Some("permission" | "external" | "tool" | "conflict" | "other")
                        ))
                    && (v["message"].is_null() || v["message"].is_string()) =>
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
        let mut state = self.0.lock().map_err(|_| "STATE")?;
        if let Some(board) = state.brief.take() {
            save(board)?;
        }
        let Some(mut row) = state.report.take() else {
            return Ok(raw);
        };
        if !row["action"].is_string() && row["message"].as_str().is_none_or(|s| s.trim().is_empty())
        {
            let parsed = serde_json::from_str::<Value>(&raw).unwrap_or_default();
            row["message"] = json!(parsed["message"].as_str().unwrap_or(&raw));
        }
        Ok(row.to_string())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protocol_limits_and_reports_are_scoped_to_one_step() {
        assert!(!allowed(true, RESULT) && !allowed(false, DECIDE));
        let r = Reports::default();
        assert!(
            r.submit(RESULT, &json!({"status":"done","reason":"permission"}))
                .is_err()
        );
        assert!(r.submit(BRIEF, &json!({"nativeAccess":true})).is_err());
        r.submit(BRIEF, &json!({"done":["checked"]})).unwrap();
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
