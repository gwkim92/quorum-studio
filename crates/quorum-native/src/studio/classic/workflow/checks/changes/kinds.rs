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

// Settings of package managers and test programs.
const SETTINGS: &[&str] = &[
    ".npmrc",
    ".pnpmfile.cjs",
    "pnpm-workspace.yaml",
    "pytest.ini",
    "tox.ini",
    "setup.cfg",
    ".rspec",
];

// Each has a file with settings, for example .mocharc.yml, vite.config.ts and
// .eslintignore.
const PROGRAMS: &[&str] = &[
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
    "eslint",
    "biome",
    "prettier",
    "stylelint",
];

// Files in a programming language.
const CODE: &[&str] = &[
    "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "vue", "svelte", "py", "rb", "php", "pl",
    "lua", "rs", "go", "c", "h", "cc", "cpp", "cxx", "hh", "hpp", "m", "mm", "swift", "java", "kt",
    "kts", "scala", "groovy", "cs", "fs", "dart", "ex", "exs", "erl", "hs", "ml", "zig", "jl", "r",
];

const TOOLS: &[&str] = &[
    "script",
    "scripts",
    "tool",
    "tools",
    "tooling",
    "ci",
    ".ci",
    ".github",
    ".circleci",
    ".gitlab",
];

const CHECKS: &[&str] = &[
    "test", "tests", "spec", "specs", "check", "checks", "checker", "verify", "lint", "linter",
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

/// A file of a closed list that decides what a check looks at, wherever it is:
/// the settings of package managers, test programs, compilers and linters.
/// What only one check reads is found by its name in that check.
pub(in super::super) fn settles_checks(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    let bare = name.file.trim_start_matches('.');
    let settings = |program: &&str| {
        let marks = ["rc", "ignore", ".config", ".conf", ".setup.", ".workspace"];
        bare.strip_prefix(*program).is_some_and(|rest| {
            marks.iter().any(|mark| rest.starts_with(mark))
                || [".json", ".jsonc", ".opts", ".xml", ".xml.dist"].contains(&rest)
        })
    };
    let compiler =
        name.kind == "json" && ["tsconfig", "jsconfig"].iter().any(|s| bare.starts_with(s));
    SETTINGS.contains(&name.file)
        || compiler
        || name.kind == "mk"
        || name.file.starts_with(".yarnrc")
        || PROGRAMS.iter().any(settings)
}

/// What a file is that stands in the text of a check.
#[derive(Debug, PartialEq, Eq)]
pub(in super::super) enum Named {
    /// A part of the check. Settings are none if the check writes them, and
    /// without an ending the content tells whether it is a script.
    Part,
    Settings,
    Program,
    Other,
}

/// A program in the text of a check can also be what the check looks at, so its
/// folder or its name has to say that it is a tool. New and changed tests are
/// what a run should bring.
pub(in super::super) fn named_as(path: &str) -> Named {
    let lower = path.to_ascii_lowercase();
    let name = Name::of(&lower);
    let part = match name.kind {
        "sh" | "bash" | "zsh" | "fish" | "ksh" | "dash" | "bats" | "ps1" | "bat" | "cmd" => true,
        "json" | "jsonc" | "json5" | "yaml" | "yml" | "toml" | "xml" | "ini" | "cfg" | "conf"
        | "config" | "properties" | "env" => return Named::Settings,
        _ if name.file.starts_with(".env") => return Named::Settings,
        kind if name.stem.is_empty() && kind.ends_with("rc") => return Named::Settings,
        "" | "justfile" => match name.file.trim_start_matches('.') {
            "makefile" | "gnumakefile" | "justfile" | "rakefile" | "dockerfile" => true,
            _ => return Named::Program,
        },
        kind if !CODE.contains(&kind) => false,
        _ if holds_tests(path) => {
            let marked = TEST_MARKS.iter().any(|mark| name.stem.ends_with(mark));
            name.stem.starts_with("run") && !marked
        }
        _ => {
            let file = path.rsplit('/').next().unwrap_or_default();
            name.inside(TOOLS) || spoken(file).any(|word| CHECKS.contains(&word.as_str()))
        }
    };
    if part { Named::Part } else { Named::Other }
}

/// Whether an option or a variable names a place to write, for example
/// `--outputFile`, `--junitxml` and `COVERAGE_REPORT`.
pub(in super::super) fn names_an_output(name: &str) -> bool {
    let says = |word: &str| match word {
        "out" | "outfile" | "outdir" | "destination" | "log" | "logs" | "logfile" => true,
        "report" | "reports" | "result" | "results" | "coverage" | "cache" => true,
        _ => word.starts_with("output") || word.starts_with("junit"),
    };
    spoken(name).any(|word| says(&word))
}

/// The words in a name like checkTypes.mjs or run-tests.py.
fn spoken(name: &str) -> impl Iterator<Item = String> {
    let mut words = vec![String::new()];
    let mut small = false;
    for c in name.chars() {
        if !c.is_alphanumeric() || small && c.is_uppercase() {
            words.push(String::new());
        }
        small = c.is_lowercase();
        if let Some(word) = words.last_mut().filter(|_| c.is_alphanumeric()) {
            word.extend(c.to_lowercase());
        }
    }
    words.into_iter()
}

/// A file with tests, and neither the data beside them nor a shell file that
/// starts them.
fn holds_tests(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = Name::of(&path);
    let others = [
        "snap", "json", "csv", "txt", "xml", "md", "sh", "bash", "zsh",
    ];
    (name.tests() || matches!(name.stem, "test" | "tests")) && !others.contains(&name.kind)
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
    fn a_closed_list_of_files_settles_what_a_check_looks_at() {
        for path in [
            ".npmrc",
            ".yarnrc.yml",
            ".yarnrc",
            ".pnpmfile.cjs",
            "pnpm-workspace.yaml",
            "rules.mk",
            ".mocharc.yml",
            "vitest.config.ts",
            "vitest.workspace.ts",
            "web/jest.config.js",
            "playwright.config.ts",
            "pytest.ini",
            "tsconfig.json",
            "web/tsconfig.build.json",
            "jsconfig.json",
            ".eslintrc.json",
            "eslint.config.mjs",
            ".eslintignore",
            "biome.json",
            "biome.jsonc",
            ".prettierrc",
            ".prettierignore",
            "stylelint.config.js",
            ".stylelintignore",
            "jest.setup.js",
            "web/vitest.setup.ts",
        ] {
            assert!(settles_checks(path), "{path}");
        }
        for path in [
            "src/cart.js",
            "test/cart.test.js",
            "test/tap.js",
            "tests/conftest.py",
            "src/vite.ts",
            "src/tsconfig.ts",
            "src/setup.js",
            "tools/run.sh",
            "go.mod",
            "package-lock.json",
            "README.md",
            "src/config.js",
            // These depend on the check.
            "package.json",
            "Cargo.toml",
            "Makefile",
        ] {
            assert!(!settles_checks(path), "{path}");
        }
        for path in ["test.js", "tests.mjs", "test/run.mjs", "src/cart.spec.ts"] {
            assert!(holds_tests(path), "{path}");
        }
        for path in [
            "src/latest.js",
            "test/orders.json",
            "tools/run.mjs",
            "test.sh",
        ] {
            assert!(!holds_tests(path), "{path}");
        }
    }

    #[test]
    fn a_program_belongs_to_a_check_only_if_its_place_or_its_name_says_so() {
        for path in [
            "tools/run.mjs",
            "scripts/build.ts",
            ".github/size.js",
            "ci/all.py",
            "src/check-types.mjs",
            "checkTypes.mjs",
            "run-tests.py",
            "verify_all.rb",
            "lint.js",
            "test/run.mjs",
            "tests/run-tests.py",
            // Nobody takes these for a product.
            "src/run.sh",
            "tools/Makefile",
            "ci/Dockerfile",
        ] {
            assert_eq!(named_as(path), Named::Part, "{path}");
        }
        for path in [
            "src/rules.json",
            "test/orders.json",
            "test/limits.yaml",
            ".env",
            ".env.test",
            "ci/.lintrc",
        ] {
            assert_eq!(named_as(path), Named::Settings, "{path}");
        }
        for path in ["verify", "build/test_cart", "test/run"] {
            assert_eq!(named_as(path), Named::Program, "{path}");
        }
        for path in [
            "src/cart.js",
            "src/checkout.js",
            "src/latest.ts",
            "src/inspector.py",
            "cart.c",
            "lib/tools.rs",
            // The tests themselves.
            "test/cart.test.js",
            "test/run.test.js",
            "test/cart.js",
            "cart_test.go",
            // No program, no script and no settings.
            "test.log",
            "checks/result.dat",
        ] {
            assert_eq!(named_as(path), Named::Other, "{path}");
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
