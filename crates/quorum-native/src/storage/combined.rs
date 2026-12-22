//! The host owns one committed snapshot per registered project. While holding
//! the group lock we can lend its rows to the aggregate without copying them.
use super::*;
use std::ops::Range;

pub(super) struct Member {
    project: PathBuf,
    pub file: PathBuf,
    latest: Option<Value>,
    pub(super) encoded: Encoded,
}

impl Member {
    pub fn new(project: &Path, file: PathBuf) -> Self {
        Self {
            project: project.to_owned(),
            file,
            latest: None,
            encoded: Encoded::default(),
        }
    }

    pub fn ready(&self) -> bool {
        self.latest.is_some()
    }

    pub fn rooms(&self) -> usize {
        let known = self.latest.as_ref();
        known.map_or(0, |data| data["rooms"].as_array().map_or(0, Vec::len))
    }

    pub fn reusable(&self, rooms: &[Value]) -> Vec<Option<encoding::Row>> {
        self.latest
            .as_ref()
            .map(|data| self.encoded.reusable(data, rooms))
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn remember(&mut self, data: &Value) {
        self.accept(data, Encoded::default());
    }

    pub fn accept(&mut self, data: &Value, encoded: Encoded) -> Option<String> {
        let edit = encoded.single_edit(&self.encoded);
        self.encoded = encoded;
        let prev = self.latest.get_or_insert(Value::Null);
        if let (Some(index), Some(old), Some(new)) = (edit, prev.as_object_mut(), data.as_object())
        {
            if old.keys().eq(new.keys()) {
                for ((key, before), after) in old.iter_mut().zip(new.values()) {
                    if key == "rooms" {
                        refresh(&mut before[index], &after[index]);
                    } else {
                        refresh(before, after);
                    }
                }
                return data["rooms"][index]["id"].as_str().map(str::to_owned);
            }
        }
        refresh(prev, data);
        None
    }
}

// A commit can include live progress from several rooms. Visit all of them
// but reuse unchanged allocations. JSON object equality ignores key order,
// which is significant to the Node-compatible store checksum.
fn refresh(cached: &mut Value, next: &Value) {
    match (cached, next) {
        (Value::Object(old), Value::Object(new)) if old.keys().eq(new.keys()) => {
            for (before, after) in old.values_mut().zip(new.values()) {
                refresh(before, after);
            }
        }
        (Value::Array(old), Value::Array(new)) => {
            old.truncate(new.len());
            for (before, after) in old.iter_mut().zip(new) {
                refresh(before, after);
            }
            old.extend_from_slice(&new[old.len()..]);
        }
        (before, after) => {
            if after.is_object() || before != after {
                *before = after.clone();
            }
        }
    }
}

struct Rows<'a> {
    source: &'a mut Value,
    rooms: Range<usize>,
    mail: Range<usize>,
}

pub(super) struct Combined<'a> {
    data: Value,
    borrowed: Vec<Rows<'a>>,
}

impl<'a> Combined<'a> {
    pub fn data(&self) -> &Value {
        &self.data
    }

    pub fn new(members: &'a mut [Member], mut originals: HashMap<PathBuf, Value>) -> Result<Self> {
        let mut view = Self {
            data: json!({"version":1,"projects":{},"nativeSources":{},"rooms":[],"sessionThreads":[]}),
            borrowed: Vec::with_capacity(members.len()),
        };
        for member in members {
            if let Some(mut original) = originals.remove(&member.file) {
                view.append(&member.project, &mut original)?;
            } else if let Some(source) = &mut member.latest {
                let (rooms, mail) = view.append(&member.project, source)?;
                view.borrowed.push(Rows {
                    source,
                    rooms,
                    mail,
                });
            } else {
                // An explicit export may precede the last project's first save.
                view.append(&member.project, &mut crate::load(&member.file)?)?;
            }
        }
        quorum_store::validate_data(&view.data).map_err(|_| "INVALID_STORE")?;
        Ok(view)
    }

    fn append(&mut self, project: &Path, data: &mut Value) -> Result<(Range<usize>, Range<usize>)> {
        let path = project.to_str().ok_or("PROJECT")?;
        if data["nativeProject"] != path {
            return Err("WRONG_PROJECT");
        }
        if data["nativePendingRoomMove"].is_object() {
            return Err("BUSY");
        }
        let mut prefs = data["projects"][path].clone();
        if !prefs.is_object() {
            prefs = json!({});
        }
        if let Some(name) = data["nativePreferences"]["projectName"]
            .as_str()
            .filter(|n| !n.is_empty())
        {
            prefs["name"] = json!(name);
        }
        self.data["projects"][path] = prefs;
        let mut manifest = json!({});
        let rooms = self.data["rooms"].as_array_mut().unwrap();
        let first = rooms.len();
        rooms.append(data["rooms"].as_array_mut().ok_or("INVALID_STORE")?);
        let end = rooms.len();
        let mail = self.data["sessionThreads"].as_array_mut().unwrap();
        let mail_first = mail.len();
        if let Some(list) = data.get_mut("sessionThreads").and_then(Value::as_array_mut) {
            mail.append(list);
        }
        let mail_end = mail.len();
        manifest["first"] = json!(first);
        manifest["mailFirst"] = json!(mail_first);
        for key in [
            "nativePreferences",
            "nextId",
            "recoveredAt",
            "recoveredBackupAt",
        ] {
            if let Some(value) = data.get(key) {
                manifest[key] = value.clone();
            }
        }
        manifest["end"] = json!(end);
        manifest["mailEnd"] = json!(mail_end);
        self.data["nativeSources"][folder_key(project)] = manifest;
        Ok((first..end, mail_first..mail_end))
    }
}

impl Drop for Combined<'_> {
    fn drop(&mut self) {
        // Reverse order keeps each range valid, even with non-borrowed
        // interrupted snapshots interleaved or an error halfway through.
        for rows in self.borrowed.drain(..).rev() {
            for (key, range) in [("rooms", rows.rooms), ("sessionThreads", rows.mail)] {
                if !range.is_empty() {
                    let src = self.data[key].as_array_mut().unwrap();
                    let dst = rows.source[key].as_array_mut().unwrap();
                    dst.extend(src.drain(range));
                }
            }
        }
    }
}
