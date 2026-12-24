//! The checks that the files of a project named before the first edit of a run.
//! They are recorded without a permission, because nothing runs for that. If
//! one of them is gone after the run, nobody can say that it would pass. If the
//! script behind one has another text, its exit code alone says nothing.
use super::before::{Removal, Wish, unfinished};
use super::project::{declared_tests, is_script, plain_name, read_recipes, recipe, script_of};
use super::tally::{HIDDEN, holds_secret};
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// Nobody has more of them, and the record stays small.
const SCRIPTS: usize = 200;
// Enough to know a script again. A longer one ends with an ellipsis.
const TEXT: usize = 100;
const COMMAND: usize = 160;
// A script with one of these can start any other script of the project.
const STARTERS: &[&str] = &[
    "npm",
    "yarn",
    "bun",
    "run-",
    "run ",
    "turbo",
    "concurrently",
    "wireit",
    "lerna",
    "nx ",
];
const SHELLS: &[&str] = &[".sh", ".bash", ".zsh", ".bat", ".cmd", ".ps1"];

/// The text behind a command. It can hold a login, so only digests are complete.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    own: String,
    /// With everything that can run together with it.
    all: String,
    /// The beginning for the user, or nothing if a secret can be in it.
    shown: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Declared {
    tests: BTreeSet<String>,
    // The scripts of package.json that do something by their names, and the
    // recipes that can be a check by their commands.
    scripts: BTreeMap<String, Script>,
}

impl Script {
    fn of(own: &str, others: &[String]) -> Self {
        let digest = |text: &str| format!("{:x}", Sha256::digest(text))[..16].to_owned();
        let own = own.trim();
        Self {
            own: digest(own),
            all: digest(&json!([own, others]).to_string()),
            shown: match holds_secret(own) {
                true => String::new(),
                false => one_line(own, TEXT),
            },
        }
    }
}

/// A text of the project as one line of a limited length.
fn one_line(text: &str, max: usize) -> String {
    let plain = |c: char| match c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
        true => ' ',
        false => c,
    };
    let flat: String = text.chars().map(plain).collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max - 1).collect();
    cut + "…"
}

/// A command or a script in the prompt of an agent: data in quotes on one line,
/// so that no text of a project reads like an instruction of the host.
pub(crate) fn quoted(text: &str) -> String {
    match holds_secret(text) {
        true => HIDDEN.into(),
        false => json!(one_line(text, COMMAND)).to_string(),
    }
}

/// The scripts of package.json with plain names.
fn package_scripts(root: &Path) -> BTreeMap<String, Script> {
    let manifest = rooms::read_entry(root, "package.json");
    let manifest = manifest.and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let scripts = manifest.and_then(|manifest| manifest["scripts"].as_object().cloned());
    let scripts = scripts.unwrap_or_default();
    let text = |name: &str| scripts.get(name).and_then(Value::as_str);
    let named = scripts.iter();
    let mut named: Vec<_> = named
        .filter(|(name, script)| plain_name(name) && is_script(script))
        .collect();
    // What can be a check of the project comes first.
    named.sort_by_key(|(name, _)| !verification_command(&format!("npm run {name}")));
    let found = named.into_iter().take(SCRIPTS).map(|(name, script)| {
        let own = script.as_str().unwrap_or_default();
        // npm runs these with it.
        let around = [format!("pre{name}"), format!("post{name}")];
        let around = around.iter().filter_map(|name| text(name));
        let mut others: Vec<_> = around.map(str::to_owned).collect();
        let texts = std::iter::once(own).chain(others.iter().map(String::as_str));
        let texts = texts.collect::<Vec<_>>().join("\n");
        let words = texts.split(|c: char| c.is_whitespace() || "'\"`;|&()=,".contains(c));
        let words: BTreeSet<_> = words.collect();
        let starts = words
            .iter()
            .any(|word| *word != name.as_str() && scripts.contains_key(*word));
        if starts || STARTERS.iter().any(|word| texts.contains(word)) {
            others.push(json!(scripts).to_string());
        }
        let shells = words
            .iter()
            .filter(|word| SHELLS.iter().any(|end| word.ends_with(end)));
        for path in shells.map(|word| word.trim_start_matches("./")) {
            others.extend(rooms::read_entry(root, path));
        }
        (name.clone(), Script::of(own, &others))
    });
    found.collect()
}

