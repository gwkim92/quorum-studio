use super::super::{run as projected, schedule};
use super::*;
use crate::coordinator;

const POOL: [&str; 3] = ["claude", "codex", "anti"];

/// A vote of all three with the first opinions done.
fn vote(done: &[&str]) -> Value {
    let mut n = json!({"id":"run","batch":"b","classic":true,"mode":"consensus","status":"running",
        "pool":POOL,"text":"7일로 할까?"});
    schedule(&mut n, &POOL.map(String::from)).unwrap();
    let mut room = json!({"messages":[],"nativeRun":n});
    for id in done {
        finish(&mut room, id);
    }
    room
}

fn at(room: &Value, id: &str) -> usize {
    let steps = rows(&room["nativeRun"]["steps"]);
    steps.iter().position(|s| s["stepId"] == id).unwrap()
}

fn step<'a>(room: &'a Value, id: &str) -> &'a Value {
    &room["nativeRun"]["steps"][at(room, id)]
}

fn finish(room: &mut Value, id: &str) {
    let index = at(room, id);
    if id.starts_with("vote-") {
        let said = json!({"vote":"approve","summary":"7일이 맞습니다.","confidence":"high"});
        let mut row = json!({"nativeBatch":"b","text":said.to_string()});
        let n = &room["nativeRun"];
        count(n, &n["steps"][index], &mut row).unwrap();
        room["messages"].as_array_mut().unwrap().push(row);
    }
    room["nativeRun"]["steps"][index]["status"] = json!("done");
}

fn fails(room: &mut Value, id: &str, reason: &str) -> bool {
    let (run, index) = (room["nativeRun"].clone(), at(room, id));
    room["nativeRun"]["steps"][index]["status"] = json!("running");
    let goes_on = go_on_without(room, &run, index, reason).unwrap();
    if !goes_on {
        room["nativeRun"]["steps"][index]["status"] = json!("failed");
    }
    goes_on
}

fn next(room: &Value) -> Vec<&str> {
    let steps = rows(&room["nativeRun"]["steps"]);
    let ready = coordinator::ready(steps).unwrap();
    ready.into_iter().map(|i| step_id(&steps[i])).collect()
}

fn verdict(room: &Value) -> Value {
    result(room, &json!({"id":"m","text":"7일로 정합니다."})).unwrap()
}

#[test]
fn two_votes_are_enough_and_the_missing_agent_is_named() {
    for failed in ["draft-anti", "vote-anti"] {
        let mut room = vote(&["draft-claude", "draft-codex"]);
        if failed == "vote-anti" {
            finish(&mut room, "draft-anti");
        }
        assert!(fails(&mut room, failed, "QUOTA_LIMIT"));
        assert_eq!(next(&room), ["vote-claude", "vote-codex"]);
        let said = room["messages"][0]["text"].as_str().unwrap();
        assert_eq!(
            said,
            "안티: 사용 한도에 도달해 투표하지 못했습니다. 나머지 2명의 투표로 계속합니다."
        );
        let mut asked = String::new();
        prompt(&room["nativeRun"], step(&room, "vote-codex"), &mut asked);
        assert!(asked.contains("안티의 의견은 받지 못했습니다"));

        finish(&mut room, "vote-claude");
        finish(&mut room, "vote-codex");
        let quorum = verdict(&room);
        assert_eq!(quorum["statusLabel"], "정족수 합의 · 2명 기준");
        assert_eq!(quorum["missing"], json!(["anti"]));
        assert_eq!(quorum["counts"]["total"], 2);

        finish(&mut room, "conclusion");
        room["nativeRun"]["status"] = json!("done");
        let run = projected(&room);
        let note = "안티의 투표를 받지 못해 2명 기준으로 정했습니다.";
        assert_eq!(run["outcome"]["state"], "answered");
        assert_eq!(run["outcome"]["notes"], json!([note]));
        assert_eq!(run["progress"]["anti"]["kind"], "failed");
        assert_eq!(run["progress"]["codex"]["kind"], "done");
    }
}

