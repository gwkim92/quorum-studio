//! What the project's own check said before the first edit of a run. A test that
//! failed or was left out by then is no fault of the run. Only measurements of
//! the host are compared, never the words of an agent.
use super::changes::{Edits, holds_tests};
use super::receipts::Origin;
use super::tally::{count, groups, known_as, list, names};
use super::*;
use crate::undo::SourceState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

mod room;
#[cfg(test)]
mod tests;
mod wish;
pub(super) use room::unproven;
pub(crate) use room::{Recalled, begin, recall, remember};
use wish::Wish;

// Nobody reads a longer list, so a result with more names is not compared.
const NAMED: usize = 200;
// Every test of a check, each with a digest of its name.
const TESTS: usize = 4000;
const SHOWN: usize = 12;

type Names = BTreeSet<String>;

/// What one execution of a check left open. The names are missing if the
/// runner does not give all of them, or if one name stands for several tests.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Results {
    exit: Option<i64>,
    total: u64,
    // Without the files that a runner counts as tests although they have none.
    #[serde(default)]
    tests: u64,
    passed: u64,
    failed: u64,
    skipped: u64,
    failing: Option<Names>,
    skipping: Option<Names>,
    /// Every test by the digest of its name, in order and without a space.
    #[serde(default)]
    named: Option<String>,
}

/// The digests of these tests in order, or nothing if one has no name.
fn digests(report: &Value, keys: &[&str]) -> Option<Vec<String>> {
    let every = &report["every"];
    let plain = matches!(report["format"].as_str(), Some("tap" | "libtest" | "go"));
    let names = if every.is_object() { every } else { report };
    if !every.is_object() && !plain {
        return None;
    }
    let names = keys.iter().flat_map(|key| rows(&names[*key]));
    let names = names
        .filter_map(Value::as_str)
        .filter(|name| !is_file(name));
    // An example in a comment is named after its line, which every edit moves.
    let own = names.map(|name| name.split(" (line ").next().unwrap_or(name));
    let digest = |name| format!("{:x}", Sha256::digest(name))[..8].to_owned();
    let mut digests: Vec<_> = own.map(digest).collect();
    digests.sort_unstable();
    Some(digests)
}

impl Results {
    fn read(exit: Option<i64>, report: &Value, located: bool) -> Self {
        let counted = |key: &str| count(report, key).unwrap_or(0);
        let named = |key: &str| {
            let found: Names = names(report, key, located).collect();
            (found.len() as u64 == counted(key) && found.len() <= NAMED).then_some(found)
        };
        let kinds = ["passed", "failed", "skipped"];
        let [passed, failed, skipped] = kinds.map(counted);
        let total = passed + failed + skipped;
        let all = kinds.iter().flat_map(|key| rows(&report[*key]));
        let files = all.filter_map(Value::as_str).filter(|name| is_file(name));
        Self {
            exit,
            total,
            tests: total - files.count() as u64,
            passed,
            failed,
            skipped,
            failing: named("failed"),
            skipping: named("skipped"),
            named: digests(report, &kinds)
                .filter(|names| (1..=TESTS).contains(&names.len()))
                .map(|names| names.concat()),
        }
    }

    /// Whether each of these tests is in this report by its name and passed.
    fn all_pass_in(&self, report: &Value) -> bool {
        let Some((was, now)) = self.named.as_ref().zip(digests(report, &["passed"])) else {
            return false;
        };
        let mut now = now.iter();
        let was: Vec<_> = was.as_bytes().chunks(8).collect();
        !was.is_empty()
            && was
                .iter()
                .all(|name| now.any(|one| one.as_bytes() == *name))
    }

    fn green(&self) -> bool {
        self.exit == Some(0) && self.failed == 0
    }

    // As red as before, as far as numbers can tell. A check that stops naming
    // its failures has changed.
    fn no_worse_than(&self, earlier: &Self) -> bool {
        self.exit == earlier.exit
            && self.failing.is_some() == earlier.failing.is_some()
            && self.total >= earlier.total
            && self.passed >= earlier.passed
            && self.failed <= earlier.failed
            && self.skipped <= earlier.skipped
    }
}

