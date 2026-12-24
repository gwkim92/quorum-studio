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
    "pnpm-workspace.yaml",
    "lerna.json",
    "nx.json",
    "turbo.json",
    "deno.json",
    "deno.lock",
    "cargo.toml",
    "cargo.lock",
    "rust-toolchain",
    "rust-toolchain.toml",
    "go.mod",
    "go.sum",
    "go.work",
    "go.work.sum",
    "pyproject.toml",
    "poetry.lock",
    "uv.lock",
    "pipfile",
    "pipfile.lock",
    "setup.py",
    "setup.cfg",
    "tox.ini",
    "pytest.ini",
    "noxfile.py",
    "gemfile",
    "gemfile.lock",
    "rakefile",
    "composer.json",
    "composer.lock",
    "phpunit.xml",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "gradle.properties",
    "package.swift",
    "package.resolved",
    "makefile",
    "justfile",
    "taskfile.yml",
    "taskfile.yaml",
    "cmakelists.txt",
    ".node-version",
    ".python-version",
    ".ruby-version",
    ".tool-versions",
];

// For example vite.config.ts, karma.conf.js and jest.setup.js.
const SETUP_MARKS: &[&str] = &[".config.", ".conf.", ".setup.", ".workspace."];

// Files that decide how the check of a project starts its tests.
const MACHINERY: &[&str] = &[
    "package.json",
    ".npmrc",
    ".pnpmfile.cjs",
    "pnpm-workspace.yaml",
    "lerna.json",
    "nx.json",
    "turbo.json",
    "bunfig.toml",
    "deno.json",
    "gnumakefile",
    "makefile",
    "justfile",
    ".justfile",
    "cargo.toml",
    "go.mod",
    "go.work",
    "package.swift",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "gradle.properties",
    "pytest.ini",
    "conftest.py",
    "tox.ini",
    "setup.cfg",
    "pyproject.toml",
    "noxfile.py",
    "rakefile",
    ".rspec",
];

