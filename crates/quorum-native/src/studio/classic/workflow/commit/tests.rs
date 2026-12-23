use super::super::lab::{Lab, ids};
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
        "커밋했고 테스트도 통과했습니다.",
        "커밋했지만 푸시는 하지 않았습니다.",
        "변경을 커밋하고 푸시했습니다.",
        "커밋과 푸시를 모두 마쳤습니다.",
        "커밋 `abc1234`를 만들었습니다.",
        "새 커밋을 만들었습니다 (abc1234).",
        "**커밋**해 두었습니다.",
        "- 커밋: `abc1234` 할인 수정",
        "- 커밋 완료",
        "I've already committed the fix.",
        "Committed as abc1234.",
        "Created commit abc1234.",
    ] {
        assert!(claim::made(text), "{text}");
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
        // They only mention a commit.
        "이미 커밋됐던 설정은 그대로 두었습니다.",
        "커밋 완료 여부는 직접 확인해 주세요.",
        "마지막으로 커밋했던 버전과 결과가 같은지 확인했습니다.",
        "지난번에 커밋했다고 하신 부분을 확인하고 고쳤습니다.",
        "사용자가 커밋했을 때만 배포됩니다.",
        "I compared it with the last committed version.",
        "The already committed migration stays untouched.",
        // Somebody else, another time, a question, a quotation or a label.
        "사용자가 커밋했습니다.",
        "지난번에 커밋했습니다.",
        "커밋했어요?",
        "‘커밋했습니다’라는 문구를 바꿨습니다.",
        "\"커밋했습니다.\"라고 표시합니다.",
        "마지막으로 커밋한 뒤 바뀐 파일을 확인했습니다.",
        "커밋하고 푸시하지는 않았습니다.",
        "커밋하고 싶으면 버튼을 누르세요.",
        "커밋 메시지를 작성했습니다.",
        "기준 커밋: abc1234",
        "커밋: 하지 않음",
        "The user committed it.",
        "The file that was committed yesterday is unchanged.",
        "It uses read committed isolation.",
        "Committed files stay untouched.",
        "I made no commit.",
    ] {
        assert!(!claim::made(text), "{text}");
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

/// The writer says that it committed its change. This is what the host found.
fn claimed(request: &str, facts: Value) -> Value {
    let lab = Lab::new();
    lab.finish();
    lab.edit(|room, _| {
        let row = json!({"id":"w","author":"codex","text":"고치고 커밋했습니다.","runId":"first",
            "nativeBatch":"batch","nativeStep":"edit"});
        room["messages"].as_array_mut().unwrap().push(row);
        let run = &mut room["nativeRun"];
        run["text"] = json!(request);
        run["error"] = Value::Null;
        run["steps"][0]["changed"] = json!(!rows(&facts["files"]).is_empty());
        run["facts"] = facts;
    });
    lab.view()["run"]["outcome"].clone()
}

const NONE: &str = "커밋했다는 보고가 있지만 새 커밋이 없습니다.";

#[test]
fn a_report_of_a_commit_that_does_not_exist_is_always_corrected() {
    // Nobody asked for one, so the work itself is complete.
    for request in [
        "할인을 고쳐줘",
        "커밋하지 말고 할인만 고쳐줘",
        "고쳐줘. 커밋은 내가 할게",
        "Fix the discount but don't commit",
    ] {
        let result = claimed(request, changed());
        assert_eq!(result["state"], "done", "{request}");
        assert_eq!(result["notes"], json!([NONE]), "{request}");
        assert_eq!(ids(&result["actions"]), ["view_changes", "commit"]);
    }
    for request in ["고치고 커밋까지 해줘", "Fix it and commit it"] {
        let result = claimed(request, changed());
        let state = (&result["state"], &result["cause"]);
        assert_eq!(state, (&json!("blocked"), &json!("user_action")));
        assert_eq!(result["notes"], json!([NONE]), "{request}");
        assert_eq!(result["actions"][0]["id"], "commit");
    }
    // The only thing it reports did not happen.
    for left in [0, 1] {
        let facts = json!({"files":[],"hidden":0,"commits":[],"uncommitted":left});
        let result = claimed("할인을 고쳐줘", facts);
        assert_eq!(result["state"], "unverified", "{left}");
        assert_eq!(result["notes"], json!([NONE]));
        assert_eq!(result["detail"], "이 실행은 파일을 바꾸지 않았습니다.");
        assert_eq!(ids(&result["actions"]), ["accept"]);
    }
    // It exists, or the host cannot tell.
    let mut real = changed();
    real["commits"] = json!([{"sha":"abc1234","subject":"할인 수정"}]);
    for facts in [real, Value::Null] {
        let result = claimed("할인을 고쳐줘", facts.clone());
        assert_eq!(
            (&result["state"], &result["notes"]),
            (&json!("done"), &json!([])),
            "{facts}"
        );
    }
}

#[tokio::test]
async fn an_answer_cannot_claim_a_commit_either() {
    let claim = || json!({"action":"answer","message":"지금까지의 변경을 커밋했습니다.","write":false,"commit":false});
    let last = |lab: &Lab| rows(&lab.room()["messages"]).last().unwrap()["text"].clone();
    // The coordinator did not say that this was the wish.
    let lab = Lab::new();
    let run = done(
        &lab,
        "지금까지 한 거 커밋해줘",
        claim(),
        json!({"uncommitted":1}),
    );
    assert_eq!(
        run["outcome"]["actions"],
        json!([{"id":"commit","primary":true}])
    );
    let said = last(&lab);
    assert!(
        said.as_str()
            .unwrap()
            .ends_with("‘커밋’을 눌러 파일과 메시지를 확인하세요."),
        "{said}"
    );

    let lab = Lab::new();
    let run = done(&lab, "커밋했어?", claim(), json!({"uncommitted":1}));
    assert_eq!(run["outcome"]["actions"], json!([]));
    let said = last(&lab);
    assert_eq!(said.as_str().unwrap().matches("새로 만든 커밋").count(), 1);
    assert!(
        said.as_str()
            .unwrap()
            .ends_with("이 답변으로 새로 만든 커밋은 없습니다."),
        "{said}"
    );
    // An agent that was asked directly has no coordinator above it.
    let mut room = json!({"messages":[],"nativeRun":{"id":"run","batch":"batch","classic":true,"mode":"work",
        "write":false,"text":"@claude 커밋해줘","steps":[{"stepId":"answer","role":"work","agent":"claude","write":false}]}});
    for (text, corrected) in [("커밋했습니다.", true), ("커밋은 하지 않았습니다.", false)]
    {
        record_output(
            &mut room,
            0,
            json!({"id":"m","author":"claude","text":text}),
        )
        .unwrap();
        let said = rows(&room["messages"]).last().unwrap()["text"]
            .as_str()
            .unwrap();
        assert_eq!(
            said.ends_with("새로 만든 커밋은 없습니다."),
            corrected,
            "{said}"
        );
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

/// A complete run in a repository that changed these files.
fn complete(files: &[&str]) -> Lab {
    let lab = Lab::new();
    lab.finish();
    lab.edit(|room, _| room["nativeRun"]["error"] = Value::Null);
    lab.commit();
    lab.edited(files);
    lab
}

fn commit(lab: &Lab, sha: &str, branch: &str, paths: &[&str]) {
    lab.edit(|room, _| {
        made(room, sha, "할인 수정", paths);
        stays(room, sha, branch, paths);
    });
}

#[test]
fn the_button_stays_until_every_file_of_the_run_is_committed() {
    let lab = complete(&["cart.js", "pay.js"]);
    assert_eq!(lab.actions(), ["view_changes", "commit", "undo"]);
    commit(&lab, "abc1234", "side", &["cart.js"]);
    assert_eq!(lab.actions(), ["view_changes", "commit"]);
    assert_eq!(rows(&lab.view()["run"]["outcome"]["commits"]).len(), 1);
    let undone = |state: bool| {
        lab.edit(|room, _| {
            let changes = room["nativeCheckpoints"][0]["changes"].as_array_mut();
            let mut changes = changes.unwrap().iter_mut();
            changes.find(|f| f["path"] == "pay.js").unwrap()["undone"] = json!(state);
        });
    };
    undone(true);
    assert_eq!(lab.actions(), ["view_changes"]);
    undone(false);
    commit(&lab, "def5678", "side", &["pay.js"]);
    assert_eq!(lab.actions(), ["view_changes"]);
    // The same after a repair of a file that is in a commit already.
    lab.write("cart.js", "repaired\n");
    lab.show();
    assert_eq!(rows(&lab.view()["run"]["outcome"]["commits"]).len(), 2);
    assert!(lab.actions().contains(&"commit".to_owned()));
}

#[test]
fn undo_is_offered_only_where_it_can_follow_the_commit() {
    for (branch, paths, follows) in [
        ("side", &["cart.js"][..], true),
        ("main", &["cart.js"], false),
        ("side", &["cart.js", "mine.md"], false),
        ("side", &["mine.md"], false),
    ] {
        let lab = complete(&["cart.js"]);
        commit(&lab, "abc1234", branch, paths);
        let offered = lab.actions().contains(&"undo".to_owned());
        assert_eq!(offered, follows, "{branch} {paths:?}");
        // An earlier result has the same limits.
        lab.answer();
        let view = lab.view();
        let entry = rows(&view["history"])
            .iter()
            .find(|h| h["id"] == "first")
            .unwrap();
        let offered = ids(&entry["outcome"]["actions"]).contains(&"undo".to_owned());
        assert_eq!(offered, follows, "{branch} {paths:?} archived");
        // Undo took the commit back with the files.
        lab.edit(|room, _| taken_back(room, "abc1234def"));
        let view = lab.view();
        let entry = rows(&view["history"])
            .iter()
            .find(|h| h["id"] == "first")
            .unwrap();
        assert_eq!(entry["outcome"]["commits"], json!([]));
        assert!(ids(&entry["outcome"]["actions"]).contains(&"undo".to_owned()));
    }
}

#[test]
fn a_room_without_earlier_runs_stays_a_valid_record() {
    let run =
        json!({"id":"run","classic":true,"status":"done","facts":{"files":[{"path":"a.js"}]}});
    let mut room = json!({"id":"r","name":"R","messages":[],"tasks":[],"nativeRun":run});
    let valid = |room: &Value| quorum_store::validate_data(&json!({"version":1,"rooms":[room]}));
    made(&mut room, "abc1234", "할인 수정", &["a.js"]);
    stays(&mut room, "abc1234", "side", &["a.js"]);
    assert_eq!(room["nativeRun"]["facts"]["commits"][0]["sha"], "abc1234");
    taken_back(&mut room, "abc1234def");
    assert_eq!(room["nativeRun"]["facts"]["commits"], json!([]));
    valid(&room).unwrap();
    room["nativeOpenRun"] = room["nativeRun"].clone();
    made(&mut room, "abc1234", "할인 수정", &["a.js"]);
    valid(&room).unwrap();
}

#[test]
fn a_commit_of_other_files_is_not_the_one_that_was_asked_for() {
    let lab = complete(&["cart.js"]);
    lab.edit(|room, _| room["nativeRun"]["commitAsked"] = json!(true));
    let state = || lab.view()["run"]["outcome"]["state"].clone();
    assert_eq!(state(), "blocked");
    commit(&lab, "abc1234", "side", &["mine.md"]);
    assert_eq!(state(), "blocked");
    commit(&lab, "def5678", "side", &["cart.js"]);
    assert_eq!(state(), "done");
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