/// What the run may not leave open, although it was open before.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Due {
    // Every test has to pass, or at least to run.
    passing: bool,
    running: bool,
    tests: Names,
}

impl Due {
    fn everything() -> Self {
        Self {
            passing: true,
            running: true,
            tests: Names::new(),
        }
    }

    /// Whether this test may still be what it was before.
    fn spares(&self, name: &String) -> bool {
        !self.passing && !self.tests.contains(name)
    }

    fn asked(wish: &Wish, results: &Results) -> Self {
        let open = results.failing.iter().chain(&results.skipping).flatten();
        let named = open.filter(|name| wish.mentions(name));
        Self {
            passing: wish.passing,
            running: wish.running,
            tests: named.cloned().collect(),
        }
    }

    fn opened(was: &Results, is: &Results) -> Self {
        let mut tests = Names::new();
        for (was, is) in [(&was.failing, &is.failing), (&was.skipping, &is.skipping)] {
            if let (Some(was), Some(is)) = (was, is) {
                tests.extend(is - was);
            }
        }
        Self {
            passing: was.green(),
            running: was.skipped == 0,
            tests,
        }
    }

    fn with(mut self, other: &Self) -> Self {
        self.passing |= other.passing;
        self.running |= other.running;
        self.tests.extend(other.tests.iter().cloned());
        self
    }
}

/// A check as the host measured it before the first edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Before {
    command: String,
    // The content of all files that decide which tests run.
    rules: String,
    // The names of the tests contain their files.
    located: bool,
    results: Results,
    // What runs broke that nobody confirmed, and what the user asks for.
    broken: Due,
    asked: Due,
    // The user set this check or names it in the request.
    #[serde(skip)]
    chosen: bool,
    // The files with tests that the run deleted.
    #[serde(skip)]
    deleted: Names,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Standing {
    /// The result speaks for itself.
    #[default]
    Plain,
    /// Only tests are open that were open before.
    Excused,
    /// It proves nothing, and nobody can say that the run broke something.
    Open,
    /// It could not have passed before either, so another command has to prove
    /// what the run did.
    Idle,
}

/// A result beside the one from before the first edit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Compared {
    pub(crate) standing: Standing,
    // The check from before the run is another command. It may never have run
    // the tests of this one.
    elsewhere: bool,
    /// Every test that the host saw before the run is there by its name and
    /// passes.
    pub(crate) named: bool,
    pub(crate) old_failures: Names,
    pub(crate) old_skips: Names,
    new_failures: Names,
    still_failing: Names,
    // The runner may count skipped tests without naming them.
    skipped_before: u64,
    fewer: u64,
    reason: Option<String>,
}

enum Failures {
    /// Each of them was there before, or there is none.
    Old,
    New,
    Unclear(String),
}

/// One name for everything that decides which tests run.
pub(crate) fn rules(state: &SourceState) -> String {
    state.revision_of(governs_checks)
}

impl Before {
    pub(crate) fn measured(
        command: &str,
        rules: String,
        exit: Option<i64>,
        report: &Value,
    ) -> Self {
        let located = report["cases"].is_object();
        let results = Results::read(exit, report, located);
        Self {
            command: command.to_owned(),
            rules,
            located: located && results.failed + results.skipped > 0,
            results,
            broken: Due::default(),
            asked: Due::default(),
            chosen: false,
            deleted: Names::new(),
        }
    }

    /// Later results need the file of every test, too.
    pub(crate) fn located(&self) -> bool {
        self.located
    }

    pub(super) fn measures(&self, command: &str) -> bool {
        self.command == command
    }

    pub(crate) fn passed(&self, command: &str) -> bool {
        self.measures(command) && self.results.green()
    }

    /// The record of this run. What the user asks for is never excused, also
    /// if it was only said after the measurement.
    pub(crate) fn of(run: &Value) -> Option<Self> {
        let mut before: Self = serde_json::from_value(run["testsBefore"].clone()).ok()?;
        let wish = Wish::of(run);
        before.expect(&wish);
        before.chosen = run["verifyCommand"].is_string() || wish.names(&before.command);
        let edits = Edits::of(run).files.into_iter();
        let deleted = edits.filter(|(path, status)| *status == "D" && holds_tests(path));
        before.deleted = deleted.map(|(path, _)| known_as(&path)).collect();
        Some(before)
    }

