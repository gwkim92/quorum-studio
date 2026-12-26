//! Browser projections for the legacy workspace UI. Keep the imported records
//! intact on disk. Neither a snapshot nor a browser field grants project access.
use super::{Call, media, projects, workflow};
use crate::{
    Result,
    projects::Projects,
    source::{contains_key, hide_credentials},
    studio::{Studio, admission::Obstacle, kept, message, now, preference, uuid},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Component, Path, PathBuf},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
mod briefs;
mod context;
mod progress;
mod projection;
mod seen;
mod transcript;
mod uncommitted;
pub(crate) use crate::source::contains_credential;
pub(crate) use context::project_context;
pub(super) use context::references;
use projection::current_view;
pub(in crate::studio) use transcript::Cache as TranscriptCache;
use transcript::MessageInfo;
pub(super) use transcript::{Encoded, Frame};
pub(in crate::studio) use uncommitted::Uncommitted;

const AGENTS: [&str; 3] = ["anti", "claude", "codex"];
const LOCAL_PERMISSIONS: [&str; 3] = ["allowTestShell", "fullAccess", "computerUse"];
const CLI_PERMISSIONS: [&str; 2] = ["allowTestShell", "fullAccess"];
const INVALID: &str = "INVALID_INPUT";
/// What the page calls finished work that no check has confirmed: the short
/// word of `unverified` in public/run-state.js. Records keep it as text; the
/// ones from before it was renamed say UNCHECKED_BEFORE.
const UNCHECKED: &str = "검증 안 됨";
const UNCHECKED_BEFORE: &str = "미확인";

// Only the host's initial, empty general workspace calls this. No opening or
// listing operation should seed a room or rewrite an imported conversation.
pub(crate) fn seed_demo() -> Value {
    let at = now();
    json!({
        "id":"demo","name":"협업 예시","workspace":"","demo":true,"createdAt":at,
        "sessions":{},"run":null,"history":[],
        "messages":[
            message("user","카드 이동 기능을 배포하기 전에 셋이 한 번 점검해 줘. 어디부터 볼까?"),
            message("anti","드래그로 옮긴 카드가 새로고침 뒤에도 같은 열에 남는지 확인하겠습니다. 키보드로 옮길 때도 같은 동작을 기대할 수 있어야 해요."),
            message("claude","안티 의견에 동의해요. 이동 요청이 실패했을 때 카드 위치를 되돌리고, 사용자에게 다시 시도할 방법을 보여 주는지도 함께 보겠습니다."),
            message("codex","저는 카드 이동을 저장하는 코드와 테스트를 확인할게요. 안티가 찾은 재현 조건을 받으면 실패 상황을 테스트에도 추가하겠습니다.")
        ],
        "tasks":[
            {"id":"demo-flow","title":"카드 이동 흐름 확인","agent":"anti","status":"done","createdAt":at,
                "instruction":"이동 후 새로고침과 키보드 동작을 확인하는 예시",
                "messages":[message("anti","예시 결과입니다. 카드 이동 후 새로고침과 키보드 이동을 검증 항목으로 정리했습니다.")]},
            {"id":"demo-tests","title":"실패 상황 테스트 검토","agent":"codex","status":"done","createdAt":at,
                "instruction":"이동 저장과 실패 복구 테스트를 정리하는 예시",
                "messages":[message("codex","예시 결과입니다. 저장 실패 시 원래 위치로 돌아오는지 확인하는 테스트가 필요합니다.")]}
        ]
    })
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn room<'a>(s: &'a Studio, id: &str) -> Result<&'a Value> {
    rows(&s.data["rooms"])
        .iter()
        .find(|r| r["id"] == id)
        .ok_or("ROOM_NOT_FOUND")
}

fn workspace<'a>(s: &'a Studio, r: &Value) -> &'a str {
    if r["demo"] == true || r["workspace"] == "" {
        ""
    } else {
        s.project.to_str().unwrap_or_default()
    }
}

pub(crate) fn verification(r: &Value) -> &str {
    if r["demo"] == true || r["workspace"] == "" {
        return "";
    }
    r["nativeClassicVerify"]
        .as_str()
        .filter(|command| {
            !command.is_empty()
                && r["verifyCommand"] == *command
                && workflow::verification_command(command)
        })
        .unwrap_or_default()
}

pub(crate) fn parallel(r: &Value) -> bool {
    r["demo"] != true
        && r["workspace"] != ""
        && r["nativeClassicParallel"] == true
        && r["parallelWorktrees"] == true
}

const MAX_RELATED_WORKSPACES: usize = 32;
const MAX_SIBLING_REPOS: usize = 100;
const GENERIC_HOME_DIRS: [&str; 9] = [
    "Applications",
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
    "Public",
];
const SENSITIVE_HOME_DIRS: [&str; 10] = [
    ".ssh", ".aws", ".gnupg", ".kube", ".config", ".docker", ".npm", ".cargo", ".rustup", "Library",
];

fn has_hidden_or_sensitive_component(path: &Path, home: &Path, check_all_hidden: bool) -> bool {
    let Ok(rel) = path.strip_prefix(home) else {
        return true;
    };
    rel.components().any(|comp| match comp {
        Component::Normal(part) => {
            let Some(name) = part.to_str() else {
                return true;
            };
            if SENSITIVE_HOME_DIRS.contains(&name)
                || name.starts_with(".quorum")
                || name.starts_with(".hablyu")
            {
                return true;
            }
            check_all_hidden && name.starts_with('.')
        }
        _ => true,
    })
}

pub(crate) fn discover_sibling_repos_under(project: &Path, home: &Path) -> Vec<PathBuf> {
    let Ok(home_canon) = home.canonicalize() else {
        return Vec::new();
    };
    let Ok(primary) = project.canonicalize() else {
        return Vec::new();
    };
    let Some(parent) = primary.parent() else {
        return Vec::new();
    };
    if !parent.starts_with(&home_canon) || parent == home_canon {
        return Vec::new();
    }
    if let Ok(rel_parent) = parent.strip_prefix(&home_canon) {
        let mut comps = rel_parent.components();
        if let (Some(Component::Normal(first)), None) = (comps.next(), comps.next()) {
            if first
                .to_str()
                .is_some_and(|n| GENERIC_HOME_DIRS.contains(&n))
            {
                return Vec::new();
            }
        }
    }
    if has_hidden_or_sensitive_component(parent, &home_canon, true) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let Ok(canon) = path.canonicalize() else {
            continue;
        };
        if canon == primary || !canon.starts_with(parent) {
            continue;
        }
        if canon.join(".git").exists() {
            found.push(canon);
        }
    }
    found.sort_by_cached_key(|p| p.to_string_lossy().to_ascii_lowercase());
    found.truncate(MAX_SIBLING_REPOS);
    found
}

pub(crate) fn discover_sibling_repos(project: &Path) -> Vec<PathBuf> {
    let Ok(home) = crate::tools::home() else {
        return Vec::new();
    };
    discover_sibling_repos_under(project, &home)
}

// A local settings preview only. Tool calls resolve their own scope at use time.
async fn sibling_repos(c: &Call<'_>) -> Result<Value> {
    let snapshot = || {
        let s = c.entry.app.lock().map_err(|_| "STATE")?;
        let r = room(&s, c.room)?;
        if !local_project(&s, r) {
            return Err("FORBIDDEN");
        }
        Ok((
            s.project(),
            fields(r, "id nativeClassicRelated"),
            allows_siblings(r, &s.project),
        ))
    };
    let state = snapshot()?;
    let (root, record, allowed) = state.clone();
    let preview = super::project_read(move || {
        require_project(&root)?;
        let home = crate::tools::home()?;
        let siblings = discover_sibling_repos_under(&root, &home);
        let mut effective = explicit_related_workspaces(&record, &root, &home);
        if allowed {
            include_siblings(&mut effective, &siblings);
        }
        let detected: Vec<Value> = siblings
            .iter()
            .filter_map(|p| Some(json!({"name":p.file_name()?.to_str()?, "path":p.to_str()?})))
            .collect();
        Ok(json!({"workspace":root, "detectedSiblingRepos":detected,
            "effectiveRelatedWorkspaces":effective}))
    })
    .await?;
    if snapshot()? != state {
        return Err("WRONG_PROJECT");
    }
    Ok(preview)
}

pub(crate) fn validate_related_workspace_with_home(
    raw: &str,
    primary: &Path,
    home: &Path,
) -> Result<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2500 || trimmed.chars().any(char::is_control) {
        return Err(INVALID);
    }
    let candidate = match trimmed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(trimmed),
    };
    if !candidate.is_absolute()
        || candidate
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(INVALID);
    }
    let Ok(home_canon) = home.canonicalize() else {
        return Err("WRONG_PROJECT");
    };
    let Ok(primary_canon) = primary.canonicalize() else {
        return Err("WRONG_PROJECT");
    };
    let Ok(cand_canon) = candidate.canonicalize() else {
        return Err(INVALID);
    };
    if !cand_canon.is_dir()
        || !cand_canon.starts_with(&home_canon)
        || cand_canon == home_canon
        || cand_canon == primary_canon
        || primary_canon.starts_with(&cand_canon)
        || cand_canon.starts_with(&primary_canon)
        || has_hidden_or_sensitive_component(&cand_canon, &home_canon, false)
    {
        return Err(INVALID);
    }
    Ok(cand_canon)
}

pub(crate) fn validate_related_workspace(raw: &str, primary: &Path) -> Result<PathBuf> {
    let home = crate::tools::home()?;
    validate_related_workspace_with_home(raw, primary, &home)
}

fn explicit_related_workspaces(r: &Value, project: &Path, home: &Path) -> Vec<PathBuf> {
    let bound = &r["nativeClassicRelated"];
    let valid_binding = r["id"]
        .as_str()
        .is_some_and(|id| !id.is_empty() && bound["roomId"] == id)
        && project
            .to_str()
            .is_some_and(|path| bound["workspace"] == path);
    if !valid_binding {
        return Vec::new();
    }
    let mut out = Vec::new();
    for item in rows(&bound["paths"]) {
        if let Some(raw) = item.as_str() {
            if let Ok(path) = validate_related_workspace_with_home(raw, project, home) {
                // Saved paths are already canonical. Do not transfer a grant if
                // the directory or an ancestor was replaced by a symlink.
                if path.to_str() == Some(raw) && !out.contains(&path) {
                    out.push(path);
                }
            }
        }
    }
    out.truncate(MAX_RELATED_WORKSPACES);
    out
}

fn related_workspaces_with_home(r: &Value, project: &Path, home: &Path) -> Vec<PathBuf> {
    if r["demo"] == true
        || r["nativeRun"]["remote"] == true
        || !project.is_absolute()
        || r["workspace"].as_str() != project.to_str()
    {
        return Vec::new();
    }
    let mut paths = explicit_related_workspaces(r, project, home);
    if allows_siblings(r, project) {
        include_siblings(&mut paths, &discover_sibling_repos_under(project, home));
    }
    paths
}

