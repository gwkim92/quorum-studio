//! Host access is a separate, local opt-in. A one-off confirmation belongs
//! to the newly admitted attempt, never to an agent, transcript, or task id
//! that might later be reused. Room grants are re-read at every admission.
use super::*;
use std::sync::LazyLock;

static BOOT: LazyLock<String> = LazyLock::new(uuid);

fn foreground(n: &Value) -> bool {
    n["classic"] == true
        && n["write"] == true
        && n["mode"] == "work"
        && (n["action"].is_null()
            || matches!(n["action"].as_str(), Some("work" | "resume" | "direct")))
        && [
            "remote",
            "isolated",
            "parallelWorktrees",
            "transfer",
            "computerUse",
            "deciding",
            "demo",
            "withoutWorkspace",
            "verifyOnly",
        ]
        .iter()
        .all(|key| n[*key] != true)
        && [
            "automationId",
            "followupId",
            "mailId",
            "mailCall",
            "quotaRetryOf",
            "selectedWorktree",
            "worktree",
            "mcp",
            "handoffFrom",
            "planId",
        ]
        .iter()
        .all(|key| n[*key].is_null())
        && rows(&n["steps"])
            .iter()
            .all(|st| st["handoffFrom"].is_null())
}

fn writer(st: &Value) -> bool {
    st["role"] == "work"
        && st["write"] == true
        && st["computerUse"] != true
        && st["silentRecovery"] != true
        && st["reviewFeedback"].is_null()
        && st["handoffFrom"].is_null()
        && st["parallelTree"].is_null()
        && st["phase"] != "verify"
        && (st["scope"] == "workspace" || st["scope"].is_null() && st["stepId"] == "execute")
        && st["agent"].as_str().is_some_and(|id| AGENTS.contains(&id))
        && st["stepId"].as_str().is_some_and(|id| !id.is_empty())
        && st["taskId"].as_str().is_some_and(|id| !id.is_empty())
}

fn eligible(s: &Studio, r: &Value, t: &Value) -> bool {
    let n = &r["nativeRun"];
    let mut steps = rows(&n["steps"])
        .iter()
        .filter(|st| st["taskId"] == t["id"]);
    let Some(st) = steps.next() else { return false };
    s.edits
        && !s.fault
        && !s.remote_room(r)
        && local_write(r, n, &s.project)
        && foreground(n)
        && n["id"].is_string()
        && n["batch"].is_string()
        && matches!(n["status"].as_str(), Some("failed" | "stopped"))
        && (!n["rollback"].is_object() || n["error"] == "RESTORED")
        && t["runId"] == n["id"]
        && (t["workflowId"] == n["batch"] || n["target"] == t["id"])
        && matches!(
            t["status"].as_str(),
            Some("error" | "blocked" | "unverified" | "stopped")
        )
        && t["readOnly"] != true
        && t["commandGate"] != true
        && t["worktree"]
            .as_str()
            .is_none_or(|path| path.is_empty() || path == r["workspace"])
        && t["computerUse"] != true
        && t["phase"] != "verify"
        && t["blockedReason"] != "dependency"
        && t["pendingIntegration"] != true
        && t["agent"] == st["agent"]
        && enabled(r).iter().any(|p| t["agent"] == p.as_str())
        && (matches!(st["status"].as_str(), Some("failed" | "stopped"))
            || n["stage"] == "preparing"
                && st["status"] == "waiting"
                && rows(&n["steps"])
                    .iter()
                    .find(|s| s["status"] != "done")
                    .is_some_and(|first| first["taskId"] == t["id"]))
        && steps.next().is_none()
        && writer(st)
}

pub(crate) fn can_retry_host(s: &Studio, r: &Value, t: &Value) -> bool {
    !rooms::host_access(r, &s.project) && eligible(s, r, t)
}

pub(crate) fn can_retry_with_host(s: &Studio, r: &Value, t: &Value) -> bool {
    rooms::host_access(r, &s.project) && eligible(s, r, t)
}

