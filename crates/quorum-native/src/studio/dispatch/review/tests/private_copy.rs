//! A run that edits while another one edits works in a private copy. Files that
//! Git ignores are missing there.
use super::handed_over::{TEST, declare_tests, not_run, result};
use super::*;

const COPY: &str = "Git에 올리지 않는 파일이 작업 사본에 없어서일 수 있습니다.";

// The setting stands in a file that Git ignores.
pub(super) const NEEDS_ENV: &str = "import test from 'node:test'; import fs from 'node:fs';
test('합계', () => {});
test('설정', () => { fs.readFileSync(new URL('.env', import.meta.url)); });
";

impl Scene {
    /// The run goes on in a folder of its own.
    fn works_in_a_copy(&mut self) {
        let data = self.app.lock().unwrap().file.parent().unwrap().to_owned();
        let copy = data.join("worktrees/copy");
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::rename(&self.project, &copy).unwrap();
        fs::create_dir(&self.project).unwrap();
        self.change(|room| {
            let run = &mut room["nativeRun"];
            run["isolated"] = json!(true);
            run["worktree"] = json!({"path":copy});
            if run["nativeAccess"].is_object() {
                run["nativeAccess"]["isolated"] = json!(true);
            }
        });
        self.project = copy;
    }
}

pub(super) fn scripts(scene: &Scene, scripts: &Value) {
    scene.save("package.json", &json!({"scripts":scripts}).to_string());
}

/// An attempt in a private copy leaves no list of what it edited. Only the files
/// from before it can tell.
#[tokio::test]
async fn a_copy_is_measured_again_only_if_nobody_edited_it() {
    for (stopped, saved, runs) in [(true, false, 2), (true, true, 1), (false, false, 0)] {
        let Some(mut scene) = Scene::mixed(false) else {
            return;
        };
        scene.works_in_a_copy();
        match stopped {
            true => scene.is_stopped_while_it_is_measured().await,
            false => scene.change(|room| room["nativeRun"]["retry"] = json!(true)),
        }
        if saved {
            scene.save("cart.js", "two");
        }
        scene.measure().await.unwrap();
        assert_eq!(scene.runs(), runs);
        assert_eq!(scene.run()["testsBefore"].is_object(), runs == 2);
    }
}

/// The user can stop the run before the check has begun, for example while the
/// work is planned. No attempt to edit has started then.
#[tokio::test]
async fn a_copy_is_measured_when_a_run_goes_on_that_never_began_to_edit() {
    for (began, runs) in [(false, 1), (true, 0)] {
        let Some(mut scene) = Scene::mixed(false) else {
            return;
        };
        scene.works_in_a_copy();
        scene.change(|room| workflow::record_edits(&mut room["nativeRun"]));
        if began {
            let run = scene.run();
            scene.attempt(&run, 0).watch_source().await.unwrap();
        }
        scene.change(|room| room["nativeRun"]["retry"] = json!(true));
        scene.measure().await.unwrap();
        assert_eq!(scene.runs(), runs, "began {began}");
        assert_eq!(scene.run()["testsBefore"].is_object(), !began);
    }
}

/// A run in a private copy, or in the project itself, that is about to edit.
pub(super) async fn begins(copy: bool, tests: &str, script: &str) -> Option<Scene> {
    let mut scene = Scene::with_tests(tests)?;
    if copy {
        scene.works_in_a_copy();
    }
    declare_tests(&scene);
    scripts(&scene, &json!({"test":script}));
    scene.wait_for_the_writer();
    scene.measure().await.unwrap();
    assert!(scene.run()["testsBefore"].is_object());
    Some(scene)
}

/// Everything that the card says.
pub(super) fn card(proof: &Value) -> String {
    format!("{} {} {}", proof["detail"], proof["open"], proof["notes"])
}

