use super::super::lab::Lab;
use super::*;

fn lab_room(s: &Studio) -> Value {
    s.data["rooms"][0].clone()
}

#[test]
fn only_a_message_without_anything_else_is_a_plain_go_on() {
    for text in [
        "다시 해봐",
        "다시해봐!",
        "그래 진행해",
        "계속",
        "계속 진행해 주세요.",
        "응 이어서 해줘",
        "남은 작업 마저 해",
        "재시도",
        "ㄱㄱ",
        "Continue",
        "ok, go on",
        "please try again",
        "Yes, keep going!",
    ] {
        assert_eq!(agreement(text), Some(true), "{text}");
    }
    for text in ["응", "그래", "좋아요", "네.", "ok", "Yes please"] {
        assert_eq!(agreement(text), Some(false), "{text}");
    }
    for text in [
        "",
        "?",
        "왜 실패했어?",
        "계속 실패하는 이유가 뭐야",
        "계속해도 돼?",
        "계속?",
        "다시 해봐？",
        "계속하지 마",
        "처음부터 다시 해봐",
        "다시 해봐. 로그인은 건드리지 말고",
        "@클로 이어서 해줘",
        "테스트 빼고 진행해",
        "don't continue",
        "continue with the login page",
    ] {
        assert_eq!(agreement(text), None, "{text}");
    }
}

#[tokio::test]
async fn going_on_in_words_does_what_the_first_button_does() {
    let lab = Lab::with_finding();
    let run = lab.say("다시 해봐");
    assert_ne!(run["id"], "first");
    assert_eq!(run["batch"], "batch");
    assert_eq!(run["text"], "합계를 고쳐줘");
    assert_eq!(run["deciding"], Value::Null);
    assert_eq!(rows(&run["steps"]).len(), 3);
    assert!(run["steps"][1]["reviewFeedback"].is_object());
    assert!(run["continued"].is_null());
    let room = lab.room();
    let [.., said, notice] = rows(&room["messages"]) else {
        panic!("no messages");
    };
    assert_eq!(said["author"], "user");
    assert_eq!(said["text"], "다시 해봐");
    assert_eq!(said["runId"], run["id"]);
    assert_eq!(notice["retryOf"], "first");
    assert_eq!(notice["text"], run_action::notice("fix_findings"));

    // An answer that never came is asked for again.
    let lab = Lab::new();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["mode"] = json!("discuss");
        run["write"] = json!(false);
        run["requiresEdit"] = json!(false);
        run["error"] = json!("TIMEOUT");
        run["steps"] = json!([{"stepId":"answer","role":"work","agent":"codex","write":false,
            "status":"failed","error":"TIMEOUT","dependsOn":[],"instruction":"답변"}]);
    });
    let run = lab.say("계속");
    assert_eq!(run["text"], "합계를 고쳐줘");
    assert_eq!(run["retry"], true);
    assert_eq!(run["steps"][0]["status"], "waiting");
}

#[tokio::test]
async fn going_on_in_words_means_the_open_run_also_after_an_answer() {
    for text in ["계속", "다시 해봐"] {
        let lab = Lab::with_finding();
        lab.answer();
        let run = lab.say(text);
        assert_eq!(run["batch"], "batch");
        assert_eq!(run["text"], "합계를 고쳐줘");
        assert_eq!(run["deciding"], Value::Null);
        assert_eq!(rows(&run["steps"]).len(), 3);
        let room = lab.room();
        assert!(room["nativeOpenRun"].is_null());
        assert!(rows(&room["history"]).iter().any(|h| h["id"] == "question"));
        assert_eq!(rows(&room["messages"]).last().unwrap()["retryOf"], "first");
    }

    // The answer has asked something, and the words are the reply to that.
    let lab = Lab::with_finding();
    lab.answer();
    lab.edit(|room, _| room["nativeRun"]["awaitingReply"] = json!(true));
    let run = lab.say("계속");
    assert_eq!(run["deciding"], true);
    assert_eq!(run["openRecord"]["id"], "first");
}

#[tokio::test]
async fn words_never_give_a_permission_but_use_one_that_the_user_gave() {
    let lab = Lab::new();
    let run = lab.say("계속해줘");
    assert_eq!(run["deciding"], true);
    let record = &run["openRecord"];
    assert_eq!(record["id"], "first");
    assert_eq!(record["cause"], "permission_tests");
    assert_eq!(record["buttons"][0], "테스트를 허용하고 확인");
    assert!(!can_continue(&run));
    let mut prompt = String::new();
    automatic_turn::prompt(&run, &mut prompt);
    assert!(prompt.contains("테스트를 허용하고 확인"));
    let permitted = lab.look(|s| permitted(s, &lab_room(s), "allow_tests_retry"));
    assert!(!permitted);

    // The user has permitted tests in the settings and asks to go on.
    let lab = Lab::new();
    lab.edit(|room, project| {
        room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
            "fullAccess":true,"allowTestShell":true,"computerUse":false});
    });
    let run = lab.say("계속해줘");
    assert_eq!(run["batch"], "batch");
    assert_eq!(run["steps"][1]["status"], "waiting");
    assert_eq!(run["nativeAccess"]["allowTestShell"], true);
    assert_eq!(run["nativeAccess"]["fullAccess"], false);
}

