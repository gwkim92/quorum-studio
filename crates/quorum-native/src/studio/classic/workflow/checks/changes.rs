//! Which files a run changed itself, and what else moved while it was checked.
//! A result counts as long as the run's own files keep their content. Other
//! files may change at any time: people save notes and logs keep growing.
use super::*;
use crate::undo::{SourceState, Unreadable};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

// Beyond this number every file of the project counts as the run's own.
const RECORDED: usize = 1000;

/// The files that a run changed. Without a record every file counts.
#[derive(Clone, Debug, Default)]
pub(crate) struct OwnFiles(Option<Arc<BTreeSet<String>>>);

impl OwnFiles {
    pub(crate) fn of(run: &Value) -> Self {
        let record = if run["isolated"] == true {
            &run["mergedChanges"]["files"]
        } else {
            return Self::edited(rows(&run["steps"]));
        };
        Self(
            record
                .as_array()
                .map(|list| Arc::new(paths(list).collect())),
        )
    }

    fn edited(steps: &[Value]) -> Self {
        let mut files = BTreeSet::new();
        for step in steps
            .iter()
            .filter(|s| s["role"] == "work" && s["write"] == true)
        {
            match step["changed"].as_array() {
                Some(list) => files.extend(paths(list)),
                None if step["status"] == "waiting" => {}
                None => return Self(None),
            }
        }
        Self(Some(Arc::new(files)))
    }

    /// One name for the content of these files.
    pub(crate) fn revision(&self, state: &SourceState) -> String {
        match &self.0 {
            Some(files) => state.revision_of(files),
            None => state.revision().to_owned(),
        }
    }

    pub(crate) async fn current(&self, project: &Path) -> Option<String> {
        let state = SourceState::read(project).await.ok()?;
        Some(self.revision(&state))
    }

    fn contains(&self, path: &str) -> bool {
        self.0.as_ref().is_none_or(|files| files.contains(path))
    }
}

fn paths(list: &[Value]) -> impl Iterator<Item = String> {
    list.iter()
        .filter_map(|file| file["path"].as_str().map(str::to_owned))
}

/// The paths that changed between two moments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Moved {
    pub(crate) own: BTreeSet<String>,
    pub(crate) elsewhere: BTreeSet<String>,
}

impl Moved {
    pub(crate) fn between(own: &OwnFiles, before: &SourceState, after: &SourceState) -> Self {
        let (own, elsewhere) = after
            .changed_since(before)
            .into_iter()
            .partition(|path| own.contains(path));
        Self { own, elsewhere }
    }

    /// Somebody else saved a file, and nothing this run is responsible for.
    pub(crate) fn only_elsewhere(&self) -> bool {
        self.own.is_empty() && !self.elsewhere.is_empty()
    }
}

/// The checkout as one step found it. Only steps that edit or review the
/// project itself need one.
pub(crate) struct SourceWatch(Option<std::result::Result<SourceState, Unreadable>>);

impl SourceWatch {
    pub(crate) async fn start(run: &Value, step: &Value, project: &Path) -> Self {
        let edits = step["role"] == "work"
            && step["write"] == true
            && run["write"] == true
            && run["isolated"] != true;
        let reviews = step["role"] == "review" && run["requiresEdit"] == true;
        let wanted = run["demo"] != true && run["remote"] != true && (edits || reviews);
        Self(if wanted {
            Some(SourceState::read(project).await)
        } else {
            None
        })
    }

    /// The files that a step changed, together with those of its earlier
    /// attempts. Null when they are not known.
    pub(crate) async fn edits(&self, step: &Value, project: &Path) -> Value {
        let Some(Ok(before)) = &self.0 else {
            return Value::Null;
        };
        match SourceState::read(project).await {
            Ok(after) => Some(merge(&step["changed"], before, &after)),
            Err(_) => None,
        }
        .filter(|files| files.len() <= RECORDED)
        .map_or(Value::Null, Value::Array)
    }

    /// What moved since the step began, or the entry that cannot be read.
    pub(crate) async fn moved(
        &self,
        own: &OwnFiles,
        project: &Path,
    ) -> std::result::Result<Moved, Unreadable> {
        match &self.0 {
            None => Ok(Moved::default()),
            Some(Err(entry)) => Err(entry.clone()),
            Some(Ok(before)) => {
                let after = SourceState::read(project).await?;
                Ok(Moved::between(own, before, &after))
            }
        }
    }
}

