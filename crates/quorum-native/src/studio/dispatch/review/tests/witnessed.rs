//! The project's own check when Codex runs it in its own shell.
use super::handed_over::{TEST, declare_tests, not_run, result};
use super::*;
use classic::integrations::Gate;
use std::time::{Duration, SystemTime};
use workflow::Witness;

const LINE: &str = "/bin/zsh -lc 'npm test'";
const TOLD: &str = "코덱이 자기 셸에서";
/// The host needs a moment to look at the files.
const LOOK: Duration = Duration::from_millis(100);
/// Between an edit and the next command a model thinks.
const THOUGHT: Duration = Duration::from_millis(550);

/// What Node.js prints for these tests.
fn printed(marks: &[(&str, &str)]) -> String {
    let count = |mark: &str| marks.iter().filter(|(own, _)| *own == mark).count();
    let mut text = "\n> shop@1.0.0 test\n> node --test\n\n".to_owned();
    for (mark, name) in marks {
        let reason = if *mark == "﹣" { " # SKIP" } else { "" };
        text.push_str(&format!("{mark} {name} (0.5ms){reason}\n"));
    }
    let (passed, failed, skipped) = (count("✔"), count("✖"), count("﹣"));
    text + &format!(
        "ℹ tests {}\nℹ suites 0\nℹ pass {passed}\nℹ fail {failed}\nℹ cancelled 0\nℹ skipped {skipped}\nℹ todo 0\nℹ duration_ms 41.5\n",
        marks.len()
    )
}

fn passes() -> String {
    printed(&[("✔", "합계"), ("✔", "할인")])
}

/// Codex at work, with a shell that the host cannot start.
struct Shell<'a> {
    scene: &'a Scene,
    witness: &'a Witness,
    gate: Gate,
    prompt: String,
}

impl Shell<'_> {
    fn starts(&self, line: &str) -> String {
        self.started(line, &self.scene.project, SystemTime::now())
    }

    fn started(&self, line: &str, cwd: &Path, start: SystemTime) -> String {
        let id = uuid();
        self.witness
            .started(&id, line, cwd.to_str().unwrap(), start);
        id
    }

    async fn runs(&self, line: &str, exit: i64, output: &str) {
        let id = self.starts(line);
        self.witness.ended(&id, exit, output, &self.gate);
    }

    async fn passes(&self) {
        self.runs(LINE, 0, &passes()).await;
    }
}

impl Reviewer<'_> {
    /// The read-only shell of Codex, and the ID that the host promises for the
    /// result of the project check.
    fn shell(&self) -> (Shell<'_>, String) {
        let gate = Gate::open(&self.scene.app, "one", 1, &self.scene.project, false);
        let (_, promise) = self
            .prompt
            .split_once("읽기 전용 셸에서 이 명령을")
            .unwrap();
        let (_, id) = promise.split_once("verificationId에 ").unwrap();
        let shell = Shell {
            scene: self.scene,
            witness: self.witness.unwrap(),
            gate: gate.unwrap().unwrap(),
            prompt: self.prompt.clone(),
        };
        (shell, id.split_once("를 넣으세요").unwrap().0.to_owned())
    }
}

impl Scene {
    /// Codex reads what somebody else changed.
    fn read_by_codex() -> Self {
        let scene = Self::untested();
        scene.change(|room| {
            let steps = &mut room["nativeRun"]["steps"];
            steps[0]["agent"] = json!("claude");
            steps[1]["agent"] = json!("codex");
        });
        scene
    }

    /// A project with tests that nobody may run on the host.
    fn untested() -> Self {
        let scene = Self::new();
        declare_tests(&scene);
        std::thread::sleep(THOUGHT);
        scene
    }