fn allows_siblings(r: &Value, project: &Path) -> bool {
    match r["nativeClassicRelated"]
        .get("allowSiblingRepos")
        .and_then(Value::as_bool)
        .filter(|_| {
            r["id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && r["nativeClassicRelated"]["roomId"] == id)
                && project
                    .to_str()
                    .is_some_and(|path| r["nativeClassicRelated"]["workspace"] == path)
        }) {
        Some(v) => v,
        None => access(r, project, "fullAccess"),
    }
}

fn include_siblings(paths: &mut Vec<PathBuf>, siblings: &[PathBuf]) {
    for sib in siblings {
        if !paths.contains(sib) {
            paths.push(sib.clone());
        }
    }
    paths.truncate(MAX_SIBLING_REPOS);
}

pub(crate) fn format_related_workspaces(paths: &[PathBuf]) -> String {
    let mut by_parent: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut standalone = Vec::new();
    for path in paths {
        if let (Some(parent), Some(name)) = (
            path.parent().and_then(Path::to_str),
            path.file_name().and_then(|s| s.to_str()),
        ) {
            by_parent
                .entry(parent.to_owned())
                .or_default()
                .push(name.to_owned());
        } else {
            standalone.push(path.display().to_string());
        }
    }
    let mut parts = Vec::new();
    for (parent, names) in by_parent {
        if names.len() >= 3 {
            parts.push(format!("{parent}/{{{}}}", names.join(", ")));
        } else {
            for name in names {
                parts.push(format!("{parent}/{name}"));
            }
        }
    }
    parts.extend(standalone);
    parts.join(", ")
}

pub(crate) fn related_workspaces(r: &Value, project: &Path) -> Vec<PathBuf> {
    let Ok(home) = crate::tools::home() else {
        return Vec::new();
    };
    related_workspaces_with_home(r, project, &home)
}

// Only the authenticated local settings route can mint an access record.
// The caller additionally checks the current project edit grant, sharing,
// and which kind of run is being requested.
pub(crate) fn access(r: &Value, project: &Path, key: &str) -> bool {
    let grant = &r["nativeClassicAccess"];
    // The first native grant format had only the two CLI switches. It can
    // never authorize a browser session. New approvals also bind the room.
    let bound = r["id"]
        .as_str()
        .is_some_and(|id| !id.is_empty() && grant["roomId"] == id);
    let prior_cli = grant.get("roomId").is_none() && grant.get("computerUse").is_none();
    LOCAL_PERMISSIONS.contains(&key)
        && (bound || prior_cli)
        && (key != "computerUse" || (cfg!(target_os = "macos") && bound))
        && project.is_absolute()
        && project
            .to_str()
            .is_some_and(|path| r["workspace"] == path && grant["workspace"] == path)
        && r["demo"] != true
        && r["nativeRun"]["remote"] != true
        && CLI_PERMISSIONS.iter().all(|k| grant[*k].is_boolean())
        && grant[key] == true
}

// Separate from fullAccess and from any provider-specific credentials. Only the
// local preflight confirmation can create this binding. Import strips nativeClassic*.
pub(crate) fn host_access(r: &Value, project: &Path) -> bool {
    let grant = &r["nativeClassicHostGrant"];
    project.is_absolute()
        && r["demo"] != true
        && project
            .to_str()
            .is_some_and(|p| r["workspace"] == p && grant["workspace"] == p)
        && r["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty() && grant["roomId"] == id)
        && grant["id"]
            .as_str()
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

fn local_workspace(s: &Studio, r: &Value) -> bool {
    r["demo"] != true
        && !s.remote_room(r)
        && s.project.is_absolute()
        && s.project
            .to_str()
            .is_some_and(|path| r["workspace"] == path)
}

fn local_project(s: &Studio, r: &Value) -> bool {
    s.edits && local_workspace(s, r)
}

// Each period of consent has its own ID. The runner binds the pending turn
// to this ID, so turning the option back on cannot revive an earlier retry.
// The caller checks live sharing as well as the run's own eligibility.
pub(crate) fn auto_resume(r: &Value, project: &Path) -> bool {
    let marker = &r["nativeClassicResume"];
    project.is_absolute()
        && project
            .to_str()
            .is_some_and(|path| r["workspace"] == path && marker["workspace"] == path)
        && r["demo"] != true
        && r["nativeRun"]["remote"] != true
        && r["id"]
            .as_str()
            .is_some_and(|id| !id.is_empty() && marker["roomId"] == id)
        && marker["id"]
            .as_str()
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

fn coordinator(r: &Value) -> &str {
    let agent = preference(r);
    if AGENTS.contains(&agent) {
        agent
    } else {
        "codex"
    }
}

pub(super) fn visible(v: &Value) -> bool {
    v["hidden"] != true && v["internal"] != true && v["private"] != true && v["author"] != "mail"
}

// Nested records such as histories, plans and activity cards may contain
// bookkeeping of their own. They must never re-introduce a session capability.
fn public_value(v: &Value) -> Value {
    match v {
        Value::Array(a) => {
            Value::Array(a.iter().filter(|v| visible(v)).map(public_value).collect())
        }
        Value::Object(o) => Value::Object(
            o.iter()
                .filter(|(k, v)| {
                    // A number only says how many files are not shown.
                    if *k == "hidden" && v.is_number() {
                        return true;
                    }
                    !k.starts_with("native")
                        && !matches!(
                            k.as_str(),
                            "session"
                                | "sessionId"
                                | "sessions"
                                | "previousSessions"
                                | "accountSessions"
                                | "token"
                                | "accessToken"
                                | "refreshToken"
                                | "secret"
                                | "apiKey"
                                | "authorization"
                                | "env"
                                | "raw"
                                | "internal"
                                | "hidden"
                                | "private"
                                | "profiles"
                                | "mail"
                                | "followup"
                                | "messages"
                        )
                        && visible(v)
                })
                .map(|(k, v)| (k.clone(), public_value(v)))
                .collect(),
        ),
        _ => v.clone(),
    }
}

/// The named fields of this record. A field that is not named stays private.
pub(super) fn fields(v: &Value, keys: &str) -> Value {
    let mut output = json!({});
    for key in keys.split_ascii_whitespace() {
        if let Some(value) = v.get(key).filter(|item| visible(item)) {
            output[key] = public_value(value);
        }
    }
    output
}

fn archived_run(record: &Value) -> Value {
    if !record.is_object() || !visible(record) {
        return Value::Null;
    }
    let mut out = fields(
        record,
        "id mode phase stage startedAt endedAt status taskIds taskResults workflowId planId preset mailId mailCall request requestedMode autoReason lastErrorClass awaitingReply error blockedReason blockedNeed routing contexts agents progress changes checkpoint resumePoint computerUse quality verification worktree models coordinator steeringCount projectRevision followupId inputRuns outputPolicy action write copy lineageId outcome",
    );
    if let Some(progress) = workflow::metrics::safe(&record["reviewProgress"]) {
        out["reviewProgress"] = progress;
    }
    // The folder of a result that the user gave up was cleared out.
    if out["copy"] == "discarded" {
        out.as_object_mut().unwrap().shift_remove("worktree");
    }
    workflow::project_failure(&mut out);
    // Old hosts persisted a failed or queued indicator for the blocked
    // provider. A later verifier may be queued under the same provider.
    if out["status"] == "blocked" {
        for task in rows(&record["taskResults"]).iter().filter(|task| {
            visible(task) && task["status"] == "blocked" && task["blockedReason"] != "dependency"
        }) {
            let Some(agent) = task["agent"].as_str() else {
                continue;
            };
            if matches!(
                out["progress"][agent]["kind"].as_str(),
                Some("failed" | "queued")
            ) {
                out["progress"][agent]["kind"] = json!("blocked");
                out["progress"][agent]["label"] = json!("보류");
                out["progress"][agent]["taskId"] =
                    json!(task["taskId"].as_str().or(task["id"].as_str()));
                if out["agents"].is_object() {
                    out["agents"][agent] = json!("보류");
                }
            }
        }
    }
    // A legacy flag has no running provider or pending permission after a move.
    if matches!(out["status"].as_str(), Some("running" | "stopping")) {
        out["status"] = json!("stopped");
        out["mcpPermissions"] = json!([]);
        out["awaitingReply"] = json!(false);
    }
    if out["changes"]["kind"] == "git" {
        let files = rows(&out["changes"]["files"])
            .iter()
            .filter(|f| f["path"].is_string())
            .cloned()
            .collect();
        out["changes"]["files"] = Value::Array(files);
    }
    if out["resumePoint"].is_object() {
        for key in ["completed", "files"] {
            if !out["resumePoint"][key].is_array() {
                out["resumePoint"][key] = json!([]);
            }
        }
    } else {
        out.as_object_mut().unwrap().shift_remove("resumePoint");
    }
    if !out["quality"]["files"].as_array().is_some_and(|files| {
        files.iter().all(|file| {
            file["path"].is_string()
                && (file["sha256"].is_string()
                    || file["error"].as_str().is_some_and(|v| !v.is_empty()))
        })
    }) {
        out.as_object_mut().unwrap().shift_remove("quality");
    }
    if let Some(groups) = out.get_mut("routing").and_then(Value::as_object_mut) {
        groups.retain(|_, list| {
            list.as_array()
                .is_some_and(|list| list.iter().all(Value::is_object))
        });
    } else {
        out.as_object_mut().unwrap().shift_remove("routing");
    }
    out
}

pub(crate) fn run(r: &Value) -> Value {
    let native = &r["nativeRun"];
    if native["classic"] == true {
        return workflow::run(r);
    }
    if native["id"].is_string() {
        let mut out = fields(
            native,
            "id mode stage startedAt endedAt taskIds workflowId mailId mailCall",
        );
        out["status"] = match native["status"].as_str() {
            Some("failed") => json!("error"),
            _ => native["status"].clone(),
        };
        out["request"] = json!(native["text"].as_str().unwrap_or_default());
        out["mode"] = json!(
            native["mode"]
                .as_str()
                .unwrap_or(if native["automatic"] == true {
                    "auto"
                } else {
                    "work"
                })
        );
        if let Some(path) = workflow::own_copy(native) {
            out["worktree"] = json!(path);
        }
        return out;
    }
    let (imported, history) = (&r["run"], rows(&r["history"]));
    // The Node host keeps an ended run here and as the last record.
    let known = history.iter().position(|h| h["id"] == imported["id"]);
    if known.is_some_and(|at| at + 1 < history.len()) {
        // Native runs came after it, even if none of them is current now.
        return Value::Null;
    }
    archived_run(imported)
}

/// A plan waits and the page shows it.
pub(super) fn pending_plan(r: &Value) -> bool {
    let plan = &r["plan"];
    let tasks = rows(&plan["tasks"]);
    visible(plan)
        && plan["status"] == "pending"
        && plan["id"].is_string()
        && !tasks.is_empty()
        && tasks.iter().all(|t| {
            visible(t)
                && t["id"].is_string()
                && t["agent"].as_str().is_some_and(|a| AGENTS.contains(&a))
        })
}

fn attention(r: &Value, current: &Value) -> (Option<&'static str>, usize) {
    let status = current["status"].as_str();
    if matches!(status, Some("running" | "stopping")) {
        return (
            (!rows(&current["mcpPermissions"]).is_empty()).then_some("approval"),
            0,
        );
    }
    if current["awaitingReply"] == true {
        return (Some("reply"), 0);
    }
    let state = current["outcome"]["state"].as_str();
    if matches!(status, Some("stopped"))
        || state == Some("accepted")
        || r["acknowledgedFailureRunId"] == current["id"].as_str().unwrap_or("legacy")
    {
        return (None, 0);
    }
    if matches!(state, Some("unverified" | "needs_fix" | "merge_pending")) && !quiet(current) {
        return (Some("review"), 0);
    }
    if status == Some("blocked") || state == Some("blocked") {
        let held = rows(&current["taskResults"])
            .iter()
            .filter(|t| t["status"] == "blocked" && t["blockedReason"] != "dependency")
            .count();
        return (Some("blocked"), held);
    }
    let mut held = 0;
    let mut review = false;
    let mut only_review = true;
    let mut all_done = true;
    let mut count = 0;
    for t in rows(&r["tasks"]).iter().filter(|t| {
        visible(t)
            && t["recoveredByHandoff"] != true
            && (current.is_null() || rows(&current["taskIds"]).contains(&t["id"]))
    }) {
        count += 1;
        all_done &= t["status"] == "done";
        match t["status"].as_str() {
            Some("error" | "failed") => return (Some("failed"), 0),
            Some("blocked") => {
                held += 1;
                review = true;
            }
            Some("unverified") => review = true,
            Some("done") => {}
            _ => only_review = false,
        }
    }
    if status == Some("error") {
        return (Some("failed"), 0);
    }
    if status == Some("partial") {
        let quota_done = current["lastErrorClass"] == "usage_limit"
            && ((count > 0 && all_done)
                || (count == 0
                    && current["mode"] == "discuss"
                    && rows(&r["messages"]).iter().any(|m| {
                        visible(m)
                            && m["runId"] == current["id"]
                            && m["error"] != true
                            && m["opinion"] != true
                            && m["relayed"] != true
                            && m["author"] != "user"
                            && m["author"] != "system"
                            && m["text"]
                                .as_str()
                                .is_some_and(|text| !text.trim().is_empty())
                    })));
        if !(review && only_review || quota_done || current["stage"] == "완료 · 일부 확인 필요")
        {
            return (Some("failed"), 0);
        }
        review = true;
    }
    (review.then_some("review"), held)
}

/// The state of this result keeps its word, and nobody has to look at it.
fn quiet(run: &Value) -> bool {
    run["outcome"]["quiet"] == true
}

// An older record has no outcome. It gets the word that the screen reads from
// it when the room is open.
fn ended_state(run: &Value) -> Option<&str> {
    let proof = &run["verification"];
    run["outcome"]["state"]
        .as_str()
        .or(match run["status"].as_str()? {
            "error" => Some("failed"),
            "partial" => Some("needs_fix"),
            "done" if proof["status"] == "not_run" => Some("unverified"),
            "done" if proof["ok"] == false || run["quality"]["ok"] == false => Some("needs_fix"),
            "stopped" if run["error"] == "INTERRUPTED" => Some("interrupted"),
            "stopped" if run["error"] == "RESTORED" => Some("reverted"),
            known @ ("done" | "stopped" | "blocked") => Some(known),
            _ => None,
        })
}

// One word for the room list. A later answer does not hide work that still
// needs the user, and opening the room does not change what happened in it.
fn state(r: &Value, current: &Value, open: &Value) -> String {
    // A session from a file has its latest run in the history only. One that
    // the user set aside or threw away needs nobody.
    let record = rows(&r["history"])
        .last()
        .filter(|h| current.is_null() && open.is_null() && !h["copy"].is_string());
    let last = record.map(archived_run).unwrap_or_default();
    state_of(r, current, if record.is_some() { &last } else { open }).to_owned()
}

fn state_of<'a>(r: &Value, current: &'a Value, open: &'a Value) -> &'a str {
    match current["status"].as_str() {
        Some("stopping") => return "stopping",
        Some("running") if !rows(&current["mcpPermissions"]).is_empty() => return "approval",
        Some("running") if current["stage"] == "queued" => return "queued",
        Some("running") => return "running",
        _ if current["awaitingReply"] == true => return "reply",
        _ if pending_plan(r) => return "plan",
        _ => {}
    }
    let own = ended_state(current);
    own.filter(|state| workflow::needs_user(state))
        .or_else(|| ended_state(open))
        .or(own)
        .unwrap_or("idle")
}

/// The result of the run that made the list call this session failed, if only
/// a usage limit stopped it. The page then says so instead, and once the limit
/// has ended (`resetAt`), that the work can go on.
fn limit<'a>(current: &'a Value, open: &'a Value, state: &str) -> Option<&'a Value> {
    let failed = [current, open]
        .into_iter()
        .find(|run| ended_state(run).is_some_and(workflow::needs_user))
        .filter(|_| state == "failed")?;
    Some(&failed["outcome"]).filter(|outcome| outcome["cause"] == "quota")
}

/// When the user last asked for something here. What starts by itself, a note
/// into a running run and everything that agents write do not count, so a list
/// in this order only moves a session that the user has just used.
fn requested_at(r: &Value) -> &str {
    let asked = |m: &&Value| {
        visible(m)
            && m["author"] == "user"
            && m["relayed"] != true
            && m["steering"] != true
            && m["automationId"].is_null()
            && m["followupId"].is_null()
    };
    // What was asked in the window of one task is only written there.
    let tasks = rows(&r["tasks"]).iter().filter(|t| visible(t));
    std::iter::once(r)
        .chain(tasks)
        .filter_map(|owner| rows(&owner["messages"]).iter().rev().find(asked))
        .filter_map(|m| m["at"].as_str())
        .max()
        .or(r["createdAt"].as_str())
        .unwrap_or_default()
}

/// The user took the unfinished work of this session off the list of what to
/// look at, or it never was one. Work that is still open and the latest run
/// count each by itself. Without a run that is still here there is nothing left
/// to decide.
fn settled(r: &Value, current: &Value, open: &Value, state: &str) -> bool {
    let needs = |run: &Value| ended_state(run).is_some_and(workflow::needs_user) && !quiet(run);
    let left = |run: &Value| run["id"].as_str().unwrap_or("legacy").to_owned();
    workflow::needs_user(state)
        && (!needs(current) || r["acknowledgedFailureRunId"] == left(current))
        && (open.is_null()
            || quiet(open)
            || ["acknowledgedFailureRunId", "acknowledgedOpenRunId"]
                .iter()
                .any(|key| r[*key] == open["id"]))
}

/// What the page gets after the user took a result off the list or put it back.
/// `canUndo` tells it that this host can put the result back.
fn acknowledged(s: &Studio, id: &str) -> Result<Value> {
    Ok(json!({"room":view(s, id)?,"summary":summary(s, room(s, id)?),"canUndo":true}))
}

pub(super) fn summary(s: &Studio, r: &Value) -> Value {
    let path = workspace(s, r);
    let mut current = run(r);
    s.tool_access.project(r, &mut current);
    let waiting = s.waiting_for(r);
    let (attention, held) = attention(r, &current);
    let open = workflow::open_run(s, r);
    // Only a run that is still here can be named as seen.
    let seen = current.is_null() && open.is_null() || seen::is_seen(r, &current);
    let last = rows(&r["messages"]).iter().rev().find(|m| visible(m));
    let at = current["endedAt"]
        .as_str()
        .or(current["startedAt"].as_str())
        .or_else(|| last?["at"].as_str())
        .or(r["createdAt"].as_str())
        .unwrap_or_default();
    let name = if path.is_empty() {
        ""
    } else {
        s.data["nativePreferences"]["projectName"]
            .as_str()
            .filter(|n| !n.is_empty())
            .or(s.data["projects"][path]["name"].as_str())
            .unwrap_or_default()
    };
    let state = state(r, &current, &open);
    let settled = settled(r, &current, &open, &state);
    let limit = limit(&current, &open, &state).map(|outcome| outcome["resetAt"].clone());
    let mut out = json!({"id":r["id"],"name":r["name"],"workspace":path,"demo":r["demo"]==true,
        "mail":media::summary(&s.data,r),"coordinator":coordinator(r),"status":current["status"].as_str(),
        "pendingPlan":pending_plan(r),"attention":attention,"state":state,"seen":seen,"settled":settled,
        "createdAt":r["createdAt"].as_str(),"updatedAt":at,"requestedAt":requested_at(r),"ghAccount":r["ghAccount"].as_str().unwrap_or_default(),"projectName":name});
    let told = [&current, &open]
        .into_iter()
        .find(|run| ended_state(run).is_some_and(workflow::needs_user));
    if settled && told.is_some_and(quiet) {
        out["quiet"] = json!(true);
    }
    if open.is_object() {
        out["openRun"] = open;
    }
    if let Some(end) = limit {
        out["limited"] = json!(true);
        if end.is_string() {
            out["resetAt"] = end;
        }
    }
    if held > 0 {
        out["held"] = json!(held);
    }
    if let Some(other) = waiting {
        out["waitingFor"] = other;
    }
    if let Some(problem) = s.folder_problem().filter(|_| !path.is_empty()) {
        out["projectStatus"] = json!("missing");
        out["projectProblem"] = json!({"reason":problem.key(),"text":problem.text()});
    }
    if let Some(progress) = progress::of(r, &current) {
        out["progress"] = progress;
    } else if let Some(count) = s.uncommitted.count(r) {
        out["uncommitted"] = json!(count);
    }
    out
}

pub(super) fn list(p: &Projects) -> Result<Value> {
    let mut summaries = Vec::new();
    for entry in p.entries()? {
        let mut s = entry.app.lock().map_err(|_| "STATE")?;
        uncommitted::watch(&mut s, &entry);
        summaries.extend(rows(&s.data["rooms"]).iter().map(|r| summary(&s, r)));
    }
    summaries.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
    Ok(Value::Array(summaries))
}

fn messages(id: &str, r: &Value, owner: &Value) -> Value {
    let mut seen = HashSet::new();
    let items = rows(&owner["messages"]).iter().filter(|m| visible(m)).enumerate().map(|(index,m)| {
        let mut out = fields(m, "id author deviceName text at runId retryOf taskId taskStatus taskTitle agent model context usage error failure pending relayed steering coordinator opinion role questions questionOptions answer citations attachments blockedReason blockedNeed reviewPassed mode stepId automationId commandGate interrupted reviewedBy agentPlan vote quorum links mentions thinkingDurationMs elapsedMs durationMs");
        if !out["id"].as_str().is_some_and(|v| !v.is_empty() && seen.insert(v.to_owned())) {
            let mut generated = format!("legacy-{}-{index}", owner["id"].as_str().unwrap_or(id));
            while !seen.insert(generated.clone()) { generated.push('-'); }
            out["id"] = json!(generated);
        }
        match out["author"].as_str() {
            Some("user" | "system" | "codex" | "claude" | "anti") => {},
            Some("agy") => out["author"] = json!("anti"),
            _ => out["author"] = json!("system"),
        }
        // The native runner streams from Studio.active only. A persisted
        // pending row is an interrupted legacy turn, not a live stream.
        if out["pending"] == true {
            out["pending"] = json!(false);
            out["interrupted"] = json!(true);
        }
        if let Some(kind) = workflow::message_kind(&out) {
            out["failure"]["kind"] = json!(kind);
        }
        if m["computerUse"] == true { out["computerUse"] = json!(true); }
        workflow::show_questions(&mut out);
        if let Some(state) = workflow::steering_state(r, m) {
            out["steeringState"] = json!(state);
            out["steeredTo"] = m["steeredTo"].clone();
        }
        if (out["opinion"] == true || out["coordinator"] == true) && m["nativeBatch"].is_string() {
            out["lineageId"] = m["nativeBatch"].clone();
        }
        if !out["runId"].is_string() && m["nativeBatch"].is_string() && m["nativeBatch"] == r["nativeRun"]["batch"] {
            out["runId"] = r["nativeRun"]["id"].clone();
            out["stepId"] = m["nativeStep"].clone();
        }
        if !out["runId"].is_string() && m["nativeBatch"].is_string() {
            out["runId"] = m["nativeBatch"].clone();
        }
        if let Some(usage) = crate::agent::project_usage(&m["nativeUsage"]) {
            if let Some(model) = usage["model"].as_str() {
                out["model"] = json!({"id":model,"basis":"reported"});
            }
            if let Some(limit) = usage["contextWindow"].as_u64() {
                out["context"] = json!({"limit":limit,"used":usage["contextUsed"],"scope":"window"});
            }
            out["usage"] = usage;
        }
        if let Some(passed) = m["nativeReview"].as_bool() { out["reviewPassed"] = json!(passed); }
        if let Some(text) = workflow::stored_report(m) { out["text"] = json!(text); }
        if m["trace"].is_array() {
            out["trace"] = Value::Array(rows(&m["trace"]).iter().filter(|v| visible(v))
                .map(|entry| fields(entry,"label detail kind at")).collect());
        }
        out["nativeMedia"] = m["nativeMedia"].clone();
        out["mediaMissing"] = json!(m["mediaMissing"] == true);
        media::project_message(id, &mut out);
        out.as_object_mut().unwrap().shift_remove("nativeMedia");
        out
    }).collect();
    Value::Array(items)
}

fn latest_task_output<'a>(owner: &'a Value, author: &str) -> Option<&'a Value> {
    rows(&owner["messages"])
        .iter()
        .rev()
        .find(|m| m["author"] == author && m["usage"].is_object())
}

fn journal(s: &Studio, r: &Value) -> Vec<Value> {
    let path = workspace(s, r);
    if path.is_empty() || r["autoSessionMemory"] == false {
        return vec![];
    }
    let mut items: Vec<_> = rows(&s.data["rooms"])
        .iter()
        .filter(|src| {
            src["workspace"] == path && src["demo"] != true && src["autoSessionMemory"] != false
        })
        .flat_map(|src| rows(&src["projectJournal"]))
        .filter(|row| {
            visible(row)
                && row["workspace"] == path
                && row["title"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty() && !contains_credential(s))
                && row["detail"]
                    .as_str()
                    .is_none_or(|s| !contains_credential(s))
        })
        .collect();
    items.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|row| {
            seen.insert((
                row["kind"].as_str(),
                row["title"].as_str(),
                row["detail"].as_str(),
            ))
        })
        .take(30)
        .map(|row| fields(row, "kind title detail at count"))
        .collect()
}

pub(in crate::studio) fn view(s: &Studio, id: &str) -> Result<Value> {
    let r = room(s, id)?;
    let mut data = messages(id, r, r);
    let mut out = current_view(s, id, r, &MessageInfo::from_rows(&data));
    data.as_array_mut()
        .unwrap()
        .append(out["messages"].as_array_mut().unwrap());
    out["messages"] = data;
    Ok(out)
}

fn text(v: &Value, max: usize) -> Result<&str> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.contains('\0') && s.encode_utf16().count() <= max)
        .ok_or(INVALID)
}

fn outputs(v: &Value) -> Result<Value> {
    let paths: Vec<&str> = if let Some(lines) = v.as_str() {
        lines
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        v.as_array()
            .ok_or(INVALID)?
            .iter()
            .map(|p| p.as_str().ok_or(INVALID))
            .collect::<Result<_>>()?
    };
    if paths.len() > 16 {
        return Err(INVALID);
    }
    let mut result = Vec::new();
    for path in paths {
        if path.encode_utf16().count() > 320
            || path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || path.split('/').any(|part| {
                let part = part.to_ascii_lowercase();
                matches!(
                    part.as_str(),
                    "" | "." | ".." | ".git" | ".quorum" | ".env" | ".ssh" | ".aws"
                ) || part.starts_with(".env.")
            })
        {
            return Err(INVALID);
        }
        if !result.contains(&path) {
            result.push(path);
        }
    }
    Ok(json!(result))
}

fn models(v: &Value, efforts: bool) -> Result<Value> {
    if !v.is_object() {
        return Err(INVALID);
    }
    let mut out = json!({});
    for agent in AGENTS {
        let Some(item) = v.get(agent) else {
            continue;
        };
        let value = item.as_str().ok_or(INVALID)?;
        if value.is_empty() {
            continue;
        }
        if efforts {
            let effort = value.trim().to_ascii_lowercase();
            if !crate::agent::effort_levels(agent).contains(&effort.as_str()) {
                return Err(INVALID);
            }
            out[agent] = json!(effort);
        } else {
            if !crate::agent::valid_model(value) {
                return Err(INVALID);
            }
            out[agent] = json!(value);
        }
    }
    Ok(out)
}

pub(super) fn roles(v: &Value) -> Result<Value> {
    let Some(map) = v.as_object() else {
        return Err(INVALID);
    };
    for key in map.keys() {
        if !AGENTS.contains(&key.as_str()) {
            return Err(INVALID);
        }
    }
    let mut out = json!({});
    for agent in AGENTS {
        let Some(item) = map.get(agent) else {
            continue;
        };
        if item.is_null() {
            continue;
        }
        let raw = item.as_str().ok_or(INVALID)?;
        let normalized: String = raw
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if normalized.is_empty() {
            continue;
        }
        if normalized.chars().count() > 160 {
            return Err(INVALID);
        }
        out[agent] = json!(normalized);
    }
    Ok(out)
}

// Imported flags are historical data. Room creation, aliases and moves must
// not grant access, even when a caller sends an entire settings form.
fn check_permissions(body: &Value, can_edit: bool) -> Result<()> {
    for key in LOCAL_PERMISSIONS {
        if let Some(v) = body.get(key) {
            if v.as_bool().ok_or(INVALID)? {
                return Err(if can_edit {
                    "UNSUPPORTED_PERMISSION"
                } else {
                    "EDIT_DISABLED"
                });
            }
        }
    }
    Ok(())
}

