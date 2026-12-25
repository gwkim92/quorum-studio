//! With full access an agent runs its commands itself. It has to bring each
//! one to the host first, which lets all pass but those that delete or move
//! files where nobody can tell the place.
use super::*;
use crate::{
    studio::classic::integrations::consent::{self, Permitted},
    terminal::mentions_removal,
    tools::Bundle,
};

/// Codex asks about every command. The other policies leave out the ones that
/// no sandbox limits.
pub(super) const POLICY: &str = "untrusted";
/// The host never hears about the commands of this agent. Without this end the
/// agent would get one refusal after the other, or nobody would be asked.
pub(super) const CLAUDE: &str = "CLAUDE_CANNOT_ASK";
const CODEX: &str = "CODEX_CANNOT_ASK";

impl Link {
    /// Why such a command does not run.
    pub(super) async fn watched(&self, raw: &Value, command: &str) -> Result<Option<Refusal>> {
        match &self.options.gate {
            Some(gate) => gate.watched(raw, command).await,
            None => Ok(mentions_removal(command).then_some(Refusal::Unavailable)),
        }
    }

    /// The settings of an administrator can keep Codex from asking the host.
    pub(super) fn codex_must_ask(&self, reply: &Value, scope: &codex_scope::Scope) -> Result<()> {
        let policy = &reply["approvalPolicy"];
        if policy.is_null() || policy == POLICY {
            if !scope.must_not_ask {
                return Ok(());
            }
            let who = reply["approvalsReviewer"].as_str().unwrap_or_default();
            return Err(self.unasked(CODEX, format!("approvalsReviewer: {who}")));
        }
        Err(self.unasked(CODEX, format!("approvalPolicy: {policy}")))
    }

    /// Codex may have a rule that allows a command by itself. It says so
    /// only by its result.
    pub(super) fn codex_has_asked(&self, params: &Value) -> Result<()> {
        let done = &params["item"];
        let ran = done["type"] == "commandExecution" && done["status"] != "declined";
        let Some(command) = activity::command(done).filter(|_| self.watches && ran) else {
            return Ok(());
        };
        let place = json!({"threadId":params["threadId"],"itemId":done["id"]});
        if self.program(&place).is_some() {
            return Ok(());
        }
        let Some(gate) = &self.options.gate else {
            return Ok(());
        };
        if !gate.missed(done, command) {
            return Ok(());
        }
        Err(self.unasked(CODEX, command.to_owned()))
    }

    /// Claude has to bring every command that a rule of the host names. A row
    /// that shows the opposite ends the turn, because the next command would
    /// go the same way.
    pub(super) fn claude_has_asked(&mut self, row: &Value) -> Result<()> {
        let Some(why) = self.asks.as_mut().and_then(|asks| asks.missing(row)) else {
            return Ok(());
        };
        Err(self.unasked(CLAUDE, why))
    }

    fn unasked(&self, code: &'static str, why: String) -> &'static str {
        self.fail(failure::unasked(code, &why))
    }
}

/// What the turn of Claude shows about its questions to the host.
pub(super) struct Asks {
    asked: consent::Asked,
    /// Every command has to come. Otherwise some run by a rule.
    all: bool,
    running: HashMap<String, String>,
    unheard: usize,
}

impl Asks {
    pub(super) fn new(scope: &consent::Scope, all: bool) -> Self {
        Self {
            asked: scope.asked(),
            all,
            running: HashMap::new(),
            unheard: 0,
        }
    }

    /// Why Claude cannot ask, as far as this row tells it.
    fn missing(&mut self, row: &Value) -> Option<String> {
        if row["type"] == "system" && row["subtype"] == "init" {
            return not_connected(&row["mcp_servers"]);
        }
        if failure::names_the_question(row) {
            return failure::said(row);
        }
        let blocks = row["message"]["content"].as_array()?;
        for block in blocks {
            let id = |key: &str| block[key].as_str().unwrap_or_default().to_owned();
            match block["type"].as_str() {
                Some("tool_use") if block["name"] == "Bash" => {
                    let command = block["input"]["command"].as_str().unwrap_or_default();
                    self.running.insert(id("id"), command.to_owned());
                }
                Some("tool_result") => {
                    let id = id("tool_use_id");
                    let Some(command) = self.running.remove(&id) else {
                        continue;
                    };
                    if self.is_cut_off(&id, &command, block) {
                        return Some(format!("MCP {}: closed", consent::SERVER));
                    }
                    if self.unanswered(&id, &command, block) {
                        return Some(words_of(block).unwrap_or(command));
                    }
                }
                _ => (),
            }
        }
        None
    }

