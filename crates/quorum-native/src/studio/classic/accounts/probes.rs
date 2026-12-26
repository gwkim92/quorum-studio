//! Non-interactive CLI status, model discovery and quota requests. No model
//! turns, workspace sessions, credential files or unfiltered CLI diagnostics.
use super::quota;
use crate::{
    Result,
    accounts::{anti_model_rows, capture, classify, spawn},
    agent, tools,
};
use quorum_process::child::AgentChild;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

fn clean(v: &Value, limit: usize) -> String {
    v.as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}
fn email(v: &Value) -> String {
    let email = clean(v, 254);
    if email.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty() && !domain.contains('@') && domain.contains('.')
    }) && !email.contains(char::is_whitespace)
    {
        email
    } else {
        String::new()
    }
}
fn version(text: &str) -> &str {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .find(|value| {
            let mut parts = value.split('.');
            (0..3).all(|_| parts.next().is_some_and(|p| !p.is_empty() && p.len() <= 10))
                && parts.next().is_none()
        })
        .unwrap_or("")
}
fn capabilities(id: &str) -> Value {
    let (transport, shell) = match id {
        "codex" => ("cli-override", "sandbox"),
        "claude" => ("stdio-config", "allowedTools"),
        _ => ("settings-overlay", "approvalMode"),
    };
    json!({"id":id,"streaming":true,"sessionResume":true,"effortLevels":agent::effort_levels(id),
        "mcpTransport":transport,"nativeStructuredOutput":id!="anti","nativeShellControl":shell,
        "nativeComputerUse":id=="codex","nativeBrowser":false,"supportsSkipPermissions":true,"supportsApprovalPrompt":id!="anti"})
}

fn anti_models(out: &str) -> Vec<Value> {
    let mut seen = HashSet::new();
    anti_model_rows(out)
        .filter(|(id, _)| seen.insert(*id))
        .take(256)
        .map(|(id, label)| json!({"id":id,"label":clean(&json!(label),100)}))
        .collect()
}

fn claude_account(status: &Value) -> Value {
    let method = match status["authMethod"].as_str() {
        Some("claude.ai") => "Claude 계정",
        Some("apiKey" | "api_key") => "API 키",
        Some("console") => "Anthropic Console",
        _ => "Claude Code",
    };
    let tier = clean(&status["planTier"], 40);
    let plan = if tier.is_empty() || tier == "other" {
        clean(&status["subscriptionType"], 40)
    } else {
        tier
    };
    let mut account = json!({"method":method,"email":email(&status["email"]),"workspace":clean(&status["orgName"],160),"plan":plan});
    super::allowance::identify(&mut account, &status["accountUuid"], &status["orgId"]);
    if let Some(exp) = quota::timestamp(&status["loginExpiresAt"]) {
        account["loginExpiresAt"] = json!(exp);
    }
    account
}

fn codex_account(account: &Value, limits: &Value) -> Option<Value> {
    let mut result = match account["type"].as_str()? {
        "chatgpt" => {
            json!({"method":"ChatGPT 계정","email":email(&account["email"]),"plan":clean(&account["planType"],40)})
        }
        "apiKey" => json!({"method":"API 키"}),
        _ => json!({"method":"Codex 계정"}),
    };
    super::allowance::identify(&mut result, &limits["accountId"], &Value::Null);
    let credits = &limits["rateLimits"]["credits"];
    if credits["unlimited"] == true {
        result["creditsUnlimited"] = json!(true);
    }
    if credits["hasCredits"] == true {
        let balance = &credits["balance"];
        let value = if balance.is_number() {
            balance.to_string()
        } else {
            clean(balance, 48)
        };
        if value
            .parse::<f64>()
            .is_ok_and(|n| n.is_finite() && n >= 0.0)
            && value.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            result["creditsBalance"] = json!(value);
        }
    }
    if let Some(count) = limits["rateLimitResetCredits"]["availableCount"]
        .as_u64()
        .filter(|n| *n > 0)
    {
        result["resetCreditsCount"] = json!(count);
    }
    Some(result)
}