fn parse_related_workspaces_input(v: &Value, primary: &Path) -> Result<Vec<String>> {
    let entries: Vec<&str> = if let Some(arr) = v.as_array() {
        arr.iter()
            .map(|item| item.as_str().ok_or(INVALID))
            .collect::<Result<Vec<_>>>()?
    } else if let Some(raw) = v.as_str() {
        raw.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect()
    } else {
        return Err(INVALID);
    };
    if entries.len() > MAX_RELATED_WORKSPACES {
        return Err(INVALID);
    }
    let mut out = Vec::new();
    for entry in entries {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let validated = validate_related_workspace(trimmed, primary)?;
        let s = validated.to_str().ok_or(INVALID)?.to_owned();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    Ok(out)
}

/// The record that the permission settings write, with the test permission
/// added and everything else as it is. Only a click on "allow tests" calls it.
pub(crate) fn allow_tests(r: &mut Value, project: &Path) -> Result<()> {
    require_project(project)?;
    let mut grant = json!({"workspace":project,"roomId":r["id"]});
    for key in LOCAL_PERMISSIONS {
        grant[key] = json!(key == "allowTestShell" || access(r, project, key));
    }
    r["nativeClassicAccess"] = grant;
    Ok(())
}

/// While a run goes on, its room can lose permissions and nothing else can
/// change. The next command of the run already finds them gone.
fn withdraw(s: &mut Studio, id: &str, body: &Value) -> Result<Value> {
    let mut draft = s.draft_room(id)?;
    let has = |key: &str| access(&draft, &s.project, key);
    let same = |(key, value): (&String, &Value)| match key.as_str() {
        key if LOCAL_PERMISSIONS.contains(&key) => *value == false || *value == true && has(key),
        "coordinator" => *value == coordinator(&draft),
        key => *value == draft[key] || draft[key].is_null() && *value == "",
    };
    let less = LOCAL_PERMISSIONS
        .iter()
        .any(|key| has(key) && body[*key] == false);
    if !less || !body.as_object().is_some_and(|all| all.iter().all(same)) {
        return Err("BUSY");
    }
    local_settings(s, &mut draft, body)?;
    workflow::approval::lower(&mut draft, &s.project);
    s.commit_room(id, draft)?;
    workflow::approval::forget(s, id);
    view(s, id)
}

fn local_settings(s: &Studio, r: &mut Value, body: &Value) -> Result<()> {
    let can_edit = local_project(s, r);
    let mut ordinary = body.clone();
    let fields = ordinary.as_object_mut().ok_or(INVALID)?;
    let related_input = fields.shift_remove("relatedWorkspaces");
    let siblings_input = fields.shift_remove("allowSiblingRepos");
    let resume = fields
        .shift_remove("autoResumeOnLimit")
        .map(|v| v.as_bool().ok_or(INVALID))
        .transpose()?;
    if resume == Some(true) {
        if !local_workspace(s, r)
            || body
                .get("workspace")
                .is_some_and(|path| *path != r["workspace"])
        {
            return Err("WRONG_PROJECT");
        }
        require_project(&s.project)?;
    }
    let mut grant = json!({"workspace":s.project,"roomId":r["id"]});
    let mut changed = false;
    for key in LOCAL_PERMISSIONS {
        let current = access(r, &s.project, key);
        let desired = match fields.shift_remove(key) {
            Some(v) => {
                let enabled = v.as_bool().ok_or(INVALID)?;
                if enabled && !can_edit {
                    return Err("EDIT_DISABLED");
                }
                if enabled && key == "computerUse" && !cfg!(target_os = "macos") {
                    return Err("UNSUPPORTED_PERMISSION");
                }
                // Explicit revocation must also remove a dormant grant, e.g.
                // after a shared run suppressed its normal local projection.
                changed |= !enabled && r["nativeClassicAccess"][key] == true;
                enabled
            }
            None => current,
        };
        if desired && !current {
            if body["nativeConfirmAccess"] != r["id"] || body["workspace"] != r["workspace"] {
                return Err("UNSUPPORTED_PERMISSION");
            }
            require_project(&s.project)?;
        }
        grant[key] = json!(desired);
        changed |= current != desired;
    }
    let next_related_paths = related_input
        .as_ref()
        .map(|v| parse_related_workspaces_input(v, &s.project))
        .transpose()?;
    let next_allow_siblings = siblings_input
        .as_ref()
        .map(|v| v.as_bool().ok_or(INVALID))
        .transpose()?;
    if (next_related_paths.as_ref().is_some_and(|p| !p.is_empty())
        || next_allow_siblings == Some(true))
        && !can_edit
    {
        return Err("EDIT_DISABLED");
    }
    settings(r, &ordinary, can_edit)?;
    match resume {
        Some(true) if !auto_resume(r, &s.project) => {
            r["nativeClassicResume"] = json!({"roomId":r["id"],"workspace":s.project,"id":uuid(),"continueInterrupted":true});
        }
        Some(false) => {
            r.as_object_mut()
                .ok_or("INVALID_STORE")?
                .shift_remove("nativeClassicResume");
        }
        _ => (),
    }
    if changed {
        if LOCAL_PERMISSIONS.iter().any(|k| grant[*k] == true) {
            r["nativeClassicAccess"] = grant;
        } else {
            r.as_object_mut()
                .ok_or("INVALID_STORE")?
                .shift_remove("nativeClassicAccess");
        }
    }
    if next_related_paths.is_some() || next_allow_siblings.is_some() {
        let home = crate::tools::home().ok();
        let existing_paths: Vec<String> = home
            .as_deref()
            .map(|h| explicit_related_workspaces(r, &s.project, h))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| p.to_str().map(str::to_owned))
            .collect();
        let paths = next_related_paths.unwrap_or(existing_paths);
        let mut related_record = json!({
            "roomId": r["id"],
            "workspace": s.project,
            "paths": paths,
        });
        let effective_siblings = match next_allow_siblings.or_else(|| {
            r["nativeClassicRelated"]
                .get("allowSiblingRepos")
                .and_then(Value::as_bool)
                .filter(|_| {
                    r["id"].as_str().is_some_and(|id| {
                        !id.is_empty() && r["nativeClassicRelated"]["roomId"] == id
                    }) && s
                        .project
                        .to_str()
                        .is_some_and(|path| r["nativeClassicRelated"]["workspace"] == path)
                })
        }) {
            Some(v) => {
                related_record["allowSiblingRepos"] = json!(v);
                v
            }
            None => access(r, &s.project, "fullAccess"),
        };
        r["nativeClassicRelated"] = related_record;
        r["relatedWorkspaces"] = json!(paths);
        r["allowSiblingRepos"] = json!(effective_siblings);
    }
    Ok(())
}

fn settings(r: &mut Value, body: &Value, can_edit: bool) -> Result<()> {
    check_permissions(body, can_edit)?;
    // /config and workspace transfer may reuse the settings parser. They
    // cannot enable a background retry or adopt a legacy boolean.
    if let Some(v) = body.get("autoResumeOnLimit") {
        if v.as_bool().ok_or(INVALID)? {
            return Err("UNSUPPORTED_PERMISSION");
        }
    }
    if body
        .get("confirmNewSessions")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err(INVALID);
    }
    let name = text(&body["name"], 48)?;
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(INVALID);
    }
    r["name"] = json!(name);
    if let Some(v) = body.get("notes") {
        r["notes"] = json!(text(v, 4000)?);
    }
    if let Some(v) = body.get("ghAccount") {
        let login = text(v, 39)?;
        if login.starts_with('-')
            || login.ends_with('-')
            || !login
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(INVALID);
        }
        r["ghAccount"] = json!(login);
    }
    if let Some(v) = body.get("coordinator") {
        let agent = v.as_str().filter(|a| AGENTS.contains(a)).ok_or(INVALID)?;
        r["coordinator"] = json!(agent);
        r["nativeCoordinator"] = json!(agent);
    }
    if let Some(v) = body.get("enabledAgents") {
        if rows(v).is_empty()
            || !rows(v)
                .iter()
                .all(|a| a.as_str().is_some_and(|agent| AGENTS.contains(&agent)))
        {
            return Err(INVALID);
        }
        let cleaned: Vec<_> = AGENTS
            .into_iter()
            .filter(|a| rows(v).iter().any(|item| item == a))
            .collect();
        r["enabledAgents"] = json!(cleaned);
        let coord = coordinator(r);
        if let Some(first) = cleaned.first().filter(|_| !cleaned.contains(&coord)) {
            r["coordinator"] = json!(first);
            r["nativeCoordinator"] = json!(first);
        }
    }
    for key in ["preferredModels", "preferredEfforts"] {
        if let Some(v) = body.get(key) {
            r[key] = models(v, key == "preferredEfforts")?;
        }
    }
    if let Some(v) = body.get("agentRoles") {
        let cleaned = roles(v)?;
        if cleaned.as_object().is_some_and(|m| m.is_empty()) {
            r.as_object_mut()
                .ok_or("INVALID_STORE")?
                .shift_remove("agentRoles");
        } else {
            r["agentRoles"] = cleaned;
        }
    }
    if let Some(v) = body.get("outputFiles") {
        r["outputFiles"] = outputs(v)?;
    }
    for key in [
        "autoReview",
        "autoSessionMemory",
        "smartRouting",
        "webSearch",
    ] {
        if let Some(v) = body.get(key) {
            let enabled = v.as_bool().ok_or(INVALID)?;
            r[key] = json!(enabled);
            if key == "smartRouting" {
                r["nativeSmartRouting"] = json!(enabled);
            }
        }
    }
    if let Some(minutes) = body.get("silenceLimit") {
        super::silence::choose(r, minutes)?;
    }
    if let Some(v) = body.get("parallelWorktrees") {
        let enabled = v.as_bool().ok_or(INVALID)?;
        if enabled && !can_edit {
            return Err("EDIT_DISABLED");
        }
        if enabled || r.get("nativeClassicParallel").is_some() {
            r["parallelWorktrees"] = json!(enabled);
            r["nativeClassicParallel"] = json!(enabled);
        }
    }
    if let Some(v) = body.get("verifyLimit") {
        workflow::choose_limit(r, v)?;
    }
    if let Some(v) = body.get("verifyCommand") {
        let command = text(v, 300)?;
        if !command.is_empty() {
            if !can_edit {
                return Err("EDIT_DISABLED");
            }
            if !workflow::verification_command(command) {
                return Err(INVALID);
            }
        }
        if !command.is_empty() || r.get("nativeClassicVerify").is_some() {
            r["verifyCommand"] = json!(command);
            r["nativeClassicVerify"] = json!(command);
        }
    }
    if body.get("relatedWorkspaces").is_some() || body.get("allowSiblingRepos").is_some() {
        return Err(if can_edit {
            "UNSUPPORTED_PERMISSION"
        } else {
            "EDIT_DISABLED"
        });
    }
    Ok(())
}

