//! What a changed file can mean, judged by its place and name. The lists of
//! files that may move are short and positive: a file they do not name counts.
const TEST_FOLDERS: &[&str] = &[
    "test",
    "tests",
    "__tests__",
    "spec",
    "specs",
    "e2e",
    "fixture",
    "fixtures",
    "__fixtures__",
    "testdata",
    "test-data",
    "test_data",
    "snapshots",
    "__snapshots__",
    "mocks",
    "__mocks__",
];

const TEST_MARKS: &[&str] = &[".test", "_test", "-test", ".spec", "_spec", "-spec"];

const SETUP: &[&str] = &[
    "package.json",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "bun.lockb",
    "deno.json",
    "deno.lock",
    "cargo.toml",
    "cargo.lock",
    "go.mod",
    "go.sum",
    "pyproject.toml",
    "poetry.lock",
    "uv.lock",
    "pipfile",
    "pipfile.lock",
    "setup.py",
    "setup.cfg",
    "tox.ini",
    "pytest.ini",
    "gemfile",
    "gemfile.lock",
    "composer.json",
    "composer.lock",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "package.swift",
    "package.resolved",
    "makefile",
    "cmakelists.txt",
];

// Agents read these as rules of the project.
const RULES: &[&str] = &["agents.md", "claude.md", "gemini.md", "skill.md"];

const CACHES: &[&str] = &[
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".nyc_output",
    "test-results",
    "playwright-report",
];

const REPORTS: &[&str] = &[
    ".ds_store",
    ".coverage",
    ".eslintcache",
    "lcov.info",
    "clover.xml",
    "coverage.xml",
    "coverage-final.json",
    "coverage-summary.json",
];

const BUILDS: &[&str] = &[
    "dist",
    "build",
    "out",
    ".next",
    "generated",
    "__generated__",
];

struct Name<'a> {
    folders: Vec<&'a str>,
    file: &'a str,
    stem: &'a str,
    kind: &'a str,
}

impl<'a> Name<'a> {
    fn of(path: &'a str) -> Self {
        let mut folders: Vec<_> = path.split('/').collect();
        let file = folders.pop().unwrap_or_default();
        let (stem, kind) = file.rsplit_once('.').unwrap_or((file, ""));
        Self {
            folders,
            file,
            stem,
            kind,
        }
    }

    fn inside(&self, folders: &[&str]) -> bool {
        self.folders.iter().any(|folder| folders.contains(folder))
    }

    fn tests(&self) -> bool {
        self.inside(TEST_FOLDERS)
            || self.file.starts_with("test_") && self.kind == "py"
            || self.file == "conftest.py"
            || self.kind == "snap"
            || TEST_MARKS.iter().any(|mark| self.stem.ends_with(mark))
    }

    // For example junit.xml and test-results.json.
    fn test_report(&self) -> bool {
        let words = |list: &[&str]| list.iter().any(|word| self.stem.contains(word));
        matches!(self.kind, "txt" | "json" | "xml" | "html" | "csv")
            && (words(&["junit"]) || words(&["test"]) && words(&["output", "result", "report"]))
    }
}

/// Tests and their data, manifests, lock files and the settings of checks.
/// They decide what a check means, whoever changes them.
pub(crate) fn governs_checks(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    name.tests()
        || SETUP.contains(&name.file)
        || name.file.contains(".config.")
        || name.file.starts_with("tsconfig")
        || name.file.starts_with("requirements") && name.kind == "txt"
        || name.file.starts_with('.') && name.file.contains("rc")
}

/// What programs leave behind while they run. Nobody edits it, and the product
/// is not made of it.
pub(in super::super) fn leftover(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    !name.tests()
        && (matches!(name.kind, "log" | "pid" | "pyc" | "lcov" | "tsbuildinfo")
            || name.inside(CACHES)
            || path.contains("coverage/lcov-report/")
            || REPORTS.contains(&name.file)
            || name.test_report())
}

/// What programs write again each time they run. Nobody edits it by hand.
pub(crate) fn output(path: &str) -> bool {
    let name = path.to_ascii_lowercase();
    leftover(path) || built(path) || database(Name::of(&name).kind)
}

/// Data that tests can write whenever they run, for example the file in which a
/// small app keeps its orders, or a report. Never code, and nothing that
/// decides what a check means.
pub(crate) fn data(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = Name::of(&lower);
    !governs_checks(path)
        && match name.kind {
            "json" | "jsonl" | "ndjson" | "csv" | "tsv" | "txt" | "xml" => true,
            "png" | "jpg" | "jpeg" | "webp" | "pdf" => true,
            "html" => ["report", "result", "coverage"]
                .iter()
                .any(|word| name.stem.contains(word)),
            _ => false,
        }
}

