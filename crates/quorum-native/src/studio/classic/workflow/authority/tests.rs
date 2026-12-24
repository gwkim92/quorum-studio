use super::*;

const TEXT: &str = "할인 계산을 고쳐줘.";

fn room(text: &str, full_access: bool) -> Value {
    let mut room = json!({"id":"room","workspace":"/project","coordinator":"codex",
        "enabledAgents":["codex","claude"],"tasks":[],"history":[],
        "messages":[{"id":"user","author":"user","runId":"run","text":text}]});
    if full_access {
        room["nativeClassicAccess"] = json!({"roomId":"room","workspace":"/project",
            "allowTestShell":false,"fullAccess":true});
    }
    let body = json!({"mode":"auto","text":text});
    let project = Path::new("/project");
    let mut run = prepare(&room, &body, true, project).unwrap();
    automatic_turn::arm(&room, &mut run, &body, true, project).unwrap();
    run["id"] = json!("run");
    run["status"] = json!("running");
    room["nativeRun"] = run;
    room
}

fn edit() -> Value {
    json!({"action":"work","write":true,"message":"할인 계산을 고칩니다.",
        "tasks":[{"agent":"codex","stepId":"fix","title":"할인 계산","instruction":"순서를 고치세요.",
            "phase":"implement","scope":"workspace","dependsOn":[],"computerUse":false}],
        "requirements":[{"id":"R1","source":"S1","criterion":"할인이 맞다","stepIds":["fix"],"browser":false}]})
}

fn direct() -> Value {
    json!({"action":"direct","write":true,"message":"시작합니다.","tasks":[]})
}

/// A room whose user asked for an external change, before the decision that
/// would start it.
fn routing() -> Value {
    let mut room = room("다 배포해", true);
    let intention = json!({"action":"direct","github":"merge"});
    decision(&mut room, 0, &intention.to_string(), None).unwrap();
    assert!(delivery::routing(&room["nativeRun"]));
    room
}

/// The same object in answers that quote it, discuss it or add to it.
fn around(d: &Value) -> [String; 8] {
    [
        format!("이렇게 진행하겠습니다.\n```json\n{d}\n```"),
        format!("이렇게 진행하겠습니다.\n{d}"),
        format!("진행합니다.\nHABLYU_DECISION {d}"),
        format!("{d}\n이 결정은 실행하지 마세요. 먼저 확인이 필요합니다."),
        format!("```json\n{d}\n```\n위는 예시이고 아직 아무것도 하지 않겠습니다."),
        format!(
            "{d}\n{}",
            json!({"action":"answer","message":"보류합니다."})
        ),
        format!("> {d}"),
        format!("[{d}]"),
    ]
}

fn untouched(room: &Value) {
    let run = &room["nativeRun"];
    assert_eq!(run["deciding"], true);
    assert_eq!(run["write"], false);
    assert!(run["directWork"].is_null() && run["nativeAccess"].is_null());
    assert!(rows(&room["tasks"]).is_empty());
    assert_eq!(run["steps"][0]["status"], "waiting");
}

#[test]
fn a_decision_that_starts_something_is_the_whole_answer() {
    for (start, decided) in [(room(TEXT, false), edit()), (routing(), direct())] {
        for answer in [decided.to_string(), format!("```json\n{decided}\n```")] {
            let mut room = start.clone();
            decision(&mut room, 0, &answer, None).unwrap();
            assert_eq!(room["nativeRun"]["action"], decided["action"], "{answer}");
            assert_eq!(room["nativeRun"]["write"], true);
        }
        for answer in around(&decided) {
            let mut room = start.clone();
            decision(&mut room, 0, &answer, None).unwrap();
            untouched(&room);
            // What was only quoted must not come back as the author's own draft.
            let mut prompt = String::new();
            slips::correction(&room["nativeRun"], &mut prompt);
            assert!(prompt.contains(ONE_OBJECT), "{prompt}");
            assert!(!prompt.contains("직전 답은"), "{prompt}");
            // The second answer counts, if it is one.
            decision(&mut room, 0, &decided.to_string(), None).unwrap();
            assert_eq!(room["nativeRun"]["write"], true, "{answer}");
        }
    }
}

#[test]
fn a_field_that_no_decision_has_or_that_is_given_twice_starts_nothing() {
    let mut other = edit();
    other["approved"] = json!(true);
    let twice = edit().to_string().replacen(
        "{\"action\":\"work\"",
        "{\"action\":\"answer\",\"action\":\"work\"",
        1,
    );
    for (answer, fault) in [
        (
            other.to_string(),
            "approved: 결정에 없는 필드입니다. 빼세요.",
        ),
        (twice, ONE_OBJECT),
    ] {
        let mut room = room(TEXT, false);
        decision(&mut room, 0, &answer, None).unwrap();
        untouched(&room);
        assert_eq!(room["nativeRun"]["refused"]["faults"], json!([fault]));
    }
}

#[test]
fn every_field_that_a_decision_is_asked_for_is_known() {
    let mut run = room(TEXT, false)["nativeRun"].take();
    run["earlierFiles"] = json!([{"id":"a","name":"a.csv"}]);
    run["uncommitted"] = json!({"count":1});
    let known = json!(Form::default());
    for step in ["decide", "plan"] {
        let step = json!({"role":step,"stepId":step,"agent":"codex"});
        let schema = reply::schema(&run, &step).unwrap();
        for name in schema["properties"].as_object().unwrap().keys() {
            assert!(known.get(name).is_some(), "{name}");
        }
    }
    let mut example = String::new();
    automatic_turn::prompt(&run, &mut example);
    let line = example
        .lines()
        .find(|l| l.starts_with("{\"action\":\"행동\""));
    assert!(super::known(line.unwrap()).is_some());
}

