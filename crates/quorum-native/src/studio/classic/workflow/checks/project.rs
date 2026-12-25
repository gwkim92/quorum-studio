//! The project's own check: what one result of it means.
use super::table::Outcome;
use super::tally::Tally;
use super::*;
use crate::terminal::Checked;
use std::{cell::RefCell, collections::BTreeSet};

// A manifest or a file with recipes is never larger in practice.
const LARGEST: u64 = 1024 * 1024;

/// The result of one execution as it is stored with a run. A command without a
/// report of its tests is judged by its exit code alone.
pub(crate) fn check_result(command: &str, checked: &Checked, compared: Option<&Compared>) -> Value {
    let mut result = json!({"command":command,"exitCode":checked.exit,"at":now(),
        "durationMs":checked.ms});
    let report = &checked.report;
    let green = checked.exit == Some(0);
    let tally = Tally {
        compared: compared.cloned().unwrap_or_default(),
        missed: checked.missed.clone(),
        ..Tally::of(report, true, false)
    };
    if !report.is_null() && report["format"] != "opaque" {
        let [passed, skipped, failed] =
            [tally.passed, tally.skipped, tally.failed].map(|count| count.unwrap_or(0));
        let complete = green && passed > 0 && skipped == 0 && failed == 0;
        result["tests"] = json!({"passed":passed,"skipped":skipped,"failed":failed,
            "complete":complete});
    }
    result["ok"] = json!(green);
    let status = match compared.map(|compared| compared.outcome) {
        None => verification_status(&result).unwrap_or("not_run"),
        Some(outcome) => {
            result["outcome"] = json!(outcome);
            match outcome {
                Outcome::Passed | Outcome::Old => "passed",
                Outcome::New => "failed",
                Outcome::Unclear | Outcome::Unusable | Outcome::Empty => "not_run",
            }
        }
    };
    result["ok"] = json!(status == "passed");
    result["status"] = json!(status);
    let reason = tally.reason();
    let mut notes = compared.map(Compared::notes).unwrap_or_default();
    notes.extend(tally.missed.filter(|text| reason.as_ref() != Some(text)));
    if let Some(reason) = reason {
        result["detail"] = json!(reason);
    }
    if !notes.is_empty() {
        result["notes"] = json!(notes);
    }
    if let Some(told) = compared.and_then(Compared::explained) {
        result["beforeTheRun"] = told;
    }
    result
}

/// What kept a check from running to its end.
#[derive(Clone)]
pub(crate) struct Hindrance {
    pub(crate) cause: &'static str,
    pub(crate) reason: String,
    /// The host has no answer yet, so its permission still helps.
    pub(super) untried: bool,
}

impl Hindrance {
    /// None if the error has nothing to do with the check.
    pub(crate) fn of(command: &str, code: &str, limit_seconds: u64) -> Option<Self> {
        let program = command.split(' ').next().unwrap_or_default();
        let (cause, reason) = match code {
            "TIMEOUT" => {
                let limit = duration(limit_seconds);
                let mut reason = format!("제한 시간 {limit} 안에 끝나지 않았습니다.");
                if limit_seconds < limit::LONGEST * 60 {
                    reason.push_str(" 세션 설정에서 제한 시간을 늘릴 수 있습니다.");
                }
                ("timeout", reason)
            }
            "CLI_MISSING" => (
                "tests_unavailable",
                crate::terminal::no_program(&[program.to_owned()]),
            ),
            "CLI_START" | "CLI_EXIT" | "WRONG_PROJECT" => {
                ("tests_unavailable", "검사를 시작하지 못했습니다.".into())
            }
            NO_SCRIPT => {
                let (_, script) = script_of(command)?;
                (
                    "tests_unavailable",
                    format!("package.json에 실행할 {script} 스크립트가 없습니다."),
                )
            }
            _ => return None,
        };
        Some(Self {
            cause,
            reason,
            untried: false,
        })
    }

    /// A reviewer ran it in a shell that can only read, which alone makes many
    /// tests fail.
    pub(crate) fn read_only() -> Self {
        Self {
            cause: "tests_unavailable",
            reason: "코덱이 읽기 전용 셸에서 실행했지만 통과하지 못했습니다.".into(),
            untried: true,
        }
    }

