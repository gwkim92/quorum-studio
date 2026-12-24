//! Commands for tests, for the format of files and for a commit. They start
//! what the project has set up, but a word that they get is only a name, a
//! path or a sentence.
use super::{Takes, Word, operands, texts};

const fn takes(
    letters: &'static str,
    values: &'static str,
    names: &'static [&'static str],
) -> Takes {
    Takes {
        letters,
        values,
        names,
    }
}

const COMMIT: Takes = takes(
    "aqsvn",
    "m",
    &[
        "message=",
        "all",
        "amend",
        "no-edit",
        "allow-empty",
        "quiet",
        "signoff",
        "no-verify",
        "verbose",
    ],
);
const PUSH: Takes = takes(
    "fnqu",
    "",
    &[
        "all",
        "branches",
        "dry-run",
        "follow-tags",
        "force",
        "force-if-includes",
        "force-with-lease?",
        "no-verify",
        "quiet",
        "set-upstream",
        "tags",
    ],
);
const GITHUB: Takes = takes(
    "dfw",
    "tbBHlarmpRc",
    &[
        "title=",
        "body=",
        "base=",
        "head=",
        "draft",
        "fill",
        "label=",
        "assignee=",
        "reviewer=",
        "milestone=",
        "project=",
        "repo=",
        "add-label=",
        "remove-label=",
        "comment=",
        "reason=",
        "web",
    ],
);
const CARGO: Takes = takes(
    "vqr",
    "pjF",
    &[
        "package=",
        "lib",
        "bin=",
        "bins",
        "test=",
        "tests",
        "example=",
        "examples",
        "doc",
        "all",
        "all-targets",
        "workspace",
        "exclude=",
        "release",
        "no-fail-fast",
        "no-run",
        "features=",
        "all-features",
        "no-default-features",
        "manifest-path=",
        "quiet",
        "verbose",
        "locked",
        "offline",
        "frozen",
        "check",
    ],
);
/// What a test of cargo and its other tools get behind `--`.
const BEHIND_CARGO: Takes = takes(
    "qDWA",
    "",
    &[
        "nocapture",
        "show-output",
        "exact",
        "ignored",
        "include-ignored",
        "skip=",
        "test-threads=",
        "list",
        "quiet",
        "check",
        "edition=",
    ],
);
const NODE: Takes = takes(
    "",
    "",
    &[
        "test",
        "test-only",
        "test-name-pattern=",
        "test-skip-pattern=",
        "test-timeout=",
        "test-concurrency=",
        "test-force-exit",
        "test-reporter=",
        "experimental-test-coverage",
        "no-warnings",
        "enable-source-maps",
    ],
);
const REPORTERS: [&str; 5] = ["spec", "tap", "dot", "junit", "lcov"];
const BUN: Takes = takes(
    "",
    "t",
    &["timeout=", "bail?", "test-name-pattern=", "coverage"],
);
const DENO: Takes = takes(
    "A",
    "",
    &["filter=", "allow-all", "no-check", "fail-fast?", "parallel"],
);

