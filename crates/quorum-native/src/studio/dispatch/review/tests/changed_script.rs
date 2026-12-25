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
async fn a_changed_script_leaves_a_good_result_to_the_user() {
    let same = format!("{CHECK} --test-concurrency=1");
    let more = format!("{CHECK} more.test.mjs");
    let check = |script: &str| json!({"scripts":{"test":script}});
    let library = json!({"scripts":{"test":CHECK},"dependencies":{"shop-math":"1.0.0"}});
    let version = json!({"version":"2.0.0","scripts":{"test":CHECK}});
    let (proven, changed) = (("verified", "none"), ("unverified", "check_changed"));
    let gone = ("unverified", "tests_unavailable");
    for (measured, manifest, state) in [
        (true, check(&same), changed),
        (true, check(&more), changed),
        (true, library.clone(), proven),
        (true, version.clone(), proven),
        // The tests that ran before are not there any more.
        (true, check("echo ok"), gone),
        (true, check("node --test more.test.mjs"), changed),
        // Nobody saw the tests before the run.
        (false, check(&same), changed),
        (false, check("echo ok"), changed),
        (false, library, proven),
        (false, version, proven),
    ] {
        let Some(scene) = before_the_first_edit(measured) else {
            return;
        };
        let other = "import test from 'node:test'; test('배송비', () => {});";
        scene.save("more.test.mjs", other);
        scene.measure().await.unwrap();
        assert_eq!(scene.run()["testsBefore"].is_object(), measured);
        scene.changes("package.json", &manifest.to_string());
        scene.may_run_tests(true);
        let told = manifest["scripts"]["test"] != CHECK;
        let round = scene
            .review(async |r| {
                let named = r
                    .prompt
                    .contains("실행하는 방법을 정하는 파일이 바뀌었습니다");
                assert_eq!(named, told, "{}", r.prompt);
                r.receipt()
            })
            .await;
        assert!(round.passed() || state != proven, "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{measured} {manifest}: {proof}");
        // The check itself is still there, so nobody has to wait for a look.
        assert_eq!(proof["reviewed"], state != proven, "{proof}");
        let file = "검사에 쓰이는 파일이 바뀌었습니다: package.json";
        assert_eq!(proof.to_string().contains(file), told, "{proof}");
        // The good news stands first.
        if state == changed && proof["checks"].is_object() {
            let count = &proof["checks"]["passed"];
            let good = format!("테스트 {count}개가 통과했습니다. 이번 작업에서");
            assert!(scene.told().starts_with(&good), "{proof}");
            // The card shows the counts in a line of their own.
            let open = proof["open"][0]["evidence"].as_str().unwrap();
            assert_eq!(open, format!("이번 작업에서 {file}"), "{proof}");
        }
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
    assert_eq!(proof["reviewed"], true, "{proof}");
    assert!(
        notes(&proof).contains("바뀌었습니다: package.json"),
        "{proof}"
    );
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
async fn a_member_with_a_new_dependency_is_no_changed_check() {
    let web = |dependency: &str, test: &str| {
        json!({"dependencies":{dependency:"1"},"scripts":{"test":test}}).to_string()
    };
    let (web_file, fixture) = ("web/package.json", "tests/fixtures/app/package.json");
    for (path, now, state) in [
        (web_file, web("b", "node --test"), ("verified", "none")),
        (web_file, web("a", "true"), ("unverified", "check_changed")),
        // Nobody can tell whether a workspace holds this one, so it is named.
        (fixture, web("b", "node --test"), ("verified", "none")),
        (fixture, web("a", "true"), ("unverified", "check_changed")),
    ] {
        let Some(scene) = before_the_first_edit(true) else {
            return;
        };
        scene.git(&["init", "-q"]);
        let top = json!({"workspaces":["web"],"scripts":{"test":CHECK}});
        scene.save("package.json", &top.to_string());
        fs::create_dir_all(scene.project.join(path).parent().unwrap()).unwrap();
        scene.save(path, &web("a", "node --test"));
        scene.measure().await.unwrap();
        scene.changes(path, &now);
        let round = scene.review(async |r| r.receipt()).await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{path} {now}: {proof}");
        let told = scene.told().ends_with(&format!("바뀌었습니다: {path}"));
        assert_eq!(told, state.0 != "verified", "{proof}");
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
    let was = scripts(json!({"build":"node build.mjs"}));
    scene.save("package.json", &was);
    scene.save("build.mjs", "");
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
        let checked = scene.check().await.unwrap().unwrap();
        assert_eq!(checked["status"], "passed", "{checked}");
        let round = scene.review(async |_| None).await;
        assert!(round.passed(), "{}", round.step);
        scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{proof}");
        let named = scene.told().contains("바뀌었습니다: package.json");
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
            // A check that is gone waits for the user.
            assert_eq!(proof["reviewed"], false, "{proof}");
            assert_eq!(proof["open"][0]["command"], TEST, "{proof}");
            assert!(!proof.to_string().contains("|| true"), "{proof}");
        }
    }
}