/// Also another command of the reviewer, and one that does not even start.
#[tokio::test]
async fn a_red_check_in_a_copy_that_was_never_green_holds_nothing_up() {
    for command in [None, Some(TEST), Some(CHECK), Some("npm run test:unit")] {
        for (cites, exit) in [(false, 1), (true, 1), (true, 127)] {
            let script = format!("exit {exit}");
            let Some(scene) = begins(true, FAILS, &script).await else {
                return;
            };
            scripts(&scene, &json!({"test":script,"test:unit":script}));
            scene.write("two");
            let round = scene
                .review(async |r| {
                    let id = match command {
                        None => r.receipt(),
                        Some(command) => {
                            let ran = r.runs(command).await;
                            let told = ran["verification"]["beforeTheRun"].to_string();
                            assert!(told.contains("결함이 아닙니다"), "{command} {ran}");
                            ran["verification"]["id"].as_str().map(str::to_owned)
                        }
                    };
                    id.filter(|_| cites)
                })
                .await;
            let case = format!("{command:?} {cites} {exit}");
            assert!(round.passed(), "{case} {}", round.step);
            let proof = scene.proof();
            assert_eq!(result(&proof).1, "tests_unavailable", "{case} {proof}");
            assert_eq!(proof["reviewed"], true, "{case} {proof}");
            assert_eq!(
                proof["open"].as_array().map(Vec::len),
                Some(1),
                "{case} {proof}"
            );
            assert!(card(&proof).contains(COPY), "{case} {proof}");
            assert!(!card(&proof).contains("설치되어"), "{case} {proof}");
        }
    }
}

const UNIT: &str = "npm run test:unit";

/// A copy in which npm test fails as before, by the name of the test, beside
/// another command of the project.
async fn beside_an_old_failure(unit: &str) -> Option<Scene> {
    let scene = begins(true, NEEDS_ENV, CHECK).await?;
    scripts(&scene, &json!({"test":CHECK,"test:unit":unit}));
    scene.write("two");
    Some(scene)
}

async fn runs_unit(r: &Reviewer<'_>) -> Option<String> {
    let id = r.runs(UNIT).await["verification"]["id"].clone();
    id.as_str().map(str::to_owned)
}

/// The reviewer calls everything passed, and the project's own check has only
/// an old failure. That does not make this command a pass.
#[tokio::test]
async fn a_red_command_that_nobody_can_compare_keeps_the_run_from_done() {
    let told = format!(
        "{UNIT}는 통과하지 못했습니다. npm test는 파일을 고치기 전에도 작업 사본에서 통과하지 못했습니다. {COPY}"
    );
    for cites in [false, true] {
        let Some(scene) = beside_an_old_failure("exit 1").await else {
            return;
        };
        let look = async |r: &Reviewer<'_>| runs_unit(r).await.filter(|_| cites);
        assert!(scene.review(look).await.passed());
        let says_so = |proof: &Value| {
            assert_eq!(result(proof), ("unverified", "tests_unavailable"));
            assert_eq!(proof["reviewed"], true, "{proof}");
            let open = proof["open"].as_array().unwrap();
            assert_eq!(open.len(), 1, "{proof}");
            assert_eq!(open[0]["command"], UNIT, "{proof}");
            assert_eq!(open[0]["evidence"], told, "{proof}");
            assert!(proof["detail"].as_str().unwrap().contains(UNIT), "{proof}");
            assert_eq!(proof["checks"]["command"], TEST, "{proof}");
            for text in [
                format!("{UNIT} 통과"),
                "코드를 읽고".into(),
                "실행 기록이 없".into(),
            ] {
                assert!(!card(proof).contains(&text), "{proof}");
            }
        };
        says_so(&scene.proof());
        // Another look at it, also after a repair, does not forget the result.
        scene.write("three");
        assert!(scene.review(async |r| r.receipt()).await.passed());
        says_so(&scene.proof());
        // Another run has nothing to do with it.
        let earlier = scene.run();
        scene.change(|room| room["nativeRun"]["id"] = json!("another run"));
        assert!(scene.review(async |r| r.receipt()).await.passed());
        assert_eq!(result(&scene.proof()), ("verified", "none"));
        // Only the last result of a command counts.
        scene.change(|room| room["nativeRun"] = earlier);
        scripts(&scene, &json!({"test":CHECK,"test:unit":"exit 0"}));
        assert!(scene.review(runs_unit).await.passed());
        let proof = scene.proof();
        assert_eq!(result(&proof), ("verified", "none"), "{proof}");
        assert!(!card(&proof).contains(UNIT), "{proof}");
    }
}