    /// The project names no command that runs its tests.
    pub(super) fn undeclared() -> Self {
        Self {
            cause: "tests_unavailable",
            reason: "프로젝트 폴더에서 테스트 명령을 찾지 못했습니다.".into(),
            untried: false,
        }
    }

    /// The result belongs to other versions of these files.
    pub(crate) fn moved(files: impl IntoIterator<Item = String>) -> Self {
        let files: Vec<_> = files.into_iter().take(3).collect();
        Self {
            cause: "source_changed",
            reason: format!(
                "검사하는 동안이나 그 뒤에 {} 파일이 바뀌었습니다.",
                files.join(", ")
            ),
            untried: true,
        }
    }

    /// The host cannot say how the check ended.
    pub(crate) fn unknown() -> Self {
        Self {
            cause: "tests_unavailable",
            reason: "실행한 결과를 확인하지 못했습니다.".into(),
            untried: false,
        }
    }

    /// The result as it is stored with the run.
    pub(crate) fn stored(self, command: &str) -> Value {
        json!({"command":command,"exitCode":null,"at":now(),"ok":false,"status":"not_run",
            "timedOut":self.cause == "timeout","detail":self.reason})
    }
}

fn duration(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds}초"),
        (minutes, 0) => format!("{minutes}분"),
        (minutes, seconds) => format!("{minutes}분 {seconds}초"),
    }
}

/// The check that judges a run: the one that the user chose for the room, or
/// else the one of the project.
pub(crate) async fn known_check(run: &Value, project: &Path) -> Option<String> {
    if let Some(command) = run["verifyCommand"].as_str() {
        return Some(command.to_owned()).filter(|command| verification_command(command));
    }
    current_test(run, project).await
}

/// The tests of the project. The check that it had before the run stays its
/// check, also if the run gave it another one.
pub(crate) async fn current_test(run: &Value, project: &Path) -> Option<String> {
    let now = declared::Declared::read(project).await;
    now.check(&declared::Declared::before(run).unwrap_or_default())
        .filter(|command| verification_command(command))
}

/// The error of a command whose script is not there, so that nothing of the
/// project has failed.
pub(crate) const NO_SCRIPT: &str = "NO_SCRIPT";

/// Whether the command only starts a script of package.json that is not there,
/// or the line that npm writes into every new manifest.
pub(crate) async fn lacks_script(project: &Path, command: &str) -> bool {
    let Some((program, name)) = script_of(command) else {
        return false;
    };
    // The others look for a program with that name, too.
    if program != "npm" && name != "test" {
        return false;
    }
    let (root, name) = (project.to_owned(), name.to_owned());
    let lacks = super::super::super::project_read(move || {
        let has = |dir: &Path| dir.join("package.json").symlink_metadata().is_ok();
        if !has(&root) {
            // They go on with the folders above.
            return Ok(!root.ancestors().any(has));
        }
        let manifest = Reader::of(&root).manifest();
        Ok(manifest.is_some_and(|manifest| !is_script(&manifest["scripts"][&name])))
    });
    lacks.await.unwrap_or(false)
}

/// Whether a script with this name can be a check. The files of a project can
/// hold any other text there, also a second command or an instruction.
pub(super) fn plain_name(name: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || ":_.-".contains(c);
    (1..=64).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(known)
}

/// Whether the shell reads more than the words of one command here.
fn joins(c: char) -> bool {
    c.is_control() || "|&;<>()$`\\\"'".contains(c)
}

/// The program and the script that it starts in this folder. An option in front
/// of the script's own ones can choose another place, and a second command says
/// nothing about the script.
pub(super) fn script_of(command: &str) -> Option<(&str, &str)> {
    if command.contains(joins) {
        return None;
    }
    let mut words = command.split(' ').filter(|word| !word.is_empty());
    let program = words.next()?;
    let runs_scripts = matches!(program, "npm" | "pnpm" | "yarn" | "bun");
    let name = match words.next().filter(|_| runs_scripts)? {
        "run" | "run-script" => words.next()?,
        "test" | "t" | "tst" if program != "bun" => "test",
        _ => return None,
    };
    let options = |word: &str| word.starts_with('-');
    let other = options(name) || words.take_while(|word| *word != "--").any(options);
    (!other && name != "env" && plain_name(name)).then_some((program, name))
}

/// Whether the command starts the tests that the package names.
pub(super) fn starts_tests(command: &str) -> bool {
    script_of(command).is_some_and(|(_, name)| name == "test")
}

