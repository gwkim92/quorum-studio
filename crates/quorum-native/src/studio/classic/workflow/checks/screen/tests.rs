use super::*;

const PAGE: &str = "http://localhost:5173/pay";
const PLAIN: &str = "결제 버튼을 오른쪽으로 옮겨 주세요.";

fn project() -> &'static Path {
    Path::new("/project")
}

/// What the user has switched on in the session.
fn allow(room: &mut Value, keys: &[&str]) {
    let on = |key: &str| keys.contains(&key);
    room["nativeClassicAccess"] = json!({"workspace":"/project","roomId":"room",
        "fullAccess":on("fullAccess"),"allowTestShell":on("allowTestShell"),"computerUse":on("computerUse")});
}

/// A session with these permissions whose review could not look at the screen.
fn ended(text: &str, keys: &[&str]) -> (Value, Value) {
    let mut room = json!({"id":"room","workspace":"/project"});
    allow(&mut room, keys);
    let mut run = json!({"id":"run","classic":true,"mode":"work","text":text,"write":true,
        "requiresEdit":true,"steps":[
            {"stepId":"fix","role":"work","write":true,"agent":"codex","status":"done"},
            {"stepId":"review","role":"review","write":false,"agent":"claude","status":"failed",
                "dependsOn":["fix"],"requirementIds":["R1"],"browserRequired":true,"reviewStop":"browser"}],
        "requirements":[{"id":"R1","criterion":"결제 버튼이 오른쪽에 보인다","browser":true,"stepIds":["fix"]}]});
    bind_settings(&room, &mut run, project(), false, false).unwrap();
    run["status"] = json!("failed");
    run["steps"][1]["browserProof"] = crate::browser::unavailable(&run, &run["steps"][1]);
    (room, run)
}

/// What the retry button does before the new run starts, with the address that
/// the user gives there.
fn retry(room: &Value, run: &Value, url: Option<&str>) -> Result<Value> {
    let body = url.map_or(json!({}), |url| json!({"browserVerification":{"url":url}}));
    let page = &body["browserVerification"]["url"];
    let mut next = run.clone();
    look_again(room, &mut next, project(), false, page)?;
    next["retry"] = json!(true);
    bind_settings(room, &mut next, project(), false, false)?;
    bind_browser_verification(&mut next, &body)?;
    Ok(next)
}

/// The address that the review of this run may open.
fn page(run: &Value) -> Option<&str> {
    let opens = crate::browser::opens_again(run, 1, project());
    opens.then(|| run["browserRetry"]["url"].as_str())?
}

#[test]
fn a_permission_that_comes_later_opens_the_page_of_the_request() {
    let (mut room, run) = ended(&format!("{PLAIN} {PAGE}"), &[]);
    assert_eq!(retry(&room, &run, None), Err("PERMISSION_REQUIRED"));
    allow(&mut room, &["computerUse"]);
    let next = retry(&room, &run, None).unwrap();
    assert_eq!(page(&next), Some(PAGE));
    assert!(next["steps"][1]["browserProof"].is_null());
}

#[test]
fn an_address_that_comes_later_is_the_one_that_opens() {
    // Two addresses in a request name no page.
    let two = format!("{PLAIN} http://localhost:3000/ http://localhost:4000/");
    for text in [PLAIN, &two] {
        let (room, run) = ended(text, &["computerUse"]);
        assert_eq!(retry(&room, &run, None), Err("BROWSER_URL"));
        let next = retry(&room, &run, Some(PAGE)).unwrap();
        assert_eq!(page(&next), Some(PAGE));
    }
    let (mut room, run) = ended(PLAIN, &[]);
    assert_eq!(
        retry(&room, &run, Some(PAGE)),
        Err("PERMISSION_REQUIRED"),
        "an address is no permission"
    );
    allow(&mut room, &["computerUse"]);
    assert_eq!(page(&retry(&room, &run, Some(PAGE)).unwrap()), Some(PAGE));
}

#[test]
fn only_a_page_on_this_computer_is_an_address() {
    let (room, run) = ended(PLAIN, &["computerUse"]);
    for url in [
        "",
        "localhost:5173",
        "https://example.com/",
        "http://localhost/",
        "file:///project/index.html",
        "javascript:alert(1)",
        "http://127.0.0.1:4387/",
        "http://name@localhost:5173/",
    ] {
        assert_eq!(retry(&room, &run, Some(url)), Err("BROWSER_URL"), "{url}");
    }
}

#[test]
fn nothing_but_the_screen_comes_along() {
    let text = format!("{PLAIN} {PAGE}");
    let grant = |tests: bool| json!({"workspace":"/project","fullAccess":false,"allowTestShell":tests,"computerUse":true});
    let again = |before: &[&str], now: &[&str]| {
        let (mut room, mut run) = ended(&text, before);
        allow(&mut room, now);
        look_again(&room, &mut run, project(), false, &Value::Null).unwrap();
        run["nativeAccess"].clone()
    };
    let all = ["computerUse", "allowTestShell", "fullAccess"];
    assert_eq!(again(&[], &all), grant(false));
    assert_eq!(again(&["allowTestShell"], &all), grant(true));
    assert_eq!(again(&all[..2], &all[..1]), grant(false));
}