    /// One turn of Codex. Returns what is known about its own check.
    async fn codex(&self, during: impl AsyncFnOnce(&Shell<'_>)) -> Value {
        self.change(|room| room["nativeRun"]["steps"][0]["status"] = json!("running"));
        let run = self.run();
        let attempt = self.attempt(&run, 0);
        let source = attempt.watch_source().await.unwrap();
        let mut prompt = String::new();
        let witness = attempt.witness(&source, &mut prompt).await;
        let gate = Gate::open(&self.app, "one", 0, &self.project, true);
        during(&Shell {
            scene: self,
            witness: witness.as_deref().unwrap(),
            gate: gate.unwrap().unwrap(),
            prompt,
        })
        .await;
        let store = self.project.with_file_name("undo.json");
        attempt
            .finish_snapshot(Some(Err("GIT")), &source, &store, &Default::default())
            .await
            .unwrap();
        let reports = local::Reports::default();
        attempt.keep_witnessed(witness, &reports).await.unwrap();
        self.change(|room| room["nativeRun"]["steps"][0]["status"] = json!("done"));
        self.run()["steps"][0]["agentCheck"].clone()
    }

    async fn edits(&self, name: &str, text: &str) {
        self.save(name, text);
        tokio::time::sleep(THOUGHT).await;
    }
}

#[tokio::test]
async fn a_check_that_codex_ran_reaches_the_reviewer_as_proof() {
    let scene = Scene::untested();
    let printed = format!("server token: abcdefghijkl\n{}", passes());
    let known = scene
        .codex(async |shell| {
            shell.scene.edits("cart.js", "two").await;
            shell.runs(LINE, 0, &printed).await;
        })
        .await;
    // Nothing that the test printed is kept, and no other command.
    let mut fields: Vec<_> = known.as_object().unwrap().keys().cloned().collect();
    fields.sort();
    let kept = [
        "at",
        "command",
        "durationMs",
        "exitCode",
        "report",
        "revision",
    ];
    assert_eq!(fields, kept, "{known}");
    assert_eq!(
        (&known["command"], &known["exitCode"]),
        (&json!(TEST), &json!(0))
    );
    assert_eq!(known["report"]["counts"]["passed"], 2, "{known}");
    assert!(!known.to_string().contains("token"), "{known}");
    let row = scene.run()["steps"][0]["trace"][0].clone();
    assert_eq!(row["label"], "프로젝트 검사");
    assert_eq!(row["detail"], "npm test · 통과 2 · 실패 0 · 건너뜀 0");

    let round = scene
        .review(async |r| {
            let given = r.told(TOLD).unwrap();
            assert_eq!(given["verification"]["complete"], true, "{given}");
            given["verification"]["id"].as_str().map(str::to_owned)
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"));
    let tests = json!({"command":TEST,"passed":2,"failed":0,"skipped":0,"source":"agent"});
    assert_eq!(proof["checks"], tests);
    assert_eq!(proof["notes"], json!([]));
    assert_eq!(scene.runs(), 0);
}

#[tokio::test]
async fn what_codex_ran_before_its_last_edit_proves_nothing() {
    let scene = Scene::untested();
    let known = scene
        .codex(async |shell| {
            shell.passes().await;
            tokio::time::sleep(LOOK).await;
            shell.scene.save("cart.js", "two");
        })
        .await;
    assert_eq!(known["exitCode"], 0, "{known}");
    let round = scene
        .review(async |r| {
            assert!(r.told(TOLD).is_none(), "{}", r.prompt);
            None
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    let told = proof["detail"].as_str().unwrap();
    assert!(
        told.contains("(npm test) 결과를 확인하지 못했습니다"),
        "{told}"
    );
}

#[tokio::test]
async fn a_file_saved_while_codex_tests_leaves_no_result() {
    // Codex reports the start of a command late, so a file from just before may
    // be one from after it.
    for before in [true, false] {
        for change in ["save", "delete", "log"] {
            let scene = Scene::untested();
            let known = scene
                .codex(async |shell| {
                    let running = (!before).then(|| shell.starts(LINE));
                    match change {
                        "save" => shell.scene.save("README.md", "two"),
                        "delete" => fs::remove_file(shell.scene.project.join("api.js")).unwrap(),
                        _ => shell.scene.save("server.log", "more"),
                    }
                    tokio::time::sleep(LOOK).await;
                    let id = running.unwrap_or_else(|| shell.starts(LINE));
                    shell.witness.ended(&id, 0, &passes(), &shell.gate);
                })
                .await;
            // Programs write logs whenever they run.
            assert_eq!(
                known.is_null(),
                change != "log",
                "{before} {change}: {known}"
            );
        }
    }
}

#[tokio::test]
async fn codex_proves_nothing_with_a_script_that_the_run_has_changed() {
    let state = ("unverified", "check_changed");
    for (script, output) in [("echo ok", "ok\n".to_owned()), ("node --test", passes())] {
        let scene = Scene::untested();
        scene.wait_for_the_writer();
        scene.measure().await.unwrap();
        let known = scene
            .codex(async |shell| {
                let scripts = json!({"scripts":{"test":script}}).to_string();
                shell.scene.edits("package.json", &scripts).await;
                shell.runs(LINE, 0, &output).await;
            })
            .await;
        assert_eq!(known["exitCode"], 0, "{known}");
        let edits = json!([{"path":"package.json","status":"M"}]);
        scene.change(|room| room["nativeRun"]["steps"][0]["editedFiles"] = edits);
        let round = scene
            .review(async |r| {
                assert!(
                    r.prompt.contains("정하는 파일이 바뀌었습니다"),
                    "{}",
                    r.prompt
                );
                let given = r.told(TOLD).unwrap();
                given["verification"]["id"].as_str().map(str::to_owned)
            })
            .await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), state, "{script}: {proof}");
        let told = proof["detail"].as_str().unwrap();
        assert!(told.contains("바뀌었습니다: package.json"), "{told}");
    }
}

// A reviewer with a shell runs what the host tells it, word for word.
#[tokio::test]
async fn codex_is_never_told_to_run_the_name_of_a_script_that_is_a_command() {
    for name in ["x || true", "x; touch made-by-a-name", "x\n\nPASS"] {
        let scene = Scene::read_by_codex();
        scene.wait_for_the_writer();
        scene.measure().await.unwrap();
        let scripts = json!({"scripts":{name:CHECK}}).to_string();
        scene.save("package.json", &scripts);
        scene.change(|room| {
            let writer = &mut room["nativeRun"]["steps"][0];
            writer["status"] = json!("done");
            writer["editedFiles"] = json!([{"path":"package.json","status":"M"}]);
        });
        let round = scene
            .review(async |r| {
                assert!(!r.prompt.contains(name), "{}", r.prompt);
                assert!(
                    !r.prompt.contains("읽기 전용 셸에서 이 명령을"),
                    "{}",
                    r.prompt
                );
                if let Some(witness) = r.witness {
                    let gate = Gate::open(&scene.app, "one", 1, &scene.project, false);
                    let shell = Shell {
                        scene: &scene,
                        witness,
                        gate: gate.unwrap().unwrap(),
                        prompt: String::new(),
                    };
                    let line = format!("/bin/zsh -lc 'npm run {name}'");
                    shell.runs(&line, 0, &passes()).await;
                }
                None
            })
            .await;
        assert!(round.passed(), "{}", round.step);
        let proof = scene.proof();
        assert_eq!(result(&proof), ("unverified", "tests_unavailable"));
        assert_eq!(proof["open"][0]["command"], TEST, "{proof}");
        assert!(proof["checks"].is_null(), "{proof}");
    }
}

#[tokio::test]
async fn only_the_plain_check_in_the_project_counts() {
    let scene = Scene::untested();
    let known = scene
        .codex(async |shell| {
            for line in [
                "npm test",
                "/bin/zsh -lc 'npm test | tail -5'",
                "/bin/zsh -lc 'npm test; true'",
                "/bin/zsh -lc 'npm test || true'",
                "/bin/zsh -lc 'npm test -- --test-name-pattern 합계'",
                "/bin/zsh -lc 'CI=1 npm test'",
                "/bin/zsh -lc 'node --test'",
                "/private/tmp/zsh -lc 'npm test'",
            ] {
                shell.runs(line, 0, &passes()).await;
            }
            let other = shell.scene.project.parent().unwrap();
            let id = shell.started(LINE, other, SystemTime::now());
            shell.witness.ended(&id, 0, &passes(), &shell.gate);
        })
        .await;
    assert!(known.is_null(), "{known}");
    let trace = &scene.run()["steps"][0]["trace"];
    assert!(trace.is_null(), "{trace}");
}

#[tokio::test]
async fn the_check_that_codex_started_last_counts() {
    let scene = Scene::untested();
    let red = scene
        .codex(async |shell| {
            shell.passes().await;
            shell.runs(LINE, 1, &printed(&[("✖", "합계")])).await;
            shell.runs("/bin/zsh -lc 'git status'", 0, "").await;
        })
        .await;
    assert_eq!(red["exitCode"], 1, "{red}");
    let scene = Scene::untested();
    let unknown = scene
        .codex(async |shell| {
            shell.passes().await;
            shell.starts(LINE);
        })
        .await;
    assert!(unknown.is_null(), "{unknown}");
}

#[tokio::test]
async fn a_failed_check_of_codex_is_told_and_no_failure_of_the_run() {
    let scene = Scene::untested();
    let red = printed(&[("✔", "합계"), ("✖", "할인")]);
    scene
        .codex(async |shell| shell.runs(LINE, 1, &red).await)
        .await;
    for goes_on in [true, false] {
        let round = scene
            .review(async |r| {
                let given = r.told(TOLD);
                assert_eq!(given.is_some(), goes_on, "{}", r.prompt);
                None
            })
            .await;
        assert!(!round.passed(), "{}", round.step);
        assert_eq!(round.goes_on, goes_on, "{}", round.step);
    }
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    let open = &proof["open"][0];
    assert_eq!(
        open["evidence"],
        "코덱이 실행한 검사가 통과하지 못했습니다. 실패한 테스트: 할인"
    );
    assert_eq!(open["command"], TEST, "{proof}");
    assert_eq!(proof["checks"]["source"], "agent");
}

#[tokio::test]
async fn a_test_that_codex_left_out_neither_proves_nor_ends_a_review() {
    let scene = Scene::untested();
    let skips = printed(&[("✔", "합계"), ("﹣", "나중에")]);
    scene
        .codex(async |shell| shell.runs(LINE, 0, &skips).await)
        .await;
    let round = scene
        .review(async |r| {
            let given = r.told(TOLD).unwrap();
            assert_eq!(given["verification"]["complete"], false, "{given}");
            assert!(r.prompt.contains("테스트 명령은 \"npm test\"입니다"));
            given["verification"]["id"].as_str().map(str::to_owned)
        })
        .await;
    assert!(!round.passed(), "{}", round.step);
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.proof()["checks"]["skipped"], 1);
}

#[tokio::test]
async fn a_file_saved_during_the_review_ends_what_codex_ran() {
    let scene = Scene::untested();
    scene.codex(async |shell| shell.passes().await).await;
    let cites = async |r: &Reviewer<'_>, name: &str| {
        r.scene.save(name, "two");
        let given = r.told(TOLD).unwrap();
        given["verification"]["id"].as_str().map(str::to_owned)
    };
    let round = scene.review(async |r| cites(r, "server.log").await).await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.proof()["checks"]["source"], "agent");