pub(super) fn is_script(script: &Value) -> bool {
    let text = script.as_str().unwrap_or_default().trim();
    !text.is_empty() && !text.contains("no test specified")
}

/// Reads what the files of a project say about its checks. Their texts stay in
/// here: a script can hold a key, but its name can not.
pub(super) struct Reader<'a> {
    pub(super) root: &'a Path,
    /// Files that are there although nobody could read them.
    pub(super) unread: RefCell<BTreeSet<String>>,
}

impl<'a> Reader<'a> {
    pub(super) fn of(root: &'a Path) -> Self {
        Self {
            root,
            unread: RefCell::default(),
        }
    }

    /// The names in one of its folders.
    pub(super) fn names(&self, folder: &str) -> impl Iterator<Item = String> + use<> {
        let entries = std::fs::read_dir(self.root.join(folder));
        let entries = entries.into_iter().flatten().flatten();
        entries.filter_map(|entry| entry.file_name().into_string().ok())
    }

    fn skip<T>(&self, path: &str) -> Option<T> {
        self.unread.borrow_mut().insert(path.to_owned());
        None
    }

    pub(super) fn text(&self, path: &str) -> Option<String> {
        let place = self.root.join(path);
        place.symlink_metadata().ok()?;
        let text = quorum_files::read_bounded(&place, LARGEST);
        text.ok().or_else(|| self.skip(path))
    }

    pub(super) fn manifest(&self) -> Option<Value> {
        let text = self.text("package.json")?;
        let value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok();
        let value = value.filter(Value::is_object);
        value.or_else(|| self.skip("package.json"))
    }

    /// The file with the recipes that make or just takes. Its comments can have
    /// an old encoding, and it can be a link to another place in the project.
    pub(super) fn recipes(&self, program: &str) -> Option<String> {
        let there: Vec<_> = self.names("").collect();
        let is_file =
            |name: &&str| there.iter().any(|one| one == name) && !self.root.join(name).is_dir();
        let name = recipe_files(program).into_iter().find(is_file)?;
        let root = self.root.canonicalize().ok()?;
        let place = root.join(name).canonicalize().ok();
        let place = place.filter(|place| place.starts_with(&root));
        let text = place.and_then(|place| quorum_files::read_lossy(&place, LARGEST).ok());
        text.or_else(|| self.skip(name))
    }
}

pub(super) fn recipe_files(program: &str) -> [&'static str; 3] {
    match program {
        "make" => ["GNUmakefile", "makefile", "Makefile"],
        _ => ["justfile", "Justfile", ".justfile"],
    }
}

