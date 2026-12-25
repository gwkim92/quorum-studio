use super::super::lab::Lab;
use super::*;

/// An edit by Codex with a review by Claude that ended with this report.
fn reviewed_room(report: Value) -> Value {
    json!({"id":"r","workspace":"/project","tasks":[],
        "messages":[{"id":"m","author":"claude","text":"검토 결과","runId":"run","nativeBatch":"batch",
            "nativeStep":"review","nativeChecks":report["checks"],"nativeFindings":report["findings"]}],
        "nativeRun":{"id":"run","batch":"batch","classic":true,"mode":"work","write":true,
            "status":"failed","error":"REVIEW_BLOCKED",
            "requirements":[{"id":"r1","criterion":"장바구니 합계가 할인과 함께 계산된다"}],
            "steps":[{"stepId":"edit","role":"work","agent":"codex","write":true,"status":"done",
                      "title":"장바구니 합계 고치기","requirementIds":["r1"]},
                     {"stepId":"review","role":"review","agent":"claude","write":false,"status":"failed",
                      "error":"REVIEW_BLOCKED","dependsOn":["edit"],"reviewStop":"pending"}]}})
}

fn not_run() -> Value {
    json!({"checks":[{"id":"r1","status":"not_run","basis":"command","evidence":"테스트를 실행할 수 없었습니다",
        "recheckCommand":"npm test"}],"findings":[]})
}

fn outcome(room: &Value) -> Value {
    let mut out =
        json!({"status":"error","error":room["nativeRun"]["error"],"failure":{"kind":"approval"}});
    attach(
        room,
        &room["nativeRun"],
        &undone(room, &room["nativeRun"]["batch"]),
        &mut out,
    );
    out
}

#[test]
fn finished_work_without_proof_is_done_but_unverified() {
    let room = reviewed_room(not_run());
    let run = outcome(&room);
    assert_eq!(run["status"], "done");
    assert!(run["error"].is_null() && run["failure"].is_null());
    let result = &run["outcome"];
    assert_eq!(result["version"], 1);
    assert_eq!(result["state"], "unverified");
    assert_eq!(result["cause"], "permission_tests");
    assert_eq!(result["code"], "REVIEW_BLOCKED");
    assert_eq!(
        result["open"],
        json!([{"id":"r1","kind":"requirement","label":"장바구니 합계가 할인과 함께 계산된다",
            "evidence":"테스트를 실행할 수 없었습니다","command":"npm test"}])
    );
}

#[test]
fn a_result_says_when_its_author_was_also_its_reviewer() {
    let mut room = reviewed_room(json!({"checks":[],"findings":[]}));
    room["nativeRun"]["status"] = json!("done");
    room["nativeRun"]["error"] = Value::Null;
    let notes = |room: &Value| outcome(room)["outcome"]["notes"].clone();
    assert_eq!(notes(&room), json!([]));
    room["nativeRun"]["steps"][1]["agent"] = json!("codex");
    assert_eq!(
        notes(&room),
        json!(["작업한 에이전트가 직접 검토했습니다."])
    );
    // With one agent there is no choice to explain.
    room["enabledAgents"] = json!(["codex"]);
    assert_eq!(notes(&room), json!([]));
}

