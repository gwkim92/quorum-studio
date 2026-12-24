//! Which files the check of a project names: in its command, and in the scripts
//! and recipes that it calls by their names. Nothing runs for that.
use super::super::project::Reader;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

const MANAGERS: &[&str] = &[
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "npm-run-all",
    "run-s",
    "run-p",
    "concurrently",
    "wireit",
    "turbo",
    "lerna",
    "nx",
];
const MAKE: &[&str] = &["make", "gmake", "MAKE"];
const JUST: &[&str] = &["just"];
// The scripts and recipes of other folders are called, too.
const ELSEWHERE: &[&str] = &[
    "cd",
    "-C",
    "--cwd",
    "--dir",
    "--prefix",
    "-w",
    "-ws",
    "--workspace",
    "--workspaces",
    "workspace",
    "workspaces",
    "-r",
    "--recursive",
    "--filter",
    "turbo",
    "lerna",
    "nx",
];
const INTERPRETERS: &[&str] = &[
    "node", "tsx", "ts-node", "deno", "ruby", "python", "python3",
];
const SKIPPED: &[&str] = &["node_modules", "target", "dist", "build", "vendor"];
const FOLDERS: usize = 500;

/// A script or a rule. Without a name it counts for every call of its program.
struct Part {
    programs: &'static [&'static str],
    names: Vec<String>,
    text: String,
    folder: PathBuf,
}

/// Whether this line reads another file with recipes.
fn includes(line: &str) -> bool {
    let first = line.split_whitespace().next().unwrap_or_default();
    let words = ["include", "-include", "sinclude", "import", "mod"];
    words.contains(&first.trim_end_matches('?'))
}

fn rules(program: &str, text: &str, folder: &Path) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        if let Some(part) = parts.last_mut().filter(|_| line.starts_with([' ', '\t'])) {
            part.text.push('\n');
            part.text.push_str(line);
            continue;
        }
        let rule = line.split_once(':').filter(|(names, rest)| {
            let sets = program == "make" && names.contains('=');
            !sets && !rest.starts_with([':', '='])
        });
        // A line of make can name several targets, a recipe of just takes
        // parameters behind its name.
        let (programs, most) = match program {
            "just" => (JUST, 1),
            _ => (MAKE, usize::MAX),
        };
        let names = rule
            .map_or("", |(names, _)| names)
            .split_whitespace()
            .take(most);
        let names = names.filter(|name| !name.contains('%'));
        parts.push(Part {
            programs,
            names: names
                .map(|name| name.trim_start_matches('@').to_owned())
                .collect(),
            text: line.to_owned(),
            folder: folder.to_owned(),
        });
    }
    parts
}

/// Whether these recipes have one with that name.
pub(in super::super) fn has_target(text: &str, program: &str, name: &str) -> bool {
    let mut parts = rules(program, text, Path::new("")).into_iter();
    parts.any(|part| part.names.iter().any(|own| own == name))
}

fn parts(folder: &Path) -> Vec<Part> {
    let files = Reader::of(folder);
    let scripts = files
        .manifest()
        .and_then(|manifest| manifest["scripts"].as_object().cloned());
    let scripts = scripts.into_iter().flatten().map(|(name, text)| {
        // npm runs these together with the script that they are named after.
        let around = ["pre", "post"]
            .iter()
            .filter_map(|word| name.strip_prefix(word));
        Part {
            programs: MANAGERS,
            names: around.chain([name.as_str()]).map(str::to_owned).collect(),
            text: text.as_str().unwrap_or_default().to_owned(),
            folder: folder.to_owned(),
        }
    });
    let mut parts: Vec<_> = scripts.collect();
    for program in ["make", "just"] {
        let text = files.recipes(program).unwrap_or_default();
        parts.extend(rules(program, &text, folder));
    }
    parts
}

