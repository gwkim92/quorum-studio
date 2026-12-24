//! A later stage of a plan starts only if everything that the host refused in
//! the turn before was made good. These checks look at the end of that turn.
use super::{
    Options,
    transport_tests::{OPEN, codex_turn, reply, scripted_with_options, sq},
};
use crate::studio::classic::integrations::Gate;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::symlink, path::PathBuf};

const COMMAND: &str = "sh build.sh";

/// What the person does with a card. Without one no card may appear.
#[derive(Clone, Copy, PartialEq)]
enum Click {
    Allow,
    Keep,
    Refuse,
}
use Click::{Allow, Keep, Refuse};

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
        fs::create_dir(root.join("primary/web")).unwrap();
        for name in ["one", "two"] {
            fs::create_dir_all(root.join(name).join("deep")).unwrap();
            symlink(root.join(name), root.join(format!("to-{name}"))).unwrap();
        }
        Self {
            _dir: dir,
            root,
            gate,
        }
    }

    /// The usual command in the folder of the project, with other `params`.
    fn asks(&self, params: Value) -> Value {
        let mut usual = json!({"threadId":"t1","turnId":"now","command":COMMAND,
            "cwd":self.root.join("primary")});
        for (key, value) in params.as_object().unwrap() {
            usual[key] = value.clone();
        }
        json!({"method":"item/commandExecution/requestApproval","params":usual})
    }

    fn places(&self, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|name| self.root.join(name)).collect()
    }

    /// The same with the wish to write in these places.
    fn writes(&self, names: &[&str]) -> Value {
        self.asks(json!({"additionalPermissions":{"fileSystem":{"write":self.places(names)}}}))
    }

    fn options(&self, later: bool) -> Options {
        Options {
            gate: Some(self.gate.clone()),
            records: Some(self.gate.test_records()),
            stop_after_refusal: later,
            ..Options::default()
        }
    }

    async fn click(&self, click: Option<Click>) {
        if let Some(click) = click {
            let card = self.gate.test_card().await;
            let answered = self.gate.test_answer(&card, click != Refuse, click == Keep);
            answered.unwrap();
        }
    }

    /// A turn with these requests ends with a report. The host refuses all but
    /// the last one, which the person or a permission decides.
    async fn ends(
        &self,
        rows: &[Value],
        last: Option<Click>,
        later: bool,
    ) -> Result<String, String> {
        let mut rows = rows.to_vec();
        let requests = rows
            .iter_mut()
            .filter(|row| row["params"]["turnId"] == "now");
        for (index, row) in requests.enumerate() {
            row["id"] = json!(90 + index);
        }
        let rows: Vec<&Value> = rows.iter().collect();
        let script = codex_turn(&rows, "reported");
        let turn = scripted_with_options("codex", true, &script, self.options(later));
        let ((end, heard, _), ()) = tokio::join!(turn, self.click(last));
        let mut heard: Vec<&Value> = heard
            .iter()
            .map(|row| &row["result"]["decision"])
            .filter(|decision| decision.is_string())
            .collect();
        let decided = heard.pop().unwrap();
        assert_eq!(decided == "decline", last == Some(Refuse), "{rows:?}");
        assert!(heard.iter().all(|word| *word == "decline"), "{rows:?}");
        end.map_err(str::to_owned)
    }

    /// Without a later stage the report counts in any case.
    async fn check(&self, case: &str, rows: &[Value], last: Option<Click>, goes_on: bool) {
        let report = Ok("reported".to_owned());
        assert_eq!(self.ends(rows, last, false).await, report, "{case}");
        let stopped = Err("PERMISSION_REQUIRED".to_owned());
        let expected = if goes_on { report } else { stopped };
        assert_eq!(self.ends(rows, last, true).await, expected, "{case}");
    }
}

#[tokio::test]
async fn a_request_that_opens_all_of_it_makes_a_refused_one_good() {
    let desk = Desk::new();
    let refused = desk.writes(&["to-one/deep"]);
    for (case, then) in [
        ("the real place", desk.writes(&["one/deep"])),
        ("a folder around it", desk.writes(&["one"])),
        ("and more", desk.writes(&["one/deep", "two"])),
    ] {
        for click in [Allow, Refuse] {
            let rows = [refused.clone(), then.clone()];
            desk.check(case, &rows, Some(click), true).await;
        }
    }
    let all = desk.writes(&["one", "two"]);
    let twice = [desk.writes(&["to-one"]), desk.writes(&["to-two"]), all];
    desk.check("two at once", &twice, Some(Allow), true).await;
    let read = json!({"fileSystem":{"read":desk.places(&["to-one"])}});
    let read = desk.asks(json!({"additionalPermissions":read}));
    let rows = [read, desk.writes(&["one"])];
    desk.check("writing includes reading", &rows, Some(Allow), true)
        .await;
}

