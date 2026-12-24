//! What the commands of a Codex turn may read and write. Codex applies these
//! rules to every command, also to one that the user allowed outside the
//! sandbox. A program sees that a hidden file exists but cannot open it.
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

/// Usual names of files with secrets. A pattern cannot make an exception, so
/// examples and templates are left out by naming only the others.
const SECRET_NAMES: [&str; 23] = [
    ".env",
    ".envrc",
    ".env.*.local",
    ".env.backup",
    ".env.ci",
    ".env.dev",
    ".env.development",
    ".env.keys",
    ".env.live",
    ".env.local",
    ".env.old",
    ".env.preview",
    ".env.private",
    ".env.prod",
    ".env.production",
    ".env.qa",
    ".env.secret",
    ".env.secrets",
    ".env.stage",
    ".env.staging",
    ".env.test",
    ".env.testing",
    ".env.uat",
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
/// Logins inside a folder in which Codex or Claude keeps one account.
const ACCOUNT_LOGINS: [&str; 2] = ["auth.json", ".credentials.json"];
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
/// With a longer pattern the sandbox of macOS starts no command at all.
const PATTERN_BYTES: usize = 900;

/// A file that programs read secrets from. Shared examples are not secret.
/// macOS opens the same file for `.ENV`.
pub(crate) fn is_secret_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), ".env" | ".envrc")
        || name.strip_prefix(".env.").is_some_and(|kind| {
            !kind.split('.').any(|part| {
                matches!(
                    part,
                    "example" | "sample" | "template" | "dist" | "defaults"
                )
            })
        })
}

/// Whether a path names a secret file or lies in one of the closed places. A
/// private copy of the project, `own`, can lie in one and stays open.
pub(crate) fn is_hidden(path: &Path, closed: &[PathBuf], own: &Path) -> bool {
    let name = path.file_name().unwrap_or_default();
    let is_own = |place: &PathBuf| lies_in(own, place) && lies_in(path, own);
    is_secret_file(&name.to_string_lossy())
        || closed
            .iter()
            .any(|place| lies_in(path, place) && !is_own(place))
}

fn lies_in(path: &Path, place: &Path) -> bool {
    path.ancestors().any(|folder| same(folder, place))
}

/// The system can know one place by several names, and macOS ignores the letter
/// case. What does not exist yet is told by its name and its folder.
fn same(one: &Path, other: &Path) -> bool {
    match (one.metadata(), other.metadata()) {
        (Ok(one), Ok(other)) => (one.dev(), one.ino()) == (other.dev(), other.ino()),
        (Err(_), Err(_)) => {
            let name = |path: &Path| Some(path.file_name()?.to_string_lossy().to_lowercase());
            let folders = one.parent().zip(other.parent());
            name(one) == name(other) && folders.is_some_and(|(one, other)| same(one, other))
        }
        _ => false,
    }
}

/// The logins of the user, also those of the accounts in folders of their own.
fn logins(home: &Path, accounts: Vec<PathBuf>) -> impl Iterator<Item = PathBuf> {
    let usual = CREDENTIALS.iter().map(|name| home.join(name));
    let files = |folder: PathBuf| ACCOUNT_LOGINS.map(|name| folder.join(name));
    usual.chain(accounts.into_iter().flat_map(files))
}

/// What a turn hides, as far as it is known before Codex runs.
pub(crate) fn closed_places(records: Option<PathBuf>) -> crate::Result<Vec<PathBuf>> {
    let home = crate::tools::home()?;
    let private = [Some(crate::installed::settings_root()?), records];
    let known = logins(&home, crate::profiles::folders(&home)?);
    Ok(known.chain(private.into_iter().flatten()).collect())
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
    /// The folders of the other accounts.
    pub accounts: Vec<PathBuf>,
    /// Where the environment puts temporary files.
    pub tmpdir: Option<PathBuf>,
    /// The `sandbox_workspace_write` table of the user.
    pub own: Value,
}

impl Turn {
    fn logins(&self) -> impl Iterator<Item = PathBuf> {
        let mut accounts = self.accounts.clone();
        accounts.push(self.codex_home.clone());
        logins(&self.home, accounts)
    }

