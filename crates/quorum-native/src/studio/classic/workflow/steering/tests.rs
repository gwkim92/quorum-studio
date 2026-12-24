use super::*;

const NOTE: &str = "환불 사유 칸도 같이 넣어줘";
const COLOR: &str = "버튼 색도 바꿔줘";

/// A plan with one editor per name, and a final review by Claude.
fn room(editors: &[&str]) -> Value {
    let mut steps: Vec<_> = editors
        .iter()
        .map(|id| {
            let mut st = step(id, "codex", "work", "고치기", &[], true);
            st["taskId"] = json!(format!("task-{id}"));
            st
        })
        .collect();
    let ids: Vec<_> = editors.iter().map(|id| (*id).to_owned()).collect();
    let mut review = step("final-review", "claude", "review", "검토", &ids, false);
    review["requirementIds"] = json!(["r1"]);
    steps.push(review);
    let tasks: Vec<_> = editors
        .iter()
        .map(|id| json!({"id":format!("task-{id}"),"workflowId":"batch","messages":[]}))
        .collect();
    json!({"tasks":tasks,"messages":[],"nativeRun":{"id":"run","batch":"batch","classic":true,
        "automatic":true,"mode":"work","write":true,"requiresEdit":true,"status":"running",
        "coordinator":"codex","pool":["codex","claude"],"steps":steps,
        "requirements":[{"id":"r1","source":"합계","criterion":"합계가 맞다","stepIds":ids,"browser":false}]}})
}

fn send(room: &mut Value, text: &str) {
    let n = &mut room["nativeRun"];
    array(&mut n["steeringQueue"]).unwrap().push(json!(text));
    let mut row = message("user", text);
    row["runId"] = n["id"].clone();
    row["nativeBatch"] = n["batch"].clone();
    row["steering"] = json!(true);
    row["steeredTo"] = json!([]);
    array(&mut room["messages"]).unwrap().push(row);
}

fn end(room: &mut Value, id: &str) {
    let steps = room["nativeRun"]["steps"].as_array_mut().unwrap();
    let st = steps.iter_mut().find(|s| s["stepId"] == id).unwrap();
    st["status"] = json!("done");
}

fn state(room: &Value) -> Option<&'static str> {
    steering_state(room, rows(&room["messages"]).last().unwrap())
}

fn at(room: &Value, id: &str) -> usize {
    let steps = rows(&room["nativeRun"]["steps"]);
    steps.iter().position(|s| s["stepId"] == id).unwrap()
}

fn start(room: &mut Value, id: &str) -> usize {
    begin(room, id, true)
}

fn begin(room: &mut Value, id: &str, may_edit: bool) -> usize {
    let index = at(room, id);
    deliver(room, &[index], may_edit).unwrap();
    room["nativeRun"]["steps"][index]["status"] = json!("running");
    index
}

/// The agent says whether the notes of its step ask for an edit.
fn answer(room: &mut Value, index: usize, asks: bool, may_edit: bool) {
    let raw = json!({"write":asks,"message":"답변입니다."}).to_string();
    steer_decision(room, index, &raw, None, may_edit).unwrap();
}

/// An edit that is still to come.
fn edit_ahead(room: &Value) -> bool {
    rows(&room["nativeRun"]["steps"])
        .iter()
        .any(|st| requirements::writer(st) && st["status"] != "done")
}

/// The last review ends without a pass.
fn fail_review(room: &mut Value) {
    let steps = array(&mut room["nativeRun"]["steps"]).unwrap();
    let review = steps.last_mut().unwrap();
    review["status"] = json!("failed");
    review["error"] = json!("REVIEW_BLOCKED");
}

fn fate(lab: &lab::Lab, text: &str) -> String {
    let view = lab.view();
    let row = |m: &&Value| m["text"] == text && m["steeringState"].is_string();
    let note = rows(&view["messages"]).iter().find(row).unwrap();
    note["steeringState"].as_str().unwrap().to_owned()
}

