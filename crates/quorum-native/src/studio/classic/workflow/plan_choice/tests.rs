use super::super::lab::Lab;
use super::*;

const ALL: [&str; 3] = ["a", "b", "c"];

/// A session in which a plan with three tasks waits. The last one needs the
/// second one first.
fn planned() -> Lab {
    let lab = Lab::new();
    lab.finish();
    lab.edit(|room, project| {
        let task = |id: &str, agent: &str, earlier: Value| {
            json!({"id":id,"agent":agent,"stepId":format!("step-{id}"),"title":id,"instruction":id,
                "phase":"implement","scope":"workspace","write":true,"dependsOn":earlier})
        };
        room["plan"] = json!({"id":"p","status":"pending","request":"고쳐줘","workspace":project,
            "tasks":[task("a", "codex", json!([])), task("b", "claude", json!([])),
                task("c", "codex", json!(["step-b"]))]});
    });
    lab
}

fn choice(ids: &[&str]) -> Value {
    json!({"planId":"p","taskIds":ids})
}

fn message(ids: &[&str]) -> Value {
    json!({"text":"진행해","mode":"auto","computerUse":false,"planSelection":choice(ids)})
}

/// The coordinator has failed before it decided about this message.
fn undecided(ids: &[&str]) -> Lab {
    let lab = planned();
    lab.send("message", message(ids)).unwrap();
    fail(&lab);
    lab
}

fn fail(lab: &Lab) {
    lab.edit(|room, _| {
        let run = &mut room["nativeRun"];
        assert_eq!(run["deciding"], true);
        run["status"] = json!("failed");
        run["error"] = json!("PROVIDER");
        run["steps"][0]["status"] = json!("failed");
        let failed = json!({"id":"f","author":"codex","runId":run["id"],"text":"오류","error":true,
            "failure":{"kind":"other","retryable":true}});
        room["messages"].as_array_mut().unwrap().push(failed);
    });
}