    fn expect(&mut self, wish: &Wish) {
        self.asked = Due::asked(wish, &self.results).with(&self.asked);
    }

    pub(crate) fn compare(
        &self,
        command: &str,
        rules: &str,
        exit: Option<i64>,
        report: &Value,
    ) -> Compared {
        let now = Results::read(exit, report, self.located);
        let same = self.command == command;
        // It has seen no test, so it knows nothing about those of others.
        if !same && self.results.total == 0 {
            return Compared::default();
        }
        let due = self.broken.clone().with(&self.asked);
        let mut seen = Compared {
            elsewhere: !same,
            named: self.results.all_pass_in(report),
            ..Compared::default()
        };
        match self.failures(&now, same, &due, &mut seen) {
            Failures::Old => {}
            Failures::New => return seen,
            // The host only found this check, and it was broken all along.
            Failures::Unclear(reason) if !self.chosen && now.no_worse_than(&self.results) => {
                return seen.idle(reason);
            }
            Failures::Unclear(reason) => return seen.open(reason),
        }
        let mut reason = self.skips(&now, same && self.rules == rules, &due, &mut seen);
        if same {
            seen.fewer = self.results.total.saturating_sub(now.total);
            reason = reason.or_else(|| self.missing(&now, report));
        }
        if let Some(reason) = reason {
            return seen.open(reason);
        }
        if seen.old_failures.is_empty() && seen.skipped_before == 0 {
            return seen;
        }
        if now.passed == 0 {
            return seen.idle("작업 전부터 통과하지 못하던 테스트만 실행됐습니다.".into());
        }
        seen.standing = Standing::Excused;
        seen
    }

    fn failures(&self, now: &Results, same: bool, due: &Due, seen: &mut Compared) -> Failures {
        let before = &self.results;
        if now.green() {
            return Failures::Old;
        }
        if let (1.., Some(is), Some(was)) = (now.failed, &now.failing, &before.failing) {
            let (still, old) = (is & was).into_iter().partition(|name| !due.spares(name));
            seen.new_failures = is - was;
            seen.still_failing = still;
            seen.old_failures = old;
            // Something else than a test may end the command, too.
            let other = now.exit != Some(0) && before.exit == Some(0);
            let excused = seen.new_failures.is_empty() && seen.still_failing.is_empty();
            return match excused && !other {
                true => Failures::Old,
                false => Failures::New,
            };
        }
        // Without names, only the same command that was red in the same way
        // leaves a doubt.
        let as_before = same
            && !due.passing
            && !before.green()
            && (now.failed > 0) == (before.failed > 0)
            && now.failed <= before.failed;
        if !as_before {
            return Failures::New;
        }
        let counts = match now.failed {
            0 => String::new(),
            count => format!(" (작업 전 실패 {}건, 지금 {count}건)", before.failed),
        };
        Failures::Unclear(format!(
            "작업 전에도 실패하던 검사라 새로 생긴 실패인지 구분할 수 없습니다.{counts}"
        ))
    }

    // Returns why a test that did not run stays open.
    fn skips(
        &self,
        now: &Results,
        unchanged: bool,
        due: &Due,
        seen: &mut Compared,
    ) -> Option<String> {
        let before = &self.results;
        if now.skipped == 0 {
            return None;
        }
        if let (1.., Some(is), Some(was)) = (before.total, &now.skipping, &before.skipping) {
            let (still, old) = (is & was)
                .into_iter()
                .partition(|name| due.running || due.tests.contains(name));
            seen.old_skips = old;
            seen.skipped_before = seen.old_skips.len() as u64;
            let new = match seen.elsewhere {
                true => "작업 전 검사에 없던 건너뛴 테스트",
                false => "새로 건너뛴 테스트",
            };
            return groups(&[(new, &(is - was)), ("아직 건너뛰는 테스트", &still)]);
        }
        // The same tests from the same files, so the same ones were left out.
        if unchanged && !due.running && now.skipped <= before.skipped && now.total >= before.total {
            seen.skipped_before = now.skipped;
            return None;
        }
        Some(format!(
            "건너뛴 테스트 {}개가 작업 전에도 건너뛰던 것인지 확인할 수 없습니다.",
            now.skipped
        ))
    }

