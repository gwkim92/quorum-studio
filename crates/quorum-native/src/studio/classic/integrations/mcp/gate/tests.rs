use super::*;
use crate::{projects::Projects, studio::Live};

const INSTALL: &str = "npm install lodash";

impl Gate {
    pub(crate) fn permits_command(&self, raw: &Value) -> bool {
        let command = raw["CommandLine"].as_str().or(raw["command"].as_str());
        let dirs = self.see(raw, &Value::Null).dirs;
        self.run_dir(command.unwrap_or_default(), dirs.as_deref())
            .is_ok()
    }
    pub(crate) fn test_related_workspace(root: &Path, extra: &Path, write: bool) -> Self {
        let primary = root.join("primary");
        std::fs::create_dir_all(&primary).unwrap();
        let projects =
            Projects::from_args(&root.join("state"), vec![primary.clone()], true, None).unwrap();
        let entry = projects.resolve(None).unwrap();
        let shared = &entry.app;
        {
            let mut s = shared.lock().unwrap();
            s.data["rooms"] = json!([{
                "id": "room",
                "name": "Room",
                "workspace": primary,
                "nativeClassicAccess": {"roomId": "room", "workspace": primary, "fullAccess": true, "allowTestShell": true},
                "nativeClassicRelated": {"roomId":"room", "workspace":primary, "paths":[extra], "allowSiblingRepos":false},
                "messages": [],
                "tasks": [],
                "nativeRun": {
                    "id": "run",
                    "batch": "batch",
                    "classic": true,
                    "nativeAccess": {"workspace":primary,"fullAccess":true,"allowTestShell":true},
                    "write": write,
                    "mode": "work",
                    "status": "running",
                    "steps": [{"role": if write {"work"} else {"review"}, "write": write, "agent": "anti", "status": "running"}]
                }
            }]);
            let (stop, _) = watch::channel(false);
            s.active.insert("room".into(), Live::new(stop));
        }

        Self::open(shared, "room", 0, &primary, write)
            .unwrap()
            .unwrap()
    }
}

