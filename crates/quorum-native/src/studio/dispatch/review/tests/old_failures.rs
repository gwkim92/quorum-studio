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
        scene.change(|room| {
            let run = &mut room["nativeRun"];
            run["batch"] = run["id"].clone();
            run["text"] = json!("할인 계산을 고쳐 줘");
            let writer = &mut run["steps"][0];
            writer["status"] = json!("waiting");
            writer.as_object_mut().unwrap().shift_remove("editedFiles");
        });
        Some(scene)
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
    let blames = async |r: &Reviewer<'_>| {
        r.runs(CHECK).await;
        report("FIX", "failed", "command", "")
    };
    let first = scene.reported(blames).await;
    assert!(first.goes_on && !first.passed(), "{}", first.step);
    let question = first.step["reportQuestion"]["problems"].to_string();
    assert!(question.contains("오래된 실패"), "{question}");
    // Then the measurement counts, and the user reads what the reviewer said.
    let second = scene.reported(blames).await;
    assert!(second.passed(), "{}", second.step);
    let proof = scene.proof();
    assert_eq!(proof["status"], "verified");
    assert!(notes(&proof).contains("cart.js:1"), "{proof}");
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
