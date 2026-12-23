//! Which tests and builds run without a question. Every option has to be
//! known: one that loads code, writes where the caller says, changes files or
//! leaves the project needs the answer of the user, and so does a new one.
use std::path::Path;

/// The known options of one tool.
struct Options {
    /// Options that stand alone.
    flags: &'static [&'static str],
    /// Options with a number, a pattern or a list as their value.
    values: &'static [&'static str],
    /// Options with the plain name of something that the tool brings along.
    names: &'static [&'static str],
    /// Options with a file or folder of the project as their value.
    paths: &'static [&'static str],
}

/// Options of npm and the like, in front of the script that they start.
const PACKAGE: Options = Options {
    flags: &[
        "--color",
        "--if-present",
        "--ignore-scripts",
        "--include-workspace-root",
        "--no-color",
        "--offline",
        "--silent",
        "--workspaces",
        "--ws",
        "-s",
    ],
    values: &["--filter", "-F"],
    names: &["--loglevel"],
    paths: &["--workspace", "-w"],
};
/// Options that mean no harm to any test runner or build that a script of a
/// package may start.
const SCRIPT: Options = Options {
    flags: &[
        "--bail",
        "--ci",
        "--color",
        "--coverage",
        "--detectOpenHandles",
        "--experimental-test-coverage",
        "--findRelatedTests",
        "--forceExit",
        "--list",
        "--list-tests",
        "--listTests",
        "--no-cache",
        "--no-color",
        "--no-coverage",
        "--noEmit",
        "--passWithNoTests",
        "--quiet",
        "--run",
        "--runInBand",
        "--runTestsByPath",
        "--silent",
        "--test-force-exit",
        "--test-only",
        "--verbose",
        "-q",
        "-v",
    ],
    values: &[
        "--filter",
        "--grep",
        "--max-warnings",
        "--maxWorkers",
        "--retries",
        "--retry",
        "--selectProjects",
        "--shard",
        "--test-concurrency",
        "--test-name-pattern",
        "--test-shard",
        "--test-skip-pattern",
        "--test-timeout",
        "--testNamePattern",
        "--testPathIgnorePatterns",
        "--testPathPattern",
        "--testPathPatterns",
        "--testTimeout",
        "--timeout",
        "--workers",
        "-g",
        "-k",
        "-t",
    ],
    names: &[
        "--pool",
        "--reporter",
        "--test-reporter",
        "--watch",
        "--watchAll",
    ],
    paths: &["--project"],
};
const CARGO: Options = Options {
    flags: &[
        "--all",
        "--all-features",
        "--all-targets",
        "--benches",
        "--bins",
        "--doc",
        "--examples",
        "--frozen",
        "--keep-going",
        "--lib",
        "--locked",
        "--no-default-features",
        "--no-deps",
        "--no-fail-fast",
        "--no-run",
        "--offline",
        "--quiet",
        "--release",
        "--tests",
        "--verbose",
        "--workspace",
        "-q",
        "-r",
        "-v",
        "-vv",
    ],
    values: &[
        "--bench",
        "--bin",
        "--example",
        "--exclude",
        "--features",
        "--jobs",
        "--message-format",
        "--package",
        "--test",
        "-F",
        "-j",
        "-p",
    ],
    names: &["--color", "--profile", "--target"],
    paths: &[],
};
/// Options of the tests that Cargo starts, and the lints of Clippy.
const CARGO_TESTS: Options = Options {
    flags: &[
        "--exact",
        "--ignored",
        "--include-ignored",
        "--list",
        "--no-capture",
        "--nocapture",
        "--quiet",
        "--show-output",
        "-q",
    ],
    values: &[
        "--allow",
        "--deny",
        "--forbid",
        "--shuffle-seed",
        "--skip",
        "--test-threads",
        "--warn",
        "-A",
        "-D",
        "-F",
        "-W",
    ],
    names: &["--color", "--format"],
    paths: &[],
};
const NODE: Options = Options {
    flags: &[
        "--enable-source-maps",
        "--experimental-strip-types",
        "--experimental-test-coverage",
        "--experimental-test-module-mocks",
        "--experimental-test-snapshots",
        "--experimental-transform-types",
        "--experimental-vm-modules",
        "--expose-gc",
        "--no-deprecation",
        "--no-warnings",
        "--test-force-exit",
        "--test-only",
        "--trace-warnings",
    ],
    values: &[
        "--conditions",
        "--disable-warning",
        "--max-old-space-size",
        "--test-concurrency",
        "--test-coverage-branches",
        "--test-coverage-exclude",
        "--test-coverage-functions",
        "--test-coverage-include",
        "--test-coverage-lines",
        "--test-name-pattern",
        "--test-shard",
        "--test-skip-pattern",
        "--test-timeout",
    ],
    names: &[
        "--experimental-test-isolation",
        "--test-isolation",
        "--test-reporter",
    ],
    paths: &[],
};
const NONE: Options = Options {
    flags: &[],
    values: &[],
    names: &[],
    paths: &[],
};
const VITEST: Options = Options {
    flags: &[
        "--bail",
        "--changed",
        "--color",
        "--coverage",
        "--globals",
        "--hideSkippedTests",
        "--no-color",
        "--no-file-parallelism",
        "--no-isolate",
        "--passWithNoTests",
        "--run",
        "--silent",
        "--typecheck",
    ],
    values: &[
        "--exclude",
        "--hookTimeout",
        "--maxConcurrency",
        "--maxWorkers",
        "--minWorkers",
        "--project",
        "--retry",
        "--shard",
        "--testNamePattern",
        "--testTimeout",
        "-t",
    ],
    names: &["--pool", "--reporter", "--watch"],
    paths: &["--dir"],
};
const JEST: Options = Options {
    flags: &[
        "--bail",
        "--ci",
        "--color",
        "--colors",
        "--coverage",
        "--detectOpenHandles",
        "--errorOnDeprecated",
        "--expand",
        "--findRelatedTests",
        "--forceExit",
        "--json",
        "--listTests",
        "--logHeapUsage",
        "--no-cache",
        "--no-color",
        "--no-coverage",
        "--onlyChanged",
        "--onlyFailures",
        "--passWithNoTests",
        "--runInBand",
        "--runTestsByPath",
        "--silent",
        "--verbose",
        "-b",
        "-f",
        "-i",
        "-o",
    ],
    values: &[
        "--maxConcurrency",
        "--maxWorkers",
        "--selectProjects",
        "--shard",
        "--testNamePattern",
        "--testPathIgnorePatterns",
        "--testPathPattern",
        "--testPathPatterns",
        "--testTimeout",
        "-t",
        "-w",
    ],
    names: &["--watch", "--watchAll"],
    paths: &[],
};
const TSC: Options = Options {
    flags: &[
        "--allowJs",
        "--build",
        "--checkJs",
        "--diagnostics",
        "--explainFiles",
        "--extendedDiagnostics",
        "--listFiles",
        "--listFilesOnly",
        "--noEmit",
        "--noErrorTruncation",
        "--pretty",
        "--showConfig",
        "--skipLibCheck",
        "--strict",
        "--version",
        "-b",
        "-v",
    ],
    values: &["--lib"],
    names: &[
        "--jsx",
        "--module",
        "--moduleResolution",
        "--target",
        "-m",
        "-t",
    ],
    paths: &["--project", "-p"],
};
const ESLINT: Options = Options {
    flags: &[
        "--cache",
        "--color",
        "--no-cache",
        "--no-color",
        "--no-error-on-unmatched-pattern",
        "--no-ignore",
        "--no-warn-ignored",
        "--quiet",
        "--report-unused-disable-directives",
    ],
    values: &["--ext", "--ignore-pattern", "--max-warnings"],
    names: &["--format", "-f"],
    paths: &[],
};
const PRETTIER: Options = Options {
    flags: &[
        "--cache",
        "--ignore-unknown",
        "--no-color",
        "--no-config",
        "--no-editorconfig",
        "--no-error-on-unmatched-pattern",
        "-u",
    ],
    values: &[],
    names: &["--log-level", "--parser"],
    paths: &[],
};
const PYTEST: Options = Options {
    flags: &[
        "--co",
        "--collect-only",
        "--cov",
        "--cov-branch",
        "--disable-warnings",
        "--exitfirst",
        "--failed-first",
        "--ff",
        "--last-failed",
        "--lf",
        "--new-first",
        "--nf",
        "--no-cov",
        "--no-header",
        "--no-summary",
        "--runxfail",
        "--setup-show",
        "--showlocals",
        "--stepwise",
        "--strict",
        "--strict-config",
        "--strict-markers",
        "--sw",
        "-l",
        "-q",
        "-qq",
        "-rA",
        "-ra",
        "-rf",
        "-rfE",
        "-rs",
        "-rx",
        "-s",
        "-v",
        "-vv",
        "-vvv",
        "-x",
    ],
    values: &[
        "--cov-fail-under",
        "--deselect",
        "--durations",
        "--durations-min",
        "--maxfail",
        "--timeout",
        "--verbosity",
        "-k",
        "-m",
        "-n",
    ],
    names: &[
        "--capture",
        "--color",
        "--cov-report",
        "--dist",
        "--log-cli-level",
        "--log-level",
        "--numprocesses",
        "--tb",
    ],
    paths: &["--cov", "--ignore"],
};
const UNITTEST: Options = Options {
    flags: &[
        "--buffer",
        "--catch",
        "--failfast",
        "--locals",
        "-b",
        "-c",
        "-f",
        "-q",
        "-v",
    ],
    values: &["--pattern", "-k", "-p"],
    names: &[],
    paths: &["--start-directory", "--top-level-directory", "-s", "-t"],
};
const GO: Options = Options {
    flags: &[
        "-benchmem",
        "-cover",
        "-failfast",
        "-fullpath",
        "-json",
        "-race",
        "-short",
        "-trimpath",
        "-v",
    ],
    values: &[
        "-bench",
        "-benchtime",
        "-count",
        "-coverpkg",
        "-cpu",
        "-list",
        "-p",
        "-parallel",
        "-run",
        "-shuffle",
        "-skip",
        "-tags",
        "-timeout",
        "-vet",
    ],
    names: &["-covermode", "-mod"],
    paths: &[],
};
const SWIFT: Options = Options {
    flags: &[
        "--build-tests",
        "--disable-automatic-resolution",
        "--enable-code-coverage",
        "--list-tests",
        "--no-parallel",
        "--parallel",
        "--quiet",
        "--skip-build",
        "--skip-update",
        "--verbose",
        "-l",
        "-q",
        "-v",
    ],
    values: &["--filter", "--jobs", "--num-workers", "--skip", "-j"],
    names: &["--configuration", "--product", "--target", "-c"],
    paths: &[],
};

