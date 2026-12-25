use super::lab::{Lab, elsewhere, ids};
use super::*;

fn action(id: &str) -> Value {
    json!({"runId":"first","action":id})
}

#[tokio::test]
async fn allowing_tests_continues_the_review_with_that_permission_only() {
    let lab = Lab::new();
    let view = lab.view();
    assert_eq!(view["run"]["outcome"]["state"], "unverified");
    assert_eq!(view["state"], "unverified");
    let first = &view["run"]["outcome"]["actions"][0];
    assert_eq!(*first, json!({"id":"allow_tests_retry","primary":true}));

    let started = lab.act(action("allow_tests_retry")).unwrap();
    assert_eq!(started["ok"], true);
    let room = lab.room();
    let run = &room["nativeRun"];
    assert_eq!(started["runId"], run["id"]);
    assert_ne!(run["id"], "first");
    assert_eq!(run["batch"], "batch");
    assert_eq!(run["steps"][0]["status"], "done");
    assert_eq!(run["steps"][1]["status"], "waiting");
    let project = Path::new(room["workspace"].as_str().unwrap());
    assert!(rooms::access(&room, project, "allowTestShell"));
    assert!(!rooms::access(&room, project, "fullAccess"));
    assert!(review_shell_access(&room, &run["steps"][1], project));
}

/// A new attempt goes on with the same change, so a red command stays open in
/// it, whichever way it starts.
#[tokio::test]
async fn a_red_command_stays_open_as_long_as_the_change_is_there() {
    // Beside the names of the commands that did not even start.
    let red = |id: &Value| {
        json!({"runId":id,"checks":{"npm run typecheck":"통과하지 못했습니다."},
            "unstarted":["npm run test:e2e"],
            "reported":[{"id":"a","said":"확인하지 못했습니다.","command":"","cwd":"","edits":1}]})
    };
    let marked = |lab: Lab| {
        lab.edit(|room, _| room["nativeRun"]["redChecks"] = red(&json!("first")));
        lab
    };
    let lab = marked(Lab::unproven());
    lab.permits_tests(true);
    let mut ended = lab.run();
    ended["proof"]["cause"] = json!("tests_unavailable");
    ended["steps"][1]["proof"] = ended["proof"].clone();
    // Also the second one only reads.
    for _ in 0..2 {
        lab.edit(|room, _| {
            let run = &mut room["nativeRun"];
            for key in ["status", "error", "steps", "proof"] {
                run[key] = ended[key].clone();
            }
        });
        lab.show();
        let earlier = lab.run()["id"].clone();
        lab.act(json!({"runId":earlier,"action":"retry_review"}))
            .unwrap();
        let run = lab.run();
        assert_ne!(run["id"], earlier);
        assert_eq!(run["redChecks"], red(&run["id"]));
    }

    // The page without the classic view has a button of its own.
    let lab = marked(Lab::new());
    let body = json!({"runId":"first","write":true,"isolate":false});
    crate::studio::Studio::change(&lab.shared(), "/api/rooms/r/retry", body).unwrap();
    let run = lab.run();
    assert_ne!(run["id"], "first");
    assert_eq!(run["redChecks"], red(&run["id"]));

    // The user asks for it in words, and the coordinator goes on with the run.
    let lab = marked(Lab::with_finding());
    lab.say("고치지 말고 검토만 다시 해줘");
    let resume = json!({"action":"resume","write":false,"taskId":"first","message":"검토합니다."});
    let run = lab.decide(resume).unwrap();
    assert_ne!(run["id"], "first");
    assert_eq!(run["redChecks"], red(&run["id"]));

    // Nothing is left of what it was red about if the files went back.
    for (error, stays) in [("REVIEW_BLOCKED", true), ("RESTORED", false)] {
        let lab = marked(Lab::new());
        lab.edit(|room, _| {
            room["messages"][1]["failure"] = json!({"kind":"unknown","retryable":true});
            let run = &mut room["nativeRun"];
            run["rollback"] = match stays {
                true => Value::Null,
                false => json!({"status":"failed","error":"REVIEW_BLOCKED","files":{"c/0":0}}),
            };
            run["error"] = json!(error);
        });
        lab.send("retry-message", json!({"messageId":"a"})).unwrap();
        let run = lab.run();
        assert_ne!(run["id"], "first");
        assert_eq!(run["redChecks"] == red(&run["id"]), stays, "{run}");
    }

    // Another request has nothing to do with it.
    let lab = marked(Lab::new());
    assert!(lab.say("배송비를 고쳐줘")["redChecks"].is_null());
}

#[tokio::test]
async fn a_finished_result_without_proof_can_be_checked_again_or_committed_at_once() {
    for (allowed, id, said) in [
        (false, "allow_tests_retry", CHECKS),
        // The user has given the permission in the settings.
        (true, "retry_review", notice("retry_review")),
    ] {
        let lab = Lab::unproven();
        lab.commit();
        lab.write("cart.js", "of the run\nonce more\n");
        lab.show();
        lab.permits_tests(allowed);
        let view = lab.view();
        assert_eq!(view["run"]["status"], "done");
        assert_eq!(view["run"]["outcome"]["state"], "unverified");
        let offers = [id, "commit", "accept", "view_changes", "undo"];
        assert_eq!(lab.actions(), offers);
        let first = &view["run"]["outcome"]["actions"][0];
        assert_eq!(*first, json!({"id":id,"primary":true}));

        lab.act(action(id)).unwrap();
        let room = lab.room();
        let run = &room["nativeRun"];
        assert_ne!(run["id"], "first");
        assert_eq!(run["batch"], "batch");
        assert_eq!(rows(&run["steps"]).len(), 2);
        // Only the review starts again, and a finding waits for the user.
        assert_eq!(run["steps"][0]["status"], "done");
        assert_eq!(run["steps"][1]["status"], "waiting");
        assert_eq!(run["verifyOnly"], true);
        assert!(run["proof"].is_null() && run["accepted"].is_null());
        let project = Path::new(room["workspace"].as_str().unwrap());
        assert!(review_shell_access(&room, &run["steps"][1], project));
        assert_eq!(run["nativeAccess"]["allowTestShell"], true);
        assert_eq!(run["nativeAccess"]["fullAccess"], false);
        assert_eq!(rows(&room["messages"]).last().unwrap()["text"], said);
    }
}

/// Another review of such a run gets no tests either.
#[tokio::test]
async fn work_that_started_by_itself_offers_no_review_that_changes_nothing() {
    for started in [Value::Null, json!("followupId"), json!("automationId")] {
        let lab = Lab::unproven();
        lab.permits_tests(true);
        lab.edit(|room, _| {
            let run = &mut room["nativeRun"];
            let proof = json!({"status":"unverified","cause":"tests_unavailable","detail":null,
                "open":[],"notes":[],"checks":null});
            run["steps"][1]["proof"] = proof.clone();
            run["proof"] = proof;
            if let Some(field) = started.as_str() {
                run[field] = json!("job");
                run["nativeAccess"]["allowTestShell"] = json!(false);
            }
        });
        lab.show();
        let offers = lab.actions();
        let again = offers.contains(&"retry_review".to_owned());
        assert_eq!(again, started.is_null(), "{started} {offers:?}");
        assert!(offers.contains(&"accept".to_owned()), "{offers:?}");
    }
}

/// Both reviewers say that the work is right. One of them also says that a
/// command passed that nobody has seen, so its review did not end well.
#[tokio::test]
async fn a_claimed_pass_without_a_record_can_be_committed_like_one_by_reading() {
    for claimed in [true, false] {
        let lab = Lab::new();
        lab.edited(&["cart.js"]);
        lab.commit();
        lab.write("cart.js", "of the run\nonce more\n");
        lab.edit(|room, _| {
            let proof = json!({"status":"unverified","cause":"tests_unavailable","detail":null,
                "open":[],"notes":[],"checks":null,"claimed":claimed});
            room["nativeRun"]["steps"][1]["proof"] = proof.clone();
            room["nativeRun"]["proof"] = proof;
        });
        lab.show();
        assert_eq!(lab.view()["run"]["outcome"]["state"], "unverified");
        let offers = lab.actions();
        assert_eq!(offers.contains(&"commit".to_owned()), claimed, "{offers:?}");
    }
}

