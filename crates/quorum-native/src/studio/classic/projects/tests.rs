use super::*;
use std::{fs, os::unix::fs::symlink};
use tempfile::{TempDir, tempdir};

fn fixture() -> (TempDir, Shared) {
    let dir = tempdir().unwrap();
    let root = dir.path().join("workspace");
    fs::create_dir(&root).unwrap();
    let shared = Studio::open(&dir.path().join("store"), &root, true, None).unwrap();
    {
        let mut s = shared.lock().unwrap();
        let mut next = s.data.clone();
        let mut rooms = Vec::new();
        for (id, name) in [
            ("a", "Analysis"),
            ("b", "Build"),
            ("c", "Check"),
            ("chat", "Chat"),
        ] {
            rooms.push(json!({"id":id,"name":name,"messages":[],"tasks":[],"history":[],"workspace":if id=="chat"{""}else{project(&next)}}));
        }
        next["rooms"] = json!(rooms);
        s.commit(next).unwrap();
    }
    (dir, shared)
}
fn link(shared: &Shared, id: &str, source: &str) -> Result<Value> {
    let b = change(shared, "board", id, &Value::Null)?;
    change(
        shared,
        "coordination",
        id,
        &json!({"version":b["coordination"]["version"],"prerequisites":[source],"protectOutputs":true}),
    )
}
#[test]
fn brief_revisions_are_persistent_and_general_chats_are_private() {
    let (dir, shared) = fixture();
    let b = change(&shared, "board", "a", &Value::Null).unwrap();
    assert_eq!(arr(&b["rooms"]).len(), 3);
    let mut input = json!({"workspace":b["workspace"],"revision":0,"goal":"  compare  ","decisions":"","criteria":""});
    let saved = change(&shared, "brief", "b", &input).unwrap();
    assert_eq!(saved["goal"], "compare");
    assert_eq!(saved["revision"], 1);
    assert_eq!(change(&shared, "brief", "c", &input), Err("STALE_RUN"));
    input["workspace"] = json!("");
    input["goal"] = json!("token = test");
    assert_eq!(
        change(&shared, "brief", "chat", &input),
        Err("INVALID_INPUT")
    );
    input["goal"] = json!("private");
    change(&shared, "brief", "chat", &input).unwrap();
    drop(shared);
    let shared = Studio::open(
        &dir.path().join("store"),
        &dir.path().join("workspace"),
        true,
        None,
    )
    .unwrap();
    let b = change(&shared, "board", "a", &Value::Null).unwrap();
    assert_eq!(b["brief"], saved);
    let private = change(&shared, "board", "chat", &Value::Null).unwrap();
    assert_eq!(private["brief"]["goal"], "private");
    assert_eq!(private["workspace"], "");
    assert_eq!(arr(&private["rooms"]).len(), 1);
}
#[test]
fn graph_blocks_cycles_stale_configuration_and_changed_transitive_outputs() {
    let (dir, shared) = fixture();
    let root = dir.path().join("workspace").canonicalize().unwrap();
    let path = root.join("result.json");
    fs::write(&path, "[1]").unwrap();
    let first = link(&shared, "b", "a").unwrap();
    assert_eq!(link(&shared, "a", "b"), Err("INVALID_INPUT"));
    assert_eq!(link(&shared, "a", "chat"), Err("WRONG_PROJECT"));
    link(&shared, "c", "b").unwrap();
    assert_eq!(
        change(
            &shared,
            "coordination",
            "c",
            &json!({"version":first["coordination"]["version"],"prerequisites":[],"protectOutputs":false})
        ),
        Err("STALE_RUN")
    );
    let mut s = shared.lock().unwrap();
    let data = &mut s.data;
    assert_eq!(
        admission(data, "c", &root, true),
        Err("PREREQUISITES_BLOCKED")
    );
    let r = find(data, "a").unwrap();
    r["outputFiles"] = json!(["result.json"]);
    r["nativeRun"] = json!({"id":"writeA","write":true,"status":"done"});
    finish(&root, r);
    let input = admission(data, "b", &root, true).unwrap();
    let r = find(data, "b").unwrap();
    r["nativeRun"] = json!({"id":"writeB","write":true,"status":"done"});
    pin(&mut r["nativeRun"], input);
    assert_eq!(admission(data, "c", &root, true).unwrap()["count"], 1);
    fs::write(&path, "[2]").unwrap();
    assert_eq!(admission(data, "c", &root, true), Err("OUTPUT_CHANGED"));
    find(data, "a").unwrap()["nativeRun"]["id"] = json!("nextWrite");
    assert_eq!(
        admission(data, "c", &root, true),
        Err("PREREQUISITES_BLOCKED")
    );
}
#[test]
fn transfer_rechecks_files_at_save_and_approval_and_never_imports_commands() {
    let (dir, shared) = fixture();
    let root = dir.path().join("workspace").canonicalize().unwrap();
    fs::write(root.join("out.json"), "{}").unwrap();
    let doc = json!({"schemaVersion":1,"name":"handoff","brief":{"goal":"review","criteria":"","decisions":"","revision":1},"rooms":[{
        "name":"other","outputs":[{"path":"out.json"}],"steps":[{"title":"work item","status":"stopped","agent":"codex","instruction":"UNTRUSTED"}],
        "verifyCommand":"UNTRUSTED","sessions":{"codex":"UNTRUSTED"},"fullAccess":true
    }]});
    let mut body = json!({"workspace":root,"sourceIndex":0,"document":doc,"fields":["goal"]});
    let view = change(&shared, "transfer-preview", "a", &body).unwrap();
    assert!(!view.to_string().contains("UNTRUSTED"));
    body["key"] = view["key"].clone();
    body["assignments"] = json!(vec!["codex"; arr(&view["tasks"]).len()]);
    fs::write(root.join("out.json"), "[1]").unwrap();
    assert_eq!(
        change(&shared, "transfer-plan", "a", &body),
        Err("STALE_RUN")
    );
    fs::write(root.join("out.json"), "{}").unwrap();
    let result = change(&shared, "transfer-plan", "a", &body).unwrap();
    assert_eq!(result["revision"], 1);
    let s = shared.lock().unwrap();
    let r = get(&s.data, "a").unwrap();
    assert_eq!(r["plan"]["status"], "pending");
    assert!(r["nativeRun"].is_null());
    assert!(!r.to_string().contains("UNTRUSTED"));
    assert_eq!(check_plan(&s.data, r, &root), Ok(()));
    fs::write(root.join("out.json"), "[]").unwrap();
    assert_eq!(check_plan(&s.data, r, &root), Err("STALE_RUN"));
}
#[test]
fn inspection_rejects_symlinks_escape_and_invalid_json() {
    let (dir, _shared) = fixture();
    let root = dir.path().join("workspace").canonicalize().unwrap();
    let other = dir.path().join("outside");
    fs::write(&other, "text").unwrap();
    symlink(&other, root.join("link")).unwrap();
    fs::write(root.join("out.json"), "{").unwrap();
    let mut budget = files::LIMIT;
    for p in ["link", "../outside", "out.json", ".env", "/tmp/file"] {
        assert!(files::check(&root, p, &mut budget)["error"].is_string());
    }
}
#[test]
fn reopened_followups_require_reapproval() {
    let (dir, shared) = fixture();
    link(&shared, "b", "a").unwrap();
    {
        let mut s = shared.lock().unwrap();
        let mut next = s.data.clone();
        find(&mut next, "b").unwrap()["followup"] =
            json!({"id":"scheduled","status":"waiting","text":"private"});
        s.commit(next).unwrap();
    }
    drop(shared);
    let shared = Studio::open(
        &dir.path().join("store"),
        &dir.path().join("workspace"),
        true,
        None,
    )
    .unwrap();
    let b = change(&shared, "board", "b", &Value::Null).unwrap();
    assert_eq!(b["rooms"][1]["followup"]["status"], "held");
    assert!(b["rooms"][1]["followup"]["text"].is_null());
    let result = change(&shared, "followup-cancel", "b", &json!({"id":"scheduled"})).unwrap();
    assert_eq!(result["status"], "cancelled");
}
#[test]
fn human_verdict_records_each_model_once_and_adjusts_weight() {
    let mut data = json!({"rooms":[{"id":"w"}]});
    let votes = json!({"preset":"general","humanDecision":{"decision":"adopt","favoredAgents":[]},"votes":[
        {"agent":"claude","modelId":"Shared","vote":"approve"},
        {"agent":"codex","modelId":"shared","vote":"approve"},
        {"agent":"anti","vote":"block","confidence":"high"}
    ]});
    assert_eq!(weight(&data, "codex", "shared", "general"), 1.0);
    let models = record_decision(&mut data, "w", &votes).unwrap();
    assert_eq!(arr(&models).len(), 2);
    assert_eq!(models[0]["events"]["humanAdopted"], 1);
    assert_eq!(models[1]["score"], -1.2);
    assert!(weight(&data, "codex", "SHARED", "general") > 1.);
    assert!(weight(&data, "anti", "", "general") < 1.);
}

