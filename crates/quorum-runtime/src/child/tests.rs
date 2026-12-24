use super::*;
use nix::unistd::{getpgid, getpgrp};
use std::os::unix::process::ExitStatusExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

const TEST_LIMIT: Duration = Duration::from_secs(5);

fn shell(script: &str) -> AgentChild {
    spawn(
        Path::new("/bin/sh"),
        &[
            "-c".into(),
            script.into(),
            "fixture".into(),
            "$HOME *".into(),
        ],
        Path::new("/"),
    )
    .unwrap()
}

async fn ready(child: &mut AgentChild) {
    let mut bytes = [0; 5];
    timeout(TEST_LIMIT, child.stdout.read_exact(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&bytes, b"ready");
}

async fn assert_eof(mut stdout: ChildStdout) {
    let mut bytes = Vec::new();
    timeout(TEST_LIMIT, stdout.read_to_end(&mut bytes))
        .await
        .expect("a descendant still owns the pipe")
        .unwrap();
    assert!(bytes.is_empty());
}

#[tokio::test]
async fn arguments_and_pipes_are_preserved_in_a_private_group() {
    let mut child =
        shell(r#"printf ready; read -r line; printf '%s' "$1"; printf '%s' "$line" >&2; exit 17"#);
    ready(&mut child).await;
    let group = child.guard.group.unwrap();
    assert_ne!(group, getpgrp());
    assert_eq!(getpgid(Some(group)).unwrap(), group);
    child.stdin.write_all(b"hello\n").await.unwrap();
    let status = timeout(TEST_LIMIT, child.guard.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.code(), Some(17));
    assert!(child.guard.group.is_none());
    assert_eq!(child.guard.stop().await.unwrap(), status);
    let mut out = String::new();
    let mut err = String::new();
    child.stdout.read_to_string(&mut out).await.unwrap();
    child.stderr.read_to_string(&mut err).await.unwrap();
    assert_eq!(out, "$HOME *");
    assert_eq!(err, "hello");
}

#[tokio::test]
async fn ordinary_stop_allows_the_cli_to_flush_before_exit() {
    let mut child = shell("trap 'echo flushed >&2; exit 23' TERM; printf ready; read -r line");
    ready(&mut child).await;
    let status = timeout(TEST_LIMIT, child.guard.stop())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.code(), Some(23));
    let mut err = String::new();
    child.stderr.read_to_string(&mut err).await.unwrap();
    assert_eq!(err, "flushed\n");
    assert!(child.guard.group.is_none());
}

#[tokio::test]
async fn wait_and_stop_can_be_cancelled_without_restarting_the_grace_period() {
    let mut child = shell("trap '' TERM; printf ready; exec /bin/sleep 20");
    ready(&mut child).await;
    let short = Duration::from_millis(20);
    assert!(timeout(short, child.guard.wait()).await.is_err());
    assert!(timeout(short, child.guard.stop()).await.is_err());
    let deadline = child.guard.kill_at.unwrap();
    let status = timeout(TEST_LIMIT, child.guard.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child.guard.kill_at, Some(deadline));
    assert!(Instant::now() >= deadline);
    assert_eq!(status.signal(), Some(Signal::SIGKILL as i32));
    assert_eof(child.stdout).await;
}

#[tokio::test]
async fn early_exit_cleans_up_a_stubborn_descendant_holding_stdout() {
    let mut child = shell("(trap '' TERM; printf ready; exec /bin/sleep 20) & exit 7");
    ready(&mut child).await;
    let status = timeout(TEST_LIMIT, child.guard.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.code(), Some(7));
    assert_eof(child.stdout).await;
}

// A helper that has exited stays in the group until its own parent collects it.
// The test process is that parent here, so the moment is under its control.
fn dead_helper(group: Pid) -> std::process::Child {
    use std::os::unix::process::CommandExt;
    let mut helper = std::process::Command::new("/usr/bin/true")
        .process_group(group.as_raw())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // End of file on its only pipe: the helper has left user space.
    std::io::Read::read_to_end(&mut helper.stdout.take().unwrap(), &mut Vec::new()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    helper
}

#[tokio::test]
async fn dead_helpers_never_hide_the_status_of_a_finished_command() {
    for collected in [true, false] {
        let mut child = shell("printf ready; read -r line; exit 7");
        ready(&mut child).await;
        let mut helper = dead_helper(child.guard.group.unwrap());
        child.stdin.write_all(b"done\n").await.unwrap();
        assert_eq!(child.guard.leader().await.unwrap().code(), Some(7));
        let started = Instant::now();
        let collector = collected.then(|| {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                helper.wait().unwrap();
            })
        });
        let status = timeout(TEST_LIMIT, child.guard.stop())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status.code(), Some(7));
        assert!(child.guard.group.is_none());
        assert_eq!(started.elapsed() < TERM_GRACE, collected);
        if let Some(collector) = collector {
            collector.join().unwrap();
        }
    }
}

