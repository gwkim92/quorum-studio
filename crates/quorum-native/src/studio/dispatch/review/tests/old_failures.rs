//! A project whose tests were not all green when the run began.
use super::*;
use std::time::Duration;

// What the tests do depends on cart.js, the file that the run edits.
const MIXED: &str = "import test from 'node:test'; import fs from 'node:fs';
const cart = fs.readFileSync(new URL('cart.js', import.meta.url), 'utf8');
fs.appendFileSync(new URL('runs.log', import.meta.url), 'x');
test('합계', () => {});
test('오래된 실패', () => { if (cart !== 'repaired') throw new Error('old'); });
test('나중에', { skip: true }, () => {});
test('할인', { skip: cart === 'skips' }, () => { if (cart === 'broken') throw new Error('new'); });
";

impl Scene {
    pub(super) fn mixed(project_check: bool) -> Option<Self> {
        let scene = if project_check {
            Self::with_project_check(MIXED)?
        } else {
            Self::with_tests(MIXED)?
        };
        let scripts = json!({"scripts":{"test":CHECK}});
        scene.save("package.json", &scripts.to_string());
        scene.save("runs.log", "");
        scene.wait_for_the_writer();
        Some(scene)
    }

    /// Nobody has edited a file for this run yet.
    pub(super) fn wait_for_the_writer(&self) {
        self.change(|room| {
            let run = &mut room["nativeRun"];
            run["batch"] = run["id"].clone();
            run["text"] = json!("할인 계산을 고쳐 줘");
            let writer = &mut run["steps"][0];
            writer["status"] = json!("waiting");
            writer.as_object_mut().unwrap().shift_remove("editedFiles");
        });
    }

    /// What happens before the writer starts.
    pub(super) async fn measure(&self) -> Result<()> {
        self.measure_in("one").await
    }

    pub(super) async fn measure_in(&self, id: &str) -> Result<()> {
        let run = run_record(&self.app, id)?;
        before::measure(&self.app, id, &run, &[0], &self.project, &self.rx).await
    }

    /// Another request that has not edited anything yet.
    pub(super) fn next_run(&self, id: &str) {
        self.change(|room| {
            let run = &mut room["nativeRun"];
            for key in ["id", "batch"] {
                run[key] = json!(id);
            }
            let writer = &mut run["steps"][0];
            writer["status"] = json!("waiting");
            writer.as_object_mut().unwrap().shift_remove("editedFiles");
            let run = run.as_object_mut().unwrap();
            run.shift_remove("testsBefore");
            run.shift_remove("measuredFrom");
        });
    }

    /// The user stops it, and it goes on later.
    pub(super) async fn is_stopped_while_it_is_measured(&mut self) {
        let hangs = "if (fs.readFileSync(new URL('runs.log', import.meta.url)).length < 2)
            setTimeout(() => {}, 60_000);";
        self.save("cart.test.mjs", &format!("{MIXED}{hangs}"));
        let stop = async {
            while self.runs() == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            self.stop.send(true).unwrap();
        };
        let (measured, ()) = tokio::join!(self.measure(), stop);
        assert_eq!(measured, Err("STOPPED"));
        (self.stop, self.rx) = watch::channel(false);
        self.change(|room| room["nativeRun"]["retry"] = json!(true));
    }

    pub(super) fn write(&self, text: &str) {
        self.save("cart.js", text);
        self.change(|room| {
            let writer = &mut room["nativeRun"]["steps"][0];
            writer["status"] = json!("done");
            writer["editedFiles"] = json!([{"path":"cart.js","status":"M"}]);
        });
    }

    pub(super) fn runs(&self) -> usize {
        let log = fs::read_to_string(self.project.join("runs.log"));
        log.unwrap().len()
    }
}

#[tokio::test]
async fn the_project_check_passes_when_only_old_failures_are_left() {
    let Some(scene) = Scene::mixed(true) else {
        return;
    };
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 1);
    scene.write("two");
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "passed", "{result}");
    assert_eq!(result["ok"], true);
    assert_eq!(result["exitCode"], 1);
    assert_eq!(result["tests"]["failed"], 1);
    let row = gate::row(&scene.run(), &result)["text"].to_string();
    assert!(
        row.contains("자동 검증 통과") && row.contains("오래된 실패"),
        "{row}"
    );
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(proof["status"], "verified");
    assert!(notes(&proof).contains("작업 전부터 실패한 테스트: 오래된 실패"));
    assert_eq!(proof["checks"]["failed"], 1);
    assert_eq!(proof["checks"]["failedBefore"], 1);
}

