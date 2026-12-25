//! Installed host only. Notification preferences are never imported from a
//! room, and a legacy osNotify boolean is not native delivery consent.
use serde_json::Value;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

static PREFERENCES: OnceLock<PathBuf> = OnceLock::new();
const DEDUPE: Duration = Duration::from_secs(3);

pub(crate) fn enable_notifications(root: &Path, port: u16) {
    if cfg!(all(target_os = "macos", not(test)))
        && port != 0
        && std::env::var("QUORUM_NO_OS_NOTIFY").as_deref() != Ok("1")
        && std::env::var("NODE_ENV").as_deref() != Ok("test")
        && std::env::var("PORT").as_deref() != Ok("0")
    {
        let _ = PREFERENCES.set(root.join("preferences.json"));
    }
}

pub(crate) fn notifications_supported() -> bool {
    PREFERENCES.get().is_some()
}

fn locale(prefs: &Value) -> Option<&'static str> {
    if prefs["osNotify"] != true || prefs["nativeNotifyConsent"] != true {
        return None;
    }
    Some(match prefs["locale"].as_str() {
        Some("en") => "en",
        Some("ko") => "ko",
        _ if prefs["nativeNotifyLocale"] == "en" => "en",
        _ => "ko",
    })
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum Kind {
    Done,
    Error,
    Blocked,
    Partial,
    Question,
    Approval,
    Silent,
    Plan,
}

fn finished(room: &Value) -> Option<Kind> {
    let run = &room["nativeRun"];
    if room["demo"] == true
        || run["demo"] == true
        || run["remote"] == true
        || run["classic"] != true
    {
        return None;
    }
    let plan = &room["plan"];
    let kind = match run["status"].as_str()? {
        _ if super::super::workflow::needs_review(room) => Kind::Partial,
        "done" if plan["status"] == "pending" && plan["id"] == run["planId"] => Kind::Plan,
        "done" => Kind::Done,
        _ if super::super::workflow::blocked(run) => Kind::Blocked,
        "failed" | "error" => Kind::Error,
        "partial" => Kind::Partial,
        _ => return None,
    };
    Some(if run["awaitingReply"] == true {
        Kind::Question
    } else {
        kind
    })
}

fn content(kind: Kind, lang: &str) -> (&'static str, &'static str, &'static str) {
    match (kind, lang) {
        (Kind::Approval, "en") => (
            "Approval needed",
            "Review the tool request in the session.",
            "Ping",
        ),
        (Kind::Approval, _) => (
            "실행 승인 대기",
            "세션에서 도구 실행 요청을 확인하세요.",
            "Ping",
        ),
        (Kind::Silent, "en") => (
            "No response",
            "An agent has not responded for over 4 minutes. Open the session to wait or stop.",
            "Ping",
        ),
        (Kind::Silent, _) => (
            "응답 없음",
            "에이전트가 4분 넘게 응답하지 않습니다. 계속 기다릴지 중단할지 세션에서 정하세요.",
            "Ping",
        ),
        (Kind::Plan, "en") => (
            "Plan ready",
            "Review the plan in the session and approve it.",
            "Glass",
        ),
        (Kind::Plan, _) => (
            "계획 승인 대기",
            "세션에서 계획을 확인하고 승인하세요.",
            "Glass",
        ),
        (Kind::Done, "en") => ("Task complete", "The requested work is complete.", "Glass"),
        (Kind::Question, "en") => (
            "Reply needed",
            "The coordinator is waiting for your reply.",
            "Glass",
        ),
        (Kind::Blocked, "en") => (
            "Task on hold",
            "Check the session for what is needed to resume.",
            "Ping",
        ),
        (Kind::Blocked, _) => (
            "작업 보류",
            "이어서 진행하려면 무엇이 필요한지 세션에서 확인하세요.",
            "Ping",
        ),
        (Kind::Error, "en") => (
            "Task failed",
            "Open the session to review the error.",
            "Basso",
        ),
        (Kind::Partial, "en") => ("Review needed", "Some tasks are on hold.", "Ping"),
        (Kind::Done, _) => ("작업 완료", "요청이 완료되었습니다.", "Glass"),
        (Kind::Question, _) => (
            "답변 대기",
            "진행자가 사용자 확인을 기다리고 있습니다.",
            "Glass",
        ),
        (Kind::Error, _) => ("실행 실패", "세션에서 오류 내용을 확인하세요.", "Basso"),
        (Kind::Partial, _) => (
            "확인 필요",
            "일부 작업이 보류되었거나 확인이 필요합니다.",
            "Ping",
        ),
    }
}

