//! The classic board spans rooms within one granted native project. Its
//! workspace strings are comparisons only, never filesystem capabilities.
mod coordination;
mod files;
mod followups;
mod jobs;
mod recovery;
mod reports;
#[cfg(test)]
mod tests;
mod transfer;
use super::{Call, rooms};
use crate::{
    Result,
    studio::{Origin, Shared, Studio, field, find, now, preferences, uuid},
};
pub(crate) use coordination::{admission, finish, pin};
pub(crate) use followups::{sync as sync_followup, tick as tick_followups};
pub(crate) use jobs::{automations, detached_jobs};
pub(super) use reports::offset;
pub(crate) use reports::{record_decision, weight};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
pub(crate) use transfer::check_plan;

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn num(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}
fn digest(v: &Value) -> String {
    format!("{:x}", Sha256::digest(v.to_string()))
}
fn non_demo(data: &Value) -> impl Iterator<Item = &Value> {
    arr(&data["rooms"]).iter().filter(|r| r["demo"] != true)
}
fn members(data: &Value) -> impl Iterator<Item = &Value> {
    non_demo(data).filter(|r| r["workspace"] != "")
}
fn get<'a>(data: &'a Value, id: &str) -> Result<&'a Value> {
    non_demo(data)
        .find(|r| r["id"] == id)
        .ok_or("ROOM_NOT_FOUND")
}
fn current(r: &Value) -> &Value {
    if r["nativeRun"].is_object() {
        &r["nativeRun"]
    } else {
        &r["run"]
    }
}
fn active(r: &Value) -> bool {
    matches!(text(&r["nativeRun"]["status"]), "running" | "stopping")
}
fn project(data: &Value) -> &str {
    text(&data["nativeProject"])
}
fn brief(data: &Value) -> Value {
    brief_fields(&data["projects"][project(data)]["brief"])
}
fn brief_fields(b: &Value) -> Value {
    let mut out = json!({"revision":num(&b["revision"])});
    for k in FIELDS {
        out[k] = json!(clean(&b[k], 1200, true).unwrap_or_default());
    }
    if let Some(at) = b["updatedAt"].as_str() {
        out["updatedAt"] = json!(at);
    }
    out
}
fn clean_line(v: &Value) -> String {
    if secret(text(v)) {
        return String::new();
    }
    text(v)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect()
}
fn secret(s: &str) -> bool {
    if crate::source::contains_credential(s) {
        return true;
    }
    let lower = s.to_lowercase();
    let flat = lower.split_whitespace().collect::<String>();
    [
        "password",
        "api_key",
        "apikey",
        "api-key",
        "token",
        "secret",
        "authorization",
        "비밀번호",
        "인증코드",
    ]
    .iter()
    .any(|k| flat.contains(&format!("{k}=")) || flat.contains(&format!("{k}:")))
        || [
            "github_pat_",
            "private key",
            "ghp_",
            "gho_",
            "ghu_",
            "ghs_",
            "ghr_",
        ]
        .iter()
        .any(|k| lower.contains(k))
        || lower.split_whitespace().any(|part| {
            part == "bearer"
                || part.split_once("://").is_some_and(|(_, rest)| {
                    rest.split('/').next().is_some_and(|a| a.contains('@'))
                })
        })
        || ["sk-", "akia"].iter().any(|p| {
            lower.split(p).skip(1).any(|t| {
                t.bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    .count()
                    >= 12
            })
        })
}
fn clean(v: &Value, max: usize, empty: bool) -> Result<&str> {
    v.as_str()
        .filter(|s| {
            s.encode_utf16().count() <= max
                && (empty || !s.trim().is_empty())
                && !secret(s)
                && !s.chars().any(|c| {
                    (c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
                        || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        })
        .map(str::trim)
        .ok_or("INVALID_INPUT")
}
const FIELDS: [&str; 3] = ["goal", "decisions", "criteria"];
fn save_brief(data: &mut Value, body: &Value) -> Result<Value> {
    let workspace = project(data).to_owned();
    let new = edit_brief(brief(data), &workspace, body)?;
    if new != brief(data) {
        metadata(data, &workspace)?["brief"] = new.clone();
    }
    Ok(new)
}
fn edit_brief(old: Value, workspace: &str, body: &Value) -> Result<Value> {
    if body["workspace"] != workspace || old["revision"] != body["revision"] {
        return Err("STALE_RUN");
    }
    let mut new = old.clone();
    for k in FIELDS {
        new[k] = json!(clean(&body[k], 1200, true)?);
    }
    if new != old {
        new["revision"] = json!(
            num(&old["revision"])
                .checked_add(1)
                .ok_or("INVALID_STORE")?
        );
        new["updatedAt"] = json!(now());
    }
    Ok(new)
}
fn metadata<'a>(data: &'a mut Value, workspace: &str) -> Result<&'a mut Value> {
    if data["projects"].is_null() {
        data["projects"] = json!({});
    }
    let project = data["projects"]
        .as_object_mut()
        .ok_or("INVALID_STORE")?
        .entry(workspace)
        .or_insert_with(|| json!({}));
    if !project.is_object() {
        return Err("INVALID_STORE");
    }
    Ok(project)
}
fn rename(s: &mut Studio, body: &Value) -> Result<Value> {
    if members(&s.data).next().is_none() {
        return Err("PROJECT_MISSING");
    }
    let name: String = text(&body["name"]).trim().chars().take(48).collect();
    let mut next = s.data.clone();
    let workspace = project(&next).to_owned();
    next["nativePreferences"] =
        preferences::patch(&preferences(&next), &json!({"projectName":name}))?;
    let p = metadata(&mut next, &workspace)?;
    if name.is_empty() {
        p.as_object_mut()
            .ok_or("INVALID_STORE")?
            .shift_remove("name");
    } else {
        p["name"] = json!(name);
    }
    s.commit(next)?;
    Ok(json!({"ok":true,"name":name,"workspace":workspace}))
}
fn enabled(r: &Value) -> Vec<&'static str> {
    let all = ["anti", "claude", "codex"];
    let chosen: Vec<_> = all
        .iter()
        .copied()
        .filter(|id| arr(&r["enabledAgents"]).iter().any(|x| x == id))
        .collect();
    if chosen.is_empty() {
        all.to_vec()
    } else {
        chosen
    }
}
fn team(r: &Value) -> Vec<Value> {
    enabled(r).into_iter().map(|id|{
        let name=match id{"codex"=>"Codex","claude"=>"Claude Code",_=>"Antigravity"};
        json!({"id":id,"name":name,"model":text(&r["preferredModels"][id]),"connected":false,"reason":""})
    }).collect()
}
fn selected_steps<'a>(r: &'a Value, run: &'a Value) -> Vec<&'a Value> {
    if run["steps"].is_array() {
        return arr(&run["steps"]).iter().collect();
    }
    arr(&r["tasks"])
        .iter()
        .filter(|t| {
            if run["workflowId"].is_string() {
                t["workflowId"] == run["workflowId"]
            } else {
                arr(&run["taskIds"]).contains(&t["id"])
            }
        })
        .collect()
}
fn step_title(t: &Value) -> String {
    let title = clean_line(&t["title"]);
    if !title.is_empty() {
        return title;
    }
    match text(&t["role"]) {
        "plan" => "계획",
        "review" => "검토",
        "work" => "작업",
        _ => "제목 생략",
    }
    .into()
}
fn step_id(t: &Value, index: usize) -> String {
    t["stepId"]
        .as_str()
        .or(t["id"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("step-{index}"))
}
fn phase(t: &Value) -> &'static str {
    if t["role"] == "review" || t["phase"] == "verify" {
        "verify"
    } else {
        "implement"
    }
}
fn revision(t: &Value, run: &Value) -> u64 {
    t["projectRevision"]
        .as_u64()
        .unwrap_or_else(|| num(&run["projectRevision"]))
}
fn summary(r: &Value, rev: u64) -> Value {
    let run = current(r);
    let tasks = selected_steps(r, run);
    let mut actors = BTreeSet::new();
    if let Some(o) = run["agents"].as_object() {
        actors.extend(o.keys().map(String::as_str));
    }
    let steps:Vec<_>=tasks.iter().enumerate().map(|(i,t)|{
        if let Some(a)=t["agent"].as_str(){actors.insert(a);}
        let status=match text(&t["status"]){"waiting"=>"queued",other=>other};
        let changes:Vec<_>=arr(&t["transfers"]).iter().map(|v|json!({
            "at":v["at"].as_str(),"from":v["from"].as_str(),"to":v["to"].as_str()
        })).collect();
        json!({
            "title":step_title(t),"stepId":step_id(t,i),"phase":phase(t),
            "agent":t["agent"].as_str(),"status":status,"gate":t["commandGate"]==true,
            "dependsOn":arr(&t["dependsOn"]).iter().filter_map(Value::as_str).collect::<Vec<_>>(),
            "revision":revision(t,run),"transfers":changes
        })
    }).collect();
    let agents:Vec<_>=actors.into_iter().map(|id|{
        let change=&run["modelChanges"][id];
        let changed=change.is_object().then(||json!({
            "from":change["from"].as_str(),"to":change["to"].as_str()
        }));
        json!({
            "id":id,"model":text(&run["models"][id]["id"]),"basis":text(&run["models"][id]["basis"]),
            "selected":text(&r["preferredModels"][id]),"state":text(&run["progress"][id]["label"]),
            "changed":changed
        })
    }).collect();
    let history: Vec<_> = arr(&r["handoffs"])
        .iter()
        .rev()
        .filter(|h| {
            r["autoSessionMemory"] != false
                && h["workflowId"] != run["workflowId"]
                && h["workspace"] == r["workspace"]
                && r["workspace"] != ""
        })
        .take(3)
        .collect();
    let evidence = history
        .iter()
        .find(|h| !run["quality"].is_object() && !arr(&h["quality"]["files"]).is_empty());
    let quality = evidence.map_or(&run["quality"], |h| &h["quality"]);
    let outputs:Vec<_>=arr(&quality["files"]).iter().filter(|f|files::valid(text(&f["path"]))).map(|f|json!({
        "path":f["path"].as_str(),"sha256":f["sha256"].as_str(),"bytes":f["bytes"].as_u64(),"error":f["error"].as_str()
    })).collect();
    let history: Vec<_> = history
        .iter()
        .map(|h| {
            let mut row = json!({
                "at":h["at"].as_str(),"status":h["status"].as_str(),"revision":num(&h["revision"]),
                "separateCopy":h["isolated"]==true,"verification":h["check"].as_str()
            });
            for key in ["completed", "remaining", "verified", "priorCriteria"] {
                row[key] = json!(
                    arr(&h[key])
                        .iter()
                        .map(clean_line)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                );
            }
            row
        })
        .collect();
    let attention = if run["awaitingReply"] == true {
        "reply"
    } else if r["plan"]["status"] == "pending" {
        "approval"
    } else if super::workflow::blocked(run) {
        "blocked"
    } else {
        ""
    };
    let status = match run["status"].as_str() {
        _ if super::workflow::blocked(run) => "blocked",
        Some("running" | "stopping") if !r["nativeRun"].is_object() => "stopped",
        Some("running") if run["stopping"] == true => "stopping",
        Some(value) => value,
        None => "idle",
    };
    let isolated = run["worktree"].is_string()
        || run["worktree"].is_object() && (status != "done" || run["merge"]["retained"] == true)
        || tasks
            .iter()
            .any(|t| t["worktree"].is_string() || t["pendingIntegration"] == true);
    json!({"id":r["id"],"name":clean_line(&r["name"]),"runId":text(&run["id"]),"status":status,"attention":attention,
        "followup":followups::summary(r),"stage":text(&run["stage"]),"isolated":isolated,"revision":num(&run["projectRevision"]),
        "stale":run["id"].is_string()&&num(&run["projectRevision"])!=rev||steps.iter().any(|t|t["status"]=="done"&&t["revision"]!=rev),
        "sharing":r["autoSessionMemory"]!=false,"unfinished":recovery::unfinished(r),"history":history,"agents":agents,
        "done":steps.iter().filter(|t|t["status"]=="done").count(),"steps":steps,"outputs":outputs,
        "historicalOutput":evidence.map(|h|json!({"revision":num(&h["revision"]),"separateCopy":h["isolated"]==true})),
        "checkedAt":text(&quality["at"]),"check":super::workflow::verification_status(&run["verification"]).unwrap_or_default(),
        "declared":arr(&r["outputFiles"])})
}
fn board(data: &Value) -> Value {
    let b = brief(data);
    let rev = num(&b["revision"]);
    let rooms: Vec<_> = members(data).map(|r| summary(r, rev)).collect();
    let sources: Vec<_> = members(data)
        .zip(&rooms)
        .map(|(r, v)| {
            json!([
                r["id"],
                v["runId"],
                current(r)["worktree"],
                v["steps"],
                v["outputs"]
            ])
        })
        .collect();
    let workspace = project(data);
    let prefs = preferences(data);
    let name = [&prefs["projectName"], &data["projects"][workspace]["name"]]
        .into_iter()
        .map(clean_line)
        .find(|x| !x.is_empty())
        .or_else(|| {
            Path::new(workspace)
                .file_name()?
                .to_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "프로젝트".into());
    json!({"schemaVersion":1,"name":name,"workspace":workspace,"brief":b,"rooms":rooms,
        "comparisonKey":digest(&json!([workspace,rev,sources])),"coordination":coordination::overview(data)})
}

fn target(c: &Call<'_>, id: &str, rename: bool) -> Result<Shared> {
    let mut found = None;
    for p in c.projects.entries()? {
        let s = p.app.lock().map_err(|_| "STATE")?;
        if if rename {
            members(&s.data).next().is_some()
                && project(&s.data) == text(&c.body["workspace"]).trim()
        } else {
            get(&s.data, id).is_ok()
        } {
            if found.is_some() {
                return Err("WRONG_PROJECT");
            }
            found = Some(p.app.clone());
        }
    }
    found.ok_or("PROJECT_MISSING")
}
fn change(shared: &Shared, action: &str, id: &str, body: &Value) -> Result<Value> {
    let mut s = shared.lock().map_err(|_| "STATE")?;
    if action == "board" {
        let r = get(&s.data, id)?;
        if r["workspace"] == "" {
            let b = brief_fields(&r["privateBrief"]);
            let mut row = summary(r, num(&b["revision"]));
            row["unfinished"] = json!([]);
            return Ok(
                json!({"schemaVersion":1,"name":clean_line(&r["name"]),"workspace":"","brief":b,"rooms":[row],
                "comparisonKey":digest(&json!([r["id"],b["revision"]])),"coordination":{"version":"","states":[]}}),
            );
        }
        return Ok(board(&s.data));
    }
    if s.recovery.available_permits() == 0 {
        return Err("BUSY");
    }
    if action == "rename" {
        return rename(&mut s, body);
    }
    let r = get(&s.data, id)?;
    if r["workspace"] == "" {
        if action != "brief" {
            return Err("WRONG_PROJECT");
        }
        let old = brief_fields(&r["privateBrief"]);
        let saved = edit_brief(old.clone(), "", body)?;
        if old != saved {
            let mut next = s.data.clone();
            find(&mut next, id)?["privateBrief"] = saved.clone();
            s.commit(next)?;
        }
        return Ok(saved);
    }
    if body.get("workspace").is_some() && body["workspace"] != project(&s.data) {
        return Err("WRONG_PROJECT");
    }
    if s.active.contains_key(id) && !matches!(action, "brief" | "readiness" | "followup-cancel") {
        return Err("BUSY");
    }
    match action {
        "brief" => {
            let mut next = s.data.clone();
            let saved = save_brief(&mut next, body)?;
            if next != s.data {
                s.commit(next)?;
            }
            Ok(saved)
        }
        "coordination" => {
            let mut next = s.data.clone();
            coordination::save(&mut next, id, body)?;
            s.commit(next)?;
            Ok(board(&s.data))
        }
        "readiness" => {
            if body["workspace"] != project(&s.data)
                || body.get("version").is_some()
                    && body["version"] != coordination::version(&s.data)
            {
                return Err("STALE_RUN");
            }
            if arr(&r["prerequisites"]).is_empty() {
                return Err("INVALID_INPUT");
            }
            let a = admission(&s.data, id, &s.project, true)?;
            Ok(json!({"count":a["count"],"at":now()}))
        }
        "transfer-preview" | "transfer-plan" => {
            transfer::handle(&mut s, id, body, action == "transfer-plan")
        }
        "followup-preview" | "followup-schedule" | "followup-cancel" => {
            followups::handle(&mut s, id, body, action)
        }
        _ => Err("UNKNOWN_ROUTE"),
    }
}
async fn project_route(c: &Call<'_>, action: &str) -> Result<Value> {
    if c.method != if action == "board" { "GET" } else { "POST" } {
        return Err("METHOD");
    }
    let id = if action == "board" {
        c.param("roomId")
    } else {
        text(&c.body["roomId"]).to_owned()
    };
    let shared = target(c, &id, action == "rename")?;
    if action == "inspect" {
        return files::inspect(&shared, &id, c.body).await;
    }
    if matches!(action, "recovery" | "resume") {
        let query = if c.body["refresh"] == true {
            "refresh=yes"
        } else {
            ""
        };
        let connections = super::accounts::connections(&Call { query, ..*c }).await?;
        let mut s = shared.lock().map_err(|_| "STATE")?;
        if s.active.contains_key(&id) || s.recovery.available_permits() == 0 {
            return Err("BUSY");
        }
        let r = get(&s.data, &id)?;
        if r["workspace"] == "" {
            return Err("WRONG_PROJECT");
        }
        return recovery::handle(
            &mut s,
            &shared,
            &id,
            c.body,
            action == "resume",
            &connections,
        );
    }
    change(&shared, action, &id, c.body)
}
pub(super) async fn route(c: &Call<'_>) -> Option<Result<Value>> {
    if c.action == "automations" || c.action.starts_with("automations/") {
        return Some(jobs::handle(c));
    }
    if let Some(action) = c.path.strip_prefix("/api/projects/") {
        return Some(project_route(c, action).await);
    }
    match c.path {
        "/api/search"
        | "/api/runs/search"
        | "/api/metrics"
        | "/api/reputation"
        | "/api/reputation/reset" => Some(reports::handle(c)),
        _ => None,
    }
}
