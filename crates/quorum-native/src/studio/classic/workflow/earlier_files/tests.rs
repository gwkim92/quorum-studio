use super::super::lab::Lab;
use super::*;

fn doc(root: &Path, name: &str) -> Value {
    crate::document::save(root, name, "text/markdown", name.as_bytes()).unwrap()
}

fn names(files: &Value) -> Vec<(&str, bool)> {
    rows(files)
        .iter()
        .map(|f| (f["name"].as_str().unwrap(), f["carried"] == true))
        .collect()
}

fn message(run: &str, at: &str, files: &[&Value]) -> Value {
    json!({"author":"user","runId":run,"at":at,"text":run,"nativeMedia":files})
}

#[test]
fn a_run_takes_what_it_goes_on_with_and_names_the_rest() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let [rules, old, new] = ["rules.md", "old.md", "new.md"].map(|name| doc(root, name));
    let room = json!({"messages":[message("a","2026-01-01",&[&old]),message("b","2026-01-02",&[&rules]),
        {"author":"claude","runId":"b","nativeMedia":[{"id":"made","name":"made.md"}]}]});
    let mut n = json!({"deciding":true,"attachments":[new],"carriedFiles":[rules]});
    bind(&room, &mut n, root);
    assert_eq!(
        names(&n["attachments"]),
        [("new.md", false), ("rules.md", true)]
    );
    assert_eq!(offered(&n), [json!({"id":old["id"],"name":"old.md"})]);
    assert_eq!(n["carriedFiles"], Value::Null);

    // Without a coordinator nobody can ask for the others.
    let mut worker = json!({"attachments":[],"carriedFiles":[]});
    bind(&room, &mut worker, root);
    assert_eq!(offered(&worker), Vec::<Value>::new());
}

#[test]
fn a_carried_file_is_checked_and_never_stops_the_message() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let files: Vec<_> = (0..5).map(|i| doc(root, &format!("{i}.md"))).collect();
    std::fs::write(root.join(files[1]["id"].as_str().unwrap()), "x.md").unwrap();
    let mut foreign = files[2].clone();
    foreign["id"] = json!(uuid());
    let mut n = json!({"attachments":[files[0]],
        "carriedFiles":[files[1],foreign,files[2],files[3],files[4],files[0]]});
    bind(&json!({}), &mut n, root);
    let expected = [
        ("0.md", false),
        ("2.md", true),
        ("3.md", true),
        ("4.md", true),
    ];
    assert_eq!(names(&n["attachments"]), expected);
    let mut full = json!({"attachments":files[2..],"carriedFiles":[files[0]]});
    full["attachments"]
        .as_array_mut()
        .unwrap()
        .push(doc(root, "own.md"));
    bind(&json!({}), &mut full, root);
    assert_eq!(rows(&full["attachments"]).len(), 4);
    assert!(
        rows(&full["attachments"])
            .iter()
            .all(|f| f["carried"].is_null())
    );
}

#[test]
fn a_decision_can_only_ask_for_an_offered_file() {
    let known = json!({"id":"rules","name":"rules.md"});
    let n = json!({"id":"run","attachments":[],"earlierFiles":[known]});
    let ask = |action: &str, files: Value| {
        let mut n = n.clone();
        let again = requested(&mut n, &json!({"action":action,"files":files}));
        (again, rows(&n["attachments"]).len())
    };
    assert_eq!(ask("answer", json!(["rules"])), (true, 1));
    assert_eq!(ask("ask", json!(["rules.md"])), (true, 1));
    assert_eq!(ask("work", json!(["rules"])), (false, 1));
    assert_eq!(ask("answer", json!(["other-room"])), (false, 0));
    assert_eq!(ask("answer", json!([])), (false, 0));
    let mut n = n.clone();
    let named = json!({"action":"answer","files":["rules"]});
    assert!(requested(&mut n, &named));
    n["attachments"] = json!([]);
    assert!(!requested(&mut n, &named), "a file that is gone");
}

