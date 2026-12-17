//! Only the sanitized, persisted rows are shareable. Permissions, workspace
//! status, task state and live text are projected again for every response.
use super::{AGENTS, fields, messages, room, rows};
use crate::{Result, studio::Studio};
use serde_json::Value;
use std::{collections::VecDeque, fmt, sync::Arc};

const MAX_ROOMS: usize = 8;
const MAX_WEIGHT: usize = 4 * 1024 * 1024;

// Estimate retained heap, including map keys and per-value slots. Never
// serialize a second copy just to compute the admission cost.
fn weight(v: &Value) -> usize {
    size_of::<Value>()
        + match v {
            Value::String(s) => s.capacity(),
            Value::Array(a) => a.iter().map(weight).sum(),
            Value::Object(m) => m.iter().map(|(k, v)| 64 + k.capacity() + weight(v)).sum(),
            _ => 0,
        }
}

// Current capabilities and delivery rules are still evaluated at read time.
// Keep just the fields needed for those decisions, not a second JSON tree.
pub(super) struct MessageInfo {
    pub(super) last_user: Value,
    latest: [Value; AGENTS.len()],
}

impl MessageInfo {
    pub(super) fn from_rows(data: &Value) -> Self {
        let latest = AGENTS.map(|agent| {
            rows(data)
                .iter()
                .rev()
                .find(|m| {
                    m["author"] == agent && !m["taskId"].is_string() && m["usage"].is_object()
                })
                .map(|m| fields(m, "model context"))
                .unwrap_or_default()
        });
        let last_user = Value::Array(
            rows(data)
                .iter()
                .rev()
                .find(|m| m["author"] == "user")
                .map(|m| fields(m, "author runId text taskId relayed error"))
                .into_iter()
                .collect(),
        );
        Self { last_user, latest }
    }

    pub(super) fn outputs(&self) -> impl Iterator<Item = (&'static str, &Value)> {
        AGENTS
            .into_iter()
            .zip(&self.latest)
            .filter(|(_, m)| m.is_object())
    }
}

struct Transcript {
    entries: Arc<str>,
    info: MessageInfo,
}

impl Transcript {
    fn new(data: &Value) -> Self {
        let info = MessageInfo::from_rows(data);
        // The source is an array produced by messages(). Store its encoded
        // elements once, without the brackets, for snapshots and SSE replay.
        // Serialize directly to a byte buffer, avoiding the Display adapter
        // on a cache miss. serde_json::Value contains only valid JSON data.
        let array = serde_json::to_string(data).expect("projected messages are JSON");
        let entries = Arc::from(&array[1..array.len() - 1]);
        Self { entries, info }
    }

    fn weight(&self) -> usize {
        self.entries.len()
            + weight(&self.info.last_user)
            + self.info.latest.iter().map(weight).sum::<usize>()
    }
}

#[derive(Default)]
pub(in crate::studio) struct Cache {
    entries: VecDeque<(String, Arc<Transcript>, usize)>,
    bytes: usize,
}

impl Cache {
    pub(in crate::studio) fn remove(&mut self, id: &str) {
        self.entries.retain(|(key, _, weight)| {
            if key == id {
                self.bytes -= weight;
                false
            } else {
                true
            }
        });
    }

    fn insert(&mut self, id: &str, transcript: Arc<Transcript>) {
        let bytes = transcript.weight() + id.len();
        if bytes > MAX_WEIGHT {
            return;
        }
        while self.bytes + bytes > MAX_WEIGHT || self.entries.len() >= MAX_ROOMS {
            let Some((_, _, old)) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= old;
        }
        self.bytes += bytes;
        self.entries.push_back((id.to_owned(), transcript, bytes));
    }
}

// A stream keeps its last projection for delta comparison. Subscribers share
// the same immutable prefix and own only the current mutable tail.
pub(in crate::studio::classic) struct Frame {
    history: Arc<Transcript>,
    pub(in crate::studio::classic) current: Value,
}

impl Frame {
    pub(in crate::studio::classic) fn read(s: &mut Studio, id: &str) -> Result<Self> {
        let r = room(s, id)?;
        let cached = s.transcripts.entries.iter().find(|entry| entry.0 == id);
        let history = cached
            .map(|entry| entry.1.clone())
            .unwrap_or_else(|| Arc::new(Transcript::new(&messages(id, r, r))));
        let current = super::current_view(s, id, r, &history.info);
        if cached.is_none() {
            s.transcripts.insert(id, history.clone());
        }
        Ok(Self { history, current })
    }