#[test]
fn the_cause_of_missing_proof_follows_the_permission_and_the_report() {
    let cause = |room: &Value| {
        let run = outcome(room);
        assert_eq!(run["outcome"]["state"], "unverified");
        run["outcome"]["cause"].as_str().unwrap().to_owned()
    };
    let mut room = reviewed_room(not_run());
    // The tool was there, so permission is not what is missing.
    room["nativeRun"]["nativeAccess"] = json!({"workspace":"/project","allowTestShell":true});
    assert_eq!(cause(&room), "tests_unavailable");
    room["nativeRun"]["nativeAccess"] = Value::Null;
    // A card allowed one check for this run. Another one is still open.
    room["nativeRun"]["steps"][1]["reviewStats"] = json!({"executed":1});
    assert_eq!(cause(&room), "permission_tests");
    room["nativeRun"]["steps"][1]["reviewStats"] = Value::Null;
    // Nobody can permit tests in a scheduled run by clicking.
    room["nativeRun"]["automationId"] = json!("job");
    assert_eq!(cause(&room), "tests_unavailable");
    room["nativeRun"]["automationId"] = Value::Null;
    for (stop, expected) in [
        ("browser", "browser_check"),
        ("source_unreadable", "user_action"),
        ("invalid_report", "report_incomplete"),
    ] {
        room["nativeRun"]["steps"][1]["reviewStop"] = json!(stop);
        assert_eq!(cause(&room), expected, "{stop}");
    }
    // The review itself never ran.
    for (code, expected) in [
        ("PERMISSION_REQUIRED", "permission_tests"),
        ("QUOTA_LIMIT", "quota"),
        ("LOGIN_REQUIRED", "login"),
        ("OVERLOADED", "overloaded"),
        ("OFFLINE", "offline"),
        ("CONTEXT_FULL", "context_full"),
        ("MODEL_UNAVAILABLE", "model_missing"),
        ("CLAUDE_CANNOT_ASK", "claude_unasked"),
        ("CODEX_CANNOT_ASK", "codex_unasked"),
        ("TIMEOUT", "timeout"),
    ] {
        room["nativeRun"]["error"] = json!(code);
        room["nativeRun"]["steps"][1]["error"] = json!(code);
        assert_eq!(cause(&room), expected, "{code}");
    }
}

#[test]
fn defects_and_failing_checks_need_a_fix() {
    let defect = "할인이 두 번 적용됩니다. src/cart.js 12행에서 합계를 구한 뒤 다시 뺍니다.";
    let room = reviewed_room(
        json!({"checks":[{"id":"r1","status":"passed","basis":"source"}],
        "findings":[{"id":"r1","evidence":defect}]}),
    );
    let run = outcome(&room);
    assert_eq!(run["status"], "blocked");
    assert_eq!(run["outcome"]["state"], "needs_fix");
    assert_eq!(run["outcome"]["cause"], "defect");
    let open = &run["outcome"]["open"][0];
    assert_eq!(open["kind"], "defect");
    assert_eq!(open["label"], "할인이 두 번 적용됩니다.");
    assert_eq!(open["evidence"], defect);

    let failed = json!({"checks":[{"id":"r1","status":"failed","basis":"command",
        "evidence":"2 failed","recheckCommand":"npm test"}],"findings":[]});
    let mut room = reviewed_room(failed);
    room["nativeRun"]["nativeAccess"] = json!({"workspace":"/project","allowTestShell":true});
    room["nativeRun"]["steps"][1]["reviewStats"] = json!({"executed":1});
    let run = outcome(&room);
    assert_eq!(run["outcome"]["state"], "needs_fix");
    assert_eq!(run["outcome"]["cause"], "check_failed");
    // The host saw the command and did not see it fail.
    let step = &mut room["nativeRun"]["steps"][1];
    step["reviewStop"] = json!("evidence");
    step["reviewCorrection"] = json!({"issue":"insufficient_evidence","checkIds":["r1"]});
    assert_eq!(outcome(&room)["outcome"]["cause"], "report_incomplete");
    // Without a single execution the word "failed" only means "not run".
    room["nativeRun"]["steps"][1]["reviewStats"] = Value::Null;
    assert_eq!(outcome(&room)["outcome"]["state"], "unverified");
}

#[test]
fn a_claimed_pass_does_not_hide_a_command_that_the_host_saw_fail() {
    let claim = json!({"checks":[{"id":"r1","status":"passed","evidence":"npm test passed"}],"findings":[]});
    let mut room = reviewed_room(claim);
    let review = &mut room["nativeRun"]["steps"][1];
    review["reviewStats"] = json!({"executed":1,"reused":0,"passed":0,"failed":1,"pending":0});
    review["pendingVerification"] = json!([{"check":"r1","command":"npm test"}]);
    let run = outcome(&room);
    assert_eq!(run["status"], "blocked");
    assert_eq!(run["outcome"]["state"], "needs_fix");
    assert_eq!(run["outcome"]["cause"], "check_failed");
    let open = &run["outcome"]["open"][0];
    assert_eq!(open["command"], "npm test");
    assert_ne!(open["evidence"], "npm test passed");

    // A command that never ran failed nothing.
    room["nativeRun"]["steps"][1]["reviewStats"] = json!({"executed":0,"failed":0,"pending":1});
    assert_eq!(outcome(&room)["outcome"]["state"], "unverified");
}

