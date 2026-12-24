//! The checks that the files of a project named before the first edit of a run.
//! They are recorded without a permission, because nothing runs for that. If
//! one of them is gone after the run, nobody can say that it would pass.
use super::before::{Removal, Wish, unfinished};
use super::project::{declared_tests, runnable_scripts, script_of};
use super::tally::list;
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// Nobody has more of them, and the record stays small.
const SCRIPTS: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Declared {
    tests: BTreeSet<String>,
    // The scripts of package.json that do something, each with a digest of its
    // text. That text can hold a login.
    scripts: BTreeMap<String, String>,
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
                scripts: runnable_scripts(&root).take(SCRIPTS).collect(),
            })
        });
        read.await.ok()
    }

    fn with(mut self, other: Self) -> Self {
        self.tests.extend(other.tests);
        for (name, digest) in other.scripts {
            self.scripts.entry(name).or_insert(digest);
        }
        self
    }

    fn without(mut self, removal: &Removal) -> Self {
        self.tests.retain(|test| !removal.covers(test));
        let run = |name: &String| format!("npm run {name}");
        self.scripts.retain(|name, _| !removal.covers(&run(name)));
        self
    }

    /// Whether this command starts a script that was there.
    fn starts(&self, command: &str) -> bool {
        script_of(command).is_some_and(|(_, name)| self.scripts.contains_key(name))
    }

    fn has(&self, command: &str) -> bool {
        self.starts(command) || self.tests.iter().any(|one| family(one) == family(command))
    }
}

impl Expected {
    pub(super) fn of(run: &Value) -> Option<Self> {
        Some(Self {
            declared: serde_json::from_value(run["declaredBefore"].clone()).ok()?,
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
        for command in self.due() {
            let chosen = self.chosen.as_ref() == Some(command);
            let there = match chosen {
                true => now.starts(command) || !self.declared.starts(command),
                false => now.tests.iter().any(|one| family(one) == family(command)),
            };
            if there {
                continue;
            }
            if chosen {
                lost.missing.insert(command.clone());
            } else if let Some(next) = self.successor(command, now) {
                lost.replaced.insert(command.clone(), next);
            } else if self.wish.removal.covers(command) {
                lost.removed.insert(command.clone());
            } else {
                lost.missing.insert(command.clone());
            }
        }
        lost
    }

    /// The command that took the place of this one: the same script under
    /// another name, or a check for the tests that the user asks for.
    fn successor(&self, command: &str, now: &Declared) -> Option<String> {
        let Declared { tests, scripts } = &self.declared;
        let new = || {
            now.scripts
                .iter()
                .filter(|(name, _)| !scripts.contains_key(*name))
        };
        let script = script_of(command);
        if let Some((program, old)) = script {
            let same = |digest: &String| scripts.get(old) == Some(digest);
            let named = |name: &str| self.wish.renames(old, name);
            let mut found = new().filter(|(_, digest)| same(digest));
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

    /// For the user: these checks have no result, because nobody finds them.
    pub(super) fn told(&self) -> Option<String> {
        if !self.missing.is_empty() {
            return Some(format!(
                "작업 전에 있던 프로젝트 검사({})를 더는 찾을 수 없어 결과를 확인하지 못했습니다. 의도한 변경인지 확인해 주세요.",
                list(&self.missing, 3)
            ));
        }
        (!self.unread.is_empty()).then(|| {
            format!(
                "프로젝트를 읽지 못해 작업 전에 있던 프로젝트 검사({})가 남아 있는지 확인하지 못했습니다.",
                list(&self.unread, 3)
            )
        })
    }

    /// The same for a reviewer.
    pub(crate) fn told_to_reviewers(&self) -> Option<String> {
        let mut told = Vec::new();
        if !self.missing.is_empty() {
            told.push(format!(
                "작업 전에 있던 프로젝트 검사({})를 더는 찾을 수 없습니다. 사용자가 요청한 삭제가 아니라면 원인과 위치를 findings에 적고 FIX로 판정하세요.",
                list(&self.missing, 3)
            ));
        }
        if !self.unread.is_empty() {
            told.push(format!(
                "작업 전에 있던 프로젝트 검사({})가 남아 있는지 호스트가 확인하지 못했습니다. 직접 확인하세요.",
                list(&self.unread, 3)
            ));
        }
        for (old, new) in &self.replaced {
            told.push(format!(
                "프로젝트 검사 명령이 바뀌었습니다({old} → {new}). 새 명령이 같은 테스트를 실행하는지 확인하세요."
            ));
        }
        if !self.removed.is_empty() {
            told.push(format!(
                "프로젝트 검사({})는 사용자의 요청에 따라 없앤 것입니다.",
                list(&self.removed, 3)
            ));
        }
        (!told.is_empty()).then(|| told.join("\n"))
    }

    /// Whether the reviewer knows why the project names no tests.
    pub(crate) fn explains(&self) -> bool {
        *self != Self::default()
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
    let known = || serde_json::from_value::<Declared>(last["declared"].clone()).ok();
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
        let pair = |(name, text): &(&str, &str)| (name.to_string(), text.to_string());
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
        assert_eq!(lost.told(), None);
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
        assert!(lost.told().unwrap().contains("npm test"));
        assert!(lost.told_to_reviewers().is_some());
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
}