/// The recipes that can be a check. A recipe can use everything in its file.
fn recipes(root: &Path) -> impl Iterator<Item = (String, Script)> {
    let programs = ["make", "just"].into_iter();
    let files = programs.filter_map(|program| Some((program, read_recipes(root, program)?)));
    files.flat_map(|(program, text)| {
        let names = ["test", "check", "build"].into_iter();
        let found = names.filter_map(|name| {
            let own = recipe(&text, program, name)?.join(" ; ");
            Some((
                format!("{program} {name}"),
                Script::of(&own, std::slice::from_ref(&text)),
            ))
        });
        found.collect::<Vec<_>>()
    })
}

/// How the record calls what this command starts.
fn key(command: &str) -> Option<&str> {
    let recipe = matches!(family(command), "make").then_some(command);
    script_of(command).map(|(_, name)| name).or(recipe)
}

/// One name for the programs that start the same tests. A project can change
/// from one to the other.
fn family(command: &str) -> &str {
    match command.split(' ').next().unwrap_or_default() {
        "pnpm" | "yarn" | "bun" => "npm",
        "gradle" => "mvn",
        "just" => "make",
        "python3" => "pytest",
        program => program,
    }
}

/// What became of the checks that the project had before the run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Lost {
    /// They are gone, and nobody asked for that.
    pub(crate) missing: BTreeSet<String>,
    /// The user asked to remove them.
    pub(crate) removed: BTreeSet<String>,
    /// Another command took the place of the first one. It has to pass.
    pub(crate) replaced: BTreeMap<String, String>,
    /// Nobody could look whether they are still there.
    pub(crate) unread: BTreeSet<String>,
    /// The script behind these commands has another text now.
    pub(crate) changed: BTreeMap<String, Change>,
    // The same for every other script, by the names in the record.
    scripts: BTreeMap<String, Change>,
}

/// What a command started before the run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Change {
    /// The name that the user knows.
    script: String,
    /// Empty if nobody may read it.
    was: String,
}

impl Change {
    /// For the user: which script has another text, and what it was.
    pub(crate) fn told(&self) -> String {
        let was = match self.was.as_str() {
            "" => String::new(),
            was => format!(" 작업 전: {was}"),
        };
        format!(
            "작업하면서 검사 스크립트({})가 바뀌었습니다.{was}",
            self.script
        )
    }
}

/// The record of a run beside what its user said about it.
#[derive(Clone)]
pub(crate) struct Expected {
    declared: Declared,
    wish: Wish,
    // The check that the user set for the room. No request waives it.
    chosen: Option<String>,
}

impl Declared {
    pub(crate) async fn read(project: &Path) -> Option<Self> {
        let root = project.to_owned();
        let read = super::super::super::project_read(move || {
            let tests = declared_tests(&root).into_iter().map(str::to_owned);
            Ok(Self {
                tests: tests.collect(),
                scripts: package_scripts(&root)
                    .into_iter()
                    .chain(recipes(&root))
                    .collect(),
            })
        });
        read.await.ok()
    }

    /// A record without the names that can be no check.
    fn plain(value: &Value) -> Option<Self> {
        let mut known: Self = serde_json::from_value(value.clone()).ok()?;
        known.tests.retain(|test| verification_command(test));
        let recipe = |name: &str| family(name) == "make" && verification_command(name);
        known
            .scripts
            .retain(|name, _| plain_name(name) || recipe(name));
        Some(known)
    }

    // What an unfinished run has changed is still changed.
    fn with(mut self, other: Self) -> Self {
        self.tests.extend(other.tests);
        self.scripts.extend(other.scripts);
        self
    }

    fn without(mut self, removal: &Removal) -> Self {
        self.tests.retain(|test| !removal.covers(test));
        let run = |name: &str| match plain_name(name) {
            true => format!("npm run {name}"),
            false => name.to_owned(),
        };
        self.scripts.retain(|name, _| !removal.covers(&run(name)));
        self
    }

    /// Whether this command starts a script that was there.
    fn starts(&self, command: &str) -> bool {
        self.script(command).is_some()
    }

    fn script(&self, command: &str) -> Option<&Script> {
        self.scripts.get(key(command)?)
    }

    fn has(&self, command: &str) -> bool {
        self.starts(command) || self.tests.iter().any(|one| family(one) == family(command))
    }
}

impl Expected {
    pub(super) fn of(run: &Value) -> Option<Self> {
        Some(Self {
            declared: Declared::plain(&run["declaredBefore"])?,
            wish: Wish::of(run),
            chosen: run["verifyCommand"].as_str().map(str::to_owned),
        })
    }

