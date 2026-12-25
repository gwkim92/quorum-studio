use super::*;
use crate::{
    projects::Projects,
    studio::{Live, classic::workflow},
};

pub(crate) fn fixture() -> (tempfile::TempDir, Shared, PathBuf, Value) {
    fixture_in(tempfile::tempdir().unwrap())
}

/// Edit the first room of a fixture.
pub(crate) fn change_room(app: &Shared, edit: impl FnOnce(&mut Value)) {
    edit(&mut app.lock().unwrap().data["rooms"][0]);
}

fn fixture_in(tmp: tempfile::TempDir) -> (tempfile::TempDir, Shared, PathBuf, Value) {
    let root = tmp.path().canonicalize().unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let projects =
        Projects::from_args(&root.join("state"), vec![project.clone()], true, None).unwrap();
    let app = projects.resolve(None).unwrap().app.clone();
    let run = json!({"id":"run","batch":"b","classic":true,"status":"running","mode":"work","write":true,
        "steps":[{"role":"work","write":true,"status":"running","agent":"codex"}]});
    let mut s = app.lock().unwrap();
    s.data["rooms"] = json!([{"id":"one","name":"one","workspace":project,"messages":[],"tasks":[],"nativeRun":run},
        {"id":"two","name":"two","workspace":project,"messages":[],"tasks":[]}]);
    s.active.insert(
        "one".to_owned(),
        Live::new(tokio::sync::watch::channel(false).0),
    );
    drop(s);
    (tmp, app, project, run)
}

#[test]
fn a_session_that_brings_its_result_in_takes_no_permission_from_another_one() {
    let (_tmp, app, project, mut run) = fixture();
    let mut grant = json!({"workspace":project,"fullAccess":false,"allowTestShell":true});
    run["steps"][0] = json!({"role":"review","write":false,"status":"running","agent":"codex"});
    run["nativeAccess"] = grant.clone();
    grant["roomId"] = json!("one");
    grant["computerUse"] = json!(true);
    let mut s = app.lock().unwrap();
    s.data["rooms"][0]["nativeRun"] = run;
    s.data["rooms"][0]["nativeClassicAccess"] = grant;
    s.active.insert(
        "two".to_owned(),
        Live::new(tokio::sync::watch::channel(false).0),
    );
    for stage in ["review", "preparing", "merging", "cleanup"] {
        s.data["rooms"][1]["nativeRun"] = json!({"id":"other","status":"running","stage":stage});
        assert_eq!(s.changing_checkout(), stage != "review", "{stage}");
        let (scope, _) = devtools::agent_grant(&s, "one", 0, &project).expect(stage);
        assert_eq!(scope, devtools::CommandScope::ReadOnlyVerify);
        #[cfg(target_os = "macos")]
        browser_run(&s, "one", &project).expect(stage);
    }
}

#[tokio::test]
async fn memory_is_durable_room_only_and_rechecked_at_call_time() {
    let (_tmp, app, project, run) = fixture();
    let local = Local::open(&app, "one", 0, &project, &run, true)
        .unwrap()
        .unwrap();
    let tools = local.tools();
    assert!(
        tools
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == protocol::MEMORY)
    );
    for args in [
        json!({"note":" "}),
        json!({"note":"😀".repeat(141)}),
        json!({"note":"sk-123456789012"}),
        json!({"note":"GH_TOKEN = 9f86d081884c7d65"}),
        json!({"note":"{\"password\":\"hunter2hunter2\"}"}),
        json!({"note":"-----BEGIN OPENSSH PRIVATE KEY-----"}),
        json!({"note":"test","category":"bad"}),
        json!({"note":"test","author":"user"}),
    ] {
        assert_eq!(
            local.call("one", protocol::MEMORY, &args).await,
            Err("INVALID_INPUT")
        );
    }
    for note in [" API  공유\n규칙 ", "api 공유 규칙"] {
        let result = local
            .call(
                "one",
                protocol::MEMORY,
                &json!({"note":note,"category":"decision"}),
            )
            .await
            .unwrap();
        assert!(!result.to_string().contains("규칙"));
    }
    {
        let mut s = app.lock().unwrap();
        let data =
            quorum_store::validate_store(&std::fs::read_to_string(&s.file).unwrap()).unwrap();
        let room = &data["rooms"][0];
        let notes = room["sessionMemory"]["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["author"], "codex");
        assert_eq!(notes[0]["category"], "decision");
        for peer in ["anti", "claude"] {
            assert!(
                workflow::context(room, &json!({"agent":peer}), String::new())
                    .contains("API 공유 규칙")
            );
        }
        assert!(data["rooms"][1]["sessionMemory"].is_null());
        assert!(!project.join(".quorum").exists());
        s.data["rooms"][0]["autoSessionMemory"] = json!(false);
    }
    let args = json!({"note":"new note"});
    assert_eq!(
        local.call("one", protocol::MEMORY, &args).await,
        Err("PERMISSION_REQUIRED")
    );
    app.lock().unwrap().data["rooms"][0]["nativeRun"]["id"] = json!("another");
    assert_eq!(
        local.call("one", protocol::MEMORY, &args).await,
        Err("STALE_RUN")
    );
}

#[tokio::test]
async fn result_tool_preserves_blocked_needs_through_writer_output_without_granting_access() {
    let (_tmp, app, project, run) = fixture();
    let local = Local::open(&app, "one", 0, &project, &run, true)
        .unwrap()
        .unwrap();
    let tools = local.tools();
    let tool = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "quorum_report_result")
        .unwrap();
    let schema = &tool["inputSchema"];
    assert_eq!(schema["required"], json!(["status", "reason"]));
    let room = app.lock().unwrap().data["rooms"][0].clone();
    let writer = workflow::options(&room, &run["steps"][0], &project, true)
        .output_schema
        .unwrap();
    for key in ["need", "blockedNeed"] {
        assert_eq!(
            schema["properties"][key]["enum"],
            writer["properties"]["need"]["enum"]
        );
    }
    for (reason, key, need) in [
        ("conflict", "need", "userAction"),
        ("external", "blockedNeed", "userAction"),
        ("permission", "need", "fullAccess"),
        ("tool", "blockedNeed", "testShell"),
        ("permission", "need", "computerUse"),
    ] {
        let mut input = json!({"status":"blocked","reason":reason,"message":"pending"});
        input[key] = json!(need);
        local
            .call("one", "quorum_report_result", &input)
            .await
            .unwrap();
        let reports = local.reports();
        assert_eq!(reports.take_approval().unwrap(), None);
        let raw = reports.finish(String::new(), |_| unreachable!()).unwrap();
        let canonical: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(canonical["need"], need);
        assert!(canonical.get("blockedNeed").is_none());
        let mut current = room.clone();
        workflow::record_output(&mut current, 0, json!({"text":raw})).unwrap();
        assert_eq!(workflow::result_error(&current, 0), Some("TASK_BLOCKED"));
        for row in [&current["nativeRun"]["steps"][0], &current["messages"][0]] {
            assert_eq!(row["blockedReason"], reason);
            assert_eq!(row["blockedNeed"], need);
        }
    }
}

