//! Installed UI account adapters. Private CLI output never leaves the host.
mod allowance;
mod late;
mod notifications;
mod probes;
mod quota;
mod update;
use super::Call;
use crate::{Result, accounts, profiles, tools};
pub(in crate::studio) use allowance::Evidence;
pub(crate) use late::Remembered;
pub(crate) use notifications::{
    enable_notifications, notifications_supported, notify_approval, notify_finished, notify_silence,
};
pub(crate) use probes::offers_effort;
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::time::sleep;
pub(crate) use update::Newest;

const AGENTS: [&str; 3] = ["anti", "claude", "codex"];

pub(super) async fn route(c: &Call<'_>) -> Option<Result<Value>> {
    Some(match (c.method, c.path) {
        ("GET", "/api/connections") => connections(c).await,
        ("GET", "/api/accounts") => profiles::account_list(),
        ("GET", "/api/gh/accounts") => Ok(gh_accounts().await),
        ("GET", "/api/billing") => billing(c.root, None),
        ("POST", "/api/billing") => billing(c.root, Some(c.body)),
        ("POST", path) if path.starts_with("/api/accounts/") => {
            let parts = path["/api/accounts/".len()..]
                .split('/')
                .collect::<Vec<_>>();
            action(c, &parts).await
        }
        _ => return None,
    })
}

/// The rows for the screen. A late check shows the last complete answer.
async fn connections(c: &Call<'_>) -> Result<Value> {
    rows(c, true).await
}

/// The rows for a decision of the host: only what these checks found.
pub(super) async fn checked(c: &Call<'_>) -> Result<Value> {
    rows(c, false).await
}

/// How long an answer is good for, in seconds.
fn keep(item: &Value) -> u64 {
    if item["loggedIn"].is_null()
        || item["installed"] != true
        || !item["connectionIssue"].is_null()
        || late::pending(item)
    {
        5
    } else {
        60
    }
}

/// Keeps a new row as the check found it, for everything that the host
/// decides, and gives the row that the screen shows.
fn settle(
    accounts: &accounts::Accounts,
    cache: &mut accounts::ConnectionSnapshots,
    key: (&'static str, bool),
    view: &Value,
    item: &Value,
    changed: bool,
) -> Value {
    if changed {
        cache.insert(key, (Instant::now(), view.clone(), item.clone()));
        accounts.remembered.learn(key, view, item);
    }
    let mut shown = item.clone();
    accounts.remembered.complete(key, view, &mut shown);
    shown
}

async fn rows(c: &Call<'_>, screen: bool) -> Result<Value> {
    let details = c.param("details") == "yes";
    let refresh = c.param("refresh") == "yes";
    let agent = c.param("agent");
    let target = AGENTS.contains(&agent.as_str());
    let mut cache = c.accounts.snapshots.lock().await;
    let accounts = profiles::account_list()?;
    let probe = |id: &'static str| {
        let account = &accounts[id];
        let previous = cache.get(&(id, details)).and_then(|(at, view, item)| {
            (*view == *account
                && at.elapsed() < Duration::from_secs(keep(item))
                && if target { id != agent } else { !refresh })
            .then(|| item.clone())
        });
        async move {
            match previous {
                Some(item) => (item, false),
                None => (probes::connection(id, account, details).await, true),
            }
        }
    };
    let native = update::native();
    let newest = &c.accounts.newest;
    let (anti, claude, codex, ()) = tokio::join!(
        probe("anti"),
        probe("claude"),
        probe("codex"),
        newest.learn(details, native)
    );
    let mut rows = vec![];
    for (id, (mut item, changed)) in AGENTS.into_iter().zip([anti, claude, codex]) {
        let shown = settle(
            c.accounts,
            &mut cache,
            (id, details),
            &accounts[id],
            &item,
            changed,
        );
        // Kept apart from the row, which is read again much more often.
        let update = (id == "claude")
            .then(|| newest.offer(native, &shown["version"]))
            .flatten();
        if screen {
            item = shown;
        }
        if let Some(version) = update {
            item["update"] = json!({"version":version});
        }
        // Private comparison keys belong to the cache, not the connections API.
        if let Some(account) = item.get_mut("account").and_then(Value::as_object_mut) {
            account.shift_remove("quotaIdentity");
        }
        if let Some(quota) = item.get_mut("quota").and_then(Value::as_array_mut) {
            quota.retain(|row| row["conflict"] != true);
            for row in quota {
                if let Some(fields) = row.as_object_mut() {
                    fields.shift_remove("scope");
                    fields.shift_remove("windowId");
                }
            }
        }
        rows.push(item);
    }
    Ok(json!(rows))
}

