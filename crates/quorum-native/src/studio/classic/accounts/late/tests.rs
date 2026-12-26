use super::{super::*, *};

fn view(id: &str) -> Value {
    profiles::account_list().unwrap()[id].clone()
}

/// An answer with everything that a check can know.
fn answer(login: Value) -> Value {
    json!({"id":"codex","installed":true,"loggedIn":login,"version":"1.2.3",
        "account":{"method":"ChatGPT 계정","email":"one@example.org","plan":"plus",
            "creditsBalance":"12","creditsUnlimited":true,"resetCreditsCount":2},
        "defaultModel":{"id":"demo"},"defaultEffort":"high","availableModels":[{"id":"demo"}],
        "hidesSecrets":true,"ownServers":["files"],
        "quota":[{"scope":"","windowId":"week","remaining":0}],
        "profiles":[
            {"id":"default","active":true,"loggedIn":login,"email":"one@example.org","plan":"plus"},
            {"id":"work","active":false,"loggedIn":true,"email":"two@example.org","plan":"pro"},
            {"id":"home","active":false,"loggedIn":false}]})
}

/// The same provider when no check answered in time.
fn silent() -> Value {
    json!({"id":"codex","installed":true,"loggedIn":null,"version":"","late":true,
        "profiles":[
            {"id":"default","active":true,"loggedIn":null,"late":true},
            {"id":"work","active":false,"loggedIn":null,"late":true},
            {"id":"home","active":false,"loggedIn":null,"late":true}]})
}

fn shown(memory: &Remembered, details: bool, view: &Value, row: &Value) -> Value {
    let mut row = row.clone();
    memory.complete(("codex", details), view, &mut row);
    row
}

