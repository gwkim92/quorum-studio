// Keep cache invalidation compatible with lib/http-assets.js without a
// Node runtime. Build inputs are relative to the root, including their names.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
fn hash_dir(root: &Path, dir: &Path, hash: &mut Sha256) {
    let mut children: Vec<_> = fs::read_dir(dir)
        .expect("public directory")
        .map(|e| e.expect("asset"))
        .collect();
    children.sort_by_key(|item| item.file_name());
    for item in children {
        let kind = item.file_type().expect("asset type");
        let path = item.path();
        if kind.is_dir() {
            hash_dir(root, &path, hash)
        } else if kind.is_file() {
            hash.update(
                path.strip_prefix(root)
                    .expect("asset path")
                    .as_os_str()
                    .as_encoded_bytes(),
            );
            hash.update(b"\n");
            hash.update(fs::read(&path).expect("asset content"));
        }
    }
}
#[path = "src/studio/classic/integrations/computer/build.rs"]
mod computer;

// Without a target swiftc derives the version from the kernel. After an update
// of macOS an older Xcode names a release that does not exist yet. Build for
// the lower of this system and the SDK, so the same tools give the same helper.
fn swift_target() -> Option<[String; 2]> {
    let major = |program: &str, args: &[&str]| -> Option<u32> {
        let out = std::process::Command::new(program)
            .args(args)
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        text.split('.').next()?.trim().parse().ok()
    };
    let system = major("/usr/bin/sw_vers", &["-productVersion"])?;
    let sdk = major("/usr/bin/xcrun", &["--sdk", "macosx", "--show-sdk-version"])?;
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").ok()?.as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => return None,
    };
    let version = system.min(sdk);
    Some(["-target".into(), format!("{arch}-apple-macosx{version}.0")])
}

// Keep PDFKit out of the server process. Embed the signed executable in
// the native binary so the single-file installer needs no companion files.
fn build_pdf_helper() {
    const SOURCE: &str = "src/document/pdf/QuorumPDF.swift";
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rustc-check-cfg=cfg(quorum_pdf_helper)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos")
        || std::env::var("HOST") != std::env::var("TARGET")
    {
        return;
    }
    let out = std::env::var_os("OUT_DIR").expect("OUT_DIR");
    let status = std::process::Command::new("/usr/bin/swiftc")
        .args([
            "-swift-version",
            "5",
            "-O",
            "-Xlinker",
            "-adhoc_codesign",
            SOURCE,
            "-o",
        ])
        .arg(Path::new(&out).join("quorum-pdf"))
        .args(swift_target().into_iter().flatten())
        .status();
    if status.is_ok_and(|s| s.success()) {
        println!("cargo:rustc-cfg=quorum_pdf_helper");
    } else {
        println!("cargo:warning=Optional PDFKit reader unavailable (Swift compiler)");
    }
}

fn main() {
    computer::build();
    build_pdf_helper();
    let root = Path::new("../..");
    println!("cargo:rerun-if-changed=../../package.json");
    println!("cargo:rerun-if-changed=../../public");
    let mut hash = Sha256::new();
    hash.update(fs::read(root.join("package.json")).expect("package.json"));
    hash_dir(root, &root.join("public"), &mut hash);
    let version = format!("{:x}", hash.finalize());
    println!("cargo:rustc-env=QUORUM_ASSET_VERSION={}", &version[..12]);
    let html = fs::read_to_string(root.join("public/index.html"))
        .expect("classic HTML")
        .replace(
            "href=\"/styles.css\"",
            &format!("href=\"/styles.css?v={}\"", &version[..12]),
        )
        .replace(
            "src=\"/app.js\"",
            &format!("src=\"/app.js?v={}\"", &version[..12]),
        );
    fs::write(
        Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("classic.html"),
        html,
    )
    .expect("classic HTML");
    let markdown = "../../node_modules/markdown-it/dist/browser/markdown-it.esm.min.mjs";
    println!("cargo:rerun-if-changed={markdown}");
    // Browser code runs in the authenticated origin. Pin the package-lock
    // version's ESM bytes, even for a build that lacks node_modules.
    let pin = "d5432491790141da046b1197353705db03264f40b5727f3b4b591f5aba193e30";
    println!("cargo:rustc-env=QUORUM_MARKDOWN_PIN={pin}");
    let script = fs::symlink_metadata(markdown)
        .ok()
        .filter(|s| s.is_file() && s.len() <= 2 * 1024 * 1024)
        .and_then(|_| fs::read(markdown).ok())
        .filter(|bytes| format!("{:x}", Sha256::digest(bytes)) == pin)
        .unwrap_or_default();
    fs::write(
        Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("markdown-it.mjs"),
        script,
    )
    .expect("verified Markdown fallback");
}
