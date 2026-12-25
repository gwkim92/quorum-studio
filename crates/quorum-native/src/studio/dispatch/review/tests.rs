//! A review while the user and other sessions go on working in the project.
use super::*;
use std::fs;

mod changed_script;
mod handed_over;
mod old_failures;
mod other_command;
mod own_writes;
mod private_copy;
mod surroundings;
mod taken_away;
mod time_limit;
mod unseen;
mod witnessed;
mod written;

const CHECK: &str = "node --test cart.test.mjs";
const PASSES: &str = "import test from 'node:test'; test('합계', () => {});";
const FAILS: &str = "throw new Error('broken');";

/// A run that changed cart.js, with its reviewer at work.
struct Scene {
    _tmp: tempfile::TempDir,
    app: Shared,
    project: PathBuf,
    stop: watch::Sender<bool>,
    rx: watch::Receiver<bool>,
}

struct Reviewer<'a> {
    scene: &'a Scene,
    attempt: &'a Attempt<'a>,
    proofs: &'a ReviewProofs,
    // What the host tells it before it starts.
    prompt: String,
    // Its own shell, if the host learns how a command ended there.
    witness: Option<&'a workflow::Witness>,
}

struct Round {
    verdict: Option<&'static str>,
    // The run goes on with another turn.
    goes_on: bool,
    step: Value,
    // The report as the host keeps it.
    kept: Value,
}

impl Scene {
    fn new() -> Self {
        let (tmp, app, project, mut run) = local::fixture();
        run["requiresEdit"] = json!(true);
        run["recordsEdits"] = json!(true);
        run["steps"] = json!([
            {"role":"work","write":true,"agent":"codex","stepId":"work","status":"done",
                "editedFiles":[{"path":"cart.js","status":"M"}]},
            {"role":"review","write":false,"agent":"claude","stepId":"review","status":"running",
                "dependsOn":["work"]}
        ]);
        let mut s = app.lock().unwrap();
        s.data["rooms"][0]["nativeRun"] = run;
        s.review_caches.insert("one".into(), Default::default());
        drop(s);
        let (stop, rx) = watch::channel(false);
        let scene = Self {
            _tmp: tmp,
            app,
            project,
            stop,
            rx,
        };
        for name in ["cart.js", "api.js", "README.md"] {
            scene.save(name, "one");
        }
        scene.save("package.json", "{}");
        scene
    }

    /// The reviewer may run tests. Nothing without Node.js.
    fn with_tests(body: &str) -> Option<Self> {
        crate::tools::locate("node").ok()?;
        let scene = Self::new();
        scene.save("cart.test.mjs", body);
        let access = json!({"workspace":scene.project,"fullAccess":false,"allowTestShell":true});
        scene.change(|room| {
            room["nativeClassicAccess"] = access.clone();
            room["nativeRun"]["nativeAccess"] = access;
        });
        Some(scene)
    }

    /// The room has a project check, and the reviewer has no tool.
    fn with_project_check(body: &str) -> Option<Self> {
        crate::tools::locate("npm").ok()?;
        let scene = Self::new();
        scene.save("cart.test.mjs", body);
        let scripts = json!({"scripts":{"test":CHECK}});
        scene.save("package.json", &scripts.to_string());
        scene.change(|room| {
            for field in ["nativeClassicVerify", "verifyCommand"] {
                room[field] = json!("npm test");
            }
            room["nativeRun"]["verifyCommand"] = json!("npm test");
        });
        Some(scene)
    }