#[test]
fn only_an_approved_local_verification_command_holds_dependencies() {
    let (dir, shared) = fixture();
    let root = dir.path().join("workspace").canonicalize().unwrap();
    link(&shared, "b", "a").unwrap();
    let mut s = shared.lock().unwrap();
    let data = &mut s.data;
    let r = find(data, "a").unwrap();
    r["verifyCommand"] = json!("npm test");
    r["nativeRun"] = json!({"id":"written","status":"done","mode":"work","write":true});
    assert!(admission(data, "b", &root, true).is_ok());
    find(data, "a").unwrap()["nativeClassicVerify"] = json!("npm test");
    assert_eq!(
        admission(data, "b", &root, true),
        Err("PREREQUISITES_BLOCKED")
    );
    for result in [
        json!({"ok":true,"command":"npm test"}),
        json!({"ok":true,"command":"npm test","exitCode":0,"runId":"previous"}),
        json!({"ok":true,"command":"npm test","exitCode":1,"runId":"written"}),
        json!({"ok":true,"command":"npm test","exitCode":0,"runId":"written","status":"not_run"}),
        json!({"ok":true,"command":"npm test","exitCode":0,"runId":"written","tests":{"complete":false,"skipped":1}}),
    ] {
        find(data, "a").unwrap()["nativeRun"]["verification"] = result;
        assert_eq!(
            admission(data, "b", &root, true),
            Err("PREREQUISITES_BLOCKED")
        );
    }
    find(data, "a").unwrap()["nativeRun"]["verification"] =
        json!({"ok":true,"command":"npm test","exitCode":0,"runId":"written"});
    assert!(admission(data, "b", &root, true).is_ok());
}

