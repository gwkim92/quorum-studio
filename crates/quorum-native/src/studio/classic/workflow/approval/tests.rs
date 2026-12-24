use super::{lab::Lab, *};

fn call(command: &str) -> Value {
    json!({"command":command,"checkId":"r1","timeoutMs":60000})
}

fn may(lab: &Lab, index: usize, call: &Value) -> bool {
    lab.look(|s| match command_grant(s, "r", index, &s.project, call) {
        Ok((scope, _)) => scope == CommandScope::ReadOnlyVerify,
        Err(_) => false,
    })
}

fn click_once(lab: &Lab, checks: &[&str]) {
    lab.with(|s| once(s.active.get_mut("r").unwrap(), &json!(checks)));
}

/// The settings of the room, as the page saves them.
fn permit(lab: &Lab, access: Value) {
    lab.edit(|room, project| {
        let mut grant = json!({"roomId":"r","workspace":project,"allowTestShell":false,
            "fullAccess":false,"computerUse":false});
        for (key, value) in access.as_object().unwrap() {
            grant[key] = value.clone();
        }
        room["nativeClassicAccess"] = grant;
    });
}

#[test]
fn a_card_for_this_run_covers_the_checks_that_it_showed_and_nothing_else() {
    let lab = Lab::reviewing();
    let stored = lab.room();
    assert!(!may(&lab, 1, &call("npm test")));
    click_once(&lab, &["npm test"]);
    assert!(may(&lab, 1, &call("npm test")));
    assert_eq!(lab.room(), stored, "only the running turn knows about it");
    for other in [
        "npm run test",
        "npm test -- --watch",
        "npm run build",
        "git status --short",
        "git diff --stat",
        " npm test",
        "",
    ] {
        assert!(!may(&lab, 1, &call(other)), "{other}");
    }
    for (key, value) in [
        ("cwd", json!("/elsewhere")),
        ("testDatabase", json!({"engine":"postgres"})),
        ("anything", json!(true)),
    ] {
        let mut around = call("npm test");
        around[key] = value;
        assert!(!may(&lab, 1, &around), "{key}");
    }
    assert!(!may(&lab, 1, &json!(["npm test"])));
    assert!(
        !may(&lab, 0, &call("npm test")),
        "not for the finished edit"
    );
    lab.look(|s| {
        let step = &stored["nativeRun"]["steps"][1];
        assert!(!review_shell_access(&stored, step, &s.project));
        assert!(!rooms::access(&stored, &s.project, "allowTestShell"));
    });
}

#[test]
fn a_card_for_this_run_ends_with_the_run() {
    let ended = |change: fn(&mut Studio)| {
        let lab = Lab::reviewing();
        click_once(&lab, &["npm test"]);
        assert!(may(&lab, 1, &call("npm test")));
        lab.with(change);
        !may(&lab, 1, &call("npm test"))
    };
    assert!(ended(|s| {
        s.active["r"].stop.send_replace(true);
    }));
    assert!(ended(|s| {
        s.active.remove("r");
    }));
    assert!(ended(|s| {
        s.data["rooms"][0]["nativeRun"]["status"] = json!("done");
    }));
    assert!(ended(|s| {
        s.data["rooms"][0]["workspace"] = json!("/another");
    }));
    assert!(ended(|s| forget(s, "r")));
}

#[tokio::test]
async fn a_retry_needs_its_own_permission() {
    let lab = Lab::with_finding();
    lab.start("review");
    click_once(&lab, &["npm test"]);
    lab.with(|s| {
        s.active.remove("r");
        let run = &mut s.data["rooms"][0]["nativeRun"];
        run["status"] = json!("failed");
        run["error"] = json!("REVIEW_BLOCKED");
        run["steps"][1]["status"] = json!("failed");
    });
    lab.act(json!({"runId":"first","action":"retry_review"}))
        .unwrap();
    lab.start("review");
    assert_ne!(lab.run()["id"], "first");
    assert!(!may(&lab, 1, &call("npm test")));
}

#[test]
fn a_permission_that_the_room_keeps_reaches_this_run_until_it_is_switched_off() {
    for key in ["allowTestShell", "fullAccess"] {
        let lab = Lab::reviewing();
        click_once(&lab, &["npm run build"]);
        permit(&lab, json!({key:true}));
        assert!(!may(&lab, 1, &call("npm test")), "only a click gives it");
        lab.edit(|room, project| keep(room, project).unwrap());
        assert!(may(&lab, 1, &call("npm test")), "{key}");
        assert!(may(&lab, 1, &call("git status --short")));
        let access = lab.run()["nativeAccess"].clone();
        assert_eq!(access["allowTestShell"], true);
        assert_eq!(access["fullAccess"], false, "that is for the next runs");
        permit(&lab, json!({}));
        assert!(!may(&lab, 1, &call("npm test")), "{key} was switched off");
    }
    let lab = Lab::reviewing();
    permit(&lab, json!({"computerUse":true}));
    lab.edit(|room, project| {
        assert_eq!(keep(room, project), Err("PERMISSION_REQUIRED"));
        assert_eq!(room["nativeRun"]["id"], "first");
    });
}

