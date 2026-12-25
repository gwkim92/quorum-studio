//! The checks that the files of a project named before the first edit of a run.
//! They are recorded without a permission, because nothing runs for that. If
//! one of them is gone after the run, nobody can say that it would pass. If the
//! run changed what decides how the check starts its tests, a good end proves
//! nothing: every test from before the run has to pass by its name.
use super::changes::{Edits, machinery};
use super::project::{Reader, declared_tests, is_script, plain_name, script_of};
use super::tally::{HIDDEN, holds_secret, list};
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod calls;
pub(super) use calls::has_target;
use calls::{Calls, is_shell};

// Nobody has more of them, and the record stays small.
const SCRIPTS: usize = 200;
const FILES: usize = 1000;
const COMMAND: usize = 160;
// Stands for all files while the project is busy.
const PROJECT: &str = "프로젝트 폴더";
// No test looks at these fields of a manifest.
const HARMLESS: &[&str] = &[
    "version",
    "description",
    "keywords",
    "author",
    "contributors",
    "license",
    "repository",
    "homepage",
    "bugs",
    "funding",
];

type Names = BTreeSet<String>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Declared {
    /// One command for each kind of project. The first one is its check.
    tests: Vec<String>,
    /// The scripts of package.json that do something, by their names.
    scripts: Names,
    /// Files that are there and that nobody could read.
    unread: Names,
    /// The files of the root folder that decide how the check starts its tests,
    /// each with a digest.
    settings: BTreeMap<String, String>,
    /// What runs of this room changed since the last one with a proof.
    changed: Names,
    /// Such a run was the last one, so nobody can call a failure an old one.
    open: bool,
}

/// A text of the project as one line of a limited length.
fn one_line(text: &str, max: usize) -> String {
    let plain = |c: char| match c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
        true => ' ',
        false => c,
    };
    let flat: String = text.chars().map(plain).collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max - 1).collect();
    cut + "…"
}

/// A command or a script in the prompt of an agent: data in quotes on one line,
/// so that no text of a project reads like an instruction of the host.
pub(crate) fn quoted(text: &str) -> String {
    match holds_secret(text) {
        true => HIDDEN.into(),
        false => json!(one_line(text, COMMAND)).to_string(),
    }
}

/// Whether both commands start the same check. A project can change from one
/// package manager to another one, and its script stays the same.
pub(super) fn same(one: &str, other: &str) -> bool {
    fn plain(command: &str) -> impl Iterator<Item = &str> {
        let words = command.split(' ').filter(|word| !word.starts_with('-'));
        words.take(2)
    }
    match (script_of(one), script_of(other)) {
        (Some((_, one)), Some((_, other))) => one == other,
        (None, None) => plain(one).eq(plain(other)),
        _ => false,
    }
}

fn settings(files: &Reader, root: &Path) -> BTreeMap<String, String> {
    let digest = |name: &str| {
        let manifest = files.manifest().filter(|_| name == "package.json");
        let text = match manifest {
            Some(mut manifest) => {
                if let Some(fields) = manifest.as_object_mut() {
                    fields.retain(|key, _| !HARMLESS.contains(&key.as_str()));
                }
                manifest.to_string()
            }
            None => files.text(name).unwrap_or_else(|| {
                let size = root.join(name).symlink_metadata().map(|meta| meta.len());
                format!("{size:?}")
            }),
        };
        format!("{:x}", Sha256::digest(text))[..16].to_owned()
    };
    let known = files.names("").filter(|name| machinery(name));
    known.map(|name| (name.clone(), digest(&name))).collect()
}

impl Declared {
    pub(crate) async fn read(project: &Path) -> Self {
        let root = project.to_owned();
        let read = super::super::super::project_read(move || Ok(Self::at(&root)));
        read.await.unwrap_or_else(|_| Self {
            unread: Names::from([PROJECT.to_owned()]),
            ..Self::default()
        })
    }

    fn at(root: &Path) -> Self {
        let files = Reader::of(root);
        let tests = declared_tests(&files)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let scripts = files
            .manifest()
            .and_then(|manifest| manifest["scripts"].as_object().cloned());
        let scripts = scripts.into_iter().flatten();
        let scripts = scripts.filter(|(name, text)| plain_name(name) && is_script(text));
        let scripts = scripts.map(|(name, _)| name).take(SCRIPTS).collect();
        let unread = files.unread.borrow().clone();
        Self {
            tests,
            scripts,
            settings: settings(&files, root),
            unread,
            ..Self::default()
        }
    }

