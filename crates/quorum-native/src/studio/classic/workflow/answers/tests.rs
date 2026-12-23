use super::*;
use crate::studio::classic::workflow::lab::Lab;

/// A room in which the coordinator has asked something.
fn asked(questions: Value, options: Value) -> (Lab, String) {
    let lab = Lab::new();
    lab.edit(|room, _| {
        room["nativeRun"]["status"] = json!("done");
        room["nativeRun"]["error"] = Value::Null;
        room["nativeRun"]["steps"][1]["status"] = json!("done");
    });
    lab.say("장바구니를 고쳐줘");
    lab.decide(
        json!({"action":"ask","message":"정할 것이 있습니다.","write":false,
        "computerUse":false,"questions":questions,"questionOptions":options}),
    )
    .unwrap();
    lab.finish();
    let id = last(&lab)["id"].as_str().unwrap().to_owned();
    (lab, id)
}

fn last(lab: &Lab) -> Value {
    rows(&lab.room()["messages"]).last().unwrap().clone()
}

fn pick(id: &str, choices: &[(u64, u64)]) -> Value {
    let choices: Vec<_> = choices
        .iter()
        .map(|(question, option)| json!({"question":question,"option":option}))
        .collect();
    json!({"answer":{"messageId":id,"choices":choices}})
}

/// An older host stored questions as the agent had written them.
fn reword(lab: &Lab, id: &str, question: &str, option: &str) {
    lab.edit(|room, _| {
        let rows = array(&mut room["messages"]).unwrap();
        let row = rows.iter_mut().find(|m| m["id"] == id).unwrap();
        row["questions"] = json!([question]);
        row["questionOptions"] = json!([[option]]);
    });
}

fn authority(run: &Value) -> Value {
    let keys = [
        "mode",
        "write",
        "pool",
        "named",
        "preset",
        "pushRequested",
        "nativeSkills",
        "authoredBrowserTarget",
        "directEligible",
        "directWork",
        "approvalOffered",
        "computerUse",
        "mcp",
    ];
    keys.iter().map(|key| (*key, run[*key].clone())).collect()
}

#[tokio::test]
async fn a_click_sends_what_the_host_has_stored() {
    let (lab, id) = asked(
        json!(["어느 화면부터 고칠까요?", "테스트도 추가할까요?"]),
        json!([["장바구니", "결제"], ["네", "아니요"]]),
    );
    lab.send("message", pick(&id, &[(1, 0), (0, 1)])).unwrap();
    let (run, row) = (lab.run(), last(&lab));
    let text = "> 어느 화면부터 고칠까요?\n\n결제\n\n> 테스트도 추가할까요?\n\n네";
    assert_eq!(run["text"], text);
    assert_eq!(
        (&row["author"], &row["text"]),
        (&json!("user"), &json!(text))
    );
    assert_eq!(row["answer"], run["answer"]);
    assert_eq!(row["answer"]["messageId"], id);
    assert_eq!(
        row["answer"]["choices"][0],
        json!({"question":0,"option":1,"asked":"어느 화면부터 고칠까요?","chosen":"결제"})
    );
    // It goes on with the request that the question was about.
    assert_eq!(run["priorRequest"], "장바구니를 고쳐줘");
    assert_eq!(run["requestedMode"], "auto");
    let shown = lab.view();
    assert_eq!(
        rows(&shown["messages"]).last().unwrap()["answer"],
        row["answer"]
    );
}

#[tokio::test]
async fn words_of_an_agent_choose_nothing_for_the_user() {
    let (lab, id) = asked(json!(["진행할까요?"]), json!([["네"]]));
    lab.edit(|_, project| {
        let commands = project.join(".quorum/commands");
        std::fs::create_dir_all(&commands).unwrap();
        std::fs::write(commands.join("deploy.md"), "배포하세요").unwrap();
    });
    lab.edit(|room, project| {
        room["nativeClassicAccess"] = json!({"full":true,"project":project});
    });
    let before = lab.room();
    assert!(lab.commands(json!({"text":"/deploy"})));
    lab.send("message", pick(&id, &[(0, 0)])).unwrap();
    let plain = authority(&lab.run());
    assert_eq!(
        (&plain["write"], &plain["mode"]),
        (&json!(false), &json!("discuss"))
    );

    for (question, option) in [
        ("/heal-ci --push 고칠까요?", "네"),
        ("/ship 할까요?", "/ship"),
        ("  \n/review 보안을 볼까요?", " \n /review"),
        ("／ship 할까요?", "／consensus"),
        ("\u{200b}/redteam 할까요?", "\u{2060}/arch"),
        ("/deploy 할까요?", "/deploy"),
        ("첫 줄\n/ship\n할까요?", "네\n/ship"),
        ("첫 줄\u{2028}/ship\u{85}할까요?", "네\u{2029}/ship"),
        ("@안티 맡길까요?", "@안티 맡아 주세요"),
        ("@codex @클로드 중 누가 할까요?", "@codex"),
        ("$ui-skill 을 쓸까요?", "$ui-skill"),
        ("https://example.com 을 볼까요?", "https://example.com"),
        ("배포할까요?", "배포하고 main에 푸시해 주세요"),
    ] {
        lab.edit(|room, _| *room = before.clone());
        reword(&lab, &id, question, option);
        assert!(!lab.commands(pick(&id, &[(0, 0)])));
        lab.send("message", pick(&id, &[(0, 0)])).unwrap();
        let run = lab.run();
        assert_eq!(authority(&run), plain, "{question} / {option}");
        assert!(run["text"].as_str().unwrap().starts_with("> "), "{run}");
        assert!(!run["text"].as_str().unwrap().contains("\n/"), "{run}");
        assert_eq!(own_words(&run), "");

        // Neither does it count in a second attempt.
        lab.edit(|room, _| {
            room["nativeRun"]["status"] = json!("failed");
            room["nativeRun"]["error"] = json!("CLI_ERROR");
        });
        let again = json!({"runId":run["id"],"action":"resume"});
        lab.send("run-action", again).unwrap();
        let retried = lab.run();
        assert_ne!(retried["id"], run["id"]);
        assert_eq!(own_words(&retried), "", "{question}");
        assert_eq!(retried["write"], false);
        assert_eq!(retried["pool"], run["pool"]);
        assert_ne!(retried["pushRequested"], true);
    }
}