    /// What no request can open for a command: a more exact path would win over
    /// the rule that hides it. A folder that holds one of these places may be
    /// opened, because the rules still hide what lies in it.
    pub(super) fn closed(&self) -> Vec<PathBuf> {
        self.logins().chain(self.private.iter().cloned()).collect()
    }

    /// The `filesystem` table of a Codex permission profile. A more exact path
    /// wins over a wider one, and a denied pattern over both. The second value
    /// tells that a folder was too large to find every secret file in it.
    pub(super) fn filesystem(&self) -> (Value, bool) {
        let found = look_through(&self.roots);
        // One pattern for every folder would keep a writing turn from removing
        // or renaming any of them, and it would hide a Python environment.
        let everywhere = PATTERNS && !self.write && !found.folder;
        let mut rules = self.allowed(everywhere);
        if PATTERNS && !everywhere {
            deny(&mut rules, self.elsewhere());
        }
        deny(&mut rules, grouped(found.secrets));
        for folder in &self.private {
            deny(&mut rules, self.beside(folder));
        }
        self.keep_codex_home(&mut rules);
        let npm = self.home.join(NPM_LOGIN);
        let logins = self.logins().filter(|path| !(found.yarn && *path == npm));
        for path in logins.filter(|path| path.exists()) {
            deny(&mut rules, both_ends(path).map(literal));
        }
        (Value::Object(rules), found.cut_short && !everywhere)
    }

    fn allowed(&self, everywhere: bool) -> Map<String, Value> {
        let mut rules = Map::new();
        if everywhere {
            let names = format!("**/{}", secret_names());
            rules.insert("/".into(), json!({".":"read",names.as_str():"deny"}));
        } else {
            rules.insert(":root".into(), json!("read"));
        }
        let mut project = Map::from_iter(PROTECTED.map(|name| (name.to_owned(), json!("read"))));
        project.insert(".".into(), json!(if self.write { "write" } else { "read" }));
        rules.insert(":workspace_roots".into(), Value::Object(project));
        for (name, _) in self.temporary() {
            rules.insert(name.into(), json!("write"));
        }
        rules
    }

    /// The temporary folders in which commands may write, as Codex names them.
    fn temporary(&self) -> impl Iterator<Item = (&'static str, Option<PathBuf>)> {
        [
            (":tmpdir", "exclude_tmpdir_env_var", self.tmpdir.clone()),
            (":slash_tmp", "exclude_slash_tmp", Some("/tmp".into())),
        ]
        .into_iter()
        .filter(|(_, excluded, _)| self.write && self.own[excluded] != true)
        .map(|(name, _, folder)| (name, folder))
    }