#[tokio::test]
async fn summary_only_follow_up_cannot_call_local_tools() {
    let (_tmp, app, project, run) = fixture();
    let local = Local::open(&app, "one", 0, &project, &run, true)
        .unwrap()
        .unwrap();
    local.reports().begin_summary().unwrap();
    for (name, args) in [
        (
            "quorum_report_result",
            json!({"status":"done","reason":"none"}),
        ),
        ("quorum_save_memory", json!({"note":"ignored"})),
    ] {
        assert_eq!(
            local.call("one", name, &args).await,
            Err("PERMISSION_REQUIRED")
        );
    }
    assert!(!local.reports().has_answer());
}

#[test]
fn scoped_protocol_tools_do_not_grant_shell_browser_or_external_tools() {
    let (_tmp, app, project, mut run) = fixture();
    let catalog = |run: &Value, write| {
        Local::open(&app, "one", 0, &project, run, write)
            .unwrap()
            .map(|l| {
                l.tools()
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| t["name"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let tools = catalog(&run, true);
    assert!(tools.contains(&"quorum_report_result".into()));
    assert!(tools.contains(&protocol::MEMORY.into()));
    assert!(
        !tools
            .iter()
            .any(|n| n.contains("browser") || n.contains("screenshot") || n.contains("command"))
    );
    for key in [
        "retry",
        "computerUse",
        "remote",
        "isolated",
        "demo",
        "automationId",
        "followupId",
        "mailId",
        "transfer",
    ] {
        let mut other = run.clone();
        other[key] = if key.ends_with("Id") {
            json!("id")
        } else {
            json!(true)
        };
        assert!(
            !catalog(&other, true).contains(&protocol::MEMORY.into()),
            "{key}"
        );
    }
    run["steps"][0]["role"] = json!("review");
    assert!(catalog(&run, false).is_empty());
    run["steps"][0]["role"] = json!("decide");
    assert_eq!(
        catalog(&run, false),
        [
            "quorum_update_brief",
            "quorum_submit_decision",
            protocol::MEMORY
        ]
    );
    app.lock().unwrap().data["rooms"][0]["autoSessionMemory"] = json!(false);
    assert_eq!(
        catalog(&run, false),
        ["quorum_update_brief", "quorum_submit_decision"]
    );
}

#[tokio::test]
async fn decision_catalog_and_submission_use_the_same_turn_scope() {
    let (_tmp, app, project, mut run) = fixture();
    run["steps"][0] = json!({"role":"decide","write":false,"status":"running","agent":"codex"});
    run["deciding"] = json!(true);
    run["pool"] = json!(["codex"]);
    run["coordinator"] = json!("codex");
    run["write"] = json!(false);
    run["resumable"] = json!([{"id":"task","agent":"codex","phase":"implement"}]);
    let name = "quorum_submit_decision";
    for may_edit in [false, true] {
        run["mayEdit"] = json!(may_edit);
        app.lock().unwrap().data["rooms"][0]["nativeRun"] = run.clone();
        let local = Local::open(&app, "one", 0, &project, &run, false)
            .unwrap()
            .unwrap();
        let tools = local.tools();
        let tool = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap();
        let fields = &tool["inputSchema"]["properties"];
        assert_eq!(fields["action"]["enum"], json!(workflow::offered(&run)));
        assert_eq!(
            fields["tasks"]["items"]["properties"]["agent"]["enum"],
            run["pool"]
        );
        assert_eq!(fields["write"]["enum"].is_null(), may_edit);
        for denied in [
            json!({"action":"approve","message":"x"}),
            json!({"action":"answer","message":"x","write":true}),
            json!({"action":"answer","message":"x","computerUse":true}),
        ] {
            assert_eq!(local.call("one", name, &denied).await, Err("INVALID_INPUT"));
        }
        let mut resume =
            json!({"action":"resume","message":"continue","taskId":"task","write":true});
        if !may_edit {
            assert_eq!(local.call("one", name, &resume).await, Err("INVALID_INPUT"));
            resume["write"] = json!(false);
        }
        assert!(!local.reports().has_answer());
        local.call("one", name, &resume).await.unwrap();
        assert!(local.reports().has_answer());
    }
}

// Run the transport against a private PATH, without mutating the test process
// environment or using the developer's git config, credential store or network.
#[tokio::test]
async fn room_gh_only_binds_the_selected_account_to_the_approved_read() {
    use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt};
    const FLAG: &str = "QUORUM_TEST_PRIVATE_GH";
    if std::env::var_os(FLAG).is_none() {
        let bin = tempfile::tempdir().unwrap();
        let stub = |name: &str, script: &str| {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o700)
                .open(bin.path().join(name))
                .unwrap();
            writeln!(file, "#!/bin/sh\n{script}").unwrap();
        };
        stub(
            "git",
            r#"case "$*" in
            *--show-toplevel) echo "$PWD";;
            *--name-only*) exit 0;;
            *get-url*) echo https://github.com/fixture/project.git;;
            *) exit 1;;
        esac"#,
        );
        stub(
            "gh",
            r#"test "$GH_CONFIG_DIR" = "$HOME/fixture-config" || exit 1
            case "$*" in
            "auth token --hostname github.com -u room-reader")
                test -z "$GH_TOKEN" && echo fixture-only-value;;
            "pr list --limit 20 --json number,state,title --repo fixture/project")
                test "$GH_HOST" = github.com || exit 1
                test "$GH_TOKEN" = fixture-only-value || exit 1
                printf '[{"number":7,"title":"%s"}]' "$GH_TOKEN";;
            *) exit 1;;
        esac"#,
        );
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(std::thread::current().name().unwrap())
            .env_clear()
            .env(FLAG, "1")
            .env("HOME", bin.path())
            .env("PATH", bin.path())
            .env("GH_TOKEN", "ambient-test-value")
            .env("GH_CONFIG_DIR", bin.path().join("fixture-config"))
            .env("CODEX_BIN", "/bin/sh")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    assert!(
        crate::agent::command("codex")
            .unwrap()
            .as_std()
            .get_envs()
            .any(|(key, value)| key == "GH_TOKEN" && value.is_none())
    );
    let (_tmp, app, project, mut run) = fixture();
    std::fs::create_dir(project.join(".git")).unwrap();
    let args = json!({"command":"gh pr list"});
    let open = |run: &Value| {
        Local::open(&app, "one", 0, &project, run, true)
            .unwrap()
            .unwrap()
    };
    app.lock().unwrap().data["rooms"][0]["ghAccount"] = json!("room-reader");
    assert_eq!(
        open(&run).call("one", "quorum_run_command", &args).await,
        Err("PERMISSION_REQUIRED")
    );
    {
        let mut s = app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        let grant = json!({"workspace":project,"fullAccess":true,"allowTestShell":false});
        room["nativeClassicAccess"] = grant.clone();
        run["nativeAccess"] = grant;
        room["nativeRun"] = run.clone();
    }
    let local = open(&run);
    let result = local
        .call("one", "quorum_run_command", &args)
        .await
        .unwrap();
    let data: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(data["stdout"], r#"[{"number":7,"title":"[redacted]"}]"#);
    assert!(
        !app.lock()
            .unwrap()
            .data
            .to_string()
            .contains("fixture-only-value")
    );
    let terminal = crate::terminal::Terminal::default();
    let request = |command: &str| json!({"confirmed":true, "command":command});
    let result = terminal
        .command(&app, "one", &request("gh pr list"))
        .await
        .unwrap();
    assert_eq!(result["stdout"], data["stdout"]);
    for command in [
        "env gh pr list",
        "/opt/homebrew/bin/gh issue list",
        "cd . && gh run list",
    ] {
        assert_eq!(
            terminal.command(&app, "one", &request(command)).await,
            Err("TERMINAL_BLOCKED")
        );
        assert_eq!(
            local
                .call("one", "quorum_run_command", &json!({"command":command}))
                .await,
            Err("TERMINAL_BLOCKED")
        );
    }
    let result = terminal
        .command(
            &app,
            "one",
            &request(r#"printf "%s" "$GH_CONFIG_DIR:$GH_TOKEN""#),
        )
        .await
        .unwrap();
    assert_eq!(result["stdout"], "/dev/null:");
    app.lock().unwrap().data["rooms"][0]["ghAccount"] = json!("other-reader");
    assert_eq!(
        local.call("one", "quorum_run_command", &args).await,
        Err("GH_ACCOUNT")
    );
    {
        let mut s = app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        let tests = json!({"workspace":project,"fullAccess":false,"allowTestShell":true});
        room["nativeClassicAccess"] = tests.clone();
        room["nativeRun"]["nativeAccess"] = tests;
    }
    let invalid = json!({"command":"gh pr list --repo elsewhere/project"});
    assert_eq!(
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            local.call("one", "quorum_run_command", &invalid)
        )
        .await
        .unwrap(),
        Err("TERMINAL_BLOCKED")
    );
}