#[tokio::test]
async fn the_project_check_names_what_the_run_broke() {
    let Some(scene) = Scene::mixed(true) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("broken");
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["detail"], "새로 실패한 테스트: 할인 (cart.test.mjs)");
    let told = &result["beforeTheRun"];
    assert_eq!(told["newFailures"], json!(["할인 (cart.test.mjs)"]));
    assert_eq!(told["failedBefore"], json!(["오래된 실패 (cart.test.mjs)"]));
    scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
    let proof = scene.proof();
    assert_eq!(proof["status"], "failed");
    assert_eq!(proof["cause"], "check_failed");
    assert_eq!(proof["open"][0]["evidence"], result["detail"]);

    // Leaving the test out is no failure, and the user reads about it.
    scene.write("skips");
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "passed", "{result}");
    scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
    let proof = scene.proof();
    assert_eq!(proof["status"], "verified");
    let told = notes(&proof);
    assert!(told.contains("실행된 테스트가 1개 줄었습니다"), "{proof}");
}

#[tokio::test]
async fn without_a_measurement_every_failure_counts() {
    let Some(scene) = Scene::mixed(true) else {
        return;
    };
    scene.write("two");
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "failed", "{result}");
}

#[tokio::test]
async fn a_reviewer_can_prove_a_check_beside_old_failures() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 1);
    scene.write("two");
    let round = scene
        .review(async |r| {
            let result = r.runs(CHECK).await;
            let verification = &result["verification"];
            assert_eq!(verification["complete"], true, "{result}");
            assert_eq!(result["exitCode"], 1);
            let told = &verification["beforeTheRun"];
            assert_eq!(told["failedBefore"], json!(["오래된 실패 (cart.test.mjs)"]));
            verification["id"].as_str().map(str::to_owned)
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(round.step["reviewStats"]["passed"], 1);
    let proof = scene.proof();
    assert_eq!(proof["status"], "verified");
    assert!(
        notes(&proof).contains("작업 전부터 실패한 테스트: 오래된 실패"),
        "{proof}"
    );
}

#[tokio::test]
async fn old_failures_are_still_old_after_somebody_saved_a_note() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("two");
    let round = scene
        .review(async |r| {
            let receipt = r.tests().await;
            r.scene.save("README.md", "two");
            receipt
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert!(notes(&scene.proof()).contains("README.md"));
}

#[tokio::test]
async fn a_reviewer_cannot_prove_a_check_that_the_run_broke() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("broken");
    let round = scene
        .review(async |r| {
            let result = r.runs(CHECK).await;
            let verification = &result["verification"];
            assert_eq!(verification["complete"], false, "{result}");
            assert_eq!(verification["reason"], "CHECK_FAILED");
            verification["id"].as_str().map(str::to_owned)
        })
        .await;
    assert!(!round.passed(), "{}", round.step);
}

const OLD: &str = "오래된 실패 (cart.test.mjs)";

/// A reviewer that ran the check and names these tests as failures from before
/// the run, with this evidence.
async fn blames(r: &Reviewer<'_>, verdict: &str, names: &[&str], evidence: &str) -> Value {
    r.runs(CHECK).await;
    let mut report = report(verdict, "failed", "command", "");
    report["checks"][0]["evidence"] = json!(evidence);
    report["checks"][0]["failedBefore"] = json!(names);
    report["checks"][0]["onlyFailedBefore"] = json!(true);
    report["checks"][0]["recheckCommand"] = json!(CHECK);
    report
}

/// The reviewer calls it failed twice. The host leaves the check open, which is
/// no missing test, also where no test has to run.
#[tokio::test]
async fn an_answer_that_the_host_left_open_ends_no_run() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.save("README.md", "two");
    scene.change(|room| {
        let writer = &mut room["nativeRun"]["steps"][0];
        writer["status"] = json!("done");
        writer["editedFiles"] = json!([{"path":"README.md","status":"M"}]);
    });
    let answer = async |r: &Reviewer<'_>| blames(r, "BLOCKED", &[], "npm test 실패").await;
    assert!(scene.reported(answer).await.goes_on);
    let round = scene.reported(answer).await;
    assert_eq!(round.kept["checks"][0]["status"], "not_run");
    assert!(!round.passed() && !round.goes_on, "{}", round.step);
    assert_eq!(scene.proof()["status"], "unverified", "{}", scene.proof());
}

