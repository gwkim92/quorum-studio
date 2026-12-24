//! Authenticated checks for the current local project. Passive inspection
//! never grants capabilities or runs a command supplied by a repository.
mod clis;
mod inputs;
#[cfg(test)]
mod tests;
mod watch;

use super::{Call, accounts, integrations, rooms, workflow};
use crate::{
    Result,
    studio::{Shared, Studio, find, uuid},
};
use clis::Clis;
use inputs::{Report, inspect};
use serde_json::{Value, json};
use sha2::Digest;
use std::path::Path;
pub(in crate::studio) use watch::Watch;

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn room<'a>(s: &'a Studio, id: &str) -> Result<&'a Value> {
    let r = rows(&s.data["rooms"])
        .iter()
        .find(|r| r["id"] == id)
        .ok_or("ROOM_NOT_FOUND")?;
    if s.remote_room(r)
        || r["demo"] == true
        || !s.project.is_absolute()
        || r["workspace"].as_str() != s.project.to_str()
    {
        return Err("WRONG_PROJECT");
    }
    Ok(r)
}
fn can_set(s: &Studio, r: &Value) -> bool {
    s.edits
        && !s.fault
        && !s.active.contains_key(r["id"].as_str().unwrap_or_default())
        && r["nativeRun"]["status"] != "running"
        && s.recovery.available_permits() > 0
}

fn host_setting(s: &mut Studio, id: &str, body: &Value) -> Result<Value> {
    let r = room(s, id)?;
    let enabled = body["alwaysHost"].as_bool().ok_or("INVALID_INPUT")?;
    if !can_set(s, r) || body["confirmRoom"] != id || body["workspace"] != r["workspace"] {
        return Err("PERMISSION_REQUIRED");
    }
    let mut next = s.data.clone();
    let target = find(&mut next, id)?;
    if enabled {
        target["nativeClassicHostGrant"] = json!({"roomId":id,"workspace":s.project,"id":uuid()});
    } else {
        target
            .as_object_mut()
            .ok_or("INVALID_STORE")?
            .shift_remove("nativeClassicHostGrant");
    }
    s.commit(next)?;
    s.project_watches.remove(id);
    Ok(json!({"alwaysHost":enabled}))
}

fn capabilities(s: &Studio, r: &Value, unavailable: &[&str], clis: &Clis) -> Vec<Value> {
    let run = &r["nativeRun"];
    let grant = rooms::host_access(r, &s.project) && s.edits;
    let manual = s.edits && rooms::access(r, &s.project, "fullAccess");
    let mut agents = Vec::new();
    for agent in workflow::enabled(r) {
        let active = rows(&run["steps"]).iter().find(|step| {
            run["status"] == "running" && step["agent"] == agent && step["status"] == "running"
        });
        let (full, shell) = active.map_or_else(
            || {
                (
                    grant,
                    s.edits && rooms::access(r, &s.project, "allowTestShell"),
                )
            },
            |st| workflow::step_access(r, st, &s.project, st["write"] == true),
        );
        let readonly = !s.edits || active.is_some_and(|st| st["write"] != true);
        let access = if active.is_none() && unavailable.contains(&agent.as_str()) {
            "unavailable"
        } else if readonly {
            "readOnly"
        } else if full {
            "host"
        } else {
            "workspace"
        };
        let mut detail = match access {
            "unavailable" => "설치와 로그인을 확인하세요.",
            "readOnly" => "지금은 파일 편집과 Mac에서 직접 실행을 사용할 수 없습니다.",
            "host" if agent=="anti" => "Quorum의 명령 도구로 Mac에서 직접 실행합니다. Antigravity 자체의 제한은 그대로입니다.",
            "host" => "이 세션의 로컬 작업에서 Mac 앱과 시스템 서비스에 접근할 수 있습니다.",
            _ if manual => "자동 작업은 프로젝트 안에서 실행합니다. /work로 직접 맡긴 작업은 전체 권한으로 실행합니다.",
            _ => "Mac에서 직접 실행하려면 별도 승인이 필요합니다. 기기와 화면 접근은 제한될 수 있습니다.",
        }.to_owned();
        if active.is_some() {
            detail.insert_str(0, "현재 단계 · ");
        } else if let Some(t) = rows(&r["tasks"]).iter().find(|t| {
            t["runId"] == run["id"]
                && t["agent"] == agent
                && t["status"] == "blocked"
                && t["blockedReason"] != "dependency"
        }) {
            if grant && workflow::can_retry_with_host(s, r, t) {
                detail.push_str(" 보류된 단계를 다시 시도하면 Mac에서 직접 실행합니다.");
            } else if grant {
                detail.push_str(" 보류된 단계는 항상 허용 대상에 포함되지 않습니다.");
            } else if t["nativeSession"]["write"] == true
                && t["nativeSession"]["fullAccess"] == false
            {
                detail.push_str(" 이 단계에 저장된 실행은 프로젝트 범위입니다.");
            }
        }
        let mut row = json!({"id":agent,"access":access,"detail":detail,"testShell":!readonly && access!="unavailable" && (shell || full)});
        clis.describe(&mut row, r, manual);
        agents.push(row);
    }
    agents
}

