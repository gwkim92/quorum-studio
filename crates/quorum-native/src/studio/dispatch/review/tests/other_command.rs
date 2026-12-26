//! A result with nothing but old failures says something about the check that
//! was measured. It says nothing about any other command, and an item that a
//! report left open beside it stays open until its own command is green.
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
const TOLD: &str = "검토에서 확인하지 못한 항목이 있습니다: 가격을 확인하지 못했습니다.";
/// The same beside a pass that was none of this command, for its sentence says
/// that all is well.
const NO_RESULT: &str =
    "검토에서 확인하지 못한 항목이 있습니다: npm run typecheck의 실행 결과가 없습니다";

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
                    check["onlyFailedBefore"] = json!(blames);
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
fn next_attempt(scene: &Scene) {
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
}

async fn read_again(scene: &Scene) -> Value {
    next_attempt(scene);
    reviewed(scene, None, says("passed", ""), Then::OnlyReads).await
}

/// Nothing is confirmed, nobody has to come, and the card names the item once.
fn left_open(proof: &Value, command: &str) {
    left_open_with(proof, TOLD, command);
}

fn left_open_with(proof: &Value, told: &str, command: &str) {
    assert_eq!(result(proof), ("unverified", "check_failed"), "{proof}");
    assert_eq!(proof["reviewed"], true, "{proof}");
    assert_eq!(proof["open"].as_array().unwrap().len(), 1, "{proof}");
    assert_eq!(proof["open"][0]["evidence"], told, "{proof}");
    assert_eq!(proof["open"][0]["command"], command, "{proof}");
    assert!(!notes(proof).contains(OPEN), "{proof}");
}

