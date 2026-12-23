use super::*;
use std::{fs, os::unix::fs::symlink};

fn project() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[tokio::test]
async fn git_checks_real_commit_and_non_git_folders_remain_editable() {
    let dir = project();
    let root = dir.path().canonicalize().unwrap();
    let report = inspect(&root).await.unwrap();
    assert!(!report.blocked());
    assert_eq!(report.missing(), vec!["Git HEAD"]);
    fs::create_dir(root.join(".quorum")).unwrap();
    fs::write(
        root.join(".quorum/preflight.json"),
        r#"{"requireGitHead":true}"#,
    )
    .unwrap();
    let git = |args: &[&str]| {
        let result = std::process::Command::new("git")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=test",
                "-c",
                "user.email=t@example.invalid",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(result.status.success());
    };
    git(&["init", "-q"]);
    assert!(inspect(&root).await.unwrap().blocked());
    git(&["commit", "-q", "--allow-empty", "-m", "base"]);
    assert!(!inspect(&root).await.unwrap().blocked());
}

#[tokio::test]
async fn nested_build_scene_needs_file_matching_guid_and_meta_only_when_declared() {
    let dir = project();
    let root = dir.path().canonicalize().unwrap();
    let p = root.join("modules/sample/client/editor");
    fs::create_dir_all(p.join("ProjectSettings")).unwrap();
    fs::create_dir_all(p.join("Assets")).unwrap();
    fs::write(p.join("ProjectSettings/EditorBuildSettings.asset"),
        "EditorBuildSettings:\n  m_Scenes:\n  - enabled: 0\n    path: Assets/Skip.unity\n    guid: abc\n  - enabled: 1\n    path: Assets/Test.unity\n    guid: 12341234123412341234123412341234\n  m_configObjects: {}\n").unwrap();
    let first = inspect(&root).await.unwrap();
    assert!(!first.blocked());
    assert!(
        first.checks[0]["detail"]
            .as_str()
            .unwrap()
            .contains("Test.unity.meta")
    );
    fs::create_dir(root.join(".quorum")).unwrap();
    fs::write(
        root.join(".quorum/preflight.json"),
        r#"{"unityProjects":["modules/sample/client/editor"]}"#,
    )
    .unwrap();
    fs::write(p.join("Assets/Test.unity"), "scene").unwrap();
    fs::write(p.join("Assets/Test.unity.meta"), "guid: wrong").unwrap();
    assert!(inspect(&root).await.unwrap().blocked());
    fs::write(
        p.join("Assets/Test.unity.meta"),
        "fileFormatVersion: 2\nguid: 12341234123412341234123412341234",
    )
    .unwrap();
    let done = inspect(&root).await.unwrap();
    assert!(!done.blocked());
    assert_eq!(done.checks[0]["status"], "pass");
}

#[tokio::test]
async fn input_checks_are_bounded_and_never_follow_links() {
    let dir = project();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join(".quorum")).unwrap();
    let contract = root.join(".quorum/preflight.json");
    fs::write(root.join("spec"), "ready").unwrap();
    symlink(root.join("spec"), root.join("alias")).unwrap();
    fs::write(
        &contract,
        r#"{"requiredFiles":["alias"],"buildPaths":["src"]}"#,
    )
    .unwrap();
    let first = inspect(&root).await.unwrap();
    assert!(first.blocked());
    assert_eq!(first.missing()[..2], ["alias", "src"]);
    for bad in [
        r#"{"requiredFiles":["../spec"]}"#,
        r#"{"requiredTools":["/bin/ls"]}"#,
        r#"{"unknown":true}"#,
    ] {
        fs::write(&contract, bad).unwrap();
        let invalid = inspect(&root).await.unwrap();
        assert!(invalid.blocked());
        assert_eq!(invalid.checks[0]["kind"], "manifest");
    }
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        &contract,
        r#"{"requiredFiles":["spec"],"buildPaths":["src"]}"#,
    )
    .unwrap();
    let last = inspect(&root).await.unwrap();
    assert!(!last.blocked());
    assert_ne!(first.contract, last.contract);
}

#[test]
fn native_host_grant_is_not_a_legacy_switch_and_cannot_travel() {
    let root = Path::new("/example");
    let mut r = json!({"id":"one","workspace":root,"fullAccess":true});
    assert!(!rooms::host_access(&r, root));
    r["nativeClassicHostGrant"] = json!({"id":uuid(),"roomId":"one","workspace":root});
    assert!(rooms::host_access(&r, root));
    assert!(!rooms::host_access(&r, Path::new("/elsewhere")));
    r["id"] = json!("other");
    assert!(!rooms::host_access(&r, root));
}

#[test]
fn every_agent_says_whether_it_can_open_secret_files() {
    let row = |agent: &str, access: &str, hides, room: &Value, full_by_hand| {
        let mut row = json!({"id":agent,"access":access,"detail":"처음."});
        describe_reach(&mut row, room, hides, full_by_hand);
        row
    };
    let room = json!({});
    for (agent, access, hides, state) in [
        ("codex", "workspace", Some(true), json!("hidden")),
        ("codex", "readOnly", Some(true), json!("hidden")),
        ("codex", "workspace", Some(false), json!("visible")),
        ("codex", "workspace", None, json!("unknown")),
        ("codex", "host", Some(true), json!("visible")),
        ("claude", "workspace", None, json!("hidden")),
        ("claude", "host", None, json!("visible")),
        ("anti", "workspace", Some(true), json!("unsupported")),
        ("codex", "unavailable", Some(true), Value::Null),
    ] {
        let shown = row(agent, access, hides, &room, false);
        assert_eq!(shown["secretFiles"], state, "{agent} {access} {hides:?}");
        assert_eq!(
            shown["webSearch"].is_null(),
            agent != "codex" || state.is_null()
        );
    }
    let by_hand = row("codex", "workspace", Some(true), &room, true);
    assert!(by_hand["detail"].as_str().unwrap().contains("예외"));
    let off = row(
        "codex",
        "workspace",
        None,
        &json!({"webSearch":false}),
        false,
    );
    assert_eq!(off["webSearch"], false);
}
