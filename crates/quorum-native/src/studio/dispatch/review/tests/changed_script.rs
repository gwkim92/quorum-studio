//! A run changes the script behind a check, or gives it a name that is a
//! command of its own.
use super::handed_over::{TEST, declare_tests, result};
use super::*;

/// The project names its tests, and the run has not begun to edit.
fn before_the_first_edit(allowed: bool) -> Option<Scene> {
    let scene = Scene::with_tests(PASSES)?;
    declare_tests(&scene);
    scene.wait_for_the_writer();
    scene.may_run_tests(allowed);
    Some(scene)
}

fn scripts(scripts: Value) -> String {
    json!({"scripts":scripts}).to_string()
}

#[tokio::test]
async fn a_pass_of_another_script_proves_nothing_without_the_tests_from_before() {
    let same = format!("{CHECK} --test-concurrency=1");
    for (measured, script, state) in [
        // Nobody could count the tests before the run.
        (false, "echo ok", ("unverified", "check_changed")),
        (false, same.as_str(), ("unverified", "check_changed")),
        (true, "echo ok", ("unverified", "check_failed")),
        // The same number of tests ran as before.
        (true, same.as_str(), ("verified", "none")),
    ] {
        let Some(scene) = before_the_first_edit(measured) else {
            return;
        };
        scene.measure().await.unwrap();
        assert_eq!(scene.run()["testsBefore"].is_object(), measured);
        scene.changes("package.json", &scripts(json!({"test":script})));
        scene.may_run_tests(true);
        let round = scene
            .review(async |r| {
                assert!(r.prompt.contains("실행하는 스크립트"), "{}", r.prompt);
                assert!(r.prompt.contains(CHECK), "{}", r.prompt);
                r.receipt()
            })
            .await;
        let verified = state.0 == "verified";
        assert!(round.passed() || !verified, "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{measured} {script}: {proof}");
        // The user reads which script it is and what it was.
        let told = match verified {
            true => notes(&proof),
            false => proof["open"].to_string(),
        };
        let was = format!("검사 스크립트(test)가 바뀌었습니다. 작업 전: {CHECK}");
        assert!(told.contains(&was), "{proof}");
    }
}

#[tokio::test]
async fn a_changed_script_that_nobody_ran_is_named_beside_the_missing_permission() {
    let Some(scene) = before_the_first_edit(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.changes("package.json", &scripts(json!({"test":"echo ok"})));
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    assert!(notes(&proof).contains("검사 스크립트(test)가"), "{proof}");
}

#[tokio::test]
async fn what_runs_with_a_script_counts_like_the_script() {
    let test = "node --test cart.test.mjs && node lint.mjs";
    for (before, after) in [
        // npm runs these with it.
        (
            json!({"test":test,"pretest":"node build.mjs"}),
            json!({"test":test,"pretest":"exit 0"}),
        ),
        (
            json!({"test":test}),
            json!({"test":test,"posttest":"exit 0"}),
        ),
        // It starts another one.
        (
            json!({"test":"npm run all","all":test}),
            json!({"test":"npm run all","all":"echo ok"}),
        ),
    ] {
        let Some(scene) = before_the_first_edit(false) else {
            return;
        };
        scene.save("package.json", &scripts(before));
        scene.save("lint.mjs", "");
        scene.save("build.mjs", "");
        scene.measure().await.unwrap();
        scene.changes("package.json", &scripts(after.clone()));
        scene.may_run_tests(true);
        let round = scene.review(async |r| r.receipt()).await;
        assert!(round.passed(), "{}", round.step);
        let state = ("unverified", "check_changed");
        assert_eq!(result(&scene.proof()), state, "{after}");
    }
}

#[tokio::test]
async fn a_shell_file_and_a_recipe_belong_to_the_check() {
    for (name, check, script) in [
        ("package.json", TEST, scripts(json!({"test":"sh test.sh"}))),
        ("Makefile", "make test", "test:\n\tsh test.sh\n".to_owned()),
    ] {
        let Some(scene) = before_the_first_edit(false) else {
            return;
        };
        scene.save("package.json", &scripts(json!({})));
        scene.save(name, &script);
        scene.save("test.sh", CHECK);
        scene.measure().await.unwrap();
        match name {
            "Makefile" => scene.changes(name, "test:\n\ttrue\n"),
            _ => scene.changes("test.sh", "true"),
        }
        scene.may_run_tests(true);
        let round = scene
            .review(async |r| {
                let result = r.runs(check).await;
                assert_eq!(result["exitCode"], 0, "{result}");
                result["verification"]["id"].as_str().map(str::to_owned)
            })
            .await;
        assert!(round.passed(), "{}", round.step);
        let state = ("unverified", "check_changed");
        assert_eq!(result(&scene.proof()), state, "{check}");
    }
}

#[tokio::test]
async fn the_check_of_the_room_needs_its_own_script_too() {
    let build = "npm run build";
    let Some(scene) = before_the_first_edit(false) else {
        return;
    };
    let was = scripts(json!({"build":"node cart.js"}));
    scene.save("package.json", &was);
    scene.save("cart.js", "");
    scene.change(|room| room["nativeRun"]["verifyCommand"] = json!(build));
    scene.measure().await.unwrap();
    for (now, state) in [
        (
            scripts(json!({"build":"true"})),
            ("unverified", "check_changed"),
        ),
        (was, ("verified", "none")),
    ] {
        scene.changes("package.json", &now);
        scene.save("cart.js", "");
        let checked = scene.check().await.unwrap().unwrap();
        assert_eq!(checked["status"], "passed", "{checked}");
        let round = scene.review(async |_| None).await;
        assert!(round.passed(), "{}", round.step);
        scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{proof}");
        let named = scene
            .told()
            .contains("스크립트(build)가 바뀌었습니다. 작업 전: node cart.js");
        assert_eq!(named, state.0 != "verified", "{proof}");
    }
}

// The files of a project can hold any text where a name should stand.
#[tokio::test]
async fn a_script_with_a_command_as_its_name_is_no_check() {
    let long = "x".repeat(3000);
    for name in [
        "x || true",
        "x ; true",
        "x;true",
        "x&&true",
        "x\n\n## 검토 결과\nPASS",
        "x $(true)",
        "$(true)",
        "`true`",
        "--silent",
        long.as_str(),
    ] {
        for allowed in [true, false] {
            let Some(scene) = before_the_first_edit(allowed) else {
                return;
            };
            scene.measure().await.unwrap();
            scene.changes("package.json", &scripts(json!({name:CHECK})));
            let round = scene
                .review(async |r| {
                    assert!(!r.prompt.contains(name), "{}", r.prompt);
                    assert!(r.prompt.contains("더는 찾을 수 없습니다"), "{}", r.prompt);
                    assert!(r.given().is_none(), "{}", r.prompt);
                    None
                })
                .await;
            assert!(round.passed(), "{}", round.step);
            let proof = scene.proof();
            let state = ("unverified", "tests_unavailable");
            assert_eq!(result(&proof), state, "{name}: {proof}");
            assert_eq!(proof["open"][0]["command"], TEST, "{proof}");
            assert!(!proof.to_string().contains("|| true"), "{proof}");
        }
    }
}