impl Options {
    fn cover(&self, args: &[&str]) -> bool {
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if !plain(arg) {
                return false;
            }
            if !arg.starts_with('-') || self.has_number(arg) {
                continue;
            }
            let (name, joined) = arg
                .split_once('=')
                .map_or((*arg, None), |(name, value)| (name, Some(value)));
            let known = |list: &[&str]| list.contains(&name);
            if known(self.flags) && joined.is_none_or(is_name) {
                continue;
            }
            let Some(value) = joined.or_else(|| args.next().copied()) else {
                return false;
            };
            let fits =
                known(self.values) || known(self.paths) || known(self.names) && is_name(value);
            if !fits || value.starts_with('-') || !plain(value) {
                return false;
            }
        }
        true
    }

    /// `-j4`
    fn has_number(&self, arg: &str) -> bool {
        let number = arg.get(2..).unwrap_or_default();
        !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
            && self.values.contains(&&arg[..2])
    }
}

/// The name of a reporter or a mode. A path or an address is none.
fn is_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A word that no shell changes and that stays below the current folder.
pub(super) fn plain(word: &str) -> bool {
    !word.is_empty()
        && !word
            .bytes()
            .any(|b| b.is_ascii_control() || b"&|;$`><(){}\\\"'*?~".contains(&b))
        && !word
            .split(['=', ':'])
            .any(|part| part.starts_with('/') || part.split('/').any(|step| step == ".."))
}