/// The run is done, and no word of the item is left.
fn is_done(proof: &Value) {
    assert_eq!(result(proof), ("verified", "none"), "{proof}");
    assert!(!card(proof).contains(OPEN), "{proof}");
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

/// How the first review ends and how the next ones end that only read: the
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
    // A command stands there once, and beside its item if there is one.
    let once = |proof: &Value| card(proof).matches(command).count() == 1;
    assert!(command.is_empty() || once(&first), "{case} {first}");
    // Reading alone settles nothing, however often somebody asks for it.
    let again = [read_again(&scene).await, read_again(&scene).await];
    for again in &again {
        match again["status"] == "verified" {
            true => is_done(again),
            false => assert!(command.is_empty() || once(again), "{case} {again}"),
        }
        if again["reviewed"] == true {
            left_open(again, command);
        }
    }
    let [second, third] = again;
    assert_eq!(result(&second), result(&third), "{case}");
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
            let (Some([first, second]), Some([green, reads])) = (old, green) else {
                return;
            };
            let case = format!("{what}, {then:?}, copy {copy}");
            assert_eq!(first, green, "{case}");
            // The host still waits for a command that it may start.
            let waits = reads.0 != "verified";
            let left = (
                "unverified".into(),
                "check_failed".into(),
                vec![command.into()],
            );
            assert_eq!(second, if waits { reads } else { left }, "{case}");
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

/// A pass that cites the result of one command says nothing about the other one
/// that it names, unless the result is a full pass.
#[tokio::test]
async fn a_pass_beside_an_old_failure_is_about_the_command_that_it_names() {
    for copy in [true, false] {
        for (command, old, open) in [
            (TYPES, true, true),
            (TYPES, false, false),
            ("npm test -- cart.test.mjs", true, true),
            ("npm t", true, false),
            ("", true, false),
        ] {
            let Some(scene) = edited(copy, old).await else {
                return;
            };
            let cites = says("passed", command);
            let proof = reviewed(&scene, None, cites, Then::SaysItAgain).await;
            let told = NO_RESULT.replace(TYPES, command);
            match open {
                true => left_open_with(&proof, &told, command),
                false => is_done(&proof),
            }
        }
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

/// Neither the old failure of the very command that an item names nor a look at
/// the code settles it.
#[tokio::test]
async fn an_old_failure_settles_no_item_about_its_own_check() {
    for copy in [true, false] {
        for status in ["not_run", "failed"] {
            // The host may have refused another command meanwhile.
            let refused = Some((REFUSED, true));
            for (tries, command, then) in [
                (None, TEST, Then::CitesTheResult),
                (None, TEST, Then::OnlyReads),
                (refused, TEST, Then::CitesTheResult),
                (None, "npm t", Then::CitesTheResult),
            ] {
                let Some(scene) = edited(copy, true).await else {
                    return;
                };
                let proof = reviewed(&scene, tries, says(status, command), then).await;
                left_open(&proof, command);
                assert!(notes(&proof).contains(OLD), "{proof}");
                assert_eq!(proof["checks"]["failedBefore"], 1, "{proof}");
            }
        }
    }
}

/// One turn about the measured command that names the old test.
async fn blamed(scene: &Scene, only: &Value, finding: Option<&str>) -> Round {
    let round = scene.reported(async |_| {
        let mut report = report("FIX", "failed", "command", "");
        let check = &mut report["checks"][0];
        check["evidence"] = json!(OPEN);
        check["failedBefore"] = json!([OLD]);
        check["recheckCommand"] = json!(TEST);
        if !only.is_null() {
            check["onlyFailedBefore"] = only.clone();
        }
        let finding = finding.map(|said| json!({"scope":"review","evidence":said}));
        report["findings"] = finding.into_iter().collect();
        report
    });
    round.await
}

/// The names of the old tests excuse an item only together with the word that
/// nothing else is wrong. Without it the host asks, and the answer decides.
#[tokio::test]
async fn an_item_is_an_old_failure_only_by_the_word_of_its_reviewer() {
    let no = json!(false);
    for copy in [true, false] {
        let Some(scene) = edited(copy, true).await else {
            return;
        };
        assert!(blamed(&scene, &json!(true), None).await.passed());
        let proof = scene.proof();
        assert_eq!(result(&proof), ("verified", "none"), "{proof}");
        let note = format!("검토자가 작업 전부터 실패한 테스트 때문이라고 본 항목: {OPEN}");
        assert!(notes(&proof).contains(&note), "{proof}");
        assert!(notes(&proof).contains(OLD), "{proof}");

        // Older reports do not have the field, and no other value counts.
        for only in [&no, &Value::Null, &json!("true")] {
            let asked = async || {
                let scene = edited(copy, true).await.unwrap();
                let first = blamed(&scene, only, None).await;
                assert!(first.goes_on && !first.wants_repairs(), "{}", first.step);
                assert!(first.step["reportQuestion"].is_object(), "{}", first.step);
                scene
            };
            // It says the same again, so it means a defect.
            let scene = asked().await;
            assert!(blamed(&scene, only, None).await.wants_repairs());
            let proof = scene.proof();
            assert_eq!(result(&proof), ("failed", "defect"), "{proof}");
            assert_eq!(proof["open"][0]["evidence"], OPEN, "{proof}");
            assert!(!notes(&proof).contains(OPEN), "{proof}");
            // It takes the result of the host or changes its word. The item was
            // open, and nobody has run anything else.
            let scene = asked().await;
            let round = scene.review(async |r| r.receipt()).await;
            assert!(round.passed(), "{}", round.step);
            left_open(&scene.proof(), TEST);
            let scene = asked().await;
            assert!(blamed(&scene, &json!(true), None).await.passed());
            left_open(&scene.proof(), TEST);
        }
    }
}

/// One sentence stands on the card once, as what it says at worst.
#[tokio::test]
async fn an_item_that_was_taken_out_never_repeats_an_open_one() {
    for copy in [true, false] {
        for (finding, repeated) in [
            (OPEN, true),
            ("가격을 확인하지 못했습니다.\ncart.js:1", true),
            ("가격을 확인하지 못했습니다. cart.js:1", true),
            ("cart.js:1 가격이 다릅니다.", false),
        ] {
            let Some(scene) = edited(copy, true).await else {
                return;
            };
            let round = blamed(&scene, &json!(true), Some(finding)).await;
            assert!(round.wants_repairs(), "{}", round.step);
            let proof = scene.proof();
            assert_eq!(result(&proof), ("failed", "defect"), "{proof}");
            assert_eq!(!notes(&proof).contains(OPEN), repeated, "{proof}");
        }
    }
}

/// Only its own command settles it, by a full pass on these files.
#[tokio::test]
async fn an_open_item_ends_by_a_green_result_of_its_own_command() {
    for copy in [true, false] {
        for (runs, exit) in [
            (TYPES, "exit 0"),
            (TYPES, "exit 2"),
            ("npm run lint", "exit 0"),
        ] {
            let Some(scene) = edited(copy, true).await else {
                return;
            };
            let first = says("passed", TYPES);
            let first = reviewed(&scene, None, first, Then::SaysItAgain).await;
            for proof in [first, read_again(&scene).await, read_again(&scene).await] {
                left_open_with(&proof, NO_RESULT, TYPES);
            }
            next_attempt(&scene);
            scripts(
                &scene,
                &json!({"test":CHECK,"typecheck":exit,"lint":"exit 0"}),
            );
            let round = scene.review(async |r| {
                r.runs(runs).await;
                None
            });
            round.await;
            let proof = scene.proof();
            match (runs, exit) {
                (TYPES, "exit 0") => is_done(&proof),
                (TYPES, _) => {
                    assert_ne!(proof["status"], "verified", "{proof}");
                    assert!(card(&proof).contains(TYPES), "{proof}");
                }
                _ => left_open_with(&proof, NO_RESULT, TYPES),
            }
        }
    }
}

/// The card cuts the text of a long command and shows none with a secret. Its
/// green result settles the item all the same, and no other one does.
#[tokio::test]
async fn an_item_about_a_command_without_its_whole_text_ends_by_its_result() {
    let long = format!("npm run test:unit -- {}", ["cart.js"; 25].join(" "));
    let secret = "npm run test:unit -- --grep=pin_secret=Inv1ntedZq7kP9wLx1";
    for (copy, command) in [
        (true, &*long),
        (false, &long),
        (true, secret),
        (false, secret),
    ] {
        for (runs, settled) in [
            (command.to_owned(), true),
            (command.replacen(" -- ", "  --  ", 1), true),
            (format!("{command}2"), false),
        ] {
            let Some(scene) = edited(copy, true).await else {
                return;
            };
            let asked = scene.reported(async |_| {
                let mut said = report("BLOCKED", "not_run", "command", "");
                said["checks"][0]["recheckCommand"] = json!(command);
                said["checks"][0]["evidence"] = json!(OPEN);
                said
            });
            asked.await;
            assert_ne!(scene.proof()["status"], "verified", "{}", scene.proof());
            let kept = scene.run()["redChecks"]["reported"].to_string();
            assert!(!kept.contains(command), "{kept}");
            next_attempt(&scene);
            scene.change(|room| {
                let step = room["nativeRun"]["steps"][1].as_object_mut().unwrap();
                step.shift_remove("pendingVerification");
            });
            scripts(&scene, &json!({"test":CHECK,"test:unit":"true"}));
            let round = scene.review(async |r| {
                r.runs(&runs).await;
                None
            });
            assert!(round.await.passed(), "{runs} {}", scene.proof());
            let (proof, stored) = (scene.proof(), scene.run().to_string());
            match settled {
                true => is_done(&proof),
                false => assert!(card(&proof).contains(OPEN), "{runs} {proof}"),
            }
            assert!(!stored.contains("Inv1nted"), "{stored}");
        }
    }
}

/// A row for a check that nobody asked for. The host asks about it, and the
/// answer leaves it out. Without an old failure the next look at the code counts
/// like every other one.
#[tokio::test]
async fn an_item_with_an_unknown_id_stays_open_if_the_answer_drops_it() {
    for (copy, old) in [(false, true), (true, true), (false, false), (true, false)] {
        for (status, command) in [("not_run", TYPES), ("not_run", ""), ("failed", TYPES)] {
            let Some(scene) = edited(copy, old).await else {
                return;
            };
            let round = scene.reported(async |_| {
                let mut said = report("PASS", "passed", "inspection", "");
                let row = json!({"id":"typecheck","status":status,"basis":"command",
                    "evidence":OPEN,"recheckCommand":command});
                said["checks"].as_array_mut().unwrap().push(row);
                said
            });
            assert!(round.await.goes_on, "{}", scene.proof());
            let round = scene.review(async |_| None).await;
            assert!(round.passed(), "{}", round.step);
            left_open(&scene.proof(), command);
            let again = read_again(&scene).await;
            match old {
                true => left_open(&again, command),
                false => is_done(&again),
            }
        }
    }
}

/// Beside green tests only the item with the unknown ID is open. A finding that
/// the reviewer takes back is a note there.
#[tokio::test]
async fn an_item_with_an_unknown_id_opens_nothing_else_beside_green_tests() {
    for old in [true, false] {
        let Some(scene) = edited(false, old).await else {
            return;
        };
        let round = scene.reported(async |_| {
            let mut said = report("PASS", "passed", "inspection", "");
            said["findings"] = json!([{"scope":"review","evidence":"cart.js:1"}]);
            let row = json!({"id":"typecheck","status":"not_run","evidence":OPEN,
                "recheckCommand":TYPES});
            said["checks"].as_array_mut().unwrap().push(row);
            said
        });
        assert!(round.await.goes_on, "{}", scene.proof());
        assert!(scene.review(async |_| None).await.passed());
        let proof = scene.proof();
        let open = proof["open"].to_string();
        assert!(open.contains(OPEN), "{proof}");
        assert_eq!(open.contains("cart.js:1"), old, "{proof}");
        assert_eq!(notes(&proof).contains("cart.js:1"), !old, "{proof}");
    }
}

/// Nobody has changed anything since the finding, whether the reviewer takes it
/// back or a later review passes over it.
#[tokio::test]
async fn a_finding_beside_an_old_failure_is_an_open_item() {
    for (copy, old) in [(false, true), (true, true), (false, false), (true, false)] {
        for verdict in ["PASS", "FIX"] {
            let Some(scene) = edited(copy, old).await else {
                return;
            };
            let round = scene.reported(async |_| {
                let mut said = report(verdict, "passed", "inspection", "");
                said["findings"] = json!([{"scope":"review","evidence":OPEN}]);
                said
            });
            assert_eq!(round.await.goes_on, verdict == "PASS", "{}", scene.proof());
            if verdict == "FIX" {
                next_attempt(&scene);
            }
            let round = scene.review(async |_| None).await;
            assert!(round.passed(), "{}", round.step);
            let proof = scene.proof();
            match old {
                true => left_open(&proof, ""),
                false => assert_eq!(result(&proof), ("verified", "none"), "{proof}"),
            }
            let again = read_again(&scene).await;
            match old {
                true => left_open(&again, ""),
                false => is_done(&again),
            }
        }
    }
}

/// The host refuses this command and names it nowhere.
#[tokio::test]
async fn a_command_that_nobody_may_show_leaves_its_item_open() {
    let hidden = "npm run test:e2e -- --password=q8Zk2LmN4pRtVx7";
    for copy in [true, false] {
        let Some(scene) = edited(copy, true).await else {
            return;
        };
        let tries = Some((hidden, true));
        reviewed(&scene, tries, says("not_run", TEST), Then::SaysItAgain).await;
        left_open(&read_again(&scene).await, TEST);
        assert!(!scene.run().to_string().contains("q8Zk2LmN4pRtVx7"));
    }
}

/// Whatever way the reviewer takes from an open item to a pass. Here it is asked
/// for its verdict and then only reads.
#[tokio::test]
async fn an_item_that_was_open_never_ends_as_passed_without_a_word() {
    for (copy, old) in [(false, true), (true, true), (false, false), (true, false)] {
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
            // The next review only reads the same change.
            for proof in [scene.proof(), read_again(&scene).await] {
                match old {
                    true => left_open(&proof, ""),
                    false => is_done(&proof),
                }
                assert!(!card(&proof).contains("두 번째 줄"), "{proof}");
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