    // A red check does not turn green by losing its tests.
    fn missing(&self, now: &Results, report: &Value) -> Option<String> {
        let before = &self.results;
        let fewer = now.total < before.total;
        let deleted = (fewer && !self.deleted.is_empty())
            .then(|| format!("작업하면서 삭제한 테스트 파일: {}", list(&self.deleted, 3)));
        if before.total > 0 && now.total == 0 || before.tests > 0 && now.tests == 0 {
            let none = format!(
                "작업 전에는 테스트 {}개가 실행됐지만 이번에는 실행된 테스트를 찾지 못했습니다.",
                before.tests.max(1)
            );
            return Some(
                [Some(none), deleted]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        if deleted.is_some() {
            return deleted;
        }
        let Some(was) = &before.failing else {
            return (fewer && now.failed < before.failed).then(|| {
                format!(
                    "작업 전에 실패하던 테스트 {}개가 통과했는지 확인할 수 없습니다.",
                    before.failed
                )
            });
        };
        let passing: Names = names(report, "passed", false).collect();
        let all_named = passing.len() as u64 == now.passed;
        let lost: Names = was
            .iter()
            .filter(|name| !now.failing.iter().any(|names| names.contains(*name)))
            .filter(|name| match self.own_name(name) {
                Some(own) if all_named => !passing.contains(own),
                _ => fewer,
            })
            .cloned()
            .collect();
        (!lost.is_empty()).then(|| {
            format!(
                "작업 전에 실패하던 테스트가 통과했는지 확인할 수 없습니다: {}",
                list(&lost, 3)
            )
        })
    }

    /// The name of a test without its file. A file that does not load is
    /// reported as a failed test, but it is none.
    fn own_name<'a>(&self, name: &'a str) -> Option<&'a str> {
        let own = match self.located {
            true => name.rsplit_once(" (")?.0,
            false => name,
        };
        (!own.starts_with('#') && !is_file(own)).then_some(own)
    }
}

fn is_file(name: &str) -> bool {
    let path = name.contains(['/', '.']) && !name.contains("::");
    path && !name.contains(char::is_whitespace)
}

impl Compared {
    fn open(mut self, reason: String) -> Self {
        self.standing = Standing::Open;
        self.reason = Some(reason);
        self
    }

    fn idle(self, reason: String) -> Self {
        Self {
            standing: Standing::Idle,
            ..self.open(reason)
        }
    }

    /// A result without one from before the first edit. A failure may be old, or
    /// the shell of an agent did not let the test do its work.
    pub(super) fn alone(origin: Origin, exit: Option<i64>, report: &Value) -> Self {
        let doubt = match origin {
            Origin::Reviewer => return Self::default(),
            Origin::Host => "작업 전에 실행한 결과가 없어 새로 생긴 실패인지 구분할 수 없습니다.",
            Origin::Agent => "코덱이 실행한 검사가 통과하지 못했습니다.",
        };
        let now = Results::read(exit, report, report["cases"].is_object());
        if now.green() {
            return Self::default();
        }
        let mut reason = doubt.to_owned();
        if let Some(failing) = now.failing.filter(|names| !names.is_empty()) {
            reason.push_str(&format!(" 실패한 테스트: {}", list(&failing, 3)));
        }
        Self::default().open(reason)
    }

    /// What the user should know about this result.
    pub(crate) fn notes(&self) -> Vec<String> {
        notes([self])
    }

    /// Why the result does not count, or which tests the run broke.
    pub(crate) fn reason(&self) -> Option<String> {
        let new = match self.elsewhere {
            true => "작업 전 검사에 없던 실패",
            false => "새로 실패한 테스트",
        };
        self.reason.clone().or_else(|| {
            groups(&[
                (new, &self.new_failures),
                ("아직 실패하는 테스트", &self.still_failing),
            ])
        })
    }

