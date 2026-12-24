//! Messages of a paired device while a plan waits, from the click to the run
//! that the host admits for them.
use super::{
    undo_tests::{Mac, allow, host, meanwhile},
    *,
};

/// A session of this Mac in which a plan with two tasks waits.
fn planned() -> Mac {
    Mac::new(&["a.js"]).record(|data| {
        let room = &mut data["rooms"][0];
        let task = |id: &str, title: &str| {
            json!({"id":id,"agent":"codex","stepId":id,"title":title,"instruction":title,
                "phase":"implement","scope":"workspace","write":true,"dependsOn":[]})
        };
        room["plan"] = json!({"id":"p","status":"pending","request":"고쳐줘",
            "workspace":room["workspace"],"tasks":[task("a","로그인 고치기"),task("b","문서 고치기")]});
    })
}

fn send(mac: &Mac, body: Value) -> (u16, Value, Vec<String>) {
    request(mac, "message", body)
}

/// The answer is the last thing that this runtime waits for, so nothing of a
/// started run gets a turn.
fn request(mac: &Mac, action: &str, body: Value) -> (u16, Value, Vec<String>) {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    let runtime = runtime.enable_all().build().unwrap();
    runtime.block_on(mac.send(action, body))
}

fn stored(mac: Mac) -> Value {
    let mut room = Value::Null;
    mac.record(|data| room = data["rooms"][0].clone());
    room
}

fn choice(plan: &str, tasks: &[&str]) -> Value {
    json!({"text":"진행해","mode":"auto","computerUse":false,
        "planSelection":{"planId":plan,"taskIds":tasks}})
}

const NOT_STARTED: &str = "확인을 기다리는 계획은 시작하지 않습니다.";

/// The user dismisses the plan on the Mac.
fn dismiss(mac: &Mac) -> impl FnOnce() + 'static {
    let projects = mac.app.projects.clone().unwrap();
    let base = mac.app.installed.as_ref().unwrap().browsers.clone();
    let act = move || {
        let (host, body) = (host(base.parent().unwrap()), json!({"planId":"p"}));
        let request = classic::Request {
            last_event_id: None,
            method: "POST",
            path: "/api/rooms/r/dismiss-plan",
            query: "",
            range: "",
            body: &body,
            projects: &projects,
            accounts: &Default::default(),
            host: &host,
            pass: "local",
            key: "",
            version: "asset",
            active_device: None,
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        assert_eq!(runtime.block_on(request.serve()).status(), 200);
    };
    || std::thread::spawn(act).join().unwrap()
}

#[test]
fn a_task_that_is_not_chosen_on_the_device_cannot_start() {
    let mac = planned();
    let (status, _, asked) = send(&mac, choice("p", &["b"]));
    assert_eq!((status, asked.len()), (403, 1));
    allow(true);
    let (status, told, asked) = send(&mac, choice("p", &["b"]));
    assert_eq!((status, asked.len()), (202, 1), "{told}");
    assert!(
        asked[0].contains("작업 1개를 시작할 수 있습니다: \"문서 고치기\"\n"),
        "{asked:?}"
    );
    assert!(!asked[0].contains("로그인"), "{asked:?}");
    let run = &stored(mac)["nativeRun"];
    assert_eq!(run["id"], told["runId"]);
    assert_eq!(run["offeredPlanId"], "p");
    assert_eq!(run["approvalLimit"], json!(["b"]));
}

#[test]
fn a_message_that_names_no_tasks_starts_none_of_the_waiting_plan() {
    for body in [
        json!({"text":"진행해"}),
        json!({"text":"진행해","mode":"auto","computerUse":false}),
        choice("p", &[]),
    ] {
        let mac = planned();
        allow(true);
        let (status, told, asked) = send(&mac, body);
        assert_eq!((status, asked.len()), (202, 1), "{told}");
        assert!(asked[0].contains(NOT_STARTED), "{asked:?}");
        // The coordinator still answers. It cannot start the plan.
        let room = stored(mac);
        let run = &room["nativeRun"];
        assert_eq!(
            (&run["id"], &run["text"]),
            (&told["runId"], &json!("진행해"))
        );
        assert_eq!(run["approvalOffered"], false);
        assert!(run["approvalLimit"].is_null());
        assert_eq!(room["plan"]["status"], "pending");
    }
}