#[test]
fn one_reason_is_listed_once_under_the_name_the_user_knows() {
    let said = "배송비까지 할인됩니다.";
    let check = |id: &str, evidence: &str| json!({"id":id,"status":"failed","basis":"inspection","evidence":evidence});
    let mut room = reviewed_room(
        json!({"checks":[check("edit", said), check("repair1", "그대로입니다"),
        check("r1", said)],"findings":[]}),
    );
    let kinds = |room: &Value| {
        let result = outcome(room)["outcome"].take();
        let text = |v: &Value| v["id"].as_str().unwrap().to_owned();
        rows(&result["open"]).iter().map(text).collect::<Vec<_>>()
    };
    assert_eq!(kinds(&room), ["r1"]);
    room["messages"][0]["nativeFindings"] = json!([{"id":"r1","evidence":said}]);
    assert_eq!(kinds(&room), ["finding1"]);
    // A different reason is not hidden behind the first one.
    room["messages"][0]["nativeChecks"][0]["evidence"] = json!("합계가 비어 있습니다.");
    assert_eq!(kinds(&room), ["finding1", "edit"]);
}

#[test]
fn the_host_check_decides_without_a_report() {
    let mut room = reviewed_room(json!({"checks":[],"findings":[]}));
    let run = &mut room["nativeRun"];
    run["error"] = json!("VERIFY_FAILED");
    run["steps"][1]["error"] = json!("VERIFY_FAILED");
    run["verification"] = json!({"command":"npm test","status":"failed","ok":false,"exitCode":1,
        "tests":{"passed":5,"failed":1,"skipped":0,"complete":true}});
    let result = outcome(&room)["outcome"].take();
    assert_eq!(result["state"], "needs_fix");
    assert_eq!(result["cause"], "check_failed");
    assert_eq!(result["open"][0]["command"], "npm test");
    assert_eq!(
        result["checks"],
        json!({"command":"npm test","passed":5,"failed":1,"skipped":0,"source":"host"})
    );
}

#[test]
fn every_other_ending_has_its_own_state() {
    let work = json!({"id":"run","batch":"batch","classic":true,"mode":"work","write":true,
        "steps":[{"stepId":"edit","role":"work","agent":"codex","write":true,"status":"done"},
                 {"stepId":"review","role":"review","agent":"claude","write":false,"status":"done"}]});
    let cases = [
        (json!({"status":"done"}), "done", None),
        (
            json!({"status":"done","awaitingReply":true}),
            "answered",
            None,
        ),
        (
            json!({"status":"done","accepted":{"code":"REVIEW_BLOCKED"}}),
            "accepted",
            None,
        ),
        (
            json!({"status":"stopped","error":"STOPPED"}),
            "stopped",
            Some("stopped_user"),
        ),
        (
            json!({"status":"stopped","error":"INTERRUPTED"}),
            "interrupted",
            Some("interrupted"),
        ),
        (
            json!({"status":"failed","error":"RESTORED"}),
            "reverted",
            None,
        ),
        (
            json!({"status":"failed","error":"WORKTREE_CONFLICT","isolated":true}),
            "merge_pending",
            Some("merge_conflict"),
        ),
        (
            json!({"status":"failed","error":"WORKTREE_DIRTY","isolated":true}),
            "merge_pending",
            Some("merge_changed"),
        ),
    ];
    for (changes, state, cause) in cases {
        let mut run = work.clone();
        for (key, value) in changes.as_object().unwrap() {
            run[key] = value.clone();
        }
        let room = json!({"id":"r","nativeRun":run,"messages":[]});
        let result = outcome(&room)["outcome"].take();
        assert_eq!(result["state"], state, "{changes}");
        assert_eq!(result["cause"], json!(cause), "{changes}");
    }
    // Nothing is said about a run that is still going on.
    let room = json!({"id":"r","nativeRun":{"id":"run","status":"running"}});
    assert!(outcome(&room)["outcome"].is_null());
}

