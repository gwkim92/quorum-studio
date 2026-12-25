//! The files that decide what the checks of a project mean, and a digest of
//! each. Their texts stay in here, because they can hold a key.
use super::super::changes::{belongs_to_check, settles_checks};
use super::super::project::{Reader, recipe, recipe_files, script_of};
use super::*;

// A project has far fewer of them. One digest stands for all others.
const FILES: usize = 200;
const LARGEST: u64 = 16 * 1024 * 1024;
/// Nobody could read this file, so nobody knows whether it is the same.
const UNKNOWN: &str = "?";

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

/// The words of a command or a recipe that can be a name or a path.
fn words(text: &str) -> impl Iterator<Item = String> {
    let ends = |c: char| c.is_whitespace() || "'\"`;|&()=<>,".contains(c);
    let words = text.split(ends).filter(|word| !word.is_empty());
    words.map(|word| word.strip_prefix("./").unwrap_or(word).to_owned())
}

/// The words in the texts of some checks: in the commands, in the scripts that
/// they start and in the recipes. Nobody follows them any further.
pub(super) struct Texts {
    /// The names that can be a script of package.json.
    pub(super) scripts: Names,
    words: Names,
}

impl Texts {
    pub(super) fn of(files: &Reader, checks: &[&String]) -> Self {
        let manifest = files.manifest().unwrap_or_default();
        let (mut scripts, mut all) = (Names::new(), Names::new());
        for check in checks {
            all.extend(words(check));
            let Some((_, name)) = script_of(check) else {
                continue;
            };
            for name in [name.to_owned(), format!("pre{name}"), format!("post{name}")] {
                let text = manifest["scripts"][&name].as_str().unwrap_or_default();
                all.extend(words(text));
                scripts.extend(words(text).chain([name]));
            }
        }
        for program in ["make", "just"] {
            if all.contains(program) {
                let rules = files.recipes(program).unwrap_or_default();
                let recipes = all.iter().filter_map(|name| recipe(&rules, program, name));
                let named: Vec<_> = recipes
                    .flat_map(|text| words(&text).collect::<Vec<_>>())
                    .collect();
                all.extend(named);
            }
        }
        Self {
            scripts,
            words: all,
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

    /// Whether a text of these checks names this file as a part of them. The
    /// settings in a manifest are compared without its dependencies.
    pub(super) fn name(&self, path: &str) -> bool {
        let manifest = path == "package.json" || MANIFESTS.contains(&path);
        !manifest && self.words.contains(path) && belongs_to_check(path)
    }

    /// The digests of all of these files that are there.
    pub(super) fn digests(&self, files: &Reader, root: &Path) -> Digests {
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
            .filter_map(|path| Some((path.clone(), of_file(root, &path)?)));
        let mut known: Digests = known.collect();
        if let Some(last) = known.keys().nth(FILES).cloned() {
            let rest = known.split_off(&last);
            known.insert(PROJECT.into(), digest(&json!(rest).to_string()));
        }
        known
    }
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
            bytes.map_or(UNKNOWN.into(), |bytes| digest(bytes))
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
