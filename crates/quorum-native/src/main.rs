//! Standalone entry point. No discovery of installed Quorum data or services.
#![forbid(unsafe_code)]
mod accounts;
mod agent;
mod awake;
mod browser;
mod coordinator;
mod custom;
#[cfg(target_os = "macos")]
mod desktop;
mod document;
mod errors;
mod file_rule;
mod git_call;
mod install;
mod installed;
mod installed_auth;
mod installed_cli;
mod installed_pair;
mod isolation;
mod media;
mod profiles;
mod projects;
mod refusal;
mod remote;
mod review_cli;
mod source;
mod storage;
mod studio;
mod terminal;
mod tools;
mod undo;
mod web;
use quorum_store::{stringify, validate_backup, validate_store};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, process::ExitCode};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
type Result<T> = std::result::Result<T, &'static str>;
const USAGE: &str = "quorum-native run DATA_DIR PROJECT [--project DIRECTORY]... [--allow-edits] [--import FILE] | host [PRIVATE_DIR] [--import FILE] | projects PRIVATE_DIR [relocate DIRECTORY NEW_DIRECTORY | remove DIRECTORY] | trust-browser PRIVATE_DIR | local-token PRIVATE_DIR | check FILE | serve FILE | bundle NATIVE_FILE NEW_DIRECTORY | backup FILE NEW_FILE | restore FILE NEW_DIRECTORY | review [OPTIONS] | consensus [OPTIONS]";

fn load(path: &Path) -> Result<Value> {
    let input = quorum_files::read(path)?;
    if let Ok(mut store) = validate_store(&input) {
        store
            .as_object_mut()
            .ok_or("INVALID_STORE")?
            .shift_remove("checksum");
        return Ok(store);
    }
    let mut backup = validate_backup(&input).map_err(|_| "INVALID_STORE_OR_BACKUP")?;
    if backup["data"].get("checksum").is_some() {
        return Err("INVALID_BACKUP");
    }
    Ok(backup["data"].take())
}

fn encode(data: impl std::borrow::Borrow<Value>, backup: bool) -> Result<String> {
    let data = data.borrow();
    seal(data, stringify(data), backup)
}

fn seal(data: &Value, mut text: String, backup: bool) -> Result<String> {
    let hash = format!("{:x}", Sha256::digest(&text));
    if backup {
        let now = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| "TIME")?;
        let prefix =
            format!(r#"{{"backupVersion":1,"createdAt":"{now}","sha256":"{hash}","data":"#);
        text.reserve(prefix.len() + 1);
        text.insert_str(0, &prefix);
        text.push('}');
    } else if let Some(fields) = data.as_object().filter(|m| !m.contains_key("checksum")) {
        // A new named key follows all JS indices and existing named keys.
        // Keep the exact canonical bytes hashed above, including nested checksums.
        text.pop();
        if !fields.is_empty() {
            text.push(',');
        }
        text.push_str(r#""checksum":""#);
        text.push_str(&hash);
        text.push_str(r#""}"#);
    } else {
        // Replacing an existing key must retain its original position.
        let mut data = data.clone();
        data["checksum"] = json!(hash);
        return Ok(stringify(&data));
    }
    Ok(text)
}
fn save(data: Value, path: &Path, backup: bool) -> Result<()> {
    let text = encode(data, backup)?;
    if backup {
        quorum_files::create(path, &text)
    } else {
        quorum_files::restore(path, &text)
    }
}

async fn run() -> Result<()> {
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("desktop")) {
        match desktop::start().await {
            Ok(()) | Err("CANCELLED") => return Ok(()),
            Err(e) => {
                desktop::failure().await;
                return Err(e);
            }
        }
    }
    let mut args = std::env::args_os().skip(1);
    let cmd = args
        .next()
        .and_then(|s| s.into_string().ok())
        .ok_or(USAGE)?;
    if cmd == "--help" {
        println!("{USAGE}");
        return Ok(());
    }
    if cmd == "watch-serve" && args.next().is_none() {
        return remote::watch_serve().await;
    }
    // For scripts/install-native-host-macos.py. Touches no data folder.
    if cmd == "computer-helper" && args.next().is_none() {
        return studio::classic::integrations::computer::write_helper(&mut std::io::stdout());
    }
    if matches!(cmd.as_str(), "review" | "consensus") {
        std::process::exit(review_cli::run(&cmd, args).await);
    }
    if cmd == "host" {
        let mut other = args.peekable();
        let explicit = other.peek().is_some_and(|p| p != "--import");
        let dir = if explicit {
            std::path::PathBuf::from(other.next().ok_or(USAGE)?)
        } else {
            std::path::PathBuf::from(
                ["QUORUM_DATA_DIR", "HABLYU_DATA_DIR"]
                    .into_iter()
                    .find_map(|var| std::env::var_os(var).filter(|v| !v.is_empty()))
                    .unwrap_or_else(|| ".data".into()),
            )
        };
        let import = match other.next() {
            None => None,
            Some(flag) if flag == "--import" => {
                Some(std::path::PathBuf::from(other.next().ok_or(USAGE)?))
            }
            _ => return Err(USAGE),
        };
        if other.next().is_some() {
            return Err(USAGE);
        }
        return installed::start(&dir, import.as_deref(), !explicit).await;
    }
    let source = args.next().ok_or(USAGE)?;
    if cmd == "tool-stdio" && args.len() == 0 {
        return crate::studio::classic::integrations::relay(Path::new(&source));
    }
    if matches!(cmd.as_str(), "browser-stdio" | "local-stdio") && args.len() == 0 {
        return browser::relay(Path::new(&source));
    }
    if cmd == "local-token" && args.len() == 0 {
        return installed_cli::mint(Path::new(&source));
    }
    if cmd == "trust-browser" && args.len() == 0 {
        return installed::trust_browser(Path::new(&source));
    }
    if cmd == "projects" {
        let words = args.map(|word| word.into_string());
        let words = words.collect::<std::result::Result<_, _>>();
        return projects::command::run(
            Path::new(&source),
            words.map_err(|_| projects::command::USAGE)?,
        )
        .await;
    }
    if cmd == "run" {
        let mut roots = vec![std::path::PathBuf::from(args.next().ok_or(USAGE)?)];
        let mut edits = false;
        let mut import = None;
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--project") => roots.push(args.next().ok_or(USAGE)?.into()),
                Some("--allow-edits") => edits = true,
                Some("--import") if import.is_none() => import = Some(args.next().ok_or(USAGE)?),
                _ => return Err(USAGE),
            }
        }
        let projects = projects::Projects::from_args(
            Path::new(&source),
            roots,
            edits,
            import.map(Into::into),
        )?;
        projects.settle().await;
        return web::listen(Default::default(), Some(projects), false).await;
    }
    let target = args.next();
    if args.next().is_some() {
        return Err(USAGE);
    }
    if cmd == "bundle" {
        let target = target.ok_or(USAGE)?;
        println!("{}", media::bundle(Path::new(&source), Path::new(&target))?);
        return Ok(());
    }
    let data = load(Path::new(&source))?;
    let rooms = data["rooms"].as_array().ok_or("INVALID_STORE")?;
    let count = rooms.len();
    match (cmd.as_str(), target) {
        ("check", None) => {}
        ("serve", None) => {
            let projection = web::project(rooms);
            drop(data);
            return web::listen(projection, None, false).await;
        }
        ("backup" | "restore", Some(path)) => save(data, Path::new(&path), cmd == "backup")?,
        _ => return Err(USAGE),
    }
    println!("{}", json!({"rooms":count,"ok":true}));
    Ok(())
}