    /// The way to the host has closed in the middle of the turn, so that no
    /// other command could run, either. A known check needs no answer.
    fn is_cut_off(&self, id: &str, command: &str, result: &Value) -> bool {
        let by_a_rule = || !self.all && TEST_COMMANDS.iter().any(|test| command.starts_with(test));
        result["is_error"] == true
            && self.asked.is_closed()
            && !self.asked.about(id, command)
            && !by_a_rule()
    }

    fn unanswered(&mut self, id: &str, command: &str, result: &Value) -> bool {
        let said = words_of(result).unwrap_or_default();
        if NOT_ASKED.iter().any(|words| said.starts_with(words)) {
            return said.starts_with(INVALID) || !self.asked.about(id, command);
        }
        if !self.all || self.asked.about(id, command) {
            return false;
        }
        // A rule of the user can refuse a single command without a question.
        if result["is_error"] == true {
            self.unheard += 1;
            return self.unheard > 1 && self.asked.nothing();
        }
        true
    }
}

const INVALID: &str = "Permission prompt tool returned an invalid result";
/// What Claude puts in place of a result when nobody could be asked.
const NOT_ASKED: [&str; 4] = [
    INVALID,
    "Claude requested permissions to ",
    "This command requires approval",
    "Permission to use Bash has been denied because Claude Code is running in don't ask mode",
];

fn words_of(result: &Value) -> Option<String> {
    let content = &result["content"];
    let text = content.as_str().or(content[0]["text"].as_str())?;
    Some(text.trim_start().to_owned())
}

/// A version that does not wait for its servers calls this one pending.
fn not_connected(servers: &Value) -> Option<String> {
    let servers = servers.as_array()?;
    let own = servers.iter().find(|one| one["name"] == consent::SERVER);
    let state = match own {
        Some(own) => own["status"].as_str().unwrap_or("connected"),
        None => "missing",
    };
    let works = matches!(state, "connected" | "pending");
    (!works).then(|| format!("MCP {}: {state}", consent::SERVER))
}

/// Make Claude ask about the commands that it would carry out by itself. It
/// gets its other servers and the one that answers.
pub(super) fn claude(
    options: &Options,
    cwd: &Path,
    others: Option<&Bundle>,
    cmd: &mut Command,
    flags: &mut Vec<String>,
) -> Result<(Bundle, consent::Scope)> {
    let permitted = if options.full_access {
        Permitted::All
    } else {
        Permitted::Tests
    };
    // Its next command would start where the last one has ended.
    cmd.env("CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR", "1");
    flags.extend(consent::flags(permitted));
    let (relay, scope) =
        consent::listen(options.gate.as_ref(), cwd, permitted).map_err(|_| CLAUDE)?;
    let mut servers = others.map_or_else(Vec::new, |bundle| bundle.0.clone());
    servers.push(relay);
    Ok((Bundle::new(servers)?, scope))
}

#[cfg(test)]
mod tests {
    use super::super::transport_tests::{codex_turn, scripted_link, sq};
    use super::*;
    use crate::studio::classic::integrations::Gate;

    const ASKS: &str = "item/commandExecution/requestApproval";

    struct Room {
        _dir: tempfile::TempDir,
        gate: Gate,
        project: PathBuf,
    }

    impl Room {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let gate = Gate::test_related_workspace(&root, &root.join("related"), true);
            Self {
                _dir: dir,
                gate,
                project: root.join("primary"),
            }
        }

