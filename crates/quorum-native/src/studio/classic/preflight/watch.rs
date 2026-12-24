//! Explicit, one-shot condition watches are in memory. A backup, import or
//! restart cannot silently re-arm a previous authorization.
use super::*;
use crate::studio::{automation, classic::projects};
use std::time::Duration;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const TTL: i64 = 3600;
const DELAY: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub(in crate::studio) struct Watch {
    token: String,
    run: Value,
    contract: String,
    scope: String,
    expires: OffsetDateTime,
    pending: Vec<String>,
}

fn scope(s: &Studio, r: &Value) -> Result<String> {
    let mut hash = sha2::Sha256::new();
    hash.update(automation::scope(&s.file, &s.project)?);
    hash.update(serde_json::to_vec(r).map_err(|_| "INVALID_STORE")?);
    hash.update(crate::profiles::active()?.to_string());
    Ok(format!("{:x}", hash.finalize()))
}

fn eligible(s: &Studio, r: &Value) -> bool {
    let n = &r["nativeRun"];
    can_set(s, r)
        && !automation::disabled()
        && n["status"] == "failed"
        && n["classic"] == true
        && n["write"] == true
        && n["remote"] != true
        && n["demo"] != true
        && n["computerUse"] != true
        && n["isolated"] != true
        && n["transfer"] != true
        && matches!(n["mode"].as_str(), Some("work" | "team"))
        && (n["error"] == "PROJECT_PREREQUISITES"
            || (n["error"] == "TASK_BLOCKED"
                && rows(&n["steps"])
                    .iter()
                    .any(|st| st["blockedReason"] == "external" && st["status"] == "failed")))
        && [
            "automationId",
            "followupId",
            "mailId",
            "mailCall",
            "mcp",
            "selectedWorktree",
            "worktree",
            "rollback",
            "directAuthority",
        ]
        .iter()
        .all(|k| n[*k].is_null())
        && r["plan"]["status"] != "pending"
        && r["followup"]["status"] != "started"
        && rows(&n["steps"])
            .iter()
            .filter(|step| step["status"] != "done")
            .all(|step| {
                step["handoffFrom"].is_null()
                    && !(n["nativeAccess"]["fullAccess"] == true
                        && step["write"] == true
                        && !workflow::workspace_only(n, step))
            })
        && retry_input(r).is_some()
}

fn retry_input(r: &Value) -> Option<(&'static str, Value)> {
    let n = &r["nativeRun"];
    let msg = rows(&r["messages"])
        .iter()
        .rev()
        .find(|m| m["runId"] == n["id"] && m["failure"]["retryable"] == true);
    if let Some(tid) = rows(&n["steps"])
        .iter()
        .filter(|st| st["status"] != "done")
        .find_map(|st| {
            rows(&r["tasks"])
                .iter()
                .find(|t| {
                    t["id"].is_string()
                        && t["id"] == st["taskId"]
                        && t["runId"] == n["id"]
                        && matches!(t["status"].as_str(), Some("blocked" | "error"))
                        && t["blockedReason"] != "dependency"
                })
                .map(|t| &t["id"])
        })
    {
        Some(("retry-task", json!({"taskId":tid,"preflightResume":true})))
    } else {
        let m = msg?;
        (m["taskId"].is_null() && m["id"].is_string()).then(|| {
            (
                "retry-message",
                json!({"messageId":m["id"],"preflightResume":true}),
            )
        })
    }
}

fn pending(r: &Value, report: &Report) -> Vec<String> {
    if r["nativeRun"]["error"] == "PROJECT_PREREQUISITES" {
        report
            .checks
            .iter()
            .filter(|c| c["required"] == true && c["status"] == "missing")
            .filter_map(|c| c["label"].as_str().map(str::to_owned))
            .collect()
    } else {
        report.missing()
    }
}
fn ready(w: &Watch, report: &Report) -> bool {
    w.contract == report.contract
        && !report.blocked()
        && !w.pending.is_empty()
        && w.pending.iter().all(|label| {
            report
                .checks
                .iter()
                .any(|c| c["label"] == *label && c["status"] == "pass")
        })
}
pub(super) fn status(s: &Studio, r: &Value, report: &Report) -> Value {
    let w = s
        .project_watches
        .get(r["id"].as_str().unwrap_or_default())
        .filter(|w| {
            w.run == r["nativeRun"]["id"]
                && w.expires > OffsetDateTime::now_utc()
                && w.contract == report.contract
        });
    let waiting = w.map_or_else(|| pending(r, report), |w| w.pending.clone());
    let can_watch = !waiting.is_empty() && eligible(s, r);
    let reason = if can_watch || w.is_some() {
        format!(
            "{} 확인 후 제한된 권한으로 남은 작업을 한 번 재개합니다. 라이선스·기기 연결은 별도 확인이 필요합니다.",
            waiting.join(", ")
        )
    } else {
        "확인 가능한 선행 조건이 있는 로컬 작업에서만 자동 재개할 수 있습니다.".into()
    };
    json!({"canWatch":can_watch,"watching":w.is_some(),"watchUntil":w.and_then(|w|w.expires.format(&Rfc3339).ok()).unwrap_or_default(),"watchReason":reason})
}

