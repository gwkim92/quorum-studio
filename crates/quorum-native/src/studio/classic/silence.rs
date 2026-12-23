//! An agent that says nothing for a long time. The screen shows it, and one
//! notification for each turn tells about it. A room can also choose to end
//! such a turn, which frees the project and keeps the unfinished reply.
use super::accounts;
use crate::Result;
use quorum_process::child::watchdog::TurnWatch;
use serde_json::{Value, json};
use std::{ops::RangeInclusive, time::Duration};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// A shorter limit would end turns before the silence is even reported.
const MINUTES: RangeInclusive<u64> = 5..=120;

/// Zero only reports the silence.
pub(super) fn choose(room: &mut Value, minutes: &Value) -> Result<()> {
    let minutes = minutes
        .as_u64()
        .filter(|n| *n == 0 || MINUTES.contains(n))
        .ok_or("INVALID_INPUT")?;
    room["silenceLimit"] = json!(minutes);
    Ok(())
}

/// The choice of the room, or else that of the host in milliseconds.
pub(crate) fn limit(room: &Value) -> Option<Duration> {
    limit_of(room, std::env::var("QUORUM_SILENCE_LIMIT").ok().as_deref())
}

fn limit_of(room: &Value, host: Option<&str>) -> Option<Duration> {
    let limit = match room["silenceLimit"].as_u64() {
        Some(minutes) => Duration::from_secs(minutes * 60),
        None => host
            .and_then(|ms| ms.trim().parse().ok())
            .filter(|ms| (1..=86_400_000).contains(ms))
            .map(Duration::from_millis)?,
    };
    (!limit.is_zero()).then_some(limit)
}

/// The limit for the settings of a room.
pub(super) fn minutes(room: &Value) -> u64 {
    limit(room).map_or(0, |limit| limit.as_secs().div_ceil(60))
}

/// Note a change of the watch with its step. Nobody has to act on a turn that
/// the host starts again by itself.
pub(crate) fn report(
    room: &mut Value,
    index: usize,
    watch: &TurnWatch,
    health: &str,
    starts_again: bool,
) {
    let now = OffsetDateTime::now_utc();
    let step = &mut room["nativeRun"]["steps"][index];
    step["health"] = json!(health);
    step["silence"] = json!({
        "since": (now - watch.silence()).format(&Rfc3339).ok(),
        "endsAt": watch.time_left().and_then(|left| (now + left).format(&Rfc3339).ok()),
    });
    if health == "stalled" && !starts_again && watch.first_notice() {
        accounts::notify_silence(room);
    }
}

/// Show the time of the last sign in place of the last tool.
pub(super) fn project(step: &Value, progress: &mut Value) {
    if matches!(step["health"].as_str(), Some("delayed" | "stalled")) {
        progress["updatedAt"] = step["silence"]["since"].clone();
        progress["endsAt"] = step["silence"]["endsAt"].clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silence_is_only_reported_until_a_room_or_the_host_sets_a_limit() {
        let minutes = |n: u64| Some(Duration::from_secs(n * 60));
        for (chosen, host, limit) in [
            (json!(null), None, None),
            (json!(null), Some("90000"), Some(Duration::from_secs(90))),
            (json!(null), Some("soon"), None),
            (json!(null), Some("0"), None),
            (json!(null), Some("86400001"), None),
            (json!(null), Some("18446744073709551615"), None),
            (json!(10), Some("90000"), minutes(10)),
            // The room can also refuse the limit of the host.
            (json!(0), Some("90000"), None),
        ] {
            assert_eq!(limit_of(&json!({"silenceLimit":chosen}), host), limit);
        }
    }

    #[test]
    fn a_room_takes_only_whole_minutes_after_the_first_report() {
        let mut room = json!({});
        for refused in [json!(4), json!(121), json!(-10), json!("10"), json!(7.5)] {
            assert_eq!(choose(&mut room, &refused), Err("INVALID_INPUT"));
        }
        assert_eq!(room, json!({}));
        for minutes in [0, 5, 10, 120] {
            choose(&mut room, &json!(minutes)).unwrap();
            assert_eq!(room["silenceLimit"], minutes);
        }
    }

    #[test]
    fn the_screen_gets_the_last_sign_and_the_end_only_during_a_silence() {
        let step = |health| json!({"health":health,"silence":{"since":"then","endsAt":"later"}});
        let mut progress = json!({"updatedAt":"tool"});
        for health in ["", "ok"] {
            project(&step(health), &mut progress);
            assert_eq!(progress, json!({"updatedAt":"tool"}));
        }
        project(&step("stalled"), &mut progress);
        assert_eq!(progress, json!({"updatedAt":"then","endsAt":"later"}));
    }

    #[test]
    fn a_report_keeps_the_time_of_the_last_sign_and_of_the_end() {
        let watch =
            TurnWatch::new("r", "codex", "work", "t").ending_after(Some(Duration::from_secs(600)));
        let mut room = json!({"nativeRun":{"steps":[{"status":"running"}]}});
        report(&mut room, 0, &watch, "stalled", false);
        assert!(!watch.first_notice(), "the user was told");
        let silence = &room["nativeRun"]["steps"][0]["silence"];
        let at =
            |key: &str| OffsetDateTime::parse(silence[key].as_str().unwrap(), &Rfc3339).unwrap();
        let between = (at("endsAt") - at("since")).as_seconds_f64();
        assert!((between - 600.0).abs() < 1.0, "{between}");
        let again = TurnWatch::new("r", "codex", "work", "t");
        report(&mut room, 0, &again, "stalled", true);
        assert!(again.first_notice(), "nobody has to act");
        assert!(room["nativeRun"]["steps"][0]["silence"]["endsAt"].is_null());
    }
}