#[test]
fn unfinished_work_is_a_failure_or_a_hold_and_never_done() {
    let mut room = reviewed_room(not_run());
    let run = &mut room["nativeRun"];
    run["error"] = json!("QUOTA_LIMIT");
    run["quotaResetAt"] = json!("2026-12-23T10:00:00Z");
    run["steps"][0]["status"] = json!("failed");
    run["steps"][0]["error"] = json!("QUOTA_LIMIT");
    run["steps"][1]["status"] = json!("waiting");
    let failed = outcome(&room);
    assert_eq!(failed["status"], "error");
    assert_eq!(failed["outcome"]["state"], "failed");
    assert_eq!(failed["outcome"]["cause"], "quota");
    assert_eq!(failed["outcome"]["resetAt"], "2026-12-23T10:00:00Z");

    let run = &mut room["nativeRun"];
    run["error"] = json!("TASK_BLOCKED");
    run["steps"][0]["error"] = json!("TASK_BLOCKED");
    run["steps"][0]["resultStatus"] = json!("blocked");
    for (reason, need, cause) in [
        ("permission", "testShell", "permission_tests"),
        ("permission", "fullAccess", "permission_full"),
        ("external", "", "external"),
        ("conflict", "", "user_action"),
    ] {
        room["nativeRun"]["steps"][0]["blockedReason"] = json!(reason);
        room["nativeRun"]["steps"][0]["blockedNeed"] = json!(need);
        let held = outcome(&room)["outcome"].take();
        assert_eq!(held["state"], "blocked", "{reason}");
        assert_eq!(held["cause"], cause, "{reason}");
        assert!(held["resetAt"].is_null());
    }

    let step = &mut room["nativeRun"]["steps"][0];
    step["blockedReason"] = json!("permission");
    step["errorDetail"] =
        json!("확인 요청에 답이 없어 멈췄습니다. 이어서 진행하면 같은 요청을 다시 표시합니다.");
    let held = outcome(&room)["outcome"].take();
    assert_eq!(
        (&held["state"], &held["cause"]),
        (&json!("blocked"), &json!("unanswered"))
    );
    assert_eq!(
        held["detail"],
        "이어서 진행하면 같은 요청을 다시 표시합니다."
    );
}

#[test]
fn a_review_that_lost_its_permission_is_told_as_finished_work() {
    let mut room = reviewed_room(not_run());
    room["nativeRun"]["error"] = json!("PERMISSION_REQUIRED");
    room["nativeRun"]["steps"][1]["error"] = Value::Null;
    super::super::sync(&mut room).unwrap();
    let notice = rows(&room["messages"]).last().unwrap();
    assert_eq!(notice["failure"]["code"], "PERMISSION_REQUIRED");
    assert_eq!(notice["failure"]["cause"], "permission_tests");
    assert!(
        notice["text"]
            .as_str()
            .unwrap()
            .starts_with("작업은 마쳤지만")
    );
}

#[test]
fn a_permission_that_went_missing_is_named() {
    let mut room = reviewed_room(not_run());
    room["nativeRun"]["steps"][0]["status"] = json!("failed");
    room["nativeRun"]["steps"][1]["status"] = json!("waiting");
    for (code, word) in [
        ("EDIT_DISABLED", "편집"),
        ("RETRY_GRANT", "세션 설정"),
        ("PROJECT_ACCESS", "폴더 접근"),
    ] {
        room["nativeRun"]["error"] = json!(code);
        let result = outcome(&room)["outcome"].take();
        assert_eq!(result["cause"], "permission_full", "{code}");
        let detail = result["detail"].as_str().unwrap_or_default();
        assert!(detail.contains(word), "{code}: {detail}");
        assert!(super::super::failure_details(code).1.contains(word));
    }
}

