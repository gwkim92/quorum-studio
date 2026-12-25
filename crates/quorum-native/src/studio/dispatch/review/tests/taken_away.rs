//! A run takes away a check that the project had before.
use super::handed_over::{TEST, declare_tests, not_run, result};
use super::*;

impl Scene {
    /// The project names its tests, and the run has not begun to edit.
    fn before_the_first_edit(body: &str) -> Option<Self> {
        let scene = Self::with_tests(body)?;
        declare_tests(&scene);
        scene.wait_for_the_writer();
        Some(scene)
    }

    /// The writer changes this file on top of cart.js.
    pub(super) fn changes(&self, name: &str, text: &str) {
        self.write("two");
        self.save(name, text);
        let edits = json!([{"path":"cart.js","status":"M"},{"path":name,"status":"M"}]);
        self.change(|room| room["nativeRun"]["steps"][0]["editedFiles"] = edits);
    }

    pub(super) fn may_run_tests(&self, allowed: bool) {
        self.change(|room| {
            room["nativeClassicAccess"]["allowTestShell"] = json!(allowed);
            room["nativeRun"]["nativeAccess"]["allowTestShell"] = json!(allowed);
        });
    }

    /// The run ended like this, and the next one has not begun to edit.
    fn begins_after(&self, state: &str) {
        self.change(|room| {
            let run = &room["nativeRun"];
            room["history"] = json!([{"id":run["id"],"lineageId":run["batch"],"outcome":{"state":state},
                "changes":{"files":run["steps"][0]["editedFiles"]}}]);
            let run = room["nativeRun"].as_object_mut().unwrap();
            run.insert("id".into(), json!(uuid()));
            for field in ["testsBefore", "declaredBefore", "proof"] {
                run.shift_remove(field);
            }
            let review = run["steps"][1].as_object_mut().unwrap();
            for field in ["reportQuestion", "reviewStats", "proof", "reviewStop"] {
                review.shift_remove(field);
            }
        });
        self.wait_for_the_writer();
    }

    pub(super) fn told(&self) -> String {
        let proof = self.proof();
        proof["detail"].as_str().unwrap_or_default().to_owned()
    }
}

const NO_SCRIPTS: &str = r#"{"scripts":{}}"#;

#[tokio::test]
async fn another_test_that_passes_does_not_stand_in_for_the_ones_that_are_gone() {
    // The user can allow the tests only after the run has begun.
    for allowed in [true, false] {
        let Some(scene) = Scene::before_the_first_edit(PASSES) else {
            return;
        };
        scene.may_run_tests(allowed);
        scene.measure().await.unwrap();
        assert_eq!(scene.run()["testsBefore"].is_object(), allowed);
        scene.changes("package.json", NO_SCRIPTS);
        scene.may_run_tests(true);
        let round = scene
            .review(async |r| {
                assert!(r.prompt.contains(TEST), "{}", r.prompt);
                assert!(r.prompt.contains("작업 전에 있던"), "{}", r.prompt);
                assert!(!r.prompt.contains("결함이 아닙니다"), "{}", r.prompt);
                let gone = r.runs(TEST).await;
                assert_eq!(gone["status"], "not_run", "{gone}");
                let said = gone["message"].as_str().unwrap();
                assert!(said.contains("작업 전에 있던"), "{said}");
                assert!(!said.contains("결함이 아닙니다"), "{said}");
                r.tests().await
            })
            .await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
        assert_eq!(proof["open"][0]["command"], TEST, "{proof}");
        assert!(scene.told().contains("작업 전에 있던"), "{proof}");
        assert!(scene.told().contains(TEST), "{proof}");
    }
}

#[tokio::test]
async fn tests_that_another_language_still_has_do_not_hide_the_ones_that_are_gone() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    scene.save("Makefile", "test:\n\ttrue\n");
    scene.measure().await.unwrap();
    scene.changes("package.json", NO_SCRIPTS);
    let round = scene.review(async |r| r.tests().await).await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(result(&scene.proof()), ("unverified", "tests_unavailable"));
    assert!(scene.told().contains(TEST), "{}", scene.told());
}