#[tokio::test]
async fn a_request_that_opens_less_leaves_a_refused_one_open() {
    let desk = Desk::new();
    let folder = json!(desk.root.join("primary/web"));
    let network = |places: &[&str]| {
        let write = desk.places(places);
        json!({"network":{"enabled":true},"fileSystem":{"write":write}})
    };
    let with = |access: Value| desk.asks(json!({"additionalPermissions":access}));
    let rule = json!({"host":"example.test","protocol":"https"});
    let glob = json!({"fileSystem":{"entries":[
        {"path":{"type":"glob_pattern","pattern":"/opt/**"},"access":"write"}]}});
    let mut elsewhere = desk.writes(&["to-one"]);
    elsewhere["params"]["cwd"] = folder;
    let mut nowhere = desk.writes(&["to-one"]);
    nowhere["params"]["cwd"] = Value::Null;
    let mut other = desk.writes(&["to-one"]);
    other["params"]["command"] = json!("sh other.sh");
    let mut helper = desk.writes(&["to-one"]);
    helper["params"]["threadId"] = json!("child");
    let started = json!({"method":"thread/started","params":{
        "thread":{"id":"child","parentThreadId":"t1"}}});
    let one = || desk.writes(&["one"]);
    let plain = || desk.asks(json!({}));
    let hidden = desk.gate.test_records();
    let hidden = with(json!({"fileSystem":{"write":[hidden]}}));
    let whole = with(json!({"fileSystem":{"write":[desk.root]}}));
    let reads = with(json!({"fileSystem":{"read":desk.places(&["one"])}}));
    let edit = json!({"method":"item/fileChange/requestApproval","params":{
        "threadId":"t1","turnId":"now","grantRoot":"/opt"}});
    for (case, rows) in [
        (
            "without the network",
            vec![with(network(&["to-one"])), one()],
        ),
        (
            "a rule for a host",
            vec![desk.asks(json!({"networkApprovalContext":rule})), plain()],
        ),
        (
            "one of two places",
            vec![desk.writes(&["one", "to-two"]), one()],
        ),
        ("without the place", vec![desk.writes(&["to-one"]), plain()]),
        (
            "a part of the place",
            vec![desk.writes(&["to-one"]), desk.writes(&["one/deep"])],
        ),
        (
            "reading instead of writing",
            vec![desk.writes(&["to-one"]), reads],
        ),
        (
            "another place",
            vec![desk.writes(&["to-one"]), desk.writes(&["two"])],
        ),
        ("another folder", vec![elsewhere, one()]),
        ("an unknown folder", vec![nowhere, one()]),
        ("another command", vec![other, one()]),
        ("another thread", vec![started, helper, one()]),
        ("a request nobody can read", vec![with(glob), plain()]),
        ("a hidden place", vec![hidden, whole]),
        ("a change of files", vec![edit, plain()]),
    ] {
        for click in [Allow, Refuse] {
            desk.check(case, &rows, Some(click), false).await;
        }
    }
}

#[tokio::test]
async fn a_permission_that_opens_less_leaves_a_refused_one_open() {
    let desk = Desk::new();
    let refused = desk.writes(&["to-one"]);
    let rows = [refused.clone(), desk.asks(json!({}))];
    assert!(desk.ends(&rows, Some(Keep), true).await.is_err());
    desk.check("kept for the room", &rows, None, false).await;

    let desk = Desk {
        gate: desk.gate.test_testing(),
        ..desk
    };
    let check = json!({"command":"npm test"});
    let mut refused = refused;
    refused["params"]["command"] = check["command"].clone();
    let rows = [refused, desk.asks(check)];
    desk.check("a known check", &rows, None, false).await;
}

#[tokio::test]
async fn a_command_of_antigravity_makes_no_other_tool_good() {
    let desk = Desk::new();
    let command = json!({"kind":"execute","title":"Install",
        "rawInput":{"CommandLine":"npm install lodash","Cwd":desk.root.join("primary")}});
    for refused in [
        json!({"kind":"other"}),
        json!({"kind":"fetch","title":"Fetch"}),
        json!({"kind":"other","title":"npm install lodash"}),
    ] {
        for (click, option) in [(Allow, "yes"), (Refuse, "no")] {
            for (later, expected) in [(false, Ok("report")), (true, Err("PERMISSION_REQUIRED"))] {
                let ask = |id: u32, call: &Value| {
                    sq(
                        json!({"method":"session/request_permission","id":id,"params":{
                        "sessionId":"s1","toolCall":call,"options":[
                            {"optionId":"yes","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}}),
                    )
                };
                let script = format!(
                    "{OPEN}read -r l; printf '%s\\n' {} {}; read -r l; echo \"$l\" >&2\n{}",
                    ask(98, &refused),
                    ask(99, &command),
                    reply(3, "s1", Some("report"))
                );
                let turn = scripted_with_options("anti", true, &script, desk.options(later));
                let ((end, heard, _), ()) = tokio::join!(turn, desk.click(Some(click)));
                assert_eq!(end.as_deref().map_err(|code| *code), expected, "{refused}");
                let heard = |id: u32| {
                    let row = heard.iter().find(|row| row["id"] == id).unwrap();
                    row["result"]["outcome"]["optionId"].clone()
                };
                assert_eq!((heard(98), heard(99)), (json!("no"), json!(option)));
            }
        }
    }
}
