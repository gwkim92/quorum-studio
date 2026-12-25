//! The host runs the project's own check before a review and tells the reviewer.
use super::*;

pub(super) const TEST: &str = "npm test";

/// Names a test that passes and leaves a mark whenever it runs.
const MARKS: &str = "import test from 'node:test'; import fs from 'node:fs';
fs.appendFileSync(new URL('runs.log', import.meta.url), 'x');
test('합계', () => {});";

/// The reviewer may run tests, and the project names its own ones.
fn allowed(body: &str) -> Option<Scene> {
    let scene = Scene::with_tests(body)?;
    declare_tests(&scene);
    Some(scene)
}

pub(super) fn declare_tests(scene: &Scene) {
    let scripts = json!({"scripts":{"test":CHECK}});
    scene.save("package.json", &scripts.to_string());
    scene.save("runs.log", "");
}

pub(super) fn not_run() -> Value {
    report("BLOCKED", "not_run", "command", "")
}

pub(super) fn result(proof: &Value) -> (&str, &str) {
    let word = |key: &str| proof[key].as_str().unwrap_or("none");
    (word("status"), word("cause"))
}

#[tokio::test]
async fn the_reviewer_cites_the_check_that_the_host_ran() {
    let Some(scene) = allowed(MARKS) else {
        return;
    };
    let round = scene
        .review(async |r| {
            let given = r.given().unwrap();
            assert_eq!(given["command"], TEST);
            assert_eq!(given["exitCode"], 0);
            assert_eq!(given["verification"]["complete"], true, "{given}");
            // Asking for the same check again costs nothing.
            let again = r.runs(TEST).await;
            assert_eq!(again["reused"], true, "{again}");
            assert_eq!(again["verification"]["id"], given["verification"]["id"]);
            r.receipt()
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.runs(), 1);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"));
    assert_eq!(proof["checks"]["command"], TEST);
    assert_eq!(proof["checks"]["passed"], 1);

    // Another review of the same files needs no other run.
    scene.offer().await.unwrap();
    assert_eq!(scene.runs(), 1);
    scene.save("cart.js", "two");
    scene.offer().await.unwrap();
    assert_eq!(scene.runs(), 2);
}

#[tokio::test]
async fn a_run_that_changed_only_documents_needs_no_test() {
    for (path, state) in [
        ("README.md", ("verified", "none")),
        ("cart.js", ("unverified", "permission_tests")),
    ] {
        let Some(scene) = allowed(MARKS) else {
            return;
        };
        scene.change(|room| {
            room["nativeClassicAccess"]["allowTestShell"] = json!(false);
            let run = &mut room["nativeRun"];
            run["nativeAccess"]["allowTestShell"] = json!(false);
            run["steps"][0]["editedFiles"] = json!([{"path":path,"status":"M"}]);
        });
        scene.save(path, "two");
        let documents = path == "README.md";
        let round = scene
            .review(async |r| {
                let told = r.prompt.contains("문서만 바뀐 작업");
                assert_eq!(told, documents, "{}", r.prompt);
                None
            })
            .await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{proof}");
        // Nothing on the card speaks about tests.
        let words = ["테스트", "검사"].iter();
        let silent = words.clone().all(|word| !proof.to_string().contains(word));
        assert_eq!(silent, documents, "{proof}");
    }
}

/// The user chose this command, so it decides about a text like about code.
#[tokio::test]
async fn the_command_from_the_settings_looks_at_documents_as_well() {
    const LINT: &str = "npm run lint";
    for (lint, state) in [
        ("process.exit(0);", ("verified", "none")),
        ("process.exit(1);", ("failed", "check_failed")),
    ] {
        let Some(scene) = allowed(MARKS) else {
            return;
        };
        scene.save("lint.mjs", lint);
        scene.save(
            "package.json",
            r#"{"scripts":{"test":"node --test cart.test.mjs","lint":"node lint.mjs"}}"#,
        );
        scene.change(|room| {
            let run = &mut room["nativeRun"];
            run["verifyCommand"] = json!(LINT);
            run["steps"][0]["editedFiles"] = json!([{"path":"README.md","status":"M"}]);
        });
        scene.save("README.md", "two");
        let stored = scene.check().await.unwrap().unwrap();
        scene.change(|room| {
            room["nativeRun"]["nativeAccess"]["allowTestShell"] = json!(false);
            room["nativeClassicAccess"]["allowTestShell"] = json!(false);
            room["nativeRun"]["verification"] = stored.clone();
            workflow::prove_project_check(&mut room["nativeRun"]);
        });
        assert_eq!(result(&scene.proof()), state, "{}", scene.proof());
        let mut misses = not_run();
        misses["checks"][0]["recheckCommand"] = json!(TEST);
        let round = scene.reported(async |_| misses.clone()).await;
        let good = state.0 == "verified";
        assert_eq!(round.passed(), good, "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{proof}");
        // Nobody asked for the tests that the project declares.
        assert!(!notes(&proof).contains("결과를 확인하지 못한"), "{proof}");
        let told = "실행하지 않음: npm test (문서만 바뀐 작업)";
        assert_eq!(notes(&proof).contains(told), good, "{proof}");
    }
}

/// A test has nothing to say about a text. The run is done without it, and
/// everybody reads that it did not run.
#[tokio::test]
async fn documents_wait_for_no_test_that_did_not_run() {
    for (path, passed, state) in [
        ("README.md", true, ("verified", "none")),
        ("cart.js", false, ("unverified", "permission_tests")),
    ] {
        let scene = Scene::new();
        declare_tests(&scene);
        edited(&scene, path);
        let mut misses = not_run();
        misses["checks"][0]["recheckCommand"] = json!(TEST);
        let round = scene.reported(async |_| misses.clone()).await;
        assert_eq!(round.passed(), passed, "{}", round.step);
        let row = &round.kept["checks"][0];
        for key in ["status", "basis", "evidence", "recheckCommand"] {
            assert_eq!(row[key], misses["checks"][0][key], "{key} {}", round.kept);
        }
        assert_eq!(round.step["reviewStats"]["passed"], 0, "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{proof}");
        let told = "실행하지 않음: npm test (문서만 바뀐 작업)";
        assert_eq!(notes(&proof).contains(told), passed, "{proof}");
        assert!(!proof.to_string().contains("통과"), "{proof}");
        // A defect is one in a text as well.
        let finds = async |_: &Reviewer<'_>| {
            let mut report = report("FIX", "not_run", "command", "");
            report["findings"] = json!([{"scope":"review","evidence":"README.md:1 틀린 가격"}]);
            report
        };
        assert!(!scene.reported(finds).await.passed());
        assert_eq!(result(&scene.proof()), ("failed", "defect"));
    }
}