// A writing turn whose room has granted nothing, and the person who answers.
impl Gate {
    pub(crate) fn test_asking(root: &Path) -> Self {
        let gate = Self::test_related_workspace(root, &root.join("related"), true);
        {
            let mut s = gate.shared.lock().unwrap();
            let room = &mut s.data["rooms"][0];
            room["nativeClassicAccess"] = Value::Null;
            room["nativeClassicRelated"] = Value::Null;
            room["nativeRun"]["nativeAccess"] = Value::Null;
        }
        gate.test_reopen()
    }
    fn test_reopen(&self) -> Self {
        Self::open(&self.shared, "room", 0, &self.cwd, true)
            .unwrap()
            .unwrap()
    }
    fn test_change(&self, change: impl FnOnce(&mut Value)) {
        change(&mut self.shared.lock().unwrap().data["rooms"][0]);
    }
    /// The folder with the records of the host.
    pub(crate) fn test_records(&self) -> PathBuf {
        let s = self.shared.lock().unwrap();
        s.file.parent().unwrap().to_owned()
    }
    /// What the user allows in this room until it is withdrawn.
    pub(crate) fn test_kept(&self) -> Value {
        let s = self.shared.lock().unwrap();
        s.tool_access.allowed(&s.data["rooms"][0])
    }
    /// A gate whose cards nobody answers in time.
    pub(crate) fn test_unattended(&self) -> Self {
        let mut gate = self.clone();
        gate.limit = Duration::from_millis(30);
        gate
    }
    /// Show the held request again and allow it, unless no card appears.
    pub(crate) async fn test_offer(&self, meanwhile: impl FnOnce()) -> Option<Value> {
        let offer = offer_held(&self.shared, "room", 0, &self.cwd, true);
        tokio::pin!(offer);
        let card = tokio::select! {
            biased;
            done = &mut offer => {
                assert_eq!(done, Ok(None));
                return None;
            }
            card = self.test_card() => card,
        };
        meanwhile();
        self.test_answer(&card, true, false).unwrap();
        assert_eq!(offer.await, Ok(None));
        Some(card)
    }
    pub(crate) fn test_retry(&self) -> Self {
        self.test_change(|room| {
            room["nativeRun"]["id"] = json!("next");
            room["nativeRun"]["retry"] = json!(true);
        });
        self.test_reopen()
    }
    /// The user changes the permissions of the room in its menu.
    fn test_permit(&self, full: bool, tests: bool) {
        self.test_change(|room| {
            room["nativeClassicAccess"] = json!({"roomId":"room","workspace":room["workspace"],
                "fullAccess":full,"allowTestShell":tests,"computerUse":false});
        });
    }
    /// Why a command is not carried out.
    async fn test_command(
        &self,
        raw: &Value,
        command: &str,
        access: &Value,
    ) -> Result<Option<Refusal>> {
        let verdict = self.command(raw, command, access).await?;
        Ok(verdict.refusal)
    }
    /// The next turn of a room that allows tests and builds, and nothing else.
    pub(crate) fn test_testing(&self) -> Self {
        self.test_permit(false, true);
        self.test_change(|room| {
            room["nativeRun"]["nativeAccess"] =
                json!({"workspace":room["workspace"],"fullAccess":false,"allowTestShell":true});
        });
        self.test_reopen()
    }
    /// What a step of the run may do, full access and then tests.
    fn test_access(&self, index: usize) -> (bool, bool) {
        let s = self.shared.lock().unwrap();
        let room = &s.data["rooms"][0];
        let step = &room["nativeRun"]["steps"][index];
        workflow::step_access(room, step, &s.project, true)
    }
    /// What the agent hears about earlier requests in a turn with this access.
    pub(crate) fn test_notes(&self, access: (bool, bool)) -> String {
        let s = self.shared.lock().unwrap();
        earlier_requests(&s, &s.data["rooms"][0], 0, access)
    }
    pub(crate) fn test_step(&self) -> Value {
        self.shared.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][0].clone()
    }
    /// The next card. Fails when none appears.
    pub(crate) async fn test_card(&self) -> Value {
        for _ in 0..1000 {
            if let Some(card) = self.shared.lock().unwrap().tool_access.pending.first() {
                return card.request.clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("no card");
    }
    pub(crate) fn test_answer(&self, card: &Value, allow: bool, remember: bool) -> Result<Value> {
        let answer = json!({"id":card["id"],"allow":allow,"remember":remember});
        access::resolve(&mut self.shared.lock().unwrap(), "room", &answer)
    }
    async fn test_ask(&self, command: &str, allow: bool, remember: bool) -> (Result<bool>, Value) {
        tokio::join!(self.ask(SHELL, command, true), async {
            let card = self.test_card().await;
            self.test_answer(&card, allow, remember).unwrap();
            card
        })
    }
    async fn test_silent(&self, command: &str) -> Result<bool> {
        timeout(Duration::from_secs(2), self.ask(SHELL, command, true))
            .await
            .expect("a card was opened")
    }
}

fn asking() -> (tempfile::TempDir, Gate) {
    let dir = tempfile::tempdir().unwrap();
    let gate = Gate::test_asking(&dir.path().canonicalize().unwrap());
    (dir, gate)
}

/// A room that allows tests and builds, and nothing else.
fn testing() -> (tempfile::TempDir, Gate) {
    let (dir, gate) = asking();
    let gate = gate.test_testing();
    (dir, gate)
}

#[tokio::test]
async fn only_an_exact_single_command_is_remembered() {
    let (_dir, gate) = asking();
    let (allowed, card) = gate.test_ask(INSTALL, true, true).await;
    assert_eq!(allowed, Ok(true));
    assert_eq!(card["rememberable"], true);
    assert_eq!(gate.test_silent(INSTALL).await, Ok(true));
    let (allowed, _) = gate.test_ask("npm install lodash-es", true, false).await;
    assert_eq!(allowed, Ok(true));
    for joined in ["npm install lodash && id", "npm install lodash > log"] {
        let ask = gate.ask(SHELL, joined, true);
        let answer = async {
            let card = gate.test_card().await;
            assert_eq!(card["rememberable"], false);
            assert_eq!(
                gate.test_answer(&card, true, true),
                Err("INVALID_INPUT"),
                "{joined}"
            );
            gate.test_answer(&card, false, false).unwrap();
        };
        assert_eq!(tokio::join!(ask, answer).0, Ok(false));
    }
    // A command that was carried out is never written to the room.
    let data = gate.shared.lock().unwrap().data.to_string();
    assert!(!data.contains("lodash-es"));
}

/// A command as Codex and as Antigravity send it.
fn sent(command: &str) -> [String; 2] {
    [command.to_owned(), format!("/bin/zsh -lc '{command}'")]
}

#[tokio::test]
async fn allowed_tests_cover_one_known_check_and_nothing_beside_it() {
    let (_dir, gate) = testing();
    for command in [
        "npm test\nrm -rf src",
        "npm test\n\nnode other.js",
        "npm test --\nsh other.sh",
        "npx tsc\nnode other.js",
        "npm test\tother.js",
        "npm test --node-options=--require=./other.js",
        "npm test --registry=http://other.test",
        "pytest --override-ini=python_files=other",
    ] {
        for text in sent(command) {
            let raw = json!({"command":text,"cwd":gate.cwd});
            let (refused, card) =
                tokio::join!(gate.test_command(&raw, &text, &Value::Null), async {
                    let card = gate.test_card().await;
                    gate.test_answer(&card, false, false).unwrap();
                    card
                });
            assert_eq!(refused, Ok(Some(Refusal::User)), "{text}");
            assert_eq!(card["tool"], command);
        }
    }
}

#[tokio::test]
async fn a_card_spells_out_what_nobody_could_see() {
    let (_dir, gate) = asking();
    let refuse = async || {
        let card = gate.test_card().await;
        gate.test_answer(&card, false, false).unwrap();
        card
    };
    // These pass as letters or as a part of an emoji. A shell does not split
    // words at a space that keeps them together.
    let command = "npm run\u{a0}build\u{3164}\u{3000}x \u{2764}\u{fe0f}";
    let shown = "npm run\\u{a0}build\\u{3164}\\u{3000}x \u{2764}\\u{fe0f}";
    let raw = json!({"command":command,"cwd":gate.cwd});
    let (_, card) = tokio::join!(gate.test_command(&raw, command, &Value::Null), refuse());
    assert_eq!(card["tool"], shown);
    let (_, card) = tokio::join!(
        gate.capability(
            "userAction",
            "Open\u{a0}x\u{ad}\u{3164}\n10\u{202f}MB",
            None
        ),
        refuse()
    );
    // Nothing runs from a sentence, so any space in it is one.
    assert_eq!(card["why"], "Open x\\u{ad}\\u{3164}\n10 MB");
}

#[tokio::test]
async fn the_terminal_of_the_host_asks_about_a_line_behind_a_check() {
    let (_dir, gate) = testing();
    let terminal = crate::terminal::Terminal::default();
    for (tool, command) in [
        ("quorum_run_command", "npm test\nnode other.js"),
        ("quorum_daemon_start", "npm run dev\nnode other.js"),
    ] {
        let args = json!({"command":command,"name":"web"});
        let call = terminal.agent_call(&gate.shared, "room", 0, &gate.cwd, tool, &args);
        let (result, card) = tokio::join!(call, async {
            let card = gate.test_card().await;
            gate.test_answer(&card, false, false).unwrap();
            card
        });
        assert_eq!(result, Err("PERMISSION_REQUIRED"), "{tool}");
        assert_eq!(card["tool"], command);
    }
}

#[tokio::test]
async fn the_record_names_a_check_that_nobody_was_asked_about() {
    let (_dir, gate) = testing();
    for check in ["npm test", "npm run test:unit -- --bail"] {
        for command in sent(check) {
            let raw = json!({"command":command,"cwd":gate.cwd});
            let run = gate.test_command(&raw, &command, &Value::Null);
            let refused = timeout(Duration::from_secs(2), run).await;
            assert_eq!(refused.expect("a card was opened"), Ok(None), "{command}");
            let step = gate.test_step();
            let last = step["trace"].as_array().unwrap().last().unwrap();
            assert_eq!(last["detail"], check);
        }
    }
}

#[tokio::test]
async fn a_command_in_another_folder_is_asked_every_time() {
    let (_dir, gate) = asking();
    std::fs::create_dir(gate.cwd.join("web")).unwrap();
    for (cwd, reason) in [
        (json!("web"), "cwd-other"),
        (Value::Null, "cwd-unknown"),
        (json!("."), ""),
    ] {
        let raw = json!({"command":INSTALL,"cwd":cwd});
        let (refused, card) = tokio::join!(gate.test_command(&raw, INSTALL, &Value::Null), async {
            let card = gate.test_card().await;
            gate.test_answer(&card, true, false).unwrap();
            card
        });
        assert_eq!(refused, Ok(None));
        assert_eq!(card["onceReason"].as_str().unwrap_or_default(), reason);
        assert_eq!(card["rememberable"], reason.is_empty());
    }
    for cwd in ["..", "/tmp"] {
        let raw = json!({"command":INSTALL,"cwd":cwd});
        assert_eq!(
            gate.test_command(&raw, INSTALL, &Value::Null).await,
            Ok(Some(Refusal::Outside))
        );
    }
}

#[tokio::test]
async fn a_command_that_only_names_a_secret_is_shown_even_with_full_access() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let gate = Gate::test_related_workspace(&root, &root.join("related"), true);
    assert_eq!(gate.test_silent(INSTALL).await, Ok(true));
    let (allowed, card) = gate
        .test_ask("gh issue create --title password", true, false)
        .await;
    assert_eq!(allowed, Ok(true));
    assert_eq!(card["onceReason"], "local-command");
    for command in ["cat .env", "npm publish", "sudo grep password x"] {
        let raw = json!({"command":command});
        assert_eq!(
            gate.test_command(&raw, command, &Value::Null).await,
            Ok(Some(Refusal::Forbidden)),
            "{command}"
        );
    }
}

#[tokio::test]
async fn full_access_reads_a_typed_text_like_a_command() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let gate = Gate::test_related_workspace(&root, &root.join("related"), true);
    let raw = json!({"cwd":gate.cwd});
    // Enter as a line break and as a terminal sends it.
    for enter in ['\n', '\r'] {
        // Whether it needs a card with full access, and whether it stays
        // inside the working folder of an automatic run.
        for (text, card, stays) in [
            ("y", false, true),
            ("npm install", false, true),
            ("gh issue create --title password", true, false),
            ("open https://example.com", true, false),
            ("curl https://example.com", false, false),
        ] {
            let command = format!("write_stdin --session-id 5 '{text}{enter}'");
            for auto in [false, true] {
                gate.test_change(|room| {
                    let mode = if auto { "auto" } else { "work" };
                    room["nativeRun"]["requestedMode"] = json!(mode);
                });
                let run = gate.input(&raw, &command, &Value::Null, None);
                tokio::pin!(run);
                let (verdict, asked) = tokio::select! {
                    biased;
                    verdict = &mut run => (verdict, false),
                    card = gate.test_card() => {
                        gate.test_answer(&card, true, false).unwrap();
                        (run.await, true)
                    }
                };
                let refused = (auto && !stays).then_some(Refusal::ChecksOnly);
                assert_eq!(verdict.unwrap().refusal, refused, "{command:?} {auto}");
                assert_eq!(asked, card && !auto, "{command:?} {auto}");
            }
        }
    }
    // Permission for tests is about commands. Nobody knows the program here.
    let (_dir, gate) = testing();
    let raw = json!({"cwd":gate.cwd});
    let typed = "write_stdin --session-id 5 'npm test\n'";
    let (verdict, ()) = tokio::join!(gate.input(&raw, typed, &Value::Null, None), async {
        let card = gate.test_card().await;
        gate.test_answer(&card, false, false).unwrap();
    });
    assert_eq!(verdict.unwrap().refusal, Some(Refusal::User));
}

