//! What the project's own check said before the first edit of a run, and what a
//! later result means beside it. Only measurements of the host from the same
//! run are compared, never the words of an agent.
use super::receipts::Origin;
use super::table::Outcome;
use super::tally::{count, groups, list, names};
use super::*;
use crate::source::hide_values;
use crate::terminal::{NOT_COPIED, in_copy, no_program, programs};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[cfg(test)]
mod tests;

// Nobody reads a longer list, so a result with more names is not compared.
const NAMED: usize = 200;
const SHOWN: usize = 12;
const EMPTY: &str = "실행된 테스트가 없습니다.";
pub(super) const UNMEASURED: &str =
    "작업 전에 실행한 결과가 없어 새로 생긴 실패인지 구분할 수 없습니다.";
// Where a test failed before the run.
const IN_COPY: &str = "작업 사본에서 ";
// For the agents, wherever they read about a failure from before the run.
const COPY: &str = " 이 검사는 작업 사본에서 실행했습니다. 작업 사본에는 Git이 무시하는 파일이 없을 수 있습니다. 그 파일이 없어서 생긴 실패는 이번 변경의 결함이 아닙니다.";
// A file that did not load is reported like a failed test. Nobody knows which
// tests are in it.
const CODE: &[&str] = &[
    "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "py", "rb", "php", "vue", "svelte",
];

type Names = BTreeSet<String>;

/// What one execution of a check left open. The names are missing if the
/// runner does not give all of them, or if one name stands for several tests.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Results {
    exit: Option<i64>,
    passed: u64,
    failed: u64,
    skipped: u64,
    failing: Option<Names>,
}

impl Results {
    fn read(exit: Option<i64>, report: &Value, located: bool) -> Self {
        let [passed, failed, skipped] =
            ["passed", "failed", "skipped"].map(|key| count(report, key).unwrap_or(0));
        let failing: Names = names(report, "failed", located).collect();
        let complete = failing.len() as u64 == failed && failing.len() <= NAMED;
        let complete = complete && !failing.iter().any(|name| is_file(name));
        Self {
            exit,
            passed,
            failed,
            skipped,
            failing: complete.then_some(failing),
        }
    }

    fn green(&self) -> bool {
        self.exit == Some(0) && self.failed == 0
    }

    /// Without the skipped ones.
    fn ran(&self) -> u64 {
        self.passed + self.failed
    }

    fn silent(&self) -> bool {
        self.ran() + self.skipped == 0
    }
}

fn is_file(name: &str) -> bool {
    let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
    CODE.contains(&kind) && !name.contains(char::is_whitespace)
}

/// A check as the host measured it before the first edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Before {
    command: String,
    // The names of the tests contain their files.
    located: bool,
    results: Results,
    // The programs that it did not find, as the card names them.
    #[serde(default, skip_serializing_if = "Names::is_empty")]
    programs: Names,
    // A repair of the CI has to get every test to pass.
    #[serde(skip)]
    all_due: bool,
    // The run works in a private copy, where files that Git ignores can be
    // missing. A failure there says nothing about the project.
    #[serde(skip)]
    isolated: bool,
}

/// Whether the host ran this check before the first edit of the run.
pub(super) fn measured(run: &Value, command: &str) -> bool {
    Before::of(run).is_some_and(|before| declared::same_call(&before.command, command))
}

/// A result beside the one from before the first edit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Compared {
    pub(crate) outcome: Outcome,
    // The check from before the run is another command. It may never have run
    // the tests of this one.
    elsewhere: bool,
    /// Skipped tests are no reason against this result.
    pub(super) spares_skips: bool,
    /// It comes from a private copy of the project.
    pub(super) in_copy: bool,
    /// The check failed in this copy before the run, too, so nobody can use a
    /// failure there without names.
    pub(super) lacking: bool,
    // It lacks a program, so nothing in it was red.
    not_there: bool,
    pub(crate) old_failures: Names,
    new_failures: Names,
    still_failing: Names,
    fewer: u64,
    reason: Option<String>,
}

impl Before {
    pub(crate) fn measured(command: &str, exit: Option<i64>, report: &Value) -> Self {
        let located = report["cases"].is_object();
        let results = Results::read(exit, report, located);
        Self {
            command: command.to_owned(),
            located: located && results.failed > 0,
            results,
            programs: Names::new(),
            all_due: false,
            isolated: false,
        }
    }

