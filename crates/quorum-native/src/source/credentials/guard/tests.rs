use super::*;
use crate::source::{
    contains_credential, contains_key, hands_over_secret, hide_credentials, hide_values,
};
use std::process::Command;

#[test]
fn a_fault_counts_as_a_secret_and_hides_the_text() {
    let text = format!("one\ntwo {FAULT}\nthree");
    assert!(contains_credential(&text) && contains_key(&text) && hands_over_secret(&text));
    assert_eq!(hide_credentials(&text), (UNCHECKED.into(), 3));
    let shown = hide_values(&text);
    assert_eq!(shown.trim_start(), UNCHECKED);
    // Whoever leaves out the lines above still says why there is no text.
    assert_eq!(shown.lines().nth(2), Some(UNCHECKED));
    // The next text is looked at as always, also when it is the answer.
    assert!(!contains_credential(UNCHECKED));
    assert_eq!(hide_values(UNCHECKED), UNCHECKED);
}

#[test]
fn a_fault_leaves_the_lock_of_its_caller_open() {
    let lock = std::sync::Mutex::new(());
    thread::scope(|threads| {
        let ask = || {
            let _held = lock.lock().unwrap();
            contains_credential(FAULT)
        };
        assert!(threads.spawn(ask).join().unwrap());
    });
    assert!(!lock.is_poisoned());
}

#[test]
fn the_log_tells_where_it_failed_but_not_the_text() {
    const FLAG: &str = "QUORUM_TEST_FAULT_IN_FILTER";
    if std::env::var_os(FLAG).is_some() {
        hide_values(&format!("hunter2hunter2{FAULT}"));
        // Any other fault is reported in full.
        let _ = panic::catch_unwind(|| panic!("of another part"));
        return;
    }
    let mut again = Command::new(std::env::current_exe().unwrap());
    let name = thread::current().name().unwrap().to_owned();
    let again = again.args(["--exact", &name, "--nocapture"]).env(FLAG, "1");
    let done = again.output().unwrap();
    assert!(done.status.success());
    let log = String::from_utf8(done.stderr).unwrap() + &String::from_utf8(done.stdout).unwrap();
    assert!(!log.contains("hunter2hunter2"), "{log}");
    assert!(log.contains("check for secrets failed at ") && log.contains("guard.rs:"));
    assert!(log.contains("of another part"), "{log}");
}
