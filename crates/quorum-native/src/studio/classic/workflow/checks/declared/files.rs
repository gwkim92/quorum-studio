//! The files that decide what the checks of a project mean, and a digest of
//! each. Their texts stay in here, because they can hold a key.
use super::super::changes::{Named, named_as, settles_checks};
use super::super::project::{Reader, recipe, recipe_files, script_of};
use super::*;
use std::io::Read;

// A project has far fewer of them. One digest stands for all others.
const FILES: usize = 200;
const LARGEST: u64 = 16 * 1024 * 1024;
/// Nobody could read this file, so nobody knows whether it is the same.
pub(super) const UNKNOWN: &str = "?";

/// What only the checks of one program read, in any folder.
const PROGRAMS: &[(&[&str], &[&str])] = &[
    (&["cargo"], &[".cargo/config.toml", ".cargo/config"]),
    (&["pytest"], &["conftest.py"]),
    (&["nox"], &["noxfile.py"]),
    (&["mvn", "mvnw"], &["pom.xml"]),
    (
        &["gradle", "gradlew"],
        &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
            "gradle.properties",
        ],
    ),
    (&["swift"], &["Package.swift"]),
];
// They stand at the top of the project, or here.
const FOLDERS: &[&str] = &["", "tests/", "test/"];

// Options that take a place to write, behind `=` or as the next word.
const WRITERS: &str = "-o --outputFile --output-file --test-reporter-destination --junitxml \
    --junit-xml --coverageDirectory --coverage-dir --cov-report --cache-dir --cache-location \
    --log-file";
// The last word in the name of any other option or variable for one.
const PLACES: &str = "out output outfile outdir outputfile destination dest logfile junitxml \
    junit reportfile reportdir";
// A name with one of these in it is for something else.
const OTHERS: &str = "config rc start schema threshold name input";
// The word behind each of them is a file that it runs or another command.
const STARTERS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "fish", ".", "source", "node", "bun", "tsx", "npx",
    "python", "python3", "ruby", "perl", "php", "make", "env", "exec", "time",
];
// What ends a word of a command or a recipe.
fn ends(c: char) -> bool {
    c.is_whitespace() || "'\"`;|&(),<".contains(c)
}

/// The words of a command or a recipe that can be a name or a path. A line of
/// a recipe can start with signs for make or just.
fn words(text: &str) -> impl Iterator<Item = String> {
    let lines = text
        .split(['\n', ';'])
        .flat_map(|line| without_signs(line).split(|c| ends(c) || "=>".contains(c)));
    lines.filter(|word| !word.is_empty()).map(plain)
}

fn without_signs(line: &str) -> &str {
    line.trim_start().trim_start_matches(['@', '-', '+'])
}

