//! What moved while a run was checked, and what that means. A result counts for
//! the files it was measured on. When somebody else saves a file, the host
//! measures again. It never trusts the old result.
use super::*;
use crate::undo::{History, SourceState, Unreadable, Unsaved};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
mod edits;
mod kinds;
pub(super) use edits::{Edit, Edits};
pub(super) use kinds::holds_tests;
pub(crate) use kinds::{data, governs_checks, output};

// Nobody reads a longer list, and a run of that size can be anywhere.
const RECORDED: usize = 1000;
// Stored in place of the list when an attempt left no complete record. No
// later attempt turns it back into a list.
const UNKNOWN: &str = "unknown";
// How many of the files that were changed before a run are kept by name.
const NAMED: usize = 50;
// Somebody who saves a file does so during one run of a check, or during two. A
// file that moves in every run is written by the check.
const WRITTEN: u64 = 2;
const ALWAYS: u64 = 3;

/// Which files can change what a check or a reviewer of a run found. Without a
/// record of its edits all of them can, and none is known to be its own.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ground(Option<Arc<Known>>);

#[derive(Debug)]
struct Known {
    own: BTreeSet<String>,
    // What the user asked for. A note that it names is part of the work.
    request: String,
    // Data that the project's own check writes whenever it runs.
    written: BTreeSet<String>,
}

impl Ground {
    pub(crate) fn of(run: &Value) -> Self {
        Self(edited(run).map(|own| {
            let request = request(run);
            let mut written = moved_in_a_row(run, WRITTEN);
            written.retain(|path| data(path) && !request.contains(&kinds::file(path)));
            Arc::new(Known {
                own,
                request,
                written,
            })
        }))
    }

    /// Data that the project's own check writes itself. The check passes with
    /// each version of it, so nobody compares it.
    pub(crate) fn written(&self) -> &BTreeSet<String> {
        const NONE: &BTreeSet<String> = &BTreeSet::new();
        self.0.as_ref().map_or(NONE, |known| &known.written)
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
        if self.written().contains(path) {
            return false;
        }
        self.0.as_ref().is_none_or(|known| {
            known.own.contains(path) || !kinds::incidental(path) || self.named(&kinds::word(path))
        })
    }

    /// One name for the content of all files that count.
    pub(crate) fn revision(&self, state: &SourceState) -> String {
        state.revision_of(|path| self.counts(path))
    }

    /// The same with every note and picture. Only what programs leave behind
    /// is not part of it.
    pub(crate) fn saved_revision(&self, state: &SourceState) -> String {
        state.revision_of(|path| self.counts(path) || !kinds::output(path))
    }
}

/// The files that a run changed, or nothing if one of its attempts is unknown.
fn edited(run: &Value) -> Option<BTreeSet<String>> {
    let edits = Edits::of(run);
    (!edits.partial).then(|| edits.files.into_keys().collect())
}

/// Nothing but texts and pictures that no test looks at.
pub(crate) fn only_documents(run: &Value) -> bool {
    edited(run).is_some_and(|own| !own.is_empty() && own.iter().all(|path| kinds::document(path)))
}

/// Remember which files moved while the project's own check ran, and in how many
/// runs in a row.
pub(crate) fn note_writes(run: &mut Value, moved: &BTreeSet<String>) {
    let earlier = &run["checkWrites"];
    let runs = |path: &String| earlier[path].as_u64().unwrap_or(0) + 1;
    let counts = |path: &&String| kinds::built(path) || !output(path);
    let moved = moved.iter().filter(counts).take(RECORDED);
    let moved: serde_json::Map<_, _> = moved
        .map(|path| (path.clone(), json!(runs(path))))
        .collect();
    if !earlier.is_null() || !moved.is_empty() {
        run["checkWrites"] = moved.into();
    }
}