/// Two of them, and the project's own check is the one without a result.
#[tokio::test]
async fn the_card_names_every_red_command() {
    let Some(scene) = begins(true, FAILS, "exit 1").await else {
        return;
    };
    scripts(&scene, &json!({"test":"exit 1","test:unit":"exit 1"}));
    scene.write("two");
    assert!(scene.review(runs_unit).await.passed());
    let proof = scene.proof();
    assert_eq!(proof["open"][0]["command"], TEST, "{proof}");
    let note = format!("결과를 확인하지 못한 프로젝트 검사: {UNIT}");
    assert_eq!(proof["notes"], json!([note]), "{proof}");
}

/// The project declares one more check, and nobody has run that.
#[tokio::test]
async fn a_red_command_comes_before_a_check_that_nobody_ran() {
    let Some(scene) = beside_an_old_failure("exit 1").await else {
        return;
    };
    scene.save("Makefile", "test:\n\ttrue\n");
    assert!(scene.review(runs_unit).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert_eq!(proof["open"][0]["command"], UNIT, "{proof}");
    let note = "결과를 확인하지 못한 프로젝트 검사: make test";
    assert!(notes(&proof).contains(note), "{proof}");
}

const UNCHECKED: &str = "결과를 확인하지 못한 프로젝트 검사: npm run test:unit";

/// A program that is not there is a note beside a good result.
#[tokio::test]
async fn a_missing_program_of_another_command_is_no_red_result() {
    for (unit, name) in [
        ("shop-tool-x", "shop-tool-x"),
        (".venv/bin/shop-tool-x", "필요한"),
    ] {
        let Some(scene) = beside_an_old_failure(unit).await else {
            return;
        };
        let look = async |r: &Reviewer<'_>| runs_unit(r).await.filter(|_| false);
        assert!(scene.review(look).await.passed());
        let proof = scene.proof();
        assert_eq!(result(&proof), ("verified", "none"), "{proof}");
        // Nobody may know the name of the program, but the command has one.
        assert!(notes(&proof).contains(UNCHECKED), "{proof}");
        let told = format!("{name} 프로그램을 찾을 수 없습니다. {COPY}");
        if name == unit {
            assert!(notes(&proof).contains(&told), "{proof}");
        }

        // Nobody proves anything by it.
        let round = scene.review(runs_unit).await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
        assert_eq!(proof["reviewed"], true, "{proof}");
        let open = proof["open"].as_array().unwrap();
        assert_eq!(open.len(), 1, "{proof}");
        assert_eq!(open[0]["command"], UNIT, "{proof}");
        assert_eq!(open[0]["evidence"], told, "{proof}");
        assert!(!notes(&proof).contains(UNCHECKED), "{proof}");
    }
}

/// The report names the command and leaves out its result.
#[tokio::test]
async fn a_command_that_did_not_start_is_open_if_the_report_names_it() {
    let Some(scene) = beside_an_old_failure("shop-tool-x").await else {
        return;
    };
    let names = async |r: &Reviewer<'_>| {
        runs_unit(r).await;
        let mut report = not_run();
        report["checks"][0]["recheckCommand"] = json!(UNIT);
        report
    };
    while scene.reported(names).await.goes_on {}
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    let told =
        format!("프로젝트 테스트({UNIT}) 결과를 확인하지 못했습니다. shop-tool-x 프로그램을");
    assert!(scene.told().starts_with(&told), "{proof}");
}