#[tokio::test]
async fn automatic_writer_cannot_expand_the_check_relay_or_request_full_access() {
    let (_tmp, app, project, mut run) = fixture();
    run["requestedMode"] = json!("auto");
    let grant = json!({"workspace":project,"fullAccess":true,"allowTestShell":true});
    run["nativeAccess"] = grant.clone();
    {
        let mut s = app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        room["nativeRun"] = run.clone();
        room["nativeClassicAccess"] = grant;
    }
    let local = Local::open(&app, "one", 0, &project, &run, true)
        .unwrap()
        .unwrap();
    let tools = local.tools();
    assert!(
        tools
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "quorum_run_command")
    );
    assert!(!tools.to_string().contains("quorum_daemon"));
    for (name, args) in [
        (
            "quorum_run_command",
            json!({"command":"git push origin main"}),
        ),
        (
            "quorum_run_command",
            json!({"command":"npm test && git push"}),
        ),
        ("quorum_daemon_start", json!({"command":"npm run dev"})),
        (
            "quorum_request_permission",
            json!({"capability":"fullAccess","why":"testing"}),
        ),
        (
            "quorum_request_permission",
            json!({"capability":"computerUse","why":"testing"}),
        ),
    ] {
        assert_eq!(
            local.call("one", name, &args).await,
            Err("PERMISSION_REQUIRED")
        );
    }
}

#[tokio::test]
async fn auto_full_access_without_test_shell_grants_only_live_checks() {
    let (_tmp, app, project, mut run) = fixture();
    run["requestedMode"] = json!("auto");
    run["steps"][0]["taskId"] = json!("writer");
    let grant = json!({"workspace":project,"fullAccess":true,"allowTestShell":false});
    run["nativeAccess"] = grant.clone();
    {
        let mut s = app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        room["nativeRun"] = run.clone();
        room["nativeClassicAccess"] = grant;
        let (scope, _) = devtools::agent_grant(&s, "one", 0, &project).unwrap();
        assert_eq!(scope, devtools::CommandScope::ChecksOnly);
        assert_eq!(devtools::verification_roots(&s, "one").unwrap().1, None);
    }
    let local = Local::open(&app, "one", 0, &project, &run, true)
        .unwrap()
        .unwrap();
    let tools = local.tools();
    assert!(
        tools
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "quorum_run_command")
    );
    assert!(!tools.to_string().contains("quorum_daemon"));
    assert_eq!(
        local
            .call("one", "quorum_run_command", &json!({"command":"node -e x"}))
            .await,
        Err("PERMISSION_REQUIRED")
    );
    let mut s = app.lock().unwrap();
    s.data["rooms"][0]["nativeRun"]["retryScope"] =
        json!({"taskId":"another","key":"fullAccess","prior":{}});
    assert!(devtools::agent_grant(&s, "one", 0, &project).is_err());
    s.data["rooms"][0]["nativeRun"]["retryScope"]["taskId"] = json!("writer");
    assert!(devtools::agent_grant(&s, "one", 0, &project).is_ok());
    s.data["rooms"][0]["nativeClassicAccess"]["fullAccess"] = json!(false);
    assert!(devtools::agent_grant(&s, "one", 0, &project).is_err());
}

