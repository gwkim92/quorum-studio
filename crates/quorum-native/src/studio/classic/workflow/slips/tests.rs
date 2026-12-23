use super::super::lab::Lab;
use super::*;

const TEXT: &str = "할인 계산을 고쳐줘. 푸시는 하지 마.";

fn room() -> Value {
    let mut room = json!({"id":"room","workspace":"/project","coordinator":"codex",
        "enabledAgents":["codex","claude"],"tasks":[],"messages":[],"history":[]});
    let body = json!({"mode":"auto","text":TEXT});
    let project = Path::new("/project");
    let mut run = prepare(&room, &body, true, project).unwrap();
    automatic_turn::arm(&room, &mut run, &body, true, project).unwrap();
    run["id"] = json!("run");
    run["status"] = json!("running");
    room["nativeRun"] = run;
    room
}

fn work() -> Value {
    json!({"action":"work","write":true,"message":"할인 계산을 고칩니다.",
    "tasks":[{"agent":"codex","stepId":"fix","title":"할인 계산 수정","instruction":"순서를 고치세요.",
        "phase":"implement","scope":"workspace","dependsOn":[],"computerUse":false}],
    "requirements":[
        {"id":"R1","source":"S1","criterion":"할인이 맞다","stepIds":["fix"],"browser":false},
        {"id":"R2","source":"S2","criterion":"푸시하지 않았다","stepIds":["fix"],"browser":false}
    ]})
}

fn change(patch: impl Fn(&mut Value)) -> Value {
    let mut d = work();
    patch(&mut d);
    d
}

/// The run after one decision, or after the same decision twice.
fn decide(room: &mut Value, d: &Value) -> Result<Value> {
    decision(room, 0, &d.to_string(), None)?;
    Ok(room["nativeRun"].clone())
}

fn asked_again(run: &Value) -> Vec<String> {
    let mut prompt = String::new();
    correction(run, &mut prompt);
    let faults = prompt.lines().filter_map(|line| line.strip_prefix("- "));
    faults.map(str::to_owned).collect()
}

#[test]
fn a_slip_that_changes_nothing_about_the_work_needs_no_second_turn() {
    let long = "할인 계산 ".repeat(30);
    for d in [
        change(|d| d["tasks"][0]["title"] = json!(long)),
        change(|d| d["tasks"][0]["title"] = json!(" ")),
        change(|d| d["tasks"][0]["title"] = json!("할인\u{202e} 계산\u{7}")),
        change(|d| d["tasks"][0]["agent"] = json!("코덱스")),
        change(|d| d["participants"] = json!(["Codex"])),
        change(|d| d["requirements"][0]["id"] = json!("fix")),
        change(|d| {
            d["tasks"][0]["stepId"] = json!("review");
            d["requirements"][0]["stepIds"] = json!(["review"]);
            d["requirements"][1]["stepIds"] = json!(["review"]);
        }),
    ] {
        let run = decide(&mut room(), &d).unwrap();
        assert!(run["decisionRetry"].is_null(), "{d}");
        assert!(run["refused"].is_null() && run["plainStep"].is_null());
        let step = &run["steps"][0];
        assert_eq!(
            (&step["agent"], &step["write"]),
            (&json!("codex"), &json!(true))
        );
        let title = step["title"].as_str().unwrap();
        assert!((1..=TITLE).contains(&title.chars().count()), "{title}");
        assert!(!title.contains(coordinator::hidden));
        assert_eq!(rows(&run["requirements"]).len(), 2);
        assert_eq!(run["requirements"][0]["stepIds"][0], step["stepId"]);
    }
}

#[test]
fn a_bad_step_name_is_replaced_wherever_it_is_used() {
    let second = json!({"agent":"claude","stepId":"문구","title":"문구","instruction":"문구를 고치세요.",
        "phase":"implement","scope":"workspace","dependsOn":["1"],"computerUse":false});
    let d = change(|d| {
        d["tasks"][0]["stepId"] = json!("1");
        d["tasks"].as_array_mut().unwrap().push(second.clone());
        d["requirements"][0]["stepIds"] = json!(["1", "문구"]);
        d["requirements"][1]["stepIds"] = json!(["1"]);
    });
    let run = decide(&mut room(), &d).unwrap();
    assert_eq!(run["steps"][0]["stepId"], "task1");
    assert_eq!(run["steps"][1]["stepId"], "task2");
    assert_eq!(run["steps"][1]["dependsOn"], json!(["task1"]));
    assert_eq!(run["requirements"][0]["stepIds"], json!(["task1", "task2"]));
    // Nobody can tell which of two tasks with one name is meant.
    let twins = change(|d| {
        let twin = d["tasks"][0].clone();
        d["tasks"].as_array_mut().unwrap().push(twin);
    });
    let run = decide(&mut room(), &twins).unwrap();
    assert_eq!(
        asked_again(&run)[0],
        "tasks[0].stepId: 다른 과제와 겹치지 않는 ID를 쓰세요."
    );
}

