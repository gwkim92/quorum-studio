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
/// Why the reviewer leaves its item open.
const OPEN: &str = "가격을 확인하지 못했습니다.";
/// What the card says if a later turn calls such an item passed.
const TOLD: &str = "검토 중에 확인하지 못했다고 보고한 항목: 가격을 확인하지 못했습니다.";

/// A command that the reviewer starts, and whether it says for which item.
type Tries = Option<(&'static str, bool)>;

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
async fn reviewed(scene: &Scene, tries: Tries, first: Says, then: Then) -> Value {
    let mut id = None;
    let mut turn = 0;
    loop {
        let round = scene
            .reported(async |r| {
                if let Some((command, tied)) = tries {
                    let mut args = json!({"command":command});
                    if tied {
                        args["checkId"] = json!("work");
                    }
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
                    (Then::OnlyReads, _) if turn > 0 || status == "passed" => {
                        report("PASS", "passed", "inspection", "")
                    }
                    (_, 0) | (Then::SaysItAgain, _) => {
                        let verdict = match status {
                            "passed" => "PASS",
                            _ => "BLOCKED",
                        };
                        let cited = if status == "passed" { id } else { "" };
                        report(verdict, status, "command", cited)
                    }
                    _ => report("PASS", "passed", "command", id),
                };
                let check = &mut said["checks"][0];
                if check["status"] == status {
                    check["recheckCommand"] = json!(command);
                    check["failedBefore"] = if blames { json!([OLD]) } else { json!([]) };
                    check["evidence"] = json!(OPEN);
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

fn starts_tests(command: &str) -> bool {
    command.contains(" test")
}

fn commands(proof: &Value) -> Vec<&str> {
    let open = proof["open"].as_array().unwrap().iter();
    open.map(|item| item["command"].as_str().unwrap()).collect()
}

/// A report about another command than the measured one, and that command.
#[derive(Clone, Copy)]
struct Case {
    what: &'static str,
    tries: Tries,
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
    // Reading alone can end the next one. The card still says what is left, but
    // for a file that a green result of all tests has answered.
    let second = read_again(&scene).await;
    let silent = second["status"] == "verified" && !notes(&second).contains(TOLD);
    assert!(!silent || !old && starts_tests(command), "{case} {second}");
    // A command stands there once, and beside its item if there is one.
    let once = |proof: &Value| card(proof).matches(command).count() == 1;
    let named = command.is_empty() || once(&first) && once(&second);
    assert!(named, "{case} {first} {second}");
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
    let (tied, loose) = (Some((REFUSED, true)), Some((REFUSED, false)));
    let [file, flag, pnpm, yarn] = [
        "npm test -- cart.test.mjs",
        "npm test -- --test-concurrency=1",
        "pnpm test -- cart.test.mjs",
        "yarn test cart.test.mjs",
    ];
    for (what, tries, first, command) in [
        ("refused", tied, says("not_run", REFUSED), REFUSED),
        ("refused, no name", tied, says("not_run", ""), ""),
        ("refused for no item", loose, says("not_run", ""), ""),
        ("never tried", None, says("not_run", TYPES), TYPES),
        ("red in its own shell", None, says("failed", TYPES), TYPES),
        ("red, and refused", None, says("failed", REFUSED), REFUSED),
        ("as before the run", None, blamed, TYPES),
        ("one file is red", None, says("failed", file), file),
        ("one file", None, says("not_run", file), file),
        ("a flag", None, says("not_run", flag), flag),
        ("a file for pnpm", None, says("not_run", pnpm), pnpm),
        ("a file for yarn", None, says("not_run", yarn), yarn),
        ("red without a name", None, says("failed", ""), ""),
        ("without a name", None, says("not_run", ""), ""),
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

/// The host completes a claim without an ID by its own record of this call. For
/// a part of the tests an old failure is no record, so the host asks.
#[tokio::test]
async fn an_old_failure_is_no_record_of_a_part() {
    for (command, old, asks) in [
        ("npm t", true, false),
        ("npm test -- cart.test.mjs", true, true),
        ("npm test -- cart.test.mjs", false, false),
    ] {
        let Some(scene) = edited(false, old).await else {
            return;
        };
        let round = scene.reported(async |_| {
            let mut said = report("PASS", "passed", "command", "");
            said["checks"][0]["recheckCommand"] = json!(command);
            said
        });
        let round = round.await;
        assert_eq!(round.goes_on, asks, "{command} {old} {}", round.step);
        assert_eq!(round.passed(), !asks, "{command} {old} {}", round.step);
    }
}

/// The question of the host is about the command that it has measured.
#[tokio::test]
async fn a_report_about_the_measured_check_still_ends_by_its_result() {
    for copy in [true, false] {
        for status in ["not_run", "failed"] {
            // The host may have refused another command meanwhile.
            let refused = Some((REFUSED, true));
            for (tries, command) in [
                (None, TEST),
                (refused, TEST),
                (None, "npm run test"),
                (None, "npm t"),
            ] {
                let Some(scene) = edited(copy, true).await else {
                    return;
                };
                let first = says(status, command);
                let proof = reviewed(&scene, tries, first, Then::CitesTheResult).await;
                let case = format!("{status} {command} {tries:?} {proof}");
                assert_eq!(result(&proof), ("verified", "none"), "{case}");
                assert!(notes(&proof).contains(OLD), "{case}");
                // The result of this very command stands behind it.
                assert!(!notes(&proof).contains(TOLD), "{case}");
            }
        }
    }
}

/// Whatever way the reviewer takes from an open item to a pass, the card says
/// that it was open. Here it is asked for its verdict and then only reads.
#[tokio::test]
async fn an_item_that_was_open_never_ends_as_passed_without_a_word() {
    for (copy, old) in [(false, true), (true, true), (false, false)] {
        for (status, cites) in [("not_run", false), ("not_run", true), ("failed", false)] {
            let Some(scene) = edited(copy, old).await else {
                return;
            };
            let mut id = None;
            let round = scene.reported(async |r| {
                id = r.receipt();
                let mut said = report("HOLD", status, "command", "");
                said["checks"][0]["evidence"] = json!(format!("{OPEN}\n두 번째 줄"));
                said
            });
            assert!(round.await.goes_on, "{}", scene.proof());
            let round = scene.reported(async |_| match id.filter(|_| cites) {
                Some(id) => report("PASS", "passed", "command", &id),
                None => report("PASS", "passed", "inspection", ""),
            });
            assert!(round.await.passed(), "{}", scene.proof());
            let proof = scene.proof();
            let case = format!("{copy} {old} {status} {cites} {proof}");
            assert_eq!(result(&proof), ("verified", "none"), "{case}");
            // A green result says more than the reviewer did before.
            let told = |proof: &Value| notes(proof).contains(TOLD);
            assert_eq!(told(&proof), old || !cites, "{case}");
            assert!(!card(&proof).contains("두 번째 줄"), "{case}");
            // The next review only reads the same change.
            let again = read_again(&scene).await;
            assert_eq!(told(&again), old || !cites, "{case} {again}");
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