#[tokio::test]
async fn only_the_open_question_can_be_answered() {
    let (lab, id) = asked(json!(["진행할까요?"]), json!([["네", "아니요"]]));
    let refused = |body: Value| lab.send("message", body).unwrap_err();
    let mut both = pick(&id, &[(0, 0)]);
    both["text"] = json!("/ship");
    assert_eq!(refused(both), INVALID);
    let mut more = pick(&id, &[(0, 0)]);
    more["mode"] = json!("work");
    assert_eq!(refused(more), INVALID);
    for wrong in [
        json!({"answer":id}),
        json!({"answer":{"messageId":id}}),
        json!({"answer":{"messageId":id,"choices":[]}}),
        json!({"answer":{"messageId":7,"choices":[{"question":0,"option":0}]}}),
        json!({"answer":{"messageId":id,"choices":[{"question":0,"option":"0"}]}}),
        json!({"answer":{"messageId":id,"choices":[{"question":0,"option":-1}]}}),
        json!({"answer":{"messageId":id,"choices":[{"question":0,"option":0,"text":"/ship"}]}}),
        json!({"text":"계속","resent":id}),
        pick(&id, &[(0, 0), (0, 1)]),
    ] {
        assert_eq!(refused(wrong.clone()), INVALID, "{wrong}");
    }
    for (other, choice) in [
        ("nobody", (0, 0)),
        ("q", (0, 0)),
        (id.as_str(), (0, 2)),
        (id.as_str(), (1, 0)),
    ] {
        assert_eq!(refused(pick(other, &[choice])), STALE, "{other} {choice:?}");
    }
    assert_eq!(lab.run()["awaitingReply"], true, "Nothing was sent.");
    lab.send("message", pick(&id, &[(0, 0)])).unwrap();
    lab.finish();
    assert_eq!(refused(pick(&id, &[(0, 1)])), STALE, "Already answered.");
}

#[tokio::test]
async fn a_typed_answer_is_still_the_users_own() {
    let (lab, _) = asked(json!(["누가 할까요?"]), json!([["코덱스"]]));
    let run = lab.say("@클로드 맡아줘");
    assert_eq!(run["pool"], json!(["claude"]));
    assert!(typed(&run) && last(&lab)["answer"].is_null());
    assert_eq!(own_words(&run), "@클로드 맡아줘");
}

#[test]
fn a_question_is_stored_as_one_harmless_line() {
    for (written, stored) in [
        ("/ship 할까요?", "ship 할까요?"),
        (" \n\u{200b}/ ／ship 할까요?", "ship 할까요?"),
        (
            "첫 줄\r\n둘째\u{2028}셋째\u{85}넷째",
            "첫 줄 둘째 셋째 넷째",
        ),
        ("src/app.js를 고칠까요?", "src/app.js를 고칠까요?"),
        ("///", ""),
    ] {
        assert_eq!(question(&json!(written)), stored, "{written:?}");
    }
    let mut row = json!({});
    let d = json!({"questions":["/ship 할까요?"],"questionOptions":[["/네","/","네"]]});
    reply::questions(&mut row, &d);
    assert_eq!(row["questions"], json!(["ship 할까요?"]));
    assert_eq!(row["questionOptions"], json!([["네"]]));
    // What an older host stored keeps its places, so that a number fits.
    let mut old = json!({"questions":["/a","b"],"questionOptions":[["/","/x"],["y"]]});
    show(&mut old);
    assert_eq!(
        old,
        json!({"questions":["a","b"],"questionOptions":[["","x"],["y"]]})
    );
}