#[test]
fn a_project_keeps_no_secret_in_any_form() {
    let slack = format!("xoxb-{}", "12ab".repeat(8));
    for text in [
        r#"{"password": "hunter2hunter2"}"#,
        "DB_PASSWD=hunter2hunter2",
        "PGPASSWORD hunter2hunter2",
        slack.as_str(),
    ] {
        let text = json!(format!("로그인을 고친다. {text}"));
        assert_eq!(clean(&text, 1200, true), Err("INVALID_INPUT"), "{text}");
        assert_eq!(clean_line(&text), "", "{text}");
    }
    let harmless = json!("비밀번호는 8자 이상으로 받는다.");
    assert_eq!(clean(&harmless, 1200, true), Ok(harmless.as_str().unwrap()));
}

#[tokio::test]
async fn other_agents_review_a_copy_that_was_once_taken_as_it_was() {
    let (dir, shared) = fixture();
    let copy = dir.path().join("store/worktrees/b1");
    let mut s = shared.lock().unwrap();
    let r = find(&mut s.data, "a").unwrap();
    r["enabledAgents"] = json!(["codex", "claude"]);
    r["nativeRun"] = json!({"id":"old","batch":"b1","classic":true,"mode":"work","text":"합계 고치기",
        "write":true,"requiresEdit":true,"isolated":true,"worktree":{"id":"b1","path":copy},
        "status":"failed","error":"WORKTREE_CONFLICT","refused":{"code":"WORKTREE_CONFLICT"},
        "accepted":{"code":"REVIEW_BLOCKED"},"proof":{"status":"unverified"},"browserRetry":{"prior":"x"},
        "pool":["codex","claude"],"coordinator":"codex","profiles":{},
        "steps":[{"stepId":"edit","role":"work","agent":"codex","write":true,"status":"done","dependsOn":[]},
            {"stepId":"review","role":"review","agent":"claude","write":false,"status":"failed",
             "error":"REVIEW_BLOCKED","dependsOn":["edit"]}]});
    let links =
        json!(["codex", "claude"].map(|id| json!({"id":id,"installed":true,"loggedIn":true})));
    let body = json!({"workflowId":"b1"});
    s.set_shared(vec!["a".into()]);
    let refused = recovery::handle(&mut s, &shared, "a", &body, false, &links);
    assert_eq!(refused, Err("ROOM_SHARED"));
    s.set_shared(Vec::new());
    let view = recovery::handle(&mut s, &shared, "a", &body, false, &links).unwrap();
    let chosen = json!([{"id":"review","agent":"codex","fresh":true}]);
    let body = json!({"workflowId":"b1","key":view["key"],"assignments":chosen});
    recovery::handle(&mut s, &shared, "a", &body, true, &links).unwrap();
    s.active.remove("a").unwrap().stop.send_replace(true);
    let run = &get(&s.data, "a").unwrap()["nativeRun"];
    assert_eq!(run["steps"][1]["status"], "waiting");
    assert!(run["steps"][1]["error"].is_null(), "{run}");
    for key in ["accepted", "proof", "refused", "browserRetry"] {
        assert!(run[key].is_null(), "{key}: {run}");
    }
}