/// The reviewer reports no defect, and the host saw the tests fail.
#[tokio::test]
async fn a_failure_that_only_the_host_saw_can_be_repaired() {
    let lab = Lab::new();
    lab.edited(&["cart.js"]);
    lab.edit(|room, _| {
        room["messages"][1]["nativeChecks"] = json!([{"id":"r1","basis":"inspection",
            "status":"passed","evidence":"cart.js:1"}]);
        let proof = json!({"status":"failed","cause":"check_failed","detail":null,"notes":[],
            "open":[{"id":"project-check","kind":"check","label":"프로젝트 검사",
                "evidence":"새로 실패한 테스트: 할인","command":"npm test"}],"checks":null});
        room["nativeRun"]["steps"][1]["proof"] = proof.clone();
        room["nativeRun"]["proof"] = proof;
    });
    lab.show();
    assert_eq!(lab.view()["run"]["outcome"]["state"], "needs_fix");
    assert_eq!(lab.actions()[0], "fix_findings");
    let (at, ..) = repairing(&lab);
    let told = &lab.run()["steps"][at]["reviewFeedback"]["findings"][0]["evidence"];
    let told = told.as_str().unwrap();
    assert!(told.contains("npm test") && told.contains("할인"), "{told}");
}

#[tokio::test]
async fn a_second_check_that_did_not_end_takes_nothing_away() {
    let lab = Lab::unproven();
    lab.commit();
    lab.write("cart.js", "of the run\nonce more\n");
    lab.act(action("allow_tests_retry")).unwrap();
    for (status, error, first) in [
        ("stopped", "STOPPED", "resume"),
        ("failed", "REVIEW_BLOCKED", "retry_review"),
    ] {
        lab.with(|s| s.active.clear());
        lab.edit(|room, _| {
            let run = &mut room["nativeRun"];
            run["status"] = json!(status);
            run["error"] = json!(error);
            run["steps"][1]["status"] = json!(status);
            run["steps"][1]["error"] = json!(error);
        });
        lab.show();
        let offers = lab.actions();
        assert_eq!(offers[0], first, "{offers:?}");
        assert!(offers.contains(&"commit".to_owned()), "{offers:?}");
    }
    // The review has found something, so its repair comes first.
    lab.edit(|room, _| {
        let id = room["nativeRun"]["id"].clone();
        room["messages"][1]["runId"] = id;
        room["messages"][1]["nativeFindings"] =
            json!([{"id":"r1","evidence":"할인이 두 번 적용됩니다."}]);
        room["nativeRun"]["proof"] = Value::Null;
    });
    let offers = lab.actions();
    assert_eq!(offers[0], "fix_findings", "{offers:?}");
    let id = lab.run()["id"].clone();
    lab.act(json!({"runId":id,"action":"fix_findings"}))
        .unwrap();
    let run = lab.run();
    assert_eq!(run["verifyOnly"], false);
    assert!(run["checkedAgain"].is_null());
}

#[tokio::test]
async fn only_an_unproven_result_in_the_project_is_checked_again() {
    let change = |edit: fn(&mut Value)| {
        let lab = Lab::unproven();
        lab.edit(|room, _| edit(&mut room["nativeRun"]));
        lab
    };
    for lab in [
        change(|run| run["proof"]["status"] = json!("verified")),
        change(|run| run["accepted"] = json!({"at":now(),"code":null})),
        change(|run| run["isolated"] = json!(true)),
        change(|run| run["automationId"] = json!("nightly")),
    ] {
        for id in ["allow_tests_retry", "retry_review"] {
            assert_eq!(lab.act(action(id)), Err("STALE_RUN"), "{id}");
        }
    }
    // Neither do words that are about nothing in particular.
    let lab = Lab::unproven();
    lab.permits_tests(true);
    let run = lab.say("계속해줘");
    assert_eq!(run["deciding"], true);
    // The coordinator can choose it for the user.
    assert_eq!(run["openRecord"]["continue"][0]["write"], false, "{run}");
}

#[tokio::test]
async fn a_retry_takes_no_other_permission_and_is_not_refused_for_one() {
    let lab = Lab::new();
    // The room was given full access after this run had been admitted.
    lab.edit(|room, project| {
        room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
            "fullAccess":true,"allowTestShell":false,"computerUse":false});
    });
    lab.act(action("allow_tests_retry")).unwrap();
    let grant = &lab.room()["nativeRun"]["nativeAccess"];
    assert_eq!(grant["allowTestShell"], true);
    assert_eq!(grant["fullAccess"], false);
    assert!(grant["computerUse"].is_null());

    // Admitted with tests, and the room allows more today.
    let lab = Lab::new();
    lab.edit(|room, project| {
        room["nativeRun"]["nativeAccess"] =
            json!({"workspace":project,"fullAccess":false,"allowTestShell":true});
        room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
            "fullAccess":true,"allowTestShell":true,"computerUse":false});
        room["nativeRun"]["verifyCommand"] = json!("npm test");
        room["nativeClassicVerify"] = json!("npm run check");
        room["verifyCommand"] = json!("npm run check");
    });
    lab.act(action("retry_review")).unwrap();
    let run = &lab.room()["nativeRun"];
    assert_eq!(run["nativeAccess"]["allowTestShell"], true);
    assert_eq!(run["nativeAccess"]["fullAccess"], false);
    assert_eq!(run["verifyCommand"], "npm run check");
}

#[tokio::test]
async fn only_an_offered_action_on_the_current_run_is_carried_out() {
    let lab = Lab::new();
    let before = lab.room();
    for body in [
        json!({"runId":"other","action":"accept"}),
        action("fix_findings"),
        action("merge_retry"),
        action("everything"),
        action(" accept"),
        action("accept\n"),
        action("allow_tests_retry "),
    ] {
        assert_eq!(lab.act(body.clone()), Err("STALE_RUN"), "{body}");
    }
    for body in [
        json!({"action":"accept"}),
        json!({"runId":"first","action":["accept"]}),
    ] {
        assert_eq!(lab.act(body.clone()), Err(INVALID), "{body}");
    }
    assert_eq!(lab.room(), before);
}

#[tokio::test]
async fn fixing_opens_one_round_with_the_findings_for_another_agent() {
    let lab = Lab::with_finding();
    let view = lab.view();
    assert_eq!(view["state"], "needs_fix");
    assert_eq!(lab.actions()[..2], ["fix_findings", "retry_review"]);

    lab.act(action("fix_findings")).unwrap();
    let room = lab.room();
    let run = &room["nativeRun"];
    let steps = rows(&run["steps"]);
    assert_eq!(steps.len(), 3);
    let (fix, review) = (&steps[1], &steps[2]);
    assert_eq!(fix["status"], "waiting");
    assert_eq!(
        fix["reviewFeedback"]["findings"][0]["evidence"],
        "할인이 두 번 적용됩니다."
    );
    // Codex wrote what could not be repaired, so somebody else tries, and
    // nobody reviews their own fix.
    assert_ne!(fix["agent"], "codex");
    assert_ne!(review["agent"], fix["agent"]);
    assert_eq!(review["stepId"], "review");
    assert!(rows(&review["dependsOn"]).contains(&fix["stepId"]));
    // The next failure of the review stops again and waits for a click.
    let report = json!({"verdict":"FIX","checks":[],"findings":[{"id":"r1","evidence":"x"}]});
    assert!(!dispatch::may_repair(run, &report));
}

/// The step that a click on the repair added, and who reviews it.
fn repairing(lab: &Lab) -> (usize, String, String) {
    let id = lab.run()["id"].clone();
    lab.act(json!({"runId":id,"action":"fix_findings"}))
        .unwrap();
    let run = lab.run();
    let agent = |s: &Value| s["agent"].as_str().unwrap().to_owned();
    let steps = rows(&run["steps"]);
    let at = steps.iter().position(|s| s["status"] != "done").unwrap();
    assert_eq!(steps[at]["write"], true);
    (at, agent(&steps[at]), agent(steps.last().unwrap()))
}