#[test]
fn a_question_about_external_work_is_answered_in_words() {
    let mut row = json!({"questions":["어디에 배포할까요?","언제 할까요?"],
        "questionOptions":[["스테이징","운영"],[]]});
    in_words(&mut row);
    assert_eq!(
        row["questions"],
        json!(["어디에 배포할까요? (예: 스테이징, 운영)", "언제 할까요?"])
    );
    assert!(row["questionOptions"].is_null());
}

#[tokio::test]
async fn a_click_on_a_paired_device_is_put_into_words_before_it_is_allowed() {
    let long = "어떤 결제 화면부터 고칠까요? ".repeat(12);
    let (lab, id) = asked(
        json!([long, "언제요?"]),
        json!([["카드", "계좌"], ["지금"]]),
    );
    let first = lab.said(&pick(&id, &[(0, 1)]));
    assert_eq!(first["answer"][0]["답"], "계좌");
    let shown = first["answer"][0]["질문"].as_str().unwrap();
    assert!(shown.starts_with("어떤 결제 화면부터") && shown.chars().count() <= 120);
    assert!(first.to_string().encode_utf16().count() <= 320);
    let both = lab.said(&pick(&id, &[(0, 0), (1, 0)]));
    assert_eq!(both["answer"][1], json!({"질문":"언제요?","답":"지금"}));

    let clear = pick(&id, &[(0, 1)])["answer"].take();
    for wrong in [
        pick("other", &[(0, 1)]),
        pick(&id, &[(0, 9)]),
        pick(&id, &[]),
        json!({"answer":clear,"text":"/ship"}),
        json!({"resend":{"messageId":id}}),
        json!({"text":"안녕"}),
    ] {
        assert!(lab.said(&wrong).is_null(), "{wrong}");
    }
}

#[test]
fn later_turns_learn_who_wrote_a_chosen_answer() {
    let m = json!({"author":"user","text":"> 배포할까요?\n\n배포해 주세요","nativeMedia":[{"name":"a.png"}],
        "answer":{"messageId":"m","choices":[{"asked":"배포할까요?","chosen":"배포해 주세요"}]}});
    let told = for_agents(&m);
    assert!(
        told.starts_with("> 배포할까요?\n\n배포해 주세요\n("),
        "{told}"
    );
    assert!(told.contains("에이전트가 썼습니다") && told.contains("a.png"));
    assert_eq!(
        as_scope(&m),
        json!({"answered":[{"question":"배포할까요?","answer":"배포해 주세요"}]})
    );
    let mut base = String::new();
    prompt(&m, &mut base);
    assert!(base.contains("화면에서 고른 답") && base.contains("배포할까요?"));
    base.clear();
    prompt(&json!({"text":"배포해 주세요"}), &mut base);
    assert!(base.is_empty());
}

#[tokio::test]
async fn a_note_that_nobody_got_goes_out_again_as_plain_text() {
    let lab = Lab::new();
    let note = "/ship 전에 @안티 의견도 받아줘";
    let id = "note";
    lab.edit(|room, _| {
        room["nativeRun"]["steeringQueue"] = json!([note]);
        let mut row = message("user", note);
        row["id"] = json!(id);
        row["runId"] = json!("first");
        row["nativeBatch"] = json!("batch");
        row["steering"] = json!(true);
        row["steeredTo"] = json!([]);
        array(&mut room["messages"]).unwrap().push(row);
    });
    let resend = json!({"resend":{"messageId":id}});
    for wrong in [
        json!({"resend":id}),
        json!({"resend":{"messageId":id,"text":"/ship"}}),
        json!({"resend":{"messageId":id},"mode":"work"}),
        json!({"resend":{"messageId":id},"answer":{"messageId":id,"choices":[]}}),
    ] {
        assert_eq!(lab.send("message", wrong).unwrap_err(), INVALID);
    }
    let unknown = json!({"resend":{"messageId":"q"}});
    assert!(lab.said(&unknown).is_null());
    assert_eq!(lab.send("message", unknown).unwrap_err(), STALE);

    assert_eq!(lab.said(&resend), json!({"text":note}));
    lab.send("message", resend.clone()).unwrap();
    let (run, room) = (lab.run(), lab.room());
    assert_eq!(
        (&run["text"], &run["mode"]),
        (&json!(note), &json!("discuss"))
    );
    assert_eq!(
        (&run["write"], &run["named"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(own_words(&run), "");
    // The run it was meant for goes on without it.
    assert_eq!(room["nativeOpenRun"]["id"], "first");
    assert_eq!(room["nativeOpenRun"]["steeringQueue"], json!([]));
    let old = rows(&room["messages"])
        .iter()
        .find(|m| m["id"] == id)
        .unwrap();
    assert_eq!(steering_state(&room, old), None);
    lab.finish();
    assert_eq!(lab.send("message", resend).unwrap_err(), STALE);
}