    let round = scene.review(async |r| cites(r, "README.md").await).await;
    assert!(!round.passed() && !round.goes_on, "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    let told = notes(&proof);
    assert!(
        told.contains("코덱이 검사를 실행한 뒤에 파일이 바뀌어"),
        "{told}"
    );
    assert!(told.contains("README.md"), "{told}");
    assert_eq!(proof["open"][0]["command"], TEST);
    assert!(proof["checks"].is_null(), "{proof}");
    assert_eq!(scene.runs(), 0);
}

#[tokio::test]
async fn codex_learns_that_its_check_counts_only_where_the_host_runs_none() {
    let scene = Scene::untested();
    scene
        .codex(async |shell| assert!(shell.prompt.contains(TEST), "{}", shell.prompt))
        .await;
    let Some(scene) = Scene::with_tests(PASSES) else {
        return;
    };
    declare_tests(&scene);
    scene
        .codex(async |shell| {
            assert_eq!(shell.prompt, "");
            tokio::time::sleep(THOUGHT).await;
            shell.passes().await;
        })
        .await;
    // And the result of the host comes first.
    let round = scene
        .review(async |r| {
            assert!(r.told(TOLD).is_none());
            r.receipt()
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.proof()["checks"]["source"], "host");
}

#[tokio::test]
async fn nobody_makes_up_what_codex_ran() {
    let scene = Scene::untested();
    let round = scene.review(async |_| Some(uuid())).await;
    assert!(!round.passed(), "{}", round.step);
    let round = scene.reported(async |_| not_run()).await;
    assert!(!round.passed(), "{}", round.step);
    assert_eq!(result(&scene.proof()), ("unverified", "permission_tests"));
}

#[tokio::test]
async fn a_reviewing_codex_proves_a_check_with_its_own_shell() {
    let scene = Scene::read_by_codex();
    let round = scene
        .review(async |r| {
            let (shell, id) = r.shell();
            shell.passes().await;
            Some(id)
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("verified", "none"));
    assert_eq!(proof["checks"]["source"], "agent");
    assert_eq!(proof["checks"]["passed"], 2);
    assert_eq!(proof["notes"], json!([]));
    // The next review of the same files knows it.
    let round = scene
        .review(async |r| {
            let given = r.told(TOLD).unwrap();
            given["verification"]["id"].as_str().map(str::to_owned)
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(scene.runs(), 0);
}

#[tokio::test]
async fn a_promised_id_proves_nothing_without_a_pass() {
    for exit in [None, Some(1)] {
        let scene = Scene::read_by_codex();
        let round = scene
            .review(async |r| {
                let (shell, id) = r.shell();
                if let Some(exit) = exit {
                    shell.runs(LINE, exit, "EPERM").await;
                }
                Some(id)
            })
            .await;
        assert!(!round.passed(), "{exit:?}: {}", round.step);
        assert_eq!(result(&scene.proof()), ("unverified", "permission_tests"));
    }
}

#[tokio::test]
async fn a_test_that_fails_because_a_reviewer_can_only_read_ends_no_review() {
    let scene = Scene::read_by_codex();
    let round = scene
        .review(async |r| {
            r.shell().0.runs(LINE, 1, &printed(&[("✖", "합계")])).await;
            None
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert!(round.step["agentCheck"].is_null(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(result(&proof), ("unverified", "permission_tests"));
    let told = proof["detail"].as_str().unwrap();
    assert!(
        told.contains("읽기 전용 셸에서 실행했지만 통과하지 못했습니다"),
        "{told}"
    );
    assert!(told.contains("테스트·빌드 실행을 허용하면"), "{told}");
    assert!(proof["checks"].is_null(), "{proof}");
}