type Recent = VecDeque<(Instant, String, String, Kind)>;

fn reserve(recent: &mut Recent, now: Instant, room: &str, run: &str, kind: Kind) -> bool {
    recent.retain(|(at, ..)| now.saturating_duration_since(*at) < DEDUPE);
    if recent
        .iter()
        .any(|(_, r, k, v)| r == room && k == run && *v == kind)
    {
        return false;
    }
    if recent.len() >= 100 {
        recent.pop_front();
    }
    recent.push_back((now, room.to_owned(), run.to_owned(), kind));
    true
}

fn subtitle(name: &str) -> String {
    let clean = name
        .replace(char::is_control, " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.is_empty() {
        return "Quorum".into();
    }
    clean.chars().take(80).collect()
}

// The program is constant. No room text, user messages, commands, tokens or
// account information are interpolated into the script or its arguments.
const SCRIPT: &str = r#"display notification (system attribute "QUORUM_NOTICE_BODY") with title (system attribute "QUORUM_NOTICE_TITLE") subtitle (system attribute "QUORUM_NOTICE_ROOM") sound name (system attribute "QUORUM_NOTICE_SOUND")
"#;

pub(crate) fn notify_finished(room: &Value) {
    if let Some(kind) = finished(room) {
        notify(room, kind);
    }
}

fn running_here(room: &Value) -> bool {
    let n = &room["nativeRun"];
    room["demo"] != true
        && n["classic"] == true
        && n["remote"] != true
        && n["demo"] != true
        && n["status"] == "running"
}

pub(crate) fn notify_approval(room: &Value) {
    if running_here(room) {
        notify(room, Kind::Approval);
    }
}

pub(crate) fn notify_silence(room: &Value) {
    if running_here(room) {
        notify(room, Kind::Silent);
    }
}

