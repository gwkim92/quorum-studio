//! What a room remembers of its checks from one run to the next.
use super::*;

// The project check and the detected one, in the project and in a copy of it.
const KEPT: usize = 4;
// A check that did not end in time gets another chance on the next day. The
// machine may only have been busy.
const GIVEN_UP: u64 = 24 * 60 * 60;

/// The last result of a check. It still counts while no file changes, and it
/// tells how long the check takes.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    command: String,
    // A private copy lacks the files that Git ignores.
    copy: bool,
    revision: String,
    ms: u64,
    // In seconds since 1970.
    #[serde(default)]
    at: u64,
    // Nothing if the check did not end in time.
    before: Option<Before>,
}

fn seconds_now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |time| time.as_secs())
}

impl Entry {
    fn is_for(&self, run: &Value, command: &str) -> bool {
        self.command == command && self.copy == (run["isolated"] == true)
    }

    fn takes(&self, limit_ms: u64) -> bool {
        let recent = seconds_now().saturating_sub(self.at) < GIVEN_UP;
        self.ms >= limit_ms && (self.before.is_some() || recent)
    }
}

fn entries(room: &Value) -> Vec<Entry> {
    let rows = rows(&room["checkResults"]).iter();
    rows.filter_map(|row| serde_json::from_value(row.clone()).ok())
        .collect()
}

pub(crate) enum Recalled {
    Known(Box<Before>),
    /// It took longer than this last time.
    Slow,
    Nothing,
}

pub(crate) fn recall(room: &Value, command: &str, revision: &str, limit_ms: u64) -> Recalled {
    let run = &room["nativeRun"];
    let entry = entries(room)
        .into_iter()
        .find(|entry| entry.is_for(run, command));
    match entry {
        Some(Entry {
            revision: known,
            before: Some(before),
            ..
        }) if known == revision => Recalled::Known(Box::new(before)),
        Some(entry) if entry.takes(limit_ms) => Recalled::Slow,
        _ => Recalled::Nothing,
    }
}

pub(crate) fn remember(
    room: &mut Value,
    command: &str,
    revision: &str,
    ms: u64,
    before: Option<Before>,
) {
    let run = &room["nativeRun"];
    let mut kept = entries(room);
    kept.retain(|entry| !entry.is_for(run, command));
    kept.push(Entry {
        command: command.to_owned(),
        copy: run["isolated"] == true,
        revision: revision.to_owned(),
        ms,
        at: seconds_now(),
        before,
    });
    let extra = kept.len().saturating_sub(KEPT);
    room["checkResults"] = json!(kept[extra..]);
}

/// Keep the measurement for the whole run, whatever its later attempts find.
/// What a run broke that nobody confirmed is not old for the next one.
pub(crate) fn begin(room: &mut Value, mut before: Before) {
    let wish = Wish::of(&room["nativeRun"]);
    before.expect(&wish);
    let last = &room["testsBefore"];
    let earlier: Option<Before> = serde_json::from_value(last["before"].clone()).ok();
    let open = unfinished(room, &last["batch"]).is_some();
    if let Some(earlier) = earlier.filter(|earlier| open && earlier.command == before.command) {
        before.broken = Due::opened(&earlier.results, &before.results).with(&earlier.broken);
        if wish.continues {
            before.asked = before.asked.with(&earlier.asked);
        }
    }
    let run = &mut room["nativeRun"];
    run["testsBefore"] = json!(before);
    room["testsBefore"] = json!({"batch":run["batch"],"before":before});
}

/// The last attempt of a run, if nobody has confirmed what it did.
pub(in super::super) fn unfinished<'a>(room: &'a Value, batch: &Value) -> Option<&'a Value> {
    let mut attempts = rows(&room["history"]).iter().rev();
    let last = attempts.find(|run| run["lineageId"] == *batch)?;
    let confirmed = match last["outcome"]["state"].as_str() {
        Some(state) => matches!(state, "done" | "accepted" | "answered" | "reverted"),
        None => last["status"] == "done",
    };
    (!confirmed).then_some(last)
}
