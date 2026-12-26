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
const NO_RESULT: &str = "검토에서 확인하지 못한 항목이 있습니다: 검토자가 npm run typecheck 검사를 통과로 보고했지만 근거는 다른 검사의 결과입니다";
const TAKEN_BACK: &str = "검토자가 다시 확인하고 철회한 지적: ";
const EARLIER: &str = "이전 검토에만 나온 지적: ";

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
    // Beside green tests nobody may say that a check has failed.
    let old = proof["checks"]["failedBefore"].is_number();
    let cause = if old {
        "check_failed"
    } else {
        "report_incomplete"
    };
    assert_eq!(result(proof), ("unverified", cause), "{proof}");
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

/// The host has run the command: with nothing but the old failure, before an edit,
/// or green on the same files. So the card may not say that it has no result.
#[tokio::test]
async fn the_words_about_a_pass_are_true_if_the_host_ran_the_command() {
    let file = "node --test cart.test.mjs";
    for (command, edits) in [(file, false), (TYPES, true), (TYPES, false)] {
        for copy in [true, false] {
            let Some(scene) = edited(copy, true).await else {
                return;
            };
            if command == TYPES {
                scripts(&scene, &json!({"test":CHECK,"typecheck":"true"}));
                let round = scene.review(async |r| {
                    assert_eq!(r.runs(command).await["ok"], true);
                    None
                });
                assert!(round.await.passed(), "{}", scene.proof());
                next_attempt(&scene);
                if edits {
                    scene.write("three");
                }
            }
            let round = scene.reported(async |r| {
                if command == file {
                    assert_eq!(r.runs(command).await["exitCode"], 1);
                }
                r.runs(CHECK).await;
                let mut said = report("PASS", "passed", "command", &r.receipt().unwrap());
                said["checks"][0]["recheckCommand"] = json!(command);
                said
            });
            assert!(round.await.passed(), "{}", scene.proof());
            left_open_with(&scene.proof(), &NO_RESULT.replace(TYPES, command), command);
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
            // It has just passed, or it stands beside the open item.
            let missing = "결과를 확인하지 못한 프로젝트 검사";
            assert!(!notes(&proof).contains(missing), "{runs} {proof}");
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
            let proof = scene.proof();
            left_open(&proof, command);
            assert_eq!(proof["checks"]["failedBefore"].is_number(), old, "{proof}");
            let again = read_again(&scene).await;
            match (old, status) {
                (true, _) => left_open(&again, command),
                (_, "failed") => assert!(notes(&again).contains(EARLIER), "{again}"),
                _ => is_done(&again),
            }
        }
    }
}

/// Only the item with the unknown ID is open. A finding that the reviewer takes
/// back is a note, whatever failed before the run.
#[tokio::test]
async fn an_item_with_an_unknown_id_opens_nothing_else() {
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
        assert!(
            open.contains(OPEN) && !open.contains("cart.js:1"),
            "{proof}"
        );
        assert!(notes(&proof).contains(TAKEN_BACK), "{proof}");
        assert!(notes(&proof).contains("cart.js:1"), "{proof}");
    }
}

/// Whether the reviewer takes it back, another repair comes to nothing or a later
/// review passes over it: no file is known to have changed since the finding, so
/// the run is done and the card tells of it. Only an answer to the question of the
/// host takes it back, for the repair can be in a file that Git does not list. A
/// changed file answers it.
#[tokio::test]
async fn a_finding_that_is_gone_without_an_edit_is_a_note() {
    let finds = async |scene: &Scene, verdict: &str| {
        let round = scene.reported(async |_| {
            let mut said = report(verdict, "passed", "inspection", "");
            said["findings"] = json!([{"scope":"review","evidence":OPEN}]);
            said
        });
        round.await
    };
    let tells = |proof: &Value, how: &str| {
        assert_eq!(result(proof), ("verified", "none"), "{proof}");
        let said = notes(proof);
        assert_eq!(said.matches(OPEN).count(), 1, "{proof}");
        assert!(said.contains(&format!("{how}{OPEN}")), "{proof}");
    };
    for (copy, old) in [(false, true), (true, true), (false, false), (true, false)] {
        for verdict in ["PASS", "FIX"] {
            for repair in ["", "nothing", "a file"] {
                let Some(scene) = edited(copy, old).await else {
                    return;
                };
                let asked = finds(&scene, verdict).await.goes_on;
                assert_eq!(asked, verdict == "PASS", "{}", scene.proof());
                // The finding itself is on the card for as long as it stands.
                assert!(!notes(&scene.proof()).contains(OPEN), "{}", scene.proof());
                if !asked || !repair.is_empty() {
                    next_attempt(&scene);
                }
                if repair == "a file" {
                    scene.write("three");
                }
                if !repair.is_empty() {
                    scene.change(|room| {
                        let files = match (copy, repair) {
                            (true, _) => Value::Null,
                            (_, "nothing") => json!([]),
                            _ => json!([{"path":"cart.js","status":"M"}]),
                        };
                        let step = json!({"stepId":"repair1","role":"work","agent":"claude",
                            "write":true,"status":"done","editedFiles":files});
                        room["nativeRun"]["steps"]
                            .as_array_mut()
                            .unwrap()
                            .push(step);
                    });
                }
                let answer = asked && repair.is_empty();
                for how in [if answer { TAKEN_BACK } else { EARLIER }, EARLIER] {
                    let round = scene.review(async |_| None).await;
                    assert!(round.passed(), "{}", round.step);
                    match repair {
                        "a file" => is_done(&scene.proof()),
                        _ => tells(&scene.proof(), how),
                    }
                    next_attempt(&scene);
                }
            }
        }
    }
}

/// The user can answer it, too, and no step of the run tells of that. And the
/// next report can name the same defect in other words.
#[tokio::test]
async fn a_finding_that_nobody_took_back_is_no_such_note() {
    for old in [true, false] {
        for by_hand in [true, false] {
            let Some(scene) = edited(false, old).await else {
                return;
            };
            let finds = async |said: &str| {
                let round = scene.reported(async |_| {
                    let mut report = report("FIX", "passed", "inspection", "");
                    report["findings"] = json!([{"scope":"review","evidence":said}]);
                    report
                });
                round.await;
            };
            finds(OPEN).await;
            next_attempt(&scene);
            if by_hand {
                scene.write("three");
                assert!(scene.review(async |_| None).await.passed());
                is_done(&scene.proof());
            } else {
                finds("cart.js:1 가격이 다릅니다.").await;
                let proof = scene.proof();
                assert_eq!(result(&proof), ("failed", "defect"), "{proof}");
                let said = notes(&proof);
                assert!(
                    !said.contains(TAKEN_BACK) && !said.contains(EARLIER),
                    "{proof}"
                );
            }
        }
    }
}
