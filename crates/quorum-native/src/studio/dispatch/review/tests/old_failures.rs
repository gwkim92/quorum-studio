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
        let run = self.run();
        before::measure(&self.app, "one", &run, &[0], &self.project, &self.rx).await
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
    assert!(notes(&proof).contains("예전부터 실패하던 검사 1건: 오래된 실패"));
    assert!(notes(&proof).contains("예전부터 건너뛰던 테스트 1건: 나중에"));
    assert_eq!(proof["checks"]["failed"], 1);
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

    // Leaving the test out does not help.
    scene.write("skips");
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "not_run", "{result}");
    assert_eq!(result["detail"], "새로 건너뛴 테스트: 할인 (cart.test.mjs)");
    scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
    let proof = scene.proof();
    assert_eq!(proof["status"], "unverified");
    assert_eq!(proof["cause"], "check_failed");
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
            assert_eq!(told["skippedBefore"], json!(["나중에 (cart.test.mjs)"]));
            verification["id"].as_str().map(str::to_owned)
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(round.step["reviewStats"]["passed"], 1);
    let proof = scene.proof();
    assert_eq!(proof["status"], "verified");
    assert!(
        notes(&proof).contains("예전부터 실패하던 검사 1건"),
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
    for (text, reason) in [("broken", "CHECK_FAILED"), ("skips", "NOT_COMPARABLE")] {
        scene.write(text);
        let round = scene
            .review(async |r| {
                let result = r.runs(CHECK).await;
                let verification = &result["verification"];
                assert_eq!(verification["complete"], false, "{result}");
                assert_eq!(verification["reason"], reason);
                verification["id"].as_str().map(str::to_owned)
            })
            .await;
        assert!(!round.passed(), "{text}: {}", round.step);
    }
}

#[tokio::test]
async fn a_reviewer_is_asked_once_about_a_failure_from_before_the_run() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("two");
    let old = "오래된 실패 테스트가 cart.test.mjs:2에서 실패합니다.";
    let defect = "api.js:3에서 배송비에도 할인이 적용됩니다.";
    let edited = "cart.js의 합계가 틀립니다.";
    let cleared = "오래된 실패는 cart.js 변경과 무관하며 작업 전부터 실패했습니다.";
    let library = "오래된 실패 (node:internal/assert/utils.js:281)";
    for (verdict, evidence, stays) in [
        ("BLOCKED", old, false),
        ("BLOCKED", cleared, false),
        ("FIX", old, false),
        ("FIX", cleared, false),
        ("BLOCKED", library, true),
        ("BLOCKED", defect, true),
        ("BLOCKED", edited, true),
        ("FIX", defect, true),
        ("FIX", edited, true),
    ] {
        let blames = async |r: &Reviewer<'_>| {
            r.runs(CHECK).await;
            let mut report = report(verdict, "failed", "command", "");
            report["checks"][0]["evidence"] = json!(evidence);
            report
        };
        let first = scene.reported(blames).await;
        assert!(first.goes_on && !first.passed(), "{}", first.step);
        let question = first.step["reportQuestion"]["problems"].to_string();
        assert!(question.contains("오래된 실패"), "{question}");
        let second = scene.reported(blames).await;
        let proof = scene.proof();
        if stays {
            assert!(!second.passed(), "{verdict} {evidence} {}", second.step);
            assert_eq!(proof["status"], "failed");
            assert_eq!(proof["cause"], "defect", "{proof}");
            assert_eq!(proof["open"][0]["evidence"], evidence);
        } else {
            // The measurement counts, and the user reads what the reviewer said.
            assert!(second.passed(), "{}", second.step);
            assert_eq!(proof["status"], "verified");
            assert!(notes(&proof).contains(evidence), "{proof}");
        }
        scene.change(|room| {
            let step = room["nativeRun"]["steps"][1].as_object_mut().unwrap();
            step.shift_remove("reportQuestion");
        });
    }
}

