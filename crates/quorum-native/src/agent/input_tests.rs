//! Codex asks in the same way for a command and for text that goes into a
//! program which already runs. The person has to see which one it is, and an
//! answer about such a text never holds for the next one.
use super::{
    Options,
    transport_tests::{codex_turn, scripted_with_options},
};
use crate::studio::classic::integrations::Gate;
use serde_json::{Value, json};
use std::path::PathBuf;

const ASKS: &str = "item/commandExecution/requestApproval";
const TITLE: &str = "실행 중인 프로그램에 입력";

struct Desk {
    _dir: tempfile::TempDir,
    root: PathBuf,
    gate: Gate,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let gate = Gate::test_asking(&root);
        Self {
            _dir: dir,
            root,
            gate,
        }
    }

    fn asks(&self, kind: Value, command: &str) -> Value {
        json!({"method":ASKS,"params":{"threadId":"t1","turnId":"now","itemId":"one",
            "kind":kind,"command":command,"cwd":self.root.join("primary")}})
    }

    /// Text for a running program in the words of the installed Codex.
    fn types(&self, text: &str) -> Value {
        let command = format!("write_stdin --session-id 58420 '{text}'");
        self.asks(json!("writeStdin"), &command)
    }

    /// A turn with these requests: how it ends, and what Codex hears.
    async fn turn(&self, mut rows: Vec<Value>) -> (Result<String, &'static str>, Vec<Value>) {
        for (index, row) in rows.iter_mut().enumerate() {
            if row["method"] == ASKS {
                row["id"] = json!(90 + index);
            }
        }
        let script = codex_turn(&rows.iter().collect::<Vec<_>>(), "reported");
        let options = Options {
            gate: Some(self.gate.clone()),
            stop_after_refusal: true,
            ..Options::default()
        };
        let (end, heard, _) = scripted_with_options("codex", true, &script, options).await;
        let decisions = heard.iter().map(|row| row["result"]["decision"].clone());
        (end, decisions.filter(|word| !word.is_null()).collect())
    }

    /// The same for one request with a card. Returns the card and the answer.
    async fn card(&self, row: &Value, allow: bool, remember: bool) -> (Value, Value) {
        let ((_, mut heard), card) = tokio::join!(self.turn(vec![row.clone()]), async {
            let card = self.gate.test_card().await;
            self.gate.test_answer(&card, allow, remember).unwrap();
            card
        });
        assert_eq!(heard.len(), 1);
        (card, heard.remove(0))
    }

    /// The same for one that nobody is asked about.
    async fn refused(&self, row: &Value) -> Value {
        let (end, heard) = self.turn(vec![row.clone()]).await;
        assert_eq!(heard, ["decline"], "{row}");
        assert_eq!(end, Err("PERMISSION_REQUIRED"), "{row}");
        self.last_refusal()["reason"].take()
    }

    fn last_refusal(&self) -> Value {
        let rows = self.gate.test_step()["refusals"].take();
        rows.as_array().unwrap().last().unwrap().clone()
    }
}

#[tokio::test]
async fn a_text_for_a_running_program_is_shown_as_such_every_time() {
    let desk = Desk::new();
    for (text, keys) in [
        ("y\n", "y[Enter]"),
        ("exit", "exit"),
        ("\n", "[Enter]"),
        ("\u{3}", "[Ctrl+C]"),
        ("say \"x\" $HOME\n", "say \"x\" $HOME[Enter]"),
        ("npm test\n", "npm test[Enter]"),
    ] {
        let row = desk.types(text);
        for (allow, answer) in [(true, "accept"), (true, "accept"), (false, "decline")] {
            let (card, heard) = desk.card(&row, allow, false).await;
            assert_eq!(card["tool"], keys);
            assert_eq!(card["access"][0]["kind"], "input");
            assert_eq!(card["kind"], "shell");
            assert_eq!(card["rememberable"], false, "{text}");
            assert_eq!(card["onceReason"], "local-command");
            assert_eq!(heard, answer);
        }
        let refused = desk.last_refusal();
        assert_eq!(
            (&refused["reason"], &refused["request"]),
            (&json!("user"), &json!(format!("{TITLE}\n{keys}")))
        );
    }
    // A permission of the room is about a command and never about such a text.
    let row = desk.types("exit");
    let mut command = row.clone();
    command["params"]["kind"] = json!("command");
    assert_eq!(desk.card(&command, true, true).await.1, "accept");
    assert_eq!(desk.turn(vec![command]).await.1, ["accept"]);
    assert_eq!(desk.card(&row, false, false).await.0["rememberable"], false);
}