#[tokio::test]
async fn no_card_opens_a_place_that_the_turn_hides() {
    let (dir, mut gate) = asking();
    let records = dir.path().canonicalize().unwrap().join("records");
    let link = gate.cwd.join("link");
    std::fs::create_dir(&records).unwrap();
    std::os::unix::fs::symlink(&records, &link).unwrap();
    gate.close(vec![records.clone()]);
    let raw = json!({"command":"npm run build","cwd":gate.cwd});
    let secret = gate.cwd.join(".ENV");
    for path in [&records, &records.join("new.json"), &link, &secret] {
        for access in ["read", "write"] {
            let access = json!({"fileSystem":{access:[path]}});
            let run = gate.test_command(&raw, "npm run build", &access);
            let refused = timeout(Duration::from_secs(2), run).await;
            let refused = refused.expect("a card was opened");
            assert_eq!(refused, Ok(Some(Refusal::Hidden)), "{path:?}");
        }
    }
}

#[tokio::test]
async fn a_private_copy_tells_what_a_card_needs_there() {
    let (_dir, gate) = asking();
    let copy = gate
        .shared
        .lock()
        .unwrap()
        .file
        .with_file_name("worktrees/1");
    std::fs::create_dir_all(&copy).unwrap();
    gate.test_change(|room| {
        room["nativeRun"]["isolated"] = json!(true);
        room["nativeRun"]["worktree"] = json!({"path":copy});
    });
    let open = || Gate::open(&gate.shared, "room", 0, &copy, true).unwrap();
    let raw = json!({"command":INSTALL});
    let copied = open().unwrap();
    let refused = copied.test_command(&raw, INSTALL, &Value::Null).await;
    assert_eq!(refused, Ok(Some(Refusal::PrivateCopy)));
    // The text names this permission. With it the same command gets a card.
    assert!(
        Refusal::PrivateCopy
            .cause()
            .contains(permission("testShell").unwrap())
    );
    gate.test_permit(false, true);
    gate.test_change(|room| {
        room["nativeRun"]["nativeAccess"] =
            json!({"workspace":room["workspace"],"fullAccess":false,"allowTestShell":true,"isolated":true});
    });
    let copied = open().unwrap();
    let (refused, _) = tokio::join!(copied.test_command(&raw, INSTALL, &Value::Null), async {
        let card = gate.test_card().await;
        gate.test_answer(&card, true, false).unwrap();
    });
    assert_eq!(refused, Ok(None));
}

#[tokio::test]
async fn a_refused_access_is_recorded_with_its_command() {
    let (_dir, gate) = asking();
    let raw = json!({"command":INSTALL,"cwd":gate.cwd});
    let access = network();
    let (refused, card) = tokio::join!(gate.test_command(&raw, INSTALL, &access), async {
        let card = gate.test_card().await;
        gate.test_answer(&card, false, false).unwrap();
        card
    });
    assert_eq!(refused, Ok(Some(Refusal::User)));
    assert_eq!(gate.test_step()["refusals"][0]["request"], card["tool"]);
}

#[tokio::test]
async fn an_unanswered_command_ends_the_turn_and_is_offered_again() {
    let (_dir, mut gate) = asking();
    let silence = Arc::new(TurnWatch::new("room", "codex", "work", "t"));
    gate.attend(silence).unwrap();
    // The managed terminal asks through a gate of its own.
    let mut relay = gate.test_reopen();
    relay.limit = Duration::from_millis(30);
    let raw = json!({"command":"/bin/zsh -lc 'npm install lodash'","cwd":gate.cwd});
    let command = raw["command"].as_str().unwrap();
    assert_eq!(
        relay.test_command(&raw, command, &Value::Null).await,
        Err("TASK_BLOCKED")
    );
    timeout(Duration::from_secs(2), gate.held())
        .await
        .expect("the turn keeps its run slot");
    let step = gate.test_step();
    assert_eq!(step["resultStatus"], "blocked");
    assert_eq!(step["blockedReason"], "permission");
    assert!(step["errorDetail"].as_str().unwrap().contains("답이 없어"));
    assert_eq!(step["refusals"][0]["reason"], "unanswered");
    assert!(gate.shared.lock().unwrap().tool_access.pending.is_empty());

    let gate = gate.test_retry();
    let (key, card) = tokio::join!(
        offer_held(&gate.shared, "room", 0, &gate.cwd, true),
        async {
            let card = gate.test_card().await;
            gate.test_answer(&card, true, false).unwrap();
            card
        }
    );
    assert_eq!(key, Ok(None));
    assert_eq!(card["tool"], INSTALL);
    assert_eq!(card["again"], true);
    assert!(gate.test_step()["heldRequest"].is_null());
    let notes = gate.test_notes((false, false));
    assert!(notes.contains(INSTALL) && notes.contains("한 번 허용"));
    // The answer covers one repetition of the same request.
    assert_eq!(
        gate.test_command(&raw, command, &Value::Null).await,
        Ok(None)
    );
    let (refused, _) = tokio::join!(gate.test_command(&raw, command, &Value::Null), async {
        let card = gate.test_card().await;
        gate.test_answer(&card, false, false).unwrap();
    });
    assert_eq!(refused, Ok(Some(Refusal::User)));
}

/// A step whose unanswered command was offered again. Its card gets this
/// answer, or none has to appear.
async fn offered(remember: Option<bool>) -> (tempfile::TempDir, Gate) {
    let (dir, mut gate) = asking();
    gate.limit = Duration::from_millis(30);
    let expired = gate.ask(SHELL, INSTALL, true).await;
    assert_eq!(expired, Err("APPROVAL_EXPIRED"));
    let gate = gate.test_retry();
    if remember.is_none() {
        // Kept for the room by another request in the meantime.
        gate.test_ask(INSTALL, true, true).await.0.unwrap();
    }
    let offer = offer_held(&gate.shared, "room", 0, &gate.cwd, true);
    let answer = async {
        if let Some(remember) = remember {
            let card = gate.test_card().await;
            gate.test_answer(&card, true, remember).unwrap();
        }
    };
    let (key, ()) = timeout(Duration::from_secs(2), async {
        tokio::join!(offer, answer)
    })
    .await
    .expect("a card was opened");
    assert_eq!(key, Ok(None));
    (dir, gate)
}

#[tokio::test]
async fn a_withdrawn_permission_ends_every_answer_that_goes_back_to_it() {
    // Kept for the room with the offered card, or already before it.
    for remember in [Some(true), None] {
        let (_dir, gate) = offered(remember).await;
        {
            let mut s = gate.shared.lock().unwrap();
            let kept = s.tool_access.allowed(&s.data["rooms"][0]);
            access::forget(&mut s, "room", &kept[0]).unwrap();
        }
        let (allowed, _) = gate.test_ask(INSTALL, false, false).await;
        assert_eq!(allowed, Ok(false), "{remember:?}");
    }
}

#[tokio::test]
async fn an_answer_for_one_repetition_ends_when_the_permissions_of_the_room_change() {
    let (_dir, gate) = offered(Some(false)).await;
    gate.test_permit(false, true);
    let (allowed, _) = gate.test_ask(INSTALL, false, false).await;
    assert_eq!(allowed, Ok(false));
}

#[tokio::test]
async fn an_answer_for_one_repetition_ends_with_its_attempt() {
    let (_dir, gate) = offered(Some(false)).await;
    gate.test_change(|room| room["nativeRun"]["id"] = json!("later"));
    let gate = gate.test_reopen();
    let (allowed, _) = gate.test_ask(INSTALL, false, false).await;
    assert_eq!(allowed, Ok(false));
}