pub(super) fn bind_room(room: &Value, n: &mut Value, project: &Path, local: bool) {
    if let Some(obj) = n.as_object_mut() {
        obj.shift_remove("hostRetry");
        obj.shift_remove("hostWorkspace");
    }
    if local && foreground(n) && rooms::host_access(room, project) {
        n["hostWorkspace"] = room["nativeClassicHostGrant"].clone();
    }
}

fn proof(n: &Value, st: &Value, grant: &Value) -> String {
    let agent = st["agent"].as_str().unwrap_or_default();
    let binding = json!([
        grant["roomId"],
        grant["workspace"],
        n["id"],
        n["batch"],
        n["text"],
        n["mode"],
        n["action"],
        n["profiles"][agent],
        st["stepId"],
        st["taskId"],
        st["agent"],
        st["instruction"]
    ]);
    let mut digest = Sha256::new();
    digest.update(BOOT.as_bytes());
    digest.update(binding.to_string());
    format!("{:x}", digest.finalize())
}

pub(super) fn bind_attempt(s: &Studio, r: &Value, n: &mut Value, body: &Value) -> Result<()> {
    // Internal recovery (including a preflight watcher) never carries a
    // foreground confirmation, even for an otherwise authorized room.
    if n["retry"] == true
        && (body["preflightResume"] == true
            || !body["taskId"].is_string() && !body["messageId"].is_string())
    {
        n.as_object_mut()
            .ok_or("INVALID_STORE")?
            .shift_remove("hostWorkspace");
    }
    if body.get("nativeConfirmHost").is_none() {
        return Ok(());
    }
    if body["runId"] != r["nativeRun"]["id"] || n["batch"] != r["nativeRun"]["batch"] {
        return Err("STALE_RUN");
    }
    let t = rows(&r["tasks"])
        .iter()
        .find(|t| t["id"] == body["taskId"])
        .ok_or("STALE_RUN")?;
    if n["retry"] != true
        || body.as_object().is_none_or(|map| map.len() != 4)
        || body["nativeConfirmHost"] != r["id"]
        || body["workspace"] != r["workspace"]
        || !can_retry_host(s, r, t)
        || !foreground(n)
    {
        return Err("PERMISSION_REQUIRED");
    }
    let st = rows(&n["steps"])
        .iter()
        .find(|st| {
            st["taskId"] == t["id"]
                && st["agent"] == t["agent"]
                && st["status"] == "waiting"
                && writer(st)
        })
        .ok_or("STALE_RUN")?;
    let mut grant = json!({"roomId":r["id"], "workspace":r["workspace"], "taskId":t["id"]});
    grant["proof"] = json!(proof(n, st, &grant));
    n["hostRetry"] = grant;
    Ok(())
}