#[tokio::test]
async fn a_card_names_the_program_that_gets_the_text() {
    let desk = Desk::new();
    let of = |thread: &str, item: &str, mut row: Value| {
        row["params"]["threadId"] = json!(thread);
        row["params"]["itemId"] = json!(item);
        row
    };
    let starts = |command: &str| desk.asks(json!("command"), command);
    let rows = vec![
        json!({"method":"thread/started","params":{"thread":{"id":"child","parentThreadId":"t1"}}}),
        of("t1", "one", starts("/bin/zsh -lc 'npm init'")),
        of("child", "one", starts("node ask.js")),
        of("t1", "one", desk.types("y\n")),
        of("child", "one", desk.types("n\n")),
        of("t1", "two", desk.types("\u{4}")),
        of("t1", "one", desk.types("npm publish\n")),
    ];
    let ((_, heard), shown) = tokio::join!(desk.turn(rows), async {
        let mut shown = Vec::new();
        for _ in 0..5 {
            let card = desk.gate.test_card().await;
            desk.gate.test_answer(&card, true, false).unwrap();
            shown.push((card["access"].clone(), card["tool"].clone()));
        }
        shown
    });
    assert_eq!(heard.iter().filter(|word| *word == "accept").count(), 5);
    let wanted = [
        ("npm init", "y[Enter]"),
        ("node ask.js", "n[Enter]"),
        ("확인하지 못했습니다.", "[Ctrl+D]"),
    ];
    let into = |program: &str| json!([{"kind":"input","text":program}]);
    assert_eq!(
        shown[2..],
        wanted.map(|(program, text)| (into(program), json!(text)))
    );
    // The record of a refused text is as clear as a card.
    let refused = desk.last_refusal();
    assert_eq!(
        refused["request"],
        format!("{TITLE}: npm init\nnpm publish[Enter]")
    );
}

#[tokio::test]
async fn a_text_that_would_be_a_forbidden_command_gets_no_card() {
    let desk = Desk::new();
    for text in [
        "npm publish --tag next\n",
        "npm\tpublish --tag next\n",
        "ls\nsudo ls\n",
        "ls\rnpm publish\r",
        "cat .env\n",
    ] {
        assert_eq!(desk.refused(&desk.types(text)).await, "forbidden", "{text}");
    }
    // Keys that change a line hide what the program reads.
    for text in ["npm publisx\u{7f}h\n", "ls\u{1b}[D\u{1b}[Dx\n"] {
        assert_eq!(desk.refused(&desk.types(text)).await, "invisible", "{text}");
    }
}

#[tokio::test]
async fn a_request_of_an_unknown_kind_gets_no_card() {
    let desk = Desk::new();
    let command = "npm install lodash";
    let typed = |command: &str| desk.asks(json!("writeStdin"), command);
    for row in [
        desk.asks(json!("humanCommand"), command),
        desk.asks(json!("later"), command),
        desk.asks(json!(7), command),
        // Nobody can tell what these would type, or where.
        typed(command),
        typed("write_stdin --session-id 58420"),
        typed("write_stdin --session-id x y"),
        typed(r#"write_stdin --session-id 58420 "$(cat x)""#),
        typed("write_stdin --session-id 58420 a b"),
    ] {
        assert_eq!(desk.refused(&row).await, "unreadable", "{row}");
    }
    // Older versions send only commands and do not name the kind.
    for kind in [Value::Null, json!("command")] {
        let (card, heard) = desk.card(&desk.asks(kind, command), true, false).await;
        assert_eq!((&card["tool"], heard), (&json!(command), json!("accept")));
    }
}

#[tokio::test]
async fn a_command_never_stands_for_a_refused_text() {
    let desk = Desk::new();
    // Nobody is asked about this text, but about a command with these words.
    let refused = desk.types("cat a\tb");
    let mut command = refused.clone();
    command["params"]["kind"] = Value::Null;
    let ((end, heard), ()) = tokio::join!(desk.turn(vec![refused, command]), async {
        let card = desk.gate.test_card().await;
        desk.gate.test_answer(&card, true, false).unwrap();
    });
    assert_eq!(heard, ["decline", "accept"]);
    assert_eq!(end, Err("PERMISSION_REQUIRED"));
}

#[tokio::test]
async fn an_unanswered_text_is_not_shown_again() {
    let mut desk = Desk::new();
    desk.gate = desk.gate.test_unattended();
    let (end, _) = desk.turn(vec![desk.types("y\n")]).await;
    assert_eq!(end, Err("TASK_BLOCKED"));
    // Its program ends with the turn, so only the agent can ask anew.
    let step = desk.gate.test_step();
    assert!(step["heldRequest"].is_null(), "{step}");
    let told = step["errorDetail"].as_str().unwrap();
    assert!(
        told.contains("에이전트가 필요할 때 다시 요청합니다"),
        "{told}"
    );
}