/// The rule of make or just with this name: its line and the lines below it.
pub(super) fn recipe(rules: &str, program: &str, name: &str) -> Option<String> {
    // A line of make can name several targets, a recipe of just takes parameters
    // behind its name.
    let most = if program == "just" { 1 } else { usize::MAX };
    let mut kept = String::new();
    let mut inside = false;
    for line in rules.lines().filter(|line| !line.starts_with('#')) {
        if !line.starts_with([' ', '\t']) && !line.is_empty() {
            inside = line.split_once(':').is_some_and(|(names, rest)| {
                let sets = program == "make" && names.contains('=');
                let mut names = names.split_whitespace().take(most);
                let named = names.any(|one| one.trim_start_matches('@') == name);
                named && !sets && !rest.starts_with([':', '='])
            });
        }
        if inside {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    (!kept.is_empty()).then_some(kept)
}

/// The commands that all have to pass in this folder before the script or the
/// recipe behind this command does. A line that says more than that is left out.
pub(super) fn steps(files: &Reader, command: &str) -> Vec<String> {
    let recipe_of = |(program, name)| {
        let rules = files.recipes(program)?;
        let phony = |line: &str| line.starts_with(".PHONY") && line.contains(name);
        // make starts nothing if a file has the name of the target.
        let there = program == "make" && files.names("").any(|one| one == name);
        let goes_on = ["#!", ".ONESHELL", ".IGNORE"]
            .iter()
            .any(|word| rules.contains(word));
        let starts = !goes_on && (!there || rules.lines().any(phony));
        recipe(&rules, program, name).filter(|_| starts)
    };
    let text = match script_of(command) {
        Some((_, name)) => files.manifest().and_then(|manifest| {
            let script = manifest["scripts"][name].as_str()?.trim();
            Some(format!(" {script}")).filter(|_| !script.contains('\n'))
        }),
        None => {
            let call = command.split_once(' ');
            call.filter(|(program, _)| matches!(*program, "make" | "just"))
                .and_then(recipe_of)
        }
    };
    let text = text.unwrap_or_default().replace("\\\n", " ");
    let lines = text.lines().filter(|line| line.starts_with([' ', '\t']));
    let lines = lines.map(|line| {
        let line = line.trim().trim_start_matches(['@', '+']);
        line.split("&&").map(str::trim).collect::<Vec<_>>()
    });
    let plain = |step: &&str| {
        let moves = matches!(step.split(' ').next(), Some("cd" | "pushd"));
        !moves && !step.contains(joins) && !step.contains('#')
    };
    let lines = lines.filter(|line| line.iter().all(plain));
    lines.flatten().map(str::to_owned).collect()
}

/// The commands for the tests that the files of a project declare, one for each
/// kind of project. The first one is the check of the project. It still takes
/// the permission of the user to run one.
pub(super) fn declared_tests(files: &Reader) -> Vec<&'static str> {
    let has = |path: &str| {
        let place = files.root.join(path);
        place.symlink_metadata().is_ok_and(|m| m.is_file())
    };
    let node = files
        .manifest()
        .and_then(|manifest| node_test(&manifest, has));
    let cargo = files.text("Cargo.toml").map(|manifest| {
        let workspace = manifest.lines().any(|line| line.trim() == "[workspace]");
        match workspace {
            true => "cargo test --workspace",
            false => "cargo test",
        }
    });
    let target = |program: &str| {
        let text = files.recipes(program);
        text.is_some_and(|text| recipe(&text, program, "test").is_some())
    };
    let others = [
        (has("go.mod"), "go test ./..."),
        (has("Package.swift"), "swift test"),
        (has("pom.xml"), "mvn test"),
        (
            has("build.gradle") || has("build.gradle.kts"),
            "gradle test",
        ),
        (target("make"), "make test"),
        (target("just"), "just test"),
    ];
    let others = others.into_iter();
    let others = others.filter_map(|(declared, command)| declared.then_some(command));
    let mut tests: Vec<_> = node.into_iter().chain(cargo).chain(others).collect();
    let unread = files.unread.borrow().clone();
    tests.extend(python_test(files));
    if !tests.is_empty() {
        // Any of many files can name them, so one that says nothing is no loss.
        files.unread.replace(unread);
    }
    tests
}

fn python_test(files: &Reader) -> Option<&'static str> {
    let names = |folder: &str| files.names(folder);
    let says = |path: &str, word: &str| files.text(path).is_some_and(|text| text.contains(word));
    let declares_pytest = names("").any(|name| match name.as_str() {
        "pytest.ini" | "conftest.py" => true,
        "pyproject.toml" | "setup.cfg" | "tox.ini" | "Pipfile" => says(&name, "pytest"),
        _ => name.starts_with("requirements") && says(&name, "pytest"),
    });
    if declares_pytest {
        return Some("pytest");
    }
    // Python itself only looks into folders that are packages.
    let mut folders = ["", "tests/", "test/"].into_iter();
    let has_tests = folders.any(|dir| {
        let package = dir.is_empty() || names(dir).any(|name| name == "__init__.py");
        package
            && names(dir)
                .filter(|name| name.starts_with("test") && name.ends_with(".py"))
                .any(|name| says(&format!("{dir}{name}"), "unittest"))
    });
    has_tests.then_some("python3 -m unittest")
}