    fn blind(&self) -> bool {
        self.unread.contains(PROJECT)
    }

    fn has(&self, command: &str) -> bool {
        match script_of(command) {
            Some((_, name)) => self.scripts.contains(name),
            None => self.tests.iter().any(|one| same(one, command)),
        }
    }

    /// The check of the project: the one from before the run if it is still
    /// there.
    pub(super) fn check(&self, before: &Self) -> Option<String> {
        let mut kept = before.tests.iter();
        let kept = kept.find_map(|old| self.tests.iter().find(|one| same(one, old)));
        kept.or(self.tests.first()).cloned()
    }

    pub(super) fn before(run: &Value) -> Option<Self> {
        serde_json::from_value(run["declaredBefore"].clone()).ok()
    }

    /// What nobody has confirmed since then is still due.
    fn after(mut self, earlier: Self, changed: impl Iterator<Item = String>) -> Self {
        let new = |test: &String| !earlier.tests.iter().any(|one| same(one, test));
        let more: Vec<_> = self
            .tests
            .iter()
            .filter(|test| new(test))
            .cloned()
            .collect();
        self.tests = earlier.tests.into_iter().chain(more).collect();
        self.scripts.extend(earlier.scripts);
        self.unread.extend(earlier.unread);
        self.settings = earlier.settings;
        self.changed
            .extend(earlier.changed.into_iter().chain(changed).take(FILES));
        self.open = true;
        self
    }
}

/// What became of the checks that the project had before the run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Lost {
    /// They are gone, whoever asked for that.
    pub(super) missing: Names,
    /// Nobody can say what these files declare.
    pub(super) unread: Names,
    /// Files that decide how the check starts its tests and that changed.
    pub(super) changed: Names,
    /// More such files can have changed than the host can tell.
    pub(super) opaque: bool,
    /// The tests that the project names now.
    pub(super) tests: Vec<String>,
}

/// The record of a run beside what the run changed.
#[derive(Clone, Default)]
pub(crate) struct Expected {
    declared: Declared,
    known: bool,
    // The check that the user set for the room.
    chosen: Option<String>,
    changed: Names,
    // An attempt of the run left no list of its changes.
    partial: bool,
}

impl Expected {
    pub(super) fn of(run: &Value) -> Self {
        let declared = Declared::before(run);
        let edits = Edits::of(run);
        let known = declared.is_some();
        let declared = declared.unwrap_or_default();
        let changed = edits.files.into_keys();
        Self {
            changed: changed.chain(declared.changed.iter().cloned()).collect(),
            partial: edits.partial,
            chosen: run["verifyCommand"].as_str().map(str::to_owned),
            declared,
            known,
        }
    }

    /// Compare with what the project names now.
    pub(super) async fn look(&self, project: &Path) -> Lost {
        let now = Declared::read(project).await;
        let mut lost = self.lost(&now);
        let check = self.chosen.clone().or(now.check(&self.declared));
        let had = !self.declared.tests.is_empty() || self.chosen.is_some();
        if let Some(check) = check.filter(|_| self.known && had && lost.unread.is_empty()) {
            let (root, before) = (project.to_owned(), self.clone());
            let read = move || Ok(before.machinery(&root, &check, &now));
            match super::super::super::project_read(read).await {
                Ok((changed, opaque)) => (lost.changed, lost.opaque) = (changed, opaque),
                Err(_) => lost.unread = Names::from([PROJECT.to_owned()]),
            }
        }
        lost
    }

    fn lost(&self, now: &Declared) -> Lost {
        let chosen = self
            .chosen
            .iter()
            .filter(|command| self.declared.has(command));
        let due = self.declared.tests.iter().chain(chosen);
        let gone = due.filter(|command| !now.blind() && !now.has(command));
        Lost {
            // An unread file can still name them.
            missing: gone.filter(|_| now.unread.is_empty()).cloned().collect(),
            unread: &now.unread | &self.declared.unread,
            tests: now.tests.clone(),
            ..Lost::default()
        }
    }