#[tokio::test]
async fn an_unanswered_permission_opens_the_next_turn_with_it() {
    let (_dir, mut gate) = asking();
    gate.limit = Duration::from_millis(30);
    assert_eq!(
        gate.capability("testShell", "빌드 확인", None).await,
        Err("APPROVAL_EXPIRED")
    );
    let mut gate = gate.test_retry();
    let offer = || offer_held(&gate.shared, "room", 0, &gate.cwd, true);
    let (key, card) = tokio::join!(offer(), async {
        let card = gate.test_card().await;
        gate.test_answer(&card, true, false).unwrap();
        card
    });
    assert_eq!(card["capability"], "testShell");
    assert_eq!(card["why"], "빌드 확인");
    assert_eq!(key, Ok(Some("testShell".into())));
    let notes = gate.test_notes((false, true));
    assert!(notes.contains("\"테스트·빌드 실행: 빌드 확인\""), "{notes}");
    // Such a turn has no tool to ask with.
    assert!(notes.contains("다시 요청하지 말고"), "{notes}");
    assert_eq!(offer().await, Ok(None));
    // A permission is never part of the saved room unless it is kept.
    assert!(gate.shared.lock().unwrap().data["rooms"][0]["nativeClassicAccess"].is_null());

    // Declined or no longer possible: the agent starts without it.
    gate.limit = Duration::from_millis(30);
    let _ = gate.capability("testShell", "빌드 확인", None).await;
    let gate = gate.test_reopen();
    let (key, ()) = tokio::join!(
        offer_held(&gate.shared, "room", 0, &gate.cwd, true),
        async {
            let card = gate.test_card().await;
            gate.test_answer(&card, false, false).unwrap();
        }
    );
    assert_eq!(key, Ok(None));
}

/// Two tasks of one run. The first one waits for an answer until its time is
/// over. Then the user changes the permissions and goes on.
async fn went_on(request: &str, full: bool, tests: bool) -> (tempfile::TempDir, Gate) {
    let (dir, mut gate) = asking();
    gate.test_change(|room| {
        let steps = &mut room["nativeRun"]["steps"];
        steps[0]["taskId"] = json!("first");
        let mut other = steps[0].clone();
        other["taskId"] = json!("second");
        steps.as_array_mut().unwrap().push(other);
    });
    gate.limit = Duration::from_millis(30);
    let unanswered = match permission(request) {
        Some(_) => gate.capability(request, "결과 확인", None).await,
        None => gate.ask(SHELL, request, true).await,
    };
    assert_eq!(unanswered, Err("APPROVAL_EXPIRED"));
    gate.test_permit(full, tests);
    let gate = gate.test_retry();
    (dir, gate)
}

#[tokio::test]
async fn tests_that_are_switched_on_since_answer_a_request_without_a_card() {
    for request in ["testShell", "npm test"] {
        let (_dir, gate) = went_on(request, true, true).await;
        let offer = offer_held(&gate.shared, "room", 0, &gate.cwd, true);
        let key = timeout(Duration::from_secs(2), offer).await;
        assert_eq!(key.expect("a card was opened"), Ok(None), "{request}");
        // The step opens like after any other retry. Full access and the
        // other task wait for a decision of their own.
        assert_eq!(gate.test_access(0), (false, true), "{request}");
        assert_eq!(gate.test_access(1), (false, false), "{request}");
        assert!(gate.test_step()["heldRequest"].is_null());
        let notes = gate.test_notes(gate.test_access(0));
        assert!(notes.contains("이번 실행에 적용했습니다"), "{notes}");
        assert_eq!(gate.test_silent("npm test").await, Ok(true));
    }
}

#[tokio::test]
async fn a_request_that_a_continued_run_cannot_make_is_not_promised_again() {
    let merge = Ask::new(Kind::GitHub, "GitHub", "PR #7 병합");
    let screen = Ask {
        why: Some("화면 확인"),
        ..Ask::new(Kind::Capability, "Quorum", "computerUse")
    };
    for (ask, request) in [(merge, "PR #7 병합"), (screen, "화면 확인")] {
        let (_dir, gate) = asking();
        gate.hold(&ask).unwrap();
        let told = unanswered(&gate.test_step()).unwrap();
        assert!(told.contains("새로 요청하세요"), "{told}");
        assert!(!told.contains("다시 표시"), "{told}");
        let gate = gate.test_retry();
        let offer = offer_held(&gate.shared, "room", 0, &gate.cwd, true);
        let key = timeout(Duration::from_secs(2), offer).await;
        assert_eq!(key.expect("a card was opened"), Ok(None), "{request}");
        let notes = gate.test_notes((false, false));
        assert!(notes.contains(request), "{notes}");
        assert!(notes.contains("이번 실행에서는 쓸 수 없으니"), "{notes}");
    }
}

#[tokio::test]
async fn a_request_with_a_secret_is_not_kept_and_not_promised_again() {
    let (_dir, mut gate) = asking();
    gate.limit = Duration::from_millis(30);
    let expired = gate.capability(
        "userAction",
        "설정 화면에 token: 9f86d081884c7d65 입력",
        None,
    );
    assert_eq!(expired.await, Err("APPROVAL_EXPIRED"));
    let step = gate.test_step();
    assert!(!step.to_string().contains("9f86d081884c7d65"), "{step}");
    let told = unanswered(&step).unwrap();
    assert!(told.contains("에이전트가 필요할 때"), "{told}");
    let gate = gate.test_retry();
    let offer = offer_held(&gate.shared, "room", 0, &gate.cwd, true);
    let key = timeout(Duration::from_secs(2), offer).await;
    assert_eq!(key.expect("a card was opened"), Ok(None));
}

#[tokio::test]
async fn an_agent_that_takes_a_step_over_asks_for_itself() {
    for request in ["testShell", INSTALL] {
        let (_dir, gate) = went_on(request, false, false).await;
        assert!(gate.test_step()["heldRequest"].is_object());
        gate.test_change(|room| room["nativeRun"]["steps"][0]["agent"] = json!("codex"));
        let offer = offer_held(&gate.shared, "room", 0, &gate.cwd, true);
        let key = timeout(Duration::from_secs(2), offer).await;
        assert_eq!(key.expect("a card was opened"), Ok(None), "{request}");
        assert!(gate.test_step()["heldRequest"].is_null());
        assert_eq!(gate.test_notes((false, false)), "");
        let (allowed, card) = gate.test_ask(INSTALL, false, false).await;
        assert_eq!(allowed, Ok(false));
        assert_eq!(card["agent"], "codex");
        assert!(card["again"].is_null());
    }
}

#[tokio::test]
async fn a_check_that_only_needs_the_test_permission_says_so() {
    // A reviewer and an automatic step. Neither of them gets a card.
    for (write, other) in [(false, Refusal::Unavailable), (true, Refusal::ChecksOnly)] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let gate = Gate::test_related_workspace(&root, &root.join("related"), write);
        gate.test_change(|room| {
            room["nativeRun"]["nativeAccess"] = Value::Null;
            room["nativeRun"]["requestedMode"] = json!("auto");
        });
        gate.test_permit(false, false);
        let asked = async |command: &str, access: Value| {
            let gate = Gate::open(&gate.shared, "room", 0, &gate.cwd, write);
            let raw = json!({"command":command});
            let answer = gate
                .unwrap()
                .unwrap()
                .test_command(&raw, command, &access)
                .await;
            answer.unwrap()
        };
        let plain = || Value::Null;
        for check in ["npm test", "git status --short"] {
            assert_eq!(asked(check, plain()).await, Some(Refusal::TestsOff));
        }
        // Tests would not open any of these.
        assert_eq!(asked(INSTALL, plain()).await, Some(other));
        assert_eq!(asked("npm test", network()).await, Some(other));
        gate.test_change(|room| room["nativeRun"]["automationId"] = json!("job"));
        assert_ne!(asked("npm test", plain()).await, Some(Refusal::TestsOff));
        gate.test_change(|room| room["nativeRun"]["automationId"] = Value::Null);
        // Switched on later. An editing run keeps the permissions of its start.
        gate.test_permit(false, true);
        assert_eq!(asked("npm test", plain()).await, write.then_some(other));
    }
}

