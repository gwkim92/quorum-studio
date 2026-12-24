//! Claude runs its commands itself. This private relay is the tool to which it
//! brings each command that a rule of the host makes it ask about.
use super::{
    bridge,
    gate::{Gate, Refusal},
};
use crate::{
    Result,
    custom::Endpoint,
    terminal::{denied_agent_command, mentions_removal, moves, only_moves, removal},
    tools::Preset,
};
use serde_json::{Value, json};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream, unix::OwnedReadHalf},
    task::JoinSet,
    time::timeout,
};

pub(crate) const SERVER: &str = "quorum_consent";
const TOOL: &str = "decide";
const ERROR: &str = "MCP_CONNECTION";
/// Claude cannot read an answer that repeats a longer request.
const MOST_REPEATED: usize = 30_000;
/// With the permission for tests Claude carries these out in the project by
/// itself. Every other command needs an answer there as well.
const MOVES: [&str; 3] = ["rm", "rmdir", "mv"];

/// Which commands of the shell run by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Permitted {
    All,
    Tests,
}

pub(crate) struct Scope {
    _job: JoinSet<()>,
    _dir: tempfile::TempDir,
    asked: Asked,
}

impl Scope {
    pub(crate) fn asked(&self) -> Asked {
        self.asked.clone()
    }
}

/// The commands about which Claude has asked, each with the id of its call.
#[derive(Clone, Default)]
pub(crate) struct Asked {
    commands: Arc<Mutex<Vec<(String, String)>>>,
    closed: Arc<AtomicBool>,
}

impl Asked {
    fn lock(&self) -> MutexGuard<'_, Vec<(String, String)>> {
        self.commands.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
    /// Claude has lost its way to the host, or it is at its end.
    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
    pub(crate) fn note(&self, id: &str, command: &str) {
        self.lock().push((id.to_owned(), command.to_owned()));
    }
    /// An older version may leave out the id.
    pub(crate) fn about(&self, id: &str, command: &str) -> bool {
        let asked = self.lock();
        asked.iter().any(|(one, text)| one == id || text == command)
    }
    pub(crate) fn nothing(&self) -> bool {
        self.lock().is_empty()
    }
}

/// The launch options that make Claude ask. A rule to ask counts in every
/// mode, also in the one that asks for nothing else.
pub(crate) fn flags(permitted: Permitted) -> [String; 4] {
    let ask = match permitted {
        Permitted::All => vec!["Bash".to_owned()],
        Permitted::Tests => MOVES.map(|name| format!("Bash({name} *)")).to_vec(),
    };
    let settings = json!({"permissions":{"ask":ask},
        "sandbox":{"autoAllowBashIfSandboxed":false}});
    [
        "--settings".into(),
        settings.to_string(),
        "--permission-prompt-tool".into(),
        format!("mcp__{SERVER}__{TOOL}"),
    ]
}

