//! Local, live turns only. The caller owns turn cancellation, denial and
//! quota. The fixed macOS companion checks TCC and prompts for each action.
//! Neither the tool arguments nor this transport can supply consent.
use crate::Result;
use serde_json::{Value, json};
mod schema;
pub(crate) use schema::tools;

fn project(platform: &str, flags: Value) -> Value {
    let accessibility = flags["accessibility"].as_bool();
    let recording = flags["screenRecording"].as_bool();
    let granted = accessibility == Some(true) && recording == Some(true);
    let available = flags["ok"] == true && granted && platform == "darwin";
    let mut out = json!({"ok":available,"platform":platform,
        "permissionsGranted":granted,"accessibility":accessibility.unwrap_or(false),
        "screenRecording":recording.unwrap_or(false),"frontmostApp":"","displays":[],
        "requiresConfirmation":true});
    if !available {
        out["reason"] = json!(if platform != "darwin" {
            "unsupported"
        } else if accessibility.is_none() || recording.is_none() {
            "unavailable"
        } else if !granted {
            "permission"
        } else {
            "control_unavailable"
        });
    }
    out
}

pub(crate) async fn status() -> Value {
    if !cfg!(target_os = "macos") {
        return project(std::env::consts::OS, Value::Null);
    }
    project(
        "darwin",
        run(&json!({"action":"status"}), 5)
            .await
            .unwrap_or_default(),
    )
}

#[cfg(quorum_computer_helper)]
const BIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/quorum-computer"));

/// Give the installer the helper that `run` accepts beside this engine.
#[cfg(quorum_computer_helper)]
pub(crate) fn write_helper(out: &mut impl std::io::Write) -> Result<()> {
    out.write_all(BIN)
        .and_then(|()| out.flush())
        .map_err(|_| "COMPUTER_HELPER_OUTPUT")
}

#[cfg(not(quorum_computer_helper))]
pub(crate) fn write_helper(_: &mut impl std::io::Write) -> Result<()> {
    Err("COMPUTER_UNAVAILABLE")
}

#[cfg(not(quorum_computer_helper))]
async fn run(_: &Value, _: u64) -> Result<Value> {
    Err("COMPUTER_UNAVAILABLE")
}

#[cfg(quorum_computer_helper)]
async fn run(input: &Value, seconds: u64) -> Result<Value> {
    use sha2::{Digest, Sha256};
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Stdio, time::Duration};
    use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

    const ERROR: &str = "COMPUTER_UNAVAILABLE";
    // Prefer the installed, pinned companion. For single-binary installs
    // extract exactly our bundled bytes in a private directory, never PATH.
    struct Helper {
        path: PathBuf,
        _dir: Option<tempfile::TempDir>,
    }
    fn setup() -> Option<Helper> {
        let path = std::env::current_exe()
            .ok()?
            .with_file_name("quorum-computer");
        if !path.try_exists().ok()? {
            let dir = tempfile::Builder::new()
                .prefix("quorum-computer-")
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir_in("/tmp")
                .ok()?;
            let path = dir.path().join("quorum-computer");
            fs::write(&path, BIN).ok()?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).ok()?;
            return Some(Helper {
                path,
                _dir: Some(dir),
            });
        }
        Some(Helper { path, _dir: None })
    }
    let helper = setup().ok_or(ERROR)?;
    let info = fs::symlink_metadata(&helper.path).map_err(|_| ERROR)?;
    if !info.is_file()
        || info.len() != BIN.len() as u64
        || info.permissions().mode() & 0o022 != 0
        || format!(
            "{:x}",
            Sha256::digest(fs::read(&helper.path).map_err(|_| ERROR)?)
        ) != env!("QUORUM_COMPUTER_SHA256")
    {
        return Err(ERROR);
    }
    timeout(Duration::from_secs(seconds), async {
        let mut child = Command::new(&helper.path)
            .env_clear()
            .current_dir("/")
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| ERROR)?;
        child
            .stdin
            .take()
            .ok_or(ERROR)?
            .write_all(&serde_json::to_vec(input).map_err(|_| ERROR)?)
            .await
            .map_err(|_| ERROR)?;
        let out = child.wait_with_output().await.map_err(|_| ERROR)?;
        if !out.status.success() || out.stdout.len() > 4 * 1024 * 1024 {
            return Err(ERROR);
        }
        serde_json::from_slice(&out.stdout).map_err(|_| ERROR)
    })
    .await
    .map_err(|_| "COMPUTER_TIMEOUT")?
}

// This route is internal to the dedicated browser. No MCP action or
// argument can select or approve a review. Only the pinned local helper can.
pub(crate) async fn review_script(origin: &str, text: &str, output: bool) -> Result<()> {
    let request = json!({"action":"browserReview","origin":origin,"text":text,"output":output});
    let response = run(&request, 50).await?;
    if response["ok"] == true && response["confirmed"] == true {
        Ok(())
    } else {
        Err("BROWSER_CHECK_DENIED")
    }
}

pub(crate) async fn invoke(name: &str, args: &Value) -> Result<Value> {
    dispatch(name, args, |input| async move { run(&input, 120).await }).await
}

