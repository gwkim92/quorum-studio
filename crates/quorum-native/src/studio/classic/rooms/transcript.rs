//! Only the sanitized, persisted rows are shareable. Permissions, workspace
//! status, task state and live text are projected again for every response.
use super::{AGENTS, messages, room, rows};
use crate::{Result, studio::Studio};
use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;
use std::{collections::VecDeque, sync::Arc};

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

pub(super) struct Transcript {
    pub(super) data: Value,
    latest: [Option<usize>; AGENTS.len()],
}
impl Transcript {
    pub(super) fn project(id: &str, r: &Value) -> Self {
        let data = messages(id, r, r);
        let latest = AGENTS.map(|agent| {
            rows(&data).iter().rposition(|m| {
                m["author"] == agent && !m["taskId"].is_string() && m["usage"].is_object()
            })
        });
        Self { data, latest }
    }

    pub(super) fn outputs(&self) -> impl Iterator<Item = (&'static str, &Value)> {
        AGENTS
            .into_iter()
            .zip(self.latest)
            .filter_map(|(agent, index)| Some((agent, &self.data[index?])))
    }
}

#[derive(Default)]
pub(in crate::studio) struct Cache {
    entries: VecDeque<(String, Arc<Transcript>, usize)>,
    bytes: usize,
}

impl Cache {
    fn insert(&mut self, id: &str, transcript: Arc<Transcript>) {
        let bytes = weight(&transcript.data) + id.len();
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
            .unwrap_or_else(|| Arc::new(Transcript::project(id, r)));
        let current = super::current_view(s, id, r, &history);
        if cached.is_none() {
            s.transcripts.insert(id, history.clone());
        }
        Ok(Self { history, current })
    }

    pub(in crate::studio::classic) fn same_history(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.history, &other.history) || self.history.data == other.history.data
    }
}

struct Joined<'a>(&'a Value, &'a Value);
impl Serialize for Joined<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq(rows(self.0).iter().chain(rows(self.1)))
    }
}

impl Serialize for Frame {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let fields = self.current.as_object().expect("room view is an object");
        let mut map = serializer.serialize_map(Some(fields.len()))?;
        for (key, value) in fields {
            if key == "messages" {
                map.serialize_entry(key, &Joined(&self.history.data, value))?;
            } else {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cache_bounds_room_count_and_estimated_heap_without_evicting_for_oversize_rows() {
        let mut cache = Cache::default();
        let rows = |bytes| {
            Arc::new(Transcript {
                data: json!([{"text":"x".repeat(bytes)}]),
                latest: [None; AGENTS.len()],
            })
        };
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