/// The next turn only corrects the report and does not start the command again.
#[tokio::test]
async fn a_command_that_did_not_start_keeps_its_name_after_a_correction() {
    let Some(scene) = beside_an_old_failure("shop-tool-x").await else {
        return;
    };
    let claims = async |r: &Reviewer<'_>| {
        runs_unit(r).await;
        report("PASS", "passed", "command", "")
    };
    let mut round = scene.reported(claims).await;
    while round.goes_on && round.step["reviewCorrection"].is_null() {
        round = scene.reported(claims).await;
    }
    assert!(round.goes_on, "{}", round.step);
    let tests = async |r: &Reviewer<'_>| {
        let id = r.runs(TEST).await["verification"]["id"].clone();
        id.as_str().map(str::to_owned)
    };
    assert!(scene.review(tests).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"), "{proof}");
    assert!(notes(&proof).contains(UNCHECKED), "{proof}");
}

/// The first card names it. The next attempt only reads the same change, and
/// nobody has started the command in the meantime.
#[tokio::test]
async fn a_command_that_did_not_start_keeps_its_name_in_the_next_attempt() {
    let Some(scene) = beside_an_old_failure("shop-tool-x").await else {
        return;
    };
    let open = async |r: &Reviewer<'_>| {
        runs_unit(r).await;
        let mut report = not_run();
        report["checks"][0]["recheckCommand"] = json!(TEST);
        report
    };
    while scene.reported(open).await.goes_on {}
    assert_eq!(scene.proof()["status"], "unverified");
    assert!(notes(&scene.proof()).contains(UNCHECKED));
    let mut attempt = 0;
    let mut reads = async || {
        attempt += 1;
        scene.change(|room| {
            let run = &mut room["nativeRun"];
            workflow::renew(run, json!(format!("attempt {attempt}")));
        });
        assert!(scene.review(async |r| r.receipt()).await.passed());
        scene.proof()
    };
    // It holds nothing up, in this attempt and in the one after it.
    let left = ("unverified", "check_failed");
    for _ in 0..2 {
        let proof = reads().await;
        assert_eq!(result(&proof), left, "{proof}");
        assert_eq!(proof["reviewed"], true, "{proof}");
        assert!(notes(&proof).contains(UNCHECKED), "{proof}");
    }
    let kept = scene.run();

    // An older host did not write it down, and another run has its own ones.
    let older = |run: &mut Value| {
        run["redChecks"] = json!({"runId":run["id"],"checks":{}});
    };
    let another = |run: &mut Value| run["redChecks"]["runId"] = json!("another run");
    let forgets: [&dyn Fn(&mut Value); 2] = [&older, &another];
    for forget in forgets {
        scene.change(|room| {
            room["nativeRun"] = kept.clone();
            forget(&mut room["nativeRun"]);
        });
        let proof = reads().await;
        assert_eq!(result(&proof), ("verified", "none"), "{proof}");
        assert!(!card(&proof).contains(UNIT), "{proof}");
    }

    // Its result is the last word about it.
    scene.change(|room| room["nativeRun"] = kept.clone());
    scripts(&scene, &json!({"test":CHECK,"test:unit":"exit 0"}));
    assert!(scene.review(runs_unit).await.passed());
    for proof in [scene.proof(), reads().await] {
        assert_eq!(result(&proof), left, "{proof}");
        assert!(!notes(&proof).contains(UNIT), "{proof}");
    }
}

