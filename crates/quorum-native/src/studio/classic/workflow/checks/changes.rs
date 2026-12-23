//! What moved while a run was checked, and what that means. A result counts for
//! the files it was measured on. When somebody else saves a file, the host
//! measures again. It never trusts the old result.
use super::*;
use crate::undo::{SourceState, Unreadable};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
mod kinds;
pub(crate) use kinds::governs_checks;
pub(super) use kinds::output;

// Nobody reads a longer list, and a run of that size can be anywhere.
const RECORDED: usize = 1000;
// Stored in place of the list when an attempt left no complete record. No
// later attempt turns it back into a list.
const UNKNOWN: &str = "unknown";

/// Which files can change what a check or a reviewer of a run found. Without a
/// record of its edits all of them can, and none is known to be its own.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ground(Option<Arc<Known>>);

#[derive(Debug)]
struct Known {
    own: BTreeSet<String>,
    // What the user asked for. A note that it names is part of the work.
    request: String,
}

impl Ground {
    pub(crate) fn of(run: &Value) -> Self {
        Self(edited(run).map(|own| {
            Arc::new(Known {
                own,
                request: request(run),
            })
        }))
    }

    fn named(&self, word: &str) -> bool {
        self.0
            .as_ref()
            .is_some_and(|known| known.request.contains(word))
    }

    fn owns(&self, path: &str) -> bool {
        self.counts(path)
            && self
                .0
                .as_ref()
                .is_some_and(|known| known.own.contains(path))
    }

    fn counts(&self, path: &str) -> bool {
        if kinds::leftover(path) {
            return self.named(&kinds::file(path));
        }
        self.0.as_ref().is_none_or(|known| {
            known.own.contains(path) || !kinds::incidental(path) || self.named(&kinds::word(path))
        })
    }

    /// One name for the content of all files that count.
    pub(crate) fn revision(&self, state: &SourceState) -> String {
        state.revision_of(|path| self.counts(path))
    }
}

/// The files that a run changed, or nothing if one of its attempts is unknown.
fn edited(run: &Value) -> Option<BTreeSet<String>> {
    if run["isolated"] == true {
        let files = run["mergedChanges"]["files"].as_array()?;
        return Some(paths(files).collect());
    }
    let mut files = BTreeSet::new();
    for step in rows(&run["steps"]).iter().filter(|step| writes(run, step)) {
        match &step["changed"] {
            Value::Array(list) => files.extend(paths(list)),
            Value::Null if run["recordsEdits"] == true => {}
            _ => return None,
        }
    }
    Some(files)
}

fn writes(run: &Value, step: &Value) -> bool {
    run["write"] != false && step["role"] == "work" && step["write"] != false
}

fn paths(list: &[Value]) -> impl Iterator<Item = String> {
    list.iter()
        .filter_map(|file| file["path"].as_str().map(str::to_owned))
}

fn request(run: &Value) -> String {
    let wishes = rows(&run["requirements"])
        .iter()
        .flat_map(|wish| [&wish["source"], &wish["criterion"]]);
    let tasks = rows(&run["steps"])
        .iter()
        .flat_map(|step| [&step["title"], &step["instruction"]]);
    [&run["text"]]
        .into_iter()
        .chain(wishes)
        .chain(tasks)
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
}

/// A run that starts now records what each of its attempts changes. Runs of
/// earlier versions did not, so nobody can tell their own files.
pub(crate) fn record_edits(run: &mut Value) {
    run["recordsEdits"] = json!(true);
}

/// The paths that changed between two moments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Moved {
    /// Files that the run changed itself.
    pub(crate) own: BTreeSet<String>,
    /// Other files that a check or a reviewer may have read.
    pub(crate) others: BTreeSet<String>,
    /// Notes, pictures, live databases and what programs leave behind.
    pub(crate) incidental: BTreeSet<String>,
    /// Those among the others that somebody must have edited: they were there
    /// before, and neither a build nor a new test explains the change.
    pub(crate) code: BTreeSet<String>,
}