/// One form for each path.
fn plain(word: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for (n, part) in word.split('/').enumerate() {
        match part {
            "." | "" if n > 0 || part == "." => {}
            ".." if parts.last().is_some_and(|last| !["", ".."].contains(last)) => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// Whether the last word in the name of an option or a variable says that its
/// value is a place to write.
fn names_a_place(name: &str) -> bool {
    let name = name.to_lowercase();
    let words: Vec<_> = name.split(|c: char| !c.is_alphanumeric()).collect();
    match words.as_slice() {
        // For example `--outputFile.json` and `JEST_JUNIT_OUTPUT_NAME`.
        ["", "", "outputfile", "json" | "html" | "blob"] => true,
        [.., "output", "file" | "name" | "dir"] => true,
        [.., last] => {
            PLACES.split(' ').any(|place| place == *last)
                && !OTHERS.split(' ').any(|other| name.contains(other))
        }
        [] => false,
    }
}

/// The words in the texts of some checks: in the commands, in the scripts that
/// they start and in the recipes. Nobody follows them any further.
pub(super) struct Texts<'a> {
    root: &'a Path,
    /// The names that can be a script of package.json.
    pub(super) scripts: Names,
    words: Names,
    /// Where these texts have something written: behind `>`, `tee` and an option
    /// or a variable for it.
    written: Names,
    /// What they start or have an interpreter run.
    started: Names,
}

impl<'a> Texts<'a> {
    pub(super) fn of(files: &Reader<'a>, checks: &[&String]) -> Self {
        let manifest = files.manifest().unwrap_or_default();
        let mut texts = Self {
            root: files.root,
            scripts: Names::new(),
            words: Names::new(),
            written: Names::new(),
            started: Names::new(),
        };
        for check in checks {
            texts.take(check);
            let Some((_, name)) = script_of(check) else {
                continue;
            };
            for name in [name.to_owned(), format!("pre{name}"), format!("post{name}")] {
                let text = manifest["scripts"][&name].as_str().unwrap_or_default();
                texts.take(text);
                texts.scripts.extend(words(text).chain([name]));
            }
        }
        for program in ["make", "just"] {
            if texts.calls(&[program]) {
                let rules = files.recipes(program).unwrap_or_default();
                let names = texts.words.iter();
                let recipes: Vec<_> = names
                    .filter_map(|name| recipe(&rules, program, name))
                    .collect();
                recipes.iter().for_each(|text| texts.take(text));
            }
        }
        texts
    }

    fn take(&mut self, text: &str) {
        self.words.extend(words(text));
        let text = text.replace(">>", ">").replace('>', " > ");
        let text = text.replace("=\"", "=").replace("='", "=");
        for command in text.split(['\n', ';', '&', '|', '(']) {
            let (mut writes, mut starts) = (false, true);
            for word in without_signs(command).split(ends) {
                if ["", "-a", "--append"].contains(&word) {
                    continue;
                }
                let (name, value) = word.split_once('=').unwrap_or((word, ""));
                let option = word.starts_with('-');
                let writer = WRITERS.split(' ').any(|writer| writer == name);
                let place = if writer || name != word && names_a_place(name) {
                    value
                } else if writes && !option {
                    word
                } else {
                    ""
                };
                if !place.is_empty() {
                    // For example `xml:coverage.xml`.
                    let place = place.rsplit(':').next().unwrap_or_default();
                    self.written.insert(plain(place));
                } else if starts && !option && name == word && word != ">" {
                    self.started.insert(plain(word));
                    starts = STARTERS.contains(&word.rsplit('/').next().unwrap_or_default());
                }
                writes = [">", "tee"].contains(&word) || writer && name == word;
            }
        }
    }

    pub(super) fn calls(&self, programs: &[&str]) -> bool {
        programs.iter().any(|program| self.words.contains(*program))
    }

    /// Whether the name of this file alone makes it a file of these checks.
    pub(super) fn settle(&self, path: &str) -> bool {
        let here = |file: &&str| {
            path.strip_suffix(file)
                .is_some_and(|dir| dir.is_empty() || dir.ends_with('/'))
        };
        settles_checks(path)
            || self.recipes(path)
            || PROGRAMS
                .iter()
                .any(|(programs, files)| self.calls(programs) && files.iter().any(here))
    }

    pub(super) fn recipes(&self, path: &str) -> bool {
        let of = |program: &&str| self.calls(&[*program]) && recipe_files(program).contains(&path);
        ["make", "just"].iter().any(of)
    }

    /// Whether a text of these checks names this file as a part of them. What
    /// they write is none, but what they start always is. The settings in a
    /// manifest are compared without its dependencies.
    pub(super) fn name(&self, path: &str) -> bool {
        let manifest = path == "package.json" || MANIFESTS.contains(&path);
        let started = self.started.contains(path);
        let written = self.written.contains(path) && !started;
        !manifest
            && self.words.contains(path)
            && match named_as(path) {
                Named::Part => true,
                Named::Settings => !written,
                Named::Unknown(says) => {
                    (says || started) && !written && is_no_program(self.root, path)
                }
                Named::Other => false,
            }
    }

    /// Whether this is a manifest below the top that a program of these checks
    /// reads.
    pub(super) fn reads(&self, path: &str) -> bool {
        let Some((folder, name)) = path.rsplit_once('/') else {
            return false;
        };
        folder.split('/').all(|folder| folder != "node_modules")
            && match name {
                "package.json" => self.calls(&["npm", "npx", "pnpm", "yarn", "bun", "node"]),
                "Cargo.toml" => self.calls(&["cargo"]),
                _ => false,
            }
    }

    /// The manifests below the top, each read like the one there.
    pub(super) fn members(&self, files: &Reader, listed: &[String]) -> Digests {
        let read = listed.iter().filter(|path| self.reads(path));
        let known = read.filter_map(|path| Some((path.clone(), self.digest(files, path)?)));
        short(known.collect())
    }

    /// The digest of a file, or of what a manifest below the top says beside
    /// its dependencies and version.
    pub(super) fn digest(&self, files: &Reader, path: &str) -> Option<String> {
        let whole = of_file(self.root, path)?;
        let text = Some(path).filter(|path| self.reads(path));
        let Some(text) = text.and_then(|path| files.text(path)) else {
            return Some(whole);
        };
        if path.ends_with(".toml") {
            return Some(manifest::settings(&text).map_or(whole, digest));
        }
        let Ok(manifest) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
        else {
            return Some(whole);
        };
        // Nobody knows which of its scripts a check starts.
        let known = json!([manifest["scripts"], fields(&manifest)]);
        Some(digest(known.to_string()))
    }

    /// The digests of all of these files that are there.
    pub(super) fn digests(&self, files: &Reader) -> Digests {
        let bound = PROGRAMS.iter().flat_map(|(_, files)| *files);
        let bound = bound.flat_map(|file| FOLDERS.iter().map(move |dir| format!("{dir}{file}")));
        let settled = files
            .names("")
            .chain(bound)
            .filter(|path| self.settle(path));
        let named = self.words.iter().filter(|path| self.name(path)).cloned();
        let paths: Names = settled.chain(named).collect();
        let known = paths
            .into_iter()
            .filter_map(|path| Some((path.clone(), self.digest(files, &path)?)));
        short(known.collect())
    }
}

/// The first of them one by one, and one digest for all others.
fn short(mut known: Digests) -> Digests {
    if let Some(last) = known.keys().nth(FILES).cloned() {
        let rest = known.split_off(&last);
        known.insert(PROJECT.into(), digest(json!(rest).to_string()));
    }
    known
}

/// The manifests that Git knows, also new ones. None if nobody can tell.
pub(super) async fn manifests(project: &Path) -> Option<Vec<String>> {
    let args = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        ":(glob)**/package.json",
        ":(glob)**/Cargo.toml",
    ];
    let (list, cut) = crate::git_call::ask(project, &args, LARGEST).await.ok()?;
    let list = String::from_utf8(list).ok().filter(|_| !cut)?;
    Some(list.split_terminator('\0').map(str::to_owned).collect())
}

/// Whether there is a file and it is no program that was built. What nobody can
/// read and what leads out of the project counts.
fn is_no_program(root: &Path, path: &str) -> bool {
    let place = root.join(path);
    let Ok(real) = place.canonicalize() else {
        return place.is_symlink();
    };
    let built = || {
        let mut start = Vec::new();
        let file = std::fs::File::open(&real);
        let read = file.and_then(|file| file.take(8192).read_to_end(&mut start));
        // Linux and Mac. All others have a zero near their start, like these.
        let says = match start.get(..4) {
            Some(b"\x7fELF" | b"\xca\xfe\xba\xbe" | b"\xca\xfe\xba\xbf") => true,
            Some(b"\xfe\xed\xfa\xce" | b"\xfe\xed\xfa\xcf") => true,
            Some(b"\xce\xfa\xed\xfe" | b"\xcf\xfa\xed\xfe") => true,
            _ => start.contains(&0) && !start.starts_with(b"#!"),
        };
        read.is_ok() && says
    };
    let inside = root.canonicalize().is_ok_and(|root| real.starts_with(root));
    !inside || real.is_file() && !built()
}

/// The digest of what is in this file. None if there is no file.
fn of_file(root: &Path, path: &str) -> Option<String> {
    let inside = |part| matches!(part, std::path::Component::Normal(_));
    if !Path::new(path).components().all(inside) {
        return None;
    }
    let place = root.join(path);
    let info = place.symlink_metadata().ok()?;
    let root = root.canonicalize().ok()?;
    match place.canonicalize() {
        Ok(real) if real.starts_with(&root) => real.is_file().then(|| {
            let bytes = quorum_files::read_bytes(&real, LARGEST);
            bytes.map_or(UNKNOWN.into(), digest)
        }),
        // Nobody reads anything outside of the project.
        _ if info.is_symlink() => {
            let target = std::fs::read_link(&place).ok()?;
            Some(digest(target.as_os_str().as_encoded_bytes()))
        }
        _ => None,
    }
}

/// The files that differ from their digests of before.
pub(super) fn moved(before: &Digests, now: impl Fn(&str) -> Option<String>) -> Names {
    let moved =
        |(path, was): &(&String, &String)| *was == UNKNOWN || now(path).as_ref() != Some(*was);
    let moved = before.iter().filter(moved);
    moved.map(|(path, _)| path.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_word_of_a_recipe_has_one_form() {
        for (line, word) in [
            ("@./verify.sh", "verify.sh"),
            ("-@./verify.sh --all", "verify.sh"),
            ("+ ./ci/../verify.sh", "verify.sh"),
            ("true; @-./verify.sh", "verify.sh"),
            ("sh ./tools//a/../run.sh", "tools/run.sh"),
            ("@cargo test", "cargo"),
            ("sh ../run.sh", "../run.sh"),
            ("sh /opt/run.sh", "/opt/run.sh"),
            ("go test ./...", "..."),
        ] {
            assert!(words(line).any(|one| one == word), "{line}");
        }
        assert!(!words("npm test -- @./verify.sh").any(|one| one == "verify.sh"));
    }

    /// A project whose test is this script, with one file.
    fn with(root: &Path, script: &str, path: &str, content: &[u8]) {
        let text = json!({"scripts":{"test":script}});
        fs::write(root.join("package.json"), text.to_string()).unwrap();
        let place = root.join(path);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, content).unwrap();
    }

    #[test]
    fn a_text_names_its_places_to_write() {
        for (text, places) in [
            ("jest --outputFile=out/a.json b.json", &["out/a.json"][..]),
            ("jest --outputFile ./a.json b.json", &["a.json"]),
            ("jest --outputFile=\"a.json\" -c b.json", &["a.json"]),
            ("jest --coverageDirectory a.json b.json", &["a.json"]),
            ("vitest --outputFile.junit=a.xml", &["a.xml"]),
            ("pytest --junitxml=a.xml -c b.ini", &["a.xml"]),
            ("pytest --junit-xml a.xml -c b.ini", &["a.xml"]),
            ("pytest --cov-report=xml:a.xml b.ini", &["a.xml"]),
            ("pytest --cov-report xml:a.xml b.ini", &["a.xml"]),
            ("pytest --log-file a.json b.ini", &["a.json"]),
            ("eslint --cache-location a.json b.js", &["a.json"]),
            ("JEST_JUNIT_OUTPUT=a.xml jest -c b.json", &["a.xml"]),
            ("JEST_JUNIT_OUTPUT_NAME=a.xml jest -c b.json", &["a.xml"]),
            (
                "OUTPUT_FILE=a.xml OUTPUT_FILE_SCHEMA=b.json node a.mjs",
                &["a.xml"],
            ),
            (
                "vitest --outputFile.json=a.json --config=b.json",
                &["a.json"],
            ),
            ("node a.mjs --report-dest=a.xml", &["a.xml"]),
            ("node --test-reporter-destination a.xml b.js", &["a.xml"]),
            ("node a.mjs>a.json && cat b.json", &["a.json"]),
            ("node a.mjs 2>> a.json < b.json", &["a.json"]),
            ("node a.mjs | tee -a a.json", &["a.json"]),
            ("cc -o build/../a.json b.c", &["a.json"]),
            ("eslint --cache --config b.json", &[]),
            ("jest --coverage b.json", &[]),
            ("jest --report-config b.json --results b.json", &[]),
            ("RESULTS_SCHEMA=b.json COVERAGE_REPORT=b.json jest", &[]),
            ("CONFIG_OUT=b.json jest --input-dest=b.json", &[]),
            ("jest --threshold-output=b.json --eslintrc-out=b.json", &[]),
            (
                "jest --start-output=b.json --filename-out=b.json --output-config=b.json",
                &[],
            ),
            // Only a known option takes the next word.
            ("node a.mjs --output b.json --out b.json", &[]),
            ("node --test-reporter=./b.json c.js", &[]),
            ("npm run report b.json", &[]),
            ("vitest --config b.json --run", &[]),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            with(&root, text, "b.json", b"{}");
            let texts = Texts::of(&Reader::of(&root), &[&"npm test".to_owned()]);
            let found: Vec<_> = texts.written.iter().collect();
            assert_eq!(found, places, "{text}");
            // What it reads stays a part of the check.
            assert_eq!(texts.name("b.json"), text.contains("b.json"), "{text}");
        }
    }

    #[test]
    fn a_file_with_another_ending_or_none_counts_by_its_place_and_its_content() {
        let text = b"exit 0\n";
        let (elf, mach) = (b"\x7fELF and more", b"\xcf\xfa\xed\xfe and more");
        let late = [b" ".repeat(8000), vec![0]].concat();
        let too_late = [b" ".repeat(8192), vec![0]].concat();
        for (script, path, content, counts) in [
            ("sh verify", "verify", &text[..], true),
            ("make -f rules", "rules", b"test:\n\ttrue\n", true),
            ("./verify", "verify", b"#!/bin/sh\n", true),
            // A script with an archive behind it is still a script.
            ("./verify", "verify", b"#!/bin/sh\n\0", true),
            ("./verify", "verify", b"", true),
            ("./verify", "verify", &too_late, true),
            ("./verify", "verify", &late, false),
            ("./test_cart", "test_cart", mach, false),
            (
                "./test_cart",
                "test_cart",
                b"\xca\xfe\xba\xbe and more",
                false,
            ),
            ("./build/test_cart", "build/test_cart", elf, false),
            ("./test_cart", "test_cart", b"MZ\x90\0", false),
            ("wasmtime test_cart", "test_cart", b"\0asm", false),
            ("node a.mjs > log && cat log", "log", text, false),
            ("cat a b > suite && sh suite", "suite", text, true),
            // An ending that nobody knows.
            ("./suite.run", "suite.run", text, true),
            ("./suite.run", "suite.run", elf, false),
            ("true && CI=1 ./suite.run", "suite.run", text, true),
            ("/bin/bash -e ./suite.inc --all", "suite.inc", text, true),
            ("env CI=1 node suite.inc", "suite.inc", text, true),
            ("cat suite.inc", "suite.inc", text, false),
            ("node a.mjs suite.inc", "suite.inc", text, false),
            ("node a.mjs ci/limits.dat", "ci/limits.dat", text, true),
            ("node a.mjs > ci/limits.dat", "ci/limits.dat", text, false),
            ("go test -coverprofile=c.out", "c.out", text, false),
            // The check looks at this one.
            ("node src/cart.js", "src/cart.js", text, false),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            with(&root, script, path, content);
            let texts = Texts::of(&Reader::of(&root), &[&"npm test".to_owned()]);
            assert_eq!(texts.name(path), counts, "{script} {content:?}");
        }
    }

    #[test]
    fn only_a_file_that_is_there_counts_or_one_that_nobody_can_read() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        with(&root, "./closed ./tests ./gone ./linked", "closed", b"\0");
        fs::create_dir(root.join("tests")).unwrap();
        symlink("../outside", root.join("linked")).unwrap();
        let closed = fs::Permissions::from_mode(0o000);
        fs::set_permissions(root.join("closed"), closed).unwrap();
        let unread = fs::read(root.join("closed")).is_err();
        let texts = Texts::of(&Reader::of(&root), &[&"npm test".to_owned()]);
        for (path, counts) in [
            ("closed", unread),
            ("tests", false),
            ("gone", false),
            ("linked", true),
        ] {
            assert_eq!(texts.name(path), counts, "{path}");
        }
    }
}