/// Servers that the user has chosen for the room reach explicit work only.
fn mcp_servers(chosen: bool, run: &Value) -> Value {
    if run["status"] == "running" && run["mcp"].is_string() {
        json!({"connected":true,"detail":"이번 실행에서 파일을 편집하는 에이전트에 연결합니다."})
    } else if chosen {
        json!({"connected":false,"detail":"명령 없이 보낸 요청에는 연결하지 않습니다. 필요하면 /work, /team으로 요청하거나 계획을 승인하세요."})
    } else {
        Value::Null
    }
}

pub(super) async fn route(c: &Call<'_>) -> Result<Value> {
    let shared = &c.entry.app;
    let (root, related, records) = {
        let mut s = shared.lock().map_err(|_| "STATE")?;
        let related = rooms::related_workspaces(room(&s, c.room)?, &s.project);
        if c.method == "POST" && c.body.get("alwaysHost").is_some() {
            return host_setting(&mut s, c.room, c.body);
        }
        if c.method == "POST" && c.body["watch"] == false {
            return watch::cancel(&mut s, c.room, &c.body["runId"]);
        }
        let records = s.file.parent().map(Path::to_owned);
        (s.project(), related, records)
    };
    let report = inspect(&root).await?;
    let clis = Clis::look(root.clone(), related, records, c.accounts).await;
    // A choice that has changed since is reported where it was made.
    let chosen = integrations::approved_mcp(c).is_ok_and(|choice| choice.is_some());
    let mut down = accounts::unavailable(c.accounts);
    for id in ["codex", "anti", "claude"] {
        if crate::agent::program(id)
            .and_then(crate::tools::locate)
            .is_err()
        {
            down.push(id);
        }
    }
    let mut s = shared.lock().map_err(|_| "STATE")?;
    if s.project != root {
        return Err("WRONG_PROJECT");
    }
    let r = room(&s, c.room)?;
    if c.method == "POST" {
        if c.body["watch"] != true
            || !c.body["runId"].is_string()
            || c.body["runId"] != r["nativeRun"]["id"]
        {
            return Err("STALE_RUN");
        }
        return watch::arm(shared, &mut s, c.room, &report);
    }
    let mut out = watch::status(&s, r, &report);
    out["workspace"] = json!(root);
    out["runId"] = r["nativeRun"]["id"].clone();
    out["alwaysHost"] = json!(rooms::host_access(r, &root) && s.edits);
    out["canSetHost"] = json!(can_set(&s, r));
    out["agents"] = json!(capabilities(&s, r, &down, &clis));
    out["mcp"] = mcp_servers(chosen, &r["nativeRun"]);
    let mut checks = report.checks;
    checks.extend(clis.checks(&workflow::enabled(r)));
    out["checks"] = Value::Array(checks);
    Ok(out)
}

// Do not copy user-controlled paths, titles, or instructions from project
// manifests into the system prompt. An advisory finding is never a gate.
pub(crate) async fn before_work(project: &Path) -> Result<Value> {
    let report = inspect(project).await?;
    let kinds: Vec<_> = report
        .checks
        .iter()
        .filter(|c| c["status"] != "pass")
        .filter_map(|c| c["kind"].as_str())
        .collect();
    Ok(
        json!({"blocked":report.blocked(),"git":kinds.contains(&"git"),"unity":kinds.contains(&"unity")}),
    )
}

pub(crate) fn guidance(prompt: &mut String, hints: &Value) {
    if hints["git"] == true {
        prompt.push_str("\n호스트에서 이 폴더의 Git HEAD를 확인하지 못했습니다. 커밋이 필요한 단계에서만 확인하고 임의로 Git을 초기화하지 마세요.");
    }
    if hints["unity"] == true {
        prompt.push_str("\nUnity 빌드 설정에서 씬이나 메타 파일을 확인하지 못했습니다. 실제 빌드 스크립트가 어떤 씬을 선택하는지 대조하고, 원본을 대체하지 마세요. 무관한 작업은 계속하세요.");
    }
}