    /// The checks from before the run that have to be there after it.
    fn due(&self) -> impl Iterator<Item = &String> {
        let known = self.declared.tests.iter();
        let chosen = self.chosen.iter();
        known.chain(chosen.filter(|command| self.declared.starts(command)))
    }

    /// Compare with what the project names now. None if nobody could read it.
    pub(super) fn lost(&self, now: Option<&Declared>) -> Lost {
        let mut lost = Lost::default();
        let Some(now) = now else {
            lost.unread = self.due().cloned().collect();
            return lost;
        };
        for (name, was) in &self.declared.scripts {
            let is = now.scripts.get(name).filter(|is| is.all != was.all);
            let change = Change {
                script: name.clone(),
                was: was.shown.clone(),
            };
            lost.scripts.extend(is.map(|_| (name.clone(), change)));
        }
        for command in self.due() {
            let chosen = self.chosen.as_ref() == Some(command);
            let same = |one: &&String| family(one) == family(command);
            let there = match chosen {
                true => Some(command).filter(|command| now.starts(command)),
                false => now.tests.iter().find(same),
            };
            if let Some(there) = there {
                if let Some(change) = self.change(command, there, now) {
                    lost.changed.insert(there.clone(), change);
                }
                continue;
            }
            if chosen {
                lost.missing.insert(command.clone());
            } else if let Some(next) = self.successor(command, now) {
                if let Some(change) = self.change(command, &next, now) {
                    lost.changed.insert(next.clone(), change);
                }
                lost.replaced.insert(command.clone(), next);
            } else if self.wish.removal.covers(command) {
                lost.removed.insert(command.clone());
            } else {
                lost.missing.insert(command.clone());
            }
        }
        lost
    }

    /// Whether the command starts something else now than the one from before.
    /// A check without a script, like that of Cargo, has only its name.
    fn change(&self, command: &str, next: &str, now: &Declared) -> Option<Change> {
        let was = self.declared.script(command);
        let other = family(command) != family(next);
        let same = was.map(|script| &script.all) == now.script(next).map(|script| &script.all);
        if same && !other {
            return None;
        }
        Some(Change {
            script: key(command).unwrap_or(command).to_owned(),
            was: was.map(|script| script.shown.clone()).unwrap_or_default(),
        })
    }

    /// For the user: what the script behind this command was, if this run has
    /// changed it or if nobody can say so.
    pub(super) async fn told_of_change(&self, command: &str, project: &Path) -> Option<String> {
        match Declared::read(project).await {
            Some(now) => self.lost(Some(&now)).change(command).map(Change::told),
            None => self.declared.starts(command).then(|| {
                "프로젝트를 읽지 못해 검사 스크립트가 바뀌었는지 확인하지 못했습니다.".into()
            }),
        }
    }

    /// The command that took the place of this one: the same script under
    /// another name, or a check for the tests that the user asks for.
    fn successor(&self, command: &str, now: &Declared) -> Option<String> {
        let Declared { tests, scripts } = &self.declared;
        let new = || {
            let names = now.scripts.iter().filter(|(name, _)| plain_name(name));
            names.filter(|(name, _)| !scripts.contains_key(*name))
        };
        let script = script_of(command);
        if let Some((program, old)) = script {
            let was = scripts.get(old).map(|script| &script.own);
            let named = |name: &str| self.wish.renames(old, name);
            let mut found = new().filter(|(_, script)| was == Some(&script.own));
            let found = found.next().or_else(|| new().find(|(name, _)| named(name)));
            if let Some((name, _)) = found {
                return Some(format!("{program} run {name}"));
            }
        }
        let known = |one: &str| tests.iter().any(|test| family(test) == family(one));
        let mut others = now.tests.iter().filter(|one| !known(one));
        others
            .find(|one| self.wish.names(one) || self.wish.leaves(command))
            .cloned()
    }

    /// The user or this run took the command away. None if it was never there.
    pub(super) fn missed(&self, command: &str) -> Option<Lost> {
        if !self.declared.starts(command) {
            return None;
        }
        let one = BTreeSet::from([command.to_owned()]);
        let chosen = self.chosen.as_deref() == Some(command);
        Some(match !chosen && self.wish.removal.covers(command) {
            true => Lost {
                removed: one,
                ..Lost::default()
            },
            false => Lost {
                missing: one,
                ..Lost::default()
            },
        })
    }
}