#[tokio::test]
async fn a_group_that_died_before_the_stop_reports_the_real_status() {
    let mut child = shell("printf ready; read -r line; exit 7");
    ready(&mut child).await;
    let mut helper = dead_helper(child.guard.group.unwrap());
    child.stdin.write_all(b"done\n").await.unwrap();
    // Nothing has waited for the leader yet, so every member of the group is a zombie.
    std::thread::sleep(Duration::from_millis(200));
    let status = timeout(TEST_LIMIT, child.guard.stop())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.code(), Some(7));
    helper.wait().unwrap();
}

#[tokio::test]
async fn dropping_guard_releases_pipes_without_affecting_other_groups() {
    let mut a = shell("trap '' TERM; printf ready; exec /bin/sleep 20");
    let mut b = shell("printf ready; read -r line; exit 9");
    ready(&mut a).await;
    ready(&mut b).await;
    drop(a.guard);
    assert_eof(a.stdout).await;
    b.stdin.write_all(b"still alive\n").await.unwrap();
    assert_eq!(b.guard.wait().await.unwrap().code(), Some(9));
}

#[tokio::test]
async fn reaper_terminates_active_groups_on_eof_and_skips_untracked_or_forbidden() {
    let mut a = shell("trap '' TERM; printf ready; exec /bin/sleep 20");
    let mut b = shell("printf ready; read -r line; exit 0");
    let mut c = shell("printf ready; read -r line; exit 5");
    ready(&mut a).await;
    ready(&mut b).await;
    ready(&mut c).await;

    let pgid_a = a.guard.group.unwrap().as_raw();
    let pgid_b = b.guard.group.unwrap().as_raw();
    let pgid_c = c.guard.group.unwrap().as_raw();
    let feed = format!("+{pgid_a}\n+{pgid_b}\n-{pgid_b}\n+{pgid_c}\n");
    tokio::task::spawn_blocking(move || {
        reaper::run_reader(std::io::Cursor::new(feed.into_bytes()), &[pgid_c]).unwrap();
    })
    .await
    .unwrap();

    let status_a = timeout(TEST_LIMIT, a.guard.leader())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status_a.signal(), Some(Signal::SIGKILL as i32));
    assert_eof(a.stdout).await;

    b.stdin.write_all(b"done\n").await.unwrap();
    assert_eq!(
        timeout(TEST_LIMIT, b.guard.wait())
            .await
            .unwrap()
            .unwrap()
            .code(),
        Some(0)
    );
    c.stdin.write_all(b"done\n").await.unwrap();
    assert_eq!(
        timeout(TEST_LIMIT, c.guard.wait())
            .await
            .unwrap()
            .unwrap()
            .code(),
        Some(5)
    );
}

#[test]
fn reaper_keeps_watching_a_group_until_it_is_gone() {
    use std::os::unix::process::CommandExt;
    let mut leader = std::process::Command::new("/usr/bin/true")
        .process_group(0)
        .spawn()
        .unwrap();
    let group = leader.id() as i32;
    std::thread::sleep(Duration::from_millis(200));
    // Dead but not collected: the group still exists and could not be signalled.
    assert!(reaper::remains(group, None));
    leader.wait().unwrap();
    assert!(!reaper::remains(group, None));
}