// A background refresh must never probe an inactive account or treat an
// incomplete response as evidence that a previously exhausted limit reset.
pub(crate) async fn refresh_allowances(accounts: &accounts::Accounts) -> Value {
    let Ok(before) = profiles::account_list() else {
        return json!({});
    };
    let started = Instant::now();
    let probe = |id: &'static str| {
        let profile = before[id]["active"].as_str();
        async move {
            let Some(profile) = profile else {
                return Value::Null;
            };
            if crate::agent::program(id).and_then(tools::locate).is_err() {
                return Value::Null;
            }
            probes::active(id, profile, true).await
        }
    };
    let reports = tokio::join!(probe("anti"), probe("claude"), probe("codex"));
    let Ok(after) = profiles::account_list() else {
        return json!({});
    };
    let mut values = json!({});
    // If a newer login or UI probe is in progress its result takes priority.
    let Ok(mut cache) = accounts.snapshots.try_lock() else {
        return values;
    };
    for (id, link) in AGENTS.into_iter().zip([reports.0, reports.1, reports.2]) {
        if before[id] != after[id] {
            continue;
        }
        if cache
            .get(&(id, true))
            .is_some_and(|(at, _, _)| *at > started)
        {
            continue;
        }
        if link["loggedIn"] != true || !link["connectionIssue"].is_null() {
            cache.remove(&(id, true));
            accounts.remembered.contradict(id, &link, false);
            continue;
        }
        // A single probe can serve rooms with different model preferences.
        // Keep these reports in memory until the pending room is locked.
        values[id] = json!({"profile":after[id]["active"],"account":link["account"],
            "defaultModel":link["defaultModel"],"availableModels":link["availableModels"],
            "quota":link["quota"],"loggedIn":true});
        // Do not extend the TTL of model, identity or inactive profile data.
        if let Some((_, view, item)) = cache.get_mut(&(id, true)) {
            if *view == after[id]
                && item["defaultModel"] == link["defaultModel"]
                && item["availableModels"] == link["availableModels"]
                && item["account"] == link["account"]
                && item["loggedIn"] == true
            {
                item["quota"] = link["quota"].clone();
            } else {
                let differs = item["late"] != true;
                accounts.remembered.contradict(id, &link, differs);
                cache.remove(&(id, true));
            }
        }
    }
    values
}

pub(super) const ALLOWANCE_TTL_MS: i64 = 60_000;

// Admission must not wait for a slow connection probe. A missing, expired
// or unrelated snapshot gives no reason to block a user-initiated turn.
pub(super) fn bind_allowances(run: &mut Value, accounts: &accounts::Accounts, preferred: &Value) {
    run["allowances"] = json!({});
    run["quotaEvidence"] = json!({});
    let Ok(cache) = accounts.snapshots.try_lock() else {
        return;
    };
    let Ok(current) = profiles::account_list() else {
        return;
    };
    for id in AGENTS {
        if !run["pool"]
            .as_array()
            .is_some_and(|pool| pool.iter().any(|p| p == id))
        {
            continue;
        }
        let Some((at, profile, link)) = cache.get(&(id, true)) else {
            continue;
        };
        let Some(ttl) = Duration::from_millis(ALLOWANCE_TTL_MS as u64).checked_sub(at.elapsed())
        else {
            continue;
        };
        if *profile != current[id] {
            continue;
        }
        let Some(active) = profile["active"].as_str() else {
            continue;
        };
        if let Some(snapshot) =
            Evidence::capture(id, active, preferred, link, ttl.as_millis() as i64)
        {
            snapshot.store(run, id);
        }
    }
}

// Profiles are pinned during submit, after the cache was sampled.
pub(super) fn validate_allowances(run: &mut Value) {
    for id in AGENTS {
        if run["quotaEvidence"][id].is_object()
            && !Evidence::read(run, id)
                .is_some_and(|v| v.matches_run(run, id) && v.remaining().is_some())
        {
            for key in ["allowances", "quotaEvidence"] {
                if let Some(entries) = run[key].as_object_mut() {
                    entries.shift_remove(id);
                }
            }
        }
    }
}