    /// Patterns for the usual names beside every folder on the way to the
    /// project, and for the project itself if the turn has a private copy.
    /// They reach into no folder of the turn. In a writing turn they end at the
    /// top of the other folders: nothing that could hold a file of a pattern
    /// can be removed or renamed, and what the user allows there has to work.
    fn elsewhere(&self) -> Vec<String> {
        let names = secret_names();
        let below = if self.write { "" } else { "/**" };
        let copied = self.write && !self.roots.contains(&self.project);
        let places = self.roots.iter().chain(copied.then_some(&self.project));
        let places: Vec<_> = places.map(|place| real(place)).collect();
        let temporary = self.temporary().filter_map(|(_, folder)| folder);
        let writable: Vec<_> = temporary.map(|folder| real(&folder)).collect();
        let way: BTreeSet<_> = places.iter().flat_map(|p| p.ancestors().skip(1)).collect();
        let mut patterns = Vec::new();
        for folder in way {
            let mut open = places.iter().chain(&writable);
            if open.any(|place| folder.starts_with(place)) {
                continue;
            }
            let at = plain(folder.to_string_lossy().trim_end_matches('/'));
            let next = places.iter().filter_map(|place| {
                let rest = place.strip_prefix(folder).ok()?;
                Some(rest.iter().next()?.to_string_lossy().to_lowercase())
            });
            let next: Vec<_> = next.collect();
            let starts: BTreeSet<_> = folders_in(folder)
                .filter(|name| !next.contains(&name.to_lowercase()))
                .filter_map(|name| apart(&name, &next))
                .collect();
            let taken = translated(&format!("{at}/{{}}{below}/{names}"));
            let others = lists(starts, PATTERN_BYTES.saturating_sub(taken));
            patterns.push(format!("{at}/{names}"));
            patterns.extend(others.map(|list| format!("{at}/{{{list}}}{below}/{names}")));
        }
        if copied {
            let project = real(&self.project);
            patterns.push(format!("{}/**/{names}", plain(&project.to_string_lossy())));
        }
        patterns.retain(|pattern| translated(pattern) <= PATTERN_BYTES);
        patterns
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
                let records =
                    PATTERNS.then(|| format!("{}/*.json", plain(&folder.to_string_lossy())));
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

/// All usual names in one pattern.
fn secret_names() -> String {
    format!("{{{}}}", SECRET_NAMES.join(","))
}

/// A path to deny.
fn literal(path: impl AsRef<Path>) -> String {
    let path = path.as_ref().to_string_lossy();
    if path.contains(PATTERN_CHARS) {
        plain(&path)
    } else {
        path.into_owned()
    }
}

/// Text that stands for itself in a pattern. Codex cannot pass on every
/// character, and it blocks the whole folder if one is escaped. The mark for
/// any one character takes the place of all that are not known to work.
fn plain(text: &str) -> String {
    let stays = |c: char| !c.is_ascii() || c.is_ascii_alphanumeric() || " ._-+=@~/".contains(c);
    text.chars()
        .map(|c| if stays(c) { c } else { '?' })
        .collect()
}

/// The length of a pattern once it is a regular expression.
fn translated(pattern: &str) -> usize {
    let length = |c: char| match c {
        '*' | '?' => 5,
        _ if c.is_alphanumeric() => c.len_utf8(),
        _ => 2,
    };
    pattern.chars().map(length).sum()
}

/// The shortest start of a name that leads away from the names on the way, as
/// a pattern. A few of them stand for any number of folders.
fn apart(name: &str, way: &[String]) -> Option<String> {
    let ends = name.char_indices().map(|(at, c)| at + c.len_utf8());
    let starts = ends.map(|end| plain(&name[..end]) + "*");
    starts
        .chain([plain(name)])
        .find(|start| !way.iter().any(|other| begins(other, start)))
}

/// Whether a name on the way has such a start. macOS ignores the letter case.
fn begins(name: &str, start: &str) -> bool {
    let mut letters = name.chars();
    for mark in start.chars() {
        match (mark, letters.next()) {
            ('*', _) => return true,
            (_, None) => return false,
            ('?', _) => (),
            (mark, Some(letter)) if mark.to_lowercase().eq(letter.to_lowercase()) => (),
            _ => return false,
        }
    }
    letters.next().is_none()
}

/// The starts as lists that each leave a pattern short enough.
fn lists(starts: BTreeSet<String>, room: usize) -> impl Iterator<Item = String> {
    let mut lists: Vec<String> = Vec::new();
    for start in starts {
        match lists.last_mut() {
            Some(list) if translated(list) + translated(&start) + 2 <= room => {
                list.push(',');
                list.push_str(&start);
            }
            _ => lists.push(start),
        }
    }
    lists.into_iter()
}

fn folders_in(folder: &Path) -> impl Iterator<Item = String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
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
    /// A folder has the name of a secret file, as a Python environment may.
    folder: bool,
    /// Yarn stops when it cannot open the settings of npm.
    yarn: bool,
    cut_short: bool,
}

fn look_through(roots: &[PathBuf]) -> Found {
    let mut found = Found::default();
    for root in roots {
        found.add(root);
    }
    found
}

impl Found {
    /// Look level by level, so that the usual places are found first. Installed
    /// packages hold no secrets of the user.
    fn add(&mut self, root: &Path) {
        let mut folders = VecDeque::from([root.to_owned()]);
        let mut left = SCANNED;
        while let Some(folder) = folders.pop_front() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let Some(next) = left.checked_sub(1) else {
                    self.cut_short = true;
                    return;
                };
                left = next;
                let name = entry.file_name();
                let secret = is_secret_file(&name.to_string_lossy());
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    self.folder |= secret;
                    if name != ".git" && name != "node_modules" {
                        folders.push_back(entry.path());
                    }
                } else if secret {
                    self.secrets.extend(both_ends(entry.path()));
                } else if name == "yarn.lock" {
                    self.yarn = true;
                }
            }
        }
    }
}

