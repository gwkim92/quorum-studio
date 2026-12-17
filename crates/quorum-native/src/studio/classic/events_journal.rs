//! In-memory replay is confined to one installed host and one room. A stale
//! cursor, host restart, deletion or eviction falls back to the current room.
use super::rooms::Encoded;
use serde_json::{Value, json};
use std::{collections::VecDeque, fmt::Write};
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_EVENTS: usize = 100;

struct Item {
    seq: u64,
    room: String,
    data: Encoded,
}

pub(crate) struct Journal {
    items: VecDeque<Item>,
    bytes: usize,
    sequence: u64,
}
impl Default for Journal {
    fn default() -> Self {
        // Keep cursors within Number.MAX_SAFE_INTEGER for the web client.
        let sequence = (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1000) as u64;
        Self {
            items: Default::default(),
            bytes: 0,
            sequence,
        }
    }
}

impl Journal {
    pub(super) fn forget(&mut self, room: &str) {
        self.items.retain(|item| item.room != room);
        self.bytes = self.items.iter().map(|item| item.data.len()).sum();
    }

    pub(super) fn publish(
        &mut self,
        room: &str,
        data: Encoded,
        cursor: Option<u64>,
    ) -> (u64, Vec<(u64, Encoded)>) {
        let latest = self.items.iter().rev().find(|it| it.room == room);
        let seq = if let Some(current) = latest.filter(|it| it.data == data) {
            current.seq
        } else {
            self.sequence += 1;
            if data.len() > MAX_BYTES {
                self.forget(room);
                return (self.sequence, vec![]);
            }
            while self.items.len() >= MAX_EVENTS || self.bytes + data.len() > MAX_BYTES {
                let Some(old) = self.items.pop_front() else {
                    break;
                };
                self.bytes -= old.data.len();
            }
            self.bytes += data.len();
            self.items.push_back(Item {
                seq: self.sequence,
                room: room.to_owned(),
                data,
            });
            self.sequence
        };
        let replay = cursor
            .and_then(|since| {
                self.items
                    .iter()
                    .position(|it| it.room == room && it.seq == since)
            })
            .map(|i| {
                self.items
                    .iter()
                    .skip(i + 1)
                    .filter(|it| it.room == room)
                    .map(|it| (it.seq, it.data.clone()))
                    .collect()
            })
            .unwrap_or_default();
        (seq, replay)
    }
}

// Send a delta only if applying it to the old view reproduces the new view
// exactly. A task message may also be mirrored in the main channel.
pub(super) fn deltas(previous: &mut Value, room: &Value) -> Option<Vec<Value>> {
    if !previous["run"].is_object() || previous["run"]["id"] != room["run"]["id"] {
        return None;
    }
    let mut changes = Vec::new();
    fn compare(old: &mut Value, new: &Value, task: &Value, changes: &mut Vec<Value>) -> Option<()> {
        let a = old["messages"].as_array_mut()?;
        let b = new["messages"].as_array()?;
        if a.len() != b.len() {
            return None;
        }
        for (before, after) in a.iter_mut().zip(b) {
            if after["pending"] == true
                && after["id"].is_string()
                && before["id"] == after["id"]
                && before["text"] != after["text"]
            {
                before["text"] = after["text"].clone();
                changes.push(json!({"type":"stream","messageId":after["id"],"agent":after["author"],"text":after["text"],"taskId":task}));
            }
        }
        Some(())
    }
    compare(previous, room, &Value::Null, &mut changes)?;
    for (a, b) in previous["tasks"]
        .as_array_mut()?
        .iter_mut()
        .zip(room["tasks"].as_array()?)
    {
        compare(a, b, &b["id"], &mut changes)?;
    }
    (!changes.is_empty() && *previous == *room).then_some(changes)
}

pub(super) fn snapshot(out: &mut String, seq: u64, data: &Encoded) {
    let _ = writeln!(out, "id: {seq}\nevent: room\ndata: {data}\n");
    super::SENT.fetch_add(1, super::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_is_bounded_deduplicated_and_scoped() {
        let mut journal = Journal::default();
        let (first, _) = journal.publish("a", "v1".into(), None);
        let (other, _) = journal.publish("b", "private".into(), None);
        let (second, _) = journal.publish("a", "v2".into(), None);
        let (last, events) = journal.publish("a", "v3".into(), Some(first));
        assert_eq!(events, vec![(second, "v2".into()), (last, "v3".into())]);
        assert_eq!(
            journal.publish("a", "v3".into(), Some(other)),
            (last, vec![])
        );
        for i in 0..100 {
            journal.publish("a", i.to_string().as_str().into(), None);
        }
        assert_eq!(journal.items.len(), MAX_EVENTS);
        assert!(journal.publish("a", "end".into(), Some(first)).1.is_empty());
        journal.forget("a");
        assert_eq!(journal.bytes, 0);
    }
    #[test]
    fn deltas_update_both_channels_but_never_hide_other_changes() {
        let msg = json!({"pending":true,"id":"id","author":"anti","text":"a"});
        let before =
            json!({"messages":[msg],"run":{"id":"r"},"tasks":[{"id":"task","messages":[msg]}]});
        let mut now = before.clone();
        now["messages"][0]["text"] = json!("ab");
        now["tasks"][0]["messages"][0]["text"] = json!("ab");
        let result = deltas(&mut before.clone(), &now).unwrap();
        assert_eq!(result.len(), 2);
        assert!(result[0]["taskId"].is_null());
        assert_eq!(result[1]["taskId"], "task");
        now["name"] = json!("renamed");
        assert!(deltas(&mut before.clone(), &now).is_none());
    }
}