fn models(link: &mut Value, provider: &str, items: &Value, config: &Value) {
    let codex = provider == "codex";
    let all = items.as_array().map(Vec::as_slice).unwrap_or_default();
    let default = if codex {
        config["model"].as_str()
    } else {
        all.iter()
            .find(|v| v["value"] == "default")
            .and_then(|v| v["resolvedModel"].as_str())
    }
    .filter(|s| agent::valid_model(s));
    if let Some(id) = default {
        link["defaultModel"] = json!({"id":id,"basis":"default"});
    }
    let valid = agent::effort_levels(provider);
    if let Some(e) = config["model_reasoning_effort"]
        .as_str()
        .filter(|v| valid.contains(v))
    {
        link["defaultEffort"] = json!(e);
    }
    let mut positions = HashMap::new();
    let mut available = Vec::<Value>::new();
    // Claude can describe the same resolved model as default, alias and
    // explicit ID. Merge those entries without losing a restriction.
    for item in all {
        if item["hidden"] == true {
            continue;
        }
        let (primary, alias) = if codex {
            (&item["id"], &item["model"])
        } else {
            (&item["resolvedModel"], &item["value"])
        };
        let Some(id) = primary
            .as_str()
            .or_else(|| alias.as_str())
            .filter(|s| agent::valid_model(s))
        else {
            continue;
        };
        let index = *positions.entry(id).or_insert_with(|| {
            available.push(json!({"id": id, "label":id}));
            available.len() - 1
        });
        let row = &mut available[index];
        let label = clean(&item["displayName"], 100);
        if !label.is_empty() && row["label"] == id && item["value"] != "default" {
            row["label"] = json!(label);
        }
        if let Some(alias) = alias
            .as_str()
            .filter(|s| *s != id && *s != "default" && agent::valid_model(s))
        {
            let aliases = row
                .as_object_mut()
                .unwrap()
                .entry("aliases")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap();
            if aliases.len() < 16 && !aliases.iter().any(|v| v == alias) {
                aliases.push(json!(alias));
            }
        }
        let entries = if codex {
            &item["supportedReasoningEfforts"]
        } else {
            &item["supportedEffortLevels"]
        };
        if let Some(entries) = entries.as_array() {
            let efforts: Vec<_> = valid
                .iter()
                .copied()
                .filter(|level| {
                    entries.iter().any(|v| {
                        if codex {
                            v["reasoningEffort"] == *level
                        } else {
                            v == *level
                        }
                    })
                })
                .filter(|level| {
                    row["efforts"]
                        .as_array()
                        .is_none_or(|previous| previous.iter().any(|v| v == *level))
                })
                .collect();
            row["efforts"] = json!(efforts);
        }
        if item["supportsEffort"] == false || row["efforts"].as_array().is_some_and(Vec::is_empty) {
            row["supportsEffort"] = json!(false);
        }
        if let Some(e) = item["defaultReasoningEffort"]
            .as_str()
            .filter(|v| valid.contains(v))
        {
            row["defaultEffort"] = json!(e);
        }
        if item["isDefault"] == true
            || (!codex && (Some(id) == default || item["value"] == "default"))
        {
            row["isDefault"] = json!(true);
            if link["defaultModel"].is_null() {
                link["defaultModel"] = json!({"id":id,"basis":"default","label":row["label"]});
            }
            if link["defaultEffort"].is_null() && row["defaultEffort"].is_string() {
                link["defaultEffort"] = row["defaultEffort"].clone();
            }
        }
        if available.len() >= 256 {
            break;
        }
    }
    if !available.is_empty() {
        link["availableModels"] = json!(available);
    }
}

// Dispatch also covers retries, imported settings and requests from clients
// that never opened the picker. Keep only each CLI's last model catalog, not
// account data, and never use a catalog from a different profile.
struct Catalog {
    provider: String,
    profile: String,
    checked: Instant,
    default: Option<String>,
    models: Vec<Value>,
}
static CATALOGS: Mutex<Vec<Arc<Catalog>>> = Mutex::new(Vec::new());

pub(super) fn clear_catalog(provider: &str) {
    if let Ok(mut catalogs) = CATALOGS.lock() {
        catalogs.retain(|c| c.provider != provider);
    }
}

