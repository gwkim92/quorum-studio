use super::super::{lab::Lab, prepare};
use super::*;
use std::path::Path;

fn room() -> Value {
    json!({"id":"r","workspace":"/project","coordinator":"claude","messages":[],"history":[],
        "enabledAgents":["claude","codex","anti"],
        "tasks":[{"id":"t","agent":"claude","status":"done","title":"합계 고치기","messages":[]}]})
}

fn agents(n: &Value) -> Vec<(&str, &str)> {
    rows(&n["steps"])
        .iter()
        .map(|s| (s["role"].as_str().unwrap(), s["agent"].as_str().unwrap()))
        .collect()
}

fn invited(room: &Value, body: Value, known: impl FnOnce(&mut Value)) -> Value {
    let mut n = prepare(room, &body, true, Path::new("/project")).unwrap();
    known(&mut n);
    invite(room, &mut n).unwrap();
    n
}

#[test]
fn a_mention_or_a_task_limits_who_writes_and_not_who_reviews() {
    for body in [
        json!({"text":"@클로 세금도 넣어줘","mode":"work"}),
        json!({"text":"세금도 넣어줘","mode":"work","taskId":"t"}),
    ] {
        let n = invited(&room(), body, |_| {});
        assert_eq!(agents(&n), [("work", "claude"), ("review", "codex")]);
        assert_eq!(n["pool"], json!(["claude", "codex"]));
    }
}

#[test]
fn a_peer_that_cannot_work_now_is_passed_over() {
    let body = json!({"text":"@클로 세금도 넣어줘","mode":"work"});
    let mut limited = room();
    limited["limitedAgents"] = json!({"codex":{"at":"2026-12-23T00:00:00Z"}});
    let n = invited(&limited, body.clone(), |_| {});
    assert_eq!(agents(&n)[1], ("review", "anti"));

    let n = invited(&room(), body.clone(), |n| {
        n["allowances"] = json!({"codex":0.0});
        n["absentAgents"] = json!(["anti"]);
    });
    assert_eq!(agents(&n)[1], ("review", "claude"), "nobody else is left");
    assert_eq!(n["pool"], json!(["claude"]));
    assert!(alone(&n));
}

#[test]
fn a_team_chosen_by_the_user_reviews_itself() {
    let body = json!({"text":"@클로 @코덱스 세금도 넣어줘","mode":"work"});
    let n = invited(&room(), body, |_| {});
    assert!(rows(&n["steps"]).iter().all(|s| s["agent"] != "anti"));
}

#[tokio::test]
async fn work_continued_from_the_room_is_reviewed_by_another_agent() {
    let lab = Lab::new();
    lab.edit(|room, _| {
        room["enabledAgents"] = json!(["codex", "claude", "anti"]);
        room["tasks"][0]["status"] = json!("unverified");
        room["nativeRun"]["status"] = json!("done");
        room["nativeRun"]["error"] = Value::Null;
    });
    lab.say("세금도 넣어줘");
    // Which CLIs this machine has is not the subject here.
    lab.edit(|room, _| room["nativeRun"]["absentAgents"] = Value::Null);
    let run = lab
        .decide(json!({"action":"resume","write":true,"message":"이어서 고칩니다.","taskId":"t"}))
        .unwrap();
    assert_eq!(agents(&run), [("work", "codex"), ("review", "claude")]);
}