/// Tools that read files of the project, change their format or test them,
/// each with what it can do first.
const TOOLS: [(&str, &[&str], Takes); 16] = [
    (
        "prettier",
        &[],
        takes(
            "wcl",
            "",
            &[
                "write",
                "check",
                "list-different",
                "ignore-unknown",
                "no-error-on-unmatched-pattern",
                "log-level=",
                "cache",
            ],
        ),
    ),
    ("eslint", &[], LINT),
    ("stylelint", &[], LINT),
    (
        "biome",
        &["check", "format", "lint"],
        takes("", "", &["write", "fix"]),
    ),
    (
        "tsc",
        &[],
        takes(
            "",
            "p",
            &["noEmit", "project=", "pretty?", "skipLibCheck", "strict"],
        ),
    ),
    ("vitest", &[], VITEST),
    ("jest", &[], JEST),
    (
        "mocha",
        &[],
        takes("", "gt", &["grep=", "timeout=", "exit", "bail"]),
    ),
    (
        "playwright",
        &["test"],
        takes(
            "",
            "gj",
            &[
                "grep=", "headed", "workers=", "retries=", "project=", "timeout=",
            ],
        ),
    ),
    ("rustfmt", &[], takes("lvq", "", &["check", "edition="])),
    ("gofmt", &[], takes("lwds", "", &[])),
    ("black", &[], takes("q", "", &["check", "diff", "quiet"])),
    (
        "ruff",
        &["check", "format"],
        takes("", "", &["fix", "check", "diff", "quiet", "select="]),
    ),
    (
        "flake8",
        &[],
        takes("", "", &["max-line-length=", "select=", "ignore="]),
    ),
    (
        "mypy",
        &[],
        takes("", "", &["strict", "ignore-missing-imports"]),
    ),
    (
        "pytest",
        &[],
        takes(
            "qvxslh",
            "km",
            &[
                "maxfail=",
                "tb=",
                "durations=",
                "no-header",
                "lf",
                "ff",
                "last-failed",
                "failed-first",
                "collect-only",
                "quiet",
                "verbose",
                "exitfirst",
            ],
        ),
    ),
];
const LINT: Takes = takes(
    "",
    "",
    &[
        "fix",
        "ext=",
        "max-warnings=",
        "quiet",
        "cache",
        "no-error-on-unmatched-pattern",
        "report-unused-disable-directives",
    ],
);
const VITEST: Takes = takes(
    "u",
    "t",
    &[
        "run",
        "coverage",
        "bail=",
        "testNamePattern=",
        "silent",
        "passWithNoTests",
        "update",
    ],
);
const JEST: Takes = takes(
    "iub",
    "t",
    &[
        "testNamePattern=",
        "testPathPattern=",
        "runInBand",
        "coverage?",
        "no-coverage",
        "verbose",
        "silent",
        "bail?",
        "ci",
        "passWithNoTests",
        "updateSnapshot",
        "watchAll?",
    ],
);

/// Scripts of a project that check something, also with more behind a colon.
const SCRIPTS: [&str; 7] = [
    "test",
    "lint",
    "format",
    "fmt",
    "check",
    "typecheck",
    "type-check",
];
const SCRIPT: Takes = takes(
    "s",
    "w",
    &["silent", "workspace=", "workspaces", "if-present"],
);
/// What such a script can hand to its tool, whatever that is.
const BEHIND_SCRIPT: Takes = takes(
    "iu",
    "tgk",
    &[
        "run",
        "runInBand",
        "coverage?",
        "verbose",
        "silent",
        "quiet",
        "bail?",
        "ci",
        "testNamePattern=",
        "testPathPattern=",
        "test-name-pattern=",
        "passWithNoTests",
        "watchAll?",
        "grep=",
        "filter=",
        "project=",
        "write",
        "check",
        "fix",
        "max-warnings=",
    ],
);

/// With one of these a word can be more than a word for a shell.
const OF_A_SHELL: [char; 18] = [
    '$', '`', '\\', '"', '\'', '\n', ';', '&', '|', '<', '>', '(', ')', '{', '}', '#', '~', '!',
];

/// `git push` with a name of a server and of a branch. The server could be a
/// path or have its own way to start a program.
pub(in super::super) fn pushes(words: &[Word]) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-./@+:".contains(c);
    let literal = |word: &Word| !word.open && word.pattern.is_none() && !word.escaped;
    let Some((push, rest)) = words.split_first().filter(|_| words.iter().all(literal)) else {
        return false;
    };
    let given = operands(rest, &PUSH);
    push.text == "push"
        && given.is_some_and(|given| {
            let name = |word: &&Word| word.text.chars().all(plain) && !word.text.contains("::");
            given.iter().all(name)
        })
}