#[tokio::test]
async fn no_click_goes_to_the_agent_that_just_changed_nothing() {
    for check in [false, true] {
        let lab = Lab::with_finding();
        lab.edit(|room, _| {
            if check {
                room["messages"][1]["nativeFindings"] = json!([]);
                room["nativeRun"]["verification"] =
                    json!({"command":"npm test","status":"failed","ok":false});
            }
            let run = &mut room["nativeRun"];
            run["repairStalled"] = Value::Null;
            run["steps"][0]["changed"] = json!(true);
        });
        let mut writers = Vec::new();
        for _ in 0..4 {
            let (at, writer, reviewer) = repairing(&lab);
            assert_ne!(writer, reviewer);
            writers.push(writer);
            // It reports a repair, but there is none.
            lab.edit(|room, _| {
                let run = &mut room["nativeRun"];
                run["status"] = json!("failed");
                run["error"] = json!("REVIEW_BLOCKED");
                run["steps"][at]["status"] = json!("done");
                run["steps"][at]["changed"] = json!(false);
                let review = &mut run["steps"][at + 1];
                review["status"] = json!("failed");
                review["error"] = json!("REVIEW_BLOCKED");
            });
        }
        // Somebody who has not tried in vain yet comes first. After a failed
        // project check, the first round goes to another agent already.
        let order = if check {
            ["claude", "anti", "codex", "claude"]
        } else {
            ["codex", "anti", "claude", "codex"]
        };
        assert_eq!(writers, order);
    }
}

#[tokio::test]
async fn fixing_needs_the_permission_to_edit_at_the_time_of_the_click() {
    let lab = Lab::with_finding();
    lab.edit(|room, _| room["nativeRun"]["requestedMode"] = json!("auto"));
    lab.share();
    assert_eq!(lab.actions()[0], "retry_review", "looking edits nothing");
    assert_eq!(lab.act(action("fix_findings")), Err("ROOM_SHARED"));
    let prepared = lab.look(|s| {
        let mut room = s.data["rooms"][0].clone();
        let mut n = room["nativeRun"].clone();
        prepare(s, &mut room, &mut n, "fix_findings", &Value::Null)
    });
    assert_eq!(prepared, Err("EDIT_DISABLED"));
}

/// The card says why it has less than usual.
fn tells_of_sharing(run: &Value) -> bool {
    let notes = run["outcome"]["notes"].to_string();
    notes.contains("공유하는 동안") && notes.contains("원격 접속을 끄면")
}

#[tokio::test]
async fn a_shared_session_offers_only_what_it_accepts() {
    let lab = Lab::with_finding();
    lab.permit_tests();
    lab.edited(&["cart.js"]);
    let all = [
        "fix_findings",
        "retry_review",
        "accept",
        "view_changes",
        "undo",
    ];
    assert_eq!(lab.actions(), all);
    assert!(!tells_of_sharing(&lab.view()["run"]));
    lab.share();
    assert_eq!(lab.actions(), all[2..]);
    assert!(tells_of_sharing(&lab.view()["run"]));
    // The card can be older than the pairing.
    for id in &all[..2] {
        assert_eq!(lab.act(action(id)), Err("ROOM_SHARED"), "{id}");
    }
    let reason = crate::errors::text("ROOM_SHARED");
    assert!(reason.contains("공유") && reason.contains("원격 접속을 끈 뒤"));
    lab.unshare();
    assert_eq!(lab.actions(), all);
    assert!(!tells_of_sharing(&lab.view()["run"]));
    lab.share();
    lab.act(action("accept")).unwrap();
    assert_eq!(lab.view()["state"], "accepted");
    assert!(!tells_of_sharing(&lab.view()["run"]));
}

#[tokio::test]
async fn a_shared_session_still_goes_on_with_work_that_needs_no_permission() {
    for id in ["fix_findings", "retry_review"] {
        let lab = Lab::with_finding();
        lab.share();
        assert_eq!(lab.actions()[..2], ["fix_findings", "retry_review"]);
        assert!(!tells_of_sharing(&lab.view()["run"]));
        lab.act(action(id)).unwrap();
        assert_ne!(lab.run()["id"], "first");
    }
}

#[tokio::test]
async fn work_in_a_folder_of_the_user_waits_until_the_session_is_not_shared() {
    let lab = Lab::with_finding();
    lab.edited(&["cart.js"]);
    lab.edit(|room, _| {
        room["nativeRun"]["mode"] = json!("team");
        room["nativeRun"]["selectedWorktree"] = json!("/elsewhere");
        room["nativeCheckpoints"][0]["worktree"] = json!("/elsewhere");
    });
    let shown = lab.actions();
    for id in ["fix_findings", "undo"] {
        assert!(shown.iter().any(|a| a == id), "{id}");
    }
    lab.share();
    assert_eq!(lab.actions(), ["accept", "view_changes"]);
    assert_eq!(lab.act(action("retry_review")), Err("ROOM_SHARED"));
    // The same once the session has gone on.
    let entry = || {
        let view = lab.view();
        let mut entries = rows(&view["history"]).iter();
        entries
            .find(|entry| entry["id"] == "first")
            .cloned()
            .unwrap()
    };
    lab.finish();
    lab.edit(|room, _| room["nativeRun"]["error"] = Value::Null);
    lab.answer();
    assert_eq!(ids(&entry()["outcome"]["actions"]), ["view_changes"]);
    assert!(tells_of_sharing(&entry()));
    lab.unshare();
    let both = ["view_changes", "undo"];
    assert_eq!(ids(&entry()["outcome"]["actions"]), both);
    assert!(!tells_of_sharing(&entry()));
}

#[tokio::test]
async fn an_older_way_to_try_again_names_the_sharing_as_well() {
    let lab = Lab::new();
    lab.permit_tests();
    lab.edit(|room, _| {
        room["tasks"][0]["status"] = json!("error");
        let run = &mut room["nativeRun"];
        run["error"] = json!("TIMEOUT");
        run["steps"][0]["status"] = json!("failed");
        run["steps"][0]["error"] = json!("TIMEOUT");
        run["steps"][1]["status"] = json!("waiting");
        run["steps"][1]["error"] = Value::Null;
    });
    let again = || lab.send("retry-task", json!({"taskId":"t"}));
    lab.share();
    assert_eq!(again(), Err("ROOM_SHARED"));
    lab.unshare();
    again().unwrap();
}

#[tokio::test]
async fn nobody_decides_about_a_private_copy_while_its_session_is_shared() {
    for tests in [false, true] {
        let lab = Lab::with_finding();
        lab.edit(|room, _| isolate(room));
        if tests {
            lab.permit_tests();
        }
        let own = ["keep_copy", "discard_copy"];
        let shown = lab.actions();
        assert!(own.iter().all(|id| shown.iter().any(|a| a == id)));
        lab.share();
        let left = if tests {
            vec!["accept"]
        } else {
            vec!["fix_findings", "retry_review", "accept"]
        };
        assert_eq!(lab.actions(), left);
        assert!(tells_of_sharing(&lab.view()["run"]));
        for route in ["worktree-keep", "worktree-discard", "worktree-remerge"] {
            assert_eq!(lab.on_copy(route).await, Err("ROOM_SHARED"), "{route}");
        }
        // Only the way into the project is left.
        lab.edit(|room, _| {
            let run = &mut room["nativeRun"];
            run["error"] = json!("WORKTREE_CONFLICT");
            run["steps"][1]["status"] = json!("done");
        });
        assert_eq!(lab.view()["state"], "merge_pending");
        assert!(lab.actions().is_empty(), "{:?}", lab.actions());
        assert!(tells_of_sharing(&lab.view()["run"]));
        lab.unshare();
        assert_eq!(lab.actions(), ["merge_retry", "keep_copy", "discard_copy"]);
        // The same for one that was put aside.
        lab.on_copy("worktree-keep").await.unwrap();
        let kept = || {
            let view = lab.view();
            let mut entries = rows(&view["history"]).iter();
            let entry = entries.find(|entry| entry["id"] == "first").cloned();
            (ids(&view["savedTrees"][0]["actions"]), entry.unwrap())
        };
        let (actions, entry) = kept();
        assert_eq!(actions, ["merge_retry", "discard_copy"]);
        assert!(!tells_of_sharing(&entry));
        lab.share();
        let (actions, entry) = kept();
        assert!(actions.is_empty(), "{actions:?}");
        assert!(tells_of_sharing(&entry));
    }
}

