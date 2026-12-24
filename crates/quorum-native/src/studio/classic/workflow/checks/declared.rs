//! The checks that the files of a project named before the first edit of a run.
//! They are recorded without a permission, because nothing runs for that. If
//! one of them is gone after the run, nobody can say that it would pass.
use super::before::{Wish, unfinished};
use super::project::{declared_tests, runnable_scripts, script_of};
use super::tally::list;
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

// Nobody has more of them, and the record stays small.
const SCRIPTS: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Declared {
    tests: BTreeSet<String>,
    // The scripts of package.json that do something.
    scripts: BTreeSet<String>,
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

    /// The record of this run. If the user wants the tests to go, nobody
    /// misses them.
    pub(super) fn of(run: &Value) -> Option<Self> {
        let known = serde_json::from_value(run["declaredBefore"].clone()).ok()?;
        (!Wish::of(run).dropping).then_some(known)
    }

    fn with(mut self, other: Self) -> Self {
        self.tests.extend(other.tests);
        self.scripts.extend(other.scripts);
        self
    }

    /// Whether this command starts a script that was there.
    pub(super) fn starts(&self, command: &str) -> bool {
        script_of(command).is_some_and(|(_, name)| self.scripts.contains(name))
    }

    /// The commands from this record that the project does not have any more.
    /// `chosen` is the check that the user set for the room.
    pub(super) fn missing(&self, now: &Self, chosen: Option<&str>) -> BTreeSet<String> {
        let left = |test: &String| now.tests.iter().any(|one| family(one) == family(test));
        let tests = self.tests.iter().filter(|test| !left(test)).cloned();
        let chosen = chosen.filter(|command| self.starts(command) && !now.starts(command));
        tests.chain(chosen.map(str::to_owned)).collect()
    }
}

/// Keep what a project names before the first edit of this run. What an
/// unfinished run took away is still missing in the next one.
pub(crate) fn declare(room: &mut Value, mut declared: Declared) {
    let last = &room["declaredBefore"];
    let earlier = unfinished(room, &last["batch"]).filter(|run| !Wish::of(run).dropping);
    if let Some(Ok(earlier)) = earlier.map(|_| serde_json::from_value(last["declared"].clone())) {
        declared = declared.with(earlier);
    }
    let run = &mut room["nativeRun"];
    run["declaredBefore"] = json!(declared);
    room["declaredBefore"] = json!({"batch":run["batch"],"declared":declared});
}

/// For the user: these checks have no result, because nobody finds them.
pub(super) fn gone(commands: &BTreeSet<String>) -> String {
    format!(
        "작업 전에 있던 프로젝트 검사({})를 더는 찾을 수 없어 결과를 확인하지 못했습니다. 의도한 변경인지 확인해 주세요.",
        list(commands, 3)
    )
}

/// The same for a reviewer.
pub(crate) fn gone_for_reviewers(commands: &BTreeSet<String>) -> String {
    format!(
        "작업 전에 있던 프로젝트 검사({})를 더는 찾을 수 없습니다. 사용자가 요청한 삭제가 아니라면 원인과 위치를 findings에 적고 FIX로 판정하세요.",
        list(commands, 3)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_can_start_its_tests_with_another_program() {
        let named = |tests: &[&str], scripts: &[&str]| Declared {
            tests: tests.iter().map(|test| test.to_string()).collect(),
            scripts: scripts.iter().map(|name| name.to_string()).collect(),
        };
        for (before, now, missing) in [
            (&["npm test"][..], &["pnpm test"][..], &[][..]),
            (&["python3 -m unittest"], &["pytest"], &[]),
            (&["cargo test"], &["cargo test --workspace"], &[]),
            (&["cargo test", "npm test"], &["cargo test"], &["npm test"]),
            (&["go test ./..."], &["make test"], &["go test ./..."]),
            (&["make test"], &[], &["make test"]),
            (&[], &["npm test"], &[]),
        ] {
            let missed = named(before, &[]).missing(&named(now, &[]), None);
            assert_eq!(missed, missing.iter().map(|v| v.to_string()).collect());
        }
        let before = named(&["npm test"], &["test", "check"]);
        let now = named(&["npm test"], &["test"]);
        for (chosen, missed) in [
            ("npm run check", true),
            ("yarn run check -- --fix", true),
            ("npm run types", false),
            ("npm test", false),
            // It looks at another place.
            ("npm --prefix web run check", false),
            ("cargo test", false),
        ] {
            let missing = before.missing(&now, Some(chosen));
            assert_eq!(missing.contains(chosen), missed, "{chosen}");
        }
    }
}