    pub(crate) fn missed(self, missed: Option<&str>) -> Self {
        let (names, _) = programs(missed.unwrap_or_default());
        Self {
            programs: names.into_iter().map(str::to_owned).collect(),
            ..self
        }
    }

    fn lacks(&self) -> bool {
        self.isolated && !self.results.green() && !self.all_due
    }

    /// The same check has lost the names of its failed tests, or more of them
    /// fail. The files that a copy lacks do not explain that.
    fn got_worse(&self, now: &Results) -> bool {
        let was = &self.results;
        let named = was.failed > 0 && was.failing.is_some();
        !was.silent() && (named || now.failed > was.failed)
    }

    /// Later results need the file of every test, too.
    pub(crate) fn located(&self) -> bool {
        self.located
    }

    pub(super) fn measures(&self, command: &str) -> bool {
        self.command == command
    }

    /// The record of this run.
    pub(crate) fn of(run: &Value) -> Option<Self> {
        let mut before: Self = serde_json::from_value(run["testsBefore"].clone()).ok()?;
        before.all_due = run["mode"] == "heal-ci";
        before.isolated = run["isolated"] == true;
        Some(before)
    }

    fn compare(&self, command: &str, exit: Option<i64>, report: &Value) -> Compared {
        let was = &self.results;
        let same = self.command == command;
        // It has seen no test, so it knows nothing about those of others. What
        // is missing in a copy can be missing for them, too.
        if !same && was.silent() && !self.lacks() {
            return Compared::alone(Origin::Reviewer, exit, report);
        }
        let now = Results::read(exit, report, self.located);
        let mut seen = Compared {
            elsewhere: !same,
            spares_skips: same || now.skipped <= was.skipped,
            ..Compared::default()
        };
        if same {
            seen.fewer = was.ran().saturating_sub(now.ran());
        }
        if now.green() {
            if same && was.ran() > 0 && now.ran() == 0 {
                let reason = format!(
                    "작업 전에는 테스트 {}개가 실행됐지만 이번에는 실행된 테스트를 찾지 못했습니다.",
                    was.ran()
                );
                return seen.with(Outcome::Unusable, Some(reason));
            }
            return seen.good(&now, report);
        }
        let named = now.failed > 0 && (was.failed > 0 || was.green());
        if let (true, Some(is), Some(old)) = (named, &now.failing, &was.failing) {
            seen.new_failures = is - old;
            let known = is & old;
            // Something else than a test can end the command, too.
            let other = now.exit != Some(0) && was.exit == Some(0);
            let new = other || !seen.new_failures.is_empty() || self.all_due;
            if self.all_due {
                seen.still_failing = known;
            } else {
                seen.old_failures = known;
            }
            let outcome = if new { Outcome::New } else { Outcome::Old };
            return seen.with(outcome, None);
        }
        let command = hide_values(command);
        if self.lacks() && !(same && self.got_worse(&now)) {
            let mut reason = format!(
                "{}는 파일을 고치기 전에도 작업 사본에서 통과하지 못했습니다. {NOT_COPIED}",
                hide_values(&self.command)
            );
            if !same {
                reason = format!("{command}는 통과하지 못했습니다. {reason}");
            }
            seen.lacking = true;
            return seen.with(Outcome::Unusable, Some(reason));
        }
        if !same || was.green() || self.all_due {
            return seen.with(Outcome::New, None);
        }
        let place = if self.isolated { IN_COPY } else { "" };
        let reason = format!(
            "{command}는 {place}작업 전에도 실패했습니다. 이번 변경으로 더 나빠졌는지 알 수 없습니다."
        );
        seen.with(Outcome::Unclear, Some(reason))
    }
}

impl Compared {
    /// A command that says nothing about tests is judged by its end. A report
    /// without a test says that there is none.
    fn good(self, now: &Results, report: &Value) -> Self {
        let silent = matches!(report["format"].as_str(), None | Some("command" | "opaque"));
        if silent || now.ran() > 0 {
            self.with(Outcome::Passed, None)
        } else {
            self.with(Outcome::Empty, Some(EMPTY.into()))
        }
    }

    fn with(self, outcome: Outcome, reason: Option<String>) -> Self {
        Self {
            outcome,
            reason,
            ..self
        }
    }