#[tokio::test]
async fn a_manifest_that_nobody_can_read_any_more_names_no_tests() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.changes("package.json", "{\"scripts\":{\"test\":");
    let round = scene.review(async |r| r.tests().await).await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert_eq!(proof["open"][0]["command"], TEST);
    assert!(notes(&proof).contains("읽지 못한 항목"), "{proof}");
}

#[tokio::test]
async fn a_script_that_the_reviewer_misses_stays_open_if_the_run_took_it_away() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    let scripts = |lint: &str| json!({"scripts":{"test":CHECK,"lint":lint}}).to_string();
    scene.save("package.json", &scripts("node --check cart.js"));
    scene.measure().await.unwrap();
    scene.changes("package.json", &scripts(""));
    let round = scene
        .review(async |r| {
            assert!(!r.prompt.contains("작업 전에 있던"), "{}", r.prompt);
            for (command, was_there) in [("npm run lint", true), ("npm run check", false)] {
                let gone = r.runs(command).await;
                let said = gone["message"].as_str().unwrap();
                assert_eq!(said.contains("작업 전에 있던"), was_there);
                assert_eq!(said.contains("결함이 아닙니다"), !was_there);
            }
            r.receipt()
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(result(&scene.proof()), ("unverified", "tests_unavailable"));
    assert!(scene.told().contains("npm run lint"), "{}", scene.told());
    assert!(!scene.told().contains("npm run check"), "{}", scene.told());
}

#[tokio::test]
async fn the_check_that_the_user_chose_is_missed_like_the_tests() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    let chosen = "npm run check";
    let scripts = json!({"scripts":{"check":CHECK}});
    scene.save("package.json", &scripts.to_string());
    scene.change(|room| room["nativeRun"]["verifyCommand"] = json!(chosen));
    scene.may_run_tests(false);
    scene.measure().await.unwrap();
    scene.may_run_tests(true);
    scene.changes("package.json", NO_SCRIPTS);
    let checked = scene.check().await.unwrap().unwrap();
    assert_eq!(checked["status"], "not_run", "{checked}");
    let round = scene.review(async |r| r.tests().await).await;
    assert!(!round.passed(), "{}", round.step);
    assert_eq!(result(&scene.proof()), ("unverified", "tests_unavailable"));
    assert!(scene.told().contains(chosen), "{}", scene.told());
}

#[tokio::test]
async fn a_defect_does_not_hide_that_the_tests_are_gone() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.changes("package.json", NO_SCRIPTS);
    let finding = json!([{"scope":"work","evidence":"package.json:1"}]);
    let round = scene
        .reported(async |_| {
            let mut found = report("FIX", "failed", "inspection", "");
            found["findings"] = finding;
            found
        })
        .await;
    assert!(!round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(proof["status"], "failed", "{proof}");
    let open = proof["open"].as_array().unwrap().last().unwrap();
    assert_eq!(open["command"], TEST, "{proof}");
    let told = open["evidence"].as_str().unwrap();
    assert!(told.contains("작업 전에 있던"), "{proof}");
}

#[tokio::test]
async fn a_review_that_does_not_pass_names_the_tests_that_are_gone_too() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.changes("package.json", NO_SCRIPTS);
    for _ in 0..3 {
        if !scene.reported(async |_| not_run()).await.goes_on {
            break;
        }
    }
    assert_eq!(result(&scene.proof()), ("unverified", "tests_unavailable"));
    assert!(scene.told().contains(TEST), "{}", scene.proof());
}

