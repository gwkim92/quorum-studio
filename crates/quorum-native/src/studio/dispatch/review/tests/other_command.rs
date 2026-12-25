//! A result with nothing but old failures says something about the check that
//! was measured. It says nothing about any other command, so a report about one
//! ends as it does beside a green result.
use super::handed_over::{TEST, result};
use super::private_copy::{NEEDS_ENV, begins, card, scripts};
use super::*;

const TYPES: &str = "npm run typecheck";
/// The host starts no command of this form.
const REFUSED: &str = "node tools/types.mjs";
const OLD: &str = "설정 (cart.test.mjs)";

/// What the reviewer says about its only item.
#[derive(Clone, Copy)]
struct Says {
    status: &'static str,
    command: &'static str,
    /// Also puts it down to the test that failed before the run.
    blames: bool,
}

const fn says(status: &'static str, command: &'static str) -> Says {
    Says {
        status,
        command,
        blames: false,
    }
}

/// What it says when the review goes on.
#[derive(Clone, Copy, Debug)]
enum Then {
    CitesTheResult,
    OnlyReads,
    SaysItAgain,
}

/// A run after its edit. The check of the project is green, or it fails only as
/// it did before.
async fn edited(copy: bool, old: bool) -> Option<Scene> {
    let green = NEEDS_ENV.replace("'.env'", "'cart.js'");
    let tests = if old { NEEDS_ENV } else { &green };
    let scene = begins(copy, tests, CHECK).await?;
    scripts(&scene, &json!({"test":CHECK,"typecheck":"exit 2"}));
    scene.write("two");
    Some(scene)
}

/// All turns of one review.
async fn reviewed(scene: &Scene, tries: Option<&str>, first: Says, then: Then) -> Value {
    let mut id = None;
    let mut turn = 0;
    loop {
        let round = scene
            .reported(async |r| {
                if let Some(command) = tries {
                    let args = json!({"command":command,"checkId":"work"});
                    let ended = r.attempt.checks(r.proofs).run(&args).await;
                    assert_eq!(ended.err(), Some("PERMISSION_REQUIRED"));
                }
                id = r.receipt().or(id.take());
                let id = id.as_deref().unwrap();
                let Says {
                    status,
                    command,
                    blames,
                } = first;
                let mut said = match (then, turn) {
                    (_, 0) | (Then::SaysItAgain, _) => {
                        let verdict = match status {
                            "passed" => "PASS",
                            _ => "BLOCKED",
                        };
                        let cited = if status == "passed" { id } else { "" };
                        report(verdict, status, "command", cited)
                    }
                    (Then::CitesTheResult, _) => report("PASS", "passed", "command", id),
                    (Then::OnlyReads, _) => report("PASS", "passed", "inspection", ""),
                };
                let check = &mut said["checks"][0];
                if check["status"] == status {
                    check["recheckCommand"] = json!(command);
                    check["failedBefore"] = if blames { json!([OLD]) } else { json!([]) };
                }
                said
            })
            .await;
        turn += 1;
        assert!(turn < 6, "{}", round.step);
        if !round.goes_on {
            return scene.proof();
        }
    }
}

/// The user asks for another review of the same change.
async fn read_again(scene: &Scene) -> Value {
    scene.change(|room| {
        let run = &mut room["nativeRun"];
        workflow::renew(run, json!(format!("{} again", run["id"])));
        let step = run["steps"][1].as_object_mut().unwrap();
        for key in [
            "reviewCorrection",
            "reportQuestion",
            "reviewStats",
            "reviewStop",
        ] {
            step.shift_remove(key);
        }
    });
    reviewed(scene, None, says("passed", ""), Then::OnlyReads).await
}

fn commands(proof: &Value) -> Vec<&str> {
    let open = proof["open"].as_array().unwrap().iter();
    open.map(|item| item["command"].as_str().unwrap()).collect()
}

/// A report about another command than the measured one, and that command.
#[derive(Clone, Copy)]
struct Case {
    what: &'static str,
    tries: Option<&'static str>,
    first: Says,
    command: &'static str,
}

/// How the first review ends and how the next one ends that only reads: the
/// state, its cause and the open commands.
type Ends = [(String, String, Vec<String>); 2];

