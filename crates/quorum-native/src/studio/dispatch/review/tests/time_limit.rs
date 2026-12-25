//! A check of the project gets the time that the user allows, and no more.
use super::*;
use std::time::Duration;

/// Takes four seconds after it left a mark.
const SLOW: &str = "import test from 'node:test'; import fs from 'node:fs';
fs.appendFileSync(new URL('runs.log', import.meta.url), 'x');
test('합계', () => new Promise(done => setTimeout(done, 4000)));";

impl Scene {
    fn allow_seconds(&self, seconds: f64) {
        self.change(|room| room["verifyLimit"] = json!(seconds / 60.0));
    }
}

fn detected() -> Option<Scene> {
    let scene = Scene::with_tests(SLOW)?;
    let scripts = json!({"scripts":{"test":CHECK}});
    scene.save("package.json", &scripts.to_string());
    scene.save("runs.log", "");
    Some(scene)
}

#[tokio::test]
async fn a_project_check_that_needs_more_time_is_no_failure() {
    let Some(scene) = Scene::with_project_check(SLOW) else {
        return;
    };
    scene.save("runs.log", "");
    scene.allow_seconds(2.0);
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "not_run", "{result}");
    assert_eq!(result["timedOut"], true);
    let detail = result["detail"].as_str().unwrap();
    assert!(
        detail.contains("2초") && detail.contains("설정"),
        "{detail}"
    );

    scene.allow_seconds(60.0);
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "passed", "{result}");
    assert_eq!(scene.runs(), 2);
}

#[tokio::test]
async fn a_check_that_never_ends_in_time_is_started_once() {
    let Some(scene) = detected() else {
        return;
    };
    scene.allow_seconds(2.0);
    let told = async |scene: &Scene| {
        let work = async |r: &Reviewer<'_>| {
            assert!(r.prompt.contains("npm test") && r.prompt.contains("2초"));
            assert!(r.given().is_none());
            report("BLOCKED", "not_run", "command", "")
        };
        scene.reported(work).await
    };
    let round = told(&scene).await;
    assert!(!round.passed() && !round.goes_on, "{}", round.step);
    let proof = scene.proof();
    assert_eq!(proof["status"], "unverified", "{proof}");
    assert_eq!(proof["cause"], "timeout");
    assert_eq!(proof["open"][0]["command"], "npm test");
    scene.save("cart.js", "two");
    scene.offer().await.unwrap();
    assert_eq!(scene.runs(), 1);

    // More time is a reason to try again.
    scene.allow_seconds(60.0);
    scene.offer().await.unwrap();
    assert_eq!(scene.runs(), 2);
}

#[tokio::test]
async fn the_first_edit_does_not_wait_for_a_slow_check() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.save("cart.test.mjs", SLOW);
    scene.allow_seconds(2.0);
    scene.measure().await.unwrap();
    assert!(scene.run()["testsBefore"].is_null());
    // It would not end in time before the review either.
    scene.write("two");
    scene.offer().await.unwrap();
    assert_eq!(scene.runs(), 1);
}

/// The list, the strip and the tab read the stage. How long it has been running
/// stands beside it.
#[tokio::test]
async fn a_long_check_keeps_its_stage_and_counts_the_minutes() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    scene.save("cart.test.mjs", SLOW);
    // In tests a minute is short.
    let look = async || {
        loop {
            let run = scene.run();
            if run["check"]["minutes"].is_number() {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let seen = async || tokio::time::timeout(Duration::from_secs(20), look()).await;
    scene.allow_seconds(300.0);
    scene.write("two");
    let (offered, run) = tokio::join!(scene.offer(), seen());
    offered.unwrap();
    let run = run.unwrap();
    assert_eq!(run["stage"], "verification");
    let check = &run["check"];
    assert_eq!(
        (&check["command"], &check["limit"]),
        (&json!("npm test"), &json!(5))
    );
    assert!(check["startedAt"].is_string(), "{check}");
    assert_eq!(scene.run()["stage"], "review");
}

/// Every request would start a minute later and learn nothing.
#[tokio::test]
async fn a_slow_check_holds_up_only_the_first_request_of_a_project() {
    let Some(scene) = Scene::mixed(false) else {
        return;
    };
    let next = |id: &str| {
        scene.next_run(id);
        scene.change(|room| {
            let run = room["nativeRun"].as_object_mut().unwrap();
            run.shift_remove("slowCheck");
            run.shift_remove("declaredBefore");
        });
    };
    scene.save("cart.test.mjs", SLOW);
    scene.allow_seconds(2.0);
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 1);
    // Another session of the same project.
    next("two");
    {
        let mut s = scene.app.lock().unwrap();
        let mut other = s.data["rooms"][0].clone();
        other["id"] = json!("other");
        s.data["rooms"].as_array_mut().unwrap().push(other);
        s.review_caches.insert("other".into(), Default::default());
    }
    scene.measure_in("other").await.unwrap();
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 1);
    assert!(scene.run()["testsBefore"].is_null());

    // A file of the check says something else now.
    let scripts = json!({"scripts":{"test":format!("{CHECK} ")}});
    scene.save("package.json", &scripts.to_string());
    next("three");
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 2);
    // A private copy can lack such a file. The project does not wait for that.
    let scripts = json!({"scripts":{"test":CHECK}});
    scene.save("package.json", &scripts.to_string());
    next("again");
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 2);

    // It ends in time after an edit.
    next("four");
    scene.write("two");
    scene.allow_seconds(60.0);
    scene.offer().await.unwrap();
    assert_eq!(scene.runs(), 3);
    next("five");
    scene.measure().await.unwrap();
    assert_eq!(scene.runs(), 4);
    assert!(scene.run()["testsBefore"].is_object());
}

#[tokio::test]
async fn a_reviewer_has_the_time_that_the_user_allows() {
    let Some(scene) = detected() else {
        return;
    };
    scene.allow_seconds(2.0);
    let round = scene
        .reported(async |r| {
            let args = json!({"command":CHECK,"checkId":"work"});
            let checks = r.attempt.checks(r.proofs);
            assert_eq!(checks.run(&args).await, Err("TIMEOUT"));
            // It may ask for more by itself.
            let longer = json!({"command":CHECK,"checkId":"work","timeoutMs":60_000});
            let result = checks.run(&longer).await.unwrap();
            let receipt = result["verification"]["id"].as_str().unwrap();
            report("PASS", "passed", "command", receipt)
        })
        .await;
    assert!(round.passed(), "{}", round.step);
}