async fn dispatch<F: Future<Output = Result<Value>>>(
    name: &str,
    args: &Value,
    send: impl FnOnce(Value) -> F,
) -> Result<Value> {
    static BUSY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _permit = BUSY.try_acquire().map_err(|_| "COMPUTER_BUSY")?;
    let request = schema::request(name, args)?;
    response(name == "quorum_computer_screen", send(request).await?)
}

fn response(screen: bool, mut reply: Value) -> Result<Value> {
    if reply["ok"] != true || reply["confirmed"] != true {
        return Err(match reply["error"].as_str() {
            Some("permission") => "COMPUTER_PERMISSION",
            Some("target") => "COMPUTER_TARGET_CHANGED",
            Some("capture") => "COMPUTER_CAPTURE_FAILED",
            _ => "COMPUTER_DENIED",
        });
    }
    // An action's optional screenshot is always window-scoped. A direct
    // screen request additionally requires approval of the exact preview.
    if screen && (reply["previewConfirmed"] != true || !reply["data"].is_string()) {
        return Err("COMPUTER_DENIED");
    }
    if reply["data"].is_string()
        && !(reply["scope"] == "window" || screen && reply["scope"] == "primary")
    {
        return Err("COMPUTER_DENIED");
    }
    let text = reply["text"].as_str().ok_or("COMPUTER_UNAVAILABLE")?;
    let mut content = vec![json!({"type":"text","text":text})];
    if reply["data"].is_string() {
        content.push(json!({"type":"image","data":reply["data"].take(),"mimeType":"image/png"}));
    }
    Ok(json!({"content":content}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_drops_pending_consent_and_releases_the_slot() {
        use tokio::time::{Duration, timeout};
        let empty = json!({});
        let name = "quorum_computer_screen";
        let wait = dispatch(name, &empty, |_| async {
            let concurrent = dispatch(name, &empty, |_| async { panic!("overlapping request") });
            assert_eq!(concurrent.await, Err("COMPUTER_BUSY"));
            std::future::pending().await
        });
        assert!(timeout(Duration::from_millis(5), wait).await.is_err());
        let denied = dispatch(name, &empty, |_| async {
            Ok(json!({"error":"denied","ok":false,"data":"discard"}))
        });
        assert_eq!(denied.await, Err("COMPUTER_DENIED"));
    }

    #[test]
    fn the_installer_gets_the_helper_that_this_engine_accepts() {
        let mut out = Vec::new();
        let result = write_helper(&mut out);
        #[cfg(quorum_computer_helper)]
        {
            use sha2::{Digest, Sha256};
            result.unwrap();
            let hash = format!("{:x}", Sha256::digest(&out));
            assert_eq!(hash, env!("QUORUM_COMPUTER_SHA256"));
        }
        #[cfg(not(quorum_computer_helper))]
        assert_eq!((result, out.len()), (Err("COMPUTER_UNAVAILABLE"), 0));
    }

    #[test]
    fn preflight_flags_do_not_authorize_agent_control() {
        let granted = project(
            "darwin",
            json!({"accessibility":true,"screenRecording":true}),
        );
        assert_eq!(granted["permissionsGranted"], true);
        assert_eq!(granted["ok"], false);
        assert_eq!(
            project(
                "darwin",
                json!({"ok":true,"accessibility":true,"screenRecording":false})
            )["reason"],
            "permission"
        );
        assert_eq!(project("darwin", Value::Null)["reason"], "unavailable");
        assert_eq!(project("linux", Value::Null)["reason"], "unsupported");
        assert!(response(false, json!({"ok":true,"text":"unconfirmed","data":"img"})).is_err());
        assert_eq!(
            response(false, json!({"ok":false,"error":"target"})),
            Err("COMPUTER_TARGET_CHANGED")
        );
        let image = response(
            false,
            json!({"ok":true,"confirmed":true,"scope":"window","text":"window","data":"img"}),
        )
        .unwrap();
        assert_eq!(image["content"][1]["mimeType"], "image/png");
    }

    #[test]
    fn only_the_local_screen_dialog_can_share_one_reviewed_display_image() {
        for args in [
            json!({"scope":"primary"}),
            json!({"previewConfirmed":true}),
            json!({"fullScreen":true}),
        ] {
            assert!(schema::request("quorum_computer_screen", &args).is_err());
        }
        let mut reply = json!({"ok":true,"confirmed":true,"scope":"primary","text":"primary","data":"reviewed"});
        assert_eq!(response(true, reply.clone()), Err("COMPUTER_DENIED"));
        reply["previewConfirmed"] = json!(true);
        assert_eq!(response(false, reply.clone()), Err("COMPUTER_DENIED"));
        let result = response(true, reply.clone()).unwrap();
        assert_eq!(result["content"].as_array().unwrap().len(), 2);
        assert_eq!(result["content"][1]["data"], "reviewed");
        reply["scope"] = json!("all");
        assert_eq!(response(true, reply), Err("COMPUTER_DENIED"));
    }
}