#[tokio::test]
async fn renewed_check_runs_only_in_the_confirmed_step_and_reports_the_exit_code() {
    let (_tmp, app, project, mut run) = fixture();
    std::fs::write(
        project.join("Cargo.toml"),
        "[package]\nname='sample'\nversion='0.0.1'\nedition='2021'\n[lib]\npath='lib.rs'",
    )
    .unwrap();
    std::fs::write(project.join("lib.rs"), "pub fn valid() {}").unwrap();
    run["requestedMode"] = json!("auto");
    run["retry"] = json!(true);
    run["steps"][0]["taskId"] = json!("retry");
    run["retryScope"] = json!({"taskId":"retry","key":"allowTestShell"});
    let grant = json!({"workspace":project,"fullAccess":true,"allowTestShell":true});
    run["nativeAccess"] = grant.clone();
    {
        let mut s = app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        room["nativeRun"] = run.clone();
        room["nativeClassicAccess"] = grant;
    }
    let local = Local::open(&app, "one", 0, &project, &run, true)
        .unwrap()
        .unwrap();
    assert_eq!(local.tools().as_array().unwrap().len(), 2);
    assert_eq!(local.tools()[1]["name"], "quorum_inspect_tfvars");
    let args = json!({"command":"cargo check"});
    let result = local
        .call("one", "quorum_run_command", &args)
        .await
        .unwrap();
    let report: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(report["exitCode"], 0);
    assert!(report["stdout"].is_null());
    app.lock().unwrap().data["rooms"][0]["nativeRun"]["retryScope"]["taskId"] = json!("different");
    assert_eq!(
        local.call("one", "quorum_run_command", &args).await,
        Err("PERMISSION_REQUIRED")
    );
}

#[tokio::test]
async fn anti_post_edit_review_exposes_only_structured_review_tool() {
    let (_tmp, app, project, mut run) = fixture();
    run["requiresEdit"] = json!(true);
    run["steps"] = json!([
        {"stepId":"edit","role":"work","write":true,"status":"done","agent":"codex"},
        {"stepId":"review","role":"review","write":false,"status":"running","agent":"anti","dependsOn":["edit"]}
    ]);
    app.lock().unwrap().data["rooms"][0]["nativeRun"] = run.clone();
    let local = Local::open(&app, "one", 1, &project, &run, false)
        .unwrap()
        .unwrap();
    let tools = local.tools();
    let names: Vec<_> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["quorum_submit_review"]);
    let open = || {
        Local::open(&app, "one", 1, &project, &run, false)
            .unwrap()
            .unwrap()
    };
    let answer = |result: Value| -> Value {
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    for bad in [
        json!({"message":"ok","verdict":"PASS","checks":[{"id":"other","status":"passed","evidence":"src/main.rs:10"}]}),
        json!({"message":"ok","verdict":"PASS","checks":[{"id":"edit","status":"failed","evidence":"src/main.rs:10"}]}),
        json!({"message":"ok","verdict":"PASS","checks":[{"id":"edit","status":"passed","evidence":"src/main.rs:10"}],"extra":1}),
    ] {
        let local = open();
        let first = local
            .call("one", "quorum_submit_review", &bad)
            .await
            .unwrap();
        assert_eq!(first["isError"], true);
        let first = answer(first);
        assert_eq!(first["ok"], false, "{bad}");
        assert_eq!(first["problems"].as_array().unwrap().len(), 1, "{first}");
        assert_eq!(first["requiredCheckIds"], json!(["edit"]));
        // A draft is better than nothing if no corrected report follows.
        assert!(local.reports().has_answer());
        let draft = local.reports().finish(String::new(), |_| panic!()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&draft).unwrap(), bad);
    }
    let local = open();
    let valid = json!({
        "message":"검증을 마쳤습니다.",
        "verdict":"PASS",
        "checks":[{"id":"edit","status":"passed","evidence":"src/main.rs:10 확인, 테스트 4건 통과"}]
    });
    let taken = local.call("one", "quorum_submit_review", &valid).await;
    assert!(taken.unwrap()["isError"].is_null());
    assert!(local.reports().has_answer());
    assert_eq!(
        local.call("one", "quorum_submit_review", &valid).await,
        Err("ALREADY_SUBMITTED")
    );
    let finished = local.reports().finish("".into(), |_| panic!()).unwrap();
    assert_eq!(workflow::review_decision(&finished, &run, 1), Some("PASS"));
}

#[tokio::test]
async fn isolated_worktree_exposes_only_test_shell_bound_to_worktree_path() {
    let (_tmp, app, project, mut run) = fixture();
    let wt = {
        let mut s = app.lock().unwrap();
        let data_dir = s.file.parent().unwrap().to_path_buf();
        let wt = data_dir.join("worktrees").join("wt-1");
        std::fs::create_dir_all(&wt).unwrap();
        let access = json!({
            "workspace": project,
            "fullAccess": false,
            "allowTestShell": true
        });
        let room = &mut s.data["rooms"][0];
        room["ghAccount"] = json!("octocat");
        room["fullAccess"] = json!(false);
        room["allowTestShell"] = json!(true);
        room["nativeClassicAccess"] = access;
        run["isolated"] = json!(true);
        run["parallelWorktrees"] = json!(true);
        run["worktree"] = json!({"id":"wt-root","path":data_dir.join("worktrees").join("wt-root")});
        run["steps"][0]["taskId"] = json!("t2");
        run["steps"][0]["parallelTree"] = json!({"path":wt,"integrated":false});
        run["nativeAccess"] = json!({
            "workspace": project,
            "fullAccess": false,
            "allowTestShell": true,
            "isolated": true
        });
        room["nativeRun"] = run.clone();
        wt
    };

    // Main project root or wrong path must not open an isolated Local session.
    assert!(
        Local::open(&app, "one", 0, &project, &run, true)
            .unwrap()
            .is_none()
    );

    let local = Local::open(&app, "one", 0, &wt, &run, true)
        .unwrap()
        .unwrap();
    let tools = local.tools();
    let names: Vec<_> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["quorum_run_command"]);

    // Gate keeps interactive writable tools disabled, allows shell, hides room ghAccount,
    // permits subdirectories inside the worktree, and auto-approves verified test commands.
    let subdir = wt.join("apps").join("web");
    std::fs::create_dir_all(&subdir).unwrap();
    let gate = crate::studio::classic::integrations::Gate::open(&app, "one", 0, &wt, true)
        .unwrap()
        .unwrap();
    assert!(!gate.interactive());
    assert_eq!(gate.gh_account().unwrap(), None);
    assert!(gate.permits_command(&json!({})));
    assert!(gate.permits_command(&json!({"cwd":"apps/web"})));
    assert!(gate.permits_command(&json!({"Cwd":subdir})));
    assert!(!gate.permits_command(&json!({"cwd":project})));
    assert!(!gate.permits_command(&json!({"cwd":"../escape"})));
    assert!(
        gate.ask("명령 실행", "node --test tests/foo.test.mjs", true)
            .await
            .unwrap()
    );

    // Retry steps without retryScope keep granted access when upgraded as an isolated batch.
    {
        let mut s = app.lock().unwrap();
        s.data["rooms"][0]["nativeRun"]["retry"] = json!(true);
    }
    let retried_run = app.lock().unwrap().data["rooms"][0]["nativeRun"].clone();
    assert!(
        Local::open(&app, "one", 0, &wt, &retried_run, true)
            .unwrap()
            .is_some()
    );
    assert!(
        crate::studio::classic::integrations::Gate::open(&app, "one", 0, &wt, true)
            .unwrap()
            .is_some()
    );

    // When room fullAccess is also granted on the isolated worktree, non-test shell commands
    // run without prompting (including on retry) while worktree path bounds, ghAccount
    // isolation, and non-command tool blocks stay intact.
    {
        let mut s = app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        room["fullAccess"] = json!(true);
        room["nativeClassicAccess"]["fullAccess"] = json!(true);
        room["nativeRun"]["nativeAccess"]["fullAccess"] = json!(true);
    }
    let full_run = app.lock().unwrap().data["rooms"][0]["nativeRun"].clone();
    assert!(
        Local::open(&app, "one", 0, &wt, &full_run, true)
            .unwrap()
            .is_some()
    );
    let full_gate = crate::studio::classic::integrations::Gate::open(&app, "one", 0, &wt, true)
        .unwrap()
        .unwrap();
    assert!(!full_gate.interactive());
    assert_eq!(full_gate.gh_account().unwrap(), None);
    assert!(!full_gate.permits_command(&json!({"cwd":project})));
    assert!(
        full_gate
            .ask(
                "명령 실행",
                "find . -maxdepth 4 -not -path '*/.*' -not -path './node_modules*' -type f | sort",
                true
            )
            .await
            .unwrap()
    );

    // Non-command tools remain blocked even inside the bound worktree.
    assert_eq!(
        local
            .call("one", protocol::MEMORY, &json!({"note":"isolated note"}))
            .await,
        Err("PERMISSION_REQUIRED")
    );
    assert_eq!(
        local
            .call(
                "one",
                "quorum_daemon_start",
                &json!({"command":"npm run dev","name":"dev"})
            )
            .await,
        Err("PERMISSION_REQUIRED")
    );
    assert_eq!(
        local
            .call(
                "one",
                "quorum_request_permission",
                &json!({"capability":"fullAccess","why":"need full"})
            )
            .await,
        Err("PERMISSION_REQUIRED")
    );
}