#[test]
fn what_was_switched_off_is_no_longer_part_of_the_run() {
    let lab = Lab::reviewing();
    permit(&lab, json!({"allowTestShell":true}));
    lab.edit(|room, project| {
        keep(room, project).unwrap();
        lower(room, project);
    });
    assert_eq!(lab.run()["nativeAccess"]["allowTestShell"], true);
    permit(&lab, json!({}));
    lab.edit(lower);
    assert!(lab.run()["nativeAccess"].is_null());
    // Switching it on again is for the next runs.
    permit(&lab, json!({"allowTestShell":true}));
    assert!(!may(&lab, 1, &call("npm test")));
}

#[test]
fn a_review_is_not_asked_again_for_a_check_that_the_card_did_not_allow() {
    let asked = |lab: &Lab, command: &str, cwd: &str| {
        let owed = json!({"check":"r1","command":command,"cwd":cwd});
        let detail = json!({"issue":"recheck","pending":[owed]});
        lab.look(|s| {
            let outcome = ReviewOutcome::Correct(detail);
            let outcome = within_reach(s, "r", 1, &s.project, outcome);
            matches!(outcome, ReviewOutcome::Correct(_))
        })
    };
    let lab = Lab::reviewing();
    click_once(&lab, &["npm test"]);
    assert!(asked(&lab, "npm test", ""));
    assert!(!asked(&lab, "npm test", "/linked"));
    assert!(!asked(&lab, "npm run build", ""));
    permit(&lab, json!({"allowTestShell":true}));
    lab.edit(|room, project| keep(room, project).unwrap());
    assert!(asked(&lab, "npm run build", ""));
}

#[tokio::test]
async fn a_card_names_the_check_of_the_agent_and_the_one_of_the_project() {
    let offered = |files: &[(&str, &str)], named: Option<&str>, configured: &str| {
        let lab = Lab::new();
        lab.edit(|room, project| {
            for (name, text) in files {
                std::fs::write(project.join(name), text).unwrap();
            }
            room["verifyCommand"] = json!(configured);
            room["nativeClassicVerify"] = json!(configured);
        });
        let named = named.map(str::to_owned);
        async move {
            let (shared, project) = (lab.shared(), lab.look(|s| s.project()));
            offer(&shared, "r", &project, named.as_deref())
                .await
                .unwrap()
        }
    };
    let node = ("package.json", r#"{"scripts":{"test":"node --test"}}"#);
    let pnpm = (
        "package.json",
        r#"{"packageManager":"pnpm@9.1.0","scripts":{"test":"vitest"}}"#,
    );
    let one = Some("node --test test/cart.test.js");
    assert_eq!(offered(&[node], None, "").await, ["npm test"]);
    assert_eq!(offered(&[pnpm], None, "").await, ["pnpm test"]);
    assert_eq!(
        offered(&[node, ("yarn.lock", "")], None, "").await,
        ["yarn test"]
    );
    assert_eq!(
        offered(&[("Cargo.toml", "[package]\n")], None, "").await,
        ["cargo test"]
    );
    assert_eq!(
        offered(&[("Makefile", "test:\n\ttrue\n")], None, "").await,
        ["make test"]
    );
    assert_eq!(
        offered(&[node], one, "").await,
        ["node --test test/cart.test.js", "npm test"]
    );
    assert_eq!(offered(&[node], Some("npm test"), "").await, ["npm test"]);
    // The check that the user set comes before what the files declare.
    assert_eq!(
        offered(&[node], None, "npm run check").await,
        ["npm run check"]
    );
    // What the host does not know as a check is nothing the card can promise.
    for other in ["npm install", "git status", "npm test && rm -rf /", "ls"] {
        assert_eq!(offered(&[], Some(other), "").await, [""; 0], "{other}");
    }
}

#[test]
fn the_tool_of_such_a_review_offers_the_approved_checks_only() {
    let checks = ["npm test".to_owned()];
    let mut tools = crate::terminal::agent_tools();
    let tool = tools
        .iter_mut()
        .find(|tool| tool["name"] == "quorum_run_command")
        .unwrap();
    narrow(tool, &checks);
    let fields = tool["inputSchema"]["properties"].as_object().unwrap();
    assert!(fields.keys().all(|name| FIELDS.contains(&name.as_str())));
    assert_eq!(fields["command"]["enum"], json!(["npm test"]));
    assert!(guidance(&checks).contains("npm test"));
}