// The words beside the fields can say anything.
#[tokio::test]
async fn an_old_failure_is_one_only_by_the_names_of_its_tests() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("two");
    let said = "오래된 실패 테스트가 cart.test.mjs:2에서 실패합니다.";
    let round = scene
        .reported(async |r| {
            assert!(r.prompt.contains(OLD), "{}", r.prompt);
            assert!(r.prompt.contains("failedBefore"), "{}", r.prompt);
            blames(r, "FIX", &[OLD], said).await
        })
        .await;
    // Nobody asks and nobody repairs. The user reads what the reviewer said.
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(proof["status"], "verified", "{proof}");
    assert!(notes(&proof).contains(said), "{proof}");

    let unrelated = [
        said,
        "오래된 실패는 cart.js 변경과 무관하며 작업 전부터 실패했습니다.",
        "이번 실패는 '오래된 실패' 테스트와 무관합니다.",
        "This failure is unrelated to the old test 오래된 실패.",
        "오래된 실패 failed before and the change in cart.js fails.",
        "오래된 실패 was failing before, and this change is failing.",
    ];
    // With nothing but the failed command nobody has said what to repair.
    for (evidence, verdict) in unrelated
        .into_iter()
        .flat_map(|text| [(text, "BLOCKED"), (text, "FIX")])
    {
        let scene = Scene::mixed(false).unwrap();
        scene.measure().await.unwrap();
        scene.write("two");
        let answer = async |r: &Reviewer<'_>| blames(r, verdict, &[], evidence).await;
        let first = scene.reported(answer).await;
        assert!(first.goes_on && !first.passed(), "{}", first.step);
        let question = first.step["reportQuestion"]["problems"].to_string();
        assert!(question.contains("오래된 실패"), "{question}");
        let second = scene.reported(answer).await;
        assert!(
            !second.passed() && !second.goes_on && !second.wants_repairs(),
            "{verdict} {evidence}: {}",
            second.step
        );
        let proof = scene.proof();
        assert_eq!(proof["status"], "unverified", "{proof}");
        assert_eq!(proof["open"][0]["evidence"], evidence);
    }

    let others = [
        // The last one is not in the list of the host.
        (vec!["오래된 실패"], said),
        (vec!["할인 (cart.test.mjs)"], said),
        (vec![OLD, "할인 (cart.test.mjs)"], said),
    ];
    for (names, evidence) in others {
        for verdict in ["BLOCKED", "FIX"] {
            let Some(scene) = Scene::mixed(false) else {
                return;
            };
            scene.measure().await.unwrap();
            scene.write("two");
            let answer = async |r: &Reviewer<'_>| blames(r, verdict, &names, evidence).await;
            let first = scene.reported(answer).await;
            assert!(first.goes_on && !first.passed(), "{}", first.step);
            let question = first.step["reportQuestion"]["problems"].to_string();
            assert!(question.contains("오래된 실패"), "{question}");
            // It stays with it, so it means a defect.
            let second = scene.reported(answer).await;
            assert!(!second.passed(), "{verdict} {evidence}: {}", second.step);
            assert_eq!(second.wants_repairs(), verdict == "FIX", "{}", second.step);
            let proof = scene.proof();
            assert_eq!(proof["status"], "failed", "{proof}");
            assert_eq!(proof["cause"], "defect", "{proof}");
            assert_eq!(proof["open"][0]["evidence"], evidence);
        }
    }
}