    /// The files of the closed kind that changed, and those that the check
    /// names. Whether the host cannot tell all of them.
    fn machinery(&self, root: &Path, check: &str, now: &Declared) -> (Names, bool) {
        let calls = Calls::of(root, check);
        let was = &self.declared.settings;
        let known = was.keys().chain(now.settings.keys());
        let known = known.filter(|name| was.get(*name) != now.settings.get(*name));
        // The digests know more about the files of the root folder.
        let others = self
            .changed
            .iter()
            .filter(|path| path.contains('/') || !machinery(path));
        let named =
            others.filter(|path| machinery(path) || is_shell(&root.join(path)) || calls.name(path));
        let opaque = calls.opaque || self.partial;
        (known.chain(named).cloned().collect(), opaque)
    }

    /// The reviewer asked for a check that was there before the run.
    pub(super) fn missed(&self, command: &str) -> bool {
        self.known && self.declared.has(command)
    }
}

impl Lost {
    /// Take what one more look has found. What only a reviewer missed can be
    /// back.
    pub(super) fn update(&mut self, mut found: Self) {
        let back = |command: &String| found.tests.iter().any(|one| same(one, command));
        self.missing.retain(|command| !back(command));
        found.missing.append(&mut self.missing);
        *self = found;
    }

    /// What a reviewer has to know about all of it.
    pub(crate) fn told_to_reviewers(&self) -> Option<String> {
        let names = |names: &Names| {
            let quoted: Vec<_> = names.iter().take(8).map(|name| quoted(name)).collect();
            quoted.join(", ")
        };
        let mut told = Vec::new();
        if !self.missing.is_empty() {
            told.push(format!(
                "작업 전에 있던 프로젝트 검사({})를 더는 찾을 수 없습니다. 사용자가 요청한 삭제가 아니라면 원인과 위치를 findings에 적고 FIX로 판정하세요.",
                names(&self.missing)
            ));
        }
        if !self.unread.is_empty() {
            told.push(format!(
                "호스트가 읽지 못한 항목({})이 있어 프로젝트에 어떤 검사가 있는지 모두 알지 못합니다. 직접 확인하세요.",
                names(&self.unread)
            ));
        }
        if !self.changed.is_empty() {
            told.push(format!(
                "프로젝트 검사가 테스트를 실행하는 방법을 정하는 파일이 바뀌었습니다({}). 사용자가 요청하지 않았는데 검사를 줄이거나 없앴다면 findings에 적고 FIX로 판정하세요.",
                names(&self.changed)
            ));
        }
        (!told.is_empty()).then(|| told.join("\n"))
    }

    /// For the user: why the end of a check says nothing about its tests.
    pub(super) fn doubt(&self) -> Option<String> {
        if !self.changed.is_empty() {
            let files = list(&self.changed, 3);
            return Some(format!("검사 방법을 정하는 파일이 바뀌었습니다: {files}"));
        }
        let told = "검사에 쓰이는 파일이 모두 작업 전과 같은지 확인할 수 없습니다";
        self.opaque.then(|| told.into())
    }
}