    fn save(&self, name: &str, text: &str) {
        fs::write(self.project.join(name), text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let mut git = std::process::Command::new("git");
        git.args(args).current_dir(&self.project);
        assert!(git.status().unwrap().success());
    }

    fn change(&self, edit: impl FnOnce(&mut Value)) {
        local::change_room(&self.app, edit);
    }

    fn run(&self) -> Value {
        run_record(&self.app, "one").unwrap()
    }

    fn proof(&self) -> Value {
        self.run()["proof"].clone()
    }

    /// The host runs the project check before the review.
    async fn check(&self) -> Result<Option<Value>> {
        let run = self.run();
        let result = gate::check(&self.app, "one", &run, 1, &self.project, &self.rx).await?;
        let result = result.map(|(result, _)| result);
        if let Some(result) = &result {
            self.change(|room| room["nativeRun"]["verification"] = result.clone());
        }
        Ok(result)
    }

    /// What the host does for the reviews that are about to start.
    async fn offer(&self) -> Result<()> {
        let run = self.run();
        briefing::offer(&self.app, "one", &run, &[1], &self.project, &self.rx).await
    }

    /// One turn of the reviewer. It reports PASS with the receipt that `during`
    /// returns, or as an inspection.
    async fn review(&self, during: impl AsyncFnOnce(&Reviewer<'_>) -> Option<String>) -> Round {
        self.reported(async |r| {
            let receipt = during(r).await;
            let basis = match receipt {
                Some(_) => "command",
                None => "inspection",
            };
            report("PASS", "passed", basis, &receipt.unwrap_or_default())
        })
        .await
    }

    /// One turn of the agent of this step.
    fn attempt<'a>(&'a self, run: &'a Value, index: usize) -> Attempt<'a> {
        let step = &run["steps"][index];
        Attempt {
            shared: &self.app,
            id: "one",
            project: &self.project,
            index,
            rx: &self.rx,
            run,
            step,
            agent: step["agent"].as_str().unwrap(),
            phase: step["role"].as_str().unwrap(),
            text: "",
            resumed: None,
            write: step["write"] == true,
            browser: false,
            remote: false,
            planning: false,
            review: step["role"] == "review",
        }
    }

    /// One turn of the reviewer with this report.
    async fn reported(&self, during: impl AsyncFnOnce(&Reviewer<'_>) -> Value) -> Round {
        self.change(|room| room["nativeRun"]["steps"][1]["status"] = json!("running"));
        self.offer().await.unwrap();
        let run = self.run();
        let attempt = self.attempt(&run, 1);
        let tools = local::Local::open(&self.app, "one", 1, &self.project, &run, false).unwrap();
        let mut reports = tools.map(|tools| tools.reports()).unwrap_or_default();
        let source = attempt.watch_source().await.unwrap();
        let mut prompt = String::new();
        attempt
            .brief_reviewer(&source, &mut reports, None, &mut prompt)
            .await
            .unwrap();
        let witness = attempt.witness(&source, &mut prompt).await;
        let report = during(&Reviewer {
            scene: self,
            attempt: &attempt,
            proofs: &reports.proofs,
            prompt,
            witness: witness.as_deref(),
        })
        .await;
        attempt.keep_witnessed(witness, &reports).await.unwrap();
        let evidence = attempt
            .verify(&reports, None, &source, &report.to_string())
            .await
            .unwrap();
        let verdict = evidence.verdict();
        let kept = evidence.report();
        let mut goes_on = false;
        self.change(|room| {
            let started = Instant::now();
            let (outcome, _) = evidence
                .record(room, &attempt, Value::Null, started, None)
                .unwrap();
            if verdict != Some("PASS") {
                goes_on = advance_live(&mut room["nativeRun"], 1, outcome, &[]).unwrap();
            }
        });
        Round {
            verdict,
            goes_on,
            step: self.run()["steps"][1].clone(),
            kept: kept.map_or(Value::Null, |text| serde_json::from_str(&text).unwrap()),
        }
    }
}

impl Reviewer<'_> {
    async fn runs(&self, command: &str) -> Value {
        let args = json!({"command":command,"checkId":"work"});
        self.attempt.checks(self.proofs).run(&args).await.unwrap()
    }

    async fn tests(&self) -> Option<String> {
        let result = self.runs(CHECK).await;
        result["verification"]["id"].as_str().map(str::to_owned)
    }

    /// The result of the project check that came with the prompt.
    fn given(&self) -> Option<Value> {
        self.told("호스트가 검토 전에")
    }

    fn told(&self, by: &str) -> Option<Value> {
        let (_, told) = self.prompt.split_once(by)?;
        let json = &told[told.find('{')?..];
        let mut values = serde_json::Deserializer::from_str(json).into_iter::<Value>();
        values.next()?.ok()
    }

    fn receipt(&self) -> Option<String> {
        let given = self.given()?;
        given["verification"]["id"].as_str().map(str::to_owned)
    }
}

impl Round {
    fn passed(&self) -> bool {
        self.verdict == Some("PASS")
    }

    /// The run would go on with a repair if an agent could edit here.
    fn wants_repairs(&self) -> bool {
        !self.passed() && self.step["reviewStop"] == "review_only"
    }

    /// Whether the review ended because these files changed.
    fn ended_by(&self, files: &[&str]) -> bool {
        !self.passed()
            && !self.goes_on
            && self.step["reviewStop"] == "source_changed"
            && self.step["reviewStats"]["changedFiles"] == json!(files)
    }

    fn starts_over_for(&self, files: &[&str]) -> bool {
        self.goes_on
            && self.step["status"] == "waiting"
            && self.step["reviewStop"].is_null()
            && self.step["reviewAgain"]["files"] == json!(files)
    }
}

fn report(verdict: &str, status: &str, basis: &str, receipt: &str) -> Value {
    json!({"message":"확인했습니다.","verdict":verdict,"findings":[],"checks":[
        {"id":"work","status":status,"basis":basis,"evidence":"cart.js:1",
            "verificationId":receipt}]})
}

fn notes(proof: &Value) -> String {
    proof["notes"].to_string()
}

#[tokio::test]
async fn a_note_that_the_user_saves_never_ends_a_review() {
    let scene = Scene::new();
    let round = scene
        .review(async |r| {
            r.scene.save("README.md", "two");
            r.scene.save("dev-server.log", "GET / 200");
            None
        })
        .await;
    assert!(round.passed() && round.step["reviewStats"]["changedFiles"].is_null());
    assert_eq!(scene.proof()["status"], "verified");
}

#[tokio::test]
async fn a_changed_file_of_the_run_ends_its_review() {
    let scene = Scene::new();
    let round = scene
        .review(async |r| {
            r.scene.save("cart.js", "two");
            r.scene.save("README.md", "two");
            None
        })
        .await;
    assert!(round.ended_by(&["cart.js"]), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(proof["status"], "unverified");
    assert_eq!(proof["cause"], "source_changed");
    assert_eq!(proof["detail"], "검토하는 동안 바뀐 파일: cart.js");
}

#[tokio::test]
async fn a_reviewer_that_edits_any_file_is_caught() {
    let scene = Scene::new();
    let round = scene
        .review(async |r| {
            r.scene.save("README.md", "two");
            let edit = json!([{"kind":"editing","label":"파일 수정","detail":"README.md"}]);
            let trace = |room: &mut Value| room["nativeRun"]["steps"][1]["trace"] = edit;
            r.scene.change(trace);
            None
        })
        .await;
    assert!(round.ended_by(&["README.md"]), "{}", round.step);
}

#[tokio::test]
async fn files_that_others_save_start_the_review_over_once() {
    let scene = Scene::new();
    scene.save("cart.test.mjs", PASSES);
    let work = async |r: &Reviewer<'_>| {
        r.scene.save("README.md", &uuid());
        r.scene.save("cart.test.mjs", &uuid());
        let manifest = json!({"version":uuid()}).to_string();
        r.scene.save("package.json", &manifest);
        None
    };
    let first = scene.review(work).await;
    let files = ["cart.test.mjs", "package.json"];
    assert!(first.starts_over_for(&files), "{}", first.step);
    // The second round counts for the files as they are now.
    let second = scene.review(async |_| None).await;
    assert!(second.passed(), "{}", second.step);
    assert_eq!(scene.proof()["status"], "verified");
    assert!(notes(&scene.proof()).contains("package.json"));

    // There is no third one.
    let scene = Scene::new();
    assert!(scene.review(work).await.goes_on);
    assert!(scene.review(work).await.ended_by(&files));
    assert_eq!(scene.proof()["cause"], "source_changed");
}

#[tokio::test]
async fn an_entry_that_nobody_can_read_is_never_a_pass() {
    // Nobody can say in time what changes in a folder like this.
    let block = |scene: &Scene| {
        fs::create_dir(scene.project.join("logs")).unwrap();
        for i in 0..=20_000 {
            scene.save(&format!("logs/{i}"), "");
        }
    };
    for before in [true, false] {
        let scene = Scene::new();
        if before {
            block(&scene);
        }
        let round = scene
            .review(async |r| {
                if !before {
                    block(r.scene);
                }
                None
            })
            .await;
        assert!(!round.passed() && !round.goes_on, "{before}");
        assert_eq!(round.step["reviewStop"], "source_unreadable");
        assert_eq!(round.step["reviewStats"]["unreadable"], "logs");
        let proof = scene.proof();
        assert_eq!(proof["status"], "unverified");
        let detail = proof["detail"].as_str().unwrap();
        assert!(detail.ends_with(": logs"), "{proof}");
    }
}

#[tokio::test]
async fn a_repository_with_its_own_connection_is_reviewed_like_every_other() {
    // Such a setting could start a program, so Git never gets to see it.
    let settings = [
        ["core.sshcommand", "ssh -i key"],
        ["url.git@example.org:.insteadof", "https://example.org/"],
    ];
    for [key, value] in settings {
        let scene = Scene::new();
        scene.git(&["init", "-q"]);
        scene.git(&["config", key, value]);
        assert!(scene.review(async |_| None).await.passed(), "{key}");
    }
}

#[tokio::test]
async fn nobody_knows_the_files_of_a_run_after_an_unrecorded_attempt() {
    let scene = Scene::new();
    scene.change(|room| room["nativeRun"]["steps"][0]["editedFiles"] = json!("unknown"));
    let save = async |r: &Reviewer<'_>| {
        r.scene.save("README.md", &uuid());
        None
    };
    let first = scene.review(save).await;
    assert!(first.starts_over_for(&["README.md"]), "{}", first.step);
    assert!(scene.review(save).await.ended_by(&["README.md"]));
}

#[tokio::test]
async fn a_reviewer_that_writes_through_a_command_is_noticed() {
    let writes = |file: &str| {
        format!(
            "import fs from 'node:fs'; {PASSES}\nfs.appendFileSync(new URL('{file}', import.meta.url), 'x');"
        )
    };
    // Code that was there before is an edit.
    let Some(scene) = Scene::with_tests(&writes("api.js")) else {
        return;
    };
    let round = scene.review(async |r| r.tests().await).await;
    assert!(round.ended_by(&["api.js"]), "{}", round.step);

    // A test decides what the result means, so the review starts over.
    let scene = Scene::with_tests(&writes("other.test.mjs")).unwrap();
    scene.save("other.test.mjs", PASSES);
    let first = scene.review(async |r| r.tests().await).await;
    assert!(first.starts_over_for(&["other.test.mjs"]), "{}", first.step);
    let second = scene.review(async |r| r.tests().await).await;
    assert!(second.ended_by(&["other.test.mjs"]), "{}", second.step);
}

#[tokio::test]
async fn a_result_is_measured_again_after_a_note_was_saved() {
    let Some(scene) = Scene::with_tests(PASSES) else {
        return;
    };
    let round = scene
        .review(async |r| {
            let receipt = r.tests().await;
            r.scene.save("README.md", "two");
            receipt
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(round.step["reviewStats"]["executed"], 2);
    let proof = scene.proof();
    assert!(notes(&proof).contains("README.md"), "{proof}");
    assert_eq!(proof["checks"]["passed"], 1);
}

#[tokio::test]
async fn a_note_that_is_saved_all_the_time_costs_one_repetition() {
    let body = format!(
        "import fs from 'node:fs'; {PASSES}\nfs.appendFileSync(new URL('README.md', import.meta.url), 'x');"
    );
    let Some(scene) = Scene::with_tests(&body) else {
        return;
    };
    let round = scene
        .review(async |r| {
            let receipt = r.tests().await;
            r.scene.save("README.md", "later");
            receipt
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(round.step["reviewStats"]["executed"], 2);
    assert!(notes(&scene.proof()).contains("README.md"));
}

#[tokio::test]
async fn a_test_that_others_break_meanwhile_is_no_defect_of_the_run() {
    let Some(scene) = Scene::with_tests(PASSES) else {
        return;
    };
    let round = scene
        .review(async |r| {
            let receipt = r.tests().await;
            r.scene.save("cart.test.mjs", FAILS);
            receipt
        })
        .await;
    assert!(round.ended_by(&["cart.test.mjs"]), "{}", round.step);
    assert_eq!(scene.proof()["status"], "unverified");
}

#[tokio::test]
async fn a_project_check_holds_only_for_the_files_it_ran_on() {
    let Some(scene) = Scene::with_project_check(PASSES) else {
        return;
    };
    let first = scene.check().await.unwrap().unwrap();
    assert_eq!(first["status"], "passed", "{first}");
    assert!(scene.check().await.unwrap().is_none());
    scene.save("README.md", "two");
    let again = scene.check().await.unwrap().unwrap();
    assert_eq!(again["status"], "passed");
    assert_ne!(again["revision"], first["revision"]);

    // Somebody else broke it. This run neither passes nor failed.
    scene.save("cart.test.mjs", FAILS);
    assert_eq!(scene.check().await, Err("REVIEW_BLOCKED"));
    let step = &scene.run()["steps"][1];
    assert_eq!(step["reviewStop"], "source_changed");
    assert_eq!(
        step["reviewStats"]["changedFiles"],
        json!(["cart.test.mjs"])
    );
    let proof = scene.proof();
    assert_eq!(proof["status"], "unverified");
    assert_eq!(proof["cause"], "source_changed");
}

#[tokio::test]
async fn a_failing_project_check_is_a_failure_of_the_run() {
    let Some(scene) = Scene::with_project_check(FAILS) else {
        return;
    };
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "failed");
    assert!(scene.run()["steps"][1]["reviewStop"].is_null());
}

#[tokio::test]
async fn a_project_check_runs_again_when_a_file_moves_during_or_after_it() {
    let count = tempfile::tempdir().unwrap();
    let count = count.path().join("runs");
    // The first run saves a note, as a user might do meanwhile.
    let body = format!(
        "import fs from 'node:fs'; {PASSES}\nconst runs = {:?};\nif (!fs.existsSync(runs)) fs.writeFileSync(new URL('README.md', import.meta.url), 'saved');\nfs.appendFileSync(runs, 'x');",
        count
    );
    let Some(scene) = Scene::with_project_check(&body) else {
        return;
    };
    fs::create_dir_all(count.parent().unwrap()).unwrap();
    let runs = || fs::read_to_string(&count).unwrap().len();
    scene.check().await.unwrap().unwrap();
    assert_eq!(runs(), 2);
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    assert!(notes(&scene.proof()).contains("한 번 더 실행했습니다: README.md"));
    let measured = scene.run()["verification"]["revision"].clone();
    let round = scene
        .review(async |r| {
            r.scene.save("notes.md", "two");
            None
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(runs(), 3);
    let run = scene.run();
    assert_ne!(run["verification"]["revision"], measured);
    assert_eq!(run["verification"]["stepId"], "review");
    assert!(
        notes(&run["proof"]).contains("notes.md"),
        "{}",
        run["proof"]
    );

    // Without the permission nobody measures again, and nothing is a pass.
    scene.change(|room| room["nativeClassicVerify"] = json!(""));
    let round = scene
        .review(async |r| {
            r.scene.save("notes.md", "three");
            None
        })
        .await;
    assert!(round.ended_by(&["notes.md"]), "{}", round.step);
    assert_eq!(runs(), 3);
}

#[tokio::test]
async fn a_screen_that_is_out_of_date_is_looked_at_again() {
    let scene = Scene::new();
    scene.change(|room| {
        let step = &mut room["nativeRun"]["steps"][1];
        step["browserRequired"] = json!(true);
    });
    let run = scene.run();
    let look = async |run: &Value| {
        let source = workflow::SourceWatch::start(run, &run["steps"][1], &scene.project, None);
        let source = source.await;
        scene.save("README.md", &uuid());
        let mut outcome = ReviewOutcome::Pass;
        let attempt = Attempt {
            shared: &scene.app,
            id: "one",
            project: &scene.project,
            index: 1,
            rx: &scene.rx,
            run,
            step: &run["steps"][1],
            agent: "claude",
            phase: "review",
            text: "",
            resumed: None,
            write: false,
            browser: false,
            remote: false,
            planning: false,
            review: true,
        };
        let stale = json!({"status":"not_run","reason":crate::browser::STALE_SCREEN});
        let results = (&ReviewCache::default(), &ReviewProofs::default());
        let proofs = workflow::ProofView::default();
        attempt
            .settle(&source, results, &proofs, &stale, &mut outcome)
            .await
            .unwrap();
        outcome
    };
    assert!(matches!(look(&run).await, ReviewOutcome::Again(files) if files.contains("README.md")));
    let mut second = run.clone();
    workflow::restart_review(&mut second, 1, &Files::from(["README.md".to_owned()]));
    assert!(matches!(look(&second).await, ReviewOutcome::Blocked));
}

#[test]
fn failing_baseline_needs_matching_restricted_replay() {
    let sample =
        json!({"scope":"suite","inventory":"cases","failed":["a"],"skipped":[],"revision":"old"});
    let observed = json!([sample]);
    let mut replay = sample;
    replay["revision"] = json!("new");
    assert!(consistent_replay(&observed, &replay));
    for key in ["scope", "inventory", "failed", "skipped"] {
        let mut mismatch = replay.clone();
        mismatch[key] = Value::Null;
        assert!(!consistent_replay(&observed, &mismatch));
    }
}