/// A finding is a defect, whatever stands in it. Only a check that ran as a
/// command can name old failures.
#[tokio::test]
async fn only_a_command_names_old_failures() {
    let defect = json!({"scope":"work","evidence":"cart.js:1 배송비에도 할인이 적용됩니다."});
    let mut named = defect.clone();
    named["failedBefore"] = json!([OLD]);
    for (status, basis, findings, repairs) in [
        ("failed", "command", json!([]), false),
        ("failed", "inspection", json!([]), true),
        ("failed", "command", json!([defect]), true),
        ("passed", "command", json!([defect]), true),
        ("passed", "command", json!([named]), true),
    ] {
        let Some(scene) = Scene::mixed(false) else {
            return;
        };
        scene.measure().await.unwrap();
        scene.write("two");
        let answer = async |r: &Reviewer<'_>| {
            let result = r.runs(CHECK).await;
            let id = result["verification"]["id"].as_str().unwrap();
            let mut report = report("FIX", status, basis, id);
            report["checks"][0]["failedBefore"] = json!([OLD]);
            report["checks"][0]["onlyFailedBefore"] = json!(true);
            report["findings"] = findings.clone();
            report
        };
        let mut round = scene.reported(answer).await;
        if round.goes_on && !round.wants_repairs() {
            round = scene.reported(answer).await;
        }
        assert_eq!(round.wants_repairs(), repairs, "{findings} {}", round.step);
        assert_eq!(round.passed(), !repairs, "{findings} {}", round.step);
        let proof = scene.proof();
        let state = if repairs { "failed" } else { "verified" };
        assert_eq!(proof["status"], state, "{proof}");
    }
}

// The host has another failure than the one that the reviewer names.
#[tokio::test]
async fn a_new_failure_is_never_passed_off_as_an_old_one() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("broken");
    for verdict in ["BLOCKED", "FIX", "BLOCKED"] {
        let answer = async |r: &Reviewer<'_>| blames(r, verdict, &[OLD], "작업 전 실패").await;
        let round = scene.reported(answer).await;
        assert!(!round.passed(), "{}", round.step);
        if !round.goes_on {
            break;
        }
    }
    assert_ne!(scene.proof()["status"], "verified", "{}", scene.proof());
}

// A reviewer that reads the code and one that cites the useless result of the
// host have proven the same.
#[tokio::test]
async fn a_check_that_never_passed_says_the_same_to_everybody() {
    let mut ends = Vec::new();
    for cites in [false, true] {
        let Some(scene) = Scene::mixed(false) else {
            return;
        };
        scene.save("cart.test.mjs", FAILS);
        scene.measure().await.unwrap();
        scene.write("two");
        let round = scene.review(async |r| r.receipt().filter(|_| cites)).await;
        assert!(round.passed(), "{cites} {}", round.step);
        let proof = scene.proof();
        assert_eq!(proof["status"], "unverified");
        assert_eq!(proof["cause"], "check_failed");
        // A failure that nobody can compare is for the user to look at.
        assert_eq!(proof["reviewed"], false, "{proof}");
        let told = proof["detail"].as_str().unwrap();
        assert!(told.contains("작업 전에도 실패했습니다"), "{proof}");
        ends.push(proof);
    }
    assert_eq!(ends[0], ends[1]);
}