/// The store has no value of it, and its next result is the last word all the
/// same.
#[tokio::test]
async fn a_command_with_a_value_is_kept_without_it_until_its_next_result() {
    let command = format!("{UNIT} -- --grep=pin_secret=Inv1ntedZq7kP9wLx1");
    for (script, earlier) in [("shop-tool-x", false), ("false", false), ("false", true)] {
        let Some(scene) = beside_an_old_failure(script).await else {
            return;
        };
        let open = async |r: &Reviewer<'_>| {
            r.runs(&command).await;
            let mut report = not_run();
            report["checks"][0]["recheckCommand"] = json!(TEST);
            report
        };
        while scene.reported(open).await.goes_on {}
        let kept = scene.run()["redChecks"].to_string();
        assert!(kept.contains("--grep=pin_secret=[redacted]"), "{kept}");
        assert!(!kept.contains("Inv1nted"), "{kept}");
        scene.change(|room| workflow::renew(&mut room["nativeRun"], json!("next")));
        scripts(&scene, &json!({"test":CHECK,"test:unit":"true"}));
        let runs = async |command: &str| {
            let runs = async |r: &Reviewer<'_>| {
                r.runs(command).await;
                r.receipt()
            };
            scene.review(runs).await;
            scene.run()
        };
        // With another value it is another command.
        let kept = scene.run()["redChecks"]["checks"].clone();
        if earlier {
            // An earlier version kept the whole command and no digest.
            scene.change(|room| {
                let red = room["nativeRun"]["redChecks"].as_object_mut().unwrap();
                let reason = red["checks"].as_object().unwrap().values().next().cloned();
                red.insert("checks".into(), json!({&command:reason}));
                assert!(red.shift_remove("calls").is_some());
            });
        }
        let run = runs(&format!("{command}2")).await;
        assert_eq!(run["redChecks"]["checks"], kept, "{script}");
        let run = runs(&command).await;
        let left = [&run["redChecks"]["checks"], &run["redChecks"]["unstarted"]];
        assert_eq!(left, [&json!({}), &json!([])], "{script}");
        assert!(!run.to_string().contains("Inv1nted"), "{run}");
    }
}

/// Python has two names, and one of them may not be there.
#[tokio::test]
async fn the_other_name_of_python_ends_the_note_about_a_command() {
    let Some(scene) = beside_an_old_failure("exit 0").await else {
        return;
    };
    let (old, new) = ("python -m unittest", "python3 -m unittest");
    scene.change(|room| {
        let run = &mut room["nativeRun"];
        run["redChecks"] = json!({"runId":run["id"],"checks":{},"unstarted":[old]});
    });
    assert!(scene.review(async |r| r.receipt()).await.passed());
    assert!(notes(&scene.proof()).contains(old), "{}", scene.proof());
    if crate::tools::locate("python3").is_err() {
        return;
    }
    scene.save(
        "test_cart.py",
        "import unittest\nclass T(unittest.TestCase):\n    def test_a(self):\n        pass\n",
    );
    let runs = async |r: &Reviewer<'_>| {
        r.runs(new).await;
        r.receipt()
    };
    scene.review(runs).await;
    assert!(!notes(&scene.proof()).contains(old), "{}", scene.proof());
}

/// The command ran to its end and was red, whatever else it says.
#[tokio::test]
async fn a_red_command_is_red_whatever_program_it_misses() {
    let red = format!(
        "{UNIT}는 통과하지 못했습니다. npm test는 파일을 고치기 전에도 작업 사본에서 통과하지 못했습니다. {COPY}"
    );
    let test = "grep -q two cart.js || shop-tool-x || exit 2";
    for unit in [
        // The check missed this one before the edit, too.
        "shop-tool-x || exit 2",
        "shop-tool-y || exit 2",
        "shop-tool-x; node -e 'process.exit(1)'",
        // The file is there, and nobody may start it.
        "./e2e.sh",
    ] {
        let Some(scene) = begins(true, PASSES, test).await else {
            return;
        };
        scripts(&scene, &json!({"test":test,"test:unit":unit}));
        scene.save("e2e.sh", "exit 0");
        scene.write("two");
        let look = async |r: &Reviewer<'_>| runs_unit(r).await.filter(|_| false);
        assert!(scene.review(look).await.passed(), "{unit}");
        let proof = scene.proof();
        let end = ("unverified", "tests_unavailable");
        assert_eq!(result(&proof), end, "{unit} {proof}");
        assert_eq!(proof["reviewed"], true, "{unit} {proof}");
        assert_eq!(proof["open"][0]["command"], UNIT, "{unit} {proof}");
        assert_eq!(proof["open"][0]["evidence"], red, "{unit} {proof}");
        let missed = unit.split([' ', ';']).next().unwrap();
        let said = notes(&proof).contains(&format!("{missed} 프로그램을"));
        assert_eq!(said, missed != "./e2e.sh", "{unit} {proof}");

        // It is no answer if the command does not even start the next time.
        scripts(&scene, &json!({"test":test,"test:unit":"shop-tool-x"}));
        assert!(scene.review(look).await.passed(), "{unit}");
        let proof = scene.proof();
        assert_eq!(result(&proof), end, "{unit} {proof}");
        assert_eq!(proof["open"][0]["evidence"], red, "{unit} {proof}");
    }
}