impl Catalog {
    fn offers(&self, selected: Option<&str>, effort: &str) -> bool {
        if self.models.is_empty() {
            return false;
        }
        let explicit = selected.filter(|v| !v.is_empty() && *v != "default");
        let Some(id) = explicit.or(self.default.as_deref()) else {
            return false;
        };
        let mut matched = false;
        for model in &self.models {
            if model["id"] != id
                && !model["aliases"]
                    .as_array()
                    .is_some_and(|aliases| aliases.iter().any(|alias| alias == id))
            {
                continue;
            }
            matched = true;
            if model["supportsEffort"] == false
                || model["efforts"]
                    .as_array()
                    .is_some_and(|levels| !levels.iter().any(|v| v == effort))
            {
                return false;
            }
        }
        // A user may explicitly pin a custom model outside the picker.
        // An unresolved CLI default has no such explicit selection.
        matched || explicit.is_some()
    }
}

pub(crate) async fn offers_effort(
    provider: &str,
    profile: &str,
    model: Option<&str>,
    effort: &str,
) -> bool {
    if let Ok(catalogs) = CATALOGS.lock() {
        if let Some(catalog) = catalogs.iter().find(|c| {
            c.provider == provider
                && c.profile == profile
                && c.checked.elapsed() < Duration::from_secs(60)
        }) {
            return catalog.offers(model, effort);
        }
    }
    // This path only requests model metadata. Never send a user prompt,
    // get_usage, account/read or account/rateLimits/read to discover efforts.
    // Use our own response even if a simultaneous profile switch evicts it.
    let mut link = json!({});
    details(provider, profile, false, &mut link)
        .await
        .is_ok_and(|c| c.offers(model, effort))
}

fn request(codex: bool, id: u8, method: &str, params: Value) -> Value {
    if codex {
        json!({"id":id,"method":method,"params":params})
    } else {
        json!({"type":"control_request","request_id":id.to_string(),"request":{"subtype":method}})
    }
}

async fn details(
    provider: &str,
    profile: &str,
    full: bool,
    link: &mut Value,
) -> Result<Arc<Catalog>> {
    let checked = Instant::now();
    let codex = provider == "codex";
    let args: &[&str] = if codex {
        &[
            "app-server",
            "--listen",
            "stdio://",
            "--disable",
            "apps",
            "--disable",
            "plugins",
            "--disable",
            "hooks",
        ]
    } else {
        &[
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--restricted",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
            "--tools",
            "",
            "--no-session-persistence",
        ]
    };
    let (
        AgentChild {
            mut stdin,
            stdout,
            mut stderr,
            mut guard,
        },
        dir,
    ) = spawn(provider, profile, args)?;
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    });
    let result = exchange(provider, full, link, &mut stdin, stdout, dir.path()).await;
    drop(stdin);
    guard.stop().await.map_err(|_| "CLEANUP")?;
    result?;
    let catalog = Arc::new(Catalog {
        provider: provider.to_owned(),
        profile: profile.to_owned(),
        checked,
        default: link["defaultModel"]["id"].as_str().map(str::to_owned),
        models: link["availableModels"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
    });
    if let Ok(mut catalogs) = CATALOGS.lock() {
        if !catalogs
            .iter()
            .any(|c| c.provider == provider && c.checked > checked)
        {
            catalogs.retain(|c| c.provider != provider);
            if !catalog.models.is_empty() {
                catalogs.push(catalog.clone());
            }
        }
    }
    Ok(catalog)
}

/// How long the details of one connection may take.
const PATIENCE: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 8000 });