/// Without a gate nobody can be asked, so what needs an answer is refused.
pub(crate) fn listen(
    gate: Option<&Gate>,
    cwd: &Path,
    permitted: Permitted,
) -> Result<(Preset, Scope)> {
    let dir = tempfile::Builder::new()
        .prefix("quorum-tool-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .map_err(|_| ERROR)?;
    let path = dir.path().join("mcp.sock");
    let listener = UnixListener::bind(&path).map_err(|_| ERROR)?;
    let exe = std::env::current_exe().map_err(|_| ERROR)?;
    let relay = vec!["tool-stdio".into(), path.to_str().ok_or(ERROR)?.into()];
    let preset = Preset::registered(SERVER.into(), Endpoint::Stdio(exe, relay));
    let judge = Judge {
        gate: gate.cloned(),
        cwd: cwd.to_owned(),
        permitted,
        asked: Asked::default(),
    };
    let asked = judge.asked.clone();
    let mut job = JoinSet::new();
    job.spawn(async move {
        let accepted = timeout(Duration::from_secs(240), listener.accept()).await;
        if let Ok(Ok((socket, _))) = accepted {
            drop(listener);
            let _ = serve(socket, &judge).await;
            judge.asked.close();
        }
    });
    Ok((
        preset,
        Scope {
            _job: job,
            _dir: dir,
            asked,
        },
    ))
}

async fn serve(socket: UnixStream, judge: &Judge) -> Result<()> {
    let (input, mut output) = socket.into_split();
    let mut input = BufReader::new(input);
    while let Ok(row) = bridge::read(&mut input).await {
        let id = &row["id"];
        if id.is_null() {
            continue;
        }
        let params = &row["params"];
        let result = match row["method"].as_str() {
            Some("initialize") => json!({"protocolVersion":params["protocolVersion"],
                "capabilities":{"tools":{}},"serverInfo":{"name":SERVER,"version":"1"}}),
            Some("ping") => json!({}),
            Some("tools/list") => json!({"tools":[{"name":TOOL,
                "description":"The host decides about a command before it runs. Never call this yourself.",
                "inputSchema":{"type":"object","properties":{"tool_name":{"type":"string"},
                    "input":{"type":"object"},"tool_use_id":{"type":"string"}},
                    "required":["tool_name","input"]}}]}),
            Some("tools/call") if params["name"] == TOOL => {
                let answer = tokio::select! {
                    biased;
                    answer = judge.answer(&params["arguments"]) => answer.to_string(),
                    () = ends(&mut input) => {
                        // Nobody hears the answer to this one any more.
                        judge.asked.lock().pop();
                        return Err(ERROR);
                    }
                };
                json!({"content":[{"type":"text","text":answer}]})
            }
            _ => Value::Null,
        };
        let row = if result.is_null() {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unknown method"}})
        } else {
            json!({"jsonrpc":"2.0","id":id,"result":result})
        };
        let sent = output.write_all(format!("{row}\n").as_bytes()).await;
        sent.map_err(|_| ERROR)?;
    }
    Ok(())
}

/// Wait until Claude has gone. Its next request waits as well.
async fn ends(input: &mut BufReader<OwnedReadHalf>) {
    if input.fill_buf().await.is_ok_and(|more| !more.is_empty()) {
        std::future::pending::<()>().await;
    }
}

struct Judge {
    gate: Option<Gate>,
    cwd: PathBuf,
    permitted: Permitted,
    asked: Asked,
}

impl Judge {
    async fn answer(&self, request: &Value) -> Value {
        let input = &request["input"];
        let command = input["command"].as_str();
        let id = request["tool_use_id"].as_str().unwrap_or_default();
        self.asked.note(id, command.unwrap_or_default());
        let refused = match command.filter(|_| request["tool_name"] == "Bash") {
            Some(command) => self.refuses(command).await,
            // The launch options offer no other tool that has to ask.
            None => Some(Refusal::Unavailable.cause().to_owned()),
        };
        match refused {
            Some(why) => json!({"behavior":"deny","message":why}),
            None => {
                // Older versions run what the answer repeats.
                let short = input.to_string().len() <= MOST_REPEATED;
                let input = if short { input.clone() } else { json!({}) };
                json!({"behavior":"allow","updatedInput":input})
            }
        }
    }

    /// What Claude hears about a command that does not run.
    async fn refuses(&self, command: &str) -> Option<String> {
        // Claude starts each command in the folder of the turn.
        let raw = json!({"command":command,"cwd":self.cwd});
        let tests = self.permitted == Permitted::Tests;
        // There a word for a deletion alone is nothing that anybody could allow.
        if !mentions_removal(command) || tests && !moves(command) {
            return tests.then(|| Refusal::ChecksOnly.cause().to_owned());
        }
        if tests && self.is_plain_move(command) {
            return None;
        }
        let Some(gate) = &self.gate else {
            return Some(Refusal::Unavailable.cause().to_owned());
        };
        let why = if tests {
            let verdict = gate.command(&raw, command, &Value::Null).await;
            verdict.map(|verdict| verdict.refusal)
        } else {
            gate.watched(&raw, command).await
        };
        match why {
            Ok(None) => None,
            // The user answered a card, which is on record already.
            Ok(Some(Refusal::User)) => Some(format!(
                "{} 같은 요청을 반복하지 말고 다른 방법으로 진행하거나 결과를 보고하세요.",
                Refusal::User.cause()
            )),
            Ok(Some(why)) => Some(gate.refused_command("shell", command.into(), &Value::Null, why)),
            Err(_) => Some(Refusal::Unanswered.cause().to_owned()),
        }
    }

    fn is_plain_move(&self, command: &str) -> bool {
        let others = ["git", "find", "unlink", "chmod"];
        let mut words = command.split_whitespace();
        !words.any(|word| others.contains(&word.rsplit('/').next().unwrap_or(word)))
            && !denied_agent_command(command)
            && only_moves(command)
            && removal(command, Some(&self.cwd), &self.cwd).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::Lines;

    struct Claude {
        lines: Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
        send: tokio::net::unix::OwnedWriteHalf,
        _scope: Scope,
    }

    impl Claude {
        async fn start(gate: Option<&Gate>, cwd: &Path, permitted: Permitted) -> Self {
            let (preset, scope) = listen(gate, cwd, permitted).unwrap();
            let Endpoint::Stdio(_, args) = &preset.endpoint else {
                panic!("not a program");
            };
            let (input, send) = UnixStream::connect(&args[1]).await.unwrap().into_split();
            let lines = BufReader::new(input).lines();
            Self {
                lines,
                send,
                _scope: scope,
            }
        }
        async fn call(&mut self, method: &str, params: Value) -> Value {
            let row = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
            self.send
                .write_all(format!("{row}\n").as_bytes())
                .await
                .unwrap();
            let line = self.lines.next_line().await.unwrap().unwrap();
            serde_json::from_str::<Value>(&line).unwrap()["result"].take()
        }
        async fn asks(&mut self, tool: &str, input: Value) -> Value {
            let arguments = json!({"tool_name":tool,"input":input,"tool_use_id":"t"});
            let params = json!({"name":TOOL,"arguments":arguments});
            let result = self.call("tools/call", params).await;
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
        }
        async fn runs(&mut self, command: &str) -> bool {
            let answer = self.asks("Bash", json!({"command":command})).await;
            answer["behavior"] == "allow"
        }
    }

    fn room() -> (tempfile::TempDir, Gate, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let gate = Gate::test_related_workspace(&root, &root.join("related"), true);
        (dir, gate, root.join("primary"))
    }

    #[tokio::test]
    async fn claude_waits_for_the_user_before_it_deletes_something_unclear() {
        let (_dir, gate, cwd) = room();
        let mut claude = Claude::start(Some(&gate), &cwd, Permitted::All).await;
        let hello = claude
            .call("initialize", json!({"protocolVersion":"2025-06-18"}))
            .await;
        assert_eq!(hello["protocolVersion"], "2025-06-18");
        let tools = claude.call("tools/list", json!({})).await;
        assert_eq!(tools["tools"][0]["name"], TOOL);
        // Whatever ran before with full access still does.
        for command in [
            "git push",
            "npm run build | tail",
            "rm -rf dist",
            "cat .env",
        ] {
            let input = json!({"command":command,"description":"x"});
            let answer = claude.asks("Bash", input.clone()).await;
            let allowed = json!({"behavior":"allow","updatedInput":input});
            assert_eq!(answer, allowed, "{command}");
        }
        let long = format!("cat > a.txt <<'EOF'\n{}\nEOF", "x".repeat(40_000));
        let answer = claude.asks("Bash", json!({"command":long})).await;
        assert_eq!(answer, json!({"behavior":"allow","updatedInput":{}}));
        for yes in [true, false, true] {
            let command = "rm -rf \"$BUILD\"/x";
            let (ran, card) = tokio::join!(claude.runs(command), async {
                let card = gate.test_card().await;
                gate.test_answer(&card, yes, false).unwrap();
                card
            });
            assert_eq!(ran, yes);
            assert_eq!(card["tool"], command);
            assert_eq!(card["onceReason"], "removal-unclear");
            assert_eq!(card["rememberable"], false);
        }
        for tool in ["Write", "Monitor"] {
            let input = json!({"file_path":"/etc/hosts","command":"ls"});
            assert_eq!(claude.asks(tool, input).await["behavior"], "deny");
        }
    }

    #[tokio::test]
    async fn nothing_is_deleted_if_nobody_can_be_asked() {
        let (_dir, _gate, cwd) = room();
        let mut claude = Claude::start(None, &cwd, Permitted::All).await;
        assert!(claude.runs("npm install").await);
        assert!(!claude.runs("rm -rf \"$BUILD\"/x").await);
    }

    #[tokio::test]
    async fn the_permission_for_tests_opens_nothing_more_than_before() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let gate = Gate::test_asking(&root).test_testing();
        let cwd = root.join("primary");
        std::fs::create_dir(cwd.join("src")).unwrap();
        let mut claude = Claude::start(Some(&gate), &cwd, Permitted::Tests).await;
        for command in [
            "rm -rf dist && mkdir dist",
            "mv a.txt b.txt; ls -la",
            "cd src && rm -f x.js && echo done",
        ] {
            assert!(claude.runs(command).await, "{command}");
        }
        assert!(!claude.runs("npm install").await);
        assert!(!claude.runs("mv .env old").await);
        for command in [
            "rm -rf a/../..",
            "mv a b; cd .. && ls",
            "rm -rf x && npm run y",
        ] {
            let (ran, card) = tokio::join!(claude.runs(command), async {
                let card = gate.test_card().await;
                gate.test_answer(&card, true, false).unwrap();
                card
            });
            assert!(ran);
            assert_eq!(card["tool"], command);
        }
        // Nobody is asked about a command that is no deletion itself.
        for command in [
            "npm install rimraf",
            "git commit -m 'Drop rm -rf'",
            "cat > x.sh <<'EOF'\nrm -rf x\nEOF",
            "for f in *; do rm $f; done",
            "python3 -c \"import os; os.remove('x')\"",
        ] {
            let answer = claude.asks("Bash", json!({"command":command}));
            tokio::select! {
                biased;
                answer = answer => {
                    assert_eq!(answer["behavior"], "deny", "{command}");
                    assert_eq!(answer["message"], Refusal::ChecksOnly.cause());
                }
                _ = gate.test_card() => panic!("{command}"),
            }
        }
        // With full access these run by themselves. Here they do not.
        for command in [
            "rm -rf x && git mv a b",
            "git rm -r x",
            "rm -rf x; git status",
            "rm -rf x && node --check a.js",
            "rm -rf x && cat a | sort",
            "rm -rf x && cat ~/notes.txt",
            "rm -rf x && head -3 a.txt",
            "rm -rf x; mkdir ../y",
            "rm -rf x; touch /tmp/y",
            "rm -rf \"$X\"",
            "npm test && rm -rf x",
        ] {
            let runs = claude.runs(command);
            tokio::pin!(runs);
            let ran = tokio::select! {
                biased;
                ran = &mut runs => ran,
                card = gate.test_card() => {
                    gate.test_answer(&card, false, false).unwrap();
                    runs.await
                }
            };
            assert!(!ran, "{command}");
        }
    }

    #[tokio::test]
    async fn the_host_notices_that_nobody_can_ask_any_more() {
        let (_dir, gate, cwd) = room();
        let mut claude = Claude::start(Some(&gate), &cwd, Permitted::All).await;
        assert!(claude.runs("ls").await);
        let asked = claude._scope.asked();
        assert!(!asked.is_closed());
        drop(claude.send);
        drop(claude.lines);
        let closes = async |asked: &Asked| {
            while !asked.is_closed() {
                tokio::task::yield_now().await;
            }
        };
        let limit = Duration::from_secs(10);
        timeout(limit, closes(&asked)).await.unwrap();
        assert!(asked.about("t", "ls"));
        // An open card goes with the question, which has got no answer.
        let mut claude = Claude::start(Some(&gate), &cwd, Permitted::All).await;
        let asked = claude._scope.asked();
        let command = "rm -rf \"$BUILD\"/x";
        tokio::select! {
            _ = claude.runs(command) => panic!("nobody has answered"),
            _ = gate.test_card() => (),
        }
        assert!(asked.about("t", command) && !asked.is_closed());
        drop(claude.send);
        drop(claude.lines);
        timeout(limit, closes(&asked)).await.unwrap();
        assert!(!asked.about("t", command));
    }

    #[test]
    fn claude_is_told_to_ask_and_whom() {
        let all = flags(Permitted::All);
        let settings: Value = serde_json::from_str(&all[1]).unwrap();
        assert_eq!(settings["permissions"]["ask"], json!(["Bash"]));
        assert_eq!(settings["sandbox"]["autoAllowBashIfSandboxed"], false);
        assert_eq!(
            all[2..],
            ["--permission-prompt-tool", "mcp__quorum_consent__decide"]
        );
        let tests: Value = serde_json::from_str(&flags(Permitted::Tests)[1]).unwrap();
        let moves = json!(["Bash(rm *)", "Bash(rmdir *)", "Bash(mv *)"]);
        assert_eq!(tests["permissions"]["ask"], moves);
    }
}