#[tokio::test]
async fn work_in_a_copy_of_its_own_goes_on_through_the_list_of_that_copy() {
    let lab = Lab::with_finding();
    lab.edit(|room, _| room["nativeRun"]["isolated"] = json!(true));
    let run = lab.say("왜 실패했어?");
    assert_eq!(run["openRecord"]["state"], "needs_fix");
    assert!(run["openRecord"]["id"].is_null());
    assert!(!can_continue(&run));
    let mut prompt = String::new();
    automatic_turn::prompt(&run, &mut prompt);
    assert!(!prompt.contains("openRun.id"));
}

#[tokio::test]
async fn an_option_or_a_pending_plan_leaves_the_message_to_the_coordinator() {
    let lab = Lab::with_finding();
    let body = json!({"text":"계속","mode":"auto","computerUse":false,"attachments":[]});
    let direct = |room: &Value, body: &Value| lab.look(|s| super::direct(s, room, body));
    let room = lab.room();
    let (run, action) = direct(&room, &body).unwrap();
    assert_eq!((&run, &*action), (&json!("first"), "fix_findings"));
    for (key, value) in [
        ("mode", json!("discuss")),
        ("write", json!(false)),
        ("taskId", json!("t")),
        ("attachments", json!([{"id":"file"}])),
        ("isolate", json!(true)),
        ("computerUse", json!(true)),
        ("automationId", json!("daily")),
        ("text", json!("계속하고 문서도 고쳐줘")),
    ] {
        let mut other = body.clone();
        other[key] = value;
        assert_eq!(direct(&room, &other), None, "{key}");
    }
    let mut planned = room.clone();
    planned["plan"] = json!({"id":"p","status":"pending"});
    assert_eq!(direct(&planned, &body), None);
    let mut finished = room;
    finished["nativeRun"]["status"] = json!("done");
    finished["nativeRun"]["error"] = Value::Null;
    assert_eq!(direct(&finished, &body), None);
}

#[tokio::test]
async fn after_a_question_the_coordinator_goes_on_with_the_open_run() {
    let lab = Lab::with_finding();
    let run = lab.say("왜 실패했어?");
    let record = &run["openRecord"];
    assert_eq!(record["request"], "합계를 고쳐줘");
    assert_eq!(record["state"], "needs_fix");
    assert_eq!(record["open"][0]["label"], "할인이 두 번 적용됩니다.");
    assert_eq!(record["continue"][0]["action"], "fix_findings");
    lab.decide(json!({"action":"answer","write":false,"message":"할인이 두 번 적용됐습니다."}))
        .unwrap();
    lab.finish();
    assert_eq!(lab.view()["state"], "needs_fix");
    assert_eq!(lab.view()["openRun"]["id"], "first");

    let run = lab.say("그럼 고쳐줘. 쿠폰 코드도 확인해");
    assert_eq!(run["deciding"], true);
    let resume = |write: bool| json!({"action":"resume","write":write,"taskId":"first","message":"고치겠습니다."});
    let next = lab.decide(resume(true)).unwrap();
    assert_eq!(next["id"], run["id"]);
    assert_eq!(next["batch"], "batch");
    assert_eq!(next["text"], "합계를 고쳐줘");
    assert_eq!(next["verifyOnly"], false);
    let steps = rows(&next["steps"]);
    assert_eq!(steps.len(), 3);
    let (fix, review) = (&steps[1], &steps[2]);
    assert_eq!(fix["status"], "waiting");
    let told = fix["instruction"].as_str().unwrap();
    assert!(told.contains("쿠폰 코드도 확인해"));
    let wish = &next["requirements"][1];
    assert_eq!(
        wish["criterion"],
        "추가 지시: 그럼 고쳐줘. 쿠폰 코드도 확인해"
    );
    assert_eq!(wish["stepIds"], json!([fix["stepId"]]));
    assert!(rows(&review["requirementIds"]).contains(&wish["id"]));
    let room = lab.room();
    assert!(room["nativeOpenRun"].is_null());
    assert!(rows(&room["history"]).iter().any(|h| h["id"] == "first"));
}

