// Optional, fixed macOS companion. This is never compiled from MCP input.
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf, process::Command};

pub fn build() {
    const SOURCE: &str = "src/studio/classic/integrations/computer/QuorumComputer.swift";
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rustc-check-cfg=cfg(quorum_computer_helper)");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos")
        || env::var("HOST") != env::var("TARGET")
    {
        return;
    }
    let target = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("quorum-computer");
    let status = Command::new("/usr/bin/swiftc")
        .args(["-swift-version", "5", "-O", SOURCE, "-o"])
        .arg(&target)
        .args(super::swift_target().into_iter().flatten())
        .status();
    if !status.is_ok_and(|s| s.success()) {
        println!("cargo:warning=Optional Mac computer tools unavailable (Swift compiler)");
        return;
    }
    let bytes = fs::read(target).expect("read compiled Mac helper");
    println!(
        "cargo:rustc-env=QUORUM_COMPUTER_SHA256={:x}",
        Sha256::digest(bytes)
    );
    println!("cargo:rustc-cfg=quorum_computer_helper");
}