#[test]
fn a_private_copy_that_cannot_be_merged_names_its_reason() {
    let nothing = super::super::failure_details("").1;
    let mut room = reviewed_room(not_run());
    let run = &mut room["nativeRun"];
    run["isolated"] = json!(true);
    run["steps"][1]["error"] = Value::Null;
    for (code, known) in [
        ("WORKTREE_UNSAFE", false),
        ("WORKTREE_FAILED", false),
        ("WORKTREE_MISSING", false),
        ("WORKTREE_CHANGED", true),
        ("WORKTREE_DIRTY", true),
        ("WORKTREE_CONFLICT", true),
    ] {
        room["nativeRun"]["error"] = json!(code);
        let result = outcome(&room)["outcome"].take();
        // The title of a known cause already says it.
        assert_eq!(result["cause"] != "unknown", known, "{code}");
        assert_eq!(result["detail"].is_null(), known, "{code}");
        assert_ne!(result["detail"], nothing, "{code}");
        assert_ne!(super::super::failure_details(code).1, nothing, "{code}");
    }
}

/// The host has up to five notes of its own to put in front.
#[test]
fn a_full_card_keeps_what_the_review_left_open() {
    let mut room = reviewed_room(not_run());
    room["nativeRun"]["steps"][1]["agent"] = json!("codex");
    let items = ["가", "나", "다"].map(|word| word.repeat(160)).join(" · ");
    let note = format!("검토 중에 확인하지 못했다고 보고한 항목: {items} 외 2개");
    let mut notes: Vec<_> = (0..NOTES).map(|i| format!("메모 {i}")).collect();
    notes.push(note.clone());
    room["nativeRun"]["proof"] =
        json!({"status":"verified","cause":null,"open":[],"notes":notes,"checks":null});
    room["nativeRun"]["status"] = json!("done");
    room["nativeRun"]["error"] = Value::Null;
    let result = outcome(&room)["outcome"].take();
    assert_eq!(result["state"], "done", "{result}");
    assert_eq!(rows(&result["notes"]).len(), NOTES);
    assert_eq!(result["notes"][0], json!(note));
}

#[test]
fn a_stored_proof_wins_over_the_derived_result() {
    let mut room = reviewed_room(not_run());
    room["nativeRun"]["proof"] = json!({"status":"failed","cause":"check_failed",
        "open":[{"id":"t1","kind":"check","label":"합계 검사","evidence":"3 != 4","command":"npm test"}],
        "notes":["예전부터 실패하던 검사 2건"],
        "checks":{"command":"npm test","passed":12,"failed":1,"skipped":0,"source":"agent"}});
    let result = outcome(&room)["outcome"].take();
    assert_eq!(result["state"], "needs_fix");
    assert_eq!(result["cause"], "check_failed");
    assert_eq!(result["open"][0]["label"], "합계 검사");
    assert_eq!(result["notes"], json!(["예전부터 실패하던 검사 2건"]));
    assert_eq!(result["checks"]["passed"], 12);
    // An unknown cause must not reach the screen as a word it cannot show.
    room["nativeRun"]["proof"]["cause"] = json!("surprise");
    assert_eq!(outcome(&room)["outcome"]["cause"], "unknown");
    // Verified proof belongs to an earlier attempt when this one failed.
    room["nativeRun"]["proof"] = json!({"status":"verified","cause":null});
    assert_eq!(outcome(&room)["outcome"]["state"], "unverified");
}