#[tokio::test]
async fn a_request_that_tests_do_not_cover_is_shown_again() {
    for (request, full, tests) in [("fullAccess", true, false), (INSTALL, true, true)] {
        let (_dir, gate) = went_on(request, full, tests).await;
        let (key, card) = tokio::join!(
            offer_held(&gate.shared, "room", 0, &gate.cwd, true),
            async {
                let card = gate.test_card().await;
                gate.test_answer(&card, false, false).unwrap();
                card
            }
        );
        assert_eq!(key, Ok(None));
        assert_eq!(card["again"], true);
        assert_eq!(card["tool"], request);
        assert_eq!(gate.test_access(0), (false, tests));
    }
}

#[tokio::test]
async fn what_is_allowed_by_now_is_not_held_against_the_next_attempt() {
    let (_dir, gate) = asking();
    gate.test_change(|room| room["nativeRun"]["steps"][0]["agent"] = json!("codex"));
    let (allowed, ()) = tokio::join!(gate.capability("testShell", "결과 확인", None), async {
        let card = gate.test_card().await;
        gate.test_answer(&card, false, false).unwrap();
    });
    assert_eq!(allowed, Ok(false));
    for command in ["npm test", INSTALL] {
        assert_eq!(gate.test_ask(command, false, false).await.0, Ok(false));
    }
    gate.refused("shell", "npm run build", Refusal::TestsOff);
    gate.refused("file", "../shared/price.js", Refusal::FileOutside);
    gate.refused("shell", "git push origin main", Refusal::Forbidden);
    let gate = gate.test_retry();
    let told = |access| {
        let notes = gate.test_notes(access);
        let line = |mark: &str| {
            let line = notes.lines().find(|line| line.contains(mark));
            line.unwrap_or_default().to_owned()
        };
        [line("지금은 허용된 요청"), line("허용되지 않은 요청")]
    };
    let requests = [
        "\"테스트·빌드 실행\"",
        "\"npm test\"",
        "\"npm run build\"",
        INSTALL,
        "../shared/price.js",
        "git push origin main",
    ];
    // Without a change nothing is allowed. Tests open their permission and the
    // check, full access everything but what stays blocked for safety.
    for (access, open) in [((false, false), 0), ((false, true), 3), ((true, true), 5)] {
        let [allowed, refused] = told(access);
        for (at, request) in requests.iter().enumerate() {
            assert_eq!(allowed.contains(request), at < open, "{access:?} {request}");
            assert_eq!(
                refused.contains(request),
                at >= open,
                "{access:?} {request}"
            );
        }
    }
    // This agent asks about every file, also with full access.
    gate.test_change(|room| room["nativeRun"]["steps"][0]["agent"] = json!("anti"));
    assert!(told((true, true))[1].contains("../shared/price.js"));
}

#[tokio::test]
async fn refused_requests_stay_with_the_run_and_reach_the_next_attempt() {
    let (_dir, gate) = asking();
    let (allowed, _) = gate.test_ask(INSTALL, false, false).await;
    assert_eq!(allowed, Ok(false));
    gate.refused("fetch", "https://example.test/", Refusal::Network);
    gate.test_change(|room| {
        room["nativeRun"]["status"] = json!("failed");
        room["nativeRun"]["steps"][0]["status"] = json!("failed");
    });
    let shown = {
        let s = gate.shared.lock().unwrap();
        let room = &s.data["rooms"][0];
        let mut run = room["nativeRun"].clone();
        s.tool_access.project(room, &mut run);
        run["refusedRequests"].clone()
    };
    assert_eq!(shown[0]["request"], INSTALL);
    assert_eq!(shown[0]["reason"], "user");
    assert_eq!(shown[1]["text"], Refusal::Network.cause());
    gate.test_change(|room| {
        room["nativeRun"]["status"] = json!("running");
        room["nativeRun"]["steps"][0]["status"] = json!("running");
    });
    let notes = gate.test_retry().test_notes((false, false));
    assert!(notes.contains(INSTALL) && notes.contains(Refusal::Network.cause()));
}

#[tokio::test]
async fn a_retry_asks_like_a_first_attempt() {
    let (_dir, gate) = asking();
    let gate = gate.test_retry();
    let (allowed, _) = gate.test_ask(INSTALL, true, false).await;
    assert_eq!(allowed, Ok(true));
}

#[tokio::test]
async fn a_permission_kept_for_the_room_reaches_the_other_steps_of_this_run() {
    async fn keep(gate: &Gate) -> Value {
        let (allowed, ()) = tokio::join!(gate.capability("testShell", "빌드 확인", None), async {
            let card = gate.test_card().await;
            gate.test_answer(&card, true, true).unwrap();
        });
        assert_eq!(allowed, Ok(true));
        gate.shared.lock().unwrap().data["rooms"][0].clone()
    }
    let (_dir, gate) = asking();
    let room = keep(&gate).await;
    assert_eq!(room["nativeClassicAccess"]["allowTestShell"], true);
    let access = &room["nativeRun"]["nativeAccess"];
    assert_eq!(access["allowTestShell"], true);
    assert_eq!(access["fullAccess"], false);

    // A permission that was switched on after the start does not slip in.
    let (_dir, gate) = asking();
    gate.test_change(|room| {
        room["nativeClassicAccess"] = json!({"roomId":"room","workspace":room["workspace"],"fullAccess":true,
            "allowTestShell":false,"computerUse":false});
    });
    let room = keep(&gate).await;
    assert_eq!(room["nativeClassicAccess"]["fullAccess"], true);
    let access = &room["nativeRun"]["nativeAccess"];
    assert_eq!(access["allowTestShell"], true);
    assert_eq!(access["fullAccess"], false);
}

#[test]
fn permits_command_allows_approved_extra_cwds_and_rejects_outside() {
    let tmp = tempfile::tempdir_in(crate::tools::home().unwrap()).unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let primary = root.join("primary");
    let extra = root.join("sibling-infra");
    let outside = root.join("outside");
    for d in [&extra, &outside] {
        std::fs::create_dir_all(d).unwrap();
    }
    let gate = Gate::test_related_workspace(&root, &extra, true);
    assert!(gate.permits_command(&json!({"cwd": primary})));
    assert!(gate.permits_command(&json!({"cwd": extra})));
    assert!(gate.permits_command(&json!({"Cwd": extra, "CommandLine":"npm test"})));
    // The linked checkout is the project of a command that runs in it.
    for (command, why) in [
        ("rm -rf dist", None),
        ("rm -rf ../outside/x", Some(Removal::Outside)),
        ("rm -rf ../primary/x", Some(Removal::Outside)),
        ("rm -rf .", Some(Removal::Whole)),
    ] {
        let ask = Ask {
            dir: RunDir::Other(extra.clone()),
            ..Ask::new(Kind::Shell, SHELL, command)
        };
        let ask = ask.within(&gate.cwd);
        assert_eq!(
            ask.once,
            Some(why.map_or(Once::OtherFolder(extra.clone()), Once::Removes))
        );
        let mut card = json!({});
        ask.describe(&mut card);
        assert_eq!(card["runDir"], json!(extra));
    }
    assert!(!gate.permits_command(&json!({"cwd": outside})));
    assert!(!gate.permits_command(&json!({"cwd": "../sibling-infra"})));
    assert!(gate.permits_related_read(&extra.join("main.tf")));
    assert!(!gate.permits_related_read(&outside));
    gate.shared.lock().unwrap().data["rooms"][0]["nativeClassicRelated"]["paths"] =
        json!([outside]);
    assert!(!gate.permits_command(&json!({"cwd": extra})));
    assert!(!gate.permits_command(&json!({"cwd": outside})));
    assert!(!gate.permits_related_read(&extra));
    assert!(!gate.permits_related_read(&outside));
}