pub(in crate::studio) fn limited(run: &Value, agent: &str) -> bool {
    Evidence::read(run, agent)
        .is_some_and(|v| v.matches_run(run, agent) && v.remaining() == Some(0.0))
}

fn last_link<'a>(cache: &'a accounts::ConnectionSnapshots, id: &'static str) -> Option<&'a Value> {
    let snap = cache.get(&(id, true)).or_else(|| cache.get(&(id, false)))?;
    Some(&snap.2)
}

pub(super) fn unavailable(accounts: &accounts::Accounts) -> Vec<&'static str> {
    let Ok(cache) = accounts.snapshots.try_lock() else {
        return vec![];
    };
    AGENTS
        .into_iter()
        .filter(|id| {
            last_link(&cache, id)
                .is_some_and(|link| link["installed"] == false || link["loggedIn"] == false)
        })
        .collect()
}

/// What the installed Codex can do and brings along. Nothing as long as
/// nobody has looked at its connection.
pub(super) fn codex_traits(accounts: &accounts::Accounts) -> Value {
    let Ok(cache) = accounts.snapshots.try_lock() else {
        return Value::Null;
    };
    let link = last_link(&cache, "codex").unwrap_or(&Value::Null);
    json!({"hidesSecrets":link["hidesSecrets"],"ownServers":link["ownServers"]})
}

// An in-flight quota error names no particular window. Observe the actual
// exhausted windows before arming a continuation. A positive-only report
// cannot prove what blocked this turn.
pub(in crate::studio) async fn interruption(run: &Value, agent: &str) -> Option<Evidence> {
    let prior = Evidence::read(run, agent)?;
    let profile = run["profiles"][agent].as_str().unwrap_or(profiles::DEFAULT);
    if !prior.identified()
        || !prior.matches_run(run, agent)
        || profiles::active().ok()?[agent] != run["profiles"][agent]
    {
        return None;
    }
    let link = probes::active(agent, profile, true).await;
    let fresh = Evidence::capture(
        agent,
        profile,
        &run["preferredModels"],
        &link,
        ALLOWANCE_TTL_MS,
    )?;
    (fresh.confirms(&prior)
        && fresh.remaining() == Some(0.0)
        && profiles::active().ok()?[agent] == run["profiles"][agent])
        .then_some(fresh)
}

fn check_idle(c: &Call<'_>, agent: &str) -> Result<()> {
    for project in c.projects.entries()? {
        let app = project.app.lock().map_err(|_| "STATE")?;
        for room in app.data["rooms"].as_array().into_iter().flatten() {
            let run = &room["nativeRun"];
            if run["status"] == "running"
                && (run["pool"]
                    .as_array()
                    .is_some_and(|pool| pool.iter().any(|v| v == agent))
                    || run["steps"]
                        .as_array()
                        .is_some_and(|steps| steps.iter().any(|s| s["agent"] == agent)))
            {
                return Err("BUSY");
            }
        }
    }
    Ok(())
}