/// The folders of a project that can hold a package of their own, or nothing if
/// there are too many.
fn folders(root: &Path) -> Option<Vec<PathBuf>> {
    let (mut found, mut next) = (Vec::new(), vec![(root.to_owned(), 0)]);
    while let Some((folder, depth)) = next.pop() {
        for entry in folder.read_dir().into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let skipped = name.starts_with('.') || SKIPPED.contains(&name.as_ref());
            if !skipped && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                found.push(entry.path());
                if depth < 3 {
                    next.push((entry.path(), depth + 1));
                }
            }
        }
        if found.len() > FOLDERS {
            return None;
        }
    }
    Some(found)
}

/// A file with commands for a shell, by its name or by its first line.
pub(super) fn is_shell(path: &Path) -> bool {
    let known = path.extension().and_then(|kind| kind.to_str());
    if matches!(known, Some("sh" | "bash" | "zsh")) {
        return path.is_file();
    }
    let mut start = Vec::new();
    let plain = path.symlink_metadata().is_ok_and(|meta| meta.is_file());
    let file = plain.then(|| std::fs::File::open(path).ok()).flatten();
    let read = file.is_some_and(|file| file.take(120).read_to_end(&mut start).is_ok());
    let start = String::from_utf8_lossy(&start);
    let line = start.lines().next().unwrap_or_default();
    let program = line.split([' ', '/']).next_back().unwrap_or_default();
    read && line.starts_with("#!") && program.ends_with("sh")
}

/// Everything that a check names, as far as the host can follow it.
#[derive(Default)]
pub(super) struct Calls {
    // A word with a dot at its end names a file without its extension.
    words: BTreeSet<String>,
    scripts: BTreeSet<PathBuf>,
    /// It reads something that the host does not.
    pub(super) opaque: bool,
}

impl Calls {
    pub(super) fn of(root: &Path, command: &str) -> Self {
        let mut calls = Self::default();
        let mut open = parts(root);
        let mut elsewhere = false;
        let mut ruled = BTreeSet::new();
        calls.hear(root, command);
        loop {
            if !elsewhere && ELSEWHERE.iter().any(|word| calls.words.contains(*word)) {
                elsewhere = true;
                match folders(root) {
                    Some(folders) => open.extend(folders.iter().flat_map(|folder| parts(folder))),
                    None => calls.opaque = true,
                }
            }
            let (called, rest): (Vec<_>, _) = open.into_iter().partition(|part| calls.call(part));
            if called.is_empty() {
                break;
            }
            open = rest;
            for part in called {
                calls.opaque |= part.programs != MANAGERS && part.text.lines().any(includes);
                ruled.extend((!part.names.is_empty()).then_some(part.programs));
                calls.hear(&part.folder, &part.text);
            }
        }
        // Without a known target nobody knows which recipe runs.
        for programs in [MAKE, JUST] {
            calls.opaque |= calls.runs(programs) && !ruled.contains(programs);
        }
        calls
    }

    fn runs(&self, programs: &[&str]) -> bool {
        programs.iter().any(|program| self.words.contains(*program))
    }

    fn call(&self, part: &Part) -> bool {
        let said = |name: &String| {
            let mut words = self.words.iter();
            self.words.contains(name)
                || words.any(|word| {
                    word.strip_suffix('*')
                        .is_some_and(|start| name.starts_with(start))
                })
        };
        self.runs(part.programs) && (part.names.is_empty() || part.names.iter().any(said))
    }

    fn hear(&mut self, folder: &Path, text: &str) {
        let mut texts = vec![text.to_owned()];
        while let Some(text) = texts.pop() {
            let (mut program, mut module) = (false, false);
            let words = text.split(|c: char| c.is_whitespace() || "'\"`;|&()=,{}<>".contains(c));
            for word in words {
                let word = word.trim_start_matches(['@', '!']);
                let word = word.strip_prefix("npm:").unwrap_or(word);
                // "$ROOT/tools/run.mjs"
                let word = match word.split_once('/') {
                    Some((start, rest)) if start.starts_with('$') => rest,
                    _ => word,
                };
                let mut word = word.trim_end_matches('/');
                while let Some((".." | "." | "", rest)) = word.split_once('/') {
                    word = rest;
                }
                if matches!(word, "" | "." | "..") {
                    continue;
                }
                let path = folder.join(word);
                if self.scripts.insert(path.clone()) && is_shell(&path) {
                    match Reader::of(folder).text(word) {
                        Some(text) => texts.push(text),
                        None => self.opaque = true,
                    }
                }
                if module {
                    self.words.insert(word.replace('.', "/") + ".");
                }
                if word.contains('/') || program {
                    self.words.insert(format!("{word}."));
                }
                module = program && word == "-m";
                program = INTERPRETERS.contains(&word) || program && word.starts_with('-');
                self.words.insert(word.to_owned());
            }
        }
    }