/// A test, a build or a check whose options are all known.
pub(super) fn known_check(command: &str) -> bool {
    let words: Vec<&str> = command.split_ascii_whitespace().collect();
    match words.as_slice() {
        ["npm" | "pnpm" | "yarn" | "bun", "run", script, args @ ..] => {
            is_check_script(script) && script_args(args)
        }
        [
            "npm" | "pnpm" | "yarn" | "bun",
            "test" | "build" | "check" | "lint" | "typecheck",
            args @ ..,
        ] => script_args(args),
        ["cargo", "test" | "build" | "clippy" | "check", args @ ..] => {
            let (own, tests) = at_separator(args);
            CARGO.cover(own) && CARGO_TESTS.cover(tests)
        }
        ["node", "--test", args @ ..] => NODE.cover(args),
        ["node", "--check", args @ ..] => NONE.cover(args),
        ["npx", "vitest", args @ ..] | ["vitest", args @ ..] => VITEST.cover(args),
        ["npx", "jest", args @ ..] | ["jest", args @ ..] => JEST.cover(args),
        ["npx", "tsc", args @ ..] => TSC.cover(args),
        ["npx", "eslint", args @ ..] => ESLINT.cover(args),
        ["npx", "prettier", "--check", args @ ..] => PRETTIER.cover(args),
        ["pytest", args @ ..] | ["python" | "python3", "-m", "pytest", args @ ..] => {
            PYTEST.cover(args)
        }
        ["python" | "python3", "-m", "unittest", args @ ..] => UNITTEST.cover(args),
        ["go", "test" | "vet", args @ ..] => GO.cover(args),
        ["swift", "test" | "build", args @ ..] => SWIFT.cover(args),
        ["git", "diff", "--check", args @ ..] => NONE.cover(args),
        _ => false,
    }
}

fn is_check_script(name: &str) -> bool {
    matches!(name, "test" | "build" | "lint" | "typecheck" | "check")
        || name.strip_prefix("test:").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
        })
}