    /// What an agent has to know about this result, or nothing.
    pub(crate) fn explained(&self) -> Option<Value> {
        let reason = self.reason();
        let meaning = match self.standing {
            Standing::Excused => {
                "작업 전에도 실패하거나 건너뛰던 테스트만 남았습니다. 이 결과는 통과로 인정합니다. 이번 요청이 고쳐야 할 문제라면 findings에 적으세요.".into()
            }
            Standing::Idle => format!(
                "{} 이번 변경과 관련된 테스트 가운데 통과할 수 있는 것을 다른 명령으로 실행하세요.",
                reason?
            ),
            Standing::Open => reason?,
            Standing::Plain if reason.is_none() => return None,
            Standing::Plain => {
                let elsewhere = match self.elsewhere && !self.new_failures.is_empty() {
                    true => " 작업 전 검사는 다른 명령이어서 newFailures의 테스트를 실행하지 않았을 수 있습니다. 이번 변경이 원인인지 확인하세요.",
                    false => "",
                };
                format!("newFailures는 작업 전 검사에서 실패하지 않은 테스트이고, stillFailing은 요청대로라면 통과해야 하는 테스트입니다. failedBefore는 작업 전에도 실패했으니 이번 요청과 관련이 있을 때만 고치세요.{elsewhere}")
            }
        };
        let mut told = json!({"meaning":meaning});
        for (key, names) in [
            ("newFailures", &self.new_failures),
            ("stillFailing", &self.still_failing),
            ("failedBefore", &self.old_failures),
            ("skippedBefore", &self.old_skips),
        ] {
            if !names.is_empty() {
                told[key] = shown(names);
            }
        }
        Some(told)
    }
}

/// What the user should know about these results.
pub(super) fn notes<'a>(results: impl IntoIterator<Item = &'a Compared>) -> Vec<String> {
    let mut all = Compared::default();
    for result in results {
        all.old_failures.extend(result.old_failures.iter().cloned());
        all.old_skips.extend(result.old_skips.iter().cloned());
        all.skipped_before = all.skipped_before.max(result.skipped_before);
        all.fewer = all.fewer.max(result.fewer);
    }
    let failures = all.old_failures.len() as u64;
    let skips = all.skipped_before.max(all.old_skips.len() as u64);
    let mut notes = Vec::new();
    for (text, count, names) in [
        ("예전부터 실패하던 검사", failures, &all.old_failures),
        ("예전부터 건너뛰던 테스트", skips, &all.old_skips),
    ] {
        if count > 0 {
            let names = match names.is_empty() {
                true => String::new(),
                false => format!(": {}", list(names, 3)),
            };
            notes.push(format!("{text} {count}건{names}"));
        }
    }
    if all.fewer > 0 {
        notes.push(format!("작업 전보다 테스트가 {}개 줄었습니다", all.fewer));
    }
    notes
}

// Names that could hold a secret have a digest.
fn shown(names: &Names) -> Value {
    let plain = names.iter().filter(|name| !name.starts_with('#'));
    plain.take(SHOWN).cloned().collect()
}

/// The reviewer learns which tests were open before the first edit. Its report
/// can name those that failed, exactly as they stand here.
pub(super) fn prompt(run: &Value, prompt: &mut String) {
    let Some(before) = Before::of(run) else {
        return;
    };
    let results = &before.results;
    let due = before.broken.clone().with(&before.asked);
    let spared = |names: &Option<Names>| {
        let names = names.iter().flatten().filter(|name| due.spares(name));
        shown(&names.cloned().collect())
    };
    let known = json!({"command":before.command,"passed":results.passed,
        "failed":results.failed,"skipped":results.skipped,
        "failedBefore":spared(&results.failing),"skippedBefore":spared(&results.skipping)});
    prompt.push_str(&format!(
        "\n[작업 전 검사 · 호스트 기록]\n{known}\n참고 자료입니다. 검사 결과의 verification.beforeTheRun은 이 기록과 비교한 설명입니다. verification.complete가 true이면 실패하거나 건너뛴 테스트가 남아 있어도 그 id로 통과를 보고할 수 있습니다. 작업 전에도 실패하던 테스트는 이번 요청이 고쳐야 할 때만 결함으로 적고 그 항목의 failedBefore는 비워 두세요. 이번 작업과 무관한 기존 실패를 failed나 findings로 적을 때는 그 항목의 failedBefore에 위 failedBefore의 테스트 이름을 그대로 넣으세요. 호스트는 설명을 읽지 않고 이 필드로만 구분합니다.",
    ));
}