#[tokio::test]
async fn review_step_with_test_shell_exposes_read_only_verify_command_and_blocks_mutations() {
    let (_tmp, app, project, mut run) = fixture();
    let wt = {
        let mut s = app.lock().unwrap();
        let data_dir = s.file.parent().unwrap().to_path_buf();
        let wt = data_dir.join("worktrees").join("wt-review");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join("ok.js"), "export const answer = 42;\n").unwrap();
        let access = json!({
            "workspace": project,
            "fullAccess": false,
            "allowTestShell": true
        });
        let room = &mut s.data["rooms"][0];
        room["fullAccess"] = json!(false);
        room["allowTestShell"] = json!(true);
        room["nativeClassicAccess"] = access;
        run["isolated"] = json!(true);
        run["requiresEdit"] = json!(true);
        run["worktree"] = json!({"id":"wt-review","path":wt});
        run["nativeAccess"] = json!({
            "workspace": project,
            "fullAccess": false,
            "allowTestShell": true,
            "isolated": true
        });
        run["steps"] = json!([
            {"stepId":"edit","role":"work","write":true,"status":"done","agent":"codex"},
            {"stepId":"final-review","role":"review","write":false,"status":"running","agent":"claude"}
        ]);
        room["nativeRun"] = run.clone();
        wt
    };

    let local = Local::open(&app, "one", 1, &wt, &run, false)
        .unwrap()
        .expect("review step should open read-only verify shell");
    let tools = local.tools();
    let names: Vec<_> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["quorum_run_command", "quorum_inspect_tfvars"]);
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
    assert_eq!(tools[0]["annotations"]["destructiveHint"], false);

    let res = local
        .call(
            "one",
            "quorum_run_command",
            &json!({"command":"node --check ok.js"}),
        )
        .await
        .unwrap();
    let parsed: Value = serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["exitCode"], 0);

    // Mutating commands and arbitrary scripts remain strictly blocked.
    for blocked in [
        "git push origin main",
        "node -e 'process.exit(0)'",
        "./fixture-tool verify",
        "cat .env",
    ] {
        assert_eq!(
            local
                .call("one", "quorum_run_command", &json!({"command":blocked}))
                .await,
            Err("PERMISSION_REQUIRED"),
            "{blocked}"
        );
    }
    assert_eq!(
        local
            .call(
                "one",
                "quorum_daemon_start",
                &json!({"command":"npm run dev","name":"dev"})
            )
            .await,
        Err("PERMISSION_REQUIRED")
    );
    assert_eq!(
        local
            .call(
                "one",
                "quorum_request_permission",
                &json!({"capability":"fullAccess","why":"escalate"})
            )
            .await,
        Err("PERMISSION_REQUIRED")
    );

    // Related workspace ReadOnlyVerify: allow git -C <related> and cwd: <related>, reject outside.
    // Linked folders must be below HOME even when the isolated checkout is in /tmp.
    let related_fixture = tempfile::tempdir_in(crate::tools::home().unwrap()).unwrap();
    let root = related_fixture.path().canonicalize().unwrap();
    let related = root.join("sibling-infra");
    let unrelated = root.join("unrelated-secret");
    std::fs::create_dir_all(&related).unwrap();
    std::fs::create_dir_all(&unrelated).unwrap();
    assert_eq!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&related)
            .status()
            .unwrap()
            .code(),
        Some(0)
    );
    std::fs::write(related.join("main.tf"), "# tf").unwrap();
    {
        let mut s = app.lock().unwrap();
        let id = s.data["rooms"][0]["id"].clone();
        s.data["rooms"][0]["nativeClassicRelated"] = json!({
            "roomId": id,
            "workspace": project,
            "paths": [related],
            "allowSiblingRepos": false
        });
    }
    let rel_cmd = format!("git -C {} status --short", related.display());
    let rel_res = local
        .call("one", "quorum_run_command", &json!({"command": rel_cmd}))
        .await
        .unwrap();
    let rel_parsed: Value =
        serde_json::from_str(rel_res["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(rel_parsed["ok"], true);
    assert!(rel_parsed["stdout"].as_str().unwrap().contains("main.tf"));

    let cwd_res = local
        .call(
            "one",
            "quorum_run_command",
            &json!({"command": "git status --short", "cwd": related}),
        )
        .await
        .unwrap();
    let cwd_parsed: Value =
        serde_json::from_str(cwd_res["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(cwd_parsed["ok"], true);

    assert_eq!(
        local
            .call(
                "one",
                "quorum_run_command",
                &json!({"command": format!("git -C {} status --short", unrelated.display())}),
            )
            .await,
        Err("PERMISSION_REQUIRED")
    );
    assert_eq!(
        local
            .call(
                "one",
                "quorum_run_command",
                &json!({"command": "git status --short", "cwd": unrelated}),
            )
            .await,
        Err("PERMISSION_REQUIRED")
    );
    let git_status = json!({"command":"git status --short", "cwd":related});
    let diff = local
        .call(
            "one",
            "quorum_run_command",
            &json!({"command":format!("git -C {} diff --stat", related.display())}),
        )
        .await
        .unwrap();
    let diff: Value = serde_json::from_str(diff["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(diff["ok"], true);
    assert_eq!(diff["cwd"], json!(related));

    let scripts = related.join("scripts");
    let tf = related.join("terraform/dev");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::create_dir_all(&tf).unwrap();

    let marker = root.join("must-not-run");
    let script = format!("printf unexpected > '{}'\n", marker.display());
    std::fs::write(scripts.join("check.sh"), &script).unwrap();
    std::fs::write(tf.join("main.tf"), "locals {}\n").unwrap();
    std::fs::write(tf.join("dev.tfvars"), "key = \"private\"\n").unwrap();
    std::fs::write(tf.join("secrets.tf"), "locals {}\n").unwrap();
    std::os::unix::fs::symlink(scripts.join("check.sh"), scripts.join("link.sh")).unwrap();
    assert!(
        std::process::Command::new("git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "add",
                "-f",
                "--",
                "scripts",
                "terraform"
            ])
            .current_dir(&related)
            .status()
            .unwrap()
            .success()
    );
    let listing = json!({"command":"git ls-files terraform/dev scripts/", "cwd":related});
    for args in [
        listing.clone(),
        json!({"command":format!("git -C {} ls-files --cached -- terraform/dev scripts/", related.display())}),
    ] {
        let reply = local
            .call("one", "quorum_run_command", &args)
            .await
            .unwrap();
        let result: Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["cwd"], json!(related));
        assert_eq!(result["stdout"], "scripts/check.sh\nterraform/dev/main.tf");
    }
    std::fs::write(wt.join("local.sh"), &script).unwrap();
    let bash = json!({"command":"bash -n scripts/check.sh", "cwd":related});
    for args in [
        bash.clone(),
        json!({"command":"bash -n check.sh", "cwd":scripts}),
        json!({"command":"bash -n local.sh"}),
    ] {
        let reply = local
            .call("one", "quorum_run_command", &args)
            .await
            .unwrap();
        let result: Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["exitCode"], 0, "{result}");
        assert!(!marker.exists());
    }
    std::fs::write(scripts.join("broken.sh"), "if then opaque-test-value\n").unwrap();
    let reply = local
        .call(
            "one",
            "quorum_run_command",
            &json!({"command":"bash -n scripts/broken.sh", "cwd":related}),
        )
        .await
        .unwrap();
    let result: Value =
        serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(result["ok"], false);
    assert!(!result.to_string().contains("opaque-test-value"));

    let symlink = wt.join("linked");
    std::os::unix::fs::symlink(&related, &symlink).unwrap();
    for blocked in [
        json!({"command":"git status", "cwd": symlink}),
        json!({"command":"git status", "cwd": related.join("../sibling-infra")}),
        json!({"command":"git diff -- ../outside", "cwd": related}),
        json!({"command":rel_cmd, "cwd": related}),
        json!({"command":"npm test", "cwd":related}),
        json!({"command":"node --test", "cwd":related}),
        json!({"command":"git ls-files -- ../other", "cwd":related}),
        json!({"command":"git ls-files scripts/*", "cwd":related}),
        json!({"command":"git ls-files terraform/dev/dev.tfvars", "cwd":related}),
        json!({"command":"git ls-files --others", "cwd":related}),
        json!({"command":"bash scripts/check.sh", "cwd":related}),
        json!({"command":"bash -n scripts/link.sh", "cwd":related}),
        json!({"command":"bash -n ../scripts/check.sh", "cwd":scripts}),
        json!({"command":"bash -n scripts/check.sh", "cwd":unrelated}),
        json!({"command":"bash -n scripts/check.sh", "cwd":symlink}),
        json!({"command":"tofu fmt -check -diff terraform/dev/dev.tfvars", "cwd":related}),
        json!({"command":"tofu fmt -check terraform/dev/secrets.tf", "cwd":related}),
        json!({"command":"tofu validate", "cwd":tf}),
        json!({"command":format!("git -C {} -C {} status",related.display(), unrelated.display())}),
        json!({"command":format!("git -C {} diff --ext-diff",related.display())}),
        json!({"command":format!("git -C {} add main.tf",related.display())}),
    ] {
        assert_eq!(
            local.call("one", "quorum_run_command", &blocked).await,
            Err("PERMISSION_REQUIRED"),
            "{blocked}"
        );
    }
    let sensitive = "credentials.json";
    let denied = json!({"command":format!("sha256sum {sensitive}"), "cwd":scripts});
    assert_eq!(
        local.call("one", "quorum_run_command", &denied).await,
        Err("PERMISSION_REQUIRED")
    );
    std::fs::write(scripts.join("evidence.json"), b"abc").unwrap();
    let digest = json!({"command":"sha256sum -- evidence.json", "cwd":scripts});
    let response = local
        .call("one", "quorum_run_command", &digest)
        .await
        .unwrap();
    let evidence: Value =
        serde_json::from_str(response["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        evidence["stdout"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  evidence.json\n"
    );

    let trace = app.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][1]["trace"].to_string();
    assert!(trace.contains("SHA-256"));
    assert!(!trace.contains(sensitive) && !trace.contains("evidence.json"));

    // Neither a previously opened Local nor a previous successful call
    // retains the related grant after it has been removed from the room.
    app.lock().unwrap().data["rooms"][0]["nativeClassicRelated"]["paths"] = json!([]);
    for revoked in [
        digest,
        git_status,
        listing,
        bash,
        json!({"command":"bash -n check.sh", "cwd":scripts}),
    ] {
        assert_eq!(
            local.call("one", "quorum_run_command", &revoked).await,
            Err("PERMISSION_REQUIRED")
        );
    }
    assert!(!marker.exists());
}

fn init_node_test_repo(root: &Path) {
    std::fs::create_dir(root).unwrap();
    assert!(
        std::process::Command::new(crate::tools::locate("git").unwrap())
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["init", "-q", "--template="])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(
        root.join("linked.test.cjs"),
        "require('node:test')('linked cwd', () => require('node:assert/strict').equal(process.cwd(), __dirname));\n",
    )
    .unwrap();
}

fn linked_review_fixture(isolated: bool) -> (tempfile::TempDir, Local, PathBuf) {
    // Discovery requires a non-hidden parent under HOME. Keep every candidate
    // and the room state inside this fixture, even on machines with real repos.
    let tmp = tempfile::Builder::new()
        .prefix("quorum-linked-")
        .tempdir_in(crate::tools::home().unwrap())
        .unwrap();
    let (tmp, app, project, mut run) = fixture_in(tmp);
    let linked = project.with_file_name("linked");
    init_node_test_repo(&linked);
    let cwd = {
        let mut s = app.lock().unwrap();
        let grant = json!({"workspace":project,"fullAccess":true,"allowTestShell":false});
        run["nativeAccess"] = grant.clone();
        let cwd = if isolated {
            let wt = s.file.parent().unwrap().join("worktrees/review");
            std::fs::create_dir_all(&wt).unwrap();
            // An external link makes the primary stamp unavailable. The test
            // receipt must use the actual linked repository's stamp.
            std::os::unix::fs::symlink(&linked, wt.join("alias")).unwrap();
            run["isolated"] = json!(true);
            run["nativeAccess"]["isolated"] = json!(true);
            run["worktree"] = json!({"id":"review","path":wt});
            wt
        } else {
            project.clone()
        };
        let room = &mut s.data["rooms"][0];
        room["nativeClassicAccess"] = grant;
        room["nativeClassicAccess"]["roomId"] = json!("one");
        run["requiresEdit"] = json!(true);
        run["steps"] = json!([
            {"stepId":"edit","role":"work","write":true,"status":"done","agent":"codex"},
            {"stepId":"review","role":"review","write":false,"status":"running","agent":"claude","dependsOn":["edit"]}
        ]);
        room["nativeRun"] = run.clone();
        // Cover both explicit links from isolated reviews and sibling discovery.
        let paths = if isolated { vec![&linked] } else { vec![] };
        room["nativeClassicRelated"] = json!({
            "roomId":"one","workspace":project,"paths":paths,"allowSiblingRepos":!isolated
        });
        cwd
    };
    let local = Local::open(&app, "one", 1, &cwd, &run, false)
        .unwrap()
        .unwrap();
    (tmp, local, linked)
}

#[tokio::test]
async fn linked_review_records_node_tests_for_explicit_and_discovered_roots() {
    for isolated in [false, true] {
        let (_tmp, local, linked) = linked_review_fixture(isolated);
        let args = json!({"command":"node --test","cwd":linked,"checkId":"edit"});
        let reply = local
            .call("one", "quorum_run_command", &args)
            .await
            .unwrap();
        let result: Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["cwd"], json!(linked));
        assert_eq!(result["exitCode"], 0, "{result}");
        let proof = &result["verification"];
        assert_eq!(proof["complete"], true, "{result}");
        assert_eq!(proof["passed"], 1);
        assert_eq!(proof["skipped"], 0);
        assert!(proof["id"].as_str().is_some_and(|id| !id.is_empty()));

        // The same open relay must honor an unlink or disabled discovery.
        {
            let mut s = local.app.lock().unwrap();
            let related = &mut s.data["rooms"][0]["nativeClassicRelated"];
            related["paths"] = json!([]);
            related["allowSiblingRepos"] = json!(false);
        }
        assert_eq!(
            local.call("one", "quorum_run_command", &args).await,
            Err("PERMISSION_REQUIRED")
        );
    }
}

#[tokio::test]
async fn linked_review_rejects_aliases_unlinked_roots_and_stale_grants() {
    let (_tmp, local, linked) = linked_review_fixture(true);
    let subdir = linked.join("subdir");
    let other = linked.with_file_name("other");
    std::fs::create_dir(&subdir).unwrap();
    init_node_test_repo(&other);
    let test = |cwd: &Path| json!({"command":"node --test","cwd":cwd,"checkId":"edit"});
    for args in [
        test(&local.project.join("alias")),
        test(&subdir),
        test(&other),
        test(&linked.join("../linked")),
        json!({"command":"node -e 'process.exit(0)'","cwd":linked}),
        json!({"command":"node --test && git status","cwd":linked}),
    ] {
        assert_eq!(
            local.call("one", "quorum_run_command", &args).await,
            Err("PERMISSION_REQUIRED"),
            "{args}"
        );
    }
    let args = test(&linked);
    local.app.lock().unwrap().data["rooms"][0]["nativeRun"]["retryScope"] =
        json!({"taskId":"writer","key":"fullAccess","prior":{}});
    assert_eq!(
        local.call("one", "quorum_run_command", &args).await,
        Err("PERMISSION_REQUIRED")
    );
    {
        let mut s = local.app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        room["nativeRun"]["retryScope"] = Value::Null;
        room["nativeClassicAccess"]["fullAccess"] = json!(false);
    }
    assert_eq!(
        local.call("one", "quorum_run_command", &args).await,
        Err("PERMISSION_REQUIRED")
    );
}

#[tokio::test]
async fn auto_mode_isolated_gate_allows_verified_checks_and_blocks_arbitrary_commands() {
    let (_tmp, app, project, mut run) = fixture();
    let wt = {
        let mut s = app.lock().unwrap();
        let data_dir = s.file.parent().unwrap().to_path_buf();
        let wt = data_dir.join("worktrees").join("wt-auto-gate");
        std::fs::create_dir_all(&wt).unwrap();
        let test_only_access = json!({
            "workspace": project,
            "fullAccess": false,
            "allowTestShell": true
        });
        let room = &mut s.data["rooms"][0];
        room["fullAccess"] = json!(false);
        room["allowTestShell"] = json!(true);
        room["nativeClassicAccess"] = test_only_access;
        run["requestedMode"] = json!("auto");
        run["isolated"] = json!(true);
        run["parallelWorktrees"] = json!(true);
        run["requiresEdit"] = json!(true);
        run["worktree"] = json!({"id":"wt-root","path":data_dir.join("worktrees").join("wt-root")});
        run["nativeAccess"] = json!({
            "workspace": project,
            "fullAccess": false,
            "allowTestShell": true,
            "isolated": true
        });
        run["steps"] = json!([
            {
                "stepId": "shortsRecovery",
                "role": "work",
                "agent": "anti",
                "write": true,
                "status": "running",
                "taskId": "t1",
                "parallelTree": {"path": wt, "integrated": false}
            },
            {
                "stepId": "verifyCards",
                "role": "review",
                "agent": "anti",
                "write": false,
                "status": "running",
                "parallelTree": {"path": wt, "integrated": false}
            }
        ]);
        room["nativeRun"] = run.clone();
        wt
    };

    // 1. With allowTestShell=true & fullAccess=false in Auto mode:
    //    verified checks & read-only git commands pass; arbitrary scripts/tools remain blocked.
    let work_gate = crate::studio::classic::integrations::Gate::open(&app, "one", 0, &wt, true)
        .unwrap()
        .expect("auto work step gate should open");
    for allowed in [
        "node --test tests/foo.test.mjs",
        "git status --short",
        "git diff --stat 7a6fdc4b..HEAD",
        "npm run typecheck",
    ] {
        assert!(
            work_gate.ask("명령 실행", allowed, true).await.unwrap(),
            "expected allowed: {allowed}"
        );
    }
    assert_eq!(
        work_gate
            .ask("명령 실행", "git push origin main", true)
            .await,
        Err("PERMISSION_REQUIRED")
    );
    for blocked in [
        "./fixture-tool verify",
        "curl https://example.test",
        "node -e 'process.exit(0)'",
    ] {
        assert_eq!(
            work_gate.ask("명령 실행", blocked, true).await,
            Err("WORKSPACE_COMMAND_BLOCKED"),
            "expected blocked: {blocked}"
        );
    }

    // 2. With fullAccess=true in Auto mode (matching sandboxed workspace shell):
    //    local dev inspection/chains pass while external/network/system commands stay blocked.
    {
        let mut s = app.lock().unwrap();
        let full_access = json!({
            "workspace": project,
            "fullAccess": true,
            "allowTestShell": true
        });
        let room = &mut s.data["rooms"][0];
        room["fullAccess"] = json!(true);
        room["nativeClassicAccess"] = full_access;
        room["nativeRun"]["nativeAccess"] = json!({
            "workspace": project,
            "fullAccess": true,
            "allowTestShell": true,
            "isolated": true
        });
    }
    for allowed in [
        "rg -n foo services/card-news",
        "git status -sb",
        "node -e 'console.log(1)'",
        "node --test tests/foo.test.mjs && npm run typecheck",
    ] {
        assert!(
            work_gate.ask("명령 실행", allowed, true).await.unwrap(),
            "expected sandboxed fullAccess allowed: {allowed}"
        );
    }
    for blocked in [
        "curl https://example.test",
        "ssh prod",
        "docker ps",
        "launchctl list",
    ] {
        assert_eq!(
            work_gate.ask("명령 실행", blocked, true).await,
            Err("WORKSPACE_COMMAND_BLOCKED"),
            "expected external command blocked: {blocked}"
        );
    }
    for denied in ["git push origin main", "sudo ls"] {
        assert_eq!(
            work_gate.ask("명령 실행", denied, true).await,
            Err("PERMISSION_REQUIRED"),
            "expected denied: {denied}"
        );
    }

    // 3. Auto review step allows verified read-only git inspection and blocks mutations.
    let review_gate = crate::studio::classic::integrations::Gate::open(&app, "one", 1, &wt, false)
        .unwrap()
        .expect("auto review step gate should open with read-only verify shell");
    assert!(
        review_gate
            .ask("명령 실행", "git show --stat 7a6fdc4b", true)
            .await
            .unwrap()
    );
    assert!(
        review_gate
            .ask("명령 실행", "git reset --hard", true)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn github_grant_requires_the_original_writer_account_and_repository() {
    let (_tmp, app, project, mut run) = fixture();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&project)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "--quiet"]);
    git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/team/demo.git",
    ]);
    let grant = json!({"workspace":project,"fullAccess":true,"allowTestShell":false});
    run["nativeAccess"] = grant.clone();
    run["ghAccount"] = json!("owner");
    run["coordinator"] = json!("codex");
    run["directWork"] = json!(true);
    run["steps"][0]["stepId"] = json!("execute");
    {
        let mut s = app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        room["nativeRun"] = run.clone();
        room["nativeClassicAccess"] = grant;
        room["ghAccount"] = json!("owner");
    }
    let open = |run: &Value| {
        Local::open(&app, "one", 0, &project, run, true)
            .unwrap()
            .unwrap()
    };
    let local = open(&run).bind_github("one").await;
    let has_tool = |l: &Local| {
        l.tools()
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == github::NAME)
    };
    assert!(has_tool(&local));
    let next = local.clone().continued(true);
    assert!(!has_tool(&next));
    let status = json!({"action":"status"});
    assert_eq!(
        next.call("one", github::NAME, &status).await,
        Err("PERMISSION_REQUIRED")
    );
    for arg in [
        json!({"action":"status","repo":"other/repo"}),
        json!({"action":"status","account":"other"}),
        json!({"action":"publish","head":"a".repeat(40),"branch":"fiture/demo","base":"main","title":"bad\ntitle"}),
        json!({"action":"fetch","branch":"main","head":"0".repeat(40)}),
        json!({"action":"merge","admin":true,"pr":1}),
    ] {
        assert_eq!(
            local.call("one", github::NAME, &arg).await,
            Err("INVALID_INPUT")
        );
    }
    for (key, value) in [
        ("requestedMode", json!("auto")),
        ("retry", json!(true)),
        ("directWork", json!(false)),
    ] {
        let mut other = run.clone();
        other[key] = value;
        app.lock().unwrap().data["rooms"][0]["nativeRun"] = other.clone();
        assert!(!has_tool(&open(&other).bind_github("one").await));
    }
    app.lock().unwrap().data["rooms"][0]["nativeRun"] = run;
    app.lock().unwrap().data["rooms"][0]["ghAccount"] = json!("other");
    assert_eq!(
        local.call("one", github::NAME, &status).await,
        Err("PERMISSION_REQUIRED")
    );
    app.lock().unwrap().data["rooms"][0]["ghAccount"] = json!("owner");
    git(&[
        "remote",
        "set-url",
        "origin",
        "https://github.com/team/other.git",
    ]);
    assert_eq!(
        local.call("one", github::NAME, &status).await,
        Err("GH_REMOTE")
    );
}

#[tokio::test]
async fn linked_review_keeps_a_revoked_first_test_outstanding() {
    let (_tmp, local, linked) = linked_review_fixture(true);
    let args = json!({"command":"node --test","cwd":linked,"checkId":"edit"});
    let proofs = &local.reports.proofs;
    local.app.lock().unwrap().data["rooms"][0]["nativeClassicRelated"]["paths"] = json!([]);
    assert_eq!(
        local.call("one", "quorum_run_command", &args).await,
        Err("PERMISSION_REQUIRED")
    );
    let view = proofs.finish_review(&local.project, "", &[]).await.unwrap();
    assert!(!view.still_allowed(&[]));
}