fn edited(scene: &Scene, path: &str) {
    let files = json!([{"path":path,"status":"M"}]);
    scene.change(|room| room["nativeRun"]["steps"][0]["editedFiles"] = files);
}

/// Only a test that has a name and did not run is a missing test. What the
/// reviewer called failed, or what somebody refused, is something else.
#[tokio::test]
async fn what_is_open_for_another_reason_ends_no_run() {
    for (status, command) in [
        ("not_run", ""),
        ("not_run", "npm run lint"),
        ("failed", TEST),
    ] {
        let scene = Scene::new();
        declare_tests(&scene);
        edited(&scene, "README.md");
        let mut report = report("BLOCKED", status, "command", "");
        report["checks"][0]["recheckCommand"] = json!(command);
        let mut round = scene.reported(async |_| report.clone()).await;
        if round.goes_on {
            round = scene.reported(async |_| report.clone()).await;
        }
        assert!(!round.passed(), "{status} {command}: {}", round.step);
        assert_eq!(round.kept["checks"][0]["status"], "not_run");
        assert_eq!(scene.proof()["status"], "unverified", "{}", scene.proof());
    }

    let Some(scene) = Scene::with_tests(PASSES) else {
        return;
    };
    edited(&scene, "README.md");
    let refused = async |r: &Reviewer<'_>| {
        let args = json!({"command":CHECK,"checkId":"work"});
        let target = r.proofs.target(&args, &r.scene.project).unwrap().unwrap();
        r.proofs.unexecuted(target, "DENIED").unwrap();
        let mut report = not_run();
        report["checks"][0]["recheckCommand"] = json!(CHECK);
        report
    };
    let round = scene.reported(refused).await;
    assert!(!round.passed(), "{}", round.step);
}