/// Whether a command starts something that the project or its user has set up
/// for tests, for the format or for a commit, and names in plain words what it
/// is about.
pub(in super::super) fn runs(program: &str, words: &[Word]) -> bool {
    if words.iter().any(|word| word.open || word.escaped) {
        return false;
    }
    let given = texts(words);
    // Some of these hand their words to a shell, and not all of them quote them
    // as they should.
    let through_a_shell = matches!(program, "npm" | "npx" | "pnpm" | "yarn" | "bun" | "bunx");
    if through_a_shell && words.iter().any(|word| word.text.contains(OF_A_SHELL)) {
        return false;
    }
    let from = |at: usize, takes: &Takes| operands(&words[at..], takes).is_some();
    match (program, given.as_slice()) {
        ("git", ["commit", ..]) => from(1, &COMMIT),
        ("gh", ["pr", "create", ..] | ["issue", "create" | "comment" | "edit" | "close", ..]) => {
            from(2, &GITHUB)
        }
        ("cargo", ["test" | "check" | "clippy" | "fmt", ..]) => {
            let end = given.iter().position(|text| *text == "--");
            let (own, behind) = words.split_at(end.unwrap_or(words.len()));
            operands(&own[1..], &CARGO).is_some()
                && behind
                    .get(1..)
                    .is_none_or(|behind| operands(behind, &BEHIND_CARGO).is_some())
        }
        ("go", ["test" | "vet", ..]) => tests_go(&given[1..]),
        ("node", _) => tests_node(words),
        ("bun", ["test", ..]) => from(1, &BUN),
        ("deno", ["test", ..]) => from(1, &DENO),
        ("npx" | "bunx", _) => {
            let ready = ["--yes", "-y", "--no-install", "--no"];
            let skipped = given.iter().take_while(|text| ready.contains(text)).count();
            tool(&words[skipped..])
        }
        ("pnpm" | "yarn", ["exec", ..]) => tool(&words[1..]),
        ("python" | "python3", ["-m", ..]) => tool(&words[1..]),
        ("npm" | "pnpm" | "yarn" | "bun", _) => script(words),
        _ => is_tool(program, words),
    }
}

fn tool(words: &[Word]) -> bool {
    words
        .split_first()
        .is_some_and(|(name, rest)| is_tool(&name.text, rest))
}

fn is_tool(name: &str, words: &[Word]) -> bool {
    let known = TOOLS.iter().find(|(known, ..)| *known == name);
    known.is_some_and(|(_, first, takes)| {
        let first = first.is_empty()
            || words
                .first()
                .is_some_and(|word| first.contains(&word.text.as_str()));
        first && operands(words, takes).is_some()
    })
}

fn tests_node(words: &[Word]) -> bool {
    // A module that comes first is a file or a package, and never a text.
    let is_module = |text: &str| {
        !text.starts_with('-')
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-./@".contains(c))
    };
    let mut kept = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.text.as_str() {
            "--import" | "--require" | "-r" => {
                if !words.next().is_some_and(|next| is_module(&next.text)) {
                    return false;
                }
            }
            "--test-reporter" => return false,
            text => {
                // Any other one would be a module as well.
                if let Some(reporter) = text.strip_prefix("--test-reporter=") {
                    if !REPORTERS.contains(&reporter) {
                        return false;
                    }
                }
                kept.push(word.clone());
            }
        }
    }
    kept.iter().any(|word| word.text == "--test") && operands(&kept, &NODE).is_some()
}

/// The options of go have one dash and a whole name.
fn tests_go(words: &[&str]) -> bool {
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let Some(option) = word.strip_prefix('-') else {
            continue;
        };
        let option = option.strip_prefix('-').unwrap_or(option);
        let (name, given) = match option.split_once('=') {
            Some((name, _)) => (name, true),
            None => (option, false),
        };
        match name {
            "v" | "race" | "short" | "failfast" | "json" | "cover" | "benchmem" => (),
            "run" | "skip" | "bench" | "count" | "timeout" | "p" | "parallel" | "cpu" | "tags" => {
                if !given && words.next().is_none_or(|value| value.starts_with('-')) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// A script of the project that checks something, with plain words behind it.
fn script(words: &[Word]) -> bool {
    let words = match words.split_first() {
        Some((run, rest)) if matches!(run.text.as_str(), "run" | "run-script") => rest,
        _ => words,
    };
    let Some((name, rest)) = words.split_first() else {
        return false;
    };
    let mut parts = name.text.split(':');
    let checks = parts.next().is_some_and(|part| SCRIPTS.contains(&part));
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
    if !checks || !parts.all(|part| part.chars().all(plain)) {
        return false;
    }
    let end = rest.iter().position(|word| word.text == "--");
    let (own, behind) = rest.split_at(end.unwrap_or(rest.len()));
    let behind = behind.get(1..).unwrap_or_default();
    operands(own, &SCRIPT).is_some() && operands(behind, &BEHIND_SCRIPT).is_some()
}
