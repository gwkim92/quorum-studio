//! The files that decide what the checks of a project mean, and a digest of
//! each. Their texts stay in here, because they can hold a key.
use super::super::changes::{Named, named_as, names_an_output, settles_checks};
use super::super::project::{Reader, recipe, recipe_files, script_of};
use super::*;
use std::io::Read;

// A project has far fewer of them. One digest stands for all others.
const FILES: usize = 200;
const LARGEST: u64 = 16 * 1024 * 1024;
// The members of a workspace.
const MEMBERS: usize = 200;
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

// What ends a word of a command or a recipe.
fn ends(c: char) -> bool {
    c.is_whitespace() || "'\"`;|&(),<".contains(c)
}

/// The words of a command or a recipe that can be a name or a path. A line of
/// a recipe can start with signs for make or just.
fn words(text: &str) -> impl Iterator<Item = String> {
    let lines = text.split(['\n', ';']).flat_map(|line| {
        let line = line.trim_start().trim_start_matches(['@', '-', '+']);
        line.split(|c| ends(c) || "=>".contains(c))
    });
    lines.filter(|word| !word.is_empty()).map(plain)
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

/// The places where a text has something written: behind `>`, `tee` and `-o`,
/// and the value of an option or a variable whose name says so.
fn written(text: &str) -> impl Iterator<Item = String> {
    let mut next = false;
    let text = text.replace(">>", ">").replace('>', " > ");
    let words = text.split(ends).filter(|word| !word.is_empty());
    let places = words.filter_map(|word| {
        let (name, value) = word.split_once('=').unwrap_or((word, ""));
        let option = name.starts_with('-');
        let says = name == "-o" || (option || word.contains('=')) && names_an_output(name);
        if ["-a", "--append"].contains(&word) {
            return None;
        }
        let place = match (says, next && !option) {
            (true, _) => value,
            (_, true) => word,
            _ => "",
        };
        next = [">", "tee"].contains(&word) || says && value.is_empty();
        (!place.is_empty()).then(|| plain(place))
    });
    places.collect::<Vec<_>>().into_iter()
}

/// The words in the texts of some checks: in the commands, in the scripts that
/// they start and in the recipes. Nobody follows them any further.
pub(super) struct Texts<'a> {
    root: &'a Path,
    /// The names that can be a script of package.json.
    pub(super) scripts: Names,
    words: Names,
    /// Where these texts have something written.
    written: Names,
}

