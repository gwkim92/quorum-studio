//! The files that a run changed, as each of its attempts recorded them.
use super::*;

#[derive(Debug, Default)]
pub(in super::super) struct Edits {
    /// A for a new file, M for a changed and D for a deleted one.
    pub(in super::super) files: BTreeMap<String, &'static str>,
    /// One of the attempts left no record.
    pub(in super::super) partial: bool,
}

impl Edits {
    pub(in super::super) fn of(run: &Value) -> Self {
        let mut all = Self::default();
        if run["isolated"] == true {
            all.partial = !run["mergedChanges"]["files"].is_array();
            all.read(rows(&run["mergedChanges"]["files"]));
            return all;
        }
        for step in rows(&run["steps"]).iter().filter(|step| writes(run, step)) {
            match &step["editedFiles"] {
                Value::Array(list) => all.read(list),
                Value::Null if run["recordsEdits"] == true => {}
                _ => all.partial = true,
            }
        }
        all
    }

    pub(super) fn read(&mut self, list: &[Value]) {
        for file in list {
            let Some(path) = file["path"].as_str() else {
                continue;
            };
            let status = match file["status"].as_str().or(file["after"].as_str()) {
                Some("A" | "??") => "A",
                Some("D" | " D") => "D",
                _ => "M",
            };
            self.add(path.to_owned(), status);
        }
    }

    /// The first edit decides what the file was before the run.
    pub(super) fn add(&mut self, path: String, status: &'static str) {
        let status = match self.files.get(&path) {
            Some(&"A") if status == "D" => {
                self.files.remove(&path);
                return;
            }
            Some(&"A") => "A",
            Some(_) if status == "D" => "D",
            Some(_) => "M",
            None => status,
        };
        self.files.insert(path, status);
    }

    pub(super) fn rows(&self) -> Vec<Value> {
        let row = |(path, status): (&String, &&str)| json!({"path":path,"status":status});
        self.files.iter().map(row).collect()
    }
}
