//! The checks that the files of a project name before the first edit of a run.
//! They are recorded without a permission, because nothing runs for that. The
//! end of the run compares with them: a check can be gone, or the run changed a
//! file that decides what the check means.
use super::changes::Edits;
use super::project::{Reader, declared_tests, is_script, plain_name, script_of, steps};
use super::tally::{HIDDEN, holds_secret};
use super::*;
use crate::source::hide_values;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
mod files;
mod manifest;
use files::Texts;

// Nobody has more of them, and the record stays small.
const SCRIPTS: usize = 200;
const COMMAND: usize = 160;
// Stands for all files while the project is busy.
const PROJECT: &str = "프로젝트 폴더";
// The fields of a package.json that a test program or Node.js itself reads.
const SETTINGS: &[&str] = &[
    "jest",
    "vitest",
    "mocha",
    "ava",
    "c8",
    "nyc",
    "type",
    "main",
    "imports",
    "workspaces",
];
// Their dependencies and versions decide nothing about a check.
const MANIFESTS: &[&str] = &["Cargo.toml", "pyproject.toml"];

type Names = BTreeSet<String>;
type Digests = BTreeMap<String, String>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Declared {
    /// One command for each kind of project. The first one is its check.
    tests: Vec<String>,
    /// The scripts of package.json that do something, each with a digest.
    scripts: Digests,
    /// Files that are there and that nobody could read.
    unread: Names,
    /// Digests of the settings in the manifests of the project folder.
    settings: Digests,
    /// The same for the manifests below it. None if Git cannot name them.
    members: Option<Digests>,
    /// Digests of the files that decide what the checks mean, also of those
    /// that Git ignores.
    files: Digests,
    /// The checks that are a step of another one, behind that one.
    #[serde(skip)]
    inside: Vec<[String; 2]>,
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

/// The script that this command starts and gives nothing else to do.
fn bare(command: &str) -> Option<&str> {
    let (_, name) = script_of(command)?;
    let mut words = command.split(' ').filter(|word| !word.is_empty());
    let long = matches!(words.nth(1), Some("run" | "run-script"));
    (words.count() == usize::from(long)).then_some(name)
}

/// Whether this command runs the whole check, and not only a part of it.
pub(super) fn runs(command: &str, check: &str) -> bool {
    command == check || bare(command).is_some() && same(command, check)
}

/// Whether both are one call. A file or an option makes it another one.
pub(super) fn same_call(one: &str, other: &str) -> bool {
    one == other || bare(one).is_some_and(|name| bare(other) == Some(name))
}

// The host has no secret of its own on the disk, so this key is as old as the
// process.
static KEY: LazyLock<[u8; 64]> = LazyLock::new(|| {
    let mut key = [0; 64];
    for part in key.chunks_exact_mut(16) {
        part.copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    key
});

/// A name for a command with a value that nobody stores. A short password could
/// be guessed from a plain digest, so this one has a key (HMAC). After a restart
/// it is no name of any command, and what waits for the command stays open.
pub(super) fn sealed(command: &str) -> Option<String> {
    let words: Vec<_> = command.split_ascii_whitespace().collect();
    let command = words.join(" ");
    let keyed = |pad: u8, text: &[u8]| {
        let hash = Sha256::new().chain_update(KEY.map(|byte| byte ^ pad));
        hash.chain_update(text).finalize()
    };
    (hide_values(&command) != command)
        .then(|| format!("{:x}", keyed(0x5c, &keyed(0x36, command.as_bytes()))))
}

/// One name for all commands that are the same call, without their text. It is a
/// digest, for the text of a long one is cut and one with a password has none.
pub(super) fn call(command: &str) -> Option<String> {
    let words: Vec<_> = command.split_whitespace().collect();
    let command = words.join(" ");
    let call = match bare(&command) {
        Some(script) => format!("script {script}"),
        None => format!("command {command}"),
    };
    let name = || sealed(&command).unwrap_or_else(|| digest(call));
    (!command.is_empty()).then(name)
}

fn fields(manifest: &Value) -> Vec<&Value> {
    SETTINGS.iter().map(|key| &manifest[*key]).collect()
}

fn digest(text: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(text))[..16].to_owned()
}

impl Declared {
    pub(crate) async fn read(project: &Path) -> Self {
        let root = project.to_owned();
        let read = super::super::super::project_read(move || Ok(Self::at(&root)));
        read.await.unwrap_or_else(|_| Self::nobody_knows())
    }

    /// The same with the files that its checks depend on. One of the checks can
    /// be the command from the settings of the room.
    pub(crate) async fn record(project: &Path, chosen: &Value) -> Self {
        let listed = files::manifests(project).await;
        let (root, chosen) = (project.to_owned(), chosen.as_str().map(str::to_owned));
        let read = super::super::super::project_read(move || {
            Ok(Self::with_files(&root, &chosen, listed.as_deref()))
        });
        read.await.unwrap_or_else(|_| Self::nobody_knows())
    }

    fn nobody_knows() -> Self {
        Self {
            unread: Names::from([PROJECT.to_owned()]),
            ..Self::default()
        }
    }

    fn with_files(root: &Path, chosen: &Option<String>, listed: Option<&[String]>) -> Self {
        let mut found = Self::at(root);
        let checks = found.checks(chosen);
        if !checks.is_empty() {
            let files = Reader::of(root);
            let texts = Texts::of(&files, &checks);
            let inside = checks.iter().flat_map(|outer| {
                let steps = steps(&files, outer);
                let inner = checks.iter().filter(move |one| steps.contains(one));
                inner.map(move |inner| [outer.to_string(), inner.to_string()])
            });
            let inside = inside.collect();
            found.files = texts.digests(&files);
            found.members = listed.map(|listed| texts.members(&files, listed));
            found.inside = inside;
        }
        found
    }

    fn at(root: &Path) -> Self {
        let files = Reader::of(root);
        let tests = declared_tests(&files)
            .into_iter()
            .map(str::to_owned)
            .collect();
        // What only the settings are read from is no place for a check.
        let unread = files.unread.borrow().clone();
        let manifest = files.manifest().unwrap_or_default();
        let scripts = manifest["scripts"].as_object().into_iter().flatten();
        let scripts = scripts.filter(|(name, text)| plain_name(name) && is_script(text));
        let scripts = scripts.map(|(name, text)| (name.clone(), digest(text.to_string())));
        let mut settings = Digests::from([(
            "package.json".to_owned(),
            digest(json!(fields(&manifest)).to_string()),
        )]);
        for name in MANIFESTS {
            if let Some(text) = files.text(name) {
                let kept = manifest::settings(&text).unwrap_or(text);
                settings.insert(name.to_string(), digest(kept));
            }
        }
        Self {
            tests,
            scripts: scripts.take(SCRIPTS).collect(),
            unread,
            settings,
            ..Self::default()
        }
    }

    /// The tests of the project and the command that the user set, if it starts
    /// something that is there.
    fn checks<'a>(&'a self, chosen: &'a Option<String>) -> Vec<&'a String> {
        let there = |command: &&String| script_of(command).is_none() || self.has(command);
        self.tests
            .iter()
            .chain(chosen.iter().filter(there))
            .collect()
    }

    fn blind(&self) -> bool {
        self.unread.contains(PROJECT)
    }

    fn has(&self, command: &str) -> bool {
        match script_of(command) {
            Some((_, name)) => self.scripts.contains_key(name),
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
}

/// What became of the checks that the project had before the run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Lost {
    /// Somebody has looked, so an empty list of tests means that there are none.
    pub(super) looked: bool,
    /// They are gone, whoever asked for that.
    pub(super) missing: Names,
    /// Nobody can say what these files declare.
    pub(super) unread: Names,
    /// Files that decide what a check means and that the run changed.
    pub(super) changed: Names,
    /// The tests that the project names now.
    pub(super) tests: Vec<String>,
    /// Those that are a step of another check, behind that one.
    pub(super) inside: Vec<[String; 2]>,
}

impl Lost {
    /// Nobody could look at the project, before the run or after it. What its
    /// checks mean is not known then.
    pub(super) fn blind(&self) -> bool {
        self.unread.contains(PROJECT)
    }
}

/// The record of a run beside what the run changed.
#[derive(Clone, Default)]
pub(crate) struct Expected {
    declared: Declared,
    known: bool,
    // The check that the user set for the room.
    chosen: Option<String>,
    changed: Names,
}

impl Expected {
    pub(super) fn of(run: &Value) -> Self {
        let declared = Declared::before(run);
        Self {
            changed: Edits::of(run).files.into_keys().collect(),
            chosen: run["verifyCommand"].as_str().map(str::to_owned),
            known: declared.is_some(),
            declared: declared.unwrap_or_default(),
        }
    }

    pub(super) fn is_check(&self, command: &str) -> bool {
        let mut checks = self.declared.tests.iter().chain(&self.chosen);
        checks.any(|check| same(check, command))
    }

    /// Compare with what the project names now. All of it is read in one step,
    /// so that nobody takes a failed look for a project without a change.
    pub(super) async fn look(&self, project: &Path) -> Lost {
        let listed = files::manifests(project).await;
        let (root, before) = (project.to_owned(), self.clone());
        let read = super::super::super::project_read(move || {
            let now = Declared::with_files(&root, &before.chosen, listed.as_deref());
            let changed = before.check_files(&root, &now);
            Ok((now, changed))
        });
        self.seen(read.await)
    }

    fn seen(&self, read: Result<(Declared, Names)>) -> Lost {
        let (now, changed) = read.unwrap_or_else(|_| (Declared::nobody_knows(), Names::new()));
        let mut lost = self.lost(&now);
        lost.changed = changed;
        if self.known && self.declared.blind() {
            lost.unread.insert(PROJECT.into());
        }
        lost
    }

    fn lost(&self, now: &Declared) -> Lost {
        let chosen = self.chosen.iter();
        let chosen = chosen.filter(|command| self.declared.has(command));
        let due = self.declared.tests.iter().chain(chosen);
        let gone = due.filter(|command| !now.blind() && !now.has(command));
        Lost {
            looked: true,
            missing: gone.cloned().collect(),
            unread: now.unread.clone(),
            tests: now.tests.clone(),
            inside: now.inside.clone(),
            ..Lost::default()
        }
    }

    /// The files of a closed list that are not the same as before the run: the
    /// scripts and the settings of a check, its recipes, and a file that one of
    /// these texts names as a part of the check. The digests tell about files at the top of
    /// the project and the named ones, the list of the run about other folders.
    fn check_files(&self, root: &Path, now: &Declared) -> Names {
        let was = &self.declared;
        let checks = was.checks(&self.chosen);
        if !self.known || checks.is_empty() {
            return Names::new();
        }
        let reader = Reader::of(root);
        let texts = Texts::of(&reader, &checks);
        let differs = |path: &&str| {
            let kept = was.settings.get(*path);
            kept != now.settings.get(*path) || kept.is_some_and(|kept| kept == files::UNKNOWN)
        };
        let same_script = |name: &String| was.scripts.get(name) == now.scripts.get(name);
        let manifest = |path: &&str| match *path {
            "package.json" => differs(path) || !texts.scripts.iter().all(same_script),
            "Cargo.toml" => texts.calls(&["cargo"]) && differs(path),
            _ => texts.calls(&["pytest", "python", "python3"]) && differs(path),
        };
        let manifests = ["package.json"].iter().chain(MANIFESTS);
        let manifests = manifests.copied().filter(manifest);
        let manifests: Names = manifests.map(str::to_owned).collect();
        let today = |rest: Option<&Digests>, path: &str| match path {
            PROJECT => rest?.get(path).cloned(),
            path => texts.digest(&reader, path),
        };
        let members = match &was.members {
            // A new one changes no check that was there.
            Some(was) => files::moved(was, |path| today(now.members.as_ref(), path)),
            // Only the run itself can tell.
            None => self.changed.clone(),
        };
        let members = members
            .into_iter()
            .filter(|path| path == PROJECT || texts.reads(path));
        let mut changed = files::moved(&was.files, |path| today(Some(&now.files), path));
        // With other texts a check can name a file that was always there.
        let same_texts =
            !manifests.contains("package.json") && !changed.iter().any(|path| texts.recipes(path));
        let new = now
            .files
            .keys()
            .filter(|path| texts.settle(path) || same_texts && texts.name(path));
        let own = self
            .changed
            .iter()
            .filter(|path| texts.settle(path) || texts.name(path));
        let new = new.chain(own).filter(|path| !was.files.contains_key(*path));
        changed.extend(new.cloned());
        changed.extend(manifests.into_iter().chain(members));
        changed
    }
}

impl Lost {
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
}

/// Keep what a project names before the first edit of this run.
pub(crate) fn declare(run: &mut Value, declared: &Declared) {
    run["declaredBefore"] = json!(declared);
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
            scripts: all(scripts)
                .into_iter()
                .map(|name| (name, String::new()))
                .collect(),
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
    }

    #[tokio::test]
    async fn a_file_that_nobody_could_read_can_name_a_check() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        let read = || Declared::at(&root);
        let empty = read();
        assert_eq!((empty.tests, empty.unread), (Vec::new(), all(&[])));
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
        // Nobody can find its check any more until the next look.
        write("Makefile", "test:\n\ttrue\n");
        let was = before(&read(), None);
        write("Makefile", &huge);
        let lost = was.look(&root).await;
        assert_eq!(
            (&lost.missing, &lost.unread),
            (&all(&["make test"]), &all(&["Makefile"]))
        );
        assert!(lost.told_to_reviewers().unwrap().contains("Makefile"));
        write("Makefile", "test:\n\ttrue\n");
        let lost = was.look(&root).await;
        assert_eq!((lost.missing, lost.unread), (all(&[]), all(&[])));
    }

    #[test]
    fn a_recipe_file_is_read_as_the_program_reads_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("project");
        fs::create_dir(&root).unwrap();
        let read = || {
            let found = Declared::at(&root);
            (found.tests, found.unread)
        };
        // A comment in an old encoding.
        let latin = b"# caf\xe9\ntest:\n\tnode --test\n";
        fs::write(root.join("Makefile"), latin).unwrap();
        assert_eq!(read(), (vec!["make test".into()], all(&[])));
        fs::remove_file(root.join("Makefile")).unwrap();
        // A folder of that name holds no recipes.
        fs::create_dir(root.join("makefile")).unwrap();
        assert_eq!(read(), (Vec::new(), all(&[])));
        fs::remove_dir(root.join("makefile")).unwrap();
        let link = |target: &Path| {
            let _ = fs::remove_file(root.join("Makefile"));
            std::os::unix::fs::symlink(target, root.join("Makefile")).unwrap();
        };
        fs::create_dir(root.join("build")).unwrap();
        fs::write(root.join("build/rules"), latin).unwrap();
        link(Path::new("build/rules"));
        assert_eq!(read(), (vec!["make test".into()], all(&[])));
        // Nobody reads anything outside of the project.
        fs::write(tmp.path().join("rules"), latin).unwrap();
        for target in [Path::new("../rules"), Path::new("missing")] {
            link(target);
            assert_eq!(read(), (Vec::new(), all(&["Makefile"])), "{target:?}");
        }
    }

    fn edits(files: &[&str]) -> Value {
        let files: Vec<_> = files
            .iter()
            .map(|path| json!({"path":path,"status":"M"}))
            .collect();
        json!([{"role":"work","write":true,"editedFiles":files}])
    }

    /// The closed list of the files that decide what a check means.
    #[tokio::test]
    async fn a_file_of_the_check_counts_if_this_run_changed_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let package = json!({"version":"1.0.0","dependencies":{"a":"1"},"jest":{"bail":1},
            "scripts":{"pretest":"npm run lint","lint":"eslint .","start":"node app",
                "test":"node --check src/cart.js && node ./tools/run.mjs && make -s verify"}});
        let with = |change: fn(&mut Value)| {
            let mut package = package.clone();
            change(&mut package);
            package.to_string()
        };
        let cargo = |version: &str, dependency: &str, rest: &str| {
            format!(
                "[package]\nname = \"cart\"\nversion = \"{version}\"\n\n[dependencies]\n{dependency}\n\n{rest}"
            )
        };
        write("package.json", &package.to_string());
        write("Cargo.toml", &cargo("1.0.0", "a = \"1\"", ""));
        write("tools/run.mjs", "");
        write("src/cart.js", "");
        write(
            "Makefile",
            "verify:\n\tsh ./verify.sh\nbuild:\n\tsh build.sh\n",
        );
        let was = Declared::with_files(&root, &None, None);
        assert_eq!(was.tests, ["npm test", "cargo test"]);
        let bare = cargo("2.0.0", "a = { version = \"2\" }\nb = \"1\"", "");
        let harness = cargo("1.0.0", "a = \"1\"", "[lib]\ntest = false\n");
        for (path, text, counts) in [
            ("cart.js", String::new(), false),
            ("README.md", String::new(), false),
            // A new or changed test is what a run should bring.
            ("test/cart.test.js", String::new(), false),
            (
                "package.json",
                with(|p| p["version"] = json!("2.0.0")),
                false,
            ),
            (
                "package.json",
                with(|p| p["dependencies"] = json!({"b":"1"})),
                false,
            ),
            (
                "package.json",
                with(|p| p["scripts"]["start"] = json!("node .")),
                false,
            ),
            (
                "package.json",
                with(|p| p["scripts"]["test"] = json!("true")),
                true,
            ),
            (
                "package.json",
                with(|p| p["scripts"]["pretest"] = json!("true")),
                true,
            ),
            (
                "package.json",
                with(|p| p["scripts"]["posttest"] = json!("true")),
                true,
            ),
            // The script of the check starts it by its name.
            (
                "package.json",
                with(|p| p["scripts"]["lint"] = json!("true")),
                true,
            ),
            (
                "package.json",
                with(|p| p["jest"] = json!({"bail":0})),
                true,
            ),
            ("package.json", with(|p| p["type"] = json!("module")), true),
            (
                "package.json",
                with(|p| p["workspaces"] = json!(["web"])),
                true,
            ),
            ("Cargo.toml", bare, false),
            ("Cargo.toml", harness, true),
            (".npmrc", "script-shell=/usr/bin/true".into(), true),
            ("tsconfig.json", "{}".into(), true),
            ("jest.config.js", String::new(), true),
            ("Makefile", "verify:\n\ttrue\n".into(), true),
            ("rules.mk", String::new(), true),
            ("tools/run.mjs", "process.exit(0)".into(), true),
            ("verify.sh", "true".into(), true),
            // Another recipe starts it, and nobody follows a file any further.
            ("build.sh", "true".into(), false),
            // The check looks at this one.
            ("src/cart.js", "export {};".into(), false),
            ("conftest.py", String::new(), false),
            ("tools/lib.mjs", String::new(), false),
        ] {
            let old = fs::read(root.join(path)).ok();
            write(path, &text);
            let run =
                |steps: Value| json!({"declaredBefore":was,"recordsEdits":true,"steps":steps});
            let lost = Expected::of(&run(edits(&[path]))).look(&root).await;
            assert_eq!(lost.changed.contains(path), counts, "{path} {text}");
            let told = lost.told_to_reviewers();
            assert_eq!(
                told.is_some_and(|told| told.contains(path)),
                counts,
                "{path}"
            );
            // The files at the top and the named ones speak for themselves, also
            // if an attempt left no list or Git ignores them.
            let mut unknown = edits(&[]);
            unknown[0]["editedFiles"] = json!("unknown");
            for steps in [edits(&[]), unknown] {
                let lost = Expected::of(&run(steps)).look(&root).await;
                assert_eq!(lost.changed.contains(path), counts, "{path} {text}");
            }
            match old {
                Some(old) => fs::write(root.join(path), old).unwrap(),
                None => fs::remove_file(root.join(path)).unwrap(),
            }
        }
        // A file in another folder is only known from the list.
        write("web/tsconfig.json", "{}");
        let run =
            |files: &[&str]| json!({"declaredBefore":was,"recordsEdits":true,"steps":edits(files)});
        for files in [&["web/tsconfig.json"][..], &[]] {
            let lost = Expected::of(&run(files)).look(&root).await;
            assert_eq!(lost.changed, all(files));
        }
        // What is as it was before the run has not changed.
        let lost = Expected::of(&run(&["Makefile", "tools/run.mjs"]))
            .look(&root)
            .await;
        assert_eq!(lost.changed, all(&[]));
        // A project without a check had nothing that could change.
        let run = json!({"declaredBefore":Declared::default(),"recordsEdits":true,
            "steps":edits(&["package.json", ".npmrc"])});
        assert_eq!(Expected::of(&run).look(&root).await.changed, all(&[]));
    }

    /// The files of a project after an edit, without a list of what it changed.
    fn changed(root: &Path, was: &Declared, chosen: Option<&str>) -> Names {
        let before = before(was, chosen);
        let now = Declared::with_files(root, &before.chosen, None);
        before.check_files(root, &now)
    }

    fn save(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn git(root: &Path, args: &[&str]) {
        let mut git = std::process::Command::new("git");
        let git = git.args(args).current_dir(root);
        assert!(git.status().unwrap().success());
    }

    /// What a run changed whose own list names these files.
    async fn seen(root: &Path, was: &Declared, own: &[&str]) -> Names {
        let run = json!({"declaredBefore":was,"recordsEdits":true,"steps":edits(own)});
        Expected::of(&run).look(root).await.changed
    }

    #[tokio::test]
    async fn every_manifest_that_git_knows_counts_like_the_one_at_the_top() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        // Nobody reads these lists.
        let top = |test: &str| {
            json!({"workspaces":["packages/**","{web,api}"],"scripts":{"test":test}}).to_string()
        };
        save(
            &root,
            "package.json",
            &top("npm test --workspaces && cargo test"),
        );
        let list = "[workspace]\nmembers = [ # all [\n  \"crates/{cart,pay}\"\n  , ]\n";
        save(&root, "Cargo.toml", list);
        let npm = json!({"version":"1.0.0","dependencies":{"a":"1"},"jest":{"bail":1},
            "scripts":{"start":"node .","test":"npm run unit","unit":"node --test"}});
        let cart = "[package]\nname = \"cart\"\nversion = \"1.0.0\"\n\n[dependencies]\na = \"1\"\n";
        let (deep, web) = ("packages/deep/cart/package.json", "web/package.json");
        let (fixture, pay) = ("tests/fixtures/app/package.json", "crates/pay/Cargo.toml");
        let strange = [
            "node_modules/a/package.json",
            "vendor/a/Cargo.toml",
            "out/package.json",
        ];
        for path in [deep, web, fixture, strange[0], strange[2]] {
            save(&root, path, &npm.to_string());
        }
        for path in [pay, "other/Cargo.toml", strange[1], "target/a/Cargo.toml"] {
            save(&root, path, cart);
        }
        save(&root, ".gitignore", "out/\n");
        git(&root, &["init", "-q"]);
        git(&root, &["add", "web", "crates", "vendor"]);
        let record = async || Declared::record(&root, &Value::Null).await;
        let was = record().await;
        assert_eq!(seen(&root, &was, &[]).await, all(&[]));
        let with = |change: fn(&mut Value)| {
            let mut npm = npm.clone();
            change(&mut npm);
            npm.to_string()
        };
        let harness = format!("{cart}\n[lib]\ntest = false\n");
        let broken = with(|p| p["scripts"]["test"] = json!("true"));
        for (path, text, counts) in [
            (deep, broken.clone(), true),
            (web, with(|p| p["scripts"]["unit"] = json!("true")), true),
            (web, with(|p| p["scripts"]["pretest"] = json!("true")), true),
            (web, with(|p| p["jest"] = json!({"bail":0})), true),
            (web, "{".into(), true),
            (web, with(|p| p["dependencies"] = json!({"b":"1"})), false),
            // Other files and programs start scripts by names that nobody follows.
            (
                web,
                with(|p| p["scripts"]["start"] = json!("node app")),
                true,
            ),
            // Nobody can tell whether a workspace holds it.
            (fixture, broken.clone(), true),
            (pay, harness.clone(), true),
            ("other/Cargo.toml", harness.clone(), true),
            (pay, format!("{cart}b = {{ version = \"1\" }}\n"), false),
            (pay, cart.replace("1.0.0", "2.0.0"), false),
            // A new one changes no check that was there.
            ("crates/new/Cargo.toml", harness.clone(), false),
            (strange[0], broken.clone(), false),
            (strange[1], harness.clone(), true),
            (strange[2], broken.clone(), false),
        ] {
            let old = fs::read_to_string(root.join(path)).ok();
            save(&root, path, &text);
            for own in [&[path][..], &[]] {
                let changed = seen(&root, &was, own).await;
                assert_eq!(changed.contains(path), counts, "{path} {text}");
                assert_eq!(changed.len(), usize::from(counts), "{changed:?}");
            }
            match old {
                Some(old) => save(&root, path, &old),
                None => fs::remove_file(root.join(path)).unwrap(),
            }
        }
        fs::remove_file(root.join(web)).unwrap();
        assert_eq!(seen(&root, &was, &[]).await, all(&[web]));
        save(&root, web, &npm.to_string());
        // Another text at the top changes none of the others.
        let more = "npm test --workspaces && npm run start && cargo test";
        save(&root, "package.json", &top(more));
        assert_eq!(seen(&root, &was, &[]).await, all(&["package.json"]));

        // Each counts for its own programs.
        save(&root, "package.json", &top("npm test --workspaces"));
        for (gone, changed) in [("Cargo.toml", deep), ("package.json", pay)] {
            let text = fs::read_to_string(root.join(gone)).unwrap();
            fs::remove_file(root.join(gone)).unwrap();
            let was = record().await;
            assert_eq!(was.tests.len(), 1, "{was:?}");
            save(&root, deep, &broken);
            save(&root, pay, &harness);
            assert_eq!(seen(&root, &was, &[]).await, all(&[changed]));
            save(&root, deep, &npm.to_string());
            save(&root, pay, cart);
            save(&root, gone, &text);
        }
    }

    // Also if Git ignores it or cannot be asked.
    #[tokio::test]
    async fn a_manifest_that_a_check_names_counts_without_its_dependencies() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (cart, test) = ("crates/cart/Cargo.toml", "cargo test --manifest-path");
        let scripts = json!({"scripts":{"test":format!("{test} {cart}")}});
        save(&root, "package.json", &scripts.to_string());
        save(&root, ".gitignore", "crates/\n");
        for with_git in [false, true] {
            if with_git {
                git(&root, &["init", "-q"]);
            }
            save(&root, cart, "[dependencies]\n");
            let was = Declared::record(&root, &Value::Null).await;
            save(&root, cart, "[dependencies]\na = \"1\"\n");
            assert_eq!(seen(&root, &was, &[]).await, all(&[]));
            save(&root, cart, "[dependencies]\n[lib]\ntest = false\n");
            assert_eq!(seen(&root, &was, &[]).await, all(&[cart]));
        }
    }

    #[tokio::test]
    async fn a_change_in_the_last_of_many_manifests_is_seen() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        save(
            &root,
            "package.json",
            r#"{"scripts":{"test":"npm test -ws"}}"#,
        );
        let path = |n: usize| format!("packages/{n:03}/package.json");
        let web = r#"{"scripts":{"test":"node --test"}}"#;
        for n in 0..=200 {
            save(&root, &path(n), web);
        }
        git(&root, &["init", "-q"]);
        let was = Declared::record(&root, &Value::Null).await;
        assert!(json!(was).to_string().len() < 20_000);
        let new = r#"{"dependencies":{"a":"1"},"scripts":{"test":"node --test"}}"#;
        for n in [199, 200] {
            save(&root, &path(n), new);
        }
        assert_eq!(seen(&root, &was, &[]).await, all(&[]));
        save(&root, &path(200), r#"{"scripts":{"test":"true"}}"#);
        assert_eq!(seen(&root, &was, &[]).await, all(&[PROJECT]));
        save(&root, &path(200), web);
        save(&root, &path(199), r#"{"scripts":{"test":"true"}}"#);
        assert_eq!(seen(&root, &was, &[]).await, all(&[&path(199)]));
    }

    #[tokio::test]
    async fn without_git_the_list_of_the_run_tells_about_the_manifests() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let web = "web/package.json";
        let own = [
            web,
            "web/Cargo.toml",
            "node_modules/a/package.json",
            "web/a.json",
        ];
        save(
            &root,
            "package.json",
            r#"{"scripts":{"test":"npm test -ws"}}"#,
        );
        save(&root, web, "{}");
        for known_before in [false, true] {
            if known_before {
                git(&root, &["init", "-q"]);
            }
            let was = Declared::record(&root, &Value::Null).await;
            if known_before {
                // The record tells more than any list, also without Git.
                fs::rename(root.join(".git"), root.join("gone")).unwrap();
                assert_eq!(seen(&root, &was, &own).await, all(&[]));
                save(&root, web, r#"{"scripts":{"test":"true"}}"#);
                assert_eq!(seen(&root, &was, &[]).await, all(&[web]));
                continue;
            }
            assert_eq!(seen(&root, &was, &own).await, all(&[web]));
            assert_eq!(seen(&root, &was, &[]).await, all(&[]));
        }
    }

    // A file that is gone, one that nobody can read and one that leads out of
    // the project are no files without a change.
    #[test]
    fn a_digest_tells_what_no_list_does() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("project");
        let write = |path: &str, text: &[u8]| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let test = "sh ci/run.sh --config=ci/set.json";
        write(
            "package.json",
            json!({"scripts":{"test":test}}).to_string().as_bytes(),
        );
        write("ci/run.sh", b"node --test # \xe9");
        write(".npmrc", b"");
        let was = Declared::with_files(&root, &None, None);
        let changes = || changed(&root, &was, None);
        assert_eq!(changes(), all(&[]));
        // Another byte in an old encoding is another text.
        write("ci/run.sh", b"node --test # \xe8");
        assert_eq!(changes(), all(&["ci/run.sh"]));
        write("ci/run.sh", b"node --test # \xe9");
        // It was named before it was there.
        write("ci/set.json", b"{}");
        assert_eq!(changes(), all(&["ci/set.json"]));
        fs::remove_file(root.join("ci/set.json")).unwrap();
        fs::remove_file(root.join(".npmrc")).unwrap();
        assert_eq!(changes(), all(&[".npmrc"]));
        std::os::unix::fs::symlink("../npmrc", root.join(".npmrc")).unwrap();
        assert_eq!(changes(), all(&[".npmrc"]));
        let linked = Declared::with_files(&root, &None, None);
        assert_eq!(changed(&root, &linked, None), all(&[]));
        // A script that names another file says so itself.
        write("ci/other.sh", b"");
        let other = json!({"scripts":{"test":"sh ci/other.sh"}}).to_string();
        write("package.json", other.as_bytes());
        assert_eq!(changed(&root, &linked, None), all(&["package.json"]));

        // The command from the settings has files of its own.
        write("ci/all.sh", b"one");
        let chosen = "sh ci/all.sh";
        let was = Declared::with_files(&root, &Some(chosen.into()), None);
        write("ci/all.sh", b"two");
        assert_eq!(changed(&root, &was, Some(chosen)), all(&["ci/all.sh"]));

        // The record stays small and holds no text.
        for n in 0..300 {
            write(&format!("rules-{n}.mk"), b"sk-0123456789012345678901");
        }
        let was = Declared::with_files(&root, &None, None);
        assert_eq!(was.files.len(), 201);
        assert!(!json!(was).to_string().contains("sk-0"));
        assert_eq!(changed(&root, &was, None), all(&[]));
        write("rules-99.mk", b"");
        assert_eq!(changed(&root, &was, None), all(&[PROJECT]));
    }

    #[test]
    fn a_failed_look_is_no_look_without_a_change() {
        let was = named(&["npm test"], &["test"]);
        let lost = before(&was, None).seen(Err("PROJECT_ACCESS"));
        assert!(lost.blind());
        assert_eq!((lost.missing, lost.changed), (all(&[]), all(&[])));
        // Nor does anybody know what was there if the first look failed.
        let now = || Ok((was.clone(), Names::new()));
        assert!(!before(&was, None).seen(now()).blind());
        let lost = before(&Declared::nobody_knows(), None).seen(now());
        assert!(lost.blind());
    }

    // What these programs read belongs to the checks that start them.
    #[test]
    fn the_settings_of_a_program_count_for_its_own_checks() {
        for (check, own, other) in [
            ("cargo test", ".cargo/config.toml", "conftest.py"),
            ("cargo test", ".cargo/config", "pom.xml"),
            ("python3 -m pytest", "conftest.py", ".cargo/config.toml"),
            ("pytest", "tests/conftest.py", "noxfile.py"),
            ("nox", "noxfile.py", "conftest.py"),
            ("mvn test", "pom.xml", "build.gradle"),
            ("./gradlew test", "build.gradle", "pom.xml"),
            ("gradle test", "build.gradle.kts", "Package.swift"),
            ("gradle test", "settings.gradle", "noxfile.py"),
            ("gradle test", "settings.gradle.kts", "noxfile.py"),
            ("gradle test", "gradle.properties", "noxfile.py"),
            ("swift test", "Package.swift", "build.gradle"),
            ("npx jest", "jest.setup.js", "src/setup.js"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let write = |path: &str, text: &str| {
                let path = root.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            };
            write(
                "package.json",
                &json!({"scripts":{"test":check}}).to_string(),
            );
            write(own, "one");
            write(other, "one");
            // The files of the other program can have a check of their own here.
            let files = Reader::of(&root);
            let tests = vec!["npm test".to_owned()];
            let was = Declared {
                files: Texts::of(&files, &[&tests[0]]).digests(&files),
                tests,
                ..Declared::at(&root)
            };
            write(own, "two");
            write(other, "two");
            assert_eq!(changed(&root, &was, None), all(&[own]), "{check}");
        }
    }

    #[test]
    fn a_part_of_a_check_is_not_the_check() {
        for (command, check, whole) in [
            ("npm test", "npm test", true),
            ("pnpm test", "npm test", true),
            ("npm run test", "npm test", true),
            ("npm t", "npm test", true),
            ("npm test test", "npm test", false),
            ("cargo test --locked", "cargo test --locked", true),
            ("npm test -- cart", "npm test", false),
            ("cargo test cart", "cargo test", false),
            ("go test ./cart", "go test ./...", false),
            ("npm run lint", "npm test", false),
        ] {
            assert_eq!(runs(command, check), whole, "{command}");
        }
    }

    #[test]
    fn one_call_has_several_spellings_and_no_file_or_option() {
        for (one, other, same) in [
            ("npm test", "npm test", true),
            ("npm test", "npm run test", true),
            ("npm test", "npm t", true),
            ("pnpm test", "yarn run test", true),
            ("cargo test --locked", "cargo test --locked", true),
            ("npm test", "npm test -- test/cart.test.js", false),
            ("pnpm test", "pnpm test -- cart", false),
            ("yarn test", "yarn test cart", false),
            ("npm test", "npm test -- --coverage", false),
            ("npm test", "npm run lint", false),
            ("cargo test", "cargo test cart", false),
            ("npm test", "", false),
            ("", "", true),
        ] {
            assert_eq!(same_call(one, other), same, "{one} {other}");
            assert_eq!(same_call(other, one), same, "{other} {one}");
        }
    }

    /// The room keeps this name, and a short password could be guessed from it.
    #[test]
    fn the_name_of_a_call_tells_no_value_of_its_command() {
        let plain = |command: &str| {
            let command = format!("command {command}");
            format!("{:x}", Sha256::digest(command))
        };
        let open = "npm test -- test/cart.test.js";
        assert_eq!(call(open).unwrap(), plain(open)[..16]);
        for secret in ["npm test -- --password=hunter2", "PIN_SECRET=1234 npm test"] {
            let name = call(secret).unwrap();
            assert_ne!(name[..16], plain(secret)[..16], "{secret}");
            let spaced = secret.replace(' ', "  ");
            assert_eq!(call(&spaced).as_ref(), Some(&name), "{secret}");
            assert_ne!(call(&format!("{secret}2")), Some(name), "{secret}");
        }
    }

    #[test]
    fn a_step_of_a_check_is_known_by_its_whole_line() {
        const UNIT: &str = "python3 -m unittest";
        let phony = format!(".PHONY: test\ntest:\n\t{UNIT}\n");
        let inside = |files: &[(&str, &str)]| {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            fs::write(root.join("test_cart.py"), "import unittest\n").unwrap();
            for (path, text) in files {
                fs::write(root.join(path), text).unwrap();
            }
            Declared::with_files(&root, &None, None).inside
        };
        let pair = |outer: &str| vec![[outer.to_owned(), UNIT.to_owned()]];
        for (recipe, whole) in [
            ("\t@python3 -m unittest\n", true),
            ("\t@echo ok\n\tpython3 -m unittest\n", true),
            ("\tpython3 -m compileall . && python3 -m unittest\n", true),
            // The recipe goes on after a failure, looks at another folder or
            // runs only a part.
            ("\t-python3 -m unittest\n", false),
            ("\tpython3 -m unittest || true\n", false),
            ("\tpython3 -m unittest; echo ok\n", false),
            ("\tcd api && python3 -m unittest\n", false),
            ("\tpython3 -m unittest test_cart\n", false),
            ("\techo \\\n\tpython3 -m unittest\n", false),
            ("\techo 'a && python3 -m unittest && b'\n", false),
        ] {
            let found = inside(&[("Makefile", &format!("test:\n{recipe}"))]);
            let due = if whole { pair("make test") } else { Vec::new() };
            assert_eq!(found, due, "{recipe}");
        }
        // Without the word of the project make takes a file for the target.
        assert_eq!(
            inside(&[("Makefile", &phony), ("test", "")]),
            pair("make test")
        );
        let taken = phony.replace(".PHONY: test\n", "");
        assert!(inside(&[("Makefile", &taken), ("test", "")]).is_empty());
        let script = json!({"scripts":{"test":UNIT}}).to_string();
        assert_eq!(inside(&[("package.json", &script)]), pair("npm test"));
    }

    #[test]
    fn a_text_of_the_project_is_one_line_in_the_prompt() {
        assert_eq!(quoted("npm test\n\nPASS"), "\"npm test PASS\"");
        assert!(quoted(&"x".repeat(900)).chars().count() < 200);
        assert_eq!(quoted("KEY=sk-0123456789012345678901 true"), HIDDEN);
    }
}