// The words of a reviewer never turn its failure into a pass if they can name
// anything else.
#[tokio::test]
async fn a_defect_beside_an_old_failure_stays_open_whatever_words_it_uses() {
    let old =
        "오래된 실패 테스트가 실패합니다. cart.js 변경과는 무관하며 작업 전부터 실패했습니다.";
    for (evidence, message) in [
        (
            "cart.js:3 returns a wrong total, unrelated to the failing test.",
            "",
        ),
        (
            "cart.js:3 drops the pre-existing rounding, so every total is off by one.",
            "",
        ),
        (
            "cart.js:3에서 기존부터 쓰던 반올림을 빼먹어 합계가 1원씩 틀립니다.",
            "",
        ),
        (
            "cart.js:3의 합계가 틀립니다(실패한 테스트와는 무관한 새 결함입니다).",
            "",
        ),
        ("합계가 배송비까지 할인합니다. 요구한 결과가 아닙니다.", ""),
        (
            "오래된 실패 테스트가 실패하고 합계가 배송비까지 할인합니다.",
            "",
        ),
        (old, "합계가 배송비까지 할인합니다."),
    ] {
        for verdict in ["BLOCKED", "FIX"] {
            let Some(scene) = Scene::mixed(false) else {
                return;
            };
            scene.measure().await.unwrap();
            scene.write("two");
            let blames = async |r: &Reviewer<'_>| {
                r.runs(CHECK).await;
                let mut report = report(verdict, "failed", "command", "");
                report["checks"][0]["evidence"] = json!(evidence);
                report["message"] = json!(format!("결함이 있습니다. {message}"));
                report
            };
            let first = scene.reported(blames).await;
            assert!(first.goes_on && !first.passed(), "{}", first.step);
            let second = scene.reported(blames).await;
            assert!(!second.passed(), "{verdict} {evidence}: {}", second.step);
            // Nobody repairs an old failure, whatever the message says.
            let repairs = verdict == "FIX" && evidence != old;
            assert_eq!(second.wants_repairs(), repairs, "{}", second.step);
            assert!(!second.goes_on, "{}", second.step);
            let proof = scene.proof();
            assert_eq!(proof["status"], "failed", "{proof}");
            let said = proof["open"][0]["evidence"].as_str().unwrap();
            assert!(evidence.starts_with(said.trim_end_matches('…')), "{proof}");
        }
    }
}

#[tokio::test]
async fn old_failures_among_the_findings_are_asked_about_once_and_never_repaired() {
    let old = "오래된 실패 테스트가 작업 전부터 실패했습니다.";
    let defect = "cart.js:1 배송비에도 할인이 적용됩니다.";
    for (status, findings, repairs) in [
        ("failed", vec![old], false),
        ("passed", vec![old], false),
        ("failed", vec![old, defect], true),
    ] {
        let Some(scene) = Scene::mixed(false) else {
            return;
        };
        scene.measure().await.unwrap();
        scene.write("two");
        let blames = async |r: &Reviewer<'_>| {
            let result = r.runs(CHECK).await;
            let id = result["verification"]["id"].as_str().unwrap();
            let mut report = report("FIX", status, "command", id);
            report["checks"][0]["evidence"] = json!(old);
            let findings = findings.iter();
            let findings = findings.map(|text| json!({"scope":"work","evidence":text}));
            report["findings"] = findings.collect();
            report
        };
        let first = scene.reported(blames).await;
        // A real defect is repaired without a question.
        assert_eq!(first.wants_repairs(), repairs, "{}", first.step);
        if repairs {
            continue;
        }
        assert!(first.goes_on && !first.passed(), "{}", first.step);
        let question = first.step["reportQuestion"]["problems"].to_string();
        assert!(question.contains("작업 전에도 실패"), "{question}");
        let second = scene.reported(blames).await;
        assert!(second.passed(), "{}", second.step);
        let proof = scene.proof();
        assert_eq!(proof["status"], "verified", "{proof}");
        assert!(notes(&proof).contains(old), "{proof}");
    }
}

// The host has another failure than the one that the reviewer names.
#[tokio::test]
async fn a_new_failure_is_never_overruled_with_an_old_one() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("broken");
    let blames = async |r: &Reviewer<'_>| {
        r.runs(CHECK).await;
        let mut report = report("BLOCKED", "failed", "command", "");
        report["checks"][0]["evidence"] = json!("오래된 실패 테스트가 실패합니다.");
        report
    };
    for _ in 0..3 {
        let round = scene.reported(blames).await;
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
        assert_eq!(proof["status"], "verified");
        assert!(notes(&proof).contains("작업 전부터"), "{proof}");
        ends.push(proof);
    }
    assert_eq!(ends[0], ends[1]);
}