#[tokio::test]
async fn targeted_review_requires_managed_checks_but_keeps_git_inspection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let gate = Gate::test_related_workspace(&root, &root.join("extra"), false);
    {
        let mut s = gate.shared.lock().unwrap();
        let run = &mut s.data["rooms"][0]["nativeRun"];
        run["requiresEdit"] = json!(true);
        run["steps"][0]["stepId"] = json!("review");
    }
    let ask = |cmd| gate.ask("명령 실행", cmd, true);
    assert_eq!(ask("npm test").await, Ok(true));
    for issue in ["recheck", "insufficient_evidence"] {
        gate.shared.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][0]["reviewCorrection"] =
            json!({"runId":"run","issue":issue,"checkIds":["review"]});
        assert_eq!(ask("git status --short").await, Ok(true));
        for cmd in [
            "npm test",
            "cargo build",
            "npm run typecheck",
            "node --test tests/example.js",
            "git status && npm test",
        ] {
            assert_eq!(
                timeout(Duration::from_secs(1), ask(cmd)).await.unwrap(),
                Err("WORKSPACE_COMMAND_BLOCKED"),
                "{issue}: {cmd}"
            );
        }
        assert!(gate.shared.lock().unwrap().tool_access.pending.is_empty());
    }
    gate.shared.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][0]["reviewCorrection"]["runId"] =
        json!("previous");
    assert_eq!(ask("cargo build").await, Ok(true));
}

#[test]
fn restricted_provider_shell_never_runs_in_a_related_checkout() {
    for auto_work in [false, true] {
        let tmp = tempfile::tempdir_in(crate::tools::home().unwrap()).unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let extra = root.join("sibling-infra");
        let nested = extra.join("terraform/dev");
        std::fs::create_dir_all(&nested).unwrap();
        let gate = Gate::test_related_workspace(&root, &extra, auto_work);
        if auto_work {
            gate.shared.lock().unwrap().data["rooms"][0]["nativeRun"]["requestedMode"] =
                json!("auto");
        }
        assert!(gate.permits_command(&json!({"cwd":gate.cwd,"command":"git status"})));
        for raw in [
            json!({"Cwd":nested, "CommandLine":"npm test"}),
            json!({"cwd":extra, "command":"git diff --stat"}),
            json!({"workingDirectory":extra, "command":"git status --short"}),
            json!({"cwd":gate.cwd, "Cwd":extra, "command":"git status"}),
            json!({"CommandLine":format!("git -C '{}' status --short", extra.display())}),
            json!({"command":format!("cd '{}' && npm test", nested.display())}),
        ] {
            assert!(!gate.permits_command(&raw), "{raw}");
        }
    }
}

/// The network for one command.
fn network() -> Value {
    json!({"network":{"enabled":true}})
}

/// Run a command to its card and answer it.
async fn answered(gate: &Gate, access: &Value, allow: bool, remember: bool) -> (bool, Value) {
    let raw = json!({"command":INSTALL,"cwd":gate.cwd});
    let (refused, card) = tokio::join!(gate.test_command(&raw, INSTALL, access), async {
        let card = gate.test_card().await;
        gate.test_answer(&card, allow, remember).unwrap();
        card
    });
    (refused == Ok(None), card)
}

#[tokio::test]
async fn a_card_names_the_access_of_a_command_and_keeps_only_that() {
    let (_dir, gate) = asking();
    let (allowed, card) = answered(&gate, &network(), true, true).await;
    assert!(allowed);
    assert_eq!(card["rememberable"], true);
    assert_eq!(
        card["tool"],
        format!("이 명령에만 허용: 네트워크 사용\n{INSTALL}")
    );
    assert_eq!(card["command"], INSTALL);
    assert_eq!(card["access"], json!([{"kind":"network","text":""}]));
    assert_eq!(gate.test_kept()[0]["tool"], card["tool"]);
    let raw = json!({"command":INSTALL,"cwd":gate.cwd});
    assert_eq!(gate.test_command(&raw, INSTALL, &network()).await, Ok(None));
    let (allowed, card) = answered(&gate, &Value::Null, false, false).await;
    assert!(!allowed);
    assert_eq!(card["tool"], INSTALL);
    assert_eq!(
        (&card["command"], &card["access"]),
        (&Value::Null, &Value::Null)
    );
}

#[tokio::test]
async fn access_outside_the_folder_is_asked_every_time_and_a_hidden_file_never() {
    let (_dir, mut gate) = asking();
    let files = |key: &str, path: PathBuf| json!({"fileSystem":{key:[path]}});
    let raw = json!({"command":INSTALL,"cwd":gate.cwd});
    let secret = files("read", gate.cwd.join(".env"));
    assert_eq!(
        gate.test_command(&raw, INSTALL, &secret).await,
        Ok(Some(Refusal::Hidden))
    );
    // Nobody knows yet what this turn hides, so no place gets a card.
    let outside = files("write", "/opt/cache".into());
    assert_eq!(
        gate.test_command(&raw, INSTALL, &outside).await,
        Ok(Some(Refusal::Hidden))
    );
    gate.close(Vec::new());
    let (allowed, card) = answered(&gate, &outside, true, false).await;
    assert!(allowed);
    assert_eq!(card["rememberable"], false);
    assert_eq!(card["onceReason"], "outside");
}

#[tokio::test]
async fn an_unanswered_command_comes_back_with_its_access() {
    let (_dir, mut gate) = asking();
    gate.limit = Duration::from_millis(30);
    let raw = json!({"command":INSTALL,"cwd":gate.cwd});
    assert_eq!(
        gate.test_command(&raw, INSTALL, &network()).await,
        Err("TASK_BLOCKED")
    );
    let gate = gate.test_retry();
    let (_, card) = tokio::join!(
        offer_held(&gate.shared, "room", 0, &gate.cwd, true),
        async {
            let card = gate.test_card().await;
            gate.test_answer(&card, true, false).unwrap();
            card
        }
    );
    assert!(card["tool"].as_str().unwrap().contains("네트워크 사용"));
    assert_eq!(card["command"], INSTALL);
    assert_eq!(card["access"], json!([{"kind":"network","text":""}]));
    let notes = gate.test_notes((false, false));
    assert!(notes.contains("이 명령에만 허용: 네트워크 사용"), "{notes}");
    // The answer covers the command with this access and no other form of it.
    assert!(!answered(&gate, &Value::Null, false, false).await.0);
    assert_eq!(gate.test_command(&raw, INSTALL, &network()).await, Ok(None));
}

#[tokio::test]
async fn a_second_card_names_the_same_checks_and_is_worth_no_more() {
    let (_dir, mut gate) = asking();
    gate.limit = Duration::from_millis(30);
    let asked = gate.capability("testShell", "빌드 확인", Some("cargo test"));
    assert_eq!(asked.await, Err("APPROVAL_EXPIRED"));
    let gate = gate.test_retry();
    let (key, card) = tokio::join!(
        offer_held(&gate.shared, "room", 0, &gate.cwd, true),
        async {
            let card = gate.test_card().await;
            gate.test_answer(&card, true, false).unwrap();
            card
        }
    );
    assert_eq!(key, Ok(Some("testShell".into())));
    assert_eq!(
        [&card["again"], &card["checks"]],
        [&json!(true), &json!(["cargo test"])]
    );
    let s = gate.shared.lock().unwrap();
    assert_eq!(s.active["room"].checks, ["cargo test"]);
}