    /// Whether this file stands in it with its path or its name.
    pub(super) fn name(&self, path: &str) -> bool {
        let ends = |path: &str, mark: &str| {
            let starts = path.match_indices('/').map(|(at, _)| at + 1);
            let mut ends = std::iter::once(0)
                .chain(starts)
                .map(|at| format!("{}{mark}", &path[at..]));
            ends.any(|end| self.words.contains(&end))
        };
        let (bare, kind) = path.rsplit_once('.').unwrap_or((path, ""));
        let bare = if kind.contains('/') { path } else { bare };
        let folder = bare
            .strip_suffix("/index")
            .or(bare.strip_suffix("/__main__"));
        ends(path, "") || ends(bare, ".") || folder.is_some_and(|folder| ends(folder, "."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn a_check_names_what_its_scripts_and_recipes_call() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let write = |path: &str, text: &str| {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), text).unwrap();
        };
        let scripts = json!({"scripts":{"test":"npm run unit && make -s verify && npm --prefix web run e2e",
            "unit":"node --import ./hooks/setup tools/run-tests","preunit":"sh ./prepare",
            "e2e":"node \"$ROOT/other.mjs\"","start":"node src/server.js","all":"run-s unit:*"}});
        write("package.json", &scripts.to_string());
        write(
            "web/package.json",
            r#"{"scripts":{"e2e":"python3 -m shop.check"}}"#,
        );
        write("prepare", "#!/usr/bin/env bash\nnode seed.mjs\n");
        write(
            "Makefile",
            "LIST = cases.txt\nverify: data\n\t@node verify.cjs $(LIST)\ndata:\n\tnode data.mjs\nship:\n\tnode ship.mjs\n",
        );
        let calls = Calls::of(&root, "npm test");
        assert!(!calls.opaque);
        for path in [
            "hooks/setup.mjs",
            "tools/run-tests.mjs",
            "prepare",
            "seed.mjs",
            "web/shop/check.py",
            "other.mjs",
            "verify.cjs",
            "cases.txt",
            "data.mjs",
        ] {
            assert!(calls.name(path), "{path}");
        }
        for path in [
            "src/server.js",
            "ship.mjs",
            "test.js",
            "run-tests.mjs",
            "web/index.js",
        ] {
            assert!(!calls.name(path), "{path}");
        }
    }

    #[test]
    fn a_program_that_reads_other_recipes_cannot_be_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for (text, opaque) in [
            ("test:\n\tnode --test\n", false),
            ("include rules\ntest:\n\tnode --test\n", true),
            ("-include rules\ntest:\n\tnode --test\n", true),
            ("test:\n\t$(MAKE)\n", false),
            ("all:\n\tnode --test\n", true),
        ] {
            fs::write(root.join("Makefile"), text).unwrap();
            assert_eq!(Calls::of(&root, "make test").opaque, opaque, "{text}");
            assert!(!Calls::of(&root, "npm test").opaque, "{text}");
        }
    }

    #[test]
    fn a_recipe_has_a_name_in_front_of_a_colon() {
        for (program, text, has) in [
            ("make", "build test: deps\n\tnode --test\n", true),
            ("make", "test := unit\n# test:\n", false),
            ("just", "build test:\n  true\n", false),
            ("just", "test filter=\"\":\n  true\n", true),
        ] {
            assert_eq!(has_target(text, program, "test"), has, "{text}");
        }
    }
}