async fn ends(copy: bool, old: bool, case: Case, then: Then) -> Option<Ends> {
    let Case {
        what,
        tries,
        first,
        command,
    } = case;
    let case = format!("{what}, {then:?}, copy {copy}, old {old}");
    let scene = edited(copy, old).await?;
    let first = reviewed(&scene, tries, first, then).await;
    assert_eq!(first["status"], "unverified", "{case} {first}");
    assert_eq!(commands(&first), [command], "{case} {first}");
    // Reading alone can end the next one. The card still says what is left.
    let second = read_again(&scene).await;
    assert!(card(&second).contains(command), "{case} {second}");
    // Once, and beside its item if there is one.
    let twice = |proof: &Value| card(proof).matches(command).count() != 1;
    assert!(!twice(&first) && !twice(&second), "{case} {first} {second}");
    Some([first, second].map(|proof| {
        let (status, cause) = result(&proof);
        let open = commands(&proof).into_iter().map(str::to_owned);
        (status.to_owned(), cause.to_owned(), open.collect())
    }))
}

/// The principle, for every report about another command.
async fn an_old_failure_is_no_milder_than_a_pass(copy: bool, answers: [Then; 2]) {
    let blamed = Says {
        blames: true,
        ..says("failed", TYPES)
    };
    let refused = Some(REFUSED);
    for (what, tries, first, command) in [
        ("refused", refused, says("not_run", REFUSED), REFUSED),
        ("refused, no name", refused, says("not_run", ""), REFUSED),
        ("never tried", None, says("not_run", TYPES), TYPES),
        ("red in its own shell", None, says("failed", TYPES), TYPES),
        ("red, and refused", None, says("failed", REFUSED), REFUSED),
        ("as before the run", None, blamed, TYPES),
    ] {
        let case = Case {
            what,
            tries,
            first,
            command,
        };
        for then in answers {
            let (old, green) =
                tokio::join!(ends(copy, true, case, then), ends(copy, false, case, then));
            assert_eq!(old, green, "{what}, {then:?}, copy {copy}");
        }
    }
}

#[tokio::test]
async fn an_old_failure_says_nothing_about_another_command() {
    an_old_failure_is_no_milder_than_a_pass(false, [Then::CitesTheResult, Then::OnlyReads]).await;
}

#[tokio::test]
async fn an_old_failure_in_a_copy_says_nothing_about_another_command() {
    an_old_failure_is_no_milder_than_a_pass(true, [Then::CitesTheResult, Then::SaysItAgain]).await;
}

/// The host has a complete result, and a report that rests on it is proven, also
/// if it names another command beside it. That is so with a green one, too.
#[tokio::test]
async fn a_result_that_the_report_cites_proves_what_it_says() {
    for old in [true, false] {
        let Some(scene) = edited(false, old).await else {
            return;
        };
        let cites = says("passed", TYPES);
        let proof = reviewed(&scene, None, cites, Then::SaysItAgain).await;
        assert_eq!(result(&proof), ("verified", "none"), "{old} {proof}");
    }
}

/// The question of the host is about the command that it has measured.
#[tokio::test]
async fn a_report_about_the_measured_check_still_ends_by_its_result() {
    for copy in [true, false] {
        for status in ["not_run", "failed"] {
            // The host may have refused another command meanwhile.
            for (tries, command) in [(None, TEST), (Some(REFUSED), TEST), (None, "")] {
                let Some(scene) = edited(copy, true).await else {
                    return;
                };
                let first = says(status, command);
                let proof = reviewed(&scene, tries, first, Then::CitesTheResult).await;
                let case = format!("{status} {command} {tries:?} {proof}");
                assert_eq!(result(&proof), ("verified", "none"), "{case}");
                assert!(notes(&proof).contains(OLD), "{case}");
            }
        }
    }
}

/// Nobody waits for tests that the project does not have, and a run that is done
/// has already said what did not run.
#[tokio::test]
async fn a_project_without_tests_keeps_no_test_open() {
    let defect = json!([{"scope":"work","evidence":"cart.js:1 배송비에도 할인이 적용됩니다."}]);
    for (command, findings) in [(TEST, defect), ("npm run test:unit", json!([]))] {
        let found = findings != json!([]);
        let scene = match found {
            true => Scene::with_tests(NEEDS_ENV),
            // Nobody may run tests here.
            false => Some(Scene::new()),
        };
        let Some(scene) = scene else {
            return;
        };
        scene.save("package.json", r#"{"name":"shop"}"#);
        let round = scene
            .reported(async |_| {
                let verdict = if found { "FIX" } else { "BLOCKED" };
                let mut said = report(verdict, "not_run", "command", "");
                said["checks"][0]["recheckCommand"] = json!(command);
                said["findings"] = findings;
                said
            })
            .await;
        assert_eq!(round.passed(), !found, "{}", round.step);
        assert!(card(&scene.proof()).contains(command), "{}", scene.proof());
        assert!(scene.review(async |_| None).await.passed());
        let proof = scene.proof();
        assert_eq!(result(&proof), ("verified", "none"), "{proof}");
        assert!(notes(&proof).contains("찾지 못했습니다"), "{proof}");
        assert!(!card(&proof).contains(command), "{proof}");
    }
}