/// The project's own check misses a program before and after the edit, and
/// another one of the project passes.
#[tokio::test]
async fn a_red_command_counts_beside_a_check_that_never_started() {
    let Some(scene) = begins(true, PASSES, "shop-tool-x").await else {
        return;
    };
    scripts(
        &scene,
        &json!({"test":"shop-tool-x","check":"shop-tool-x; node -e 'process.exit(1)'"}),
    );
    scene.save("Makefile", "test:\n\ttrue\n");
    scene.write("two");
    let look = async |r: &Reviewer<'_>| {
        r.runs("make test").await;
        r.runs("npm run check").await;
        None
    };
    assert!(scene.review(look).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert_eq!(proof["open"][0]["command"], "npm run check", "{proof}");
    let note = "결과를 확인하지 못한 프로젝트 검사: npm test";
    assert!(notes(&proof).contains(note), "{proof}");
}

/// A test that has a name fails in the copy, and then its file does not even
/// load.
#[tokio::test]
async fn a_check_that_got_worse_in_a_copy_is_for_the_user_to_look_at() {
    let Some(scene) = begins(true, NEEDS_ENV, CHECK).await else {
        return;
    };
    scene.write("two");
    scene.save("cart.test.mjs", FAILS);
    assert!(scene.review(async |r| r.receipt()).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "check_failed"), "{proof}");
    assert_eq!(proof["reviewed"], false, "{proof}");
    let told = "npm test는 작업 사본에서 작업 전에도 실패했습니다. 이번 변경으로 더 나빠졌는지 알 수 없습니다.";
    assert_eq!(proof["open"][0]["evidence"], told, "{proof}");
}

/// Also in the project itself, a check that did not start is no result, whoever
/// started it and whoever cites it.
#[tokio::test]
async fn a_cited_check_that_did_not_start_is_like_none() {
    let mut ends = Vec::new();
    for (runs, cites) in [(false, false), (false, true), (true, false), (true, true)] {
        let Some(scene) = begins(false, PASSES, "exit 127").await else {
            return;
        };
        scene.write("two");
        let round = scene
            .review(async |r| {
                let id = match runs {
                    true => r.runs(TEST).await["verification"]["id"]
                        .as_str()
                        .map(str::to_owned),
                    false => r.receipt(),
                };
                assert!(id.is_some());
                id.filter(|_| cites)
            })
            .await;
        assert!(round.passed(), "{runs} {cites} {}", round.step);
        ends.push(scene.proof());
    }
    assert_eq!(result(&ends[0]), ("unverified", "tests_unavailable"));
    assert_eq!(ends[0]["reviewed"], true, "{}", ends[0]);
    assert!(ends.iter().all(|end| *end == ends[0]), "{ends:?}");
}

/// The same results in the project itself.
#[tokio::test]
async fn a_red_check_in_the_project_is_still_for_the_user_to_look_at() {
    let Some(scene) = begins(false, FAILS, "exit 1").await else {
        return;
    };
    scene.write("two");
    assert!(scene.review(async |r| r.receipt()).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "check_failed"));
    assert_eq!(proof["reviewed"], false, "{proof}");
    assert!(!card(&proof).contains("작업 사본"), "{proof}");
}

