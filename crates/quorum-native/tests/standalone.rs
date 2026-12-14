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