pub(super) fn cancel(s: &mut Studio, id: &str, run: &Value) -> Result<Value> {
    if !run.is_string() || room(s, id)?["nativeRun"]["id"] != *run {
        return Err("STALE_RUN");
    }
    s.project_watches.remove(id);
    Ok(json!({"watching":false}))
}
pub(super) fn arm(shared: &Shared, s: &mut Studio, id: &str, report: &Report) -> Result<Value> {
    let r = room(s, id)?;
    let pending = pending(r, report);
    if pending.is_empty() || !eligible(s, r) {
        return Err("PREREQUISITES_BLOCKED");
    }
    let w = Watch {
        token: uuid(),
        run: r["nativeRun"]["id"].clone(),
        scope: scope(s, r)?,
        contract: report.contract.clone(),
        expires: OffsetDateTime::now_utc() + time::Duration::seconds(TTL),
        pending,
    };
    if s.project_watches.get(id).is_some_and(|old| {
        old.run == w.run && old.scope == w.scope && old.expires > OffsetDateTime::now_utc()
    }) {
        return Err("BUSY");
    }
    let response =
        json!({"watching":true,"watchUntil":w.expires.format(&Rfc3339).unwrap_or_default()});
    s.project_watches.insert(id.to_owned(), w.clone());
    let weak = std::sync::Arc::downgrade(shared);
    let id = id.to_owned();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(DELAY).await;
            let Some(app) = weak.upgrade() else {
                break;
            };
            if tick(&app, &id, &w).await != Ok(true) {
                if let Ok(mut s) = app.lock() {
                    if current(&s, &id, &w) {
                        s.project_watches.remove(&id);
                    }
                }
                break;
            }
        }
    });
    Ok(response)
}

fn current(s: &Studio, id: &str, w: &Watch) -> bool {
    s.project_watches
        .get(id)
        .is_some_and(|v| v.token == w.token)
}

fn valid(s: &Studio, id: &str, w: &Watch) -> Result<bool> {
    let r = room(s, id)?;
    Ok(current(s, id, w)
        && w.expires > OffsetDateTime::now_utc()
        && eligible(s, r)
        && r["nativeRun"]["id"] == w.run
        && scope(s, r)? == w.scope)
}

// Return true only while still waiting. Avoid blocking the store during probes,
// then re-validate the exact consent and consume it before dispatch.
async fn tick(shared: &Shared, id: &str, w: &Watch) -> Result<bool> {
    let root = {
        let s = shared.lock().map_err(|_| "STATE")?;
        if !valid(&s, id, w)? {
            return Ok(false);
        }
        if !s.idle() {
            return Ok(true);
        }
        s.project()
    };
    let fresh = inspect(&root).await?;
    if fresh.contract != w.contract {
        return Ok(false);
    }
    if !ready(w, &fresh) {
        return Ok(true);
    }
    let mut s = shared.lock().map_err(|_| "STATE")?;
    if !valid(&s, id, w)? {
        return Ok(false);
    }
    if !s.idle() {
        return Ok(true);
    }
    let r = room(&s, id)?;
    let admission = projects::admission(&s.data, id, &root, true)?;
    let n = &r["nativeRun"];
    if n["inputRuns"] != admission["inputRuns"]
        || n["projectRevision"] != admission["brief"]["revision"]
        || n["outputPolicy"] != admission["outputPolicy"]
    {
        return Ok(false);
    }
    let (action, body) = retry_input(r).ok_or("STALE_RUN")?;
    let next = s.data.clone();
    s.project_watches.remove(id);
    workflow::retry(&mut s, shared, next, id, action, &body)?;
    Ok(false)
}
