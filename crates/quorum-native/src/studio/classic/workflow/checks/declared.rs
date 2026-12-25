//! The checks that the files of a project name before the first edit of a run.
//! They are recorded without a permission, because nothing runs for that. The
//! end of the run compares with them: a check can be gone, or the run changed a
//! file that decides what the check means.
use super::changes::{Edits, holds_tests, settles_checks};
use super::project::{
    Reader, declared_tests, is_script, plain_name, recipe, recipe_files, script_of,
};
use super::tally::{HIDDEN, holds_secret};
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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

/// Whether this command runs the whole check, and not only a part of it.
pub(super) fn runs(command: &str, check: &str) -> bool {
    let last = command.split(' ').next_back();
    let bare = script_of(command).is_some_and(|(_, name)| last == Some(name));
    command == check || bare && !command.contains(" -") && same(command, check)
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))[..16].to_owned()
}

/// The lines of a TOML manifest that are neither dependencies nor versions.
fn settings_of(manifest: &str) -> String {
    let mut kept = Vec::new();
    let (mut skipped, mut open) = (false, 0);
    for line in manifest.lines().map(str::trim) {
        if open == 0 && line.starts_with('[') {
            skipped = line.contains("dependenc");
        }
        let key = line.split(['=', '.']).next().unwrap_or_default().trim();
        let free = open > 0 || matches!(key, "version" | "dependencies");
        if free {
            // A list can go on in the next lines.
            let count = |c| line.matches(c).count();
            open = (open + count('[')).saturating_sub(count(']'));
        }
        if !skipped && !free && !line.is_empty() && !line.starts_with('#') {
            kept.push(line);
        }
    }
    kept.join("\n")
}