/// It says that a command passed, and the host has seen none. That is neither
/// a look at the code nor a test that is only missing.
#[tokio::test]
async fn a_claim_without_a_record_is_not_called_reading() {
    let scene = Scene::new();
    let claims = async |_: &Reviewer<'_>| report("PASS", "passed", "command", "made-up");
    while scene.reported(claims).await.goes_on {}
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    let evidence = proof["open"][0]["evidence"].as_str().unwrap();
    assert!(evidence.contains("실행 기록이 없습니다"), "{proof}");
    let told = notes(&proof);
    assert!(told.contains("테스트 명령을 찾지 못했습니다"), "{proof}");
    assert!(!told.contains("코드를 읽고"), "{proof}");
    assert_eq!(proof["claimed"], true, "{proof}");
}

/// A check without names of tests fails after the edit, and the reviewer says
/// twice that it passed.
#[tokio::test]
async fn a_failure_that_the_host_saw_is_not_called_a_missing_record() {
    for (measured, state, said) in [
        (
            true,
            ("failed", "check_failed"),
            "검사가 통과하지 못했습니다.",
        ),
        (
            false,
            ("unverified", "check_failed"),
            "작업 전에도 실패했습니다",
        ),
    ] {
        let Some(scene) = allowed(PASSES) else {
            return;
        };
        let lint = "import fs from 'node:fs'; process.exit(fs.readFileSync('cart.js','utf8') === 'one' ? 0 : 1);";
        let fails = "process.exit(1);";
        scene.save("lint.mjs", if measured { lint } else { fails });
        scene.save("package.json", r#"{"scripts":{"test":"node lint.mjs"}}"#);
        scene.wait_for_the_writer();
        scene.measure().await.unwrap();
        scene.write("two");
        let claims = async |_: &Reviewer<'_>| report("PASS", "passed", "command", "made-up");
        while scene.reported(claims).await.goes_on {}
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{proof}");
        assert_eq!(proof["open"].as_array().unwrap().len(), 1, "{proof}");
        let evidence = proof["open"][0]["evidence"].as_str().unwrap();
        assert!(evidence.contains(said), "{proof}");
        assert_eq!(proof["open"][0]["command"], TEST);
        assert!(
            !proof.to_string().contains("실행 기록이 없습니다"),
            "{proof}"
        );
    }
}

#[tokio::test]
async fn a_file_saved_during_the_review_repeats_the_check_under_its_id() {
    let Some(scene) = allowed(MARKS) else {
        return;
    };
    let round = scene
        .review(async |r| {
            r.scene.save("README.md", "two");
            r.receipt()
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.runs(), 2);
    assert!(notes(&scene.proof()).contains("README.md"));
}

#[tokio::test]
async fn what_the_run_broke_reaches_the_reviewer_with_its_name() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("broken");
    let ignores = scene
        .review(async |r| {
            let given = r.given().unwrap();
            let verification = &given["verification"];
            assert_eq!(verification["complete"], false, "{given}");
            let told = &verification["beforeTheRun"];
            assert_eq!(told["newFailures"], json!(["할인 (cart.test.mjs)"]));
            assert!(given["output"].as_str().unwrap().contains("new"), "{given}");
            None
        })
        .await;
    // It is asked once, and the measurement of the host counts in any case.
    assert!(ignores.goes_on && !ignores.passed(), "{}", ignores.step);
    let question = ignores.step["reportQuestion"]["problems"].to_string();
    assert!(question.contains("새로 실패한 테스트: 할인"), "{question}");
    let repairs = scene
        .reported(async |_| {
            let mut report = report("FIX", "failed", "command", "");
            report["findings"] = json!([{"scope":"review","evidence":"cart.js:1 할인 오류"}]);
            report
        })
        .await;
    assert_eq!(repairs.verdict, Some("FIX"), "{}", repairs.step);

    for status in ["passed", "not_run"] {
        let scene = Scene::mixed(false).unwrap();
        scene.measure().await.unwrap();
        scene.write("broken");
        for _ in 0..2 {
            let verdict = if status == "passed" {
                "PASS"
            } else {
                "BLOCKED"
            };
            let insists = async |_: &Reviewer<'_>| report(verdict, status, "inspection", "");
            assert!(!scene.reported(insists).await.passed());
        }
        assert!(!scene.run()["steps"][1]["status"].eq("waiting"));
        let proof = scene.proof();
        assert_eq!(result(&proof), ("failed", "check_failed"));
        let evidence = proof["open"][0]["evidence"].as_str().unwrap();
        assert!(evidence.contains("새로 실패한 테스트: 할인"), "{proof}");
        assert_eq!(scene.runs(), 2);
    }
}

#[tokio::test]
async fn a_failure_behind_a_good_exit_code_comes_with_what_it_printed() {
    let fails = format!("{MARKS}\ntest('할인', () => {{ throw new Error('18000이 아닙니다'); }});");
    let Some(scene) = allowed(&fails) else {
        return;
    };
    let script = format!("{CHECK} || true");
    let scripts = json!({"scripts":{"test":script}});
    scene.save("package.json", &scripts.to_string());
    let round = scene
        .review(async |r| {
            let given = r.given().unwrap();
            assert_eq!(given["exitCode"], 0, "{given}");
            let output = given["output"].as_str().unwrap_or_default();
            assert!(output.contains("18000이 아닙니다"), "{given}");
            None
        })
        .await;
    assert!(!round.passed(), "{}", round.step);
}

#[tokio::test]
async fn a_red_check_that_nobody_measured_before_has_to_be_repaired() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.write("two");
    for goes_on in [true, false] {
        let round = scene.review(async |_| None).await;
        assert!(!round.passed(), "{}", round.step);
        assert_eq!(round.goes_on, goes_on, "{}", round.step);
    }
    let proof = scene.proof();
    assert_eq!(result(&proof), ("failed", "check_failed"));
    let evidence = proof["open"][0]["evidence"].as_str().unwrap();
    assert!(evidence.contains("작업 전에 실행한 결과가 없어"), "{proof}");
    assert!(evidence.contains("오래된 실패"), "{proof}");
}