fn node_test(manifest: &Value, has: impl Fn(&str) -> bool) -> Option<&'static str> {
    if !is_script(&manifest["scripts"]["test"]) {
        return None;
    }
    let named = manifest["packageManager"].as_str().unwrap_or_default();
    let uses = |name: &str, locks: &[&str]| {
        named.split('@').next() == Some(name)
            || named.is_empty() && locks.iter().any(|lock| has(lock))
    };
    Some(if uses("pnpm", &["pnpm-lock.yaml"]) {
        "pnpm test"
    } else if uses("yarn", &["yarn.lock"]) {
        "yarn test"
    } else if uses("bun", &["bun.lock", "bun.lockb"]) {
        // Without "run", bun looks for tests itself.
        "bun run test"
    } else {
        "npm test"
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn a_script_is_only_missing_where_the_command_looks_for_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for command in ["npm test", "npm run lint", "yarn test", "bun run test"] {
            assert!(lacks_script(&root, command).await, "{command}");
        }
        let scripts = json!({"scripts":{"test":"node --test","lint":" "}});
        fs::write(root.join("package.json"), scripts.to_string()).unwrap();
        for (command, lacks) in [
            ("npm test", false),
            ("npm t -- --only", false),
            ("npm run lint", true),
            ("npm run lint -- --fix", true),
            ("npm run check:types", true),
            // These can find it at another place.
            ("yarn run lint", false),
            ("npm run lint -w web", false),
            ("npm --prefix web run lint", false),
            ("npm run env", false),
            ("npm run", false),
            ("npm ci", false),
            ("node --test", false),
        ] {
            assert_eq!(lacks_script(&root, command).await, lacks, "{command}");
        }
        fs::write(root.join("package.json"), "half of a manife").unwrap();
        assert!(!lacks_script(&root, "npm test").await);
        let inside = root.join("web");
        fs::create_dir(&inside).unwrap();
        assert!(!lacks_script(&inside, "npm test").await);
    }

    #[test]
    fn only_a_plain_name_can_be_a_script() {
        for (name, plain) in [
            ("test", true),
            ("test:unit", true),
            ("e2e.ci_1-a", true),
            (&"x".repeat(64), true),
            (&"x".repeat(65), false),
            ("", false),
            (":test", false),
            ("--test", false),
            ("x y", false),
            ("x||true", false),
            ("x;true", false),
            ("x\ny", false),
            ("$(x)", false),
            ("테스트", false),
        ] {
            assert_eq!(plain_name(name), plain, "{name}");
        }
        for (command, script) in [
            ("npm test", Some("test")),
            ("npm run test:unit", Some("test:unit")),
            ("npm run lint -- --fix", Some("lint")),
            ("npm run x || true", None),
            ("npm run x ; true", None),
            ("npm run x; true", None),
            ("npm test\ntrue", None),
            ("npm run $(x)", None),
        ] {
            let found = script_of(command).map(|(_, name)| name);
            assert_eq!(found, script, "{command}");
        }
    }

    #[test]
    fn the_files_of_a_project_name_its_test_command() {
        let manifest = |test: &str| json!({"scripts":{"test":test}}).to_string();
        let node = manifest("node --test");
        let placeholder = manifest("echo \"Error: no test specified\" && exit 1");
        let bun = json!({"packageManager":"bun@1.2.0","scripts":{"test":"vitest"}}).to_string();
        for (files, command) in [
            (vec![("package.json", node.as_str())], Some("npm test")),
            (
                vec![("package.json", node.as_str()), ("yarn.lock", "")],
                Some("yarn test"),
            ),
            (
                vec![("package.json", bun.as_str()), ("yarn.lock", "")],
                Some("bun run test"),
            ),
            (vec![("package.json", placeholder.as_str())], None),
            (
                vec![
                    ("package.json", placeholder.as_str()),
                    ("Makefile", "build test: deps\n\tnode --test\n"),
                ],
                Some("make test"),
            ),
            (vec![("Makefile", "test := unit\n# test:\n")], None),
            (vec![("justfile", "build test:\n  true\n")], None),
            (
                vec![("justfile", "test filter=\"\":\n  true\n")],
                Some("just test"),
            ),
            (vec![("Cargo.toml", "[package]\n")], Some("cargo test")),
            (
                vec![("Cargo.toml", "[workspace]\n")],
                Some("cargo test --workspace"),
            ),
            (vec![("go.mod", "module shop\n")], Some("go test ./...")),
            (
                vec![("pyproject.toml", "[tool.pytest.ini_options]\n")],
                Some("pytest"),
            ),
            (
                vec![("requirements-dev.txt", "pytest>=8\n")],
                Some("pytest"),
            ),
            (vec![("pyproject.toml", "[project]\n")], None),
            (
                vec![("test_cart.py", "import unittest\n")],
                Some("python3 -m unittest"),
            ),
            (vec![("test_cart.py", "import cart\n")], None),
            (vec![], None),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            for (name, text) in &files {
                fs::write(root.join(name), text).unwrap();
            }
            let found = declared_tests(&Reader::of(&root)).into_iter().next();
            assert_eq!(found, command, "{files:?}");
            assert!(found.is_none_or(verification_command));
        }
    }
}