async fn exchange(
    provider: &str,
    full: bool,
    link: &mut Value,
    stdin: &mut (impl tokio::io::AsyncWrite + Unpin),
    stdout: impl tokio::io::AsyncRead + Unpin,
    dir: &std::path::Path,
) -> Result<()> {
    let codex = provider == "codex";
    let mut lines = BufReader::new(stdout.take(2 * 1024 * 1024)).lines();
    let mut results = json!({});
    let mut started = false;
    let exchange = async {
        let init = request(
            codex,
            1,
            "initialize",
            json!({"clientInfo":{"name":"quorum_connection","title":"Quorum","version":env!("CARGO_PKG_VERSION")}}),
        );
        stdin
            .write_all(format!("{init}\n").as_bytes())
            .await
            .map_err(|_| "CLI_START")?;
        let mut pending = vec![1u8];
        while !pending.is_empty() {
            let line = lines
                .next_line()
                .await
                .map_err(|_| "CLI_START")?
                .ok_or("CLI_START")?;
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let (index, reply) = if codex {
                if event["method"].is_string() {
                    continue;
                }
                (
                    event["id"].as_u64().and_then(|n| u8::try_from(n).ok()),
                    &event["result"],
                )
            } else {
                if event["type"] != "control_response" {
                    continue;
                }
                let value = &event["response"];
                if value["subtype"] != "success" {
                    return Err("CLI_START");
                }
                (
                    value["request_id"]
                        .as_str()
                        .and_then(|s| s.parse::<u8>().ok()),
                    &value["response"],
                )
            };
            let Some(index) = index.filter(|i| pending.contains(i)) else {
                continue;
            };
            pending.retain(|i| *i != index);
            if index == 1 && reply.is_null() {
                return Err("CLI_START");
            }
            results[index.to_string()] = reply.clone();
            let mut next = vec![];
            match index {
                1 => {
                    started = true;
                    if codex {
                        stdin
                            .write_all(b"{\"method\":\"initialized\"}\n")
                            .await
                            .map_err(|_| "CLI_START")?;
                        next.push((2, "config/read", json!({"cwd":dir,"includeLayers":false})));
                        next.push((3, "model/list", json!({})));
                        if full {
                            next.push((4, "account/read", json!({"refreshToken":false})));
                        }
                        if reply["userAgent"].is_string() {
                            next.push((6, "permissionProfile/list", json!({"cwd":dir})));
                        }
                    } else if full {
                        next.push((2, "get_usage", json!({})));
                    }
                }
                4 if reply["account"]["type"] == "chatgpt" => {
                    next.push((5, "account/rateLimits/read", json!({})))
                }
                _ => {}
            }
            for (n, method, params) in next {
                let row = request(codex, n, method, params);
                stdin
                    .write_all(format!("{row}\n").as_bytes())
                    .await
                    .map_err(|_| "CLI_START")?;
                pending.push(n);
            }
        }
        Ok::<(), &'static str>(())
    };
    if timeout(PATIENCE, exchange).await.is_err() {
        link["late"] = json!(true);
    }
    if !started {
        return Err("CLI_START");
    }
    if codex {
        if let Some(profiles) = results.get("6") {
            link["hidesSecrets"] = json!(profiles["data"].is_array());
        }
        if let Some(servers) = results["2"]["config"]["mcp_servers"].as_object() {
            link["ownServers"] = json!(servers.keys().take(32).collect::<Vec<_>>());
        }
        models(
            link,
            provider,
            &results["3"]["data"],
            &results["2"]["config"],
        );
        if full {
            if let Some(account) = codex_account(&results["4"]["account"], &results["5"]) {
                link["account"] = account;
                link["quota"] = json!(quota::codex(&results["5"]));
            }
        }
    } else {
        models(link, provider, &results["1"]["models"], &Value::Null);
        if full {
            link["quota"] = json!(quota::claude(&results["2"]));
        }
    }
    Ok(())
}

/// Only a check that ran out of time is late. The rest is an answer.
fn unanswered(error: &str) -> Value {
    match error {
        "TIMEOUT" => json!({"loggedIn":null,"late":true}),
        "CLI_START" => json!({"loggedIn":null,"connectionIssue":"cli-start"}),
        _ => json!({"loggedIn":null}),
    }
}

