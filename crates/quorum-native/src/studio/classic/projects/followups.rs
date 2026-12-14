//! Local one-shot approvals. Reopening a store always disarms waiting jobs
//! (automation::reopen), including imports and restored backups.
use super::super::workflow;
use super::*;

pub(super) fn summary(r: &Value) -> Value {
    let j = &r["followup"];
    if !j.is_object() {
        return Value::Null;
    }
    json!({"id":j["id"],"at":j["at"],"status":j["status"],"reason":j["reason"],"runId":j["runId"],"trigger":j["trigger"]})
}
fn scope(s: &Studio, r: &Value) -> Result<String> {
    Ok(digest(&json!([
        transfer::scope(&s.data, r),
        brief(&s.data),
        current(r)["id"],
        r["plan"],
        r["name"],
        r["notes"],
        r["nativeSessions"],
        r["smartRouting"],
        r["autoSessionMemory"],
        r["ghAccount"],
        s.edits,
        s.remote_room(r),
        crate::profiles::active()?
    ])))
}
fn preview(s: &Studio, r: &Value) -> Result<Value> {
    if crate::studio::automation::disabled() {
        return Err("AUTOMATIONS_DISABLED");
    }
    if arr(&r["prerequisites"]).is_empty() {
        return Err("INVALID_INPUT");
    }
    if active(r)
        || matches!(text(&r["followup"]["status"]), "waiting" | "started")
        || s.remote_room(r)
    {
        return Err("BUSY");
    }
    let selected = if r["plan"]["status"] == "pending" {
        let plan = &r["plan"];
        if plan["transfer"].is_object() || plan["workspace"] != project(&s.data) {
            return Err("STALE_PLAN");
        }
        let tasks: Vec<_> = arr(&plan["tasks"])
            .iter()
            .map(|t| json!({"agent":t["agent"],"instruction":t["instruction"]}))
            .collect();
        Some(json!({"request":plan["request"],"tasks":tasks}))
    } else {
        None
    };
    let (state, _) = coordination::evaluate(&s.data, r);
    let key = digest(&json!([scope(s, r)?, summary(r), state["required"]]));
    let job = if r["followup"]["status"] == "held" {
        &r["followup"]
    } else {
        &Value::Null
    };
    Ok(
        json!({"key":key,"name":r["name"],"workspace":project(&s.data),"required":state["required"],"agents":enabled(r),
        "fullAccess":false,"computerUse":false,"testShell":false,
        "verifyCommand":"","draft":text(&job["text"]),"trigger":job["trigger"].as_str().unwrap_or("ready"),"plan":selected}),
    )
}
pub(super) fn handle(s: &mut Studio, id: &str, body: &Value, action: &str) -> Result<Value> {
    let r = get(&s.data, id)?;
    let job = if action == "followup-cancel" {
        let mut j = summary(r);
        if !body["id"].is_string()
            || body["id"] != j["id"]
            || !matches!(text(&j["status"]), "waiting" | "held")
        {
            return Err("STALE_RUN");
        }
        j["status"] = json!("cancelled");
        j["reason"] = json!("");
        j
    } else {
        let view = preview(s, r)?;
        if action == "followup-preview" {
            return Ok(view);
        }
        if !s.edits {
            return Err("EDIT_DISABLED");
        }
        if view["key"] != body["key"] {
            return Err("STALE_RUN");
        }
        let request = text(&body["text"]).trim();
        if !matches!(text(&body["trigger"]), "next" | "ready")
            || request.contains('\0')
            || if view["plan"].is_object() {
                body["approvePlan"] != true || !request.is_empty()
            } else {
                request.is_empty() || request.encode_utf16().count() > 9000
            }
        {
            return Err("INVALID_INPUT");
        }
        let baseline: Vec<_> = arr(&view["required"])
            .iter()
            .filter(|row| {
                row["runId"].is_string()
                    && (row["reserved"] == true
                        || (body["trigger"] == "next" && row["reason"] == ""))
            })
            .map(|row| json!([row["id"], row["runId"]]))
            .collect();
        json!({"id":uuid(),"at":now(),"status":"waiting","trigger":body["trigger"],"baseline":baseline,
            "text":request,"scope":scope(s,r)?,"reason":"실행 조건 확인 중"})
    };
    let mut next = s.data.clone();
    let r = find(&mut next, id)?;
    r["followup"] = job;
    let out = summary(r);
    s.commit(next)?;
    Ok(out)
}
pub(crate) fn sync(r: &mut Value) {
    let run = &r["nativeRun"];
    if r["followup"]["status"] != "started" || r["followup"]["id"] != run["followupId"] {
        return;
    }
    let status = match text(&run["status"]) {
        "done" => "done",
        "failed" => "error",
        "stopped" => "stopped",
        _ => return,
    };
    r["followup"]["runId"] = run["id"].clone();
    r["followup"]["status"] = json!(status);
}
fn update(s: &mut Studio, id: &str, status: &str, reason: &str) -> Result<()> {
    let job = &get(&s.data, id)?["followup"];
    if job["status"] == status && job["reason"] == reason {
        return Ok(());
    }
    let mut next = s.data.clone();
    let job = &mut find(&mut next, id)?["followup"];
    job["status"] = json!(status);
    job["reason"] = json!(reason);
    s.commit(next)
}
fn process(s: &mut Studio, shared: &Shared, id: &str) -> Result<()> {
    let r = get(&s.data, id)?;
    let j = &r["followup"];
    if !s.edits || s.remote_room(r) || s.active.contains_key(id) || scope(s, r)? != j["scope"] {
        return update(
            s,
            id,
            "held",
            "세션, 프로젝트 기준 또는 실행 설정이 바뀌었습니다. 다시 승인하세요.",
        );
    }
    let (state, _) = coordination::evaluate(&s.data, r);
    if !text(&state["blocked"]).is_empty() {
        return update(s, id, "waiting", text(&state["blocked"]));
    }
    if arr(&state["required"]).is_empty() {
        return Err("INVALID_INPUT");
    }
    if arr(&state["required"]).iter().any(|v| {
        arr(&j["baseline"])
            .iter()
            .any(|b| b[0] == v["id"] && b[1] == v["runId"])
    }) {
        return update(s, id, "waiting", "다음 완료 결과 대기");
    }
    if !s.idle() {
        return update(s, id, "waiting", "프로젝트의 다른 작업이 끝날 때까지 대기");
    }
    // No await between reviewing the current graph and claiming the run.
    // workflow::submit rechecks all input hashes under the same project lock.
    let mut next = s.data.clone();
    let room = find(&mut next, id)?;
    room["followup"] = summary(r);
    room["followup"]["status"] = json!("started");
    room["followup"]["reason"] = json!("");
    if r["plan"]["status"] == "pending" {
        if r["plan"]["transfer"].is_object() {
            return Err("STALE_PLAN");
        }
        let body = json!({"planId":r["plan"]["id"],"tasks":r["plan"]["tasks"]});
        workflow::approve(s, shared, next, id, &body, None)?;
    } else {
        let body = json!({"mode":"work","text":j["text"]});
        let n = workflow::prepare(room, &body, s.edits, &s.project)?;
        if n["mode"] != "work" {
            return Err("INVALID_INPUT");
        }
        workflow::submit(s, shared, next, id, n, &body, None)?;
    }
    Ok(())
}
pub(crate) fn tick(s: &mut Studio, shared: &Shared) -> Result<()> {
    let ids: Vec<_> = members(&s.data)
        .filter(|r| r["followup"]["status"] == "waiting")
        .map(|r| text(&r["id"]).to_owned())
        .collect();
    for id in ids {
        if process(s, shared, &id).is_err() {
            update(
                s,
                &id,
                "held",
                "실행 준비 실패 · 프로젝트와 설정을 확인하세요.",
            )?;
        }
    }
    Ok(())
}
