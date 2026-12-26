//! What the end of a run may be called. The host says what it ran and what came
//! out, and the first row that fits counts. Nothing from an earlier run is
//! asked, and no text of an agent or a user.
//!
//! A check is a test command that the project folder declares, or the command
//! from the settings. "Before" is what the host measured in the same run before
//! the first edit.
use serde::{Deserialize, Serialize};

/// What came out of one check after the edits. The last one of several results
/// in this order tells the state of a check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    /// No result: it did not run to its end, or it lost all of its tests.
    #[default]
    Unusable,
    /// It ended well, and there is no test in it.
    Empty,
    Passed,
    /// Exactly these tests failed before, too.
    Old,
    /// It failed before, too, and one side has no names to compare.
    Unclear,
    /// It failed, and nothing says that it did so before the run.
    New,
}

#[derive(Default)]
pub(super) struct Facts {
    /// The run changed nothing that a check could look at.
    pub(super) documents: bool,
    /// A check from before the run is gone.
    pub(super) missing: bool,
    /// The run changed a file that decides what a check means.
    pub(super) changed: bool,
    /// A file that could declare a check could not be read.
    pub(super) unread: bool,
    /// A command ran to its end in a private copy and was red, and nobody can
    /// compare that. It does not have to be a check of the project.
    pub(super) red: bool,
    /// An item that a report of this run left open, and nothing settled it.
    pub(super) open: bool,
    /// The same for one with an unknown ID. It speaks of something that no check
    /// here is about, so good tests do not answer it.
    pub(super) stray: bool,
    pub(super) checks: Vec<Outcome>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Documents,
    Missing,
    NoResult,
    Broken,
    Unclear,
    Changed,
    LeftOpen,
    OldFailures,
    Passed,
    NoCheck,
}

pub(super) fn decide(facts: &Facts) -> Row {
    let any = |outcome| facts.checks.contains(&outcome);
    let good = any(Outcome::Old) || any(Outcome::Passed);
    let usable = good || any(Outcome::New) || any(Outcome::Unclear);
    if facts.documents {
        Row::Documents
    } else if facts.missing {
        Row::Missing
    } else if !usable && (facts.unread || any(Outcome::Unusable)) {
        Row::NoResult
    } else if any(Outcome::New) {
        Row::Broken
    } else if any(Outcome::Unclear) {
        Row::Unclear
    } else if facts.red {
        Row::NoResult
    } else if good && facts.changed {
        Row::Changed
    } else if any(Outcome::Old) && facts.open || facts.stray {
        Row::LeftOpen
    } else if any(Outcome::Old) {
        Row::OldFailures
    } else if good {
        Row::Passed
    } else {
        Row::NoCheck
    }
}

