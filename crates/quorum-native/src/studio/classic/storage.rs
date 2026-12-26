//! The shared client sees a combined backup, never the host directory,
//! browser grants, account files or credentials.
mod copies;
mod restore;
use super::{Call, events};
use crate::{
    Result,
    projects::Projects,
    web::{Reply, reply},
};
use serde_json::{Value, json};
use std::{path::Path, time::SystemTime};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
fn timestamp(t: SystemTime) -> String {
    OffsetDateTime::from(t).format(&Rfc3339).unwrap_or_default()
}

pub(super) fn status(projects: &Projects, root: &Path) -> Result<Value> {
    let mut latest = None;
    let mut save_error = "";
    let mut recovery = (String::new(), String::new());
    for p in projects.entries()? {
        let s = p.app.lock().map_err(|_| "STATE")?;
        if s.fault {
            save_error = s.storage.save_error;
        }
        if let Some(stamp) = s.data["recoveredAt"]
            .as_str()
            .filter(|v| *v > recovery.0.as_str())
        {
            recovery = (
                stamp.to_owned(),
                s.data["recoveredBackupAt"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        latest = latest.max(s.last_saved);
    }
    let mut summary = crate::storage::status(root)?;
    summary["health"] = json!(if !save_error.is_empty() {
        "error"
    } else if !recovery.0.is_empty() {
        "recovered"
    } else {
        "ok"
    });
    summary["saveError"] = json!(save_error);
    summary["lastSavedAt"] = json!(latest.map(timestamp).unwrap_or_default());
    summary["recoveredAt"] = json!(recovery.0);
    summary["recoveredBackupAt"] = json!(recovery.1);
    Ok(summary)
}

/// The status with the private copies. Their sizes take a moment, so only the
/// window that shows them asks for this.
async fn overview(c: &Call<'_>) -> Result<Value> {
    let mut out = status(c.projects, c.root)?;
    // A slow disk must not hide whether the records are safe.
    if let Ok(rows) = copies::list(c.projects).await {
        out["copies"] = json!(rows);
    }
    Ok(out)
}

async fn backup(c: &Call<'_>) -> Result<Value> {
    crate::studio::blocking(|| {
        let text = crate::storage::export(c.root)?;
        crate::storage::backup(c.root, &text)
    })?;
    overview(c).await
}

async fn remove_copy(c: &Call<'_>) -> Result<Value> {
    let removed = copies::remove(c).await?;
    let mut out = overview(c).await?;
    for key in ["ok", "recoveryCopy", "recoveryBytes"] {
        out[key] = removed[key].clone();
    }
    Ok(out)
}

pub(super) fn download(c: &Call<'_>) -> Option<Reply> {
    let shared = |text: String| crate::storage::share(&text);
    let content = if c.path == "/api/storage/export" {
        crate::studio::blocking(|| crate::storage::export(c.root).and_then(shared))
    } else if let Some(name) = c.path.strip_prefix("/api/storage/backups/") {
        if !quorum_files::is_backup_name(name) {
            return Some(super::fail("UNKNOWN_ROUTE"));
        }
        crate::studio::blocking(|| crate::storage::download(c.root, name).and_then(shared))
    } else {
        return None;
    };
    Some(match content {
        Ok(text) => {
            let mut res = reply(200, "application/json", text);
            res.headers_mut().insert(
                "content-disposition",
                hyper::header::HeaderValue::from_static("attachment; filename=quorum-backup.json"),
            );
            res
        }
        _ => super::fail("INVALID_BACKUP"),
    })
}
fn preferences(c: &Call<'_>, key: &str) -> Result<Value> {
    let file = c.root.join("preferences.json");
    let mut data = match quorum_files::read_bounded(&file, 65536) {
        Err("ENOENT") => json!({"locale":"auto","osNotify":false}),
        Ok(raw) => serde_json::from_str::<Value>(&raw)
            .ok()
            .filter(|v| v.is_object())
            .ok_or("PREFERENCES")?,
        Err(e) => return Err(e),
    };
    if c.method == "POST" {
        match key {
            "locale" if matches!(c.body[key].as_str(), Some("ko" | "en" | "auto")) => {}
            "osNotify" if c.body[key].is_boolean() => {
                // The old boolean alone was saved before native delivery existed.
                // Require a fresh enable action, never mint consent on GET or locale updates.
                let consent = c.body[key] == true && c.body["nativeNotifyConsent"] == true;
                data["nativeNotifyConsent"] = json!(consent);
                if consent && matches!(c.body["nativeNotifyLocale"].as_str(), Some("en" | "ko")) {
                    data["nativeNotifyLocale"] = c.body["nativeNotifyLocale"].clone();
                }
            }
            _ => return Err("INVALID_INPUT"),
        }
        data[key] = c.body[key].clone();
        quorum_files::write(&file, &data.to_string())?;
    }
    if key == "osNotify" {
        return Ok(json!({"osNotify":data[key] == true,
            "nativeNotifyConsent":data[key] == true && data["nativeNotifyConsent"] == true,
            "supported":super::accounts::notifications_supported()}));
    }
    Ok(json!({(key):data[key]}))
}

async fn doctor(c: &Call<'_>) -> Result<Value> {
    let mut checks = Vec::new();
    let mut check = |label: &str, ok: bool, detail: &str| {
        checks.push(json!({"label":label,"status":if ok{"pass"}else{"warn"},"detail":detail}))
    };
    check("Quorum", true, "독립 Rust 호스트");
    let saved = status(c.projects, c.root)?["health"] != "error";
    check(
        "세션 저장소",
        saved,
        if saved {
            "정상"
        } else {
            "저장 공간과 권한을 확인하세요."
        },
    );
    for (label, name) in [("Git", "git"), ("GitHub CLI", "gh")] {
        let present = crate::tools::locate(name).is_ok();
        check(
            label,
            present,
            if present {
                "설치됨"
            } else {
                "실행 파일을 찾지 못했습니다."
            },
        );
    }
    let probe = Call {
        query: "refresh=yes",
        ..*c
    };
    let connections = super::accounts::checked(&probe).await?;
    for row in connections.as_array().into_iter().flatten() {
        let ready = row["loggedIn"] == true;
        check(
            row["id"].as_str().unwrap_or("CLI"),
            ready,
            if ready {
                "연결됨"
            } else if row["installed"] == false {
                "설치 필요"
            } else if row["late"] == true {
                "확인이 늦어지고 있습니다."
            } else {
                "계정 연결을 확인하세요."
            },
        );
    }
    let pass = checks.iter().filter(|v| v["status"] == "pass").count();
    Ok(json!({"summary":{"pass":pass,"warn":checks.len()-pass,"fail":0},"checks":checks}))
}

pub(super) async fn route(c: &Call<'_>) -> Option<Result<Value>> {
    Some(match (c.method,c.path) {
        ("GET","/api/storage")=>overview(c).await,
        ("POST","/api/storage/backup")=>backup(c).await,
        ("POST","/api/storage/copies/remove")=>remove_copy(c).await,
        ("GET","/api/storage/sessions")=>crate::studio::blocking(||restore::list(c)),
        ("POST","/api/storage/sessions/restore")=>crate::studio::blocking(||restore::restore(c)),
        ("GET","/api/diagnostics")=>status(c.projects,c.root).map(|s|json!({"ok":s["health"]!="error","storage":s,"sse":events::stats(),"hangWatchdog":quorum_process::child::watchdog::stats(),"limitRecovery":super::recovery::status(),"keepAwake":crate::awake::status(c.projects.activity().map(|(rooms,terminals)|rooms.saturating_add(terminals)).unwrap_or_default())})),
        ("GET","/api/doctor")=>doctor(c).await,
        (_,"/api/preferences/notify")=>preferences(c,"osNotify"),
        (_,"/api/preferences/locale")=>preferences(c,"locale"),
        _=>return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::Studio;
    use std::fs;

    #[test]
    fn single_room_save_preserves_sibling_buffers_and_rolls_back_failed_writes() {
        use crate::studio::classic::rooms::Frame;
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("workspace");
        let dir = tmp.path().join("data");
        fs::create_dir(&project).unwrap();
        let app = Studio::open(&dir, &project, true, None).unwrap();
        let mut s = app.lock().unwrap();
        let mut data = s.data.clone();
        data["rooms"] = json!([
            {"id":"one","name":"first","messages":[],"tasks":[]},
            {"id":"two","name":"other","messages":[{"id":"m","author":"user","text":"other content"}],"tasks":[]}
        ]);
        s.commit(data).unwrap();
        let sibling = |s: &Studio| {
            s.data["rooms"][1]["messages"][0]["text"]
                .as_str()
                .unwrap()
                .as_ptr()
        };
        let saved = sibling(&s);
        let before = Frame::read(&mut s, "one").unwrap();
        let other = Frame::read(&mut s, "two").unwrap();
        let mut draft = s.draft_room("one").unwrap();
        draft["name"] = json!("renamed");
        draft["messages"] = json!([{"id":"new","author":"user","text":"saved"}]);
        s.commit_room("one", draft).unwrap();
        let after = Frame::read(&mut s, "one").unwrap();
        assert!(!after.same_history(&before));
        assert!(other.same_history(&Frame::read(&mut s, "two").unwrap()));
        assert_eq!(sibling(&s), saved);
        assert_eq!(crate::load(&s.file).unwrap()["rooms"][0]["name"], "renamed");

        let (stop, rx) = tokio::sync::watch::channel(false);
        s.active
            .insert("two".into(), crate::studio::Live::new(stop));
        let mut draft = s.draft_room("one").unwrap();
        draft["name"] = json!("not durable");
        draft["messages"][0]["text"] = json!("not durable");
        let held = dir.join("held");
        fs::rename(&s.file, &held).unwrap();
        fs::create_dir(&s.file).unwrap();
        assert!(s.commit_room("one", draft).is_err());
        assert!(s.fault && *rx.borrow());
        assert_eq!(s.data["rooms"][0]["name"], "renamed");
        assert!(after.same_history(&Frame::read(&mut s, "one").unwrap()));
        assert_eq!(s.data["rooms"][0]["messages"][0]["text"], "saved");
        assert_eq!(sibling(&s), saved);
        s.active.clear();
        fs::remove_dir(&s.file).unwrap();
        fs::rename(held, &s.file).unwrap();
        s.retry_persistence().unwrap();
        assert_eq!(crate::load(&s.file).unwrap()["rooms"][0]["name"], "renamed");
    }

    #[test]
    fn retry_does_not_resurrect_a_run_or_commit_an_unsaved_rename() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("workspace");
        let dir = tmp.path().join("data");
        fs::create_dir(&project).unwrap();
        let app = Studio::open(&dir, &project, false, None).unwrap();
        {
            let mut s = app.lock().unwrap();
            let mut snapshot = s.data.clone();
            snapshot["rooms"] = json!([{"id":"id","name":"kept","messages":[],"tasks":[],
                "nativeRun":{"id":"job","status":"running","steps":[{"status":"running"}]}}]);
            s.commit(snapshot.clone()).unwrap();
            let saved = dir.join("held");
            fs::rename(&s.file, &saved).unwrap();
            fs::create_dir(&s.file).unwrap();
            snapshot["rooms"][0]["name"] = json!("uncommitted");
            assert!(s.commit(snapshot).is_err());
            assert!(s.fault);
            assert_eq!(s.retry_persistence(), Err("SAVE_FAILED"));
            fs::remove_dir(&s.file).unwrap();
            fs::rename(saved, &s.file).unwrap();
            s.retry_persistence().unwrap();
            assert!(!s.fault);
            assert_eq!(s.data["rooms"][0]["nativeRun"]["error"], "SAVE_FAILED");
        }
        drop(app);
        let reopened = Studio::open(&dir, &project, false, None).unwrap();
        let s = reopened.lock().unwrap();
        let room = &s.data["rooms"][0];
        assert_eq!(room["name"], "kept");
        assert_eq!(room["nativeRun"]["status"], "stopped");
        assert_eq!(room["nativeRun"]["steps"][0]["status"], "stopped");
    }
}