fn moved_in_a_row(run: &Value, runs: u64) -> BTreeSet<String> {
    let rows = run["checkWrites"].as_object().into_iter().flatten();
    let often = rows.filter(|(_, count)| count.as_u64() >= Some(runs));
    often.map(|(path, _)| path.clone()).collect()
}

/// Another run of the check would only move these files again.
pub(crate) fn always_written(run: &Value, files: &BTreeSet<String>) -> bool {
    let known = moved_in_a_row(run, ALWAYS);
    files.is_subset(&known)
}

fn writes(run: &Value, step: &Value) -> bool {
    run["write"] != false && step["role"] == "work" && step["write"] != false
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
pub(crate) struct SourceWatch {
    before: Option<std::result::Result<Arc<SourceState>, Unreadable>>,
    // Nothing for a review, and where Git cannot tell.
    unsaved: Option<Unsaved>,
}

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
            return Self {
                before: None,
                unsaved: None,
            };
        }
        let history = match edits {
            true => History::open(project).await.ok(),
            false => None,
        };
        let unsaved = match history {
            Some(history) => history.unsaved().await.ok(),
            None => None,
        };
        let before = match earlier {
            Some(state) => Ok(state),
            None => SourceState::read(project).await.map(Arc::new),
        };
        Self {
            before: Some(before),
            unsaved,
        }
    }

    pub(crate) fn began_with(&self) -> Option<&Arc<SourceState>> {
        self.before.as_ref()?.as_ref().ok()
    }

    /// Nobody knows what an attempt changed until it has ended. What had
    /// changed before the run is only known now.
    pub(crate) fn begin(&self, run: &mut Value, index: usize) {
        if self.before.is_none() || run["steps"][index]["role"] != "work" {
            return;
        }
        run["steps"][index]["editedFiles"] = json!(UNKNOWN);
        if run["priorChanges"].is_null() && run["recordsEdits"] == true {
            run["priorChanges"] = match &self.unsaved {
                Some(Unsaved { head, files }) => json!({"head":head,"count":files.len(),
                    "files":files.iter().take(NAMED).collect::<Vec<_>>()}),
                None => json!(UNKNOWN),
            };
        }
    }

    /// The files that a step changed in all of its attempts so far, as it was
    /// stored before this one began.
    pub(crate) async fn edits(&self, run: &Value, step: &Value, project: &Path) -> Value {
        let first = step["editedFiles"].is_null() && run["recordsEdits"] == true;
        let before = match &self.before {
            None => return step["editedFiles"].clone(),
            Some(Ok(before)) if first || step["editedFiles"].is_array() => before,
            Some(_) => return json!(UNKNOWN),
        };
        let Ok(after) = SourceState::read(project).await else {
            return json!(UNKNOWN);
        };
        let known = Edits::of(run).files;
        let mut files = Edits::default();
        files.read(rows(&step["editedFiles"]));
        for path in after.changed_since(before) {
            let status = match (before.contains(&path), after.contains(&path)) {
                (false, _) => "A",
                (_, false) => "D",
                _ => "M",
            };
            // What another step of this run left unsaved is no earlier change.
            let unsaved = self.unsaved.as_ref();
            let earlier = known.get(&path).map_or_else(
                || unsaved.is_some_and(|start| start.files.contains(&path)),
                |edit| edit.earlier,
            );
            files.add(path, Edit { status, earlier });
        }
        match files.rows() {
            files if files.len() <= RECORDED => Value::Array(files),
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
        match &self.before {
            None => Ok(None),
            Some(Err(entry)) => Err(entry.clone()),
            Some(Ok(before)) => {
                let now = SourceState::read(project).await?;
                Ok(Some((Moved::between(ground, before, &now), Arc::new(now))))
            }
        }
    }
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
            {"role":"work","write":true,"status":"done","editedFiles":changed},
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

        for name in ["api.js", "package.json", "latest-results.json"] {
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
        let mut run = run(Value::Null);
        let first = SourceWatch::start(&run, &run["steps"][0], &root, None).await;
        fs::write(root.join("cart.js"), "two").unwrap();
        fs::write(root.join("new.js"), "one").unwrap();
        fs::write(root.join("draft.js"), "one").unwrap();
        fs::remove_file(root.join("old.js")).unwrap();
        run["steps"][0]["editedFiles"] = first.edits(&run, &run["steps"][0], &root).await;
        assert_eq!(
            run["steps"][0]["editedFiles"],
            json!([{"path":"cart.js","status":"M"},{"path":"draft.js","status":"A"},
                {"path":"new.js","status":"A"},{"path":"old.js","status":"D"}])
        );
        let second = SourceWatch::start(&run, &run["steps"][0], &root, None).await;
        fs::write(root.join("new.js"), "two").unwrap();
        fs::write(root.join("README.md"), "two").unwrap();
        fs::remove_file(root.join("draft.js")).unwrap();
        assert_eq!(
            second.edits(&run, &run["steps"][0], &root).await,
            json!([{"path":"README.md","status":"M"},{"path":"cart.js","status":"M"},
                {"path":"new.js","status":"A"},{"path":"old.js","status":"D"}])
        );
    }

    #[tokio::test]
    async fn changes_from_before_the_run_are_told_apart() {
        let (_tmp, root) = project();
        for args in [
            &["init", "-q"][..],
            &["add", "-A"],
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "one",
            ],
        ] {
            crate::tools::git_bytes(&root, args, 1024).await.unwrap();
        }
        fs::write(root.join("cart.js"), "mine").unwrap();
        fs::write(root.join("notes.txt"), "mine").unwrap();
        let mut run = run(Value::Null);
        let first = SourceWatch::start(&run, &run["steps"][0], &root, None).await;
        first.begin(&mut run, 0);
        assert_eq!(run["steps"][0]["editedFiles"], UNKNOWN);
        assert_eq!(run["priorChanges"]["count"], 2);
        assert_eq!(
            run["priorChanges"]["files"],
            json!(["cart.js", "notes.txt"])
        );
        assert_eq!(run["priorChanges"]["head"].as_str().unwrap().len(), 40);
        run["steps"][0]["editedFiles"] = Value::Null;
        fs::write(root.join("cart.js"), "both").unwrap();
        fs::write(root.join("old.js"), "two").unwrap();
        run["steps"][0]["editedFiles"] = first.edits(&run, &run["steps"][0], &root).await;
        assert_eq!(
            run["steps"][0]["editedFiles"],
            json!([{"path":"cart.js","status":"M","earlier":true},{"path":"old.js","status":"M"}])
        );

        // The next step finds the same files unsaved. They belong to the run.
        let start = run["priorChanges"].clone();
        let next = SourceWatch::start(&run, &run["steps"][2], &root, None).await;
        next.begin(&mut run, 2);
        assert_eq!(run["priorChanges"], start);
        run["steps"][2]["editedFiles"] = Value::Null;
        for name in ["cart.js", "notes.txt", "old.js"] {
            fs::write(root.join(name), "three").unwrap();
        }
        assert_eq!(
            next.edits(&run, &run["steps"][2], &root).await,
            json!([{"path":"cart.js","status":"M","earlier":true},
                {"path":"notes.txt","status":"M","earlier":true},{"path":"old.js","status":"M"}])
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
        run["steps"][0]["editedFiles"] = first;
        let second = attempt(&run, "old.js").await;
        assert_eq!(second.as_array().unwrap().len(), 2);

        // An attempt that never reported back, or one of an earlier version.
        let watch = SourceWatch::start(&run, &run["steps"][0], &root, None).await;
        watch.begin(&mut run, 0);
        assert_eq!(attempt(&run, "cart.js").await, UNKNOWN);
        assert!(Ground::of(&run).0.is_none());
        run["steps"][0]["editedFiles"] = Value::Null;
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