fn database(kind: &str) -> bool {
    ["db", "sqlite", "sqlite3"].iter().any(|name| {
        let rest = kind.strip_prefix(name);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    })
}

/// Notes and pictures next to the code, and databases that a running program
/// keeps. A check may still read one, so it runs again.
pub(super) fn incidental(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    let place = name.folders.first().copied().unwrap_or("docs");
    let documents = matches!(place, "docs" | "doc" | "notes");
    !name.tests()
        && match name.kind {
            "md" | "markdown" => documents && !RULES.contains(&name.file),
            "png" | "jpg" | "jpeg" | "gif" | "webp" => documents,
            kind => database(kind),
        }
}

/// Files that a build writes again, also where they are part of the project.
pub(super) fn built(path: &str) -> bool {
    Name::of(&path.to_ascii_lowercase()).inside(BUILDS)
}

pub(super) fn file(path: &str) -> String {
    Name::of(&path.to_ascii_lowercase()).file.to_owned()
}

/// The word people use for a file, for example readme for README.md.
pub(super) fn word(path: &str) -> String {
    Name::of(&path.to_ascii_lowercase()).stem.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_notes_pictures_and_live_databases_are_incidental() {
        for path in [
            "README.md",
            "notes.md",
            "docs/guide/start.md",
            "docs/screen.png",
            "data/app.sqlite",
            "data/app.sqlite-wal",
        ] {
            assert!(incidental(path), "{path}");
        }
        for path in [
            "AGENTS.md",
            "src/content/post.md",
            "src/logo.png",
            "test/README.md",
            "tests/fixtures/orders.db",
            "requirements.txt",
            "notes.txt",
            "package.json",
            "src/cart.js",
            "LICENSE",
            "data.json",
        ] {
            assert!(!incidental(path), "{path}");
        }
    }

    #[test]
    fn leftovers_are_what_programs_write_about_themselves() {
        for path in [
            "server.log",
            "packages/api/logs/today.log",
            "src/.DS_Store",
            "src/__pycache__/cart.cpython-312.pyc",
            "coverage/lcov.info",
            "coverage/lcov-report/index.html",
            "junit.xml",
            "test-output.txt",
        ] {
            assert!(leftover(path), "{path}");
        }
        for path in [
            "src/coverage/plan.js",
            "src/report.html",
            "report.html",
            "results.json",
            "tests/fixtures/sample.log",
            "tests/results/a.json",
            "src/generated.ts",
            "dist/app.js",
        ] {
            assert!(!leftover(path), "{path}");
        }
    }

    #[test]
    fn programs_write_leftovers_builds_and_databases_but_no_notes() {
        for path in ["server.log", "web/dist/app.js", "data/app.sqlite-wal"] {
            assert!(output(path), "{path}");
        }
        for path in ["README.md", "docs/screen.png", "src/app.js", "package.json"] {
            assert!(!output(path), "{path}");
        }
    }

    #[test]
    fn data_is_neither_code_nor_a_rule_of_a_check() {
        for path in [
            "orders.json",
            "data/orders.csv",
            "shots/home.png",
            "reports/bundle-report.html",
        ] {
            assert!(data(path), "{path}");
        }
        for path in [
            "src/cart.js",
            "index.html",
            "style.css",
            "deploy",
            "package.json",
            "requirements.txt",
            "tests/orders.json",
            "tsconfig.json",
        ] {
            assert!(!data(path), "{path}");
        }
    }

    #[test]
    fn tests_manifests_locks_and_settings_govern_checks() {
        for path in [
            "test/cart.test.js",
            "src/cart.test.ts",
            "src/cart.spec.tsx",
            "pkg/cart_test.go",
            "tests/test_cart.py",
            "test_cart.py",
            "src/__snapshots__/cart.js.snap",
            "fixtures/orders.json",
            "package.json",
            "web/package-lock.json",
            "Cargo.lock",
            "requirements-dev.txt",
            "vite.config.ts",
            "tsconfig.build.json",
            ".eslintrc.json",
            "Makefile",
        ] {
            assert!(governs_checks(path), "{path}");
            assert!(!leftover(path) && !incidental(path), "{path}");
        }
        for path in [
            "src/cart.js",
            "src/latest.js",
            "README.md",
            "src/contest.py",
        ] {
            assert!(!governs_checks(path), "{path}");
        }
    }
}