#[test]
fn nobody_is_asked_about_tasks_of_another_plan() {
    allow(true);
    let mac = planned();
    for body in [
        choice("old", &["a"]),
        choice("old", &[]),
        choice("p", &["a", "c"]),
    ] {
        let (status, told, asked) = send(&mac, body);
        assert_eq!((status, &told["code"]), (409, &json!("STALE_PLAN")));
        let words = "계획이 바뀌어 메시지를 보내지 않았습니다.";
        assert!(told["error"].as_str().unwrap().contains(words), "{told}");
        assert!(asked.is_empty(), "{asked:?}");
    }
    let mut more = choice("p", &["a"]);
    more["planSelection"]["all"] = json!(true);
    let (status, told, asked) = send(&mac, more);
    assert_eq!((status, &told["code"]), (403, &json!("LOCAL_REQUIRED")));
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(stored(mac)["nativeRun"]["id"], "run-1");
    // The plan is gone and the page still shows it.
    let (status, told, asked) = send(&Mac::new(&["a.js"]), choice("p", &["a"]));
    assert_eq!((status, &told["code"]), (409, &json!("STALE_PLAN")));
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn without_a_waiting_plan_a_message_goes_through_as_before() {
    let mac = Mac::new(&["a.js"]);
    allow(true);
    let body = json!({"text":"로그인을 고쳐줘","mode":"auto","computerUse":false});
    let (status, told, asked) = send(&mac, body.clone());
    assert_eq!((status, asked.len()), (202, 1), "{told}");
    assert!(asked[0].contains(&format!("요청  {body}\n\n")), "{asked:?}");
    let run = &stored(mac)["nativeRun"];
    assert_eq!(
        (&run["id"], &run["mayEdit"]),
        (&told["runId"], &json!(true))
    );
}

#[test]
fn a_run_that_is_going_on_takes_no_message_and_nobody_is_asked() {
    let mac = Mac::new(&["a.js"]);
    allow(true);
    let body = json!({"text":"계획을 세워줘"});
    assert_eq!(send(&mac, body.clone()).0, 202);
    let (status, told, asked) = send(&mac, body);
    assert_eq!((status, &told["code"]), (409, &json!("BUSY")));
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn a_yes_counts_only_for_the_plan_that_the_question_was_about() {
    for body in [choice("p", &["b"]), json!({"text":"진행해"})] {
        let mac = planned();
        allow(true);
        meanwhile(dismiss(&mac));
        let (status, told, asked) = send(&mac, body);
        assert_eq!((status, asked.len()), (409, 1), "{told}");
        assert_eq!(told["code"], "STALE_PLAN");
        let room = stored(mac);
        assert_eq!(room["nativeRun"]["id"], "run-1");
        assert_eq!(room["plan"]["status"], "dismissed");
    }
}

#[test]
fn the_question_promises_no_start_in_a_session_that_a_device_shares() {
    let mac = planned();
    let projects = mac.app.projects.as_ref().unwrap().entries().unwrap();
    projects[0].app.lock().unwrap().set_shared(vec!["r".into()]);
    drop(projects);
    allow(true);
    let (status, told, asked) = send(&mac, choice("p", &["a", "b"]));
    assert_eq!((status, asked.len()), (202, 1), "{told}");
    assert!(asked[0].contains(NOT_STARTED), "{asked:?}");
    let room = stored(mac);
    assert_eq!(room["plan"]["status"], "pending");
    assert!(room["nativeRun"]["offeredPlanId"].is_null());
}

/// A message with these tasks was sent, and its run failed before it decided.
fn undecided(tasks: &[&str]) -> Mac {
    let mac = planned();
    allow(true);
    let (status, told, _) = send(&mac, choice("p", tasks));
    assert_eq!(status, 202, "{told}");
    mac.record(|data| {
        let room = &mut data["rooms"][0];
        let run = &mut room["nativeRun"];
        run["id"] = json!("run-2");
        run["status"] = json!("failed");
        run["error"] = json!("PROVIDER");
        run["steps"][0]["status"] = json!("failed");
        room["messages"] = json!([{"id":"m","author":"codex","runId":"run-2","text":"오류",
            "error":true,"failure":{"kind":"other","retryable":true}}]);
    })
}

fn restarts() -> [(&'static str, Value); 3] {
    [
        ("run-action", json!({"runId":"run-2","action":"resume"})),
        (
            "run-action",
            json!({"runId":"run-2","action":"switch_agent"}),
        ),
        ("retry-message", json!({"messageId":"m"})),
    ]
}

#[test]
fn a_run_that_goes_on_cannot_start_a_task_that_is_not_chosen_now() {
    for (action, plain) in restarts() {
        let mac = undecided(&["a", "b"]);
        let mut body = plain.clone();
        body["planSelection"] = json!({"planId":"p","taskIds":["b"]});
        let (status, told, asked) = request(&mac, action, body);
        assert!((200..300).contains(&status), "{told}");
        assert_eq!(asked.len(), 1);
        assert!(
            asked[0].contains("작업 1개를 시작할 수 있습니다: \"문서 고치기\"\n"),
            "{asked:?}"
        );
        assert!(asked[0].contains(&plain.to_string()), "{asked:?}");
        let run = &stored(mac)["nativeRun"];
        assert_eq!(run["id"], told["runId"]);
        assert_eq!(run["approvalLimit"], json!(["b"]), "{action}");
    }
}

#[test]
fn a_run_that_goes_on_without_a_choice_starts_nothing_of_the_plan() {
    for (action, body) in restarts() {
        let mac = undecided(&["a", "b"]);
        let (status, told, asked) = request(&mac, action, body);
        assert!((200..300).contains(&status), "{told}");
        assert!(asked[0].contains(NOT_STARTED), "{asked:?}");
        let room = stored(mac);
        assert_eq!(room["nativeRun"]["id"], told["runId"]);
        assert_eq!(room["nativeRun"]["approvalOffered"], false, "{action}");
        assert!(room["nativeRun"]["approvalLimit"].is_null());
        assert_eq!(room["plan"]["status"], "pending");
    }
}

#[test]
fn the_question_names_no_task_that_the_run_was_not_allowed_before() {
    let mac = undecided(&["a"]);
    let mut body = restarts()[0].1.clone();
    body["planSelection"] = json!({"planId":"p","taskIds":["a","b"]});
    let (_, told, asked) = request(&mac, "run-action", body);
    assert!(asked[0].contains("작업 1개를"), "{told} {asked:?}");
    assert!(!asked[0].contains("문서"), "{asked:?}");
    assert_eq!(stored(mac)["nativeRun"]["approvalLimit"], json!(["a"]));
}

#[test]
fn a_run_goes_on_only_with_a_choice_about_the_plan_that_waits() {
    for (action, body) in restarts() {
        let mac = undecided(&["a", "b"]);
        let mut old = body.clone();
        old["planSelection"] = json!({"planId":"old","taskIds":["a"]});
        let (status, told, asked) = request(&mac, action, old);
        assert_eq!((status, &told["code"]), (409, &json!("STALE_PLAN")));
        let words = "계획이 바뀌어 시작하지 않았습니다.";
        assert!(told["error"].as_str().unwrap().contains(words), "{told}");
        assert!(asked.is_empty(), "{asked:?}");
        let mut more = body.clone();
        more["planSelection"] = json!({"planId":"p","taskIds":["a"],"all":true});
        let (status, _, asked) = request(&mac, action, more);
        assert_eq!((status, asked.len()), (403, 0));
        // The plan goes away while the question is open.
        for tasks in [json!(["b"]), json!([])] {
            let mac = undecided(&["a", "b"]);
            meanwhile(dismiss(&mac));
            let mut body = body.clone();
            body["planSelection"] = json!({"planId":"p","taskIds":tasks});
            let (status, told, asked) = request(&mac, action, body);
            assert_eq!((status, asked.len()), (409, 1), "{told}");
            assert_eq!(told["code"], "STALE_PLAN");
            assert_eq!(stored(mac)["nativeRun"]["id"], "run-2");
        }
    }
}

#[test]
fn the_question_promises_no_start_that_the_host_would_refuse() {
    let mut command = choice("p", &["a", "b"]);
    command["text"] = json!("/ship 진행해");
    for (case, body) in [
        ("command", command),
        ("agents", choice("p", &["a", "b"])),
        ("earlier task", choice("p", &["b"])),
    ] {
        let mac = planned().record(|data| {
            let room = &mut data["rooms"][0];
            match case {
                "agents" => room["enabledAgents"] = json!(["claude"]),
                "earlier task" => room["plan"]["tasks"][1]["dependsOn"] = json!(["a"]),
                _ => {}
            }
        });
        allow(true);
        let (_, told, asked) = send(&mac, body);
        assert_eq!(asked.len(), 1, "{told}");
        assert!(asked[0].contains(NOT_STARTED), "{case}: {asked:?}");
        let room = stored(mac);
        assert_eq!(room["plan"]["status"], "pending");
        assert_ne!(room["nativeRun"]["approvalOffered"], true);
    }
}