#[tokio::test]
async fn going_on_never_lifts_the_wish_to_look_only() {
    for (next, status, error) in [
        ("resume", "stopped", "STOPPED"),
        ("switch_agent", "failed", "QUOTA_LIMIT"),
        ("allow_tests_retry", "failed", "REVIEW_BLOCKED"),
    ] {
        let lab = Lab::with_finding();
        lab.act(action("retry_review")).unwrap();
        assert_eq!(lab.run()["verifyOnly"], true);
        lab.edit(|room, _| {
            // This time only the tests are missing.
            room["messages"][1]["nativeFindings"] = json!([]);
            let run = &mut room["nativeRun"];
            for (key, value) in [("status", json!(status)), ("error", json!(error))] {
                run["steps"][1][key] = value.clone();
                run[key] = value;
            }
        });
        let id = lab.run()["id"].clone();
        lab.act(json!({"runId":id,"action":next})).unwrap();
        assert_eq!(lab.run()["verifyOnly"], true, "{next}");
        assert!(!lab.may_edit());
    }
}

#[tokio::test]
async fn a_failed_project_check_is_fixed_under_a_new_step_name() {
    let lab = Lab::new();
    lab.edit(|room, project| {
        room["verifyCommand"] = json!("npm test");
        room["nativeClassicVerify"] = json!("npm test");
        let run = &mut room["nativeRun"];
        run["nativeAccess"] = Value::Null;
        run["error"] = json!("VERIFY_FAILED");
        run["verifyCommand"] = json!("npm test");
        run["qualityRepairs"] = json!(2);
        run["verification"] = json!({"command":"npm test","status":"failed","ok":false,"exitCode":1,
            "tests":{"passed":4,"failed":1,"skipped":0,"complete":true}});
        run["steps"][1]["error"] = json!("VERIFY_FAILED");
        let earlier = json!({"stepId":"repair-quality-2","role":"work","agent":"codex","write":true,
            "status":"done","dependsOn":["edit"]});
        array(&mut run["steps"]).unwrap().insert(1, earlier);
        run["steps"][2]["dependsOn"] = json!(["edit", "repair-quality-2"]);
        assert!(project.is_absolute());
    });
    assert_eq!(lab.actions()[0], "fix_findings");
    lab.act(action("fix_findings")).unwrap();
    let run = &lab.room()["nativeRun"];
    assert_eq!(rows(&run["steps"]).len(), 4);
    assert_eq!(run["steps"][2]["stepId"], "repair-quality-3");
    assert_eq!(run["steps"][2]["status"], "waiting");
    let mut again = run.clone();
    again["steps"][2]["status"] = json!("done");
    assert!(!quality_repair(&mut again, 3, &AGENTS.map(str::to_owned)).unwrap());
}

#[tokio::test]
async fn another_agent_takes_over_the_steps_that_are_left() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        room["limitedAgents"] = json!({"codex":{"at":now()}});
        room["tasks"][0]["status"] = json!("error");
        let run = &mut room["nativeRun"];
        run["error"] = json!("QUOTA_LIMIT");
        run["steps"][0]["status"] = json!("failed");
        run["steps"][0]["error"] = json!("QUOTA_LIMIT");
        run["steps"][1]["status"] = json!("waiting");
        run["steps"][1]["error"] = Value::Null;
    });
    let view = lab.view();
    assert_eq!(view["run"]["outcome"]["cause"], "quota");
    assert_eq!(lab.actions()[..2], ["switch_agent", "resume"]);
    let mut body = action("switch_agent");
    body["agent"] = json!("codex");
    assert_eq!(lab.act(body.clone()), Err("INVALID_AGENTS"));
    body["agent"] = json!("anti");
    lab.act(body).unwrap();
    let room = lab.room();
    let steps = &room["nativeRun"]["steps"];
    assert_eq!(steps[0]["agent"], "anti");
    assert_eq!(steps[0]["status"], "waiting");
    assert_eq!(steps[1]["agent"], "claude");
    assert_eq!(room["tasks"][0]["agent"], "anti");
    assert_eq!(room["tasks"][0]["handoffFromAgent"], "codex");
}

/// The edit was stopped, was cut off, or waits for something.
fn halted(status: &str, error: &str) -> Lab {
    let lab = Lab::new();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["status"] = json!(status);
        run["error"] = json!(error);
        run["steps"][0]["status"] = json!(status);
        run["steps"][1]["status"] = json!("waiting");
        run["steps"][1]["error"] = Value::Null;
        if error == "TASK_BLOCKED" {
            run["steps"][0]["error"] = json!(error);
            run["steps"][0]["resultStatus"] = json!("blocked");
            run["steps"][0]["blockedReason"] = json!("needs_input");
        }
    });
    lab
}

const HALTED: [(&str, &str); 4] = [
    ("stopped", "STOPPED"),
    ("stopped", "INTERRUPTED"),
    ("failed", "TASK_BLOCKED"),
    ("failed", "PROJECT_PREREQUISITES"),
];

#[tokio::test]
async fn somebody_else_goes_on_when_the_stopped_agent_has_left_the_session() {
    for (status, error) in HALTED {
        let lab = halted(status, error);
        let offered = |id: &str| lab.actions().contains(&id.to_owned());
        assert!(offered("resume") && !offered("switch_agent"), "{error}");
        assert_eq!(lab.act(action("switch_agent")), Err("STALE_RUN"));
        lab.edit(|room, _| room["enabledAgents"] = json!(["claude", "anti"]));
        assert!(!offered("resume") && offered("switch_agent"), "{error}");
        let mut body = action("switch_agent");
        body["agent"] = json!("claude");
        lab.act(body).unwrap();
        let steps = lab.run()["steps"].clone();
        assert_eq!(steps[0]["agent"], "claude", "{error}");
        assert_eq!(steps[0]["status"], "waiting", "{error}");
        assert_eq!(steps[1]["agent"], "anti", "nobody reviews their own work");
    }
}

#[tokio::test]
async fn only_the_steps_of_agents_that_left_go_to_somebody_else() {
    for (left, reviewer) in [
        (json!(["codex"]), "codex"),
        (json!(["codex", "anti"]), "anti"),
    ] {
        for (status, error) in HALTED {
            let lab = halted(status, error);
            lab.edit(|room, _| room["enabledAgents"] = left.clone());
            let offered = |id: &str| lab.actions().contains(&id.to_owned());
            assert!(!offered("resume") && offered("switch_agent"), "{error}");
            lab.act(action("switch_agent")).unwrap();
            let steps = lab.run()["steps"].clone();
            assert_eq!(steps[0]["agent"], "codex", "it was only stopped");
            assert_eq!(steps[1]["agent"], reviewer, "{error}");
        }
    }
}

#[tokio::test]
async fn an_agent_that_failed_and_one_that_left_are_both_replaced() {
    let lab = halted("failed", "QUOTA_LIMIT");
    lab.edit(|room, _| {
        room["limitedAgents"] = json!({"codex":{"at":now()}});
        room["enabledAgents"] = json!(["codex", "anti"]);
    });
    assert_eq!(lab.actions()[0], "switch_agent");
    lab.act(action("switch_agent")).unwrap();
    let steps = lab.run()["steps"].clone();
    assert_eq!(steps[0]["agent"], "anti");
    assert_eq!(steps[1]["agent"], "anti", "nobody else is there");
}

#[tokio::test]
async fn a_run_that_controlled_the_screen_is_not_started_again() {
    let lab = Lab::with_finding();
    let goes_on = ["fix_findings", "retry_review"];
    assert_eq!(lab.actions()[..2], goes_on);
    lab.edit(|room, _| room["nativeRun"]["computerUse"] = json!(true));
    for id in goes_on {
        assert!(!lab.actions().contains(&id.to_owned()), "{id}");
        assert_eq!(lab.act(action(id)), Err("STALE_RUN"));
    }
}

#[tokio::test]
async fn starting_again_takes_back_the_decision_to_accept() {
    for id in ["fix_findings", "retry_review"] {
        let lab = Lab::with_finding();
        // The merge of the accepted copy has failed.
        lab.edit(|room, _| {
            isolate(room);
            room["nativeRun"]["accepted"] = json!({"at":"2026-01-01","code":"REVIEW_BLOCKED"});
        });
        lab.act(action(id)).unwrap();
        assert_eq!(lab.run()["accepted"], Value::Null, "{id}");
    }
}