#[test]
fn the_author_is_told_the_exact_field_and_sees_the_first_answer() {
    for (d, field) in [
        (change(|d| d["write"] = json!(false)), "write: false인데"),
        (
            change(|d| d["tasks"][0]["instruction"] = json!("가".repeat(2001))),
            "tasks[0].instruction: 2000자",
        ),
        (
            change(|d| d["tasks"][0]["agent"] = json!("anti")),
            "tasks[0].agent: 참여자 ID codex, claude",
        ),
        (
            change(|d| d["tasks"][0]["scope"] = json!("external")),
            "tasks[0].scope: workspace만",
        ),
        (
            change(|d| d["tasks"][0]["phase"] = json!("build")),
            "tasks[0].phase: implement",
        ),
        (
            change(|d| d["tasks"][0]["dependsOn"] = json!(["missing"])),
            "tasks[0].dependsOn: ",
        ),
        (
            change(|d| d["tasks"] = json!([])),
            "tasks: 과제가 0개입니다.",
        ),
        (
            change(|d| d["tasks"][0]["phase"] = json!("verify")),
            "tasks: write가 true이면",
        ),
        (
            change(|d| {
                d["requirements"].as_array_mut().unwrap().pop();
            }),
            "requirements: 원문 구간 S2(푸시는 하지 마.)",
        ),
        (
            change(|d| d["requirements"][1]["browser"] = json!("no")),
            "requirements[1]: browser는",
        ),
        (
            change(|d| d["participants"] = json!(["gemini"])),
            "participants: 참여자 ID codex, claude만",
        ),
        (json!({"action":"edit","write":true}), "action: answer, ask"),
        (json!({"action":"answer","message":" "}), "message: "),
        (
            json!({"action":"answer","message":"고치겠습니다.","write":true}),
            "write: 이 행동에서는 false",
        ),
        (
            json!({"action":"team","message":"함께","write":false}),
            "write: team은",
        ),
        (
            json!({"action":"consult","consultations":[{"agent":"codex","question":"?"}]}),
            "consultations: ",
        ),
    ] {
        let run = decide(&mut room(), &d).unwrap();
        assert!(run["decisionRetry"].is_string(), "{d}");
        let faults = asked_again(&run);
        assert!(
            faults.iter().any(|f| f.starts_with(field)),
            "{field}: {faults:?}"
        );
        let mut prompt = String::new();
        automatic_turn::prompt(&run, &mut prompt);
        assert!(prompt.contains(&faults[0]));
        assert!(prompt.contains(&format!(
            "직전 답은 참고 자료입니다. {{\"action\":{}",
            d["action"]
        )));
    }
    let mut prose = room();
    decision(&mut prose, 0, "고치겠습니다.", None).unwrap();
    assert_eq!(
        asked_again(&prose["nativeRun"]),
        ["JSON 객체 하나만 반환하세요."]
    );
}

#[test]
fn a_second_answer_is_used_as_soon_as_it_can_run() {
    let mut room = room();
    let short = change(|d| {
        d["requirements"].as_array_mut().unwrap().pop();
    });
    decide(&mut room, &short).unwrap();
    let run = decide(&mut room, &work()).unwrap();
    assert_eq!(run["steps"][1]["requirementIds"], json!(["R1", "R2"]));
    assert_eq!(run["steps"][0]["instruction"], "순서를 고치세요.");
    assert!(run["plainStep"].is_null());
}

