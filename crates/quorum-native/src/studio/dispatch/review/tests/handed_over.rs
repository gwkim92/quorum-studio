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
async fn a_red_check_of_unknown_age_is_no_failure_of_the_run() {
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
    assert_eq!(result(&proof), ("unverified", "check_failed"));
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
    // It proves no check either.
    let round = scene.review(async |r| r.receipt()).await;
    assert!(!round.passed(), "{}", round.step);
    let scene = allowed(&skips).unwrap();
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.proof()["checks"]["skipped"], 1);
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
    assert!(notes(&scene.proof()).contains("npm test"));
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

    // A pass by reading stands, and the user knows what nobody ran.
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"));
    let note = "프로젝트 테스트(npm test) 결과를 확인하지 못했습니다. 테스트·빌드 실행을 허용하면 확인할 수 있습니다.";
    assert_eq!(proof["notes"], json!([note]));
    assert_eq!(scene.runs(), 0);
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
    let reason = format!("실행에 필요한 프로그램을 찾을 수 없습니다: {program}");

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
    assert!(notes(&scene.proof()).contains(&reason));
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
    }
    assert_eq!(result(&scene.proof()), ("unverified", "report_incomplete"));
}