#[tokio::test]
async fn nothing_is_offered_for_the_open_run_while_the_room_is_at_work() {
    let lab = Lab::new();
    lab.answer();
    lab.with(|s| {
        let live = crate::studio::Live::new(tokio::sync::watch::channel(false).0);
        s.active.insert("r".into(), live);
    });
    let open = &lab.view()["openRun"];
    assert_eq!(open["id"], "first");
    assert_eq!(open["outcome"]["actions"], json!([]));
    assert_eq!(lab.act(action("allow_tests_retry")), Err("BUSY"));
}

#[tokio::test]
async fn a_restart_of_the_host_leaves_work_that_can_go_on() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let open = || Studio::open(&root.path().join("data"), &project, true, None).unwrap();
    let mut room = Lab::new().room();
    {
        let studio = open();
        let mut s = studio.lock().unwrap();
        room["workspace"] = json!(s.project);
        room["prerequisites"] = json!([]);
        room["nativeRun"]["status"] = json!("running");
        room["nativeRun"]["error"] = Value::Null;
        room["nativeRun"]["steps"][1]["status"] = json!("running");
        let mut next = s.data.clone();
        next["rooms"] = json!([room]);
        s.commit(next).unwrap();
    }
    let studio = open();
    let s = studio.lock().unwrap();
    let view = rooms::view(&s, "r").unwrap();
    assert_eq!(view["run"]["error"], "INTERRUPTED");
    let result = &view["run"]["outcome"];
    assert_eq!(
        (&result["state"], &result["cause"]),
        (&json!("interrupted"), &json!("interrupted"))
    );
    assert_eq!(result["actions"][0], json!({"id":"resume","primary":true}));
}

/// Every step in the project is done and the review has passed. The host still
/// looks at the files before it ends the run.
fn all_but_ended(lab: &Lab) {
    lab.write("cart.js", "before the run\n");
    lab.commit();
    lab.edited(&["cart.js"]);
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["status"] = json!("running");
        run["stage"] = json!("review");
        run["error"] = Value::Null;
        run["facts"] = Value::Null;
        run["requirements"][0]["stepIds"] = json!(["edit"]);
        let review = &mut run["steps"][1];
        review["status"] = json!("done");
        review["error"] = Value::Null;
        review["reviewAccepted"] = json!(true);
        review["requirementChecks"] = json!([{"id":"r1","status":"passed"}]);
    });
}

fn ended_well(lab: &Lab) {
    let shared = lab.shared();
    elsewhere(|| dispatch::catch_up(&shared));
    let (room, view) = (lab.room(), lab.view());
    let run = &room["nativeRun"];
    assert_eq!(
        (&run["status"], &run["error"]),
        (&json!("done"), &Value::Null)
    );
    assert_eq!(view["run"]["outcome"]["state"], "done", "{run}");
    assert_eq!(lab.actions(), ["view_changes", "commit", "undo"]);
    let told = rows(&room["messages"]);
    assert!(told.iter().all(|m| m["failure"].is_null()), "{told:?}");
}

#[tokio::test]
async fn a_stop_after_the_last_step_leaves_finished_work_finished() {
    for by_user in [true, false] {
        let lab = Lab::new();
        all_but_ended(&lab);
        lab.cut_off(by_user);
        ended_well(&lab);
    }
    // The click came while the host was looking at the files.
    let lab = Lab::new();
    all_but_ended(&lab);
    lab.edit(|room, _| room["nativeRun"]["stopping"] = json!(true));
    let shared = lab.shared();
    elsewhere(|| dispatch::finish(&shared, "r", None)).unwrap();
    ended_well(&lab);
}

#[tokio::test]
async fn a_restart_after_the_last_step_leaves_finished_work_finished() {
    let lab = Lab::new();
    all_but_ended(&lab);
    lab.reopen();
    ended_well(&lab);
}

#[tokio::test]
async fn a_command_after_the_run_that_was_stopped_is_named_in_the_chat() {
    let lab = Lab::new();
    all_but_ended(&lab);
    lab.edit(|room, _| {
        room["nativeRun"]["projectHooks"] =
            json!({"preVerify":["npm test"],"postRun":["npm run check"]});
    });
    let (shared, run) = (lab.shared(), lab.run());
    let project = lab.look(|s| s.project.clone());
    let (_stop, rx) = tokio::sync::watch::channel(true);
    let told = async |event| hooks(&shared, "r", &run, &project, event, &rx).await;
    assert_eq!(told("preVerify").await, Err("STOPPED"));
    let rows = told("postRun").await.unwrap();
    let text = rows[0]["text"].as_str().unwrap();
    assert!(text.ends_with("\n중단 · npm run check"), "{text}");
}

#[tokio::test]
async fn work_without_its_whole_proof_is_not_finished_by_a_stop() {
    let unproven: [fn(&mut Value); 3] = [
        |run| run["steps"][1]["requirementChecks"] = json!([]),
        |run| run["steps"][1]["status"] = json!("running"),
        |run| run["deciding"] = json!(true),
    ];
    for change in unproven {
        let lab = Lab::new();
        all_but_ended(&lab);
        lab.edit(|room, _| change(&mut room["nativeRun"]));
        lab.reopen();
        let run = lab.run();
        assert_eq!(
            (&run["status"], &run["error"]),
            (&json!("stopped"), &json!("INTERRUPTED"))
        );
    }
}

#[tokio::test]
async fn a_failed_save_takes_no_button_away() {
    let lab = Lab::new();
    let before = lab.actions();
    let failed = |lab: &Lab, before_the_click: bool| {
        lab.with(|s| {
            let data = s.data.clone();
            s.commit(data).unwrap();
            s.fault = before_the_click;
        });
        assert_eq!(lab.actions(), before);
    };
    failed(&lab, true);
    lab.act(action("allow_tests_retry")).unwrap();
    assert!(!lab.look(|s| s.fault));

    // Nothing starts and nothing is accepted as long as it cannot be saved.
    for known in [true, false] {
        let lab = Lab::new();
        failed(&lab, known);
        let dir = lab.look(|s| s.file.parent().unwrap().to_owned());
        let permit = |mode| {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
            std::fs::set_permissions(&dir, mode).unwrap();
        };
        let room = lab.room();
        permit(0o500);
        let writable = std::fs::write(dir.join("probe"), "").is_ok();
        let clicks = ["allow_tests_retry", "accept"].map(|id| lab.act(action(id)));
        permit(0o700);
        if !writable {
            assert_eq!(clicks, [Err("SAVE_FAILED"), Err("SAVE_FAILED")]);
            assert_eq!(lab.room(), room);
        }
    }
}

#[tokio::test]
async fn a_limit_counts_only_until_the_quota_may_be_back() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        let review = &mut room["nativeRun"]["steps"][1];
        review["error"] = json!("QUOTA_LIMIT");
        room["nativeRun"]["error"] = json!("QUOTA_LIMIT");
        room["enabledAgents"] = json!(["codex", "claude"]);
        room["limitedAgents"] = json!({"codex":{"at":now()}});
    });
    let offered = |lab: &Lab| lab.actions().contains(&"switch_agent".to_owned());
    assert!(!offered(&lab), "nobody is left who could answer");
    lab.edit(|room, _| {
        room["limitedAgents"]["codex"]["at"] = json!("2026-01-01T00:00:00Z");
    });
    assert!(offered(&lab));
}

/// The result is in a copy of its own.
fn isolate(room: &mut Value) {
    let run = &mut room["nativeRun"];
    run["isolated"] = json!(true);
    run["worktree"] = json!({"path":"/copy","base":"abc"});
}

#[tokio::test]
async fn a_copy_of_its_own_has_its_buttons_until_it_is_merged() {
    let copy = |lab: &Lab| {
        let ours = |id: &String| id.ends_with("_copy") || id == "merge_retry";
        lab.actions().into_iter().filter(ours).collect::<Vec<_>>()
    };
    let lab = Lab::new();
    assert!(copy(&lab).is_empty());
    lab.edit(|room, _| isolate(room));
    assert_eq!(copy(&lab), ["keep_copy", "discard_copy"]);
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["error"] = json!("WORKTREE_CONFLICT");
        run["steps"][1]["status"] = json!("done");
    });
    assert_eq!(lab.view()["state"], "merge_pending");
    assert_eq!(copy(&lab), ["merge_retry", "keep_copy", "discard_copy"]);
    lab.finish();
    lab.edit(|room, _| room["nativeRun"]["error"] = Value::Null);
    assert_eq!(lab.view()["state"], "done");
    assert!(copy(&lab).is_empty());
}