/// The folder of the project in a request of this kind.
fn place(access: &str, path: &Path) -> Value {
    json!({"fileSystem":{access:[path]}})
}

/// The card for a request and what the record says after a no.
async fn refused_card(gate: &Gate, run: impl Future<Output = Result<Verdict>>) -> (Value, String) {
    let (verdict, card) = tokio::join!(run, async {
        let card = gate.test_card().await;
        gate.test_answer(&card, false, false).unwrap();
        card
    });
    assert_eq!(verdict.unwrap().refusal, Some(Refusal::User));
    let rows = gate.test_step()["refusals"].take();
    let last = rows.as_array().unwrap().last().unwrap();
    (card, last["request"].as_str().unwrap().to_owned())
}

#[tokio::test]
async fn no_words_of_an_agent_pass_for_a_limit_that_the_host_names() {
    let (_dir, mut gate) = asking();
    gate.close(Vec::new());
    let raw = json!({"cwd":gate.cwd});
    let command = "node build.mjs && node pack.mjs";
    let dist = gate.cwd.join("dist");
    let limit = format!("이 명령에만 허용: {} 쓰기", dist.display());
    let claimed = format!("{limit}\n{command}");

    let named = place("write", &dist);
    let (card, record) = refused_card(&gate, gate.command(&raw, command, &named)).await;
    assert_eq!(card["command"], command);
    assert_eq!(card["access"], json!([{"kind":"write","text":dist}]));
    assert_eq!(card["tool"], claimed);
    assert_eq!(record, claimed);

    // The same text without that access. Nothing names a limit for it.
    let titled = |line: &str| line.starts_with("이 명령에만 허용");
    let (card, record) = refused_card(&gate, gate.command(&raw, &claimed, &Value::Null)).await;
    assert_eq!(card["access"], Value::Null);
    assert!(record.contains(&limit) && record.ends_with(command));
    assert_eq!(card["tool"], record);
    assert!(!record.lines().any(titled), "{record}");
    // With another access the line of the host stands alone in front.
    let (card, record) = refused_card(&gate, gate.command(&raw, &claimed, &network())).await;
    assert_eq!(card["command"], claimed);
    assert_eq!(card["access"], json!([{"kind":"network","text":""}]));
    assert_eq!(card["tool"], record);
    assert!(record.starts_with("이 명령에만 허용: 네트워크 사용\n"));
    assert_eq!(record.lines().filter(|line| titled(line)).count(), 1);
    // Nor in the record of a request that nobody was asked about.
    gate.refused("shell", &claimed, Refusal::Forbidden);
    let step = gate.test_step();
    let last = step["refusals"].as_array().unwrap().last().unwrap();
    assert_eq!(last["reason"], "forbidden");
    let record = last["request"].as_str().unwrap();
    assert!(!record.lines().any(titled), "{record}");
}

#[tokio::test]
async fn a_card_names_the_program_apart_from_the_text_that_it_gets() {
    let (_dir, gate) = asking();
    let raw = json!({"cwd":gate.cwd});
    let typed = "write_stdin --session-id 5 'y\n'";
    for (program, named) in [
        (Some("npm init"), "npm init"),
        (None, "확인하지 못했습니다."),
    ] {
        let run = gate.input(&raw, typed, &Value::Null, program);
        let (card, record) = refused_card(&gate, run).await;
        assert_eq!(card["command"], "y[Enter]");
        assert_eq!(card["access"], json!([{"kind":"input","text":named}]));
        assert_eq!(card["tool"], record);
        let line = record.lines().next().unwrap();
        assert!(line.starts_with("실행 중인 프로그램에 입력"), "{record}");
        assert_eq!(line.contains("npm init"), program.is_some(), "{record}");
    }
    // A command that only says so is a command.
    let claimed = "실행 중인 프로그램에 입력: npm init\ny";
    let (card, record) = refused_card(&gate, gate.command(&raw, claimed, &Value::Null)).await;
    assert_eq!(card["access"], Value::Null);
    assert_eq!(card["tool"], record);
    assert!(!record.starts_with("실행 중인"), "{record}");
}

/// Network, three places outside of the folder and four in it, in an order
/// that puts the narrow ones first.
fn eight_things(root: &Path, other: &Path) -> Value {
    json!({"network":{"enabled":true},"fileSystem":{
        "read":[root.join("a/b"), other.join("x/y")],
        "write":[root.join("a/b/c"), root.join("a"), other.join("x/y/z"), other.join("x"),
            root.join("a/b")]}})
}

#[tokio::test]
async fn a_card_names_the_widest_access_first_and_no_more_than_eight() {
    let (dir, mut gate) = asking();
    gate.close(Vec::new());
    let raw = json!({"cwd":gate.cwd});
    let command = "npm run build && npm run pack";
    let other = dir.path().canonicalize().unwrap().join("other");
    let mut access = eight_things(&gate.cwd, &other);
    let run = gate.command(&raw, command, &access);
    let (card, record) = refused_card(&gate, run).await;
    let wanted = [
        ("write", other.join("x")),
        ("read", other.join("x/y")),
        ("write", other.join("x/y/z")),
        ("write", gate.cwd.join("a")),
        ("write", gate.cwd.join("a/b")),
        ("read", gate.cwd.join("a/b")),
        ("write", gate.cwd.join("a/b/c")),
    ];
    let named = card["access"].as_array().unwrap();
    assert_eq!(named[0], json!({"kind":"network","text":""}));
    let wanted = wanted.map(|(kind, path)| json!({"kind":kind,"text":path}));
    assert_eq!(named[1..], wanted);
    assert!(record.starts_with("이 명령에만 허용: 네트워크 사용, "));

    // One more, and nobody is asked.
    let more = access["fileSystem"]["read"].as_array_mut().unwrap();
    more.push(json!(gate.cwd.join("b")));
    for command in [command, INSTALL] {
        let run = gate.test_command(&raw, command, &access);
        let refused = timeout(Duration::from_secs(2), run).await;
        let refused = refused.expect("a card was opened").unwrap().unwrap();
        assert_eq!(refused.code(), "too_many");
        assert!(refused.cause().contains('8'), "{}", refused.cause());
    }
    let told = gate.refused_command("shell", command.into(), &access, Refusal::ExtraAccess);
    assert!(told.contains(command), "{told}");
}

