//! The project's own check: what one result of it means.
use super::tally::Tally;
use super::*;
use crate::terminal::Checked;

/// The result of one execution as it is stored with a run. A command without a
/// report of its tests is judged by its exit code alone.
pub(crate) fn check_result(command: &str, checked: &Checked, compared: Option<&Compared>) -> Value {
    let mut result = json!({"command":command,"exitCode":checked.exit,"at":now(),
        "durationMs":checked.ms});
    let report = &checked.report;
    let green = checked.exit == Some(0);
    let tally = Tally {
        compared: compared.cloned().unwrap_or_default(),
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
    let status = match compared.map(|compared| compared.standing) {
        Some(Standing::Excused) => {
            result["excused"] = json!(true);
            result["tests"]["complete"] = json!(true);
            "passed"
        }
        Some(Standing::Open | Standing::Idle) => "not_run",
        _ => verification_status(&result).unwrap_or("not_run"),
    };
    result["ok"] = json!(status == "passed");
    result["status"] = json!(status);
    if let Some(reason) = tally.reason() {
        result["detail"] = json!(reason);
    }
    let mut notes = compared.map(Compared::notes).unwrap_or_default();
    notes.extend(checked.missed.clone());
    if !notes.is_empty() {
        result["notes"] = json!(notes);
    }
    if let Some(told) = compared.and_then(Compared::explained) {
        result["beforeTheRun"] = told;
    }
    result
}

/// Tell the user which script the run has changed behind this result. A pass
/// without tests to count beside those from before proves nothing then.
pub(crate) async fn note_change(
    run: &Value,
    project: &Path,
    compared: Option<&Compared>,
    result: &mut Value,
) {
    let command = result["command"].as_str().unwrap_or_default().to_owned();
    let Some(before) = declared::Expected::of(run) else {
        return;
    };
    let Some(told) = before.told_of_change(&command, project).await else {
        return;
    };
    let mut notes = rows(&result["notes"]).to_vec();
    notes.push(json!(told));
    result["notes"] = json!(notes);
    result["changedScript"] = json!(!compared.is_some_and(|compared| compared.counted));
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
                format!("실행에 필요한 프로그램을 찾을 수 없습니다: {program}"),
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
            reason: "프로젝트에 실행할 테스트 명령이 없습니다.".into(),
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
/// else the one of the project. The run can have given it another name.
pub(crate) async fn known_check(run: &Value, project: &Path) -> Option<String> {
    if let Some(command) = run["verifyCommand"].as_str() {
        return Some(command.to_owned()).filter(|command| verification_command(command));
    }
    current_test(run, project).await
}

/// The tests of the project, also if this run gave their command another name.
/// Only what the host itself could run is a check of the project.
pub(crate) async fn current_test(run: &Value, project: &Path) -> Option<String> {
    let command = match project_test(project).await {
        Some(command) => Some(command),
        None => declared::moved_check(run, project).await,
    };
    command.filter(|command| verification_command(command))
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
        let manifest = rooms::read_entry(&root, "package.json");
        let manifest = manifest.and_then(|text| serde_json::from_str::<Value>(&text).ok());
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

/// The program and the script that it starts in this folder. An option in front
/// of the script's own ones can choose another place, and a second command says
/// nothing about the script.
pub(super) fn script_of(command: &str) -> Option<(&str, &str)> {
    let joins = |c: char| c.is_control() || "|&;<>()$`\\\"'".contains(c);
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

/// The command that runs the tests of a project, if its own files declare one.
/// It still takes the permission of the user to run it.
pub(super) async fn project_test(project: &Path) -> Option<String> {
    let root = project.to_owned();
    let read = move || Ok(declared_tests(&root).into_iter().next());
    let command = super::super::super::project_read(read);
    command.await.ok().flatten().map(str::to_owned)
}

/// The commands for the tests that the files of a project declare, one for each
/// kind of project. The first one is the check of the project.
pub(super) fn declared_tests(root: &Path) -> Vec<&'static str> {
    let read = |path: &str| rooms::read_entry(root, path);
    let has = |path: &str| {
        root.join(path)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
    };
    let node = read("package.json").and_then(|manifest| node_test(&manifest, has));
    let cargo = read("Cargo.toml").map(|manifest| {
        let workspace = manifest.lines().any(|line| line.trim() == "[workspace]");
        match workspace {
            true => "cargo test --workspace",
            false => "cargo test",
        }
    });
    let others = [
        (has("go.mod"), "go test ./..."),
        (has("Package.swift"), "swift test"),
        (has("pom.xml"), "mvn test"),
        (
            has("build.gradle") || has("build.gradle.kts"),
            "gradle test",
        ),
        (
            has_target(read_recipes(root, "make"), "make", "test"),
            "make test",
        ),
        (
            has_target(read_recipes(root, "just"), "just", "test"),
            "just test",
        ),
    ];
    let others = others.into_iter();
    let others = others.filter_map(|(declared, command)| declared.then_some(command));
    let first = node.into_iter().chain(cargo);
    first.chain(others).chain(python_test(root)).collect()
}

fn python_test(root: &Path) -> Option<&'static str> {
    let names = |dir: &str| {
        let entries = std::fs::read_dir(root.join(dir)).into_iter().flatten();
        let names = entries.flatten().map(|entry| entry.file_name());
        names.filter_map(|name| name.into_string().ok())
    };
    let says = |path: &str, word: &str| {
        let text = rooms::read_entry(root, path);
        text.is_some_and(|text| text.contains(word))
    };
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

fn node_test(manifest: &str, has: impl Fn(&str) -> bool) -> Option<&'static str> {
    let manifest: Value = serde_json::from_str(manifest).ok()?;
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

/// The file with the recipes of make or just.
pub(super) fn read_recipes(root: &Path, program: &str) -> Option<String> {
    let read = |path: &str| rooms::read_entry(root, path);
    match program {
        "make" => read("Makefile"),
        _ => read("justfile").or_else(|| read("Justfile")),
    }
}

/// The lines below a recipe, or nothing if there is none with this name. A
/// recipe of just can take parameters after its name, a line of make can name
/// several targets.
pub(super) fn recipe<'a>(text: &'a str, program: &str, name: &str) -> Option<Vec<&'a str>> {
    let names = if program == "make" { 8 } else { 1 };
    let mut lines = text.lines();
    lines.find(|line| {
        let rule = Some(line).filter(|line| !line.starts_with([' ', '\t', '#']));
        let rule = rule.and_then(|line| line.split_once(':'));
        rule.filter(|(_, rest)| !rest.starts_with('='))
            .is_some_and(|(line, _)| line.split_whitespace().take(names).any(|own| own == name))
    })?;
    let below = lines.take_while(|line| line.starts_with([' ', '\t']));
    Some(below.map(str::trim).collect())
}

fn has_target(text: Option<String>, program: &str, name: &str) -> bool {
    text.is_some_and(|text| recipe(&text, program, name).is_some())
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
    fn a_recipe_ends_at_the_next_line_without_space() {
        let text = "a: b\n\techo a\ntest check: a\n\tone\n\ttwo\nbuild:\n\tthree\nx := test\n";
        for (name, lines) in [
            ("test", Some(vec!["one", "two"])),
            ("check", Some(vec!["one", "two"])),
            ("build", Some(vec!["three"])),
            ("x", None),
            ("echo", None),
        ] {
            assert_eq!(recipe(text, "make", name), lines, "{name}");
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
            let found = declared_tests(&root).into_iter().next();
            assert_eq!(found, command, "{files:?}");
            assert!(found.is_none_or(verification_command));
        }
    }
}