#[tokio::test]
async fn the_card_says_that_an_old_failure_comes_from_the_copy() {
    for copy in [true, false] {
        let Some(scene) = begins(copy, NEEDS_ENV, CHECK).await else {
            return;
        };
        scene.write("two");
        let round = scene
            .review(async |r| {
                assert_eq!(r.prompt.contains("작업 사본에서"), copy, "{}", r.prompt);
                r.receipt()
            })
            .await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), ("verified", "none"));
        let note = "작업 전부터 실패한 테스트: 설정 (cart.test.mjs)";
        let place = if copy { "작업 사본에서 " } else { "" };
        assert_eq!(proof["notes"], json!([format!("{place}{note}")]));
        assert_eq!(proof["checks"]["failedBefore"], 1, "{proof}");
        let said = if copy { json!(true) } else { Value::Null };
        assert_eq!(proof["checks"]["inCopy"], said, "{proof}");

        // Beside a change of the check itself.
        scripts(
            &scene,
            &json!({"test":format!("{CHECK} --test-concurrency=1")}),
        );
        assert!(scene.review(async |r| r.receipt()).await.passed());
        let good =
            format!("테스트 1개가 통과했고, {place}작업 전부터 실패한 테스트 1개만 남았습니다.");
        assert_eq!(result(&scene.proof()), ("unverified", "check_changed"));
        assert!(scene.told().starts_with(&good), "{}", scene.told());
    }
}

/// The command from the settings has a card of its own before any review.
#[tokio::test]
async fn the_check_of_the_settings_says_that_it_ran_in_a_copy() {
    let chosen = async |script: &str| {
        let scene = begins(true, NEEDS_ENV, script).await?;
        scene.write("two");
        scene.change(|room| room["nativeRun"]["verifyCommand"] = json!(TEST));
        let stored = scene.check().await.unwrap().unwrap();
        scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
        Some((stored, scene.proof()))
    };
    let Some((_, proof)) = chosen(CHECK).await else {
        return;
    };
    assert_eq!(result(&proof), ("verified", "none"), "{proof}");
    assert_eq!(proof["checks"]["inCopy"], true, "{proof}");
    assert!(notes(&proof).contains("작업 사본에서 작업 전부터 실패한 테스트"));
    for script in ["shop-tool-x", "exit 127", "exit 1"] {
        let (stored, proof) = chosen(script).await.unwrap();
        assert_eq!(stored["status"], "not_run", "{stored}");
        assert!(
            stored["detail"].as_str().unwrap().ends_with(COPY),
            "{stored}"
        );
        assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
        assert!(card(&proof).contains(COPY), "{proof}");
    }
}

/// A program that no shell looks for has the same reason.
#[tokio::test]
async fn a_program_from_an_ignored_folder_is_missing_in_the_copy() {
    if crate::tools::locate("pytest").is_ok() {
        return;
    }
    for (copy, end) in [(true, COPY), (false, "설치되어 있는지 확인해 주세요.")] {
        let Some(mut scene) = Scene::with_project_check(PASSES) else {
            return;
        };
        if copy {
            scene.works_in_a_copy();
        }
        scene.change(|room| {
            for field in ["nativeClassicVerify", "verifyCommand"] {
                room[field] = json!("pytest");
            }
            room["nativeRun"]["verifyCommand"] = json!("pytest");
        });
        let stored = scene.check().await.unwrap().unwrap();
        let told = stored["detail"].as_str().unwrap();
        assert!(told.starts_with("pytest 프로그램을"), "{stored}");
        assert!(told.ends_with(end), "{stored}");
    }
}

