//! What the commands of a Codex turn may read and write. Codex applies these
//! rules to every command, also to one that the user allowed outside the
//! sandbox. A program sees that a hidden file exists but cannot open it.
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::{Path, PathBuf},
};

/// Usual names of files with secrets. A pattern cannot make an exception, so
/// examples and templates are left out by naming only the others.
const SECRET_NAMES: [&str; 10] = [
    ".env",
    ".envrc",
    ".env.local",
    ".env.dev",
    ".env.development",
    ".env.test",
    ".env.staging",
    ".env.prod",
    ".env.production",
    ".env.*.local",
];
const NPM_LOGIN: &str = ".npmrc";
/// Keys and logins of other programs, below the home folder. The settings of
/// Yarn are not listed, because Yarn stops when it cannot open them.
const CREDENTIALS: [&str; 23] = [
    ".env",
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".config/gcloud",
    ".kube",
    ".docker/config.json",
    ".netrc",
    ".git-credentials",
    ".config/git/credentials",
    ".config/gh/hosts.yml",
    ".config/hub",
    NPM_LOGIN,
    ".pypirc",
    ".cargo/credentials.toml",
    ".cargo/credentials",
    ".gem/credentials",
    ".terraform.d/credentials.tfrc.json",
    ".codex/auth.json",
    ".codex/.credentials.json",
    ".claude/.credentials.json",
    ".gemini/oauth_creds.json",
];
/// Logins inside the home folder of a Codex profile.
const CODEX_LOGINS: [&str; 2] = ["auth.json", ".credentials.json"];
/// Codex keeps its own settings and the Git data read-only.
const PROTECTED: [&str; 3] = [".git", ".codex", ".agents"];
/// More than a large project has without its installed packages. A test
/// reaches the end with few files.
const SCANNED: usize = if cfg!(test) { 1_000 } else { 200_000 };
/// Each exact path makes the start of a command slower. From this number on,
/// files of sibling folders share one pattern.
const SIBLINGS: usize = 4;
/// Only the sandbox of macOS checks a pattern at the time of the access.
const PATTERNS: bool = cfg!(target_os = "macos");
/// Characters that Codex reads as a pattern in every path of a rule.
const PATTERN_CHARS: [char; 6] = ['*', '?', '[', ']', '{', '}'];

/// A file that programs read secrets from. Shared examples are not secret.
pub(crate) fn is_secret_file(name: &str) -> bool {
    matches!(name, ".env" | ".envrc")
        || name.strip_prefix(".env.").is_some_and(|kind| {
            !kind.split('.').any(|part| {
                matches!(
                    part,
                    "example" | "sample" | "template" | "dist" | "defaults"
                )
            })
        })
}

/// A path that no request can open. A folder that holds one may be opened,
/// because the rules still hide what lies in it.
pub(crate) fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| is_secret_file(&name.to_string_lossy()))
        || crate::tools::home().is_ok_and(|home| {
            CREDENTIALS
                .iter()
                .any(|name| path.starts_with(home.join(name)))
        })
}

/// The same names for the read and search tools of Claude, which run outside
/// any sandbox.
pub(super) fn claude_rules() -> impl Iterator<Item = String> {
    SECRET_NAMES.iter().map(|name| format!("Read(//**/{name})"))
}

/// One turn, as far as its file rules depend on it.
pub(super) struct Turn {
    pub write: bool,
    /// The working folder and the related projects.
    pub roots: Vec<PathBuf>,
    /// The registered project. A private copy is another folder.
    pub project: PathBuf,
    pub home: PathBuf,
    /// Folders in which this host keeps its records.
    pub private: Vec<PathBuf>,
    pub codex_home: PathBuf,
    /// The `sandbox_workspace_write` table of the user.
    pub own: Value,
}