async fn status(provider: &str, profile: &str, full: bool) -> Value {
    let args: &[&str] = match provider {
        "claude" => &["auth", "status", "--json"],
        "codex" => &["login", "status"],
        _ => &["models"],
    };
    let (ok, out, err) = match capture(provider, profile, args, 8).await {
        Ok(v) => v,
        Err(error) => return unanswered(error),
    };
    let mut result = json!({"loggedIn":match classify(provider,ok,&out,&err) {
        "connected"|"models"=>Some(true),
        "signedOut"=>Some(false),
        _=>None,
    }});
    if provider == "anti" && result["loggedIn"] == true {
        let models = anti_models(&out);
        if !models.is_empty() {
            result["availableModels"] = json!(models);
        }
    }
    if provider == "claude" && full && result["loggedIn"] == true {
        if let Ok(status) = serde_json::from_str::<Value>(&out) {
            result["account"] = claude_account(&status);
        }
    }
    result
}

pub(super) async fn active(provider: &str, profile: &str, full: bool) -> Value {
    let (mut link, reported) = tokio::join!(
        status(provider, profile, full),
        capture(provider, profile, &["--version"], 4)
    );
    let asked = link["late"] == true;
    let mut late = asked || matches!(reported, Err("TIMEOUT"));
    let mut failed = !link["connectionIssue"].is_null();
    if let Ok((true, out, _)) = reported {
        link["version"] = json!(version(&out));
    }
    if provider == "anti" && full && link["loggedIn"] != false {
        let usage = capture(
            provider,
            profile,
            &[
                "--print",
                "/usage",
                "--output-format",
                "json",
                "--print-timeout",
                "8s",
            ],
            11,
        )
        .await;
        late |= matches!(usage, Err("TIMEOUT"));
        if let Ok((true, out, _)) = usage {
            if let Ok(report) = serde_json::from_str::<Value>(&out) {
                let quota = quota::anti(&report);
                if !quota.is_empty() {
                    link["loggedIn"] = json!(true);
                }
                link["quota"] = json!(quota);
            }
        }
        if link["loggedIn"] == true {
            link["account"] = json!({"method":"Antigravity CLI","identityUnavailable":true});
        }
    } else if link["loggedIn"] == true && (provider == "codex" || (provider == "claude" && full)) {
        let result = details(provider, profile, full, &mut link).await;
        let slow = link["late"] == true;
        late |= slow;
        if provider == "codex" && result.is_err() {
            link["connectionIssue"] = json!("codex-start");
            failed = !slow;
        }
    }
    mark(&mut link, late && !failed, asked);
    link
}

/// A sign-out and an unclear login state are answers, however long the other
/// checks took.
fn mark(link: &mut Value, late: bool, asked: bool) {
    if late && (link["loggedIn"] == true || (asked && link["loggedIn"].is_null())) {
        link["late"] = json!(true);
    } else if let Some(fields) = link.as_object_mut() {
        fields.shift_remove("late");
    }
}