#[test]
fn a_note_waits_for_an_editor_and_never_goes_to_the_review() {
    let mut r = room(&["first", "second"]);
    end(&mut r, "first");
    send(&mut r, NOTE);
    assert_eq!(state(&r), Some("queued"));
    let index = start(&mut r, "final-review");
    assert!(r["nativeRun"]["steps"][index]["steering"].is_null());
    assert_eq!(state(&r), Some("queued"));

    let index = start(&mut r, "second");
    let st = &r["nativeRun"]["steps"][index];
    assert_eq!(st["steering"], json!([NOTE]));
    assert_eq!(state(&r), Some("delivered"));
    assert_eq!(
        rows(&r["messages"]).last().unwrap()["steeredTo"],
        json!(["codex"])
    );
    assert!(rows(&r["nativeRun"]["steeringQueue"]).is_empty());

    // The review now has to confirm it like the request itself.
    let review = &r["nativeRun"]["steps"][2];
    assert_eq!(review["requirementIds"], json!(["r1", "added-1"]));
    let wish = &r["nativeRun"]["requirements"][1];
    assert_eq!(wish["criterion"], format!("추가 지시: {NOTE}"));
    assert_eq!(wish["stepIds"], json!(["second"]));
}

#[test]
fn a_later_editor_knows_what_was_added_before() {
    let mut r = room(&["first", "second"]);
    send(&mut r, NOTE);
    start(&mut r, "first");
    assert_eq!(r["nativeRun"]["steps"][1]["steering"], json!([NOTE]));
    assert_eq!(
        r["nativeRun"]["requirements"][1]["stepIds"],
        json!(["first", "second"])
    );
    end(&mut r, "first");
    send(&mut r, "로그도 남겨줘");
    start(&mut r, "second");
    assert_eq!(
        r["nativeRun"]["steps"][1]["steering"],
        json!([NOTE, "로그도 남겨줘"])
    );
}