#[tokio::test]
async fn a_conflict_that_still_stands_names_its_file_and_a_button_that_is_there() {
    // What is left to do, the first button and its name.
    for (work_left, action, button) in [
        (true, "resume", "‘이어서 진행’"),
        (false, "retry_review", "‘검토만 다시’"),
    ] {
        let lab = Lab::new();
        let conflict = |lab: &Lab| {
            lab.edit(|room, _| {
                let run = &mut room["nativeRun"];
                run["status"] = json!("failed");
                run["error"] = json!("WORKTREE_CONFLICT");
                run["refused"] =
                    json!({"code":"WORKTREE_CONFLICT","paths":[{"path":"src/cart.js"}]});
                sync(room).unwrap();
            });
        };
        lab.edit(|room, _| {
            isolate(room);
            let steps = &mut room["nativeRun"]["steps"];
            steps[1]["status"] = json!("waiting");
            steps[1]["error"] = Value::Null;
            if work_left {
                steps[0]["status"] = json!("waiting");
            }
        });
        conflict(&lab);
        let texts = |lab: &Lab| -> Vec<String> {
            let rows = rows(&lab.room()["messages"]).to_vec();
            rows.iter()
                .map(|m| m["text"].as_str().unwrap().to_owned())
                .collect()
        };
        let fits = |text: &str| {
            assert!(text.contains(button), "{text}");
            assert!(text.ends_with("해당 파일: src/cart.js"), "{text}");
            assert!(!text.contains("반영하세요"), "{text}");
        };
        let card = lab.view()["run"]["outcome"].take();
        assert_eq!(card["cause"], "merge_conflict");
        assert!(ids(&card["actions"]).contains(&action.to_owned()));
        // The page only shows the detail of a card without a list.
        let shown = if rows(&card["open"]).is_empty() {
            &card["detail"]
        } else {
            &card["notes"][0]
        };
        fits(shown.as_str().unwrap());
        fits(texts(&lab).last().unwrap());
        // Nobody knows yet whether the next attempt gets further.
        let run = lab.run()["id"].clone();
        lab.act(json!({"action":action,"runId":run})).unwrap();
        let said = texts(&lab).pop().unwrap();
        assert!(
            said.starts_with("프로젝트와 겹치는 부분이 없으면"),
            "{said}"
        );
        conflict(&lab);
        fits(texts(&lab).last().unwrap());
        // On an older card the buttons are gone.
        lab.edit(|room, _| {
            archive(room).unwrap();
            room["nativeRun"] = json!({"id":"later","batch":"later","classic":true,
                "mode":"discuss","status":"done","steps":[]});
        });
        let view = lab.view();
        let old = rows(&view["history"]).iter().map(|entry| &entry["outcome"]);
        let old: Vec<_> = old.filter(|o| o["cause"] == "merge_conflict").collect();
        assert_eq!(old.len(), 2);
        for card in old {
            assert!(!card.to_string().contains(button), "{card}");
            assert!(
                card.to_string().contains("해당 파일: src/cart.js"),
                "{card}"
            );
        }
    }
    // Only the way into the project is left. The card has the button for that.
    let lab = Lab::new();
    lab.edit(|room, _| {
        isolate(room);
        let run = &mut room["nativeRun"];
        run["steps"][1]["status"] = json!("done");
        run["error"] = json!("WORKTREE_CONFLICT");
        run["refused"] = json!({"code":"WORKTREE_CONFLICT","paths":[{"path":"src/cart.js"}]});
    });
    let card = lab.view()["run"]["outcome"].take();
    assert_eq!(card["state"], "merge_pending");
    assert_eq!(card["detail"], "해당 파일: src/cart.js");
}

#[tokio::test]
async fn a_later_answer_neither_closes_the_open_run_nor_turns_the_room_green() {
    let lab = Lab::new();
    lab.answer();
    let view = lab.view();
    assert_eq!(view["run"]["outcome"]["state"], "answered");
    assert_eq!(view["state"], "unverified");
    let open = &view["openRun"];
    assert_eq!(open["id"], "first");
    assert_eq!(open["outcome"]["state"], "unverified");
    assert_eq!(ids(&open["outcome"]["actions"])[0], "allow_tests_retry");
    let history = rows(&view["history"]);
    let entry = history.iter().find(|h| h["id"] == "first").unwrap();
    assert_eq!(entry["outcome"], open["outcome"]);

    // Its buttons still work, and the answer stays in the history.
    lab.act(action("allow_tests_retry")).unwrap();
    let room = lab.room();
    assert_eq!(room["nativeRun"]["batch"], "batch");
    assert!(room["nativeOpenRun"].is_null());
    assert!(rows(&room["history"]).iter().any(|h| h["id"] == "question"));
}

// The review passed, and only the tests of the project have no result. That is
// said, and nobody has to look at it before other work goes on.
#[tokio::test]
async fn a_passed_review_without_a_test_result_waits_for_nobody() {
    let lab = Lab::unproven();
    let row = |lab: &Lab| {
        let mut row = lab.list()[0].take();
        ["state", "attention", "settled", "quiet"].map(|key| row[key].take())
    };
    let calm = [json!("unverified"), Value::Null, json!(true), json!(true)];
    let holds = |lab: &Lab| {
        let room = lab.room();
        let told = needs_review(&room);
        (holds_others(&room, &room["nativeRun"]), told)
    };
    assert_eq!(row(&lab), calm);
    assert_eq!(holds(&lab), (false, false));
    // The word and the way to a result stay on the card, also after a question.
    assert_eq!(lab.view()["state"], "unverified");
    lab.answer();
    assert_eq!(row(&lab), calm);
    let mut open = lab.view()["openRun"].take();
    assert_eq!(open["outcome"]["state"], "unverified");
    assert_eq!(ids(&open["outcome"]["actions"])[0], "allow_tests_retry");
    assert!(!holds_others(&lab.room(), &open));

    // Anything else that nobody has confirmed waits for the user as before.
    open["outcome"]
        .as_object_mut()
        .unwrap()
        .shift_remove("reviewed");
    assert!(holds_others(&lab.room(), &open));
    let lab = Lab::unproven();
    lab.edit(|room, _| room["nativeRun"]["proof"]["reviewed"] = json!(false));
    let loud = [
        json!("unverified"),
        json!("review"),
        json!(false),
        Value::Null,
    ];
    assert_eq!(row(&lab), loud);
    assert_eq!(holds(&lab), (true, true));

    // The commit that the user asked for is still to be made here, and nobody
    // else has to wait for it.
    let lab = Lab::unproven();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["commitAsked"] = json!(true);
        run["facts"] = json!({"commits":[],"files":[{"path":"cart.js"}],"uncommitted":1});
    });
    assert_eq!(row(&lab), loud);
    assert_eq!(holds(&lab), (false, true));
}

#[tokio::test]
async fn the_user_can_take_open_work_off_the_list_and_still_go_on_with_it() {
    let lab = Lab::new();
    lab.answer();
    let listed = |lab: &Lab| lab.list()[0]["settled"].clone();
    assert_eq!(listed(&lab), false);
    assert_eq!(lab.settle("gone"), Err("STALE_RUN"));
    // The answer after it is no unfinished work, so this alone ends nothing.
    lab.settle("question").unwrap();
    assert_eq!(listed(&lab), false);
    let reply = lab.settle("first").unwrap();
    assert_eq!(reply["summary"]["settled"], true);
    assert_eq!(reply["room"]["acknowledgedOpenRunId"], "first");
    assert_eq!(listed(&lab), true);
    assert_eq!(lab.room()["acknowledgedFailureRunId"], "question");
    lab.act(action("allow_tests_retry")).unwrap();
    assert_eq!(lab.run()["batch"], "batch");
    assert_eq!(listed(&lab), false);
}