#[test]
fn work_that_nobody_can_plan_is_done_as_one_step_within_the_limits_of_the_request() {
    for bad in [
        change(|d| d["tasks"][0]["dependsOn"] = json!(["missing"])),
        change(|d| d["tasks"][0]["instruction"] = json!("가".repeat(2001))),
        change(|d| d["tasks"] = json!([])),
        change(|d| d["tasks"][0]["phase"] = json!("verify")),
        change(|d| d["tasks"][0]["agent"] = json!("gemini")),
    ] {
        let mut room = room();
        decide(&mut room, &bad).unwrap();
        assert!(rows(&room["tasks"]).is_empty());
        let run = decide(&mut room, &bad).unwrap();
        assert_eq!(run["plainStep"], true, "{bad}");
        assert_eq!(rows(&run["steps"]).len(), 2);
        let (step, review) = (&run["steps"][0], &run["steps"][1]);
        assert_eq!(
            (&step["agent"], &step["write"]),
            (&json!("codex"), &json!(true))
        );
        let work = step["instruction"].as_str().unwrap();
        assert!(work.contains("할인 계산을 고쳐줘.") && work.contains("푸시는 하지 마."));
        assert_eq!(
            (&review["role"], &review["agent"]),
            (&json!("review"), &json!("claude"))
        );
        let checks: Vec<_> = rows(&run["requirements"])
            .iter()
            .map(|r| r["criterion"].as_str().unwrap())
            .collect();
        assert_eq!(
            checks,
            [
                "요청 내용: 할인 계산을 고쳐줘.",
                "요청 내용: 푸시는 하지 마."
            ]
        );
    }
}

#[test]
fn nobody_edits_when_the_coordinator_did_not_say_so() {
    // Only the user can say which of the two was meant.
    let torn = change(|d| d["write"] = json!(false));
    let mut asking = room();
    decide(&mut asking, &torn).unwrap();
    let run = decide(&mut asking, &torn).unwrap();
    assert_eq!(
        (&run["action"], &run["awaitingReply"]),
        (&json!("ask"), &json!(true))
    );
    assert_eq!(
        (&run["write"], rows(&asking["tasks"]).len()),
        (&json!(false), 0)
    );
    let question = asking["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(
        question["questions"],
        json!(["파일을 수정할까요, 확인만 할까요?"])
    );
    // Work outside of the project, a plan that waits for approval and a room
    // that must not be edited have no such way out.
    for bad in [
        change(|d| d["tasks"][0]["scope"] = json!("external")),
        change(|d| {
            d["action"] = json!("plan");
            d["tasks"] = json!([]);
        }),
    ] {
        let mut room = room();
        decide(&mut room, &bad).unwrap();
        assert_eq!(decide(&mut room, &bad), Err("INVALID_RESPONSE"), "{bad}");
        assert!(rows(&room["tasks"]).is_empty());
    }
    let mut closed = room();
    closed["nativeRun"]["mayEdit"] = json!(false);
    decide(&mut closed, &work()).unwrap();
    assert_eq!(decide(&mut closed, &work()), Err("INVALID_RESPONSE"));
}

#[test]
fn an_answer_is_read_and_completed_where_its_meaning_is_clear() {
    let wrapped = format!("이렇게 진행하겠습니다.\n```json\n{}\n```\n", work());
    let mut r = room();
    decision(&mut r, 0, &wrapped, None).unwrap();
    assert_eq!(r["nativeRun"]["action"], "work");
    // The question is in the message.
    let mut r = room();
    let run = decide(
        &mut r,
        &json!({"action":"ask","message":"어느 화면인가요?"}),
    )
    .unwrap();
    assert_eq!(run["awaitingReply"], true);
    let row = r["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(
        (&row["text"], &row["questions"]),
        (&json!(""), &json!(["어느 화면인가요?"]))
    );
    // A plan never edits, whatever it says about `write`.
    let mut r = room();
    let run = decide(&mut r, &change(|d| d["action"] = json!("plan"))).unwrap();
    assert_eq!(
        (&run["mode"], &run["write"]),
        (&json!("plan"), &json!(false))
    );
    // The room has one possible task, so leaving it out is no question.
    let mut lone = json!({"target":"task","steps":[]});
    let mut d = json!({"action":"resume","taskId":"","write":true,"requirements":[{"id":"R1"}]});
    tidy(&lone, &mut d);
    assert_eq!(
        (&d["taskId"], &d["requirements"]),
        (&json!("task"), &json!([]))
    );
    lone["target"] = Value::Null;
    d["taskId"] = json!("");
    tidy(&lone, &mut d);
    assert_eq!(d["taskId"], "");
}

fn team() -> Value {
    json!({"id":"run","classic":true,"mode":"team","write":true,"text":TEXT,"pool":["codex","claude"],
        "steps":[{"stepId":"plan","role":"plan","agent":"codex","status":"running"}]})
}