impl Moved {
    pub(crate) fn between(ground: &Ground, before: &SourceState, after: &SourceState) -> Self {
        let mut moved = Self::default();
        for path in after.changed_since(before) {
            if ground.owns(&path) {
                moved.own.insert(path);
            } else if !ground.counts(&path) {
                moved.incidental.insert(path);
            } else {
                if before.contains(&path) && !kinds::governs_checks(&path) && !kinds::built(&path) {
                    moved.code.insert(path.clone());
                }
                moved.others.insert(path);
            }
        }
        moved
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.own.is_empty() && self.others.is_empty() && self.incidental.is_empty()
    }

    /// What somebody saved, and not only a program that ran.
    pub(crate) fn saved(&self) -> BTreeSet<String> {
        let mut files = self.all();
        files.retain(|path| !kinds::output(path));
        files
    }

    pub(crate) fn all(&self) -> BTreeSet<String> {
        [&self.own, &self.others, &self.incidental]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }
}

/// The checkout as one step found it. Only steps that edit or review the
/// project itself need one.
pub(crate) struct SourceWatch(Option<std::result::Result<Arc<SourceState>, Unreadable>>);

impl SourceWatch {
    /// A review that continues is compared with what it saw before.
    pub(crate) async fn start(
        run: &Value,
        step: &Value,
        project: &Path,
        earlier: Option<Arc<SourceState>>,
    ) -> Self {
        let edits = writes(run, step) && run["isolated"] != true;
        let reviews = step["role"] == "review" && run["requiresEdit"] == true;
        if run["demo"] == true || run["remote"] == true || !(edits || reviews) {
            return Self(None);
        }
        Self(Some(match earlier {
            Some(state) => Ok(state),
            None => SourceState::read(project).await.map(Arc::new),
        }))
    }

    /// Nobody knows what an attempt changed until it has ended.
    pub(crate) fn begin(&self, step: &mut Value) {
        if self.0.is_some() && step["role"] == "work" {
            step["changed"] = json!(UNKNOWN);
        }
    }

    /// The files that a step changed in all of its attempts so far, as it was
    /// stored before this one began.
    pub(crate) async fn edits(&self, run: &Value, step: &Value, project: &Path) -> Value {
        let first = step["changed"].is_null() && run["recordsEdits"] == true;
        let before = match &self.0 {
            None => return step["changed"].clone(),
            Some(Ok(before)) if first || step["changed"].is_array() => before,
            Some(_) => return json!(UNKNOWN),
        };
        let after = SourceState::read(project).await;
        match after.map(|after| merge(&step["changed"], before, &after)) {
            Ok(files) if files.len() <= RECORDED => Value::Array(files),
            _ => json!(UNKNOWN),
        }
    }

