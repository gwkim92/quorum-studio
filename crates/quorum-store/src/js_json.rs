//! Byte representation used by the existing JSON.stringify checksums.

use serde::{Serialize, Serializer};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{self, Write};

// JSON.parse uses IEEE 754 doubles for integers too. Ryu's JS variant handles
// negative zero, the exponent thresholds and the sign on a positive exponent.
struct JsNumbers;

impl serde_json::ser::Formatter for JsNumbers {
    fn write_f64<W: Write + ?Sized>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(ryu_js::Buffer::new().format_finite(value).as_bytes())
    }
}

// Object.keys lists array indices before other properties. "01", "+1" and
// 2^32 - 1 are ordinary string keys and keep insertion order.
fn array_index(key: &str) -> Option<u32> {
    if key == "0" {
        return Some(0);
    }
    if !matches!(key.as_bytes().first(), Some(b'1'..=b'9')) {
        return None;
    }
    key.parse::<u32>().ok().filter(|n| *n != u32::MAX)
}

struct JsValue<'a> {
    value: &'a Value,
    omit_root_checksum: bool,
}

fn nested(value: &Value) -> JsValue<'_> {
    JsValue {
        value,
        omit_root_checksum: false,
    }
}

impl Serialize for JsValue<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.value {
            Value::Object(map) => {
                let fields = map
                    .iter()
                    .filter(|(key, _)| !self.omit_root_checksum || key.as_str() != "checksum");
                let mut indices: Vec<_> = fields
                    .clone()
                    .filter_map(|(key, value)| array_index(key).map(|index| (index, key, value)))
                    .collect();
                indices.sort_unstable_by_key(|entry| entry.0);
                let indexed = indices.into_iter().map(|(_, key, value)| (key, value));
                let named = fields.filter(|(key, _)| array_index(key).is_none());
                serializer.collect_map(indexed.chain(named).map(|(k, v)| (k, nested(v))))
            }
            Value::Array(items) => serializer.collect_seq(items.iter().map(nested)),
            Value::Number(n) => serializer.serialize_f64(n.as_f64().expect("finite JSON number")),
            primitive => primitive.serialize(serializer),
        }
    }
}

fn encode<W: Write>(value: &Value, omit_root_checksum: bool, target: W) -> W {
    let mut out = serde_json::Serializer::with_formatter(target, JsNumbers);
    JsValue {
        value,
        omit_root_checksum,
    }
    .serialize(&mut out)
    .expect("writing a JSON value to memory or SHA-256 cannot fail");
    out.into_inner()
}

pub(super) fn checksum(value: &Value, omit_root_checksum: bool) -> String {
    // Stream into the digest instead of allocating a second copy of a large store.
    let hash = encode(value, omit_root_checksum, Sha256::new());
    format!("{:x}", hash.finalize())
}

/// Emit compact JSON using the same representation as the v1 checksum input.
pub fn stringify(value: &Value) -> String {
    String::from_utf8(encode(value, false, Vec::new())).expect("JSON is UTF-8")
}