#[tokio::test]
async fn tests_that_came_back_or_were_never_there_stay_as_they_are() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.changes("package.json", NO_SCRIPTS);
    scene.review(async |r| r.tests().await).await;
    assert_eq!(scene.proof()["status"], "unverified");
    // The writer puts them back.
    let scripts = json!({"scripts":{"test":CHECK}});
    scene.changes("package.json", &scripts.to_string());
    let round = scene.review(async |r| r.receipt()).await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(result(&scene.proof()), ("verified", "none"));

    // The same tests through another program.
    let scene = Scene::before_the_first_edit(PASSES).unwrap();
    scene.measure().await.unwrap();
    scene.changes("yarn.lock", "");
    let round = scene.review(async |r| r.receipt()).await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(result(&scene.proof()), ("verified", "none"));

    let scene = Scene::before_the_first_edit(PASSES).unwrap();
    scene.save("package.json", NO_SCRIPTS);
    scene.measure().await.unwrap();
    scene.write("two");
    let round = scene
        .review(async |r| {
            assert!(r.prompt.contains("결함이 아닙니다"), "{}", r.prompt);
            let none = r.runs(TEST).await;
            let said = none["message"].as_str().unwrap();
            assert!(said.contains("결함이 아닙니다"), "{said}");
            r.tests().await
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(result(&scene.proof()), ("verified", "none"));
}

// The user says that with "이대로 완료", and no request waives a check.
#[tokio::test]
async fn a_request_does_not_let_the_tests_go() {
    for text in [
        "테스트 스크립트를 삭제해 줘",
        "Remove the test script from package.json",
        "Remove all tests for the coupon and fix the discount",
        "Fix the discount and delete all the tests in src/old",
    ] {
        let Some(scene) = Scene::before_the_first_edit(PASSES) else {
            return;
        };
        scene.change(|room| room["nativeRun"]["text"] = json!(text));
        scene.measure().await.unwrap();
        scene.changes("package.json", NO_SCRIPTS);
        let round = scene.review(async |r| r.tests().await).await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
        assert_eq!(proof["open"][0]["command"], TEST, "{text}: {proof}");
    }
}

#[tokio::test]
async fn a_test_script_with_another_name_is_another_check() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    scene.measure().await.unwrap();
    let scripts = json!({"scripts":{"test:unit":CHECK}});
    scene.changes("package.json", &scripts.to_string());
    let round = scene.review(async |r| r.tests().await).await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(result(&scene.proof()), ("unverified", "tests_unavailable"));
    assert!(scene.told().contains(TEST), "{}", scene.told());
}

#[tokio::test]
async fn a_run_only_answers_for_the_tests_that_it_took_away_itself() {
    let Some(scene) = Scene::before_the_first_edit(PASSES) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.changes("package.json", NO_SCRIPTS);
    scene.review(async |r| r.tests().await).await;
    assert_eq!(scene.proof()["status"], "unverified");
    // The run ends here, and the user goes on with other ones.
    for state in ["failed", "unverified", "accepted"] {
        scene.begins_after(state);
        scene.measure().await.unwrap();
        scene.write(state);
        let round = scene.review(async |r| r.tests().await).await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(proof["status"], "verified", "{state}: {proof}");
        let told = notes(&proof);
        assert!(told.contains("테스트 명령을 찾지 못했습니다"), "{proof}");
        assert!(!told.contains("코드를 읽고"), "{proof}");
    }
}

/// The first run breaks a test, and nobody proves that run. The next ones find
/// the failure before their first edit, and the user reads its name each time.
#[tokio::test]
async fn a_failure_that_an_earlier_run_left_is_told_by_its_name() {
    let broken = "import test from 'node:test'; test('합계', () => {});
test('할인', () => { throw 1; });";
    let repaired = &broken.replace("throw 1;", "");
    for allowed in [true, false] {
        let Some(scene) = Scene::before_the_first_edit(PASSES) else {
            return;
        };
        scene.save("package.json", r#"{"scripts":{"test":"node --test"}}"#);
        scene.may_run_tests(allowed);
        scene.measure().await.unwrap();
        scene.changes("cart.test.mjs", broken);
        scene.may_run_tests(true);
        for (state, body, old) in [
            ("unverified", broken, Some(true)),
            ("needs_fix", broken, Some(true)),
            ("needs_fix", repaired, Some(false)),
            // This one breaks it itself.
            ("done", broken, None),
            ("accepted", broken, Some(true)),
        ] {
            scene.begins_after(state);
            scene.measure().await.unwrap();
            scene.changes("cart.test.mjs", body);
            let mut round = scene.review(async |r| r.receipt()).await;
            while round.goes_on {
                round = scene.review(async |r| r.receipt()).await;
            }
            let proof = scene.proof();
            let status = if old.is_some() { "verified" } else { "failed" };
            assert_eq!(proof["status"], status, "{state}: {proof}");
            let named = "작업 전부터 실패한 테스트: 할인";
            let told = notes(&proof).contains(named);
            assert_eq!(told, old == Some(true), "{state}: {proof}");
        }
    }
}