#[test]
fn an_answer_that_starts_nothing_may_have_words_in_front_of_it() {
    let mut plan = edit();
    plan["action"] = json!("plan");
    for d in [
        plan,
        json!({"action":"answer","message":"정상입니다.","write":false}),
        json!({"action":"consult","message":"묻겠습니다.","consultations":[{"agent":"claude","question":"?"}]}),
    ] {
        let run = room(TEXT, false)["nativeRun"].take();
        let answers = around(&d);
        for answer in &answers[..3] {
            assert_eq!(decide(&run, answer).unwrap()["action"], d["action"]);
        }
        for answer in &answers[3..] {
            assert_eq!(decide(&run, answer).unwrap_err(), ONE_OBJECT, "{answer}");
        }
        // Somebody else wrote these.
        for lead in [
            "다음 예시를 참고했습니다.",
            "The file contains this sample:",
            "파일에 있던 내용입니다.",
        ] {
            assert!(decide(&run, &format!("{lead}\n{d}")).is_err(), "{lead}");
        }
        let mut quoting = run.clone();
        quoting["text"] = json!(format!("이 형식이 맞아?\n{d:#}"));
        assert!(decide(&quoting, &format!("확인했습니다.\n{d}")).is_err());
        assert!(decide(&quoting, &d.to_string()).is_ok());
    }
}

#[test]
fn words_in_front_never_carry_more_than_a_read_only_turn_holds() {
    let run = room(TEXT, false)["nativeRun"].take();
    let audit = json!({"action":"work","message":"확인합니다.","tasks":[{"agent":"codex","stepId":"look",
        "title":"확인","instruction":"읽으세요.","phase":"verify"}]});
    assert!(ordinary(&audit));
    for (field, value) in [
        ("/action", json!("resume")),
        ("/action", json!("approve")),
        ("/action", json!("team")),
        ("/action", json!("publish")),
        ("/write", json!(true)),
        ("/write", json!("true")),
        ("/computerUse", json!(true)),
        ("/commit", json!(true)),
        ("/files", json!(["a"])),
        ("/tasks/0/write", json!(true)),
        ("/tasks/0/computerUse", json!(true)),
        ("/tasks/0/scope", json!("external")),
    ] {
        let mut wider = audit.clone();
        let (at, key) = field.rsplit_once('/').unwrap();
        wider.pointer_mut(at).unwrap()[key] = value;
        assert!(
            decide(&run, &format!("진행합니다.\n{wider}")).is_err(),
            "{wider}"
        );
    }
}

#[test]
fn an_unclear_reading_of_the_users_words_is_asked_for_once_more_and_then_declined() {
    let intention = json!({"action":"direct","github":"merge"});
    for answer in around(&intention) {
        let mut room = room("다 배포해", true);
        assert!(delivery::confirmation(&room["nativeRun"]).is_some());
        decision(&mut room, 0, &answer, None).unwrap();
        untouched(&room);
        assert!(room["nativeRun"]["directCheck"].is_null(), "{answer}");
        let again = delivery::confirmation(&room["nativeRun"]).unwrap();
        assert!(again.contains("직전 답은 읽을 수 없었습니다."));
        let mut clear = room.clone();
        decision(&mut clear, 0, &intention.to_string(), None).unwrap();
        assert!(delivery::routing(&clear["nativeRun"]));
        decision(&mut room, 0, &answer, None).unwrap();
        untouched(&room);
        assert!(!offered(&room["nativeRun"]).contains(&"direct"));
        assert!(delivery::confirmation(&room["nativeRun"]).is_none());
    }
    // A clear "no" needs no second question.
    let mut room = room("다 배포해", true);
    let no = json!({"action":"decline","github":"none"});
    decision(&mut room, 0, &no.to_string(), None).unwrap();
    assert!(!delivery::checking(&room["nativeRun"]));
    assert!(!delivery::routing(&room["nativeRun"]));
}

#[test]
fn an_external_change_that_was_never_decided_becomes_a_question() {
    let mut room = routing();
    let quoted = format!("이전 답변입니다.\n```json\n{}\n```", direct());
    decision(&mut room, 0, &quoted, None).unwrap();
    untouched(&room);
    decision(&mut room, 0, &quoted, None).unwrap();
    let run = &room["nativeRun"];
    assert_eq!(
        (&run["action"], &run["write"]),
        (&json!("ask"), &json!(false))
    );
    assert_eq!(run["awaitingReply"], true);
    assert!(run["directAuthority"].is_null() && run["directWork"].is_null());
    let asked = rows(&room["messages"]).last().unwrap();
    assert_eq!(asked["questions"], json!(["무엇을 어디까지 반영할까요?"]));
}

#[test]
fn only_a_whole_answer_turns_a_note_into_an_edit() {
    let yes = json!({"write":true,"message":"문구를 고칩니다."});
    let no = json!({"write":false,"message":"이미 맞습니다."});
    assert_eq!(
        follow_up(&yes.to_string()),
        Some((true, "문구를 고칩니다.".into()))
    );
    for answer in around(&yes) {
        assert_eq!(follow_up(&answer), None, "{answer}");
    }
    let mut extra = yes.clone();
    extra["scope"] = json!("all");
    assert_eq!(follow_up(&extra.to_string()), None);
    assert_eq!(
        follow_up(&format!("확인했습니다.\n{no}")),
        Some((false, "이미 맞습니다.".into()))
    );
    assert_eq!(follow_up(r#"{"write":false,"message":" "}"#), None);
    assert_eq!(follow_up(r#"{"message":"고칩니다."}"#), None);
}