impl Turn {
    /// The `filesystem` table of a Codex permission profile. A more exact path
    /// wins over a wider one, and a denied pattern over both. The second value
    /// tells that a folder was too large to find every secret file in it.
    pub(super) fn filesystem(&self) -> (Value, bool) {
        let mut rules = self.allowed();
        let mut uses_yarn = false;
        let mut may_miss = false;
        for root in &self.roots {
            let found = look_through(root);
            uses_yarn |= found.yarn;
            may_miss |= found.cut_short;
            deny(&mut rules, grouped(found.secrets));
        }
        deny(&mut rules, self.outside());
        for folder in &self.private {
            deny(&mut rules, self.beside(folder));
        }
        self.keep_codex_home(&mut rules);
        // Yarn also stops when it cannot open the settings of npm.
        let logins = CREDENTIALS
            .iter()
            .filter(|name| !(uses_yarn && **name == NPM_LOGIN))
            .map(|name| self.home.join(name));
        let own = CODEX_LOGINS.iter().map(|name| self.codex_home.join(name));
        for path in logins.chain(own).filter(|path| path.exists()) {
            deny(&mut rules, both_ends(path).map(literal));
        }
        // A read-only turn also hides the usual names in every folder.
        (Value::Object(rules), may_miss && (self.write || !PATTERNS))
    }

    fn allowed(&self) -> Map<String, Value> {
        let mut rules = Map::new();
        if self.write || !PATTERNS {
            rules.insert(":root".into(), json!("read"));
        } else {
            let mut everywhere = Map::from_iter([(".".to_owned(), json!("read"))]);
            deny(
                &mut everywhere,
                self.names().map(|name| format!("**/{name}")),
            );
            rules.insert("/".into(), Value::Object(everywhere));
        }
        let mut project = Map::from_iter(PROTECTED.map(|name| (name.to_owned(), json!("read"))));
        project.insert(".".into(), json!(if self.write { "write" } else { "read" }));
        rules.insert(":workspace_roots".into(), Value::Object(project));
        if self.write {
            for (key, excluded) in [
                (":tmpdir", "exclude_tmpdir_env_var"),
                (":slash_tmp", "exclude_slash_tmp"),
            ] {
                if self.own[excluded] != true {
                    rules.insert(key.into(), json!("write"));
                }
            }
        }
        rules
    }

    /// A Python environment is a folder that may have such a name.
    fn names(&self) -> impl Iterator<Item = &'static str> {
        SECRET_NAMES
            .into_iter()
            .filter(|name| !self.roots.iter().any(|root| root.join(name).is_dir()))
    }

    /// Secret files outside the folders of a writing turn. A pattern also
    /// forbids renaming every folder that could hold such a file, and build
    /// tools rename folders all the time, so none may reach into them.
    fn outside(&self) -> Vec<String> {
        if !self.write || !PATTERNS {
            return Vec::new();
        }
        let copied = self.roots.iter().all(|root| *root != self.project);
        let mut folders = Vec::new();
        for place in self.roots.iter().chain(copied.then_some(&self.project)) {
            if self.private.iter().any(|folder| place.starts_with(folder)) {
                continue;
            }
            let above = place.ancestors().skip(1).take(2);
            folders.extend(
                above
                    .filter(|folder| folder.parent().is_some())
                    .filter(|folder| !self.roots.iter().any(|root| folder.starts_with(root)))
                    .map(|folder| format!("{}/*", literal(folder))),
            );
        }
        folders.extend(copied.then(|| format!("{}/**", literal(&self.project))));
        folders
            .iter()
            .flat_map(|folder| self.names().map(move |name| format!("{folder}/{name}")))
            .collect()
    }

    /// Hide a private folder. If a working copy lies inside it, hide what lies
    /// beside the way to it: programs look up their own location step by step.
    fn beside(&self, private: &Path) -> Vec<String> {
        let Some(root) = self.roots.iter().find(|root| root.starts_with(private)) else {
            return if private.exists() {
                vec![literal(private)]
            } else {
                Vec::new()
            };
        };
        let way = root.ancestors().skip(1);
        way.take_while(|folder| folder.starts_with(private))
            // The other working copies belong to the same project.
            .filter(|folder| !folder.ends_with("worktrees"))
            .flat_map(|folder| {
                let entries = fs::read_dir(folder).into_iter().flatten().flatten();
                let records = PATTERNS.then(|| format!("{}/*.json", literal(folder)));
                entries
                    .map(|entry| entry.path())
                    .filter(|path| !root.starts_with(path))
                    .filter(|path| !PATTERNS || path.extension().is_none_or(|kind| kind != "json"))
                    .map(literal)
                    .chain(records)
            })
            .collect()
    }

    /// Skills of the active profile are read through the shell. A path with a
    /// pattern can only be denied.
    fn keep_codex_home(&self, rules: &mut Map<String, Value>) {
        let path = self.codex_home.to_string_lossy();
        let hidden = |folder: &PathBuf| self.codex_home.starts_with(folder);
        if self.private.iter().any(hidden) && !path.contains(PATTERN_CHARS) {
            rules.insert(path.into_owned(), json!("read"));
        }
    }
}