#[test]
fn a_task_has_the_files_of_its_request_and_its_own_thread() {
    let file = |id: &str| json!({"id":id,"name":id});
    let [request, followup, other] = ["request", "followup", "other"].map(file);
    let room = json!({
        "nativeRun":{"id":"now","batch":"now"},
        "history":[{"id":"first","lineageId":"work"},{"id":"again","lineageId":"work"},{"id":"x","lineageId":"x"}],
        "messages":[message("first","1",&[&request]),message("x","2",&[&other])],
        "tasks":[{"id":"t","workflowId":"work","messages":[message("again","3",&[&followup])]}]});
    assert_eq!(of_task(&room, &json!("t")), [request, followup]);
    assert!(of_task(&room, &json!("gone")).is_empty());
}

#[test]
fn the_history_names_the_files_of_the_user() {
    let m = json!({"author":"user","text":"고쳐줘","nativeMedia":[{"name":"규칙.md"},{"name":"화면.png"}]});
    assert_eq!(
        with_file_names(&m),
        "고쳐줘\n(첨부 파일: 규칙.md, 화면.png)"
    );
    let agent = json!({"author":"claude","text":"그림","nativeMedia":[{"name":"out.png"}]});
    assert_eq!(with_file_names(&agent), "그림");
}

/// The first request of the lab came with a file. Returns a second one.
fn with_files(lab: &Lab) -> Value {
    let root = lab.look(|s| s.media_root());
    let [rules, extra] = ["rules.md", "extra.md"].map(|name| doc(&root, name));
    lab.edit(|room, _| {
        room["messages"][0]["nativeMedia"] = json!([rules]);
        room["nativeRun"]["attachments"] = json!([rules]);
        room["nativeRun"]["attachmentRunId"] = json!("first");
        room["nativeUploads"] = json!([extra]);
    });
    extra
}

fn said(lab: &Lab) -> Value {
    let room = lab.room();
    let mut all = rows(&room["messages"]).iter().rev();
    all.find(|m| m["author"] == "user").unwrap()["nativeMedia"].clone()
}

#[tokio::test]
async fn going_on_with_the_open_run_keeps_its_file_and_adds_a_new_one() {
    let lab = Lab::with_finding();
    let extra = with_files(&lab);
    lab.say("왜 실패했어?");
    lab.decide(json!({"action":"answer","message":"할인이 두 번 적용됩니다.","write":false}))
        .unwrap();
    lab.finish();
    let file =
        json!({"file":format!("{}.md", extra["id"].as_str().unwrap()),"mimeType":"text/markdown"});
    let body = json!({"text":"이 자료도 보고 계속해줘","mode":"auto","attachments":[file]});
    lab.send("message", body).unwrap();
    assert_eq!(names(&lab.run()["attachments"]), [("extra.md", false)]);
    let resumed =
        json!({"action":"resume","taskId":"first","message":"이어서 고칩니다.","write":true});
    let run = lab.decide(resumed).unwrap();
    assert_eq!(run["batch"], "batch");
    let files = [("extra.md", false), ("rules.md", true)];
    assert_eq!(names(&run["attachments"]), files);
    assert_eq!(names(&said(&lab)), files);
}

#[tokio::test]
async fn new_work_for_the_open_run_or_its_task_gets_the_file_of_that_request() {
    for target in ["first", "t"] {
        let lab = Lab::new();
        with_files(&lab);
        let run = lab.say("환불도 넣어줘");
        assert_eq!(names(&run["attachments"]), []);
        assert_eq!(offered(&run)[0]["name"], "rules.md");
        let work = json!({"action":"work","message":"고칩니다.","write":true,"taskId":target,
            "tasks":[{"agent":"codex","stepId":"refund","title":"환불","instruction":"환불 추가","phase":"implement",
                "scope":"workspace","dependsOn":[],"computerUse":false}],
            "requirements":[{"id":"R1","source":"S1","criterion":"환불이 된다","stepIds":["refund"],"browser":false}]});
        let session = json!({"action":"resume","message":"고칩니다.","write":true,"taskId":target});
        // The session of a task is only offered once the run is settled.
        if target == "t" {
            lab.edit(|room, _| {
                room["nativeRun"]["resumable"] =
                    json!([{"id":"t","agent":"codex","phase":"implement","canEdit":true}]);
            });
        }
        let run = lab
            .decide(if target == "t" { session } else { work })
            .unwrap();
        assert_eq!(names(&run["attachments"]), [("rules.md", true)], "{target}");
        assert_eq!(names(&said(&lab)), [("rules.md", true)]);
        assert_eq!(run["attachmentRunId"], run["id"]);
    }
}