impl<'a> Texts<'a> {
    pub(super) fn of(files: &Reader<'a>, checks: &[&String]) -> Self {
        let manifest = files.manifest().unwrap_or_default();
        let (mut scripts, mut all, mut places) = (Names::new(), Names::new(), Names::new());
        for check in checks {
            all.extend(words(check));
            places.extend(written(check));
            let Some((_, name)) = script_of(check) else {
                continue;
            };
            for name in [name.to_owned(), format!("pre{name}"), format!("post{name}")] {
                let text = manifest["scripts"][&name].as_str().unwrap_or_default();
                all.extend(words(text));
                places.extend(written(text));
                scripts.extend(words(text).chain([name]));
            }
        }
        for program in ["make", "just"] {
            if all.contains(program) {
                let rules = files.recipes(program).unwrap_or_default();
                let recipes = all.iter().filter_map(|name| recipe(&rules, program, name));
                for text in recipes.collect::<Vec<_>>() {
                    all.extend(words(&text));
                    places.extend(written(&text));
                }
            }
        }
        Self {
            root: files.root,
            scripts,
            words: all,
            written: places,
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
    /// they write is none. The settings in a manifest are compared without its
    /// dependencies.
    pub(super) fn name(&self, path: &str) -> bool {
        let manifest = path == "package.json" || MANIFESTS.contains(&path);
        !manifest
            && self.words.contains(path)
            && match named_as(path) {
                Named::Part => true,
                Named::Settings => !self.written.contains(path),
                Named::Program => runs_as_script(self.root, path),
                Named::Other => false,
            }
    }

    /// The manifests of the members of a workspace, each read like the one at
    /// the top. A folder that nobody lists in a plain way is not looked at.
    pub(super) fn members(&self, files: &Reader) -> Digests {
        let npm = files.manifest().unwrap_or_default()["workspaces"].take();
        let npm = npm.as_array().or(npm["packages"].as_array()).cloned();
        let npm = npm.unwrap_or_default().into_iter();
        let npm = npm.filter_map(|dir| Some(("package.json", dir.as_str()?.to_owned())));
        let cargo = files.text("Cargo.toml").unwrap_or_default();
        let cargo = manifest::members(&cargo).into_iter();
        let listed = npm.chain(cargo.map(|dir| ("Cargo.toml", dir)));
        let paths = listed.flat_map(|(name, dir)| {
            let dirs = folders(files, &dir).into_iter();
            dirs.map(move |dir| format!("{dir}/{name}"))
        });
        let known = paths.filter_map(|path| Some((path.clone(), self.member(files, &path)?)));
        known.take(MEMBERS).collect()
    }

    fn member(&self, files: &Reader, path: &str) -> Option<String> {
        let whole = of_file(self.root, path)?;
        let Some(text) = files.text(path) else {
            return Some(whole);
        };
        if path.ends_with(".toml") {
            return Some(manifest::settings(&text).map_or(whole, digest));
        }
        let Ok(manifest) = serde_json::from_str::<Value>(&text) else {
            return Some(whole);
        };
        // Its own test script starts others by their names.
        let scripts = &manifest["scripts"];
        let started = self
            .scripts
            .iter()
            .filter_map(|name| scripts[name].as_str());
        let names: Names = started
            .flat_map(words)
            .chain(self.scripts.clone())
            .collect();
        let scripts: Vec<_> = names.iter().map(|name| &scripts[name]).collect();
        Some(digest(json!([scripts, fields(&manifest)]).to_string()))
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
            .filter_map(|path| Some((path.clone(), of_file(self.root, &path)?)));
        let mut known: Digests = known.collect();
        if let Some(last) = known.keys().nth(FILES).cloned() {
            let rest = known.split_off(&last);
            known.insert(PROJECT.into(), digest(json!(rest).to_string()));
        }
        known
    }
}

/// The folders that one entry of a workspace stands for.
fn folders(files: &Reader, entry: &str) -> Vec<String> {
    let entry = plain(entry);
    let Some(start) = entry.strip_suffix('*') else {
        return vec![entry];
    };
    let end = start.rfind('/').map_or(0, |at| at + 1);
    let (dir, start) = start.split_at(end);
    let names = files.names(dir).filter(|name| name.starts_with(start));
    let mut dirs: Vec<_> = names.map(|name| format!("{dir}{name}")).collect();
    dirs.sort();
    dirs
}

/// The first two bytes of a script say so. A built program has others. What
/// leads out of the project counts, because nobody reads it.
fn runs_as_script(root: &Path, path: &str) -> bool {
    let place = root.join(path);
    let Ok(real) = place.canonicalize() else {
        return place.is_symlink();
    };
    let scripted = || {
        let mut start = Vec::new();
        let file = std::fs::File::open(&real);
        let read = file.and_then(|file| file.take(2).read_to_end(&mut start));
        read.is_err() || start == b"#!"
    };
    let inside = root.canonicalize().is_ok_and(|root| real.starts_with(root));
    !inside || real.is_file() && scripted()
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
pub(super) fn moved<'a>(
    root: &Path,
    before: &'a Digests,
    now: &Digests,
) -> impl Iterator<Item = &'a String> {
    let moved = move |(path, was): &(&String, &String)| {
        let is = match path.as_str() {
            PROJECT => now.get(PROJECT).cloned(),
            path => of_file(root, path),
        };
        *was == UNKNOWN || is.as_ref() != Some(*was)
    };
    before.iter().filter(moved).map(|(path, _)| path)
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

    #[test]
    fn a_text_names_its_places_to_write() {
        for (text, places) in [
            ("jest --outputFile=out/a.json b.json", &["out/a.json"][..]),
            ("jest --outputFile ./a.json b.json", &["a.json"]),
            ("jest --outputFile=\"a.json\" -c b.json", &["a.json"]),
            ("pytest --junitxml=a.xml -c b.ini", &["a.xml"]),
            ("JEST_JUNIT_OUTPUT=a.xml jest -c b.json", &["a.xml"]),
            ("node --test-reporter-destination a.xml b.js", &["a.xml"]),
            ("node a.mjs>a.json && cat b.json", &["a.json"]),
            ("node a.mjs 2>> a.json < b.json", &["a.json"]),
            ("node a.mjs | tee -a a.json", &["a.json"]),
            ("cc -o build/../a.json b.c", &["a.json"]),
            ("eslint --cache --config b.json", &[]),
            ("node --test-reporter=./b.json c.js", &[]),
            ("npm run report b.json", &[]),
            ("vitest --config b.json --run", &[]),
        ] {
            let found: Vec<_> = written(text).collect();
            assert_eq!(found, places, "{text}");
        }
    }

    #[test]
    fn a_file_without_an_ending_counts_if_it_is_a_script() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::write(root.join("verify"), "#!/bin/sh\n").unwrap();
        fs::write(root.join("test_cart"), b"\xcf\xfa\xed\xfe").unwrap();
        fs::write(root.join("empty"), "").unwrap();
        fs::create_dir(root.join("tests")).unwrap();
        std::os::unix::fs::symlink("../outside", root.join("linked")).unwrap();
        let check = "npm test".to_owned();
        let text =
            json!({"scripts":{"test":"./verify && ./test_cart ./empty ./tests ./gone ./linked"}});
        fs::write(root.join("package.json"), text.to_string()).unwrap();
        let texts = Texts::of(&Reader::of(&root), &[&check]);
        for (path, counts) in [
            ("verify", true),
            ("test_cart", false),
            ("empty", false),
            ("tests", false),
            ("gone", false),
            // Nobody knows what is there.
            ("linked", true),
        ] {
            assert_eq!(texts.name(path), counts, "{path}");
        }
    }
}