        fn asks(&self, command: &str) -> Value {
            let command = format!("/bin/zsh -lc {}", sq(command));
            json!({"method":ASKS,"id":90,"params":{"threadId":"t1","turnId":"now","itemId":"one",
                "command":command,"cwd":self.project}})
        }

        fn options(&self) -> Options {
            Options {
                gate: Some(self.gate.clone()),
                full_access: true,
                ..Options::default()
            }
        }

        /// How the turn of a Codex with full access ends, and what it hears.
        async fn ends(&self, script: &str, options: Options) -> (Result<String>, Vec<Value>) {
            let (result, heard, _) = scripted_link("codex", true, script, options, |link| {
                link.watches = true;
                link.registered = self.project.clone();
            })
            .await;
            (result, heard)
        }

        async fn turn(&self, script: &str, options: Options) -> Vec<Value> {
            let (result, heard) = self.ends(script, options).await;
            assert_eq!(result.as_deref(), Ok("reported"));
            heard
        }

        async fn hears(&self, row: &Value, options: Options) -> Value {
            let heard = self.turn(&codex_turn(&[row], "reported"), options).await;
            let reply = heard.iter().find(|r| r["id"] == 90).unwrap();
            reply["result"]["decision"].clone()
        }
    }

    #[tokio::test]
    async fn codex_waits_for_the_user_before_it_deletes_something_unclear() {
        let room = Room::new();
        // Everything that ran with full access before still does, without a
        // card and without a line for each command in the record.
        for command in [
            "git push origin main",
            "npm publish",
            "cat .env | head",
            "rm -rf dist && mkdir dist",
            "curl https://example.com",
        ] {
            let heard = room.hears(&room.asks(command), room.options()).await;
            assert_eq!(heard, "accept", "{command}");
        }
        assert!(room.gate.test_step()["trace"].is_null());
        for (command, allow, why) in [
            ("rm -rf \"$BUILD\"", true, "removal-unclear"),
            ("for f in *.js; do rm $f; done", false, "removal-unclear"),
            ("rm -rf /srv/x .env", true, "removal-outside"),
            ("rm -rf .", false, "removal-whole"),
        ] {
            let row = room.asks(command);
            let (heard, card) = tokio::join!(room.hears(&row, room.options()), async {
                let card = room.gate.test_card().await;
                room.gate.test_answer(&card, allow, false).unwrap();
                card
            });
            assert_eq!(heard, if allow { "accept" } else { "decline" });
            assert_eq!(card["tool"], command);
            assert_eq!(card["onceReason"], why);
            assert_eq!(card["rememberable"], false);
        }
        // The folder of the request decides, and one without a folder is none.
        let mut row = room.asks("rm -rf dist");
        row["params"]["cwd"] = Value::Null;
        let (heard, _) = tokio::join!(room.hears(&row, room.options()), async {
            let card = room.gate.test_card().await;
            room.gate.test_answer(&card, false, false).unwrap();
        });
        assert_eq!(heard, "decline");
    }

    #[tokio::test]
    async fn codex_deletes_nothing_if_nobody_can_be_asked() {
        let room = Room::new();
        let options = || Options {
            gate: None,
            ..room.options()
        };
        let heard = room.hears(&room.asks("npm install"), options()).await;
        assert_eq!(heard, "accept");
        let heard = room.hears(&room.asks("rm -rf \"$BUILD\""), options()).await;
        assert_eq!(heard, "decline");
    }

    #[tokio::test]
    async fn codex_edits_files_as_before() {
        let room = Room::new();
        let mut row = json!({"method":"item/fileChange/requestApproval","id":90,
            "params":{"threadId":"t1","turnId":"now","itemId":"one"}});
        assert_eq!(room.hears(&row, room.options()).await, "accept");
        row["params"]["threadId"] = json!("other");
        let script = codex_turn(&[&row], "reported");
        let (_, heard, _) = scripted_link("codex", true, &script, room.options(), |link| {
            link.watches = true;
        })
        .await;
        let allowed = heard
            .iter()
            .any(|row| row["result"]["decision"] == "accept");
        assert!(!allowed, "{heard:?}");
    }