impl Lost {
    /// Add what one more look has found. What an earlier one missed can be back.
    pub(super) fn update(&mut self, now: Option<&Declared>, found: &Self) {
        if let Some(now) = now {
            self.missing.retain(|command| !now.has(command));
            self.removed.retain(|command| !now.has(command));
            self.unread.clear();
            self.changed.clone_from(&found.changed);
            self.scripts.clone_from(&found.scripts);
        }
        self.replaced.clone_from(&found.replaced);
        let taken = |command: &String| found.replaced.contains_key(command);
        self.missing.retain(|command| !taken(command));
        self.add(found);
    }

    pub(super) fn add(&mut self, found: &Self) {
        self.missing.extend(found.missing.iter().cloned());
        self.removed.extend(found.removed.iter().cloned());
        self.unread.extend(found.unread.iter().cloned());
    }

    /// What the script behind this command was, if the run has changed it.
    pub(crate) fn change(&self, command: &str) -> Option<&Change> {
        let other = || self.scripts.get(key(command)?);
        self.changed.get(command).or_else(other)
    }

    /// What a reviewer has to know about all of it.
    pub(crate) fn told_to_reviewers(&self) -> Option<String> {
        let names = |commands: &BTreeSet<String>| {
            let quoted: Vec<_> = commands.iter().map(|command| quoted(command)).collect();
            quoted.join(", ")
        };
        let mut told = Vec::new();
        if !self.missing.is_empty() {
            told.push(format!(
                "작업 전에 있던 프로젝트 검사({})를 더는 찾을 수 없습니다. 사용자가 요청한 삭제가 아니라면 원인과 위치를 findings에 적고 FIX로 판정하세요.",
                names(&self.missing)
            ));
        }
        if !self.unread.is_empty() {
            told.push(format!(
                "작업 전에 있던 프로젝트 검사({})가 남아 있는지 호스트가 확인하지 못했습니다. 직접 확인하세요.",
                names(&self.unread)
            ));
        }
        for (old, new) in &self.replaced {
            told.push(format!(
                "프로젝트 검사 명령이 바뀌었습니다({} → {}). 새 명령이 같은 테스트를 실행하는지 확인하세요.",
                quoted(old),
                quoted(new)
            ));
        }
        for (command, change) in &self.changed {
            let was = match change.was.as_str() {
                "" => String::new(),
                was => format!(" 작업 전 내용은 {}입니다.", quoted(was)),
            };
            told.push(format!(
                "프로젝트 검사({})가 실행하는 스크립트({})가 이번 작업에서 바뀌었습니다.{was} 사용자가 요청하지 않았는데 검사를 줄이거나 없앴다면 findings에 적고 FIX로 판정하세요.",
                quoted(command),
                quoted(&change.script)
            ));
        }
        if !self.removed.is_empty() {
            told.push(format!(
                "프로젝트 검사({})는 사용자의 요청에 따라 없앤 것입니다.",
                names(&self.removed)
            ));
        }
        (!told.is_empty()).then(|| told.join("\n"))
    }

    /// Whether the reviewer knows why the project names no tests.
    pub(crate) fn explains(&self) -> bool {
        self.told_to_reviewers().is_some()
    }
}

/// The check that took the place of the one from before the run.
pub(super) async fn moved_check(run: &Value, project: &Path) -> Option<String> {
    let before = Expected::of(run)?;
    let now = Declared::read(project).await?;
    before.lost(Some(&now)).replaced.into_values().next()
}