#[tokio::test]
async fn a_place_outside_of_the_folder_is_named_as_the_reason_also_for_joined_commands() {
    let (dir, mut gate) = asking();
    gate.close(Vec::new());
    let raw = json!({"cwd":gate.cwd});
    let other = dir.path().canonicalize().unwrap().join("other");
    let joined = "npm run build && npm run pack";
    for (command, path, reason) in [
        (INSTALL, &other, json!("outside")),
        (joined, &other, json!("outside")),
        ("npm test > log.txt", &other, json!("outside")),
        // The screen has a sentence for these without a reason.
        (joined, &gate.cwd.join("dist"), Value::Null),
        (
            "npm test > log.txt",
            &gate.cwd.join("dist"),
            json!("local-command"),
        ),
    ] {
        let access = place("write", path);
        let (card, _) = refused_card(&gate, gate.command(&raw, command, &access)).await;
        assert_eq!(card["onceReason"], reason, "{command}");
        assert_eq!(card["rememberable"], false);
    }
    // A command that runs elsewhere has to show that folder.
    let raw = json!({"cwd":gate.cwd.join("web")});
    std::fs::create_dir(gate.cwd.join("web")).unwrap();
    let access = place("write", &other);
    let (card, _) = refused_card(&gate, gate.command(&raw, joined, &access)).await;
    assert_eq!(card["onceReason"], "cwd-other");
    // The text for a running program.
    let typed = "write_stdin --session-id 5 'y\n'";
    let raw = json!({"cwd":gate.cwd});
    let run = gate.input(&raw, typed, &access, Some("npm init"));
    let (card, _) = refused_card(&gate, run).await;
    assert_eq!(card["onceReason"], "outside");
    let kinds = card["access"].as_array().unwrap().iter();
    let kinds: Vec<_> = kinds.map(|entry| entry["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["input", "write"]);
}

#[tokio::test]
async fn a_stored_request_for_more_than_a_card_can_name_is_not_shown_again() {
    let (dir, mut gate) = asking();
    gate.limit = Duration::from_millis(30);
    gate.close(Vec::new());
    let raw = json!({"command":INSTALL,"cwd":gate.cwd});
    let run = gate.test_command(&raw, INSTALL, &network()).await;
    assert_eq!(run, Err("TASK_BLOCKED"));
    let gate = gate.test_retry();
    // An earlier version kept lists of every length.
    let mut access = eight_things(&gate.cwd, &dir.path().canonicalize().unwrap().join("other"));
    let more = access["fileSystem"]["read"].as_array_mut().unwrap();
    more.push(json!(gate.cwd.join("b")));
    let stored = Extra::parse(&access).unwrap().store();
    gate.test_change(|room| {
        room["nativeRun"]["steps"][0]["heldRequest"]["extra"] = stored;
    });
    assert_eq!(gate.test_offer(|| ()).await, None);
    let notes = gate.test_notes((false, false));
    assert!(notes.contains("다시 요청하세요"), "{notes}");
}

/// A command that runs and one that waits for a card with this reason.
async fn removes(gate: &Gate, raw: &Value, command: &str, allow: bool) -> Option<Value> {
    let run = gate.test_command(raw, command, &Value::Null);
    tokio::pin!(run);
    tokio::select! {
        biased;
        refused = &mut run => {
            assert_eq!(refused, Ok(None), "{command}");
            None
        }
        card = gate.test_card() => {
            gate.test_answer(&card, allow, false).unwrap();
            let refused = (!allow).then_some(Refusal::User);
            assert_eq!(run.await, Ok(refused), "{command}");
            assert_eq!(card["rememberable"], false);
            Some(card)
        }
    }
}

#[tokio::test]
async fn full_access_asks_about_a_deletion_that_is_not_simple() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let gate = Gate::test_related_workspace(&root, &root.join("related"), true);
    // An automatic run opens the project alone, and the same rule holds there.
    for auto in [false, true] {
        gate.test_change(|room| {
            let mode = if auto { "auto" } else { "work" };
            room["nativeRun"]["requestedMode"] = json!(mode);
        });
        for (cwd, command, why) in [
            (json!(gate.cwd), "npm install lodash", ""),
            (json!(gate.cwd), "rm -rf dist && mkdir dist", ""),
            (json!(gate.cwd), "mv a.txt b.txt", ""),
            (json!(gate.cwd), "rm -rf \"$BUILD\"", "removal-unclear"),
            (json!(gate.cwd), "ls | xargs rm", "removal-unclear"),
            (json!(gate.cwd), "rm -f /srv/x", "removal-outside"),
            (json!(gate.cwd), "find . -delete", "removal-whole"),
            (Value::Null, "rm -rf dist", "removal-unclear"),
        ] {
            let raw = json!({"command":command,"cwd":cwd});
            for allow in [true, false] {
                let card = removes(&gate, &raw, command, allow).await;
                let shown = card.as_ref().and_then(|card| card["onceReason"].as_str());
                assert_eq!(shown.unwrap_or_default(), why, "{command} {cwd} {auto}");
            }
        }
    }
}

#[tokio::test]
async fn a_kept_permission_ends_where_a_deletion_is_no_longer_clear() {
    let (_dir, gate) = asking();
    let command = "rm -rf dist/old";
    std::fs::create_dir_all(gate.cwd.join("dist/old")).unwrap();
    let (allowed, card) = gate.test_ask(command, true, true).await;
    assert_eq!((allowed, &card["rememberable"]), (Ok(true), &json!(true)));
    assert_eq!(gate.test_silent(command).await, Ok(true));
    std::fs::rename(gate.cwd.join("dist"), gate.cwd.join("other")).unwrap();
    std::os::unix::fs::symlink("..", gate.cwd.join("dist")).unwrap();
    for allow in [true, false] {
        let (allowed, card) = gate.test_ask(command, allow, false).await;
        assert_eq!(allowed, Ok(allow));
        assert_eq!(card["onceReason"], "removal-unclear");
        assert_eq!(card["rememberable"], false);
    }
    std::fs::remove_file(gate.cwd.join("dist")).unwrap();
    assert_eq!(gate.test_silent(command).await, Ok(true));
    // Such a command is never kept in the first place.
    let ask = gate.ask(SHELL, "rm -rf \"$BUILD\"", true);
    let (allowed, ()) = tokio::join!(ask, async {
        let card = gate.test_card().await;
        assert_eq!(gate.test_answer(&card, true, true), Err("INVALID_INPUT"));
        gate.test_answer(&card, false, false).unwrap();
    });
    assert_eq!(allowed, Ok(false));
}

#[tokio::test]
async fn full_access_asks_about_a_typed_deletion_and_about_half_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let gate = Gate::test_related_workspace(&root, &root.join("related"), true);
    let raw = json!({"cwd":gate.cwd});
    for (text, why) in [
        ("y", None),
        ("12", None),
        ("ls -la\n", None),
        ("\u{3}", None),
        // Where that shell stands by now is not known.
        ("rm -rf dist\n", Some("removal-unclear")),
        ("ls\nrm x\r", Some("removal-unclear")),
        ("rm -rf dist", Some("removal-unclear")),
        ("ls; r", Some("local-command")),
        ("ls\nfin", Some("local-command")),
    ] {
        let command = format!("write_stdin --session-id 5 '{text}'");
        let run = gate.input(&raw, &command, &Value::Null, None);
        tokio::pin!(run);
        let shown = tokio::select! {
            biased;
            verdict = &mut run => {
                assert_eq!(verdict.unwrap().refusal, None);
                None
            }
            card = gate.test_card() => {
                gate.test_answer(&card, true, false).unwrap();
                assert_eq!(run.await.unwrap().refusal, None);
                Some(card)
            }
        };
        let reason = shown.as_ref().and_then(|card| card["onceReason"].as_str());
        assert_eq!(reason, why, "{text:?}");
    }
}

#[tokio::test]
async fn the_terminal_of_the_host_asks_about_a_deletion_with_full_access() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let gate = Gate::test_related_workspace(&root, &root.join("related"), true);
    std::fs::create_dir(gate.cwd.join("dist")).unwrap();
    let terminal = crate::terminal::Terminal::default();
    for (tool, command) in [
        ("quorum_run_command", "for d in dist; do rm -rf $d; done"),
        ("quorum_daemon_start", "rm -rf dist | npm run dev"),
    ] {
        let args = json!({"command":command,"name":"web"});
        let call = terminal.agent_call(&gate.shared, "room", 0, &gate.cwd, tool, &args);
        let (result, card) = tokio::join!(call, async {
            let card = gate.test_card().await;
            assert!(gate.cwd.join("dist").exists(), "it has run already");
            gate.test_answer(&card, false, false).unwrap();
            card
        });
        assert_eq!(result, Err("PERMISSION_REQUIRED"), "{tool}");
        assert_eq!(card["tool"], command);
        assert_eq!(card["onceReason"], "removal-unclear");
        assert!(gate.cwd.join("dist").exists());
    }
    // Nothing of this name is there.
    let args = json!({"command":"rm -f dist/none","name":"web"});
    let call = terminal.agent_call(
        &gate.shared,
        "room",
        0,
        &gate.cwd,
        "quorum_run_command",
        &args,
    );
    let result = timeout(Duration::from_secs(20), call).await;
    assert_eq!(result.expect("a card was opened").unwrap()["exitCode"], 0);
}