#[test]
fn the_page_still_opens_when_the_run_with_full_access_has_started() {
    let text = format!("{PLAIN} {PAGE}");
    for before in [&["fullAccess"][..], &["allowTestShell"], &[]] {
        let (mut room, run) = ended(&text, before);
        allow(&mut room, &["fullAccess", "computerUse"]);
        let mut next = retry(&room, &run, None).unwrap();
        next["nativeAccess"] = held_access(&room, &next, project());
        assert_eq!(page(&next), Some(PAGE), "{before:?}");
    }
}

#[test]
fn a_permission_that_was_taken_away_is_not_replaced() {
    let (mut room, run) = ended(&format!("{PLAIN} {PAGE}"), &["computerUse"]);
    assert!(retry(&room, &run, None).is_ok());
    allow(&mut room, &[]);
    assert_eq!(retry(&room, &run, None), Err("RETRY_GRANT"));
    assert_eq!(retry(&room, &run, Some(PAGE)), Err("RETRY_GRANT"));
}

#[test]
fn a_page_opens_only_for_the_checkout_on_this_computer() {
    let (room, mut run) = ended(&format!("{PLAIN} {PAGE}"), &["computerUse"]);
    let from_afar = look_again(&room, &mut run.clone(), project(), true, &Value::Null);
    assert_eq!(from_afar, Err("RETRY_GRANT"));
    for (key, value) in [
        ("isolated", json!(true)),
        ("remote", json!(true)),
        ("automationId", json!("job")),
        ("mcp", json!("server")),
    ] {
        let mut run = run.clone();
        run[key] = value;
        let refused = look_again(&room, &mut run, project(), false, &Value::Null);
        assert_eq!(refused, Err("RETRY_GRANT"), "{key}");
    }
    // Not the last step of the run.
    run["steps"][0]["status"] = json!("failed");
    let before = run.clone();
    look_again(&room, &mut run, project(), false, &json!(PAGE)).unwrap();
    assert_eq!(run, before);
    assert_eq!(
        retry(&room, &run, Some(PAGE)),
        Err("PERMISSION_REQUIRED"),
        "nothing to look at"
    );
}

#[test]
fn a_review_that_something_else_ended_starts_again_without_a_page() {
    let (room, mut run) = ended(PLAIN, &[]);
    for stop in [Value::Null, json!("evidence"), json!("source_changed")] {
        run["steps"][1]["reviewStop"] = stop;
        let next = retry(&room, &run, None).unwrap();
        assert_eq!(page(&next), None);
        assert!(next["nativeAccess"].is_null());
    }
}

#[test]
fn what_an_earlier_attempt_left_behind_does_not_keep_the_page_closed() {
    let (mut room, mut run) = ended(&format!("{PLAIN} {PAGE}"), &[]);
    // One task was given a permission of its own, and a used up limit had once
    // started the run again.
    run["retryScope"] = json!({"taskId":"task","key":"allowTestShell","prior":null});
    run["nativeAccess"] = json!({"workspace":"/project","fullAccess":false,"allowTestShell":true});
    run["quotaRetryOf"] = json!("earlier");
    allow(&mut room, &["allowTestShell", "computerUse"]);
    assert_eq!(page(&retry(&room, &run, None).unwrap()), Some(PAGE));

    run["retryScope"]["key"] = json!("fullAccess");
    run["nativeAccess"]["fullAccess"] = json!(true);
    allow(&mut room, &["allowTestShell", "computerUse", "fullAccess"]);
    look_again(&room, &mut run, project(), false, &Value::Null).unwrap();
    assert_eq!(run["nativeAccess"]["fullAccess"], false);
}

#[test]
fn the_user_reads_what_is_missing() {
    let page = format!("{PLAIN} {PAGE}");
    let said = |room: &Value, run: &Value| {
        let looks = crate::browser::unavailable(run, &run["steps"][1]);
        unseen(room, run, 1, &looks["checks"][0])
    };
    for (text, keys, expected) in [
        (
            PLAIN,
            &[][..],
            "확인할 로컬 페이지 주소와 컴퓨터 사용 권한이 필요합니다.",
        ),
        (
            PLAIN,
            &["computerUse"],
            "확인할 로컬 페이지 주소가 필요합니다.",
        ),
        (
            &page,
            &["allowTestShell"],
            "화면을 확인하려면 컴퓨터 사용을 허용하세요.",
        ),
        (&page, &["computerUse"], "다시 검토하면 화면을 확인합니다."),
    ] {
        let (room, run) = ended(text, keys);
        assert_eq!(said(&room, &run), expected);
    }
    let (room, mut run) = ended(&page, &["computerUse"]);
    run["mcp"] = json!("server");
    assert!(said(&room, &run).starts_with("이 요청에서는"));
    run["isolated"] = json!(true);
    assert!(said(&room, &run).starts_with("작업 사본의"));
}
