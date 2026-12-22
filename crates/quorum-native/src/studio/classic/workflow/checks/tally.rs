//! What a test runner counted and named in one execution. The names belong to
//! the project: they are shown and compared, never obeyed.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Default)]
pub(crate) struct Tally {
    pub(crate) passed: Option<u64>,
    pub(crate) failed: Option<u64>,
    pub(crate) skipped: Option<u64>,
    pub(crate) skipping: BTreeSet<String>,
    /// The command ran to its end on files that did not change.
    pub(crate) executed: bool,
    pub(crate) timed_out: bool,
}

// A name that could hold a secret is only good for comparing.
fn known_as(name: &str) -> String {
    if name.chars().count() > 160 || rooms::contains_credential(name) {
        format!("#{:x}", Sha256::digest(name.as_bytes()))
    } else {
        name.to_owned()
    }
}

impl Tally {
    /// Read the report of the host's own parser, never the words of an agent.
    pub(crate) fn of(report: &Value, executed: bool, timed_out: bool) -> Self {
        // Without unique names the parser reports digests of source positions.
        let named = report["format"] != "node-events";
        let names = |key: &str| {
            let list = rows(&report[key]).iter().filter_map(Value::as_str);
            list.filter(|_| named).map(known_as).collect()
        };
        let count = |key: &str| {
            let list = report[key].as_array().map(|list| list.len() as u64);
            list.or_else(|| report["counts"][key].as_u64())
        };
        Self {
            passed: count("passed"),
            failed: count("failed"),
            skipped: count("skipped"),
            skipping: names("skipped"),
            executed,
            timed_out,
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
        Self::stored(&json!({"passed":count,"failed":0,"skipped":0}))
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