/// What stays open in these folders of a turn although it can be secret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LeftOpen {
    /// Files such as .env in deep folders of a large project.
    pub deep: bool,
    /// The login for npm in the home folder of the user.
    pub npm_login: bool,
}

pub(crate) fn left_open(roots: &[PathBuf], home: &Path) -> LeftOpen {
    let found = look_through(roots);
    LeftOpen {
        deep: found.cut_short,
        npm_login: found.yarn && home.join(NPM_LOGIN).exists(),
    }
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
                let (above, name) = (above.to_string_lossy(), name.to_string_lossy());
                vec![format!("{}/*/{}", plain(&above), plain(&name))]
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
                accounts: Vec::new(),
                tmpdir: None,
                own: json!({"exclude_slash_tmp":true}),
            }
        }
        fn at(&self, path: &str) -> String {
            self.root.join(path).to_string_lossy().into_owned()
        }
        /// The files that a command can open under these rules.
        fn open<'a>(&self, rules: &Value, files: &[&'a str]) -> Vec<&'a str> {
            let everywhere = rules["/"].as_object().into_iter().flatten();
            let everywhere = everywhere.map(|(name, access)| (format!("/{name}"), access));
            let rules = rules.as_object().unwrap().iter();
            let rules = rules.map(|(name, access)| (name.clone(), access));
            let denied = everywhere
                .chain(rules)
                .filter(|(_, access)| **access == "deny");
            let denied: Vec<_> = denied.flat_map(|(rule, _)| spelled(&rule)).collect();
            let hidden = |file: &Path| denied.iter().any(|rule| covers(rule, file));
            let files = files.iter().copied();
            files
                .filter(|file| !self.root.join(file).ancestors().any(hidden))
                .collect()
        }
    }

    /// A pattern with a list, as one pattern for each of its entries.
    fn spelled(rule: &str) -> Vec<String> {
        let Some((before, rest)) = rule.split_once('{') else {
            return vec![rule.to_owned()];
        };
        let (list, behind) = rest.split_once('}').unwrap();
        let one = |entry| spelled(&format!("{before}{entry}{behind}"));
        list.split(',').flat_map(one).collect()
    }

    fn covers(rule: &str, path: &Path) -> bool {
        fn folders(rule: &[&str], path: &[&str]) -> bool {
            match (rule, path) {
                ([], []) => true,
                (["**", rest @ ..], _) => {
                    folders(rest, path) || !path.is_empty() && folders(rule, &path[1..])
                }
                ([mark, rest @ ..], [name, others @ ..]) => {
                    letters(mark, name) && folders(rest, others)
                }
                _ => false,
            }
        }
        fn letters(mark: &str, name: &str) -> bool {
            let (mut marks, mut names) = (mark.chars(), name.chars());
            match (marks.next(), names.next()) {
                (None, None) => true,
                (Some('*'), first) => {
                    letters(marks.as_str(), name)
                        || first.is_some() && letters(mark, names.as_str())
                }
                (Some(mark), Some(name)) => {
                    let same = mark == '?' || mark.to_lowercase().eq(name.to_lowercase());
                    same && letters(marks.as_str(), names.as_str())
                }
                _ => false,
            }
        }
        let path = path.to_string_lossy();
        let split = |text: &'_ str| text.split('/').map(str::to_owned).collect::<Vec<_>>();
        let (rule, path) = (split(rule), split(&path));
        let (rule, path): (Vec<_>, Vec<_>) = (
            rule.iter().map(String::as_str).collect(),
            path.iter().map(String::as_str).collect(),
        );
        folders(&rule, &path)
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
        // Nor may one hide what the turn itself creates.
        let created = ["code/app/.env.local", "code/app/api/.env"];
        assert_eq!(home.open(&rules, &created), created);
    }

    #[test]
    fn the_usual_names_in_other_folders_are_hidden_as_far_as_a_turn_allows() {
        let beside = [
            ".hermes/.env",
            "code/.env",
            "code/.env.production",
            "code/ap/.env",
            "code/App 2/.env.qa",
            "code/lib/.env",
            "code/(lib) [2]/.env.my.local",
            "\u{d55c}\u{ae00}/.envrc",
        ];
        let deeper = [
            "code/lib/server/.env",
            "work/client/api/.env",
            "work/client/api/.env.staging",
        ];
        let usable = [
            "code/lib/.env.example",
            "code/lib/.env.production.example",
            "code/lib/main.rs",
            "code/app/main.rs",
        ];
        let home = Home::new(&[&beside[..], &deeper[..], &usable[..]].concat());
        // A Python environment may have the name of a secret file.
        for environment in [
            "",
            "code/app/.env/bin/python",
            "code/app/api/.env/bin/python",
        ] {
            if !environment.is_empty() {
                home.file(environment);
            }
            for write in [true, false] {
                let (rules, may_miss) = home.turn(write, "code/app").filesystem();
                assert!(!may_miss);
                let seen = |files: &[&'static str]| home.open(&rules, files);
                assert_eq!(seen(&usable), usable);
                assert_eq!(seen(&beside).is_empty(), PATTERNS, "{:?}", seen(&beside));
                assert_eq!(seen(&deeper).is_empty(), PATTERNS && !write);
                if !environment.is_empty() {
                    assert_eq!(seen(&[environment]), [environment]);
                }
            }
        }
        // Every folder above the project counts, however deep it lies.
        let mut turn = home.turn(true, "code/lib/web/src/app");
        turn.project = turn.roots[0].clone();
        let (rules, _) = turn.filesystem();
        assert_eq!(home.open(&rules, &beside).is_empty(), PATTERNS);
    }

    #[test]
    fn a_folder_beside_the_way_is_named_by_its_first_letters() {
        let way = ["app".to_owned(), "quorum-r4".to_owned()];
        for (name, start) in [
            ("lib", Some("l*")),
            ("Apple", Some("Appl*")),
            ("ap", Some("ap")),
            ("quorum", Some("quorum")),
            ("quorum-r41", Some("quorum-r41*")),
            ("\u{ac00}", Some("\u{ac00}*")),
            ("[slug]", Some("?s*")),
            // Nothing tells this one apart from the project itself.
            ("(p)", None),
        ] {
            assert_eq!(apart(name, &way).as_deref(), start, "{name}");
        }
        let starts: BTreeSet<_> = (0..300).map(|i| format!("folder-{i}*")).collect();
        let lists: Vec<_> = lists(starts, 200).collect();
        assert!(lists.len() > 1 && lists.iter().all(|list| translated(list) <= 200));
        assert_eq!(lists.join(",").split(',').count(), 300);
    }

    #[test]
    fn no_pattern_reaches_into_a_folder_for_temporary_files() {
        let home = Home::new(&["tmp/app/a", "tmp/other/.env"]);
        let mut turn = home.turn(true, "tmp/app");
        let hides = |turn: &Turn| {
            home.open(&turn.filesystem().0, &["tmp/other/.env"])
                .is_empty()
        };
        assert_eq!(hides(&turn), PATTERNS);
        turn.tmpdir = Some(home.root.join("tmp"));
        assert!(!hides(&turn));
        turn.own = json!({"exclude_slash_tmp":true,"exclude_tmpdir_env_var":true});
        assert_eq!(hides(&turn), PATTERNS);
    }

    #[test]
    fn a_read_only_turn_gets_no_place_to_write() {
        let home = Home::new(&["code/app/.env.stage"]);
        let (rules, _) = home.turn(false, "code/app").filesystem();
        assert!(!rules.to_string().contains("write"));
        assert_eq!(rules[home.at("code/app/.env.stage")], "deny");
        if PATTERNS {
            assert_eq!(rules["/"]["."], "read");
        }
        // Also one that somebody else puts there during the turn.
        let created = ["code/app/web/.env.local"];
        assert_eq!(home.open(&rules, &created).is_empty(), PATTERNS);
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
            "code/lib/.env",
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
        let secret = [
            "data/host.json",
            "data/projects/key/native-rooms.json",
            "data/projects/other/native-rooms.json",
        ];
        assert!(home.open(&rules, &secret).is_empty());
        // The project of the copy belongs to the turn.
        let original = ["code/app/.env", "code/app/deep/.env", "code/lib/.env"];
        assert_eq!(home.open(&rules, &original).is_empty(), PATTERNS);
        let other_copy = ["data/projects/key/worktrees/two/file"];
        assert_eq!(home.open(&rules, &other_copy), other_copy);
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
        let roots = [home.root.join("code/app")];
        assert!(left_open(&roots, &home.root).deep);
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
        for closed in [false, true] {
            turn.own = json!({"exclude_slash_tmp":closed});
            let (rules, _) = turn.filesystem();
            assert_eq!(rules[":tmpdir"], "write");
            assert_eq!(rules[":slash_tmp"].is_null(), closed);
        }
    }

    #[test]
    fn a_yarn_project_keeps_the_npm_settings_that_yarn_needs() {
        let home = Home::new(&[".npmrc", "code/app/a"]);
        let settings = home.at(".npmrc");
        let roots = [home.root.join("code/app")];
        let (rules, _) = home.turn(true, "code/app").filesystem();
        assert_eq!(rules[&settings], "deny");
        assert_eq!(left_open(&roots, &home.root), LeftOpen::default());
        home.file("code/app/web/yarn.lock");
        let (rules, _) = home.turn(true, "code/app").filesystem();
        assert!(rules[&settings].is_null());
        assert!(left_open(&roots, &home.root).npm_login);
        assert!(!left_open(&roots, &home.root.join("code")).npm_login);
    }

    #[test]
    fn the_login_of_every_account_is_hidden() {
        let files = [
            "code/app/a",
            "work/settings.json",
            "work/auth.json",
            "team/.credentials.json",
        ];
        let home = Home::new(&files);
        for write in [false, true] {
            let mut turn = home.turn(write, "code/app");
            turn.accounts = vec![home.root.join("work"), home.root.join("team")];
            let (rules, _) = turn.filesystem();
            assert_eq!(home.open(&rules, &files), files[..2]);
            let closed = turn.closed();
            let shown = |name: &&str| !is_hidden(&home.root.join(name), &closed, &home.root);
            assert!(files[..2].iter().all(shown) && !files[2..].iter().any(shown));
        }
    }

    #[test]
    fn a_request_cannot_name_a_closed_place_in_any_spelling() {
        let copy = "data/projects/key/worktrees/1";
        let home = Home::new(&[".ssh/id", "data/host.json", "profile/a", "code/app/a"]);
        home.file(&format!("{copy}/a"));
        let mut turn = home.turn(true, "code/app");
        turn.codex_home = home.root.join("profile");
        let closed = turn.closed();
        let hidden = |path: &Path, own: &str| is_hidden(path, &closed, &home.root.join(own));
        for name in [
            ".ssh",
            ".ssh/id",
            ".ssh/new/id",
            ".aws/credentials",
            ".AWS/credentials",
            "data/host.json",
            "data/new",
            "profile/auth.json",
            "code/other/.env",
            "code/app/.ENV",
        ] {
            assert!(hidden(&home.root.join(name), "code/app"), "{name}");
        }
        for name in ["", "code", "code/app/.env.example", "data2", "profile"] {
            assert!(!hidden(&home.root.join(name), "code/app"), "{name}");
        }
        if cfg!(target_os = "macos") {
            let root = home.root.strip_prefix("/").unwrap();
            let volume = Path::new("/System/Volumes/Data").join(root);
            for path in [home.root.join(".SSH/id"), volume.join("data/host.json")] {
                assert!(hidden(&path, "code/app"), "{path:?}");
            }
        }
        // The records can lie in the project, and a copy of it in the records.
        assert!(hidden(&home.root.join("data/host.json"), ""));
        let at = |name: &str| home.root.join(copy).join(name);
        assert!(!hidden(&at("a"), copy) && !hidden(&at("new"), copy));
        assert!(hidden(&at(".env"), copy) && hidden(&at("../2/a"), "code/app"));
        assert!(hidden(&home.root.join("data/projects/key/a"), copy));
    }
}