#[tokio::test]
async fn tests_that_a_run_takes_away_are_named() {
    const OTHER: &str = "import test from 'node:test'; test('배송비', () => {});";
    for (text, left, passes) in [
        ("할인 계산을 고쳐 줘", None, false),
        ("할인 계산을 고쳐 줘", Some("cart.test.mjs"), false),
        ("할인 계산을 고쳐 줘", Some("fee.test.mjs"), false),
        (
            "쓰지 않는 할인 기능을 삭제해 줘",
            Some("fee.test.mjs"),
            true,
        ),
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
            // An empty file still counts as a test for Node.js.
            if left == Some("cart.test.mjs") {
                scene.save(name, "");
            } else if left != Some(name) {
                fs::remove_file(scene.project.join(name)).unwrap();
                scene.change(|room| {
                    let edits = &mut room["nativeRun"]["steps"][0]["editedFiles"];
                    let edits = edits.as_array_mut().unwrap();
                    edits.push(json!({"path":name,"status":"D"}));
                });
            }
        }
        let round = scene.review(async |r| r.receipt()).await;
        let round = match round.goes_on {
            true => scene.review(async |r| r.receipt()).await,
            false => round,
        };
        let proof = scene.proof();
        assert_eq!(round.passed(), passes, "{left:?} {proof} {}", round.step);
        if passes {
            assert!(notes(&proof).contains("1개 줄었습니다"), "{proof}");
            continue;
        }
        assert_eq!(proof["status"], "unverified", "{left:?} {proof}");
        let open = proof["open"][0]["evidence"].as_str().unwrap();
        let told = match left {
            Some("cart.test.mjs") => "실행된 테스트를 찾지 못했습니다",
            _ => "cart.test.mjs",
        };
        assert!(open.contains(told), "{left:?} {proof}");
    }
}

// The tests of this project never ran with its own command.
#[tokio::test]
async fn a_check_that_was_broken_before_leaves_the_proof_to_another_one() {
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
            assert!(told.contains("다른 명령"), "{told}");
            r.tests().await
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert!(round.step["pendingVerification"].is_null());
    let proof = scene.proof();
    assert_eq!(proof["status"], "verified");
    assert_eq!(proof["checks"]["command"], CHECK);
    let told = notes(&proof);
    assert!(
        told.contains("npm test") && told.contains("작업 전부터"),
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
    assert!(notes(&proof).contains("작업 전부터"), "{proof}");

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
    for (script, seconds, reason) in [
        ("process.exit(1);", 60.0, "작업 전부터"),
        (slow, 1.0, "제한 시간"),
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
        let told = notes(&scene.proof());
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
async fn a_check_is_measured_once_for_the_same_files() {
    let Some(scene) = Scene::mixed(true) else {
        return;
    };
    let next = |id: &str| {
        scene.change(|room| {
            let run = &mut room["nativeRun"];
            for key in ["id", "batch"] {
                run[key] = json!(id);
            }
            let writer = &mut run["steps"][0];
            writer["status"] = json!("waiting");
            writer.as_object_mut().unwrap().shift_remove("editedFiles");
            run.as_object_mut().unwrap().shift_remove("testsBefore");
        });
    };
    let known = || scene.run()["testsBefore"].is_object();
    scene.measure().await.unwrap();
    // Another attempt of this run keeps the record, another run finds it.
    scene.measure().await.unwrap();
    next("two");
    scene.measure().await.unwrap();
    assert!(known());
    assert_eq!(scene.runs(), 1);
    // The project check at the end of a run serves the next one.
    scene.write("two");
    scene.check().await.unwrap();
    next("three");
    scene.measure().await.unwrap();
    assert!(known());
    assert_eq!(scene.runs(), 2);
    scene.save("cart.js", "three");
    next("four");
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 3);
}

#[tokio::test]
async fn the_user_can_stop_a_run_while_it_is_measured() {
    let Some(scene) = Scene::mixed(true) else {
        return;
    };
    scene.save(
        "cart.test.mjs",
        "import fs from 'node:fs'; fs.writeFileSync(new URL('runs.log', import.meta.url), 'x');
        setTimeout(() => {}, 60_000);",
    );
    let stop = async {
        while scene.runs() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        scene.stop.send(true).unwrap();
    };
    let (measured, ()) = tokio::join!(scene.measure(), stop);
    assert_eq!(measured, Err("STOPPED"));
    assert!(scene.run()["testsBefore"].is_null());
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
        room["nativeRun"]["retry"] = json!(true);
    });
    scene.measure().await.unwrap();
    scene.write("two");
    scene.change(|room| room["nativeRun"]["retry"] = json!(false));
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 0);
    assert!(scene.run()["testsBefore"].is_null());
}