    /// One result of a check that ran to its end. A reviewer may choose another
    /// command than the host.
    pub(crate) fn of(
        before: Option<&Before>,
        origin: Origin,
        command: &str,
        exit: Option<i64>,
        report: &Value,
    ) -> Self {
        let elsewhere = before.is_some_and(|before| !before.measures(command));
        // The file of another command is there, and the run may have taken the
        // right to start it.
        let locked = elsewhere && exit == Some(126) && origin == Origin::Reviewer;
        if let Some(before) = before.filter(|before| locked && before.lacks()) {
            return before.compare(command, exit, &Value::Null);
        }
        if unavailable_check(&json!({"command":command,"exitCode":exit})) {
            let (outcome, reason) = match exit {
                // pytest found no test.
                Some(5) => (Outcome::Empty, EMPTY.into()),
                _ => (Outcome::Unusable, no_program(&[])),
            };
            let seen = Self {
                elsewhere,
                lacking: outcome == Outcome::Unusable && before.is_some_and(Before::lacks),
                not_there: true,
                ..Self::default()
            };
            return seen.with(outcome, Some(reason));
        }
        let before = before.filter(|before| match origin {
            Origin::Reviewer => true,
            Origin::Host => before.measures(command),
            Origin::Agent => false,
        });
        match before {
            // A database of its own makes it a different check.
            Some(before) if report.get("environment").is_none() => {
                before.compare(command, exit, report)
            }
            _ => Self::alone(origin, exit, report),
        }
    }

    /// A result without one from before the first edit. The shell of an agent
    /// may not have let the test do its work, so its failure counts for nothing.
    fn alone(origin: Origin, exit: Option<i64>, report: &Value) -> Self {
        let now = Results::read(exit, report, report["cases"].is_object());
        let seen = Self {
            spares_skips: origin != Origin::Reviewer,
            ..Self::default()
        };
        if now.green() {
            return seen.good(&now, report);
        }
        let (outcome, doubt) = match origin {
            Origin::Reviewer => return seen.with(Outcome::New, None),
            Origin::Host => (Outcome::New, UNMEASURED),
            Origin::Agent => (
                Outcome::Unusable,
                "코덱이 실행한 검사가 통과하지 못했습니다.",
            ),
        };
        let mut reason = doubt.to_owned();
        if let Some(failing) = now.failing.filter(|names| !names.is_empty()) {
            reason.push_str(&format!(" 실패한 테스트: {}", list(&failing, 3)));
        }
        seen.with(outcome, Some(reason))
    }

    /// It ran to its end in a private copy and was red, and nobody can compare
    /// that. The run is not done with it.
    pub(super) fn red(&self) -> bool {
        self.lacking && !self.not_there
    }

    /// The same for another command than the one from before the run. No program
    /// that it misses explains that.
    pub(super) fn red_elsewhere(&self) -> bool {
        self.elsewhere && self.red()
    }

    /// Another command than the one from before the run did not start there.
    pub(super) fn absent(&self) -> bool {
        self.elsewhere && self.lacking && self.not_there
    }

    /// Nobody can compare or use this result.
    pub(super) fn says_nothing(&self) -> bool {
        !matches!(self.outcome, Outcome::New | Outcome::Old | Outcome::Passed)
    }