/// make and a script end with their own exit code if a program is missing.
#[tokio::test]
async fn a_program_that_a_script_misses_before_and_after_is_no_failure() {
    let script = "shop-tool-x || exit 2";
    let Some(scene) = begins(false, PASSES, script).await else {
        return;
    };
    scene.write("two");
    assert!(scene.review(async |r| r.receipt()).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
    assert_eq!(proof["reviewed"], true, "{proof}");
    let told = "shop-tool-x 프로그램을 찾을 수 없습니다. 프로젝트에 설치되어 있는지 확인해 주세요.";
    assert_eq!(card(&proof).matches(told).count(), 2, "{proof}");
    assert_eq!(notes(&proof), "[]");

    // Only the changed code needs this one.
    let scene = begins(false, PASSES, script).await.unwrap();
    scene.write("two");
    scripts(&scene, &json!({"test":"shop-tool-y || exit 2"}));
    assert!(scene.review(async |r| r.receipt()).await.passed());
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "check_failed"), "{proof}");
    assert_eq!(proof["reviewed"], false, "{proof}");
    assert!(notes(&proof).contains("shop-tool-y 프로그램을"), "{proof}");

    // It was there before, so this run took it away.
    let scene = begins(false, PASSES, CHECK).await.unwrap();
    scene.write("two");
    scripts(&scene, &json!({"test":script}));
    scene.review(async |_| None).await;
    let proof = scene.proof();
    assert_eq!(result(&proof), ("failed", "check_failed"), "{proof}");
}

/// A variable that is not set says why the check failed in the project. In a
/// copy it stands beside the reason that is there.
#[tokio::test]
async fn a_missing_variable_does_not_hide_that_the_check_ran_in_a_copy() {
    for copy in [false, true] {
        let script = "echo SHOP_API_URL is not set && exit 127";
        let Some(scene) = begins(copy, PASSES, script).await else {
            return;
        };
        scene.write("two");
        assert!(scene.review(async |r| r.receipt()).await.passed());
        let proof = scene.proof();
        assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
        let shown = format!("{}{}", proof["open"], proof["notes"]);
        assert_eq!(shown.matches("환경 변수 SHOP_API_URL").count(), 1);
        assert_eq!(shown.contains(COPY), copy, "{proof}");
        let evidence = proof["open"][0]["evidence"].as_str().unwrap();
        assert_eq!(evidence.contains("환경 변수"), !copy, "{proof}");
    }
}

/// The host saw no name, and another command of the reviewer has one.
#[tokio::test]
async fn a_card_says_once_that_a_program_is_missing() {
    let Some(scene) = Scene::with_tests(PASSES) else {
        return;
    };
    declare_tests(&scene);
    scripts(
        &scene,
        &json!({"test":"exit 127","test:unit":"shop-tool-x"}),
    );
    for named in [false, true] {
        let round = scene
            .review(async |r| {
                if named {
                    r.runs("npm run test:unit").await;
                }
                None
            })
            .await;
        // Another command than the one of the project stays open.
        assert_eq!(round.passed(), !named, "{}", round.step);
        let proof = scene.proof();
        let shown = format!("{}{}", proof["open"], proof["notes"]);
        assert_eq!(shown.matches("찾을 수 없습니다").count(), 1, "{proof}");
        let name = if named { "shop-tool-x" } else { "필요한" };
        assert!(
            card(&proof).contains(&format!("{name} 프로그램을")),
            "{proof}"
        );
        assert_eq!(scene.told().contains("프로그램"), !named, "{proof}");
    }
}

/// A reviewer that asks for a test did not only read, whatever comes out.
#[tokio::test]
async fn a_review_that_waits_for_a_test_did_not_only_read() {
    let Some(scene) = Scene::with_tests(PASSES) else {
        return;
    };
    scene.save("package.json", r#"{"name":"shop"}"#);
    let asks = async |_: &Reviewer<'_>| {
        let mut report = not_run();
        report["checks"][0]["recheckCommand"] = json!("");
        report
    };
    while scene.reported(asks).await.goes_on {}
    let proof = scene.proof();
    assert_eq!(result(&proof).0, "unverified");
    assert!(notes(&proof).contains("찾지 못했습니다"), "{proof}");
    assert!(!notes(&proof).contains("코드를 읽고"), "{proof}");
    // One that reads and says so did.
    assert!(scene.review(async |_| None).await.passed());
    assert!(notes(&scene.proof()).contains("코드를 읽고"));
}