fn merge(earlier: &Value, before: &SourceState, after: &SourceState) -> Vec<Value> {
    let mut files: BTreeMap<String, &str> = rows(earlier)
        .iter()
        .filter_map(|file| {
            let status = match file["status"].as_str()? {
                "A" => "A",
                "D" => "D",
                _ => "M",
            };
            Some((file["path"].as_str()?.to_owned(), status))
        })
        .collect();
    for path in after.changed_since(before) {
        let status = match (
            files.get(&path),
            before.contains(&path),
            after.contains(&path),
        ) {
            (Some(&"A"), _, false) => {
                files.remove(&path);
                continue;
            }
            (Some(&"A"), _, true) | (None, false, _) => "A",
            (_, _, false) => "D",
            _ => "M",
        };
        files.insert(path, status);
    }
    files
        .into_iter()
        .map(|(path, status)| json!({"path":path,"status":status}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn project() -> (tempfile::TempDir, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for name in ["cart.js", "README.md", "old.js"] {
            fs::write(root.join(name), "one").unwrap();
        }
        (tmp, root)
    }

    async fn state(root: &Path) -> SourceState {
        SourceState::read(root).await.unwrap()
    }

    fn run(changed: Value) -> Value {
        json!({"steps":[
            {"role":"work","write":true,"status":"done","changed":changed},
            {"role":"work","write":false,"status":"done"},
            {"role":"work","write":true,"status":"waiting"},
            {"role":"review","write":false,"status":"running"}
        ]})
    }

    #[tokio::test]
    async fn only_the_files_of_the_run_decide_whether_a_result_counts() {
        let (_tmp, root) = project();
        let own = OwnFiles::of(&run(json!([{"path":"cart.js","status":"M"}])));
        let before = state(&root).await;
        fs::write(root.join("README.md"), "two").unwrap();
        fs::write(root.join("notes.md"), "new").unwrap();
        let saved = state(&root).await;
        assert_eq!(own.revision(&before), own.revision(&saved));
        let moved = Moved::between(&own, &before, &saved);
        assert!(moved.only_elsewhere());
        assert_eq!(
            moved.elsewhere.iter().collect::<Vec<_>>(),
            ["README.md", "notes.md"]
        );

        fs::write(root.join("cart.js"), "two").unwrap();
        let edited = state(&root).await;
        assert_ne!(own.revision(&before), own.revision(&edited));
        let moved = Moved::between(&own, &before, &edited);
        assert!(!moved.only_elsewhere());
        assert_eq!(moved.own.iter().collect::<Vec<_>>(), ["cart.js"]);
        fs::remove_file(root.join("cart.js")).unwrap();
        assert_ne!(own.revision(&edited), own.revision(&state(&root).await));
    }

    #[tokio::test]
    async fn every_file_counts_when_the_edits_of_a_run_are_not_known() {
        let (_tmp, root) = project();
        for own in [
            OwnFiles::of(&run(Value::Null)),
            OwnFiles::of(&json!({"isolated":true})),
            OwnFiles::default(),
        ] {
            let before = state(&root).await;
            fs::write(root.join("README.md"), uuid()).unwrap();
            let after = state(&root).await;
            assert_ne!(own.revision(&before), own.revision(&after));
            assert!(!Moved::between(&own, &before, &after).own.is_empty());
        }
        let copy = OwnFiles::of(
            &json!({"isolated":true,"mergedChanges":{"files":[{"path":"cart.js","after":" M"}]}}),
        );
        assert!(copy.contains("cart.js") && !copy.contains("README.md"));
    }

    #[tokio::test]
    async fn a_step_that_continues_keeps_the_files_of_its_first_attempt() {
        let (_tmp, root) = project();
        let before = state(&root).await;
        fs::write(root.join("cart.js"), "two").unwrap();
        fs::write(root.join("new.js"), "one").unwrap();
        fs::write(root.join("draft.js"), "one").unwrap();
        fs::remove_file(root.join("old.js")).unwrap();
        let middle = state(&root).await;
        let first = Value::Array(merge(&Value::Null, &before, &middle));
        assert_eq!(
            first,
            json!([{"path":"cart.js","status":"M"},{"path":"draft.js","status":"A"},
                {"path":"new.js","status":"A"},{"path":"old.js","status":"D"}])
        );
        fs::write(root.join("new.js"), "two").unwrap();
        fs::write(root.join("README.md"), "two").unwrap();
        fs::remove_file(root.join("draft.js")).unwrap();
        assert_eq!(
            Value::Array(merge(&first, &middle, &state(&root).await)),
            json!([{"path":"README.md","status":"M"},{"path":"cart.js","status":"M"},
                {"path":"new.js","status":"A"},{"path":"old.js","status":"D"}])
        );
    }
}