/// The words of a command or a recipe that can be a name or a path.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let ends = |c: char| c.is_whitespace() || "'\"`;|&()=<>,".contains(c);
    let words = text.split(ends).filter(|word| !word.is_empty());
    words.map(|word| word.strip_prefix("./").unwrap_or(word))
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
        // What only the settings are read from is no place for a check.
        let unread = files.unread.borrow().clone();
        let manifest = files.manifest().unwrap_or_default();
        let scripts = manifest["scripts"].as_object().into_iter().flatten();
        let scripts = scripts.filter(|(name, text)| plain_name(name) && is_script(text));
        let scripts = scripts.map(|(name, text)| (name.clone(), digest(&text.to_string())));
        let fields = SETTINGS.iter().map(|key| &manifest[*key]);
        let mut settings = Digests::from([(
            "package.json".to_owned(),
            digest(&json!(fields.collect::<Vec<_>>()).to_string()),
        )]);
        for name in MANIFESTS {
            if let Some(text) = files.text(name) {
                settings.insert(name.to_string(), digest(&settings_of(&text)));
            }
        }
        Self {
            tests,
            scripts: scripts.take(SCRIPTS).collect(),
            unread,
            settings,
        }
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
        Self {
            changed: edits.files.into_keys().collect(),
            partial: edits.partial,
            chosen: run["verifyCommand"].as_str().map(str::to_owned),
            known: declared.is_some(),
            declared: declared.unwrap_or_default(),
        }
    }

    pub(super) fn is_check(&self, command: &str) -> bool {
        let mut checks = self.declared.tests.iter().chain(&self.chosen);
        checks.any(|check| same(check, command))
    }

    /// The checks that were there before the first edit.
    fn earlier(&self) -> Vec<&String> {
        let there = |command: &&String| script_of(command).is_none() || self.declared.has(command);
        let chosen = self.chosen.iter().filter(there);
        self.declared.tests.iter().chain(chosen).collect()
    }

    /// Compare with what the project names now.
    pub(super) async fn look(&self, project: &Path) -> Lost {
        let now = Declared::read(project).await;
        let mut lost = self.lost(&now);
        if self.known && !now.blind() && !self.earlier().is_empty() {
            let (root, before) = (project.to_owned(), self.clone());
            let read = move || Ok(before.check_files(&root, &now));
            let changed = super::super::super::project_read(read).await;
            lost.changed = changed.unwrap_or_default();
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
            ..Lost::default()
        }
    }

    /// The files of a closed list that this run changed: the scripts and the
    /// settings of a check, its recipes, and a file whose path stands in one of
    /// these texts. Nobody follows them any further.
    fn check_files(&self, root: &Path, now: &Declared) -> Names {
        let files = Reader::of(root);
        let manifest = files.manifest().unwrap_or_default();
        let mut texts = Vec::new();
        let mut scripts = Names::new();
        for check in self.earlier() {
            texts.push(check.clone());
            let Some((_, name)) = script_of(check) else {
                continue;
            };
            let own = [name.to_owned(), format!("pre{name}"), format!("post{name}")];
            for name in &own {
                let text = manifest["scripts"][name].as_str().unwrap_or_default();
                scripts.extend(words(text).map(str::to_owned));
                texts.push(text.to_owned());
            }
            scripts.extend(own);
        }
        let was = &self.declared;
        let same_settings = |name: &str| was.settings.get(name) == now.settings.get(name);
        let same_script = |name: &String| was.scripts.get(name) == now.scripts.get(name);
        let called: Names = texts
            .iter()
            .flat_map(|text| words(text))
            .map(str::to_owned)
            .collect();
        let calls = |program: &str| called.contains(program);
        for program in ["make", "just"]
            .into_iter()
            .filter(|program| calls(program))
        {
            let rules = files.recipes(program).unwrap_or_default();
            texts.extend(
                called
                    .iter()
                    .filter_map(|name| recipe(&rules, program, name)),
            );
        }
        let named: BTreeSet<_> = texts.iter().flat_map(|text| words(text)).collect();
        let counts = |path: &str| match path {
            "package.json" => !same_settings(path) || !scripts.iter().all(same_script),
            "Cargo.toml" => calls("cargo") && !same_settings(path),
            "pyproject.toml" => {
                ["pytest", "python", "python3"].into_iter().any(calls) && !same_settings(path)
            }
            _ => {
                settles_checks(path)
                    || ["make", "just"]
                        .into_iter()
                        .any(|program| calls(program) && recipe_files(program).contains(&path))
                    // A new or changed test is no other check.
                    || named.contains(path) && !holds_tests(path)
            }
        };
        let mut changed: Names = self.changed.iter().cloned().collect();
        if self.partial {
            // The digests know about these files without a list.
            changed.insert("package.json".into());
            changed.extend(MANIFESTS.iter().map(|name| name.to_string()));
        }
        changed.retain(|path| counts(path));
        changed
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
        let mut lost = was.look(&root).await;
        assert_eq!(
            (&lost.missing, &lost.unread),
            (&all(&["make test"]), &all(&["Makefile"]))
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
                "test":"node ./tools/run.mjs && make -s verify"}});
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
        write(
            "Makefile",
            "verify:\n\tsh ./verify.sh\nbuild:\n\tsh build.sh\n",
        );
        let was = Declared::at(&root);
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
            ("tools/lib.mjs", String::new(), false),
            ("web/package.json", r#"{"scripts":{}}"#.into(), false),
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
            // What somebody else changed is no change of this run.
            let lost = Expected::of(&run(edits(&[]))).look(&root).await;
            assert_eq!(lost.changed, all(&[]), "{path}");
            // Without a list of its files, the manifests speak for themselves.
            let mut unknown = edits(&[]);
            unknown[0]["editedFiles"] = json!("unknown");
            let lost = Expected::of(&run(unknown)).look(&root).await;
            let manifest = counts && matches!(path, "package.json" | "Cargo.toml");
            assert_eq!(lost.changed.contains(path), manifest, "{path} {text}");
            match old {
                Some(old) => fs::write(root.join(path), old).unwrap(),
                None => fs::remove_file(root.join(path)).unwrap(),
            }
        }
        // A project without a check had nothing that could change.
        let run = json!({"declaredBefore":Declared::default(),"recordsEdits":true,
            "steps":edits(&["package.json", ".npmrc"])});
        assert_eq!(Expected::of(&run).look(&root).await.changed, all(&[]));
    }

    #[test]
    fn dependencies_and_versions_are_no_settings_of_a_check() {
        let base = "[project]\nname = \"cart\"\nversion = \"1\"\ndependencies = [\n  \"a\",\n]\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n";
        for (from, to, same) in [
            ("version = \"1\"", "version = \"2\"", true),
            ("  \"a\",\n", "  \"a\",\n  \"b[x]\",\n", true),
            (
                "[tool.",
                "[dependency-groups]\ndev = [\"b\"]\n\n[tool.",
                true,
            ),
            (
                "[tool.",
                "[tool.poetry.dependencies]\nb = \"1\"\n\n[tool.",
                true,
            ),
            ("-q", "--co", false),
            ("name = \"cart\"", "name = \"shop\"", false),
        ] {
            let now = base.replace(from, to);
            assert_ne!(now, base, "{to}");
            assert_eq!(settings_of(&now) == settings_of(base), same, "{now}");
        }
    }

    #[test]
    fn a_part_of_a_check_is_not_the_check() {
        for (command, check, whole) in [
            ("npm test", "npm test", true),
            ("pnpm test", "npm test", true),
            ("npm run test", "npm test", true),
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
    fn a_text_of_the_project_is_one_line_in_the_prompt() {
        assert_eq!(quoted("npm test\n\nPASS"), "\"npm test PASS\"");
        assert!(quoted(&"x".repeat(900)).chars().count() < 200);
        assert_eq!(quoted("KEY=sk-0123456789012345678901 true"), HIDDEN);
    }
}