/// Every request that starts such a run again.
fn restarts(lab: &Lab) -> [(&'static str, Value); 3] {
    let id = lab.run()["id"].clone();
    [
        ("run-action", json!({"runId":id,"action":"resume"})),
        ("run-action", json!({"runId":id,"action":"switch_agent"})),
        ("retry-message", json!({"messageId":"f"})),
    ]
}

fn approve(ids: &[&str]) -> Value {
    json!({"action":"approve","message":"시작합니다","write":true,"planTaskIds":ids})
}

fn approved(lab: &Lab) -> Vec<String> {
    let plan = &lab.room()["plan"];
    let steps = rows(&plan["approvedTasks"]).iter();
    steps
        .filter_map(|st| st["title"].as_str())
        .map(String::from)
        .collect()
}

#[tokio::test]
async fn a_run_that_starts_again_keeps_only_the_tasks_that_are_chosen_now() {
    for at in 0..3 {
        let lab = undecided(&ALL);
        let (action, mut body) = restarts(&lab)[at].clone();
        body["planSelection"] = choice(&["a"]);
        lab.send(action, body).unwrap();
        let run = lab.run();
        assert_eq!(
            (&run["status"], &run["retry"]),
            (&json!("running"), &json!(true))
        );
        assert_eq!(run["approvalLimit"], json!(["a"]), "{action}");
        assert_eq!(lab.decide(approve(&ALL)).unwrap_err(), "INVALID_PLAN");
        assert_eq!(lab.room()["plan"]["status"], "pending");
        lab.decide(approve(&["a"])).unwrap();
        assert_eq!(approved(&lab), ["a"]);
    }
}

#[tokio::test]
async fn a_run_that_starts_again_gets_no_task_that_it_did_not_have() {
    let lab = undecided(&["a", "b"]);
    for ids in [&ALL[..], &["b", "c"], &ALL] {
        let (action, mut body) = restarts(&lab)[2].clone();
        body["planSelection"] = choice(ids);
        lab.send(action, body).unwrap();
        fail(&lab);
    }
    // The second time left only one, and that is what counts from then on.
    assert_eq!(lab.run()["approvalLimit"], json!(["b"]));
}

#[tokio::test]
async fn with_no_task_left_a_run_can_only_answer() {
    for (first, now) in [(&ALL[..], &[][..]), (&["a"], &["b"])] {
        let lab = undecided(first);
        let (action, mut body) = restarts(&lab)[0].clone();
        body["planSelection"] = choice(now);
        lab.send(action, body).unwrap();
        // The same as a message with none, which never could start one.
        let run = lab.run();
        let plain = undecided(&[]).run();
        for key in [
            "mayEdit",
            "approvalOffered",
            "approvalLimit",
            "offeredPlanId",
            "offeredPlanHash",
        ] {
            assert_eq!(run[key], plain[key], "{key}");
        }
        assert!(!automatic_turn::offered(&run).contains(&"approve"));
        assert!(lab.decide(approve(&["a"])).is_err() || approved(&lab).is_empty());
        assert_eq!(lab.room()["plan"]["status"], "pending");
    }
}

#[tokio::test]
async fn an_older_page_starts_a_run_again_as_before() {
    for at in 0..3 {
        let lab = undecided(&["a", "b"]);
        let (action, body) = restarts(&lab)[at].clone();
        lab.send(action, body).unwrap();
        let run = lab.run();
        assert_eq!(run["approvalLimit"], json!(["a", "b"]));
        assert_eq!(
            (&run["mayEdit"], &run["approvalOffered"]),
            (&json!(true), &json!(true))
        );
    }
}

#[tokio::test]
async fn a_choice_that_is_wrong_or_about_another_plan_starts_nothing_again() {
    let lab = undecided(&ALL);
    let before = lab.room();
    let mut twice = choice(&["a"]);
    twice["taskIds"] = json!(["a", "a"]);
    for (given, code) in [
        (Value::Null, INVALID),
        (json!("p"), INVALID),
        (json!({"planId":"p"}), INVALID),
        (json!({"planId":"p","taskIds":[1]}), INVALID),
        (json!({"planId":"p","taskIds":["a"],"all":true}), INVALID),
        (twice, INVALID),
        (json!({"planId":"old","taskIds":["a"]}), "STALE_PLAN"),
        (json!({"planId":"old","taskIds":[]}), "STALE_PLAN"),
        (choice(&["a", "other"]), "STALE_PLAN"),
    ] {
        for (action, mut body) in restarts(&lab) {
            body["planSelection"] = given.clone();
            assert_eq!(
                lab.send(action, body).unwrap_err(),
                code,
                "{action} {given}"
            );
        }
    }
    lab.edit(|room, _| room["plan"]["status"] = json!("dismissed"));
    for (action, mut body) in restarts(&lab) {
        body["planSelection"] = choice(&["a"]);
        assert_eq!(lab.send(action, body).unwrap_err(), "STALE_PLAN");
    }
    lab.edit(|room, _| room["plan"]["status"] = json!("pending"));
    assert_eq!(lab.room(), before);
}

#[tokio::test]
async fn a_run_that_has_decided_goes_on_with_its_own_tasks() {
    let lab = undecided(&ALL);
    let (action, body) = restarts(&lab)[0].clone();
    lab.send(action, body).unwrap();
    lab.decide(approve(&["b"])).unwrap();
    lab.edit(|room, _| {
        room["nativeRun"]["status"] = json!("stopped");
        // Another plan came from elsewhere since then.
        room["plan"]["id"] = json!("q");
        room["plan"]["status"] = json!("pending");
    });
    let before = lab.run();
    assert_eq!(before["write"], true);
    let choice = json!({"planId":"q","taskIds":[]});
    lab.act(json!({"runId":before["id"],"action":"resume","planSelection":choice}))
        .unwrap();
    let run = lab.run();
    for key in ["write", "mayEdit", "approvalOffered", "approvalLimit"] {
        assert_eq!(run[key], before[key], "{key}");
    }
    let ids = |run: &Value| -> Vec<Value> {
        let steps = rows(&run["steps"]).iter();
        steps.map(|st| st["taskId"].clone()).collect()
    };
    assert_eq!(ids(&run), ids(&before));
}

#[tokio::test]
async fn a_plan_that_the_page_does_not_show_is_never_offered() {
    for (key, value) in [("hidden", json!(true)), ("agent", json!("somebody"))] {
        let lab = planned();
        lab.edit(|room, _| room["plan"]["tasks"][2][key] = value);
        assert!(lab.view()["plan"].is_null());
        let run = lab.say("진행해");
        assert_eq!(run["approvalOffered"], false, "{key}");
        assert!(run["approvalLimit"].is_null() && run["pendingPlan"].is_null());
        assert!(!automatic_turn::offered(&run).contains(&"approve"));
        let _ = lab.decide(approve(&["a"]));
        assert!(approved(&lab).is_empty());
        // The session is not stuck behind it either.
        let run = lab.say("계획을 다시 세워줘");
        assert!(automatic_turn::offered(&run).contains(&"plan"));
        let task = json!({"stepId":"new","agent":"codex","title":"새 작업","instruction":"고치기",
            "phase":"implement","scope":"workspace","dependsOn":[],"computerUse":false});
        lab.decide(json!({"action":"plan","message":"계획","write":false,"tasks":[task]}))
            .unwrap();
        assert_eq!(lab.view()["plan"]["tasks"][0]["title"], "새 작업");
    }
    // A run of an older version can still have it on offer.
    let lab = undecided(&ALL);
    lab.edit(|room, _| {
        room["plan"]["tasks"][2]["hidden"] = json!(true);
        room["nativeRun"]["offeredPlanHash"] = json!(hash(&room["plan"]));
    });
    let (action, body) = restarts(&lab)[0].clone();
    lab.send(action, body).unwrap();
    assert_eq!(lab.decide(approve(&["a"])).unwrap_err(), "STALE_PLAN");
}

#[tokio::test]
async fn a_device_is_promised_only_what_the_host_can_start() {
    let lab = planned();
    let ask = |lab: &Lab, body: &Value| lab.startable("message", body);
    assert_eq!(ask(&lab, &message(&["b", "a"])), ["b", "a"]);
    assert_eq!(ask(&lab, &message(&ALL)), ALL);
    assert!(ask(&lab, &json!({"text":"진행해"})).is_empty());
    // This one waits for a task that is not chosen.
    assert!(ask(&lab, &message(&["c"])).is_empty());
    assert_eq!(ask(&lab, &message(&["b", "c"])), ["b", "c"]);
    // Commands have work of their own.
    for text in ["/ship 진행해", "/review", "/own-command 진행해"] {
        let mut body = message(&ALL);
        body["text"] = json!(text);
        assert!(ask(&lab, &body).is_empty(), "{text}");
    }
    let changes: [fn(&Lab); 6] = [
        |lab| lab.permit_edits(false),
        |lab| lab.share(),
        |lab| lab.edit(|room, _| room["enabledAgents"] = json!(["anti"])),
        |lab| lab.edit(|room, _| room["plan"]["workspace"] = json!("/elsewhere")),
        |lab| lab.edit(|room, _| room["plan"]["transfer"] = json!({"project":"x"})),
        |lab| {
            lab.edit(|room, _| {
                let mut task = room["plan"]["tasks"][0].clone();
                for i in 0..12 {
                    task["id"] = json!(format!("more-{i}"));
                    task["stepId"] = task["id"].clone();
                    room["plan"]["tasks"]
                        .as_array_mut()
                        .unwrap()
                        .push(task.clone());
                }
            });
        },
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let lab = planned();
        change(&lab);
        assert!(ask(&lab, &message(&["a", "b"])).is_empty(), "{at}");
    }
    // Only one of the two agents is away, and it can come back.
    let lab = planned();
    lab.edit(|room, _| room["enabledAgents"] = json!(["codex"]));
    assert_eq!(ask(&lab, &message(&["a", "b"])), ["a", "b"]);
    assert!(ask(&lab, &message(&["b", "c"])).is_empty());
}

#[tokio::test]
async fn a_device_is_promised_no_more_than_the_run_still_has() {
    let lab = undecided(&["a", "b"]);
    for (action, mut body) in restarts(&lab) {
        assert!(lab.startable(action, &body).is_empty());
        for (now, left) in [(&["a"][..], &["a"][..]), (&ALL, &["a", "b"]), (&["c"], &[])] {
            body["planSelection"] = choice(now);
            assert_eq!(lab.startable(action, &body), left, "{action}");
        }
    }
    // A button of the run before that one starts nothing of the plan.
    let other = json!({"runId":"first","action":"resume","planSelection":choice(&ALL)});
    assert!(lab.startable("run-action", &other).is_empty());
    let (action, mut body) = restarts(&lab)[0].clone();
    body["planSelection"] = choice(&ALL);
    lab.permit_edits(false);
    assert!(lab.startable(action, &body).is_empty());
    lab.permit_edits(true);
    lab.share();
    assert!(lab.startable(action, &body).is_empty());
}