fn deny(rules: &mut Map<String, Value>, paths: impl IntoIterator<Item = String>) {
    for path in paths {
        rules.insert(path, json!("deny"));
    }
}

/// A path to deny. The mark for any one character stands for the characters
/// of a pattern. Codex blocks the whole folder if they are escaped.
fn literal(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().replace(PATTERN_CHARS, "?")
}

/// The sandbox compares real paths, so a link needs a rule for its target too.
fn both_ends(path: PathBuf) -> impl Iterator<Item = PathBuf> {
    let target = path.canonicalize().ok().filter(|target| *target != path);
    std::iter::once(path).chain(target)
}

/// What the folders of a turn contain, as far as the rules depend on it.
#[derive(Default)]
struct Found {
    secrets: Vec<PathBuf>,
    yarn: bool,
    cut_short: bool,
}

/// Look level by level, so that the usual places are found first. Installed
/// packages hold no secrets of the user.
fn look_through(root: &Path) -> Found {
    let mut found = Found::default();
    let mut folders = VecDeque::from([root.to_owned()]);
    let mut left = SCANNED;
    while let Some(folder) = folders.pop_front() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let Some(next) = left.checked_sub(1) else {
                found.cut_short = true;
                return found;
            };
            left = next;
            let name = entry.file_name();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if name != ".git" && name != "node_modules" {
                    folders.push_back(entry.path());
                }
            } else if is_secret_file(&name.to_string_lossy()) {
                found.secrets.extend(both_ends(entry.path()));
            } else if name == "yarn.lock" {
                found.yarn = true;
            }
        }
    }
    found
}

