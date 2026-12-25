//! What a test runner counted and named in one execution. The names belong to
//! the project: they are shown and compared, never obeyed.
use super::before::Compared;
use super::table::Outcome;
use super::*;
use crate::{source, terminal::names_program};
use std::collections::BTreeSet;

/// Stands for a text that must not be shown.
pub(super) const HIDDEN: &str = "표시할 수 없는 내용";

#[derive(Clone, Default)]
pub(crate) struct Tally {
    pub(crate) passed: Option<u64>,
    pub(crate) failed: Option<u64>,
    pub(crate) skipped: Option<u64>,
    pub(crate) failing: BTreeSet<String>,
    pub(crate) skipping: BTreeSet<String>,
    /// The command ran to its end on files that did not change.
    pub(crate) executed: bool,
    pub(crate) timed_out: bool,
    /// The same result beside the one from before the first edit.
    pub(crate) compared: Compared,
    /// What the check looked for in vain in the environment of the host.
    pub(crate) missed: Option<String>,
    /// An agent ran it in its own shell.
    pub(crate) by_agent: bool,
}

/// Whether a text could show a key or a password. Quotes can split a value or
/// hide where it ends.
pub(super) fn holds_secret(text: &str) -> bool {
    let bare = text.replace(['\'', '"'], "");
    let mut texts = [text, &bare].into_iter();
    texts.any(|text| source::contains_credential(text) || source::hide_credentials(text).1 > 0)
}

/// A name that could hold a secret is only good for comparing.
pub(super) fn known_as(name: &str) -> String {
    if name.chars().count() > 160 || holds_secret(name) {
        format!("#{:x}", Sha256::digest(name.as_bytes()))
    } else {
        name.to_owned()
    }
}

/// How many tests of a report ended this way.
pub(super) fn count(report: &Value, key: &str) -> Option<u64> {
    let list = report[key].as_array().map(|list| list.len() as u64);
    list.or_else(|| report["counts"][key].as_u64())
}

/// Their names, with their files if those are asked for. There are none if the
/// report cannot tell its tests apart that way.
pub(super) fn names<'a>(
    report: &'a Value,
    key: &str,
    located: bool,
) -> impl Iterator<Item = String> + 'a {
    let list = if located || !report[key].is_array() {
        &report["names"][key]
    } else {
        &report[key]
    };
    // The reporter of the host finds the files, and it only gives digests
    // where one name stands for several tests.
    let usable =
        located == report["cases"].is_object() || !located && report["format"] != "node-events";
    rows(list)
        .iter()
        .filter(move |_| usable)
        .filter_map(Value::as_str)
        .map(move |name| match located {
            true => known_as(&readable(name)),
            false => known_as(name),
        })
}

// The reporter of the host writes "file: name".
fn readable(name: &str) -> String {
    match name.split_once(": ") {
        Some((file, name)) if file != name => format!("{name} ({file})"),
        Some((file, _)) => file.to_owned(),
        None => name.to_owned(),
    }
}

/// A few names, and how many more there are.
pub(super) fn list<'a>(names: impl IntoIterator<Item = &'a String>, shown: usize) -> String {
    let all: Vec<_> = names.into_iter().collect();
    let mut text = all
        .iter()
        .take(shown)
        .map(|name| match name.strip_prefix('#') {
            Some(_) => HIDDEN,
            None => name.as_str(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    if all.len() > shown {
        text.push_str(&format!(" 외 {}개", all.len() - shown));
    }
    text
}

/// Groups of tests in one line, without the empty ones.
pub(super) fn groups(groups: &[(&str, &BTreeSet<String>)]) -> Option<String> {
    let groups = groups.iter().filter(|(_, names)| !names.is_empty());
    let texts = groups.map(|(text, names)| format!("{text}: {}", list(*names, 3)));
    texts.reduce(|all, text| format!("{all} · {text}"))
}

impl Tally {
    /// Read the report of the host's own parser, never the words of an agent.
    pub(crate) fn of(report: &Value, executed: bool, timed_out: bool) -> Self {
        let count = |key: &str| count(report, key);
        let named = |key: &str| names(report, key, report["cases"].is_object()).collect();
        Self {
            passed: count("passed"),
            failed: count("failed"),
            skipped: count("skipped"),
            failing: named("failed"),
            skipping: named("skipped"),
            executed,
            timed_out,
            ..Self::default()
        }
    }

    /// Counts that were stored with a run, for example those of a project check.
    pub(crate) fn stored(tests: &Value) -> Self {
        let count = |key: &str| tests[key].as_u64();
        Self {
            passed: count("passed"),
            failed: count("failed"),
            skipped: count("skipped"),
            executed: true,
            ..Self::default()
        }
    }

    pub(crate) fn all_passed(count: u64) -> Self {
        let mut tally = Self::stored(&json!({"passed":count,"failed":0,"skipped":0}));
        tally.compared.outcome = Outcome::Passed;
        tally
    }

    pub(crate) fn left_out(&self) -> bool {
        self.skipped.unwrap_or(0) > 0 && !self.compared.spares_skips
    }

    /// Which tests keep this result from being a proof.
    pub(super) fn reason(&self) -> Option<String> {
        if self.compared.outcome == Outcome::Old {
            return None;
        }
        let open = [
            ("실패한 테스트", &self.failing, self.failed),
            ("건너뛴 테스트", &self.skipping, self.skipped),
        ];
        let named = groups(&open.map(|(text, names, _)| (text, names)));
        let counted = || {
            let (text, count) = open
                .iter()
                .find_map(|(text, _, count)| Some((text, count.filter(|count| *count > 0)?)))?;
            Some(format!("{text}가 {count}개 있습니다."))
        };
        self.told().or(named).or_else(counted)
    }

    /// Why the host does not count this result. What is missing says more than a
    /// result without a name. In a copy only a program does.
    pub(super) fn told(&self) -> Option<String> {
        let compared = &self.compared;
        let unusable = compared.outcome == Outcome::Unusable && !compared.red_elsewhere();
        let says = |text: &&String| names_program(text) || !compared.lacking;
        let missed = self.missed.as_ref().filter(|_| unusable).filter(says);
        missed.cloned().or_else(|| compared.reason())
    }

    pub(crate) fn total(&self) -> u64 {
        [self.passed, self.failed, self.skipped]
            .into_iter()
            .flatten()
            .sum()
    }

    pub(crate) fn summary(&self) -> String {
        [
            ("통과", self.passed),
            ("실패", self.failed),
            ("건너뜀", self.skipped),
        ]
        .into_iter()
        .filter_map(|(word, count)| Some(format!("{word} {}", count?)))
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_name_of_a_test_shows_a_secret() {
        let one_line = |text: &secrets::Text| text.within(text.text.replace('\n', " "));
        for text in secrets::texts().flat_map(|text| [one_line(&text), text]) {
            let name = &text.text;
            let report = json!({"format":"summary","counts":{"failed":1},
                "names":{"failed":[name]}});
            let tally = Tally::of(&report, true, false);
            text.assert_hidden(&list(&tally.failing, 3));
            let located = json!({"cases":{},"names":{"failed":[format!("cart.test.js: {name}")]}});
            let tally = Tally::of(&located, true, false);
            assert_eq!(tally.failing.len(), 1);
            text.assert_hidden(&list(&tally.failing, 3));
        }
        assert_eq!(known_as("password is required"), "password is required");
    }
}