fn notify(room: &Value, kind: Kind) {
    static RECENT: Mutex<Recent> = Mutex::new(VecDeque::new());
    let Some(file) = PREFERENCES.get() else {
        return;
    };

    let (Some(id), Some(run)) = (room["id"].as_str(), room["nativeRun"]["id"].as_str()) else {
        return;
    };
    let name = subtitle(room["name"].as_str().unwrap_or_default());
    let (id, run) = (id.to_owned(), run.to_owned());
    tokio::spawn(async move {
        let Ok(raw) = quorum_files::read_bounded(file, 65536) else {
            return;
        };
        let Ok(prefs) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(lang) = locale(&prefs) else { return };
        if !RECENT
            .lock()
            .is_ok_and(|mut recent| reserve(&mut recent, Instant::now(), &id, &run, kind))
        {
            return;
        }
        let (title, body, sound) = content(kind, lang);
        let send = async {
            let mut child = Command::new("/usr/bin/osascript")
                .arg("-")
                .env_clear()
                .env("QUORUM_NOTICE_BODY", body)
                .env("QUORUM_NOTICE_TITLE", format!("Quorum · {title}"))
                .env("QUORUM_NOTICE_ROOM", name)
                .env("QUORUM_NOTICE_SOUND", sound)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .ok()?;
            let mut input = child.stdin.take()?;
            input.write_all(SCRIPT.as_bytes()).await.ok()?;
            drop(input);
            child.wait().await.ok()
        };
        let _ = timeout(Duration::from_secs(3), send).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_settings_cannot_enable_delivery() {
        assert!(!notifications_supported());
        for p in [
            json!({}),
            json!({"osNotify":true}),
            json!({"osNotify":false,"nativeNotifyConsent":true}),
            json!({"osNotify":true,"nativeNotifyConsent":"true"}),
        ] {
            assert_eq!(locale(&p), None);
        }
        let mut p = json!({"osNotify":true,"nativeNotifyConsent":true,"locale":"auto","nativeNotifyLocale":"en"});
        assert_eq!(locale(&p), Some("en"));
        p["locale"] = json!("ko");
        assert_eq!(locale(&p), Some("ko"));
        assert_eq!(content(Kind::Error, "ko").2, "Basso");
        assert_eq!(content(Kind::Question, "en").0, "Reply needed");
        for lang in ["ko", "en"] {
            assert!(content(Kind::Silent, lang).1.contains('4'), "{lang}");
        }
    }

    #[test]
    fn a_request_or_a_silence_is_reported_only_for_a_run_of_this_mac() {
        let room = json!({"nativeRun":{"classic":true,"status":"running"}});
        assert!(running_here(&room));
        for (key, value) in [
            ("remote", json!(true)),
            ("demo", json!(true)),
            ("classic", json!(false)),
            ("status", json!("stopped")),
        ] {
            let mut other = room.clone();
            other["nativeRun"][key] = value;
            assert!(!running_here(&other), "{key}");
        }
    }

    #[test]
    fn notifications_follow_committed_non_demo_terminal_runs_only() {
        let mut room = json!({"name":"example","nativeRun":{"classic":true}});
        for (status, kind) in [
            ("running", None),
            ("stopped", None),
            ("failed", Some(Kind::Error)),
            ("partial", Some(Kind::Partial)),
            ("done", Some(Kind::Done)),
        ] {
            room["nativeRun"]["status"] = json!(status);
            assert_eq!(finished(&room), kind);
        }
        room["nativeRun"]["status"] = json!("failed");
        room["nativeRun"]["error"] = json!("TASK_BLOCKED");
        assert_eq!(finished(&room), Some(Kind::Blocked));
        room["nativeRun"]["awaitingReply"] = json!(true);
        assert_eq!(finished(&room), Some(Kind::Question));
        room["demo"] = json!(true);
        assert_eq!(finished(&room), None);
        room["demo"] = json!(false);
        room["nativeRun"]["remote"] = json!(true);
        assert_eq!(finished(&room), None);
        assert_eq!(subtitle("  예시\n room\0 "), "예시 room");
        assert_eq!(subtitle(&"가".repeat(100)).chars().count(), 80);
        assert!(!SCRIPT.contains("예시"));
    }

    #[test]
    fn finished_work_without_a_passed_review_asks_for_a_look_instead_of_reporting_a_failure() {
        let room = json!({"id":"r","nativeRun":{"id":"run","classic":true,"write":true,"status":"failed",
            "error":"REVIEW_BLOCKED","steps":[
                {"stepId":"edit","role":"work","write":true,"status":"done"},
                {"stepId":"review","role":"review","status":"failed","error":"REVIEW_BLOCKED"}]}});
        assert_eq!(finished(&room), Some(Kind::Partial));
    }

    #[test]
    fn a_result_that_waits_for_the_user_is_not_reported_as_complete() {
        let mut room = json!({"id":"r","nativeRun":{"id":"run","classic":true,"write":true,"status":"done",
            "steps":[{"stepId":"edit","role":"work","write":true,"status":"done"}],
            "proof":{"status":"unverified"}}});
        assert_eq!(finished(&room), Some(Kind::Partial));
        // The review passed, and only the tests have no result.
        room["nativeRun"]["proof"]["reviewed"] = json!(true);
        assert_eq!(finished(&room), Some(Kind::Done));
        room["nativeRun"] = json!({"id":"run","classic":true,"mode":"plan","status":"done","planId":"plan",
            "steps":[{"stepId":"plan","role":"plan","status":"done"}]});
        room["plan"] = json!({"id":"plan","status":"pending"});
        assert_eq!(finished(&room), Some(Kind::Plan));
        // Another answer while the plan of an earlier run still waits.
        room["nativeRun"]["planId"] = Value::Null;
        assert_eq!(finished(&room), Some(Kind::Done));
    }

    #[test]
    fn duplicate_window_is_per_room_run_and_kind() {
        let mut recent = Recent::new();
        let t = Instant::now();
        assert!(reserve(&mut recent, t, "r", "one", Kind::Done));
        assert!(reserve(&mut recent, t, "other", "one", Kind::Done));
        assert!(reserve(&mut recent, t, "r", "two", Kind::Done));
        assert!(reserve(&mut recent, t, "r", "one", Kind::Error));
        assert!(!reserve(
            &mut recent,
            t + Duration::from_millis(2999),
            "r",
            "one",
            Kind::Done
        ));
        assert!(reserve(&mut recent, t + DEDUPE, "r", "one", Kind::Done));
    }
}