#[test]
fn the_last_editor_follows_a_note_before_the_review() {
    let mut r = room(&["edit"]);
    start(&mut r, "edit");
    send(&mut r, NOTE);
    end(&mut r, "edit");
    let review = at(&r, "final-review");
    assert!(steering_due(&r["nativeRun"], &[review]));
    assert!(follow_steering(&mut r["nativeRun"]).unwrap());
    let ids: Vec<_> = rows(&r["nativeRun"]["steps"])
        .iter()
        .map(|s| s["stepId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["edit", "steer-1", "final-review"]);
    let ready = coordinator::ready(rows(&r["nativeRun"]["steps"])).unwrap();
    assert_eq!(ready, [1]);

    let index = start(&mut r, "steer-1");
    assert_eq!(state(&r), Some("delivered"));
    // Another note arrives while the agent decides about the first one.
    send(&mut r, "로그도 남겨줘");
    steer_decision(
        &mut r,
        index,
        r#"{"write":true,"message":"칸 추가"}"#,
        None,
        true,
    )
    .unwrap();
    start(&mut r, "steer-1");
    let steps = rows(&r["nativeRun"]["steps"]);
    assert_eq!(steps.len(), 3, "one review checks the final state");
    assert_eq!(steps[1]["steering"], json!([NOTE, "로그도 남겨줘"]));
    assert_eq!(steps[1]["taskId"], "task-edit");
    assert_eq!(
        steps[2]["requirementIds"],
        json!(["r1", "added-1", "added-2"])
    );
    assert_eq!(steps[2]["dependsOn"], json!(["steer-1", "edit"]));
}

#[test]
fn a_question_is_answered_without_another_check() {
    let mut r = room(&["edit"]);
    end(&mut r, "edit");
    send(&mut r, "어느 파일을 고쳤어?");
    follow_steering(&mut r["nativeRun"]).unwrap();
    let index = start(&mut r, "steer-1");
    steer_decision(
        &mut r,
        index,
        r#"{"write":false,"message":"cart.js입니다."}"#,
        None,
        true,
    )
    .unwrap();
    let n = &r["nativeRun"];
    assert_eq!(n["steps"][1]["status"], "done");
    assert_eq!(n["steps"][2]["requirementIds"], json!(["r1"]));
    assert_eq!(coordinator::ready(rows(&n["steps"])).unwrap(), [2]);
}

#[test]
fn an_answer_in_other_words_is_asked_for_once_more() {
    let mut r = room(&["edit"]);
    end(&mut r, "edit");
    send(&mut r, NOTE);
    follow_steering(&mut r["nativeRun"]).unwrap();
    let prose = "네, 칸을 추가하겠습니다. {\"write\":true}";
    let index = start(&mut r, "steer-1");
    steer_decision(&mut r, index, prose, None, true).unwrap();
    let st = &r["nativeRun"]["steps"][index];
    assert_eq!(
        (&st["role"], &st["status"]),
        (&json!("steer"), &json!("waiting"))
    );
    assert_eq!(st["steering"], json!([NOTE]));
    assert!(rows(&r["messages"]).iter().all(|m| m["text"] != prose));
}

/// The agent misses the form twice. What it said, and its last words as the
/// chat shows them.
fn slip_twice(room: &mut Value, raw: &str) -> String {
    for _ in 0..2 {
        let index = start(room, "steer-1");
        steer_decision(room, index, raw, None, true).unwrap();
    }
    let row = rows(&room["messages"]).last().unwrap();
    assert_eq!(row["author"], "codex");
    row["text"].as_str().unwrap().to_owned()
}

#[test]
fn a_note_that_is_answered_without_the_form_leaves_the_work_to_its_review() {
    let fenced = "네, 추가하겠습니다.\n```json\n{\"write\":true}\n```";
    for (raw, said) in [
        (
            r#"네, 추가하겠습니다. {"write":true}"#,
            "네, 추가하겠습니다.",
        ),
        (fenced, "네, 추가하겠습니다."),
        ("칸을 { } 안에 넣겠습니다.", "칸을 { } 안에 넣겠습니다."),
        (
            r#"{"message":"이미 남기고 있습니다."}"#,
            "이미 남기고 있습니다.",
        ),
        (
            r#"{"write":"true","message":"추가하겠습니다."}"#,
            "추가하겠습니다.",
        ),
        (r#"{"write":tr"#, ""),
        ("", ""),
    ] {
        // Sent while the edit was going on: the review comes after it.
        let mut r = room(&["edit"]);
        end(&mut r, "edit");
        send(&mut r, NOTE);
        follow_steering(&mut r["nativeRun"]).unwrap();
        let shown = slip_twice(&mut r, raw);
        let (words, host) = shown.rsplit_once("이 답변만으로는").unwrap();
        assert_eq!(words.trim_end(), said);
        assert_eq!(
            host,
            " 파일을 바꾸지 않았습니다. 변경이 필요하면 추가 지시를 다시 보내세요."
        );
        assert!(!edit_ahead(&r), "{raw}");
        let steps = rows(&r["nativeRun"]["steps"]);
        assert_eq!(steps[1]["status"], "done");
        assert_eq!(coordinator::ready(steps).unwrap(), [2], "{raw}");
        assert_eq!(steps[2]["requirementIds"], json!(["r1"]));
        assert_eq!(left(&r["nativeRun"]), (1, true));

        // Sent during the review, which has passed by now.
        let mut r = room(&["edit"]);
        end(&mut r, "edit");
        start(&mut r, "final-review");
        send(&mut r, NOTE);
        end(&mut r, "final-review");
        assert!(follow_steering(&mut r["nativeRun"]).unwrap());
        slip_twice(&mut r, raw);
        let steps = rows(&r["nativeRun"]["steps"]);
        assert_eq!(steps.len(), 3, "nothing changed, so nothing to review");
        assert!(steps.iter().all(|s| s["status"] == "done"), "{raw}");
        assert_eq!(steering_state(&r, &r["messages"][0]), Some("missed"));
    }
}

#[tokio::test]
async fn a_note_that_nobody_understood_waits_for_the_next_editor() {
    let lab = lab::Lab::new();
    lab.edit(|room, _| {
        let n = &mut room["nativeRun"];
        n["status"] = json!("running");
        n["steps"][1]["status"] = json!("waiting");
        send(room, NOTE);
        assert!(follow_steering(&mut room["nativeRun"]).unwrap());
        slip_twice(room, "네, 넣겠습니다.");
    });
    lab.finish();
    lab.edit(|room, _| room["nativeRun"]["error"] = Value::Null);
    let outcome = lab.view()["run"]["outcome"].clone();
    assert_eq!(outcome["state"], "done");
    assert_eq!(outcome["notes"][0], "반영하지 않은 추가 지시 1건");
    assert_eq!(fate(&lab, NOTE), "missed");
}

#[test]
fn a_note_during_the_review_is_followed_even_if_the_review_cannot_pass() {
    let mut r = room(&["edit"]);
    end(&mut r, "edit");
    let index = start(&mut r, "final-review");
    r["nativeRun"]["steps"][index]["pendingVerification"] = json!([{"check":"r1"}]);
    assert!(!steering_due(&r["nativeRun"], &[index]));
    send(&mut r, NOTE);
    assert!(steering_due(&r["nativeRun"], &[index]));
    follow_steering(&mut r["nativeRun"]).unwrap();
    let steps = rows(&r["nativeRun"]["steps"]);
    assert_eq!(steps[1]["stepId"], "steer-1");
    assert_eq!(steps[2]["status"], "waiting");
    assert_eq!(steps[2]["pendingVerification"], json!([{"check":"r1"}]));
}

#[test]
fn a_run_that_only_answers_gives_the_note_to_its_next_step() {
    let mut r = room(&[]);
    r["nativeRun"]["write"] = json!(false);
    r["nativeRun"]["mode"] = json!("discuss");
    r["nativeRun"]["steps"] = json!([
        step("decide", "codex", "decide", "판단", &[], false),
        step("consult", "claude", "work", "의견", &[], false),
    ]);
    send(&mut r, "한 문장으로 답해줘");
    let index = start(&mut r, "decide");
    assert!(r["nativeRun"]["steps"][index]["steering"].is_null());
    start(&mut r, "consult");
    assert_eq!(state(&r), Some("delivered"));
    assert_eq!(rows(&r["messages"])[0]["steeredTo"], json!(["claude"]));
}

#[test]
fn a_plan_sees_a_note_but_leaves_it_to_an_editor() {
    let mut r = room(&["edit"]);
    let plan = step("plan", "codex", "plan", "계획", &[], false);
    r["nativeRun"]["steps"]
        .as_array_mut()
        .unwrap()
        .insert(0, plan);
    send(&mut r, NOTE);
    start(&mut r, "plan");
    assert_eq!(r["nativeRun"]["steps"][0]["steering"], json!([NOTE]));
    assert_eq!(state(&r), Some("queued"));
}

#[test]
fn a_bare_agreement_is_no_requirement() {
    let mut r = room(&["edit"]);
    send(&mut r, "그래 진행해");
    start(&mut r, "edit");
    assert_eq!(state(&r), Some("delivered"));
    assert_eq!(rows(&r["nativeRun"]["requirements"]).len(), 1);
}

#[test]
fn a_reviewer_is_not_told_about_a_note_that_nobody_followed_yet() {
    let mut r = room(&["edit"]);
    end(&mut r, "edit");
    send(&mut r, NOTE);
    let review = r["nativeRun"]["steps"][1].clone();
    let told = |room: &Value| {
        let mut text = String::new();
        reply::context(room, &review, &mut text);
        text.contains(NOTE)
    };
    assert!(!told(&r));
    r["messages"][0]["steeredTo"] = json!(["codex"]);
    assert!(told(&r));
}

#[tokio::test]
async fn a_note_that_nobody_got_is_named_and_waits_for_the_next_attempt() {
    let lab = lab::Lab::new();
    lab.edit(|room, _| {
        send(room, NOTE);
        room["nativeRun"]["steerTurns"] = json!(2);
        room["nativeRun"]["steerClosed"] = json!(true);
    });
    let view = lab.view();
    assert_eq!(
        view["run"]["outcome"]["notes"][0],
        "전달하지 못한 추가 지시 1건"
    );
    let row = |view: &Value| {
        rows(&view["messages"])
            .iter()
            .find(|m| m["text"] == NOTE)
            .cloned()
    };
    assert_eq!(row(&view).unwrap()["steeringState"], "missed");

    lab.act(json!({"runId":"first","action":"allow_tests_retry"}))
        .unwrap();
    let n = lab.run();
    assert_eq!(n["steeringQueue"], json!([NOTE]));
    assert!(extendable(&n) && n["steerClosed"] == false);
    assert_eq!(row(&lab.view()).unwrap()["steeringState"], "queued");
}

#[tokio::test]
async fn a_note_that_came_during_the_decision_goes_on_with_the_open_run() {
    let lab = lab::Lab::with_finding();
    let n = lab.say("왜 할인이 두 번 적용돼? 이어서 고쳐줘");
    assert_eq!(n["deciding"], true);
    lab.edit(|room, _| send(room, NOTE));
    let id = n["openRecord"]["id"].clone();
    let run = lab
        .decide(json!({"action":"resume","taskId":id,"write":true,"message":"고치겠습니다."}))
        .unwrap();
    assert_eq!(run["steeringQueue"], json!([NOTE]));
    let view = lab.view();
    let row = rows(&view["messages"])
        .iter()
        .find(|m| m["text"] == NOTE)
        .unwrap();
    assert_eq!(row["steeringState"], "queued");
}

/// An edited result whose review did not pass and is looked at again. The
/// first attempt has left a note that nobody carried out.
fn second_look() -> lab::Lab {
    let lab = lab::Lab::with_finding();
    lab.edit(|room, _| send(room, NOTE));
    lab.act(json!({"runId":"first","action":"retry_review"}))
        .unwrap();
    lab
}

#[tokio::test]
async fn a_note_never_makes_an_edit_of_a_second_look() {
    let lab = second_look();
    let n = lab.run();
    assert_eq!(
        (&n["write"], &n["verifyOnly"]),
        (&json!(true), &json!(true))
    );
    assert!(!lab.may_edit());
    assert_eq!(fate(&lab, NOTE), "missed");

    // Another note comes during the review, which does not pass again.
    lab.steer(COLOR).unwrap();
    assert_eq!(fate(&lab, COLOR), "queued");
    let may_edit = lab.may_edit();
    lab.edit(|room, _| {
        assert!(steering_due(&room["nativeRun"], &[1]));
        fail_review(room);
        assert!(follow_steering(&mut room["nativeRun"]).unwrap());
        let index = begin(room, "steer-1", may_edit);
        let asked = &room["nativeRun"]["steps"][index]["steering"];
        assert_eq!(*asked, json!([COLOR]), "the older note is not for it");
        answer(room, index, true, may_edit);
        assert!(!edit_ahead(room));
        assert!(review_ended(&room["nativeRun"]));
        room["nativeRun"]["status"] = json!("failed");
        room["nativeRun"]["error"] = json!("REVIEW_BLOCKED");
    });
    let view = lab.view();
    let outcome = &view["run"]["outcome"];
    assert_eq!(outcome["state"], "needs_fix");
    assert_eq!(outcome["notes"][0], "반영하지 않은 추가 지시 2건");
    assert_eq!(
        (fate(&lab, NOTE), fate(&lab, COLOR)),
        ("missed".into(), "missed".into())
    );
    let said = |m: &Value| m["author"] == "codex" && m["text"] == "답변입니다.";
    assert!(rows(&view["messages"]).iter().any(said));

    // The user wants it fixed. Now an editor gets both notes.
    assert_eq!(lab.actions()[0], "fix_findings");
    let id = lab.run()["id"].clone();
    lab.act(json!({"runId":id,"action":"fix_findings"}))
        .unwrap();
    assert!(lab.may_edit());
    lab.edit(|room, _| {
        let fix = rows(&room["nativeRun"]["steps"])
            .iter()
            .find(|st| requirements::writer(st) && st["status"] == "waiting")
            .unwrap()["stepId"]
            .clone();
        let index = start(room, fix.as_str().unwrap());
        let asked = &room["nativeRun"]["steps"][index]["steering"];
        assert_eq!(*asked, json!([NOTE, COLOR]));
    });
    assert_eq!(
        (fate(&lab, NOTE), fate(&lab, COLOR)),
        ("delivered".into(), "delivered".into())
    );
}

#[tokio::test]
async fn a_question_during_a_second_look_is_answered() {
    let lab = second_look();
    lab.steer("어느 파일을 봤어?").unwrap();
    lab.edit(|room, _| {
        end(room, "review");
        assert!(follow_steering(&mut room["nativeRun"]).unwrap());
        let index = begin(room, "steer-1", false);
        answer(room, index, false, false);
        assert_eq!(rows(&room["nativeRun"]["steps"]).len(), 3);
    });
    assert_eq!(fate(&lab, "어느 파일을 봤어?"), "delivered");
    assert_eq!(fate(&lab, NOTE), "missed");
}

#[test]
fn an_edit_needs_the_permission_at_the_time_of_the_answer() {
    let gone: [fn(&lab::Lab); 2] = [|lab| lab.permit_edits(false), lab::Lab::share];
    for take_away in gone {
        let lab = lab::Lab::new();
        lab.edit(|room, _| {
            let n = &mut room["nativeRun"];
            n["status"] = json!("running");
            n["requestedMode"] = json!("auto");
            n["steps"][1]["status"] = json!("waiting");
            send(room, NOTE);
            assert!(follow_steering(&mut room["nativeRun"]).unwrap());
        });
        assert!(lab.may_edit());
        lab.edit(|room, _| {
            begin(room, "steer-1", true);
        });
        take_away(&lab);
        let may_edit = lab.may_edit();
        lab.edit(|room, _| {
            answer(room, 1, true, may_edit);
            assert!(!edit_ahead(room));
            // The review of what was edited before still has to run.
            let steps = rows(&room["nativeRun"]["steps"]);
            assert_eq!(coordinator::ready(steps).unwrap(), [2]);
        });
        assert_eq!(fate(&lab, NOTE), "missed");
    }
}

#[test]
fn a_note_is_refused_when_no_step_could_act_on_it() {
    let lab = lab::Lab::new();
    lab.edit(|room, _| {
        room["nativeRun"]["status"] = json!("running");
        room["nativeRun"]["steerTurns"] = json!(2);
        room["nativeRun"]["steps"][1]["status"] = json!("running");
    });
    assert_eq!(lab.steer(NOTE), Err("STEER_LIMIT"));
    assert!(
        !rows(&lab.room()["messages"])
            .iter()
            .any(|m| m["text"] == NOTE)
    );

    // An editing step that has not started yet can still take it.
    lab.edit(|room, _| {
        let fix = step("repair1", "codex", "work", "고치기", &["edit".into()], true);
        room["nativeRun"]["steps"]
            .as_array_mut()
            .unwrap()
            .insert(1, fix);
    });
    assert!(lab.steer(NOTE).is_ok());
}