    /// The checkout now, and what moved since the step began. Nothing is known
    /// about either while one entry cannot be read.
    pub(crate) async fn look(
        &self,
        ground: &Ground,
        project: &Path,
    ) -> std::result::Result<Option<(Moved, Arc<SourceState>)>, Unreadable> {
        match &self.0 {
            None => Ok(None),
            Some(Err(entry)) => Err(entry.clone()),
            Some(Ok(before)) => {
                let now = SourceState::read(project).await?;
                Ok(Some((Moved::between(ground, before, &now), Arc::new(now))))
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
        json!({"recordsEdits":true,"text":"장바구니 합계를 고쳐 주세요.","steps":[
            {"role":"work","write":true,"status":"done","changed":changed},
            {"role":"work","write":false,"status":"done"},
            {"role":"work","write":true,"status":"waiting"},
            {"role":"review","write":false,"status":"running"}
        ]})
    }

    fn names(files: &BTreeSet<String>) -> Vec<&str> {
        files.iter().map(String::as_str).collect()
    }

    #[tokio::test]
    async fn only_notes_and_leftovers_do_not_count() {
        let (_tmp, root) = project();
        let ground = Ground::of(&run(json!([{"path":"cart.js","status":"M"}])));
        let start = state(&root).await;
        for name in ["README.md", "notes.md", "server.log"] {
            fs::write(root.join(name), "two").unwrap();
        }
        let saved = state(&root).await;
        assert_eq!(ground.revision(&start), ground.revision(&saved));
        let moved = Moved::between(&ground, &start, &saved);
        assert!(moved.own.is_empty() && moved.others.is_empty());
        assert_eq!(
            names(&moved.incidental),
            ["README.md", "notes.md", "server.log"]
        );

        for name in ["api.js", "package.json", "data.txt"] {
            fs::write(root.join(name), "new").unwrap();
            let now = state(&root).await;
            assert_ne!(ground.revision(&saved), ground.revision(&now));
            let moved = Moved::between(&ground, &saved, &now);
            assert!(moved.others.contains(name) && moved.code.is_empty());
        }
        let before = state(&root).await;
        fs::remove_file(root.join("cart.js")).unwrap();
        fs::write(root.join("old.js"), "two").unwrap();
        fs::write(root.join("package.json"), "two").unwrap();
        let moved = Moved::between(&ground, &before, &state(&root).await);
        assert_eq!(names(&moved.own), ["cart.js"]);
        assert_eq!(names(&moved.others), ["old.js", "package.json"]);
        assert_eq!(names(&moved.code), ["old.js"]);
    }

    #[tokio::test]
    async fn a_note_counts_when_the_user_asked_about_it() {
        let (_tmp, root) = project();
        let mut wanted = run(json!([]));
        wanted["requirements"] =
            json!([{"source":"설명","criterion":"Readme에 설치 방법이 있음","stepIds":[]}]);
        let ground = Ground::of(&wanted);
        let before = state(&root).await;
        fs::write(root.join("README.md"), "two").unwrap();
        fs::write(root.join("notes.md"), "two").unwrap();
        let moved = Moved::between(&ground, &before, &state(&root).await);
        assert_eq!(names(&moved.others), ["README.md"]);
        assert_eq!(names(&moved.incidental), ["notes.md"]);
    }

    #[tokio::test]
    async fn every_file_counts_when_the_edits_of_a_run_are_not_known() {
        let (_tmp, root) = project();
        let mut earlier_version = run(json!([]));
        earlier_version["recordsEdits"] = Value::Null;
        for unknown in [
            run(json!(UNKNOWN)),
            earlier_version,
            json!({"isolated":true}),
        ] {
            let ground = Ground::of(&unknown);
            let before = state(&root).await;
            fs::write(root.join("README.md"), uuid()).unwrap();
            fs::write(root.join("server.log"), uuid()).unwrap();
            let after = state(&root).await;
            assert_ne!(ground.revision(&before), ground.revision(&after));
            let moved = Moved::between(&ground, &before, &after);
            assert!(moved.own.is_empty());
            assert_eq!(names(&moved.others), ["README.md"]);
        }
        let copy = Ground::of(
            &json!({"isolated":true,"mergedChanges":{"files":[{"path":"cart.js","after":" M"}]}}),
        );
        assert!(copy.owns("cart.js") && !copy.owns("README.md"));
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

    #[tokio::test]
    async fn an_unrecorded_attempt_is_never_forgotten() {
        let (_tmp, root) = project();
        let mut run = run(Value::Null);
        let attempt = async |run: &Value, name: &str| {
            let watch = SourceWatch::start(run, &run["steps"][0], &root, None).await;
            fs::write(root.join(name), uuid()).unwrap();
            watch.edits(run, &run["steps"][0], &root).await
        };
        // The first attempt of a run that records its edits is known.
        let first = attempt(&run, "cart.js").await;
        assert_eq!(first, json!([{"path":"cart.js","status":"M"}]));
        run["steps"][0]["changed"] = first;
        let second = attempt(&run, "old.js").await;
        assert_eq!(second.as_array().unwrap().len(), 2);

        // An attempt that never reported back, or one of an earlier version.
        let watch = SourceWatch::start(&run, &run["steps"][0], &root, None).await;
        watch.begin(&mut run["steps"][0]);
        assert_eq!(attempt(&run, "cart.js").await, UNKNOWN);
        assert!(Ground::of(&run).0.is_none());
        run["steps"][0]["changed"] = Value::Null;
        run["recordsEdits"] = Value::Null;
        assert_eq!(attempt(&run, "cart.js").await, UNKNOWN);

        // More files than anybody could read.
        run["recordsEdits"] = json!(true);
        let watch = SourceWatch::start(&run, &run["steps"][0], &root, None).await;
        for i in 0..=RECORDED {
            fs::write(root.join(format!("{i}.js")), "new").unwrap();
        }
        let many = watch.edits(&run, &run["steps"][0], &root).await;
        assert_eq!(many, UNKNOWN);
    }
}
