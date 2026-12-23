//! What the files that moved during a review mean for its result.
use super::*;
use workflow::{Moved, ReviewOutcome};

pub(super) enum Drift {
    None,
    /// The run or its reviewer changed these files, or a check that passed
    /// fails since they changed. Nothing of the review counts.
    Caught(Files),
    /// Somebody else changed them. The review can start over once.
    Elsewhere(Files),
    /// They moved after the last measurement, or changed what a failed test
    /// expects. Another round would not settle it.
    Late(Files),
}

pub(super) struct Observed<'a> {
    pub(super) run: &'a Value,
    pub(super) moved: &'a Moved,
    pub(super) proofs: &'a workflow::ProofView,
    /// The reviewer used a tool that edits files.
    pub(super) editing: bool,
    /// Files that moved since a result was measured.
    pub(super) late: Option<Files>,
}

impl Observed<'_> {
    pub(super) fn drift(self) -> Drift {
        let Self {
            run, moved, proofs, ..
        } = self;
        if !moved.own.is_empty() {
            return Drift::Caught(moved.own.clone());
        }
        if self.editing && !moved.is_empty() {
            return Drift::Caught(moved.all());
        }
        // Nobody else works in the copy of a run.
        let edited = if run["isolated"] == true {
            moved.code.clone()
        } else {
            proofs.edited(&moved.code)
        };
        if !edited.is_empty() {
            return Drift::Caught(edited);
        }
        if proofs.unsettled() {
            let files = [&moved.others, proofs.repeated_for()];
            let known = files.into_iter().find(|files| !files.is_empty());
            return Drift::Caught(known.cloned().unwrap_or_default());
        }
        if !moved.others.is_empty() {
            // A test that failed must not turn green because it was changed.
            let rules = moved.others.iter().any(|f| workflow::governs_checks(f));
            return if rules && proofs.failing() {
                Drift::Late(moved.others.clone())
            } else {
                Drift::Elsewhere(moved.others.clone())
            };
        }
        self.late.map_or(Drift::None, Drift::Late)
    }
}

/// A defect that the reviewer read in the code stays one, whatever else moved.
/// Everything else depends on the files as they were.
pub(super) fn stands(
    outcome: &ReviewOutcome,
    proofs: &workflow::ProofView,
    follow_up: bool,
) -> bool {
    match outcome {
        ReviewOutcome::Fix(_) | ReviewOutcome::Partial(_) => !proofs.failing(),
        ReviewOutcome::Blocked => !follow_up,
        ReviewOutcome::Invalid => true,
        _ => false,
    }
}
