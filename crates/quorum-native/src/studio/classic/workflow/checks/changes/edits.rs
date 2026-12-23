//! The files that a run changed, as each of its attempts recorded them.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct Edit {
    /// A for a new file, M for a changed and D for a deleted one.
    pub(in super::super) status: &'static str,
    /// It held changes that nobody had committed before the run touched it.
    pub(in super::super) earlier: bool,
}

#[derive(Debug, Default)]
pub(in super::super) struct Edits {
    pub(in super::super) files: BTreeMap<String, Edit>,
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
            let edit = Edit {
                status: match file["status"].as_str().or(file["after"].as_str()) {
                    Some("A" | "??") => "A",
                    Some("D" | " D") => "D",
                    _ => "M",
                },
                earlier: file["earlier"] == true,
            };
            self.add(path.to_owned(), edit);
        }
    }

    /// The first edit decides what the file was before the run.
    pub(super) fn add(&mut self, path: String, edit: Edit) {
        let edit = match self.files.get(&path) {
            Some(first) if first.status == "A" && edit.status == "D" => {
                self.files.remove(&path);
                return;
            }
            Some(first) => Edit {
                status: match edit.status {
                    _ if first.status == "A" => "A",
                    "D" => "D",
                    _ => "M",
                },
                earlier: first.earlier,
            },
            None => edit,
        };
        self.files.insert(path, edit);
    }

    pub(super) fn rows(&self) -> Vec<Value> {
        self.files
            .iter()
            .map(|(path, edit)| {
                let mut row = json!({"path":path,"status":edit.status});
                if edit.earlier {
                    row["earlier"] = json!(true);
                }
                row
            })
            .collect()
    }
}