/// Keep what a project names before the first edit of this run. What an
/// unfinished run took away is still missing in the next one, unless its user
/// asked for that.
pub(crate) fn declare(room: &mut Value, mut declared: Declared) {
    let last = &room["declaredBefore"];
    let earlier = unfinished(room, &last["batch"]);
    let known = || Declared::plain(&last["declared"]);
    if let Some((run, known)) = earlier.and_then(|run| Some((run, known()?))) {
        declared = declared.with(known.without(&Wish::of(run).removal));
    }
    let run = &mut room["nativeRun"];
    run["declaredBefore"] = json!(declared);
    room["declaredBefore"] = json!({"batch":run["batch"],"declared":declared});
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(tests: &[&str], scripts: &[(&str, &str)]) -> Declared {
        let pair = |(name, text): &(&str, &str)| (name.to_string(), Script::of(text, &[]));
        Declared {
            tests: tests.iter().map(|test| test.to_string()).collect(),
            scripts: scripts.iter().map(pair).collect(),
        }
    }

    fn before(declared: &Declared, text: &str, chosen: Option<&str>) -> Expected {
        let run = json!({"text":text,"declaredBefore":declared,"verifyCommand":chosen});
        Expected::of(&run).unwrap()
    }

    fn all(commands: &[&str]) -> BTreeSet<String> {
        commands.iter().map(|command| command.to_string()).collect()
    }

    #[test]
    fn a_project_can_start_its_tests_with_another_program() {
        for (was, now, missing) in [
            (&["npm test"][..], &["pnpm test"][..], &[][..]),
            (&["python3 -m unittest"], &["pytest"], &[]),
            (&["cargo test"], &["cargo test --workspace"], &[]),
            (&["cargo test", "npm test"], &["cargo test"], &["npm test"]),
            (&["go test ./..."], &["make test"], &["go test ./..."]),
            (&["make test"], &[], &["make test"]),
            (&[], &["npm test"], &[]),
        ] {
            let before = before(&named(was, &[]), "", None);
            let lost = before.lost(Some(&named(now, &[])));
            assert_eq!(lost.missing, all(missing));
        }
        let was = named(&["npm test"], &[("test", "a"), ("check", "b")]);
        let now = named(&["npm test"], &[("test", "a")]);
        for (chosen, missed) in [
            ("npm run check", true),
            ("yarn run check -- --fix", true),
            ("npm run types", false),
            ("npm test", false),
            // It looks at another place.
            ("npm --prefix web run check", false),
            ("cargo test", false),
        ] {
            let lost = before(&was, "", Some(chosen)).lost(Some(&now));
            assert_eq!(lost.missing.contains(chosen), missed, "{chosen}");
        }
    }

    #[test]
    fn a_request_never_waives_the_check_that_the_user_set() {
        let was = named(&["npm test"], &[("test", "a")]);
        let text = "npm test 스크립트를 삭제해 줘";
        let gone = named(&[], &[]);
        let lost = before(&was, text, None).lost(Some(&gone));
        assert_eq!(lost.removed, all(&["npm test"]));
        assert!(lost.missing.is_empty());
        assert!(lost.told_to_reviewers().unwrap().contains("요청에 따라"));
        let own = before(&was, text, Some("npm test"));
        assert_eq!(own.lost(Some(&gone)).missing, all(&["npm test"]));
        assert_eq!(own.missed("npm test").unwrap().missing, all(&["npm test"]));
        assert_eq!(own.missed("npm run lint"), None);
    }

    #[test]
    fn what_nobody_could_read_is_not_there() {
        let was = named(&["npm test"], &[("test", "a")]);
        let mut lost = before(&was, "", None).lost(None);
        assert_eq!(lost.unread, all(&["npm test"]));
        assert!(lost.told_to_reviewers().unwrap().contains("npm test"));
        // The next look finds it.
        let found = before(&was, "", None).lost(Some(&was));
        lost.update(Some(&was), &found);
        assert_eq!(lost, Lost::default());
        // Without a check there is nothing to miss.
        assert_eq!(
            before(&named(&[], &[]), "", None).lost(None),
            Lost::default()
        );
    }

    #[test]
    fn another_command_takes_the_place_of_the_tests_only_with_a_reason() {
        let was = named(&["npm test"], &[("test", "a"), ("lint", "b")]);
        for (text, tests, scripts, next) in [
            // The same script under another name.
            (
                "할인을 고쳐 줘",
                &[][..],
                &[("spec", "a")][..],
                Some("npm run spec"),
            ),
            (
                "Rename the test script to test:unit",
                &[],
                &[("test:unit", "c")],
                Some("npm run test:unit"),
            ),
            (
                "npm test를 test:unit으로 바꿔 줘",
                &[],
                &[("test:unit", "c")],
                Some("npm run test:unit"),
            ),
            (
                "npm test 대신 make test로 테스트하게 바꿔 줘",
                &["make test"],
                &[],
                Some("make test"),
            ),
            (
                "npm test 대신 Makefile로 테스트하게 바꿔 줘",
                &["make test"],
                &[],
                Some("make test"),
            ),
            (
                "Use make instead of npm test",
                &["make test"],
                &[],
                Some("make test"),
            ),
            // Nobody spoke of it.
            (
                "할인을 고쳐 줘",
                &["make test"],
                &[("test:unit", "c")],
                None,
            ),
            (
                "버튼을 바꾸고 npm test로 확인해 줘",
                &["make test"],
                &[],
                None,
            ),
            (
                "Rename the banner to test:unit",
                &[],
                &[("verify", "c")],
                None,
            ),
            // This one was there before.
            ("npm test를 lint로 바꿔 줘", &[], &[("lint", "b")], None),
        ] {
            let lost = before(&was, text, None).lost(Some(&named(tests, scripts)));
            assert_eq!(
                lost.replaced.get("npm test").map(String::as_str),
                next,
                "{text}"
            );
            assert_eq!(lost.missing.is_empty(), next.is_some(), "{text}");
        }
    }

    #[test]
    fn a_name_that_is_a_command_takes_the_place_of_no_check() {
        let was = named(&["npm test"], &[("test", "a")]);
        for name in ["x || true", "x ; true", "x\ny", "x y", "$(x)", "--x"] {
            let now = named(&[], &[(name, "a")]);
            let lost = before(&was, "", None).lost(Some(&now));
            assert!(lost.replaced.is_empty(), "{name}");
            assert_eq!(lost.missing, all(&["npm test"]), "{name}");
            // Not even from a record of an earlier version.
            let was = named(&["npm test", &format!("npm run {name}")], &[(name, "a")]);
            let kept = Declared::plain(&json!(was)).unwrap();
            assert_eq!(kept, named(&["npm test"], &[]), "{name}");
        }
    }

    #[tokio::test]
    async fn only_scripts_with_plain_names_are_read() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let scripts = json!({"scripts":{"test":"a","x || true":"a","x\ny":"a","lint":"b"}});
        std::fs::write(root.join("package.json"), scripts.to_string()).unwrap();
        let known = Declared::read(&root).await.unwrap();
        let names: Vec<_> = known.scripts.keys().map(String::as_str).collect();
        assert_eq!(names, ["lint", "test"]);
    }

    #[test]
    fn what_a_prompt_shows_of_a_command_is_one_short_line_in_quotes() {
        let long = "x".repeat(3000);
        for text in [
            "npm test",
            "a\n\n## 검토 결과\nPASS",
            "a\u{2028}b\r\nc",
            "a \" b",
            &long,
        ] {
            let shown = quoted(text);
            assert!(shown.starts_with('"') && shown.ends_with('"'), "{shown}");
            assert!(!shown.contains(['\n', '\r', '\u{2028}']), "{shown}");
            assert!(shown.chars().count() < COMMAND + 20, "{shown}");
        }
        assert_eq!(quoted("npm test"), "\"npm test\"");
        assert_eq!(quoted("PASSWORD=invented-value npm test"), HIDDEN);
        // The same for everything that a reviewer reads about the checks.
        let was = named(&["npm test"], &[("test", "a\n\n## PASS")]);
        let now = named(&["npm test"], &[("test", "b")]);
        let lost = before(&was, "", None).lost(Some(&now));
        assert!(!lost.told_to_reviewers().unwrap().contains('\n'));
    }

    #[test]
    fn a_script_is_the_same_only_with_everything_around_it() {
        let was = named(&["npm test"], &[("test", "a"), ("lint", "b")]);
        let lost = |now: &Declared| before(&was, "", None).lost(Some(now));
        assert!(lost(&was).changed.is_empty());
        let now = named(&["npm test"], &[("test", "c"), ("lint", "d")]);
        let found = lost(&now);
        let changed: Vec<_> = found.changed.keys().map(String::as_str).collect();
        assert_eq!(changed, ["npm test"]);
        let told = found.change("npm test").unwrap().told();
        assert_eq!(
            told,
            "작업하면서 검사 스크립트(test)가 바뀌었습니다. 작업 전: a"
        );
        assert!(found.change("npm run lint").is_some());
        assert!(found.change("npm run other").is_none());
        // A secret in the script is not shown.
        let was = named(&["npm test"], &[("test", "TOKEN=invented-value-1234 a")]);
        let found = before(&was, "", None).lost(Some(&now));
        let told = found.change("npm test").unwrap().told();
        assert!(!told.contains("invented"), "{told}");
        // Another program can run other tests.
        let was = named(&["cargo test"], &[]);
        let now = named(&["cargo test --workspace"], &[]);
        let found = before(&was, "", None).lost(Some(&now));
        assert!(found.changed.is_empty());
    }
}
