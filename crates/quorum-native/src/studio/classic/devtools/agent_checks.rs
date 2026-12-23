use super::*;
use crate::{projects::Projects, studio::Live};
use std::{os::unix::fs::PermissionsExt, time::Duration};
use tokio::{
    sync::watch,
    time::{sleep, timeout},
};

#[tokio::test]
async fn mock_cli_lifetime_is_bound_to_the_approved_room() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let tool = project.join("fixture-tool");
    std::fs::write(
        &tool,
        concat!(
            "#!/bin/sh\n",
            "case $1 in\n",
            "  verify) printf tested; printf warning >&2; exit 4;;\n",
            "  preview) echo ready; echo http://localhost:3000; /bin/sleep 10;;\n",
            "  *) exit 99;;\nesac\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
    let projects =
        Projects::from_args(&root.join("state"), vec![project.clone()], true, None).unwrap();
    let entry = projects.resolve(None).unwrap();
    let terminal = &entry.terminal;
    let shared = &entry.app;
    let grant = json!({"workspace":project,"fullAccess":true,"allowTestShell":false});
    {
        let mut s = shared.lock().unwrap();
        s.data["rooms"] = json!([{"id":"room","name":"Room","workspace":project,
        "nativeClassicAccess":grant,"messages":[],"tasks":[],"nativeRun":{
            "id":"run","batch":"batch","classic":true,"write":true,"mode":"work","status":"running","nativeAccess":grant,
            "steps":[{"role":"work","write":true,"agent":"codex","status":"running"},
                     {"role":"review","write":false,"agent":"claude","status":"running"}]
        }}]);
        let (stop, _) = watch::channel(false);
        s.active.insert("room".into(), Live::new(stop));
    }
    {
        let mut s = shared.lock().unwrap();
        s.data["rooms"][0]["nativeRun"]["selectedWorktree"] = json!("/another");
        assert!(agent_grant(&s, "room", 0, &project).is_err());
        s.data["rooms"][0]["nativeRun"]["selectedWorktree"] = Value::Null;
    }
    let action = "quorum_run_command";
    let args = json!({"command":"./fixture-tool verify"});
    assert!(
        terminal
            .agent_call(shared, "room", 1, &project, action, &args)
            .await
            .is_err()
    );
    assert!(
        terminal
            .agent_call(shared, "room", 0, &root, action, &args)
            .await
            .is_err()
    );
    assert!(
        terminal
            .agent_call(
                shared,
                "room",
                0,
                &project,
                action,
                &json!({"command":"cat .env"})
            )
            .await
            .is_err()
    );
    let checked = terminal
        .agent_call(shared, "room", 0, &project, action, &args)
        .await
        .unwrap();
    assert_eq!(checked["exitCode"], 4);
    assert_eq!(checked["stdout"], "tested");
    assert_eq!(checked["stderr"], "warning");
    let start = json!({"name":"web","command":"./fixture-tool preview","readyPattern":"ready","waitMs":2000});
    let mut ids = Vec::new();
    for _ in 0..2 {
        let job = terminal
            .agent_call(shared, "room", 0, &project, "quorum_daemon_start", &start)
            .await
            .unwrap();
        assert_eq!(job["ready"], true);
        ids.push(job["id"].as_str().unwrap().to_owned());
    }
    assert!(terminal.running());
    assert_eq!(
        terminal.room_jobs("room").unwrap()["daemons"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(terminal.room_jobs("other").unwrap()["daemons"], json!([]));
    assert!(terminal.stop_room_job(shared, "other", &ids[0]).is_err());
    let logs = terminal
        .agent_call(
            shared,
            "room",
            0,
            &project,
            "quorum_daemon_logs",
            &json!({"id":ids[0],"tail":2}),
        )
        .await
        .unwrap();
    assert_eq!(logs["logs"][0], "ready");
    terminal.stop_room_job(shared, "room", &ids[0]).unwrap();
    shared.lock().unwrap().active.remove("room");
    timeout(Duration::from_secs(4), async {
        while terminal.running() || terminal.room_jobs("room").unwrap()["daemons"] != json!([]) {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        terminal
            .agent_call(shared, "room", 0, &project, action, &args)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn scoped_gh_agent_commands_keep_data_arguments_isolated_and_block_exec() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let projects =
        Projects::from_args(&root.join("state"), vec![project.clone()], true, None).unwrap();
    let entry = projects.resolve(None).unwrap();
    let terminal = &entry.terminal;
    let shared = &entry.app;
    let grant = json!({"workspace":project,"fullAccess":true,"allowTestShell":false});
    {
        let mut s = shared.lock().unwrap();
        s.data["rooms"] = json!([{"id":"room","name":"Room","workspace":project,"ghAccount":"room-reader",
        "nativeClassicAccess":grant,"messages":[],"tasks":[],"nativeRun":{
            "id":"run","batch":"batch","classic":true,"write":true,"mode":"work","status":"running","nativeAccess":grant,
            "steps":[{"role":"work","write":true,"agent":"codex","status":"running"}]
        }}]);
        let (stop, _) = watch::channel(false);
        s.active.insert("room".into(), Live::new(stop));
    }
    let allowed = terminal
        .agent_call(
            shared,
            "room",
            0,
            &project,
            "quorum_run_command",
            &json!({"command":r#"printf '%s:%s:%s:%s:%s' "$GH_CONFIG_DIR" "$GH_PROMPT_DISABLED" "$GH_TOKEN" "$GITHUB_TOKEN" gh"#}),
        )
        .await
        .unwrap();
    assert_eq!(allowed["exitCode"], 0);
    assert_eq!(allowed["stdout"], "/dev/null:1:::gh");
    for command in [
        "npm exec -- gh pr list",
        "go test -exec gh ./...",
        "git grep -O gh pattern",
        "gh pr create",
    ] {
        assert_eq!(
            terminal
                .agent_call(
                    shared,
                    "room",
                    0,
                    &project,
                    "quorum_run_command",
                    &json!({"command":command}),
                )
                .await,
            Err("TERMINAL_BLOCKED"),
            "{command}"
        );
    }
    assert_eq!(
        terminal
            .agent_call(
                shared,
                "room",
                0,
                &project,
                "quorum_daemon_start",
                &json!({"name":"gh-daemon","command":"gh pr list"}),
            )
            .await,
        Err("TERMINAL_BLOCKED")
    );
}

// Turning on full access for a room does not reach a run that was admitted
// without it, also when that run goes on afterwards.
#[test]
fn linked_projects_follow_the_permissions_of_the_run() {
    let tmp = tempfile::Builder::new()
        .prefix("quorum-linked-")
        .tempdir_in(crate::tools::home().unwrap())
        .unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (project, linked) = (root.join("project"), root.join("linked"));
    for dir in [&project, &linked] {
        std::fs::create_dir(dir).unwrap();
    }
    let app = Studio::open(&root.join("state"), &project, true, None).unwrap();
    let mut s = app.lock().unwrap();
    let access = |full| json!({"workspace":project,"fullAccess":full,"allowTestShell":true});
    s.data["rooms"] = json!([{"id":"room","workspace":project,"nativeClassicAccess":access(true),
        "nativeClassicRelated":{"roomId":"room","workspace":project,"paths":[linked],"allowSiblingRepos":false},
        "nativeRun":{"id":"run","batch":"batch","classic":true,"write":true,"mode":"work","status":"running",
            "nativeAccess":access(true),
            "steps":[{"role":"review","write":false,"agent":"claude","status":"running"}]}}]);
    s.active
        .insert("room".into(), Live::new(watch::channel(false).0));
    let roots = |s: &Studio| linked_test_roots(s, "room", 0, &project).unwrap();
    assert_eq!(roots(&s), [linked]);
    s.data["rooms"][0]["nativeRun"]["nativeAccess"] = access(false);
    assert!(roots(&s).is_empty());
}