pub(super) async fn connection(provider: &'static str, view: &Value, full: bool) -> Value {
    let (name, product) = match provider {
        "anti" => ("안티", "Antigravity"),
        "claude" => ("클로", "Claude Code"),
        _ => ("코덱", "Codex"),
    };
    let program = agent::program(provider).unwrap_or_default();
    let installed = tools::locate(program).is_ok();
    let configured = tools::configured_cli(program).is_some();
    let install_available = !installed
        && !configured
        && cfg!(all(
            any(target_os = "macos", target_os = "linux"),
            any(target_arch = "x86_64", target_arch = "aarch64")
        ));
    let mut link = json!({"id":provider,"name":name,"product":product,"installed":installed,
        "loggedIn":false,"version":"","installAvailable":install_available,"computerUse":false,
        "capabilities":capabilities(provider),"accountSwitch":if view["supported"]==true {
            json!({"supported":true,"overrides":view["overrides"]})
        }else{json!({"supported":false,"reason":view["reason"]})}});
    let profile = view["active"].as_str().unwrap_or("default");
    let mut profiles = view["profiles"].as_array().cloned().unwrap_or_default();
    let mut probes = tokio::task::JoinSet::new();
    if installed && full {
        for (index, p) in profiles
            .iter()
            .enumerate()
            .filter(|(_, p)| p["active"] != true)
        {
            let id = p["id"].as_str().unwrap_or("").to_owned();
            probes.spawn(async move { (index, status(provider, &id, true).await) });
        }
    }
    if installed {
        if let Value::Object(fields) = active(provider, profile, full).await {
            link.as_object_mut().unwrap().extend(fields);
        }
    } else if configured {
        link["connectionIssue"] = json!("cli-path");
    }
    for p in &mut profiles {
        if p["active"] == true {
            link["profile"] = json!({"id":p["id"],"name":p["name"]});
            profile_status(p, &link);
        }
    }
    while let Some(result) = probes.join_next().await {
        if let Ok((index, item)) = result {
            profile_status(&mut profiles[index], &item);
        }
    }
    link["profiles"] = json!(profiles);
    link
}
fn profile_status(profile: &mut Value, link: &Value) {
    profile["loggedIn"] = link["loggedIn"].clone();
    if link["late"] == true {
        profile["late"] = json!(true);
    }
    for field in ["email", "plan"] {
        if link["account"][field]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        {
            profile[field] = link["account"][field].clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "current_thread")]
    async fn a_connection_tells_what_codex_can_hide_and_brings_along() {
        let supported = json!({"id":6,"result":{"data":[]}});
        let older = json!({"id":6,"error":{"message":"unknown variant"}});
        for (hello, answer, expected) in [
            (json!({"userAgent":"codex/1"}), &supported, json!(true)),
            (json!({"userAgent":"codex/1"}), &older, json!(false)),
            (json!({}), &supported, Value::Null),
        ] {
            let rows = [
                json!({"id":1,"result":hello}),
                answer.clone(),
                json!({"id":2,"result":{"config":{"mcp_servers":{"files":{"command":"x"}}}}}),
                json!({"id":3,"result":{}}),
            ];
            let response = rows.map(|row| format!("{row}\n")).concat();
            let mut link = json!({});
            let cwd = std::path::Path::new("/fixture");
            let (mut sent, reader) = (Vec::new(), response.as_bytes());
            exchange("codex", false, &mut link, &mut sent, reader, cwd)
                .await
                .unwrap();
            assert_eq!(link["hidesSecrets"], expected);
            assert_eq!(link["ownServers"], json!(["files"]));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn discovery_requests_are_read_only_and_preserve_partial_data() {
        let response = concat!(
            "{\"id\":1,\"result\":{}}\n",
            "{\"id\":4,\"result\":{\"account\":{\"type\":\"chatgpt\",\"planType\":\"plus\"}}}\n",
            "{\"method\":\"notification\",\"params\":{}}\n",
            "{\"id\":3,\"result\":{\"data\":[{\"id\":\"demo\",\"isDefault\":true}]}}\n",
            "{\"id\":2,\"error\":{\"message\":\"private\"}}\n",
            "{\"id\":5,\"result\":{\"rateLimits\":{\"primary\":{\"usedPercent\":80}}}}\n"
        );
        let mut sent = Vec::new();
        let mut link = json!({});
        let cwd = std::path::Path::new("/fixture");
        exchange(
            "codex",
            true,
            &mut link,
            &mut sent,
            response.as_bytes(),
            cwd,
        )
        .await
        .unwrap();
        assert_eq!(link["account"]["plan"], "plus");
        assert_eq!(link["quota"][0]["remaining"], 20);
        assert_eq!(link["defaultModel"]["id"], "demo");
        assert!(!link.to_string().contains("private"));
        let requests = String::from_utf8(sent)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            requests
                .iter()
                .map(|v| v["method"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "initialize",
                "initialized",
                "config/read",
                "model/list",
                "account/read",
                "account/rateLimits/read"
            ]
        );
        assert_eq!(requests[4]["params"]["refreshToken"], false);
        let mut sent = Vec::new();
        let mut link = json!({});
        exchange(
            "codex",
            false,
            &mut link,
            &mut sent,
            response.as_bytes(),
            cwd,
        )
        .await
        .unwrap();
        assert!(!String::from_utf8(sent).unwrap().contains("account/"));
        assert!(link["quota"].is_null());
        let response = concat!(
            "{\"type\":\"control_response\",\"response\":{\"request_id\":\"1\",\"subtype\":\"success\",\"response\":{\"models\":[{\"value\":\"demo\"}]}}}\n",
            "{\"type\":\"control_response\",\"response\":{\"request_id\":\"2\",\"subtype\":\"success\",\"response\":{\"rate_limits_available\":true,\"rate_limits\":{\"five_hour\":{\"utilization\":40}}}}}\n"
        );
        let mut sent = Vec::new();
        let mut link = json!({});
        exchange(
            "claude",
            true,
            &mut link,
            &mut sent,
            response.as_bytes(),
            cwd,
        )
        .await
        .unwrap();
        assert_eq!(link["availableModels"][0]["id"], "demo");
        assert_eq!(link["quota"][0]["remaining"], 60);
        let sent = String::from_utf8(sent).unwrap();
        assert_eq!(sent.lines().count(), 2);
        assert!(sent.contains("get_usage"));
        assert!(!sent.contains("prompt"));
        let mut sent = Vec::new();
        let mut link = json!({});
        exchange(
            "claude",
            false,
            &mut link,
            &mut sent,
            response.as_bytes(),
            cwd,
        )
        .await
        .unwrap();
        assert!(link["quota"].is_null());
        let sent = String::from_utf8(sent).unwrap();
        assert_eq!(sent.lines().count(), 1);
        assert!(!sent.contains("get_usage"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn only_an_exchange_that_ran_out_of_time_is_late() {
        let hello = "{\"id\":1,\"result\":{}}\n";
        let models = "{\"id\":3,\"result\":{\"data\":[{\"id\":\"demo\"}]}}\n";
        let cwd = std::path::Path::new("/fixture");
        // Nothing in time, and only a part of it.
        for (rows, expected) in [
            (String::new(), Err("CLI_START")),
            (format!("{hello}{models}"), Ok(())),
        ] {
            let (mut writer, reader) = tokio::io::duplex(1024);
            writer.write_all(rows.as_bytes()).await.unwrap();
            let mut link = json!({});
            let result = exchange("codex", true, &mut link, &mut Vec::new(), reader, cwd).await;
            assert_eq!(result, expected);
            assert_eq!(link["late"], true);
            assert_eq!(link["availableModels"].is_array(), expected.is_ok());
        }
        // A program that ends or refuses has answered.
        for rows in ["", hello, "{\"id\":1,\"error\":{}}\n"] {
            let mut link = json!({});
            let _ = exchange(
                "codex",
                true,
                &mut link,
                &mut Vec::new(),
                rows.as_bytes(),
                cwd,
            )
            .await;
            assert_eq!(link, json!({}));
        }
    }

    #[test]
    fn a_failure_a_sign_out_and_an_unclear_answer_are_never_late() {
        assert_eq!(unanswered("TIMEOUT"), json!({"loggedIn":null,"late":true}));
        for error in ["CLI_MISSING", "INVALID_RESPONSE", "CLEANUP", "BUSY"] {
            assert_eq!(unanswered(error), json!({"loggedIn":null}));
        }
        assert_eq!(
            unanswered("CLI_START"),
            json!({"loggedIn":null,"connectionIssue":"cli-start"})
        );
        for (login, late, asked, expected) in [
            (json!(true), true, false, true),
            (json!(true), true, true, true),
            (json!(true), false, false, false),
            (json!(false), true, false, false),
            (Value::Null, true, true, true),
            (Value::Null, true, false, false),
        ] {
            let mut link = json!({"loggedIn":login,"late":true});
            mark(&mut link, late, asked);
            assert_eq!(link["late"] == true, expected, "{link}");
            assert_eq!(link.get("late").is_some(), expected);
        }
    }

    #[test]
    fn display_models_use_only_known_ids_and_efforts() {
        let list = json!([
            {"id":"gpt-example","displayName":"Example","isDefault":true,"defaultReasoningEffort":"high","supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"unsupported"}]},
            {"id":"gpt-example"},{"id":"hidden","hidden":true},{"id":"bad\nmodel"}
        ]);
        let mut link = json!({});
        models(&mut link, "codex", &list, &json!({}));
        assert_eq!(link["defaultModel"]["id"], "gpt-example");
        assert_eq!(link["defaultEffort"], "high");
        assert_eq!(link["availableModels"].as_array().unwrap().len(), 1);
        assert_eq!(link["availableModels"][0]["efforts"], json!(["high"]));
        let claude = json!([{"value":"default","resolvedModel":"example"},{"value":"latest","resolvedModel":"example","supportsEffort":false}]);
        let mut link = json!({});
        models(&mut link, "claude", &claude, &Value::Null);
        assert_eq!(link["availableModels"][0]["isDefault"], true);
        assert_eq!(link["availableModels"][0]["supportsEffort"], false);
        assert_eq!(
            anti_models("Model\tName\nmodel-1\tExample\nmodel-1  Another\nWarning").len(),
            1
        );
    }

    #[test]
    fn unresolved_defaults_never_inherit_custom_model_efforts() {
        let mut link = json!({});
        let input = json!([{"value":"sonnet","supportsEffort":false}]);
        models(&mut link, "claude", &input, &Value::Null);
        let mut catalog = Catalog {
            provider: "claude".into(),
            profile: "default".into(),
            checked: Instant::now(),
            default: link["defaultModel"]["id"].as_str().map(str::to_owned),
            models: link["availableModels"].as_array().unwrap().clone(),
        };
        for id in [None, Some(""), Some("default"), Some("sonnet")] {
            assert!(!catalog.offers(id, "max"), "{id:?}");
        }
        catalog.default = Some("missing".into());
        assert!(!catalog.offers(None, "max"));
        assert!(catalog.offers(Some("custom"), "max"));
    }

    #[test]
    fn catalog_honors_defaults_aliases_and_explicit_empty_levels() {
        let input = json!([
            {"value":"default","resolvedModel":"claude-demo","supportsEffort":false},
            {"value":"sonnet","resolvedModel":"claude-demo"},
            {"value":"demo@v1","supportedEffortLevels":["low","high"]},
            {"value":"demo+v2","supportedEffortLevels":[]},
            {"value":"opus[1m]","supportedEffortLevels":["unrecognized"]},
            {"value":"--invalid"},
            {"value":"https://example.org"},
            {"value":"a/../private"}
        ]);
        let mut link = json!({});
        models(&mut link, "claude", &input, &Value::Null);
        let catalog = Catalog {
            provider: "claude".into(),
            profile: "default".into(),
            checked: Instant::now(),
            default: link["defaultModel"]["id"].as_str().map(str::to_owned),
            models: link["availableModels"].as_array().unwrap().clone(),
        };
        assert_eq!(catalog.models.len(), 4);
        for id in [
            None,
            Some("sonnet"),
            Some("claude-demo"),
            Some("default"),
            Some("demo+v2"),
            Some("opus[1m]"),
        ] {
            assert!(!catalog.offers(id, "high"), "{id:?}");
        }
        assert!(catalog.offers(Some("demo@v1"), "high"));
        assert!(!catalog.offers(Some("demo@v1"), "max"));
        assert!(catalog.offers(Some("custom"), "high"));
        for row in catalog.models {
            let id = row["id"].as_str().unwrap();
            assert!(agent::valid_model(id));
        }
    }

    #[test]
    fn account_fields_are_allowlisted_and_malformed_values_dropped() {
        let account = claude_account(
            &json!({"token":"private","email":"test@example.org","authMethod":"claude.ai","orgName":"my\nteam","subscriptionType":"max","planTier":"other","loginExpiresAt":"bad"}),
        );
        assert_eq!(
            account,
            json!({"method":"Claude 계정","email":"test@example.org","workspace":"myteam","plan":"max"})
        );
        let limits = json!({"rateLimits":{"credits":{"hasCredits":true,"balance":"$ private"}},"rateLimitResetCredits":{"availableCount":1}});
        let account = codex_account(
            &json!({"type":"chatgpt","token":"private","email":"invalid","planType":"plus"}),
            &limits,
        )
        .unwrap();
        assert_eq!(
            account,
            json!({"method":"ChatGPT 계정","email":"","plan":"plus","resetCreditsCount":1})
        );
        assert_eq!(version("codex-cli 0.12.34 (test)"), "0.12.34");
        assert_eq!(version("unrelated text"), "");
    }
}
