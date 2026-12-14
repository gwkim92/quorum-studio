//! Pick a single renderer before serving the first request. Only bytes
//! matching a trusted SHA-256 can execute in the authenticated app origin.
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    env,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::LazyLock,
};

const DEFAULT_PIN: &str = env!("QUORUM_MARKDOWN_PIN");
const NPM_FILE: &str = "node_modules/markdown-it/dist/browser/markdown-it.esm.min.mjs";
const BUNDLED: &str = include_str!(concat!(env!("OUT_DIR"), "/markdown-it.mjs"));
const BASE: &str = env!("QUORUM_ASSET_VERSION");
const MODULE_LIMIT: u64 = 2 * 1024 * 1024;
struct Assets {
    script: Option<Cow<'static, str>>,
    version: String,
    index: String,
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn checked(path: &Path, pin: &str) -> Option<String> {
    if !path.is_absolute() || path.canonicalize().ok().as_deref() != Some(path) {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.mode() & 0o022 != 0 || meta.len() > MODULE_LIMIT
    {
        return None;
    }
    let text = quorum_files::read_bounded(path, MODULE_LIMIT).ok()?;
    (text.starts_with("/*! markdown-it ")
        && text.contains(" as default")
        && digest(text.as_bytes()) == pin)
        .then_some(text)
}

fn select(paths: &[PathBuf], pin: &str, bundled: &'static str) -> Assets {
    let script = paths
        .iter()
        .find_map(|p| checked(p, pin))
        .map(Cow::Owned)
        .or_else(|| (!bundled.is_empty()).then_some(Cow::Borrowed(bundled)));
    let fingerprint = script
        .as_deref()
        .map(|s| digest(s.as_bytes()))
        .unwrap_or_else(|| "plain-text".into());
    // Keep Node's API version for the pinned renderer. An opted-in
    // replacement or plain-text fallback needs its own cache identity.
    let version = if fingerprint == DEFAULT_PIN {
        BASE.to_owned()
    } else {
        digest(format!("{BASE}\nmarkdown-it\n{fingerprint}").as_bytes())[..12].to_owned()
    };
    let index = include_str!(concat!(env!("OUT_DIR"), "/classic.html"))
        .replace(&format!("?v={BASE}"), &format!("?v={version}"));
    Assets {
        script,
        version,
        index,
    }
}

fn discover() -> Assets {
    if let Some(file) = env::var_os("QUORUM_MARKDOWN_IT_PATH") {
        // A replacement digest applies only to the named path. In
        // particular it must never authorize an ambient project dependency.
        let pin = env::var("QUORUM_MARKDOWN_IT_SHA256").unwrap_or_else(|_| DEFAULT_PIN.into());
        return select(&[file.into()], &pin, BUNDLED);
    }
    let mut paths = vec![];
    if let Ok(exe) = env::current_exe() {
        if let Some(bin) = exe.parent() {
            paths.push(bin.join(NPM_FILE));
            if let Some(parent) = bin.parent() {
                if bin.ends_with("MacOS") {
                    paths.push(parent.join("Resources/markdown-it.esm.min.mjs"));
                    paths.push(parent.join("Resources").join(NPM_FILE));
                }
                if parent.ends_with("target") {
                    if let Some(root) = parent.parent() {
                        paths.push(root.join(NPM_FILE));
                    }
                }
            }
        }
    }
    if let Ok(dir) = env::current_dir() {
        paths.push(dir.join(NPM_FILE));
    }
    select(&paths, DEFAULT_PIN, BUNDLED)
}

static ASSETS: LazyLock<Assets> = LazyLock::new(discover);
pub(super) fn initialize() {
    LazyLock::force(&ASSETS);
}
pub(super) fn version() -> &'static str {
    &ASSETS.version
}
pub(super) fn index() -> &'static str {
    &ASSETS.index
}
pub(super) fn library() -> Option<&'static str> {
    ASSETS.script.as_deref()
}
pub(super) fn renderer() -> &'static str {
    if library().is_some() {
        include_str!("../../../../public/markdown.js")
    } else {
        include_str!("../plain-text.js")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn renderer_is_pinned_no_follow_and_frozen_until_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let module = root.join("markdown.mjs");
        let code = "/*! markdown-it fixture */ export { render as default };";
        fs::write(&module, code).unwrap();
        fs::set_permissions(&module, fs::Permissions::from_mode(0o600)).unwrap();
        let pin = digest(code.as_bytes());
        let active = select(std::slice::from_ref(&module), &pin, "");
        assert_eq!(active.script.as_deref(), Some(code));
        assert_ne!(active.version, BASE);
        assert!(
            active
                .index
                .contains(&format!("/app.js?v={}", active.version))
        );
        assert!(
            active
                .index
                .contains(&format!("/styles.css?v={}", active.version))
        );
        assert!(checked(&module, DEFAULT_PIN).is_none());
        let link = root.join("linked");
        symlink(&module, &link).unwrap();
        assert!(checked(&link, &pin).is_none());
        fs::set_permissions(&module, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(checked(&module, &pin).is_none());
        fs::write(&module, "changed").unwrap();
        assert_eq!(active.script.as_deref(), Some(code));
        let fallback = select(&[module], &pin, "");
        assert!(fallback.script.is_none());
        assert_ne!(fallback.version, active.version);
    }
}