/// Yarn, pnpm and Bun pass on what follows the script also without `--`.
fn script_args(args: &[&str]) -> bool {
    let (own, passed) = at_separator(args);
    (PACKAGE.cover(own) || SCRIPT.cover(own)) && SCRIPT.cover(passed)
}

fn at_separator<'a>(args: &'a [&'a str]) -> (&'a [&'a str], &'a [&'a str]) {
    match args.iter().position(|arg| *arg == "--") {
        Some(at) => (&args[..at], &args[at + 1..]),
        None => (args, &[]),
    }
}

/// Whether every file that a known check names lies in the project, wherever
/// a link leads. A word that names no file is as good as the project itself.
pub(super) fn stays_in(project: &Path, command: &str) -> bool {
    let Ok(project) = project.canonicalize() else {
        return false;
    };
    let words = command.split_ascii_whitespace().skip(1);
    let paths = words.flat_map(|word| word.split(['=', ':', ',']));
    paths
        .filter(|path| !path.is_empty() && !path.starts_with('-'))
        .all(|path| {
            let path = project.join(path);
            let existing = path
                .ancestors()
                .find(|path| path.symlink_metadata().is_ok());
            existing
                .and_then(|path| path.canonicalize().ok())
                .is_some_and(|real| real.starts_with(&project))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_with_known_options_needs_no_question() {
        for command in [
            "npm test",
            "npm run test:unit -- --bail --reporter=dot",
            "npm test -w packages/a --silent",
            "pnpm test --filter web",
            "yarn test --runInBand src/a.test.ts",
            "bun test --timeout 5000 a.test.ts",
            "cargo test -p quorum-native --bin quorum-native -- --nocapture --test-threads=1",
            "cargo test -j8 --test api",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "node --test --test-reporter=spec --test-concurrency 1 test/a.test.js",
            "node --check scripts/build.mjs",
            "npx vitest run --coverage --project unit src/a.spec.ts",
            "npx jest --ci -t login src/a.test.ts",
            "npx tsc -p tsconfig.build.json --noEmit",
            "npx eslint src --max-warnings=0 --ext .ts,.tsx",
            "npx prettier --check src",
            "pytest -q -x --cov --cov=src/app -k login tests/test_a.py::test_b",
            "python3 -m unittest discover -s tests -v",
            "go test -race -count=1 -run TestA ./...",
            "swift test --filter AppTests",
            "git diff --check src",
        ] {
            assert!(known_check(command), "{command}");
        }
    }

    #[test]
    fn an_option_that_nobody_knows_needs_a_question() {
        for command in [
            "node --test --test-reporter-destination=src/a.js",
            "node --test --test-reporter=./reporter.mjs",
            "node --test --test-update-snapshots",
            "node --test --env-file=x",
            "npx vitest run --outputFile=src/a.ts",
            "npx vitest run --config other.ts",
            "npx vitest -u",
            "npx jest --updateSnapshot",
            "npx jest --rootDir=..",
            "npx eslint src --output-file src/a.ts",
            "npx eslint src --fix",
            "npx tsc --outDir src",
            "npx prettier --check src --write",
            "pytest --junitxml=src/a.py",
            "pytest --basetemp=src",
            "pytest -p plugin",
            "go test -coverprofile=main.go ./...",
            "go test -exec ./x ./...",
            "cargo test --target-dir src",
            "cargo test --config build.rustc-wrapper=x",
            "cargo test -- --logfile src/lib.rs",
            "npm test --prefix other",
            "npm test --script-shell=x",
            "npm test -- --globalSetup=x",
            "npm test -- -t",
            "npm test -- a;b",
            "npm run deploy",
            "npm run test:",
            "git diff --check --output=x",
        ] {
            assert!(!known_check(command), "{command}");
        }
    }

    #[test]
    fn a_check_stays_in_the_project_wherever_its_links_lead() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(project.join("tests")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(project.join("tests/a.test.mjs"), "").unwrap();
        std::fs::write(outside.join("b.test.mjs"), "").unwrap();
        symlink("tests", project.join("inside")).unwrap();
        symlink(&outside, project.join("shared")).unwrap();
        symlink(outside.join("b.test.mjs"), project.join("tests/b.test.mjs")).unwrap();
        symlink("nowhere", project.join("broken")).unwrap();
        for command in [
            "npm test",
            "node --test tests/a.test.mjs",
            "node --test inside/a.test.mjs",
            "cargo test missing::name",
            "go test ./...",
        ] {
            assert!(stays_in(&project, command), "{command}");
        }
        for command in [
            "node --test tests/b.test.mjs",
            "node --test shared",
            "node --test shared/new.test.mjs",
            "npm test --workspace=shared",
            "pytest shared/test_a.py::test_b",
            "node --test broken",
        ] {
            assert!(!stays_in(&project, command), "{command}");
        }
    }
}
