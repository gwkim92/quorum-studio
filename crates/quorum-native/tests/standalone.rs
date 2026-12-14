//! Exercise the installed artifact without Node, Cargo, app resources or a shell.
use sha2::{Digest, Sha256};
use std::{fs, process::Command};

#[test]
fn isolated_binary_roundtrips_v1_without_a_runtime() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let binary = dir.join("quorum-native");
    fs::copy(env!("CARGO_BIN_EXE_quorum-native"), &binary).unwrap();
    let run = |args: &[&str]| {
        Command::new(&binary)
            .current_dir(dir)
            .env_clear()
            .env("PATH", dir)
            .env("HOME", dir)
            .args(args)
            .output()
            .unwrap()
    };
    let data = r#"{"version":1,"rooms":[{"id":"a","name":"세션","messages":[{"text":"비공개"}],"tasks":[]}]}"#;
    let checksum = format!("{:x}", Sha256::digest(data));
    let snapshot = format!(r#"{},"checksum":"{}"}}"#, &data[..data.len() - 1], checksum);
    fs::write(dir.join("rooms.json"), &snapshot).unwrap();
    for args in [
        &["check", "rooms.json"][..],
        &["backup", "rooms.json", "backup.json"],
        &["restore", "backup.json", "copy"],
        &["check", "copy/rooms.json"],
    ] {
        let output = run(args);
        assert!(output.status.success());
        assert_eq!(output.stdout, b"{\"rooms\":1,\"ok\":true}\n");
        assert!(output.stderr.is_empty());
    }
    assert_eq!(
        fs::read_to_string(dir.join("copy/rooms.json")).unwrap(),
        snapshot
    );
    assert!(!run(&["restore", "backup.json", "."]).status.success());
    assert_eq!(
        fs::read_to_string(dir.join("rooms.json")).unwrap(),
        snapshot
    );
}

#[test]
fn watch_children_subcommand_reaps_orphan_group_on_stdin_eof() {
    use std::io::{Read, Write};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Stdio;

    struct KillOnDrop(Option<std::process::Child>);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let mut victim_guard = KillOnDrop(Some(
        Command::new("/bin/sh")
            .args(["-c", r#"trap "" TERM; printf ready; exec /bin/sleep 30"#])
            .current_dir("/")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    ));
    let victim = victim_guard.0.as_mut().unwrap();
    let pgid = victim.id();
    let mut ready = [0u8; 5];
    victim
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut ready)
        .unwrap();
    assert_eq!(&ready, b"ready");

    let mut reaper = Command::new(env!("CARGO_BIN_EXE_quorum-native"))
        .arg("watch-children")
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut stdin = reaper.stdin.take().unwrap();
        writeln!(stdin, "+{pgid}").unwrap();
        stdin.flush().unwrap();
    }

    let reaper_status = reaper.wait().unwrap();
    assert!(reaper_status.success());

    let victim_status = victim_guard.0.take().unwrap().wait().unwrap();
    assert!(victim_status.signal().is_some());
}
