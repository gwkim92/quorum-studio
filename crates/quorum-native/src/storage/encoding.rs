//! Canonical room bytes shared by the project file and its installed-host
//! mirror. Only a committed, ordered match is reusable. A streaming step can
//! change a sibling room between two durable edits, even without a new run.
use super::*;
use quorum_store::stringify;

// This is a retention limit for the whole host, not a limit on store size.
pub(super) const MAX_CACHED_BYTES: usize = 32 * 1024 * 1024;
pub(super) type Row = Arc<String>;

#[derive(Default)]
pub(super) struct Encoded {
    rows: Vec<Row>,
}

fn identical(old: &Value, new: &Value) -> bool {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((k, v), (key, value))| k == key && identical(v, value))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| identical(x, y))
        }
        _ => old == new,
    }
}

impl Encoded {
    fn cost(capacity: usize) -> usize {
        // Arc header, Vec slot, String header and owned capacity.
        capacity + std::mem::size_of::<String>() + 3 * std::mem::size_of::<usize>()
    }

    pub fn bytes(&self) -> usize {
        self.rows.iter().map(|s| Self::cost(s.capacity())).sum()
    }

    // No I/O or serialization under the shared group lock. Insist on
    // position as well as content so reorders go through full sync.
    pub fn reusable(&self, committed: &Value, incoming: &[Value]) -> Vec<Option<Row>> {
        let Some(old) = committed["rooms"].as_array() else {
            return vec![];
        };
        if old.len() != incoming.len() || self.rows.len() != old.len() {
            return vec![];
        }
        old.iter()
            .zip(incoming)
            .zip(&self.rows)
            .map(|((a, b), bytes)| identical(a, b).then(|| bytes.clone()))
            .collect()
    }

    pub fn prepare(incoming: &[Value], reuse: Vec<Option<Row>>, mut budget: usize) -> Self {
        let mut prior = reuse.into_iter();
        let mut rows = Vec::new();
        for room in incoming {
            let row = prior
                .next()
                .flatten()
                .unwrap_or_else(|| Arc::new(stringify(room)));
            let Some(left) = budget.checked_sub(Self::cost(row.capacity())) else {
                // Release partial candidates before building the full envelope.
                return Self::default();
            };
            budget = left;
            rows.push(row);
        }
        Self { rows }
    }

    pub fn single_edit(&self, prior: &Self) -> Option<usize> {
        if self.rows.len() != prior.rows.len() {
            return None;
        }
        let mut edits = self
            .rows
            .iter()
            .zip(&prior.rows)
            .enumerate()
            .filter(|(_, (a, b))| !Arc::ptr_eq(a, b));
        let (position, _) = edits.next()?;
        edits.next().is_none().then_some(position)
    }

    pub fn combined(members: &[Member]) -> Self {
        Self {
            rows: members
                .iter()
                .flat_map(|m| m.encoded.rows.iter().cloned())
                .collect(),
        }
    }

    pub fn envelope(&self, data: &Value) -> Result<String> {
        let fields = data.as_object().ok_or("INVALID_STORE")?;
        let rooms = data["rooms"].as_array().ok_or("INVALID_STORE")?;
        // JS sorts array-index keys ahead of named fields. Leave unusual
        // root envelopes to the complete canonical encoder.
        if rooms.len() != self.rows.len()
            || fields.contains_key("checksum")
            || fields
                .keys()
                .any(|k| k.as_bytes().first().is_some_and(u8::is_ascii_digit))
        {
            return crate::encode(data, false);
        }
        let mut body =
            String::with_capacity(self.rows.iter().map(|s| s.len() + 1).sum::<usize>() + 512);
        body.push('{');
        for (i, (key, value)) in fields.iter().enumerate() {
            if i != 0 {
                body.push(',');
            }
            body.push_str(&serde_json::to_string(key).map_err(|_| "INVALID_STORE")?);
            body.push(':');
            if key == "rooms" {
                body.push('[');
                for (j, row) in self.rows.iter().enumerate() {
                    if j != 0 {
                        body.push(',');
                    }
                    body.push_str(row);
                }
                body.push(']');
            } else {
                body.push_str(&stringify(value));
            }
        }
        body.push('}');
        crate::seal(data, body, false)
    }
}
