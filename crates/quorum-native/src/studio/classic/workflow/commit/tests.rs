use super::super::lab::Lab;
use super::*;

fn answer(commit: bool) -> Value {
    json!({"action":"answer","message":"src/cart.js가 바뀌었습니다.","write":false,"commit":commit})
}

fn work() -> Value {
    json!({"action":"work","message":"고칩니다.","write":true,"commit":true,
        "tasks":[{"agent":"codex","stepId":"fix","title":"할인","instruction":"할인 수정","phase":"implement",
            "scope":"workspace","dependsOn":[],"computerUse":false}],
        "requirements":[{"id":"R1","source":"S1","criterion":"할인이 맞다","stepIds":["fix"],"browser":false}]})
}

/// Say something, answer it, and end the run with what the host then finds.
fn done(lab: &Lab, text: &str, decision: Value, facts: Value) -> Value {
    lab.say(text);
    lab.edit(|room, _| {
        room["nativeRun"]["uncommitted"] = json!({"count":1,"files":["src/cart.js"]});
    });
    lab.decide(decision).unwrap();
    lab.finish();
    lab.edit(|room, _| room["nativeRun"]["facts"] = facts);
    lab.view()["run"].clone()
}

fn changed() -> Value {
    json!({"files":[{"path":"src/cart.js","status":"M","added":1,"removed":1}],"hidden":0,
        "commits":[],"uncommitted":1})
}

#[test]
fn only_a_statement_that_a_commit_was_made_counts_as_one() {
    for text in [
        "커밋했습니다.",
        "할인을 고쳤습니다. 커밋까지 마쳤습니다.",
        "커밋을 완료했습니다",
        "변경은 커밋되었습니다.",
        "커밋도 했습니다!",
        "I committed the change.",
        "All files have been committed as abc1234",
    ] {
        assert!(reports_commit(text), "{text}");
    }
    for text in [
        "커밋하지 않았습니다.",
        "커밋은 하지 않았습니다.",
        "커밋하지 못했습니다.",
        "커밋했는지 확인하세요.",
        "커밋했다면 되돌리세요.",
        "커밋 버튼을 누르면 완료됩니다.",
        "커밋할 변경을 정리했습니다.",
        "커밋 메시지를 제안했습니다.",
        "Nothing was committed.",
        "The change has not been committed.",
        "I haven't committed anything.",
        "It can be committed now.",
        "2 uncommitted files",
        "",
    ] {
        assert!(!reports_commit(text), "{text}");
    }
}

#[tokio::test]
async fn a_request_that_only_wants_a_commit_is_answered_with_the_button() {
    let lab = Lab::new();
    let run = done(
        &lab,
        "바뀐 것 커밋해줘",
        answer(true),
        json!({"uncommitted":1}),
    );
    assert_eq!(run["outcome"]["state"], "answered");
    let actions = json!([{"id":"commit","primary":true}]);
    assert_eq!(run["outcome"]["actions"], actions);
    let room = lab.room();
    let said = rows(&room["messages"]).last().unwrap()["text"]
        .as_str()
        .unwrap();
    assert!(
        said.ends_with("‘커밋’을 눌러 파일과 메시지를 확인하세요."),
        "{said}"
    );

    let lab = Lab::new();
    let run = done(
        &lab,
        "커밋이 뭐야?",
        answer(false),
        json!({"uncommitted":1}),
    );
    assert_eq!(run["outcome"]["actions"], json!([]));
    lab.say("커밋해줘");
    lab.edit(|room, _| room["nativeRun"]["uncommitted"] = json!({"count":0,"files":[]}));
    lab.decide(answer(true)).unwrap();
    let room = lab.room();
    let said = rows(&room["messages"]).last().unwrap()["text"]
        .as_str()
        .unwrap();
    assert!(said.ends_with("지금 커밋할 변경은 없습니다."), "{said}");
}

#[tokio::test]
async fn a_question_about_the_commit_comes_before_the_button() {
    let lab = Lab::new();
    let question = json!({"action":"ask","message":"","write":false,"commit":true,
        "questions":["문서 변경도 함께 커밋할까요?"]});
    let run = done(&lab, "커밋해줘", question, json!({"uncommitted":2}));
    assert_eq!(run["awaitingReply"], true);
    assert_eq!(run["outcome"]["actions"], json!([]));
    let run = done(&lab, "응", answer(true), json!({"uncommitted":2}));
    assert_eq!(run["outcome"]["actions"][0]["id"], "commit");
}

#[tokio::test]
async fn work_with_a_commit_is_complete_only_after_the_user_made_it() {
    let lab = Lab::new();
    let run = done(&lab, "할인을 고치고 커밋까지 해줘", work(), changed());
    assert_eq!(
        (&run["status"], &run["outcome"]["state"]),
        (&json!("done"), &json!("blocked"))
    );
    assert_eq!(run["outcome"]["cause"], "user_action");
    assert!(
        run["outcome"]["detail"]
            .as_str()
            .unwrap()
            .contains("커밋이 남았습니다")
    );
    assert_eq!(lab.actions(), ["commit", "accept", "view_changes"]);
    let row = lab.look(|s| rooms::summary(s, &s.data["rooms"][0]));
    assert_eq!(
        (&row["state"], &row["attention"]),
        (&json!("blocked"), &json!("blocked"))
    );
    // A question does not hide it, and nobody can commit by saying "계속".
    let id = run["id"].clone();
    let asked = lab.say("계속해");
    assert_eq!(asked["openRecord"]["id"], id);
    assert_eq!(asked["openRecord"]["buttons"][0], "커밋");
    lab.decide(answer(false)).unwrap();
    lab.finish();
    assert_eq!(lab.view()["openRun"]["id"], id);
    lab.edit(|room, _| made(room, "abc1234", "할인 수정", &["src/cart.js"]));
    let view = lab.view();
    assert!(view["openRun"].is_null());
    let entry = rows(&view["history"])
        .iter()
        .find(|h| h["id"] == id)
        .unwrap();
    assert_eq!(entry["outcome"]["state"], "done");
    let commit = json!([{"sha":"abc1234","subject":"할인 수정"}]);
    assert_eq!(entry["outcome"]["commits"], commit);
}