fn profile_id(body: &Value) -> &str {
    body["profileId"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(profiles::DEFAULT)
}

async fn action(c: &Call<'_>, parts: &[&str]) -> Result<Value> {
    let (&id, op) = parts.split_first().ok_or("INVALID_INPUT")?;
    if !AGENTS.contains(&id) {
        return Err("UNKNOWN_AGENT");
    }
    if matches!(
        op,
        ["install"] | ["activate"] | ["profiles", _, "delete"] | ["login"] | ["login", "code"]
    ) {
        check_idle(c, id)?;
    }
    let result = match op {
        ["install"] | ["update"] => {
            let update = *op == ["update"];
            let version = c.accounts.newest.offered().filter(|_| update);
            if tools::configured_cli(crate::agent::program(id)?).is_some()
                || c.body.as_object().is_none_or(|o| !o.is_empty())
            {
                return Err("INVALID_INPUT");
            }
            let job = c
                .accounts
                .request_as(
                    c.owner,
                    json!({"action":op[0],"provider":id,"confirmed":true}),
                )
                .await?;
            loop {
                sleep(Duration::from_millis(150)).await;
                let current = c
                    .accounts
                    .request_as(
                        c.owner,
                        json!({"action":"status","provider":id,"id":job["id"]}),
                    )
                    .await?;
                match current["state"].as_str() {
                    Some("downloading" | "installing" | "verifying") => continue,
                    Some("installed") => {
                        break match version {
                            Some(version) => json!({"ok":true,"agent":id,"version":version}),
                            None => json!({"ok":true,"agent":id}),
                        };
                    }
                    Some("INSTALL_TIMEOUT") => return Err("INSTALL_TIMEOUT"),
                    Some("INSTALL_DOWNLOAD") => return Err("INSTALL_DOWNLOAD"),
                    Some("INSTALL_VERIFY") if update => return Err("INSTALL_VERIFY"),
                    _ if update => return Err("UPDATE_FAILED"),
                    _ => return Err("INSTALL_FAILED"),
                }
            }
        }
        ["login"] | ["login", "status" | "code" | "cancel"] => {
            let profile = if id == "anti" {
                profiles::DEFAULT
            } else {
                profile_id(c.body)
            };
            let verb = op.get(1).copied().unwrap_or("start");
            let view = c
                .accounts
                .request_as(
                    c.owner,
                    json!({"action":verb,"id":c.body["sessionId"],"provider":id,"profile":profile,
                "deviceAuth":c.body["deviceAuth"]==true,"code":c.body["code"]}),
                )
                .await?;
            let result = login_view(&view);
            if result["status"] != "done" {
                return Ok(result);
            }
            result
        }
        _ if id == "anti" => return Err("PROFILE_UNSUPPORTED"),
        _ => {
            let mut removed = None;
            let edited = match op {
                ["activate"] => profiles::request(
                    &json!({"action":"activate","provider":id,"profile":c.body["profileId"]}),
                )?,
                ["profiles"] => {
                    let name = c.body["name"].as_str().ok_or("PROFILE_NAME")?;
                    let dir = match c.body.get("dir") {
                        Some(Value::String(s)) => s.trim(),
                        None | Some(Value::Null) => "",
                        _ => return Err("PROFILE_DIR"),
                    };
                    if dir.is_empty() {
                        profiles::request(&json!({"action":"create","provider":id,"name":name}))?
                    } else {
                        let mut protected = vec![c.root.to_owned()];
                        for project in c.projects.entries()? {
                            protected
                                .push(project.app.lock().map_err(|_| "STATE")?.project.clone());
                        }
                        profiles::attach(id, name, dir, &protected)?
                    }
                }
                ["profiles", key, "rename"] => profiles::request(
                    &json!({"action":"rename","provider":id,"profile":key,"name":c.body["name"]}),
                )?,
                ["profiles", key, "delete"] => {
                    removed = profiles::account_list()?[id]["profiles"]
                        .as_array()
                        .and_then(|items| items.iter().find(|v| v["id"] == *key))
                        .cloned();
                    c.accounts
                        .request(json!({"action":"remove","provider":id,"profile":key}))
                        .await?
                }
                _ => return Err("INVALID_INPUT"),
            };
            let list = profiles::account_list()?;
            if let Some(removed) = removed {
                json!({"removed":removed,"accounts":list})
            } else {
                let profile = list[id]["profiles"]
                    .as_array()
                    .and_then(|items| items.iter().find(|v| v["id"] == edited["id"]))
                    .unwrap_or(&edited);
                json!({"profile":profile,"accounts":list})
            }
        }
    };
    changed(c.accounts, id).await;
    Ok(result)
}

/// A login, another program or another profile: nothing that was known about
/// this provider holds any longer.
async fn changed(accounts: &accounts::Accounts, id: &str) {
    let mut cache = accounts.snapshots.lock().await;
    cache.retain(|(provider, _), _| *provider != id);
    accounts.remembered.forget(id);
    probes::clear_catalog(id);
}

fn login_view(job: &Value) -> Value {
    let state = job["state"].as_str().unwrap_or("");
    let (status, message) = match state {
        "pending" if job["deviceCode"].is_string() => (
            "pending",
            "ChatGPT 인증 페이지에 아래 일회용 코드를 입력하세요.",
        ),
        "pending" if job["url"].is_string() => (
            "pending",
            "브라우저에서 로그인을 완료하세요. 완료되면 자동으로 연결됩니다.",
        ),
        "pending" => ("pending", "로그인 페이지를 준비하고 있습니다."),
        "submitted" => ("pending", "인증 코드를 확인하고 있습니다."),
        "finished" => ("done", "로그인 명령이 끝났습니다. 연결 상태를 확인합니다."),
        "cancelling" | "cancelled" => ("cancelled", "로그인을 취소했습니다."),
        "expired" => (
            "expired",
            "로그인 대기 시간 3분이 지났습니다. 다시 시도하세요.",
        ),
        _ => (
            "error",
            "로그인을 완료하지 못했습니다. 다시 시도하거나 터미널에서 로그인하세요.",
        ),
    };
    let url = if state == "pending" {
        job["url"].as_str().unwrap_or("")
    } else {
        ""
    };
    json!({"ok":true,"agent":job["provider"],"profileId":job["profile"],"sessionId":job["id"],
        "status":status,"message":message,"url":url,"submitted":state=="submitted",
        "acceptsCode":job["provider"]=="claude" && !url.is_empty(),
        "deviceCode":if state=="pending"{job["deviceCode"].as_str().unwrap_or("")}else{""}})
}

async fn gh_accounts() -> Value {
    match accounts::capture("gh", "default", &["auth", "status"], 5).await {
        Ok((ok, out, err)) => {
            let output = format!("{out}\n{err}");
            let rows = gh_rows(&output);
            let available = ok
                || !rows.is_empty()
                || ["not logged", "no oauth", "gh auth login"]
                    .iter()
                    .any(|s| output.to_ascii_lowercase().contains(s));
            json!({"available":available,"accounts":rows})
        }
        _ => json!({"available":false,"accounts":[]}),
    }
}

fn gh_rows(text: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    let mut current = None;
    for line in text.lines().map(str::trim) {
        if let Some((_, login)) = line.split_once("Logged in to ") {
            current = None;
            let Some((host, user)) = login.split_once(" account ") else {
                continue;
            };
            let user = user.split([' ', '(']).next().unwrap_or("");
            if !accounts::valid_gh(user)
                || host.is_empty()
                || host.len() > 253
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                || rows
                    .iter()
                    .any(|v| v["account"] == user && v["host"] == host)
            {
                continue;
            }
            current = Some(rows.len());
            rows.push(json!({"host":host,"account":user,"active":false}));
        } else if line.eq_ignore_ascii_case("- Active account: true") {
            if let Some(index) = current {
                rows[index]["active"] = json!(true);
            }
        }
    }
    rows
}

fn billing(root: &Path, body: Option<&Value>) -> Result<Value> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().map_err(|_| "STATE")?;
    let file = root.join("billing.json");
    let mut entries = match quorum_files::read_bounded(&file, 512 * 1024) {
        Ok(contents) => {
            let mut data: Value = serde_json::from_str(&contents).map_err(|_| "BILLING_STORE")?;
            if !data["entries"].is_object() || data["version"] != 1 {
                return Err("BILLING_STORE");
            }
            data["entries"].take()
        }
        Err("ENOENT") => json!({}),
        Err(e) => return Err(e),
    };
    if let Some(input) = body {
        let agent = input["agent"]
            .as_str()
            .filter(|id| AGENTS.contains(id))
            .ok_or("UNKNOWN_AGENT")?;
        let id = profile_id(input);
        if id.len() > 40
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("INVALID_INPUT");
        }
        let key = format!("{agent}:{id}");
        if input["clear"] == true {
            entries.as_object_mut().ok_or("BILLING_STORE")?.remove(&key);
        } else {
            let mut item = match input["mode"].as_str() {
                Some("monthly")
                    if input["dayOfMonth"]
                        .as_u64()
                        .is_some_and(|n| (1..=31).contains(&n)) =>
                {
                    json!({"mode":"monthly","dayOfMonth":input["dayOfMonth"]})
                }
                Some("date") => {
                    let date = input["date"].as_str().unwrap_or("").trim();
                    let valid = date.len() == 10
                        && date.bytes().enumerate().all(|(i, b)| {
                            if matches!(i, 4 | 7) {
                                b == b'-'
                            } else {
                                b.is_ascii_digit()
                            }
                        })
                        && date[..4]
                            .parse::<i32>()
                            .ok()
                            .zip(
                                date[5..7]
                                    .parse::<u8>()
                                    .ok()
                                    .and_then(|n| time::Month::try_from(n).ok()),
                            )
                            .zip(date[8..].parse::<u8>().ok())
                            .is_some_and(|((y, m), d)| {
                                y > 0 && time::Date::from_calendar_date(y, m, d).is_ok()
                            });
                    if !valid {
                        return Err("BILLING_DATE");
                    }
                    json!({"mode":"date","date":date})
                }
                _ => return Err("BILLING_DATE"),
            };
            let note = input["note"]
                .as_str()
                .unwrap_or("")
                .replace(char::is_control, " ");
            let note: String = note.trim().chars().take(80).collect();
            if !note.is_empty() {
                item["note"] = json!(note);
            }
            item["updatedAt"] = json!(super::super::now());
            entries[key] = item;
        }
        let content = json!({"version":1,"entries":entries}).to_string();
        if content.len() > 512 * 1024 {
            return Err("TOO_LARGE");
        }
        quorum_files::write(&file, &content)?;
    }
    Ok(
        json!({"entries":entries,"portals":{"anti":"https://one.google.com/settings","claude":"https://claude.ai/settings/billing",
        "codex":"https://chatgpt.com/#settings/Subscription"}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn billing_dates_are_checked_and_persist_by_agent_and_profile() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        assert_eq!(billing(root, None).unwrap()["entries"], json!({}));
        let monthly =
            json!({"agent":"codex","mode":"monthly","dayOfMonth":31,"note":"  work\nplan "});
        let saved = billing(root, Some(&monthly)).unwrap();
        assert_eq!(saved["entries"]["codex:default"]["note"], "work plan");
        for invalid in [
            json!({"agent":"codex","mode":"monthly","dayOfMonth":32}),
            json!({"agent":"codex","mode":"date","date":"2025-02-29"}),
            json!({"agent":"claude","profileId":"../","mode":"date","date":"2024-02-29"}),
        ] {
            assert!(billing(root, Some(&invalid)).is_err());
        }
        assert_eq!(billing(root, None).unwrap(), saved);
        billing(
            root,
            Some(&json!({"agent":"codex","profileId":"work","mode":"date","date":"2028-02-29"})),
        )
        .unwrap();
        let saved = billing(root, Some(&json!({"agent":"codex","clear":true}))).unwrap();
        assert!(saved["entries"]["codex:default"].is_null());
        assert_eq!(saved["entries"]["codex:work"]["date"], "2028-02-29");
        std::fs::write(root.join("billing.json"), "broken").unwrap();
        assert_eq!(billing(root, Some(&monthly)), Err("BILLING_STORE"));
        assert_eq!(
            std::fs::read_to_string(root.join("billing.json")).unwrap(),
            "broken"
        );
    }

    #[test]
    fn gh_menu_returns_only_distinct_account_names_hosts_and_active_flags() {
        let text = "github.com\n✓ Logged in to github.com account ux-test (keyring)\n  - Active account: true\n  - Token: private\n✓ Logged in to github.com account ux-test\n✓ Logged in to github.com account --help\n✓ Logged in to github.com account dev2\n  - Active account: false\n";
        assert_eq!(
            gh_rows(text),
            vec![
                json!({"account":"ux-test","host":"github.com","active":true}),
                json!({"account":"dev2","host":"github.com","active":false})
            ]
        );
    }

    #[test]
    fn browser_login_clears_links_and_codes_after_submission_and_cancellation() {
        let mut job = json!({"state":"pending","url":"https://claude.ai/oauth/authorize?state=fixture","id":"job","provider":"claude","profile":"default"});
        let pending = login_view(&job);
        assert_eq!(pending["sessionId"], "job");
        assert_eq!(pending["acceptsCode"], true);
        job["state"] = json!("submitted");
        assert_eq!(login_view(&job)["status"], "pending");
        assert_eq!(login_view(&job)["url"], "");
        for state in ["cancelling", "expired", "finished", "failed"] {
            job["state"] = json!(state);
            job["deviceCode"] = json!("ABCD-EFGH");
            let view = login_view(&job);
            assert_eq!(view["acceptsCode"], false);
            assert_eq!(view["url"], "");
            assert_eq!(view["deviceCode"], "");
        }
    }
}