#[test]
fn text_of_an_agent_is_one_short_line_without_credentials() {
    let secret = format!("키는 sk-{} 입니다", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6");
    assert_eq!(line(&secret, 160).unwrap(), "키는 ••• 입니다");
    assert_eq!(
        line(" 첫 줄\n\u{7}둘째  줄 ", 160).unwrap(),
        "첫 줄 둘째 줄"
    );
    assert_eq!(line(&"가".repeat(200), 10).unwrap().chars().count(), 10);
    let mut room = reviewed_room(not_run());
    room["messages"][0]["nativeChecks"][0]["evidence"] = json!(secret);
    let checks: Vec<_> = (0..12)
        .map(|i| json!({"id":format!("x{i}"),"status":"not_run","evidence":format!("{i}{}", "가".repeat(999))}))
        .collect();
    let first = outcome(&room)["outcome"].take();
    assert_eq!(first["open"][0]["evidence"], "키는 ••• 입니다");
    room["messages"][0]["nativeChecks"] = json!(checks);
    let result = outcome(&room)["outcome"].take();
    assert_eq!(rows(&result["open"]).len(), 8);
    let evidence = result["open"][0]["evidence"].as_str().unwrap();
    assert_eq!(evidence.chars().count(), 240);
}

#[test]
fn a_secret_is_masked_and_the_rest_of_its_line_stays() {
    for (text, shown) in [
        (
            "로그인 실패: {\"password\": \"x\"}",
            "로그인 실패: {\"password\": \"•••\"}",
        ),
        (
            "DB_PASSWD=x 로 연결하지 못함",
            "DB_PASSWD=••• 로 연결하지 못함",
        ),
        (
            "password:\n  hunter2\n  user: app",
            "password: ••• user: app",
        ),
        ("expected token ')'", "expected token ')'"),
        (
            "not ok 3 - password is required",
            "not ok 3 - password is required",
        ),
    ] {
        assert_eq!(line(text, 160).unwrap(), shown);
    }
    // Nothing else is left to say.
    assert_eq!(line("ghp_123456789012345678", 160), None);
    let check = |command: &str| item("a", "check", "로그인", "", command)["command"].take();
    assert_eq!(check("npm test"), "npm test");
    assert_eq!(check("API_KEY=x npm test"), "");
    // Nobody could look at it, and the sentence that says so is no command.
    assert_eq!(check(&format!("npm test {}", source::FAULT)), "");
}

#[test]
fn no_secret_is_on_the_card_in_a_form_that_was_once_shown() {
    for case in source::measured() {
        let shown = line(&format!("실패: {}", case.text), 9999).unwrap();
        let mut secrets = case.secrets.iter();
        let left = secrets.any(|secret| shown.contains(secret.as_str()));
        assert_eq!(left, case.harmless, "{}: {shown}", case.name);
        assert!(shown.starts_with("실패: "), "{shown}");
    }
}

/// The project's lock is held whenever a stored text is looked at.
#[tokio::test]
async fn no_message_locks_the_sessions_or_keeps_the_app_from_starting() {
    let odd = [
        "Authorization = \"\"\"\nBearer \n\"\"\"".to_owned(),
        "token=$(cat <<EOF\r\nToken \r\nEOF\r\n)".to_owned(),
        // What the filter cannot look at at all
        format!("설정을 확인해줘 {}", source::FAULT),
    ];
    for text in odd {
        let mut lab = Lab::new();
        lab.say(&text);
        assert!(!lab.shared().is_poisoned(), "{text:?}");
        for _ in 0..2 {
            let said = &lab.view()["messages"];
            assert!(rows(said).iter().any(|m| m["text"] == text), "{said}");
            assert_eq!(rows(&lab.list()).len(), 1);
            lab = lab.restarted().await;
        }
        lab.say("계속해줘");
    }
}

#[test]
fn files_and_commits_come_from_the_host() {
    let mut room = json!({"id":"r","messages":[],"nativeRun":{"id":"run","batch":"batch","status":"done",
        "write":true,"steps":[{"role":"work","write":true,"status":"done"}],
        "facts":{"hidden":1,"commits":[{"sha":"abc1234","subject":"Fix the total"}],
            "files":[{"path":"src/cart.js","status":"M","added":6,"removed":1},
                     {"path":"src/new.js","status":"A","added":3,"removed":0}]}}});
    let result = outcome(&room)["outcome"].take();
    assert_eq!(result["files"]["count"], 2);
    assert_eq!(result["files"]["added"], 9);
    assert_eq!(result["files"]["removed"], 1);
    assert_eq!(result["files"]["hidden"], 1);
    assert_eq!(result["commits"][0]["sha"], "abc1234");
    // A file that was taken back is no longer part of the result.
    room["nativeCheckpoints"] = json!([{"batch":"batch","runId":"run","changes":[
        {"path":"src/cart.js","undone":true},{"path":"src/new.js","undone":false}]}]);
    assert_eq!(outcome(&room)["outcome"]["files"]["count"], 1);
    room["nativeCheckpoints"][0]["changes"][1]["undone"] = json!(true);
    assert_eq!(outcome(&room)["outcome"]["state"], "reverted");
}

#[test]
fn no_key_of_a_service_is_shown() {
    let long = "a1B2".repeat(12);
    for key in [
        "ghp_", "sk-", "eyJ", "xoxb-", "xapp-", "AIza", "glpat-", "npm_",
    ] {
        let found = format!("src/a.txt 1행에 {key}{long} 값이 있습니다.");
        let room = json!({"id":"r","messages":[{"runId":"run","nativeBatch":"batch","nativeStep":"review",
                "nativeFindings":[{"id":"r1","evidence":found}],
                "nativeChecks":[{"id":"r1","status":"failed","evidence":found,"recheckCommand":found}]}],
            "nativeRun":{"id":"run","batch":"batch","status":"failed","error":"REVIEW_BLOCKED","write":true,
                "steps":[{"stepId":"edit","role":"work","write":true,"status":"done"},
                    {"stepId":"review","role":"review","status":"failed","error":"REVIEW_BLOCKED",
                     "blockedDetail":found}]}});
        let result = outcome(&room)["outcome"].take();
        assert!(!rows(&result["open"]).is_empty(), "{result}");
        assert!(!result.to_string().contains(key), "{result}");
    }
    // Words that only begin like one are shown.
    assert_eq!(
        line("sk-1 npm_test AIza", 40).unwrap(),
        "sk-1 npm_test AIza"
    );
}

#[test]
fn numbers_cover_all_files_or_are_missing() {
    let mut room = json!({"id":"r","messages":[],"nativeRun":{"id":"run","batch":"batch","status":"done",
        "write":true,"steps":[{"role":"work","write":true,"status":"done"}],
        "facts":{"hidden":0,"count":400,"added":900,"removed":3,
            "files":[{"path":"a.js","status":"M","added":6,"removed":1},{"path":"b.js","status":"A","added":3,"removed":0}]}}});
    let files = |room: &Value, changes: &[&str]| {
        let listed: Vec<_> = changes
            .iter()
            .map(|path| json!({"path":path,"after":" M"}))
            .collect();
        let mut out = json!({"changes":{"files":listed}});
        attach(
            room,
            &room["nativeRun"],
            &undone(room, &room["nativeRun"]["batch"]),
            &mut out,
        );
        let files = &out["outcome"]["files"];
        json!([files["count"], files["added"], files["removed"]])
    };
    // The list of a copy names files that the facts only counted.
    assert_eq!(
        files(&room, &["a.js", "c.js", "d.js"]),
        json!([400, 900, 3])
    );
    room["nativeCheckpoints"] = json!([{"batch":"batch","runId":"run","changes":[
        {"path":"a.js","undone":true},{"path":"b.js","undone":false}]}]);
    assert_eq!(files(&room, &[]), json!([399, 894, 2]));
    // One that the facts only counted was taken back too. Nobody knows how
    // long it was.
    room["nativeCheckpoints"][0]["changes"][1] = json!({"path":"c.js","undone":true});
    assert_eq!(files(&room, &["d.js"]), json!([398, null, null]));
    // A later attempt has changed a file again.
    room["nativeCheckpoints"] = json!([
        {"batch":"batch","runId":"run","changes":[{"path":"a.js","undone":false}]},
        {"batch":"batch","runId":"first","changes":[{"path":"a.js","undone":true}]}]);
    assert_eq!(files(&room, &["a.js"]), json!([400, 900, 3]));
    // An interrupted run has names only.
    room["nativeRun"]["facts"] = Value::Null;
    assert_eq!(files(&room, &["b.js"]), json!([1, null, null]));
    room["nativeRun"]["facts"] =
        json!({"files":[{"path":"logo.png","status":"M"}],"count":1,"added":null,"removed":null});
    assert_eq!(files(&room, &[]), json!([1, null, null]));
}

#[test]
fn a_result_says_why_its_files_are_not_exactly_known() {
    let mut room = json!({"id":"r","messages":[],"nativeRun":{"id":"run","batch":"batch","status":"done",
        "write":true,"steps":[{"role":"work","write":true,"status":"done"}],
        "facts":{"hidden":0,"files":[{"path":"a.js","status":"M"}]}}});
    assert_eq!(outcome(&room)["outcome"]["notes"], json!([]));
    for (code, reason) in [
        ("UNDO_GIT_CHANGED", "작업 중에 Git 상태가 바뀌어"),
        ("UNDO_LIMIT", "바뀐 파일이 많아"),
        ("UNDO_IO", "바꾸기 전 내용을 저장하지 못해"),
    ] {
        room["nativeRun"]["facts"]["unlisted"] = json!(code);
        let notes = outcome(&room)["outcome"]["notes"].clone();
        let note = notes[0].as_str().unwrap();
        assert!(
            note.starts_with(reason) && note.contains("되돌릴 수 없"),
            "{note}"
        );
        assert_eq!(rows(&notes).len(), 1);
    }
    room["nativeRun"]["facts"]["files"] = json!([]);
    let result = outcome(&room)["outcome"].take();
    assert!(result["files"].is_null());
    let note = result["notes"][0].as_str().unwrap();
    assert!(note.ends_with("바꾼 파일을 확인하지 못했습니다."), "{note}");
}

#[test]
fn a_private_copy_that_cannot_be_taken_says_why() {
    let mut room = reviewed_room(not_run());
    let notes = |room: &Value| rows(&outcome(room)["outcome"]["notes"]).to_vec();
    for (code, reason, way) in [
        (
            "WORKTREE_MISSING",
            "더 진행할 수 없습니다",
            "작업 결과 버리기",
        ),
        (
            "WORKTREE_CHANGED",
            "이대로 완료할 수 없습니다",
            "되돌린 뒤 다시 검토",
        ),
        (
            "WORKTREE_UNSAFE",
            "이대로 완료할 수 없습니다",
            "보호된 파일을 확인",
        ),
    ] {
        room["nativeRun"]["status"] = json!("failed");
        room["nativeRun"]["error"] = json!("REVIEW_BLOCKED");
        room["nativeRun"]["facts"]["unreadable"] = json!(code);
        let note = notes(&room)[0].as_str().unwrap().to_owned();
        assert!(note.contains(reason) && note.contains(way), "{note}");
        // Where nobody could accept it anyway, only a missing copy matters.
        room["nativeRun"]["status"] = json!("stopped");
        room["nativeRun"]["error"] = json!("INTERRUPTED");
        assert_eq!(notes(&room).len(), (code == "WORKTREE_MISSING") as usize);
    }
    // Nobody is asked about a result that is in the project already.
    room["nativeRun"]["status"] = json!("done");
    room["nativeRun"]["error"] = Value::Null;
    room["nativeRun"]["steps"][1]["status"] = json!("done");
    let result = outcome(&room)["outcome"].take();
    assert_eq!(result["notes"], json!([]), "{result}");
}

#[test]
fn causes_are_the_ones_the_screen_can_name() {
    let source = include_str!("../../../../../../../public/run-state.js");
    let table = source
        .split_once("RUN_CAUSES = {")
        .and_then(|(_, rest)| rest.split_once("\n};"))
        .unwrap()
        .0;
    let named: Vec<_> = table
        .lines()
        .filter_map(|line| line.trim().split_once(": {"))
        .map(|(name, _)| name)
        .collect();
    assert_eq!(named.len(), CAUSES.len());
    for name in CAUSES {
        assert!(named.contains(&name), "{name}");
    }
    for code in [
        "QUOTA_LIMIT",
        "TIMEOUT",
        "WORKTREE_CONFLICT",
        "SOMETHING_NEW",
    ] {
        assert!(CAUSES.contains(&cause(code)), "{code}");
    }
}