fn create(s: &mut Studio, body: &Value) -> Result<Value> {
    let requested = body
        .get("workspace")
        .map(|v| text(v, 2500))
        .transpose()?
        .unwrap_or_default();
    let resolved = match requested.strip_prefix("~/") {
        Some(rest) => crate::tools::home()?.join(rest),
        None => PathBuf::from(requested),
    };
    if !requested.is_empty() && resolved != s.project {
        return Err("WRONG_PROJECT");
    }
    let requested = resolved.to_str().ok_or(INVALID)?;
    check_permissions(body, s.edits && !requested.is_empty())?;
    let id = uuid();
    let mut r = json!({"id":id, "createdAt":now(), "workspace":requested, "demo":false,
        "coordinator":"codex", "notes":"", "messages":[], "tasks":[], "sessions":{}, "history":[], "run":null});
    let allowed = fields(body, "name coordinator ghAccount enabledAgents agentRoles");
    settings(&mut r, &allowed, false)?;
    let mut next = s.data.clone();
    next["rooms"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .insert(0, r);
    s.commit(next)?;
    view(s, &id)
}

fn log(owner: &mut Value, content: &str) -> Result<()> {
    owner["messages"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .push(message("system", content));
    Ok(())
}

fn reset(r: &mut Value, input: &Value) -> Result<()> {
    if let Some(task_id) = input.get("taskId") {
        let task_id = task_id
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(INVALID)?;
        let t = r["tasks"]
            .as_array_mut()
            .ok_or("INVALID_STORE")?
            .iter_mut()
            .find(|t| t["id"] == task_id && visible(t))
            .ok_or("TASK_NOT_FOUND")?;
        for key in ["session", "nativeSession", "accountSessions", "context"] {
            t.as_object_mut().ok_or("INVALID_STORE")?.shift_remove(key);
        }
        return log(
            t,
            "이 작업의 CLI 세션을 초기화했습니다. 다음 요청부터 새 세션으로 시작합니다.",
        );
    }
    let agent = input["agent"]
        .as_str()
        .filter(|a| *a == "all" || AGENTS.contains(a))
        .ok_or(INVALID)?;
    if let Some(heads) = r
        .get_mut("nativeSessions")
        .and_then(|s| s.get_mut("workHeads"))
        .and_then(Value::as_object_mut)
    {
        heads.shift_remove(agent);
    }
    for key in ["sessions", "accountSessions", "contexts", "nativeSessions"] {
        if agent == "all" {
            r[key] = json!({});
        } else if let Some(map) = r.get_mut(key).and_then(Value::as_object_mut) {
            map.shift_remove(agent);
        }
    }
    log(
        r,
        match agent {
            "anti" => "안티의 공용 CLI 세션을 초기화했습니다.",
            "claude" => "클로의 공용 CLI 세션을 초기화했습니다.",
            "codex" => "코덱의 공용 CLI 세션을 초기화했습니다.",
            _ => "모든 참여자의 공용 CLI 세션을 초기화했습니다.",
        },
    )
}

fn compact(r: &mut Value) {
    let history: Vec<_> = rows(&r["messages"]).iter().filter(|m| visible(m)).collect();
    let count = history.len().saturating_sub(12);
    if count == 0 {
        return;
    }
    let mut lines = Vec::new();
    if let Some(goal) = r["brief"]["goal"].as_str() {
        lines.push(short(goal, 180));
    }
    for (heading, limit, group) in [
        ("이전 사용자 요청", 5, 0),
        ("이전 진행자 결론", 4, 1),
        ("이전 오류와 주의 사항", 3, 2),
    ] {
        let mut seen = HashSet::new();
        let items: Vec<_> = history[..count]
            .iter()
            .rev()
            .filter(|m| match group {
                0 => m["author"] == "user",
                1 => {
                    m["error"] != true
                        && (m["coordinator"] == true || m["author"] == coordinator(r))
                }
                _ => m["error"] == true,
            })
            .filter_map(|m| m["text"].as_str())
            .map(|line| short(line, 140))
            .filter(|line| !line.is_empty() && seen.insert(line.clone()))
            .take(limit)
            .collect();
        if !items.is_empty() {
            lines.push(heading.to_owned());
            lines.extend(items.into_iter().rev().map(|item| format!("- {item}")));
        }
    }
    let paths: Vec<_> = rows(&r["history"])
        .iter()
        .filter(|h| visible(h))
        .flat_map(|h| workflow::changed(r, h))
        .rev()
        .take(12)
        .collect();
    if !paths.is_empty() {
        lines.push(format!("변경 파일\n{}", paths.join(", ")));
    }
    if lines.is_empty() {
        lines.push(format!("이전 대화 {count}건 요약"));
    }
    let summary: String = lines.join("\n").chars().take(2400).collect();
    r["compactedMemory"] =
        json!({"summary":summary,"coveredCount":count,"updatedAt":now(),"mode":"rule"});
}

fn shared_line(v: &Value) -> Option<String> {
    let text = v.as_str()?.trim();
    (!text.is_empty() && !contains_credential(text)).then(|| short(text, 120))
}

// Cross-room context only includes task titles, selected decisions and their
// outcome. Keep transcripts, account IDs and command output in their owner.
pub(crate) fn finish_memory(r: &mut Value) {
    let n = &r["nativeRun"];
    if !matches!(
        n["status"].as_str(),
        Some("done" | "failed" | "stopped" | "partial")
    ) || !n["id"].is_string()
        || n["id"] == r["nativeClassicMemoryRun"]
        || n["mailId"].is_string()
        || n["automationId"].is_string()
        || n["target"].is_string() && n["fromRoom"] != true
    {
        return;
    }
    let current = run(r);
    briefs::settle(r, &current);
    if r["demo"] == true || r["autoSessionMemory"] == false || current["status"] != "done" {
        return;
    }
    r["nativeClassicMemoryRun"] = current["id"].clone();
    let total = rows(&r["messages"]).iter().filter(|m| visible(m)).count();
    let covered = r["compactedMemory"]["coveredCount"]
        .as_u64()
        .unwrap_or_default() as usize;
    if total.saturating_sub(covered) >= 24 {
        compact(r);
    }
    let at = current["endedAt"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(now);
    let path = r["workspace"].as_str().unwrap_or_default().to_owned();
    let unchecked = format!("구현 완료 · {UNCHECKED}");
    let mut observations = vec![];
    if !path.is_empty() {
        let mut record = json!({"workflowId":current["workflowId"],"workspace":path,"at":at,
            "status":current["status"],"revision":current["projectRevision"].as_u64().unwrap_or_default(),
            "isolated":current["worktree"].is_string(),"completed":[],"verified":[],"remaining":[],"blocked":[],"priorCriteria":[]});
        let mut has_steps = false;
        for task in rows(&r["tasks"]).iter().filter(|t| visible(t)) {
            let Some(title) = shared_line(&task["title"]) else {
                continue;
            };
            let done = task["status"] == "done";
            let verified = done && task["phase"] == "verify";
            let blocked = matches!(
                task["status"].as_str(),
                Some("error" | "blocked" | "unverified")
            ) && task["blockedReason"] != "dependency";
            if current["workflowId"].is_string() && task["workflowId"] == current["workflowId"] {
                has_steps = true;
                for (key, add) in [
                    ("completed", done),
                    ("verified", verified),
                    ("remaining", !done),
                    ("blocked", blocked),
                    (
                        "priorCriteria",
                        done && task["projectRevision"].as_u64().unwrap_or_default()
                            != record["revision"].as_u64().unwrap_or_default(),
                    ),
                ] {
                    if add {
                        let list = record[key].as_array_mut().unwrap();
                        list.push(json!(title));
                        if list.len() > 12 {
                            list.remove(0);
                        }
                    }
                }
            }
            if done && rows(&current["taskIds"]).contains(&task["id"]) {
                observations.push((
                    "result",
                    title,
                    if verified {
                        "검증 통과"
                    } else if current["outcome"]["state"] == "unverified" {
                        unchecked.as_str()
                    } else {
                        "구현 완료"
                    },
                ));
            }
        }
        if has_steps {
            if current["quality"]["files"].is_array() {
                record["quality"] = current["quality"].clone();
            }
            if let Some(status) = workflow::verification_status(&current["verification"]) {
                record["check"] = json!(status);
            }
            let mut handoffs: Vec<_> = rows(&r["handoffs"])
                .iter()
                .filter(|h| h["workflowId"] != current["workflowId"])
                .cloned()
                .collect();
            handoffs.push(record);
            handoffs.drain(..handoffs.len().saturating_sub(8));
            r["handoffs"] = Value::Array(handoffs);
        }
        for decision in rows(&r["decisionChain"])
            .iter()
            .filter(|v| visible(v) && v["runId"] == current["id"] && v["type"] == "verdict")
        {
            if let Some(title) = shared_line(&decision["conclusion"]) {
                observations.push(("decision", title, "합의 결과"));
            }
        }
        let mut journal = rows(&r["projectJournal"]).to_vec();
        for (kind, title, detail) in observations {
            let mut count = 1;
            journal.retain(|row| {
                let matches = row["workspace"] == path
                    && row["kind"] == kind
                    && row["title"] == title
                    && row["detail"]
                        .as_str()
                        .is_some_and(|d| d.replace(UNCHECKED_BEFORE, UNCHECKED) == detail);
                if matches {
                    count = row["count"].as_u64().unwrap_or_default().saturating_add(1);
                }
                !matches
            });
            journal.push(json!({"workspace":path,"kind":kind,"title":title,"detail":detail,"at":at,"runId":current["id"],"count":count}));
        }
        journal.drain(..journal.len().saturating_sub(160));
        r["projectJournal"] = Value::Array(journal);
    }
    briefs::summarize(r, &at);
}

fn short(text: &str, limit: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

// All filenames below are constants. Reject a link at the project, .quorum,
// or document component and retain the safe file writer's atomic publication.
fn document(root: &Path, name: &str) -> Result<String> {
    require_project(root)?;
    let path = root.join(".quorum").join(name);
    match root.join(".quorum").symlink_metadata() {
        Ok(meta) if !meta.is_dir() => return Err("UNSAFE"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(_) => return Err("IO"),
        _ => (),
    }
    match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() || meta.nlink() != 1 => return Err("UNSAFE"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(_) => return Err("IO"),
        _ => (),
    }
    let content = quorum_files::read_bounded(&path, 64 * 1024)?;
    if contains_key(&content) {
        return Err("UNSAFE");
    }
    Ok(content)
}

fn save_doc(root: &Path, name: &str, content: &str) -> Result<()> {
    require_project(root)?;
    if content.len() > 64 * 1024 {
        return Err("TOO_LARGE");
    }
    if contains_key(content) || content.contains('\0') {
        return Err(INVALID);
    }
    let dir = root.join(".quorum");
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err("IO"),
    }
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("UNSAFE");
    }
    quorum_files::write(&dir.join(name), content)
}

pub(super) fn require_project(root: &Path) -> Result<()> {
    if root.canonicalize().as_deref().ok() != Some(root) || !root.is_dir() {
        return Err("WRONG_PROJECT");
    }
    Ok(())
}

fn save_memory(root: &Path, content: &str, heading: &str) -> Result<Value> {
    if content.trim().is_empty() || content.encode_utf16().count() > 8000 {
        return Err(INVALID);
    }
    let old = document(root, "memory.md")?;
    let header = if old.trim().is_empty() {
        "# Project Memory"
    } else {
        old.trim_end()
    };
    let stamp = now().chars().take(16).collect::<String>().replace('T', " ");
    let heading = short(&heading.replace('#', " "), 60);
    let title = if heading.is_empty() {
        stamp
    } else {
        format!("{heading} · {stamp}")
    };
    let data = format!("{header}\n\n## {title}\n\n{}\n", content.trim());
    save_doc(root, "memory.md", &data)?;
    Ok(json!({"saved":true,"path":".quorum/memory.md","bytes":data.len()}))
}

// A room note never writes the project-wide rules or Markdown memory.
pub(crate) fn remember_agent_note(r: &mut Value, index: usize, args: &Value) -> Result<()> {
    let author = r["nativeRun"]["steps"][index]["agent"]
        .as_str()
        .filter(|a| AGENTS.contains(a))
        .ok_or(INVALID)?
        .to_owned();
    if r["autoSessionMemory"] == false || r["demo"] == true || !visible(&r["sessionMemory"]) {
        return Err("PERMISSION_REQUIRED");
    }
    let obj = args.as_object().ok_or(INVALID)?;
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "note" | "category"))
    {
        return Err(INVALID);
    }
    let category = match args.get("category") {
        None => "fact",
        Some(v) => v
            .as_str()
            .filter(|c| {
                matches!(
                    *c,
                    "decision" | "fact" | "constraint" | "preference" | "status"
                )
            })
            .ok_or(INVALID)?,
    };
    let raw = args["note"].as_str().ok_or(INVALID)?;
    if raw.len() > 4096 {
        return Err(INVALID);
    }
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized = text.replace(['\'', '"', '\\'], "");
    if !(2..=280).contains(&text.encode_utf16().count())
        || text.chars().any(char::is_control)
        || contains_credential(&normalized)
        || normalized.contains("PRIVATE KEY")
        || normalized.contains("<!-- quorum:auto-memory:")
    {
        return Err(INVALID);
    }
    briefs::remember(r, &text, category, &author);
    Ok(())
}

fn save_rule(root: Option<&Path>, r: &mut Value, input: &Value) -> Result<Value> {
    let value = input["rule"]
        .as_str()
        .ok_or(INVALID)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if !(3..=300).contains(&value.encode_utf16().count())
        || contains_credential(&value)
        || value.contains("<!-- quorum:auto-memory:")
    {
        return Err(INVALID);
    }
    let (path, old) = if let Some(root) = root {
        (".quorum/rules.md", document(root, "rules.md")?)
    } else {
        (
            "room.notes",
            r["notes"].as_str().unwrap_or_default().to_owned(),
        )
    };
    let duplicate = old.lines().any(|line| {
        line.trim_start_matches(['-', '*']).trim().to_lowercase() == value.to_lowercase()
    });
    if !duplicate {
        let mut data = old.trim_end().to_string();
        if root.is_some() && data.is_empty() {
            data.push_str("# Quorum Project Rules\n");
        }
        if !data.is_empty() {
            data.push('\n');
        }
        data.push_str(&format!("- {value}"));
        if let Some(root) = root {
            save_doc(root, "rules.md", &format!("{data}\n"))?;
        } else {
            r["notes"] = json!(text(&json!(data), 4000)?);
        }
        log(r, &format!("규칙을 {path}에 저장했습니다.\n{value}"))?;
    }
    let mut report = json!({"saved":true,"path":path,"rule":value,"duplicate":duplicate});
    if r["autoSessionMemory"] != false && r["demo"] != true {
        briefs::remember_rule(r, &value);
        if let Some(root) = root {
            // The rule itself has already been saved. A blocked optional
            // memory update must not roll it back or report a false failure.
            report["memorySynced"] = json!(briefs::sync_rule(root, &value).is_ok());
        }
    }
    Ok(report)
}

// Metadata in /memory omits the body of a command or skill.
pub(super) fn read_entry(root: &Path, relative: &str) -> Option<String> {
    read_file(root, relative).filter(|body| !contains_key(body))
}

/// A document for people and agents, without the lines that hold a secret.
fn read_document(root: &Path, relative: &str) -> Option<String> {
    read_file(root, relative).map(|body| hide_credentials(&body).0)
}

fn read_file(root: &Path, relative: &str) -> Option<String> {
    if !Path::new(relative)
        .components()
        .all(|component| matches!(component, std::path::Component::Normal(_)))
    {
        return None;
    }
    let path = root.join(relative);
    if path.canonicalize().ok()? != path {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return None;
    }
    let body = quorum_files::read_bounded(&path, 64 * 1024).ok()?;
    (!body.trim().is_empty() && !body.contains('\0')).then(|| body.replace("\r\n", "\n"))
}

pub(super) fn header(body: &str) -> (Value, &str) {
    let mut info = json!({});
    let Some((head, rest)) = body
        .strip_prefix("---\n")
        .or_else(|| body.strip_prefix("---\r\n"))
        .and_then(|b| b.split_once("\n---"))
    else {
        return (info, body);
    };
    for line in head.lines() {
        if let Some((key, value)) = line
            .split_once(':')
            .filter(|(key, _)| matches!(*key, "name" | "description" | "mode" | "agent"))
        {
            let value = short(value.trim().trim_matches(['\'', '"']), 180);
            info[key] = json!(if matches!(key, "mode" | "agent") {
                value.to_ascii_lowercase()
            } else {
                value
            });
        }
    }
    (info, rest.trim())
}

pub(super) fn catalog(root: &Path, skills: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let dirs = if skills {
        [".quorum/skills", ".agents/skills"]
    } else {
        [".quorum/commands", ".claude/commands"]
    };
    for dir in dirs {
        let parent = root.join(dir);
        if parent.canonicalize().as_deref().ok() != Some(&parent) {
            continue;
        }
        for entry in fs::read_dir(&parent)
            .into_iter()
            .flatten()
            .flatten()
            .take(100)
        {
            if out.len() >= 30 {
                break;
            }
            let Some(file) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(name) = (if skills {
                Some(file.as_str())
            } else {
                file.rsplit_once('.')
                    .filter(|(_, ext)| ext.eq_ignore_ascii_case("md"))
                    .map(|(name, _)| name.trim())
            }) else {
                continue;
            };
            if name.is_empty() || name.starts_with('.') || name.chars().any(char::is_control) {
                continue;
            }
            if !skills
                && (name.len() > 40
                    || !name.as_bytes()[0].is_ascii_alphanumeric()
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
            {
                continue;
            }
            let source = if skills {
                format!("{dir}/{file}/SKILL.md")
            } else {
                format!("{dir}/{file}")
            };
            let Some(raw) = read_entry(root, &source) else {
                continue;
            };
            let (info, body) = header(&raw);
            let name = if skills {
                info["name"].as_str().unwrap_or(name).to_owned()
            } else {
                name.to_ascii_lowercase()
            };
            if body.is_empty() || !seen.insert(name.to_lowercase()) {
                continue;
            }
            let mut item = json!({"name":name,"description":info["description"].as_str().unwrap_or_default(),"source":source});
            if !skills {
                item["mode"] = json!(
                    info["mode"]
                        .as_str()
                        .filter(|v| matches!(*v, "auto" | "work" | "discuss" | "plan" | "team"))
                        .unwrap_or_default()
                );
                item["agent"] = json!(
                    info["agent"]
                        .as_str()
                        .filter(|a| AGENTS.contains(a))
                        .unwrap_or_default()
                );
            }
            out.push(item);
        }
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    out
}

const INSTRUCTIONS: [&str; 7] = [
    "AGENTS.md",
    "CLAUDE.md",
    "SOUL.md",
    "MEMORY.md",
    ".quorum/soul.md",
    ".quorum/rules.md",
    ".quorum/memory.md",
];

fn instructions(root: &Path) -> Vec<Value> {
    INSTRUCTIONS
        .into_iter()
        .filter_map(|name| {
            let body = read_document(root, name)?;
            Some(json!({"path":name,"content":body.trim().chars().take(2500).collect::<String>()}))
        })
        .collect()
}

fn memory(root: Option<&Path>, r: &Value) -> Value {
    let mut commands = root.map(|p| catalog(p, false)).unwrap_or_default();
    for (name, mode, preset, description) in [
        (
            "consensus",
            "consensus",
            "general",
            "독립 판단과 교차 검토로 합의하기",
        ),
        ("review", "consensus", "review", "코드 변경 사항 교차 검토"),
        ("arch", "consensus", "architecture", "아키텍처 설계 검증"),
        (
            "redteam",
            "consensus",
            "redteam",
            "기획서와 사양의 위험 요소 점검",
        ),
        ("ship", "ship", "", "구현 후 교차 검토와 검증"),
        (
            "heal-ci",
            "heal-ci",
            "",
            "CI 실패 원인 분석 및 수정 · 푸시까지 요청하려면 /heal-ci --push",
        ),
    ] {
        if !commands.iter().any(|v| v["name"] == name) {
            commands.push(json!({"name":name,"mode":mode,"preset":preset,"description":description,"builtIn":true,"source":"built-in"}));
        }
    }
    json!({"files":root.map(instructions).unwrap_or_default(),"skills":root.map(|p| catalog(p,true)).unwrap_or_default(),
        "commands":commands,"compactedMemory":public_value(&r["compactedMemory"])})
}

fn markdown(root: Option<&Path>, r: &Value) -> Result<Value> {
    if r["demo"] == true {
        return Err(INVALID);
    }
    let (soul, memory, path) = if let Some(root) = root {
        (
            document(root, "soul.md")?,
            document(root, "memory.md")?,
            ".quorum/memory.md",
        )
    } else {
        (
            String::new(),
            r["sessionMemory"]["summary"]
                .as_str()
                .or(r["compactedMemory"]["summary"].as_str())
                .unwrap_or_default()
                .to_string(),
            "세션 메모리 (방 저장)",
        )
    };
    Ok(
        json!({"workspace":root.and_then(Path::to_str).unwrap_or_default(),
        "soul":{"path":".quorum/soul.md","content":soul}, "memory":{"path":path,"content":memory},
        "sessionMemory":public_value(&r["sessionMemory"]), "autoSessionMemory":r["autoSessionMemory"]!=false}),
    )
}

fn memory_change(root: Option<&Path>, r: &mut Value, action: &str, input: &Value) -> Result<Value> {
    if action == "rules" {
        return save_rule(root, r, input);
    }
    let root = root.ok_or("PROJECT_MISSING")?;
    if action == "markdown-memory" {
        let kind = input["kind"].as_str().ok_or(INVALID)?;
        let name = match kind {
            "soul" => "soul.md",
            "memory" => "memory.md",
            _ => return Err(INVALID),
        };
        let content = input["content"].as_str().ok_or(INVALID)?;
        if content.len() > 32 * 1024 {
            return Err("TOO_LARGE");
        }
        save_doc(root, name, content)?;
        log(r, &format!(".quorum/{name} 문서를 업데이트했습니다."))?;
        return Ok(
            json!({"ok":true,"kind":kind,"path":format!(".quorum/{name}"),"bytes":content.len()}),
        );
    }
    let content = input["content"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or(r["compactedMemory"]["summary"].as_str())
        .ok_or(INVALID)?;
    let heading = input["heading"]
        .as_str()
        .or(r["name"].as_str())
        .unwrap_or_default();
    let result = save_memory(root, content, heading)?;
    log(r, "요약 메모리를 .quorum/memory.md에 저장했습니다.")?;
    Ok(result)
}

fn selected_root(provider: &str) -> Result<(String, PathBuf)> {
    let (env, dir, child) = match provider {
        "codex" => ("CODEX_HOME", ".codex", "sessions"),
        "claude" => ("CLAUDE_CONFIG_DIR", ".claude", "projects"),
        _ => return Err(INVALID),
    };
    let (profile, path) = crate::profiles::active_dir(provider)?;
    let root = path
        .or_else(|| std::env::var_os(env).map(PathBuf::from))
        .unwrap_or(crate::tools::home()?.join(dir))
        .join(child);
    if !root.is_absolute() || !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("SESSION_MISSING");
    }
    Ok((profile, root.canonicalize().map_err(|_| "SESSION_MISSING")?))
}

fn candidates(root: &Path, depth: usize, paths: &mut Vec<(std::time::SystemTime, PathBuf)>) {
    for item in fs::read_dir(root).into_iter().flatten().flatten() {
        if paths.len() >= 10_000 {
            break;
        }
        let Ok(meta) = item.metadata() else {
            continue;
        };
        if meta.is_dir() && depth > 0 {
            candidates(&item.path(), depth - 1, paths);
        } else if meta.is_file()
            && meta.nlink() == 1
            && meta.len() <= 2 * 1024 * 1024
            && item.path().extension().is_some_and(|ext| ext == "jsonl")
        {
            paths.push((
                meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                item.path(),
            ));
        }
    }
}

fn parse_transcript(provider: &str, raw: &str, root: &Path) -> Result<Value> {
    let mut session = None;
    let mut directory = None;
    let mut title = String::new();
    let mut lines = std::collections::VecDeque::new();
    for entry in raw
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        if !visible(&entry) {
            continue;
        }
        let meta = if provider == "claude" {
            &entry
        } else if entry["type"] == "session_meta" {
            &entry["payload"]
        } else {
            &Value::Null
        };
        if let Some(id) = meta[if provider == "claude" {
            "sessionId"
        } else {
            "id"
        }]
        .as_str()
        {
            if uuid::Uuid::parse_str(id).is_err() || session.as_deref().is_some_and(|s| s != id) {
                return Err(INVALID);
            }
            session = Some(id.to_owned());
        }
        if directory.is_none() {
            directory = meta["cwd"].as_str().map(PathBuf::from);
        }
        let msg = if provider == "claude"
            && matches!(entry["type"].as_str(), Some("user" | "assistant"))
        {
            &entry["message"]
        } else if provider == "codex"
            && entry["type"] == "response_item"
            && entry["payload"]["type"] == "message"
        {
            &entry["payload"]
        } else if provider == "codex" && entry["type"] == "message" {
            &entry
        } else {
            continue;
        };
        if !visible(msg)
            || !matches!(msg["role"].as_str(), Some("user" | "assistant"))
            || entry["isMeta"] == true
            || entry["isSidechain"] == true
            || msg["channel"] == "analysis"
        {
            continue;
        }
        let parts = &msg["content"];
        let body = parts.as_str().map(str::to_owned).unwrap_or_else(|| {
            rows(parts)
                .iter()
                .filter(|v| {
                    visible(v)
                        && matches!(
                            v["type"].as_str(),
                            Some("text" | "input_text" | "output_text")
                        )
                })
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join(" ")
        });
        let body = body.trim();
        if body.is_empty()
            || contains_credential(body)
            || body.starts_with('<')
            || body.starts_with("# AGENTS.md instructions")
            || body.starts_with("당신은 개인용 합류 채팅의 참여자")
        {
            continue;
        }
        if msg["role"] == "user" && title.is_empty() {
            title = short(body, 72);
        }
        let who = if msg["role"] == "user" {
            "사용자"
        } else {
            provider
        };
        if lines.len() == 10 {
            lines.pop_front();
        }
        lines.push_back(format!("- **{who}** {}", short(body, 220)));
    }
    let cwd = directory.ok_or(INVALID)?;
    if !cwd.is_absolute()
        || !cwd.starts_with(root)
        || !cwd.canonicalize().is_ok_and(|p| p.starts_with(root))
    {
        return Err("WRONG_PROJECT");
    }
    Ok(
        json!({"provider":provider,"sessionId":session.ok_or(INVALID)?,"cwd":cwd,
        "title":title,"matchesWorkspace":true,"messages":lines}),
    )
}

// Browser-provided paths only select a transcript in the active account root.
// Read below a descriptor and check cwd from CLI metadata, not user messages.
fn transcript(provider: &str, dir: &Path, file: &Path, root: &Path) -> Result<Value> {
    let relative = file.strip_prefix(dir).map_err(|_| "FORBIDDEN")?;
    if relative.extension().is_none_or(|ext| ext != "jsonl") {
        return Err(INVALID);
    }
    let raw = quorum_files::media(dir, relative, 2 * 1024 * 1024)?;
    let mut parsed = parse_transcript(
        provider,
        std::str::from_utf8(&raw).map_err(|_| INVALID)?,
        root,
    )?;
    parsed["sizeBytes"] = json!(raw.len());
    parsed["filePath"] = json!(file);
    Ok(parsed)
}

// Legacy session IDs are hints only. The user must select the transcript
// from the active local account, and the host checks it again on selection.
fn reconnect_target(r: &Value, provider: &str, profile: &str, id: &Value) -> Option<Value> {
    if !id.is_string() || r["demo"] == true || r["workspace"] == "" {
        return None;
    }
    let default = profile == crate::profiles::DEFAULT;
    let shared = if default {
        &r["sessions"][provider]
    } else {
        &r["accountSessions"][provider][profile]
    };
    if shared == id {
        return Some(json!({"profile":profile,"sessionId":id}));
    }
    let mut matching = rows(&r["tasks"]).iter().filter(|t| {
        visible(t)
            && t["agent"] == provider
            && t["id"].is_string()
            && !t["worktree"].is_string()
            && (if default {
                &t["session"]
            } else {
                &t["accountSessions"][profile]
            }) == id
    });
    let task = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some(json!({"profile":profile,"taskId":task["id"],"sessionId":id}))
}

fn external(root: &Path, room: &Value) -> Value {
    let mut result = Vec::new();
    for provider in ["claude", "codex"] {
        let Ok((profile, dir)) = selected_root(provider) else {
            continue;
        };
        let mut files = Vec::new();
        candidates(&dir, if provider == "codex" { 3 } else { 1 }, &mut files);
        files.sort_by_key(|(updated, _)| std::cmp::Reverse(*updated));
        for (updated, file) in files.into_iter().take(48) {
            let Ok(mut data) = transcript(provider, &dir, &file, root) else {
                continue;
            };
            data.as_object_mut().unwrap().shift_remove("messages");
            if data["cwd"].as_str() == root.to_str() {
                if let Some(target) = reconnect_target(room, provider, &profile, &data["sessionId"])
                {
                    data["reconnect"] = target;
                }
            }
            data["updatedAt"] = json!(
                OffsetDateTime::from(updated)
                    .format(&Rfc3339)
                    .unwrap_or_default()
            );
            result.push(data);
        }
    }
    result.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
    result.sort_by_key(|v| !v["reconnect"].is_object());
    result.truncate(16);
    json!({"sessions":result})
}

fn adopt(root: &Path, r: &mut Value, input: &Value) -> Result<Value> {
    let provider = input["provider"].as_str().ok_or(INVALID)?;
    let (profile, dir) = selected_root(provider)?;
    let file = Path::new(input["filePath"].as_str().ok_or(INVALID)?);
    let imported = transcript(provider, &dir, file, root)?;
    let id = &imported["sessionId"];
    let record =
        json!({"id":id,"profile":profile,"workspace":root,"write":false,"quorumOwned":false});
    if let Some(target) = input.get("reconnect") {
        if imported["cwd"].as_str() != root.to_str()
            || r["workspace"].as_str() != root.to_str()
            || reconnect_target(r, provider, &profile, id).as_ref() != Some(target)
        {
            return Err("SESSION_MISSING");
        }
        if let Some(task_id) = target["taskId"].as_str() {
            let t = r["tasks"]
                .as_array_mut()
                .ok_or(INVALID)?
                .iter_mut()
                .find(|t| t["id"] == task_id && t["agent"] == provider && visible(t))
                .ok_or(INVALID)?;
            workflow::store_session(&mut t["nativeSession"], record);
            return Ok(json!({"ok":true,"provider":provider,"taskId":task_id,"importedCount":0}));
        }
    }
    if !r["nativeSessions"].is_object() {
        r["nativeSessions"] = json!({});
    }
    workflow::store_session(&mut r["nativeSessions"][provider], record);
    if !r["sessions"].is_object() {
        r["sessions"] = json!({});
    }
    if profile == crate::profiles::DEFAULT {
        r["sessions"][provider] = id.clone();
    } else {
        if !r["accountSessions"].is_object() {
            r["accountSessions"] = json!({});
        }
        if !r["accountSessions"][provider].is_object() {
            r["accountSessions"][provider] = json!({});
        }
        r["accountSessions"][provider][&profile] = id.clone();
    }
    let lines: Vec<_> = rows(&imported["messages"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if input["importMessages"] != false && !lines.is_empty() {
        let name = if provider == "codex" {
            "Codex"
        } else {
            "Claude Code"
        };
        log(
            r,
            &format!("외부 {name} 세션을 연결했습니다.\n{}", lines.join("\n")),
        )?;
    }
    Ok(json!({"ok":true,"provider":provider,"sessionId":id,"importedCount":lines.len()}))
}

pub(super) fn handle(s: &mut Studio, c: &Call<'_>, llm: Option<(u64, Value)>) -> Result<Value> {
    let id = c.room;
    if c.method == "GET" {
        return Err("UNKNOWN_ROUTE");
    }
    s.undisturbed()?;
    s.retry_persistence()?;
    if c.path == "/api/rooms" {
        return create(s, c.body);
    }
    // Until its turn comes, a session can still get other permissions.
    let in_line = c.action == "settings" && s.folders.waits(id);
    if s.active.contains_key(id) && !in_line {
        return match c.action {
            "settings" => withdraw(s, id, c.body),
            _ => Err(s.busy(Obstacle::Own, id)),
        };
    }
    let mut draft = s.draft_room(id)?;
    if c.action == "seen" {
        return seen::seen(s, draft, c.body);
    }
    let r = &mut draft;
    if c.action == "ack-failure" {
        let latest = run(r)["id"].take();
        let named = c.body["runId"].is_null() || c.body["runId"] == latest;
        let done = r["acknowledgedFailureRunId"] == latest.as_str().unwrap_or("legacy");
        if r["demo"] == true || named && done != (c.body["undo"] == true) {
            return acknowledged(s, id);
        }
    }
    if r["demo"] == true {
        return Err(INVALID);
    }
    let root = (!workspace(s, r).is_empty()).then_some(s.project.as_path());
    let mut details = None;
    let mut saved = false;
    let mut ack = false;
    let input = c.body;
    match c.action {
        "delete" => {
            let mut next = s.data.clone();
            kept::leave_behind(&mut next, id)?;
            media::remove(&mut next, id)?;
            next["rooms"]
                .as_array_mut()
                .ok_or("INVALID_STORE")?
                .retain(|r| r["id"] != id);
            s.storage.preserve(&s.data, room(s, id)?);
            s.commit(next)?;
            s.shared_rooms.retain(|v| v != id);
            return Ok(json!({"deleted":id}));
        }
        "settings" | "config" | "rename" => {
            if let Some(value) = input.get("workspace") {
                let requested = text(value, 2500)?;
                if requested != workspace(s, r)
                    && requested
                        .strip_prefix("~/")
                        .map(|path| crate::tools::home().map(|dir| dir.join(path)))
                        .transpose()?
                        .as_deref()
                        != Some(Path::new(workspace(s, r)))
                {
                    return Err("WRONG_PROJECT");
                }
            }
            let clean;
            let body = if c.action == "rename" {
                clean = fields(input, "name");
                &clean
            } else {
                input
            };
            if c.action == "settings" {
                local_settings(s, r, body)?;
            } else {
                let editable = local_project(s, r);
                settings(r, body, editable)?;
            }
        }
        "reset-session" => reset(r, input)?,
        "ack-failure" => {
            let latest = run(r)["id"].take();
            let open = workflow::open_run(s, r)["id"].take();
            let last = input["runId"].is_null() || input["runId"] == latest;
            if !last && input["runId"] != open {
                return Err("STALE_RUN");
            }
            let named = if last {
                json!(latest.as_str().unwrap_or("legacy"))
            } else {
                open.clone()
            };
            let marks = ["acknowledgedFailureRunId", "acknowledgedOpenRunId"];
            if input["undo"] == true {
                let r = r.as_object_mut().ok_or("INVALID_STORE")?;
                r.retain(|key, id| !marks.contains(&key.as_str()) || *id != named);
            } else {
                // Work that is still open keeps its own mark.
                if last && !open.is_null() && r[marks[0]] == open {
                    r[marks[1]] = open;
                }
                r[marks[usize::from(!last)]] = named;
            }
            ack = true;
        }
        "adopt-session" => {
            if s.remote_room(r) {
                return Err("FORBIDDEN");
            }
            let root = root.ok_or("PROJECT_MISSING")?;
            require_project(root)?;
            details = Some(adopt(root, r, input)?);
        }
        "compact" | "memory" | "markdown-memory" | "rules" => {
            let writes = root.is_some() && (c.action != "compact" || input["saveToFile"] == true);
            if writes {
                if !s.edits {
                    return Err("EDIT_DISABLED");
                }
                if !s.folders.idle() {
                    return Err(s.held(&s.project));
                }
                require_project(&s.project)?;
            }
            if c.action == "compact" {
                if let Some((revision, summary)) = llm {
                    if revision != s.revision {
                        return Err("STALE_RUN");
                    }
                    r["compactedMemory"] = summary;
                } else {
                    compact(r);
                }
                if writes && r["compactedMemory"]["summary"].is_string() {
                    save_memory(
                        &s.project,
                        r["compactedMemory"]["summary"].as_str().ok_or(INVALID)?,
                        r["name"].as_str().ok_or(INVALID)?,
                    )?;
                    saved = true;
                }
            } else {
                details = Some(memory_change(root, r, c.action, input)?);
            }
        }
        _ => return Err("UNKNOWN_ROUTE"),
    }
    s.commit_room(id, draft)?;
    if ack {
        return acknowledged(s, id);
    }
    let mut output = view(s, id)?;
    if let Some(mut result) = details {
        result["room"] = output;
        return Ok(result);
    }
    if c.action == "compact" {
        output["savedToFile"] = json!(saved);
    }
    Ok(output)
}

pub(in crate::studio) fn has_gh_account(room: &Value) -> bool {
    !room["ghAccount"].is_null() && room["ghAccount"] != ""
}

async fn compact_llm(c: &Call<'_>) -> Option<(u64, Value)> {
    let (root, revision, agent, prompt, count, options) = {
        let s = c.entry.app.lock().ok()?;
        let r = room(&s, c.room).ok()?;
        if r["demo"] == true
            || s.active.contains_key(c.room)
            || s.fault
            || !s.idle()
            || (c.body["saveToFile"] == true && !s.edits)
        {
            return None;
        }
        let messages: Vec<_> = rows(&r["messages"]).iter().filter(|m| visible(m)).collect();
        let count = messages.len().saturating_sub(12);
        if count == 0 {
            return None;
        }
        let agent = coordinator(r);
        let enabled = rows(&r["enabledAgents"]);
        let agent = if enabled.is_empty() || enabled.iter().any(|v| v == agent) {
            agent
        } else {
            enabled[0].as_str()?
        };
        if !matches!(agent, "codex" | "claude") {
            return None;
        }
        let mut prompt = String::from(
            "다음 대화 기록을 이전 맥락으로 쓸 수 있게 한국어로 요약하세요. 파일을 수정하거나 도구를 호출하지 마세요. 목표, 결정, 변경 파일과 남은 문제를 1800자 내로 정리하세요.\n",
        );
        for m in messages[..count].iter().rev().take(32).rev() {
            prompt.push_str(&format!(
                "[{}] {}\n",
                m["author"].as_str().unwrap_or("system"),
                short(m["text"].as_str()?, 240)
            ));
        }
        (
            s.project(),
            s.revision,
            agent.to_owned(),
            prompt,
            count,
            crate::agent::Options {
                isolate_gh: has_gh_account(r),
                records: s.file.parent().map(PathBuf::from),
                no_web_search: true,
                ..Default::default()
            },
        )
    };
    require_project(&root).ok()?;
    let (profile, _) = crate::profiles::active_dir(&agent).ok()?;
    let inputs = crate::media::Inputs::prepare(&root, &Value::Null).ok()?;
    let resources = crate::agent::Resources {
        registered: &root,
        options,
        inputs: &inputs,
        mcp: None,
        profile: Some(&profile),
    };
    let (_stop, rx) = tokio::sync::watch::channel(false);
    let reply = tokio::time::timeout(
        std::time::Duration::from_secs(45),
        crate::agent::execute(&agent, &root, false, &prompt, resources, rx, |_| {}),
    )
    .await
    .ok()?
    .ok()?;
    let summary: String = reply.text.trim().chars().take(2400).collect();
    if summary.is_empty() || contains_key(&summary) {
        return None;
    }
    Some((
        revision,
        json!({"summary":summary,"coveredCount":count,"mode":"llm","author":agent,"updatedAt":now()}),
    ))
}

pub(super) async fn route(c: &Call<'_>) -> Option<Result<Value>> {
    if !c.room.is_empty() && c.method == "GET" && c.action == "sibling-repos" {
        return Some(sibling_repos(c).await);
    }
    if c.path == "/api/rooms" {
        if c.method == "GET" {
            let checked = c.projects.recheck().await;
            return Some(checked.and_then(|()| list(c.projects)));
        }
        if c.method != "POST" {
            return Some(Err("METHOD"));
        }
    } else if c.room.is_empty()
        || !matches!(
            (c.method, c.action),
            ("GET", "memory" | "markdown-memory" | "external-sessions")
                | (
                    "POST",
                    "config"
                        | "settings"
                        | "rename"
                        | "reset-session"
                        | "ack-failure"
                        | "seen"
                        | "delete"
                        | "adopt-session"
                        | "memory"
                        | "markdown-memory"
                        | "rules"
                        | "compact"
                )
        )
    {
        return None;
    }
    if c.method == "GET" && matches!(c.action, "memory" | "markdown-memory") {
        let snapshot = c.entry.app.lock().map_err(|_| "STATE").and_then(|s| {
            let r = room(&s, c.room)?;
            let root = (!workspace(&s, r).is_empty()).then(|| s.project());
            Ok((
                root,
                fields(r, "demo sessionMemory compactedMemory autoSessionMemory"),
            ))
        });
        let (root, record) = match snapshot {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        let summary = c.action == "memory";
        let result = super::project_read(move || {
            if let Some(dir) = &root {
                require_project(dir)?;
            }
            if summary {
                Ok(memory(root.as_deref(), &record))
            } else {
                markdown(root.as_deref(), &record)
            }
        })
        .await;
        return Some(result);
    }
    if c.action == "external-sessions" {
        let root = c.entry.app.lock().map_err(|_| "STATE").and_then(|s| {
            let r = room(&s, c.room)?;
            if workspace(&s, r).is_empty() || s.remote_room(r) {
                return Ok(None);
            }
            require_project(&s.project)?;
            Ok(Some((s.project(), r.clone())))
        });
        return Some(match root {
            Ok(Some((root, r))) => tokio::task::spawn_blocking(move || external(&root, &r))
                .await
                .map_err(|_| "STATE"),
            Ok(None) => Ok(json!({"sessions":[]})),
            Err(e) => Err(e),
        });
    }
    if c.method == "POST" && matches!(c.action, "settings" | "config") {
        if let Some(path) = c.body.get("workspace") {
            return Some(change_workspace(c, path));
        }
    }
    let llm = if c.action == "compact" && c.body["useLlm"] != false {
        compact_llm(c).await
    } else {
        None
    };
    Some(
        c.entry
            .app
            .lock()
            .map_err(|_| "STATE")
            .and_then(|mut s| handle(&mut s, c, llm)),
    )
}

// Moving a general room into a project crosses two independent atomic stores.
// Stage the complete destination first. Source deletion is the commit point.
// Recovery never removes a source record or overwrites a destination room.
const PENDING: &str = "nativePendingRoomMove";

fn finish_move(s: &mut Studio, publish: bool) -> Result<()> {
    let mut data = s.data.clone();
    let pending = data
        .as_object_mut()
        .ok_or("INVALID_STORE")?
        .shift_remove(PENDING)
        .ok_or("INVALID_STORE")?;
    if publish {
        if pending["room"]["workspace"] != ""
            && pending["room"]["workspace"].as_str() != s.project.to_str()
        {
            return Err("WRONG_PROJECT");
        }
        let list = data["rooms"].as_array_mut().ok_or("INVALID_STORE")?;
        if list.iter().any(|r| r["id"] == pending["room"]["id"]) {
            return Err("AMBIGUOUS_ROOM");
        }
        list.insert(0, pending["room"].clone());
        quorum_store::validate_data(&data).map_err(|_| "INVALID_STORE")?;
    }
    s.commit(data)
}

pub(crate) fn recover_moves(projects: &Projects) -> Result<()> {
    let all = projects.entries()?;
    for entry in &all {
        let (source, id) = {
            let s = entry.app.lock().map_err(|_| "STATE")?;
            let Some(pending) = s.data.get(PENDING) else {
                continue;
            };
            (
                pending["from"].as_str().ok_or("INVALID_STORE")?.to_owned(),
                pending["room"]["id"]
                    .as_str()
                    .ok_or("INVALID_STORE")?
                    .to_owned(),
            )
        };
        let mut publish = None;
        for other in &all {
            if std::sync::Arc::ptr_eq(other, entry) {
                continue;
            }
            let s = other.app.lock().map_err(|_| "STATE")?;
            if s.project.to_str() == Some(&source) {
                publish = Some(room(&s, &id).is_err());
            }
        }
        // Without the source nobody knows how far the move came.
        let Some(publish) = publish else { continue };
        let mut target = entry.app.lock().map_err(|_| "STATE")?;
        finish_move(&mut target, publish)?;
    }
    Ok(())
}

fn copy_attachments(src: &Studio, dst: &Studio, r: &Value) -> Result<()> {
    let mut seen = HashSet::new();
    let media = std::iter::once(r)
        .chain(rows(&r["tasks"]))
        .flat_map(|owner| rows(&owner["messages"]))
        .flat_map(|m| rows(&m["nativeMedia"]))
        .chain(rows(&r["nativeUploads"]));
    for attachment in media {
        let id = attachment["id"].as_str().ok_or("MEDIA_ID")?;
        if !seen.insert(id) {
            continue;
        }
        let mut file = crate::media::Source::native(&src.media_root(), id)?;
        if crate::document::format(attachment).is_some() {
            crate::document::verify(&mut file, attachment)?;
        } else {
            file.format(false)?;
        }
        let hash = file.digest()?;
        let destination = dst.media_root();
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&destination)
            .map_err(|_| "MEDIA_DIR")?;
        match quorum_files::create_from_reader(&destination.join(id), file.size, file) {
            Ok(()) => (),
            Err("NOT_EMPTY")
                if crate::media::Source::native(&destination, id)?.digest()? == hash => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn transfer(
    src: &mut Studio,
    dst: &mut Studio,
    id: &str,
    body: &Value,
    path: &str,
) -> Result<Value> {
    if !src.idle()
        || !dst.idle()
        || src.shared_rooms.iter().any(|v| v == id)
        || src.data.get(PENDING).is_some()
        || dst.data.get(PENDING).is_some()
    {
        return Err("BUSY");
    }
    src.retry_persistence()?;
    dst.retry_persistence()?;
    require_project(&dst.project)?;
    if !path.is_empty() && dst.project.to_str() != Some(path) {
        return Err("WRONG_PROJECT");
    }
    let mut r = room(src, id)?.clone();
    if r["demo"] == true || room(dst, id).is_ok() {
        return Err(INVALID);
    }
    let started = !rows(&r["messages"]).is_empty()
        || !rows(&r["tasks"]).is_empty()
        || r["plan"].is_object()
        || r["nativeRun"].is_object()
        || r["run"].is_object();
    if started {
        if !workspace(src, &r).is_empty() || path.is_empty() {
            return Err("WRONG_PROJECT");
        }
        if body["confirmNewSessions"] != true {
            return Err("CONFIRM_REQUIRED");
        }
    }
    if !rows(&r["nativeAutomations"]).is_empty()
        || !rows(&r["nativeCheckpoints"]).is_empty()
        || !rows(&r["savedTrees"]).is_empty()
        || r["nativeRun"]["worktree"].is_object()
        || r["followup"].is_object()
        || !rows(&r["prerequisites"]).is_empty()
        || rows(&src.data["sessionThreads"])
            .iter()
            .any(|t| rows(&t["parties"]).iter().any(|v| v == id))
        || rows(&r["messages"]).iter().any(|m| m["author"] == "mail")
    {
        return Err("BUSY");
    }

    if r["nativeRun"].is_object() {
        r["run"] = run(&r);
    }
    let mut archived = json!({"workspace":workspace(src,&r),"at":now()});
    for key in [
        "allowTestShell",
        "fullAccess",
        "computerUse",
        "sessions",
        "contexts",
        "accountSessions",
        "nativeSessions",
        "nativeRun",
    ] {
        if let Some(value) = r.as_object_mut().ok_or("INVALID_STORE")?.shift_remove(key) {
            archived[key] = value;
        }
    }
    let mut tasks = json!({});
    for task in r["tasks"].as_array_mut().ok_or("INVALID_STORE")? {
        let key = task["id"].as_str().ok_or("INVALID_STORE")?.to_owned();
        for field in ["session", "accountSessions", "context", "nativeSession"] {
            if let Some(saved) = task
                .as_object_mut()
                .ok_or("INVALID_STORE")?
                .shift_remove(field)
            {
                tasks[&key][field] = saved;
            }
        }
    }
    archived["tasks"] = tasks;
    if r["previousSessions"].is_null() {
        r["previousSessions"] = json!([]);
    }
    r["previousSessions"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .push(archived);
    r["sessions"] = json!({});
    r["workspace"] = json!(path);
    for field in [
        "verifyCommand",
        "verifyLimit",
        "ghAccount",
        "autoResumeOnLimit",
        "parallelWorktrees",
        "relatedWorkspaces",
        "allowSiblingRepos",
        "nativeClassicVerify",
        "nativeClassicParallel",
        "nativeClassicAccess",
        "nativeClassicHostGrant",
        "nativeClassicResume",
        "nativeClassicRelated",
        "nativeScheduleScope",
    ] {
        r.as_object_mut()
            .ok_or("INVALID_STORE")?
            .shift_remove(field);
    }
    // An old form may contain a grant for the source workspace. Moving the
    // conversation never applies that authority to a different destination.
    let mut changed = body.clone();
    let fields = changed.as_object_mut().ok_or(INVALID)?;
    fields.shift_remove("verifyCommand");
    fields.shift_remove("parallelWorktrees");
    fields.shift_remove("autoResumeOnLimit");
    fields.shift_remove("relatedWorkspaces");
    fields.shift_remove("allowSiblingRepos");
    settings(&mut r, &changed, dst.edits && !path.is_empty())?;
    copy_attachments(src, dst, &r)?;
    let mut next = dst.data.clone();
    next[PENDING] = json!({"from":src.project,"room":r});
    dst.commit(next)?;
    let mut from = src.data.clone();
    from["rooms"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .retain(|r| r["id"] != id);
    src.commit(from)?;
    finish_move(dst, true)?;
    view(dst, id)
}

fn change_workspace(c: &Call<'_>, proposed: &Value) -> Result<Value> {
    let input = text(proposed, 2500)?;
    let target = if input.is_empty() {
        c.root.parent().ok_or("PROJECT_MISSING")?.join("general")
    } else if let Some(value) = input.strip_prefix("~/") {
        crate::tools::home()?.join(value)
    } else {
        PathBuf::from(input)
    };
    let path = if input.is_empty() {
        ""
    } else {
        target.to_str().ok_or(INVALID)?
    };
    if !target.is_absolute() {
        return Err("PROJECT_MISSING");
    }
    let current = {
        let s = c.entry.app.lock().map_err(|_| "STATE")?;
        workspace(&s, room(&s, c.room)?).to_owned()
    };
    if current == path {
        let mut s = c.entry.app.lock().map_err(|_| "STATE")?;
        return handle(&mut s, c, None);
    }
    for p in c.projects.entries()? {
        if std::sync::Arc::ptr_eq(&p.app, &c.entry.app) {
            continue;
        }
        if p.app.lock().map_err(|_| "STATE")?.project != target {
            continue;
        }
        let mut src = c.entry.app.lock().map_err(|_| "STATE")?;
        let mut dst = p.app.try_lock().map_err(|_| "BUSY")?;
        return transfer(&mut src, &mut dst, c.room, c.body, path);
    }
    Err(c.projects.absence(&target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn fixture() -> (tempfile::TempDir, Projects) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let paths = [root.join("general"), root.join("project")];
        for path in &paths {
            fs::create_dir(path).unwrap();
        }
        let projects = Projects::from_args(&root.join("data"), paths.into(), false, None).unwrap();
        (tmp, projects)
    }

    #[test]
    fn a_number_of_hidden_files_is_shown_but_nothing_that_is_hidden() {
        let shown =
            public_value(&json!({"files":{"count":1,"hidden":2},"row":{"text":"a","hidden":true}}));
        assert_eq!(shown, json!({"files":{"count":1,"hidden":2}}));
    }

    #[test]
    fn projections_merge_activity_without_exposing_private_rows_or_profile_ids() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let general = &entries[0].app;
        let project = &entries[1].app;
        create(&mut general.lock().unwrap(), &json!({"name":"일반"})).unwrap();
        {
            let mut s = project.lock().unwrap();
            let mut next = s.data.clone();
            next["rooms"] = json!([{
                "id":"r","name":"테스트","workspace":"/private-untrusted","coordinator":"claude","fullAccess":true,
                "sessions":{"claude":"secret-value"},"accountSessions":{"codex":{"team":"secret-value"}},
                "followup":{"content":"secret-value"},"nativeCheckpoints":[{"path":"secret-value"}],
                "messages":[{"id":"1","author":"user","text":"a","at":"2026-10-20"},
                    {"id":"2","author":"codex","text":"b","nativeBatch":"batch","nativeUsage":{"token":"secret-value"}},
                    {"text":"secret-value","hidden":true},{"text":"secret-value","internal":true},
                    {"author":"mail","text":"secret-value"}],
                "tasks":[{"id":"job","status":"running","session":"secret-value","messages":[{"private":true,"text":"secret-value"}]}],
                "nativeRun":{"id":"run","status":"running","batch":"batch","startedAt":"2026-10-21","profiles":{"claude":"secret-value"},
                    "steps":[{"agent":"claude","taskId":"job"}]},
                "history":[{"id":"old","sessionId":"secret-value"}]
            }]);
            s.commit(next).unwrap();
            let (stop, _) = tokio::sync::watch::channel(false);
            s.active.insert(
                "r".to_string(),
                crate::studio::Live {
                    streams: [(0, "stream".to_string())].into(),
                    ..crate::studio::Live::new(stop)
                },
            );
            let projected = view(&s, "r").unwrap();
            assert!(!projected.to_string().contains("secret-value"));
            let first = Frame::read(&mut s, "r").unwrap();
            assert_eq!(first.encode().unwrap().flatten(), projected.to_string());
            s.active
                .get_mut("r")
                .unwrap()
                .streams
                .insert(0, "updated".into());
            let second = Frame::read(&mut s, "r").unwrap();
            assert!(first.same_history(&second));
            assert_eq!(
                serde_json::from_str::<Value>(&second.encode().unwrap().flatten()).unwrap(),
                view(&s, "r").unwrap()
            );
            let mut next = s.data.clone();
            next["rooms"][0]["messages"][0]["text"] = json!("changed");
            s.commit(next).unwrap();
            let third = Frame::read(&mut s, "r").unwrap();
            assert!(!second.same_history(&third));
            assert_eq!(
                serde_json::from_str::<Value>(&third.encode().unwrap().flatten()).unwrap()["messages"]
                    [0]["text"],
                "changed"
            );
            assert_eq!(projected["workspace"], json!(s.project));
            assert_eq!(projected["sessions"], json!({"claude":true,"codex":true}));
            assert_eq!(projected["fullAccess"], false);
            assert_eq!(rows(&projected["messages"]).len(), 3);
            assert_eq!(projected["messages"][1]["runId"], "run");
            assert_eq!(projected["messages"][2]["pending"], true);
            assert_eq!(projected["tasks"][0]["messages"][0]["text"], "stream");
            assert_eq!(s.data["rooms"][0]["sessions"]["claude"], "secret-value");
            assert_eq!(s.data["rooms"][0]["workspace"], "/private-untrusted");
        }
        let summaries = list(&p).unwrap();
        assert_eq!(rows(&summaries).len(), 2);
        assert!(!summaries.to_string().contains("secret-value"));
        assert!(
            rows(&summaries)
                .iter()
                .any(|v| v["workspace"] == "" && v["name"] == "일반")
        );
        assert!(
            rows(&summaries)
                .iter()
                .any(|v| v["status"] == "running" && v["coordinator"] == "claude")
        );
    }

    #[test]
    fn transcript_reuse_does_not_cache_edit_capabilities() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        s.edits = true;
        let body = json!({"name":"Test", "workspace":s.project});
        let room = create(&mut s, &body).unwrap();
        let id = room["id"].as_str().unwrap();
        let first = Frame::read(&mut s, id).unwrap();
        assert_eq!(first.current["nativeEditable"], true);
        s.edits = false;
        let second = Frame::read(&mut s, id).unwrap();
        assert!(first.same_history(&second));
        assert_eq!(second.current["nativeEditable"], false);
        assert_eq!(second.current["effectiveRelatedWorkspaces"], json!([]));
    }

    #[test]
    fn attention_matches_scope_and_ack_is_bound_to_one_run() {
        let mut r = json!({"tasks":[{"id":"a","status":"error"},{"id":"b","status":"blocked"}]});
        let mut current = json!({"id":"run","status":"partial","taskIds":["b"]});
        assert_eq!(attention(&r, &current), (Some("review"), 1));
        r["acknowledgedFailureRunId"] = json!("run");
        assert_eq!(attention(&r, &current), (None, 0));
        current["id"] = json!("other");
        current["taskIds"] = json!(["a", "b"]);
        assert_eq!(attention(&r, &current), (Some("failed"), 0));
        current["status"] = json!("running");
        current["mcpPermissions"] = json!([{"id":"approval"}]);
        assert_eq!(attention(&r, &current), (Some("approval"), 0));
        current["status"] = json!("stopped");
        assert_eq!(attention(&r, &current), (None, 0));
    }

    #[test]
    fn an_older_record_is_not_done_when_its_own_check_failed() {
        for (record, expected) in [
            (json!({"status":"done"}), "done"),
            (json!({"status":"done","verification":{"ok":true}}), "done"),
            (
                json!({"status":"done","verification":{"ok":false}}),
                "needs_fix",
            ),
            (
                json!({"status":"done","quality":{"ok":false,"files":[]}}),
                "needs_fix",
            ),
            (
                json!({"status":"done","verification":{"ok":false,"status":"not_run"}}),
                "unverified",
            ),
            (json!({"status":"stopped"}), "stopped"),
            (
                json!({"status":"stopped","error":"INTERRUPTED"}),
                "interrupted",
            ),
            (json!({"status":"stopped","error":"RESTORED"}), "reverted"),
            (json!({"status":"error","error":"RESTORED"}), "failed"),
            (
                json!({"status":"done","verification":{"ok":false},"outcome":{"state":"accepted"}}),
                "accepted",
            ),
        ] {
            let room = json!({"run":record});
            assert_eq!(
                state(&room, &run(&room), &Value::Null),
                expected,
                "{record}"
            );
        }
    }

    #[test]
    fn a_session_stopped_by_a_limit_says_when_it_ends() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let s = entries[1].app.lock().unwrap();
        let end = "2026-12-23T10:00:00Z";
        let run = |id: &str, state: &str, cause: &str| {
            json!({"id":id,"mode":"work","status":if state == "failed" { "error" } else { "done" },
                "outcome":{"state":state,"cause":cause,"resetAt":end}})
        };
        let listed = |current: Value, open: Value| {
            limit(&current, &open, state_of(&json!({}), &current, &open))
                .map(|outcome| outcome["resetAt"].as_str().unwrap_or("unknown").to_owned())
        };
        let limit = run("a", "failed", "quota");
        assert_eq!(listed(limit.clone(), Value::Null).as_deref(), Some(end));
        let mut endless = limit.clone();
        endless["outcome"]["resetAt"] = Value::Null;
        assert_eq!(
            listed(endless.clone(), Value::Null).as_deref(),
            Some("unknown")
        );
        // A question that was answered later does not hide it.
        let answered = run("b", "answered", "");
        assert_eq!(listed(answered, limit.clone()).as_deref(), Some(end));
        // What came after it needs the user for another reason.
        assert_eq!(listed(run("b", "failed", "timeout"), limit.clone()), None);
        assert_eq!(listed(run("a", "unverified", "quota"), Value::Null), None);
        assert_eq!(listed(json!({"status":"running"}), limit.clone()), None);
        let mut room = json!({"id":"r","name":"R","messages":[],"tasks":[],"run":limit});
        let row = summary(&s, &room);
        assert_eq!(
            (&row["limited"], &row["resetAt"]),
            (&json!(true), &json!(end))
        );
        // It is no failure either when nobody knows the end of the limit.
        room["run"] = endless;
        let row = summary(&s, &room);
        assert_eq!(row["limited"], true);
        assert!(row.get("resetAt").is_none());
        room["run"] = run("a", "failed", "timeout");
        let row = summary(&s, &room);
        assert!(row.get("limited").is_none() && row.get("resetAt").is_none());
    }

    #[test]
    fn a_session_from_another_host_keeps_the_state_of_its_last_run() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let s = entries[1].app.lock().unwrap();
        let listed = |room: &Value| {
            let row = summary(&s, room);
            let field = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
            (field("state"), field("status"), row["seen"] == true)
        };
        let failed = json!({"id":"b","mode":"work","status":"error","error":"QUOTA_LIMIT"});
        let earlier = json!({"id":"a","mode":"work","status":"done"});
        // That host keeps an ended run in both places.
        let mut room = json!({"id":"r","name":"R","messages":[],"tasks":[],"run":failed,"history":[earlier,failed]});
        assert_eq!(listed(&room), ("failed".into(), "error".into(), false));
        // A paired device cannot read the list of projects and orders them by this.
        assert!(summary(&s, &room)["createdAt"].is_null());
        room["createdAt"] = json!("2026-01-01T00:00:00Z");
        assert_eq!(summary(&s, &room)["createdAt"], room["createdAt"]);
        room["seenRunId"] = json!("b");
        assert_eq!(listed(&room), ("failed".into(), "error".into(), true));
        // A run of this host came after it and is not the current one any more.
        for (copy, state) in [
            (json!("kept"), "idle"),
            (json!("discarded"), "idle"),
            (Value::Null, "blocked"),
        ] {
            let later = json!({"id":"c","status":"error","error":"TASK_BLOCKED","copy":copy});
            room["history"] = json!([earlier, failed, later]);
            assert_eq!(listed(&room), (state.into(), String::new(), true));
        }
        // A session from a file has its runs in the history only. The page has no
        // current run to report as seen, so these must not count as news.
        room["run"] = Value::Null;
        for (record, state) in [
            (json!({"id":"b","status":"blocked"}), "blocked"),
            (
                json!({"id":"b","status":"done","outcome":{"state":"unverified"}}),
                "unverified",
            ),
            (
                json!({"id":"b","status":"done","awaitingReply":true}),
                "done",
            ),
            (json!({"id":"b","status":"done","private":true}), "idle"),
        ] {
            room["history"] = json!([earlier, record]);
            assert_eq!(
                listed(&room),
                (state.into(), String::new(), true),
                "{record}"
            );
        }
        room["history"] = json!([]);
        assert_eq!(listed(&room).0, "idle");
    }

    #[test]
    fn a_list_row_says_when_the_user_last_asked_and_not_what_came_after() {
        let at = |m: &str| format!("2026-01-01T00:{m}:00Z");
        let mut room = json!({"createdAt":at("00"),"messages":[],"tasks":[]});
        assert_eq!(requested_at(&room), at("00"));
        room["messages"] =
            json!([{"author":"user","at":at("01")},{"author":"claude","at":at("02")}]);
        assert_eq!(requested_at(&room), at("01"));
        // None of these is a new request of the user.
        for (n, extra) in [
            json!({"author":"user","steering":true}),
            json!({"author":"user","automationId":"job"}),
            json!({"author":"user","followupId":"next"}),
            json!({"author":"user","relayed":true}),
            json!({"author":"user","hidden":true}),
            json!({"author":"mail"}),
            json!({"author":"system"}),
        ]
        .into_iter()
        .enumerate()
        {
            let mut later = extra;
            later["at"] = json!(at(&format!("1{n}")));
            room["messages"].as_array_mut().unwrap().push(later);
            assert_eq!(requested_at(&room), at("01"));
        }
        // What was asked in the window of one task counts too.
        room["tasks"] = json!([{"messages":[{"author":"user","at":at("20")}]},
            {"private":true,"messages":[{"author":"user","at":at("30")}]}]);
        assert_eq!(requested_at(&room), at("20"));
        room["messages"]
            .as_array_mut()
            .unwrap()
            .push(json!({"author":"user","at":at("40")}));
        assert_eq!(requested_at(&room), at("40"));
    }

    #[test]
    fn a_row_is_settled_when_no_open_run_of_it_is_left() {
        let is = |room: &Value, open: &Value| {
            let current = run(room);
            settled(room, &current, open, &state(room, &current, open))
        };
        for (ended, state) in [
            (json!({"status":"error"}), "failed"),
            (json!({"status":"blocked"}), "blocked"),
            (
                json!({"status":"stopped","error":"INTERRUPTED"}),
                "interrupted",
            ),
        ] {
            let mut room = json!({"run":ended});
            room["run"]["id"] = json!("last");
            assert_eq!(super::state(&room, &run(&room), &Value::Null), state);
            assert!(!is(&room, &Value::Null), "{state}");
            room["acknowledgedFailureRunId"] = json!("last");
            assert!(is(&room, &Value::Null), "{state}");
            // The next run needs a decision of its own.
            room["run"]["id"] = json!("next");
            assert!(!is(&room, &Value::Null), "{state}");
        }
        // Earlier work is still open behind a later answer or a later failure.
        let open = json!({"id":"work","status":"error","outcome":{"state":"failed"}});
        let mut room = json!({"run":{"id":"talk","status":"done","outcome":{"state":"answered"}}});
        assert!(!is(&room, &open));
        room["acknowledgedFailureRunId"] = json!("work");
        assert!(is(&room, &open));
        room["run"] = json!({"id":"talk","status":"error"});
        assert!(!is(&room, &open));
        room["acknowledgedFailureRunId"] = json!("talk");
        assert!(!is(&room, &open));
        room["acknowledgedOpenRunId"] = json!("work");
        assert!(is(&room, &open));
        // A record that is only in the history has no button left to press.
        let kept = json!({"history":[{"id":"old","status":"stopped","error":"INTERRUPTED"}]});
        assert!(is(&kept, &Value::Null));
        // An answer that is still missing or a good result is not settled work.
        for ended in [
            json!({"status":"done"}),
            json!({"status":"done","awaitingReply":true}),
            json!({"status":"running"}),
        ] {
            let mut room = json!({"run":ended,"acknowledgedFailureRunId":"last"});
            room["run"]["id"] = json!("last");
            assert!(!is(&room, &Value::Null), "{room}");
        }
    }

    #[test]
    fn old_blocked_records_project_as_held_without_affecting_active_approvals() {
        let mut r = json!({"id":"r","nativeRun":{"id":"batch","classic":true,
            "status":"failed","error":"TASK_BLOCKED","steps":[
                {"status":"failed","agent":"codex","taskId":"a","resultStatus":"blocked","blockedReason":"external","blockedNeed":"userAction"},
                {"status":"waiting","agent":"anti","taskId":"b"}
            ]},"tasks":[{"id":"a","status":"blocked","blockedReason":"external","blockedNeed":"userAction"},
                {"id":"b","status":"blocked","blockedReason":"dependency"}],
            "messages":[{"id":"m","runId":"batch","author":"codex","error":true,"blockedReason":"external",
                "blockedNeed":"userAction","text":"기존 메시지 (TASK_BLOCKED)","failure":{"retryable":false,"kind":"approval"}}]});
        let current = run(&r);
        assert_eq!(attention(&r, &current), (Some("blocked"), 1));
        let notice = messages("r", &r, &r);
        assert_eq!(notice[0]["failure"]["kind"], "external");
        assert_eq!(notice[0]["failure"]["retryable"], false);
        assert_eq!(r["messages"][0]["failure"]["kind"], "approval");
        let mut previous = current.clone();
        previous["status"] = json!("error");
        previous["progress"]["codex"]["kind"] = json!("queued");
        previous
            .as_object_mut()
            .unwrap()
            .shift_remove("blockedReason");
        let archived = archived_run(&previous);
        assert_eq!(archived["status"], "blocked");
        assert_eq!(archived["failure"]["kind"], "external");
        assert_eq!(archived["progress"]["codex"]["kind"], "blocked");
        assert_eq!(archived["progress"]["codex"]["taskId"], "a");
        r["acknowledgedFailureRunId"] = json!("batch");
        assert_eq!(attention(&r, &current), (None, 0));
    }

    #[test]
    fn terminal_board_preserves_goals_and_replaces_automatic_notices() {
        let mut r = json!({"messages":[
            {"author":"user","runId":"a","text":"이번 주 카드 이동 기능 테스트를 점검해 주세요"},
            {"author":"codex","runId":"a","questions":["데스크톱부터 점검할까요?","데스크톱부터 점검할까요"]},
            {"author":"codex","runId":"a","questions":["비공개 질문"],"private":true}],
            "tasks":[{"id":"t","title":"카드 테스트","status":"done"}],
            "nativeRun":{"id":"a","classic":true,"status":"done","awaitingReply":true,"steps":[{"agent":"codex","taskId":"t","status":"done"}]}});
        finish_memory(&mut r);
        assert_eq!(r["brief"]["goal"], r["messages"][0]["text"]);
        assert_eq!(r["brief"]["done"], json!(["카드 테스트"]));
        assert_eq!(r["brief"]["next"], json!(["데스크톱부터 점검할까요?"]));
        assert!(!r["sessionMemory"].to_string().contains("비공개"));
        let prior = r["sessionMemory"].clone();
        r["nativeRun"] = json!({"id":"b","classic":true,"status":"failed"});
        finish_memory(&mut r);
        assert_eq!(r["brief"]["next"], json!([]));
        assert_eq!(rows(&r["brief"]["blocked"]).len(), 1);
        assert_eq!(r["sessionMemory"], prior);
        r["nativeRun"] = json!({"id":"c","classic":true,"status":"done"});
        finish_memory(&mut r);
        assert_eq!(r["brief"]["blocked"], json!([]));
        let before = r.clone();
        r["nativeRun"] = json!({"id":"d","classic":true,"status":"stopped","target":"t"});
        finish_memory(&mut r);
        assert_eq!(r["brief"], before["brief"]);
        assert_eq!(r["sessionMemory"], before["sessionMemory"]);
        r["nativeRun"] =
            json!({"id":"e","classic":true,"status":"done","automationId":"scheduled"});
        finish_memory(&mut r);
        assert_eq!(r["brief"], before["brief"]);
        assert_eq!(r["sessionMemory"], before["sessionMemory"]);
    }

    #[test]
    fn demo_requires_explicit_seed_and_never_persists_shared_memory() {
        let mut demo = seed_demo();
        assert_eq!(demo["demo"], true);
        assert_eq!(demo["workspace"], "");
        assert_eq!(rows(&demo["tasks"]).len(), 2);
        assert_eq!(rows(&demo["messages"]).len(), 4);
        demo["nativeRun"] = json!({"id":"a","classic":true,"status":"stopped"});
        finish_memory(&mut demo);
        assert_eq!(demo["brief"]["runId"], "a");
        assert!(demo.get("sessionMemory").is_none());
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        s.data["rooms"] = json!([demo]);
        let snapshot = s.data.clone();
        assert_eq!(view(&s, "demo").unwrap()["workspace"], "");
        assert_eq!(summary(&s, &s.data["rooms"][0])["demo"], true);
        assert_eq!(s.data, snapshot);
    }

    #[test]
    fn explicit_rules_sync_only_user_supplied_text_and_respect_opt_out() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        save_doc(&root, "memory.md", "수동 기록").unwrap();
        let mut r = json!({"id":"one","workspace":root,"messages":[],"sessionMemory":{"notes":[
            {"text":"비공개","private":true},{"text":"이전 프로젝트"}]}});
        let rule = json!({"rule":"문서에 점검 날짜를 기록해 주세요"});
        assert_eq!(
            save_rule(Some(&root), &mut r, &rule).unwrap()["memorySynced"],
            true
        );
        let first = document(&root, "memory.md").unwrap();
        assert!(first.starts_with("수동 기록"));
        assert!(!first.contains("비공개") && !first.contains("이전 프로젝트"));
        assert!(first.contains(rule["rule"].as_str().unwrap()));
        assert_eq!(
            save_rule(Some(&root), &mut r, &rule).unwrap()["duplicate"],
            true
        );
        assert_eq!(document(&root, "memory.md").unwrap(), first);
        assert_eq!(rows(&r["sessionMemory"]["notes"]).len(), 3);
        assert_eq!(r["sessionMemory"]["notes"][2]["category"], "constraint");
        assert!(
            !r["sessionMemory"]["summary"]
                .as_str()
                .unwrap()
                .contains("비공개")
        );
        r["autoSessionMemory"] = json!(false);
        let previous = r["sessionMemory"].clone();
        save_rule(Some(&root), &mut r, &json!({"rule":"다음 규칙"})).unwrap();
        assert_eq!(r["sessionMemory"], previous);
        assert_eq!(document(&root, "memory.md").unwrap(), first);
        let mut general = json!({"workspace":"","messages":[]});
        save_rule(None, &mut general, &rule).unwrap();
        assert!(
            markdown(None, &general).unwrap()["memory"]["content"]
                .as_str()
                .unwrap()
                .contains("점검 날짜")
        );
        assert_eq!(
            save_rule(
                None,
                &mut general,
                &json!({"rule":"token=9f86d081884c7d65"})
            ),
            Err(INVALID)
        );
    }

    #[test]
    fn project_commands_have_normalized_headers_and_single_expansion() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let dir = root.join(".quorum/commands");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("Check.MD"),
            "---\r\nmode: WoRK\r\nagent: CODEX\r\n---\r\n명령 본문",
        )
        .unwrap();
        let commands = catalog(&root, false);
        assert_eq!(commands[0]["name"], "check");
        assert_eq!(commands[0]["agent"], "codex");
        assert_eq!(commands[0]["mode"], "work");
        assert!(!project_context(&root, &json!(["check"]), true).contains("명령 본문"));
        assert!(read_entry(&root, dir.join("Check.MD").to_str().unwrap()).is_none());
    }

    #[test]
    fn handoff_records_once_and_never_copies_private_or_disabled_history() {
        let mut r = json!({"id":"one","name":"one","workspace":"/project","messages":[],
            "nativeRun":{"classic":true,"id":"r","status":"done","endedAt":"2026-12-14","workflowId":"w",
                "steps":[{"agent":"codex","taskId":"a","status":"done"},{"agent":"claude","taskId":"b","status":"done"}]},
            "tasks":[{"id":"a","title":"파일 정리","status":"done","workflowId":"w","messages":[{"text":"private-content"}]},
            {"id":"b","title":"password=private-content","status":"done","workflowId":"w","messages":[]} ]});
        r["nativeRun"]["verification"] = json!({"ok":false,"status":"not_run","exitCode":0});
        finish_memory(&mut r);
        finish_memory(&mut r);
        assert_eq!(r["handoffs"][0]["completed"], json!(["파일 정리"]));
        assert_eq!(r["handoffs"][0]["check"], "not_run");
        assert_eq!(r["projectJournal"][0]["count"], 1);
        assert!(!r["sessionMemory"].to_string().contains("private-content"));
        // The same work again, this time unchecked, and a record of it with the old word.
        r["projectJournal"][0]["detail"] = json!("구현 완료 · 미확인");
        r["nativeRun"]["id"] = json!("again");
        r["nativeRun"]["write"] = json!(true);
        r["nativeRun"]["steps"][0]["role"] = json!("work");
        r["nativeRun"]["steps"][0]["write"] = json!(true);
        r["nativeRun"]["proof"] = json!({"status":"unverified"});
        assert_eq!(run(&r)["outcome"]["state"], "unverified");
        finish_memory(&mut r);
        assert_eq!(r["projectJournal"].as_array().unwrap().len(), 1);
        assert_eq!(r["projectJournal"][0]["detail"], "구현 완료 · 검증 안 됨");
        assert_eq!(r["projectJournal"][0]["count"], 2);
        r["autoSessionMemory"] = json!(false);
        r["nativeRun"]["id"] = json!("next");
        finish_memory(&mut r);
        assert_eq!(r["projectJournal"][0]["count"], 2);
        assert_eq!(r["nativeClassicMemoryRun"], "again");
    }

    #[tokio::test]
    async fn classic_routes_persist_only_validated_mutations() {
        let (tmp, projects) = fixture();
        let entries = projects.entries().unwrap();
        let entry = &entries[1];
        let accounts = crate::accounts::Accounts::default();
        let workspace = entry.app.lock().unwrap().project();
        let create_body = json!({"name":"실험","workspace":workspace,"coordinator":"claude","fullAccess":false,"nativeSessions":{"claude":{"id":"untrusted"}}});
        let request = Call {
            owner: "local",
            method: "POST",
            path: "/api/rooms",
            query: "",
            room: "",
            action: "",
            range: "",
            body: &create_body,
            projects: &projects,
            entry,
            accounts: &accounts,
            root: tmp.path(),
        };
        let data = route(&request).await.unwrap().unwrap();
        let id = data["id"].as_str().unwrap();
        assert_eq!(data["fullAccess"], false);
        assert_eq!(data["sessions"], json!({}));
        let path = format!("/api/rooms/{id}/settings");
        let mut request = Call {
            room: id,
            path: &path,
            action: "settings",
            ..request
        };
        let original = entry.app.lock().unwrap().revision;
        let fail = json!({"name":"invalid","workspace":workspace,"fullAccess":true});
        request.body = &fail;
        assert_eq!(route(&request).await.unwrap(), Err("EDIT_DISABLED"));
        assert_eq!(entry.app.lock().unwrap().revision, original);
        let update = json!({"name":"변경","workspace":workspace,"notes":"메모","fullAccess":false,"allowTestShell":false,"verifyCommand":""});
        request.body = &update;
        assert_eq!(route(&request).await.unwrap().unwrap()["name"], "변경");
        let resume = json!({"name":"변경","autoResumeOnLimit":true});
        request.body = &resume;
        let enabled = route(&request).await.unwrap().unwrap();
        assert_eq!(enabled["autoResumeOnLimit"], true);
        assert!(enabled.get("nativeClassicResume").is_none());
        let disabled = json!({"name":"변경","autoResumeOnLimit":false});
        request.body = &disabled;
        assert_eq!(
            route(&request).await.unwrap().unwrap()["autoResumeOnLimit"],
            false
        );
        request.action = "markdown-memory";
        let memory = json!({"kind":"memory","content":"data"});
        request.body = &memory;
        assert_eq!(route(&request).await.unwrap(), Err("EDIT_DISABLED"));
        assert!(!workspace.join(".quorum").exists());
        request.action = "delete";
        assert_eq!(route(&request).await.unwrap().unwrap()["deleted"], id);
        assert_eq!(list(&projects).unwrap(), json!([]));
        assert!(workspace.exists());
    }

    #[test]
    fn a_cut_off_report_that_was_stored_as_json_is_shown_as_text() {
        let end = "요청을 중단했습니다.";
        let row = |text: &str| {
            json!({"author":"codex","interrupted":true,
            "failure":{"kind":"stopped"},"text":format!("{text}\n\n{end}")})
        };
        let mut answer = row("{\"message\":\"예시\"}");
        answer.as_object_mut().unwrap().shift_remove("failure");
        let r = json!({"id":"r","messages":[
            row(r#"{"message":"할인을 고쳤습니다.\n\n확인 중","status":"do"#),
            row(r#"{"status":"done","r"#),
            row(r#"{"name":"shop","message":"asked for"#),
            row("고치는 중입니다."),
            answer,
        ]});
        let shown = messages("r", &r, &r);
        let texts: Vec<_> = rows(&shown).iter().map(|m| m["text"].as_str()).collect();
        assert_eq!(
            texts,
            [
                Some("할인을 고쳤습니다.\n\n확인 중\n\n요청을 중단했습니다."),
                Some(end),
                r["messages"][2]["text"].as_str(),
                r["messages"][3]["text"].as_str(),
                r["messages"][4]["text"].as_str(),
            ]
        );
    }

    #[test]
    fn a_run_names_its_files_that_had_changes_before_it() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        let mut earlier = |start: Value| {
            s.data["rooms"] = json!([{"id":"r","name":"방","messages":[],"tasks":[],"history":[],
                "nativeCheckpoints":[{"batch":"b","index":0,"changes":[
                    {"path":"src/cart.js","kind":"modify"},{"path":"src/coupon.js","kind":"add"}]}],
                "nativeRun":{"id":"last","classic":true,"batch":"b","status":"done","text":"요청",
                    "steps":[],"startFiles":start}}]);
            view(&s, "r").unwrap()["run"]["changes"]["earlier"].clone()
        };
        let start = json!(["docs/memo.md", "src/cart.js"]);
        assert_eq!(earlier(start), json!(["src/cart.js"]));
        assert_eq!(earlier(json!([])), json!([]));
        // Nobody looked, or there were too many.
        assert!(earlier(Value::Null).is_null());
    }

    #[test]
    fn latest_terminal_run_is_linkable_before_the_next_turn() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        s.data["rooms"] = json!([{
            "id":"r","name":"방","messages":[
                {"author":"user","text":"요청","pending":true},
                {"id":"a","author":"agy","text":"메모"},
                {"id":"a","author":"codex","text":"완료","nativeUsage":{"model":"test-model","contextWindow":5000,"contextUsed":12}}],
            "tasks":[{"id":"t","agent":"agy","status":"running","messages":[]}],
            "plan":{"id":"malformed","status":"pending"},
            "handoffs":[{"workflowId":"w"}],
            "history":[{"id":"old","changes":{"kind":"git"},"quality":{},"routing":{"verify":null}}],
            "nativeSessions":{"codex":{"id":"secret"}},
            "nativeRun":{"id":"last","classic":true,"status":"done","text":"요청","steps":[]}
        }]);
        let out = view(&s, "r").unwrap();
        assert_eq!(out["history"][1]["id"], "last");
        assert_eq!(out["history"][0]["changes"]["files"], json!([]));
        assert_eq!(out["history"][0]["routing"], json!({}));
        assert!(out["history"][0]["quality"].is_null());
        assert_eq!(out["messages"][0]["interrupted"], true);
        assert_eq!(out["messages"][1]["author"], "anti");
        assert_ne!(out["messages"][1]["id"], out["messages"][2]["id"]);
        assert_eq!(out["tasks"][0]["status"], "stopped");
        assert_eq!(out["tasks"][0]["agent"], "anti");
        assert!(out["plan"].is_null());
        assert_eq!(out["handoffs"][0]["blocked"], json!([]));
        assert_eq!(out["models"]["codex"]["id"], "test-model");
        assert_eq!(out["contexts"]["codex"]["used"], 12);
        assert_eq!(out["contexts"]["codex"]["limit"], 5000);
        let raw = &mut s.data["rooms"][0];
        assert_eq!(raw["tasks"][0]["status"], "running");
        assert_eq!(rows(&raw["history"]).len(), 1);
        workflow::archive(raw).unwrap();
        reset(raw, &json!({"agent":"codex"})).unwrap();
        let refreshed = view(&s, "r").unwrap();
        assert_eq!(rows(&refreshed["history"]).len(), 2);
        assert!(refreshed["contexts"]["codex"].is_null());
    }

    #[test]
    fn imported_commands_and_parallel_settings_need_a_fresh_grant() {
        let mut r = json!({"id":"r","workspace":"/project","name":"방","verifyCommand":"npm test","parallelWorktrees":true});
        assert_eq!(verification(&r), "");
        assert!(!parallel(&r));
        let disabled = json!({"name":"방","verifyCommand":"","parallelWorktrees":false});
        settings(&mut r, &disabled, true).unwrap();
        assert_eq!(r["verifyCommand"], "npm test");
        assert_eq!(r["parallelWorktrees"], true);
        let enabled = json!({"name":"방","verifyCommand":"cargo test","parallelWorktrees":true});
        assert_eq!(settings(&mut r, &enabled, false), Err("EDIT_DISABLED"));
        assert!(
            settings(
                &mut r,
                &json!({"name":"방","verifyCommand":"cargo test && pwd"}),
                true
            )
            .is_err()
        );
        settings(&mut r, &enabled, true).unwrap();
        assert_eq!(verification(&r), "cargo test");
        assert!(parallel(&r));
        r["verifyCommand"] = json!("npm test");
        assert_eq!(verification(&r), "");
        settings(&mut r, &disabled, true).unwrap();
        assert_eq!(verification(&r), "");
        assert!(!parallel(&r));
    }

    #[test]
    fn auto_resume_uses_fresh_local_consent_not_imported_flags() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        assert!(!s.edits);
        let mut r = json!({"id":"r","name":"방","workspace":s.project,"messages":[],"tasks":[],
            "autoResumeOnLimit":true,"limitRecovery":{"runId":"old"}});
        s.data["rooms"] = json!([r]);
        let projected = view(&s, "r").unwrap();
        assert_eq!(projected["autoResumeOnLimit"], false);
        assert_eq!(projected["nativeResumeAvailable"], true);
        assert_eq!(projected["nativeEditable"], false);
        assert_eq!(s.data["rooms"][0], r);
        let enable = json!({"name":"방","autoResumeOnLimit":true});
        let disable = json!({"name":"방","autoResumeOnLimit":false});
        let marker = json!({"id":uuid(),"roomId":"r","workspace":s.project});
        local_settings(
            &s,
            &mut r,
            &json!({"name":"방","nativeClassicResume":marker}),
        )
        .unwrap();
        assert!(!auto_resume(&r, &s.project));
        local_settings(&s, &mut r, &disable).unwrap();
        assert_eq!(r["autoResumeOnLimit"], true);
        assert!(r.get("nativeClassicResume").is_none());
        assert!(settings(&mut r, &enable, true).is_err());
        assert!(
            local_settings(&s, &mut r, &json!({"name":"방","autoResumeOnLimit":"true"})).is_err()
        );
        local_settings(&s, &mut r, &enable).unwrap();
        assert!(auto_resume(&r, &s.project));
        let initial = r["nativeClassicResume"].clone();
        assert_ne!(initial, marker);
        local_settings(&s, &mut r, &enable).unwrap();
        local_settings(&s, &mut r, &json!({"name":"이름 변경"})).unwrap();
        assert_eq!(r["nativeClassicResume"], initial);
        s.data["rooms"] = json!([r]);
        let enabled = view(&s, "r").unwrap();
        assert_eq!(enabled["autoResumeOnLimit"], true);
        assert!(
            !enabled
                .to_string()
                .contains(initial["id"].as_str().unwrap())
        );
        s.shared_rooms.push("r".to_owned());
        let shared = view(&s, "r").unwrap();
        assert_eq!(shared["nativeResumeAvailable"], false);
        assert_eq!(shared["autoResumeOnLimit"], false);
        assert!(local_settings(&s, &mut r, &enable).is_err());
        s.shared_rooms.clear();
        for (field, other) in [
            ("id", json!("copy")),
            ("workspace", json!("")),
            ("demo", json!(true)),
            ("nativeRun", json!({"remote":true})),
        ] {
            let mut copy = r.clone();
            copy[field] = other;
            assert!(!auto_resume(&copy, &s.project));
        }
        assert!(!auto_resume(&r, Path::new("/other")));
        assert!(
            local_settings(
                &s,
                &mut r,
                &json!({"name":"방","workspace":"/other","autoResumeOnLimit":true})
            )
            .is_err()
        );
        local_settings(&s, &mut r, &disable).unwrap();
        assert!(!auto_resume(&r, &s.project));
        local_settings(&s, &mut r, &enable).unwrap();
        assert_ne!(r["nativeClassicResume"]["id"], initial["id"]);
    }

    #[test]
    fn imported_schedules_are_inert_and_never_echo_execution_records() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        let imported = json!({"id":"old","name":"이관","workspace":s.project,"messages":[],"tasks":[],
            "autoResumeOnLimit":true,"limitRecovery":{"runId":"r1","dispatchedKey":"private-metadata"},
            "automations":[{"id":"legacy-node-id","name":"일일 보고","prompt":"변경 사항 정리","schedule":"daily","mode":"discuss",
                "enabled":true,"profiles":{"codex":"private-metadata"},"runCount":4},
                {"id":"internal","private":true,"name":"private-metadata"}]});
        s.data["rooms"] = json!([imported]);
        let projected = view(&s, "old").unwrap();
        assert_eq!(rows(&projected["automations"]).len(), 1);
        let job = &projected["automations"][0];
        assert_eq!(job["enabled"], false);
        assert_eq!(job["imported"], true);
        assert_eq!(job["requiresApproval"], true);
        assert_eq!(job["name"], "일일 보고");
        assert_eq!(job["runCount"], 4);
        assert_ne!(job["id"], "legacy-node-id");
        assert_eq!(projected["autoResumeOnLimit"], false);
        assert_eq!(projected["limitRecovery"]["runId"], "r1");
        assert!(!projected.to_string().contains("private-metadata"));
        assert_eq!(s.data["rooms"][0], imported);
    }

    #[test]
    fn new_rooms_and_moves_cannot_inherit_background_retry_consent() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut src = entries[1].app.lock().unwrap();
        let mut dst = entries[0].app.lock().unwrap();
        let project = src.project.clone();
        let made = create(
            &mut src,
            &json!({"name":"방","workspace":project,"autoResumeOnLimit":true,
            "nativeClassicResume":{"roomId":"fake","workspace":project,"id":uuid()}}),
        )
        .unwrap();
        let id = made["id"].as_str().unwrap();
        assert_eq!(made["autoResumeOnLimit"], false);
        let mut r = room(&src, id).unwrap().clone();
        let input = json!({"name":"방","autoResumeOnLimit":true});
        local_settings(&src, &mut r, &input).unwrap();
        assert!(auto_resume(&r, &src.project));
        src.data["rooms"] = json!([r]);
        let moved = transfer(&mut src, &mut dst, id, &input, "").unwrap();
        assert_eq!(moved["autoResumeOnLimit"], false);
        assert_eq!(moved["nativeResumeAvailable"], false);
        let mut general = room(&dst, id).unwrap().clone();
        assert!(general.get("nativeClassicResume").is_none());
        assert!(local_settings(&dst, &mut general, &input).is_err());
        let returned = transfer(&mut dst, &mut src, id, &input, project.to_str().unwrap()).unwrap();
        assert_eq!(returned["autoResumeOnLimit"], false);
        assert!(room(&src, id).unwrap().get("nativeClassicResume").is_none());
    }

    #[test]
    fn browser_consent_is_mac_local_and_independent_of_older_cli_grants() {
        let (tmp, projects) = fixture();
        let entries = projects.entries().unwrap();
        let entry = &entries[1];
        let accounts = crate::accounts::Accounts::default();
        let mut s = entry.app.lock().unwrap();
        let workspace = s.project.clone();
        let mut r = json!({"id":"r","name":"방","workspace":workspace,"tasks":[],
            "messages":[{"author":"user","text":"이전 요청","computerUse":true}],
            "computerUse":true,
            "nativeClassicAccess":{"fullAccess":false,"allowTestShell":true,"workspace":workspace}});
        assert!(access(&r, &workspace, "allowTestShell"));
        assert!(!access(&r, &workspace, "computerUse"));
        r["nativeClassicAccess"]["computerUse"] = json!(true);
        assert!(!access(&r, &workspace, "computerUse"));
        r["nativeClassicAccess"]
            .as_object_mut()
            .unwrap()
            .shift_remove("computerUse");
        s.data["rooms"] = json!([r]);
        let grant =
            json!({"name":"방","workspace":workspace,"nativeConfirmAccess":"r","computerUse":true});
        let mut c = Call {
            owner: "local",
            method: "POST",
            path: "/api/rooms/r/settings",
            query: "",
            room: "r",
            action: "settings",
            range: "",
            body: &grant,
            projects: &projects,
            entry,
            accounts: &accounts,
            root: tmp.path(),
        };
        assert_eq!(view(&s, "r").unwrap()["nativeBrowserAvailable"], false);
        assert_eq!(handle(&mut s, &c, None), Err("EDIT_DISABLED"));
        s.edits = true;
        let initial = view(&s, "r").unwrap();
        assert_eq!(initial["nativeBrowserAvailable"], cfg!(target_os = "macos"));
        assert_eq!(initial["computerUse"], false);
        assert_eq!(initial["messages"][0]["computerUse"], true);
        s.shared_rooms.push("r".to_owned());
        assert_eq!(view(&s, "r").unwrap()["nativeBrowserAvailable"], false);
        assert_eq!(handle(&mut s, &c, None), Err("EDIT_DISABLED"));
        s.shared_rooms.clear();
        let (stop, _) = tokio::sync::watch::channel(false);
        s.active.insert("r".into(), crate::studio::Live::new(stop));
        assert_eq!(view(&s, "r").unwrap()["nativeBrowserAvailable"], false);
        assert_eq!(handle(&mut s, &c, None), Err("BUSY"));
        s.active.remove("r");
        let stale = json!({"name":"방","workspace":workspace,"nativeConfirmAccess":"other","computerUse":true});
        c.body = &stale;
        assert_eq!(handle(&mut s, &c, None), Err("UNSUPPORTED_PERMISSION"));
        c.body = &grant;
        c.action = "config";
        assert_eq!(handle(&mut s, &c, None), Err("UNSUPPORTED_PERMISSION"));
        c.action = "settings";
        assert_eq!(s.data["rooms"][0], r);
        let approved = handle(&mut s, &c, None);
        if !cfg!(target_os = "macos") {
            assert_eq!(approved, Err("UNSUPPORTED_PERMISSION"));
            assert_eq!(s.data["rooms"][0], r);
            return;
        }
        let approved = approved.unwrap();
        assert_eq!(approved["computerUse"], true);
        assert_eq!(approved["allowTestShell"], true);
        assert_eq!(approved["fullAccess"], false);
        assert!(approved.get("nativeClassicAccess").is_none());
        let mut copy = s.data["rooms"][0].clone();
        assert!(access(&copy, &workspace, "computerUse"));
        assert!(!access(&copy, Path::new("/different"), "computerUse"));
        copy["id"] = json!("other");
        assert!(!access(&copy, &workspace, "computerUse"));
        s.shared_rooms.push("r".to_owned());
        assert_eq!(view(&s, "r").unwrap()["computerUse"], false);
        s.shared_rooms.clear();
        let revoke = json!({"name":"방","computerUse":false});
        c.body = &revoke;
        let after = handle(&mut s, &c, None).unwrap();
        assert_eq!(after["computerUse"], false);
        assert_eq!(after["allowTestShell"], true);
        assert_eq!(s.data["rooms"][0]["computerUse"], true);
    }

    #[test]
    fn a_running_room_can_lose_permissions_and_change_in_no_other_way() {
        let (tmp, projects) = fixture();
        let entries = projects.entries().unwrap();
        let entry = &entries[1];
        let accounts = crate::accounts::Accounts::default();
        let mut s = entry.app.lock().unwrap();
        s.edits = true;
        let access = json!({"roomId":"r","workspace":s.project,"allowTestShell":true,
            "fullAccess":true,"computerUse":false});
        s.data["rooms"] = json!([{"id":"r","name":"방","notes":"규칙","workspace":s.project,
            "messages":[],"tasks":[],"history":[],"nativeClassicAccess":access,
            "nativeRun":{"id":"run","classic":true,"write":true,"mode":"work","status":"running",
                "nativeAccess":{"workspace":s.project,"allowTestShell":true,"fullAccess":true},
                "steps":[{"role":"review","write":false,"agent":"codex","status":"running"}]}}]);
        let live = crate::studio::Live::new(tokio::sync::watch::channel(false).0);
        s.active.insert("r".into(), live);
        let mut save = |change: Value| {
            let mut body = json!({"name":"방","notes":"규칙","coordinator":"codex","ghAccount":"",
                "fullAccess":true});
            for (key, value) in change.as_object().unwrap() {
                body[key] = value.clone();
            }
            let call = Call {
                owner: "local",
                method: "POST",
                path: "/api/rooms/r/settings",
                query: "",
                room: "r",
                action: "settings",
                range: "",
                body: &body,
                projects: &projects,
                entry,
                accounts: &accounts,
                root: tmp.path(),
            };
            let saved = handle(&mut s, &call, None);
            let room = s.data["rooms"][0].clone();
            (saved.map(|_| ()), room)
        };
        let (_, before) = save(json!({}));
        for change in [
            json!({}),
            json!({"computerUse":true}),
            json!({"computerUse":false}),
            json!({"name":"다른 이름","allowTestShell":false}),
            json!({"notes":"다른 규칙","allowTestShell":false}),
            json!({"coordinator":"claude","allowTestShell":false}),
            json!({"verifyCommand":"npm test","allowTestShell":false}),
            json!({"relatedWorkspaces":["/tmp"],"allowTestShell":false}),
            json!({"allowTestShell":"false"}),
        ] {
            let (saved, after) = save(change.clone());
            assert_eq!(saved, Err("BUSY"), "{change}");
            assert_eq!(after, before, "{change}");
        }
        let (saved, after) = save(json!({"allowTestShell":false}));
        assert_eq!(saved, Ok(()));
        let run = &after["nativeRun"];
        assert_eq!(after["nativeClassicAccess"]["allowTestShell"], false);
        assert_eq!(after["nativeClassicAccess"]["fullAccess"], true);
        assert_eq!(run["nativeAccess"]["fullAccess"], true);
        // The page sends the last value of full access together with it.
        let (saved, after) = save(json!({"fullAccess":false}));
        assert_eq!(saved, Ok(()));
        assert!(after.get("nativeClassicAccess").is_none());
        assert!(after["nativeRun"]["nativeAccess"].is_null());
        assert_eq!(after["nativeRun"]["status"], "running");
        assert_eq!(save(json!({"fullAccess":true})).0, Err("BUSY"));
    }

    #[test]
    fn project_access_is_explicit_revocable_and_bound_to_one_workspace() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        let mut r = json!({"id":"r","name":"방","workspace":s.project,"messages":[],"tasks":[],"fullAccess":true});
        let mut input =
            json!({"name":"방","workspace":s.project,"nativeConfirmAccess":"r","fullAccess":true});
        assert_eq!(local_settings(&s, &mut r, &input), Err("EDIT_DISABLED"));
        s.edits = true;
        s.shared_rooms.push("r".to_owned());
        assert_eq!(local_settings(&s, &mut r, &input), Err("EDIT_DISABLED"));
        s.shared_rooms.clear();
        r["demo"] = json!(true);
        assert_eq!(local_settings(&s, &mut r, &input), Err("EDIT_DISABLED"));
        r["demo"] = json!(false);
        input["nativeConfirmAccess"] = json!("other");
        assert_eq!(
            local_settings(&s, &mut r, &input),
            Err("UNSUPPORTED_PERMISSION")
        );
        input["nativeConfirmAccess"] = json!("r");
        input["workspace"] = json!("/different/project");
        assert_eq!(
            local_settings(&s, &mut r, &input),
            Err("UNSUPPORTED_PERMISSION")
        );
        input["workspace"] = json!(s.project);
        local_settings(&s, &mut r, &input).unwrap();
        assert!(access(&r, &s.project, "fullAccess"));
        assert!(!access(&r, &s.project, "computerUse"));
        assert!(!access(&r, &s.project, "allowTestShell"));
        assert!(!access(&r, Path::new("/different/project"), "fullAccess"));
        s.data["rooms"] = json!([r]);
        let projection = view(&s, "r").unwrap();
        assert_eq!(projection["nativeEditable"], true);
        assert_eq!(projection["fullAccess"], true);
        assert!(projection.get("nativeClassicAccess").is_none());
        s.shared_rooms.push("r".to_owned());
        assert_eq!(view(&s, "r").unwrap()["fullAccess"], false);
        s.shared_rooms.clear();
        local_settings(&s, &mut r, &json!({"name":"새 이름","fullAccess":true})).unwrap();
        assert!(access(&r, &s.project, "fullAccess"));
        input["allowTestShell"] = json!(true);
        local_settings(&s, &mut r, &input).unwrap();
        assert!(access(&r, &s.project, "allowTestShell"));
        local_settings(&s, &mut r, &json!({"name":"방","fullAccess":false})).unwrap();
        assert!(access(&r, &s.project, "allowTestShell"));
        assert!(!access(&r, &s.project, "fullAccess"));
        local_settings(&s, &mut r, &json!({"name":"방","allowTestShell":false})).unwrap();
        assert!(r.get("nativeClassicAccess").is_none());
        assert_eq!(r["fullAccess"], true);
    }

    #[test]
    fn legacy_permissions_are_inert_even_on_editable_projects() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        s.edits = true;
        let mut r = json!({"id":"r","name":"방","workspace":s.project,"messages":[],"tasks":[]});
        for key in LOCAL_PERMISSIONS {
            r[key] = json!(true);
            let mut input = json!({"name":"새 이름","workspace":s.project});
            input[key] = json!(true);
            assert_eq!(create(&mut s, &input), Err("UNSUPPORTED_PERMISSION"));
            assert_eq!(
                settings(&mut r, &input, true),
                Err("UNSUPPORTED_PERMISSION")
            );
            assert_eq!(settings(&mut r, &input, false), Err("EDIT_DISABLED"));
            input[key] = json!(false);
            settings(&mut r, &input, true).unwrap();
            assert_eq!(r[key], true);
        }
        s.data["rooms"] = json!([r]);
        let projected = view(&s, "r").unwrap();
        for key in LOCAL_PERMISSIONS {
            assert_eq!(projected[key], false);
            assert_eq!(s.data["rooms"][0][key], true);
        }
    }

    #[test]
    fn settings_reject_grant_changes_and_preserve_unmodified_fields() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut s = entries[1].app.lock().unwrap();
        assert_eq!(
            create(&mut s, &json!({"name":"x","workspace":"/untrusted"})),
            Err("WRONG_PROJECT")
        );
        let mut r = json!({"followup":{"id":"still-present"}});
        settings(&mut r,&json!({"name":"  이름  ","notes":" 규칙 ","coordinator":"anti","enabledAgents":["anti","anti"],
            "preferredModels":{"codex":"model-1"},"preferredEfforts":{"codex":"HIGH"},
            "outputFiles":"report.json\nreport.json","smartRouting":false,
            "allowTestShell":false,"fullAccess":false,"verifyCommand":""}),false).unwrap();
        assert_eq!(r["name"], "이름");
        assert_eq!(r["preferredEfforts"]["codex"], "high");
        assert_eq!(r["enabledAgents"], json!(["anti"]));
        assert_eq!(r["outputFiles"], json!(["report.json"]));
        assert_eq!(r["nativeSmartRouting"], false);
        assert_eq!(r["followup"]["id"], "still-present");
        for invalid in [
            json!({"name":"n","fullAccess":true}),
            json!({"name":"n","enabledAgents":[]}),
            json!({"name":"n","preferredEfforts":{"anti":"max"}}),
            json!({"name":"n","outputFiles":"../a"}),
            json!({"name":"n","ghAccount":"-flag"}),
            json!({"name":"n","preferredModels":{"codex":"--flag"}}),
        ] {
            assert!(settings(&mut r, &invalid, false).is_err());
        }
    }

    #[test]
    fn compact_and_reset_preserve_history_and_other_provider_sessions() {
        let mut r = json!({"messages":[{"hidden":true,"text":"secret-value","author":"user"}],
            "sessions":{"codex":"old","claude":"still-present"},"nativeSessions":{"codex":{"id":"old"}},
            "accountSessions":{"codex":{"profile":"old"}},"contexts":{"codex":{"used":27}},
            "tasks":[{"id":"a","messages":[],"nativeSession":{"id":"old"},"session":"old"}]});
        for i in 0..14 {
            r["messages"]
                .as_array_mut()
                .unwrap()
                .push(message("user", &format!("prompt-{i}")));
        }
        compact(&mut r);
        assert_eq!(r["compactedMemory"]["coveredCount"], 2);
        assert!(!r["compactedMemory"].to_string().contains("secret-value"));
        assert_eq!(rows(&r["messages"]).len(), 15);
        reset(&mut r, &json!({"agent":"codex"})).unwrap();
        assert_eq!(r["sessions"]["claude"], "still-present");
        for k in ["sessions", "nativeSessions", "accountSessions", "contexts"] {
            assert!(r[k]["codex"].is_null());
        }
        reset(&mut r, &json!({"taskId":"a"})).unwrap();
        assert!(r["tasks"][0]["nativeSession"].is_null());
        assert!(r["tasks"][0]["session"].is_null());
    }

    #[test]
    fn documents_and_transcripts_are_scoped_and_skip_non_message_content() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("project");
        let dir = root.join("sessions");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&dir).unwrap();
        save_doc(&project, "soul.md", "기본 지침").unwrap();
        assert_eq!(document(&project, "soul.md").unwrap(), "기본 지침");
        assert!(project_context(&project, &Value::Null, true).contains("기본 지침"));
        save_doc(
            &project,
            "memory.md",
            "manual<!-- quorum:auto-memory:start -->auto-note<!-- quorum:auto-memory:end -->tail",
        )
        .unwrap();
        assert!(project_context(&project, &Value::Null, true).contains("auto-note"));
        assert!(!project_context(&project, &Value::Null, false).contains("auto-note"));
        assert!(project_context(&project, &Value::Null, false).contains("manualtail"));
        fs::remove_file(project.join(".quorum/memory.md")).unwrap();
        fs::write(root.join("other"), "untouched").unwrap();
        symlink(root.join("other"), project.join(".quorum/memory.md")).unwrap();
        assert!(save_doc(&project, "memory.md", "unsafe").is_err());
        assert!(document(&project, "memory.md").is_err());
        assert_eq!(fs::read_to_string(root.join("other")).unwrap(), "untouched");

        let content = [
            json!({"type":"session_meta","payload":{"id":uuid(),"cwd":project}}),
            json!({"type":"response_item","payload":{"type":"message","role":"developer","content":"secret-value"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"사용자 질문"}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"thinking","text":"secret-value"},{"type":"output_text","text":"답변"}]}}),
        ].map(|v|v.to_string()).join("\n");
        let file = dir.join("session.jsonl");
        fs::write(&file, &content).unwrap();
        let imported = transcript("codex", &dir, &file, &project).unwrap();
        assert_eq!(imported["title"], "사용자 질문");
        assert!(!imported.to_string().contains("secret-value"));
        assert_eq!(rows(&imported["messages"]).len(), 2);
        assert_eq!(transcript("codex", &dir, &file, &dir), Err("WRONG_PROJECT"));
        symlink(&file, dir.join("alias.jsonl")).unwrap();
        assert!(transcript("codex", &dir, &dir.join("alias.jsonl"), &project).is_err());
        assert!(transcript("codex", &dir, &root.join("other"), &project).is_err());
    }

    #[test]
    fn attaching_requires_confirmation_and_starts_new_sessions() {
        let (_tmp, p) = fixture();
        let entries = p.entries().unwrap();
        let mut src = entries[0].app.lock().unwrap();
        let mut dst = entries[1].app.lock().unwrap();
        let mut data = src.data.clone();
        let image = b"GIF89a-example";
        let attachment = crate::media::save(&src.media_root(), image).unwrap();
        data["rooms"] = json!([{"id":"id","name":"general","workspace":"","sessions":{"codex":"secret-value"},
            "nativeSessions":{"codex":{"id":"secret-value"}},"messages":[{"author":"user","text":"keep me","nativeMedia":[attachment]}],"tasks":[]}]);
        src.commit(data).unwrap();
        let path = dst.project.to_str().unwrap().to_owned();
        assert_eq!(
            transfer(&mut src, &mut dst, "id", &json!({"name":"target"}), &path),
            Err("CONFIRM_REQUIRED")
        );
        assert!(room(&src, "id").is_ok());
        assert!(room(&dst, "id").is_err());
        let id = attachment["id"].as_str().unwrap();
        assert!(!dst.media_root().join(id).exists());
        copy_attachments(&src, &dst, room(&src, "id").unwrap()).unwrap();
        let output = transfer(
            &mut src,
            &mut dst,
            "id",
            &json!({"name":"target","confirmNewSessions":true}),
            &path,
        )
        .unwrap();
        assert_eq!(output["messages"][0]["text"], "keep me");
        assert_eq!(
            crate::media::read(&dst.media_root(), id)
                .unwrap()
                .1
                .as_slice(),
            image
        );
        assert!(!output.to_string().contains("secret-value"));
        assert_eq!(
            room(&dst, "id").unwrap()["previousSessions"][0]["sessions"]["codex"],
            "secret-value"
        );
        assert!(room(&src, "id").is_err());
        assert!(dst.data.get(PENDING).is_none());
    }

    #[test]
    fn recover_move_publishes_only_after_the_source_commit() {
        for removed in [false, true] {
            let (_tmp, p) = fixture();
            let entries = p.entries().unwrap();
            {
                let mut src = entries[0].app.lock().unwrap();
                let mut dst = entries[1].app.lock().unwrap();
                let mut source = src.data.clone();
                let mut item =
                    json!({"id":"id","name":"test","workspace":"","messages":[],"tasks":[]});
                if !removed {
                    source["rooms"] = json!([item]);
                    src.commit(source).unwrap();
                }
                item["workspace"] = json!(dst.project);
                let mut stage = dst.data.clone();
                stage[PENDING] = json!({"from":src.project,"room":item});
                dst.commit(stage).unwrap();
            }
            recover_moves(&p).unwrap();
            assert_eq!(rows(&list(&p).unwrap()).len(), 1);
            assert_eq!(room(&entries[1].app.lock().unwrap(), "id").is_ok(), removed);
            assert_eq!(
                room(&entries[0].app.lock().unwrap(), "id").is_err(),
                removed
            );
        }
    }

    #[test]
    fn agent_roles_persist_across_subset_changes_and_clear_on_empty() {
        let (_tmp, p) = fixture();
        let entry = p.entries().unwrap().into_iter().next().unwrap();
        let mut s = entry.app.lock().unwrap();
        let proj = s.project.clone();
        let created = create(
            &mut s,
            &json!({
                "name": "역할 테스트",
                "workspace": proj,
                "agentRoles": {"codex": "  백엔드\n구현 ", "anti": "UI 확인", "claude": ""}
            }),
        )
        .unwrap();
        assert_eq!(
            created["agentRoles"],
            json!({"codex": "백엔드 구현", "anti": "UI 확인"})
        );
        let id = created["id"].as_str().unwrap().to_owned();

        // Changing enabledAgents or omitting agentRoles keeps configured roles intact.
        let mut next = s.data.clone();
        let r = next["rooms"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["id"] == id)
            .unwrap();
        settings(
            r,
            &json!({"name": "role-room", "enabledAgents": ["codex"]}),
            true,
        )
        .unwrap();
        assert_eq!(
            r["agentRoles"],
            json!({"codex": "백엔드 구현", "anti": "UI 확인"})
        );

        // Clearing one role drops only that key, and unknown keys fail.
        settings(
            r,
            &json!({"name": "role-room", "agentRoles": {"codex": "", "claude": "아키텍처 검토", "anti": null}}),
            true,
        )
        .unwrap();
        assert_eq!(r["agentRoles"], json!({"claude": "아키텍처 검토"}));
        assert_eq!(
            settings(
                r,
                &json!({"name": "role-room", "agentRoles": {"unknown": "x"}}),
                true
            ),
            Err(INVALID)
        );
    }

    #[test]
    fn create_and_settings_sync_coordinator_with_enabled_agents_and_expose_limit_fields() {
        let (_tmp, p) = fixture();
        let entry = p.entries().unwrap().into_iter().next().unwrap();
        let mut s = entry.app.lock().unwrap();
        let proj = s.project.clone();
        let created = create(
            &mut s,
            &json!({
                "name": "부분 참여",
                "workspace": proj,
                "coordinator": "codex",
                "enabledAgents": ["claude", "anti"],
                "agentRoles": {"claude": "설계", "anti": "UI"}
            }),
        )
        .unwrap();
        assert_eq!(created["enabledAgents"], json!(["anti", "claude"]));
        assert_eq!(created["coordinator"], json!("anti"));

        let id = created["id"].as_str().unwrap().to_owned();
        let mut next = s.data.clone();
        let r = next["rooms"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["id"] == id)
            .unwrap();
        settings(
            r,
            &json!({"name": "부분 참여", "enabledAgents": ["anti"]}),
            true,
        )
        .unwrap();
        assert_eq!(r["coordinator"], json!("anti"));
        r["limitedAgents"] = json!({"claude": {"at": "2026-12-15T00:00:00Z"}});
        r["rejoinedAgents"] = json!({"codex": {"at": "2026-12-15T00:10:00Z"}});
        s.commit(next).unwrap();
        let v = view(&s, &id).unwrap();
        assert_eq!(
            v["limitedAgents"],
            json!({"claude": {"at": "2026-12-15T00:00:00Z"}})
        );
        assert_eq!(
            v["rejoinedAgents"],
            json!({"codex": {"at": "2026-12-15T00:10:00Z"}})
        );
    }

    #[test]
    fn related_and_sibling_workspaces_enforce_home_and_parent_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let ws_group = home.join("example-team");
        let primary = ws_group.join("primary-app");
        let sibling_git = ws_group.join("sibling-infra");
        let sibling_plain = ws_group.join("notes-only");
        let sibling_hidden = ws_group.join(".hidden-repo");
        let ssh_dir = home.join(".ssh");
        let quorum_dir = home.join(".quorum-native");
        let docs_dir = home.join("Documents");
        let doc_proj = docs_dir.join("proj-a");
        let doc_sibling = docs_dir.join("proj-b");
        for d in [
            &primary,
            &sibling_git,
            &sibling_plain,
            &sibling_hidden,
            &ssh_dir,
            &quorum_dir,
            &doc_proj,
            &doc_sibling,
        ] {
            fs::create_dir_all(d).unwrap();
        }
        fs::create_dir_all(sibling_git.join(".git")).unwrap();
        fs::create_dir_all(sibling_hidden.join(".git")).unwrap();
        fs::create_dir_all(doc_sibling.join(".git")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&sibling_git, ws_group.join("symlink-repo")).unwrap();

        // Discovers real non-hidden git sibling repos inside dedicated parent folder.
        let discovered = discover_sibling_repos_under(&primary, &home);
        assert_eq!(discovered, vec![sibling_git.clone()]);
        // Never auto-discovers siblings directly under generic top-level home dirs like Documents.
        assert!(discover_sibling_repos_under(&doc_proj, &home).is_empty());

        // Validation accepts safe sibling, rejects self/parent/home/sensitive/escape.
        assert_eq!(
            validate_related_workspace_with_home(sibling_git.to_str().unwrap(), &primary, &home)
                .unwrap(),
            sibling_git
        );
        for bad in [
            primary.to_str().unwrap(),
            ws_group.to_str().unwrap(),
            home.to_str().unwrap(),
            ssh_dir.to_str().unwrap(),
            quorum_dir.to_str().unwrap(),
            "/etc",
            "../sibling-infra",
        ] {
            assert!(
                validate_related_workspace_with_home(bad, &primary, &home).is_err(),
                "{bad}"
            );
        }

        // Room projection with fullAccess auto-enables sibling repos unless explicitly disabled.
        let mut room = json!({
            "id": "r1",
            "workspace": primary,
            "demo": false,
            "nativeClassicAccess": {
                "roomId": "r1",
                "workspace": primary,
                "fullAccess": true,
                "allowTestShell": true
            }
        });
        assert_eq!(
            related_workspaces_with_home(&room, &primary, &home),
            vec![sibling_git.clone()]
        );

        // Explicit opt-out stops auto sibling inclusion while keeping explicit paths.
        room["nativeClassicRelated"] = json!({
            "roomId": "r1",
            "workspace": primary,
            "paths": [sibling_plain],
            "allowSiblingRepos": false
        });
        assert_eq!(
            related_workspaces_with_home(&room, &primary, &home),
            vec![sibling_plain.clone()]
        );
        fs::rename(&sibling_plain, ws_group.join("original")).unwrap();
        std::os::unix::fs::symlink(&sibling_git, &sibling_plain).unwrap();
        assert!(related_workspaces_with_home(&room, &primary, &home).is_empty());

        // Discovery is not capped at 12 when a group folder holds more sibling repos.
        let mut extra_repos = Vec::new();
        for idx in 0..18 {
            let name = format!("repo-{idx:02}");
            let repo = ws_group.join(&name);
            fs::create_dir_all(repo.join(".git")).unwrap();
            extra_repos.push(repo);
        }
        let z_tf = ws_group.join("z-terraform");
        fs::create_dir_all(z_tf.join(".git")).unwrap();
        let many = discover_sibling_repos_under(&primary, &home);
        assert!(
            many.len() >= 20,
            "expected >=20 siblings, got {}",
            many.len()
        );
        assert!(many.contains(&sibling_git));
        assert!(many.contains(&z_tf));

        let grouped = format_related_workspaces(&many);
        assert!(grouped.contains("z-terraform"));
        assert!(grouped.contains("sibling-infra"));
    }
}