    /// Where its tests failed before the run, in front of the words about them.
    pub(super) fn place(&self) -> &'static str {
        if self.in_copy { IN_COPY } else { "" }
    }

    /// This check only missed programs that the one before the run missed, too,
    /// whatever had to start them. That is no result. Nobody knows how another
    /// command ended before, so its end counts.
    pub(crate) fn without_program(
        self,
        before: Option<&Before>,
        report: &Value,
        missed: Option<&str>,
    ) -> Self {
        let (names, all) = programs(missed.unwrap_or_default());
        let known = |before: &Before| {
            let mut names = names.iter();
            before.results.silent() && names.all(|name| before.programs.contains(*name))
        };
        let same = all
            && !names.is_empty()
            && before.is_some_and(known)
            && Results::read(None, report, false).silent();
        match missed.filter(|_| same) {
            // In a copy it has no result already.
            Some(_) if self.lacking => Self {
                not_there: self.not_there || !self.elsewhere,
                ..self
            },
            Some(text) if self.outcome == Outcome::Unclear => {
                self.with(Outcome::Unusable, Some(text.to_owned()))
            }
            _ => self,
        }
    }

    /// The same result, and where it comes from.
    pub(crate) fn within(self, copy: bool) -> Self {
        let reason = self.reason.as_deref().filter(|_| copy).map(in_copy);
        Self {
            in_copy: copy,
            reason: reason.or(self.reason),
            ..self
        }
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
        let named = !self.new_failures.is_empty() || !self.still_failing.is_empty();
        let meaning = match self.outcome {
            Outcome::Old => {
                "작업 전에도 실패하던 테스트만 남았습니다. 이 결과는 통과로 인정합니다. 이번 요청이 고쳐야 할 문제라면 findings에 적으세요.".into()
            }
            Outcome::Unclear => format!(
                "{} 이번 변경 때문에 생긴 실패가 있으면 원인과 위치를 findings에 적고 FIX로 판정하세요.",
                reason?
            ),
            Outcome::New if named => {
                let elsewhere = match self.elsewhere && !self.new_failures.is_empty() {
                    true => " 작업 전 검사는 다른 명령이어서 newFailures의 테스트를 실행하지 않았을 수 있습니다. 이번 변경이 원인인지 확인하세요.",
                    false => "",
                };
                format!("newFailures는 작업 전 검사에서 실패하지 않은 테스트이고, stillFailing은 요청대로라면 통과해야 하는 테스트입니다. failedBefore는 작업 전에도 실패했으니 이번 요청과 관련이 있을 때만 고치세요.{elsewhere}")
            }
            _ => reason?,
        };
        let mut told = json!({"meaning":meaning});
        let open = matches!(self.outcome, Outcome::Unclear | Outcome::Unusable);
        if self.in_copy && (open || self.outcome == Outcome::Old) {
            told["meaning"] = json!(meaning + COPY);
        }
        for (key, names) in [
            ("newFailures", &self.new_failures),
            ("stillFailing", &self.still_failing),
            ("failedBefore", &self.old_failures),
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
    let mut old = Names::new();
    let mut fewer = 0;
    let mut place = "";
    for result in results {
        old.extend(result.old_failures.iter().cloned());
        place = result.place().max(place);
        if matches!(result.outcome, Outcome::Passed | Outcome::Old) {
            fewer = fewer.max(result.fewer);
        }
    }
    let old =
        (!old.is_empty()).then(|| format!("{place}작업 전부터 실패한 테스트: {}", list(&old, 3)));
    let fewer = (fewer > 0).then(|| format!("작업 전보다 실행된 테스트가 {fewer}개 줄었습니다."));
    old.into_iter().chain(fewer).collect()
}

// Names that could hold a secret have a digest.
fn shown(names: &Names) -> Value {
    let plain = names.iter().filter(|name| !name.starts_with('#'));
    plain.take(SHOWN).cloned().collect()
}

/// The reviewer learns which tests failed before the first edit. A failed check
/// of its report can name them, exactly as they stand here.
pub(super) fn prompt(run: &Value, prompt: &mut String) {
    let Some(before) = Before::of(run) else {
        return;
    };
    let results = &before.results;
    let failing = results.failing.as_ref().filter(|_| !before.all_due);
    let known = json!({"command":before.command,"exitCode":results.exit,"passed":results.passed,
        "failed":results.failed,"skipped":results.skipped,
        "failedBefore":failing.map_or_else(|| json!([]), shown)});
    prompt.push_str(&format!(
        "\n[작업 전 검사 · 호스트 기록]\n{known}\n참고 자료입니다. exitCode가 0이 아니면 작업 전에도 통과하지 못한 검사입니다. 검사 결과의 verification.beforeTheRun은 이 기록과 비교한 설명입니다. verification.complete가 true이면 실패하거나 건너뛴 테스트가 남아 있어도 그 id로 통과를 보고할 수 있습니다. 작업 전에도 실패하던 테스트는 이번 요청이 고쳐야 할 때만 findings에 결함으로 적으세요. 명령으로 확인한 검사를 이번 작업과 무관한 기존 실패 때문에 failed로 적을 때는 그 검사의 failedBefore에 위 failedBefore의 테스트 이름을 그대로 넣고, 그 테스트 때문에만 실패했다면 onlyFailedBefore를 true로 적으세요. 호스트는 설명을 읽지 않고 이 두 필드로만 구분합니다.",
    ));
    if before.lacks() {
        prompt.push_str(COPY);
    }
}