fn main() -> ExitCode {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("watch-children"))
        && std::env::args_os().nth(2).is_none()
    {
        return match quorum_process::child::reaper::run_stdio() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    use tokio::runtime::Builder;
    let mut builder = if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("host"))
    {
        let mut host = Builder::new_multi_thread();
        host.worker_threads(2);
        host
    } else {
        Builder::new_current_thread()
    };
    let runtime = match builder.enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn borrowed_snapshots_match_the_original_envelopes_byte_for_byte() {
        for data in [
            json!({}),
            json!({"version":1,"rooms":[]}),
            json!({
                "version":1,"rooms":[],"12":"last index","0":"first index","01":true,
                "metadata":{"checksum":"nested","n":[-0.0,1e-6,1e-7,1e21,9007199254740993u64]},
                "text":"한글🚀\n\t\\\"},\"checksum\":\""
            }),
            json!({"version":1,"checksum":"existing","rooms":[]}),
        ] {
            let hash = format!("{:x}", Sha256::digest(stringify(&data)));
            let mut store = data.clone();
            store["checksum"] = json!(hash);
            let text = encode(&data, false).unwrap();
            assert_eq!(text, stringify(&store));

            let backup = encode(&data, true).unwrap();
            let parsed = serde_json::from_str::<Value>(&backup).unwrap();
            let expected = json!({
                "backupVersion":1,"createdAt":parsed["createdAt"],"sha256":hash,"data":data
            });
            assert_eq!(backup, stringify(&expected));
            if data.get("version").is_some() && data.get("checksum").is_none() {
                validate_store(&text).unwrap();
                validate_backup(&backup).unwrap();
            }
        }
    }

    #[test]
    fn export_restore_preserves_unknown_fields_and_never_overwrites() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("backup.json");
        let data = json!({"version":1,"rooms":[],"custom":{"1":"가","nested":[-0.1,1.0e-7]}});
        save(data.clone(), &path, true).unwrap();
        let first = fs::read(&path).unwrap();
        assert!(save(data.clone(), &path, true).is_err());
        assert_eq!(fs::read(&path).unwrap(), first);
        let dest = dir.path().join("new");
        save(load(&path).unwrap(), &dest, false).unwrap();
        assert_eq!(load(&dest.join("rooms.json")).unwrap(), data);
        assert_eq!(save(data, &dest, false), Err("NOT_EMPTY"));
    }

    #[test]
    fn rejects_corrupt_oversized_and_symlinked_sources() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("rooms.json");
        fs::write(&file, r#"{"version":1,"rooms":[],"checksum":"wrong"}"#).unwrap();
        assert_eq!(load(&file), Err("INVALID_STORE_OR_BACKUP"));
        let alias = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &alias).unwrap();
        assert_eq!(load(&alias), Err("UNSAFE"));
        assert_eq!(quorum_files::read_bounded(&file, 3), Err("TOO_LARGE"));
    }
}