#[tokio::test]
async fn a_test_that_is_always_left_out_does_not_end_a_review() {
    let skips = format!("{MARKS}\ntest('나중에', {{ skip: true }}, () => {{}});");
    let Some(scene) = allowed(&skips) else {
        return;
    };
    let round = scene.review(async |r| r.receipt()).await;
    assert!(round.passed(), "{}", round.step);
    let scene = allowed(&skips).unwrap();
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"));
    assert_eq!(proof["checks"]["skipped"], 1);
}

#[tokio::test]
async fn a_review_in_the_middle_of_a_plan_judges_no_unfinished_project() {
    let Some(scene) = allowed(MARKS) else {
        return;
    };
    scene.change(|room| {
        let steps = room["nativeRun"]["steps"].as_array_mut().unwrap();
        steps.push(
            json!({"role":"work","write":true,"agent":"codex","stepId":"later",
            "status":"waiting","dependsOn":["review"]}),
        );
    });
    let round = scene
        .review(async |r| {
            assert_eq!(r.prompt, "");
            None
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.runs(), 0);
    assert_eq!(scene.proof()["notes"], json!([]));
}

#[tokio::test]
async fn nobody_cites_a_result_of_other_files() {
    let Some(scene) = allowed(MARKS) else {
        return;
    };
    scene.offer().await.unwrap();
    scene.change(|room| {
        room["nativeClassicAccess"]["allowTestShell"] = json!(false);
        room["nativeRun"]["nativeAccess"]["allowTestShell"] = json!(false);
    });
    scene.save("cart.js", "two");
    let round = scene
        .review(async |r| {
            assert!(r.given().is_none());
            None
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.runs(), 1);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    assert_eq!(proof["open"][0]["command"], TEST);
}

#[tokio::test]
async fn a_reviewer_without_a_tool_cites_the_check_of_the_user() {
    let Some(scene) = Scene::with_project_check(PASSES) else {
        return;
    };
    scene.check().await.unwrap().unwrap();
    let round = scene
        .review(async |r| {
            assert!(r.prompt.contains("Read, Glob, Grep"), "{}", r.prompt);
            r.receipt()
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"));
    assert_eq!(proof["notes"], json!([]));
    // It cannot make up a result.
    let round = scene.review(async |_| Some(uuid())).await;
    assert!(!round.passed(), "{}", round.step);
}

#[tokio::test]
async fn a_pass_that_names_no_result_is_asked_about_the_one_of_the_host() {
    // A reviewer that may run tests, and one that only reads.
    for (scene, reads_only) in [
        (allowed(MARKS), false),
        (Scene::with_project_check(PASSES), true),
    ] {
        let Some(scene) = scene else {
            return;
        };
        if reads_only {
            scene.check().await.unwrap();
        }
        for wrong in [String::new(), uuid()] {
            let mut id = String::new();
            let forgets = scene
                .reported(async |r| {
                    id = r.receipt().unwrap();
                    report("PASS", "passed", "command", &wrong)
                })
                .await;
            assert!(!forgets.passed() && forgets.goes_on, "{}", forgets.step);
            let question = forgets.step["reportQuestion"]["problems"].to_string();
            assert!(question.contains(TEST), "{question}");
            assert!(question.contains(&id), "{question}");
            let names = scene.review(async |_| Some(id)).await;
            assert!(names.passed(), "{}", names.step);
            assert_eq!(result(&scene.proof()), ("verified", "none"));
            scene.change(|room| room["nativeRun"]["steps"][1]["reportQuestion"] = Value::Null);
        }
    }
}

#[tokio::test]
async fn a_claimed_result_does_not_become_an_inspection() {
    let forgets = async |_: &Reviewer<'_>| report("PASS", "passed", "command", "");
    let Some(scene) = allowed(MARKS) else {
        return;
    };
    assert!(scene.reported(forgets).await.goes_on);
    let relabels = scene.review(async |_| None).await;
    // Now it has to run the command itself.
    assert!(!relabels.passed(), "{}", relabels.step);
    let correction = &relabels.step["reviewCorrection"];
    assert_eq!(correction["checkIds"], json!(["work"]), "{correction}");
    assert_eq!(correction["pending"][0]["command"], TEST);

    // Who cannot run anything leaves the check open.
    let scene = Scene::with_project_check(PASSES).unwrap();
    scene.check().await.unwrap();
    assert!(scene.reported(forgets).await.goes_on);
    let relabels = scene.review(async |_| None).await;
    assert!(!relabels.passed() && !relabels.goes_on, "{}", relabels.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    assert_eq!(proof["open"][0]["kind"], "check");
}

#[tokio::test]
async fn a_missing_permission_is_named_with_the_command_it_is_for() {
    let scene = Scene::new();
    declare_tests(&scene);
    let round = scene
        .reported(async |r| {
            assert!(r.prompt.contains(TEST) && r.given().is_none());
            assert!(r.prompt.contains("Read, Glob, Grep"), "{}", r.prompt);
            not_run()
        })
        .await;
    assert!(!round.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    assert_eq!(proof["open"][0]["command"], TEST);

    // A pass by reading ends the run, but it proves no more than a report that
    // names what nobody ran.
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    let told = "프로젝트 테스트(npm test) 결과를 확인하지 못했습니다. 테스트·빌드 실행을 허용하면 확인할 수 있습니다.";
    assert_eq!(proof["detail"], told);
    assert_eq!(proof["open"][0]["command"], TEST);
    assert_eq!(scene.runs(), 0);

    // An answer changes nothing in the project, so no test speaks for it.
    scene.change(|room| {
        room["nativeRun"]["requiresEdit"] = json!(false);
        room["nativeRun"]["steps"][0]["editedFiles"] = json!([]);
    });
    assert!(scene.review(async |_| None).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"));
    assert_eq!(proof["notes"], json!([]));
}

/// A project can have no script for tests, only the line that npm writes, or no
/// manifest at all.
#[tokio::test]
async fn a_project_without_tests_has_neither_a_failure_nor_a_missing_permission() {
    let placeholder = r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#;
    for manifest in [Some(r#"{"name":"shop"}"#), Some(placeholder), None] {
        for permitted in [true, false] {
            let project = || {
                let scene = match permitted {
                    true => Scene::with_tests(PASSES)?,
                    false => Scene::new(),
                };
                match manifest {
                    Some(text) => scene.save("package.json", text),
                    None => fs::remove_file(scene.project.join("package.json")).unwrap(),
                }
                Some(scene)
            };
            for command in [TEST, ""] {
                let Some(scene) = project() else {
                    return;
                };
                let round = scene
                    .reported(async |r| {
                        let none = "테스트 명령을 찾지 못했습니다";
                        assert!(r.prompt.contains(none), "{}", r.prompt);
                        if permitted {
                            let told = r.runs(TEST).await;
                            assert_eq!(told["status"], "not_run", "{told}");
                            assert!(told["exitCode"].is_null(), "{told}");
                        }
                        let mut report = not_run();
                        report["checks"][0]["recheckCommand"] = json!(command);
                        report
                    })
                    .await;
                // It lacks nothing but a test that is not there, if it says
                // which one.
                let named = !command.is_empty();
                assert_eq!(round.passed(), named, "{}", round.step);
                assert_eq!(round.kept["checks"][0]["status"], "not_run");
                let proof = scene.proof();
                let state = if named { "verified" } else { "unverified" };
                assert_eq!(proof["status"], state, "{manifest:?} {proof}");
                assert_eq!(proof["checks"], Value::Null);
                let told = notes(&proof);
                assert!(told.contains("테스트 명령을 찾지 못했습니다"), "{proof}");
                assert_eq!(told.contains("실행하지 않음: npm test"), named, "{proof}");
                assert!(!named || !told.contains("코드를 읽고"), "{proof}");
            }

            let scene = project().unwrap();
            let round = scene
                .review(async |r| {
                    if permitted {
                        r.runs(TEST).await;
                    }
                    None
                })
                .await;
            assert!(round.passed(), "{manifest:?} {}", round.step);
            let proof = scene.proof();
            assert_eq!(result(&proof), ("verified", "none"));
            let told = notes(&proof);
            assert!(told.contains("테스트 명령을 찾지 못했습니다"), "{proof}");
            assert!(told.contains("코드를 읽고 확인한 결과"), "{proof}");
            assert!(told.contains("세션 설정"), "{proof}");
        }
    }
}

#[tokio::test]
async fn a_chosen_check_without_its_script_did_not_fail() {
    let Some(scene) = Scene::with_project_check(PASSES) else {
        return;
    };
    scene.save("package.json", r#"{"scripts":{"build":"true"}}"#);
    let stored = scene.check().await.unwrap().unwrap();
    assert_eq!(stored["status"], "not_run", "{stored}");
    assert!(stored["exitCode"].is_null(), "{stored}");
    scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert!(
        proof["open"][0]["evidence"]
            .to_string()
            .contains("스크립트")
    );

    // It passed before the first edit. Now it is gone, and nothing has failed.
    let scene = Scene::with_project_check(PASSES).unwrap();
    scene.wait_for_the_writer();
    scene.measure().await.unwrap();
    scene.write("two");
    scene.save("package.json", r#"{"scripts":{"build":"true"}}"#);
    let stored = scene.check().await.unwrap().unwrap();
    assert_eq!(stored["status"], "not_run", "{stored}");
    scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert_eq!(proof["open"][0]["command"], "npm test");
}

#[tokio::test]
async fn a_run_that_takes_the_tests_away_proves_nothing() {
    let Some(scene) = allowed(MARKS) else {
        return;
    };
    scene.wait_for_the_writer();
    scene.measure().await.unwrap();
    scene.write("two");
    scene.save("package.json", r#"{"scripts":{}}"#);
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert!(proof["detail"].as_str().unwrap().contains(TEST), "{proof}");
}

#[tokio::test]
async fn a_check_that_only_reading_leaves_open_has_the_cause_of_the_tests() {
    let scene = Scene::new();
    declare_tests(&scene);
    for goes_on in [true, false] {
        let round = scene
            .reported(async |_| report("BLOCKED", "not_run", "inspection", ""))
            .await;
        assert!(!round.passed());
        if !round.goes_on {
            break;
        }
        assert!(goes_on, "{}", round.step);
    }
    assert_eq!(result(&scene.proof()), ("unverified", "permission_tests"));

    // Nobody misses tests that the project never had.
    let scene = Scene::new();
    let open = async |_: &Reviewer<'_>| report("BLOCKED", "not_run", "inspection", "");
    while scene.reported(open).await.goes_on {}
    assert_eq!(result(&scene.proof()), ("unverified", "report_incomplete"));
}

#[tokio::test]
async fn a_check_whose_program_is_missing_is_no_failure() {
    let known = [
        ("just", "justfile", "test:\n\ttrue\n", "just test"),
        ("gradle", "build.gradle", "", "gradle test"),
        ("mvn", "pom.xml", "", "mvn test"),
        ("pytest", "pytest.ini", "", "pytest"),
    ];
    let missing = |program: &str| crate::tools::locate(program).is_err();
    let Some((program, file, text, command)) = known.into_iter().find(|v| missing(v.0)) else {
        return;
    };
    let place = if program == "pytest" {
        "프로젝트"
    } else {
        "컴퓨터"
    };
    let reason =
        format!("{program} 프로그램을 찾을 수 없습니다. {place}에 설치되어 있는지 확인해 주세요.");

    let Some(scene) = Scene::with_project_check(PASSES) else {
        return;
    };
    scene.change(|room| {
        for field in ["nativeClassicVerify", "verifyCommand"] {
            room[field] = json!(command);
        }
        room["nativeRun"]["verifyCommand"] = json!(command);
    });
    let stored = scene.check().await.unwrap().unwrap();
    assert_eq!(stored["status"], "not_run", "{stored}");
    assert_eq!(stored["ok"], false);
    assert_eq!(stored["detail"], reason);
    scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
    assert_eq!(result(&scene.proof()), ("unverified", "tests_unavailable"));
    let row = gate::row(&scene.run(), &stored)["text"].to_string();
    assert!(
        row.contains("자동 검증 미완료") && row.contains(program),
        "{row}"
    );

    // The same for a check that the project names itself.
    let scene = Scene::with_tests(PASSES).unwrap();
    scene.save(file, text);
    fs::remove_file(scene.project.join("package.json")).unwrap();
    let round = scene
        .reported(async |r| {
            assert!(r.prompt.contains(&reason), "{}", r.prompt);
            not_run()
        })
        .await;
    assert!(!round.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert!(
        proof["detail"].as_str().unwrap().contains(&reason),
        "{proof}"
    );
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert!(proof["detail"].as_str().unwrap().contains(&reason));
}

/// The result of the host is the record of a claim that names its command. It is
/// none for another command, and none for the files from before a later edit.
#[tokio::test]
async fn a_claim_without_an_id_rests_on_the_result_of_the_same_command() {
    for (named, later, proven) in [
        (TEST, false, true),
        ("npm run test", false, true),
        (CHECK, false, false),
        ("", false, false),
        (TEST, true, false),
    ] {
        let Some(scene) = allowed(PASSES) else {
            return;
        };
        let claims = async |r: &Reviewer<'_>| {
            if later {
                r.scene.save("cart.js", "three");
            }
            let mut claim = report("PASS", "passed", "command", "");
            claim["checks"][0]["recheckCommand"] = json!(named);
            claim
        };
        let mut round = scene.reported(claims).await;
        assert_eq!(round.passed(), proven, "{named} {later} {}", round.step);
        if proven {
            assert_eq!(result(&scene.proof()), ("verified", "none"));
            assert_eq!(notes(&scene.proof()), "[]", "{}", scene.proof());
        } else if !later {
            assert!(round.goes_on, "{}", round.step);
            round = scene.reported(claims).await;
            assert!(!round.passed(), "{named} {}", round.step);
            let told = scene.proof()["open"].to_string();
            assert!(told.contains("실행 기록이 없습니다"), "{told}");
        }
    }
}

/// Nobody was there to allow tests, so the card says who can start them.
#[tokio::test]
async fn work_that_started_by_itself_says_why_no_test_ran() {
    for started in ["followupId", "automationId"] {
        let Some(scene) = allowed(MARKS) else {
            return;
        };
        scene.change(|room| {
            room["nativeRun"][started] = json!("job");
            room["nativeRun"]["nativeAccess"]["allowTestShell"] = json!(false);
            room["nativeClassicAccess"]["allowTestShell"] = json!(false);
        });
        assert!(scene.review(async |_| None).await.passed());
        assert_eq!(scene.runs(), 0);
        let proof = scene.proof();
        assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
        let told = "자동으로 시작한 작업이라 테스트를 실행하지 않았습니다. 이 세션에서 직접 요청하면 테스트를 실행할 수 있습니다.";
        assert_eq!(proof["open"][0]["command"], TEST, "{proof}");
        assert_eq!(proof["open"][0]["evidence"], told, "{proof}");
        assert!(scene.told().ends_with(told), "{proof}");
    }
}

/// npm is there, and the package that the script starts is not.
#[tokio::test]
async fn a_package_that_is_not_installed_is_named_once() {
    let Some(scene) = allowed(PASSES) else {
        return;
    };
    scene.save("package.json", r#"{"scripts":{"test":"shop-tool-x"}}"#);
    assert!(scene.review(async |_| None).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    let told = "shop-tool-x 프로그램을 찾을 수 없습니다. 프로젝트에 설치되어 있는지 확인해 주세요.";
    assert_eq!(proof["open"][0]["evidence"], told, "{proof}");
    assert_eq!(notes(&proof), "[]");

    // The same for the command from the settings, whoever tells about it.
    let scene = allowed(PASSES).unwrap();
    scene.save(
        "package.json",
        r#"{"scripts":{"test":"node --test cart.test.mjs","check":"shop-tool-x"}}"#,
    );
    scene.change(|room| room["nativeRun"]["verifyCommand"] = json!("npm run check"));
    let stored = scene.check().await.unwrap().unwrap();
    assert_eq!(stored["detail"], told, "{stored}");
    scene.change(|room| {
        room["nativeRun"]["verification"] = stored.clone();
        workflow::prove_project_check(&mut room["nativeRun"]);
    });
    let alone = scene.proof();
    scene.reported(async |_| not_run()).await;
    for proof in [alone, scene.proof()] {
        let shown = format!("{}{}", proof["open"], proof["notes"]);
        assert_eq!(shown.matches(told).count(), 1, "{proof}");
        assert_eq!(shown.matches("찾을 수 없습니다").count(), 1, "{proof}");
    }
}

/// The field for the folder is empty for the project itself. Agents also write
/// a dot or the path, or they name a folder where the host runs nothing.
#[tokio::test]
async fn a_check_left_out_is_asked_for_whatever_its_folder_is_called() {
    for (folder, known) in [
        ("", true),
        (".", true),
        ("./", true),
        ("the path", true),
        ("packages/web", false),
        ("/", false),
    ] {
        let Some(scene) = Scene::with_tests(PASSES) else {
            return;
        };
        let cwd = match folder {
            "the path" => scene.project.to_str().unwrap(),
            _ => folder,
        };
        let left_out = async |_: &Reviewer<'_>| {
            let mut report = report("BLOCKED", "not_run", "command", "");
            report["checks"][0]["recheckCommand"] = json!(CHECK);
            report["checks"][0]["recheckCwd"] = json!(cwd);
            report
        };
        let round = scene.reported(left_out).await;
        assert!(round.goes_on, "{folder}: {}", round.step);
        let question = round.step["reportQuestion"]["problems"].to_string();
        assert_eq!(!question.contains("recheckCwd"), known, "{question}");
        let round = scene.review(async |r| r.tests().await).await;
        assert!(round.passed(), "{folder}: {}", round.step);
    }
}

#[tokio::test]
async fn a_folder_where_the_host_runs_nothing_is_no_missing_permission() {
    let Some(scene) = Scene::with_tests(PASSES) else {
        return;
    };
    for goes_on in [true, false] {
        let insists = async |_: &Reviewer<'_>| {
            let mut report = report("BLOCKED", "not_run", "command", "");
            report["checks"][0]["recheckCommand"] = json!(CHECK);
            report["checks"][0]["recheckCwd"] = json!("packages/web");
            report
        };
        let round = scene.reported(insists).await;
        assert_eq!(round.goes_on, goes_on, "{}", round.step);
        assert_eq!(round.passed(), !goes_on, "{}", round.step);
    }
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"));
    assert!(notes(&proof).contains(CHECK), "{proof}");
}