#[test]
fn a_full_vote_is_unchanged_and_an_agent_absent_from_the_start_is_named() {
    let mut room = vote(&["vote-claude", "vote-codex", "vote-anti"]);
    let quorum = verdict(&room);
    assert_eq!(quorum["statusLabel"], "만장일치 합의");
    assert_eq!(quorum["missing"], json!([]));
    assert_eq!(note(&room["nativeRun"]), None);
    room["nativeRun"]["pool"] = json!(["claude", "codex"]);
    room["nativeRun"]["unavailableAgents"] = json!(["anti"]);
    assert_eq!(verdict(&room)["statusLabel"], "정족수 합의 · 2명 기준");
    assert!(note(&room["nativeRun"]).unwrap().starts_with("안티의"));
}

#[test]
fn a_vote_of_one_stops_and_a_retry_asks_everybody_who_is_missing() {
    let mut room = vote(&["draft-codex"]);
    assert!(fails(&mut room, "draft-anti", "TIMEOUT"));
    assert!(!fails(&mut room, "draft-claude", "QUOTA_LIMIT"));
    let state = |id: &str| {
        (
            step(&room, id)["status"].clone(),
            step(&room, id)["error"].clone(),
        )
    };
    assert_eq!(state("draft-anti"), (json!("failed"), json!("TIMEOUT")));
    assert_eq!(state("vote-anti"), (json!("waiting"), Value::Null));
    assert_eq!(state("draft-claude").0, "failed");
    assert_eq!(next(&room), ["draft-claude", "draft-anti"]);
    assert_eq!(missing(&room["nativeRun"]), Vec::<&str>::new());
}

#[test]
fn another_voter_sums_up_when_the_coordinator_cannot() {
    let mut room = vote(&["draft-codex", "draft-anti"]);
    assert_eq!(step(&room, "conclusion")["agent"], "claude");
    assert!(fails(&mut room, "draft-claude", "LOGIN_REQUIRED"));
    assert_eq!(step(&room, "conclusion")["agent"], "codex");
    finish(&mut room, "vote-codex");
    finish(&mut room, "vote-anti");
    assert!(fails(&mut room, "conclusion", "TIMEOUT"));
    let last = step(&room, "conclusion");
    assert_eq!(
        (&last["agent"], &last["status"]),
        (&json!("anti"), &json!("waiting"))
    );
    assert!(
        !fails(&mut room, "conclusion", "TIMEOUT"),
        "each tries once"
    );
    assert!(
        fails(&mut room, "conclusion", "TIMEOUT"),
        "a retry starts over"
    );
}

#[test]
fn nobody_is_left_out_of_other_work_or_after_a_stop() {
    let mut room = vote(&[]);
    room["nativeRun"]["stopping"] = json!(true);
    assert!(!fails(&mut room, "draft-anti", "TIMEOUT"));
    let mut room = vote(&[]);
    room["nativeRun"]["mode"] = json!("discuss");
    assert!(!fails(&mut room, "draft-anti", "TIMEOUT"));
    let mut room = vote(&[]);
    let earlier = json!({"id":"earlier"});
    assert!(!go_on_without(&mut room, &earlier, 0, "TIMEOUT").unwrap());
}

#[test]
fn a_vote_is_read_from_its_form_and_asked_for_when_it_has_none() {
    let form = r#"{"vote":"concern","summary":"고객 공지가 필요합니다.","conditions":["공지"]}"#;
    for said in [
        form.to_owned(),
        format!("```json\n{form}\n```"),
        format!("제 판단입니다.\n```json\n{form}\n```"),
    ] {
        assert_eq!(read(&said).unwrap()["vote"], "concern", "{said}");
    }
    let long = json!({"vote":"approve","summary":"가".repeat(3000)}).to_string();
    let kept = read(&long).unwrap()["summary"]
        .as_str()
        .unwrap()
        .chars()
        .count();
    assert_eq!(kept, 2000);

    let room = vote(&[]);
    let n = &room["nativeRun"];
    for said in [
        "조건부로 찬성합니다.",
        r#"{"vote":"yes","summary":"좋습니다"}"#,
        "",
    ] {
        assert!(unclear(n, step(&room, "vote-anti"), said), "{said}");
        assert!(!unclear(n, step(&room, "draft-anti"), said));
        assert!(!unclear(n, step(&room, "conclusion"), said));
    }
    assert!(!unclear(n, step(&room, "vote-anti"), form));
    let asked = question("조건부로 찬성합니다.");
    assert!(asked.contains(r#"{"answer":"조건부로 찬성합니다."}"#));
    assert_eq!(with_form("", "아직 모르겠습니다."), None);
    assert!(with_form("", form).is_some());
}