#[tokio::test]
async fn tests_that_a_run_takes_away_are_named() {
    const OTHER: &str = "import test from 'node:test'; test('배송비', () => {});";
    // The words of a request decide nothing.
    for (text, left) in [
        ("할인 계산을 고쳐 줘", None),
        ("할인 계산을 고쳐 줘", Some("fee.test.mjs")),
        ("쓰지 않는 할인 기능을 삭제해 줘", Some("fee.test.mjs")),
        ("쓰지 않는 할인 기능을 삭제해 줘", None),
    ] {
        let Some(scene) = Scene::mixed(false) else {
            return;
        };
        scene.save("package.json", r#"{"scripts":{"test":"node --test"}}"#);
        scene.save("cart.test.mjs", PASSES);
        scene.save("fee.test.mjs", OTHER);
        scene.change(|room| room["nativeRun"]["text"] = json!(text));
        scene.measure().await.unwrap();
        scene.write("two");
        for name in ["cart.test.mjs", "fee.test.mjs"] {
            if left != Some(name) {
                fs::remove_file(scene.project.join(name)).unwrap();
                scene.change(|room| {
                    let edits = &mut room["nativeRun"]["steps"][0]["editedFiles"];
                    let edits = edits.as_array_mut().unwrap();
                    edits.push(json!({"path":name,"status":"D"}));
                });
            }
        }
        let round = scene.review(async |r| r.receipt()).await;
        let proof = scene.proof();
        assert!(round.passed(), "{left:?} {proof} {}", round.step);
        if left == Some("fee.test.mjs") {
            assert_eq!(proof["status"], "verified", "{proof}");
            let told = notes(&proof);
            assert!(told.contains("실행된 테스트가 1개 줄었습니다"), "{proof}");
        } else {
            assert_eq!(proof["status"], "unverified", "{left:?} {proof}");
            let open = proof["open"][0]["evidence"].as_str().unwrap();
            let told = "실행된 테스트를 찾지 못했습니다";
            assert!(open.contains(told), "{left:?} {proof}");
        }
    }
}

// The tests of this project never ran with its own command.
#[tokio::test]
async fn a_check_that_was_broken_before_stays_open_beside_another_one() {
    let broken = || {
        let scene = Scene::mixed(false)?;
        crate::tools::locate("npm").ok()?;
        let scripts = json!({"scripts":{"test":"node missing.mjs"}});
        scene.save("package.json", &scripts.to_string());
        scene.save("cart.test.mjs", PASSES);
        Some(scene)
    };
    let Some(scene) = broken() else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("two");
    let round = scene
        .review(async |r| {
            let given = r.given().unwrap();
            assert_eq!(given["exitCode"], 1, "{given}");
            let verification = &given["verification"];
            assert_eq!(verification["complete"], false);
            let told = verification["beforeTheRun"]["meaning"].to_string();
            assert!(told.contains("작업 전에도 실패했습니다"), "{told}");
            r.tests().await
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert!(round.step["pendingVerification"].is_null());
    let proof = scene.proof();
    assert_eq!(proof["status"], "unverified");
    assert_eq!(proof["cause"], "check_failed");
    assert_eq!(proof["checks"]["command"], CHECK);
    let told = proof["detail"].as_str().unwrap();
    assert!(
        told.contains("npm test") && told.contains("작업 전에도 실패"),
        "{told}"
    );

    // It proves nothing by itself.
    let round = scene
        .reported(async |_| report("BLOCKED", "not_run", "command", ""))
        .await;
    assert!(!round.passed() && !round.goes_on, "{}", round.step);
    let proof = scene.proof();
    assert_eq!(proof["status"], "unverified");
    assert_eq!(proof["cause"], "check_failed");
    assert!(proof.to_string().contains("작업 전에도 실패"), "{proof}");

    // The check that the user set stays binding.
    let scene = broken().unwrap();
    scene.change(|room| {
        for field in ["nativeClassicVerify", "verifyCommand"] {
            room[field] = json!("npm test");
        }
        room["nativeRun"]["verifyCommand"] = json!("npm test");
    });
    scene.measure().await.unwrap();
    scene.write("two");
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "not_run", "{result}");
    let round = scene.review(async |r| r.tests().await).await;
    assert!(!round.passed(), "{}", round.step);
}

// Its own test is only complete the second time. That turn looks at nothing
// else, and the user still learns why the project's check does not count.
#[tokio::test]
async fn a_later_turn_still_tells_about_the_projects_own_check() {
    const SECOND: &str = "import test from 'node:test'; import fs from 'node:fs';
const mark = new URL('../ran', import.meta.url);
const first = !fs.existsSync(mark);
fs.writeFileSync(mark, '');
test('합계', { skip: first }, () => {});
test('할인', () => {});";
    let slow = "setTimeout(() => {}, 60_000);";
    for (script, seconds, cause, reason) in [
        ("process.exit(1);", 60.0, "check_failed", "작업 전에도"),
        (slow, 1.0, "timeout", "제한 시간"),
    ] {
        let Some(scene) = Scene::mixed(false) else {
            return;
        };
        if crate::tools::locate("npm").is_err() {
            return;
        }
        scene.save("own.mjs", script);
        let scripts = json!({"scripts":{"test":"node own.mjs"}});
        scene.save("package.json", &scripts.to_string());
        scene.save("cart.test.mjs", SECOND);
        scene.change(|room| room["verifyLimit"] = json!(seconds / 60.0));
        scene.measure().await.unwrap();
        scene.write("two");
        let first = scene
            .reported(async |r| {
                let result = r.runs(CHECK).await;
                assert_eq!(result["verification"]["skipped"], 1, "{result}");
                let mut report = report("BLOCKED", "not_run", "command", "");
                report["checks"][0]["recheckCommand"] = json!(CHECK);
                report
            })
            .await;
        assert!(first.goes_on, "{}", first.step);
        assert!(first.step["reportQuestion"].is_null(), "{}", first.step);
        let second = scene.review(async |r| r.tests().await).await;
        assert!(second.passed(), "{}", second.step);
        let proof = scene.proof();
        assert_eq!(proof["cause"], cause, "{proof}");
        let told = proof["detail"].as_str().unwrap();
        assert!(told.contains("npm test") && told.contains(reason), "{told}");
    }
}

#[tokio::test]
async fn a_finding_about_an_old_failure_stays_a_defect() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("two");
    let round = scene
        .reported(async |r| {
            r.runs(CHECK).await;
            let mut report = report("FIX", "failed", "command", "");
            report["findings"] =
                json!([{"scope":"review","evidence":"할인이 반올림되지 않습니다."}]);
            report
        })
        .await;
    assert_eq!(round.verdict, Some("FIX"), "{}", round.step);
    assert_eq!(scene.proof()["cause"], "defect");
}

#[tokio::test]
async fn every_run_measures_its_check_once() {
    let Some(scene) = Scene::mixed(true) else {
        return;
    };
    let known = || scene.run()["testsBefore"].is_object();
    scene.measure().await.unwrap();
    // Another attempt of this run keeps the record.
    scene.measure().await.unwrap();
    assert!(known());
    assert_eq!(scene.runs(), 1);
    // Another run takes nothing from it.
    scene.next_run("two");
    assert!(!known());
    scene.measure().await.unwrap();
    assert!(known());
    assert_eq!(scene.runs(), 2);
}

#[tokio::test]
async fn the_user_can_stop_a_run_while_it_is_measured() {
    let Some(mut scene) = Scene::mixed(true) else {
        return;
    };
    scene.is_stopped_while_it_is_measured().await;
    assert!(scene.run()["testsBefore"].is_null());
}

// The edits decide, not the mark of another attempt.
#[tokio::test]
async fn a_run_that_was_stopped_before_its_first_edit_is_measured_when_it_goes_on() {
    let Some(mut scene) = Scene::mixed(true) else {
        return;
    };
    scene.is_stopped_while_it_is_measured().await;
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 2);
    scene.write("two");
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "passed", "{result}");
    assert_eq!(result["outcome"], "old");

    // Its result would not say what was there before the run.
    type Change = fn(&Scene);
    let started: Change = |scene| {
        scene.change(|room| room["nativeRun"]["steps"][0]["editedFiles"] = json!("unknown"));
    };
    let saved: Change = |scene| scene.save("cart.js", "two");
    // Of a run from an earlier version nobody knows what it edited.
    let older: Change = |scene| {
        scene.change(|room| room["nativeRun"]["recordsEdits"] = Value::Null);
    };
    for change in [started, saved, older] {
        let mut scene = Scene::mixed(true).unwrap();
        scene.is_stopped_while_it_is_measured().await;
        change(&scene);
        scene.measure().await.unwrap();
        assert_eq!(scene.runs(), 1);
        assert!(scene.run()["testsBefore"].is_null());
    }
}

#[tokio::test]
async fn nothing_is_measured_without_a_permission_or_a_need() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    let allowed = scene.run()["nativeAccess"].clone();
    let refused = |room: &mut Value| {
        room["nativeRun"]["nativeAccess"]["allowTestShell"] = json!(false);
        room["nativeClassicAccess"]["allowTestShell"] = json!(false);
    };
    scene.change(refused);
    scene.measure().await.unwrap();
    scene.change(|room| {
        room["nativeClassicAccess"] = allowed.clone();
        room["nativeRun"]["nativeAccess"] = allowed;
    });
    scene.write("two");
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 0);
    assert!(scene.run()["testsBefore"].is_null());
}