    pub(in crate::studio::classic) fn same_history(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.history, &other.history) || self.history.entries == other.history.entries
    }

    pub(in crate::studio::classic) fn encode(&self) -> Result<Encoded> {
        Encoded::join(&self.current, self.history.entries.clone()).map_err(|_| "STATE")
    }
}

// Journal entries keep a reference to the unchanged message bytes. Only a
// client that needs a snapshot (not a delta) flattens the three pieces.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::studio::classic) struct Encoded {
    head: Arc<str>,
    entries: Arc<str>,
    tail: Arc<str>,
}

impl Encoded {
    fn join(current: &Value, entries: Arc<str>) -> serde_json::Result<Self> {
        let mut head = Vec::new();
        let mut buf = vec![b'{'];
        for (index, (key, value)) in current
            .as_object()
            .expect("room view is an object")
            .iter()
            .enumerate()
        {
            if index > 0 {
                buf.push(b',');
            }
            serde_json::to_writer(&mut buf, key)?;
            buf.push(b':');
            if key == "messages" {
                buf.push(b'[');
                head = std::mem::take(&mut buf);
                for (i, pending) in rows(value).iter().enumerate() {
                    if !entries.is_empty() || i != 0 {
                        buf.push(b',');
                    }
                    serde_json::to_writer(&mut buf, pending)?;
                }
                buf.push(b']');
            } else {
                serde_json::to_writer(&mut buf, value)?;
            }
        }
        buf.push(b'}');
        let utf8 = |bytes| Arc::from(String::from_utf8(bytes).expect("JSON is UTF-8"));
        Ok(Self {
            head: utf8(head),
            entries,
            tail: utf8(buf),
        })
    }

    pub(in crate::studio::classic) fn len(&self) -> usize {
        self.head.len() + self.entries.len() + self.tail.len()
    }

    pub(in crate::studio::classic) fn flatten(&self) -> String {
        let mut text = String::with_capacity(self.len());
        text.push_str(&self.head);
        text.push_str(&self.entries);
        text.push_str(&self.tail);
        text
    }
}

impl fmt::Display for Encoded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.head)?;
        f.write_str(&self.entries)?;
        f.write_str(&self.tail)
    }
}

#[cfg(test)]
impl From<&str> for Encoded {
    fn from(text: &str) -> Self {
        Self {
            head: text.into(),
            entries: "".into(),
            tail: "".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn joined_json_preserves_field_order_escaping_and_empty_boundaries() {
        let tricky = json!({"text":"🧭\n[]\"},\"messages\":[", "nested":{"messages":[1]}});
        for saved in [json!([]), json!([tricky, null])] {
            let history = Transcript::new(&saved);
            for pending in [json!([]), json!([tricky, 2])] {
                let mut current = json!({"first":tricky, "messages":pending,"last":[tricky]});
                let encoded = Encoded::join(&current, history.entries.clone()).unwrap();
                let all: Vec<_> = rows(&saved).iter().chain(rows(&pending)).cloned().collect();
                current["messages"] = Value::Array(all);
                assert!(Arc::ptr_eq(&encoded.entries, &history.entries));
                assert_eq!(encoded.flatten(), current.to_string());
                assert_eq!(encoded.to_string(), current.to_string());
                assert_eq!(encoded.len(), current.to_string().len());
            }
        }
    }

    #[test]
    fn cache_bounds_room_count_and_estimated_heap_without_evicting_for_oversize_rows() {
        let mut cache = Cache::default();
        let rows = |bytes| Arc::new(Transcript::new(&json!([{"text":"x".repeat(bytes)}])));
        for i in 0..=MAX_ROOMS {
            cache.insert(&i.to_string(), rows(4));
        }
        assert_eq!(cache.entries.len(), MAX_ROOMS);
        assert_eq!(cache.entries.front().unwrap().0, "1");
        cache.insert("a", rows(MAX_WEIGHT / 2));
        cache.insert("b", rows(MAX_WEIGHT / 2));
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.bytes <= MAX_WEIGHT);
        cache.insert("oversize", rows(MAX_WEIGHT));
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries.front().unwrap().0, "b");
    }
}