pub(crate) fn host_retry_active(n: &Value, st: &Value) -> bool {
    let grant = &n["hostRetry"];
    let room = &n["hostWorkspace"];
    if (!grant.is_object() && !room.is_object())
        || n["status"] != "running"
        || n["stopping"] == true
        || st["status"] != "running"
        || !foreground(n)
        || !writer(st)
        || delivery::executor(n, st, true)
    {
        return false;
    }
    if grant.is_object() {
        return n["retry"] == true
            && grant["taskId"] == st["taskId"]
            && grant["proof"] == proof(n, st, grant);
    }
    room["id"]
        .as_str()
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

pub(super) fn current(r: &Value, n: &Value, project: &Path) -> bool {
    if !local_write(r, n, project) {
        return false;
    }
    let once = &n["hostRetry"];
    if once.is_object() {
        return once["roomId"] == r["id"] && once["workspace"] == r["workspace"];
    }
    rooms::host_access(r, project) && n["hostWorkspace"] == r["nativeClassicHostGrant"]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{Live, local::Local};

    fn fixture(auto: bool) -> (tempfile::TempDir, Shared, Value) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("project");
        std::fs::create_dir(&project).unwrap();
        let app = Studio::open(&root.join("state"), &project, true, None).unwrap();
        let mut room = json!({
            "id":"r","name":"r","workspace":project,"fullAccess":true,"messages":[],
            "tasks":[{"id":"t","runId":"prior","workflowId":"batch","agent":"codex","status":"blocked",
                "blockedReason":"external","blockedNeed":"userAction","messages":[]}],
            "nativeRun":{"id":"prior","batch":"batch","classic":true,"status":"failed",
                "error":"TASK_BLOCKED","text":"local build","write":true,"mode":"work",
                "isolated":false,"pool":["codex"],"requiresEdit":true,
                "steps":[{"stepId":"execute","taskId":"t","scope":"workspace","agent":"codex","role":"work",
                    "instruction":"local build","write":true,"status":"failed","resultStatus":"blocked"},
                    {"stepId":"plan","role":"plan","agent":"codex","status":"done","write":false},
                    {"stepId":"review","agent":"codex","role":"review","status":"waiting","write":false}]
            }
        });
        if auto {
            room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
                "allowTestShell":true,"fullAccess":true,"computerUse":false});
            room["tasks"][0]["workflowId"] = json!("older-batch");
            let run = &mut room["nativeRun"];
            run["action"] = json!("resume");
            run["retry"] = json!(true);
            run["fromRoom"] = json!(true);
            run["requestedMode"] = json!("auto");
            run["target"] = json!("t");
            run["nativeAccess"] =
                json!({"workspace":project,"fullAccess":true,"allowTestShell":true});
        }
        (tmp, app, room)
    }

    fn grant(r: &mut Value) {
        r["nativeClassicHostGrant"] = json!({"roomId":"r","workspace":r["workspace"],"id":uuid()});
    }

    fn confirmation(r: &Value) -> Value {
        json!({"taskId":"t","runId":"prior","workspace":r["workspace"],"nativeConfirmHost":"r"})
    }

    // Current-thread tests below never yield to the driver. Exercise actual
    // admission and serialization, then stop the run before any CLI starts.
    #[tokio::test]
    async fn host_retry_preserves_prior_success_and_requires_fresh_consent() {
        for auto in [false, true] {
            for persistent in [false, true] {
                let (_tmp, app, mut r) = fixture(auto);
                let mut s = app.lock().unwrap();
                let project = s.project.clone();
                let body = if persistent {
                    grant(&mut r);
                    json!({"taskId":"t"})
                } else {
                    confirmation(&r)
                };
                let t = &r["tasks"][0];
                assert_eq!(can_retry_host(&s, &r, t), !persistent);
                assert_eq!(can_retry_with_host(&s, &r, t), persistent);
                let mut next = s.data.clone();
                next["rooms"] = json!([r]);
                let res = retry(&mut s, &app, next, "r", "retry-task", &body).unwrap();
                let mut r = s.data["rooms"][0].clone();
                s.active.remove("r").unwrap().stop.send_replace(true);
                assert_ne!(res["runId"], "prior");
                assert_eq!(r["nativeRun"]["batch"], "batch");
                assert_eq!(r["nativeRun"]["steps"][1]["status"], "done");
                assert_eq!(r["nativeRun"]["steps"][0]["status"], "waiting");
                r["nativeRun"]["steps"][0]["status"] = json!("running");
                let st = r["nativeRun"]["steps"][0].clone();
                let opts = options(&r, &st, &project, true);
                assert!(opts.full_access && !opts.workspace_only && opts.isolate_gh);
                assert!(!opts.persist && opts.resume.is_none());
                assert!(!delivery::executor(&r["nativeRun"], &st, opts.full_access));
                assert_eq!(step_access(&r, &st, &project, false), (false, false));
                assert_eq!(
                    step_access(&r, &st, Path::new("/wrong"), true),
                    (false, false)
                );
                save_session(&mut r, &st, &project, true, Some("sensitive".into())).unwrap();
                assert!(r["tasks"][0]["nativeSession"].is_null());
                let mut other = st.clone();
                other["taskId"] = json!("other");
                if persistent {
                    grant(&mut r);
                    assert!(!options(&r, &st, &project, true).full_access);
                    r["nativeClassicHostGrant"] = Value::Null;
                } else {
                    assert!(!host_retry_active(&r["nativeRun"], &other));
                    let mut altered = st.clone();
                    altered["instruction"] = json!("changed");
                    assert!(!host_retry_active(&r["nativeRun"], &altered));
                    r["nativeRun"]["id"] = json!("replay");
                    assert!(!host_retry_active(&r["nativeRun"], &st));
                }
                let mut retry = r["nativeRun"].clone();
                bind_settings(&r, &mut retry, &project, false, false).unwrap();
                r["nativeRun"] = retry;
                assert!(!options(&r, &st, &project, true).full_access);
                assert_eq!(options(&r, &st, &project, true).workspace_only, auto);
            }
        }
    }

    #[tokio::test]
    async fn host_retry_rejects_stale_or_ambiguous_approvals() {
        let (_tmp, app, r) = fixture(false);
        let mut s = app.lock().unwrap();
        for (key, value) in [
            ("runId", json!("old")),
            ("nativeConfirmHost", json!("other")),
            ("workspace", json!("/wrong")),
            ("extra", json!(true)),
            ("preflightResume", json!(true)),
        ] {
            let mut body = confirmation(&r);
            body[key] = value;
            let mut next = s.data.clone();
            next["rooms"] = json!([r]);
            assert!(matches!(
                retry(&mut s, &app, next, "r", "retry-task", &body),
                Err("STALE_RUN" | "PERMISSION_REQUIRED")
            ));
            assert!(s.active.is_empty());
        }
        for key in ["runId", "workflowId", "agent", "status"] {
            let mut other = r["tasks"][0].clone();
            other[key] = json!("other");
            assert!(!can_retry_host(&s, &r, &other));
        }
    }

    #[test]
    fn host_retry_excludes_implicit_or_indirect_grants() {
        let (_tmp, app, mut r) = fixture(false);
        let s = app.lock().unwrap();
        let project = &s.project;
        let mut fresh = r["nativeRun"].clone();
        fresh["status"] = json!("running");
        fresh["steps"][0]["status"] = json!("running");
        let st = fresh["steps"][0].clone();
        fresh["hostRetry"] = json!({"proof":"copied"});
        fresh["hostWorkspace"] = json!({"id":uuid()});
        bind_settings(&r, &mut fresh, project, false, false).unwrap();
        assert!(!host_retry_active(&fresh, &st));
        grant(&mut r);
        bind_settings(&r, &mut fresh, project, false, false).unwrap();
        assert!(host_retry_active(&fresh, &st));
        for key in [
            "remote",
            "isolated",
            "transfer",
            "demo",
            "computerUse",
            "deciding",
        ] {
            let mut n = fresh.clone();
            n[key] = json!(true);
            assert!(!host_retry_active(&n, &st), "{key}");
        }
        for key in [
            "mailCall",
            "automationId",
            "followupId",
            "selectedWorktree",
            "planId",
            "mcp",
            "quotaRetryOf",
        ] {
            let mut n = fresh.clone();
            n[key] = json!("other");
            assert!(!host_retry_active(&n, &st), "{key}");
        }
        for (key, v) in [
            ("handoffFrom", "other"),
            ("role", "review"),
            ("scope", "external"),
            ("agent", "unknown"),
        ] {
            let mut altered = st.clone();
            altered[key] = json!(v);
            assert!(!host_retry_active(&fresh, &altered), "{key}");
        }
        for body in [json!({}), json!({"taskId":"t","preflightResume":true})] {
            let mut n = fresh.clone();
            n["retry"] = json!(true);
            bind_attempt(&s, &r, &mut n, &body).unwrap();
            assert!(!host_retry_active(&n, &st));
        }
        bind_settings(&r, &mut fresh, project, true, false).unwrap();
        assert!(!host_retry_active(&fresh, &st));
    }

    #[tokio::test]
    async fn host_retry_foreground_room_grant_preserves_reporting_without_extra_capabilities() {
        let (_tmp, app, mut r) = fixture(false);
        grant(&mut r);
        let mut run = r["nativeRun"].clone();
        run["action"] = json!("work");
        run["requestedMode"] = json!("auto");
        run["steps"][0]["stepId"] = json!("model");
        run["steps"][0]["status"] = json!("running");
        run["status"] = json!("running");
        let project = {
            let mut s = app.lock().unwrap();
            bind_settings(&r, &mut run, &s.project, false, false).unwrap();
            r["nativeRun"] = run.clone();
            let opts = options(&r, &run["steps"][0], &s.project, true);
            assert!(opts.host_access && opts.isolate_gh && !opts.persist);
            s.data["rooms"] = json!([r]);
            s.active.insert(
                "r".into(),
                Live {
                    stop: tokio::sync::watch::channel(false).0,
                    partial: String::new(),
                    streams: Default::default(),
                },
            );
            s.project.clone()
        };
        let local = Local::open(&app, "r", 0, &project, &run, true)
            .unwrap()
            .unwrap();
        let tools = local.tools();
        for name in [
            "quorum_report_result",
            "quorum_save_memory",
            "quorum_run_command",
        ] {
            assert!(rows(&tools).iter().any(|t| t["name"] == name));
        }
        for name in [
            "quorum_session_mail",
            "quorum_daemon_start",
            "quorum_github",
        ] {
            assert!(!rows(&tools).iter().any(|t| t["name"] == name));
        }
        let permission = rows(&tools)
            .iter()
            .find(|t| t["name"] == "quorum_request_permission")
            .unwrap();
        assert_eq!(
            permission["inputSchema"]["properties"]["capability"]["enum"],
            json!(["userAction"])
        );
        assert_eq!(
            local
                .call(
                    "r",
                    "quorum_request_permission",
                    &json!({"capability":"computerUse","why":"browser"})
                )
                .await,
            Err("PERMISSION_REQUIRED")
        );
    }

    #[tokio::test]
    async fn host_retry_command_relay_checks_live_authority_and_isolates_github() {
        let (_tmp, app, mut r) = fixture(true);
        grant(&mut r);
        let mut run = r["nativeRun"].clone();
        run["steps"][0]["agent"] = json!("anti");
        run["steps"][0]["status"] = json!("running");
        run["status"] = json!("running");
        let project = {
            let mut s = app.lock().unwrap();
            bind_settings(&r, &mut run, &s.project, false, false).unwrap();
            r["nativeRun"] = run.clone();
            s.data["rooms"] = json!([r]);
            s.active.insert(
                "r".into(),
                Live {
                    stop: tokio::sync::watch::channel(false).0,
                    partial: String::new(),
                    streams: Default::default(),
                },
            );
            s.project.clone()
        };
        let local = Local::open(&app, "r", 0, &project, &run, true)
            .unwrap()
            .unwrap();
        assert_eq!(rows(&local.tools()).len(), 1);
        assert_eq!(local.tools()[0]["name"], "quorum_run_command");
        let args = json!({"command":r#"printf "%s" "$GH_CONFIG_DIR:$GH_TOKEN""#});
        let res = local.call("r", "quorum_run_command", &args).await.unwrap();
        let data: Value =
            serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data["stdout"], "/dev/null:");
        assert_eq!(
            local.call("r", "quorum_daemon_start", &args).await,
            Err("PERMISSION_REQUIRED")
        );
        assert_eq!(
            local
                .call(
                    "r",
                    "quorum_run_command",
                    &json!({"command":"env gh pr list"})
                )
                .await,
            Err("TERMINAL_BLOCKED")
        );
        app.lock().unwrap().data["rooms"][0]["nativeClassicHostGrant"] = Value::Null;
        assert_eq!(
            local.call("r", "quorum_run_command", &args).await,
            Err("PERMISSION_REQUIRED")
        );
    }
}