#[tokio::test]
async fn the_user_can_put_work_back_on_the_list() {
    let lab = Lab::new();
    let listed = || lab.list()[0]["settled"].clone();
    let marks = || {
        let room = lab.room();
        ["acknowledgedFailureRunId", "acknowledgedOpenRunId"].map(|key| room[key].clone())
    };
    // There is nothing to take back yet.
    assert_eq!(lab.unsettle("first").unwrap()["summary"]["settled"], false);
    let reply = lab.settle("first").unwrap();
    assert_eq!((&reply["canUndo"], listed()), (&json!(true), json!(true)));
    let reply = lab.unsettle("first").unwrap();
    assert_eq!(reply["summary"]["settled"], false);
    assert!(reply["room"]["acknowledgedFailureRunId"].is_null());
    assert_eq!(marks(), [Value::Null, Value::Null]);
    // The mark of the open work is still there after the next result got one.
    lab.settle("first").unwrap();
    lab.answer();
    lab.settle("question").unwrap();
    assert_eq!(marks(), [json!("question"), json!("first")]);
    assert_eq!(listed(), true);
    // Only the work that was named comes back.
    assert_eq!(lab.unsettle("gone"), Err("STALE_RUN"));
    assert_eq!(lab.unsettle("first").unwrap()["summary"]["settled"], false);
    assert_eq!(marks(), [json!("question"), Value::Null]);
}

/// A job of this room starts now. The failure before it does not hold it up.
fn scheduled(lab: &Lab, mode: &str) {
    lab.edit(|room, _| room["acknowledgedFailureRunId"] = json!("first"));
    let shared = lab.shared();
    lab.with(|s| {
        let mut next = s.data.clone();
        let job = json!({"name":"보고","prompt":"무엇이 바뀌었는지 알려 줘","schedule":"daily:09:00",
            "offsetMinutes":0,"provider":"claude","confirmed":true});
        let id = s
            .stage_classic_job(&mut next["rooms"][0], &job, mode, true, &["claude"], None)
            .unwrap();
        let by_hand = crate::studio::automation::Trigger::ClassicManual;
        s.launch_job(&shared, next, "r", id.as_str().unwrap(), by_hand)
            .unwrap();
    });
    lab.halt();
}

#[tokio::test]
async fn a_scheduled_report_leaves_the_open_run_in_sight() {
    let answer = json!({"action":"answer","message":"바뀐 파일이 없습니다.","write":false});
    let work = json!({"action":"work","message":"고칩니다.","write":true,
        "tasks":[{"agent":"claude","stepId":"fix","title":"할인","instruction":"할인 수정",
            "phase":"implement","scope":"workspace","dependsOn":[],"computerUse":false}],
        "requirements":[{"id":"R1","source":"S1","criterion":"할인이 맞다","stepIds":["fix"],
            "browser":false}]});
    // A job that may edit replaces the work only if it really edits.
    for (mode, decision) in [("discuss", None), ("auto-edit", Some(&answer))] {
        let lab = Lab::new();
        scheduled(&lab, mode);
        assert_eq!(lab.room()["nativeOpenRun"]["id"], "first", "{mode}");
        if let Some(decision) = decision {
            lab.decide(decision.clone()).unwrap();
        }
        lab.finish();
        let view = lab.view();
        assert_ne!(view["run"]["id"], "first");
        assert_eq!(view["state"], "unverified", "{mode}");
        assert_eq!(
            ids(&view["openRun"]["outcome"]["actions"])[0],
            "allow_tests_retry"
        );
        lab.act(action("allow_tests_retry")).unwrap();
        assert_eq!(lab.run()["batch"], "batch");
    }
    for (mode, decision) in [("work", None), ("auto-edit", Some(&work))] {
        let lab = Lab::new();
        scheduled(&lab, mode);
        if let Some(decision) = decision {
            assert_eq!(lab.room()["nativeOpenRun"]["id"], "first");
            lab.decide(decision.clone()).unwrap();
        }
        assert_eq!(lab.run()["write"], true);
        assert!(lab.room()["nativeOpenRun"].is_null(), "{mode}");
    }
}

#[tokio::test]
async fn new_work_or_a_later_edit_of_the_same_files_ends_the_open_run() {
    let lab = Lab::new();
    lab.answer();
    lab.edit(|room, _| {
        room["nativeCheckpoints"] = json!([
            {"id":"c1","batch":"batch","runId":"first","at":"2026-01-01T00:00:00Z",
             "changes":[{"path":"src/a.js","undone":false}]},
            {"id":"c2","batch":"later","runId":"later","at":"2026-01-02T00:00:00Z",
             "changes":[{"path":"src/b.js","undone":false}]}]);
    });
    let offers = |lab: &Lab| ids(&lab.view()["openRun"]["outcome"]["actions"]);
    assert!(offers(&lab).contains(&"allow_tests_retry".to_owned()));
    // The findings of the review describe text that is gone.
    lab.edit(|room, _| {
        room["nativeCheckpoints"][1]["changes"][0]["path"] = json!("src/a.js");
    });
    assert!(!offers(&lab).contains(&"allow_tests_retry".to_owned()));
    assert_eq!(lab.act(action("allow_tests_retry")), Err("STALE_RUN"));

    lab.edit(|room, _| keep_open(room, &json!({"id":"new","batch":"new","write":true})));
    let view = lab.view();
    assert!(view["openRun"].is_null());
    assert_eq!(view["state"], "answered");
}

#[tokio::test]
async fn a_copy_that_another_session_merges_later_changes_the_files_too() {
    let lab = Lab::new();
    lab.answer();
    let record = |batch: &str, at: &str| {
        json!([{"id":batch,"batch":batch,"runId":batch,"at":at,
            "changes":[{"path":"src/a.js","undone":false}]}])
    };
    let late = "2026-01-02T00:00:00Z";
    lab.edit(|room, _| {
        room["nativeCheckpoints"] = record("batch", "2026-01-01T00:00:00Z");
    });
    let offered = || {
        let open = lab.view()["openRun"]["outcome"]["actions"].take();
        ids(&open).contains(&"allow_tests_retry".to_owned())
    };
    let other = |change: &dyn Fn(&mut Value)| {
        lab.with(|s| {
            s.data["rooms"].as_array_mut().unwrap().truncate(1);
            let mut room = json!({"id":"b","name":"B","workspace":s.project,"messages":[],
                "tasks":[],"history":[],"prerequisites":[],"nativeRun":{"id":"b1","batch":"b",
                "classic":true,"isolated":true,"write":true,"status":"done","steps":[],"endedAt":late,
                "merge":{"head":"abc","changed":true,"retained":false},
                "mergedChanges":{"kind":"git","files":[{"path":"src/a.js","after":" M"}]}}});
            change(&mut room);
            s.data["rooms"].as_array_mut().unwrap().push(room);
        });
        let now = offered();
        // The other session goes on. Its history has the run now.
        lab.with(|s| {
            let room = &mut s.data["rooms"][1];
            archive(room).unwrap();
            room["nativeRun"] = Value::Null;
        });
        assert_eq!(offered(), now);
        now
    };
    assert!(!other(&|_| {}));
    let run = |key: &'static str, value: Value| {
        move |room: &mut Value| room["nativeRun"][key] = value.clone()
    };
    assert!(other(&run("endedAt", json!("2025-12-31T00:00:00Z"))));
    let elsewhere = json!({"kind":"git","files":[{"path":"src/b.js","after":" M"}]});
    assert!(other(&run("mergedChanges", elsewhere)));
    // It was not merged, or there was nothing to bring.
    assert!(other(&|room| {
        let run = &mut room["nativeRun"];
        run["status"] = json!("failed");
        run["error"] = json!("WORKTREE_CONFLICT");
        run["merge"] = Value::Null;
        run["worktree"] = json!({"path":"/copy","base":"abc"});
    }));
    assert!(other(&|room| {
        let run = &mut room["nativeRun"];
        run["merge"]["changed"] = json!(false);
        run["mergedChanges"]["files"] = json!([]);
    }));
    // What was merged and taken back again is as it was before.
    assert!(other(&|room| {
        room["nativeCheckpoints"] = record("b", late);
        room["nativeCheckpoints"][0]["runId"] = json!("b1");
        room["nativeCheckpoints"][0]["changes"][0]["undone"] = json!(true);
    }));
    // An edit in the project itself counts until it is taken back.
    assert!(!other(&|room| {
        let run = &mut room["nativeRun"];
        run["isolated"] = json!(false);
        run["merge"] = Value::Null;
        run["mergedChanges"] = Value::Null;
        room["nativeCheckpoints"] = record("b", late);
    }));
    lab.with(|s| {
        s.data["rooms"][1]["nativeCheckpoints"][0]["changes"][0]["undone"] = json!(true);
    });
    assert!(offered());
}