#[tokio::test]
async fn a_second_look_edits_nothing_until_the_user_asks_for_it() {
    let lab = Lab::with_finding();
    lab.say("고치지 말고 검토만 다시 해줘");
    let resume = json!({"action":"resume","write":false,"taskId":"first","message":"검토합니다."});
    let run = lab.decide(resume).unwrap();
    assert_eq!(run["batch"], "batch");
    assert_eq!(run["verifyOnly"], true);
    assert_eq!(rows(&run["steps"]).len(), 2);
    assert_eq!(run["steps"][1]["status"], "waiting");
    lab.edit(|room, _| {
        let report = json!({"author":"claude","text":"같은 문제","runId":room["nativeRun"]["id"],
            "nativeBatch":"batch","nativeStep":"review","nativeChecks":[],
            "nativeFindings":[{"id":"r1","evidence":"할인이 두 번 적용됩니다."}]});
        array(&mut room["messages"]).unwrap().push(report);
        let run = &mut room["nativeRun"];
        run["status"] = json!("failed");
        run["error"] = json!("REVIEW_BLOCKED");
        run["steps"][1]["status"] = json!("failed");
    });
    assert_eq!(lab.actions()[0], "fix_findings");
    let run = lab.say("진행해");
    assert_eq!(run["verifyOnly"], false);
    assert_eq!(rows(&run["steps"]).len(), 3);
}

fn work(task: &str) -> Value {
    json!({"action":"work","write":true,"taskId":task,"message":"고치겠습니다.",
        "tasks":[{"stepId":"coupon","agent":"codex","title":"쿠폰 고치기","instruction":"쿠폰을 고친다",
            "phase":"implement","scope":"workspace","dependsOn":[],"computerUse":false}],
        "requirements":[{"id":"R1","source":"S1","criterion":"쿠폰이 한 번만 적용된다",
            "stepIds":["coupon"],"browser":false}]})
}

#[tokio::test]
async fn new_steps_for_the_open_work_are_reviewed_against_the_first_request() {
    let lab = Lab::with_finding();
    lab.say("쿠폰도 한 번만 적용되게 해줘");
    let run = lab.decide(work("first")).unwrap();
    assert_ne!(run["batch"], "batch");
    assert_eq!(run["priorRequest"], "합계를 고쳐줘");
    let first = &run["requirements"][1];
    assert_eq!(first["criterion"], "처음 요청: 합계를 고쳐줘");
    let review = rows(&run["steps"]).last().unwrap();
    assert_eq!(review["requirementIds"], json!(["R1", first["id"]]));
    assert!(run["openRecord"].is_null());
    assert!(lab.room()["nativeOpenRun"].is_null());

    // Unrelated work is not measured by the old request.
    let lab = Lab::with_finding();
    lab.say("쿠폰도 한 번만 적용되게 해줘");
    let run = lab.decide(work("")).unwrap();
    assert!(run["priorRequest"].is_null());
    assert_eq!(rows(&run["requirements"]).len(), 1);
    assert!(lab.room()["nativeOpenRun"].is_null());
}

#[tokio::test]
async fn agreeing_with_an_answer_keeps_the_question_as_the_request() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["mode"] = json!("discuss");
        run["status"] = json!("done");
        run["error"] = Value::Null;
        run["write"] = json!(false);
        run["text"] = json!("로그인 버튼을 파란색으로 바꾸는 방법을 알려줘");
        run["steps"] = json!([{"stepId":"answer","role":"work","agent":"codex","write":false,
            "status":"done","dependsOn":[]}]);
    });
    let run = lab.say("그래 진행해");
    assert_eq!(run["deciding"], true);
    let asked = "로그인 버튼을 파란색으로 바꾸는 방법을 알려줘";
    assert_eq!(run["priorRequest"], asked);
    assert_eq!(run["priorAnswers"], json!(["그래 진행해"]));
    assert!(run["openRecord"].is_null());
    // The plan has to cover it, and so does the review.
    let mut prompt = String::new();
    requirements::plan_prompt(&run, &mut prompt);
    assert!(prompt.contains(&json!([{"id":"S1","text":asked}]).to_string()));

    lab.finish();
    assert!(lab.say("다른 버튼도 알려줘")["priorRequest"].is_null());
}

#[tokio::test]
async fn a_failed_question_is_described_to_the_coordinator() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        run["write"] = json!(false);
        run["mode"] = json!("discuss");
        run["error"] = json!("QUOTA_LIMIT");
        run["steps"] = json!([{"stepId":"decide","role":"decide","agent":"codex","write":false,
            "status":"failed","error":"QUOTA_LIMIT","dependsOn":[]}]);
    });
    let run = lab.say("클로가 짧게 다시 답해줘");
    assert!(run["openRecord"].is_null());
    let failure = &run["lastFailure"];
    assert_eq!(failure["request"], "합계를 고쳐줘");
    assert_eq!(failure["cause"], "quota");
    let run = lab.decide(work("first")).unwrap();
    assert_eq!(
        run["requirements"][1]["criterion"],
        "처음 요청: 합계를 고쳐줘"
    );
}

#[tokio::test]
async fn a_permission_changed_during_the_decision_does_not_refuse_the_work() {
    let lab = Lab::new();
    lab.finish();
    lab.say("쿠폰을 고쳐줘");
    lab.edit(|room, project| {
        room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
            "fullAccess":false,"allowTestShell":true,"computerUse":false});
    });
    let run = lab.decide(work("")).unwrap();
    assert_eq!(run["write"], true);
    assert_eq!(run["nativeAccess"]["allowTestShell"], true);
}
