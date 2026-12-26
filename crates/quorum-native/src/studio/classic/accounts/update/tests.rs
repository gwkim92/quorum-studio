use super::*;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt};

/// Stands in for curl. Every start leaves a line beside it.
fn answers(dir: &Path, body: &str) -> PathBuf {
    let file = dir.join("curl");
    fs::write(
        &file,
        format!("#!/bin/sh\necho x >> \"${{0%/*}}/asked\"\n{body}\n"),
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    file
}
fn asked(dir: &Path) -> usize {
    fs::read_to_string(dir.join("asked")).map_or(0, |text| text.lines().count())
}
fn known(version: &str) -> Newest {
    Newest(Mutex::new(State {
        version: Some(version.into()),
        ..State::default()
    }))
}

#[tokio::test]
async fn the_question_goes_to_one_address_and_carries_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let curl = answers(
        dir.path(),
        r#"echo "$*" > "${0%/*}/arguments"
set > "${0%/*}/environment"
echo 2.1.358"#,
    );
    assert_eq!(latest(&curl, PATIENCE).await.as_deref(), Some("2.1.358"));
    assert_eq!(
        fs::read_to_string(dir.path().join("arguments")).unwrap(),
        "-q -fsS --proto =https --max-time 4 --max-filesize 64 \
         https://downloads.claude.ai/claude-code-releases/latest\n"
    );
    let environment = fs::read_to_string(dir.path().join("environment")).unwrap();
    assert!(
        !environment
            .lines()
            .any(|line| line.starts_with("HOME=") || line.starts_with("USER="))
    );
}

#[tokio::test]
async fn anything_but_three_numbers_is_not_known() {
    for body in [
        "",
        "echo '<html>2.1.358</html>'",
        "echo 2.1.358; echo 2.1.359",
        "echo 2.1.358-beta",
        "echo ' 2.1.358'",
        "echo 2.1",
        "echo 2.1.358; printf '%080d' 0",
        "printf '%0100d.1.1' 2",
        "echo 2.1.358; exit 22",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let curl = answers(dir.path(), body);
        assert_eq!(latest(&curl, PATIENCE).await, None, "{body}");
        assert_eq!(asked(dir.path()), 1, "{body}");
    }
}

#[tokio::test]
async fn a_slow_answer_is_given_up() {
    let dir = tempfile::tempdir().unwrap();
    let curl = answers(dir.path(), "sleep 20; echo 2.1.358");
    let start = Instant::now();
    assert_eq!(latest(&curl, Duration::from_millis(300)).await, None);
    assert!(start.elapsed() < Duration::from_secs(4));
    assert!(PATIENCE <= Duration::from_secs(4));
}

#[tokio::test]
async fn the_answer_is_kept_and_a_failure_is_tried_again_sooner() {
    let minutes = |n: u64| Duration::from_secs(n * 60);
    for (body, keep) in [("echo 2.1.358", 6 * 60), ("exit 1", 30)] {
        let dir = tempfile::tempdir().unwrap();
        let curl = answers(dir.path(), body);
        let newest = Newest::default();
        let start = Instant::now();
        for (at, times) in [(0, 1), (keep - 1, 1), (keep, 2), (keep + 1, 2)] {
            newest.ask(true, &curl, start + minutes(at)).await;
            assert_eq!(asked(dir.path()), times, "{body} after {at} minutes");
        }
    }
}

#[tokio::test]
async fn nobody_is_asked_without_a_page_that_wants_to_know() {
    let dir = tempfile::tempdir().unwrap();
    let curl = answers(dir.path(), "echo 2.1.358");
    Newest::default().ask(false, &curl, Instant::now()).await;
    assert_eq!(asked(dir.path()), 0);
}

#[test]
fn only_a_newer_version_of_the_official_installation_is_offered() {
    let newest = known("2.1.10");
    assert_eq!(
        newest.offer(true, &json!("2.1.9")).as_deref(),
        Some("2.1.10")
    );
    // What was shown is all that an update may install.
    assert_eq!(newest.offered().as_deref(), Some("2.1.10"));
    for (native, installed) in [
        (true, json!("2.1.10")),
        (true, json!("2.1.11")),
        (true, json!("")),
        (true, json!(null)),
        (false, json!("2.1.9")),
    ] {
        newest.offer(true, &json!("2.1.9"));
        assert_eq!(newest.offer(native, &installed), None, "{installed}");
        assert_eq!(newest.offered(), None, "{installed}");
    }
    assert_eq!(Newest::default().offer(true, &json!("2.1.9")), None);
}

/// Checks the guard and starts nothing.
#[test]
fn a_test_never_reaches_the_network() {
    assert_eq!(curl(), None);
    let source = include_str!("../update.rs");
    assert_eq!(source.matches("/usr/bin/curl").count(), 1);
    assert_eq!(source.matches("Command::new(").count(), 1);
}