#[test]
fn an_imported_room_brings_no_run_that_could_go_on() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let open = |data: &str, import: Option<&Path>| {
        Studio::open(&root.path().join(data), &project, true, import).unwrap()
    };
    let room = Lab::new().room();
    let saved = open("old", None);
    {
        let mut s = saved.lock().unwrap();
        let mut next = s.data.clone();
        next["rooms"] = json!([{"id":"r","name":"R","workspace":s.project,"history":[],"tasks":[],
            "messages":[],"nativeOpenRun":room["nativeRun"]}]);
        s.commit(next).unwrap();
    }
    let copy = open("new", Some(&root.path().join("old/native-rooms.json")));
    let s = copy.lock().unwrap();
    assert_eq!(s.data["rooms"][0]["id"], "r");
    assert!(s.data["rooms"][0]["nativeOpenRun"].is_null());
    assert!(rooms::view(&s, "r").unwrap()["openRun"].is_null());
}

#[test]
fn a_restored_session_does_not_advise_what_nobody_can_do_there() {
    let told = |code: &str, change: &dyn Fn(&mut Value)| {
        let lab = Lab::with_finding();
        lab.edit(|room, _| {
            room["nativeRun"]["error"] = json!(code);
            change(room);
        });
        let before = lab.view()["run"]["outcome"]["detail"].clone();
        lab.bring_back();
        let view = lab.view();
        let entry = rows(&view["history"]).last().unwrap();
        assert!(ids(&entry["outcome"]["actions"]).is_empty());
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        (text(&before), text(&entry["outcome"]["detail"]))
    };
    let failed = |room: &mut Value| {
        let steps = &mut room["nativeRun"]["steps"];
        steps[0]["status"] = json!("failed");
        steps[1]["status"] = json!("waiting");
    };
    for (code, left) in [
        (
            "DEPENDENCIES_UNAVAILABLE",
            "작업 사본에 의존성을 설치하지 못했습니다.",
        ),
        ("RUN_FAILED", "작업을 마치지 못했습니다."),
    ] {
        let (before, after) = told(code, &failed);
        assert!(before.ends_with("이어서 진행하세요."), "{before}");
        assert_eq!(after, left);
    }
    // Only the way into the project was left, and its file is still named.
    let (before, after) = told("WORKTREE_GRANT", &|room| {
        isolate(room);
        let run = &mut room["nativeRun"];
        run["refused"] = json!({"code":"WORKTREE_GRANT","paths":[{"path":"cart.js"}]});
        run["steps"][1]["status"] = json!("done");
    });
    assert!(before.contains("이어서 진행하세요."), "{before}");
    assert_eq!(
        after,
        "처음 요청할 때와 작업 사본 설정이 다릅니다. 해당 파일: cart.js"
    );
    let (before, after) = told("REVIEW_BLOCKED", &|room| {
        room["messages"][1]["nativeFindings"] = Value::Null;
        room["nativeRun"]["steps"][1]["reviewStop"] = json!("source_unreadable");
    });
    assert!(before.ends_with("다시 검토하세요."), "{before}");
    assert_eq!(
        after,
        "프로젝트의 일부를 읽지 못해 검토를 마치지 못했습니다."
    );
    // The words of an agent stay as they are, and so does advice that needs
    // no button.
    let said = "사내 네트워크에 연결한 뒤 이어서 진행하세요.";
    let (_, after) = told("RUN_FAILED", &|room| {
        failed(room);
        room["nativeRun"]["steps"][0]["errorDetail"] = json!(said);
    });
    assert_eq!(after, said);
    let (before, after) = told("TEST_DATABASE_MISSING", &failed);
    assert_eq!(before, after);
}

#[test]
fn an_old_card_does_not_offer_an_unanswered_request_again() {
    let on_the_old_card = |hint: &str, restored: bool| {
        let lab = Lab::with_finding();
        lab.edit(|room, _| {
            let run = &mut room["nativeRun"];
            run["error"] = json!("TASK_BLOCKED");
            run["steps"][0]["status"] = json!("failed");
            run["steps"][0]["blockedReason"] = json!("permission");
            run["steps"][0]["errorDetail"] = json!(hint);
            run["steps"][1]["status"] = json!("waiting");
        });
        let now = lab.view()["run"]["outcome"].take();
        assert_eq!(now["cause"], "unanswered");
        assert!(hint.ends_with(now["detail"].as_str().unwrap()), "{now}");
        if restored {
            lab.bring_back();
        } else {
            // Another edit has begun, so nobody goes on with this one.
            lab.answer();
            lab.edit(|room, _| room["nativeOpenRun"] = Value::Null);
        }
        let mut view = lab.view();
        let entries = view["history"].as_array_mut().unwrap();
        let entry = entries.iter_mut().find(|entry| entry["id"] == "first");
        let result = entry.unwrap()["outcome"].take();
        assert_eq!(result["cause"], "unanswered");
        assert!(ids(&result["actions"]).is_empty());
        result["detail"].clone()
    };
    for restored in [true, false] {
        for next in [
            "이어서 진행하면 같은 요청을 다시 표시합니다.",
            "이어서 진행하면 에이전트가 필요할 때 다시 요청합니다.",
        ] {
            let hint = format!("확인 요청에 답이 없어 멈췄습니다. {next}");
            assert_eq!(on_the_old_card(&hint, restored), Value::Null, "{next}");
        }
        let hint = "확인 요청에 답이 없어 멈췄습니다. GitHub 작업과 컴퓨터 사용은 이어서 진행할 때 쓸 수 없으니 새로 요청하세요.";
        assert_eq!(
            on_the_old_card(hint, restored),
            "GitHub 작업과 컴퓨터 사용은 새로 요청하세요."
        );
    }
}

#[test]
fn a_check_that_sharing_keeps_back_does_not_ask_for_a_permission() {
    let ended = |shared: bool| {
        let lab = Lab::new();
        lab.edited(&["cart.js"]);
        lab.commit();
        lab.permit_tests();
        lab.edit(|room, _| {
            // The settings of the session have changed, or nothing has.
            let now = if shared { "npm test" } else { "" };
            room["verifyCommand"] = json!(now);
            room["nativeClassicVerify"] = json!(now);
            let run = &mut room["nativeRun"];
            run["verifyCommand"] = json!("npm test");
            run["status"] = json!("running");
            run["error"] = Value::Null;
            run["steps"][1]["status"] = json!("waiting");
            run["steps"][1]["error"] = Value::Null;
        });
        if shared {
            lab.share();
        }
        let run = lab.drive();
        assert_eq!(run["status"], "failed", "{run}");
        let result = lab.view()["run"]["outcome"].take();
        assert_eq!(result["state"], "unverified");
        (lab, run, result)
    };
    let (lab, run, result) = ended(true);
    assert_eq!(run["error"], "ROOM_SHARED");
    let reason = crate::errors::text("ROOM_SHARED");
    assert_eq!(result["detail"], reason);
    let said = rows(&lab.room()["messages"]).last().unwrap().clone();
    assert!(said["text"].as_str().unwrap().contains(reason), "{said}");
    assert_ne!(result["cause"], "permission_full");
    lab.unshare();
    assert!(lab.actions().contains(&"retry_review".to_owned()));
    // A check that is not allowed any more still says so.
    let (_, run, result) = ended(false);
    assert_eq!(run["error"], "RETRY_GRANT");
    assert_eq!(result["cause"], "permission_full");
}

#[test]
fn an_agent_names_the_buttons_as_the_screen_does() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/run-state.js");
    let screen = std::fs::read_to_string(path).unwrap();
    for id in [
        "allow_tests_retry",
        "accept",
        "merge_retry",
        "keep_copy",
        "discard_copy",
        "undo",
        "login",
        "environment",
    ] {
        let shown = format!("{id}: {{ label: '{}'", label(id, "blocked").unwrap());
        assert!(screen.contains(&shown), "{id}");
    }
    let id = "allow_tests_retry";
    let [other, unverified] = ["blocked", "unverified"].map(|state| label(id, state).unwrap());
    let shown = format!("{id}: {{ label: '{other}', unverified: '{unverified}'");
    assert!(screen.contains(&shown), "{shown}");
}