// Each has a file with settings, for example .mocharc.yml or vite.config.ts.
const RUNNERS: &[&str] = &[
    "jest",
    "vitest",
    "vite",
    "karma",
    "mocha",
    "playwright",
    "cypress",
    "ava",
    "jasmine",
    "nyc",
    "c8",
    "tap",
    "web-test-runner",
    "phpunit",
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

// Words for tests in the names of their reports.
const TESTS: &[&str] = &[
    "test",
    "tests",
    "unittest",
    "unittests",
    "jest",
    "vitest",
    "pytest",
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

// Folders that a build or the running product reads.
const PRODUCT: &[&str] = &[
    "app",
    "assets",
    "content",
    "data",
    "i18n",
    "icons",
    "images",
    "img",
    "lib",
    "locales",
    "media",
    "pages",
    "posts",
    "prompts",
    "public",
    "res",
    "resources",
    "src",
    "static",
    "templates",
    "www",
];

// Texts without an extension.
const TEXTS: &[&str] = &[
    "authors",
    "changelog",
    "contributing",
    "copying",
    "license",
    "notice",
    "readme",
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

    // For example junit.xml, test-results.json and TestResults.xml. The product
    // may well have a latest-results.json or a contest-report.csv.
    fn test_report(&self) -> bool {
        let has = |fits: &dyn Fn(&str) -> bool| {
            let mut words = self.stem.split(|c: char| !c.is_alphanumeric());
            words.any(fits)
        };
        let report = |word: &str| {
            ["output", "report", "result"]
                .iter()
                .any(|start| word.starts_with(start))
        };
        matches!(self.kind, "txt" | "json" | "xml" | "html" | "csv")
            && (has(&|word| word == "junit" || word.strip_prefix("test").is_some_and(report))
                || has(&|word| TESTS.contains(&word)) && has(&report))
    }
}

/// Tests and their data, manifests, lock files and the settings of checks.
/// They decide what a check means, whoever changes them.
pub(crate) fn governs_checks(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    name.tests()
        || SETUP.contains(&name.file)
        || SETUP_MARKS.iter().any(|mark| name.file.contains(mark))
        || name.file.starts_with("tsconfig")
        || name.file.starts_with("requirements") && name.kind == "txt"
        || name.file.starts_with('.') && name.file.contains("rc")
}

/// A file of the closed kind that can make a check pass without its tests:
/// manifests, recipes, shell files and the settings of known test programs.
pub(in super::super) fn machinery(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    let bare = name.file.trim_start_matches('.');
    let settings = |runner: &&str| {
        let marks = ["rc", ".config", ".conf", ".setup", ".workspace"];
        bare.strip_prefix(*runner).is_some_and(|rest| {
            marks.iter().any(|mark| rest.starts_with(mark))
                || [".json", ".opts", ".xml", ".xml.dist"].contains(&rest)
        })
    };
    MACHINERY.contains(&name.file)
        || name.file.starts_with(".yarnrc")
        || matches!(name.kind, "mk" | "sh" | "bash" | "zsh")
        || name.folders.last() == Some(&".cargo")
        || RUNNERS.iter().any(settings)
}

/// A file with tests, and not the data beside them.
pub(in super::super) fn holds_tests(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    let data = ["snap", "json", "csv", "txt", "xml", "md"];
    name.tests() && !data.contains(&name.kind)
}

/// A text or a picture that no program is made of. In a folder that a build or
/// the running product reads, it can be a part of the product.
pub(super) fn document(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    let text = matches!(name.kind, "md" | "markdown" | "txt" | "rst" | "adoc")
        && name.file != "robots.txt"
        || TEXTS.contains(&name.file);
    let picture = matches!(
        name.kind,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "svg"
    );
    (text || picture) && !governs_checks(&path) && !name.inside(PRODUCT) && !name.inside(BUILDS)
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
    fn some_files_decide_how_the_tests_start() {
        for path in [
            "package.json",
            "web/package.json",
            ".npmrc",
            ".yarnrc.yml",
            ".yarnrc",
            ".pnpmfile.cjs",
            "pnpm-workspace.yaml",
            "GNUmakefile",
            "makefile",
            "Makefile",
            "rules.mk",
            "justfile",
            "Justfile",
            ".justfile",
            "tools/run.sh",
            "tools/run.bash",
            "tools/run.zsh",
            ".mocharc.yml",
            "vitest.config.ts",
            "web/jest.config.js",
            "playwright.config.ts",
            "pytest.ini",
            ".cargo/config.toml",
        ] {
            assert!(machinery(path), "{path}");
        }
        for path in [
            "src/cart.js",
            "test/cart.test.js",
            "test/tap.js",
            "src/vite.ts",
            "package-lock.json",
            "README.md",
            "src/config.js",
            "make.js",
        ] {
            assert!(!machinery(path), "{path}");
        }
    }

    #[test]
    fn documents_are_texts_and_pictures_outside_of_the_product() {
        for path in [
            "README.md",
            "AGENTS.md",
            "LICENSE",
            "notes.txt",
            "docs/guide/start.md",
            "docs/screen.png",
            "logo.svg",
            "packages/api/CHANGELOG.md",
        ] {
            assert!(document(path), "{path}");
        }
        for path in [
            "src/content/post.md",
            "src/logo.png",
            "public/robots.txt",
            "robots.txt",
            "images/logo.png",
            "prompts/review.md",
            "dist/readme.txt",
            "tests/README.md",
            "test/fixtures/order.txt",
            "requirements.txt",
            "CMakeLists.txt",
            "docs/page.mdx",
            "docs/conf.py",
            "package.json",
            "deploy",
            "src/cart.js",
        ] {
            assert!(!document(path), "{path}");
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
            "junit-api.xml",
            "test-output.txt",
            "web/jest-results.json",
            "pytest_report.xml",
            "TestResults.xml",
            "unit.tests-report.html",
        ] {
            assert!(leftover(path), "{path}");
        }
        for path in [
            "src/coverage/plan.js",
            "src/report.html",
            "report.html",
            "results.json",
            "src/data/latest-results.json",
            "public/contest-report.csv",
            "attestation-report.json",
            "content/testimonial-results.json",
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
            "justfile",
            "Rakefile",
            "turbo.json",
            "pnpm-workspace.yaml",
            "vitest.workspace.ts",
            "jest.setup.js",
            "karma.conf.js",
            "go.work",
            "settings.gradle.kts",
            ".python-version",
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