#[tokio::test]
async fn the_user_can_finish_without_the_commit() {
    let lab = Lab::new();
    lab.commit();
    let id = done(&lab, "고치고 커밋해줘", work(), changed())["id"].clone();
    lab.edited(&["src/cart.js"]);
    lab.act(json!({"runId":id,"action":"accept"})).unwrap();
    let result = lab.view()["run"]["outcome"].clone();
    assert_eq!(result["state"], "accepted");
    assert_eq!(result["open"], json!([]));
    assert_eq!(
        result["notes"],
        json!(["요청한 커밋은 아직 하지 않았습니다."])
    );
    assert_eq!(lab.actions(), ["view_changes", "commit", "undo"]);
}

#[test]
fn the_button_is_there_only_where_the_screen_can_commit() {
    let lab = Lab::new();
    lab.finish();
    lab.edit(|room, _| room["nativeRun"]["error"] = Value::Null);
    lab.edited(&["cart.js"]);
    assert_eq!(lab.actions(), ["view_changes", "undo"], "without Git");
    lab.commit();
    lab.edited(&["cart.js", "pay.js"]);
    assert_eq!(lab.actions(), ["view_changes", "commit", "undo"]);
    lab.edit(|room, _| room["nativeRun"]["facts"]["nested"] = json!(true));
    assert_eq!(
        lab.actions(),
        ["view_changes", "undo"],
        "only a part of a repository"
    );
}

#[test]
fn a_report_of_a_commit_counts_only_if_the_host_found_one() {
    let lab = Lab::new();
    lab.finish();
    lab.edit(|room, _| {
        let row = json!({"id":"w","author":"codex","text":"고치고 커밋했습니다.","runId":"first",
            "nativeBatch":"batch","nativeStep":"edit"});
        room["messages"].as_array_mut().unwrap().push(row);
        room["nativeRun"]["error"] = Value::Null;
        room["nativeRun"]["facts"] = changed();
    });
    let result = lab.view()["run"]["outcome"].clone();
    assert_eq!(
        (&result["state"], &result["cause"]),
        (&json!("blocked"), &json!("user_action"))
    );
    assert!(
        result["detail"]
            .as_str()
            .unwrap()
            .contains("새 커밋이 없습니다")
    );
    for facts in [
        json!({"commits":[{"sha":"a","subject":"s"}],"uncommitted":1}),
        json!({"commits":[],"uncommitted":0}),
        Value::Null,
    ] {
        lab.edit(|room, _| room["nativeRun"]["facts"] = facts.clone());
        assert_eq!(lab.view()["run"]["outcome"]["state"], "done", "{facts}");
    }
}

#[test]
fn a_commit_belongs_to_the_run_that_changed_its_files() {
    let mut room = json!({"nativeRun":{"id":"a","status":"done","facts":changed()}});
    made(&mut room, "1", "other", &["README.md"]);
    assert_eq!(room["nativeRun"]["facts"]["commits"], json!([]));
    made(&mut room, "2", "mine", &["README.md", "src/cart.js"]);
    assert_eq!(room["nativeRun"]["facts"]["commits"][0]["sha"], "2");
}

#[test]
fn everybody_without_the_right_is_told_so() {
    let edit = json!({"stepId":"fix","role":"work","write":true});
    let review = json!({"stepId":"review","role":"review","write":false});
    let mut n = json!({"classic":true,"mode":"work","write":true,"startHead":"abc","steps":[edit, review],
        "nativeAccess":{"allowTestShell":true,"fullAccess":false}});
    assert_eq!(guidance(&n, &edit, false), WRITER);
    assert_eq!(guidance(&n, &review, false), REVIEWER);
    assert_eq!(guidance(&n, &edit, true), "");
    n["startHead"] = Value::Null;
    assert_eq!(guidance(&n, &edit, false), "", "a folder without Git");
    n["isolated"] = json!(true);
    assert_eq!(guidance(&n, &edit, false), "", "a copy has its own rule");
    assert_eq!(guidance(&n, &review, false), REVIEWER);
}

#[test]
fn a_commit_can_only_be_asked_for_in_a_repository() {
    let decide = json!({"role":"decide","stepId":"decide","agent":"codex"});
    let mut n = json!({"classic":true,"requestedMode":"auto","mode":"discuss","deciding":true,"mayEdit":true,
        "pool":["codex","claude"],"coordinator":"codex","hasWorkspace":true});
    let has = |n: &Value| reply::schema(n, &decide).unwrap()["properties"]["commit"].is_object();
    let told = |n: &Value| {
        let mut text = String::new();
        automatic_turn::prompt(n, &mut text);
        (
            text.contains("커밋할 수 없습니다"),
            text.contains("src/cart.js"),
        )
    };
    assert_eq!((has(&n), told(&n)), (false, (false, false)));
    n["uncommitted"] = json!({"count":1,"files":["src/cart.js"]});
    assert_eq!((has(&n), told(&n)), (true, (true, true)));
    let mut plain = json!({"commitAsked":Value::Null});
    ask(
        &mut plain,
        &json!({"commit":true,"action":"answer"}),
        &mut json!({"text":"네"}),
    );
    assert!(plain["commitAsked"].is_null());
}