impl Row {
    pub(super) fn status(self) -> &'static str {
        match self {
            Self::Broken => "failed",
            Self::Missing | Self::NoResult | Self::Unclear => "unverified",
            Self::Changed | Self::LeftOpen => "unverified",
            Self::Documents | Self::OldFailures | Self::Passed | Self::NoCheck => "verified",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Outcome::*;
    use super::*;

    fn facts(checks: &[Outcome]) -> Facts {
        Facts {
            checks: checks.to_vec(),
            ..Facts::default()
        }
    }

    fn row(facts: Facts) -> (Row, &'static str) {
        let row = decide(&facts);
        (row, row.status())
    }

    #[test]
    fn documents_need_no_check() {
        let facts = Facts {
            documents: true,
            missing: true,
            changed: true,
            unread: true,
            red: true,
            open: true,
            stray: true,
            checks: vec![New, Unusable],
        };
        assert_eq!(row(facts), (Row::Documents, "verified"));
    }

    #[test]
    fn a_check_that_is_gone_leaves_the_result_open() {
        for checks in [&[][..], &[Passed], &[New]] {
            let facts = Facts {
                missing: true,
                changed: true,
                ..facts(checks)
            };
            assert_eq!(row(facts), (Row::Missing, "unverified"));
        }
    }

    #[test]
    fn without_a_usable_result_nothing_is_confirmed() {
        for checks in [&[Unusable][..], &[Unusable, Unusable], &[Empty, Unusable]] {
            for changed in [false, true] {
                let facts = Facts {
                    changed,
                    ..facts(checks)
                };
                assert_eq!(row(facts), (Row::NoResult, "unverified"));
            }
        }
        // Nobody knows which checks an unread file declares.
        let unread = Facts {
            unread: true,
            ..facts(&[])
        };
        assert_eq!(row(unread), (Row::NoResult, "unverified"));
    }

    #[test]
    fn a_new_failure_has_to_be_repaired() {
        for checks in [
            &[New][..],
            &[Passed, New],
            &[Unclear, New],
            &[Unusable, New],
        ] {
            let facts = Facts {
                changed: true,
                unread: true,
                ..facts(checks)
            };
            assert_eq!(row(facts), (Row::Broken, "failed"));
        }
    }

    #[test]
    fn a_failure_that_nobody_can_compare_is_never_done() {
        for checks in [&[Unclear][..], &[Unclear, Passed], &[Old, Unclear]] {
            let facts = Facts {
                changed: true,
                ..facts(checks)
            };
            assert_eq!(row(facts), (Row::Unclear, "unverified"));
        }
    }

    #[test]
    fn a_red_result_that_nobody_can_compare_is_never_done() {
        let red = |checks: &[Outcome], changed| {
            row(Facts {
                red: true,
                changed,
                ..facts(checks)
            })
        };
        for changed in [false, true] {
            for checks in [
                &[Old][..],
                &[Passed],
                &[Passed, Unusable],
                &[Unusable],
                &[Empty],
                &[],
            ] {
                assert_eq!(red(checks, changed), (Row::NoResult, "unverified"));
            }
            // What says more about the work comes first.
            assert_eq!(red(&[Old, New], changed), (Row::Broken, "failed"));
            let unclear = (Row::Unclear, "unverified");
            assert_eq!(red(&[Passed, Unclear], changed), unclear);
        }
    }

    #[test]
    fn a_changed_check_does_not_confirm_the_result() {
        for checks in [&[Passed][..], &[Old], &[Passed, Unusable]] {
            let facts = Facts {
                changed: true,
                ..facts(checks)
            };
            assert_eq!(row(facts), (Row::Changed, "unverified"));
        }
    }

    #[test]
    fn failures_from_before_the_run_are_told_and_nothing_more() {
        for checks in [&[Old][..], &[Old, Passed], &[Unusable, Old]] {
            assert_eq!(row(facts(checks)), (Row::OldFailures, "verified"));
        }
    }

    #[test]
    fn an_open_item_beside_an_old_failure_is_never_done() {
        let open = |checks: &[Outcome], changed, red| {
            row(Facts {
                open: true,
                changed,
                red,
                ..facts(checks)
            })
        };
        for checks in [&[Old][..], &[Old, Passed], &[Unusable, Old], &[Empty, Old]] {
            let left = (Row::LeftOpen, "unverified");
            assert_eq!(open(checks, false, false), left);
            // What says more about the work comes first.
            let changed = (Row::Changed, "unverified");
            assert_eq!(open(checks, true, false), changed);
            let red = (Row::NoResult, "unverified");
            assert_eq!(open(checks, false, true), red);
        }
        let broken = (Row::Broken, "failed");
        assert_eq!(open(&[Old, New], false, false), broken);
        let unclear = (Row::Unclear, "unverified");
        assert_eq!(open(&[Old, Unclear], false, false), unclear);
        // Beside green tests it changes nothing.
        for (checks, row) in [
            (&[Passed][..], (Row::Passed, "verified")),
            (&[Passed, Unusable], (Row::Passed, "verified")),
            (&[Empty], (Row::NoCheck, "verified")),
            (&[], (Row::NoCheck, "verified")),
        ] {
            assert_eq!(open(checks, false, false), row);
        }
    }

    /// Nobody knows what an unknown ID is about, so no test answers it.
    #[test]
    fn an_open_item_with_an_unknown_id_is_never_done_in_its_attempt() {
        let stray = |checks: &[Outcome]| {
            row(Facts {
                stray: true,
                ..facts(checks)
            })
        };
        for checks in [&[Passed][..], &[Old, Passed], &[Empty], &[]] {
            assert_eq!(stray(checks), (Row::LeftOpen, "unverified"));
        }
        assert_eq!(stray(&[Old, New]), (Row::Broken, "failed"));
    }

    #[test]
    fn every_check_that_ran_passed() {
        for checks in [&[Passed][..], &[Passed, Unusable], &[Passed, Empty]] {
            for unread in [false, true] {
                let facts = Facts {
                    unread,
                    ..facts(checks)
                };
                assert_eq!(row(facts), (Row::Passed, "verified"));
            }
        }
    }

    #[test]
    fn a_project_without_a_check_rests_on_reading() {
        for checks in [&[][..], &[Empty]] {
            for changed in [false, true] {
                let facts = Facts {
                    changed,
                    ..facts(checks)
                };
                assert_eq!(row(facts), (Row::NoCheck, "verified"));
            }
        }
    }
}
