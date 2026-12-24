//! Resume an opted-in quota failure at most once. An unsent request may be
//! started as approved. An interrupted step receives a fresh continuation
//! instruction, preserving completed steps and the original admission.
use super::{
    accounts::{ALLOWANCE_TTL_MS, Evidence},
    rooms, workflow,
};
use crate::{
    Result, profiles,
    studio::{Shared, Studio, automation, find, now, uuid},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{
    LazyLock,
    atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

static BOOT: LazyLock<String> = LazyLock::new(uuid);
static RUNNING: AtomicBool = AtomicBool::new(false);
static TICKS: AtomicU64 = AtomicU64::new(0);
static RESUMED: AtomicU64 = AtomicU64::new(0);
static LAST: AtomicI64 = AtomicI64::new(0);
const DAY: i64 = 86_400_000;

pub(crate) fn start() {
    RUNNING.store(true, Ordering::Relaxed);
}

pub(crate) fn status() -> Value {
    let at = LAST.load(Ordering::Relaxed);
    let last = OffsetDateTime::from_unix_timestamp(at / 1000)
        .ok()
        .filter(|_| at > 0)
        .and_then(|d| d.format(&Rfc3339).ok())
        .unwrap_or_default();
    json!({"running":RUNNING.load(Ordering::Relaxed) && !automation::disabled(),"pollMs":30000,"lastTickAt":last,
        "ticks":TICKS.load(Ordering::Relaxed),"resumedCount":RESUMED.load(Ordering::Relaxed)})
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

// Only previously admitted profiles can resume. ACP has no explicit
// read-only grant, so a background retry never adds that transport.
fn candidates(run: &Value) -> impl Iterator<Item = &str> {
    rows(&run["pool"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|agent| matches!(*agent, "claude" | "codex"))
}

fn exhausted(run: &Value, agent: &str) -> bool {
    run["allowances"][agent].as_f64() == Some(0.0)
}

fn direct_reader(n: &Value) -> bool {
    n["named"] == true
        && n["mode"] == "discuss"
        && n["target"].is_null()
        && n["write"] == false
        && rows(&n["pool"]).len() == 1
        && candidates(n).count() == 1
}

const LIMIT_COOLDOWN_NS: i128 = 30 * 60 * 1_000_000_000;

fn cooled_down(limit: &Value) -> bool {
    limit["at"]
        .as_str()
        .and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok())
        .is_some_and(|at| (OffsetDateTime::now_utc() - at).whole_nanoseconds() >= LIMIT_COOLDOWN_NS)
}

/// The agent used up its quota a short time ago.
pub(super) fn limited(room: &Value, agent: &str) -> bool {
    let limit = &room["limitedAgents"][agent];
    limit.is_object() && !cooled_down(limit)
}

fn move_to_rejoined(room: &mut Value, agent: &str, via: &str) {
    if let Some(map) = room["limitedAgents"].as_object_mut() {
        map.shift_remove(agent);
    }
    room["rejoinedAgents"][agent] = json!({"at": now(), "via": via});
}

pub(in crate::studio) fn mark_quota_limited(room: &mut Value, agent: &str) {
    if room["demo"] == true || !matches!(agent, "codex" | "claude" | "anti") {
        return;
    }
    if let Some(rejoined) = room["rejoinedAgents"].as_object_mut() {
        rejoined.shift_remove(agent);
    }
    if !room["limitedAgents"][agent].is_object() {
        room["limitedAgents"][agent] = json!({"at": now()});
    }
}

pub(in crate::studio) fn mark_step_succeeded(room: &mut Value, agent: &str, role: &str) {
    if room["demo"] == true || !matches!(agent, "codex" | "claude" | "anti") {
        return;
    }
    if room["limitedAgents"][agent].is_object() {
        move_to_rejoined(room, agent, "success");
    } else if role != "decide" && room["rejoinedAgents"][agent].is_object() {
        if let Some(map) = room["rejoinedAgents"].as_object_mut() {
            map.shift_remove(agent);
        }
    }
}

// Agents of the room that cannot answer now. One the user named still gets
// the turn and reports what it lacks, but nobody else is sent to it.
fn absent(r: &Value, accounts: &crate::accounts::Accounts) -> Vec<String> {
    let down = super::accounts::unavailable(accounts);
    let installed = |id: &str| {
        crate::agent::program(id)
            .and_then(crate::tools::locate)
            .is_ok()
    };
    workflow::enabled(r)
        .into_iter()
        .filter(|id| down.contains(&id.as_str()) || !installed(id))
        .collect()
}

/// Bind cached quota allowances, reconcile room limit/rejoin maps, and drop confirmed
/// unavailable providers before `automatic_turn::arm` chooses a coordinator or wave.
pub(super) fn prepare_runtime(r: &mut Value, n: &mut Value, accounts: &crate::accounts::Accounts) {
    if r["demo"] == true {
        return;
    }
    super::accounts::bind_allowances(n, accounts, &r["preferredModels"]);
    for id in ["codex", "claude", "anti"] {
        if let Some(bal) = n["allowances"][id].as_f64() {
            if bal == 0.0 {
                mark_quota_limited(r, id);
            } else if r["limitedAgents"][id].is_object() {
                move_to_rejoined(r, id, "allowance");
            }
            continue;
        }
        if cooled_down(&r["limitedAgents"][id]) {
            move_to_rejoined(r, id, "cooldown");
        }
    }
    n["absentAgents"] = json!(absent(r, accounts));
    if n["named"] != true && n["target"].is_null() {
        let down = super::accounts::unavailable(accounts);
        if !down.is_empty() {
            let pool: Vec<String> = rows(&n["pool"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            let kept: Vec<String> = pool
                .iter()
                .filter(|a| !down.contains(&a.as_str()))
                .cloned()
                .collect();
            if !kept.is_empty() && kept.len() < pool.len() {
                let removed: Vec<String> = pool
                    .iter()
                    .filter(|a| down.contains(&a.as_str()))
                    .cloned()
                    .collect();
                n["unavailableAgents"] = json!(removed);
                n["pool"] = json!(kept);
                if !kept.iter().any(|a| json!(a) == n["coordinator"]) {
                    n["coordinator"] = json!(kept[0]);
                }
                let _ = workflow::schedule(n, &kept);
            }
        }
    }
}

// An explicit mention never falls through to another provider. A confirmed
// zero balance can still pause an opted-in request before its first send.
pub(super) fn bind_quota(
    r: &Value,
    n: &mut Value,
    accounts: &crate::accounts::Accounts,
    project: &std::path::Path,
) {
    let opted_in = !automation::disabled() && rooms::auto_resume(r, project);
    if n["discover"] == true || opted_in {
        super::accounts::bind_allowances(n, accounts, &r["preferredModels"]);
    }
    if opted_in
        && direct_reader(n)
        && n["pool"][0]
            .as_str()
            .is_some_and(|agent| exhausted(n, agent))
    {
        n["discover"] = json!(true);
    }
}

fn eligible(s: &Studio, r: &Value, n: &Value) -> bool {
    n["classic"] == true
        && n["discover"] == true
        && n["mayEdit"] != true
        && match n["mode"].as_str() {
            Some("discuss" | "plan" | "consensus") => {
                n["write"] == false && n["requiresEdit"] == false
            }
            Some("work" | "team") => {
                s.edits
                    && n["write"] == true
                    && n["requiresEdit"] == true
                    && n["requestedMode"] != "auto"
                    && n["steps"]
                        .as_array()
                        .is_some_and(|steps| steps.iter().any(|step| step["role"] == "plan"))
            }
            _ => false,
        }
        && base_scope(s, r, n)
        && (n["named"] != true || direct_reader(n))
        && !rows(&n["steps"]).is_empty()
        && rows(&n["steps"]).iter().all(|step| {
            step["status"] == "waiting" && step["write"] == false && step["taskId"].is_null()
        })
        && candidates(n).any(|agent| {
            exhausted(n, agent)
                && Evidence::read(n, agent)
                    .is_some_and(|e| e.identified() && e.matches_run(n, agent))
        })
        && (n["mode"] != "consensus" || candidates(n).count() >= 2)
}

fn base_scope(s: &Studio, r: &Value, n: &Value) -> bool {
    n["classic"] == true
        && n["demo"] != true
        && n["isolated"] != true
        && n["remote"] != true
        && n["retry"] != true
        && [
            "automationId",
            "followupId",
            "target",
            "mailId",
            "mailCall",
            "worktree",
            "planId",
            "mcp",
            "nativeAccess",
            "verifyCommand",
            "rollback",
            "steeringCount",
            "quotaRetryOf",
            "selectedWorktree",
            "computerUse",
            "carriedFrom",
            "parallelWorktrees",
        ]
        .iter()
        .all(|k| n[*k].is_null())
        && n["attachments"].as_array().is_some_and(Vec::is_empty)
        && r["followup"]["status"] != "started"
        && r["plan"]["status"] != "pending"
        && !s.remote_room(r)
        && rooms::auto_resume(r, &s.project)
}

// No replay of an old prompt, completed stage, approved plan, isolated
// checkout or external tool. Ambiguous concurrent failures require review.
fn interrupted(s: &Studio, r: &Value) -> Option<usize> {
    let n = &r["nativeRun"];
    if !base_scope(s, r, n)
        || r["nativeClassicResume"]["continueInterrupted"] != true
        || n["status"] != "failed"
        || n["error"] != "QUOTA_LIMIT"
        || n["discover"] != false
        || n["projectHooks"].is_object()
        || n["deciding"] == true
        || n["transfer"] == true
        || n["requestedMode"] == "auto"
        || !matches!(
            n["mode"].as_str(),
            Some("work" | "team" | "discuss" | "plan")
        )
        || (n["write"] == true && (!s.edits || n["requiresEdit"] != true))
        || candidates(n).count() != rows(&n["pool"]).len()
    {
        return None;
    }
    let mut failed = None;
    for (index, step) in rows(&n["steps"]).iter().enumerate() {
        if !candidates(n).any(|a| step["agent"] == a) {
            return None;
        }
        match step["status"].as_str() {
            Some("done" | "waiting") => (),
            Some("failed") if failed.is_none() && step["quotaInterrupted"] == true => {
                failed = Some(index)
            }
            _ => return None,
        }
    }
    let index = failed?;
    let failure = rows(&r["messages"]).last()?;
    (failure["runId"] == n["id"]
        && failure["failure"]["kind"] == "quota"
        && failure["failure"]["retryable"] == true
        && rows(&r["messages"])
            .iter()
            .any(|m| m["runId"] == n["id"] && m["author"] == "user" && m["text"] == n["text"]))
    .then_some(index)
}

// The random process secret never enters a store. Restart, opt-out, moving the
// room, a different prompt, a new account choice or a new run invalidate this.
fn proof(r: &Value, n: &Value, at: i64, scope: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(BOOT.as_bytes());
    hash.update(
        json!([
            at,
            scope,
            r["id"],
            r["nativeClassicResume"],
            r["enabledAgents"],
            r["preferredModels"],
            r["preferredEfforts"],
            r["coordinator"],
            r["notes"],
            r["nativeClassicAccess"],
            r["nativeSessions"],
            r["autoReview"],
            r["prerequisites"],
            r["verifyCommand"],
            n["id"],
            n["write"],
            n["requiresEdit"],
            n["requestedMode"],
            n["inputRuns"],
            n["projectRevision"],
            n["outputPolicy"],
            n["batch"],
            n["mode"],
            n["text"],
            n["steps"],
            n["pool"],
            n["profiles"],
            n["startedAt"],
            n["allowances"],
            n["quotaEvidence"],
            n["preferredModels"],
            n["preset"],
            n["quotaContinuation"],
            r["messages"]
                .as_array()
                .and_then(|a| a.last())
                .filter(|_| n["quotaContinuation"].is_number()),
            r["tasks"]
                .as_array()
                .filter(|_| n["quotaContinuation"].is_number())
        ])
        .to_string(),
    );
    format!("{:x}", hash.finalize())
}

pub(super) fn arm(s: &Studio, r: &Value, n: &mut Value) {
    if automation::disabled() || !eligible(s, r, n) {
        return;
    }
    let Ok(scope) = automation::scope(&s.file, &s.project) else {
        return;
    };
    let at = automation::clock();
    n["nativeResumeRequest"] = json!({"at":at,"scope":scope,"proof":proof(r,n,at,&scope)});
}

fn waiting(s: &Studio, r: &Value) -> bool {
    let n = &r["nativeRun"];
    let tag = &n["nativeResumeRequest"];
    let (Some(at), Some(scope)) = (tag["at"].as_i64(), tag["scope"].as_str()) else {
        return false;
    };
    if n["status"] != "failed"
        || n["error"] != "QUOTA_LIMIT"
        || r["limitRecovery"]["runId"] == n["id"]
        || r["acknowledgedFailureRunId"] == n["id"]
        || !(0..=DAY).contains(&automation::clock().saturating_sub(at))
    {
        return false;
    }
    if let Some(index) = n["quotaContinuation"].as_u64() {
        return interrupted(s, r) == Some(index as usize) && tag["proof"] == proof(r, n, at, scope);
    }
    if n["stage"] != "connecting" || !eligible(s, r, n) {
        return false;
    }
    let [.., request, failure] = rows(&r["messages"]) else {
        return false;
    };
    request["author"] == "user"
        && request["runId"] == n["id"]
        && request["text"] == n["text"]
        && failure["runId"] == n["id"]
        && failure["failure"]["kind"] == "quota"
        && failure["failure"]["retryable"] == true
        && tag["proof"] == proof(r, n, at, scope)
}

/// The run goes on by itself as soon as its agents may answer again. `tick`
/// waits for nothing else, so the screen can promise it.
pub(super) fn resumes(s: &Studio, r: &Value) -> bool {
    !automation::disabled()
        && waiting(s, r)
        && in_time(&r["nativeRun"])
        && profiles::active().is_ok_and(|active| same_place(s, r, &active))
}

/// The request lapses after a day, and a weekly limit may end later.
fn in_time(n: &Value) -> bool {
    let end = n["quotaResetAt"].as_str();
    let end = end.and_then(|at| OffsetDateTime::parse(at, &Rfc3339).ok());
    let asked = n["nativeResumeRequest"]["at"].as_i64().unwrap_or_default();
    end.is_none_or(|end| end.unix_timestamp() * 1000 < asked.saturating_add(DAY))
}

/// The project, the accounts and the inputs are still those of the request.
fn same_place(s: &Studio, r: &Value, active: &Value) -> bool {
    let n = &r["nativeRun"];
    let scope = automation::scope(&s.file, &s.project);
    let same = |agent: &str| active[agent] == n["profiles"][agent];
    // `confirmations` asks for the quota of these accounts.
    let accounts = if n["quotaContinuation"].is_u64() || n["mode"] == "consensus" {
        candidates(n).all(same)
    } else {
        candidates(n).any(|agent| exhausted(n, agent) && same(agent))
    };
    accounts
        && scope.is_ok_and(|scope| n["nativeResumeRequest"]["scope"] == scope)
        && same_inputs(s, r)
}

/// Work goes on by itself only with what it was going to build on.
fn same_inputs(s: &Studio, r: &Value) -> bool {
    let n = &r["nativeRun"];
    if n["write"] != true {
        return true;
    }
    let id = r["id"].as_str().unwrap_or_default();
    super::projects::admission(&s.data, id, &s.project, true).is_ok_and(|pin| {
        n["inputRuns"] == pin["inputRuns"]
            && n["projectRevision"] == pin["brief"]["revision"]
            && n["outputPolicy"] == pin["outputPolicy"]
    })
}

pub(crate) fn arm_interrupted(s: &Studio, r: &mut Value) {
    if automation::disabled() {
        return;
    }
    let Some(index) = interrupted(s, r) else {
        return;
    };
    let Some(agent) = r["nativeRun"]["steps"][index]["agent"].as_str() else {
        return;
    };
    if r["nativeRun"]["steps"][index]["quotaObserved"] != true
        || !super::accounts::limited(&r["nativeRun"], agent)
    {
        return;
    }
    let Ok(scope) = automation::scope(&s.file, &s.project) else {
        return;
    };
    let at = automation::clock();
    r["nativeRun"]["quotaContinuation"] = json!(index);
    let signature = proof(r, &r["nativeRun"], at, &scope);
    r["nativeRun"]["nativeResumeRequest"] = json!({"at":at,"scope":scope,"proof":signature});
}

pub(crate) fn pending(shared: &Shared) -> bool {
    !automation::disabled()
        && shared.lock().is_ok_and(|s| {
            !s.fault && s.idle() && rows(&s.data["rooms"]).iter().any(|r| waiting(&s, r))
        })
}

fn confirmations(
    r: &Value,
    reports: &Value,
    active: &Value,
    ttl: i64,
) -> Option<Vec<(String, Evidence)>> {
    let run = &r["nativeRun"];
    let confirmed = |agent: &str| {
        let prior = Evidence::read(run, agent)?;
        if active[agent] != run["profiles"][agent] || !prior.matches_run(run, agent) {
            return None;
        }
        let link = &reports[agent];
        let current = Evidence::capture(
            agent,
            link["profile"].as_str()?,
            &run["preferredModels"],
            link,
            ttl,
        )?;
        (current.confirms(&prior) && current.remaining()? > 0.0)
            .then_some((agent.to_owned(), current))
    };
    if let Some(index) = run["quotaContinuation"].as_u64() {
        let agent = run["steps"][index as usize]["agent"].as_str()?;
        if !exhausted(run, agent) || !candidates(run).all(|a| active[a] == run["profiles"][a]) {
            return None;
        }
        // A continuation also dispatches any unfinished peer steps. Check
        // those accounts without requiring another call by a completed peer.
        let mut checked = vec![confirmed(agent)?];
        for peer in candidates(run).filter(|a| *a != agent) {
            if rows(&run["steps"])
                .iter()
                .any(|s| s["agent"] == peer && s["status"] == "waiting")
            {
                checked.push(confirmed(peer)?);
            }
        }
        return Some(checked);
    }
    let agents: Vec<_> = candidates(run)
        .filter(|agent| exhausted(run, agent) || run["mode"] == "consensus")
        .filter_map(confirmed)
        .collect();
    if run["mode"] == "consensus"
        && !(agents.iter().any(|(a, _)| a == "codex") && agents.iter().any(|(a, _)| a == "claude"))
    {
        return None;
    }
    (!agents.is_empty()).then_some(agents)
}

// A refresh may finish before we acquire the target room lock. Bind its
// numbers to the exact account selection used for the probe.
pub(crate) async fn probe(accounts: &crate::accounts::Accounts) -> Value {
    let Ok(active) = profiles::active() else {
        return Value::Null;
    };
    let started = automation::clock();
    let reports = super::accounts::refresh_allowances(accounts).await;
    json!({"active":active,"reports":reports,"started":started})
}

pub(crate) fn tick(shared: &Shared, report: &Value) -> Result<bool> {
    if automation::disabled() {
        return Ok(false);
    }
    TICKS.fetch_add(1, Ordering::Relaxed);
    LAST.store(automation::clock(), Ordering::Relaxed);
    let mut s = shared.lock().map_err(|_| "STATE")?;
    if s.fault || !s.idle() {
        return Ok(false);
    }
    let active = profiles::active()?;
    if report["active"] != active {
        return Ok(false);
    }
    let Some(started) = report["started"].as_i64() else {
        return Ok(false);
    };
    let age = automation::clock().saturating_sub(started);
    if !(0..ALLOWANCE_TTL_MS).contains(&age) {
        return Ok(false);
    }
    let reports = &report["reports"];
    let scope = automation::scope(&s.file, &s.project)?;
    let Some((id, checked)) = rows(&s.data["rooms"]).iter().find_map(|r| {
        let request = &r["nativeRun"]["nativeResumeRequest"];
        if !waiting(&s, r) || request["scope"] != scope || request["at"].as_i64()? >= started {
            return None;
        }
        let id = r["id"].as_str()?;
        let agents = confirmations(r, reports, &active, ALLOWANCE_TTL_MS - age)?;
        // If the inputs changed, do not starve other eligible rooms.
        same_inputs(&s, r).then(|| (id.to_owned(), agents))
    }) else {
        return Ok(false);
    };
    let mut next = s.data.clone();
    let r = find(&mut next, &id)?;
    let mut n = r["nativeRun"].clone();
    let old = n["id"].clone();
    let at = now();
    let agents: Vec<_> = checked.iter().map(|(a, _)| a.clone()).collect();
    let recovered_agents: Vec<_> = agents.iter().filter(|a| exhausted(&n, a)).collect();
    r["limitRecovery"] = json!({"runId":old,"resetAt":at,"dispatchedAt":at,
        "dispatchedKey":format!("{id}:{}:{at}",old.as_str().ok_or("INVALID_STORE")?),
        "recoveredAgents":recovered_agents});
    let last = r["messages"]
        .as_array_mut()
        .and_then(|m| m.last_mut())
        .ok_or("INVALID_STORE")?;
    last["failure"]["retryable"] = json!(false);
    n["quotaRetryOf"] = old;
    n["retry"] = json!(true);
    n["allowances"] = json!({});
    n["quotaEvidence"] = json!({});
    for (agent, fresh) in checked {
        if !fresh.remaining().is_some_and(|v| v > 0.) {
            return Ok(false);
        }
        fresh.store(&mut n, &agent);
    }
    if let Some(index) = n["quotaContinuation"].as_u64() {
        n["steps"][index as usize]["status"] = json!("waiting");
        n["text"] = json!(
            "사용 한도가 회복됐습니다. 이전 결과와 현재 상태부터 확인하고 중단된 지점에서 남은 작업만 이어가세요. 완료된 작업이나 외부 요청은 반복하지 마세요. 처리 여부가 불분명하면 멈추고 사용자에게 확인하세요."
        );
    } else {
        n["pool"] = json!(agents);
        workflow::schedule(&mut n, &agents)?;
    }
    // The consumed identity and the new run commit atomically before spawn.
    workflow::submit(&mut s, shared, next, &id, n, &json!({}), None)?;
    RESUMED.fetch_add(1, Ordering::Relaxed);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recovered(r: &Value, reports: &Value, active: &Value) -> Option<Vec<String>> {
        Some(
            confirmations(r, reports, active, ALLOWANCE_TTL_MS)?
                .into_iter()
                .map(|(agent, _)| agent)
                .collect(),
        )
    }

    fn report(profile: &str, remaining: u8) -> Value {
        json!({"profile":profile,"loggedIn":true,"account":{"email":"test@example.org"},
            "defaultModel":{"id":"demo"},"quota":[{"windowId":"week","scope":"","remaining":remaining}]})
    }

    fn bind(run: &mut Value, agent: &str, link: Value) {
        Evidence::capture(
            agent,
            link["profile"].as_str().unwrap(),
            &run["preferredModels"],
            &link,
            60_000,
        )
        .unwrap()
        .store(run, agent);
    }

    fn request(s: &Studio) -> Value {
        request_of(s, json!({"claude":"selected"}))
    }

    /// A question that waits for the quota of the account in use.
    fn request_of(s: &Studio, active: Value) -> Value {
        let mut r = json!({"id":"r","name":"R","workspace":s.project,"messages":[],"tasks":[],
            "nativeClassicResume":{"id":uuid(),"roomId":"r","workspace":s.project}});
        let mut n = workflow::prepare(
            &r,
            &json!({"mode":"discuss","text":"확인"}),
            true,
            &s.project,
        )
        .unwrap();
        n["id"] = json!("blocked");
        n["status"] = json!("failed");
        n["stage"] = json!("connecting");
        n["error"] = json!("QUOTA_LIMIT");
        n["attachments"] = json!([]);
        let profile = active["claude"].as_str().unwrap_or(profiles::DEFAULT);
        bind(&mut n, "claude", report(profile, 0));
        n["profiles"] = active;
        let at = automation::clock();
        let scope = automation::scope(&s.file, &s.project).unwrap();
        n["nativeResumeRequest"] = json!({"at":at,"scope":scope,"proof":proof(&r,&n,at,&scope)});
        r["messages"] = json!([{"author":"user","text":"확인","runId":"blocked"},
            {"runId":"blocked","failure":{"retryable":true,"kind":"quota"}}]);
        r["nativeRun"] = n;
        r
    }

    #[test]
    fn consensus_waits_for_both_original_accounts_even_when_only_one_was_limited() {
        let mut room = json!({"nativeRun":{"mode":"consensus","pool":["claude","codex"],
            "profiles":{"codex":"selected"}}});
        bind(&mut room["nativeRun"], "claude", report("default", 0));
        bind(&mut room["nativeRun"], "codex", report("selected", 64));
        let ok = json!({"claude":report("default",75),"codex":report("selected",56)});
        let same = json!({"codex":"selected"});
        assert_eq!(
            recovered(&room, &ok, &same),
            Some(vec!["claude".into(), "codex".into()])
        );
        assert_eq!(recovered(&room, &ok, &json!({})), None);
        assert_eq!(
            recovered(
                &room,
                &json!({"claude":report("default",50),"codex":report("selected",0)}),
                &same
            ),
            None
        );
        assert_eq!(
            recovered(&room, &json!({"codex":report("selected",50)}), &same),
            None
        );
    }

    #[test]
    fn before_planning_an_explicit_local_writer_can_resume_without_tool_grants() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let app = Studio::open(data.path(), project.path(), true, None).unwrap();
        let s = app.lock().unwrap();
        let mut draft = request(&s);
        draft["nativeRun"]["deciding"] = json!(true);
        draft["nativeRun"]["mayEdit"] = json!(true);
        assert!(!eligible(&s, &draft, &draft["nativeRun"]));
        for mode in ["work", "team"] {
            let mut r = request(&s);
            let mut n = r["nativeRun"].take();
            n["mode"] = json!(mode);
            n["write"] = json!(true);
            n["requiresEdit"] = json!(true);
            workflow::schedule(&mut n, &["claude".to_owned()]).unwrap();
            assert!(eligible(&s, &r, &n));
            for key in [
                "computerUse",
                "mcp",
                "selectedWorktree",
                "verifyCommand",
                "nativeAccess",
                "automationId",
            ] {
                let mut changed = n.clone();
                changed[key] = json!(true);
                assert!(!eligible(&s, &r, &changed), "{key}");
            }
            n["steps"][0]["status"] = json!("running");
            assert!(!eligible(&s, &r, &n));
        }
    }

    #[test]
    fn a_card_promises_only_a_resume_that_will_come() {
        let data = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let shared = Studio::open(data.path(), root.path(), true, None).unwrap();
        let mut s = shared.lock().unwrap();
        let active = json!({"claude":"selected"});
        let r = request(&s);
        assert!(same_place(&s, &r, &active));
        // The user has changed to another account since, or the store came
        // from another folder.
        assert!(!same_place(&s, &r, &json!({"claude":"other"})));
        assert!(!same_place(&s, &r, &json!({})));
        let mut moved = r.clone();
        let request = &moved["nativeRun"]["nativeResumeRequest"];
        let signature = proof(
            &r,
            &r["nativeRun"],
            request["at"].as_i64().unwrap(),
            "elsewhere",
        );
        moved["nativeRun"]["nativeResumeRequest"]["scope"] = json!("elsewhere");
        moved["nativeRun"]["nativeResumeRequest"]["proof"] = json!(signature);
        assert!(waiting(&s, &moved));
        assert!(!same_place(&s, &moved, &active));

        // The same on the card, for the account in use.
        let mut r = request_of(&s, profiles::active().unwrap());
        let ends_in = |hours| {
            let end = OffsetDateTime::now_utc() + time::Duration::hours(hours);
            json!(end.format(&Rfc3339).unwrap())
        };
        r["nativeRun"]["quotaResetAt"] = ends_in(5);
        let card = |s: &mut Studio, r: &Value| {
            s.data["rooms"] = json!([r]);
            rooms::view(s, "r").unwrap()["run"]["outcome"].clone()
        };
        let outcome = card(&mut s, &r);
        assert_eq!(outcome["cause"], "quota");
        assert_eq!(outcome["resumes"], true, "{outcome}");
        let mut unknown = r.clone();
        unknown["nativeRun"]["quotaResetAt"] = Value::Null;
        assert_eq!(card(&mut s, &unknown)["resumes"], true);
        // The request is kept for a day, but this limit ends later.
        let mut weekly = r.clone();
        weekly["nativeRun"]["quotaResetAt"] = ends_in(72);
        let outcome = card(&mut s, &weekly);
        assert!(outcome.get("resumes").is_none(), "{outcome}");
        // An ordinary request is never resumed, although the setting is on.
        let mut ordinary = r.clone();
        let run = ordinary["nativeRun"].as_object_mut().unwrap();
        run.shift_remove("nativeResumeRequest");
        run.insert("requestedMode".into(), json!("auto"));
        let outcome = card(&mut s, &ordinary);
        assert!(outcome["resetAt"].is_string());
        assert!(outcome.get("resumes").is_none(), "{outcome}");
        let mut settled = r.clone();
        settled["acknowledgedFailureRunId"] = r["nativeRun"]["id"].clone();
        assert!(card(&mut s, &settled).get("resumes").is_none());
        card(&mut s, &r);
        s.set_shared(vec!["r".to_owned()]);
        let shown = rooms::view(&s, "r").unwrap();
        assert!(shown["run"]["outcome"].get("resumes").is_none());
    }

    #[test]
    fn work_whose_inputs_have_changed_is_not_resumed() {
        let data = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let shared = Studio::open(data.path(), root.path(), true, None).unwrap();
        let s = shared.lock().unwrap();
        let mut r = request(&s);
        assert!(same_inputs(&s, &r), "a question has none");
        r["nativeRun"]["write"] = json!(true);
        assert!(!same_inputs(&s, &r), "nobody noted what it builds on");
    }

    #[test]
    fn interrupted_step_requires_its_own_consent_and_preserves_completed_peers() {
        let data = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let app = Studio::open(data.path(), root.path(), true, None).unwrap();
        let s = app.lock().unwrap();
        let mut r = request(&s);
        let n = &mut r["nativeRun"];
        n["mode"] = json!("team");
        n["write"] = json!(true);
        n["requiresEdit"] = json!(true);
        n["discover"] = json!(false);
        n["stage"] = json!("work");
        n["pool"] = json!(["codex", "claude"]);
        n["steps"] = json!([
            {"agent":"codex","status":"done","role":"plan"},
            {"agent":"claude","status":"failed","role":"work","quotaInterrupted":true},
            {"agent":"codex","status":"waiting","role":"review"}
        ]);
        assert_eq!(interrupted(&s, &r), None);
        r["nativeClassicResume"]["continueInterrupted"] = json!(true);
        assert_eq!(interrupted(&s, &r), Some(1));
        r["nativeRun"]["quotaContinuation"] = json!(1);
        let profile = json!({"claude":"selected"});
        bind(&mut r["nativeRun"], "codex", report("default", 30));
        let quotas = json!({"claude":report("selected",45),"codex":report("default",30)});
        assert_eq!(
            recovered(&r, &quotas, &profile),
            Some(vec![String::from("claude"), String::from("codex")])
        );
        let mut changed = quotas.clone();
        changed["codex"]["account"]["email"] = json!("other@example.org");
        assert_eq!(recovered(&r, &changed, &profile), None);
        assert_eq!(recovered(&r, &quotas, &json!({"claude":"other"})), None);
        assert_eq!(recovered(&r, &json!({"codex":80}), &profile), None);
        for key in [
            "nativeAccess",
            "verifyCommand",
            "mcp",
            "computerUse",
            "retry",
            "remote",
            "automationId",
        ] {
            let mut changed = r.clone();
            changed["nativeRun"][key] = json!(true);
            assert_eq!(interrupted(&s, &changed), None, "{key}");
        }
        r["nativeRun"]["steps"][0]["status"] = json!("failed");
        assert_eq!(interrupted(&s, &r), None);
    }

    #[test]
    fn requires_fresh_quota_for_original_profile_and_an_unstarted_read_only_request() {
        let data = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let shared = Studio::open(data.path(), root.path(), false, None).unwrap();
        let mut s = shared.lock().unwrap();
        let r = request(&s);
        assert!(waiting(&s, &r));
        let good = json!({"claude":report("selected",10),"codex":report("default",100),"anti":100});
        let profile = json!({"claude":"selected"});
        assert_eq!(
            recovered(&r, &good, &profile),
            Some(vec!["claude".to_owned()])
        );
        assert_eq!(recovered(&r, &good, &json!({})), None);
        for value in [
            json!(null),
            json!(0),
            json!(101),
            json!(-2),
            json!("unknown"),
        ] {
            let mut invalid = good.clone();
            invalid["claude"]["quota"][0]["remaining"] = value;
            assert_eq!(recovered(&r, &invalid, &profile), None);
        }
        for (path, value) in [
            ("/nativeRun/steps/0/status", json!("done")),
            ("/nativeRun/steps/0/write", json!(true)),
            ("/nativeRun/stage", json!("working")),
            ("/nativeRun/write", json!(true)),
            ("/nativeRun/nativeResumeRequest/proof", json!("old-host")),
            ("/nativeRun/quotaEvidence/claude/subject", json!("changed")),
            ("/nativeRun/quotaEvidence/claude/windows", json!({})),
            ("/nativeRun/text", json!("altered")),
            ("/nativeClassicResume/id", json!(uuid())),
            ("/messages/1/failure/retryable", json!(false)),
        ] {
            let mut changed = r.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(!waiting(&s, &changed), "{path}");
        }
        for key in [
            "mailId",
            "mcp",
            "remote",
            "automationId",
            "followupId",
            "isolated",
            "retry",
            "nativeAccess",
        ] {
            let mut changed = r.clone();
            changed["nativeRun"][key] = json!(true);
            assert!(!waiting(&s, &changed), "{key}");
        }
        let mut looked = r.clone();
        looked["seenRunId"] = r["nativeRun"]["id"].clone();
        assert!(waiting(&s, &looked), "Looking decides nothing.");
        looked["acknowledgedFailureRunId"] = r["nativeRun"]["id"].clone();
        assert!(!waiting(&s, &looked));
        let mut old = r.clone();
        old["nativeClassicResume"] = Value::Null;
        old["autoResumeOnLimit"] = json!(true);
        assert!(!waiting(&s, &old));
        let mut consumed = r.clone();
        consumed["limitRecovery"] = json!({"runId":"blocked"});
        assert!(!waiting(&s, &consumed));
        s.data["rooms"] = json!([r]);
        s.set_shared(vec!["r".to_owned()]);
        assert!(!waiting(&s, &r));
        s.set_shared(Vec::new());
        assert!(!waiting(&s, &s.data["rooms"][0]));
    }
}