    #[tokio::test]
    async fn codex_has_to_ask_or_the_turn_ends() {
        let room = Room::new();
        let auto = json!({"approvalPolicy":POLICY,"approvalsReviewer":"auto_review"});
        for (answer, why) in [
            (json!({}), None),
            (json!({"approvalPolicy":POLICY}), None),
            (
                json!({"approvalPolicy":"on-request"}),
                Some("approvalPolicy: \"on-request\""),
            ),
            (
                json!({"approvalPolicy":"never"}),
                Some("approvalPolicy: \"never\""),
            ),
            (auto, Some("approvalsReviewer: auto_review")),
        ] {
            let mut answer = answer;
            answer["thread"] = json!({"id":"t1"});
            let script = format!(
                r#"while IFS= read -r l; do printf '%s\n' "$l" >&2
case "$l" in
*'"initialize"'*) echo '{{"id":1,"result":{{}}}}';;
*thread/start*) printf '%s\n' {};;
*turn/start*) printf '%s\n' {} {};;
esac; done"#,
                sq(json!({"id":2,"result":answer})),
                sq(
                    json!({"method":"item/agentMessage/delta","params":{"threadId":"t1","delta":"reported"}})
                ),
                sq(
                    json!({"method":"turn/completed","params":{"threadId":"t1","turn":{"status":"completed"}}})
                ),
            );
            let options = room.options();
            let failure = options.failure.clone();
            let (end, heard) = room.ends(&script, options).await;
            let sent = |method| heard.iter().find(|row| row["method"] == method);
            let start = &sent("thread/start").unwrap()["params"];
            assert_eq!(start["approvalPolicy"], POLICY);
            assert_eq!(start["sandbox"], "danger-full-access");
            for name in ["features.unified_exec", "features.unified_exec_tty"] {
                assert_eq!(start["config"][name], false);
            }
            let Some(why) = why else {
                assert_eq!(end.as_deref(), Ok("reported"), "{answer}");
                let turn = &sent("turn/start").unwrap()["params"];
                assert!(turn["approvalPolicy"].is_null(), "{answer}");
                assert!(turn["sandboxPolicy"].is_null());
                continue;
            };
            // The agent has not even heard the request.
            assert_eq!(end, Err(CODEX), "{answer}");
            assert!(sent("turn/start").is_none());
            assert_eq!(failure.get().unwrap().detail.as_deref(), Some(why));
        }
        // The run itself says why. No second note stands beside it.
        assert!(room.gate.test_step()["trace"].is_null());
    }

    #[tokio::test]
    async fn a_deletion_that_codex_did_not_ask_about_ends_the_turn() {
        let room = Room::new();
        let done = |command: &str, status: &str| {
            json!({"method":"item/completed","params":{"threadId":"t1","turnId":"now","item":{
                "type":"commandExecution","id":"one","status":status,"exitCode":0,
                "command":format!("/bin/zsh -lc {}", sq(command)),"cwd":room.project}}})
        };
        // The turn of the script goes on after an answer.
        let mut first = room.asks("npm test");
        first["params"]["itemId"] = json!("first");
        let ends = async |rows: &[&Value]| {
            let script = codex_turn(&[&[&first], rows].concat(), "reported");
            room.ends(&script, room.options()).await.0
        };
        let unclear = "rm -rf \"$BUILD\"";
        for status in ["completed", "failed"] {
            assert_eq!(ends(&[&done(unclear, status)]).await, Err(CODEX));
        }
        for command in ["rg -l old | xargs rm", "rg --pre 'rm -rf' x"] {
            let end = ends(&[&done(command, "completed")]).await;
            assert_eq!(end, Err(CODEX), "{command}");
        }
        // It did not run, or it is one that nobody has to be asked about.
        // Codex itself asks about none of the last ones.
        for (command, status) in [
            (unclear, "declined"),
            ("rm -rf dist", "completed"),
            ("npm test", "failed"),
            ("ls -la dist/rm", "completed"),
            ("cat scripts/rm-dist.sh | head -20", "completed"),
            ("grep -rn 'rm -rf' src | wc -l", "completed"),
            ("rg -n 'os.remove|unlink(' src", "completed"),
            ("nl -ba rm.js | sed -n 1,20p", "completed"),
            ("sed -n 1,20p src/rm.js", "completed"),
            ("find . -name 'rm*' -type f", "completed"),
            ("git log --oneline -5 -- src/rm.js", "completed"),
            ("git diff -- rm.js && git status --short rm.js", "completed"),
            ("head -5 rm.js; tail -5 rm.js; wc -l rm.js", "completed"),
            // The same with options that no form names
            ("rg -n -M 200 'rm -rf' .", "completed"),
            ("rg -n --no-messages 'unlinkSync' src", "completed"),
            ("rg -nL 'rm -rf' . || true", "completed"),
            ("git branch --list 'rm*'", "completed"),
        ] {
            let end = ends(&[&done(command, status)]).await;
            assert_eq!(end.as_deref(), Ok("reported"), "{command}");
        }
        let (ask, ran) = (room.asks(unclear), done(unclear, "completed"));
        let rows = [&ask, &ran];
        let (end, _) = tokio::join!(ends(&rows), async {
            let card = room.gate.test_card().await;
            room.gate.test_answer(&card, true, false).unwrap();
        });
        assert_eq!(end.as_deref(), Ok("reported"));
    }

    #[tokio::test]
    async fn a_deletion_that_is_typed_in_parts_is_judged_as_one() {
        let room = Room::new();
        let types = |id: u32, text: &str| {
            let mut row = room.asks("");
            row["id"] = json!(id);
            row["params"]["kind"] = json!("writeStdin");
            row["params"]["command"] = json!(format!("write_stdin --session-id 5 '{text}'"));
            row
        };
        let decision = |heard: &[Value], id: u32| {
            let reply = heard.iter().find(|row| row["id"] == id).unwrap();
            reply["result"]["decision"].clone()
        };
        let rows = [types(90, "r"), types(91, "m -rf dist\n"), types(92, "ls\n")];
        let script = codex_turn(&rows.each_ref(), "reported");
        let (heard, card) = tokio::join!(room.turn(&script, room.options()), async {
            let card = room.gate.test_card().await;
            room.gate.test_answer(&card, false, false).unwrap();
            card
        });
        assert_eq!(decision(&heard, 90), "accept");
        assert_eq!(decision(&heard, 91), "decline");
        let shown = card["tool"].as_str().unwrap();
        assert!(shown.ends_with("\nrm -rf dist[Enter]"), "{shown}");
        // An answer in two parts stays an answer.
        let rows = [types(90, "y"), types(91, "\n")];
        let heard = room
            .turn(&codex_turn(&rows.each_ref(), "reported"), room.options())
            .await;
        assert_eq!(
            [90, 91].map(|id| decision(&heard, id)),
            ["accept", "accept"]
        );
    }

    #[tokio::test]
    async fn a_request_of_an_unknown_conversation_is_declined_and_recorded() {
        let room = Room::new();
        let mut row = room.asks("npm install");
        row["params"]["threadId"] = json!("other");
        assert_eq!(room.hears(&row, room.options()).await, "decline");
        let step = room.gate.test_step();
        let refused = &step["refusals"][0];
        assert_eq!(refused["reason"], "stranger", "{step}");
        assert_eq!(refused["request"], "npm install");
        // A later step waits, because a part of the work was not done.
        let options = Options {
            stop_after_refusal: true,
            ..room.options()
        };
        let (end, _) = room.ends(&codex_turn(&[&row], "reported"), options).await;
        assert_eq!(end, Err("PERMISSION_REQUIRED"));
    }

    fn init(servers: Value) -> Value {
        json!({"type":"system","subtype":"init","session_id":"s1","mcp_servers":servers})
    }
    fn call(id: &str, command: &str) -> Value {
        json!({"type":"assistant","message":{"content":[
            {"type":"text","text":"x"},
            {"type":"tool_use","id":id,"name":"Bash","input":{"command":command}}]}})
    }
    fn result(id: &str, error: bool, text: &str) -> Value {
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,
            "is_error":error,"content":[{"type":"text","text":text}]}]}})
    }
    fn asks(all: bool) -> Asks {
        Asks {
            asked: consent::Asked::default(),
            all,
            running: HashMap::new(),
            unheard: 0,
        }
    }

    #[test]
    fn claude_shows_at_its_start_whether_it_can_ask() {
        let own = |status: &str| json!([{"name":"docs","status":"failed"},{"name":"quorum_consent","status":status}]);
        for all in [true, false] {
            for (servers, works) in [
                (own("connected"), true),
                (own("pending"), true),
                (own("failed"), false),
                (own("needs-auth"), false),
                (own("disabled"), false),
                (json!([]), false),
                (json!([{"name":"docs","status":"connected"}]), false),
                (Value::Null, true),
            ] {
                let missing = asks(all).missing(&init(servers.clone()));
                assert_eq!(missing.is_none(), works, "{servers}");
            }
        }
    }

    #[test]
    fn a_command_of_claude_that_nobody_was_asked_about_ends_the_turn() {
        let denied = "Claude requested permissions to use Bash, but you haven't granted it yet.";
        let invalid = "Permission prompt tool returned an invalid result. Expected a text block.";
        for all in [true, false] {
            for text in [
                denied,
                "This command requires approval",
                "Permission to use Bash has been denied because Claude Code is running in don't ask mode.",
                invalid,
            ] {
                let mut asks = asks(all);
                assert_eq!(asks.missing(&call("a", "npm test")), None);
                let why = asks.missing(&result("a", true, text));
                assert_eq!(why.as_deref(), Some(text));
            }
        }
        // It went through, so the rule of the host does not count.
        let mut all = asks(true);
        all.missing(&call("a", "ls"));
        assert!(all.missing(&result("a", false, "a.txt")).is_some());
        // Tests run by a rule, whatever they print.
        let mut tests = asks(false);
        for id in ["a", "b", "c"] {
            tests.missing(&call(id, "npm test"));
            let ended = tests.missing(&result(id, id != "a", "This is red"));
            assert_eq!(ended, None);
        }
        // Whoever was asked has answered, and may have said the same words.
        let mut heard = asks(true);
        for (id, error, text) in [
            ("a", false, "a.txt"),
            ("b", true, "red"),
            ("c", true, denied),
        ] {
            heard.asked.note(id, "ls");
            heard.missing(&call(id, "ls"));
            assert_eq!(heard.missing(&result(id, error, text)), None, "{text}");
        }
        heard.missing(&call("d", "ls"));
        assert!(heard.missing(&result("d", true, invalid)).is_some());
        // An older version asks without the id.
        let mut old = asks(true);
        old.asked.note("", "npm test");
        old.missing(&call("a", "npm test"));
        assert_eq!(old.missing(&result("a", false, "ok")), None);
        // One refusal can be a rule of the user. If all are, nobody is asked.
        let mut refused = asks(true);
        refused.missing(&call("a", "git push"));
        assert_eq!(refused.missing(&result("a", true, "Denied")), None);
        refused.missing(&call("b", "ls"));
        assert!(refused.missing(&result("b", true, "Denied")).is_some());
        let mut ruled = asks(true);
        for id in ["a", "b", "c"] {
            ruled.missing(&call(id, "git push"));
            assert_eq!(ruled.missing(&result(id, true, "Denied")), None);
            ruled.asked.note("z", "ls");
        }
        // Another tool has nothing to ask.
        let mut other = asks(true);
        let mut row = call("a", "");
        row["message"]["content"][1]["name"] = json!("Read");
        other.missing(&row);
        assert_eq!(other.missing(&result("a", false, "text")), None);
    }

    #[test]
    fn a_way_to_the_host_that_closes_in_the_middle_ends_the_turn() {
        let lost = "Error: Connection closed";
        for all in [true, false] {
            let mut asks = asks(all);
            for id in ["a", "b"] {
                asks.missing(&call(id, "git push"));
            }
            asks.asked.note("a", "x");
            asks.asked.close();
            // This one still has an answer, whatever it did then.
            assert_eq!(asks.missing(&result("a", true, "red")), None);
            let why = asks.missing(&result("b", true, lost));
            assert_eq!(why.as_deref(), Some("MCP quorum_consent: closed"));
        }
        // It could still ask, so this is a rule of the user.
        let mut open = asks(true);
        open.asked.note("a", "ls");
        open.missing(&call("b", "git push"));
        assert_eq!(open.missing(&result("b", true, lost)), None);
        // A known check has nothing to ask.
        let mut tests = asks(false);
        tests.asked.close();
        for id in ["a", "b"] {
            tests.missing(&call(id, "npm test"));
            assert_eq!(tests.missing(&result(id, true, "red")), None);
        }
    }

    #[test]
    fn claude_names_its_launch_options_if_it_cannot_use_them() {
        let gone = "Error: MCP tool mcp__quorum_consent__decide (passed via --permission-prompt-tool) not found. Available MCP tools: none";
        let row = json!({"type":"result","is_error":true,"errors":[gone]});
        assert_eq!(asks(true).missing(&row).as_deref(), Some(gone));
        for (log, why) in [
            (gone, true),
            ("error: unknown option '--permission-prompt-tool'", true),
            ("warning: x\nerror: unknown option '--settings'\n", true),
            ("error: unknown option '--effort'", false),
            ("--settings was read", false),
            ("command not found", false),
        ] {
            assert_eq!(failure::asks_in_vain(log), why, "{log}");
        }
        let row = json!({"type":"result","is_error":true,"errors":["Overloaded"]});
        assert_eq!(asks(true).missing(&row), None);
    }

    #[tokio::test]
    async fn the_turn_of_a_claude_that_cannot_ask_ends_with_one_reason() {
        let room = Room::new();
        let failed = json!([{"name":"quorum_consent","status":"failed"}]);
        let works = json!([{"name":"quorum_consent","status":"connected"}]);
        let said = json!({"type":"result","result":"reported"});
        for (servers, end, why) in [
            (works, Ok("reported"), None),
            (failed, Err(CLAUDE), Some("MCP quorum_consent: failed")),
        ] {
            let script = format!(
                "cat >/dev/null; printf '%s\\n' {} {}",
                sq(init(servers)),
                sq(&said)
            );
            let options = room.options();
            let failure = options.failure.clone();
            let (result, _, _) = scripted_link("claude", true, &script, options, |link| {
                link.asks = Some(asks(true));
            })
            .await;
            assert_eq!(result.as_deref().map_err(|code| *code), end);
            let detail = failure.get().and_then(|failure| failure.detail);
            assert_eq!(detail.as_deref(), why);
        }
    }

    #[test]
    fn claude_gets_the_server_that_decides_beside_its_others() {
        let room = Room::new();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _in_it = runtime.enter();
        for full_access in [true, false] {
            let options = Options {
                full_access,
                test_shell: true,
                ..room.options()
            };
            let mut cmd = Command::new("claude");
            let mut flags = Vec::new();
            let made = claude(&options, &room.project, None, &mut cmd, &mut flags);
            let (bundle, _scope) = made.unwrap();
            let names: Vec<_> = bundle.0.iter().map(|server| server.name.as_str()).collect();
            assert_eq!(names, ["quorum_consent"]);
            bundle.configure("claude", &mut flags, None);
            let settings = flags.iter().position(|flag| flag == "--settings").unwrap();
            let asks_about_all = flags[settings + 1].contains(r#""ask":["Bash"]"#);
            assert_eq!(asks_about_all, full_access);
            assert!(flags.contains(&"--permission-prompt-tool".to_owned()));
            // Claude calls the server by itself, and its model never may.
            assert!(!flags.iter().any(|flag| flag == "mcp__quorum_consent__*"));
            let fixed = cmd.as_std().get_envs().any(|(name, value)| {
                name == "CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR"
                    && value.is_some_and(|value| value == "1")
            });
            assert!(fixed);
        }
    }
}