fn grouped(files: Vec<PathBuf>) -> Vec<String> {
    let mut groups = BTreeMap::<_, Vec<PathBuf>>::new();
    for file in files {
        let above = file.parent().and_then(Path::parent).map(Path::to_owned);
        let name = file.file_name().map(ToOwned::to_owned);
        groups.entry((above, name)).or_default().push(file);
    }
    groups
        .into_iter()
        .flat_map(|(key, files)| match key {
            (Some(above), Some(name)) if PATTERNS && files.len() >= SIBLINGS => {
                vec![format!("{}/*/{}", literal(above), literal(name))]
            }
            _ => files.iter().map(literal).collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home {
        _dir: tempfile::TempDir,
        root: PathBuf,
    }

    impl Home {
        fn new(files: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let home = Self { _dir: dir, root };
            for file in files {
                home.file(file);
            }
            home
        }
        fn file(&self, name: &str) -> PathBuf {
            let path = self.root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "x").unwrap();
            path
        }
        fn turn(&self, write: bool, root: &str) -> Turn {
            Turn {
                write,
                roots: vec![self.root.join(root)],
                project: self.root.join("code/app"),
                home: self.root.clone(),
                private: vec![self.root.join("data")],
                codex_home: self.root.join(".codex"),
                own: Value::Null,
            }
        }
        fn at(&self, path: &str) -> String {
            self.root.join(path).to_string_lossy().into_owned()
        }
    }

    #[test]
    fn examples_and_templates_are_not_secret() {
        for name in [
            ".env",
            ".envrc",
            ".env.local",
            ".env.prod",
            ".env.production",
            ".env.my-stage.local",
        ] {
            assert!(is_secret_file(name), "{name}");
        }
        for name in [
            ".env.example",
            ".env.sample",
            ".env.template",
            ".env.production.example",
            ".env.dist",
            "env",
            ".environment",
            "main.env.ts",
        ] {
            assert!(!is_secret_file(name), "{name}");
        }
    }

    #[test]
    fn a_writing_turn_hides_secrets_without_a_pattern_in_its_own_folders() {
        let home = Home::new(&[
            "code/app/.env",
            "code/app/.env.example",
            "code/app/web/.env.stage",
            "code/app/node_modules/x/.env",
            ".ssh/id",
            "data/host.json",
        ]);
        let (rules, _) = home.turn(true, "code/app").filesystem();
        for hidden in ["code/app/.env", "code/app/web/.env.stage", ".ssh", "data"] {
            assert_eq!(rules[home.at(hidden)], "deny", "{hidden}");
        }
        for open in ["code/app/.env.example", "code/app/node_modules/x/.env"] {
            assert!(rules[home.at(open)].is_null(), "{open}");
        }
        assert_eq!(rules[":root"], "read");
        assert_eq!(rules[":workspace_roots"][".git"], "read");
        assert_eq!(rules[":workspace_roots"]["."], "write");
        assert_eq!(rules[":tmpdir"], "write");
        let inside = format!("{}/", home.at("code/app"));
        let patterns = rules.as_object().unwrap().keys();
        assert!(
            !patterns
                .into_iter()
                .any(|path| path.starts_with(&inside) && path.contains('*'))
        );
        assert_eq!(
            rules[home.at("code/*/.env")] == "deny",
            cfg!(target_os = "macos")
        );
    }

    #[test]
    fn a_read_only_turn_gets_no_place_to_write() {
        let home = Home::new(&["code/app/.env.stage"]);
        let (rules, _) = home.turn(false, "code/app").filesystem();
        assert!(!rules.to_string().contains("write"));
        assert_eq!(rules[home.at("code/app/.env.stage")], "deny");
        if cfg!(target_os = "macos") {
            assert_eq!(rules["/"]["."], "read");
            assert_eq!(rules["/"]["**/.env"], "deny");
        }
    }

    #[test]
    fn the_way_to_a_private_copy_stays_visible_and_its_surroundings_do_not() {
        let copy = "data/projects/key/worktrees/one";
        let home = Home::new(&[
            "data/host.json",
            "data/profiles/a/auth.json",
            "data/profiles/a/skills/s.md",
            "data/projects/other/native-rooms.json",
            "data/projects/key/native-rooms.json",
            "data/projects/key/native-media/a.png",
            "data/projects/key/worktrees/one/.env",
            "data/projects/key/worktrees/two/file",
            "code/app/deep/.env",
        ]);
        let mut turn = home.turn(true, copy);
        turn.codex_home = home.root.join("data/profiles/a");
        let (rules, _) = turn.filesystem();
        for hidden in [
            "data/profiles",
            "data/profiles/a/auth.json",
            "data/projects/other",
            "data/projects/key/native-media",
            "data/projects/key/worktrees/one/.env",
        ] {
            assert_eq!(rules[home.at(hidden)], "deny", "{hidden}");
        }
        for open in ["data", "data/projects", "data/projects/key", copy] {
            assert!(rules[home.at(open)].is_null(), "{open}");
        }
        assert_eq!(rules[home.at("data/profiles/a")], "read");
        if cfg!(target_os = "macos") {
            for hidden in ["data/*.json", "data/projects/key/*.json"] {
                assert_eq!(rules[home.at(hidden)], "deny", "{hidden}");
            }
            assert_eq!(rules[home.at("code/app/**/.env")], "deny");
        } else {
            assert_eq!(rules[home.at("data/host.json")], "deny");
        }
    }

    #[test]
    fn names_with_pattern_characters_are_taken_literally() {
        let home = Home::new(&["code/app/[slug]/.env", "code/app/a*b/.env"]);
        let (rules, _) = home.turn(true, "code/app").filesystem();
        assert_eq!(rules[home.at("code/app/?slug?/.env")], "deny");
        assert_eq!(rules[home.at("code/app/a?b/.env")], "deny");
    }

    #[test]
    fn many_packages_share_one_pattern() {
        let names: Vec<_> = (0..40).map(|i| format!("code/app/pkg/p{i}/.env")).collect();
        let home = Home::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let (rules, _) = home.turn(true, "code/app").filesystem();
        let shared = rules[home.at("code/app/pkg/*/.env")] == "deny";
        assert_eq!(shared, cfg!(target_os = "macos"));
        assert_eq!(rules[home.at("code/app/pkg/p7/.env")] == "deny", !shared);
    }

    #[test]
    fn a_folder_that_is_too_large_tells_that_a_secret_may_stay_open() {
        let home = Home::new(&["code/app/.env", "code/app/a/deep/.env"]);
        let (_, may_miss) = home.turn(true, "code/app").filesystem();
        assert!(!may_miss);
        for i in 0..SCANNED {
            home.file(&format!("code/app/a/{i}"));
        }
        let (rules, may_miss) = home.turn(true, "code/app").filesystem();
        assert!(may_miss);
        assert_eq!(rules[home.at("code/app/.env")], "deny");
        assert!(rules[home.at("code/app/a/deep/.env")].is_null());
        // A read-only turn also has a pattern for every folder.
        let (_, may_miss) = home.turn(false, "code/app").filesystem();
        assert_eq!(may_miss, !PATTERNS);
    }

    #[test]
    fn a_link_to_a_secret_hides_both_ends() {
        let home = Home::new(&["shared/keys", "code/app/a"]);
        std::os::unix::fs::symlink(
            home.root.join("shared/keys"),
            home.root.join("code/app/.env"),
        )
        .unwrap();
        let (rules, _) = home.turn(true, "code/app").filesystem();
        assert_eq!(rules[home.at("code/app/.env")], "deny");
        assert_eq!(rules[home.at("shared/keys")], "deny");
    }

    #[test]
    fn a_temporary_folder_that_the_user_closed_stays_closed() {
        let home = Home::new(&["code/app/a"]);
        let mut turn = home.turn(true, "code/app");
        turn.own = json!({"exclude_slash_tmp":true});
        let (rules, _) = turn.filesystem();
        assert_eq!(rules[":tmpdir"], "write");
        assert!(rules[":slash_tmp"].is_null());
    }

    #[test]
    fn a_yarn_project_keeps_the_npm_settings_that_yarn_needs() {
        let home = Home::new(&[".npmrc", "code/app/a"]);
        let settings = home.at(".npmrc");
        let (rules, _) = home.turn(true, "code/app").filesystem();
        assert_eq!(rules[&settings], "deny");
        home.file("code/app/web/yarn.lock");
        let (rules, _) = home.turn(true, "code/app").filesystem();
        assert!(rules[&settings].is_null());
    }

    #[test]
    fn a_request_cannot_name_a_hidden_file() {
        let home = crate::tools::home().unwrap();
        for path in ["/x/.env".into(), home.join(".ssh/id"), home.join(".aws")] {
            assert!(is_hidden(&path), "{path:?}");
        }
        for path in ["/x/.env.example".into(), home.join("code")] {
            assert!(!is_hidden(&path), "{path:?}");
        }
    }

    #[test]
    fn a_python_environment_named_like_a_secret_stays_readable() {
        let home = Home::new(&["code/app/.env/bin/python"]);
        for write in [true, false] {
            let (rules, _) = home.turn(write, "code/app").filesystem();
            assert!(rules[home.at("code/app/.env")].is_null());
            assert!(rules[home.at("code/*/.env")].is_null());
            assert!(rules["/"]["**/.env"].is_null());
        }
    }
}