#[test]
fn a_late_row_takes_what_it_does_not_know_and_never_an_allowance() {
    let (memory, view) = (Remembered::default(), json!({"active":"default"}));
    let good = answer(json!(true));
    memory.learn(("codex", true), &view, &good);
    let row = shown(&memory, true, &view, &silent());
    for field in [
        "loggedIn",
        "version",
        "defaultModel",
        "defaultEffort",
        "availableModels",
        "hidesSecrets",
        "ownServers",
    ] {
        assert_eq!(row[field], good[field], "{field}");
    }
    assert_eq!(row["late"], true);
    assert_eq!(
        row["account"],
        json!({"method":"ChatGPT 계정","email":"one@example.org","plan":"plus"})
    );
    assert!(row.get("quota").is_none());
    for (profile, before) in row["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .zip(good["profiles"].as_array().unwrap())
    {
        for field in ["id", "loggedIn", "email", "plan"] {
            assert_eq!(profile[field], before[field], "{field}");
        }
        assert_eq!(profile["late"], true);
    }
    // What this check did find is newer than what was known.
    let mut partial = silent();
    partial["loggedIn"] = json!(true);
    partial["version"] = json!("2.0.0");
    partial["account"] = json!({"email":"new@example.org"});
    partial["defaultModel"] = json!({"id":"new"});
    partial["profiles"][1] = json!({"id":"work","active":false,"loggedIn":false});
    let row = shown(&memory, true, &view, &partial);
    assert_eq!(row["version"], "2.0.0");
    assert_eq!(row["account"], json!({"email":"new@example.org"}));
    assert_eq!(row["defaultModel"]["id"], "new");
    assert!(row["defaultEffort"].is_null());
    assert_eq!(row["profiles"][1], partial["profiles"][1]);
    // Another account view, or nothing to remember.
    assert_eq!(
        shown(&memory, true, &json!({"active":"work"}), &silent()),
        silent()
    );
    assert_eq!(
        shown(&Remembered::default(), true, &view, &silent()),
        silent()
    );
}

#[test]
fn a_silent_app_server_is_an_issue_only_without_a_good_answer_before() {
    let view = json!({});
    let mut row = silent();
    row["loggedIn"] = json!(true);
    row["profiles"][0]["loggedIn"] = json!(true);
    row["connectionIssue"] = json!("codex-start");
    assert_eq!(shown(&Remembered::default(), true, &view, &row), row);
    for details in [true, false] {
        let memory = Remembered::default();
        memory.learn(("codex", details), &view, &answer(json!(true)));
        let row = shown(&memory, true, &view, &row);
        assert!(row.get("connectionIssue").is_none());
        assert_eq!(row["loggedIn"], true);
    }
    let memory = Remembered::default();
    memory.learn(("codex", true), &view, &answer(json!(false)));
    assert_eq!(
        shown(&memory, true, &view, &row)["connectionIssue"],
        "codex-start"
    );
}

#[test]
fn only_the_login_state_comes_from_the_other_question() {
    let (memory, view) = (Remembered::default(), json!({}));
    memory.learn(("codex", true), &view, &answer(json!(true)));
    let row = shown(&memory, false, &view, &silent());
    assert_eq!(row["loggedIn"], true);
    assert_eq!(row["profiles"][0]["loggedIn"], true);
    assert_eq!(row["version"], "");
    assert!(row["account"].is_null() && row["availableModels"].is_null());
    assert!(row["profiles"][1]["loggedIn"].is_null());
    // Somebody signed out since. The older answer must not say otherwise.
    memory.learn(("codex", false), &view, &answer(json!(false)));
    assert_eq!(shown(&memory, true, &view, &silent())["loggedIn"], false);
}

#[test]
fn only_complete_answers_are_remembered_and_a_failure_ends_them() {
    let view = json!({});
    let known = || {
        let memory = Remembered::default();
        memory.learn(("codex", true), &view, &answer(json!(true)));
        memory
    };
    let mut unclear = silent();
    unclear["late"] = Value::Null;
    // Signed in, but the rest of the check ran out of time.
    let mut partial = silent();
    partial["loggedIn"] = json!(true);
    for row in [&silent(), &unclear, &partial] {
        let memory = known();
        memory.learn(("codex", true), &view, row);
        let row = shown(&memory, true, &view, &silent());
        assert_eq!(row["loggedIn"], true);
        assert_eq!(row["version"], "1.2.3");
    }
    let mut broken = answer(json!(true));
    broken["connectionIssue"] = json!("codex-start");
    let mut missing = answer(json!(false));
    missing["installed"] = json!(false);
    for row in [&broken, &missing] {
        let memory = known();
        memory.learn(("codex", true), &view, row);
        assert_eq!(shown(&memory, true, &view, &silent()), silent());
    }
    // The row was in time, one of its profiles was not.
    let (memory, mut row) = (known(), answer(json!(true)));
    row["profiles"][1] = json!({"id":"work","active":false,"loggedIn":null,"late":true});
    memory.learn(("codex", true), &view, &row);
    let row = shown(&memory, true, &view, &row);
    assert!(row["late"].is_null());
    assert_eq!(
        row["profiles"][1],
        json!({"id":"work","active":false,"loggedIn":true,"late":true,"email":"two@example.org","plan":"pro"})
    );
    for (link, differs, kept) in [
        (json!({"loggedIn":false}), false, false),
        (
            json!({"loggedIn":true,"connectionIssue":"codex-start"}),
            false,
            false,
        ),
        (json!({"loggedIn":true}), true, false),
        (json!({"loggedIn":true}), false, true),
        (json!({"loggedIn":null}), false, true),
        (json!({"loggedIn":null,"late":true}), true, true),
        (
            json!({"loggedIn":true,"late":true,"connectionIssue":"codex-start"}),
            false,
            true,
        ),
    ] {
        let memory = known();
        memory.contradict("codex", &link, differs);
        let login = &shown(&memory, true, &view, &silent())["loggedIn"];
        assert_eq!(*login == true, kept, "{link}");
    }
}

#[test]
fn a_late_answer_is_asked_again_soon() {
    let good = answer(json!(true));
    assert_eq!(keep(&good), 60);
    let mut late = good.clone();
    late["late"] = json!(true);
    let mut profile = good.clone();
    profile["profiles"][2]["late"] = json!(true);
    let mut unclear = good;
    unclear["loggedIn"] = Value::Null;
    for row in [late, profile, unclear] {
        assert_eq!(keep(&row), 5);
    }
}

// The screen and the decisions read the same check. Only the screen may see
// what was true before it.
#[test]
fn the_host_decides_as_if_nothing_were_remembered() {
    for login in [true, false] {
        let accounts = accounts::Accounts::default();
        let (view, key) = (view("codex"), ("codex", true));
        let run = json!({"pool":["codex"],"profiles":{"codex":"default"}});
        let ask = |item: &Value| {
            let mut cache = accounts.snapshots.try_lock().unwrap();
            settle(&accounts, &mut cache, key, &view, item, true)
        };
        ask(&answer(json!(login)));
        assert_eq!(unavailable(&accounts).is_empty(), login);
        assert_eq!(codex_traits(&accounts)["hidesSecrets"], true);
        let mut bound = run.clone();
        bind_allowances(&mut bound, &accounts, &json!({}));
        assert_eq!(bound["allowances"]["codex"].is_number(), login);

        assert_eq!(ask(&silent())["loggedIn"], login);
        assert!(unavailable(&accounts).is_empty());
        assert_eq!(
            codex_traits(&accounts),
            json!({"hidesSecrets":null,"ownServers":null})
        );
        let mut bound = run.clone();
        bind_allowances(&mut bound, &accounts, &json!({}));
        assert_eq!(bound["allowances"], json!({}));
    }
}

#[tokio::test]
async fn a_login_or_another_program_ends_what_was_known() {
    let accounts = accounts::Accounts::default();
    let view = json!({});
    for id in ["codex", "claude"] {
        for details in [true, false] {
            let mut cache = accounts.snapshots.lock().await;
            let row = answer(json!(true));
            settle(&accounts, &mut cache, (id, details), &view, &row, true);
        }
    }
    changed(&accounts, "codex").await;
    for (id, kept) in [("codex", false), ("claude", true)] {
        for details in [true, false] {
            let mut row = silent();
            accounts.remembered.complete((id, details), &view, &mut row);
            assert_eq!(row["loggedIn"] == true, kept);
            let cache = accounts.snapshots.lock().await;
            assert_eq!(cache.contains_key(&(id, details)), kept);
        }
    }
}