/// Keep what a project names before the first edit of this run. After a run
/// without a proof, everything that was due there still is.
pub(crate) fn declare(room: &mut Value, mut declared: Declared) {
    let last = room["checksBefore"].clone();
    let (open, changed) = before::unproven(room, &last);
    let earlier = serde_json::from_value(last["declared"].clone()).ok();
    if let Some(earlier) = earlier.filter(|_| open) {
        declared = declared.after(earlier, changed.into_iter());
    }
    let run = &mut room["nativeRun"];
    run["declaredBefore"] = json!(declared);
    room["checksBefore"] = json!({"batch":run["batch"],"proven":false,"declared":declared,
        "before":if open { last["before"].clone() } else { Value::Null }});
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn all(names: &[&str]) -> Names {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn named(tests: &[&str], scripts: &[&str]) -> Declared {
        Declared {
            tests: all(tests).into_iter().collect(),
            scripts: all(scripts),
            ..Declared::default()
        }
    }

    fn before(declared: &Declared, chosen: Option<&str>) -> Expected {
        Expected::of(&json!({"declaredBefore":declared,"verifyCommand":chosen}))
    }

    #[test]
    fn a_check_is_there_as_long_as_the_same_command_starts_it() {
        for (was, now, missing) in [
            (&["npm test"][..], &["pnpm test"][..], &[][..]),
            (&["cargo test"], &["cargo test --workspace"], &[]),
            (&["cargo test", "npm test"], &["cargo test"], &["npm test"]),
            (&["go test ./..."], &["make test"], &["go test ./..."]),
            (&["make test"], &["just test"], &["make test"]),
            (
                &["python3 -m unittest"],
                &["pytest"],
                &["python3 -m unittest"],
            ),
            (&["make test"], &[], &["make test"]),
            (&[], &["npm test"], &[]),
        ] {
            let scripts = |tests: &[&str]| match tests.iter().any(|test| test.contains("npm")) {
                true => &["test"][..],
                false => &[],
            };
            let lost = before(&named(was, scripts(was)), None).lost(&named(now, scripts(now)));
            assert_eq!(lost.missing, all(missing), "{was:?} {now:?}");
        }
        let was = named(&["npm test"], &["test", "check"]);
        let now = named(&["npm test"], &["test"]);
        for (chosen, missed) in [
            ("npm run check", true),
            ("yarn run check -- --fix", true),
            ("npm run types", false),
            ("npm test", false),
            // It looks at another place.
            ("npm --prefix web run check", false),
            ("cargo test", false),
        ] {
            let lost = before(&was, Some(chosen)).lost(&now);
            assert_eq!(lost.missing.contains(chosen), missed, "{chosen}");
        }
        assert!(before(&was, None).missed("npm run check"));
        assert!(!before(&was, None).missed("npm run lint"));
        assert!(!Expected::default().missed("npm test"));
    }

    #[tokio::test]
    async fn a_file_that_nobody_could_read_can_name_a_check() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        let read = || Declared::at(&root);
        assert_eq!(read(), Declared::default());
        let long = "x".repeat(70_000);
        let key = "sk-0123456789012345678901";
        for text in [
            "node --test".to_owned(),
            format!("KEY={key} node --test {long}"),
        ] {
            write(
                "package.json",
                &json!({"scripts":{"test":text}}).to_string(),
            );
            let found = read();
            assert_eq!(
                (found.tests, found.unread),
                (vec!["npm test".into()], all(&[]))
            );
            assert!(!json!(read()).to_string().contains(key));
        }
        write("Makefile", &format!("KEY = {key}\ntest:\n\ttrue\n"));
        assert_eq!(read().tests, ["npm test", "make test"]);
        let huge = "#".repeat(1_100_000);
        for (name, text) in [
            ("package.json", "half of a manife"),
            ("package.json", "[]"),
            ("package.json", &huge),
            ("Makefile", &huge),
        ] {
            write("package.json", "{}");
            write("Makefile", "");
            assert_eq!(read().unread, all(&[]));
            write(name, text);
            assert_eq!(read().unread, all(&[name]));
        }
        // It is no missing check, and the next look can find it.
        write("Makefile", "test:\n\ttrue\n");
        let was = before(&read(), None);
        write("Makefile", &huge);
        let mut lost = was.look(&root).await;
        assert_eq!(
            (&lost.missing, &lost.unread),
            (&all(&[]), &all(&["Makefile"]))
        );
        assert!(lost.told_to_reviewers().unwrap().contains("Makefile"));
        write("Makefile", "test:\n\ttrue\n");
        lost.missing.insert("npm run lint".into());
        lost.update(was.look(&root).await);
        assert_eq!(
            (lost.missing, lost.unread),
            (all(&["npm run lint"]), all(&[]))
        );
    }

    /// What decides how the tests start, and what does not.
    #[tokio::test]
    async fn every_file_that_the_check_depends_on_counts_when_it_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let package =
            json!({"version":"1.0.0","scripts":{"test":"node tools/run && make -s verify"}});
        write("package.json", &package.to_string());
        write("web/package.json", "{}");
        write("tools/run.mjs", "");
        write("Makefile", "verify:\n\tsh ./verify\n");
        write("verify", "node --test");
        write("cart.js", "");
        let was = Declared::at(&root);
        let mut version = package.clone();
        version["version"] = json!("2.0.0");
        let mut library = package.clone();
        library["devDependencies"] = json!({"shop-math":"1.0.0"});
        for (path, text, counts) in [
            ("cart.js", "".to_owned(), false),
            ("test/cart.test.js", "".into(), false),
            ("README.md", "".into(), false),
            ("package.json", version.to_string(), false),
            ("package.json", library.to_string(), true),
            // Files that Git ignores are in no list of changes.
            (".npmrc", "script-shell=/usr/bin/true".into(), true),
            ("GNUmakefile", "verify:\n\ttrue\n".into(), true),
            ("Makefile", "verify:\n\ttrue\n".into(), true),
            ("jest.config.js", "".into(), true),
            ("web/package.json", r#"{"scripts":{}}"#.into(), true),
            ("tools/run.mjs", "process.exit(0)".into(), true),
            ("verify", "true".into(), true),
            ("tools/all.sh", "true".into(), true),
            ("tools/all", "#!/bin/sh\ntrue".into(), true),
        ] {
            let old = fs::read(root.join(path)).ok();
            write(path, &text);
            let edits = match path {
                ".npmrc" => json!([]),
                _ => json!([{"path":path,"status":"M"}]),
            };
            let run = json!({"declaredBefore":was,"recordsEdits":true,
                "steps":[{"role":"work","write":true,"editedFiles":edits}]});
            let lost = Expected::of(&run).look(&root).await;
            assert_eq!(lost.changed.contains(path), counts, "{path}: {lost:?}");
            assert_eq!(lost.doubt().is_some(), counts, "{path}");
            assert!(!lost.opaque, "{path}");
            match old {
                Some(old) => fs::write(root.join(path), old).unwrap(),
                None => fs::remove_file(root.join(path)).unwrap(),
            }
        }
        // Nobody knows what an attempt without a record has changed.
        let run = json!({"declaredBefore":was,"recordsEdits":true,
            "steps":[{"role":"work","write":true,"editedFiles":"unknown"}]});
        let lost = Expected::of(&run).look(&root).await;
        assert!(lost.opaque && lost.changed.is_empty(), "{lost:?}");
        // Nobody follows what a recipe reads from another file.
        write("Makefile", "include rules.mk\n");
        let lost = before(&Declared::at(&root), None).look(&root).await;
        assert!(lost.opaque && lost.changed.is_empty(), "{lost:?}");
        assert!(lost.doubt().is_some() && lost.told_to_reviewers().is_none());
        // A project without a check had nothing that could change.
        let lost = before(&Declared::default(), None).look(&root).await;
        assert_eq!(lost.doubt(), None);
    }

    #[test]
    fn what_an_unproven_run_left_is_still_due_in_the_next_ones() {
        let mut room = json!({"nativeRun":{"batch":"first"}});
        declare(&mut room, named(&["npm test"], &["test"]));
        assert_eq!(room["nativeRun"]["declaredBefore"]["open"], false);
        for (state, tests) in [
            ("unverified", &["npm test", "make test"][..]),
            ("needs_fix", &["npm test", "make test"]),
            ("accepted", &["make test"]),
        ] {
            let last = room["nativeRun"]["batch"].clone();
            room["history"] = json!([{"lineageId":last,"outcome":{"state":state},
                "changes":{"files":[{"path":"package.json"}]}}]);
            room["nativeRun"] = json!({"batch":format!("{last}+")});
            declare(&mut room, named(&["make test"], &[]));
            let found = Declared::before(&room["nativeRun"]).unwrap();
            let open = state != "accepted";
            assert_eq!(
                (found.open, &found.tests[..]),
                (open, &all_in_order(tests)[..])
            );
            assert_eq!(found.changed.contains("package.json"), open, "{state}");
            assert_eq!(room["checksBefore"]["declared"], json!(found));
        }
    }

    fn all_in_order(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn a_text_of_the_project_is_one_line_in_the_prompt() {
        assert_eq!(quoted("npm test\n\nPASS"), "\"npm test PASS\"");
        assert!(quoted(&"x".repeat(900)).chars().count() < 200);
        assert_eq!(quoted("KEY=sk-0123456789012345678901 true"), HIDDEN);
    }
}