#[test]
fn a_team_plan_gets_the_same_help() {
    let agents = ["codex".to_owned(), "claude".to_owned()];
    let run = team();
    let long = "정리했습니다. ".repeat(150);
    let d = json!({"message":long,"note":"extra","questions":[],"questionOptions":[],
        "tasks":[{"agent":"코덱스","stepId":"fix","title":"제목 ".repeat(60),"instruction":"고치세요.","phase":"implement",
            "scope":"workspace","dependsOn":[],"computerUse":false,"write":true,"why":"extra"}],
        "requirements":work()["requirements"]});
    let plan = self::plan(&run, &d.to_string());
    let decision = coordinator::decide(&plan, &agents, true).unwrap();
    assert!(!decision.fallback);
    assert!(plan_faults(&plan, &agents, true).is_empty());
    assert_eq!(decision.steps[0]["agent"], "codex");
    assert_eq!(plan_message(&d.to_string()).unwrap(), long.trim());
    // A task that only looks would become an editor in this format.
    let mut looks = d.clone();
    looks["tasks"][0]["write"] = json!(false);
    let plan = self::plan(&run, &looks.to_string());
    let parsed = !coordinator::decide(&plan, &agents, true).unwrap().fallback;
    assert!(!parsed);
    assert_eq!(
        plan_faults(&plan, &agents, parsed),
        ["tasks: write 대신 phase를 쓰세요. 확인만 하는 과제는 verify입니다."]
    );
    for (raw, fault) in [
        (
            "계획은 이렇습니다.".to_owned(),
            "message, tasks, requirements",
        ),
        (
            json!({"message":"빈 계획","tasks":[]}).to_string(),
            "tasks: 과제가 0개",
        ),
        (
            change(|d| d["questions"] = json!(["어디에요?"])).to_string(),
            "questions: ",
        ),
        (
            change(|d| d["tasks"][0]["scope"] = Value::Null).to_string(),
            "tasks[0].scope: ",
        ),
    ] {
        let plan = self::plan(&run, &raw);
        let parsed = !coordinator::decide(&plan, &agents, true).unwrap().fallback;
        assert!(
            plan_faults(&plan, &agents, parsed)[0].starts_with(fault),
            "{raw}"
        );
    }
}

#[test]
fn a_team_that_cannot_plan_does_the_request_in_one_step() {
    let agents = ["codex".to_owned(), "claude".to_owned()];
    let mut room = json!({"nativeRun":team(),"messages":[],"tasks":[]});
    refuse_plan(&mut room, 0, &["tasks: 과제가 0개입니다.".into()], "prose").unwrap();
    let mut run = room["nativeRun"].take();
    assert!(sent_back(&run));
    assert_eq!(run["steps"][0]["status"], "waiting");
    assert_eq!(asked_again(&run), ["tasks: 과제가 0개입니다."]);
    let plan = plain_plan(&run, "계획은 이렇습니다.", &agents).unwrap();
    let mut decision = coordinator::decide(&plan, &agents, true).unwrap();
    assert!(!decision.fallback);
    assert_eq!(decision.summary, "요청 전체를 한 단계로 진행합니다.");
    assert!(requirements::admit_plan(&mut run, 0, &plan, &mut decision.steps).unwrap());
    let work = decision.steps[0]["instruction"].as_str().unwrap();
    assert!(work.contains("푸시는 하지 마."));
    assert_eq!(
        decision.steps[1]["requirementIds"],
        json!(["added-1", "added-2"])
    );
    for (key, value) in [("mode", json!("plan")), ("write", json!(false))] {
        let mut other = run.clone();
        other[key] = value;
        assert_eq!(plain_plan(&other, "", &agents), Err("INVALID_PLAN"));
    }
    let external = change(|d| d["tasks"][0]["scope"] = json!("external")).to_string();
    assert_eq!(plain_plan(&run, &external, &agents), Err("INVALID_PLAN"));
}

#[test]
fn an_agent_without_quota_does_not_get_the_whole_request() {
    let pool = ["codex".to_owned(), "claude".to_owned()];
    let n = json!({"mayEdit":true,"runtimeLimited":["codex"]});
    let plain = last_resort(&n, &work(), &pool).unwrap();
    assert_eq!(plain["tasks"][0]["agent"], "claude");
}

#[tokio::test]
async fn the_result_says_that_there_was_no_plan() {
    let lab = Lab::new();
    lab.edit(|room, _| room["nativeRun"]["plainStep"] = json!(true));
    let notes = &lab.view()["run"]["outcome"]["notes"];
    assert!(rows(notes).contains(&json!(
        "작업 계획을 세우지 못해 요청 전체를 한 단계로 진행했습니다."
    )));
}
